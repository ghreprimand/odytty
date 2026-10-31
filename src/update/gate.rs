// SPDX-License-Identifier: GPL-3.0-only
//! The in-process start boundary.
//!
//! Two independent checks stand between a trigger and the network. The first is
//! the durable, cross-process reservation (`schedule`). The second is this
//! gate: a [`NetworkPermit`] is issued while a check is allowed, and
//! [`StartGate::begin`] must succeed immediately before the first network
//! operation (name resolution) and again before the connection is made. A
//! permit alone never authorizes a request.
//!
//! `begin` and the revoking operations are totally ordered by one mutex that
//! protects a counter and a short vote list. Nothing is allocated for long, no
//! I/O happens, and nothing waits on a worker while it is held, so the UI
//! thread calling [`StartGate::set_vote`] or [`StartGate::revoke`] never blocks
//! on the network or the disk.
//!
//! If a revoke wins the race, `begin` returns [`Denied`] and nothing touches the
//! network. If `begin` wins, the request has started: it may finish within the
//! transport's global timeout, and its result is dropped because the permit's
//! generation no longer matches.

use std::sync::{Mutex, MutexGuard};

use super::outcome::Trigger;

/// The gate refused to start (or continue to start) a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Denied;

/// Proof that a check was allowed when it was issued. Constructed only by
/// [`StartGate::permit`]; the fields are private to this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NetworkPermit {
    generation: u64,
    trigger: Trigger,
}

impl NetworkPermit {
    /// The generation this permit was issued in. A result tagged with it is
    /// valid only while [`StartGate::generation_is_current`] holds.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

/// Token for a user-initiated check. Only the explicit Check for updates
/// handlers construct it; `tests/network_audit_boundaries.rs` pins where.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ManualRequest(());

impl ManualRequest {
    pub(crate) fn user_initiated() -> Self {
        Self(())
    }
}

#[derive(Debug, Default)]
struct GateState {
    /// Bumped whenever automatic checks stop being allowed and on every
    /// explicit revoke. A permit from an older generation is dead.
    generation: u64,
    /// One entry per live window: its effective `update_checks_enabled`.
    votes: Vec<(u64, bool)>,
}

impl GateState {
    /// Automatic checks are allowed only while at least one window exists and
    /// every live window reports on. A transition fails closed.
    fn auto_allowed(&self) -> bool {
        !self.votes.is_empty() && self.votes.iter().all(|(_, on)| *on)
    }

    /// Bump the generation if automatic checks stopped being allowed. Returns
    /// whether it did.
    fn bump_if_lost(&mut self, was_allowed: bool) -> bool {
        let lost = was_allowed && !self.auto_allowed();
        if lost {
            self.generation = self.generation.wrapping_add(1);
        }
        lost
    }
}

/// Process-global start boundary shared by every window.
#[derive(Debug, Default)]
pub(crate) struct StartGate {
    inner: Mutex<GateState>,
}

impl StartGate {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, GateState> {
        // A poisoned lock can only follow a panic, and the process aborts on
        // any panic; recover the guard rather than panicking again.
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Record a window's effective value (on construction and on every
    /// settings reload). Turning any window off revokes in-flight permits.
    /// Returns whether this call revoked an earlier generation.
    pub(crate) fn set_vote(&self, window: u64, enabled: bool) -> bool {
        let mut state = self.state();
        let was_allowed = state.auto_allowed();
        let mut turned_off = false;
        match state.votes.iter_mut().find(|(id, _)| *id == window) {
            Some(entry) => {
                turned_off = entry.1 && !enabled;
                entry.1 = enabled;
            }
            None => state.votes.push((window, enabled)),
        }
        if turned_off {
            state.generation = state.generation.wrapping_add(1);
            true
        } else {
            state.bump_if_lost(was_allowed)
        }
    }

    /// Remove a closing window's vote.
    pub(crate) fn remove_vote(&self, window: u64) {
        let mut state = self.state();
        let was_allowed = state.auto_allowed();
        state.votes.retain(|(id, _)| *id != window);
        let _ = state.bump_if_lost(was_allowed);
    }

    /// Explicit revoke: every permit issued so far is dead. (Production
    /// revocation is a vote change; this is the unconditional form tests use.)
    #[cfg(test)]
    pub(crate) fn revoke(&self) {
        let mut state = self.state();
        state.generation = state.generation.wrapping_add(1);
    }

    /// Issue a permit. Automatic checks need every window's vote to be on;
    /// manual checks are explicit and need no vote.
    pub(crate) fn permit(&self, trigger: Trigger) -> Result<NetworkPermit, Denied> {
        let state = self.state();
        match trigger {
            Trigger::Auto if !state.auto_allowed() => Err(Denied),
            _ => Ok(NetworkPermit {
                generation: state.generation,
                trigger,
            }),
        }
    }

    /// The final authorization, called immediately before the first network
    /// operation and again before the connection.
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn begin(&self, permit: &NetworkPermit) -> Result<(), Denied> {
        let state = self.state();
        if permit.generation != state.generation {
            return Err(Denied);
        }
        if permit.trigger == Trigger::Auto && !state.auto_allowed() {
            return Err(Denied);
        }
        Ok(())
    }

    /// Whether the permit still belongs to the current generation. A result
    /// from a request that outlived a revoke is dropped when this is false.
    pub(crate) fn is_current(&self, permit: &NetworkPermit) -> bool {
        self.generation_is_current(permit.generation)
    }

    pub(crate) fn generation(&self) -> u64 {
        self.state().generation
    }

    /// Whether `generation` is still the current one. Anything tagged with a
    /// generation (a retained completion) is revalidated with this at every
    /// read, so a revoke invalidates it without any cleanup step.
    pub(crate) fn generation_is_current(&self, generation: u64) -> bool {
        generation == self.state().generation
    }

    /// Run `publish` while holding the gate, but only if `generation` is still
    /// current. This is the result-publication linearization point: a revoke
    /// either happens before it (the closure never runs and the result is
    /// discarded) or after it (the published report carries the generation tag
    /// and the revoke invalidates it at the next read). `publish` must be
    /// memory-only: no disk, no network, no waiting.
    pub(crate) fn publish_if_current<R>(
        &self,
        generation: u64,
        publish: impl FnOnce() -> R,
    ) -> Option<R> {
        let state = self.state();
        (generation == state.generation).then(publish)
    }

    /// Whether automatic checks are allowed right now: at least one window
    /// exists and every live window reports on. Used to gate what the UI may
    /// show from the persisted cache.
    pub(crate) fn auto_allowed(&self) -> bool {
        self.state().auto_allowed()
    }
}
