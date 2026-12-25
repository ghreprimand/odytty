// SPDX-License-Identifier: GPL-3.0-only
//! The durable eligibility-and-reservation transaction.
//!
//! Every request, automatic or manual, from any process or window, goes through
//! [`reserve`] on a worker thread. One lock covers the fresh setting
//! resolution, the eligibility check, and the reservation write, so two
//! processes (including a secondary manual request and a primary turnover)
//! cannot both pass eligibility for the same window. The lock is not held
//! during the network request.
//!
//! Failure means no request: a lock that cannot be taken, a state file that
//! cannot be read, or a reservation that cannot be written all deny.

use super::outcome::{Denial, Trigger};
use super::policy::{self, AttemptResult};
use super::state::{NoticeState, StateError, StateStore, UpdateState};

/// A reservation that was written to disk. Required to record a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reservation {
    pub(crate) trigger: Trigger,
    /// The effective setting at reservation time, for result accounting.
    pub(crate) auto_on: bool,
    /// The cache epoch when the slot was reserved. A result is recorded only
    /// if it is still current.
    pub(crate) epoch: u64,
    /// The in-flight marker this reservation wrote, so [`settle`] releases only
    /// its own marker.
    pub(crate) marker: u64,
}

/// Reserve a request slot, or say why not.
///
/// `resolve_enabled` re-resolves the setting from disk and environment inside
/// the lock, so a stale in-memory value in this process cannot start a request
/// after the config was turned off elsewhere.
pub(crate) fn reserve(
    store: &StateStore,
    trigger: Trigger,
    now: u64,
    resolve_enabled: &dyn Fn() -> bool,
) -> Result<Reservation, Denial> {
    let guard = store.lock().map_err(|_| Denial::StateUnavailable)?;
    let enabled = resolve_enabled();
    let loaded = guard.load().map_err(|_| Denial::StateUnavailable)?;
    let mut state = loaded.state;
    let repaired = policy::repair(&mut state, now);
    if let Err(denial) = policy::decide(trigger, enabled, &state, now) {
        if repaired {
            // Persist the one-time clock repair even when nothing is due, so the
            // deadline stops depending on the current time. Best effort.
            let _ = guard.save(&state);
        }
        return Err(denial);
    }
    policy::apply_reservation(trigger, &mut state, now);
    guard.save(&state).map_err(|_| Denial::StateUnavailable)?;
    Ok(Reservation {
        trigger,
        auto_on: enabled,
        epoch: state.epoch,
        marker: state.in_flight_until,
    })
}

/// Release the in-flight marker of a reservation whose request ended without a
/// recorded result (the gate refused it, or it was revoked in flight). The
/// slot stays spent and the failure ladder is untouched; only the marker that
/// would otherwise block every check for [`policy::IN_FLIGHT_SECS`] is
/// cleared. A marker written by a later reservation is left alone. Best
/// effort: when the state cannot be locked the marker simply expires.
pub(crate) fn settle(store: &StateStore, reservation: &Reservation) -> Result<bool, StateError> {
    let guard = store.lock()?;
    let mut state = guard.load()?.state;
    if state.in_flight_until == 0 || state.in_flight_until != reservation.marker {
        return Ok(false);
    }
    state.in_flight_until = 0;
    guard.save(&state)?;
    Ok(true)
}

/// Record a finished request in a second short transaction.
///
/// `accept` is called once, with the state lock held and before anything is
/// written, and decides whether the result still counts (the caller passes the
/// permit's revocation check). A second, durable check follows it: the cache
/// epoch on disk must still be the one the reservation was made in, which is
/// how a result that outlived a revoke (possibly in another process) is
/// rejected after the cache was cleared. When either says no, nothing is
/// recorded and `Ok(false)` is returned; the caller then releases the
/// reservation's in-flight marker with [`settle`]. This is the
/// result-acceptance point on disk: a revoke that lands after it cannot undo
/// the write (the file system cannot be made atomic with a nonblocking
/// revoke), so the display side revalidates at every read and the revoke's
/// ordered clear removes the written result afterwards.
///
/// If the write fails the in-memory result is still reported, the caller
/// releases the in-flight marker with [`settle`], and the next attempt is
/// governed by the reservation's spent slot that is already on disk.
pub(crate) fn record(
    store: &StateStore,
    reservation: &Reservation,
    result: &AttemptResult,
    now: u64,
    accept: &dyn Fn() -> bool,
) -> Result<bool, StateError> {
    let guard = store.lock()?;
    if !accept() {
        return Ok(false);
    }
    let mut state = guard.load()?.state;
    if state.epoch != reservation.epoch {
        return Ok(false);
    }
    policy::repair(&mut state, now);
    policy::apply_result(
        reservation.trigger,
        reservation.auto_on,
        result,
        &mut state,
        now,
    );
    guard.save(&state)?;
    Ok(true)
}

/// Why the cached result is being cleared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ClearReason {
    /// Checks are off at startup: drop a leftover result, if there is one. Reads
    /// without the lock first and creates nothing when there is nothing to drop.
    StartupOff,
    /// Checks were turned off while running: always advance the epoch so any
    /// older reservation's result is rejected, and drop the cached result.
    Revoked,
}

/// Clear the cached result in one locked transaction, leaving the schedule
/// (attempt time, failures, in-flight marker, manual cooldown) alone so the
/// rate limits survive. Returns whether the file changed.
pub(crate) fn clear_cache(store: &StateStore, reason: ClearReason) -> Result<bool, StateError> {
    if reason == ClearReason::StartupOff {
        let seen = store.peek()?.state;
        if seen.latest.is_none() && seen.latest_checked == 0 {
            return Ok(false);
        }
    }
    let guard = store.lock()?;
    let mut state = guard.load()?.state;
    let has_cache = state.latest.is_some() || state.latest_checked != 0;
    if reason == ClearReason::StartupOff && !has_cache {
        return Ok(false);
    }
    state.latest = None;
    state.latest_checked = 0;
    state.epoch = state.epoch.wrapping_add(1);
    guard.save(&state)?;
    Ok(true)
}

/// Repair a clock jump without any network activity: lock, repair, persist.
/// Returns whether the file changed.
pub(crate) fn repair_clock(store: &StateStore, now: u64) -> Result<bool, StateError> {
    let guard = store.lock()?;
    let mut state = guard.load()?.state;
    let changed = policy::repair(&mut state, now);
    if changed {
        guard.save(&state)?;
    }
    Ok(changed)
}

/// Record that the question about update checks is being shown. Fails, writing
/// nothing, unless the file could be read and holds no earlier showing or
/// answer: a question that cannot be recorded would come back on every launch.
pub(crate) fn claim_question(store: &StateStore) -> Result<(), StateError> {
    let refused = |stage| StateError { stage, kind: None };
    let guard = store.lock()?;
    let loaded = guard.load()?;
    if !loaded.well_formed {
        return Err(refused("malformed"));
    }
    let mut state = loaded.state;
    if state.notice.is_some_and(NoticeState::asked) {
        return Err(refused("already-asked"));
    }
    state.notice = Some(NoticeState::Shown);
    guard.save(&state)
}

/// A locked read-modify-write of the state, for the small user-action updates
/// (consent notice, skipped version, notified version). Returns the new state.
pub(crate) fn transact(
    store: &StateStore,
    change: impl FnOnce(&mut UpdateState),
) -> Result<UpdateState, StateError> {
    let guard = store.lock()?;
    let mut state = guard.load()?.state;
    change(&mut state);
    guard.save(&state)?;
    Ok(state)
}
