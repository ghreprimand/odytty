// SPDX-License-Identifier: GPL-3.0-only
//! Pure scheduling policy: when a check may run and how its result is
//! accounted. No clock reads, no I/O.
//!
//! - Automatic checks run at most once per [`DAY`], and back off after
//!   failures ([`wait_secs`]).
//! - The next automatic time is `last_attempt + wait(failures)`, computed from
//!   persisted values only. Nothing is clamped against the current time when
//!   polling, so repeated polls never move the deadline.
//! - A backwards clock jump is repaired once by [`repair`] and persisted.
//! - Manual checks have their own short cooldown and never advance the
//!   automatic backoff ladder.

use super::outcome::{Denial, FailureClass, Trigger};
use super::state::UpdateState;
use super::version::Version;

/// One day, in seconds.
pub(crate) const DAY: u64 = 86_400;
/// How long a reservation blocks other attempts while the request runs. Longer
/// than the transport's global timeout.
pub(crate) const IN_FLIGHT_SECS: u64 = 10;
/// Minimum spacing between manual requests.
pub(crate) const MANUAL_COOLDOWN_SECS: u64 = 30;
/// A stored timestamp this far ahead of the clock is treated as a clock jump.
pub(crate) const CLOCK_SKEW_SECS: u64 = 300;
/// A cached result older than this is not shown.
pub(crate) const CACHE_STALE_SECS: u64 = 30 * DAY;

/// Seconds to wait after the last attempt, by consecutive failure count: 24 h
/// after a success or one failure, then 48 h, 96 h, and 168 h from the fourth.
pub(crate) fn wait_secs(failures: u32) -> u64 {
    match failures {
        0 | 1 => DAY,
        2 => 2 * DAY,
        3 => 4 * DAY,
        _ => 7 * DAY,
    }
}

/// The next automatic time (Unix seconds); zero when no attempt was ever made.
pub(crate) fn next_due(state: &UpdateState) -> u64 {
    if state.last_attempt == 0 {
        0
    } else {
        state.last_attempt.saturating_add(wait_secs(state.failures))
    }
}

/// Repair timestamps stored more than [`CLOCK_SKEW_SECS`] ahead of `now` (a
/// backwards clock jump) by setting them to `now`. Returns whether anything
/// changed, so the caller can persist the repair once.
pub(crate) fn repair(state: &mut UpdateState, now: u64) -> bool {
    let limit = now.saturating_add(CLOCK_SKEW_SECS);
    let mut changed = false;
    for stamp in [
        &mut state.last_attempt,
        &mut state.in_flight_until,
        &mut state.last_manual,
        &mut state.latest_checked,
        &mut state.announced_at,
    ] {
        if *stamp > limit {
            *stamp = now;
            changed = true;
        }
    }
    changed
}

/// Whether a request of this kind may be reserved now. `enabled` is the
/// freshly resolved effective setting; manual requests do not need it.
pub(crate) fn decide(
    trigger: Trigger,
    enabled: bool,
    state: &UpdateState,
    now: u64,
) -> Result<(), Denial> {
    if trigger == Trigger::Auto && !enabled {
        return Err(Denial::Disabled);
    }
    if now < state.in_flight_until {
        return Err(Denial::InFlight);
    }
    match trigger {
        Trigger::Auto => {
            let next_at = next_due(state);
            if now < next_at {
                return Err(Denial::NotDue { next_at });
            }
        }
        Trigger::Manual => {
            if state.last_manual != 0
                && now < state.last_manual.saturating_add(MANUAL_COOLDOWN_SECS)
            {
                return Err(Denial::ManualCooldown);
            }
        }
    }
    Ok(())
}

/// Record the reservation: the schedule slot is spent before any request.
pub(crate) fn apply_reservation(trigger: Trigger, state: &mut UpdateState, now: u64) {
    match trigger {
        Trigger::Auto => state.last_attempt = now,
        Trigger::Manual => state.last_manual = now,
    }
    state.in_flight_until = now.saturating_add(IN_FLIGHT_SECS);
}

/// The outcome of one request, as accounted in the state: the newest stable
/// version on success (`None` when nothing is offered), or the failure class.
pub(crate) type AttemptResult = Result<Option<Version>, FailureClass>;

/// Account a finished request.
///
/// - Automatic success: cache the result, clear the failure count.
/// - Automatic failure: count it (the backoff ladder).
/// - Manual success while automatic checks are on: refresh the cache, clear
///   the failures, and count it as the day's check (`last_attempt = now`).
/// - Manual success with automatic checks off, and any manual failure: nothing
///   beyond clearing the in-flight marker, so a user clicking while offline
///   cannot push the automatic schedule out or advance the ladder.
pub(crate) fn apply_result(
    trigger: Trigger,
    auto_on: bool,
    result: &AttemptResult,
    state: &mut UpdateState,
    now: u64,
) {
    state.in_flight_until = 0;
    match (trigger, result) {
        (Trigger::Auto, Ok(latest)) => {
            state.failures = 0;
            state.latest = *latest;
            state.latest_checked = now;
        }
        (Trigger::Auto, Err(_)) => {
            state.failures = state.failures.saturating_add(1);
        }
        (Trigger::Manual, Ok(latest)) if auto_on => {
            state.failures = 0;
            state.latest = *latest;
            state.latest_checked = now;
            state.last_attempt = now;
        }
        (Trigger::Manual, _) => {}
    }
}

/// Whether a finished request replaces the stored result: a successful
/// automatic check, or a successful manual one while automatic checks are on.
/// Mirrors the arms of [`apply_result`] that write `latest`.
pub(crate) fn refreshes_cache(trigger: Trigger, auto_on: bool, result: &AttemptResult) -> bool {
    result.is_ok() && (trigger == Trigger::Auto || auto_on)
}

/// Whether the notice for a newer version may be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Announce {
    Now,
    /// Shown less than a day ago and not acted on: again in this many seconds.
    Later(u64),
    /// Skipped, or the user already acted on its notice.
    Settled,
}

pub(crate) fn announce(state: &UpdateState, version: Version, now: u64) -> Announce {
    if state.skipped == Some(version) || state.notified.is_some_and(|seen| seen >= version) {
        return Announce::Settled;
    }
    let next = state.announced_at.saturating_add(DAY);
    if state.announced == Some(version) && now < next {
        // A clock that went backwards never makes the wait longer than a day.
        return Announce::Later((next - now).min(DAY));
    }
    Announce::Now
}

/// The cached newer version to offer, if any: newer than the running build and
/// checked within [`CACHE_STALE_SECS`]. A running build that has caught up with
/// the cache clears it (returns `None`).
pub(crate) fn cached_newer(state: &UpdateState, running: Version, now: u64) -> Option<Version> {
    let latest = state.latest?;
    if latest <= running {
        return None;
    }
    if state.latest_checked == 0 || now.saturating_sub(state.latest_checked) > CACHE_STALE_SECS {
        return None;
    }
    Some(latest)
}
