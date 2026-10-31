// SPDX-License-Identifier: GPL-3.0-only
//! Egress, revocation, and accounting through the whole service.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Rig, T0};
use crate::update::outcome::{Denial, FailureClass};
#[cfg(feature = "update-check")]
use crate::update::outcome::{ReleaseOutcome, Trigger};
#[cfg(feature = "update-check")]
use crate::update::policy::DAY;
#[cfg(feature = "update-check")]
use crate::update::service::SpawnRefused;
use crate::update::service::{CheckRun, StateWrite, UpdateService};
use crate::update::state::{FailPoint, NoticeState};
#[cfg(feature = "update-check")]
use crate::update::transport::RawResponse;
use crate::update::transport::TransportError;
use crate::update::version::Version;

const RUNNING: Version = Version::new(0, 17, 5);

fn manual() -> crate::update::gate::ManualRequest {
    crate::update::gate::ManualRequest::user_initiated()
}

fn done(run: CheckRun) -> crate::update::service::CheckReport {
    match run {
        CheckRun::Done(report) => report,
        other => panic!("expected a finished check, got {other:?}"),
    }
}

/// A rig whose single window has voted on, so automatic checks are allowed.
fn rig_on() -> Rig {
    let rig = Rig::new(true, RUNNING);
    rig.service.set_window_vote(1, true);
    rig
}

#[test]
fn nothing_touches_the_transport_until_a_check_is_requested_and_allowed() {
    let rig = Rig::new(false, RUNNING);
    // Construction, votes, reads, and local state operations are all silent.
    rig.service.set_window_vote(1, false);
    rig.service.set_window_vote(2, false);
    rig.service.remove_window_vote(2);
    let _ = rig.service.cached_newer();
    let _ = rig.service.peek_state();
    let _ = rig.service.next_auto_at();
    // (State writes are user actions or startup helpers; they are not part of
    // this silence check and run only when asked.)
    // An automatic check with every window off never reaches the network.
    assert_eq!(rig.service.check_auto(), CheckRun::Denied(Denial::Disabled));
    assert_eq!(rig.transport.calls.load(Ordering::SeqCst), 0);
    assert_eq!(rig.transport.connections.load(Ordering::SeqCst), 0);
}

#[test]
fn a_stale_in_memory_vote_cannot_start_a_request_after_the_disk_value_changed() {
    let rig = rig_on();
    rig.enabled.store(false, Ordering::SeqCst);
    assert_eq!(rig.service.check_auto(), CheckRun::Denied(Denial::Disabled));
    assert_eq!(rig.transport.calls.load(Ordering::SeqCst), 0);
    assert!(
        !rig.dir.path().join("state/update-state").exists(),
        "no reservation was written"
    );
}

#[test]
fn every_state_failure_means_no_request_for_both_kinds() {
    for point in [FailPoint::Lock, FailPoint::Load, FailPoint::Save] {
        let rig = rig_on();
        // The rig's service owns its store; build the failure through a second
        // store handle pointing at the same folder is not possible, so use a
        // dedicated service with the fail point set.
        let store = rig.store();
        store.set_fail_point(point);
        let service = Arc::new(UpdateService::new(
            store,
            rig.transport.clone(),
            rig.clock.clone(),
            Arc::new(|| true),
            Some(RUNNING),
        ));
        service.set_window_vote(1, true);
        assert_eq!(
            service.check_auto(),
            CheckRun::Denied(Denial::StateUnavailable),
            "{point:?}"
        );
        assert_eq!(
            service.check_manual(manual()),
            CheckRun::Denied(Denial::StateUnavailable)
        );
        assert_eq!(rig.transport.calls.load(Ordering::SeqCst), 0, "{point:?}");
    }
}

#[test]
fn an_unreadable_clock_denies_the_check() {
    let rig = Rig::new(true, RUNNING);
    let service = Arc::new(UpdateService::new(
        rig.store(),
        rig.transport.clone(),
        Arc::new(super::BrokenClock),
        Arc::new(|| true),
        Some(RUNNING),
    ));
    service.set_window_vote(1, true);
    assert_eq!(
        service.check_auto(),
        CheckRun::Denied(Denial::ClockUnavailable)
    );
    assert_eq!(
        service.check_manual(manual()),
        CheckRun::Denied(Denial::ClockUnavailable)
    );
    assert_eq!(rig.transport.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_denied_reservation_and_a_manual_cooldown_never_reach_the_transport() {
    let rig = rig_on();
    rig.transport.push_release("v0.17.5");
    done(rig.service.check_auto());
    assert_eq!(rig.transport.calls.load(Ordering::SeqCst), 1);
    // Inside the daily cap.
    rig.clock.advance(60);
    assert!(matches!(
        rig.service.check_auto(),
        CheckRun::Denied(Denial::NotDue { .. })
    ));
    // A manual check goes through once, then hits its cooldown.
    rig.transport.push_release("v0.17.5");
    done(rig.service.check_manual(manual()));
    rig.clock.advance(11);
    assert_eq!(
        rig.service.check_manual(manual()),
        CheckRun::Denied(Denial::ManualCooldown)
    );
    assert_eq!(rig.transport.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_revoke_between_reservation_and_start_means_zero_connections() {
    // The paused worker: it holds a valid permit and a written reservation, the
    // user turns checks off, then the worker resumes.
    for variant in [
        "window off",
        "explicit revoke",
        "window closed",
        "second window off",
    ] {
        let rig = rig_on();
        rig.service.set_window_vote(2, true);
        let service = Arc::clone(&rig.service);
        let variant_name = variant;
        rig.service.set_after_reserve(move || match variant_name {
            "window off" => service.set_window_vote(1, false),
            "explicit revoke" => service.revoke(),
            "window closed" => {
                service.remove_window_vote(1);
                service.remove_window_vote(2);
            }
            _ => service.set_window_vote(2, false),
        });
        rig.transport.push_release("v0.18.0");
        let run = rig.service.check_auto();
        assert_eq!(run, CheckRun::Dropped, "{variant}");
        assert_eq!(
            rig.transport.connections.load(Ordering::SeqCst),
            0,
            "{variant}"
        );
        let state = rig.state();
        assert_eq!(state.failures, 0, "{variant}: no result was recorded");
        assert_eq!(state.latest, None, "{variant}");
        assert!(rig.service.last_report().is_none(), "{variant}");
    }
}

#[test]
fn a_request_already_started_may_finish_but_its_result_is_void() {
    let rig = rig_on();
    let service = Arc::clone(&rig.service);
    rig.transport
        .on_during_request(move || service.set_window_vote(1, false));
    rig.transport.push_release("v0.18.0");
    assert_eq!(rig.service.check_auto(), CheckRun::Dropped);
    assert_eq!(
        rig.transport.connections.load(Ordering::SeqCst),
        1,
        "it had started"
    );
    let state = rig.state();
    assert_eq!(
        (state.latest, state.latest_checked, state.failures),
        (None, 0, 0)
    );
    assert!(rig.service.last_report().is_none());
    // The reservation stays spent: no retry within the cap.
    rig.service.set_window_vote(1, true);
    assert!(matches!(
        rig.service.check_auto(),
        CheckRun::Denied(Denial::InFlight | Denial::NotDue { .. })
    ));
}

#[test]
fn the_ui_thread_never_blocks_while_a_worker_is_stuck_in_reservation_or_the_network() {
    for stage in ["reservation hook", "network"] {
        let rig = rig_on();
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let entered_tx = Mutex::new(entered_tx);
        let hook = {
            let release = Arc::clone(&release_rx);
            move || {
                let _ = entered_tx.lock().expect("entered").send(());
                let _ = release
                    .lock()
                    .expect("release")
                    .recv_timeout(Duration::from_secs(20));
            }
        };
        if stage == "network" {
            rig.transport.on_during_request(hook);
        } else {
            rig.service.set_after_reserve(hook);
        }
        rig.transport.push_release("v0.18.0");
        let finished = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&finished);
        rig.service
            .spawn_auto(move || flag.store(true, Ordering::SeqCst))
            .expect("worker starts");
        entered_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("worker reached the hook");

        // With the worker parked, the UI-thread operations return promptly.
        let service = Arc::clone(&rig.service);
        let (ui_tx, ui_rx) = mpsc::channel();
        std::thread::spawn(move || {
            service.set_window_vote(1, true);
            service.set_window_vote(1, false);
            service.revoke();
            service.set_window_vote(1, true);
            let _ = service.last_report();
            let _ = ui_tx.send(());
        });
        ui_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("the UI-side operations blocked on the worker at {stage}"));

        release_tx.send(()).expect("release");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !finished.load(Ordering::SeqCst) {
            assert!(
                std::time::Instant::now() < deadline,
                "worker never finished"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
#[cfg(feature = "update-check")]
fn a_successful_check_records_the_result_and_reports_a_newer_version() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    let report = done(rig.service.check_auto());
    assert_eq!(report.trigger, Trigger::Auto);
    assert_eq!(
        report.result,
        Ok(ReleaseOutcome::Stable(Version::new(0, 18, 0)))
    );
    assert_eq!(report.newer, Some(Version::new(0, 18, 0)));
    assert_eq!(
        rig.service.last_report(),
        None,
        "only spawned checks keep a report"
    );
    let state = rig.state();
    assert_eq!(state.latest, Some(Version::new(0, 18, 0)));
    assert_eq!(state.latest_checked, T0);
    assert_eq!((state.failures, state.in_flight_until), (0, 0));
    assert_eq!(rig.service.cached_newer(), Some(Version::new(0, 18, 0)));
    assert_eq!(rig.service.next_auto_at(), Some(T0 + DAY));
}

#[test]
#[cfg(feature = "update-check")]
fn equal_older_draft_and_prerelease_results_offer_nothing() {
    for tag in ["v0.17.5", "v0.17.4", "v0.1.0"] {
        let rig = rig_on();
        rig.transport.push_release(tag);
        assert_eq!(done(rig.service.check_auto()).newer, None, "{tag}");
        assert_eq!(rig.service.cached_newer(), None, "{tag}");
    }
    let rig = rig_on();
    rig.transport.push(Ok(RawResponse {
        status: 200,
        body: br#"{"tag_name":"v9.9.9","draft":true,"prerelease":false,"html_url":"x"}"#.to_vec(),
    }));
    let report = done(rig.service.check_auto());
    assert_eq!(report.result, Ok(ReleaseOutcome::NotOffered));
    assert_eq!(report.newer, None);
}

#[test]
#[cfg(feature = "update-check")]
fn failures_follow_the_ladder_and_a_success_resets_it() {
    let rig = rig_on();
    for step in 1..=5u32 {
        rig.transport
            .push(Err(TransportError::Failed(FailureClass::Offline)));
        let report = done(rig.service.check_auto());
        assert_eq!(report.result, Err(FailureClass::Offline));
        assert_eq!(rig.state().failures, step);
        let due = rig.service.next_auto_at().expect("due");
        let days = match step {
            1 => 1,
            2 => 2,
            3 => 4,
            _ => 7,
        };
        assert_eq!(
            due,
            rig.clock.0.load(Ordering::SeqCst) + days * DAY,
            "after failure {step}"
        );
        // Early polls are denied; at the deadline the next attempt is allowed.
        rig.clock.set(due - 1);
        assert!(matches!(
            rig.service.check_auto(),
            CheckRun::Denied(Denial::NotDue { .. })
        ));
        rig.clock.set(due);
    }
    rig.transport.push_release("v0.17.5");
    done(rig.service.check_auto());
    assert_eq!(rig.state().failures, 0);
}

#[test]
#[cfg(feature = "update-check")]
fn hostile_responses_count_exactly_one_failure_and_never_corrupt_the_state() {
    let long_tag = format!(
        "{{\"tag_name\":\"{}\",\"draft\":false,\"prerelease\":false,\"html_url\":\"x\"}}",
        "v".repeat(60_000)
    );
    let cases: Vec<(&str, u16, Vec<u8>, FailureClass)> = vec![
        ("malformed", 200, b"{".to_vec(), FailureClass::Malformed),
        ("html", 200, b"<html>captive portal</html>".to_vec(), FailureClass::Malformed),
        ("huge tag", 200, long_tag.into_bytes(), FailureClass::Malformed),
        ("rate limited", 403, Vec::new(), FailureClass::RateLimited),
        ("too many requests", 429, Vec::new(), FailureClass::RateLimited),
        ("redirect", 302, Vec::new(), FailureClass::Redirected),
        ("not found", 404, Vec::new(), FailureClass::NoRelease),
        ("server error", 503, Vec::new(), FailureClass::UnexpectedStatus),
        (
            "foreign url",
            200,
            br#"{"tag_name":"v9.9.9","draft":false,"prerelease":false,"html_url":"https://evil.example/x"}"#.to_vec(),
            FailureClass::UrlMismatch,
        ),
        (
            "prerelease tag",
            200,
            br#"{"tag_name":"v9.9.9-rc1","draft":false,"prerelease":false,"html_url":"x"}"#.to_vec(),
            FailureClass::NotStable,
        ),
    ];
    for (name, status, body, class) in cases {
        let rig = rig_on();
        rig.transport.push(Ok(RawResponse { status, body }));
        let report = done(rig.service.check_auto());
        assert_eq!(report.result, Err(class), "{name}");
        assert_eq!(report.newer, None, "{name}");
        let loaded = rig.store().peek().expect("peek");
        assert!(loaded.well_formed, "{name}");
        assert_eq!(loaded.state.failures, 1, "{name}");
        assert_eq!(loaded.state.latest, None, "{name}");
    }
}

#[test]
#[cfg(feature = "update-check")]
fn manual_checks_work_with_automatic_checks_off_and_persist_only_the_manual_slot() {
    let rig = Rig::new(false, RUNNING);
    rig.transport.push_release("v0.18.0");
    let report = done(rig.service.check_manual(manual()));
    assert_eq!(report.trigger, Trigger::Manual);
    assert_eq!(
        report.newer,
        Some(Version::new(0, 18, 0)),
        "the result is returned in memory"
    );
    let state = rig.state();
    assert_eq!(state.last_manual, T0);
    assert_eq!(
        (
            state.last_attempt,
            state.latest,
            state.latest_checked,
            state.failures
        ),
        (0, None, 0, 0)
    );
    assert_eq!(
        rig.service.cached_newer(),
        None,
        "nothing is cached for the banner"
    );
}

#[test]
fn a_manual_failure_while_offline_cannot_push_the_automatic_schedule_out() {
    let rig = rig_on();
    rig.transport.push_release("v0.17.5");
    done(rig.service.check_auto());
    let before = rig.state();
    rig.clock.advance(60);
    rig.transport
        .push(Err(TransportError::Failed(FailureClass::Offline)));
    let report = done(rig.service.check_manual(manual()));
    assert_eq!(report.result, Err(FailureClass::Offline));
    let after = rig.state();
    assert_eq!(
        (after.last_attempt, after.failures),
        (before.last_attempt, before.failures)
    );
    assert_eq!(after.last_manual, T0 + 60);
}

#[test]
#[cfg(feature = "update-check")]
fn a_manual_success_with_checks_on_counts_as_the_days_check() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    done(rig.service.check_manual(manual()));
    let state = rig.state();
    assert_eq!(
        (state.last_attempt, state.latest),
        (T0, Some(Version::new(0, 18, 0)))
    );
    assert!(matches!(
        rig.service.check_auto(),
        CheckRun::Denied(Denial::NotDue { .. })
    ));
}

#[test]
#[cfg(feature = "update-check")]
fn spawned_checks_are_single_flight_report_once_and_call_back() {
    let rig = rig_on();
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let entered_tx = Mutex::new(entered_tx);
    rig.transport.on_during_request(move || {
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
        .expect("worker starts");
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("in the request");
    assert_eq!(
        rig.service.spawn_auto(|| {}),
        Err(SpawnRefused::AlreadyRunning),
        "a second worker is refused"
    );
    assert_eq!(
        rig.service.spawn_manual(manual(), || {}),
        Err(SpawnRefused::AlreadyRunning),
        "so is a manual one"
    );
    assert!(rig.service.is_checking());
    release_tx.send(()).expect("release");
    done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("callback");
    let report = rig.service.last_report().expect("report kept");
    assert_eq!(report.newer, Some(Version::new(0, 18, 0)));
    // The flag is clear again: a later (denied by the cap) attempt still starts a worker.
    let (again_tx, again_rx) = mpsc::channel();
    rig.service
        .spawn_auto(move || {
            let _ = again_tx.send(());
        })
        .expect("worker starts again");
    again_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("second callback");
}

#[test]
fn the_user_actions_persist_through_the_service() {
    let rig = Rig::new(false, RUNNING);
    for write in [
        StateWrite::Notice(NoticeState::Shown),
        StateWrite::Skip(Version::new(0, 18, 0)),
        StateWrite::Notified(Version::new(0, 18, 1)),
        StateWrite::Notified(Version::new(0, 18, 0)),
        StateWrite::RepairClock,
    ] {
        rig.service.apply_write(write).expect("write");
    }
    let state = rig.state();
    assert_eq!(state.notice, Some(NoticeState::Shown));
    assert_eq!(state.skipped, Some(Version::new(0, 18, 0)));
    assert_eq!(state.notified, Some(Version::new(0, 18, 1)));
}

#[test]
fn state_writes_run_on_a_worker_and_report_their_outcome() {
    let rig = Rig::new(false, RUNNING);
    assert_eq!(rig.service.last_write(), None);
    rig.service
        .spawn_write(StateWrite::Notice(NoticeState::Shown))
        .expect("starts");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let done = loop {
        if let Some(done) = rig.service.last_write() {
            break done;
        }
        assert!(std::time::Instant::now() < deadline, "write never finished");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(done.ok);
    assert_eq!(done.write, StateWrite::Notice(NoticeState::Shown));
    assert_eq!(rig.state().notice, Some(NoticeState::Shown));

    // A failing write is reported, not swallowed.
    let store = rig.store();
    store.set_fail_point(FailPoint::Save);
    let failing = Arc::new(UpdateService::new(
        store,
        rig.transport.clone(),
        rig.clock.clone(),
        Arc::new(|| false),
        Some(RUNNING),
    ));
    failing
        .spawn_write(StateWrite::Notice(NoticeState::Declined))
        .expect("starts");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let done = loop {
        if let Some(done) = failing.last_write() {
            break done;
        }
        assert!(std::time::Instant::now() < deadline, "write never finished");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(!done.ok);
}

#[test]
fn two_writes_finishing_before_the_ui_looks_are_both_collected() {
    let rig = Rig::new(false, RUNNING);
    for write in [
        StateWrite::Notice(NoticeState::Shown),
        StateWrite::Notified(Version::new(0, 18, 0)),
        StateWrite::RepairClock,
    ] {
        rig.service.spawn_write(write).expect("starts");
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let seen = loop {
        let seen = rig.service.writes_since(0);
        if seen.len() == 3 {
            break seen;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "writes never finished"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut kinds: Vec<StateWrite> = seen.iter().map(|done| done.write).collect();
    kinds.sort_by_key(|write| format!("{write:?}"));
    assert_eq!(kinds.len(), 3);
    assert!(
        seen.windows(2).all(|pair| pair[0].seq < pair[1].seq),
        "oldest first"
    );
    let after = seen.first().map_or(0, |done| done.seq);
    assert_eq!(rig.service.writes_since(after).len(), 2);
    assert!(seen.iter().all(|done| done.ok));
    assert_eq!(rig.state().notice, Some(NoticeState::Shown));
}

#[test]
fn the_banner_is_claimed_once_per_version_per_process() {
    let rig = Rig::new(false, RUNNING);
    let v = Version::new(0, 18, 0);
    assert!(rig.service.claim_banner(v));
    assert!(!rig.service.claim_banner(v), "second window");
    assert!(
        !rig.service.claim_banner(Version::new(0, 17, 9)),
        "older never wins"
    );
    assert!(rig.service.claim_banner(Version::new(0, 18, 1)));
    rig.service.release_banner();
    assert!(
        rig.service.claim_banner(v),
        "a manual result shows it again"
    );
}

#[test]
#[cfg(feature = "update-check")]
fn a_running_build_that_caught_up_clears_the_held_result() {
    let rig = rig_on();
    rig.transport.push_release("v0.18.0");
    done(rig.service.check_auto());
    assert_eq!(rig.service.cached_newer(), Some(Version::new(0, 18, 0)));
    let upgraded = Arc::new(UpdateService::new(
        rig.store(),
        rig.transport.clone(),
        rig.clock.clone(),
        Arc::new(|| true),
        Some(Version::new(0, 18, 0)),
    ));
    upgraded.set_window_vote(1, true);
    assert_eq!(upgraded.cached_newer(), None);
}
