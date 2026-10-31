// SPDX-License-Identifier: GPL-3.0-only
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::test_dirs::ScratchDir;
use crate::update::outcome::{Denial, FailureClass, Trigger};
use crate::update::policy::{DAY, IN_FLIGHT_SECS};
use crate::update::schedule::{record, repair_clock, reserve, transact};
use crate::update::state::{FailPoint, NoticeState, StateStore, UpdateState};
use crate::update::version::Version;

const NOW: u64 = 1_800_000_000;

fn store(dir: &ScratchDir) -> StateStore {
    StateStore::new(dir.path().join("state")).with_lock_budget(3, Duration::from_millis(10))
}

fn on() -> bool {
    true
}

fn off() -> bool {
    false
}

#[test]
fn an_eligible_automatic_request_writes_its_reservation_first() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    let reservation = reserve(&store, Trigger::Auto, NOW, &on).expect("reserve");
    assert!(reservation.auto_on);
    let state = store.peek().expect("peek").state;
    assert_eq!(state.last_attempt, NOW);
    assert_eq!(state.in_flight_until, NOW + IN_FLIGHT_SECS);
    // A second reservation in the same window is refused.
    assert_eq!(
        reserve(&store, Trigger::Auto, NOW + 1, &on),
        Err(Denial::InFlight)
    );
    assert_eq!(
        reserve(&store, Trigger::Manual, NOW + 1, &on),
        Err(Denial::InFlight)
    );
    // After the marker expires the daily cap still holds.
    assert_eq!(
        reserve(&store, Trigger::Auto, NOW + IN_FLIGHT_SECS, &on),
        Err(Denial::NotDue { next_at: NOW + DAY })
    );
}

#[test]
fn the_setting_is_re_resolved_inside_the_lock() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    assert_eq!(
        reserve(&store, Trigger::Auto, NOW, &off),
        Err(Denial::Disabled)
    );
    assert!(
        !dir.path().join("state/update-state").exists(),
        "a refused request writes no reservation"
    );
}

#[test]
fn a_manual_request_with_checks_off_writes_only_the_manual_slot() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    let reservation =
        reserve(&store, Trigger::Manual, NOW, &off).expect("manual works with checks off");
    assert!(!reservation.auto_on);
    let state = store.peek().expect("peek").state;
    assert_eq!(
        state,
        UpdateState {
            last_manual: NOW,
            in_flight_until: NOW + IN_FLIGHT_SECS,
            ..UpdateState::default()
        }
    );
}

#[test]
fn every_state_failure_denies_the_request_closed() {
    for point in [FailPoint::Lock, FailPoint::Load, FailPoint::Save] {
        for trigger in [Trigger::Auto, Trigger::Manual] {
            let dir = ScratchDir::new("ousc");
            let store = store(&dir);
            store.set_fail_point(point);
            assert_eq!(
                reserve(&store, trigger, NOW, &on),
                Err(Denial::StateUnavailable),
                "{point:?} {trigger:?}"
            );
        }
    }
}

#[test]
fn a_corrupt_file_is_rewritten_by_the_first_reservation() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    std::fs::create_dir_all(dir.path().join("state")).expect("mkdir");
    std::fs::write(dir.path().join("state/update-state"), b"\xff\xfe garbage").expect("write");
    reserve(&store, Trigger::Auto, NOW, &on).expect("corrupt means defaults, then reserve");
    let loaded = store.peek().expect("peek");
    assert!(
        loaded.well_formed,
        "the reservation write replaced the corrupt file"
    );
    assert_eq!(loaded.state.last_attempt, NOW);
}

#[test]
fn a_clock_rollback_is_repaired_and_persisted_even_when_nothing_is_due() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    transact(&store, |state| {
        state.last_attempt = NOW + 2 * DAY;
        state.in_flight_until = NOW + 2 * DAY;
    })
    .expect("seed");
    // Not due: repaired to NOW, so the deadline is NOW + one day, and the
    // repair is on disk.
    assert_eq!(
        reserve(&store, Trigger::Auto, NOW, &on),
        Err(Denial::NotDue { next_at: NOW + DAY })
    );
    let state = store.peek().expect("peek").state;
    assert_eq!(state.last_attempt, NOW);
    assert_eq!(state.in_flight_until, NOW);
    assert_eq!(
        reserve(&store, Trigger::Auto, NOW + 5, &on),
        Err(Denial::NotDue { next_at: NOW + DAY })
    );
}

#[test]
fn the_repair_probe_fixes_the_file_without_a_request() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    assert_eq!(repair_clock(&store, NOW), Ok(false));
    transact(&store, |state| state.last_attempt = NOW + 30 * DAY).expect("seed");
    assert_eq!(repair_clock(&store, NOW), Ok(true));
    assert_eq!(store.peek().expect("peek").state.last_attempt, NOW);
    assert_eq!(repair_clock(&store, NOW), Ok(false), "once");
}

#[test]
fn recording_applies_the_policy_in_a_second_transaction() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    let reservation = reserve(&store, Trigger::Auto, NOW, &on).expect("reserve");
    let found = Version::new(0, 18, 0);
    assert_eq!(
        record(&store, &reservation, &Ok(Some(found)), NOW + 3, &|| true),
        Ok(true)
    );
    let state = store.peek().expect("peek").state;
    assert_eq!(state.latest, Some(found));
    assert_eq!(state.latest_checked, NOW + 3);
    assert_eq!(state.in_flight_until, 0);
    assert_eq!(state.failures, 0);

    // A failed record write leaves the reservation in place: nothing is lost.
    let reservation = reserve(&store, Trigger::Auto, NOW + DAY, &on).expect("next day");
    store.set_fail_point(FailPoint::Save);
    assert!(
        record(
            &store,
            &reservation,
            &Err(FailureClass::Offline),
            NOW + DAY + 1,
            &|| true
        )
        .is_err()
    );
    store.set_fail_point(FailPoint::None);
    let state = store.peek().expect("peek").state;
    assert_eq!(state.failures, 0, "the failure was not recorded");
    assert_eq!(state.last_attempt, NOW + DAY, "but the slot stays spent");
}

#[test]
fn a_rejected_result_leaves_the_reservation_exactly_as_it_was() {
    let dir = ScratchDir::new("ousr");
    let store = store(&dir);
    let reservation = reserve(&store, Trigger::Auto, NOW, &on).expect("reserve");
    let before = store.peek().expect("peek").state;
    let asked = std::cell::Cell::new(0u32);
    let reject = || {
        asked.set(asked.get() + 1);
        false
    };
    assert_eq!(
        record(
            &store,
            &reservation,
            &Ok(Some(Version::new(0, 18, 0))),
            NOW + 3,
            &reject
        ),
        Ok(false)
    );
    assert_eq!(asked.get(), 1, "acceptance is decided exactly once");
    assert_eq!(store.peek().expect("peek").state, before);
    assert_eq!(
        before.in_flight_until,
        NOW + 10,
        "the reservation stays spent"
    );
}

#[test]
fn small_user_actions_are_locked_read_modify_writes() {
    let dir = ScratchDir::new("ousc");
    let store = store(&dir);
    transact(&store, |s| s.notice = Some(NoticeState::Shown)).expect("notice");
    transact(&store, |s| s.skipped = Some(Version::new(0, 18, 0))).expect("skip");
    let state = store.peek().expect("peek").state;
    assert_eq!(state.notice, Some(NoticeState::Shown));
    assert_eq!(state.skipped, Some(Version::new(0, 18, 0)));
}

/// Child half of the cross-process race. Runs only when the parent test sets
/// the folder; otherwise it passes without doing anything.
#[test]
fn race_child_reserves_when_told() {
    let Some(dir) = std::env::var_os("ODYTTY_UPDATE_RACE_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let go = dir.join("go");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !go.exists() {
        assert!(Instant::now() < deadline, "parent never said go");
        std::thread::sleep(Duration::from_millis(1));
    }
    let store = StateStore::new(dir.join("state")).with_lock_budget(40, Duration::from_millis(25));
    let kind = std::env::var("ODYTTY_UPDATE_RACE_TRIGGER").unwrap_or_default();
    let trigger = if kind == "manual" {
        Trigger::Manual
    } else {
        Trigger::Auto
    };
    match reserve(&store, trigger, NOW, &on) {
        Ok(_) => println!("RACE-RESULT won"),
        Err(Denial::InFlight) => println!("RACE-RESULT in-flight"),
        Err(other) => println!("RACE-RESULT other {other:?}"),
    }
}

fn run_race(children: usize, trigger: &str) -> (usize, usize, usize) {
    let dir = ScratchDir::new("oura");
    let exe = std::env::current_exe().expect("test executable");
    let mut running = Vec::new();
    for _ in 0..children {
        running.push(
            Command::new(&exe)
                .args([
                    "--exact",
                    "update::tests::schedule::race_child_reserves_when_told",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("ODYTTY_UPDATE_RACE_DIR", dir.path())
                .env("ODYTTY_UPDATE_RACE_TRIGGER", trigger)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn race child"),
        );
    }
    std::thread::sleep(Duration::from_millis(300));
    std::fs::write(dir.path().join("go"), b"go").expect("go");
    let (mut won, mut in_flight, mut other) = (0, 0, 0);
    for child in running {
        let output = child.wait_with_output().expect("child output");
        assert!(output.status.success(), "child failed");
        let text = String::from_utf8_lossy(&output.stdout);
        if text.contains("RACE-RESULT won") {
            won += 1;
        } else if text.contains("RACE-RESULT in-flight") {
            in_flight += 1;
        } else {
            other += 1;
        }
    }
    (won, in_flight, other)
}

#[test]
fn separate_processes_racing_for_one_window_produce_exactly_one_reservation() {
    static ROUNDS: AtomicUsize = AtomicUsize::new(0);
    for trigger in ["auto", "manual"] {
        for _ in 0..4 {
            ROUNDS.fetch_add(1, Ordering::SeqCst);
            let (won, in_flight, other) = run_race(4, trigger);
            assert_eq!((won, in_flight, other), (1, 3, 0), "{trigger}");
        }
    }
    assert_eq!(ROUNDS.load(Ordering::SeqCst), 8);
}
