// SPDX-License-Identifier: GPL-3.0-only
use crate::update::outcome::{Denial, FailureClass, Trigger};
use crate::update::policy::{
    CACHE_STALE_SECS, CLOCK_SKEW_SECS, DAY, IN_FLIGHT_SECS, MANUAL_COOLDOWN_SECS,
    apply_reservation, apply_result, cached_newer, decide, next_due, repair, wait_secs,
};
use crate::update::state::UpdateState;
use crate::update::version::Version;

const NOW: u64 = 1_800_000_000;

#[test]
fn the_backoff_ladder_is_pinned_row_by_row() {
    for (failures, days) in [
        (0, 1),
        (1, 1),
        (2, 2),
        (3, 4),
        (4, 7),
        (5, 7),
        (1000, 7),
        (u32::MAX, 7),
    ] {
        assert_eq!(wait_secs(failures), days * DAY, "failures={failures}");
    }
}

#[test]
fn the_first_automatic_check_is_due_and_later_ones_follow_the_ladder() {
    let mut state = UpdateState::default();
    assert_eq!(next_due(&state), 0);
    assert_eq!(decide(Trigger::Auto, true, &state, NOW), Ok(()));

    state.last_attempt = NOW;
    assert_eq!(
        decide(Trigger::Auto, true, &state, NOW + DAY - 1),
        Err(Denial::NotDue { next_at: NOW + DAY })
    );
    assert_eq!(decide(Trigger::Auto, true, &state, NOW + DAY), Ok(()));

    state.failures = 2;
    assert_eq!(
        decide(Trigger::Auto, true, &state, NOW + DAY),
        Err(Denial::NotDue {
            next_at: NOW + 2 * DAY
        })
    );
    state.failures = 9;
    assert_eq!(next_due(&state), NOW + 7 * DAY);
}

#[test]
fn automatic_checks_need_the_setting_but_manual_ones_do_not() {
    let state = UpdateState::default();
    assert_eq!(
        decide(Trigger::Auto, false, &state, NOW),
        Err(Denial::Disabled)
    );
    assert_eq!(decide(Trigger::Manual, false, &state, NOW), Ok(()));
}

#[test]
fn an_in_flight_marker_blocks_both_kinds_until_it_expires() {
    let mut state = UpdateState::default();
    apply_reservation(Trigger::Auto, &mut state, NOW);
    assert_eq!(state.last_attempt, NOW);
    assert_eq!(state.in_flight_until, NOW + IN_FLIGHT_SECS);
    assert_eq!(
        decide(Trigger::Manual, false, &state, NOW + 1),
        Err(Denial::InFlight)
    );
    assert_eq!(
        decide(Trigger::Auto, true, &state, NOW + 1),
        Err(Denial::InFlight)
    );
    // After it expires a manual request is allowed again, an automatic one is not.
    assert_eq!(
        decide(Trigger::Manual, false, &state, NOW + IN_FLIGHT_SECS),
        Ok(())
    );
    assert_eq!(
        decide(Trigger::Auto, true, &state, NOW + IN_FLIGHT_SECS),
        Err(Denial::NotDue { next_at: NOW + DAY })
    );
}

#[test]
fn manual_requests_have_a_short_cooldown_of_their_own() {
    let mut state = UpdateState::default();
    apply_reservation(Trigger::Manual, &mut state, NOW);
    assert_eq!(state.last_manual, NOW);
    assert_eq!(
        state.last_attempt, 0,
        "a manual reservation never touches the automatic slot"
    );
    let expired = NOW + IN_FLIGHT_SECS;
    assert_eq!(
        decide(Trigger::Manual, false, &state, expired),
        Err(Denial::ManualCooldown)
    );
    assert_eq!(
        decide(Trigger::Manual, false, &state, NOW + MANUAL_COOLDOWN_SECS),
        Ok(())
    );
    // Automatic scheduling ignores the manual cooldown entirely.
    assert_eq!(decide(Trigger::Auto, true, &state, expired), Ok(()));
}

fn after(
    trigger: Trigger,
    auto_on: bool,
    result: Result<Option<Version>, FailureClass>,
    before: &UpdateState,
) -> UpdateState {
    let mut state = before.clone();
    state.in_flight_until = NOW + IN_FLIGHT_SECS;
    apply_result(trigger, auto_on, &result, &mut state, NOW + 2);
    state
}

#[test]
fn automatic_results_update_the_cache_and_the_ladder() {
    let start = UpdateState {
        failures: 3,
        last_attempt: NOW,
        ..UpdateState::default()
    };
    let found = Some(Version::new(0, 18, 0));
    let ok = after(Trigger::Auto, true, Ok(found), &start);
    assert_eq!(
        (
            ok.failures,
            ok.latest,
            ok.latest_checked,
            ok.in_flight_until
        ),
        (0, found, NOW + 2, 0)
    );
    let none = after(Trigger::Auto, true, Ok(None), &start);
    assert_eq!((none.failures, none.latest), (0, None));
    let bad = after(Trigger::Auto, true, Err(FailureClass::Offline), &start);
    assert_eq!(
        (bad.failures, bad.in_flight_until, bad.latest),
        (4, 0, None)
    );
    let saturated = after(
        Trigger::Auto,
        true,
        Err(FailureClass::Timeout),
        &UpdateState {
            failures: u32::MAX,
            ..UpdateState::default()
        },
    );
    assert_eq!(saturated.failures, u32::MAX);
}

#[test]
fn manual_results_never_advance_the_ladder() {
    let start = UpdateState {
        failures: 2,
        last_attempt: NOW - 100,
        last_manual: NOW,
        ..UpdateState::default()
    };
    let found = Some(Version::new(0, 18, 0));

    // Success with automatic checks on counts as the day's check.
    let ok = after(Trigger::Manual, true, Ok(found), &start);
    assert_eq!(
        (ok.failures, ok.latest, ok.last_attempt),
        (0, found, NOW + 2)
    );

    // Success with automatic checks off touches no automatic bookkeeping.
    let off = after(Trigger::Manual, false, Ok(found), &start);
    assert_eq!(
        (
            off.failures,
            off.latest,
            off.last_attempt,
            off.latest_checked
        ),
        (2, None, NOW - 100, 0)
    );

    // A manual failure changes nothing but the in-flight marker, on or off.
    for auto_on in [true, false] {
        let bad = after(Trigger::Manual, auto_on, Err(FailureClass::Offline), &start);
        assert_eq!(
            bad,
            UpdateState {
                in_flight_until: 0,
                ..start.clone()
            }
        );
    }
}

#[test]
fn a_backwards_clock_jump_is_repaired_once_and_the_deadline_stops_moving() {
    // Two days in the future after a rollback.
    let mut state = UpdateState {
        last_attempt: NOW + 2 * DAY,
        in_flight_until: NOW + 2 * DAY,
        last_manual: NOW + 2 * DAY,
        latest_checked: NOW + 2 * DAY,
        ..UpdateState::default()
    };
    assert!(repair(&mut state, NOW));
    assert_eq!(state.last_attempt, NOW);
    assert_eq!(state.in_flight_until, NOW);
    assert_eq!(state.last_manual, NOW);
    assert_eq!(state.latest_checked, NOW);
    let due = next_due(&state);
    assert_eq!(due, NOW + DAY);
    // Repeated polls (later times, no more repairs) leave the deadline alone.
    for step in 0..1000 {
        assert!(!repair(&mut state, NOW + step));
        assert_eq!(next_due(&state), due);
    }
}

#[test]
fn small_skew_is_left_alone_and_the_limit_is_exact() {
    let mut state = UpdateState {
        last_attempt: NOW + CLOCK_SKEW_SECS,
        ..UpdateState::default()
    };
    assert!(
        !repair(&mut state, NOW),
        "exactly at the limit is not a jump"
    );
    state.last_attempt = NOW + CLOCK_SKEW_SECS + 1;
    assert!(repair(&mut state, NOW));
}

#[test]
fn a_year_forward_jump_allows_one_attempt_not_a_burst() {
    let mut state = UpdateState {
        last_attempt: NOW,
        ..UpdateState::default()
    };
    let later = NOW + 365 * DAY;
    assert_eq!(decide(Trigger::Auto, true, &state, later), Ok(()));
    apply_reservation(Trigger::Auto, &mut state, later);
    assert_eq!(
        decide(Trigger::Auto, true, &state, later + IN_FLIGHT_SECS),
        Err(Denial::NotDue {
            next_at: later + DAY
        })
    );
}

#[test]
fn the_cached_result_is_offered_only_while_fresh_and_newer() {
    let running = Version::new(0, 17, 5);
    let newer = Version::new(0, 18, 0);
    let fresh = UpdateState {
        latest: Some(newer),
        latest_checked: NOW,
        ..UpdateState::default()
    };
    assert_eq!(cached_newer(&fresh, running, NOW + 1), Some(newer));
    assert_eq!(
        cached_newer(&fresh, running, NOW + CACHE_STALE_SECS),
        Some(newer)
    );
    assert_eq!(
        cached_newer(&fresh, running, NOW + CACHE_STALE_SECS + 1),
        None,
        "stale after 30 days"
    );
    // The running build caught up with, or passed, the cache.
    assert_eq!(cached_newer(&fresh, newer, NOW + 1), None);
    assert_eq!(cached_newer(&fresh, Version::new(0, 19, 0), NOW + 1), None);
    // Never checked, or nothing cached.
    assert_eq!(
        cached_newer(
            &UpdateState {
                latest: Some(newer),
                ..UpdateState::default()
            },
            running,
            NOW
        ),
        None
    );
    assert_eq!(cached_newer(&UpdateState::default(), running, NOW), None);
}
