// SPDX-License-Identifier: GPL-3.0-only
//! Session, tab, and workspace model: the token arena and the structural
//! accessors over it.
//!
//! [`WorkspaceSet`] owns one flat arena of [`Session`]s keyed by
//! [`SessionToken`]; the workspace, tab, and pane trees carry tokens and active
//! indices only. Everything here is storage and lookup: dereferencing the set
//! resolves the focused pane of the active tab of the active workspace, and no
//! function in this module talks to a backend, mutates the tree's lifecycle, or
//! renders.

use super::presentation::{CursorComparison, ScrollbackCoordinateBaseline};
use super::transport::{RemoteReconnect, RemoteUpload, SessionSource};
use crate::core::{LinkId, Snapshot, Terminal};
#[cfg(test)]
use crate::native::WindowPadding;
use crate::native::app::{CursorBlinkState, HintsUi, SynchronizedOutputHold};
use crate::native::copy_mode::CopyModeState;
use crate::native::event_waker::EventWaker;
use crate::native::layout::PaneNode;
use crate::native::output_recorder::RecorderHandle;
use crate::native::pty::{PtyWriter, UserEvent};
use crate::native::render_helpers::RenderSignature;
use crate::native::search_ui::SearchUi;
use crate::native::viewport::Viewport;
use crate::selection::{
    AbsoluteSelectionRange, AbsoluteSelectionState, CellPoint, ClickTracker, PointerDrag,
};
#[cfg(test)]
use crate::text::CellSize;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::native) struct SessionToken(pub(in crate::native) u64);

// Cross-window token uniqueness (v0.15.0 D) does NOT use a
// process-global per-session counter: that would make a live-spawned token
// depend on how many sessions every other window happened to spawn first, which
// is nondeterministic and untestable. Instead each `WorkspaceSet` allocates
// tokens sequentially within its own DISJOINT range: the primary window's range
// starts at 0 (tokens 0, 1, 2, ...), and the process window owner seeds each
// sibling window's launch session with a large, unique base (see
// `window_owner::next_window_token_base`), so window K allocates in
// `[K*STRIDE, (K+1)*STRIDE)`. A window would need to outlive 2^40 sessions to
// reach the next window's range, so the ranges never overlap and a merge moves
// tokens between arenas without re-keying. Single-window and every test keep the
// unchanged `0, 1, 2, ...` sequence because their base is 0.

/// Where a failed-command jump landed, in rows counted from the first row ever
/// pushed into history (the absolute row plus the rows evicted so far), so
/// eviction from capped history cannot leave it naming shifted content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::native) struct FailedNavAnchor {
    /// The prompt row the jump targeted.
    pub(in crate::native) row: u64,
    /// The row then shown at the top of the viewport.
    pub(in crate::native) top: u64,
    /// The view was at the live bottom, which stays valid while it stays there
    /// even as output moves the rows beneath it.
    pub(in crate::native) live: bool,
}

pub(in crate::native) struct Session {
    pub(in crate::native) id: SessionToken,
    pub(in crate::native) terminal: Arc<Mutex<Terminal>>,
    pub(in crate::native) writer: PtyWriter,
    pub(in crate::native) source: SessionSource,
    /// The terminal model changed while live pane dragging deliberately
    /// suppressed its backend resize. The next settlement flushes only sessions
    /// carrying this bit (or a newly changed geometry), then clears it after the
    /// backend accepts the final dimensions.
    pub(super) pty_resize_dirty: bool,
    /// Idle retry schedule for a backend resize that failed.
    pub(super) resize_retry: super::resize_retry::ResizeRetry,
    /// The host session-id string this session was attached by, or
    /// `None` for a locally-spawned PTY. Drives attach dedup: selecting a
    /// session already open in a tab switches to it instead of appending a
    /// duplicate. Set only on the attached construction path; the local path
    /// leaves it `None`, so the default behavior is unchanged.
    pub(in crate::native) attached_session_id: Option<String>,
    pub(in crate::native) pump_thread: Option<JoinHandle<()>>,
    /// Bounded ring of recorded screen frames for the replay overlay.
    /// A clonable handle shared with this session's pump thread, which writes
    /// frames into it while recording is enabled (`session_replay`, default
    /// off). Empty and disabled by default, so it costs nothing on the plain
    /// path. For an attached session this handle exists but is not yet wired to
    /// the attach pump (recording an attached session is a documented
    /// follow-up), so it stays empty.
    pub(in crate::native) recorder: RecorderHandle,
    pub(in crate::native) tab_title: String,
    /// Transient OSC/completion/progress state owned by this exact pane.
    pub(in crate::native) attention: crate::native::notifications::PaneAttention,
    /// One-shot user authorization for the next explicit OSC 133 `D` edge.
    pub(in crate::native) notify_when_command_finishes: bool,
    /// Explicit one-shot monitors owned by this exact pane.
    pub(in crate::native) monitors: crate::native::notifications::PaneMonitors,
    pub(in crate::native) needs_rebuild: bool,
    pub(in crate::native) last_render_signature: Option<RenderSignature>,
    pub(in crate::native) synchronized_output_hold: SynchronizedOutputHold,
    /// Last GPU-presented snapshot. Single-pane tab chrome is included so a
    /// held blink or synchronized-output frame retains its rendered geometry.
    /// A split frame stores the pane's own pane-local snapshot here instead
    /// (the Session Navigator previews it).
    pub(in crate::native) last_presented_snapshot: Option<Snapshot>,
    /// Whether `last_presented_snapshot` is a whole-window single-pane frame.
    /// The single-pane synchronized-output hold re-presents that snapshot as
    /// the window, so after a split collapses it must not reuse a pane-local
    /// one (pane dimensions, no window origin): it takes one normal rebuild
    /// first.
    pub(in crate::native) last_presented_is_window_frame: bool,
    /// What this pane presented in the latest split-tab frame, kept so a
    /// synchronized-output hold on this pane can present it again while the
    /// other panes update. Replaced by every split frame; ignored unless it
    /// came from the immediately preceding one.
    pub(in crate::native) multipane_presented: Option<crate::native::app::PresentedPane>,
    /// Cursor and dimensions of the last terminal-content snapshot in
    /// undecorated grid coordinates. Cursor motion compares against this
    /// rather than the chrome-shifted render copy. Metadata only, by type:
    /// the comparison never reads cell content, so retaining a full snapshot
    /// clone here was a pure per-frame copy cost.
    pub(in crate::native) last_cursor_comparison_snapshot: Option<CursorComparison>,
    pub(in crate::native) last_presented_cursor_style: crate::core::CursorStyle,
    pub(in crate::native) last_presented_cursor_blinking: bool,
    pub(in crate::native) selection: AbsoluteSelectionState,
    pub(in crate::native) pointer_cell: Option<CellPoint>,
    /// Memo of the last hover path probe: `(pointer_cell, viewport offset,
    /// scrollback trim epoch, hovered row text and cwd digest)`. An unchanged
    /// key skips the up to eight `symlink_metadata` calls `update_hover_path`
    /// would otherwise repeat on every pointer-motion event inside one cell
    /// (a path under a stale network mount could stall the UI thread each
    /// time); new text or a new OSC 7 directory changes the digest. `None`
    /// forces a recompute and is the resting state while `interactive_paths`
    /// is off.
    pub(in crate::native) hover_path_probe_key: Option<(CellPoint, usize, u64, u64)>,
    /// Terminal render revision the hover targets (OSC 8 link, bare URL, path)
    /// were last re-resolved against, so a frame after new output re-resolves
    /// them under a stationary pointer. `None` until the first refresh.
    pub(in crate::native) hover_content_revision: Option<u64>,
    pub(in crate::native) pointer_px: Option<(f64, f64)>,
    #[cfg(test)]
    pub(in crate::native) test_cell: Option<CellSize>,
    /// Headless multi-pane geometry seam: a `(surface_px, padding)` override so
    /// `multipane_geometry()` (and the divider hover/drag cursor path it feeds)
    /// can run without a GPU/window. `None` in production builds - the field
    /// only exists under `cfg(test)` - so the live path is unchanged.
    #[cfg(test)]
    pub(in crate::native) test_surface: Option<((u32, u32), WindowPadding)>,
    /// Headless scale-factor seam: a display scale override so DPI-aware pointer
    /// geometry (the rail reveal zone) can be exercised without a
    /// GPU/window. `None` in production (the field only exists under
    /// `cfg(test)`); the live path reads `GpuState::scale`.
    #[cfg(test)]
    pub(in crate::native) test_scale: Option<f32>,
    pub(in crate::native) hovered_hyperlink: Option<LinkId>,
    /// The path span currently under the pointer
    /// that resolved to a real filesystem entry, or `None`. Drives the pointer
    /// (hand) cursor exactly like `hovered_hyperlink`. Permanently `None` while
    /// the `interactive_paths` setting is off (the scanner is gated off before
    /// it can ever run), so the default hover path is byte-identical.
    pub(in crate::native) hovered_path: Option<crate::paths::Resolved>,
    /// The visible-cell span of `hovered_path`, captured in the
    /// same hover computation so the open-modifier armed underline can decorate
    /// exactly those cells without re-scanning the row at paint time. Kept in
    /// lockstep with `hovered_path` (set/cleared together); `None` whenever
    /// `hovered_path` is `None`, so it is permanently `None` while the feature is
    /// off and the default hover path is byte-identical.
    pub(in crate::native) hovered_path_cells:
        Option<crate::native::app::click_hint::HoverPathCells>,
    /// The bare (non-OSC-8) URL currently under the pointer
    /// whose scheme is openable, or `None`. The full URI string to open; drives
    /// the pointer (hand) cursor and the Ctrl+click open exactly like an OSC 8
    /// hyperlink. Permanently `None` while the `interactive_urls` setting is off
    /// (the scanner is gated off before it runs), so the default hover path is
    /// byte-identical. Always `None` when the hovered cell already carries an
    /// OSC 8 hyperlink - that explicit path wins, so a cell is never
    /// double-decorated.
    pub(in crate::native) hovered_url: Option<String>,
    /// The visible-cell span of `hovered_url`, captured in the
    /// same hover computation so the open-modifier armed underline can decorate
    /// exactly those cells. Kept in lockstep with `hovered_url` (set/cleared
    /// together), so it is permanently `None` while the feature is off.
    pub(in crate::native) hovered_url_cells: Option<crate::native::app::click_hint::HoverPathCells>,
    /// Button Protocol chip hover: the LIVE button currently under the pointer,
    /// or `None`. Drives the pointer (hand) cursor and the chip's hovered
    /// visual state. Recomputed per pointer move, gated on the `buttons`
    /// setting before any terminal query, so the default hover path is
    /// byte-identical. Never holds an invalidated button (a dead chip is inert
    /// and must not invite a click).
    pub(in crate::native) hovered_button: Option<crate::core::ButtonHit>,
    /// Test seam: synthetic stat-gate so headless hover
    /// tests resolve path spans against an injected fs map, never the real
    /// filesystem. Production builds compile this out and use `FsResolveProbe`.
    #[cfg(test)]
    pub(in crate::native) test_path_probe: crate::native::app::interactive_paths::MapProbe,
    pub(in crate::native) pointer_drag: PointerDrag,
    pub(in crate::native) selection_block: bool,
    pub(in crate::native) drag_anchor_unit: Option<AbsoluteSelectionRange>,
    pub(in crate::native) clicks: ClickTracker,
    pub(in crate::native) last_selection_autoscroll: Option<Instant>,
    pub(in crate::native) report_button: Option<crate::core::MouseButton>,
    /// CTRL-CLICK-OPEN latch: `true` while the left button is held after a
    /// Ctrl/Cmd+click over a resolved span was intercepted and opened. The
    /// paired left release is then swallowed so a mouse-reporting app sees
    /// neither the press nor the release for that gesture (matching
    /// kitty/iTerm2/GNOME Terminal). Cleared at the start of every fresh left
    /// press, so a release lost to focus change never swallows a later click.
    pub(in crate::native) swallow_open_left_release: bool,
    /// Button Protocol B3 press latch: the button hit under a consumed plain
    /// left press, held until the paired release. The release fires the click
    /// report only when it resolves the SAME span (same id, viewport row, and
    /// start column) still `Live`; anything else - drag-off, scroll, block
    /// invalidation, a resize reflow - cancels silently. Cleared at the start
    /// of every fresh left press, so a release lost to a focus change never
    /// fires a stale button.
    pub(in crate::native) pressed_button: Option<crate::core::ButtonHit>,
    pub(in crate::native) viewport: Viewport,
    pub(in crate::native) search: SearchUi,
    pub(in crate::native) hints: Option<HintsUi>,
    pub(in crate::native) copy_mode: Option<CopyModeState>,
    /// Where the last failed-command jump landed. The next jump steps from that
    /// row while the view has not moved since, so repeated previous/next walks
    /// the failures instead of finding the same block again from the middle of
    /// the view. Any scroll invalidates it.
    pub(in crate::native) failed_nav_anchor: Option<FailedNavAnchor>,
    pub(in crate::native) search_restore_viewport: Option<usize>,
    pub(in crate::native) last_scrollback_len: usize,
    /// Physical output-row baseline, shared by rendering and trim reconciliation.
    pub(in crate::native) last_scrollback_pushes: u64,
    /// Last scrollback front-trim epoch reconciled into absolute-coordinate UI
    /// state. A mismatch means row zero moved and stale selections cannot be
    /// trusted to name the same bytes.
    pub(in crate::native) last_scrollback_trim_epoch: u64,
    pub(in crate::native) scrollback_coordinate_baseline: ScrollbackCoordinateBaseline,
    pub(in crate::native) cursor_blink: CursorBlinkState,
    pub(in crate::native) cursor_anim_alpha: f32,
    pub(in crate::native) cursor_ease_deadline: Option<Instant>,
    pub(in crate::native) cursor_ease_phase_on: bool,
    pub(in crate::native) cursor_ease_toggle_at: Option<Instant>,
    pub(in crate::native) cursor_anim_offset: [f32; 2],
    pub(in crate::native) cursor_slide_deadline: Option<Instant>,
    pub(in crate::native) cursor_slide_start: Option<Instant>,
    pub(in crate::native) cursor_slide_from_px: [f32; 2],
    /// The cell size (width, height) the last slide update measured in. A
    /// different size (a font or scale change that kept the grid) snaps.
    pub(in crate::native) cursor_slide_cell: Option<(u32, u32)>,
    pub(in crate::native) cursor_streak: crate::native::app::cursor_streak::CursorStreakState,
    pub(in crate::native) row_fade_starts: Vec<Option<Instant>>,
    pub(in crate::native) last_output_pushes_for_fade: u64,
    pub(in crate::native) row_fade_dimensions: Option<crate::core::Dimensions>,
    pub(in crate::native) row_fade_epoch: u64,
    /// Stable next-frame boundary for active new-row fades; `None` at rest.
    pub(in crate::native) row_fade_next_frame: Option<Instant>,
    /// Sub-row scroll remainder in rows (SCROLL-FEEL Tier 2), invariant
    /// `(-1.0, 1.0)`; whole rows carry into `viewport`. Drives
    /// [`Self::scroll_frac_offset`]. `0.0` at rest.
    pub(in crate::native) scroll_frac_rows: f32,
    pub(in crate::native) scroll_frac_offset: f32,
    /// SCROLL-GLIDE forward-chase follower. `glide_visual` is the rendered
    /// viewport position in offset-rows; it eases toward the integer
    /// `viewport` offset while `glide_active`. `glide_target` is the logical
    /// offset being chased (a between-frame change of it, e.g. output growth,
    /// snaps the glide). `glide_last_tick` is the previous frame time for the
    /// frame-rate-independent step. Inactive/at rest: `glide_active == false`,
    /// `glide_visual == offset`, and the render path is byte-identical.
    pub(in crate::native) glide_visual: f32,
    pub(in crate::native) glide_active: bool,
    pub(in crate::native) glide_target: usize,
    pub(in crate::native) glide_last_tick: Option<Instant>,
    /// Stable next-frame boundary for an active glide; `None` at rest.
    pub(in crate::native) glide_next_frame: Option<Instant>,
    /// Remote reconnect anchor. `Some` only for sessions launched through
    /// the `ssh` connect path; `None` for a local shell, so exit classification
    /// and the reconnect prompt never engage for a local session. See
    /// [`RemoteReconnect`].
    pub(in crate::native) reconnect: Option<RemoteReconnect>,
    /// True while this remote session's link has dropped (`ssh` exit 255) and the
    /// in-pane reconnect prompt is showing. Keys drive the prompt (Enter to
    /// reconnect, Esc/Ctrl+D to dismiss) rather than the now-dead shell. Cleared
    /// on a successful reconnect or when the tab is closed.
    pub(in crate::native) awaiting_reconnect: bool,
    /// Image paste-through upload descriptor. `Some` only on a remote
    /// *integrated* ssh session; `None` for a local shell or an integration-off
    /// plain-ssh tab, so image paste-through never engages there. See
    /// [`RemoteUpload`].
    pub(in crate::native) upload: Option<RemoteUpload>,
    /// The remote host this session is connected to, or
    /// `None` for a local shell. Set by the `ssh` connect path to the
    /// saved-profile alias (when opened from a `hosts.conf` entry) or the
    /// literal `[user@]host[:port]` destination (ad-hoc). Captured into the
    /// shape snapshot so restore respawns the pane through the connect path
    /// instead of a local shell at the remote's cwd. Never set on a local
    /// session, so a local pane's capture/restore is unchanged.
    pub(in crate::native) remote_destination: Option<String>,
    /// Named launch profile that opened this local pane, if any. Captured into
    /// the workspace shape for faithful restore. Remote and attached panes keep
    /// this `None`.
    pub(in crate::native) launch_profile: Option<String>,
    /// Authored theme this session's profile selected (its `appearance.theme`),
    /// if the launch profile set one. Held as session state so a global theme
    /// sweep (settings write, OS-appearance flip, restore seed) re-derives per
    /// session instead of flattening a profile tab to the global theme, and so
    /// the window chrome can present the profile theme while this pane is active.
    /// `None` for a plain tab or a profile that inherits the global theme; the
    /// authored (non-CVD) theme is stored so the current CVD mode/strength apply
    /// on top at each sweep. Re-resolved on restore from `launch_profile`, so it
    /// need not be persisted separately.
    pub(in crate::native) profile_theme: Option<crate::theme::Theme>,
    /// Read-only (input-disabled) pane flag. While set, no user input (keys,
    /// IME commits, paste, file-drop text, image-paste uploads, or mouse
    /// reports) reaches this pane's PTY; copy, search, scroll, selection,
    /// resize, and focus reports stay available. Every input write site asks
    /// `App::pane_accepts_input`, the single policy helper. Persisted per leaf
    /// in the workspace shape (older snapshots load writable) and painted as a
    /// `READ-ONLY` label in the pane. Default `false`.
    pub(in crate::native) read_only: bool,
}

/// One tab in the strip. It owns a layout tree of panes (a binary
/// [`PaneNode`]) and tracks which pane within the tab is focused. A fresh tab
/// is a single [`PaneNode::Leaf`], which the render/resize paths treat
/// byte-identically to today's single-session window (design doc §2.3). Pane
/// splits retain the same tab identity while adding or removing leaf sessions.
pub(in crate::native) struct Tab {
    /// Creation identity, seeded once from the first pane token. It remains
    /// valid after that pane closes and moves with the tab between owners.
    pub(in crate::native) identity: SessionToken,
    pub(in crate::native) layout: PaneNode,
    pub(in crate::native) focused: SessionToken,
    /// Optional user-assigned tab name (the Phase-0 rename feature). When set it
    /// overrides the focused pane's shell-derived title in the tab strip. Once a
    /// tab can hold several panes the name is no longer 1:1 with a session, so
    /// the override lives on the tab, not the session (design doc §2.4/§9.5).
    pub(in crate::native) title_override: Option<String>,
    /// Zoom / toggle-fullscreen-pane state (tmux `Ctrl-b z`, §7 K2-zoom). When
    /// `true` the focused pane is rendered full-bleed across the whole content
    /// rect while the **layout tree underneath is preserved**, so un-zoom
    /// restores the exact prior geometry. A structural change (split, close,
    /// equalize) clears it. Zoom on a single-pane tab is meaningless and never
    /// set (the toggle is a no-op there), but every zoom-aware path also guards
    /// on pane count so a stray flag can never perturb the single-pane render.
    pub(in crate::native) zoomed: bool,
    /// How the tab places its panes: tiled by the split tree (the default),
    /// stacked (the focused pane fills the content rectangle), or floating
    /// (cell rectangles in z-order). The split tree above stays the single
    /// source of truth for which panes exist and their stable order; the
    /// arrangement only decides geometry, so switching modes never restarts a
    /// pane and switching back restores the tiled geometry exactly.
    pub(in crate::native) arrangement: crate::native::float_layout::Arrangement,
    /// Unseen-activity latch for the rollup indicator. Set when a bell rings in one
    /// of this tab's panes while the tab is NOT the active-visible tab; cleared
    /// once the tab is viewed (it is the active tab of the active workspace). Tab
    /// granularity is the finest useful rollup unit; workspace-level activity is
    /// DERIVED from its tabs ([`WorkspaceSet::workspace_has_activity`]) rather than
    /// stored twice. The tab bar, rail and Session Navigator read it.
    pub(in crate::native) activity: bool,
}

impl Tab {
    /// A single-pane tab wrapping one session.
    pub(super) fn single(token: SessionToken) -> Self {
        Self {
            identity: token,
            layout: PaneNode::leaf(token),
            focused: token,
            title_override: None,
            zoomed: false,
            arrangement: crate::native::float_layout::Arrangement::Tiled,
            activity: false,
        }
    }

    /// True when this tab should render/resize as a single full-bleed pane: it
    /// is in zoom mode AND zoom is meaningful (multi-pane, focused leaf present).
    /// A zoomed single-pane tab is impossible (the toggle is a no-op there), but
    /// the pane-count guard keeps the single-pane fast path byte-identical even
    /// if the flag were ever set spuriously.
    pub(super) fn is_effectively_zoomed(&self) -> bool {
        self.zoomed && !self.layout.is_single_pane() && self.layout.contains(self.focused)
    }
}

/// One workspace: a named, ordered list of tabs with a focused (active) tab
/// (design doc §3.1). The workspace layer sits ABOVE tabs - a [`WorkspaceSet`]
/// owns an ordered list of these plus the single, flat session arena that every
/// tab's panes reference by token. Per the §3.3 naming hazard this layer is
/// never called a "session".
pub(in crate::native) struct Workspace {
    /// Creation identity, independent of active tab and surviving pane tokens.
    /// Workspace and tab identities occupy separate object-kind namespaces.
    pub(in crate::native) identity: SessionToken,
    /// User-visible, renameable label; defaults to "Workspace N". Read by the
    /// command palette / keyboard layer and the workspace-rail chrome.
    pub(in crate::native) name: String,
    /// The tabs of this workspace, in strip order. `Tab` is unchanged.
    pub(in crate::native) tabs: Vec<Tab>,
    /// Index into `tabs` of the focused tab.
    pub(in crate::native) active_tab: usize,
    /// The host alias this workspace is bound to. When `Some`, a
    /// New Tab opened while this workspace is active routes through the remote
    /// connect path for that host instead of spawning a local shell; the
    /// "New Local Tab" escape hatch always spawns a local shell regardless.
    /// `None` (the default) is byte-identical to the local-only behavior before host binding.
    pub(in crate::native) default_profile: Option<String>,
    /// Optional named launch profile bound to this workspace (v0.14). When set,
    /// New Tab uses the profile resolver unless a host binding wins. Distinct
    /// from [`Self::default_profile`], which remains a connection-host alias.
    pub(in crate::native) launch_profile: Option<String>,
}

impl Workspace {
    /// Reconcile focus after removing a tab from a nonempty workspace.
    pub(super) fn adjust_active_tab_after_removal(&mut self, removed: usize) {
        if self.active_tab == removed {
            self.active_tab = removed.min(self.tabs.len() - 1);
        } else if self.active_tab > removed {
            self.active_tab -= 1;
        }
    }

    /// A fresh workspace wrapping a single single-pane tab for `token`.
    pub(super) fn single(name: String, token: SessionToken) -> Self {
        Self {
            identity: token,
            name,
            tabs: vec![Tab::single(token)],
            active_tab: 0,
            default_profile: None,
            launch_profile: None,
        }
    }
}

/// The generated default label for the workspace that will sit at zero-based
/// rail `index` ("Workspace 1", "Workspace 2", …). Kept in one place so the
/// spawn sites and the PRISTINE-CONSUME default-name check
/// ([`WorkspaceSet::is_single_pristine_workspace`]) can never disagree about
/// what an untouched, never-renamed workspace is called.
pub(super) fn default_workspace_name(index: usize) -> String {
    format!("Workspace {}", index + 1)
}

/// Test-only observer of a fresh local model whose read pump just started.
#[cfg(test)]
pub(in crate::native) type PumpStartedHook = Box<dyn FnMut(&Arc<Mutex<Terminal>>) + Send>;

/// The workspace list and the session arena that backs it (design doc §3.1).
///
/// The hierarchy is `WorkspaceSet` -> [`Workspace`] -> [`Tab`] -> pane. Sessions
/// live in ONE arena keyed by [`SessionToken`] so pump-thread lookup by token
/// stays O(1) and never has to walk the hierarchy (§5 rule 1); the workspace /
/// tab / pane tree carries only presentation and focus. Splitting `tabs` /
/// `active_tab` out of the set and into [`Workspace`] is a one-level push-down:
/// the arena, token counter, and every global toggle stay on the set, so the
/// ~35 `Deref` sites and all keyboard/cursor/selection paths are untouched by
/// construction. `Deref`/`DerefMut` resolve to the focused pane of the active
/// tab of the ACTIVE workspace. With a single workspace this is behaviourally
/// identical to the previous single-`Vec<Tab>` model.
pub(in crate::native) struct WorkspaceSet {
    pub(in crate::native) sessions: HashMap<SessionToken, Session>,
    pub(in crate::native) workspaces: Vec<Workspace>,
    pub(super) active_ws: usize,
    pub(super) next_token: u64,
    /// Exclusive upper bound of this set's disjoint token range. A window mints
    /// tokens in `[base, token_ceiling)` where `base` is its seed token (0 for
    /// the primary window, a stride multiple for each sibling, seeded by
    /// `window_owner::next_window_token_base`). `mint_session_token` REFUSES at
    /// the ceiling rather than mint a token in the next window's range, so a
    /// window that exhausts its 2^40-token stride fails a session spawn closed
    /// instead of silently aliasing a sibling's token. Derived from the initial
    /// session token in [`Self::new`]; the primary/test path (token 0) gets
    /// `WINDOW_TOKEN_STRIDE`.
    pub(super) token_ceiling: u64,
    pub(super) proxy: Option<EventWaker>,
    /// Whether output recording is currently enabled (`session_replay`). Newly
    /// spawned sessions inherit this so recording follows the live setting;
    /// [`Self::set_recording_enabled`] fans a toggle out to every session's
    /// recorder handle. Default off ⇒ the plain path is untouched.
    pub(super) recording_enabled: bool,
    /// Local hostname injected into every terminal model so OSC 7
    /// `file://host/path` URLs from the local shell can update cwd while remote
    /// hosts remain rejected by the core.
    pub(super) local_hostname: Option<String>,
    /// Whether newly spawned local default shells should receive OdyTTY's OSC
    /// 133 integration wrapper. Existing sessions are not modified.
    pub(super) shell_integration_enabled: bool,
    /// East Asian Ambiguous width policy a fresh plain local, ssh, or
    /// attached mirror model is born with, before its read pump starts, so
    /// the first bytes a child prints are laid out (and, for a local or ssh
    /// child, cursor reports answered) at the window's policy. A profile
    /// launch carries its own merged value instead.
    /// Existing sessions are not modified.
    pub(super) ambiguous_wide: bool,
    /// Test-only observer run on a fresh local model right after its read
    /// pump started and before the session is inserted, which is the point
    /// where the App's post-spawn initialization has not run yet.
    #[cfg(test)]
    pub(in crate::native) pump_started_hook: Option<PumpStartedHook>,
    /// Whether the owning window has applied a surface-derived grid yet.
    /// Until then a local spawn only knows the placeholder grid, so it is
    /// held (see `crate::pty::spawn_held`) and released by
    /// [`Self::start_held_launches`].
    pub(super) launch_geometry_settled: bool,
    /// Whether a held launch may still be waiting for release. The seed
    /// session of a window is spawned held, so this starts `true`. It stays
    /// set after the first surface grid while a held pane's backend resize
    /// has not yet succeeded.
    pub(super) held_launches_pending: bool,
    /// Whether the owning window exists and has armed the held-launch
    /// fallback (see [`Self::arm_held_launch_fallback`]); a pane spawned held
    /// after that is armed at spawn.
    pub(super) held_fallback_armed: bool,
}

impl Deref for WorkspaceSet {
    type Target = Session;

    fn deref(&self) -> &Self::Target {
        self.active()
    }
}

impl DerefMut for WorkspaceSet {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.active_mut()
    }
}

impl WorkspaceSet {
    pub(in crate::native) fn new(initial: Session, proxy: Option<EventWaker>) -> Self {
        let token = initial.id;
        let next_token = token.0.saturating_add(1);
        // This set's disjoint token range is `[base, ceiling)` where `base` is
        // rounded down to the stride boundary at or below the seed token and
        // `ceiling` is the next stride boundary strictly above it. The primary
        // window and every test seed at token 0, so their ceiling is one full
        // stride (2^40): unreachable in practice, and the sequence stays the
        // unchanged 0, 1, 2, ....
        let stride = crate::native::window_owner::WINDOW_TOKEN_STRIDE;
        let token_ceiling = (token.0 / stride).saturating_add(1).saturating_mul(stride);
        let mut sessions = HashMap::new();
        sessions.insert(token, initial);
        Self {
            sessions,
            workspaces: vec![Workspace::single(default_workspace_name(0), token)],
            active_ws: 0,
            next_token,
            token_ceiling,
            proxy,
            recording_enabled: false,
            local_hostname: None,
            shell_integration_enabled: false,
            ambiguous_wide: false,
            #[cfg(test)]
            pump_started_hook: None,
            launch_geometry_settled: false,
            held_launches_pending: true,
            held_fallback_armed: false,
        }
    }

    /// The active workspace. An empty provisional tear-out source is suspended
    /// by its host and must not call this method. Otherwise the last workspace
    /// closing exits the app, and `active_ws` is kept in range by every
    /// workspace-removing path; the fallback to the first workspace mirrors
    /// `active_focused_token`'s defensive lookup, so a stray index panics
    /// only in debug builds (see [`Self::active_workspace_slot`]).
    pub(super) fn active_workspace(&self) -> &Workspace {
        &self.workspaces[self.active_workspace_slot()]
    }

    pub(super) fn active_workspace_mut(&mut self) -> &mut Workspace {
        let idx = self.active_workspace_slot();
        &mut self.workspaces[idx]
    }

    /// The index [`Self::active_workspace`] resolves: `active_ws`, or the first
    /// workspace if a stray index is ever out of range. Callers that index
    /// `workspaces` themselves use this, so they resolve the same workspace
    /// as the accessor instead of panicking where it would not. A stray index
    /// is a bug, so debug builds assert against it.
    pub(super) fn active_workspace_slot(&self) -> usize {
        assert!(
            !self.workspaces.is_empty(),
            "WorkspaceSet always holds at least one workspace"
        );
        debug_assert!(
            self.active_ws < self.workspaces.len(),
            "active workspace index {} out of range ({} workspaces)",
            self.active_ws,
            self.workspaces.len()
        );
        if self.active_ws < self.workspaces.len() {
            self.active_ws
        } else {
            0
        }
    }

    /// The active tab of the active workspace, if the workspace has one.
    pub(super) fn active_tab_ref(&self) -> Option<&Tab> {
        let ws = self.active_workspace();
        ws.tabs.get(ws.active_tab)
    }

    pub(super) fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        let ws = self.active_workspace_mut();
        ws.tabs.get_mut(ws.active_tab)
    }

    /// Locate the `(workspace index, tab index)` of the tab whose layout tree
    /// contains `token`, scanning ALL workspaces. Pane close / shell-exit reap a
    /// token that may live in a background workspace, and attach dedup
    /// deep-switches to whichever workspace owns a token - both need the full
    /// scan, not the active workspace alone.
    pub(in crate::native) fn locate_token(&self, token: SessionToken) -> Option<(usize, usize)> {
        self.workspaces.iter().enumerate().find_map(|(ws_idx, ws)| {
            ws.tabs
                .iter()
                .position(|tab| tab.layout.contains(token))
                .map(|tab_idx| (ws_idx, tab_idx))
        })
    }

    /// Number of workspaces. The app's close-tab exit guard keys on this: the
    /// last tab of the last workspace exits, but the last tab of a non-last
    /// workspace merely closes that workspace.
    pub(in crate::native) fn workspace_count(&self) -> usize {
        self.workspaces.len()
    }

    /// True when `token` is the only pane of the only tab of the only
    /// workspace, so closing it closes the window.
    pub(in crate::native) fn is_only_pane(&self, token: SessionToken) -> bool {
        match self.workspaces.as_slice() {
            [ws] => match ws.tabs.as_slice() {
                [tab] => tab.layout.is_single_pane() && tab.layout.contains(token),
                _ => false,
            },
            _ => false,
        }
    }

    /// True when the whole set is exactly one untouched,
    /// freshly-spawned workspace - the state a bare launch produces. Used at
    /// open-layout time to decide whether an append should CONSUME this default
    /// workspace (replace it, closing its pane without asking) rather than leave
    /// it beside the restored set, so a layout opened onto a fresh window yields
    /// exactly what was saved.
    ///
    /// Shape: one workspace still bearing its generated
    /// ([`default_workspace_name`]) name, with no host binding and no launch
    /// profile, holding a single tab with no title override, not zoomed, tiled,
    /// and a single leaf pane. The pane: a local shell (no remote destination,
    /// no attached session-host session, no launch profile), writable, and
    /// known to be idle at its prompt. A foreground job that is running, or
    /// that cannot be read (`Unknown`: every Windows ConPTY session, a poisoned
    /// lock), is not pristine, so the caller asks before replacing it. ANY
    /// other state appends as before.
    pub(in crate::native) fn is_single_pristine_workspace(&self) -> bool {
        if self.workspaces.len() != 1 {
            return false;
        }
        let ws = &self.workspaces[0];
        let shape = ws.name == default_workspace_name(0)
            && ws.default_profile.is_none()
            && ws.launch_profile.is_none()
            && ws.tabs.len() == 1
            && ws.tabs[0].title_override.is_none()
            && !ws.tabs[0].zoomed
            && ws.tabs[0].arrangement == crate::native::float_layout::Arrangement::Tiled
            && ws.tabs[0].layout.is_single_pane();
        shape
            && self.sessions.get(&ws.tabs[0].focused).is_some_and(|pane| {
                pane.remote_destination.is_none()
                    && pane.attached_session_id.is_none()
                    && pane.launch_profile.is_none()
                    && !pane.read_only
                    && pane.foreground_job_state() == crate::pty::ForegroundJob::None
            })
    }

    /// The token of the focused pane of the active tab - the `Deref` target.
    /// The fallbacks (the first tab, then token 0) only cover a broken
    /// invariant, which debug builds assert against: token 0 can name another
    /// window's session range.
    pub(super) fn active_focused_token(&self) -> SessionToken {
        let ws = self.active_workspace();
        debug_assert!(
            ws.active_tab < ws.tabs.len(),
            "active tab index {} out of range ({} tabs)",
            ws.active_tab,
            ws.tabs.len()
        );
        ws.tabs
            .get(ws.active_tab)
            .or_else(|| ws.tabs.first())
            .map(|tab| tab.focused)
            .unwrap_or(SessionToken(0))
    }

    /// The focused session. If the focused token has no session (a broken
    /// invariant, asserted in debug builds) release builds fall back to an
    /// arbitrary session rather than panic, so input could reach the wrong
    /// pane only after such a bug.
    pub(in crate::native) fn active(&self) -> &Session {
        let token = self.active_focused_token();
        debug_assert!(
            self.sessions.contains_key(&token),
            "focused token {token:?} has no session"
        );
        self.sessions
            .get(&token)
            .or_else(|| self.sessions.values().next())
            .expect("WorkspaceSet always holds at least one session while active() is called")
    }

    /// The mutable twin of [`Self::active`], with the same fallback.
    pub(in crate::native) fn active_mut(&mut self) -> &mut Session {
        let token = self.active_focused_token();
        debug_assert!(
            self.sessions.contains_key(&token),
            "focused token {token:?} has no session"
        );
        if self.sessions.contains_key(&token) {
            return self
                .sessions
                .get_mut(&token)
                .expect("token presence just checked");
        }
        self.sessions
            .values_mut()
            .next()
            .expect("WorkspaceSet always holds at least one session while active_mut() is called")
    }

    pub(in crate::native) fn active_id(&self) -> SessionToken {
        self.active_focused_token()
    }

    /// A clone of the event-loop proxy, for background workers that need to wake
    /// a redraw when they finish (e.g. the Test Connection probe). `None` in
    /// headless / test builds without a real event loop.
    pub(in crate::native) fn event_proxy(&self) -> Option<EventWaker> {
        self.proxy.clone()
    }

    /// A clone of the winit proxy itself, for consumers that hand it to a
    /// platform object. One clone, like [`Self::event_proxy`]; `None` for a
    /// set that was built without a real event loop.
    pub(in crate::native) fn winit_event_proxy(
        &self,
    ) -> Option<winit::event_loop::EventLoopProxy<UserEvent>> {
        self.proxy.as_ref()?.winit_proxy().cloned()
    }

    #[cfg(test)]
    pub(in crate::native) fn active_position(&self) -> usize {
        self.active_workspace().active_tab
    }

    /// Mint the next token for a session this set is about to insert, advancing
    /// the set's own sequential counter. Production live-spawn, attach, and
    /// restore paths mint through here. Uniqueness ACROSS windows comes from
    /// each set allocating within its own disjoint range (the owner seeds a
    /// sibling window's base; the primary window's base is 0), so within one
    /// window this stays the unchanged `0, 1, 2, ...` sequence.
    pub(in crate::native) fn mint_session_token(&mut self) -> Option<SessionToken> {
        // Refuse at the disjoint-range ceiling rather than mint a token that
        // would fall in a sibling window's range (or, at u64 saturation, alias
        // this set's own last token). A spawn caller treats `None` as an
        // exhausted-range spawn refusal; in practice a window never approaches
        // 2^40 sessions, so this only fires on a violated invariant.
        if self.next_token >= self.token_ceiling {
            return None;
        }
        let token = SessionToken(self.next_token);
        self.next_token = self.next_token.saturating_add(1);
        Some(token)
    }

    /// True when this set's arena currently holds `token`. The window owner uses
    /// this to route a `UserEvent` to the window that presently owns the
    /// session, so a PTY wake that arrives after a merge lands on the new owner
    /// and a wake for an already-closed session is a no-op.
    pub(in crate::native) fn owns_session(&self, token: SessionToken) -> bool {
        self.sessions.contains_key(&token)
    }

    pub(in crate::native) fn get_mut(&mut self, token: SessionToken) -> Option<&mut Session> {
        self.sessions.get_mut(&token)
    }

    /// Remove the sessions for `tokens`, in order, as one step. When a token
    /// has no session (a corrupt tree, or a token named twice), every session
    /// already removed goes back and that token is returned, so the arena is
    /// left as it was. Window merge and tab or pane moves take their sessions
    /// through this before they change any tree.
    pub(in crate::native) fn take_sessions(
        &mut self,
        tokens: &[SessionToken],
    ) -> Result<Vec<Session>, SessionToken> {
        let mut taken = Vec::with_capacity(tokens.len());
        for token in tokens {
            let Some(session) = self.sessions.remove(token) else {
                for (put_back, session) in tokens.iter().zip(taken) {
                    self.sessions.insert(*put_back, session);
                }
                return Err(*token);
            };
            taken.push(session);
        }
        Ok(taken)
    }

    /// Read access to a session by token (multi-pane render dispatch snapshots
    /// each visible pane's terminal through this).
    pub(in crate::native) fn get(&self, token: SessionToken) -> Option<&Session> {
        self.sessions.get(&token)
    }

    /// Every session, in tab order (and, within a tab, tree order). For
    /// single-pane tabs this is exactly the old `Vec<Session>` order, so
    /// position-indexed callers (resize, scrollback cap, test seams) are
    /// unchanged; it still visits every pane once.
    pub(in crate::native) fn iter(&self) -> impl Iterator<Item = &Session> {
        self.workspaces
            .iter()
            .flat_map(|ws| ws.tabs.iter())
            .flat_map(move |tab| {
                tab.layout
                    .leaves()
                    .into_iter()
                    .filter_map(move |token| self.sessions.get(&token))
            })
    }

    #[cfg(test)]
    pub(in crate::native) fn len(&self) -> usize {
        self.sessions.len()
    }

    pub(in crate::native) fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// The focused-pane token of the tab at `position` in the strip.
    pub(in crate::native) fn token_at_position(&self, position: usize) -> Option<SessionToken> {
        self.active_workspace()
            .tabs
            .get(position)
            .map(|tab| tab.focused)
    }

    /// The strip index of the tab that contains `token` as one of its panes.
    pub(in crate::native) fn position_of_token(&self, token: SessionToken) -> Option<usize> {
        self.active_workspace()
            .tabs
            .iter()
            .position(|tab| tab.layout.contains(token))
    }

    /// The token of an already-open session attached by host id `session_id`, if
    /// any (Phase 14 attach dedup). Scans every session for an attached one whose
    /// recorded host id matches, so a re-selected session can switch to its
    /// existing tab instead of appending a duplicate. `None` when no open tab
    /// mirrors that host.
    pub(in crate::native) fn find_attached_tab(&self, session_id: &str) -> Option<SessionToken> {
        self.sessions
            .iter()
            .find(|(_, session)| session.attached_session_id.as_deref() == Some(session_id))
            .map(|(token, _)| *token)
    }

    #[cfg(test)]
    pub(in crate::native) fn push(&mut self, session: Session) -> SessionToken {
        let id = session.id;
        self.next_token = self.next_token.max(id.0.saturating_add(1));
        self.sessions.insert(id, session);
        self.active_workspace_mut().tabs.push(Tab::single(id));
        id
    }

    /// Move a single-session set's sole session onto `new` and rebuild every
    /// tab/pane reference to it (test-only). Lets a cross-window merge test give
    /// two headless windows disjoint tokens without an event-loop proxy, since
    /// both default headless launch sessions are token 0.
    #[cfg(test)]
    pub(in crate::native) fn rekey_sole_session_for_test(&mut self, new: SessionToken) {
        assert_eq!(self.sessions.len(), 1, "rekey expects exactly one session");
        let (_old, mut session) = self.sessions.drain().next().expect("one session present");
        session.id = new;
        self.sessions.insert(new, session);
        for ws in &mut self.workspaces {
            ws.identity = new;
            for tab in &mut ws.tabs {
                tab.identity = new;
                tab.layout = crate::native::layout::PaneNode::leaf(new);
                tab.focused = new;
            }
        }
        self.next_token = self.next_token.max(new.0.saturating_add(1));
    }

    /// Insert `session` into the arena and append it as a brand-new
    /// single-pane workspace (test-only), WITHOUT switching to it - the
    /// workspace-level analogue of [`Self::push`], so headless tests can build
    /// multi-workspace sets without an event-loop proxy for `new_workspace`'s
    /// PTY spawn.
    #[cfg(test)]
    pub(in crate::native) fn push_workspace(&mut self, session: Session) -> SessionToken {
        let id = session.id;
        self.next_token = self.next_token.max(id.0.saturating_add(1));
        self.sessions.insert(id, session);
        let name = default_workspace_name(self.workspaces.len());
        self.workspaces.push(Workspace::single(name, id));
        id
    }

    /// Insert a session into the arena **without** a tab (test-only), so headless
    /// tests can drive [`Self::split_active_with`] - the pure tree-mutation half
    /// of a split - without spawning a real PTY for the new pane.
    #[cfg(test)]
    pub(super) fn push_arena_only(&mut self, session: Session) -> SessionToken {
        let id = session.id;
        self.next_token = self.next_token.max(id.0.saturating_add(1));
        self.sessions.insert(id, session);
        id
    }

    /// True when the active tab is rendering one pane full-bleed (zoom mode).
    /// Drives the render path's divider suppression and the redraw decision.
    #[cfg(test)]
    pub(in crate::native) fn active_is_zoomed(&self) -> bool {
        self.active_tab_ref()
            .map(Tab::is_effectively_zoomed)
            .unwrap_or(false)
    }

    /// The active tab's pane layout tree (for the render/geometry layer).
    pub(in crate::native) fn active_layout(&self) -> Option<&PaneNode> {
        self.active_tab_ref().map(|tab| &tab.layout)
    }

    /// Number of panes in the active tab (1 ⇒ the byte-identical single path).
    #[cfg(test)]
    pub(in crate::native) fn active_pane_count(&self) -> usize {
        self.active_tab_ref()
            .map(|tab| tab.layout.pane_count())
            .unwrap_or(1)
    }

    /// True when the active tab holds exactly one pane - the byte-identical
    /// render/resize fast path (design doc §2.3).
    pub(in crate::native) fn active_is_single_pane(&self) -> bool {
        self.active_tab_ref()
            .map(|tab| tab.layout.is_single_pane())
            .unwrap_or(true)
    }

    /// True when there is exactly one tab and it carries a custom
    /// `title_override`. The tab bar's show rule uses this
    /// so a single renamed "workflow" tab is visible even below the usual
    /// two-tab threshold.
    pub(in crate::native) fn lone_tab_has_title_override(&self) -> bool {
        let ws = self.active_workspace();
        ws.tabs.len() == 1
            && ws
                .tabs
                .first()
                .is_some_and(|tab| tab.title_override.is_some())
    }

    /// The active workspace index (rail highlight / palette current-marker).
    pub(in crate::native) fn active_workspace_index(&self) -> usize {
        self.active_ws
    }

    /// The display name of the workspace at rail index `idx`, or `None` when out
    /// of range.
    pub(in crate::native) fn workspace_name(&self, idx: usize) -> Option<&str> {
        self.workspaces.get(idx).map(|ws| ws.name.as_str())
    }

    /// The immutable creation identity of the workspace at rail index `idx`.
    pub(in crate::native) fn workspace_identity(&self, idx: usize) -> Option<SessionToken> {
        self.workspaces.get(idx).map(|ws| ws.identity)
    }

    /// The current rail index of the workspace with creation identity
    /// `identity`, or `None` once it has closed.
    pub(in crate::native) fn workspace_index_of(&self, identity: SessionToken) -> Option<usize> {
        self.workspaces
            .iter()
            .position(|ws| ws.identity == identity)
    }

    /// The display names of every workspace, in rail order. Feeds the command
    /// palette's per-workspace "switch to …" rows; each row's index selects
    /// the workspace identity captured with this list.
    pub(in crate::native) fn workspace_names(&self) -> Vec<String> {
        self.workspaces.iter().map(|ws| ws.name.clone()).collect()
    }

    /// The host alias the active workspace is bound to, or
    /// `None` when it is a plain local workspace. `handle_new_tab` routes New Tab
    /// through the remote connect path when this is `Some`.
    pub(in crate::native) fn active_workspace_default_profile(&self) -> Option<&str> {
        self.active_workspace().default_profile.as_deref()
    }

    /// The named launch profile bound to the active workspace, if any.
    pub(in crate::native) fn active_workspace_launch_profile(&self) -> Option<&str> {
        self.active_workspace().launch_profile.as_deref()
    }

    /// Clear any workspace-scoped launch-profile override that names `profile`,
    /// across every workspace in the set. Used when the named profile is deleted
    /// so a stale binding cannot outlive it. Returns whether any override was
    /// cleared so the caller can persist the change.
    pub(in crate::native) fn clear_launch_profile_named(&mut self, profile: &str) -> bool {
        let mut changed = false;
        for workspace in &mut self.workspaces {
            if workspace.launch_profile.as_deref() == Some(profile) {
                workspace.launch_profile = None;
                changed = true;
            }
        }
        changed
    }

    /// Rewrite any workspace-scoped launch-profile override naming `old` to
    /// `new`, across every workspace. Used when a named profile is renamed so a
    /// workspace binding follows the rename. Returns whether anything changed.
    pub(in crate::native) fn rename_launch_profile(&mut self, old: &str, new: &str) -> bool {
        let mut changed = false;
        for workspace in &mut self.workspaces {
            if workspace.launch_profile.as_deref() == Some(old) {
                workspace.launch_profile = Some(new.to_owned());
                changed = true;
            }
        }
        changed
    }

    /// The host alias the workspace at rail index `idx` is bound to,
    /// or `None` when out of range or unbound. Read for the rail context menu's
    /// Bind/Unbind conditional, which targets the CLICKED slot rather than the
    /// active workspace.
    pub(in crate::native) fn workspace_default_profile_at(&self, idx: usize) -> Option<&str> {
        self.workspaces.get(idx)?.default_profile.as_deref()
    }
}
