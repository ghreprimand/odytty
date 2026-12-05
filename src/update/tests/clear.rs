// SPDX-License-Identifier: GPL-3.0-only
//! The durable half of revocation: the ordered cache clear, the cache epoch,
//! and the guarantee that neither re-enabling nor a restart brings back a
//! result that was revoked.

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Rig, T0};
use crate::update::outcome::Trigger;
use crate::update::schedule::{self, ClearReason};
use crate::update::service::{CheckRun, Stage, UpdateService};
use crate::update::state::FailPoint;
use crate::update::version::Version;

const RUNNING: Version = Version::new(0, 17, 5);
const NEWER: Version = Version::new(0, 18, 0);

fn rig_on() -> Rig {
    let rig = Rig::new(true, RUNNING);
    rig.service.set_window_vote(1, true);
    rig
}

/// Park the first thread that reaches `stage` until the returned sender fires.
fn park_at(service: &UpdateService, stage: Stage) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    service.set_hook(stage, move || {
        let _ = entered_tx.lock().expect("tx").send(());
        let _ = release_rx
            .lock()
            .expect("rx")
            .recv_timeout(Duration::from_secs(20));
    });
    (entered_rx, release_tx)
}

fn spawn_auto_signalled(service: &Arc<UpdateService>) -> mpsc::Receiver<()> {
    let (done_tx, done_rx) = mpsc::channel();
    service
        .spawn_auto(move || {
            let _ = done_tx.send(());
        })
        .expect("starts");
    done_rx
}

#[test]
fn a_revoke_advances_the_epoch_and_clears_the_cache_but_keeps_the_schedule() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    rig.service.check_auto();
    let before = rig.state();
    assert_eq!(before.latest, Some(NEWER));
    assert_eq!(before.epoch, 0);

    rig.service.set_window_vote(1, false);
    rig.service.wait_for_clear_for_test();
    let after = rig.state();
    assert_eq!((after.latest, after.latest_checked), (None, 0));
    assert_eq!(after.epoch, 1);
    // The rate limits survive: a revoke is not a way to reset them.
    assert_eq!(after.last_attempt, before.last_attempt);
    assert_eq!(after.failures, before.failures);
    assert_eq!(after.last_manual, before.last_manual);
    assert_eq!(after.in_flight_until, before.in_flight_until);
}

#[test]
fn a_clear_after_a_parked_accepted_write_removes_that_write_without_blocking_the_ui() {
    let rig = rig_on();
    let (entered, release) = park_at(&rig.service, Stage::AfterAccept);
    rig.transport.push_release("v0.18.0");
    let done = spawn_auto_signalled(&rig.service);
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("parked inside the record transaction, state lock held");

    // The UI side revokes and re-enables promptly although the writer is stuck.
    let service = Arc::clone(&rig.service);
    let (ui_tx, ui_rx) = mpsc::channel();
    std::thread::spawn(move || {
        service.set_window_vote(1, false);
        let _ = service.completion();
        let _ = service.cached_newer();
        service.set_window_vote(1, true);
        let _ = ui_tx.send(service.cached_newer());
    });
    let shown = ui_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the UI side did not block on the stuck state write");
    assert_eq!(shown, None, "a pending clear hides the cache");

    // Hold the writer long enough that the clear must wait out a busy lock.
    std::thread::sleep(Duration::from_millis(700));
    release.send(()).expect("release");
    done.recv_timeout(Duration::from_secs(10)).expect("worker");
    // The accepted write finished first and the ordered clear removed it.
    rig.service.wait_for_clear_for_test();
    let state = rig.state();
    assert_eq!(state.latest, None);
    assert_eq!(state.epoch, 1);
    assert_eq!(rig.service.cached_newer(), None);
    assert!(rig.service.last_report().is_none());
}

#[test]
fn a_stale_record_from_another_process_is_rejected_by_the_durable_epoch() {
    let rig = rig_on();
    let (entered, release) = park_at(&rig.service, Stage::BeforeRecord);
    rig.transport.push_release("v0.18.0");
    let done = spawn_auto_signalled(&rig.service);
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("response in hand, record not yet taken");

    // Another process turns checks off and clears. This process's gate never
    // sees a revoke, so only the epoch can reject the late record.
    let other = rig.store();
    assert_eq!(
        schedule::clear_cache(&other, ClearReason::Revoked),
        Ok(true)
    );
    release.send(()).expect("release");
    done.recv_timeout(Duration::from_secs(10)).expect("worker");

    let state = rig.state();
    assert_eq!(state.latest, None, "the stale result did not repopulate");
    assert_eq!(state.epoch, 1);
    assert_eq!(state.in_flight_until, 0, "the marker is released");
    assert_eq!(state.last_attempt, T0, "the slot stays spent");
    assert!(rig.service.last_report().is_none());
    assert_eq!(rig.service.cached_newer(), None);
}

#[test]
fn a_check_after_re_enable_waits_for_the_pending_clear_and_is_then_accepted() {
    let rig = rig_on();
    let (entered, release) = park_at(&rig.service, Stage::BeforeClear);
    rig.service.set_window_vote(1, false);
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("clear worker started");
    rig.service.set_window_vote(1, true);

    rig.transport.push_release("v0.18.0");
    let done = spawn_auto_signalled(&rig.service);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        rig.transport.calls.load(Ordering::SeqCst),
        0,
        "no request while the clear is pending"
    );
    release.send(()).expect("release");
    done.recv_timeout(Duration::from_secs(10)).expect("worker");
    let report = rig.service.last_report().expect("accepted, not dropped");
    assert_eq!(report.newer, Some(NEWER));
    assert_eq!(rig.state().latest, Some(NEWER));
    assert_eq!(rig.service.cached_newer(), Some(NEWER));
}

#[test]
fn a_start_with_checks_off_drops_a_leftover_result_and_creates_nothing_otherwise() {
    // A result left behind (for example by a crash between a revoke and its
    // clear) is removed when a process starts with checks off.
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    rig.service.check_auto();
    assert_eq!(rig.state().latest, Some(NEWER));
    let restarted = Arc::new(UpdateService::new(
        rig.store(),
        rig.transport.clone(),
        rig.clock.clone(),
        Arc::new(|| false),
        Some(RUNNING),
    ));
    restarted.set_window_vote(1, false);
    restarted.wait_for_clear_for_test();
    assert_eq!(rig.state().latest, None);
    restarted.set_window_vote(1, true);
    assert_eq!(restarted.cached_newer(), None, "re-enabling shows nothing");

    // A default-off start with no state folder creates none.
    let fresh = Rig::new(false, RUNNING);
    fresh.service.set_window_vote(1, false);
    fresh.service.wait_for_clear_for_test();
    assert!(!fresh.dir.path().join("state").exists());
}

#[test]
fn a_clear_that_cannot_complete_keeps_the_cache_hidden() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    rig.service.check_auto();
    rig.service.set_fail_point_for_test(FailPoint::Lock);
    rig.service.set_window_vote(1, false);
    rig.service.wait_for_clear_for_test();
    rig.service.set_window_vote(1, true);
    assert_eq!(
        rig.service.cached_newer(),
        None,
        "the stored result could not be removed, so it is not trusted"
    );
}

#[test]
fn a_later_successful_check_ends_the_hiding_a_failed_clear_started() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    rig.service.check_auto();
    rig.service.set_fail_point_for_test(FailPoint::Lock);
    rig.service.set_window_vote(1, false);
    rig.service.wait_for_clear_for_test();
    rig.service.set_fail_point_for_test(FailPoint::None);
    rig.service.set_window_vote(1, true);
    assert_eq!(rig.service.cached_newer(), None, "hidden until replaced");
    // A day later the next automatic check succeeds and replaces the stored
    // result, so the hiding that protected the old one ends.
    rig.clock.advance(2 * 24 * 3600);
    rig.transport.push_release("v0.19.0");
    assert!(matches!(rig.service.check_auto(), CheckRun::Done(_)));
    assert_eq!(
        rig.service.cached_newer(),
        Some(Version::new(0, 19, 0)),
        "the fresh stored result is shown"
    );
}

#[test]
fn a_manual_success_that_leaves_the_cache_alone_does_not_end_the_hiding() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    rig.service.check_auto();
    rig.service.set_fail_point_for_test(FailPoint::Lock);
    rig.service.set_window_vote(1, false);
    rig.service.wait_for_clear_for_test();
    rig.service.set_fail_point_for_test(FailPoint::None);
    // Checks stay off: a manual success does not write the stored result, so
    // the stale one must stay hidden.
    rig.enabled.store(false, Ordering::SeqCst);
    rig.transport.push_release("v0.19.0");
    let _ = rig
        .service
        .check_manual(crate::update::gate::ManualRequest::user_initiated());
    rig.service.set_window_vote(1, true);
    assert_eq!(rig.service.cached_newer(), None);
}

#[test]
fn a_manual_check_with_automatic_checks_off_is_unaffected_by_the_clear() {
    let rig = Rig::new(false, RUNNING);
    rig.service.set_window_vote(1, false);
    rig.transport.push_release("v0.18.0");
    let (done_tx, done_rx) = mpsc::channel();
    rig.service
        .spawn_manual(
            crate::update::gate::ManualRequest::user_initiated(),
            move || {
                let _ = done_tx.send(());
            },
        )
        .expect("starts");
    done_rx.recv_timeout(Duration::from_secs(10)).expect("done");
    let completion = rig.service.completion().expect("resolved");
    assert_eq!(completion.trigger, Trigger::Manual);
    assert!(
        matches!(completion.run, CheckRun::Done(_)),
        "{completion:?}"
    );
    // Nothing is cached for display while automatic checks are off.
    assert_eq!(rig.service.cached_newer(), None);
}

#[test]
fn a_late_recorded_result_cannot_forgive_a_newer_failed_clear() {
    // The result is written, then checks are turned off and the clear that
    // should remove it fails, all before the worker forgives earlier failed
    // clears. The worker must not erase the newer failure, or the stale result
    // would show again once checks are back on.
    let rig = rig_on();
    let service = Arc::downgrade(&rig.service);
    rig.service.set_hook(Stage::BeforeTrustReset, move || {
        let Some(service) = service.upgrade() else {
            return;
        };
        service.set_fail_point_for_test(FailPoint::Load);
        service.revoke();
        service.wait_for_clear_for_test();
        service.set_fail_point_for_test(FailPoint::None);
    });
    rig.transport.push_release("v0.18.0");
    let _ = rig.service.check_auto();
    assert_eq!(
        rig.state().latest,
        Some(Version::new(0, 18, 0)),
        "the result was written and the clear failed to remove it"
    );
    assert_eq!(
        rig.service.cached_newer(),
        None,
        "the failed clear keeps the stale result hidden"
    );
}
