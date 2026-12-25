// SPDX-License-Identifier: GPL-3.0-only
//! A window's side of optional update notifications.
//!
//! Everything here is local until the user turns checks on or presses Check for
//! updates: a window registers its effective setting with the process-wide
//! service, reads results the service has retained, and shows them. The
//! service owns the network, the state file, and every revocation guarantee;
//! this file owns presentation (the Settings and About rows, the banner, the
//! question about update checks, the How to update card), the periodic wake
//! that asks the service to run an automatic check, and the user actions.
//!
//! - **No network at rest.** With checks off a startup worker may peek at
//!   stored state, clear a leftover result, and record that the question about
//!   checks was shown. None of these uses the network.
//! - **Nothing blocks the UI thread.** State writes and checks run on service
//!   workers; the window learns of them through one payload-free wake event and
//!   then pulls the retained completion, which the service revalidates against
//!   revocation at that moment.
//! - **Only the primary process schedules** automatic checks; the daily cap and
//!   single-flight rules are enforced by the service's durable reservation
//!   either way.
//! - **Every action is a Settings row.** The banner, the command palette
//!   entries and the About button are shortcuts to the same
//!   [`App::apply_update_action`].
//!
//! Windows, macOS and Linux share this code. The banner's pointer targets are
//! computed against the top bar origin; device behavior on each platform is a
//! hands-on acceptance item.

use std::cell::OnceCell;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::*;
use crate::settings::{
    SettingEdit, UPDATE_CHECKS_ENABLED_ENV, UpdateChecksSource, config_states_update_checks,
    resolve_vote,
};
use crate::update::channel::{self, Channel, INSTALL_GUIDE_URL};
use crate::update::consent::{Decision, Eligibility};
use crate::update::gate::ManualRequest;
use crate::update::outcome::Trigger;
use crate::update::policy::{self, Announce};
use crate::update::runtime;
use crate::update::service::{
    CLIENT_COMPILED, CheckRun, Completion, SpawnRefused, StateWrite, UpdateService, WriteDone,
};
use crate::update::state::{NoticeState, UpdateState};
use crate::update::version::Version;
use crate::update::view::{
    BannerLayout, BannerZone, Inputs, ManualOutcome, UpdateAction, banner_layout,
};

/// The first automatic check waits this long after the window opens.
const STARTUP_DELAY: Duration = Duration::from_secs(45);
/// Enabling from Settings or the card checks soon, but not instantly.
const ENABLE_DELAY: Duration = Duration::from_secs(5);
/// A denied or contended attempt looks again no sooner than this.
const RETRY_DELAY: Duration = Duration::from_secs(60);
/// While a newer version is unsettled, how often to look whether its notice is
/// due again. Short of a day because this clock can stop while the machine
/// sleeps; the day itself is counted in wall time.
const NOTICE_RECHECK: Duration = Duration::from_secs(3600);
/// How long the banner stays up, counting only time in a focused window.
pub(in crate::native) const BANNER_LIFETIME: Duration = Duration::from_secs(30);

const CONFIG_WRITE_NOTICE: &str = "Update checks stay off: the setting could not be saved. \
                                   Settings, Updates can turn them on.";

/// The banner for a newer release. Presentation only.
#[derive(Clone, Copy, Debug)]
pub(in crate::native) struct Banner {
    version: Version,
    generation: u64,
    /// Screen time left, as of `focused_since`.
    remaining: Duration,
    /// Since when the window has had focus; `None` pauses the countdown.
    focused_since: Option<Instant>,
}

impl Banner {
    fn expires_at(&self) -> Option<Instant> {
        self.focused_since.map(|since| since + self.remaining)
    }

    fn focus_changed(&mut self, focused: bool, now: Instant) {
        if let Some(since) = self.focused_since.take() {
            self.remaining = self
                .remaining
                .saturating_sub(now.saturating_duration_since(since));
        }
        self.focused_since = focused.then_some(now);
    }
}

/// Where the question about update checks is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native) enum ConsentFlow {
    Idle,
    /// The once-only marker is being written; the card opens only if it lands.
    AwaitingMarker,
    /// The marker landed; the card opens as soon as no other overlay is open.
    ReadyToOpen,
    /// The card is (or was) on screen.
    Presented,
}

pub(in crate::native) struct UpdateUi {
    service: Arc<UpdateService>,
    window: Option<u64>,
    vote_enabled: bool,
    source: UpdateChecksSource,
    provisional: bool,
    /// This is the first window of an ordinary launch (see
    /// [`App::update_note_launch`]).
    ordinary_launch: bool,
    /// Something was typed or pasted into this window's terminal, so it is too
    /// late to ask at this launch.
    typed: bool,
    consent: ConsentFlow,
    /// The question waits for the stored state to be read.
    question_pending: bool,
    /// Sequence numbers are shared by completions and state writes; each kind
    /// is tracked on its own so a late event for one never hides the other.
    seen_completion: u64,
    seen_write: u64,
    manual: Option<ManualOutcome>,
    manual_seq: u64,
    manual_generation: Option<u64>,
    manual_skipped: bool,
    pending_skip: Option<Version>,
    mirror: Option<UpdateState>,
    cached: Option<Version>,
    cached_generation: Option<u64>,
    channel: OnceCell<Channel>,
    banner: Option<Banner>,
    /// A newer release waiting for the screen to be free of other overlays.
    pending_banner: Option<(Version, u64)>,
    /// When to look whether an unsettled version's notice is due again.
    notice_recheck: Option<Instant>,
    deadline: Option<Instant>,
    initial_delay: Option<Duration>,
    snapshot_seen: bool,
    swallow_banner_release: bool,
    repair_deadline: Option<Instant>,
    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    kit: crate::update::service::WindowTestKit,
    #[cfg(test)]
    opened_test: Option<String>,
    /// The time the next key press is taken to have.
    #[cfg(test)]
    key_time_test: Option<Instant>,
}

fn unix_now() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

impl UpdateUi {
    pub(in crate::native) fn new(settings: &Settings, provisional: bool) -> Self {
        #[cfg(test)]
        let kit = UpdateService::for_window_tests(settings.update_checks_enabled);
        #[cfg(test)]
        let service = Arc::clone(&kit.service);
        #[cfg(not(test))]
        let service = Arc::clone(UpdateService::shared());
        let vote = resolve_vote(
            settings.update_checks_enabled,
            std::env::var_os(UPDATE_CHECKS_ENABLED_ENV),
        );
        Self {
            service,
            window: None,
            vote_enabled: vote.enabled,
            source: vote.source,
            provisional,
            ordinary_launch: false,
            typed: false,
            consent: ConsentFlow::Idle,
            question_pending: false,
            seen_completion: 0,
            seen_write: 0,
            manual: None,
            manual_seq: 0,
            manual_generation: None,
            manual_skipped: false,
            pending_skip: None,
            mirror: None,
            cached: None,
            cached_generation: None,
            channel: OnceCell::new(),
            banner: None,
            pending_banner: None,
            notice_recheck: None,
            deadline: None,
            initial_delay: None,
            snapshot_seen: false,
            swallow_banner_release: false,
            repair_deadline: None,
            #[cfg(test)]
            kit,
            #[cfg(test)]
            opened_test: None,
            #[cfg(test)]
            key_time_test: None,
        }
    }

    /// The window exists: register its vote. Called once, right after the
    /// window's identity is minted.
    pub(in crate::native) fn bind_window(&mut self, id: u64) {
        self.window = Some(id);
        self.service.set_window_vote(id, self.vote_enabled);
    }

    /// The install channel. Detected (bounded local reads) the first time
    /// Settings or How to update needs it, never at start-up.
    fn channel(&self) -> Channel {
        *self.channel.get_or_init(channel::detect_current)
    }

    /// The channel if it is already known, else the neutral one, so surfaces
    /// that do not show the steps (the banner, the palette) never trigger the
    /// detection.
    fn channel_if_known(&self) -> Channel {
        self.channel.get().copied().unwrap_or(Channel::Other)
    }

    /// Whether to ask, given the config file. `config` is `None` when its path
    /// cannot be resolved, in which case an answer could not be saved.
    fn eligibility(&self, config: Option<&Path>) -> Eligibility {
        let unanswered = self
            .mirror
            .as_ref()
            .is_some_and(|state| !state.notice.is_some_and(NoticeState::asked));
        let setting_unwritten = !self.vote_enabled
            && config.is_some_and(|path| config_states_update_checks(path) == Some(false));
        Eligibility {
            ordinary_launch: self.ordinary_launch,
            typed: self.typed,
            unanswered,
            setting_unwritten,
            primary: runtime::is_primary(),
            provisional: self.provisional,
            env_set: self.source == UpdateChecksSource::Environment,
            compiled: CLIENT_COMPILED,
        }
    }

    fn refresh_mirror(&mut self) {
        if let Some((state, cached, generation)) = self.service.display_snapshot() {
            self.mirror = state;
            self.cached = cached;
            self.cached_generation = Some(generation);
        }
    }

    /// Whether the banner is currently up.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(in crate::native) fn banner_version(&self) -> Option<Version> {
        self.banner.map(|banner| banner.version)
    }

    /// The soonest instant this window needs a wake for update work.
    pub(in crate::native) fn wake_deadline(&self) -> Option<Instant> {
        [
            self.deadline,
            self.repair_deadline,
            self.notice_recheck,
            self.banner.and_then(|banner| banner.expires_at()),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The banner's text and zones for `columns`, while it is up.
    pub(in crate::native) fn banner_layout(&self, columns: usize) -> Option<BannerLayout> {
        self.banner
            .filter(|banner| self.service.generation_is_current(banner.generation))
            .map(|banner| banner_layout(banner.version, columns))
    }

    pub(in crate::native) fn banner_signature(&self) -> Option<String> {
        self.banner
            .filter(|banner| self.service.generation_is_current(banner.generation))
            .map(|banner| banner_layout(banner.version, usize::MAX).text)
    }

    fn inputs(&self) -> Inputs {
        self.inputs_with(self.channel_if_known())
    }

    fn inputs_with(&self, channel: Channel) -> Inputs {
        let now = unix_now();
        let ago = |at: u64| now.map(|now| now.saturating_sub(at));
        let state = self.mirror.as_ref();
        let manual = self.manual.as_ref().filter(|_| {
            self.manual_generation
                .is_none_or(|tag| self.service.generation_is_current(tag))
        });
        let checked_ago = match manual {
            Some(ManualOutcome::Done(report)) => ago(report.checked_at),
            _ => state
                .map(|state| state.last_attempt)
                .filter(|at| *at != 0)
                .and_then(ago),
        };
        Inputs {
            compiled: CLIENT_COMPILED,
            enabled: self.vote_enabled,
            source: self.source,
            checking: self.service.is_checking(),
            manual: manual.cloned(),
            cached: self.cached.filter(|_| {
                self.service.auto_allowed()
                    && self
                        .cached_generation
                        .is_some_and(|tag| self.service.generation_is_current(tag))
            }),
            checked_ago,
            running: Version::running(),
            skipped: state.and_then(|state| state.skipped),
            manual_skipped: self.manual_skipped,
            channel,
        }
    }

    /// Plan the next automatic check: due at the persisted schedule, no sooner
    /// than `delay` from `now`. Nothing is planned unless this process is the
    /// primary, this window votes on, and the client is compiled in.
    fn plan(&mut self, now: Instant, delay: Duration) {
        self.deadline = None;
        if !(runtime::is_primary() && self.vote_enabled && CLIENT_COMPILED && !self.provisional) {
            return;
        }
        if self.repair_deadline.is_none() {
            self.service.request_clock_repair(now);
            self.repair_deadline = Some(now + Duration::from_secs(3600));
        }
        let Some(state) = self.mirror.as_ref() else {
            return;
        };
        let due_in = match (Some(policy::next_due(state)), self.service.now_unix()) {
            (Some(next), Some(now_unix)) => next.saturating_sub(now_unix),
            _ => 0,
        };
        self.deadline = Some(now + delay.max(Duration::from_secs(due_in)));
        self.initial_delay = None;
    }
}

impl Drop for UpdateUi {
    fn drop(&mut self) {
        if let Some(window) = self.window {
            self.service.remove_window_vote(window);
        }
    }
}

impl App {
    /// The window exists and the settings are in force: register the vote and
    /// plan the first automatic check. Cheap and silent with checks off.
    pub(super) fn update_start(&mut self) {
        self.update.bind_window(self.process_window_id.0);
        if self.update.vote_enabled {
            self.update.initial_delay = Some(STARTUP_DELAY);
            let _ = self.update.service.request_snapshot();
            self.update.refresh_mirror();
            if let (Some(version), Some(tag)) = (self.update.cached, self.update.cached_generation)
            {
                self.consider_auto_banner(version, tag, Instant::now());
            }
            self.update.plan(Instant::now(), STARTUP_DELAY);
        }
    }

    /// Called right after the live settings were replaced (a reload, a Settings
    /// edit, a Save). Tells the service this window's effective value; turning
    /// checks off revokes in-flight work and clears what was on screen.
    pub(super) fn update_settings_applied(&mut self) {
        let was = self.update.vote_enabled;
        let vote = resolve_vote(
            self.settings.update_checks_enabled,
            std::env::var_os(UPDATE_CHECKS_ENABLED_ENV),
        );
        self.update.vote_enabled = vote.enabled;
        self.update.source = vote.source;
        if let Some(window) = self.update.window {
            self.update.service.set_window_vote(window, vote.enabled);
        }
        let now = Instant::now();
        if vote.enabled || vote.source == UpdateChecksSource::Environment {
            self.update.question_pending = false;
        }
        if (vote.enabled || vote.source == UpdateChecksSource::Environment)
            && matches!(
                self.update.consent,
                ConsentFlow::AwaitingMarker | ConsentFlow::ReadyToOpen | ConsentFlow::Presented
            )
        {
            if self.overlay.is_update_consent() {
                self.overlay.close();
            }
            self.update.consent = ConsentFlow::Presented;
            if vote.enabled {
                let _ = self
                    .update
                    .service
                    .spawn_write(StateWrite::Notice(NoticeState::Enabled));
            }
        }
        if was && !vote.enabled {
            self.update.deadline = None;
            self.update.repair_deadline = None;
            self.update.initial_delay = None;
            self.update.banner = None;
            self.update.pending_banner = None;
            self.update.notice_recheck = None;
            self.update.cached = None;
        } else if !was && vote.enabled {
            self.update.initial_delay = Some(ENABLE_DELAY);
            let _ = self.update.service.request_snapshot();
            self.update.refresh_mirror();
            self.update.plan(now, ENABLE_DELAY);
        }
        self.sync_update_surfaces();
    }

    /// Push the current update state to the Settings panel (and repaint if it
    /// changed what is visible).
    pub(in crate::native) fn sync_update_surfaces(&mut self) {
        // The panel's view is only ever read while Settings is open (and is
        // refreshed on every open), so nothing is computed for it otherwise.
        if !self.overlay.is_open() {
            return;
        }
        let view = self.update.inputs().panel_view();
        if self.overlay.set_update_view(view) {
            self.request_selection_redraw();
        }
    }

    /// Settings is about to open: show fresh state.
    pub(super) fn refresh_update_for_settings(&mut self) {
        let _ = self.update.service.request_snapshot();
        if self.update.vote_enabled {
            self.update.refresh_mirror();
        }
        let view = self.update.inputs_with(self.update.channel()).panel_view();
        self.overlay.set_update_view(view);
    }

    /// Per-window maintenance: open a waiting question or banner, expire the
    /// banner, and ask the service for an automatic check when one is due.
    pub(in crate::native) fn update_maintenance(&mut self, now: Instant) {
        if self.update.consent == ConsentFlow::ReadyToOpen
            && !self.update.vote_enabled
            && self.update.source != UpdateChecksSource::Environment
            && !self.overlay.is_open()
        {
            self.update.consent = ConsentFlow::Presented;
            self.overlay.open_update_consent();
            self.request_selection_redraw();
        }
        if self
            .update
            .banner
            .and_then(|banner| banner.expires_at())
            .is_some_and(|at| now >= at)
        {
            self.update.banner = None;
            if self.update.vote_enabled {
                self.update.notice_recheck = Some(now + NOTICE_RECHECK);
            }
            self.request_selection_redraw();
        }
        if let Some((version, generation)) = self.update.pending_banner
            && !self.overlay.is_open()
            && self.update.consent != ConsentFlow::AwaitingMarker
        {
            self.update.pending_banner = None;
            if self.update.service.generation_is_current(generation)
                && self.update.service.claim_banner(version)
            {
                self.present_banner(version, now, generation);
            }
        }
        if self.update.notice_recheck.is_some_and(|at| now >= at) {
            self.update.notice_recheck = None;
            self.update.refresh_mirror();
            if self.update.banner.is_none()
                && self.update.pending_banner.is_none()
                && let (Some(version), Some(generation)) =
                    (self.update.cached, self.update.cached_generation)
            {
                self.consider_auto_banner(version, generation, now);
            }
        }
        if self.update.repair_deadline.is_some_and(|at| now >= at)
            && runtime::is_primary()
            && self.update.vote_enabled
            && !self.update.provisional
        {
            self.update.service.request_clock_repair(now);
            self.update.repair_deadline = Some(now + Duration::from_secs(3600));
        }
        let due = self.update.deadline.is_some_and(|at| now >= at);
        if due {
            self.update.deadline = None;
            if runtime::is_primary() && self.update.vote_enabled && !self.update.provisional {
                match self.update.service.spawn_auto(|| {}) {
                    Ok(()) => {}
                    Err(_) => self.update.plan(now, RETRY_DELAY),
                }
            }
        }
    }

    pub(in crate::native) fn update_wake_deadline(&self) -> Option<Instant> {
        self.update.wake_deadline()
    }

    /// The service changed (a worker finished or a state write landed).
    pub(in crate::native) fn handle_update_changed(&mut self) {
        let now = Instant::now();
        let mut changed = false;
        let previous_due = self.update.mirror.as_ref().map(policy::next_due);
        let mut repaired = false;
        if let Some(completion) = self.update.service.completion()
            && completion.seq > self.update.seen_completion
        {
            self.update.seen_completion = completion.seq;
            self.take_update_completion(completion, now);
            changed = true;
        }
        for done in self.update.service.writes_since(self.update.seen_write) {
            self.update.seen_write = done.seq;
            repaired |= done.write == StateWrite::RepairClock && done.ok;
            self.take_update_write(done);
            changed = true;
        }
        self.update.refresh_mirror();
        if repaired && previous_due != self.update.mirror.as_ref().map(policy::next_due) {
            self.update.deadline = None;
        }
        if self.update.question_pending && self.update.service.display_snapshot().is_some() {
            self.update.question_pending = false;
            self.ask_about_update_checks();
            changed = true;
        }
        let _ = changed;
        if !self.update.snapshot_seen && self.update.service.display_snapshot().is_some() {
            self.update.snapshot_seen = true;
            if let (Some(version), Some(generation)) =
                (self.update.cached, self.update.cached_generation)
            {
                self.consider_auto_banner(version, generation, now);
            }
        }
        // After any worker ends (a finished check, or one the reservation
        // denied because another process already checked), look again at the
        // persisted schedule. An existing deadline is left alone.
        if self.update.deadline.is_none() && !self.update.service.is_checking() {
            let delay = if self.update.mirror.is_some() {
                self.update.initial_delay.take().unwrap_or(RETRY_DELAY)
            } else {
                RETRY_DELAY
            };
            self.update.plan(now, delay);
        }
        // The Checking... line also changes when a worker starts or ends
        // without a new completion, so always refresh what is on screen.
        self.sync_update_surfaces();
        self.request_selection_redraw();
    }

    fn take_update_completion(&mut self, completion: Completion, now: Instant) {
        match &completion.run {
            CheckRun::Done(report) => {
                if completion.trigger == Trigger::Manual {
                    self.update.manual = ManualOutcome::from_run(&completion.run);
                    self.update.manual_seq = completion.seq;
                    self.update.manual_generation = completion.generation;
                    self.update.manual_skipped = false;
                    if let Some(version) = report.newer {
                        // The user asked, so the banner is always shown for it.
                        self.update.service.release_banner();
                        if let Some(generation) = completion.generation
                            && self.update.service.claim_banner(version)
                        {
                            self.present_banner(version, now, generation);
                        }
                    }
                } else if let Some(version) = report.newer {
                    self.update.refresh_mirror();
                    if let Some(generation) = completion.generation {
                        self.consider_auto_banner(version, generation, now);
                    }
                }
            }
            CheckRun::Denied(_) if completion.trigger == Trigger::Manual => {
                self.update.manual = ManualOutcome::from_run(&completion.run);
                self.update.manual_seq = completion.seq;
                self.update.manual_generation = completion.generation;
                self.update.manual_skipped = false;
            }
            CheckRun::Denied(_) | CheckRun::Dropped => {}
        }
    }

    fn take_update_write(&mut self, done: WriteDone) {
        if let StateWrite::Skip(version) = done.write {
            let ours = self.update.pending_skip == Some(version);
            if ours {
                self.update.pending_skip = None;
            }
            if done.ok {
                if done.seq > self.update.manual_seq
                    && matches!(&self.update.manual, Some(ManualOutcome::Done(report)) if report.newer == Some(version))
                {
                    self.update.manual_skipped = true;
                }
                let later_manual = self.update.manual_seq > done.seq
                    && matches!(&self.update.manual, Some(ManualOutcome::Done(report)) if report.newer == Some(version));
                if !later_manual
                    && self
                        .update
                        .banner
                        .is_some_and(|banner| banner.version == version)
                {
                    self.update.banner = None;
                }
                if self
                    .update
                    .pending_banner
                    .is_some_and(|(pending, _)| pending == version)
                {
                    self.update.pending_banner = None;
                }
            } else if ours {
                self.raise_open_notice("Couldn't save the skipped version. Try again.".to_owned());
            }
        }
        if done.write == StateWrite::Ask && self.update.consent == ConsentFlow::AwaitingMarker {
            if self.update.vote_enabled || self.update.source == UpdateChecksSource::Environment {
                self.update.consent = ConsentFlow::Presented;
            } else if !done.ok {
                // Fail closed and quietly: nothing was asked, checks stay off.
                self.update.consent = ConsentFlow::Idle;
                self.update.service.release_consent();
                tracing::debug!("update-check question: not recorded, so not asked");
            } else if self.update.typed {
                self.withdraw_update_question();
            } else {
                self.update.consent = ConsentFlow::ReadyToOpen;
            }
        }
    }

    /// An automatic result may become a banner: at most once a day per version
    /// until the user acts on it, never for a skipped version, never while
    /// checks are off.
    fn consider_auto_banner(&mut self, version: Version, generation: u64, now: Instant) {
        if !self.update.service.generation_is_current(generation) {
            return;
        }
        let Some(running) = Version::running() else {
            return;
        };
        if !self.update.vote_enabled || version <= running {
            return;
        }
        let verdict = match (self.update.mirror.as_ref(), self.update.service.now_unix()) {
            (Some(state), Some(now_unix)) => policy::announce(state, version, now_unix),
            _ => Announce::Now,
        };
        match verdict {
            Announce::Settled => return,
            Announce::Later(secs) => {
                self.update.notice_recheck =
                    Some(now + NOTICE_RECHECK.min(Duration::from_secs(secs)));
                return;
            }
            Announce::Now => {}
        }
        if self.overlay.is_open() || self.update.consent == ConsentFlow::AwaitingMarker {
            self.update.pending_banner = Some((version, generation));
            return;
        }
        if self.update.service.claim_banner(version) {
            self.present_banner(version, now, generation);
        } else {
            // Another window is showing it.
            self.update.notice_recheck = Some(now + NOTICE_RECHECK);
        }
    }

    fn present_banner(&mut self, version: Version, now: Instant, generation: u64) {
        self.update.banner = Some(Banner {
            version,
            generation,
            remaining: BANNER_LIFETIME,
            focused_since: self.focused.then_some(now),
        });
        let _ = self
            .update
            .service
            .spawn_write(StateWrite::Announced(version));
        self.request_selection_redraw();
    }

    /// The window gained or lost focus: the banner's time runs only while the
    /// user can be looking at it.
    pub(super) fn update_focus_changed(&mut self, focused: bool) {
        if let Some(banner) = self.update.banner.as_mut() {
            banner.focus_changed(focused, Instant::now());
        }
    }

    /// Open `url` through the same allowlisted, argv-only opener the project
    /// links use.
    fn open_update_url(&mut self, url: &str) {
        if openable_hyperlink_uri(url) {
            #[cfg(test)]
            {
                self.update.opened_test = Some(url.to_owned());
            }
            #[cfg(not(test))]
            {
                let argv = super::platform_opener::open_default_argv(
                    super::platform_opener::OpenerOs::host(),
                    url,
                );
                self.spawn_open_or_notice(&argv);
            }
        }
    }

    /// The release the user can act on right now, if any.
    fn held_update(&self) -> Option<Version> {
        self.update.inputs().newer_rows()
    }

    /// Perform one update action. This is the only place that makes an
    /// explicit, user-initiated request.
    pub(in crate::native) fn apply_update_action(&mut self, action: UpdateAction) {
        match action {
            UpdateAction::CheckNow => {
                if !CLIENT_COMPILED {
                    return;
                }
                let request = ManualRequest::user_initiated();
                match self.update.service.spawn_manual(request, || {}) {
                    Ok(()) => {
                        self.update.manual = None;
                        self.update.manual_skipped = false;
                    }
                    Err(SpawnRefused::AlreadyRunning) => self.raise_neutral_notice(
                        "A check is already running. Try again in a moment.".to_owned(),
                    ),
                    Err(SpawnRefused::ThreadUnavailable) => self.raise_neutral_notice(
                        "Couldn't start the check: the system refused a new thread.".to_owned(),
                    ),
                }
            }
            UpdateAction::ViewRelease => {
                if let Some(version) = self.held_update() {
                    let url = version.release_url();
                    self.open_update_url(&url);
                }
            }
            UpdateAction::SkipVersion => {
                if let Some(version) = self.held_update()
                    && self.update.pending_skip.is_none()
                {
                    match self.update.service.spawn_write(StateWrite::Skip(version)) {
                        Ok(()) => self.update.pending_skip = Some(version),
                        Err(_) => self.raise_open_notice(
                            "Couldn't save the skipped version. Try again.".to_owned(),
                        ),
                    }
                }
            }
            UpdateAction::HowToUpdate => {
                self.flush_pending_overlay_settings();
                if self.search.is_open() {
                    self.close_search(true);
                }
                self.reset_pointer_state_for_overlay();
                let steps = self.update.channel().steps();
                self.overlay.open_update_steps(steps);
            }
            UpdateAction::CopyCommand => {
                if let Some(command) = self.update.channel().steps().copy_text() {
                    match self.clipboard.write_text(&command) {
                        Some(()) => self.overlay.note_update_command_copied(),
                        None => self.raise_open_notice("Couldn't copy the command.".to_owned()),
                    }
                }
            }
            UpdateAction::InstallGuide => self.open_update_url(INSTALL_GUIDE_URL),
        }
        self.sync_update_surfaces();
        self.request_selection_redraw();
    }

    // ----- the question about update checks -----

    /// Called once for the process's first window. `ordinary` is false when it
    /// was started to run a command or to attach to a session; those launches,
    /// later windows and later processes never ask. The question opens now, or
    /// after the welcome card when that is on screen.
    #[cfg_attr(test, allow(dead_code))]
    pub(in crate::native) fn update_note_launch(&mut self, ordinary: bool) {
        self.update.ordinary_launch = ordinary;
        if !self.overlay.is_onboarding() {
            self.ask_about_update_checks();
        }
    }

    /// Ask whether to check for updates, if everything in [`Eligibility`]
    /// holds. The once-only marker is written first, on a worker, and the card
    /// opens only if that write lands.
    pub(in crate::native) fn ask_about_update_checks(&mut self) {
        if !self.update.ordinary_launch || self.update.typed || !CLIENT_COMPILED {
            return;
        }
        if self.update.service.display_snapshot().is_none() {
            self.update.question_pending = self.update.service.request_snapshot().is_ok();
            return;
        }
        self.update.refresh_mirror();
        let config = self.settings_reloader.config_path();
        if !self.update.eligibility(config).asks() || !self.update.service.claim_consent() {
            return;
        }
        match self.update.service.spawn_write(StateWrite::Ask) {
            Ok(()) => self.update.consent = ConsentFlow::AwaitingMarker,
            Err(_) => self.update.service.release_consent(),
        }
    }

    /// The time of the key press being handled.
    pub(super) fn update_key_time(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.update.key_time_test {
            return now;
        }
        Instant::now()
    }

    /// The user started working in this window's terminal. A question that is
    /// not on screen yet waits for the next launch; one that is on screen loses
    /// its selection (a paste can reach the terminal behind it).
    pub(super) fn note_typing_before_update_question(&mut self) {
        self.overlay
            .note_typing_at_update_question(self.update_key_time());
        if self.update.typed {
            return;
        }
        self.update.typed = true;
        self.update.question_pending = false;
        if self.update.consent == ConsentFlow::ReadyToOpen {
            self.withdraw_update_question();
        }
    }

    /// The marker was written but the card never opened: take it back.
    fn withdraw_update_question(&mut self) {
        self.update.consent = ConsentFlow::Idle;
        let _ = self.update.service.spawn_write(StateWrite::Unask);
    }

    /// The question was answered. No thanks records the choice; Yes writes the
    /// setting first and only then records it, and the live apply registers the
    /// vote and plans the first check.
    pub(super) fn apply_update_consent(&mut self, decision: Decision) {
        self.update.consent = ConsentFlow::Presented;
        match decision {
            Decision::KeepOff => {
                let _ = self
                    .update
                    .service
                    .spawn_write(StateWrite::Notice(NoticeState::Declined));
            }
            Decision::Enable => {
                let edit = SettingEdit {
                    key: "update_checks_enabled",
                    env: UPDATE_CHECKS_ENABLED_ENV,
                    value: "on".to_owned(),
                };
                match self.write_overlay_settings(&[edit]) {
                    Ok(_) => {
                        let _ = self
                            .update
                            .service
                            .spawn_write(StateWrite::Notice(NoticeState::Enabled));
                    }
                    Err(error) => {
                        tracing::warn!(error = %error, "update-check setting could not be saved");
                        self.raise_open_notice(CONFIG_WRITE_NOTICE.to_owned());
                    }
                }
            }
        }
        self.request_selection_redraw();
    }

    // ----- the banner on screen -----

    /// Paint the banner over grid row 0 (the same bar the transient notices
    /// use). A no-op when it is not up.
    pub(in crate::native) fn paint_update_banner_cells(&self, snapshot: &mut Snapshot) {
        if !self.update_banner_owns_notice_row() {
            return;
        }
        let columns = snapshot.dimensions.columns;
        if columns == 0 || snapshot.dimensions.rows == 0 {
            return;
        }
        let Some(layout) = self.update.banner_layout(columns) else {
            return;
        };
        let mut attrs = crate::core::Attrs::default();
        attrs.foreground = crate::core::Color::Indexed(15);
        attrs.background = crate::core::Color::Indexed(4);
        for column in 0..columns {
            snapshot.cells[column] = crate::core::Cell::new(' ', attrs);
        }
        crate::native::overlay::write_text(
            snapshot,
            0,
            layout.origin,
            columns.saturating_sub(layout.origin),
            &layout.text,
            attrs,
        );
    }

    /// The text that keys the render cache while the banner is up.
    pub(in crate::native) fn update_banner_signature(&self) -> Option<String> {
        self.update_banner_owns_notice_row()
            .then(|| self.update.banner_signature())
            .flatten()
    }

    /// A pointer press or release over the banner. Returns true when the event
    /// belongs to the banner (a press on one of its zones, or the paired
    /// release); anywhere else on row 0 it is not consumed and reaches the
    /// terminal as usual.
    pub(super) fn handle_update_banner_button(
        &mut self,
        state: ElementState,
        button: WinitMouseButton,
    ) -> bool {
        if button != WinitMouseButton::Left {
            return false;
        }
        if state == ElementState::Released {
            return std::mem::take(&mut self.update.swallow_banner_release);
        }
        self.update.swallow_banner_release = false;
        if !self.update_banner_owns_notice_row() {
            return false;
        }
        if self
            .update
            .banner_layout(self.tab_bar_grid_cols())
            .is_none()
        {
            return false;
        }
        let Some(zone) = self.update_banner_zone_under_pointer() else {
            return false;
        };
        self.update.swallow_banner_release = true;
        // Any action on the notice settles this version: it does not come back.
        if let Some(banner) = self.update.banner {
            self.update.notice_recheck = None;
            let _ = self
                .update
                .service
                .spawn_write(StateWrite::Notified(banner.version));
        }
        match zone {
            BannerZone::HowToUpdate => self.apply_update_action(UpdateAction::HowToUpdate),
            BannerZone::ViewRelease => self.apply_update_action(UpdateAction::ViewRelease),
            BannerZone::SkipVersion => self.apply_update_action(UpdateAction::SkipVersion),
            BannerZone::Dismiss => {
                self.update.banner = None;
                self.request_selection_redraw();
            }
        }
        true
    }

    fn update_banner_zone_under_pointer(&self) -> Option<BannerZone> {
        let point = self.overlay_pointer_cell()?;
        if point.row != 0 {
            return None;
        }
        self.update
            .banner_layout(self.tab_bar_grid_cols())?
            .zone_at(point.column)
    }

    // ----- shortcuts -----

    /// The Command Palette's update entries: Check for updates is always
    /// offered (when the client is compiled in); How to update, View release and
    /// Skip this version only while a newer release is held.
    pub(super) fn update_palette_rows(&self) -> crate::native::palette_overlay::UpdatePaletteRows {
        crate::native::palette_overlay::UpdatePaletteRows {
            check: CLIENT_COMPILED,
            release: CLIENT_COMPILED && self.held_update().is_some(),
        }
    }

    /// Test seam: the effective vote and where it came from.
    #[cfg(test)]
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(in crate::native) fn update_vote_for_test(&self) -> (bool, UpdateChecksSource) {
        (self.update.vote_enabled, self.update.source)
    }
}

#[cfg(test)]
#[cfg_attr(not(feature = "update-check"), allow(dead_code))]
impl App {
    pub(in crate::native) fn share_update_service_for_test(&mut self, service: Arc<UpdateService>) {
        if let Some(window) = self.update.window {
            self.update.service.remove_window_vote(window);
        }
        self.update.service = service;
        if let Some(window) = self.update.window {
            self.update
                .service
                .set_window_vote(window, self.update.vote_enabled);
        }
    }

    pub(in crate::native) fn update_service_for_test(&self) -> &Arc<UpdateService> {
        &self.update.service
    }

    pub(in crate::native) fn update_transport_for_test(
        &self,
    ) -> Arc<crate::update::service::OfflineTransport> {
        Arc::clone(&self.update.kit.transport)
    }

    pub(in crate::native) fn update_scratch_path_for_test(&self) -> std::path::PathBuf {
        self.update.kit.scratch.path().to_path_buf()
    }

    pub(in crate::native) fn update_state_dir_exists_for_test(&self) -> bool {
        self.update.kit.scratch.path().join("state").exists()
    }

    /// Make this the first window of an ordinary launch, without asking yet.
    pub(in crate::native) fn make_ordinary_launch_for_test(&mut self) {
        self.update.ordinary_launch = true;
        runtime::set_primary(true);
    }

    pub(in crate::native) fn set_update_key_time_for_test(&mut self, now: Instant) {
        self.update.key_time_test = Some(now);
    }

    pub(in crate::native) fn set_update_channel_for_test(&mut self, channel: Channel) {
        self.update.channel = OnceCell::from(channel);
    }

    pub(in crate::native) fn update_consent_flow_for_test(&self) -> ConsentFlow {
        self.update.consent
    }

    pub(in crate::native) fn update_opened_for_test(&self) -> Option<&str> {
        self.update.opened_test.as_deref()
    }

    pub(in crate::native) fn banner_columns_for_test(&self) -> usize {
        self.tab_bar_grid_cols()
    }

    pub(in crate::native) fn update_banner_for_test(&self) -> Option<Version> {
        self.update
            .banner
            .filter(|banner| self.update.service.generation_is_current(banner.generation))
            .map(|banner| banner.version)
    }

    pub(in crate::native) fn reset_update_schedule_for_test(&mut self, now: Instant) {
        self.update.deadline = None;
        self.update.repair_deadline = None;
        self.update.mirror = None;
        let _ = self.update.service.request_snapshot();
        self.update.plan(now, Duration::ZERO);
    }

    pub(in crate::native) fn update_deadline_for_test(&self) -> Option<Instant> {
        self.update.deadline
    }

    /// Run one automatic check the way the scheduler would, and wait for it.
    pub(in crate::native) fn run_due_auto_check_for_test(&mut self) {
        self.force_update_deadline_due_for_test();
        self.update_maintenance(Instant::now());
        self.pump_update_until_for_test(|app| !app.update_service_for_test().is_checking());
        // Let the banner's own state write (if any) land too.
        self.update_service_for_test().wait_for_test_workers();
        self.handle_update_changed();
    }

    pub(in crate::native) fn banner_button_for_test(&mut self, state: ElementState) -> bool {
        self.handle_update_banner_button(state, WinitMouseButton::Left)
    }

    pub(in crate::native) fn update_channel_known_for_test(&self) -> bool {
        self.update.channel.get().is_some()
    }

    pub(in crate::native) fn update_status_for_test(&self) -> String {
        self.update.inputs().status()
    }

    pub(in crate::native) fn force_update_deadline_due_for_test(&mut self) {
        self.update.deadline = Some(Instant::now());
    }

    /// Pump the update events until `done` holds (a worker finished, a write
    /// landed), as the event loop would.
    ///
    /// A worker retains its outcome and only then clears its in-flight flag,
    /// so a predicate such as "no check is running" can turn true between the
    /// handler run and the predicate read of one iteration. The outcome would
    /// then be left unhandled. One more handler run after the predicate holds
    /// consumes anything that arrived in that window.
    pub(in crate::native) fn pump_update_until_for_test(
        &mut self,
        done: impl Fn(&mut App) -> bool,
    ) {
        let give_up = Instant::now() + Duration::from_secs(10);
        loop {
            self.handle_update_changed();
            if done(self) {
                self.handle_update_changed();
                return;
            }
            assert!(Instant::now() < give_up, "update work never settled");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(in crate::native) fn update_banner_layout_for_test(
        &self,
        columns: usize,
    ) -> Option<BannerLayout> {
        self.update.banner_layout(columns)
    }

    pub(in crate::native) fn config_path_for_test(&self) -> Option<std::path::PathBuf> {
        self.settings_reloader.config_path().map(Path::to_path_buf)
    }

    pub(in crate::native) fn apply_unsaved_external_edit_for_test(
        &mut self,
        edit: impl FnOnce(&mut Settings),
    ) {
        self.apply_unsaved_external_edit(|settings| {
            edit(settings);
            true
        });
    }

    pub(in crate::native) fn overlay_is_update_consent_for_test(&self) -> bool {
        self.overlay.is_update_consent()
    }

    pub(in crate::native) fn drive_overlay_release_key_for_test(&mut self, logical: WinitKey) {
        self.handle_overlay_key(&logical, KeyEventType::Release);
    }

    pub(in crate::native) fn palette_entry_labels_for_test(&mut self) -> Vec<String> {
        self.open_command_palette_overlay();
        let labels = self.overlay.palette_entry_labels_for_test();
        self.overlay.close();
        labels
    }

    pub(in crate::native) fn open_about_for_test(&mut self) {
        self.open_settings_overlay_for_test();
        self.overlay.open_about_for_test();
    }
}
