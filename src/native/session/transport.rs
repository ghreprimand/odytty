// SPDX-License-Identifier: GPL-3.0-only
//! Session transports: what backs a session's I/O, how one is constructed, and
//! every operation that speaks to a backend.
//!
//! A session is backed by a locally spawned PTY (the default on every platform,
//! and the only production backing on Windows, where it is ConPTY), by an
//! attached detached-session host over a Unix socket, or - in test builds only -
//! by a headless stand-in with no OS child. This module owns source selection,
//! construction, the local and remote spawn paths, attach and reattach, image
//! upload, reconnect classification, and the backend half of resize. The model
//! is always resized before its backend.

#[cfg(unix)]
use super::SNAPSHOT_DEADLINE;
use super::model::{Session, SessionToken, Tab, WorkspaceSet};
#[cfg(unix)]
use super::persistence::per_connection_attach_budget;
use super::resize_retry::ResizeRetry;
use super::upload_lifecycle::UploadLedger;
use crate::connection_hosts::ConnectionHost;
use crate::core::{Snapshot, Terminal};
use crate::native::app::{CursorBlinkState, SynchronizedOutputHold};
#[cfg(unix)]
use crate::native::attach::{
    AttachClient, attach_input_writer, resolve_session_socket, spawn_attach_pump,
};
#[cfg(not(test))]
use crate::native::event_waker::EventWaker;
use crate::native::layout::{PaneRect, grid_dims_for_rect, layout_rects};
use crate::native::output_recorder::RecorderHandle;
use crate::native::pty::{PtyWriter, spawn_pty_pump};
use crate::native::search_ui::SearchUi;
use crate::native::viewport::Viewport;
use crate::pty::{ForegroundJob, PtySession};
use crate::selection::{AbsoluteSelectionState, ClickTracker, PointerDrag};
use crate::ssh_connect::{
    RemoteSshOptions, SshCommand, ssh_command_for_host_with_options, ssh_tab_title,
};
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Apply the local-PTY backend capabilities onto a freshly-created terminal
/// model. Called from EVERY local-pane creation path so the wiring can't drift:
///   * [`WorkspaceSet::insert_local_session_with`] - the split / new-tab path.
///   * [`crate::native::run_native`] - the startup pane (hand-built in `run_native`).
///
/// Currently propagates one capability: whether the backend reflows on resize
/// without repainting (bundled ConPTY on Windows = true; POSIX PTY = false).
/// On a POSIX PTY this is false (= the model default), which is why a missing
/// call is invisible on Linux/macOS and only Windows exposes a drift - keep
/// this funnel the single source of truth and guard it on Windows CI via the
/// setter/getter/behavior tie + the per-path pane tests.
pub(in crate::native) fn apply_local_backend_caps(model: &mut Terminal, session: &PtySession) {
    model.set_reflow_without_repaint(session.reflows_without_repaint());
}

pub(in crate::native) fn seed_initial_working_directory(model: &mut Terminal, cwd: Option<&Path>) {
    let cwd = match cwd {
        Some(path) => path.to_path_buf(),
        None => match std::env::current_dir() {
            Ok(path) => path,
            Err(_) => return,
        },
    };
    model.seed_working_directory(cwd.to_string_lossy().into_owned());
}

/// What backs a session's I/O. The default is a locally-spawned PTY (the
/// byte-identical path that everything used before Phase 2); an attached session
/// is instead backed by a socket to a detached session-host. Input is *not*
/// routed here - it flows through `Session::writer`, which for an attached
/// session is an [`AttachInputWriter`](crate::native::attach::AttachInputWriter) boxed
/// into the same [`PtyWriter`] type, so the app-side input path is identical.
/// This enum routes the two operations that genuinely differ by backing:
/// **resize** (TIOCSWINSZ vs. a `Resize` frame) and **close** (kill+reap vs. a
/// clean `Detach` that keeps the host session alive for later reattach).
pub(in crate::native) enum SessionSource {
    /// Locally-spawned PTY - the default, byte-identical path.
    Local { pty: Arc<Mutex<PtySession>> },
    /// Attached to a detached session-host over a per-user unix socket. The
    /// client is shared with the input writer so input/resize/detach serialize
    /// through one socket lock. Unix-only: the detached session-host transport is
    /// `#[cfg(unix)]`, so on Windows a session is always `Local` and every match
    /// on this enum is exhaustive with the `Local` arm alone.
    #[cfg(unix)]
    Attached { client: Arc<Mutex<AttachClient>> },
    /// Test-only headless source (no OS child, PTY, pump, wake pipe, or platform
    /// API). Pure App/UI tests need only a terminal model and a writable sink to
    /// satisfy [`App::new`], not a real shell; owning one made those tests
    /// inherit a real `PtySession`'s synchronous kill+wait teardown, which was
    /// the root cause of the macOS CI PTY-teardown wedge. This variant records
    /// resize geometry and reports an injectable foreground job so migrated
    /// tests keep their geometry/close assertions, while close/shutdown are
    /// immediate no-ops. Compiled out of production builds entirely.
    #[cfg(test)]
    Headless { session: Arc<HeadlessSession> },
}

/// Test-only backing state for [`SessionSource::Headless`]. Interior-mutable so
/// one `Arc` handle shared with a test can observe resize calls without a lock
/// dance, mirroring how a real fixture shares `Arc<Mutex<PtySession>>`.
#[cfg(test)]
pub(in crate::native) struct HeadlessSession {
    dimensions: Mutex<crate::core::Dimensions>,
    resize_calls: std::sync::atomic::AtomicUsize,
    /// Backend resizes still to refuse, for failed-resize retry tests.
    resize_failures: std::sync::atomic::AtomicUsize,
    cell_metrics: Mutex<Option<crate::core::CellMetrics>>,
    foreground_job: Mutex<ForegroundJob>,
}

#[cfg(test)]
impl HeadlessSession {
    pub(in crate::native) fn new(dimensions: crate::core::Dimensions) -> Self {
        Self {
            dimensions: Mutex::new(dimensions),
            resize_calls: std::sync::atomic::AtomicUsize::new(0),
            resize_failures: std::sync::atomic::AtomicUsize::new(0),
            cell_metrics: Mutex::new(None),
            foreground_job: Mutex::new(ForegroundJob::Unknown),
        }
    }

    /// Record a kernel-side resize exactly as the real PTY resize dispatch would,
    /// without any syscall: store the new dimensions and bump the call counter.
    pub(in crate::native) fn record_resize(&self, dimensions: crate::core::Dimensions) {
        if let Ok(mut current) = self.dimensions.lock() {
            *current = dimensions;
        }
        self.resize_calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Refuse the next `count` backend resizes, as a stalled transport would.
    pub(in crate::native) fn fail_next_resizes(&self, count: usize) {
        self.resize_failures
            .store(count, std::sync::atomic::Ordering::Relaxed);
    }

    /// [`Self::record_resize`] unless a refusal is pending; `false` when the
    /// resize was refused and nothing was recorded.
    pub(in crate::native) fn try_record_resize(&self, dimensions: crate::core::Dimensions) -> bool {
        use crate::atomic_update::AtomicUpdate;
        let refused = self
            .resize_failures
            .fetch_update_compat(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |pending| pending.checked_sub(1),
            )
            .is_ok();
        if !refused {
            self.record_resize(dimensions);
        }
        !refused
    }

    pub(in crate::native) fn record_cell_metrics(&self, metrics: crate::core::CellMetrics) {
        if let Ok(mut current) = self.cell_metrics.lock() {
            *current = Some(metrics);
        }
    }

    pub(in crate::native) fn dimensions(&self) -> crate::core::Dimensions {
        self.dimensions
            .lock()
            .map(|d| *d)
            .unwrap_or_else(|_| crate::core::Dimensions::new(1, 1))
    }

    pub(in crate::native) fn resize_call_count(&self) -> usize {
        self.resize_calls.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(in crate::native) fn cell_metrics(&self) -> Option<crate::core::CellMetrics> {
        self.cell_metrics.lock().ok().and_then(|m| *m)
    }

    pub(in crate::native) fn foreground_job(&self) -> ForegroundJob {
        self.foreground_job
            .lock()
            .map(|j| *j)
            .unwrap_or(ForegroundJob::Unknown)
    }

    /// Inject a foreground job so a migrated confirm-close test can exercise the
    /// running-job branch without a real child.
    pub(in crate::native) fn set_foreground_job(&self, job: ForegroundJob) {
        if let Ok(mut current) = self.foreground_job.lock() {
            *current = job;
        }
    }
}

/// A remote session's reconnect anchor: the resolved `ssh` argv, replayed into
/// the same tab slot after a transport drop. Replaying the stored argv makes a
/// reconnect byte-identical to the original launch, and it survives the host
/// being edited or removed from the saved hosts mid-session. It is the same
/// concept as a detached session-host's per-pane reattach id: both answer "how
/// does this pane come back". The tab title is not stored here; reconnect
/// reuses the same tab, whose title override persists across the drop.
pub(in crate::native) struct RemoteReconnect {
    command: SshCommand,
    /// Failed attempts since the last successful connect, so each failure
    /// notice says which attempt it reports.
    failed_attempts: u32,
}

impl RemoteReconnect {
    pub(in crate::native) fn new(command: SshCommand) -> Self {
        Self {
            command,
            failed_attempts: 0,
        }
    }
}

/// What the image paste-through path needs to upload a pasted clipboard
/// image to this session's remote host and clean up afterward.
///
/// Present ONLY on a remote *integrated* ssh session - that presence is the
/// trigger gate: a local shell and an integration-off plain-ssh tab both leave
/// it `None`, so image paste-through never engages there and their paste path
/// stays byte-identical. Holds the ssh destination + port and the connect
/// path's `ControlMaster` dir (so the upload multiplexes over the live master
/// with no second auth), plus the temp paths uploaded during the tab's life for
/// best-effort cleanup on close.
pub(in crate::native) struct RemoteUpload {
    destination: String,
    /// The connect route's explicit port override; `None` for an imported
    /// alias, whose port OpenSSH resolves from its own config.
    port: Option<u16>,
    // Read only by the not-`test` upload and cleanup argv builders; under
    // `cfg(test)` the confirm flow records the intended upload instead.
    #[cfg_attr(test, allow(dead_code))]
    control_dir: Option<std::path::PathBuf>,
    /// Remote temp paths this tab's uploads may have created, and whether the
    /// tab has closed. Shared with the async upload workers: a worker records
    /// its path, or removes the file itself once the tab has closed. Close
    /// takes the recorded paths for best-effort remote cleanup.
    uploaded: Arc<Mutex<UploadLedger>>,
}

impl RemoteUpload {
    pub(in crate::native) fn new(
        destination: String,
        port: Option<u16>,
        control_dir: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            destination,
            port,
            control_dir,
            uploaded: Arc::new(Mutex::new(UploadLedger::default())),
        }
    }

    pub(in crate::native) fn destination(&self) -> &str {
        &self.destination
    }

    pub(in crate::native) fn port(&self) -> Option<u16> {
        self.port
    }

    #[cfg(not(test))]
    pub(in crate::native) fn control_dir(&self) -> Option<&Path> {
        self.control_dir.as_deref()
    }

    /// A clonable handle to the upload ledger, handed to each async upload
    /// worker so it can record its remote path or clean it up after close.
    pub(in crate::native) fn uploaded_handle(&self) -> Arc<Mutex<UploadLedger>> {
        self.uploaded.clone()
    }
}

/// The self-contained bundle an image paste-through upload worker needs.
/// Every field is a cheap clone/handle, so the worker owns everything on its own
/// thread and never borrows the session set: it uploads over `ssh`, then writes
/// the remote path (on success) into `writer` or a one-line failure notice into
/// `terminal`, and wakes a redraw through `proxy`. Compiled out under
/// `cfg(test)`, where the confirm flow records the intended upload rather than
/// running the worker.
#[cfg(not(test))]
pub(in crate::native) struct RemoteUploadJob {
    pub(in crate::native) session: SessionToken,
    pub(in crate::native) destination: String,
    pub(in crate::native) port: Option<u16>,
    pub(in crate::native) control_dir: Option<std::path::PathBuf>,
    pub(in crate::native) uploaded: Arc<Mutex<UploadLedger>>,
    pub(in crate::native) terminal: Arc<Mutex<Terminal>>,
    pub(in crate::native) proxy: Option<EventWaker>,
}

/// What to do when a session's shell reaches EOF, given its child exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::native) enum ExitDisposition {
    /// Close the tab normally - the byte-identical path everything used before.
    Close,
    /// A remote transport drop: hold the tab open and offer reconnect.
    Reconnect,
}

/// Classify a remote session's shell exit from its child exit code.
///
/// OpenSSH's `ssh` client exits **255** on its own transport failures
/// (connection refused, host-key mismatch, or a link that drops mid-session), so
/// 255 is the reconnect trigger. A clean `0` (the user typed `exit`/`logout`),
/// any other remote-command code, and a missing code (`None` - a Unix signal
/// death, or a post-EOF Windows `STILL_ACTIVE` sentinel treated as "unknown")
/// all close normally. The rare case of the remote command itself exiting 255 is
/// an accepted false positive: the reconnect prompt is dismissable and
/// self-correcting, which is strictly better than today's silent close on every
/// drop. Classification only runs for sessions that carry reconnect state, so a
/// local shell is never affected.
pub(in crate::native) fn classify_remote_exit(code: Option<i32>) -> ExitDisposition {
    match code {
        Some(255) => ExitDisposition::Reconnect,
        _ => ExitDisposition::Close,
    }
}

const RECONNECT_BANNER: &str =
    "\r\n\x1b[1;33m connection dropped \x1b[0m  Enter: reconnect · Esc: close\r\n";

/// Painted when a reconnect attempt cannot respawn the session; the prompt
/// stays, so Enter retries and Esc closes as before. The first failure reads
/// `reconnect failed`; each later one adds its attempt number, so repeated
/// lines show that every Enter was a new attempt.
fn reconnect_failed_notice(attempt: u32) -> String {
    let label = if attempt > 1 {
        format!("reconnect failed (attempt {attempt})")
    } else {
        "reconnect failed".to_owned()
    };
    format!("\r\n\x1b[1;31m {label} \x1b[0m  Enter: retry · Esc: close\r\n")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PtyResizePolicy {
    FlushDirty,
    Never,
}

impl Session {
    /// Construct a locally-spawned (PTY-backed) session - the byte-identical
    /// path. The signature is unchanged from before Phase 2; the `pty` is
    /// wrapped into a [`SessionSource::Local`]. Test-only: the production local
    /// construction sites use [`Self::new_local_with_recorder`] so the pump and
    /// the session share one recorder handle. Tests that do not record use this
    /// shorter form (it mints its own empty, disabled handle).
    #[cfg(test)]
    pub(in crate::native) fn new(
        id: SessionToken,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        pty: Arc<Mutex<PtySession>>,
        pump_thread: Option<JoinHandle<()>>,
    ) -> Self {
        Self::from_parts(
            id,
            terminal,
            writer,
            SessionSource::Local { pty },
            pump_thread,
        )
    }

    /// Construct a test-only headless session backed by a [`HeadlessSession`]
    /// instead of a real PTY. No OS child, master/slave, pump thread, or wake
    /// pipe is created, so the session's teardown is a synchronous no-op and the
    /// fixture cannot inherit a real shell's kill+wait. The returned handle lets
    /// a test observe resize geometry or inject a foreground job.
    #[cfg(test)]
    pub(in crate::native) fn new_headless(
        id: SessionToken,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        headless: Arc<HeadlessSession>,
    ) -> Self {
        Self::from_parts(
            id,
            terminal,
            writer,
            SessionSource::Headless { session: headless },
            None,
        )
    }

    /// Construct a locally-spawned session that shares a pre-built recorder
    /// handle with its pump thread (so the pump's frames land in the same ring
    /// the App later scrubs). Used by the startup path and `insert_spawned_
    /// session`; the plain `Session::new` (which mints its own empty handle)
    /// stays for call sites that do not record.
    pub(in crate::native) fn new_local_with_recorder(
        id: SessionToken,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        pty: Arc<Mutex<PtySession>>,
        pump_thread: Option<JoinHandle<()>>,
        recorder: RecorderHandle,
    ) -> Self {
        Self::from_parts_with_recorder(
            id,
            terminal,
            writer,
            SessionSource::Local { pty },
            pump_thread,
            recorder,
        )
    }

    /// Construct an attached (session-host-backed) session. Input flows through
    /// `writer` (an [`AttachInputWriter`](crate::native::attach::AttachInputWriter)); the
    /// `client` backs resize/detach. Unix-only (the session-host transport is
    /// `#[cfg(unix)]`).
    #[cfg(unix)]
    pub(in crate::native) fn new_attached(
        id: SessionToken,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        client: Arc<Mutex<AttachClient>>,
        session_id: &str,
        pump_thread: Option<JoinHandle<()>>,
    ) -> Self {
        let mut session = Self::from_parts(
            id,
            terminal,
            writer,
            SessionSource::Attached { client },
            pump_thread,
        );
        // Record the host id so attach dedup can match a re-selected
        // session to its already-open tab.
        session.attached_session_id = Some(session_id.to_owned());
        session
    }

    #[cfg(any(test, unix))]
    fn from_parts(
        id: SessionToken,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        source: SessionSource,
        pump_thread: Option<JoinHandle<()>>,
    ) -> Self {
        Self::from_parts_with_recorder(
            id,
            terminal,
            writer,
            source,
            pump_thread,
            RecorderHandle::new(),
        )
    }

    fn from_parts_with_recorder(
        id: SessionToken,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        source: SessionSource,
        pump_thread: Option<JoinHandle<()>>,
        recorder: RecorderHandle,
    ) -> Self {
        let tab_title = crate::native::lock_recover(&terminal)
            .title()
            .map(ToOwned::to_owned)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "odytty".to_owned());
        let last_scrollback_trim_epoch =
            crate::native::lock_recover(&terminal).scrollback_trim_epoch();
        let (last_scrollback_pushes, scrollback_coordinate_baseline) = {
            let terminal = crate::native::lock_recover(&terminal);
            let (_, pushes, _) = terminal.screen().primary_scrollback_metrics();
            (
                pushes,
                super::presentation::ScrollbackCoordinateBaseline::read(terminal.screen()),
            )
        };
        Self {
            id,
            terminal,
            writer,
            source,
            pty_resize_dirty: false,
            resize_retry: ResizeRetry::default(),
            attached_session_id: None,
            pump_thread,
            recorder,
            tab_title,
            attention: crate::native::notifications::PaneAttention::default(),
            notify_when_command_finishes: false,
            monitors: crate::native::notifications::PaneMonitors::default(),
            needs_rebuild: true,
            last_render_signature: None,
            synchronized_output_hold: SynchronizedOutputHold::default(),
            last_presented_snapshot: None,
            last_presented_is_window_frame: false,
            multipane_presented: None,
            last_cursor_comparison_snapshot: None,
            last_presented_cursor_style: crate::core::CursorStyle::default(),
            last_presented_cursor_blinking: true,
            selection: AbsoluteSelectionState::default(),
            pointer_cell: None,
            hover_path_probe_key: None,
            hover_content_revision: None,
            pointer_px: None,
            #[cfg(test)]
            test_cell: None,
            #[cfg(test)]
            test_surface: None,
            #[cfg(test)]
            test_scale: None,
            hovered_hyperlink: None,
            hovered_path: None,
            hovered_path_cells: None,
            hovered_url: None,
            hovered_url_cells: None,
            hovered_button: None,
            #[cfg(test)]
            test_path_probe: crate::native::app::interactive_paths::MapProbe::default(),
            pointer_drag: PointerDrag::None,
            selection_block: false,
            drag_anchor_unit: None,
            clicks: ClickTracker::default(),
            last_selection_autoscroll: None,
            report_button: None,
            swallow_open_left_release: false,
            pressed_button: None,
            viewport: Viewport::default(),
            search: SearchUi::default(),
            hints: None,
            copy_mode: None,
            failed_nav_anchor: None,
            search_restore_viewport: None,
            last_scrollback_len: 0,
            last_scrollback_pushes,
            last_scrollback_trim_epoch,
            scrollback_coordinate_baseline,
            cursor_blink: CursorBlinkState::new(crate::native::app::CURSOR_BLINK_INTERVAL),
            cursor_anim_alpha: 1.0,
            cursor_ease_deadline: None,
            cursor_ease_phase_on: true,
            cursor_ease_toggle_at: None,
            cursor_anim_offset: [0.0, 0.0],
            cursor_slide_deadline: None,
            cursor_slide_start: None,
            cursor_slide_from_px: [0.0, 0.0],
            cursor_slide_cell: None,
            cursor_streak: crate::native::app::cursor_streak::CursorStreakState::default(),
            row_fade_starts: Vec::new(),
            last_output_pushes_for_fade: 0,
            row_fade_dimensions: None,
            row_fade_epoch: 0,
            row_fade_next_frame: None,
            scroll_frac_rows: 0.0,
            scroll_frac_offset: 0.0,
            glide_visual: 0.0,
            glide_active: false,
            glide_target: 0,
            glide_last_tick: None,
            glide_next_frame: None,
            reconnect: None,
            awaiting_reconnect: false,
            upload: None,
            remote_destination: None,
            launch_profile: None,
            profile_theme: None,
            read_only: false,
        }
    }

    /// The local PTY backing this session, or `None` for an attached session.
    /// Test-only seam (the production foreground-job query uses
    /// [`Self::foreground_job_running`]); tests read the concrete PTY through
    /// this, and an attached session has no local PTY.
    ///
    /// Available in every test build (not just Unix): the cross-platform
    /// pane-wiring guard reads the backend's resize cursor-authority capability
    /// through this on Windows CI, where the value (`true`) differs from the
    /// model default - the case Linux can't exercise. On Windows a session is
    /// always `Local` (the `Attached` variant is `#[cfg(unix)]`), so the match
    /// is exhaustive with the `Local` arm alone.
    #[cfg(test)]
    pub(in crate::native) fn local_pty(&self) -> Option<&Arc<Mutex<PtySession>>> {
        match &self.source {
            SessionSource::Local { pty } => Some(pty),
            #[cfg(unix)]
            SessionSource::Attached { .. } => None,
            SessionSource::Headless { .. } => None,
        }
    }

    /// The headless backing state, or `None` for a real-PTY or attached session.
    /// Test-only seam so a migrated fixture can assert recorded resize geometry
    /// or inject a foreground job without owning a real shell.
    #[cfg(test)]
    pub(in crate::native) fn headless_session(&self) -> Option<&Arc<HeadlessSession>> {
        match &self.source {
            SessionSource::Headless { session } => Some(session),
            SessionSource::Local { .. } => None,
            #[cfg(unix)]
            SessionSource::Attached { .. } => None,
        }
    }

    /// The session's foreground-job state, three-way. `Unknown` covers every
    /// case the job cannot be read: an attached session (the job lives in the
    /// remote host), a poisoned PTY lock, and every Windows ConPTY session,
    /// whose PTY never reports a foreground job.
    pub(in crate::native) fn foreground_job_state(&self) -> ForegroundJob {
        match &self.source {
            SessionSource::Local { pty } => pty
                .lock()
                .map_or(ForegroundJob::Unknown, |pty| pty.foreground_job()),
            #[cfg(unix)]
            SessionSource::Attached { .. } => ForegroundJob::Unknown,
            #[cfg(test)]
            SessionSource::Headless { session } => session.foreground_job(),
        }
    }

    /// True only when this is a local session whose foreground job is known to
    /// be running. The confirmation prompts use it, so `Unknown` (an attached
    /// session, a poisoned lock, Windows ConPTY) never raises a prompt;
    /// destructive paths that act without asking read
    /// [`Self::foreground_job_state`] and treat `Unknown` as busy.
    pub(in crate::native) fn foreground_job_running(&self) -> bool {
        self.foreground_job_state() == ForegroundJob::Running
    }
}

impl WorkspaceSet {
    pub(in crate::native) fn set_local_hostname(&mut self, local_hostname: Option<String>) {
        self.local_hostname = local_hostname;
        for session in self.sessions.values() {
            crate::native::lock_recover(&session.terminal)
                .set_local_hostname(self.local_hostname.clone());
        }
    }

    pub(in crate::native) fn local_hostname(&self) -> Option<&str> {
        self.local_hostname.as_deref()
    }

    /// Enable or disable output recording across every session, and remember the
    /// state so later-spawned sessions inherit it. Off by default; toggling off
    /// clears each session's ring (freeing memory). Cheap and idempotent - the
    /// plain path never calls this with `true`.
    pub(in crate::native) fn set_recording_enabled(&mut self, on: bool) {
        self.recording_enabled = on;
        for session in self.sessions.values() {
            session.recorder.set_enabled(on);
        }
    }

    /// Whether sessions created in this set start recording (test-only).
    #[cfg(test)]
    pub(in crate::native) fn recording_enabled_for_test(&self) -> bool {
        self.recording_enabled
    }

    pub(in crate::native) fn set_shell_integration_enabled(&mut self, on: bool) {
        self.shell_integration_enabled = on;
    }

    /// The East Asian Ambiguous width policy fresh plain local, ssh, and
    /// attached mirror models are born with (the window's global value).
    /// Existing sessions keep theirs; live changes reach them through the
    /// App's settings sweep.
    pub(in crate::native) fn set_birth_ambiguous_wide(&mut self, wide: bool) {
        self.ambiguous_wide = wide;
    }

    /// A decoupled clone of the **focused** session's recorded frames, oldest
    /// first, for the replay overlay to scrub. Empty when recording is off or
    /// nothing has been recorded yet.
    pub(in crate::native) fn active_recorder_frames(&self) -> Vec<Snapshot> {
        self.active().recorder.frames_clone()
    }

    /// Reconcile **every pane of every tab** to its laid-out cell dimensions
    /// within `content`, reflowing changed terminal models and flushing only
    /// backends whose grid/metrics became dirty. For an all-single-pane world
    /// every tab's lone leaf still spans `content`; multi-pane tabs derive each
    /// pane from its own sub-rect. An unchanged
    /// session is inert instead of receiving a redundant PTY/ConPTY resize.
    ///
    /// `pad` is the physical window-padding inset applied to every divider-facing
    /// pane edge (`0.0` and the single-pane path stay byte-identical); it sizes
    /// each pane's PTY/grid to its padded drawable rect so glyphs never sit flush
    /// against a divider.
    pub(in crate::native) fn resize_all_panes(
        &mut self,
        content: PaneRect,
        cell_w: u32,
        cell_h: u32,
        divider_px: f32,
        pad: f32,
    ) {
        self.resize_all_panes_impl(
            content,
            cell_w,
            cell_h,
            divider_px,
            pad,
            PtyResizePolicy::FlushDirty,
        );
    }

    /// Reconcile pane models and PTYs after a surface configure, returning
    /// whether any pane's grid or cell metrics changed. A duplicate same-grid
    /// configure does not signal unchanged backends; the final debounced
    /// configure can still resize an individual ratio-derived child when the
    /// aggregate window grid is stable.
    pub(in crate::native) fn reconcile_all_panes_for_surface(
        &mut self,
        content: PaneRect,
        cell_w: u32,
        cell_h: u32,
        divider_px: f32,
        pad: f32,
    ) -> bool {
        self.resize_all_panes_impl(
            content,
            cell_w,
            cell_h,
            divider_px,
            pad,
            PtyResizePolicy::FlushDirty,
        )
    }

    /// Reflow every pane's terminal **model + cell metrics** to the laid-out
    /// dimensions WITHOUT issuing the kernel-side PTY (`TIOCSWINSZ`) / attached
    /// (`Resize` frame) resize. The on-screen grid reflows live, but the shell
    /// is NOT told its size changed.
    ///
    /// COALESCING (Phase H decision gate → option (a), flush-on-release): a
    /// divider drag fires one pointer-move event per pixel. Routing each through
    /// the full `resize_all_panes` flooded the shell with one
    /// `ResizePseudoConsole`/`SIGWINCH` per move - on Windows ConPTY that
    /// scrambles PSReadLine's prompt as it repaints mid-resize. So the live
    /// per-move drag reflows the model only (this method) and the left-release
    /// handler flushes exactly one real `resize_all_panes` (PTY included) at
    /// drag-end, when the final size is settled. See `App::drag_divider_to_pointer`
    /// and the RELEASE-SNAP block in `app::pointer`.
    pub(in crate::native) fn reflow_all_panes_for_drag(
        &mut self,
        content: PaneRect,
        cell_w: u32,
        cell_h: u32,
        divider_px: f32,
        pad: f32,
    ) {
        self.resize_all_panes_impl(
            content,
            cell_w,
            cell_h,
            divider_px,
            pad,
            PtyResizePolicy::Never,
        );
    }

    /// Shared body for structural resize, surface reconciliation, and live drag
    /// reflow. The model + cell-metrics path is identical; only the kernel-side
    /// resize policy differs.
    fn resize_all_panes_impl(
        &mut self,
        content: PaneRect,
        cell_w: u32,
        cell_h: u32,
        divider_px: f32,
        pad: f32,
        pty_policy: PtyResizePolicy,
    ) -> bool {
        let mut any_geometry_changed = false;
        for tab in self.workspaces.iter().flat_map(|ws| ws.tabs.iter()) {
            // A zoomed or stacked tab sizes its focused pane to the whole content
            // rect (it is rendered full-bleed); background panes keep their
            // layout sub-rect so un-zoom is instantly correct without a second
            // reflow. A floating tab sizes every pane to its own cell rectangle.
            let zoomed = tab.shows_only_focused_pane();
            let tiles = if tab.is_floating() && !zoomed {
                tab.pane_rects(content, divider_px, (cell_w, cell_h))
            } else {
                layout_rects(&tab.layout, content, divider_px)
            };
            for (token, rect) in tiles {
                let rect = if zoomed && token == tab.focused {
                    content
                } else {
                    rect
                };
                // Size the PTY/grid to the pane's padded drawable
                // rect (inset by `pad` on divider-facing edges), so the reported
                // "first glyph flush against the divider" regression is fixed and
                // the grid never overflows into the divider gap. `pad == 0`, the
                // single-pane path, and a zoomed full-bleed pane all yield an
                // inner rect equal to `rect`, so those paths stay byte-identical.
                let rect = tab.inner_rect(rect, content, pad);
                let (drawable_cols, drawable_rows) = grid_dims_for_rect(rect, cell_w, cell_h);
                // A heavily padded or aggressively narrowed leaf can have no
                // drawable cell on one axis. Terminal models, Unix PTYs,
                // ConPTY, and the attached-session protocol all require
                // non-zero dimensions, so retain a valid 1x1 backing grid while
                // the render and pointer paths skip the collapsed leaf.
                let cols = drawable_cols.max(1);
                let rows = drawable_rows.max(1);
                let Some(session) = self.sessions.get_mut(&token) else {
                    continue;
                };
                let mut dimensions_changed = false;
                let metrics_changed = {
                    let mut terminal = crate::native::lock_recover(&session.terminal);
                    // A resize to identical grid dimensions MUST be a model
                    // no-op. `resize_all_panes` runs on every structural change
                    // (split / close / equalize / window resize), and for a
                    // split it touches EVERY pane of the tab - including panes
                    // the split did not actually resize. Calling
                    // `terminal.resize(cols, rows)` with unchanged dimensions
                    // still drives the column reflow, whose trailing-blank trim
                    // shifts a shell's printed prompt-trailing space and drags
                    // the cursor one column left (the v0.3.0 fish `❯ ` bug). The
                    // PTY size is unchanged for such a pane, so no SIGWINCH
                    // reaches its shell to repaint and self-correct; the offset
                    // sticks until an unrelated real resize. Guarding the resize
                    // on a genuine dimension change keeps the untouched pane's
                    // cells + cursor byte-identical. Cell *pixel* metrics are
                    // still applied unconditionally - they never reflow columns.
                    let current = terminal.screen().dimensions();
                    // On a no-repaint ConPTY backend, rows scrolled off during
                    // a narrow intermediate size stay in scrollback; deferring
                    // model reflow until drag release keeps the model and
                    // ConPTY on the exact same sequence of sizes.
                    let defer_drag_reflow =
                        pty_policy == PtyResizePolicy::Never && terminal.reflow_without_repaint();
                    if !defer_drag_reflow && (current.columns != cols || current.rows != rows) {
                        terminal.resize(cols, rows);
                        dimensions_changed = true;
                    }
                    let metrics = crate::core::CellMetrics::new(cell_w, cell_h);
                    let metrics_changed = terminal.cell_metrics() != metrics;
                    terminal.set_cell_metrics(cell_w, cell_h);
                    metrics_changed
                };
                let geometry_changed = dimensions_changed || metrics_changed;
                any_geometry_changed |= geometry_changed;
                if dimensions_changed {
                    session.invalidate_layout_dependent_state();
                }
                let backend_geometry_changed = match &session.source {
                    SessionSource::Local { .. } => geometry_changed,
                    #[cfg(unix)]
                    SessionSource::Attached { .. } => dimensions_changed,
                    #[cfg(test)]
                    SessionSource::Headless { .. } => geometry_changed,
                };
                session.pty_resize_dirty |= backend_geometry_changed;
                // A live drag holds the backend resize on purpose; the release
                // flushes the final size, so an earlier failed attempt's retry
                // must not push an intermediate size meanwhile.
                if pty_policy == PtyResizePolicy::Never && backend_geometry_changed {
                    session.resize_retry.clear();
                }
                // Route the kernel-side resize to whichever source backs the
                // session. A local PTY still refreshes its pixel metrics even
                // when the cell grid is unchanged. An attached session has no
                // cell-metric payload, so it forwards `Resize` only for a real
                // dimension change; this keeps reconciliation transport-neutral
                // when the host snapshot already matches the window. Skipped
                // entirely for the live divider-drag path. Surface configure
                // reconciliation signals only panes whose grid or metrics
                // changed, preserving duplicate-event idempotence. The release
                // handler still flushes the single coalesced backend resize for
                // every dirty pane at drag-end.
                if pty_policy == PtyResizePolicy::FlushDirty && session.pty_resize_dirty {
                    let resize_succeeded = match &session.source {
                        SessionSource::Local { pty } => {
                            if let Ok(pty) = pty.lock() {
                                // Feed the live cell metric so TIOCSWINSZ reports
                                // a real ws_xpixel/ws_ypixel, then resize.
                                pty.set_cell_metrics(crate::core::CellMetrics::new(cell_w, cell_h));
                                pty.resize(crate::core::Dimensions::new(cols, rows)).is_ok()
                            } else {
                                false
                            }
                        }
                        #[cfg(unix)]
                        SessionSource::Attached { client } => {
                            if let Ok(mut client) = client.lock() {
                                client.resize(cols as u32, rows as u32).is_ok()
                            } else {
                                false
                            }
                        }
                        // Record the resize geometry without any syscall so a
                        // migrated geometry test can still assert it.
                        #[cfg(test)]
                        SessionSource::Headless { session } => {
                            session
                                .record_cell_metrics(crate::core::CellMetrics::new(cell_w, cell_h));
                            session.try_record_resize(crate::core::Dimensions::new(cols, rows))
                        }
                    };
                    if resize_succeeded {
                        session.pty_resize_dirty = false;
                        session.resize_retry.clear();
                    } else {
                        // Retried from idle maintenance with a bounded backoff
                        // (see `resize_retry`), not only on the next geometry
                        // event.
                        session.resize_retry.failed(std::time::Instant::now());
                    }
                }
            }
        }
        any_geometry_changed
    }

    /// Record that the owning window has applied a surface-derived grid and
    /// let held local children start (see `crate::pty::spawn_held`).
    ///
    /// A held child starts only once its backend holds the model's size: the
    /// grid pass that precedes this call resized it successfully, or no
    /// resize was needed because the model still matches the spawn size. A
    /// pane whose backend resize failed stays `pty_resize_dirty` and stays
    /// held; [`Self::retry_backend_resizes`] releases it when a retry
    /// succeeds. Starting it at the stale size would let the shell draw its
    /// prompt before the retried resize lands, the defect the hold exists to
    /// prevent. Cheap once nothing is held: later spawns are not held.
    pub(in crate::native) fn start_held_launches(&mut self) {
        self.launch_geometry_settled = true;
        self.release_held_launches();
    }

    /// Start every held local child whose backend resize is not pending, and
    /// keep `held_launches_pending` set while any child is still held.
    pub(super) fn release_held_launches(&mut self) {
        if !self.launch_geometry_settled || !self.held_launches_pending {
            return;
        }
        let mut still_held = false;
        for session in self.sessions.values() {
            if let SessionSource::Local { pty } = &session.source
                && let Ok(pty) = pty.lock()
            {
                if session.pty_resize_dirty {
                    still_held |= pty.start_is_held();
                } else {
                    pty.start_held();
                }
            }
        }
        self.held_launches_pending = still_held;
    }

    /// Arm the bounded fallback of every held local child (see
    /// `PtySession::arm_held_start_fallback`). Called once the owning window
    /// and its renderer exist, so ordinary startup never counts toward the
    /// limit; panes spawned held after this are armed at spawn.
    pub(in crate::native) fn arm_held_launch_fallback(&mut self) {
        self.held_fallback_armed = true;
        if !self.held_launches_pending {
            return;
        }
        for session in self.sessions.values() {
            if let SessionSource::Local { pty } = &session.source
                && let Ok(pty) = pty.lock()
            {
                pty.arm_held_start_fallback();
            }
        }
    }

    /// Spawn a local child for this window. Before the window's first
    /// surface-derived grid, the grid the spawn sees is still derived from
    /// the placeholder, so the child is held until [`Self::start_held_launches`]
    /// (Windows only; see `crate::pty::spawn_held`).
    pub(super) fn spawn_local_for_window<E>(
        &mut self,
        spawn: impl FnOnce() -> Result<PtySession, E>,
    ) -> Result<PtySession, E> {
        if self.launch_geometry_settled {
            return spawn();
        }
        let session = crate::pty::spawn_held(spawn)?;
        self.held_launches_pending = true;
        if self.held_fallback_armed {
            session.arm_held_start_fallback();
        }
        Ok(session)
    }

    /// Whether a surface-derived grid has released this window's launches.
    #[cfg(test)]
    pub(in crate::native) fn launch_geometry_settled(&self) -> bool {
        self.launch_geometry_settled
    }

    /// Push new per-cell pixel metrics to every pane WITHOUT a column
    /// reflow or a PTY resize. A DPI scale change can alter the cell's
    /// physical-pixel size while the grid still floors to the same cols/rows,
    /// which the debounced grid resize skips entirely; pixel-space consumers
    /// (SGR-pixel mouse reports, inline-image sizing) would otherwise stay on the
    /// stale metric. No `terminal.resize` (no reflow) and no `pty.resize` (no
    /// SIGWINCH), so the shell sees nothing - only the metric changes.
    pub(in crate::native) fn apply_cell_metrics_all(&mut self, cell_w: u32, cell_h: u32) {
        let tokens: Vec<SessionToken> = self
            .workspaces
            .iter()
            .flat_map(|ws| ws.tabs.iter())
            .flat_map(|tab| tab.layout.leaves())
            .collect();
        for token in tokens {
            let Some(session) = self.sessions.get_mut(&token) else {
                continue;
            };
            crate::native::lock_recover(&session.terminal).set_cell_metrics(cell_w, cell_h);
            match &session.source {
                SessionSource::Local { pty } => {
                    if let Ok(pty) = pty.lock() {
                        pty.set_cell_metrics(crate::core::CellMetrics::new(cell_w, cell_h));
                    }
                }
                #[cfg(unix)]
                SessionSource::Attached { .. } => {}
                #[cfg(test)]
                SessionSource::Headless { session } => {
                    session.record_cell_metrics(crate::core::CellMetrics::new(cell_w, cell_h));
                }
            }
        }
    }

    /// Spawn a shell + terminal at `grid` and insert it into the arena,
    /// **without** attaching it to any tab. Shared by [`Self::spawn`] (which
    /// then opens a new tab) and [`Self::split_active`] (which then grafts the
    /// session into the active tab's layout tree as a new pane). The caller owns
    /// tab/pane wiring.
    pub(super) fn insert_spawned_session(
        &mut self,
        grid: crate::core::Dimensions,
    ) -> Result<SessionToken, std::io::Error> {
        self.insert_spawned_session_in(grid, None)
    }

    /// Like [`Self::insert_spawned_session`] but seeds the new shell at `cwd`
    /// (F1 cwd inheritance / Duplicate Tab). Threads the directory to BOTH the
    /// shell spawn (so the child process starts there) and the terminal model's
    /// advisory cwd (so the pane reports the right directory - and tab title -
    /// from the first frame, before any OSC 7 arrives), mirroring
    /// [`Self::insert_restored_session`]. `cwd == None` is byte-identical to the
    /// legacy `insert_spawned_session` path (spawn wherever the process already
    /// is). Cross-platform: the working directory is honored by the POSIX PTY
    /// and Windows ConPTY spawns alike.
    pub(super) fn insert_spawned_session_in(
        &mut self,
        grid: crate::core::Dimensions,
        cwd: Option<std::path::PathBuf>,
    ) -> Result<SessionToken, std::io::Error> {
        let shell_integration = self.shell_integration_enabled;
        let spawn_cwd = cwd.clone();
        let ambiguous_wide = self.ambiguous_wide;
        self.insert_local_session_with(grid, cwd, ambiguous_wide, move |grid| {
            let settings = crate::settings::Settings {
                shell_integration,
                ..crate::settings::Settings::default()
            };
            PtySession::spawn_default_shell_in_with_settings(
                grid,
                spawn_cwd,
                crate::cwd::DirectorySource::Derived,
                &settings,
            )
        })
    }

    /// Like [`Self::insert_spawned_session_in`] but honors a resolved named-profile
    /// launch context for shell/command/cwd/env/settings.
    pub(super) fn insert_spawned_session_with_effective(
        &mut self,
        grid: crate::core::Dimensions,
        cwd: Option<std::path::PathBuf>,
        effective: &crate::profiles::EffectiveLaunch,
    ) -> Result<SessionToken, std::io::Error> {
        let mut plan = crate::profiles::LocalLaunchPlan::from_effective(effective);
        plan.settings.shell_integration = self.shell_integration_enabled;
        let seed_cwd = cwd.clone().or(plan.working_directory.clone());
        let spawn_cwd = seed_cwd.clone();
        // The profile's own width, already merged over the global value.
        let ambiguous_wide = plan.settings.ambiguous_width.is_wide();
        let token =
            self.insert_local_session_with(grid, seed_cwd, ambiguous_wide, move |grid| {
                let mut plan = plan;
                if spawn_cwd.is_some() {
                    plan.working_directory = spawn_cwd;
                }
                crate::profiles::spawn_local_plan(grid, &plan)
            })?;
        if let Some(name) = effective.profile_name.clone()
            && let Some(session) = self.sessions.get_mut(&token)
        {
            session.launch_profile = Some(name);
        }
        Ok(token)
    }

    /// Spawn a restored local shell at `cwd` and insert it into the arena
    /// without attaching it to a tab (the restore path). It is
    /// [`Self::insert_spawned_session_in`]: the captured cwd goes to the shell
    /// spawn so the child starts there, and seeds the terminal model's advisory
    /// cwd so the restored pane reports the right directory (and tab title)
    /// from the first frame, before any OSC 7 arrives. `cwd` is `None` when the
    /// pane had no restorable directory, which spawns the shell wherever the
    /// process already is.
    pub(crate) fn insert_restored_session(
        &mut self,
        grid: crate::core::Dimensions,
        cwd: Option<std::path::PathBuf>,
    ) -> Result<SessionToken, std::io::Error> {
        self.insert_spawned_session_in(grid, cwd)
    }

    /// Like [`Self::insert_restored_session`] but honors a resolved named-profile
    /// launch context for shell/command/cwd/env/settings.
    pub(crate) fn insert_restored_session_with_effective(
        &mut self,
        grid: crate::core::Dimensions,
        cwd: Option<std::path::PathBuf>,
        effective: &crate::profiles::EffectiveLaunch,
    ) -> Result<SessionToken, std::io::Error> {
        // The spawn path records the profile name on the session.
        self.insert_spawned_session_with_effective(grid, cwd, effective)
    }

    /// Spawn an explicit child command in a local PTY and insert it into the
    /// arena without attaching it to a tab. Used by the SSH connect action; the
    /// shell/new-pane path above remains unchanged.
    pub(super) fn insert_exec_session(
        &mut self,
        grid: crate::core::Dimensions,
        program: OsString,
        args: Vec<OsString>,
    ) -> Result<SessionToken, std::io::Error> {
        let ambiguous_wide = self.ambiguous_wide;
        self.insert_local_session_with(grid, None, ambiguous_wide, |grid| {
            PtySession::spawn_exec(grid, program, args, None)
        })
    }

    /// Spawn a restored remote `ssh` session and insert it into
    /// the arena WITHOUT tab/pane wiring - the restore rebuild owns tree
    /// assembly. Mirrors the connect path's per-session bookkeeping so a restored
    /// remote pane behaves exactly like a freshly-connected one: the
    /// reconnect-anchor (a mid-session drop re-runs this argv), the
    /// remote-destination (the next shape capture records it as remote again),
    /// and the image paste-through `upload` descriptor (built by the caller with
    /// [`Self::remote_upload_for`], `Some` only for an integrated host - a
    /// plain-ssh restored pane passes `None` and its paste path stays
    /// byte-identical). Without it a restored integrated pane could not upload a
    /// pasted image, unlike its freshly-connected twin. The remote shell lands at
    /// its own default directory (the captured remote cwd is not `chdir`'d in
    /// v1). Windows uses the same `ssh.exe` argv with no ControlMaster options;
    /// `upload` is still set for an integrated pane (its `scp.exe` path is
    /// unaffected, `control_dir` simply always `None` there).
    pub(in crate::native) fn insert_ssh_restored_session(
        &mut self,
        grid: crate::core::Dimensions,
        command: SshCommand,
        remote_destination: String,
        upload: Option<RemoteUpload>,
    ) -> Result<SessionToken, std::io::Error> {
        let reconnect = RemoteReconnect::new(command.clone());
        let (program, args) = command.into_program_args();
        let session_id = self.insert_exec_session(grid, program, args)?;
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.reconnect = Some(reconnect);
            session.remote_destination = Some(remote_destination);
            session.upload = upload;
        }
        Ok(session_id)
    }

    /// Spawn a local child through `spawn` and insert its session. The model
    /// takes `ambiguous_wide` before its read pump starts, so no byte the
    /// child prints is laid out, and no cursor report answered, under a
    /// different width policy than the session's.
    pub(super) fn insert_local_session_with(
        &mut self,
        grid: crate::core::Dimensions,
        seed_cwd: Option<std::path::PathBuf>,
        ambiguous_wide: bool,
        spawn: impl FnOnce(crate::core::Dimensions) -> anyhow::Result<PtySession>,
    ) -> Result<SessionToken, std::io::Error> {
        let Some(proxy) = self.proxy.clone() else {
            return Err(std::io::Error::other(
                "session spawn unavailable without event loop proxy",
            ));
        };
        // Process-unique token (v0.15.0 D): a live local session may later be
        // moved into a sibling window, so it must never share a token with a
        // session in another window's arena. `None` means this window exhausted
        // its disjoint token range; refuse the spawn rather than alias a token.
        let session_id = self.mint_session_token().ok_or_else(|| {
            std::io::Error::other("session token range exhausted for this window")
        })?;
        // Before the window's first surface-derived grid (a restored layout
        // at startup), the child is held (see `spawn_local_for_window`).
        let session = self
            .spawn_local_for_window(|| spawn(grid))
            .map_err(std::io::Error::other)?;
        let reader = session.try_clone_reader().map_err(std::io::Error::other)?;
        let writer: PtyWriter = Arc::new(Mutex::new(crate::native::pty_writer::writer_shim(
            session.take_writer().map_err(std::io::Error::other)?,
            session_id,
        )?));
        let mut model = Terminal::new(grid.columns, grid.rows);
        model.set_local_hostname(self.local_hostname.clone());
        // Empty model: no reflow work. The App's post-spawn initialization
        // repeats the same value, which keeps any owner the pump has opened.
        model.set_ambiguous_wide(ambiguous_wide);
        seed_initial_working_directory(&mut model, seed_cwd.as_deref());
        // Defer resize cursor placement to the shell when the backend repaints
        // absolutely (ConPTY on Windows). The POSIX PTY backend returns false,
        // so Linux/macOS keep translating the cursor on resize as today. Funneled
        // through the shared helper so the startup-pane path stays in lockstep.
        apply_local_backend_caps(&mut model, &session);
        let terminal = Arc::new(Mutex::new(model));
        // One recorder handle shared between the pump (writer) and the session
        // (reader). Inherits the current recording-enabled state so a session
        // spawned while replay is on starts recording immediately; otherwise it
        // is a no-op handle. The pump only records while enabled.
        let recorder = RecorderHandle::new();
        recorder.set_enabled(self.recording_enabled);
        let diagnostic = session.pending_diagnostic_slot();
        let pump_thread = spawn_pty_pump(
            reader,
            writer.clone(),
            terminal.clone(),
            proxy,
            session_id,
            recorder.clone(),
            diagnostic,
        )?;
        #[cfg(test)]
        if let Some(hook) = self.pump_started_hook.as_mut() {
            hook(&terminal);
        }
        let pty = Arc::new(Mutex::new(session));
        self.sessions.insert(
            session_id,
            Session::from_parts_with_recorder(
                session_id,
                terminal,
                writer,
                SessionSource::Local { pty },
                Some(pump_thread),
                recorder,
            ),
        );
        Ok(session_id)
    }

    /// Spawn a new session in a brand-new single-pane tab. When `effective` is
    /// `Some`, the spawn honors the resolved named-profile launch context.
    pub(in crate::native) fn spawn_with_effective(
        &mut self,
        grid: crate::core::Dimensions,
        cwd: Option<std::path::PathBuf>,
        effective: Option<&crate::profiles::EffectiveLaunch>,
    ) -> Result<SessionToken, std::io::Error> {
        let session_id = if let Some(launch) = effective {
            self.insert_spawned_session_with_effective(grid, cwd, launch)?
        } else {
            self.insert_spawned_session_in(grid, cwd)?
        };
        self.active_workspace_mut()
            .tabs
            .push(Tab::single(session_id));
        Ok(session_id)
    }

    /// Spawn a new session in a brand-new single-pane tab. Tab order is
    /// append-to-end, unchanged. `cwd == None` is the legacy new-tab behaviour
    /// (spawn wherever the process already is); a `Some` path seeds the new
    /// shell - and the pane's advisory cwd - there (F1 cwd inheritance /
    /// Duplicate Tab). Cross-platform: the POSIX PTY and Windows ConPTY spawns
    /// both honor the working directory.
    pub(in crate::native) fn spawn(
        &mut self,
        grid: crate::core::Dimensions,
        cwd: Option<std::path::PathBuf>,
    ) -> Result<SessionToken, std::io::Error> {
        let session_id = self.insert_spawned_session_in(grid, cwd)?;
        self.active_workspace_mut()
            .tabs
            .push(Tab::single(session_id));
        Ok(session_id)
    }

    /// Spawn `ssh` for a resolved connection entry in a brand-new single-pane
    /// tab. The argv is built by `crate::ssh_connect` from name-only fields and
    /// execs the system `ssh` binary directly: OdyTTY never reads, stores,
    /// prompts for, or forwards credentials/key material.
    pub(in crate::native) fn connect_ssh_in_new_tab(
        &mut self,
        host: &ConnectionHost,
        grid: crate::core::Dimensions,
        opts: &RemoteSshOptions,
    ) -> Result<SessionToken, std::io::Error> {
        let command =
            ssh_command_for_host_with_options(host, opts).map_err(std::io::Error::other)?;
        let title = host.title.clone().unwrap_or_else(|| ssh_tab_title(host));
        let session_id = self.spawn_ssh_command_in_new_tab(grid, command, Some(title))?;
        // Image paste-through engages only on a remote *integrated*
        // session. Capture the upload descriptor here where the resolved host and
        // options are known; a plain-ssh (integration-off) tab leaves it unset so
        // its paste path stays byte-identical. Built by the shared helper so the
        // restore path stays in lockstep.
        if let Some(upload) = Self::remote_upload_for(host, opts)
            && let Some(session) = self.sessions.get_mut(&session_id)
        {
            session.upload = Some(upload);
        }
        Ok(session_id)
    }

    /// The image paste-through upload descriptor for a resolved host +
    /// options, or `None` when paste-through does not engage. Paste-through is a
    /// remote *integrated* feature, so a plain-ssh (integration-off) session gets
    /// `None` and its paste path stays byte-identical. The `ControlMaster` dir is
    /// carried only when reuse established a master, so the upload multiplexes
    /// over the live session rather than pointing at a socket that never opened.
    /// Shared by the fresh-connect ([`Self::connect_ssh_in_new_tab`]) and restore
    /// ([`Self::insert_ssh_restored_session`]) paths so a restored integrated
    /// pane is configured identically to a freshly-connected one - the two must
    /// not drift. Windows: `control_dir` is always `None` there
    /// (no socket multiplexing); the descriptor is otherwise identical and the
    /// `scp.exe` upload path is unaffected.
    pub(in crate::native) fn remote_upload_for(
        host: &ConnectionHost,
        opts: &RemoteSshOptions,
    ) -> Option<RemoteUpload> {
        if !opts.integration {
            return None;
        }
        let destination = crate::ssh_connect::ssh_destination(host).ok()?;
        let control_dir = if opts.reuse {
            opts.control_dir.clone()
        } else {
            None
        };
        Some(RemoteUpload::new(
            destination,
            crate::ssh_connect::ssh_port_override(host),
            control_dir,
        ))
    }

    fn spawn_ssh_command_in_new_tab(
        &mut self,
        grid: crate::core::Dimensions,
        command: SshCommand,
        title_override: Option<String>,
    ) -> Result<SessionToken, std::io::Error> {
        // Keep the resolved argv as the session's reconnect anchor before
        // it is consumed into (program, args): a mid-session transport drop
        // re-runs exactly this argv into the same tab slot.
        let reconnect = RemoteReconnect::new(command.clone());
        let (program, args) = command.into_program_args();
        let session_id = self.insert_exec_session(grid, program, args)?;
        self.active_workspace_mut()
            .tabs
            .push(Tab::single(session_id));
        if let Some(title) = title_override {
            self.set_title_override(session_id, Some(title));
        }
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.reconnect = Some(reconnect);
        }
        Ok(session_id)
    }

    /// Attach to a detached, session-host-backed session by id and present it as
    /// a new single-pane tab - the live "close window, reopen by id, full
    /// scrollback intact" path. Resolves the id to its per-user socket (CLI
    /// parity), connects + restores the mirror terminal from the host snapshot,
    /// spawns the read pump, and inserts an attached [`Session`] whose input
    /// writer forwards to the same socket. `runtime_base` is `None` in
    /// production; tests pass an explicit base. The new tab is appended and not
    /// focused here (the caller switches to it), matching `spawn`.
    #[cfg(unix)]
    pub(in crate::native) fn attach_in_new_tab(
        &mut self,
        runtime_base: Option<&Path>,
        session_id: &str,
    ) -> Result<SessionToken, std::io::Error> {
        let Some(proxy) = self.proxy.clone() else {
            return Err(std::io::Error::other(
                "session attach unavailable without event loop proxy",
            ));
        };
        let socket =
            resolve_session_socket(runtime_base, session_id).map_err(std::io::Error::other)?;
        self.insert_attached_session(&socket, session_id, proxy)
    }

    /// Connect to a hosted session over `socket`, restore the mirror terminal,
    /// spawn the read pump driven by `sink`, and graft it in as a new single-pane
    /// tab. Shared by production [`Self::attach_in_new_tab`] (sink = winit proxy)
    /// and the headless test seam (sink = channel), so the present/repaint path is
    /// exercisable without an event loop.
    #[cfg(unix)]
    fn insert_attached_session(
        &mut self,
        socket: &Path,
        session_id: &str,
        sink: impl crate::native::attach::AttachEventSink,
    ) -> Result<SessionToken, std::io::Error> {
        // Interactive single attach: the user is waiting on exactly one handshake,
        // so it gets the full per-connection snapshot deadline.
        let token =
            self.insert_attached_session_arena(socket, session_id, sink, SNAPSHOT_DEADLINE)?;
        self.active_workspace_mut().tabs.push(Tab::single(token));
        Ok(token)
    }

    /// Arena-only half of [`Self::insert_attached_session`]: connect to the
    /// hosted session, restore the mirror terminal, spawn the read pump, and
    /// insert the attached [`Session`] into the arena - WITHOUT grafting a tab.
    /// The new-tab attach pushes a tab on top of this; the restore/append
    /// reattach path grafts the returned token into the pane tree it is building
    /// instead.
    #[cfg(unix)]
    fn insert_attached_session_arena(
        &mut self,
        socket: &Path,
        session_id: &str,
        sink: impl crate::native::attach::AttachEventSink,
        snapshot_deadline: std::time::Duration,
    ) -> Result<SessionToken, std::io::Error> {
        let (client, reader, terminal) =
            AttachClient::connect_within(socket, session_id, snapshot_deadline)
                .map_err(std::io::Error::other)?;

        // Process-unique token (v0.15.0 D), as for local sessions. `None` means
        // the window's disjoint token range is exhausted; refuse the attach.
        let token = self.mint_session_token().ok_or_else(|| {
            std::io::Error::other("session token range exhausted for this window")
        })?;

        let mut terminal = terminal;
        terminal.set_local_hostname(self.local_hostname.clone());
        // Neither the snapshot nor the attach protocol carries the host's East
        // Asian Ambiguous width, so the mirror takes the window's birth width
        // before its pump starts, like every other spawn path. The App's
        // settings sweep later applies the same global value (a mirror has no
        // launch profile), so the restored rows reflow once, here, and the
        // first live bytes are laid out at the width the pane keeps. The host's
        // own model starts at the width of the window or configuration that
        // launched it and answers the program's cursor reports with it; a
        // later setting change reaches the mirror only.
        terminal.set_ambiguous_wide(self.ambiguous_wide);
        let terminal = Arc::new(Mutex::new(terminal));
        let client = Arc::new(Mutex::new(client));
        let writer = attach_input_writer(client.clone(), token)?;
        let pump_thread = spawn_attach_pump(reader, terminal.clone(), sink, token)?;
        self.sessions.insert(
            token,
            Session::new_attached(
                token,
                terminal,
                writer,
                client,
                session_id,
                Some(pump_thread),
            ),
        );
        Ok(token)
    }

    /// Reattach: if the detached session-host `session_id` is still
    /// alive, connect to it and insert the attached session into the arena,
    /// returning its token (no tab - the restore/append path grafts it into the
    /// tree). Returns `None` when the host is gone, unreachable, already
    /// reattached in this build (attach dedup), or the event loop proxy
    /// is unavailable - the caller then spawns a fresh shell instead. Unix-only;
    /// on any other platform this always returns `None`, so a snapshot copied
    /// from a Unix box degrades cleanly to all-fresh.
    #[cfg(unix)]
    pub(super) fn reattach_restored_session(
        &mut self,
        session_id: &str,
        attach_batch_deadline: Instant,
    ) -> Option<SessionToken> {
        if self.find_attached_tab(session_id).is_some() {
            return None;
        }
        // Bound each pane's handshake by whatever remains of the aggregate
        // restore budget. Once the batch budget is spent, further reattaches
        // fast-fail here (returning None) and fall through to a fresh shell,
        // instead of each pane blocking the UI for the full per-connection
        // deadline (K panes -> up to K * 5s of frozen startup).
        let per_connection =
            per_connection_attach_budget(attach_batch_deadline, Instant::now(), SNAPSHOT_DEADLINE)?;
        let proxy = self.proxy.clone()?;
        let socket = resolve_session_socket(None, session_id).ok()?;
        self.insert_attached_session_arena(&socket, session_id, proxy, per_connection)
            .ok()
    }

    #[cfg(not(unix))]
    pub(super) fn reattach_restored_session(
        &mut self,
        _session_id: &str,
        _attach_batch_deadline: Instant,
    ) -> Option<SessionToken> {
        None
    }

    /// Headless test driver for the live attach-by-id path: resolves the id to a
    /// socket (CLI parity) and presents an attached tab driven by a caller-
    /// provided sink, so the full resolve → connect → restore → present flow is
    /// testable without a winit event loop.
    #[cfg(all(test, unix))]
    pub(in crate::native) fn attach_in_new_tab_for_test(
        &mut self,
        runtime_base: Option<&Path>,
        session_id: &str,
        sink: impl crate::native::attach::AttachEventSink,
    ) -> Result<SessionToken, std::io::Error> {
        let socket =
            resolve_session_socket(runtime_base, session_id).map_err(std::io::Error::other)?;
        self.insert_attached_session(&socket, session_id, sink)
    }

    /// Capture the exit code of a session's local PTY child after its reader has
    /// reached EOF. Closing the PTY can become visible a few scheduler ticks
    /// before the child status becomes waitable, so a bounded post-EOF poll
    /// closes that race without an unbounded `wait()` on the event-loop thread.
    /// `None` means no code became available within the bound: a Unix signal
    /// death (`.code() == None`), a backend error, or a child whose status did
    /// not settle. An attached session has no local PTY and also yields `None`.
    pub(super) fn capture_exit_code(&self, token: SessionToken) -> Option<i32> {
        match &self.sessions.get(&token)?.source {
            SessionSource::Local { pty } => capture_local_exit_code(pty),
            #[cfg(unix)]
            SessionSource::Attached { .. } => None,
            #[cfg(test)]
            SessionSource::Headless { .. } => None,
        }
    }

    /// On a session's shell EOF, decide whether the tab should be held open for
    /// reconnect. For a remote session (one that carries a [`RemoteReconnect`]
    /// anchor) whose child exited 255, this arms the in-pane reconnect prompt -
    /// painting a one-line banner into the pane via the write-once-into-terminal
    /// precedent and flagging the session awaiting-reconnect - and returns
    /// `true` so the caller leaves the tab open. Every other case (a local
    /// shell, a clean exit, a non-transport exit code) returns `false` and the
    /// caller closes normally, byte-identically to before.
    pub(in crate::native) fn try_arm_reconnect(&mut self, token: SessionToken) -> bool {
        if self
            .sessions
            .get(&token)
            .is_none_or(|s| s.reconnect.is_none())
        {
            return false;
        }
        let code = self.capture_exit_code(token);
        if classify_remote_exit(code) != ExitDisposition::Reconnect {
            return false;
        }
        if let Some(session) = self.sessions.get_mut(&token) {
            session.awaiting_reconnect = true;
            crate::native::lock_recover(&session.terminal).advance(RECONNECT_BANNER.as_bytes());
        }
        true
    }

    /// Whether the active session is showing the dropped-connection reconnect
    /// prompt. When true the App routes keys to the prompt (Enter reconnects,
    /// Esc/Ctrl+D dismisses) instead of the dead shell.
    pub(in crate::native) fn active_awaiting_reconnect(&self) -> bool {
        self.active().awaiting_reconnect
    }

    /// The active session's remote upload destination (`user@host`), or `None`
    /// when the active tab is not a remote *integrated* ssh session. The
    /// App uses this both as the image-paste trigger gate and as the host label
    /// in the confirm prompt.
    pub(in crate::native) fn active_remote_upload_target(&self) -> Option<String> {
        self.active()
            .upload
            .as_ref()
            .map(|upload| upload.destination().to_owned())
    }

    /// Assemble the everything-the-worker-needs bundle to upload a pasted image
    /// to `token`'s remote host on a background thread: the ssh
    /// destination/port/`ControlMaster` dir plus clonable handles to the
    /// session's input writer, terminal model, uploaded-paths list, and the
    /// event-loop proxy (to wake a redraw when the worker finishes). `None` when
    /// the session is gone or is not a remote integrated tab.
    #[cfg(not(test))]
    pub(in crate::native) fn remote_upload_job(
        &self,
        token: SessionToken,
    ) -> Option<RemoteUploadJob> {
        let session = self.sessions.get(&token)?;
        let upload = session.upload.as_ref()?;
        Some(RemoteUploadJob {
            session: token,
            destination: upload.destination().to_owned(),
            port: upload.port(),
            control_dir: upload.control_dir().map(Path::to_path_buf),
            uploaded: upload.uploaded_handle(),
            terminal: session.terminal.clone(),
            proxy: self.proxy.clone(),
        })
    }

    /// Test seam: mark the active session as a remote *integrated*
    /// upload target, as the connect path does, so the App-level image
    /// paste-through flow can be exercised without a real ssh connection.
    #[cfg(test)]
    pub(in crate::native) fn set_active_upload_for_test(&mut self, destination: &str) {
        self.active_mut().upload = Some(RemoteUpload::new(destination.to_owned(), None, None));
    }

    /// Re-establish a dropped remote session in the SAME tab slot: respawn the
    /// stored `ssh` argv, swap the session's I/O (PTY source, input writer, and
    /// read pump) in place, and clear the awaiting-reconnect flag. The token,
    /// tab, and pane layout are unchanged and the terminal model is reused, so
    /// the reconnected shell reappears exactly where it dropped with the prior
    /// scrollback (and the dropped banner) intact. The reconnect anchor is kept,
    /// so a second drop can reconnect again. Returns `true` on success; on spawn
    /// failure the session stays in the awaiting-reconnect state so the prompt
    /// can be retried or dismissed, and a one-line notice says the attempt
    /// failed, numbered from the second failure on.
    pub(in crate::native) fn reconnect(&mut self, token: SessionToken) -> bool {
        if self.proxy.is_none() {
            return false;
        }
        let Some(session) = self.sessions.get(&token) else {
            return false;
        };
        let Some(reconnect) = session.reconnect.as_ref() else {
            return false;
        };
        let command = reconnect.command.clone();
        let terminal = session.terminal.clone();
        let succeeded = self.respawn_remote(token, command).is_some();
        let Some(reconnect) = self
            .sessions
            .get_mut(&token)
            .and_then(|session| session.reconnect.as_mut())
        else {
            return succeeded;
        };
        if succeeded {
            reconnect.failed_attempts = 0;
            return true;
        }
        reconnect.failed_attempts = reconnect.failed_attempts.saturating_add(1);
        let notice = reconnect_failed_notice(reconnect.failed_attempts);
        crate::native::lock_recover(&terminal).advance(notice.as_bytes());
        false
    }

    /// The respawn half of [`Self::reconnect`]; `None` when any step fails.
    fn respawn_remote(&mut self, token: SessionToken, command: SshCommand) -> Option<()> {
        let proxy = self.proxy.clone()?;
        let session = self.sessions.get(&token)?;
        let (program, args) = command.into_program_args();
        let terminal = session.terminal.clone();
        let recorder = session.recorder.clone();
        let (grid, metrics) = {
            let terminal = crate::native::lock_recover(&terminal);
            (terminal.screen().dimensions(), terminal.cell_metrics())
        };
        // A reconnect before the first surface grid is held like any other
        // early spawn.
        let spawned = self
            .spawn_local_for_window(|| PtySession::spawn_exec(grid, program, args, None))
            .ok()?;
        // The new PTY starts with the default cell size. The model already has
        // the pane's real size, so no later layout pass would see a change and
        // send it; send it now so the fresh shell reads the right pixel size.
        // ConPTY has no pixel size, so Windows keeps the spawn size.
        spawned.set_cell_metrics(metrics);
        #[cfg(unix)]
        let pixel_size_failed = spawned.resize(grid).is_err();
        let reader = spawned.try_clone_reader().ok()?;
        let raw_writer = spawned.take_writer().ok()?;
        let boxed_writer = crate::native::pty_writer::writer_shim(raw_writer, token).ok()?;
        let writer: PtyWriter = Arc::new(Mutex::new(boxed_writer));
        let diagnostic = spawned.pending_diagnostic_slot();
        // Respawning into a FRESH remote login shell: the terminal model is
        // reused to preserve scrollback, but the dropped session's latched
        // input-reporting modes must not survive the respawn. A stale bracketed
        // paste (DEC 2004) would wrap the next paste in \e[200~ / \e[201~
        // markers the fresh readline never enabled, so it would echo them
        // literally into the command line. The reconnected shell re-emits
        // whatever modes it wants at its first prompt.
        crate::native::lock_recover(&terminal).reset_input_reporting_modes();
        let pump_thread = spawn_pty_pump(
            reader,
            writer.clone(),
            terminal,
            proxy,
            token,
            recorder,
            diagnostic,
        )
        .ok()?;
        let pty = Arc::new(Mutex::new(spawned));
        let session = self.sessions.get_mut(&token)?;
        // The old read pump already ended at EOF; drop its handle. The prior PTY
        // child is reaped by `Drop for PtySession` when the old source is
        // replaced below.
        session.pump_thread = Some(pump_thread);
        session.source = SessionSource::Local { pty };
        session.writer = writer;
        session.awaiting_reconnect = false;
        session.needs_rebuild = true;
        // A failed pixel-size send is retried like any failed backend resize.
        #[cfg(unix)]
        if pixel_size_failed {
            session.pty_resize_dirty = true;
            session.resize_retry.failed(Instant::now());
        }
        Some(())
    }

    #[cfg(test)]
    pub(in crate::native) fn spawn_ssh_command_in_new_tab_for_test(
        &mut self,
        grid: crate::core::Dimensions,
        command: SshCommand,
    ) -> Result<SessionToken, std::io::Error> {
        self.spawn_ssh_command_in_new_tab(grid, command, Some("synthetic ssh".to_owned()))
    }
}

const EXIT_STATUS_SETTLE_TIMEOUT: Duration = Duration::from_millis(50);
const EXIT_STATUS_POLL_INTERVAL: Duration = Duration::from_millis(1);

fn capture_local_exit_code(pty: &Arc<Mutex<PtySession>>) -> Option<i32> {
    let deadline = Instant::now() + EXIT_STATUS_SETTLE_TIMEOUT;
    let mut pty = pty.lock().ok()?;
    loop {
        match pty.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(EXIT_STATUS_POLL_INTERVAL);
            }
            Ok(None) | Err(_) => return None,
        }
    }
}
