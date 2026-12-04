// SPDX-License-Identifier: GPL-3.0-only
//! Native window lifecycle and event-loop control flow.
//!
//! Owns resume and window creation, close-request and shell-exit handling, user
//! events, resize and scale changes, focus and active-session transitions,
//! wake-deadline calculation, and the about-to-wait maintenance pass.
//!
//! The `ApplicationHandler` match in the parent module remains the stable event
//! ingress; the arms here are the same bodies reached through the same order.
//! `App` stays the single state owner.

use super::*;

/// Native presenter policy for DECSET 2026 synchronized output.
///
/// The terminal core owns the mode bit. The native layer owns the safety policy:
/// once a hold is observed, grid-content uploads are deferred for at most 150 ms
/// so a crashed application that never sends DECRST 2026 cannot leave the
/// display frozen indefinitely. After the timeout, presentation is released
/// until the application resets the mode and starts a later synchronized batch.
#[derive(Debug, Default)]
pub(in crate::native) struct SynchronizedOutputHold {
    pub(super) active_since: Option<Instant>,
    pub(super) timed_out: bool,
}

impl SynchronizedOutputHold {
    pub(in crate::native) fn should_hold(&mut self, enabled: bool, now: Instant) -> bool {
        if !enabled {
            self.active_since = None;
            self.timed_out = false;
            return false;
        }

        let active_since = *self.active_since.get_or_insert(now);
        if self.timed_out {
            return false;
        }
        if now.saturating_duration_since(active_since) >= SYNCHRONIZED_OUTPUT_TIMEOUT {
            self.timed_out = true;
            return false;
        }
        true
    }

    pub(in crate::native) fn deadline(&self) -> Option<Instant> {
        (!self.timed_out)
            .then_some(self.active_since?)
            .map(|active_since| active_since + SYNCHRONIZED_OUTPUT_TIMEOUT)
    }

    pub(in crate::native) fn is_due(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|deadline| now >= deadline)
    }

    pub(in crate::native) fn is_holding(&self) -> bool {
        self.active_since.is_some() && !self.timed_out
    }

    /// Release the hold with no scheduled wake (the `enabled = false` rest
    /// state). Used to settle a deactivated session's hold: a background tab is
    /// never rendered, so its hold deadline must not linger as a wake source that
    /// nothing consumes. A later synchronized batch on that session,
    /// once active again, re-arms the hold via [`Self::should_hold`].
    pub(in crate::native) fn clear(&mut self) {
        self.active_since = None;
        self.timed_out = false;
    }
}

/// Whether the first-run onboarding card should open at startup (ONBOARD).
/// `env_override` forces it on (the `ODYTTY_ONBOARDING` escape hatch / CI).
/// Otherwise it is a first launch iff the resolved `config_path` does not yet
/// exist. An unresolvable path (no writable config dir) returns `false` -
/// fail-safe to NOT nagging, since dismissal could not be persisted.
pub(super) fn should_show_onboarding(
    env_override: bool,
    config_path: Option<&std::path::Path>,
) -> bool {
    env_override || config_path.map(|path| !path.exists()).unwrap_or(false)
}

impl App {
    pub(super) fn resize_grid_with_padding(
        &mut self,
        cell: CellSize,
        padding: WindowPadding,
        width_px: u32,
        height_px: u32,
    ) -> bool {
        if self.live_drag_destination {
            return false;
        }
        // Reserve the tab chrome off the grid: rows off the top for the
        // horizontal bar, or columns off the side for the vertical rail.
        // `reserve` is `NONE` when the bar is hidden, so the plain path is
        // byte-identical; the resize path and the snapshot-grow path
        // (`decorate_snapshot_with_tab_bar` / `..._rail`) read the SAME reserve so
        // the grid, cursor, and pointer can never desync.
        //
        // Derive the grid straight from `pane_content_rect`, the one
        // seam that folds in window padding, the chrome reservation, AND the
        // chrome-facing padding gap. With no gap this is exactly the historical
        // cell arithmetic (`floor((extent - 2*pad)/cell) - reserved`, since the
        // reservation is a whole-cell multiple), so the plain and gap-free paths
        // are byte-identical; with a pinned band and nonzero padding the grid
        // loses whatever whole cells the gap displaces, so text is never clipped
        // against a chrome edge.
        let reserve = self.tab_reserve();
        let content = pane_content_rect(width_px, height_px, cell, padding, reserve);
        let mut new_grid = Dimensions::new(
            (content.w.max(0.0) as u32 / cell.width.max(1)) as usize,
            (content.h.max(0.0) as u32 / cell.height.max(1)) as usize,
        );
        // Historical clamp parity: the reserve paths never let the content grid
        // collapse to zero; the no-chrome path keeps its legacy unclamped value.
        if reserve.top_rows > 0 {
            new_grid.rows = new_grid.rows.max(1);
        }
        if reserve.left_reserved_cols() + reserve.right_reserved_cols() > 0 {
            new_grid.columns = new_grid.columns.max(1);
        }
        let grid_changed = new_grid != self.grid;
        if grid_changed {
            self.grid = new_grid;
        }

        // Size every pane of every tab to its laid-out sub-rect. For an all-
        // single-pane world each tab's lone leaf spans the whole content rect,
        // so this resizes each session to exactly `new_grid` - byte-identical to
        // the old per-session loop. Multi-pane tabs get per-pane sizing (#1).
        // Reconcile even when the aggregate grid did not cross a cell boundary:
        // a final one-pixel surface configure can move a ratio-derived divider
        // far enough for one child grid to change while the window grid stays
        // constant. Per-session dimension and metric guards keep unchanged
        // panes inert.
        let panes_changed = self.sessions.reconcile_all_panes_for_surface(
            content,
            cell.width,
            cell.height,
            PANE_DIVIDER_PX,
            padding.as_f32(),
        );
        // Every pane's backend now has its surface-derived size, so shells
        // held at spawn may start (Windows ConPTY; a no-op elsewhere).
        self.sessions.start_held_launches();
        grid_changed || panes_changed
    }

    /// Reconcile every pane with the current window content geometry even when
    /// the window grid itself has not changed. A newly attached mirror starts at
    /// the host's dimensions, so it must not depend on a later window resize to
    /// reach the window's render and hit-test basis. Per-pane dimension guards
    /// keep an already-correct layout model- and transport-neutral.
    #[cfg(unix)]
    pub(super) fn reconcile_pane_dims_to_window(&mut self) {
        if self.live_drag_destination {
            return;
        }
        let Some(cell) = self.resolved_cell() else {
            return;
        };
        let Some((width_px, height_px, padding)) = self.resolved_surface() else {
            return;
        };
        let content = pane_content_rect(width_px, height_px, cell, padding, self.tab_reserve());
        self.sessions.resize_all_panes(
            content,
            cell.width,
            cell.height,
            PANE_DIVIDER_PX,
            padding.as_f32(),
        );
    }

    pub(super) fn apply_grid_resize(&mut self, resize: PendingResize) {
        // A minimized window can report a 0x0 drawable surface. The GPU surface
        // ignores that size, and the terminal model must do the same: passing
        // zero through grid fitting clamps to 1x1 and destructively reflows the
        // live screen while there is no drawable area.
        if resize.width_px == 0 || resize.height_px == 0 {
            return;
        }
        if self.resize_grid_with_padding(
            resize.cell,
            resize.padding,
            resize.width_px,
            resize.height_px,
        ) {
            // `resize_all_panes` invalidates each session at the exact
            // dimension-change guard that performs its model reflow. Panes whose
            // grid did not change retain their coordinate-bound UI state.
            self.needs_rebuild = true;
        }
    }

    pub(super) fn record_pending_resize(&mut self, resize: PendingResize, now: Instant) {
        if let Some(due) = self.resize_debounce.record(resize, now) {
            self.apply_grid_resize(due);
            self.finish_resize_for_hud(now);
        }
    }

    /// Pure computation of the next timer wake instant: the minimum over every
    /// scheduled wake source, or `None` when nothing is pending (the zero-wake
    /// idle case → `ControlFlow::Wait`). Split out from
    /// [`Self::update_control_flow_deadline`] so it is testable without an
    /// `ActiveEventLoop` (which cannot be constructed in a unit test). The
    /// caller maps `Some`/`None` onto `WaitUntil`/`Wait`.
    pub(super) fn next_wake_deadline(&self) -> Option<Instant> {
        self.next_wake_deadline_for_window(self.window.is_some())
    }

    /// Wake set for a window that is (or is not) present. A lost GPU device
    /// leaves no redraw consumer for render-only timers, exactly like a
    /// hidden surface, so it presents as inactive.
    pub(super) fn next_wake_deadline_for_window(&self, window_present: bool) -> Option<Instant> {
        self.next_wake_deadline_for_surface(window_present && !self.gpu_device_lost)
    }

    /// Compute the deadline set for an explicit presentation state. A hidden
    /// Wayland quick terminal retains its App/session tree without a native
    /// surface, so render-only timers have no redraw consumer and must not keep
    /// the process awake. Session correctness and lifecycle maintenance remain
    /// live: autoclose, synchronized-output release, storage, diagnostics, and
    /// pane monitors still contribute deadlines.
    pub(super) fn next_wake_deadline_for_surface(
        &self,
        presentation_active: bool,
    ) -> Option<Instant> {
        [
            #[cfg(target_os = "linux")]
            self.pending_tear_out_placement
                .as_ref()
                .map(|_| Instant::now() + Duration::from_millis(20)),
            self.deadline,
            presentation_active
                .then(|| self.resize_debounce.deadline())
                .flatten(),
            // Bounded retry for a transiently-skipped
            // frame. `None` at rest, so the idle wake set is unchanged; when a
            // frame was skipped this wakes the loop to repaint the recovered
            // surface instead of leaving it black until an unrelated event.
            presentation_active
                .then_some(self.skipped_frame_retry_deadline)
                .flatten(),
            // A native Wayland surface with a frame outstanding receives no
            // RedrawRequested until the compositor answers its frame callback.
            // Keep the loop asleep on every other backend and whenever the
            // focused, visible surface does not owe a frame.
            presentation_active
                .then(|| self.next_frame_callback_hatch_deadline())
                .flatten(),
            // §7: wake when a pending multiplexer prefix times out, so the
            // pending state clears promptly even with no further input. `None`
            // (the at-rest case) leaves the min unchanged.
            self.prefix_engine.pending_deadline(),
            // Optional update notifications: the next automatic check and the
            // banner's expiry. `None` with checks off, so the idle wake set is
            // unchanged. Independent of pane mode: it only spawns a worker.
            self.update_wake_deadline(),
            // The cursor blink of the ACTIVE pane only. `self.cursor_blink`
            // Derefs to the active session - the SAME pane the maintenance
            // consumer (`self.cursor_blink.is_due`) and the frame poll advance.
            // A background pane is never rendered, so its blink is never polled;
            // sourcing its stale deadline here (as the old `sessions.iter()` did)
            // left a wake with no consumer → `WaitUntil(<past>)` busy-spin after a
            // tab switch. Background panes are parked in maintenance, so this
            // active-only source is the whole live set.
            presentation_active
                .then(|| self.cursor_blink.deadline())
                .flatten(),
            // Config-file live-reload poll. Only schedule its timer wake while
            // the window is focused: a backgrounded terminal that nobody is
            // editing config *and watching* has no reason to stat the file once
            // a second, so suppressing this drops idle-unfocused self-wakes to
            // zero (the only remaining wake source at rest). Edits made while
            // away still apply on focus regain - the `Focused(true)` redraw
            // walks `run_about_to_wait_maintenance` -> `poll_config_reload`,
            // which fires immediately because `next_poll` is by then in the
            // past - so live reload stays correct, it just defers the stat to
            // the moment you look at the window again.
            self.focused
                .then(|| self.settings_reloader.deadline())
                .flatten(),
            self.focused
                .then(|| self.external_palette_follow.deadline())
                .flatten(),
            // The synchronized-output holds of the panes on screen only
            // (the active pane, or every visible pane of a split tab, where each
            // pane holds on its own). The maintenance consumer
            // (`synchronized_output_hold_due`) reads the same set; background
            // tabs are parked, so they cannot strand a stale hold in the wake set.
            self.synchronized_output_hold_deadline(),
            // Cursor-animation wake source, ACTIVE focused pane only.
            // Both single-pane and split render paths advance this consumer;
            // background panes stay parked and never fan wakes into this set.
            presentation_active
                .then(|| self.focused_cursor_animation_deadline())
                .flatten(),
            // Wake at the next rail auto-hide boundary (show debounce /
            // hide grace / flash expiry). `None` at rest - steady Hidden, or
            // Revealed with the pointer parked - so the idle wake set is
            // unchanged when nothing is animating.
            presentation_active
                .then(|| self.rail_autohide.wake_deadline(Instant::now()))
                .flatten(),
            // One-shot centered HUD expiry. The surface paints in both the
            // single-pane snapshot and the focused split pane, so unlike the
            // single-pane animation aggregator it is safe to source globally.
            presentation_active
                .then(|| self.transient_hud_deadline())
                .flatten(),
            // The overlay/scroll/bell/fade animation aggregator
            // (`animation_deadline()`: smooth-scroll glide, bell flash, new-row
            // fade, open-notice + click-hint auto-expiry, and the cursor
            // ease/slide/follower it already folds). This entry was dropped when
            // the multi-session refactor replaced it with the cursor-only fan-out
            // above, stranding those five with a maintenance CONSUMER but no
            // wake SOURCE - they only advanced when an unrelated wake (a blink
            // toggle) happened to fire, so they froze outright when the cursor
            // was steady/unfocused/blink-off. Restored here, gated to the
            // single-pane active render path: that path (the `update_*` calls in
            // the single-pane rebuild) is the ONLY consumer that advances these
            // timers, so - per the rule that a source must not fan wider than its
            // consumer - sourcing a wake while multipane would be a wake
            // with no consumer (a spin). Restoring the multipane
            // advancement and widens this gate. `None` at rest (every
            // contributor `None`), so the idle wake set is unchanged.
            (presentation_active && self.sessions.active_is_single_pane())
                .then(|| self.animation_deadline())
                .flatten(),
            // In a split, source ONLY the per-pane glide wake here.
            // `rebuild_multipane` advances each visible pane's glide follower,
            // while the focused cursor deadline above drives only the focused
            // pane. Other animation timers (bell / notice / hint) remain
            // single-pane-only consumers, so widening all of
            // `animation_deadline()` would fan wakes beyond their consumers.
            // `None` at rest / single-pane, so the idle wake set is unchanged.
            presentation_active
                .then(|| self.multipane_glide_deadline())
                .flatten(),
            // Kitty graphics animation: wake when a visible animated image is due
            // for its next frame. The maintenance consumer advances every visible
            // pane of the presented tab and records the earliest due frame, so -
            // per the "a source must not fan wider than its consumer" rule - no
            // wake is scheduled for an animation nobody is looking at. `None`
            // unless an animated placement is visible and running, so the idle
            // wake set is unchanged.
            presentation_active
                .then_some(self.animated_graphics_deadline)
                .flatten(),
            // Wake to flush the debounced workspace-shape autosave. `None`
            // at rest (nothing pending), so the idle wake set is unchanged; when
            // a shape mutation is pending this fires the one write ~1.5s later.
            self.autosave_deadline,
            // Cwd-only crash checkpoint: armed only after a pane's cwd changed
            // since the last snapshot, so `None` at rest.
            self.cwd_checkpoint_deadline,
            // Memory-attribution sampler. `None` whenever `ODYTTY_MEMORY_REPORT`
            // is unset, which is every ordinary run - so the idle wake set is
            // unchanged and the diagnostic cannot alter the idle behavior it
            // exists to measure. When the gate is on this is the one added wake,
            // and it reads counters without requesting a redraw.
            self.memory_sampler.deadline(),
            // Explicit silence monitors are the only pane monitor that needs a
            // wake without new terminal output. Absent unless armed.
            self.sessions.next_monitor_deadline(),
            // A backend resize that failed is retried with a bounded backoff.
            // Session correctness, so not gated on presentation. `None` unless
            // a resize failed and is still pending.
            self.sessions.next_backend_resize_retry(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub(super) fn update_control_flow_deadline(&self, event_loop: &ActiveEventLoop) {
        match self.next_wake_deadline() {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    /// Record a fatal startup error and ask the loop to exit.
    pub(super) fn fail(&mut self, event_loop: &ActiveEventLoop, err: NativeError) {
        self.startup_error = Some(err);
        if self.live_drag_destination {
            self.pending_exit = true;
        } else {
            event_loop.exit();
        }
    }

    /// Complete the ordinary local-shell exit policy after reconnect/hold have
    /// declined or a held pane has been dismissed. Keeping this tail shared
    /// makes `--hold` a delay in teardown, not a different pane/workspace/app
    /// close policy.
    pub(super) fn finish_shell_exit(&mut self, session: SessionToken) -> bool {
        if self.sessions.position_of_token(session).is_some() && self.sessions.iter().count() <= 1 {
            self.pending_exit = true;
            return true;
        }
        if self.settings.shell_exit_closes == crate::settings::ShellExitCloses::App
            && self.sessions.shell_exit_closes_workspace(session)
        {
            if self.settings.confirm_close
                && self.sessions.any_foreground_job_running_except(session)
            {
                self.cancel_chrome_drags();
                self.settle_pointer_for_modal();
                self.overlay.open_confirm_close();
                if let Some(window) = self.window.as_ref() {
                    window.request_redraw();
                }
                return false;
            }
            self.pending_exit = true;
            return true;
        }
        let is_last = self.sessions.close_shell_exited(session);
        if is_last {
            self.pending_exit = true;
            true
        } else {
            self.on_active_session_changed();
            false
        }
    }

    pub(super) fn on_active_session_changed(&mut self) {
        let incoming = self.sessions.active_id();
        // Some state-maintenance callers invoke this seam without changing the
        // active identity. In that case the original layout is still current,
        // so settling here is safe. Real tab/workspace mutations must settle at
        // their entry point, before `incoming` changes.
        if incoming == self.last_active_session {
            self.finish_divider_drag();
        }
        debug_assert!(
            self.divider_drag.is_none(),
            "active-session mutation must settle divider ownership first"
        );
        self.cancel_osc52_prompt();
        // The floating arrange mode belongs to the tab it was armed on.
        if self.float_arrange.is_some() && self.float_arrange != self.sessions.active_tab_identity()
        {
            self.float_arrange = None;
        }
        let outgoing = self.last_active_session;
        if self.focused && outgoing != incoming {
            self.send_focus_report_to(outgoing, false);
            self.send_focus_report_to(incoming, true);
        }
        self.last_active_session = incoming;

        // A pane activation gives its cursor the same visible hold as keyboard
        // activity. Background panes are parked, so only the newly focused
        // session receives a bounded blink deadline.
        self.note_cursor_keyboard_activity(Instant::now());

        // An active-session change (tab OR workspace switch post-W1)
        // must not carry window/session input latches across the boundary. Drop
        // the pointer drag + hover cell on every session so the outgoing one
        // sheds a mid-drag `Selecting` latch and the incoming one starts with no
        // phantom hover, clear the grid held-button flag so a lost release can't
        // resume the drag, and drop any in-flight IME preedit so a composition
        // begun on the previous surface cannot paint at (or commit into) the new
        // one. Selection/viewport state is deliberately preserved.
        self.sessions.clear_all_input_latches();
        self.grid_left_held = false;
        // Release-build safety for a future missed caller: never let stale
        // ownership resume against the newly-active layout. The debug assertion
        // above keeps such a caller visible in tests; correctness requires its
        // mutation entry point to perform the real settlement first.
        self.divider_drag = None;
        self.rail_seam_drag = false;
        self.tab_bar_seam_drag = false;
        self.rail_ws_drag = None;
        self.clear_top_tab_drag_for_transition();
        self.prefix_engine.cancel();
        // The confirmation prompt belongs to the old pane. Switching away is
        // an implicit cancel so Enter in the new pane cannot authorize upload.
        self.pending_image_paste = None;
        self.cancel_pending_text_paste();
        // Drop any in-flight IME preedit directly (the field is repainted via the
        // `needs_rebuild` set below); a composition begun on the previous surface
        // must not paint at, or commit into, the new one.
        self.ime_preedit.clear();
        // An activation is a viewport discontinuity for the new-output
        // fade, exactly like a resize. Scrollback the incoming session grew
        // while it was backgrounded is not "fresh output" and must not fade in
        // on switch-back. Clear the incoming session's fade tracker so its next
        // rebuild re-baselines (snaps) instead of fading up to a full viewport.
        // No-op when `new_output_fade` is off (the tracker is already empty).
        self.row_fade_starts.clear();
        self.row_fade_next_frame = None;

        // An activation is likewise a viewport-anchor discontinuity. A tab keeps
        // producing output while backgrounded but is not rendered, so its
        // scrollback-growth baseline (`last_scrollback_len`) freezes; without
        // this reconcile the first render after switch-back would treat all the
        // backgrounded growth as one huge `added` and `anchor_after_growth`
        // would yank a scrolled-up viewport to the top of scrollback, leaving
        // fresh output stranded offscreen below (the "returned to a tab stuck
        // scrolled up, new output invisible" report). Re-baseline every pane of
        // the incoming tab so backgrounded growth counts as already-past: a pane
        // at the live bottom stays live and a scrolled-up pane keeps its offset
        // relative to the current bottom. A no-op for a tab that was never
        // backgrounded.
        self.sessions.reconcile_active_tab_scroll_baselines();
        // A switch is a viewport discontinuity - settle the
        // incoming session's follower so it renders at its exact offset rather
        // than a stale lagging position.
        self.snap_scroll_glide_of(self.sessions.active_id());
        self.recompute_grid_for_tab_bar();
        self.tab_bar.set_hover(None);
        self.last_render_signature = None;
        self.needs_rebuild = true;
        // Present the incoming pane's theme on the window chrome/GPU: a profile
        // tab shows its profile theme, a plain tab the global theme. Idempotent
        // when the presented theme is unchanged.
        self.present_active_session_chrome();
        self.sync_active_window_title();
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    pub(super) fn send_focus_report_to(&mut self, token: SessionToken, focused: bool) {
        let Some(session) = self.sessions.get(token) else {
            return;
        };
        let Some(bytes) =
            encode_native_focus_report(&crate::native::lock_recover(&session.terminal), focused)
        else {
            return;
        };
        // Best effort, as for the active pane: a failed report raises no
        // notice, and only a delivered one is recorded.
        let delivered = session.writer.lock().is_ok_and(|mut writer| {
            let written = writer.write_all(&bytes).is_ok();
            writer.flush().is_ok() && written
        });
        #[cfg(test)]
        if delivered {
            self.focus_reports_for_test.push((token, focused));
        }
        #[cfg(not(test))]
        let _ = delivered;
    }

    pub(in crate::native) fn apply_user_event(&mut self, event: UserEvent) -> bool {
        match event {
            UserEvent::Redraw { session } => {
                if let Some(target) = self.sessions.get_mut(session) {
                    target.needs_rebuild = true;
                    target.refresh_tab_title();
                }
                // Redraw suppression: wake the
                // window when the session is *any visible pane of the active
                // tab*, not only the focused one - a background pane producing
                // output must repaint in a split. For a single-pane tab
                // `is_visible_pane` is exactly `active_id() == session`, so the
                // single-pane wake decision is unchanged.
                if self.sessions.is_visible_pane(session)
                    && let Some(window) = self.window.as_ref()
                {
                    window.request_redraw();
                }
                false
            }
            UserEvent::ShellExited { session } => {
                self.note_process_finish_monitor(session, Instant::now());
                // Closing or reconnecting any session may collapse a pane, tab,
                // or workspace. Settle an active divider before that layout can
                // be removed or focus can move to a survivor.
                self.settle_divider_for_surface_change();
                // A remote session whose link dropped (`ssh` exit 255)
                // holds its tab open with an in-pane reconnect prompt instead of
                // closing. Checked BEFORE the last-session exit test so a lone
                // remote tab dropping offers reconnect rather than exiting the
                // app. Local shells and clean exits fall through unchanged.
                if self.sessions.try_arm_reconnect(session) {
                    self.on_active_session_changed();
                    return false;
                }
                // `--hold` is launch-scoped and applies only to the initial
                // local session. Reconnect wins above; later sessions have no
                // hold marker and keep their historical teardown behavior.
                if self.hold_session == Some(session)
                    && self.sessions.hold_after_shell_exit(session)
                {
                    self.hold_session = None;
                    self.held_exit = Some(session);
                    if self.sessions.is_visible_pane(session)
                        && let Some(window) = self.window.as_ref()
                    {
                        window.request_redraw();
                    }
                    return false;
                }
                // SHELL-EXIT-CLOSES (App mode): a shell exit that would close its
                // whole workspace quits OdyTTY instead of closing just that
                // workspace, even when other workspaces survive. Take the SAME
                // "set pending_exit WITHOUT reaping" path the last-workspace exit
                // uses, so the shutdown snapshot still captures every workspace
                // (including this one) for layout restore. Exits that only close
                // a pane or tab are unaffected (the predicate is false there).
                // Windows: the ConPTY shell exit flows through this same
                // UserEvent path, so App mode behaves identically there.
                self.finish_shell_exit(session)
            }
            UserEvent::ImageUploaded {
                session,
                remote_path,
            } => {
                // Post-upload notice: the background upload finished. The
                // remote path is NOT typed into the shell -- a bare path sitting
                // on an empty prompt runs on the next Enter and errors (the PNG
                // is not executable). Instead post a self-explaining notice into
                // the originating pane and copy the path to the local clipboard,
                // so it can be pasted as an argument wherever it is wanted.
                if let Some(target) = self.sessions.get_mut(session) {
                    let banner = format!(
                        "\r\n\x1b[1;32m image uploaded \x1b[0m {remote_path} \u{b7} copied to clipboard\r\n"
                    );
                    crate::native::lock_recover(&target.terminal).advance(banner.as_bytes());
                    target.needs_rebuild = true;
                    target.last_render_signature = None;
                }
                // Overwriting the clipboard image is intended: the image is
                // uploaded now, so the remote path is the deliverable.
                let _ = self.clipboard.write_text(&remote_path);
                if self.sessions.is_visible_pane(session)
                    && let Some(window) = self.window.as_ref()
                {
                    window.request_redraw();
                }
                false
            }
            UserEvent::CommandExportDestination {
                request_id,
                selection,
            } => {
                if let Some(selection) = self.finish_scrollback_export_dialog(request_id, selection)
                {
                    self.finish_command_export_dialog(request_id, selection);
                }
                false
            }
            UserEvent::ScrollbackExportFinished { session, result } => {
                self.finish_scrollback_export_write(session, result);
                false
            }
            UserEvent::CommandExportFinished { session, result } => {
                if self.sessions.get(session).is_some() {
                    let message = match result {
                        Ok(()) => "Command output exported.".to_owned(),
                        Err(error) => error.user_message().to_owned(),
                    };
                    self.raise_open_notice(message);
                }
                false
            }
            // v0.15.0 A: the quick-terminal summon is handled by the process
            // host (`MultiWindowHost::user_event`) before it ever routes to a
            // window, so a window never sees it. This defensive no-op keeps the
            // match exhaustive without pretending a single window owns the
            // global toggle.
            UserEvent::QuickTerminalSummon => false,
            UserEvent::GpuDeviceStateChanged => {
                if self.gpu.as_ref().is_some_and(GpuState::is_device_lost) {
                    self.enter_gpu_device_lost();
                }
                false
            }
            UserEvent::UpdateChanged => {
                self.handle_update_changed();
                false
            }
            // The process host owns the single automation endpoint and consumes
            // this event before routing. A window never dispatches it directly.
            UserEvent::AutomationWake => false,
            // Consumed by the process host, which rebuilds every window.
            UserEvent::GlyphFallbackResolved => false,
            // v0.15.0 A: the deferred registration outcome is consumed by the
            // process host (`MultiWindowHost::user_event`) before routing, so a
            // window never sees it. Defensive no-op to keep the match exhaustive.
            UserEvent::QuickTerminalRegistration { .. } => false,
            // v0.15.0 C: a native Wayland file drop is routed by the process
            // host (`MultiWindowHost::user_event`) to the window under the drop
            // before reaching a window, so an App never dispatches it here.
            // Defensive no-op to keep the match exhaustive on every platform.
            UserEvent::WaylandFileDrop { .. }
            | UserEvent::WaylandFileDropRejected
            | UserEvent::WaylandFileDropUnavailable
            | UserEvent::WaylandFileDropFailed
            | UserEvent::WaylandFileDropNoLocalPaths
            | UserEvent::WaylandTabDragWake => false,
        }
    }

    /// The runtime glyph-fallback worker has answers for codepoints this
    /// window drew as pending fallback boxes. Terminal content is unchanged,
    /// so drop the render signature and rebuild: the atlas asks again and
    /// rasterizes the resolved faces.
    pub(super) fn rebuild_for_resolved_glyph_fallback(&mut self) {
        self.last_render_signature = None;
        self.request_selection_redraw();
    }

    pub(super) fn run_about_to_wait_maintenance(&mut self, now: Instant) {
        #[cfg(target_os = "linux")]
        self.poll_tear_out_placement();
        // Settle a focus-loss paste cancellation once the event batch that
        // delivered the loss is complete. A same-batch focus regain (Hyprland's
        // leave+enter at drop) has cleared the latch by now, so the drop's
        // confirm preview survives; a real focus loss still cancels before
        // any later key could be read.
        if std::mem::take(&mut self.paste_focus_loss_pending) && !self.focused {
            self.cancel_pending_text_paste();
        }
        // Drain a finished Test Connection probe into the
        // open form. Idle when no probe is in flight.
        self.poll_connection_probe();
        // Optional update notifications: open a waiting card, expire the
        // banner, and ask for an automatic check when one is due. A pair of
        // `Option` checks when checks are off (nothing is ever scheduled).
        self.update_maintenance(now);
        // Memory-attribution sample, when the diagnostic is gated on and one is
        // due. One `Option` check otherwise. Deliberately here rather than on
        // the frame path: an idle terminal presents no frames, and idle
        // residency is the figure this diagnostic exists to attribute.
        self.run_memory_report_sample(now);
        // Settle the cursor-animation / render-hold timers of every
        // non-active pane. Background panes are never rendered, so their timers
        // have no consumer; parking them here - the one place that runs before
        // every `next_wake_deadline` recompute in the loop - keeps them out of
        // the wake set and guarantees a pane switched back to starts from a clean
        // (non-stale) timer state. Idempotent and cheap. Paired with the
        // active-only deadline sources in `next_wake_deadline`.
        self.sessions.park_background_timers();
        // Resend a failed backend resize once its retry is due, so a host
        // whose stream recovered learns the size without a geometry event.
        self.sessions.retry_backend_resizes(now);
        // Keep the published effective font current (zoom, settings, focus).
        self.sync_font_report();

        if !self.live_drag_destination {
            self.poll_profile_auto_switch();
        }

        // Drain the bell + prompt-marks-changed latches of EVERY
        // session over the flat arena, so a bell in a background tab / pane /
        // workspace - or in any multipane tab - is serviced here instead of
        // stranding until that surface becomes the active single-pane one
        // (where it fired spuriously at switch-time). The active-visible focused
        // pane keeps today's viewport flash + prompt-marks epoch (the single-
        // pane render fast path no longer drains, so it stays byte-identical);
        // any other session that rang pings cross-platform window urgency and
        // latches its tab's activity flag, which the tab bar and session
        // navigator read for their attention markers. Kept in
        // maintenance, NOT in `rebuild_multipane`, to avoid colliding with the
        // multipane viewport-bookkeeping work.
        let bell_sweep = self
            .sessions
            .drain_bells(self.settings.command_status_gutter, now);
        if bell_sweep.focused_bell {
            let window = self.window.clone();
            self.note_bell(now, window.as_deref());
        }
        if bell_sweep.background_bell {
            let window = self.window.clone();
            self.request_bell_attention(window.as_deref());
            // The same sweep latched a tab/workspace activity badge. Rebuild
            // immediately so the visible chrome reflects that state even when
            // the OS urgency request itself produces no draw event.
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
        if bell_sweep.monitored_bell {
            self.handle_pane_monitor_attention(now);
        }
        if bell_sweep.focused_prompt_changed {
            self.prompt_marks_epoch = self.prompt_marks_epoch.wrapping_add(1);
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        let notification_sweep = self.sessions.drain_notifications(
            now,
            self.focused,
            self.settings.notifications.shows_in_app(),
        );
        if notification_sweep.background_request
            && self.notification_limiter.accept("terminal-request", now)
        {
            let window = self.window.clone();
            if self.settings.notifications.wants_attention()
                && self
                    .notification_attention
                    .request_due(true, self.focused, window.is_some())
                && let Some(window) = window.as_deref()
            {
                window
                    .request_user_attention(Some(winit::window::UserAttentionType::Informational));
            }
            if self.settings.notifications.wants_desktop() {
                crate::native::notifications::deliver_desktop(
                    crate::native::notifications::DesktopNotificationKind::TerminalRequest,
                );
            }
        }
        if let Some(failed) = notification_sweep.command_completion {
            if self.settings.notifications.wants_desktop() {
                crate::native::notifications::deliver_desktop(if failed {
                    crate::native::notifications::DesktopNotificationKind::CommandFailed
                } else {
                    crate::native::notifications::DesktopNotificationKind::CommandCompleted
                });
            } else if self.settings.notifications.wants_attention() {
                let window = self.window.clone();
                if self
                    .notification_attention
                    .request_due(true, self.focused, window.is_some())
                    && let Some(window) = window.as_deref()
                {
                    window.request_user_attention(Some(
                        winit::window::UserAttentionType::Informational,
                    ));
                }
            }
        }
        if notification_sweep.pane_monitor {
            self.handle_pane_monitor_attention(now);
        }
        if notification_sweep.changed {
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
        if let Some(notice) = notification_sweep.focused_notice {
            self.raise_open_notice(notice);
        }

        // Debounced workspace-shape autosave. Cheap and fully
        // idle on non-primary instances / when nothing changed.
        self.run_shape_autosave(now);

        if let Some(resize) = self.resize_debounce.take_due(now) {
            self.apply_grid_resize(resize);
            self.finish_resize_for_hud(now);
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        // Static, one-shot HUD expiry. It is not a frame-paced animation and
        // therefore clears exactly once on its deadline in either pane mode.
        if self.expire_transient_hud(now) {
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        // Advance a due cursor-blink boundary before recomputing the wake set.
        // This prevents a delayed redraw from leaving `WaitUntil` pointed at a
        // past blink instant; the rebuild below consumes the already-resolved
        // phase for easing and rendering.
        if self.cursor_blink.is_due(now) {
            let blinking = crate::native::lock_recover(&self.terminal).cursor_blinking();
            let focused = self.focused;
            let _ = self.cursor_blink.poll(now, blinking, focused);
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        // A due animation tick (cursor ease/slide/large-jump follower,
        // smooth-scroll glide, bell flash, new-row fade, open-notice /
        // click-hint expiry) rebuilds once so the frame advances. Future
        // deadlines stay in `next_wake_deadline` without requesting a redraw,
        // allowing `WaitUntil` to sleep until the stored frame boundary. The
        // rebuild advances frame-paced deadlines; settled animations return
        // `None` and restore zero-wake idle.
        // Gated to the single-pane render path for the same reason the collector
        // source is (that path is the only consumer that advances these timers;
        // multipane advancement is a separate path). The real-instant contributors
        // (open-notice / click-hint) still fire exactly once - the collector
        // wakes only at their expiry, so the due check accepts that one pass and
        // the rebuild clears them.
        if self.sessions.active_is_single_pane() {
            if redraw_schedule::timed_animation_redraw_due(now, self.animation_deadline()) {
                self.needs_rebuild = true;
                if let Some(window) = self.window.as_ref() {
                    window.request_redraw();
                }
            }
        } else if redraw_schedule::timed_animation_redraw_due(now, self.multipane_glide_deadline())
            || redraw_schedule::timed_animation_redraw_due(
                now,
                self.focused_cursor_animation_deadline(),
            )
        {
            // A split with a live per-pane glide or focused cursor animation
            // repaints until its matching consumer settles. Setting the focused
            // pane's flag opens the tab-wide rebuild gate; the rebuild advances
            // every visible glide and only the focused cursor, then clears the
            // visible flags. Background cursor timers remain parked, so the wake
            // set cannot fan out or storm at rest.
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        // Kitty graphics animation: advance visible animated images to the frame
        // due now and refresh the wake this pass will be judged against. Fully
        // gated inside the core on "some image has frames", so a session with no
        // animated graphics does no work here beyond the terminal lock the pass
        // already takes for the blink check.
        self.advance_graphics_animations(now);

        if self.synchronized_output_hold_due(now) {
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        // Advance the rail auto-hide timers (show debounce / hide grace /
        // flash expiry). A due boundary flips the overlay's visibility; repaint
        // so the reveal appears or the hide takes effect. Returns `false` at rest
        // (no autohide, or steady visible/hidden), so this is inert on the plain
        // path and while the rail is parked open under the pointer. Keep the
        // suspend latch current so a menu closing lets the grace run again.
        // A rail-anchored menu or a workspace rename also suspends it.
        self.rail_autohide
            .set_suspend(self.overlay.is_open() || self.rail_pinned_open());
        if self.rail_autohide.poll(now) {
            // A timer boundary that flips the rail's visibility (show debounce
            // elapsing, hide grace / flash expiring) must rebuild the frame so
            // the overlay is (re)assembled or dropped - `build_rail_overlay` runs
            // only inside the `should_rebuild_frame` gate, which reads
            // `needs_rebuild`. Requesting a redraw alone lets the rebuild be
            // skipped and the reveal never paints until an unrelated dirty frame.
            self.needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        // §7 multiplexer prefix: forget a pending prefix that has timed out.
        // `pending_deadline()` is a `next_wake_deadline` source, so a prefix left
        // pending after its timeout would keep the loop scheduling
        // `WaitUntil(<past instant>)` - a 0-timeout poll that returns immediately
        // every iteration and busy-spins a core - until the next key or focus
        // loss cleared it. Expiring it here on the timer (the same instant the
        // loop is woken at) breaks that spin. No repaint: the pending state has
        // no frame-path affordance yet; if one ships, request a redraw here.
        self.prefix_engine.expire_pending(now);

        // A due skipped-frame retry. Clear the pending
        // deadline and request a redraw so the next `RedrawRequested` re-attempts
        // the frame; if it skips again (and the guards still allow it) the
        // RedrawRequested arm re-arms a fresh bounded retry. This is a timed,
        // budget-capped retry - not a busy-poll.
        if let Some(deadline) = self.skipped_frame_retry_deadline
            && now >= deadline
        {
            self.skipped_frame_retry_deadline = None;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }

        if !self.live_drag_destination {
            self.poll_config_reload(now);
        }
        self.poll_external_palette_follow(now);

        // A stuck Wayland frame callback prevents request_redraw() from
        // becoming RedrawRequested. After all ordinary maintenance has had a
        // chance to mark work owed, the bounded hatch enters the existing paint
        // path directly. It is an explicit no-op on X11, macOS, and Windows.
        self.run_frame_callback_hatch(now);
    }
}

// Window-event lifecycle arms moved verbatim from the `ApplicationHandler`
// match; the match itself remains the stable ingress in `mod.rs`.
impl App {
    pub(super) fn on_resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(err) = self.try_resume_presentation(event_loop) {
            self.fail(event_loop, err);
        }
    }

    /// Create this App's native presentation without deciding process-fatal
    /// policy. Ordinary startup routes an error through [`Self::on_resumed`]
    /// and exits the event loop; the quick terminal uses the returned error to
    /// retire only its recoverable secondary App while ordinary siblings keep
    /// running.
    pub(super) fn try_resume_presentation(
        &mut self,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), NativeError> {
        if self.window.is_some() {
            return Ok(());
        }

        let (w, h) = self.options.window_logical_size();
        // Request decorations per config at creation. Default `true`
        // matches `WindowAttributes::default()`, so the startup chain is
        // byte-identical when unset.
        let attributes = Window::default_attributes()
            .with_active(!self.live_drag_destination)
            .with_title(self.initial_window_title())
            .with_inner_size(LogicalSize::new(w, h))
            .with_decorations(self.settings.window_decorations)
            // Runtime window/title-bar icon (Windows + X11; a no-op on macOS and
            // Wayland). `None` on any decode failure, so a bad icon can never
            // block window creation. The `.exe` file icon is embedded separately
            // at build time (build.rs / winresource).
            .with_window_icon(crate::native::window_icon::load())
            // TRANSPARENCY: request a transparency-CAPABLE surface unconditionally.
            // With `window_transparency` off the presented output is fully opaque
            // (the background alpha stays 1.0); the flag only lets the compositor
            // honor a translucent background when the setting is enabled, which it
            // is by default. A no-op where the display server offers no alpha
            // compositing.
            .with_transparent(true);
        #[cfg(all(unix, not(target_os = "macos")))]
        let attributes = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            attributes.with_name(linux_window_app_id(&self.options), "odytty")
        };

        #[cfg(target_os = "linux")]
        let attributes = {
            use winit::platform::x11::{WindowAttributesExtX11, WindowType};
            if self.live_drag_destination {
                attributes
                    .with_override_redirect(true)
                    .with_x11_window_type(vec![WindowType::Dnd])
            } else {
                attributes
                    .with_override_redirect(false)
                    .with_x11_window_type(vec![WindowType::Normal])
            }
        };

        let attempts = crate::native::gpu::windows_presentation::presentation_attempts(
            cfg!(windows),
            wgpu::Backends::from_env(),
            wgpu::Dx12SwapchainKind::from_env(),
        );
        let mut result = None;
        for (index, presentation) in attempts.iter().copied().enumerate() {
            #[cfg(windows)]
            let attributes = {
                use winit::platform::windows::WindowAttributesExtWindows;
                attributes
                    .clone()
                    .with_visible(false)
                    .with_no_redirection_bitmap(
                        presentation == wgpu::Dx12SwapchainKind::DxgiFromVisual,
                    )
            };
            #[cfg(not(windows))]
            let attributes = attributes.clone();
            let window = match event_loop.create_window(attributes) {
                Ok(window) => Arc::new(window),
                Err(error) if index + 1 < attempts.len() => {
                    tracing::warn!(%error, "odytty: DirectComposition window unavailable; retrying an ordinary HWND window");
                    continue;
                }
                Err(error) => return Err(NativeError::WindowCreation(error.to_string())),
            };
            // Preserve ordinary startup ordering: acquire the first terminal
            // snapshot only after the native window exists and IME is enabled.
            // Allow composition input (CJK input methods and compose/dead-key
            // accents). Without this, winit suppresses IME and composed text
            // never reaches the terminal.
            window.set_ime_allowed(true);
            // Seed the first buffer from the current shared-terminal snapshot;
            // any PTY output already pumped is picked up by the first redraw.
            let initial_snapshot = crate::native::lock_recover(&self.terminal).snapshot();
            let gpu = GpuState::new(
                window.clone(),
                &self.options,
                &initial_snapshot,
                self.effective_theme,
                self.visual,
                self.settings.effective_stem_darken(),
                bloom_options(&self.settings),
                crt_options(&self.settings),
                event_loop.owned_display_handle(),
                self.sessions.winit_event_proxy(),
                self.sessions.active_id(),
                presentation,
            );
            match gpu {
                Ok(gpu) => {
                    #[cfg(windows)]
                    window.set_visible(true);
                    result = Some((window, gpu, initial_snapshot));
                    break;
                }
                Err(error) if index + 1 < attempts.len() => {
                    // GpuState::new has dropped its surface and device before
                    // this window is retired. HWND fallback creates a fresh,
                    // ordinary window, never a bitmap-less HWND swapchain.
                    tracing::warn!(%error, "odytty: DirectComposition unavailable; recreating an opaque HWND window");
                    drop(window);
                }
                Err(error) => return Err(error),
            }
        }
        let (window, mut gpu, initial_snapshot) =
            result.expect("presentation policy always offers a window");
        self.window_occluded = false;
        self.clear_frame_callback_hatch_episode();
        // This newly created native surface is a fresh incarnation. Advance
        // its generation so the file-drop registry cannot retain a stale
        // identity across recreation, even if a wl_surface address is reused.
        #[cfg(target_os = "linux")]
        {
            self.surface_generation = crate::native::window_owner::next_surface_generation()
                .ok_or_else(|| {
                    NativeError::WindowCreation("surface generation space exhausted".to_owned())
                })?;
        }
        // Push live cell pixel metrics to the terminal core so graphics
        // placements (sixel/kitty) compute the correct cell extent.
        let cell = gpu.cell();
        if !self.live_drag_destination {
            crate::native::lock_recover(&self.terminal).set_cell_metrics(cell.width, cell.height);
        }
        self.last_cursor_comparison_snapshot = Some(crate::native::session::CursorComparison::of(
            &initial_snapshot,
        ));
        self.last_presented_snapshot = Some(initial_snapshot.clone());
        self.last_presented_is_window_frame = true;
        // Seed the background-image pass from the launch config
        // so the very first frame already reflects an `image` treatment
        // (no-op / off path when no image is configured).
        gpu.set_background_image(
            self.settings.effective_background_treatment()
                == crate::settings::BackgroundTreatment::Image,
            self.settings.background_image.as_deref(),
            self.settings.background_blur_radius,
            self.settings.background_image_scrim,
            self.settings.cell_bg_opacity,
            self.effective_theme,
        );
        // Seed the selection strength for the first
        // frame from the launch config (identity / off path at 1.0).
        gpu.set_selection_opacity(self.settings.selection_opacity);
        // Seed the colored-background opacity floor
        // from the launch config so the first frame already floors.
        gpu.set_colored_bg_opacity(self.settings.colored_bg_opacity);
        // Seed the glyph-foreground lift from the
        // launch config (identity / off path at 1.0).
        gpu.set_text_brightness(self.settings.text_brightness);
        self.gpu = Some(gpu);

        self.needs_rebuild = true;
        window.request_redraw();
        self.window = Some(window);
        // The window and renderer exist, so ordinary startup is over: from
        // here a held launch that no successful resize releases (a window
        // that stays minimized) may start on the bounded fallback.
        self.sessions.arm_held_launch_fallback();
        // The creation resize can be delivered before this window is in the
        // host list and is then dropped. The size is already on the window;
        // apply it here so a held shell is released by this grid instead of
        // the five-second fallback.
        self.apply_present_window_grid();

        // OS-THEME: seed the OS appearance from the window (Wayland delivers a
        // value here; X11 returns `None`) or the `ODYTTY_APPEARANCE` env
        // fallback, then apply the override so the very first frame already
        // reflects the OS preference. No-op when following is off (the resolve
        // returns the authored theme and the apply early-returns on equality),
        // so the default startup path is unchanged.
        if self.settings.follow_os_theme {
            self.os_theme = self
                .window
                .as_ref()
                .and_then(|window| window.theme())
                .or_else(os_theme::env_appearance_override);
            self.apply_os_theme_override();
        }

        // External palette following: opt-in first read after window/theme setup
        // so launch with follow enabled applies before the first interactive
        // frame. Default-off still performs zero reads (configure short-circuits).
        if self.settings.follow_external_palette {
            self.sync_external_palette_follow(std::time::Instant::now());
        } else {
            self.sync_settings_external_palette_status();
        }

        if let Some(delay) = self.autoclose {
            let deadline = Instant::now() + delay;
            self.deadline = Some(deadline);
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        }
        Ok(())
    }

    /// Apply the size the window already has, when it is a real surface.
    /// A minimized (0x0) window is left held for the fallback.
    fn apply_present_window_grid(&mut self) {
        let Some(size) = self.window.as_ref().map(|window| window.inner_size()) else {
            return;
        };
        if size.width == 0 || size.height == 0 {
            return;
        }
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };
        let resize = pending_resize_for_surface(gpu.cell(), gpu.window_padding(), size);
        self.record_pending_resize(resize, Instant::now());
    }

    pub(super) fn on_close_requested(&mut self) {
        // A window-close request supersedes a paste decision. Drop held source
        // text before replacing its modal or exiting.
        self.cancel_pending_text_paste();
        // When enabled and a foreground job is actually
        // running, intercept the close and raise the confirmation dialog
        // instead of exiting. Only `ForegroundJob::Running` prompts -
        // `None` (idle shell) and `Unknown` (query error / dead PTY) and
        // a poisoned lock all fall through to the immediate exit, so the
        // off path and the common idle-close path are unchanged (TRAP-1,
        // TRAP-5). An attached session reports not-running (the job lives
        // in the remote host), so closing an attached window detaches
        // immediately without prompting.
        //
        // Request exit through `pending_exit` rather than
        // exiting the event loop here. The host reads `wants_exit()` after
        // this event and routes it through `resolve_window_close`, so closing
        // one sibling removes only that window while the last window's close
        // exits the process. Calling `event_loop.exit()` here would tear down
        // the whole loop and close every window (the single-window design's
        // behavior, wrong once siblings exist).
        if self.settings.confirm_close && self.foreground_job_running() {
            // The dialog takes the pointer; a chrome drag must not survive it.
            self.cancel_chrome_drags();
            self.settle_pointer_for_modal();
            self.overlay.open_confirm_close();
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        } else {
            self.pending_exit = true;
        }
    }

    pub(super) fn on_os_theme_changed(&mut self, os_theme: winit::window::Theme) {
        // OS-THEME: the compositor reported a dark/light preference
        // change (Wayland). Record it always; re-resolve the active
        // theme only while following is on. `apply_os_theme_override`
        // bumps the presentation epoch and requests a redraw itself.
        self.os_theme = Some(os_theme);
        if self.settings.follow_os_theme {
            self.apply_os_theme_override();
        }
    }

    pub(super) fn on_window_resized(
        &mut self,
        size: PhysicalSize<u32>,
        event_loop: &ActiveEventLoop,
    ) {
        // Track minimize (a 0x0 surface) so the
        // skipped-frame retry is suppressed while there is nothing to
        // paint. A restore (non-zero size) clears it AND resets the
        // skipped-frame retry budget so the recovering surface gets a
        // fresh set of bounded retries if its first acquire skips.
        self.window_minimized = size.width == 0 || size.height == 0;
        if !self.window_minimized {
            self.consecutive_skipped_frames = 0;
        }
        // Reconfigure the GPU surface (pixel size) and read the real
        // per-cell metric so the grid fit matches what is drawn. The
        // surface updates immediately; the terminal model + PTY winsize
        // are debounced so drag bursts do not reflow on every event.
        let resize = self.gpu.as_mut().map(|gpu| {
            gpu.resize(size.width, size.height);
            pending_resize_for_surface(gpu.cell(), gpu.window_padding(), size)
        });

        // A surface configure invalidates the pixel basis of an active
        // divider grab. This also closes the Wayland path where the
        // compositor ends the grab without a button-release event.
        self.finish_divider_drag();
        if let Some(resize) = resize {
            let now = Instant::now();
            self.note_window_resize_for_hud(resize.width_px, resize.height_px);
            self.record_pending_resize(resize, now);
        }
        // Re-center the image viewer for the new surface size.
        self.refresh_image_overlay_on_resize();
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
        self.update_control_flow_deadline(event_loop);
    }

    pub(super) fn on_scale_factor_changed(
        &mut self,
        scale_factor: f64,
        mut inner_size_writer: winit::event::InnerSizeWriter,
        event_loop: &ActiveEventLoop,
    ) {
        let size = self
            .window
            .as_ref()
            .map(|window| window.inner_size())
            .unwrap_or_else(|| PhysicalSize::new(0, 0));
        let _ = inner_size_writer.request_inner_size(size);

        let resize = self.gpu.as_mut().and_then(|gpu| {
            gpu.resize(size.width, size.height);
            let scale = scale_factor as f32;
            if !scale_factor_changed(gpu.scale(), scale) || !gpu.set_scale(scale) {
                return None;
            }
            Some(pending_resize_for_surface(
                gpu.cell(),
                gpu.window_padding(),
                size,
            ))
        });

        // The cell metric and padding lattice may change even when the
        // outer pixel size does not. Complete the old-basis gesture
        // before applying those metrics or queuing reconciliation.
        self.settle_divider_for_surface_change();

        if let Some(resize) = resize {
            self.needs_rebuild = true;
            self.last_render_signature = None;
            self.presentation_epoch = self.presentation_epoch.wrapping_add(1);
            // Apply the new per-cell metrics to every pane now. The
            // debounced grid resize is a model no-op when the scale change
            // keeps the same cols/rows, which would strand pixel-space
            // consumers (SGR-pixel mouse, inline-image sizing) on the old
            // scale. Metrics-only: no reflow, no SIGWINCH.
            self.sessions
                .apply_cell_metrics_all(resize.cell.width, resize.cell.height);
            self.record_pending_resize(resize, Instant::now());
        }
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
        self.update_control_flow_deadline(event_loop);
    }
}
