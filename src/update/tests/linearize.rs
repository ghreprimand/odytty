// SPDX-License-Identifier: GPL-3.0-only
//! Result acceptance, publication, and revocation: a revoke at every point
//! between "the response arrived" and "the UI reads the answer" must leave no
//! stale result, cache, or notice, and must never block the caller.

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Rig, T0};
use crate::update::gate::ManualRequest;
use crate::update::outcome::{Denial, FailureClass, Trigger};
use crate::update::service::{CheckRun, Completion, SpawnRefused, Stage, UpdateService};
use crate::update::state::FailPoint;
use crate::update::transport::TransportError;
use crate::update::version::Version;

const RUNNING: Version = Version::new(0, 17, 5);
const NEWER: Version = Version::new(0, 18, 0);

fn manual() -> ManualRequest {
    ManualRequest::user_initiated()
}

fn rig_on() -> Rig {
    let rig = Rig::new(true, RUNNING);
    rig.service.set_window_vote(1, true);
    rig
}

/// Run one worker to completion and return what it published (if anything).
fn run_worker(service: &Arc<UpdateService>, trigger: Trigger) -> Option<Completion> {
    let before = service.completion().map(|completion| completion.seq);
    let (tx, rx) = mpsc::channel();
    let notify = move || {
        let _ = tx.send(());
    };
    match trigger {
        Trigger::Auto => service.spawn_auto(notify),
        Trigger::Manual => service.spawn_manual(manual(), notify),
    }
    .expect("worker starts");
    rx.recv_timeout(Duration::from_secs(10)).expect("callback");
    service
        .completion()
        .filter(|completion| Some(completion.seq) != before)
}

fn revoke_at(rig: &Rig, stage: Stage, how: &'static str) {
    let service = Arc::clone(&rig.service);
    rig.service.set_hook(stage, move || match how {
        "explicit" => service.revoke(),
        "window off" => service.set_window_vote(1, false),
        "window closed" => service.remove_window_vote(1),
        _ => unreachable!(),
    });
}

#[test]
fn a_revoke_before_acceptance_drops_the_result_and_leaves_the_state_alone() {
    // Both points before the write: after the early check and inside the record
    // transaction with the state lock held.
    for stage in [Stage::BeforeRecord, Stage::InsideRecord] {
        for how in ["explicit", "window off", "window closed"] {
            for trigger in [Trigger::Auto, Trigger::Manual] {
                let rig = rig_on();
                revoke_at(&rig, stage, how);
                rig.transport.push_release("v0.18.0");
                let published = run_worker(&rig.service, trigger);
                let label = format!("{stage:?} {how} {trigger:?}");
                match trigger {
                    Trigger::Auto => assert_eq!(published, None, "{label}: nothing to say"),
                    Trigger::Manual => assert_eq!(
                        published.expect("a manual attempt always resolves").run,
                        CheckRun::Dropped,
                        "{label}"
                    ),
                }
                let state = rig.state();
                assert_eq!(state.latest, None, "{label}");
                assert_eq!(state.latest_checked, 0, "{label}");
                assert_eq!(state.failures, 0, "{label}");
                assert_eq!(state.in_flight_until, 0, "{label}: marker released");
                assert!(rig.service.last_report().is_none(), "{label}");
                assert_eq!(rig.service.cached_newer(), None, "{label}");
            }
        }
    }
}

#[test]
fn a_revoke_after_acceptance_is_invisible_and_its_write_is_cleared_afterwards() {
    // The defined semantics: a result accepted before the revoke is written,
    // nothing displays it once the revoke has returned, and the revoke's
    // ordered clear removes the written result.
    for stage in [Stage::AfterAccept, Stage::AfterRecord] {
        for how in ["explicit", "window off", "window closed"] {
            for trigger in [Trigger::Auto, Trigger::Manual] {
                let rig = rig_on();
                revoke_at(&rig, stage, how);
                rig.transport.push_release("v0.18.0");
                let label = format!("{stage:?} {how} {trigger:?}");
                let published = run_worker(&rig.service, trigger);
                match trigger {
                    Trigger::Auto => assert_eq!(published, None, "{label}: nothing to say"),
                    Trigger::Manual => assert_eq!(
                        published
                            .unwrap_or_else(|| panic!("{label}: the attempt resolves"))
                            .run,
                        CheckRun::Dropped,
                        "{label}"
                    ),
                }
                assert!(rig.service.last_report().is_none(), "{label}");
                assert_eq!(rig.service.cached_newer(), None, "{label}");
                rig.service.wait_for_clear_for_test();
                let state = rig.state();
                if how == "window closed" {
                    // Closing a window does not withdraw consent: no clear, and
                    // the accepted write stays.
                    assert_eq!(state.latest, Some(NEWER), "{label}");
                    assert_eq!(state.epoch, 0, "{label}");
                } else {
                    assert_eq!(state.latest, None, "{label}: cleared after the write");
                    assert_eq!(state.latest_checked, 0, "{label}");
                    assert_eq!(state.epoch, 1, "{label}");
                }
            }
        }
    }
}

#[test]
fn a_completion_queued_before_the_revoke_is_revalidated_when_the_ui_reads_it() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    let published = run_worker(&rig.service, Trigger::Auto).expect("published");
    let CheckRun::Done(report) = &published.run else {
        panic!("expected a finished check, got {:?}", published.run);
    };
    assert_eq!(report.newer, Some(NEWER));
    assert_eq!(rig.service.cached_newer(), Some(NEWER));
    // The callback has fired and the event is queued; the user turns checks off
    // before the UI thread handles it.
    rig.service.set_window_vote(1, false);
    let read = rig.service.completion().expect("still retained");
    assert_eq!(read.seq, published.seq, "same completion");
    assert_eq!(read.run, CheckRun::Dropped, "but no longer a result");
    assert!(rig.service.last_report().is_none());
    assert_eq!(rig.service.cached_newer(), None, "banner source is gone");
    // Turning checks on again does not resurrect the revoked completion or the
    // cached result.
    rig.service.set_window_vote(1, true);
    assert_eq!(
        rig.service.completion().expect("retained").run,
        CheckRun::Dropped
    );
    assert_eq!(rig.service.cached_newer(), None);
    rig.service.wait_for_clear_for_test();
    assert_eq!(rig.service.cached_newer(), None);
    assert_eq!(rig.state().latest, None);
}

#[test]
fn another_windows_vote_off_revokes_the_pending_result_too() {
    let rig = rig_on();
    rig.service.set_window_vote(2, true);
    rig.transport.push_release("v0.18.0");
    let published = run_worker(&rig.service, Trigger::Auto).expect("published");
    assert!(matches!(published.run, CheckRun::Done(_)));
    rig.service.set_window_vote(2, false);
    assert_eq!(
        rig.service.completion().expect("retained").run,
        CheckRun::Dropped
    );
    assert_eq!(rig.service.cached_newer(), None);
}

#[test]
fn the_revoked_result_is_gone_after_re_enable_and_after_a_restart() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    run_worker(&rig.service, Trigger::Auto).expect("published");
    assert_eq!(rig.service.cached_newer(), Some(NEWER));
    rig.service.set_window_vote(1, false);
    assert_eq!(rig.service.cached_newer(), None, "off: not displayed");
    rig.service.set_window_vote(1, true);
    assert_eq!(
        rig.service.cached_newer(),
        None,
        "on again: not resurrected"
    );
    rig.service.wait_for_clear_for_test();
    assert_eq!(
        rig.service.cached_newer(),
        None,
        "nor once the clear is done"
    );
    assert_eq!(rig.state().latest, None);

    // A new process, with checks on or off, never shows it either.
    for enabled in [false, true] {
        let restarted = Arc::new(UpdateService::new(
            rig.store(),
            rig.transport.clone(),
            rig.clock.clone(),
            Arc::new(move || enabled),
            Some(RUNNING),
        ));
        assert_eq!(restarted.cached_newer(), None, "no window has voted yet");
        restarted.set_window_vote(1, enabled);
        restarted.wait_for_clear_for_test();
        restarted.set_window_vote(1, true);
        assert_eq!(restarted.cached_newer(), None, "restart, enabled {enabled}");
    }
}

#[test]
fn the_ui_never_blocks_while_a_worker_is_parked_inside_the_record_transaction() {
    for stage in [Stage::InsideRecord, Stage::AfterAccept] {
        let rig = rig_on();
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let entered_tx = Mutex::new(entered_tx);
        let release_rx = Mutex::new(release_rx);
        rig.service.set_hook(stage, move || {
            let _ = entered_tx.lock().expect("tx").send(());
            let _ = release_rx
                .lock()
                .expect("rx")
                .recv_timeout(Duration::from_secs(20));
        });
        rig.transport.push_release("v0.18.0");
        let (done_tx, done_rx) = mpsc::channel();
        rig.service
            .spawn_auto(move || {
                let _ = done_tx.send(());
            })
            .expect("starts");
        entered_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("worker parked with the state lock held");

        let service = Arc::clone(&rig.service);
        let (ui_tx, ui_rx) = mpsc::channel();
        std::thread::spawn(move || {
            service.set_window_vote(1, false);
            service.revoke();
            let _ = service.completion();
            let _ = service.cached_newer();
            let _ = ui_tx.send(());
        });
        ui_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("the UI side blocked on the state write at {stage:?}"));

        release_tx.send(()).expect("release");
        done_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("worker finished");
        assert!(rig.service.last_report().is_none(), "{stage:?}");
        assert_eq!(rig.service.cached_newer(), None, "{stage:?}");
    }
}

#[test]
fn every_manual_outcome_reaches_the_ui_as_a_typed_completion() {
    // A denial from the state folder.
    for (point, denial) in [
        (FailPoint::Lock, Denial::StateUnavailable),
        (FailPoint::Load, Denial::StateUnavailable),
        (FailPoint::Save, Denial::StateUnavailable),
    ] {
        let rig = rig_on();
        let store = rig.store();
        store.set_fail_point(point);
        let service = Arc::new(UpdateService::new(
            store,
            rig.transport.clone(),
            rig.clock.clone(),
            Arc::new(|| true),
            Some(RUNNING),
        ));
        let published = run_worker(&service, Trigger::Manual).expect("published");
        assert_eq!(published.trigger, Trigger::Manual);
        assert_eq!(published.run, CheckRun::Denied(denial), "{point:?}");
        assert_eq!(rig.transport.calls.load(Ordering::SeqCst), 0, "{point:?}");
    }

    // An unreadable clock.
    let rig = rig_on();
    let service = Arc::new(UpdateService::new(
        rig.store(),
        rig.transport.clone(),
        Arc::new(super::BrokenClock),
        Arc::new(|| true),
        Some(RUNNING),
    ));
    assert_eq!(
        run_worker(&service, Trigger::Manual)
            .expect("published")
            .run,
        CheckRun::Denied(Denial::ClockUnavailable)
    );

    // The manual cooldown, with a finished result before it.
    let rig = rig_on();
    rig.transport.push_release("v0.17.5");
    let first = run_worker(&rig.service, Trigger::Manual).expect("first");
    assert!(matches!(first.run, CheckRun::Done(_)));
    rig.clock.advance(5);
    let second = run_worker(&rig.service, Trigger::Manual).expect("second");
    assert_eq!(second.run, CheckRun::Denied(Denial::ManualCooldown));
    assert!(second.seq > first.seq);

    // A failure class and a failed record write still resolve as Done: the
    // in-memory answer is shown even if it could not be saved.
    let rig = rig_on();
    rig.transport
        .push(Err(TransportError::Failed(FailureClass::TlsFailure)));
    let CheckRun::Done(report) = run_worker(&rig.service, Trigger::Manual)
        .expect("published")
        .run
    else {
        panic!("a classified failure is a finished check");
    };
    assert_eq!(report.result, Err(FailureClass::TlsFailure));
}

#[test]
fn a_revoked_manual_attempt_resolves_as_dropped_not_as_a_notice() {
    let rig = Rig::new(false, RUNNING);
    rig.service.set_window_vote(1, false);
    let service = Arc::clone(&rig.service);
    rig.service
        .set_hook(Stage::AfterReserve, move || service.revoke());
    rig.transport.push_release("v0.18.0");
    let published = run_worker(&rig.service, Trigger::Manual).expect("resolves");
    assert_eq!(published.run, CheckRun::Dropped);
    assert_eq!(rig.transport.connections.load(Ordering::SeqCst), 0);
}

#[test]
fn automatic_denials_are_silent_and_never_overwrite_an_unread_manual_result() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    let manual_done = run_worker(&rig.service, Trigger::Manual).expect("manual");
    assert!(matches!(manual_done.run, CheckRun::Done(_)));
    // The cap denies this automatic attempt; nothing is published.
    assert_eq!(run_worker(&rig.service, Trigger::Auto), None);
    assert_eq!(rig.service.completion(), Some(manual_done.clone()));
    // A state-folder problem for an automatic attempt is also silent.
    rig.clock.advance(2 * 86_400);
    let store = rig.store();
    store.set_fail_point(FailPoint::Lock);
    let service = Arc::new(UpdateService::new(
        store,
        rig.transport.clone(),
        rig.clock.clone(),
        Arc::new(|| true),
        Some(RUNNING),
    ));
    service.set_window_vote(1, true);
    assert_eq!(run_worker(&service, Trigger::Auto), None);
    assert_eq!(service.completion(), None);
}

#[test]
fn completions_are_numbered_and_spawn_reports_why_it_refused() {
    let rig = rig_on();
    rig.transport.push_release("v0.17.5");
    let first = run_worker(&rig.service, Trigger::Manual).expect("first");
    rig.clock.advance(100);
    rig.transport.push_release("v0.17.5");
    let second = run_worker(&rig.service, Trigger::Manual).expect("second");
    assert_eq!(second.seq, first.seq + 1);

    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    rig.clock.advance(100);
    rig.service.set_hook(Stage::AfterReserve, move || {
        let _ = entered_tx.lock().expect("tx").send(());
        let _ = release_rx
            .lock()
            .expect("rx")
            .recv_timeout(Duration::from_secs(20));
    });
    rig.transport.push_release("v0.17.5");
    let (done_tx, done_rx) = mpsc::channel();
    rig.service
        .spawn_manual(manual(), move || {
            let _ = done_tx.send(());
        })
        .expect("starts");
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("parked");
    assert!(rig.service.is_checking());
    assert_eq!(
        rig.service.spawn_manual(manual(), || {}),
        Err(SpawnRefused::AlreadyRunning)
    );
    release_tx.send(()).expect("release");
    done_rx.recv_timeout(Duration::from_secs(10)).expect("done");
    assert!(!rig.service.is_checking());
}

#[test]
fn a_spawned_manual_attempt_cannot_outlive_a_revoke_before_dispatch() {
    let rig = rig_on();
    rig.service.set_window_vote(2, false);
    rig.service.wait_for_clear_for_test();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let resume_rx = Mutex::new(resume_rx);
    rig.service.set_hook(Stage::BeforeCheck, move || {
        entered_tx.send(()).expect("entered");
        resume_rx
            .lock()
            .expect("receiver")
            .recv_timeout(Duration::from_secs(30))
            .expect("resume");
    });
    let (done_tx, done_rx) = mpsc::channel();
    rig.service
        .spawn_manual(manual(), move || {
            let _ = done_tx.send(());
        })
        .expect("spawn");
    entered_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("parked");
    rig.service.set_window_vote(1, false);
    rig.service.set_window_vote(1, true);
    rig.service.wait_for_clear_for_test();
    resume_tx.send(()).expect("resume");
    done_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("finished");
    assert_eq!(
        rig.service.completion().expect("completion").run,
        CheckRun::Dropped
    );
    assert_eq!(rig.transport.connections.load(Ordering::SeqCst), 0);
    let state = rig.state();
    assert_eq!(state.last_attempt, 0);
    assert_eq!(state.last_manual, 0);
    assert_eq!(state.latest, None);
}

// ----- a request that ends without a recorded result frees its slot marker -----

fn assert_marker_released(rig: &Rig, what: &str) {
    assert_eq!(
        rig.state().in_flight_until,
        0,
        "{what}: the in-flight marker is released"
    );
    // The schedule slot stays spent: the attempt time is still recorded.
    assert_eq!(rig.state().last_attempt, T0, "{what}");
}

#[test]
fn a_start_the_gate_refuses_does_not_block_the_next_check() {
    let rig = rig_on();
    let service = Arc::clone(&rig.service);
    rig.service.set_hook(Stage::AfterReserve, move || {
        service.set_window_vote(1, false);
    });
    assert_eq!(rig.service.check_auto(), CheckRun::Dropped);
    assert_eq!(rig.transport.connections.load(Ordering::SeqCst), 0);
    assert_marker_released(&rig, "refused at connect");
    rig.service.wait_for_clear_for_test();
    rig.transport.push_release("v0.18.0");
    assert!(
        matches!(rig.service.check_manual(manual()), CheckRun::Done(_)),
        "a manual check is not told one is in flight"
    );
}

#[test]
fn a_revoke_while_the_request_runs_does_not_block_the_next_check() {
    let rig = rig_on();
    let service = Arc::clone(&rig.service);
    rig.transport.on_during_request(move || {
        service.set_window_vote(1, false);
    });
    rig.transport.push_release("v0.18.0");
    assert_eq!(rig.service.check_auto(), CheckRun::Dropped);
    assert_marker_released(&rig, "revoked in flight");
}

#[test]
fn a_result_rejected_for_a_stale_epoch_releases_its_marker() {
    let rig = rig_on();
    let store = rig.store();
    rig.service.set_hook(Stage::BeforeRecord, move || {
        let _ = crate::update::schedule::clear_cache(
            &store,
            crate::update::schedule::ClearReason::Revoked,
        );
    });
    rig.transport.push_release("v0.18.0");
    assert_eq!(rig.service.check_auto(), CheckRun::Dropped);
    assert_marker_released(&rig, "stale epoch");
}

#[test]
fn a_result_that_cannot_be_written_still_releases_its_marker() {
    // The result write fails once, inside the record transaction. The
    // in-memory result is still reported, and the marker is released like
    // every other request that ends without a recorded result.
    let rig = rig_on();
    let service = Arc::downgrade(&rig.service);
    rig.service.set_hook(Stage::InsideRecord, move || {
        if let Some(service) = service.upgrade() {
            service.set_fail_point_once_for_test(FailPoint::Save);
        }
    });
    rig.transport.push_release("v0.18.0");
    assert!(
        matches!(rig.service.check_auto(), CheckRun::Done(_)),
        "the result is still reported"
    );
    assert_eq!(rig.state().latest, None, "nothing was recorded");
    assert_marker_released(&rig, "record failed");
}

#[test]
fn settling_leaves_a_later_reservations_marker_alone() {
    use crate::update::schedule;
    let rig = rig_on();
    let store = rig.store();
    let first = schedule::reserve(&store, Trigger::Auto, T0, &|| true).expect("reserve");
    // The first marker lapses and a second reservation writes its own.
    let second =
        schedule::reserve(&store, Trigger::Manual, T0 + 60, &|| true).expect("second reserve");
    assert_ne!(first.marker, second.marker);
    assert_eq!(schedule::settle(&store, &first), Ok(false));
    assert_eq!(rig.state().in_flight_until, second.marker);
    assert_eq!(schedule::settle(&store, &second), Ok(true));
    assert_eq!(rig.state().in_flight_until, 0);
}
