// SPDX-License-Identifier: GPL-3.0-only
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use crate::update::gate::StartGate;
use crate::update::outcome::Trigger;

#[test]
fn automatic_permits_need_a_window_and_every_window_on() {
    let gate = StartGate::new();
    assert!(
        gate.permit(Trigger::Auto).is_err(),
        "no window has voted: closed"
    );
    gate.set_vote(1, true);
    let permit = gate.permit(Trigger::Auto).expect("one window, on");
    assert!(gate.begin(&permit).is_ok());
    gate.set_vote(2, false);
    assert!(
        gate.permit(Trigger::Auto).is_err(),
        "any window off closes automatic checks"
    );
    assert!(
        gate.begin(&permit).is_err(),
        "and kills the permit issued before"
    );
    gate.remove_vote(2);
    let again = gate.permit(Trigger::Auto).expect("the off window closed");
    assert!(gate.begin(&again).is_ok());
}

#[test]
fn a_permit_dies_when_its_generation_is_revoked() {
    let gate = StartGate::new();
    gate.set_vote(1, true);
    let permit = gate.permit(Trigger::Auto).expect("permit");
    assert!(gate.is_current(&permit));
    gate.revoke();
    assert!(!gate.is_current(&permit));
    assert!(gate.begin(&permit).is_err());
    // A permit issued after the revoke works while the votes are still on.
    let fresh = gate.permit(Trigger::Auto).expect("fresh permit");
    assert!(gate.begin(&fresh).is_ok());
}

#[test]
fn turning_a_window_off_and_back_on_does_not_revive_old_permits() {
    let gate = StartGate::new();
    gate.set_vote(1, true);
    let permit = gate.permit(Trigger::Auto).expect("permit");
    gate.set_vote(1, false);
    gate.set_vote(1, true);
    assert!(
        gate.begin(&permit).is_err(),
        "the off period bumped the generation"
    );
}

#[test]
fn closing_the_last_window_revokes() {
    let gate = StartGate::new();
    gate.set_vote(7, true);
    let permit = gate.permit(Trigger::Auto).expect("permit");
    gate.remove_vote(7);
    assert!(gate.begin(&permit).is_err());
}

#[test]
fn manual_permits_need_no_vote_but_a_revoke_still_kills_them() {
    let gate = StartGate::new();
    let permit = gate
        .permit(Trigger::Manual)
        .expect("manual with no windows");
    assert!(gate.begin(&permit).is_ok());
    gate.set_vote(1, false);
    assert!(
        gate.begin(&permit).is_ok(),
        "a vote that was never on revokes nothing"
    );
    gate.revoke();
    assert!(gate.begin(&permit).is_err());
}

#[test]
fn closing_an_already_off_window_leaves_a_manual_permit_current() {
    let gate = StartGate::new();
    gate.set_vote(1, false);
    let permit = gate.permit(Trigger::Manual).expect("manual permit");
    gate.remove_vote(1);
    assert!(gate.begin(&permit).is_ok());
    gate.revoke();
    assert!(gate.begin(&permit).is_err());
}

#[test]
fn another_window_staying_on_does_not_hide_a_window_that_turned_off() {
    let gate = StartGate::new();
    gate.set_vote(1, true);
    gate.set_vote(2, true);
    let permit = gate.permit(Trigger::Auto).expect("permit");
    gate.set_vote(2, false);
    assert!(gate.begin(&permit).is_err());
    assert!(gate.permit(Trigger::Auto).is_err());
}

#[test]
fn the_gate_never_blocks_its_callers_on_other_threads() {
    // Hammer every operation from several threads; each must finish promptly.
    let gate = Arc::new(StartGate::new());
    let (done_tx, done_rx) = mpsc::channel();
    let mut handles = Vec::new();
    for window in 0..4u64 {
        let gate = Arc::clone(&gate);
        let done = done_tx.clone();
        handles.push(std::thread::spawn(move || {
            for round in 0..2000 {
                gate.set_vote(window, round % 3 != 0);
                if let Ok(permit) = gate.permit(Trigger::Auto) {
                    let _ = gate.begin(&permit);
                    let _ = gate.is_current(&permit);
                }
                if round % 500 == 0 {
                    gate.revoke();
                }
            }
            gate.remove_vote(window);
            let _ = done.send(());
        }));
    }
    for _ in 0..4 {
        done_rx
            .recv_timeout(Duration::from_secs(20))
            .expect("a gate operation blocked");
    }
    for handle in handles {
        handle.join().expect("join");
    }
}

#[test]
fn an_on_to_off_vote_revokes_manual_work_even_when_another_window_is_off() {
    let gate = StartGate::new();
    gate.set_vote(1, true);
    gate.set_vote(2, false);
    let old = gate.permit(Trigger::Manual).expect("manual");
    assert!(gate.set_vote(1, false));
    gate.set_vote(1, true);
    assert!(gate.begin(&old).is_err());
    let fresh = gate.permit(Trigger::Manual).expect("fresh manual");
    assert!(!gate.set_vote(2, false));
    assert!(gate.begin(&fresh).is_ok());
}
