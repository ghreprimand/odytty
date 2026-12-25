// SPDX-License-Identifier: GPL-3.0-only
//! The update service: one check from trigger to recorded result.
//!
//! A check runs on a short-lived worker thread and goes through these steps in
//! order; failure at any step means no request:
//!
//! 1. an in-process permit from the [`StartGate`] (automatic checks need every
//!    window's vote to be on);
//! 2. the durable reservation (`schedule::reserve`): fresh setting resolution,
//!    eligibility and the reservation write under one cross-process lock;
//! 3. the transport, which asks the gate again immediately before resolution
//!    and before the connection;
//! 4. validation of the response (`release`), then a second short transaction
//!    that records the result, but only if the permit is still current at the
//!    moment that transaction holds the state lock.
//!
//! # Result acceptance and revocation
//!
//! A revoke (the user turned checks off) takes effect on the UI thread without
//! waiting for any disk or network operation. The semantics are
//! acceptance-before-revoke:
//!
//! - **Publication** is one short critical section on the gate
//!   ([`StartGate::publish_if_current`]): compare the permit's generation and,
//!   if it is current, install the generation-tagged report. A revoke either
//!   comes first (the result is discarded) or second (the revoke invalidates
//!   the report). The section is memory-only.
//! - **Display** never trusts a stored result. Every read
//!   ([`UpdateService::completion`]) revalidates the tag, so a completion
//!   queued before a revoke is already invisible when the UI consumes its
//!   event. The cached newer version ([`UpdateService::cached_newer`]) is
//!   shown only while automatic checks are allowed and no cache clear is
//!   pending or failed.
//! - **Disk acceptance** is the permit check made inside the record
//!   transaction, after the state lock is taken, plus a durable cache epoch
//!   check. A result that fails either is dropped and the state is left as the
//!   reservation left it (the reservation and the rate limits stay). A result
//!   that passes is written even if a revoke lands a moment later: a file write
//!   cannot be made atomic with a nonblocking revoke.
//! - **Clearing** is asynchronous and ordered. A revoke asks one worker to
//!   clear the cached result and advance the durable epoch in a transaction
//!   under the same cross-process lock the record transaction uses, so the
//!   clear lands after any older write it raced with, and a later stale record
//!   (this process or another) fails the epoch check. Checks wait for a
//!   pending clear before reserving, so a re-enable cannot lose a new check to
//!   an old clear. A start with checks off drops a leftover cached result the
//!   same way, so neither re-enabling nor a restart can bring a revoked result
//!   back.
//!
//! No disk or network work happens under the gate. At startup with checks off,
//! a worker peeks at local state and clears a stored result if present, without
//! creating default state. The service is initialized during window creation;
//! its network client is constructed only when a check is permitted.

#[cfg(not(test))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::gate::{ManualRequest, StartGate};
use super::outcome::{Denial, FailureClass, ReleaseOutcome, Trigger};
use super::policy::{self, AttemptResult};
use super::schedule::{self, ClearReason};
use super::state::{NoticeState, StateError, StateStore, UpdateState};
use super::transport::{RawResponse, ReleaseTransport, TransportError};
use super::version::Version;

/// Whether this build contains the update client at all. When false the
/// service exists but can never reach the network.
pub(crate) const CLIENT_COMPILED: bool = cfg!(feature = "update-check");

/// Wall-clock source, injected so tests control time.
pub(crate) trait Clock: Send + Sync + 'static {
    /// Unix seconds, or `None` if the clock cannot be read (the check is then
    /// denied).
    fn now_unix(&self) -> Option<u64>;
}

/// The real clock.
#[derive(Debug)]
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now_unix(&self) -> Option<u64> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|elapsed| elapsed.as_secs())
    }
}

/// What one finished check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheckReport {
    pub(crate) trigger: Trigger,
    /// The validated answer, or how the check failed.
    pub(crate) result: Result<ReleaseOutcome, FailureClass>,
    /// A stable version newer than the running build, if one was found.
    pub(crate) newer: Option<Version>,
    pub(crate) checked_at: u64,
}

/// How one attempt ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CheckRun {
    /// No request was made.
    Denied(Denial),
    /// A request may have been made, but a revoke made its result void.
    Dropped,
    /// The request finished and was recorded.
    Done(CheckReport),
}

/// A small, locked state change run off the UI thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StateWrite {
    /// The question about update checks was answered.
    Notice(NoticeState),
    /// The question is about to be shown; refused if it already was.
    Ask,
    /// The recorded question never reached the screen: ask at a later launch.
    Unask,
    /// The user skipped this version.
    Skip(Version),
    /// The notice for this version was put on screen.
    Announced(Version),
    /// The user acted on the notice for this version: it is settled.
    Notified(Version),
    /// Repair a backwards clock jump on disk (no network).
    RepairClock,
}

/// How many finished writes are kept for the windows to collect.
const MAX_RETAINED_WRITES: usize = 16;

/// A finished [`StateWrite`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WriteDone {
    pub(crate) seq: u64,
    pub(crate) write: StateWrite,
    pub(crate) ok: bool,
}

/// Why a worker was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpawnRefused {
    /// A check is already running in this process.
    AlreadyRunning,
    /// The operating system refused the thread.
    ThreadUnavailable,
}

/// A finished worker, as retained for the UI. The callback passed to
/// `spawn_*` carries no payload; the consumer calls
/// [`UpdateService::completion`], which revalidates against revocation at
/// that moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Completion {
    /// Increases with every published completion; a window remembers the last
    /// one it handled.
    pub(crate) seq: u64,
    pub(crate) trigger: Trigger,
    /// How the attempt ended. [`CheckRun::Dropped`] is never a notice: it only
    /// tells the UI that the attempt is over (and is what a revoked `Done`
    /// becomes at read time).
    pub(crate) run: CheckRun,
    pub(crate) generation: Option<u64>,
}

#[derive(Debug)]
struct Retained {
    completion: Completion,
    /// The permit generation a `Done` result must still match to be shown.
    tag: Option<u64>,
}

/// The ordered cache-clear worker's bookkeeping.
#[derive(Debug, Default)]
struct ClearInner {
    /// The strongest clear asked for and not yet started.
    want: Option<ClearReason>,
    /// A clear worker exists.
    running: bool,
    /// The most recent clear could not be completed; the cache stays hidden.
    failed: bool,
}

#[derive(Debug, Default)]
struct ClearQueue {
    inner: Mutex<ClearInner>,
    idle: Condvar,
}

impl ClearQueue {
    fn lock(&self) -> std::sync::MutexGuard<'_, ClearInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// How many times a clear retries a busy state lock (each try waits about
/// 200 ms), so a slow writer delays the clear instead of defeating it.
const CLEAR_ATTEMPTS: u32 = 100;
/// How long a check waits for a pending clear before giving up (no request).
const CLEAR_WAIT: Duration = Duration::from_secs(5);

type EnabledResolver = Arc<dyn Fn() -> bool + Send + Sync>;

/// The update service. Cheap to hold; builds a client per attempt.
pub(crate) struct UpdateService {
    gate: Arc<StartGate>,
    store: StateStore,
    transport: Arc<dyn ReleaseTransport>,
    clock: Arc<dyn Clock>,
    resolve_enabled: EnabledResolver,
    running: Option<Version>,
    in_flight: AtomicBool,
    retained: Mutex<Option<Retained>>,
    written: Mutex<std::collections::VecDeque<WriteDone>>,
    banner_claimed: Mutex<Option<(Version, u64)>>,
    clear: ClearQueue,
    startup_clear_asked: AtomicBool,
    consent_claimed: AtomicBool,
    snapshot: Mutex<Option<(Option<UpdateState>, u64)>>,
    snapshot_io: Mutex<()>,
    snapshot_loading: AtomicBool,
    last_repair_probe: Mutex<Option<Instant>>,
    next_seq: AtomicU64,
    state_warned: AtomicBool,
    #[cfg(test)]
    hooks: Mutex<Vec<StageHook>>,
    #[cfg(test)]
    refuse_next_write: AtomicBool,
    #[cfg(test)]
    test_workers: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
struct TestWorkerGuard<'a>(&'a UpdateService);

#[cfg(test)]
impl Drop for TestWorkerGuard<'_> {
    fn drop(&mut self) {
        self.0.test_workers.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A test hook and the stage it runs at.
#[cfg(test)]
type StageHook = (Stage, Arc<dyn Fn() + Send + Sync>);

/// Pause points inside one check. Production never installs a hook; tests use
/// them to land a revoke at an exact point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Reservation written, before the transport.
    AfterReserve,
    BeforeCheck,
    /// Response validated and the early revoke check passed, before the record
    /// transaction takes the state lock.
    BeforeRecord,
    /// Inside the record transaction (state lock held), before acceptance.
    InsideRecord,
    /// Inside the record transaction, acceptance passed, before the write.
    AfterAccept,
    /// A result was recorded, before a failed earlier clear is forgiven.
    BeforeTrustReset,
    /// Record transaction finished, before the result is handed back.
    AfterRecord,
    /// A cache clear worker is about to take the state lock.
    BeforeClear,
    BeforeWrite,
    BeforeSnapshot,
}

impl UpdateService {
    pub(crate) fn new(
        store: StateStore,
        transport: Arc<dyn ReleaseTransport>,
        clock: Arc<dyn Clock>,
        resolve_enabled: EnabledResolver,
        running: Option<Version>,
    ) -> Self {
        Self {
            gate: Arc::new(StartGate::new()),
            store,
            transport,
            clock,
            resolve_enabled,
            running,
            in_flight: AtomicBool::new(false),
            retained: Mutex::new(None),
            written: Mutex::new(std::collections::VecDeque::new()),
            banner_claimed: Mutex::new(None),
            clear: ClearQueue::default(),
            startup_clear_asked: AtomicBool::new(false),
            consent_claimed: AtomicBool::new(false),
            snapshot: Mutex::new(None),
            snapshot_io: Mutex::new(()),
            snapshot_loading: AtomicBool::new(false),
            last_repair_probe: Mutex::new(None),
            next_seq: AtomicU64::new(1),
            state_warned: AtomicBool::new(false),
            #[cfg(test)]
            hooks: Mutex::new(Vec::new()),
            #[cfg(test)]
            refuse_next_write: AtomicBool::new(false),
            #[cfg(test)]
            test_workers: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    #[cfg(test)]
    fn test_worker_start(&self) {
        self.test_workers.fetch_add(1, Ordering::SeqCst);
    }

    #[cfg(test)]
    fn test_worker_guard(&self) -> TestWorkerGuard<'_> {
        TestWorkerGuard(self)
    }

    #[cfg(test)]
    pub(crate) fn wait_for_test_workers(&self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while self.test_workers.load(Ordering::SeqCst) != 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "update test worker did not finish"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// The real service: real state folder, real clock, the setting resolved
    /// from the environment and config file, and the production transport.
    #[cfg(not(test))]
    pub(crate) fn production() -> Self {
        Self::new(
            StateStore::production(),
            production_transport(),
            Arc::new(SystemClock),
            Arc::new(|| crate::settings::resolve_update_checks_from_disk_and_env().enabled),
            Version::running(),
        )
    }

    /// The process-wide service, initialized when the first window is constructed.
    /// With checks off, its startup worker may peek and clear a stored result.
    #[cfg(not(test))]
    pub(crate) fn shared() -> &'static Arc<Self> {
        static SHARED: OnceLock<Arc<UpdateService>> = OnceLock::new();
        SHARED.get_or_init(|| Arc::new(Self::production()))
    }

    // ----- gate votes (called from the UI thread; never blocks on I/O) -----

    /// Report a window's effective setting (on construction and every reload).
    ///
    /// Turning an enabled window off also asks the ordered worker
    /// to clear the cached result durably; the first off vote of a process
    /// asks for the startup form of the same clear. Neither waits for I/O.
    pub(crate) fn set_window_vote(self: &Arc<Self>, window: u64, enabled: bool) {
        if self.gate.set_vote(window, enabled) {
            self.request_clear(ClearReason::Revoked);
            super::runtime::wake();
        } else if !enabled && !self.startup_clear_asked.swap(true, Ordering::SeqCst) {
            self.request_clear(ClearReason::StartupOff);
        }
    }

    /// Remove a closing window's vote.
    pub(crate) fn remove_window_vote(&self, window: u64) {
        self.gate.remove_vote(window);
    }

    /// Revoke every outstanding permit without changing any vote.
    #[cfg(test)]
    pub(crate) fn revoke(self: &Arc<Self>) {
        self.gate.revoke();
        self.request_clear(ClearReason::Revoked);
    }

    /// Ask the single clear worker to clear the cached result, starting it if
    /// it is not running. Requests made while it runs are folded into its loop.
    fn request_clear(self: &Arc<Self>, reason: ClearReason) {
        let mut queue = self.clear.lock();
        queue.want = Some(queue.want.map_or(reason, |wanted| wanted.max(reason)));
        if queue.running {
            return;
        }
        queue.running = true;
        drop(queue);
        let service = Arc::clone(self);
        #[cfg(test)]
        self.test_worker_start();
        let started = thread::Builder::new()
            .name("odytty-update-clear".to_owned())
            .spawn(move || {
                #[cfg(test)]
                let _worker = service.test_worker_guard();
                service.run_clears();
            });
        if started.is_err() {
            #[cfg(test)]
            drop(self.test_worker_guard());
            let mut queue = self.clear.lock();
            queue.running = false;
            queue.want = None;
            queue.failed = true;
            drop(queue);
            self.clear.idle.notify_all();
        }
    }

    fn run_clears(&self) {
        loop {
            let reason = {
                let mut queue = self.clear.lock();
                match queue.want.take() {
                    Some(reason) => reason,
                    None => {
                        queue.running = false;
                        drop(queue);
                        self.clear.idle.notify_all();
                        return;
                    }
                }
            };
            self.stage(Stage::BeforeClear);
            let done = self.clear_with_patience(reason);
            self.clear.lock().failed = !done;
            self.refresh_snapshot_worker();
            super::runtime::wake();
        }
    }

    fn clear_with_patience(&self, reason: ClearReason) -> bool {
        for _ in 0..CLEAR_ATTEMPTS {
            match schedule::clear_cache(&self.store, reason) {
                Ok(_) => return true,
                Err(error) if error.stage == "lock-busy" => {}
                Err(_) => break,
            }
        }
        self.note_denial(Denial::StateUnavailable);
        false
    }

    /// Whether the stored result may be shown: no clear is pending, running,
    /// or failed.
    fn cache_trusted(&self) -> bool {
        let queue = self.clear.lock();
        !queue.running && queue.want.is_none() && !queue.failed
    }

    /// Wait (on a worker) until no clear is pending. False on timeout.
    fn wait_clears_idle(&self, timeout: Duration) -> bool {
        let queue = self.clear.lock();
        let (_queue, result) = self
            .clear
            .idle
            .wait_timeout_while(queue, timeout, |queue| {
                queue.running || queue.want.is_some()
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        !result.timed_out()
    }

    /// Block until the clear worker is idle (tests).
    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn wait_for_clear_for_test(&self) {
        assert!(
            self.wait_clears_idle(Duration::from_secs(30)),
            "the clear worker did not finish"
        );
    }

    // ----- checks -----

    /// Run one automatic check on the calling thread. Blocking: call it from a
    /// worker, never the UI thread.
    #[cfg(test)]
    pub(crate) fn check_auto(&self) -> CheckRun {
        self.check(Trigger::Auto, self.gate.permit(Trigger::Auto))
            .run
    }

    /// Run one user-requested check on the calling thread. Works with
    /// automatic checks off.
    #[cfg(test)]
    pub(crate) fn check_manual(&self, _request: ManualRequest) -> CheckRun {
        self.check(Trigger::Manual, self.gate.permit(Trigger::Manual))
            .run
    }

    /// Start an automatic check on a worker thread. `on_finished` runs on the
    /// worker after the outcome is retained (if it is retained, see
    /// [`UpdateService::completion`]); it carries no result.
    pub(crate) fn spawn_auto(
        self: &Arc<Self>,
        on_finished: impl FnOnce() + Send + 'static,
    ) -> Result<(), SpawnRefused> {
        self.spawn(Trigger::Auto, on_finished)
    }

    /// Start a user-requested check on a worker thread.
    pub(crate) fn spawn_manual(
        self: &Arc<Self>,
        _request: ManualRequest,
        on_finished: impl FnOnce() + Send + 'static,
    ) -> Result<(), SpawnRefused> {
        self.spawn(Trigger::Manual, on_finished)
    }

    fn spawn(
        self: &Arc<Self>,
        trigger: Trigger,
        on_finished: impl FnOnce() + Send + 'static,
    ) -> Result<(), SpawnRefused> {
        let permit = self.gate.permit(trigger);
        if self
            .in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(SpawnRefused::AlreadyRunning);
        }
        let service = Arc::clone(self);
        #[cfg(test)]
        self.test_worker_start();
        let started = thread::Builder::new()
            .name("odytty-update-check".to_owned())
            .spawn(move || {
                #[cfg(test)]
                let _worker = service.test_worker_guard();
                service.stage(Stage::BeforeCheck);
                let finished = service.check(trigger, permit);
                service.refresh_snapshot_worker();
                service.publish(trigger, finished);
                service.in_flight.store(false, Ordering::SeqCst);
                on_finished();
                super::runtime::wake();
            });
        if started.is_err() {
            #[cfg(test)]
            drop(self.test_worker_guard());
            self.in_flight.store(false, Ordering::SeqCst);
            return Err(SpawnRefused::ThreadUnavailable);
        }
        Ok(())
    }

    /// Whether a worker started by `spawn_*` is running now (for a "Checking"
    /// status line).
    pub(crate) fn is_checking(&self) -> bool {
        self.in_flight.load(Ordering::SeqCst)
    }

    /// Retain a worker's outcome for the UI.
    ///
    /// A manual attempt always publishes, every way it can end, so its status
    /// line can resolve. An automatic attempt publishes only a finished result:
    /// its denials (not due, off, state problem) have no UI and must not
    /// overwrite a manual result the user has not read yet.
    fn publish(&self, trigger: Trigger, finished: Finished) {
        let install = |run: CheckRun, tag: Option<u64>| {
            let seq = self.next_seq.fetch_add(1, Ordering::SeqCst);
            *self
                .retained
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Retained {
                completion: Completion {
                    seq,
                    trigger,
                    run,
                    generation: tag,
                },
                tag,
            });
        };
        match (finished.run, finished.tag) {
            (run @ CheckRun::Done(_), Some(tag)) => {
                // Compare and install under the gate: a revoke is either
                // before this (the result is discarded) or after it (the
                // revoke invalidates the tagged report).
                let mut pending = Some(run);
                let published = self.gate.publish_if_current(tag, || {
                    if let Some(run) = pending.take() {
                        install(run, Some(tag));
                    }
                });
                if published.is_none() && trigger == Trigger::Manual {
                    install(CheckRun::Dropped, None);
                }
            }
            (run, _) if trigger == Trigger::Manual => install(run, None),
            _ => {}
        }
    }

    pub(crate) fn generation_is_current(&self, generation: u64) -> bool {
        self.gate.generation_is_current(generation)
    }

    pub(crate) fn auto_allowed(&self) -> bool {
        self.gate.auto_allowed() && self.cache_trusted()
    }

    /// The most recent published outcome, revalidated now. A `Done` whose
    /// permit was revoked since it was accepted reads as [`CheckRun::Dropped`]
    /// (same sequence number), so a stale result can never be displayed even if
    /// the completion event was queued before the revoke.
    pub(crate) fn completion(&self) -> Option<Completion> {
        let retained = self
            .retained
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let held = retained.as_ref()?;
        let mut completion = held.completion.clone();
        let tag = held.tag;
        drop(retained);
        if let (CheckRun::Done(_), Some(tag)) = (&completion.run, tag)
            && !self.gate.generation_is_current(tag)
        {
            completion.run = CheckRun::Dropped;
        }
        Some(completion)
    }

    /// The most recent finished result, if it is still valid. Convenience over
    /// [`UpdateService::completion`].
    #[cfg(test)]
    pub(crate) fn last_report(&self) -> Option<CheckReport> {
        match self.completion()?.run {
            CheckRun::Done(report) => Some(report),
            _ => None,
        }
    }

    fn check(
        &self,
        trigger: Trigger,
        issued: Result<super::gate::NetworkPermit, super::gate::Denied>,
    ) -> Finished {
        let Some(now) = self.clock.now_unix() else {
            return Finished::untagged(CheckRun::Denied(Denial::ClockUnavailable));
        };
        let Ok(permit) = issued else {
            return Finished::untagged(CheckRun::Denied(Denial::Disabled));
        };
        if self.gate.begin(&permit).is_err() {
            return Finished::untagged(CheckRun::Dropped);
        }
        // A pending clear (from a revoke or a start with checks off) finishes
        // first, so the epoch this reservation records is the post-clear one.
        if !self.wait_clears_idle(CLEAR_WAIT) {
            self.note_denial(Denial::StateUnavailable);
            return Finished::untagged(CheckRun::Denied(Denial::StateUnavailable));
        }
        if self.gate.begin(&permit).is_err() {
            return Finished::untagged(CheckRun::Dropped);
        }
        let reservation = match schedule::reserve(&self.store, trigger, now, &*self.resolve_enabled)
        {
            Ok(reservation) => reservation,
            Err(denial) => {
                self.note_denial(denial);
                return Finished::untagged(CheckRun::Denied(denial));
            }
        };
        self.stage(Stage::AfterReserve);
        let started = Instant::now();
        let outcome: Result<ReleaseOutcome, FailureClass> =
            match self.transport.fetch_latest(&permit, &self.gate) {
                Err(TransportError::Denied) => {
                    self.settle_dropped(&reservation);
                    return Finished::untagged(CheckRun::Dropped);
                }
                Err(TransportError::Failed(class)) => Err(class),
                Ok(RawResponse { status, body }) => evaluate(status, &body),
            };
        if !self.gate.is_current(&permit) {
            // Revoked while the request ran: the result is void and the state
            // is left alone, apart from the in-flight marker.
            self.settle_dropped(&reservation);
            return Finished::untagged(CheckRun::Dropped);
        }
        tracing::debug!(
            outcome = ?outcome.as_ref().map(|_| ()).map_err(|class| *class),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "update check finished"
        );
        let finished_at = self.clock.now_unix().unwrap_or(now);
        let attempt: AttemptResult = outcome.map(|release| match release {
            ReleaseOutcome::Stable(version) => Some(version),
            ReleaseOutcome::NotOffered => None,
        });
        self.stage(Stage::BeforeRecord);
        let accept = || {
            self.stage(Stage::InsideRecord);
            let accepted = self.gate.is_current(&permit);
            if accepted {
                self.stage(Stage::AfterAccept);
            }
            accepted
        };
        match schedule::record(&self.store, &reservation, &attempt, finished_at, &accept) {
            Ok(true) => {
                if policy::refreshes_cache(trigger, reservation.auto_on, &attempt) {
                    self.stage(Stage::BeforeTrustReset);
                    // The store took a write and now holds this fresh result,
                    // so a clear that failed earlier no longer leaves a stale
                    // one to hide. Only while this request's permit is still
                    // current: a revoke after the write asks for a newer
                    // clear, and its failure must keep this result hidden.
                    // The clear lock is held across the check, so a revoke
                    // either bumps the generation first (no reset) or queues
                    // its clear after the reset.
                    let mut queue = self.clear.lock();
                    if self.gate.is_current(&permit) {
                        queue.failed = false;
                    }
                }
            }
            Ok(false) => {
                self.settle_dropped(&reservation);
                return Finished::untagged(CheckRun::Dropped);
            }
            Err(_) => {
                // Nothing was recorded. The in-memory result is still
                // reported, and the marker is released like every other
                // request that ends without a recorded result.
                self.note_denial(Denial::StateUnavailable);
                self.settle_dropped(&reservation);
            }
        }
        self.stage(Stage::AfterRecord);
        let result = attempt.map(|latest| match latest {
            Some(version) => ReleaseOutcome::Stable(version),
            None => ReleaseOutcome::NotOffered,
        });
        let newer = match (&result, self.running) {
            (Ok(ReleaseOutcome::Stable(version)), Some(running)) if *version > running => {
                Some(*version)
            }
            _ => None,
        };
        Finished {
            run: CheckRun::Done(CheckReport {
                trigger,
                result,
                newer,
                checked_at: finished_at,
            }),
            tag: Some(permit.generation()),
        }
    }

    /// A request that ends without a recorded result still releases the
    /// in-flight marker its reservation wrote, so it cannot block the next
    /// check for the marker's lifetime. The schedule slot stays spent.
    fn settle_dropped(&self, reservation: &schedule::Reservation) {
        if schedule::settle(&self.store, reservation).is_err() {
            self.note_denial(Denial::StateUnavailable);
        }
    }

    #[cfg(test)]
    fn stage(&self, at: Stage) {
        // Run the hooks without holding the list: a parked hook must not stop
        // another thread from reaching its own stage.
        let matching: Vec<_> = self
            .hooks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(stage, _)| *stage == at)
            .map(|(_, hook)| Arc::clone(hook))
            .collect();
        for hook in matching {
            hook();
        }
    }

    #[cfg(not(test))]
    #[inline]
    fn stage(&self, _at: Stage) {}

    /// A state-folder problem is logged once per process at `warn`; every
    /// other denial is expected and silent.
    fn note_denial(&self, denial: Denial) {
        if denial == Denial::StateUnavailable && !self.state_warned.swap(true, Ordering::SeqCst) {
            tracing::warn!("update checks are unavailable: the state folder could not be used");
        }
    }

    /// Refresh persisted display state on a worker. Disk access is serialized
    /// independently from the short memory-only snapshot lock.
    fn refresh_snapshot_worker(&self) {
        let _serial = self
            .snapshot_io
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = self.gate.generation();
        self.stage(Stage::BeforeSnapshot);
        let state = self.store.peek().ok().map(|loaded| loaded.state);
        *self
            .snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((state, generation));
    }

    pub(crate) fn request_snapshot(self: &Arc<Self>) -> Result<(), SpawnRefused> {
        if self.snapshot_loading.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let service = Arc::clone(self);
        #[cfg(test)]
        self.test_worker_start();
        if thread::Builder::new()
            .name("odytty-update-snapshot".to_owned())
            .spawn(move || {
                #[cfg(test)]
                let _worker = service.test_worker_guard();
                service.refresh_snapshot_worker();
                service.snapshot_loading.store(false, Ordering::SeqCst);
                super::runtime::wake();
            })
            .is_err()
        {
            #[cfg(test)]
            drop(self.test_worker_guard());
            self.snapshot_loading.store(false, Ordering::SeqCst);
            return Err(SpawnRefused::ThreadUnavailable);
        }
        Ok(())
    }

    /// None means not loaded; Some(None) means the worker could not read it.
    pub(crate) fn display_snapshot(&self) -> Option<(Option<UpdateState>, Option<Version>, u64)> {
        let (state, generation) = self
            .snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()?;
        let cached = if self.gate.generation_is_current(generation)
            && self.gate.auto_allowed()
            && self.cache_trusted()
        {
            state.as_ref().and_then(|state| {
                self.running
                    .zip(self.clock.now_unix())
                    .and_then(|(running, now)| policy::cached_newer(state, running, now))
            })
        } else {
            None
        };
        Some((state, cached, generation))
    }

    /// Reserve the one process-wide question about update checks.
    pub(crate) fn claim_consent(&self) -> bool {
        self.consent_claimed
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub(crate) fn release_consent(&self) {
        self.consent_claimed.store(false, Ordering::SeqCst);
    }

    // ----- local, non-network state operations (UI support) -----

    /// The cached newer version to offer, from a display-only read. Never
    /// authorizes anything, and is shown only while automatic checks are
    /// allowed and no clear is pending: a result stored by a check accepted just
    /// before the user turned checks off is removed by the ordered clear and is
    /// not shown in the meantime, nor after checks are turned on again.
    #[cfg(test)]
    pub(crate) fn cached_newer(&self) -> Option<Version> {
        if !self.gate.auto_allowed() || !self.cache_trusted() {
            return None;
        }
        let running = self.running?;
        let now = self.clock.now_unix()?;
        let loaded = self.store.peek().ok()?;
        policy::cached_newer(&loaded.state, running, now)
    }

    /// A display-only read of the persisted state.
    #[cfg(test)]
    pub(crate) fn peek_state(&self) -> Option<UpdateState> {
        self.store.peek().ok().map(|loaded| loaded.state)
    }

    /// Apply one small state change in a locked read-modify-write. Blocking:
    /// workers only (see [`UpdateService::spawn_write`]).
    pub(crate) fn apply_write(&self, write: StateWrite) -> Result<(), StateError> {
        match write {
            StateWrite::Notice(notice) => {
                schedule::transact(&self.store, |state| state.notice = Some(notice)).map(|_| ())
            }
            StateWrite::Ask => schedule::claim_question(&self.store),
            StateWrite::Unask => schedule::transact(&self.store, |state| {
                if state.notice == Some(NoticeState::Shown) {
                    state.notice = Some(NoticeState::NotAsked);
                }
            })
            .map(|_| ()),
            StateWrite::Skip(version) => {
                schedule::transact(&self.store, |state| state.skipped = Some(version)).map(|_| ())
            }
            StateWrite::Announced(version) => {
                let now = self.clock.now_unix().unwrap_or(0);
                schedule::transact(&self.store, |state| {
                    state.announced = Some(version);
                    state.announced_at = now;
                })
                .map(|_| ())
            }
            StateWrite::Notified(version) => schedule::transact(&self.store, |state| {
                if state.notified.is_none_or(|seen| version > seen) {
                    state.notified = Some(version);
                }
            })
            .map(|_| ()),
            StateWrite::RepairClock => self.repair_clock().map(|_| ()),
        }
    }

    /// Run [`UpdateService::apply_write`] on a short-lived worker so the UI
    /// thread never waits on the state lock or the disk. The outcome is
    /// retained for [`UpdateService::last_write`] and the UI is woken. Writes
    /// are not network work and are independent of the single-flight check.
    pub(crate) fn spawn_write(self: &Arc<Self>, write: StateWrite) -> Result<(), SpawnRefused> {
        #[cfg(test)]
        if self.refuse_next_write.swap(false, Ordering::SeqCst) {
            return Err(SpawnRefused::ThreadUnavailable);
        }
        let service = Arc::clone(self);
        #[cfg(test)]
        self.test_worker_start();
        let started = thread::Builder::new()
            .name("odytty-update-state".to_owned())
            .spawn(move || {
                #[cfg(test)]
                let _worker = service.test_worker_guard();
                service.stage(Stage::BeforeWrite);
                let ok = service.apply_write(write).is_ok();
                service.refresh_snapshot_worker();
                let seq = service.next_seq.fetch_add(1, Ordering::SeqCst);
                let mut written = service
                    .written
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if written.len() >= MAX_RETAINED_WRITES {
                    written.pop_front();
                }
                written.push_back(WriteDone { seq, write, ok });
                drop(written);
                super::runtime::wake();
            });
        #[cfg(test)]
        if started.is_err() {
            drop(self.test_worker_guard());
        }
        started
            .map(|_| ())
            .map_err(|_| SpawnRefused::ThreadUnavailable)
    }

    /// Finished state writes newer than `after`, oldest first. A bounded queue,
    /// so two writes finishing before the UI looks are both seen.
    pub(crate) fn writes_since(&self, after: u64) -> Vec<WriteDone> {
        self.written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|done| done.seq > after)
            .copied()
            .collect()
    }

    /// The most recent finished state write.
    #[cfg(test)]
    pub(crate) fn last_write(&self) -> Option<WriteDone> {
        self.written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .back()
            .copied()
    }

    /// Whether this process may present the banner for `version`. The first
    /// caller for a version wins, so several windows show it once; a day later
    /// it can be claimed again.
    pub(crate) fn claim_banner(&self, version: Version) -> bool {
        let mut claimed = self
            .banner_claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = self.clock.now_unix().unwrap_or(0);
        if claimed.is_none_or(|(seen, at)| {
            version > seen || (version == seen && now >= at.saturating_add(policy::DAY))
        }) {
            *claimed = Some((version, now));
            true
        } else {
            false
        }
    }

    /// Let a window present the banner for `version` again (a manual result,
    /// which is always shown).
    pub(crate) fn release_banner(&self) {
        *self
            .banner_claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Request at most one repair worker per process per hour.
    pub(crate) fn request_clock_repair(self: &Arc<Self>, now: Instant) {
        let mut last = self
            .last_repair_probe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(3600)) {
            return;
        }
        *last = Some(now);
        drop(last);
        let _ = self.spawn_write(StateWrite::RepairClock);
    }

    pub(crate) fn now_unix(&self) -> Option<u64> {
        self.clock.now_unix()
    }

    /// Repair a backwards clock jump on disk without any network activity.
    /// Meant to run at most once per start and once per hour.
    pub(crate) fn repair_clock(&self) -> Result<bool, StateError> {
        match self.clock.now_unix() {
            Some(now) => schedule::repair_clock(&self.store, now),
            None => Ok(false),
        }
    }

    /// The next automatic time (Unix seconds) from the persisted schedule, for
    /// the wake deadline. Zero means "due as soon as enabled".
    #[cfg(test)]
    pub(crate) fn next_auto_at(&self) -> Option<u64> {
        let loaded = self.store.peek().ok()?;
        Some(policy::next_due(&loaded.state))
    }

    /// Forget the automatic schedule so a test can run a second automatic check.
    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn forget_auto_schedule_for_test(&self) {
        let _ = schedule::transact(&self.store, |state| {
            state.last_attempt = 0;
            state.in_flight_until = 0;
            state.failures = 0;
        });
    }

    /// Forget the manual cooldown so a test can check twice in a row.
    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn forget_manual_cooldown_for_test(&self) {
        let _ = schedule::transact(&self.store, |state| state.last_manual = 0);
    }

    /// Clear the in-memory snapshot for a test.
    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn reset_snapshot_for_test(&self) {
        *self
            .snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn refuse_next_write_for_test(&self) {
        self.refuse_next_write.store(true, Ordering::SeqCst);
    }

    /// Make the state folder fail at `point` (tests only).
    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn set_fail_point_for_test(&self, point: super::state::FailPoint) {
        self.store.set_fail_point(point);
    }

    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn set_fail_point_once_for_test(&self, point: super::state::FailPoint) {
        self.store.set_fail_point_once(point);
    }

    #[cfg(test)]
    pub(crate) fn set_hook(&self, stage: Stage, hook: impl Fn() + Send + Sync + 'static) {
        self.hooks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((stage, Arc::new(hook)));
    }

    #[cfg(test)]
    pub(crate) fn set_after_reserve(&self, hook: impl Fn() + Send + Sync + 'static) {
        self.set_hook(Stage::AfterReserve, hook);
    }
}

/// One attempt's outcome plus the permit generation a `Done` is tagged with.
struct Finished {
    run: CheckRun,
    tag: Option<u64>,
}

impl Finished {
    fn untagged(run: CheckRun) -> Self {
        Self { run, tag: None }
    }
}

#[cfg(feature = "update-check")]
fn evaluate(status: u16, body: &[u8]) -> Result<ReleaseOutcome, FailureClass> {
    super::release::evaluate_response(status, body)
}

/// Without the client there is nothing to evaluate; a build without it never
/// constructs a transport that answers.
#[cfg(not(feature = "update-check"))]
fn evaluate(_status: u16, _body: &[u8]) -> Result<ReleaseOutcome, FailureClass> {
    Err(FailureClass::Malformed)
}

#[cfg(all(feature = "update-check", not(test)))]
fn production_transport() -> Arc<dyn ReleaseTransport> {
    Arc::new(super::ureq_client::UreqTransport::production())
}

/// A transport that never touches the network, for builds without the client.
#[cfg(all(not(feature = "update-check"), not(test)))]
#[derive(Debug)]
struct UnavailableTransport;

#[cfg(all(not(feature = "update-check"), not(test)))]
impl ReleaseTransport for UnavailableTransport {
    fn fetch_latest(
        &self,
        _permit: &super::gate::NetworkPermit,
        _gate: &Arc<StartGate>,
    ) -> Result<RawResponse, TransportError> {
        Err(TransportError::Failed(FailureClass::Offline))
    }
}

#[cfg(all(not(feature = "update-check"), not(test)))]
fn production_transport() -> Arc<dyn ReleaseTransport> {
    Arc::new(UnavailableTransport)
}

/// A transport that never reaches a network, for window tests. Answers come
/// from a script (default: an offline failure) and every fetch is counted.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct OfflineTransport {
    pub(crate) calls: AtomicU64,
    script: Mutex<std::collections::VecDeque<Result<RawResponse, TransportError>>>,
}

#[cfg(test)]
#[cfg_attr(not(feature = "update-check"), allow(dead_code))]
impl OfflineTransport {
    /// Queue a valid latest-release answer for `tag` (for example `v0.18.0`).
    pub(crate) fn push_release(&self, tag: &str) {
        let body = format!(
            concat!(
                r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"#,
                r#""html_url":"https://github.com/ghreprimand/odytty/releases/tag/{tag}"}}"#
            ),
            tag = tag
        )
        .into_bytes();
        self.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(Ok(RawResponse { status: 200, body }));
    }
}

#[cfg(test)]
impl ReleaseTransport for OfflineTransport {
    fn fetch_latest(
        &self,
        permit: &super::gate::NetworkPermit,
        gate: &Arc<StartGate>,
    ) -> Result<RawResponse, TransportError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        gate.begin(permit).map_err(|_| TransportError::Denied)?;
        self.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
            .unwrap_or(Err(TransportError::Failed(FailureClass::Offline)))
    }
}

/// What a window test needs from its private service.
#[cfg(test)]
#[cfg_attr(not(feature = "update-check"), allow(dead_code))]
pub(crate) struct WindowTestKit {
    pub(crate) service: Arc<UpdateService>,
    pub(crate) transport: Arc<OfflineTransport>,
    pub(crate) scratch: crate::test_dirs::ScratchDir,
}

#[cfg(test)]
impl Drop for WindowTestKit {
    fn drop(&mut self) {
        self.service.wait_for_test_workers();
    }
}

#[cfg(test)]
impl UpdateService {
    /// A service for one test window: its own scratch state folder, the real
    /// clock, a scripted offline transport, and the setting resolving to
    /// `enabled`. Never touches the real state folder, config, or network.
    pub(crate) fn for_window_tests(enabled: bool) -> WindowTestKit {
        let scratch = crate::test_dirs::ScratchDir::new("ouwin");
        let transport = Arc::new(OfflineTransport::default());
        let service = Arc::new(Self::new(
            StateStore::new(scratch.path().join("state")),
            transport.clone(),
            Arc::new(SystemClock),
            Arc::new(move || enabled),
            Version::running(),
        ));
        WindowTestKit {
            service,
            transport,
            scratch,
        }
    }
}
