// SPDX-License-Identifier: GPL-3.0-only
//! `App` state ownership for the native window: field declarations,
//! construction, and the active-session dereference.
//!
//! `App` remains the single native-window state owner and the single point where
//! terminal/writer/search/viewport access retargets to the active session. Only
//! the declaration and the constructors live here; every behavior stays on its
//! existing call path. Field visibility is `pub(super)` (and
//! `pub(in crate::native)` where it already reached that far), which is exactly
//! the reach these fields had while they were declared in the parent module.

use super::*;

/// Application state driving the `winit` event loop.
///
/// The window is created lazily on `resumed` per `winit`'s portability
/// contract, and any startup failure is captured so it can be surfaced after
/// the loop returns.
pub(in crate::native) struct App {
    pub(super) options: NativeOptions,
    /// The launch-scoped local session eligible for `--hold`. Set only for the
    /// initial session and consumed at its first EOF, so tabs/panes created
    /// later never inherit the command-line option.
    pub(super) hold_session: Option<SessionToken>,
    /// A held, already-exited session awaiting its first non-release key event.
    pub(super) held_exit: Option<SessionToken>,
    /// Active *authored* presentation theme (from `ODYTTY_THEME`, updated on
    /// settings changes). The theme as written - what round-trips/authoring
    /// read; the colors published to the renderer are [`Self::effective_theme`].
    pub(super) theme: Theme,
    /// Theme actually published to the renderer (U4): [`Self::theme`] after
    /// colour-vision-deficiency adaptation. Equal to `theme` when `cvd_mode` is
    /// off (byte-identical plain path). Recomputed only in `apply_settings` via
    /// [`Self::cvd_cache`], never per frame.
    pub(super) effective_theme: Theme,
    /// The theme currently pushed to the window chrome and GPU (`gpu.set_theme`,
    /// `text::set_default_colors`). Equals [`Self::effective_theme`] for a plain
    /// active tab, or the active profile tab's CVD-adapted profile theme. Held
    /// so [`App::present_active_session_chrome`] only bumps the presentation
    /// epoch when the presented theme actually changes on a tab/workspace switch.
    pub(super) chrome_theme: Theme,
    /// One-entry cache for [`Self::effective_theme`] keyed on
    /// `(authored theme, cvd_mode, cvd_strength)` so repeated applies skip the
    /// palette re-floor.
    pub(super) cvd_cache: CvdThemeCache,
    /// Active optional visual treatment (selected once from `ODYTTY_VISUAL`,
    /// default off). Drives the ambient scanline uniform; presentation-only and
    /// fully disableable. The core never sees it.
    pub(super) visual: VisualEffect,
    pub(super) window: Option<Arc<Window>>,
    pub(super) gpu: Option<GpuState>,
    /// Last mouse-cursor shape pushed to the window. Tracked so
    /// [`Self::apply_cursor_icon`] only calls `Window::set_cursor` on an actual
    /// change (winit issues a platform request each call). Starts at the winit
    /// default (`Default` arrow) which matches a freshly created window.
    pub(super) cursor_icon: CursorIcon,
    /// Last pointer position in window physical pixels. Chrome is window-level
    /// UI, so its hit testing must survive active-session changes that clear the
    /// per-session pointer cache used by terminal-content interactions.
    pub(super) window_pointer_px: Option<(f64, f64)>,
    pub(super) sessions: WorkspaceSet,
    /// Process-lifetime, bounded history used by Session Navigator's honest
    /// reopen action. It holds launch descriptors only, never a terminal or PTY.
    pub(super) navigator_recently_closed:
        VecDeque<crate::native::session_navigator::ClosedNavigatorItem>,
    /// Native presentation epoch for pixel-affecting state outside the terminal
    /// core revision: theme/default-color changes, atlas/font changes, and
    /// other settings that make identical snapshots build different vertices.
    pub(super) presentation_epoch: u64,
    /// Test override that turns bidi display reordering on without the
    /// `bidi_reorder` setting (see `bidi_gate`).
    #[cfg(test)]
    pub(super) bidi_display_for_test: bool,
    /// The content map the last single-pane frame presented while bidi
    /// reordering was on; `None` otherwise.
    pub(super) bidi_frame_map: Option<crate::grid::BidiDisplayMap>,
    /// The content map each pane of the last split frame presented while bidi
    /// reordering was on; empty otherwise.
    pub(super) bidi_pane_maps: Vec<(SessionToken, crate::grid::BidiDisplayMap)>,
    /// The last content plan of each terminal a frame planned, reused while
    /// its key is unchanged (see `bidi_gate::App::cached_content_map`).
    pub(super) bidi_plan_cache: std::cell::RefCell<crate::grid::BidiPlanCache>,
    /// SH2 status-gutter invalidation epoch. Bumped when the core reports prompt
    /// marks changed while the status gutter is enabled, so a pure OSC 133
    /// status transition (which need not move the terminal render revision)
    /// still forces a non-retained redraw and the gutter repaints. Stays at its
    /// initial value while the gutter is off.
    pub(super) prompt_marks_epoch: u64,
    /// Whole-window content dimensions last applied by native resize. Tracked
    /// so a `Resized` event that does not change the whole-cell grid skips
    /// redundant model/PTY resize work (idempotence): only surface reconfigure
    /// runs. Pane grids are separate (see `focused_grid`).
    pub(in crate::native) grid: Dimensions,
    /// Latest modifier state, tracked across `ModifiersChanged` events so a key
    /// press can be encoded with the Ctrl/Alt/Shift held at press time. `winit`
    /// delivers modifier changes separately from key events, so this must be
    /// remembered rather than read off each `KeyboardInput`.
    pub(super) modifiers: Modifiers,
    /// Native-only Super/Logo modifier state. This is deliberately kept out of
    /// `input::Modifiers` because Super-based local shortcuts must not affect
    /// PTY key encoding.
    pub(super) super_key: bool,
    /// Lowercase character of a binding press this window consumed. The
    /// matching release and one delivery of that character are dropped so
    /// the chord glyph never reaches a pane. Focus loss clears the modifier
    /// cache and does not clear this latch: the cache can look idle while
    /// the leftover event is still in flight. A new window spawned by the
    /// chord inherits the same character.
    pub(super) consumed_chord: Option<char>,
    /// The release of [`Self::consumed_chord`] has been observed. On the
    /// window that handled the chord, a later unmodified press is ordinary
    /// typing. On a window that inherited the latch, that first press is
    /// still the leftover and is dropped.
    pub(super) consumed_chord_released: bool,
    /// This window inherited the latch from the chord that created it. The
    /// first bare press of the letter is dropped whether it arrives before
    /// or after the key-up. The window that handled the chord leaves this
    /// false, so a press after the key-up there is real typing.
    pub(super) consumed_chord_inherited: bool,
    /// Physical keys whose last press local UI consumed (search, modals,
    /// launchers, the prefix engine, held exit). Their repeats and release
    /// never reach the PTY encoder, so Kitty and Win32 input reporting never
    /// see half of a key event. A press that reaches the encoder removes its
    /// key. Bounded by the number of distinct physical keys.
    pub(super) locally_consumed_keys: Vec<PhysicalKey>,
    /// Set when the key event being routed reached the PTY encoder.
    pub(super) key_reached_pty_encoder: bool,
    pub(super) key_bindings: KeyBindings,
    /// Multiplexer prefix engine (§7). Holds the configurable prefix chord, the
    /// pane-action table, and the transient prefix-pending state. Additive: when
    /// no prefix is pending (or the prefix is `off`), it leaves the input path
    /// byte-identical.
    pub(super) prefix_engine: PrefixEngine,
    /// Session that owned keyboard focus before the most recent activation.
    /// Used to route DEC focus reports to both sides of a tab/workspace switch.
    pub(super) last_active_session: SessionToken,
    pub(super) settings: Settings,
    pub(super) settings_reloader: SettingsReloader,
    /// Latest settings produced by a high-frequency overlay interaction
    /// (slider drag / key repeat). Coalesced so expensive live applies such as
    /// font-size atlas rebuilds happen at most once per frame/event burst.
    pub(super) pending_overlay_settings: Option<Settings>,
    /// In-flight native save dialogs. Only opaque range authority is retained;
    /// command text is projected after the dialog returns and its generation is
    /// revalidated.
    pub(super) pending_command_exports: HashMap<u64, command_output::PendingCommandExport>,
    /// In-flight scrollback save dialogs, keyed from the same request-id
    /// counter. The export is captured when the action runs, so the pending
    /// entry holds the bounded (32 MiB) file contents.
    pub(super) pending_scrollback_exports: HashMap<u64, scrollback_export::PendingScrollbackExport>,
    pub(super) next_command_export_id: u64,
    /// Opaque command authority captured when the content context menu opens.
    pub(super) context_command_handle: Option<(SessionToken, crate::core::CommandRangeHandle)>,
    /// The targets the open command palette's indexed rows name, captured when
    /// it opened (see [`palette_ui::PaletteTargets`]).
    pub(super) palette_targets: palette_ui::PaletteTargets,
    /// ID1: when set, the authored theme `cursor`/`selection`/`search` roles
    /// drive cursor color and selection/search highlight fills (with
    /// RV1-floored foregrounds) instead of the historical inverse / hardcoded
    /// treatments. Default-on by design; `themed_ui_roles = off`
    /// restores the legacy rendering path.
    pub(super) themed_ui_roles: bool,
    /// Native in-window overlay state. It is presentation-only: widgets
    /// composite into snapshot copies and never mutate terminal state or PTY.
    pub(super) overlay: OverlayUi,
    /// Native-side clipboard owner. Kept alive across copy/paste operations so
    /// Linux clipboard contents remain served after Ctrl+Shift+C.
    pub(super) clipboard: NativeClipboard,
    pub(super) resize_debounce: ResizeDebouncer,
    /// Env-gated memory-attribution sampler (`ODYTTY_MEMORY_REPORT`). Inert
    /// unless the gate is set: it then contributes no wake deadline and no work
    /// beyond one `Option` check per maintenance pass.
    pub(super) memory_sampler: memory_report::MemorySampler,
    /// Presentation-only producer for debounced `columns × rows` feedback.
    /// The shared transient HUD owns painting and expiry.
    pub(super) resize_hud: resize_hud::ResizeHud,
    /// BLACK-SCREEN-ON-RESTORE: pending bounded retry for a transiently-skipped
    /// frame. When a render returns [`FrameOutcome::Skipped`] (the surface
    /// acquire timed out / was occluded, e.g. the first frame as a Windows DX12
    /// surface recovers on restore), this holds the instant to retry. Folded
    /// into [`Self::next_wake_deadline`] so the retry rides the existing
    /// `WaitUntil` model (no busy-poll); cleared once due or once a frame
    /// presents. `None` on the steady-state path, so the idle wake set is
    /// unchanged when nothing is skipping.
    pub(super) skipped_frame_retry_deadline: Option<Instant>,
    /// Monotonic origin for the graphics-animation clock (Kitty `a=f`/`a=a`).
    /// Frame timing lives in the terminal core, which keeps no clock of its own,
    /// so the core is driven with milliseconds measured from this instant.
    pub(super) graphics_clock_epoch: Instant,
    /// Next instant a visible animated image needs a new frame, recomputed in
    /// the about-to-wait maintenance pass and folded into
    /// [`Self::next_wake_deadline`]. `None` whenever no visible placement shows
    /// an animation - which is every session that does not use animated
    /// graphics, so the idle wake set is unchanged.
    pub(super) animated_graphics_deadline: Option<Instant>,
    /// A complete run of transiently skipped presents. This is independent of
    /// the bounded retry counter because restore and surface recovery reset that
    /// counter before the eventual successful present. The episode therefore
    /// retains the true duration and skip total for one end-of-episode record.
    pub(super) skip_episode: SkipEpisode,
    /// ANTI-FREEZE ESCALATION: bounded surface-recreate budget for a chronic
    /// acquire-timeout episode (see [`SkipEscalation`]). Re-armed only by a
    /// successful present, mirroring the freeze watchdog's semantics, so the
    /// budget cannot be refilled by the very retries that are failing.
    pub(super) skip_escalation: SkipEscalation,
    /// A restore signal arrived while a skip episode was active. Consumed once
    /// immediately before the next render to retire the starved swapchain using
    /// the same non-blocking reconfigure primitive as surface recovery.
    pub(super) pending_surface_reconfigure: bool,
    /// BLACK-SCREEN-ON-RESTORE: count of consecutive `Skipped` frames with no
    /// successful present in between. Caps the bounded retry (see
    /// [`MAX_SKIPPED_RETRIES`]) so a persistently-unavailable surface can't
    /// wake-loop forever. Reset to 0 on any present / reconfigure and on a
    /// restore (`Resized` to a non-zero size).
    pub(super) consecutive_skipped_frames: u32,
    /// Monotonic count of `RedrawRequested` events actually
    /// DELIVERED to this app. The discriminator between the two ways "no frame
    /// presented" can look identical from the outside:
    ///
    /// - counter advancing, `frames_presented` flat → the windowing system is
    ///   asking us to draw and the render path is not answering. A real stall.
    /// - counter flat → the windowing system is not asking us to draw at all.
    ///   That is the correct steady state for an asleep or occluded surface;
    ///   for a focused visible Wayland surface that still owes a frame, the
    ///   callback hatch treats a long-flat counter as a stuck callback.
    ///
    /// Never reset; the watchdog compares it against its own episode-start
    /// snapshot rather than resetting it here.
    pub(super) redraws_delivered: u64,
    /// Sticky once the GPU device is lost. Rendering stays paused for the
    /// rest of the window's life: no path rebuilds device-owned state, so
    /// redraws skip every GPU step and render-only timers leave the wake set.
    pub(super) gpu_device_lost: bool,
    /// Start of the current interval in which a frame is owed. The Wayland
    /// callback escape hatch uses this to distinguish ordinary callback jitter
    /// from a callback that has stopped arriving.
    pub(super) frame_owed_since: Option<Instant>,
    /// Delivered-redraw counter captured when [`Self::frame_owed_since`] opens.
    pub(super) redraws_delivered_at_owed_start: u64,
    /// Last direct paint made by the Wayland callback escape hatch.
    pub(super) last_frame_callback_hatch_at: Option<Instant>,
    /// Headless-test override for the live window + GPU presentation gate.
    #[cfg(test)]
    pub(super) frame_callback_hatch_presentation_active_for_test: Option<bool>,
    /// Headless-test paint sink used instead of entering the GPU path.
    #[cfg(test)]
    pub(super) frame_callback_hatch_paints_for_test: u64,
    /// BLACK-SCREEN-ON-RESTORE: whether the window is currently minimized (its
    /// surface reported a 0x0 size via `Resized`). Used to suppress the skipped-
    /// frame retry while minimized - there is nothing to paint, so a retry would
    /// only burn wakeups. Cleared on the next non-zero `Resized` (restore).
    pub(super) window_minimized: bool,
    /// Last occlusion state reported by the windowing backend. Kept separate
    /// from minimize because a covered window need not have a zero-sized
    /// surface, while either state must suppress the Wayland callback hatch.
    pub(super) window_occluded: bool,
    /// Active divider drag: the tree-order index of the active tab's divider the
    /// pointer grabbed, while a left-drag is in progress (design doc §4.2). Only
    /// ever `Some` inside a multi-pane tab; `None` otherwise, so the single-pane
    /// pointer path is unaffected.
    pub(super) divider_drag: Option<usize>,
    /// Auto-width cache: the rail band width (cells) currently baked into
    /// the content-grid reservation. `reconcile_rail_auto_width` reflows the
    /// grid only when the live resolved width diverges from this, so a title
    /// change / tab add-remove / max-width edit re-sizes the content exactly
    /// once. 0 on the top-bar / hidden path.
    pub(super) rail_reserved_cols: usize,
    /// `true` while the left button is held after grabbing the
    /// rail's inner (content-facing) edge to resize it. Pointer motion then sets
    /// a manual width; release persists it. Only ever `true` while a rail is
    /// shown, so the top-bar / single-pane paths are unaffected.
    pub(super) rail_seam_drag: bool,
    /// Double-click detection for the rail seam (reset-to-auto). Keyed on
    /// a fixed synthetic point so two quick seam presses register as a double-
    /// click; reset on an actual drag move so a drag-then-grab is not misread as
    /// one. Separate from the grid/rename trackers.
    pub(super) rail_seam_clicks: ClickTracker,
    /// Seam drag for the top tab bar's bottom edge (adjustable height): `true`
    /// while the left button is held after grabbing that edge. Pointer motion
    /// then sets a manual height in rows; release persists it. Only ever `true`
    /// while the top bar is shown, so the rail / no-chrome paths are unaffected.
    pub(super) tab_bar_seam_drag: bool,
    /// Double-click detection for the tab-bar bottom seam (reset-to-auto),
    /// mirroring `rail_seam_clicks` on the height axis. Keyed on a fixed
    /// synthetic point so two quick seam presses register as a double-click;
    /// reset on an actual drag move so a drag-then-grab is not misread as one.
    pub(super) tab_bar_seam_clicks: ClickTracker,
    /// Test-only clock injection for the next seam press. Production always
    /// reads the monotonic clock directly; deterministic tests consume this
    /// value once through `seam_click_instant`.
    #[cfg(test)]
    pub(super) seam_click_at_for_test: Option<Instant>,
    /// Rail auto-hide timing state machine. Inert unless
    /// `tab_rail_autohide` is on and the chrome is a side rail; when active it
    /// drives the reveal/hide of the floating rail overlay from the pointer edge
    /// zone, keyboard flashes, and the debounce/grace timers. The reservation is
    /// removed (`tab_reserve` → NONE) the moment autohide is active, so reveal is
    /// a pure overlay and never reflows content. Only the side-band reservation
    /// goes: the top strip reserve remains.
    pub(super) rail_autohide: rail_autohide::RailAutohide,
    /// The previous physical pointer x fed to the reveal machine, for the
    /// motion-aware trigger: the segment from this to the current sample is
    /// tested against the edge zone so a fast approach that jumps clean over a
    /// static point zone still arms. `None` before the first sample and after the
    /// pointer leaves the window (so a re-entry never fabricates a segment across
    /// the whole surface). Only meaningful while auto-hide is active.
    pub(super) last_rail_pointer_px: Option<f64>,
    /// RAIL-DRAG: the in-flight drag-to-reorder gesture on a workspace rail
    /// slot, or `None` when no rail drag is active. Armed by a left press on a
    /// workspace slot, tracked on pointer motion (drop-target index), committed
    /// on release through the shipped `move_workspace` engine, and cancelled by
    /// Escape. Holds the rail auto-hide open for its lifetime (see
    /// `rail_pinned_open`).
    pub(super) rail_ws_drag: Option<RailWorkspaceDrag>,
    /// The IME candidate-window area last sent to the platform (origin and
    /// cell size, window pixels) while a composition showed text. A redraw
    /// reissues it only when the anchor moved.
    pub(super) ime_cursor_area_sent: Option<([f32; 2], [u32; 2])>,
    /// The logical cursor the most recently built frame drew for the focused
    /// session, captured under the same terminal lock as that frame's
    /// snapshot. The candidate window follows this cursor, not a later read
    /// of the live terminal, so it anchors where the presented frame drew
    /// the composition. `None` until a frame is built.
    pub(super) ime_drawn_cursor: Option<crate::core::Position>,
    /// TOP-TAB-DRAG: the in-flight top-strip tab reorder gesture.
    pub(super) top_tab_drag: Option<TopTabDrag>,
    /// Whether the window currently holds focus. Blink pauses (cursor solid)
    /// while unfocused, matching common terminal behavior.
    pub(super) focused: bool,
    /// Per-session record of the font report last published (see `font_report`).
    pub(super) font_report_sent: HashMap<SessionToken, super::font_report::SentFontReport>,
    /// Button Protocol B3 focus-transfer exclusion (the Ghostty #11167 class):
    /// set on every focus gain, taken by the next content left press. That
    /// press - the click that activated the window - never latches a button;
    /// everything else about it (selection, opens, reports) is unchanged. A
    /// deliberate second click then works normally. Over-approximates for a
    /// keyboard focus gain followed by a click (that click is excluded too)  -
    /// the safe side: a button fires a PTY write, so a click whose intent was
    /// "give this window focus" must never trigger one.
    pub(super) focus_click_pending: bool,
    /// Focus was lost while a text paste (clipboard or file drop) awaited its
    /// confirmation. The cancel settles at the end of the event batch, in
    /// `run_about_to_wait_maintenance`, and only if focus was not regained in
    /// the same batch. Some compositors (Hyprland at drop time) send a keyboard
    /// leave and enter for the same surface microseconds apart; an immediate
    /// cancel on the leave would discard the preview the drop just raised.
    /// No key can reach an unfocused window in between, so nothing can be
    /// authorized in the gap.
    pub(super) paste_focus_loss_pending: bool,
    /// Whether this unfocused episode has already requested platform user
    /// attention for a bell. Cleared when the window regains focus.
    pub(super) bell_attention: bell::BellAttentionLatch,
    /// Separate attention episode for completion/OSC notification policy; BEL
    /// remains independently configured and cannot consume this latch.
    pub(super) notification_attention: bell::BellAttentionLatch,
    /// Application-boundary limiter shared by all panes.
    pub(super) notification_limiter: crate::native::notifications::NotificationLimiter,
    /// Instant the context menu was last opened. A press that lands on the menu
    /// within [`CONTEXT_MENU_INPUT_DEBOUNCE`] of opening is swallowed: it can
    /// only be a stale queued click replaying (a human needs longer to see the
    /// menu, move to an item, and click). This hardens against the "phantom
    /// menu-item activation" seen when a burst of queued presses flushed into a
    /// freshly opened menu. `None` while no context menu is open.
    pub(super) context_menu_opened_at: Option<Instant>,
    /// Test-only: whether the last `open_context_menu` decided to run the
    /// interactive-path scan. Records the PATH-GATE decision at its exact site so
    /// a test can assert a chrome (rail/tab) right-click skips the stat-probing
    /// scan while a content right-click still runs it.
    #[cfg(test)]
    pub(super) last_menu_path_scan_for_test: bool,
    /// BELL visual-flash start instant, set when a bell is drained while the
    /// bell mode wants a visual flash. `None` when no flash is in flight (the
    /// off / urgent-only path), so the default render path emits no flash quad.
    pub(super) bell_flash_start: Option<Instant>,
    /// Stable next-frame boundary for an in-flight bell flash. Updated only
    /// when the flash starts or advances; `None` at rest.
    pub(super) bell_flash_next_frame: Option<Instant>,
    /// Monotonic epoch bumped once per rebuild while the bell flash is active so
    /// each animation frame reclassifies the render cache (the flash alpha moves
    /// while cell content does not). Constant while no flash is in flight.
    pub(super) bell_flash_epoch: u64,
    /// Transient native status line used for open failures and bounded neutral
    /// security notices. `None` on the idle path, so the default render path is
    /// byte-identical. Auto-expires after [`open_notice::NOTICE_DURATION`].
    pub(super) open_notice: Option<open_notice::OpenNotice>,
    /// Optional update notifications: this window's vote, retained results,
    /// banner, and first-launch card state. Idle and silent with checks off.
    pub(super) update: update_ui::UpdateUi,
    #[cfg(test)]
    pub(super) test_opener_os: Option<super::platform_opener::OpenerOs>,
    #[cfg(test)]
    pub(super) test_local_cwd_trusted: Option<bool>,
    #[cfg(test)]
    pub(super) test_opened_argv: Option<Vec<Vec<String>>>,
    /// OSC 52 write authority is native-window state: one bounded pending
    /// request, ephemeral per-PTY consent, and the neutral-notice rate limit.
    pub(super) osc52_write: osc52::Osc52WriteState,
    /// UX-A (Phase 11): in-memory, per-launch click-to-open discoverability
    /// state - the transient bottom-left "Ctrl+click to open" hint plus the
    /// mis-click bookkeeping that decides when to raise it. NOT persisted; resets
    /// every window launch. Idle (and byte-identity-irrelevant) on the default /
    /// feature-off path: the painter and signature both early-out when not shown.
    pub(super) click_hint: click_hint::ClickHintState,
    /// One reusable centered text HUD for bounded window-level feedback. Font
    /// zoom owns the current producer; resize feedback may share the same
    /// replace-in-place surface. `None` internally at rest, so it adds no paint
    /// or wake work on the default path.
    pub(super) transient_hud: transient_hud::TransientHud,
    /// Last named profile applied by auto-switch, used to bound ping-pong when
    /// multiple rules match the same host/directory context.
    pub(super) profile_switch_recent: Option<String>,
    /// Last pane and host/cwd context used for auto-switch evaluation. Clears
    /// recency only when this context changes so repeated cwd events cannot
    /// flap, and a switch in one pane never suppresses another pane's.
    pub(super) profile_switch_context:
        Option<(SessionToken, super::profile_switch::ProfileSwitchContext)>,
    /// Active IME pre-edit (composition) string as delivered by `winit`'s
    /// `Ime::Preedit`. Empty when no composition is in progress. Rendered inline
    /// at the terminal cursor; never sent to the PTY until the IME commits.
    pub(super) ime_preedit: String,
    /// Session that began the current IME composition. A delayed commit after
    /// activation must never be written to the newly focused PTY.
    pub(super) ime_session: Option<SessionToken>,
    /// Owner of a composition that ended (empty pre-edit or an IME edge) on a
    /// pane that is no longer active. Its late commit is refused however late
    /// it arrives; a new pre-edit, a key press, a pointer press or a window
    /// focus change clears it.
    pub(super) ime_settled_owner: Option<SessionToken>,
    #[cfg(test)]
    pub(super) focus_reports_for_test: Vec<(SessionToken, bool)>,
    #[cfg(test)]
    pub(super) osc52_background_empty_replies_for_test: usize,
    pub(super) autoclose: Option<Duration>,
    pub(super) deadline: Option<Instant>,
    /// OS-THEME: last known OS dark/light appearance preference, or `None` until
    /// the compositor surfaces one (always `None` on X11, where the signal is
    /// absent). Read only while [`Settings::follow_os_theme`] is on; off the
    /// default path it is never consulted.
    pub(super) os_theme: Option<winit::window::Theme>,
    /// External palette following watcher. Armed only when
    /// [`Settings::follow_external_palette`] is on with an explicit path.
    pub(super) external_palette_follow: crate::external_palette::ExternalPaletteFollow,
    /// Repaint requests issued because the followed palette status changed
    /// on screen (test observation of the redraw path).
    #[cfg(test)]
    pub(super) palette_status_redraws: usize,
    /// CLOSE-CONFIRM: set when the confirmation dialog is accepted (or the
    /// non-confirming close path decides to exit) so `window_event` can exit the
    /// loop after the overlay outcome is applied - `apply_overlay_outcome` only
    /// has `&mut self` and cannot reach the `ActiveEventLoop` itself.
    pub(super) pending_exit: bool,
    /// Image paste-through confirm state. `Some` while a clipboard image
    /// pasted into a remote integrated tab awaits Enter/Esc: keys drive the
    /// prompt (Enter uploads, Esc/Ctrl+D cancels) instead of the shell. The
    /// image bytes are held here until confirmed so nothing leaves the machine
    /// on the paste keystroke alone.
    pub(super) pending_image_paste: Option<PendingImagePaste>,
    /// Original clipboard/PRIMARY text held behind the suspicious-paste modal.
    /// Nothing reaches the PTY until an explicit outcome consumes this value.
    pub(super) pending_text_paste: Option<PendingTextPaste>,
    pub(super) pending_file_drop: Option<(SessionToken, crate::native::file_drop::FileDropBatch)>,
    #[cfg(test)]
    pub(super) file_drop_shell_for_test: Option<crate::shell_integration::ShellKind>,
    /// v0.15.0 D New Window seam: a request to open a same-process sibling
    /// window, captured on the window-open chord and serviced by the process
    /// window owner (which spawns the sibling `App` in-process instead of
    /// re-execing a new process). `None` at rest, so the single-window path is
    /// unaffected.
    pub(super) pending_new_window: Option<crate::native::app::NewWindowRequest>,
    /// v0.15.0 A quick-terminal seam: a captured request to toggle (summon or
    /// hide) the dedicated quick terminal, set by the global shortcut backend or
    /// a "Toggle Quick Terminal" command and drained by the process window owner
    /// (which owns the single quick-terminal lifecycle). Zero at rest, so the
    /// ordinary window path is unaffected.
    pub(super) pending_quick_toggles: usize,
    /// This window is the source of a live tab drag: the host skips its
    /// maintenance and presentation until the drag completes.
    pub(super) live_drag_source: bool,
    /// This window is the provisional destination of a live tab drag.
    pub(super) live_drag_destination: bool,
    /// Returns provisional sessions before unexpected App disposal.
    pub(super) live_tab_recovery: Option<super::reparent::LiveTabRecovery>,
    /// Withhold the first buffer until ordered Wayland attachment is acknowledged.
    pub(super) live_drag_map_blocked: bool,
    #[cfg(target_os = "linux")]
    pub(super) wayland_live_available: bool,
    /// Stable process window identity, minted once at construction and never
    /// reused for the process lifetime. The process window owner names this
    /// window by it (merge target picker, event routing) so a backend
    /// `winit::window::WindowId` changing across a surface recreate never
    /// reassigns identity.
    pub(super) process_window_id: crate::native::window_owner::ProcessWindowId,
    /// v0.15.0 C: monotonic incarnation of THIS window's native Wayland surface,
    /// bumped in `try_resume_presentation` each time the surface is (re)created
    /// and read by the host to publish the ABA-safe file-drop surface registry.
    /// 0 before the first surface exists. Linux/Wayland only.
    #[cfg(target_os = "linux")]
    pub(super) surface_generation: u64,
    /// Test-only override for live Wayland surface presence, since a headless
    /// test App has no winit surface. When `Some`, `wayland_surface_matches`
    /// uses it in place of the real `wl_surface` presence check so routing can
    /// be exercised against live App state without a compositor. Linux tests.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) wayland_surface_present_for_test: Option<bool>,
    /// Test-only override of the X11 backend check, which reads the winit
    /// window handle a headless test App does not have. Linux tests.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) x11_client_for_test: Option<bool>,
    /// v0.15.0 D keyboard window merge seam: a captured request to open the
    /// merge target picker in a direction, set when the user picks "Merge this
    /// window into..." / "Pull window ... into this one" from the command
    /// palette or Session Navigator, and drained by the process window owner
    /// (which has the live sibling-window list the picker needs). `None` at
    /// rest, so the single-window path is unaffected.
    pub(super) pending_merge_picker: Option<crate::native::merge_picker::MergeDirection>,
    /// A pending "move to a new window" request, drained by the window owner.
    pub(super) pending_move: Option<crate::native::app::reparent::MoveRequest>,
    #[cfg(target_os = "linux")]
    pub(super) pending_tear_out_placement: Option<super::hyprland_tear_out::PendingPlacement>,
    #[cfg(target_os = "linux")]
    pub(super) pending_hyprland_follow_title: Option<String>,
    /// Whether an open picker that targets (or was opened by) this window
    /// moves a tab or pane rather than merging windows; selects the badge
    /// wording.
    pub(super) merge_picker_moves: bool,
    /// Host session ids attached in OTHER windows of this process, kept
    /// current by the window owner, so attach dedup spans every window.
    pub(super) peer_attached_sessions: Vec<String>,
    /// v0.15.0 D: how many OTHER live windows this window's owner currently
    /// knows about. The process window owner keeps this current; the command
    /// palette only offers the merge/pull rows when it is non-zero, so a
    /// single-window session never shows a merge row that could only open an
    /// empty (refused) picker. `0` until the owner sets it.
    pub(super) sibling_window_count: usize,
    /// v0.15.0 D: the temporary 1-based numeral this window paints while it is a
    /// candidate in an open keyboard merge target picker, or `None` when no
    /// picker is targeting it. The process window owner sets this on every
    /// candidate when a picker opens and clears it on select/cancel; the
    /// single-pane and multi-pane frame paths paint the badge inside this
    /// window's own surface (compositor independent). `None` at rest, so the
    /// single-window path never paints it.
    pub(super) merge_numeral: Option<u8>,
    /// v0.15.0 D: the number of candidate windows while THIS window is the
    /// origin of an open keyboard merge target picker, or `None` when it is
    /// not. The single-pane and multi-pane frame paths paint a banner inside
    /// the origin so the picker is visible even when every candidate window
    /// is stacked behind it (the numerals themselves paint only inside the
    /// candidates). `None` at rest.
    pub(super) merge_origin_candidates: Option<u8>,
    /// Row 1 (or row 0 on a short pane) of each pane after the latest
    /// multi-pane rebuild, so a headless test can see picker chrome. Empty
    /// until that rebuild runs.
    #[cfg(test)]
    pub(super) multipane_chrome_rows_for_test: Vec<String>,
    /// What each pane's top rows and underlined cells held after the latest
    /// multi-pane rebuild, in paint order.
    #[cfg(test)]
    pub(super) multipane_pane_probe_for_test: Vec<PanePaintProbe>,
    /// Enable headless metrics only while the single-pane redraw probe runs.
    #[cfg(test)]
    pub(super) single_pane_frame_probe_enabled_for_test: bool,
    /// Signature and final geometry decision generated by the single-pane frame.
    #[cfg(test)]
    pub(super) single_pane_frame_probe_for_test: Option<(RenderSignature, GeometryUpdate)>,
    /// Test-only: the window-level overlay layers (snapshot and window-space
    /// origin) the last frame handed to the GPU as `OverlayTop`, in paint order.
    #[cfg(test)]
    pub(super) overlay_top_probe_for_test: Vec<(Snapshot, [f32; 2])>,
    /// Test-only: the solid quads the last multi-pane rebuild composited over
    /// the panes (dividers, window border, strip quads).
    #[cfg(test)]
    pub(super) multipane_frame_quads_for_test: Vec<SolidQuad>,
    /// How many times the chrome reservation asked for a grid reflow.
    #[cfg(test)]
    pub(super) chrome_recomputes_for_test: u32,
    /// Sequence number of the latest split-tab frame, so a pane's retained
    /// presentation is reused only by the very next one.
    pub(super) multipane_frame_seq: u64,
    /// Guarded broadcast input: the process-wide receiver set. A window owns a
    /// private empty set until the process window owner shares its own, so
    /// every window of one process reads and writes the same set.
    pub(super) broadcast: crate::native::broadcast::SharedBroadcast,
    /// Whether other windows of this process may own broadcast receivers. Set
    /// by the window owner; while `false`, a receiver token this window does
    /// not own belongs to a closed pane and is dropped.
    pub(super) broadcast_peer_windows: bool,
    /// The set generation this window last repainted its labels for.
    pub(super) broadcast_seen_generation: u64,
    /// A background Test Connection probe in flight from the Add / Edit
    /// connection form. The worker thread sends its tri-state result here and
    /// wakes a redraw; `run_about_to_wait_maintenance` drains it into the form.
    pub(super) connection_probe: Option<super::connection_probe::PendingConnectionProbe>,
    /// Test-only observation of what a confirmed image paste WOULD upload
    /// (session + PNG byte length), recorded instead of spawning a real `ssh`
    /// worker under `cfg(test)`. Lets the confirm-flow tests prove Enter commits
    /// and Esc cancels without touching the network.
    #[cfg(test)]
    pub(in crate::native) last_image_upload: Option<(SessionToken, usize)>,
    /// Coalesces high-resolution wheel bursts (sub-notch
    /// `PixelDelta` events, fractional `LineDelta`) into discrete notches so one
    /// physical detent is one scroll/zoom step. Identity for a clean
    /// `LineDelta(_, ±1.0)`. Reset on focus loss and overlay open.
    pub(super) wheel_accum: WheelAccumulator,
    /// P1-8: macOS-only per-detent damper for the overlay list wheel path. Emits
    /// exactly one item per physical detent and absorbs the inertial momentum
    /// tail of a trackpad flick. Only consulted on the macOS handler branch of
    /// `handle_overlay_pointer_wheel`; idle (and byte-identity-irrelevant) on
    /// every other target. Reset alongside `wheel_accum` on focus loss and
    /// overlay open.
    pub(super) overlay_wheel: OverlayWheelDamper,
    /// Visible multi-session tab strip state. Presentation-only; the session
    /// model stays in `WorkspaceSet`.
    pub(super) tab_bar: TabBar,
    /// Vertical tab rail state - the sibling of `tab_bar`, active
    /// only when `tab_bar_placement` is a rail. Presentation-only.
    pub(super) tab_rail: TabRail,
    pub(super) rename_state: Option<RenameState>,
    /// Rename-field mouse: double-click detection for the tab-rename field, kept
    /// separate from the terminal-grid `clicks` tracker so a rename word-select
    /// never interacts with a grid selection streak. Reset when a rename opens.
    pub(super) rename_clicks: ClickTracker,
    /// Rename-field mouse: a left-button drag is in progress inside the rename
    /// field. Set on a press that lands on the input line, cleared on release
    /// (or when the rename closes). While set, pointer motion extends the
    /// field selection instead of doing any grid hover/selection work.
    pub(super) rename_dragging: bool,
    /// The keyboard arrange mode for floating panes is armed: arrows move the
    /// focused pane, Shift+arrows resize it, Tab cycles panes, Escape or Enter
    /// leaves. Holds the identity of the tab it was armed on. Never persisted;
    /// it is only honored while that tab is the active, floating tab (see
    /// `App::float_arrange_active`).
    pub(super) float_arrange: Option<SessionToken>,
    /// SLIDER-GUARD: whether the left mouse button is currently held while the
    /// overlay is open. Set on `MouseInput { Pressed, Left }` and cleared on
    /// `MouseInput { Released, Left }` through the overlay pointer path. Used to
    /// gate overlay slider drag moves so that cursor movements after the button
    /// is released can NEVER advance an armed drag - even if the drag state is
    /// somehow stale. `CursorMoved` carries no button state, so this flag is the
    /// reliable held-button seam for the settings-slider path.
    pub(super) overlay_left_held: bool,
    /// Window-wide left-button state for chrome, divider, and scrollbar drag
    /// motion. Every left-button edge updates it before pointer routing, and
    /// focus loss clears it when the release may have landed in another window.
    /// `CursorMoved` carries no button state, so each non-grid drag checks this
    /// flag before advancing an in-flight latch.
    pub(super) pointer_left_held: bool,
    /// Grid analogue of `overlay_left_held`: whether the left button is
    /// currently held during a terminal-grid text selection. Set when
    /// [`Self::begin_selection`] arms a drag, cleared on
    /// [`Self::finish_selection`], on focus loss, and at every active-session
    /// change. The motion path gates selection extension on it so a `Selecting`
    /// latch whose release was lost (mid-drag tab/workspace switch, or an
    /// alt-tab that delivers the release to another window) can NEVER extend
    /// without the button physically down. `CursorMoved` carries no button
    /// state, so this flag is the reliable held-button seam for the grid path.
    pub(super) grid_left_held: bool,
    /// Reportable mouse buttons (see [`owned_release_bit`]) still physically
    /// held whose press belonged to the window rather than the terminal: a
    /// press captured by an open overlay or a pointer-owning modal (copy mode,
    /// the rename prompt), or a button already held when such a modal opened.
    /// Its release is consumed even after the modal has closed, so a
    /// mouse-reporting program never sees a release without its press. A new
    /// press of the same button clears its bit first (the release was lost),
    /// and focus loss clears every bit.
    pub(super) owned_releases: u8,
    /// The restore-home string, cached once at startup so `~`-prefixed path
    /// spans can be expanded at hover time without a per-move environment read:
    /// `HOME` on Unix, `USERPROFILE` on Windows. `None` when it is unset or not
    /// valid UTF-8, which disables tilde expansion; only consulted while
    /// `interactive_paths` is on.
    pub(super) home_dir: Option<String>,
    /// C4 image viewer: the decoded RGBA buffer + dims for the image currently
    /// shown in the `ImageView` overlay, kept so a window resize can recompute
    /// the centered fit-rect without re-decoding. `None` whenever the viewer is
    /// closed; the per-frame [`Self::sync_image_overlay`] clears it (and the GPU
    /// overlay texture) once the overlay is no longer open.
    pub(super) image_overlay: Option<interactive_paths::ImageOverlayState>,
    /// Autosave: whether THIS instance may persist the
    /// workspace shape. Only the primary instance (the one holding the state-dir
    /// lock) autosaves or restores; a second concurrent window sets this `false`
    /// and never writes `workspaces.json`, and so does a primary launched with
    /// a command-line argument. Set once at startup.
    pub(super) autosave_is_primary: bool,
    /// Profile renames/deletes made in this window that the window host has
    /// not yet applied to sibling windows' workspace bindings.
    pub(super) profile_binding_changes: Vec<config_lifecycle::ProfileBindingChange>,
    /// Debounced-autosave deadline: `Some(t)` once a shape mutation is pending a
    /// write at `t`; re-armed on each further mutation so a burst coalesces into
    /// one write, cleared when the write fires. `None` at rest.
    pub(super) autosave_deadline: Option<Instant>,
    /// Last structural fingerprint the autosave observed. `None` until the first
    /// maintenance pass establishes the post-launch baseline (so restore's own
    /// shape does not trigger an immediate redundant write). A change from this
    /// value arms [`Self::autosave_deadline`].
    pub(super) autosave_fingerprint: Option<u64>,
    /// Cwd-only crash checkpoint (see `run_shape_autosave`): the per-pane cwd
    /// fingerprint the last snapshot write captured, `None` until the first
    /// primary maintenance pass sets the baseline.
    pub(super) saved_cwd_fingerprint: Option<u64>,
    /// When a cwd-only change is due to be checkpointed. `None` at rest, so
    /// the idle wake set is unchanged.
    pub(super) cwd_checkpoint_deadline: Option<Instant>,
    /// When the last cwd-only checkpoint was written, for the write budget.
    pub(super) last_cwd_checkpoint: Option<Instant>,
    /// Test-only count of shape writes emitted, so the debounce-coalescing tests
    /// can assert exactly-once without touching the filesystem.
    #[cfg(test)]
    pub(super) autosave_saves: u32,
    /// Test-only: make shape writes fail, as a full disk would.
    #[cfg(test)]
    pub(super) autosave_fail_writes: bool,
    pub(in crate::native) startup_error: Option<NativeError>,
    /// This window holds one reference on the process-wide secure-input
    /// counter. True only while the wish is on and this window has keyboard
    /// focus. False where the mode is unsupported.
    pub(super) secure_input_held: bool,
    /// This window changed the process-wide wish and sibling windows have
    /// not applied it yet.
    pub(super) secure_wish_broadcast: bool,
}

impl Deref for App {
    type Target = Session;

    fn deref(&self) -> &Self::Target {
        self.sessions.active()
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.sessions.active_mut()
    }
}

impl App {
    #[cfg(test)]
    pub(in crate::native) fn new(
        options: NativeOptions,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        pty: Arc<Mutex<PtySession>>,
        settings: Settings,
        settings_reloader: SettingsReloader,
    ) -> Self {
        let session = Session::new(
            crate::native::session::SessionToken(0),
            terminal,
            writer,
            pty,
            None,
        );
        Self::new_with_sessions(
            options,
            WorkspaceSet::new(session, None),
            settings,
            settings_reloader,
        )
    }

    /// Test-only constructor over a headless session source: no real PTY, OS
    /// child, pump thread, or wake pipe. Pure App/UI tests that need only a
    /// terminal model and a writable sink use this so they never inherit a real
    /// shell's synchronous kill+wait teardown (the macOS CI PTY-teardown wedge).
    /// The returned `App` owns a `SessionSource::Headless`; its backing state is
    /// reachable through the active session's `headless_session()` seam.
    #[cfg(test)]
    pub(in crate::native) fn new_headless(
        options: NativeOptions,
        terminal: Arc<Mutex<Terminal>>,
        writer: PtyWriter,
        headless: Arc<crate::native::session::HeadlessSession>,
        settings: Settings,
        settings_reloader: SettingsReloader,
    ) -> Self {
        let session = Session::new_headless(
            crate::native::session::SessionToken(0),
            terminal,
            writer,
            headless,
        );
        Self::new_with_sessions(
            options,
            WorkspaceSet::new(session, None),
            settings,
            settings_reloader,
        )
    }

    pub(in crate::native) fn new_with_sessions(
        options: NativeOptions,
        sessions: WorkspaceSet,
        settings: Settings,
        settings_reloader: SettingsReloader,
    ) -> Self {
        Self::build(options, sessions, settings, settings_reloader, false, true)
    }

    /// A window built around sessions moved out of another window. The
    /// adopted set already carries the source's recording and
    /// shell-integration policy (see `WorkspaceSet::adopting`), so they are
    /// never reseeded from settings: the moved recorders keep their state and
    /// replay frames whether the new window opens, is refused and rolled
    /// back, or stays provisional. Provisional custody also leaves terminal
    /// geometry intact until a release commits the transfer.
    pub(in crate::native) fn new_with_sessions_for_transfer(
        options: NativeOptions,
        sessions: WorkspaceSet,
        settings: Settings,
        settings_reloader: SettingsReloader,
        provisional: bool,
    ) -> Self {
        Self::build(
            options,
            sessions,
            settings,
            settings_reloader,
            provisional,
            false,
        )
    }

    fn build(
        options: NativeOptions,
        sessions: WorkspaceSet,
        settings: Settings,
        settings_reloader: SettingsReloader,
        provisional: bool,
        seed_session_policy: bool,
    ) -> Self {
        let grid = options.initial_grid;
        let hold_session = options.hold.then(|| sessions.active_id());
        let theme = settings.theme;
        // U4: warm the effective-theme cache so the first GPU bring-up publishes
        // the adapted theme. Off (the default) returns the authored theme.
        let mut cvd_cache = CvdThemeCache::default();
        let effective_theme = cvd_cache.resolve(&theme, settings.cvd_mode, settings.cvd_strength);
        let visual = settings.visual;
        let key_bindings = KeyBindings::from_overrides(&settings.key_bindings);
        let prefix_engine = PrefixEngine::from_settings(&settings);
        let autoclose = settings.native_autoclose;
        let themed_ui_roles = settings.themed_ui_roles;
        let update = update_ui::UpdateUi::new(&settings, provisional);
        let mut overlay = OverlayUi::new(&settings);
        overlay.set_settings_environment_overrides(settings_reloader.environment_override_keys());
        let last_active_session = sessions.active_id();
        // `mut` is consumed only by the `cfg(not(test))` onboarding block below;
        // test builds compile that out, so silence the unused_mut there.
        #[cfg_attr(test, allow(unused_mut))]
        let mut app = Self {
            options,
            hold_session,
            held_exit: None,
            theme,
            effective_theme,
            chrome_theme: effective_theme,
            cvd_cache,
            visual,
            window: None,
            gpu: None,
            cursor_icon: CursorIcon::Default,
            window_pointer_px: None,
            sessions,
            navigator_recently_closed: VecDeque::new(),
            presentation_epoch: 0,
            #[cfg(test)]
            bidi_display_for_test: false,
            bidi_frame_map: None,
            bidi_pane_maps: Vec::new(),
            bidi_plan_cache: Default::default(),
            prompt_marks_epoch: 0,
            grid,
            modifiers: Modifiers::default(),
            super_key: false,
            consumed_chord: None,
            consumed_chord_released: false,
            consumed_chord_inherited: false,
            locally_consumed_keys: Vec::new(),
            key_reached_pty_encoder: false,
            key_bindings,
            prefix_engine,
            last_active_session,
            settings,
            settings_reloader,
            pending_overlay_settings: None,
            pending_command_exports: HashMap::new(),
            pending_scrollback_exports: HashMap::new(),
            next_command_export_id: 1,
            context_command_handle: None,
            palette_targets: palette_ui::PaletteTargets::default(),
            themed_ui_roles,
            overlay,
            clipboard: NativeClipboard::default(),
            resize_debounce: ResizeDebouncer::new(RESIZE_DEBOUNCE_INTERVAL),
            memory_sampler: memory_report::MemorySampler::from_env(Instant::now()),
            resize_hud: resize_hud::ResizeHud::default(),
            skipped_frame_retry_deadline: None,
            graphics_clock_epoch: Instant::now(),
            animated_graphics_deadline: None,
            skip_episode: SkipEpisode::default(),
            skip_escalation: SkipEscalation::default(),
            pending_surface_reconfigure: false,
            consecutive_skipped_frames: 0,
            redraws_delivered: 0,
            gpu_device_lost: false,
            frame_owed_since: None,
            redraws_delivered_at_owed_start: 0,
            last_frame_callback_hatch_at: None,
            #[cfg(test)]
            frame_callback_hatch_presentation_active_for_test: None,
            #[cfg(test)]
            frame_callback_hatch_paints_for_test: 0,
            window_minimized: false,
            window_occluded: false,
            divider_drag: None,
            rail_reserved_cols: 0,
            rail_seam_drag: false,
            rail_seam_clicks: ClickTracker::default(),
            tab_bar_seam_drag: false,
            tab_bar_seam_clicks: ClickTracker::default(),
            #[cfg(test)]
            seam_click_at_for_test: None,
            rail_autohide: rail_autohide::RailAutohide::default(),
            last_rail_pointer_px: None,
            rail_ws_drag: None,
            ime_cursor_area_sent: None,
            ime_drawn_cursor: None,
            top_tab_drag: None,
            // Assume focused at startup; the first `Focused` event corrects it.
            focused: !provisional,
            font_report_sent: HashMap::new(),
            // Startup counts as a focus gain: the very first click after
            // launch should not fire a button either.
            focus_click_pending: true,
            paste_focus_loss_pending: false,
            bell_attention: bell::BellAttentionLatch::default(),
            notification_attention: bell::BellAttentionLatch::default(),
            notification_limiter: crate::native::notifications::NotificationLimiter::default(),
            context_menu_opened_at: None,
            #[cfg(test)]
            last_menu_path_scan_for_test: false,
            bell_flash_start: None,
            bell_flash_next_frame: None,
            bell_flash_epoch: 0,
            open_notice: None,
            update,
            #[cfg(test)]
            test_opener_os: None,
            #[cfg(test)]
            test_local_cwd_trusted: None,
            #[cfg(test)]
            test_opened_argv: None,
            osc52_write: osc52::Osc52WriteState::default(),
            click_hint: click_hint::ClickHintState::default(),
            transient_hud: transient_hud::TransientHud::default(),
            profile_switch_recent: None,
            profile_switch_context: None,
            ime_preedit: String::new(),
            ime_session: None,
            ime_settled_owner: None,
            #[cfg(test)]
            focus_reports_for_test: Vec::new(),
            #[cfg(test)]
            osc52_background_empty_replies_for_test: 0,
            autoclose,
            deadline: None,
            os_theme: None,
            external_palette_follow: crate::external_palette::ExternalPaletteFollow::new(),
            #[cfg(test)]
            palette_status_redraws: 0,
            pending_exit: false,
            pending_image_paste: None,
            pending_text_paste: None,
            pending_file_drop: None,
            #[cfg(test)]
            file_drop_shell_for_test: None,
            pending_new_window: None,
            pending_quick_toggles: 0,
            // Fail-closed at the construction boundary: the allocator refuses
            // (returns None) only after 2^64 window constructions, a physically
            // unreachable ceiling. A None here would mean the id space is
            // exhausted; reusing an id is never acceptable, so this panics rather
            // than aliasing a live window's identity.
            live_drag_source: false,
            live_drag_destination: provisional,
            live_tab_recovery: None,
            live_drag_map_blocked: false,
            #[cfg(target_os = "linux")]
            wayland_live_available: false,
            process_window_id: crate::native::window_owner::next_window_id()
                .expect("ProcessWindowId space exhausted (2^64 windows); refusing to reuse an id"),
            #[cfg(target_os = "linux")]
            surface_generation: 0,
            #[cfg(all(test, target_os = "linux"))]
            wayland_surface_present_for_test: None,
            #[cfg(all(test, target_os = "linux"))]
            x11_client_for_test: None,
            pending_merge_picker: None,
            pending_move: None,
            #[cfg(target_os = "linux")]
            pending_tear_out_placement: None,
            #[cfg(target_os = "linux")]
            pending_hyprland_follow_title: None,
            merge_picker_moves: false,
            peer_attached_sessions: Vec::new(),
            sibling_window_count: 0,
            broadcast: crate::native::broadcast::SharedBroadcast::default(),
            broadcast_peer_windows: false,
            broadcast_seen_generation: 0,
            merge_numeral: None,
            merge_origin_candidates: None,
            #[cfg(test)]
            multipane_chrome_rows_for_test: Vec::new(),
            #[cfg(test)]
            multipane_pane_probe_for_test: Vec::new(),
            #[cfg(test)]
            single_pane_frame_probe_for_test: None,
            #[cfg(test)]
            overlay_top_probe_for_test: Vec::new(),
            #[cfg(test)]
            single_pane_frame_probe_enabled_for_test: false,
            #[cfg(test)]
            multipane_frame_quads_for_test: Vec::new(),
            multipane_frame_seq: 0,
            #[cfg(test)]
            chrome_recomputes_for_test: 0,
            connection_probe: None,
            #[cfg(test)]
            last_image_upload: None,
            wheel_accum: WheelAccumulator::default(),
            overlay_wheel: OverlayWheelDamper::default(),
            tab_bar: TabBar::default(),
            tab_rail: TabRail::default(),
            rename_state: None,
            rename_clicks: ClickTracker::default(),
            rename_dragging: false,
            float_arrange: None,
            overlay_left_held: false,
            pointer_left_held: false,
            grid_left_held: false,
            owned_releases: 0,
            // D-10: resolve the interactive-paths `~` home through the shared
            // `restore_home_dir` helper so it uses `%USERPROFILE%` on Windows,
            // not a `HOME` that is normally unset there (which left `~`
            // expansion silently dead). `$HOME` still wins on Unix, unchanged.
            home_dir: crate::native::persistence::restore_home_dir()
                .and_then(|home| home.into_os_string().into_string().ok()),
            image_overlay: None,
            autosave_is_primary: false,
            profile_binding_changes: Vec::new(),
            autosave_deadline: None,
            autosave_fingerprint: None,
            saved_cwd_fingerprint: None,
            cwd_checkpoint_deadline: None,
            last_cwd_checkpoint: None,
            #[cfg(test)]
            autosave_saves: 0,
            #[cfg(test)]
            autosave_fail_writes: false,
            startup_error: None,
            secure_input_held: false,
            secure_wish_broadcast: false,
        };
        // ONBOARD (D-OB-1/D-OB-2): open the first-run welcome card iff the
        // config file does not yet exist (or the env override is set). First-run
        // memory is the user-owned config's existence - no telemetry, no flag
        // file (U6). Materializing the config (saving any setting) retires it.
        //
        // Gated out of test builds: the unit-test harness constructs many Apps
        // through this path with the *host* config-resolver, so a machine
        // without a materialized `odytty.conf` (every fresh CI runner, and any
        // contributor who hasn't saved a setting) would auto-open the overlay
        // and make every overlay-sensitive test non-hermetic. Production
        // (`cfg(not(test))`) is unchanged; the decision itself is covered by the
        // `should_show_onboarding` unit test and the overlay state-machine tests.
        #[cfg(not(test))]
        {
            let onboarding_override = std::env::var_os("ODYTTY_ONBOARDING").is_some();
            let config_path = app.settings_reloader.config_path();
            if !provisional && should_show_onboarding(onboarding_override, config_path) {
                app.overlay.open_onboarding();
                // The update-check card follows the welcome card only on a
                // brand-new install: the config file really is absent (a forced
                // welcome card on an existing config never leads to it).
                app.update.note_first_run(
                    config_path.is_some_and(|path| !path.exists()),
                    config_path.is_some(),
                );
            }
        }
        app.update_start();
        // Phase 2 output recording: seed the initial session's recorder with the
        // configured `session_replay` state at startup, so a window launched
        // with recording already enabled records from the first output. Off (the
        // default) is a no-op. Adopted sessions keep the source's policy.
        if seed_session_policy && !provisional {
            app.sessions
                .set_recording_enabled(app.settings.session_replay);
            app.sessions
                .set_shell_integration_enabled(app.settings.shell_integration);
            app.sessions
                .set_birth_ambiguous_wide(app.settings.ambiguous_width.is_wide());
        }
        // The first window establishes the process wish from its settings.
        // A sibling adopts the wish already in force instead of writing the
        // on-disk value back over it.
        #[cfg(test)]
        let _secure_lock = crate::native::secure_input::secure_input_test_guard();
        app.settings.secure_keyboard_input =
            crate::native::secure_input::bind_window_secure_keyboard_wish(
                app.settings.secure_keyboard_input,
            );
        app.sync_secure_keyboard_input();
        app
    }
}

/// Test probe of one pane's painted snapshot after a multi-pane rebuild.
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub(in crate::native) struct PanePaintProbe {
    pub(in crate::native) focused: bool,
    /// The text of the first three rows (fewer on a shorter pane).
    pub(in crate::native) rows: Vec<String>,
    /// Cells carrying the underline attribute anywhere in the pane.
    pub(in crate::native) underlined: usize,
}
