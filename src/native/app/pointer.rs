// SPDX-License-Identifier: GPL-3.0-only
//! Window-level pointer dispatch for the native app: the `MouseInput` /
//! `MouseWheel` button-and-wheel handlers, middle-click PRIMARY paste, the
//! selection→clipboard text helpers, and the pointer-state resets the overlay
//! and focus-loss paths run.
//!
//! Mechanically split out of `app/mod.rs` to keep that file under the
//! source-size cap and to give the pointer gestures one home as they grow; no
//! behavior or API change. These are `App` methods living in a child module so
//! they reach `App`'s private fields and the sibling methods in `app/mod.rs`
//! and its interaction siblings directly. Methods the parent `app` module (or its
//! other children) call back into are marked `pub(super)`.

use super::selection_input::{
    EditableInputSelection, SelectionDeleteOutcome, delete_selection_bytes,
    flattened_selection_delete_outcome, selected_columns_on_row, snapshot_row_cell_count,
    snapshot_row_text,
};
use super::*;

/// Which chrome band a pointer hit landed on. The tab-bar `TabHit` enum is
/// shared by both bands (Switch/Close/NewTab), so the band discriminates whether
/// a hit acts on the active workspace's TABS (top bar) or the WORKSPACES (rail).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::native) enum ChromeBand {
    /// The top tab strip - Switch/Close/NewTab act on tabs of the active
    /// workspace.
    TopBar,
    /// The workspace rail sidebar - Switch/Close/NewTab act on workspaces.
    WorkspaceRail,
}

/// Physical-pixel movement threshold shared by workspace-rail and top-tab
/// reorder gestures. Below this, press+release remains a plain activation.
pub(in crate::native) const CHROME_DRAG_THRESHOLD_PX: f64 = 5.0;

/// Whether the straight-line distance from `press` to `at` reaches
/// [`CHROME_DRAG_THRESHOLD_PX`]. The one arm test both reorder gestures use.
fn crossed_chrome_drag_threshold(press: [f64; 2], at: [f64; 2]) -> bool {
    let dx = at[0] - press[0];
    let dy = at[1] - press[1];
    dx * dx + dy * dy >= CHROME_DRAG_THRESHOLD_PX * CHROME_DRAG_THRESHOLD_PX
}

/// In-flight tab reorder or tear-out gesture in the horizontal top strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::native) struct TopTabDrag {
    pub(in crate::native) origin_idx: usize,
    /// Stable tab focus token captured on press, independent of later indices.
    pub(in crate::native) origin_token: Option<SessionToken>,
    press_x: f64,
    pub(in crate::native) press_y: f64,
    /// Pointer distance from the grabbed slot's leading edge, in pixels.
    pub(in crate::native) grab_offset_x: f64,
    slot_span_px: f64,
    pub(in crate::native) armed: bool,
    pub(in crate::native) drop_idx: usize,
    pub(in crate::native) tear_out: bool,
}

impl TopTabDrag {
    pub(in crate::native) fn new(idx: usize, press_x: f64, press_y: f64) -> Self {
        Self {
            origin_idx: idx,
            origin_token: None,
            press_x,
            press_y,
            grab_offset_x: 0.0,
            slot_span_px: 0.0,
            armed: false,
            drop_idx: idx,
            tear_out: false,
        }
    }

    #[cfg(target_os = "linux")]
    pub(in crate::native) fn set_press_position(&mut self, point: [f64; 2]) {
        self.press_x = point[0];
        self.press_y = point[1];
        self.slot_span_px = 0.0;
    }

    #[cfg(target_os = "linux")]
    pub(in crate::native) fn press_position(&self) -> [f64; 2] {
        [self.press_x, self.press_y]
    }

    pub(in crate::native) fn update_arm(&mut self, x: f64, y: f64) -> bool {
        if !self.armed && crossed_chrome_drag_threshold([self.press_x, self.press_y], [x, y]) {
            self.armed = true;
        }
        self.armed
    }
}

/// In-flight drag-to-reorder gesture on a workspace rail slot (RAIL-DRAG). A
/// left press on a workspace slot ARMS the gesture; pointer motion past
/// [`CHROME_DRAG_THRESHOLD_PX`] promotes it to an active drag (`armed`); release
/// commits the reorder through the shipped `move_workspace` engine, or - if the
/// threshold was never crossed - falls through to a plain workspace activate;
/// Escape cancels with the rail order untouched. The rail auto-hide is held
/// open for the gesture's lifetime so the drop target never vanishes mid-drag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::native) struct RailWorkspaceDrag {
    /// Source workspace index the press landed on (the slot being moved).
    pub(in crate::native) origin_idx: usize,
    /// Physical-pixel X/Y of the initial press - the threshold origin.
    press_x: f64,
    press_y: f64,
    /// Pointer distance from the grabbed slot's top edge, in pixels. With the
    /// slot span it places the dragged slot's centre, which picks the drop
    /// index; nothing is drawn at the pointer itself.
    pub(in crate::native) grab_offset_y: f64,
    slot_span_px: f64,
    /// `true` once motion crossed [`CHROME_DRAG_THRESHOLD_PX`]: the gesture is a
    /// drag, so release commits a reorder rather than a click activate.
    pub(in crate::native) armed: bool,
    /// Live insertion index (0..=count) the current pointer maps to; only
    /// meaningful once `armed`. Drives the drop-target indicator and the commit.
    pub(in crate::native) drop_idx: usize,
}

impl RailWorkspaceDrag {
    /// Arm a fresh gesture at the press position on workspace slot `idx`.
    pub(in crate::native) fn new(idx: usize, press_x: f64, press_y: f64) -> Self {
        Self {
            origin_idx: idx,
            press_x,
            press_y,
            grab_offset_y: 0.0,
            slot_span_px: 0.0,
            armed: false,
            drop_idx: idx,
        }
    }

    /// Feed a fresh pointer position. Promotes to `armed` once the straight-line
    /// distance from the press crosses [`CHROME_DRAG_THRESHOLD_PX`] (sticky - it
    /// never disarms). Returns whether the gesture is armed (a drag) after this
    /// sample, so the caller only tracks a drop target while dragging.
    pub(in crate::native) fn update_arm(&mut self, x: f64, y: f64) -> bool {
        if !self.armed && crossed_chrome_drag_threshold([self.press_x, self.press_y], [x, y]) {
            self.armed = true;
        }
        self.armed
    }
}

impl App {
    /// Settle an active pane-divider gesture through the same snap and PTY flush
    /// regardless of how the gesture ends. Wayland can terminate a pointer
    /// grab through focus/geometry transitions without delivering the paired
    /// button release; treating those boundaries as drag completion prevents an
    /// arbitrary sub-cell ratio and stale PTY size from becoming permanent.
    ///
    /// The left button that grabbed the divider belongs to the divider until
    /// its release. When the gesture settles early (a key press, a new press,
    /// or a surface boundary) while that button is still held, the window
    /// keeps ownership of the later release, so it never reaches a
    /// mouse-reporting program unpaired. The paired release itself clears the
    /// held flag before settling, so it records nothing.
    pub(super) fn finish_divider_drag(&mut self) -> bool {
        let Some(target) = self.divider_drag.take() else {
            return false;
        };
        if self.pointer_left_held {
            self.owned_releases |= super::mouse_protocol::owned_release_bit(WinitMouseButton::Left);
        }
        self.pointer_left_held = false;
        if let Some((content, cell)) = self.multipane_geometry() {
            let pad = self.window_pad_px();
            self.sessions.snap_active_divider(
                content,
                PANE_DIVIDER_PX,
                target,
                cell.width,
                cell.height,
                pad,
            );
            self.sessions
                .resize_all_panes(content, cell.width, cell.height, PANE_DIVIDER_PX, pad);
            self.sessions.active_mut().needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
        true
    }

    /// Finish divider ownership at a surface-geometry boundary. Kept as a
    /// named seam because `Resized` and scale-factor transitions occur before
    /// their debounced grid reconciliation, and event-order regressions need to
    /// exercise that exact pre-reconcile boundary without a live winit window.
    pub(super) fn settle_divider_for_surface_change(&mut self) {
        self.finish_divider_drag();
    }

    /// Finish divider ownership when the cursor leaves the surface, then drop
    /// the window-level pointer coordinate exactly as the winit event route
    /// requires. The remaining rail-autohide bookkeeping stays in the event arm.
    pub(super) fn settle_divider_for_cursor_leave(&mut self) {
        self.finish_divider_drag();
        self.window_pointer_px = None;
    }

    /// Handle a window-level mouse button event (the `WindowEvent::MouseInput`
    /// dispatch). Precedence is unchanged: an open overlay captures the button
    /// first, then an in-progress local selection drag, then TUI mouse
    /// reporting, then local selection / hyperlink-open / middle-click paste.
    pub(super) fn handle_mouse_input(&mut self, state: ElementState, button: WinitMouseButton) {
        self.sessions.reconcile_active_tab_scrollback_trims();
        if state == ElementState::Pressed {
            self.note_ime_input_transition();
        }
        if button == WinitMouseButton::Left {
            self.pointer_left_held = state == ElementState::Pressed;
        }
        // Divider ownership settles before any overlay, modal, chrome, or
        // session-transition routing can capture or mutate the event. A paired
        // left release belongs exclusively to the divider. Any new press first
        // closes a stale/lost-release gesture, then continues as a fresh press
        // (including right-click context-menu entry).
        if self.divider_drag.is_some()
            && (state == ElementState::Pressed
                || (button == WinitMouseButton::Left && state == ElementState::Released))
        {
            let owned_left_release =
                button == WinitMouseButton::Left && state == ElementState::Released;
            self.finish_divider_drag();
            if owned_left_release {
                return;
            }
        }
        // An open overlay captures the pointer before any
        // selection / PTY-report / hyperlink logic - the mouse analogue
        // of the keyboard `if self.overlay.is_open()` guard. Shift and
        // the TUI mouse mode are not consulted here.
        if self.overlay.is_open() {
            self.sync_update_surfaces();
            // An overlay opened mid-drag owns this button event; the chrome
            // gesture it interrupted ends uncommitted, clearing its badge.
            self.cancel_chrome_drags();
            self.own_modal_button(state, button);
            self.handle_overlay_pointer_button(state, button);
            return;
        }
        // Modal pointer capture (foundation): a mouse-owning modal
        // swallows the press beneath the overlay guard, suppressing both local
        // selection and PTY reporting. The tab-rename modal additionally routes
        // the button to its caret/selection handler (the rename-field mouse path); copy-mode
        // still swallows silently.
        if self.modal_captures_pointer() {
            self.cancel_chrome_drags();
            self.own_modal_button(state, button);
            if self.rename_state.is_some() {
                self.handle_rename_pointer_button(state, button);
            }
            return;
        }
        // The release of a press an overlay or modal owned is consumed here,
        // even once that surface has closed, before any chrome, selection, or
        // report routing. A new press clears a stale bit and routes normally.
        if self.consume_owned_release(state, button) {
            return;
        }
        // The update banner's own targets (its paired release included). A
        // press elsewhere on the bar falls through to the terminal as usual.
        if self.handle_update_banner_button(state, button) {
            return;
        }
        // RAIL-DRAG: an in-flight workspace-rail drag owns the left button for
        // its whole lifetime - a release ends it (commit-on-drag / activate-on-
        // click), swallowing the event wherever the pointer wandered (the drop
        // may land far from the origin slot, off the rail band entirely, so this
        // cannot rely on `current_chrome_hit`). Motion is handled in
        // `update_pointer_cell`; Escape cancels via the key path. Placed above the
        // seam/divider/tab-hit routing so a mid-drag release never leaks into
        // those paths. A left PRESS while a gesture is still recorded means its
        // release was lost (an overlay consumed it, or the platform never
        // delivered it): the stale gesture ends without committing and the
        // press routes normally, as a divider gesture does above.
        if self.rail_ws_drag.is_some() && button == WinitMouseButton::Left {
            if state == ElementState::Released {
                self.finish_workspace_drag();
                return;
            }
            let _ = self.cancel_workspace_drag();
        }
        // TOP-TAB-DRAG: like the rail gesture, an in-flight tab press owns the
        // left button until release, even when the pointer leaves the strip.
        if self.top_tab_drag.is_some() && button == WinitMouseButton::Left {
            if state == ElementState::Released {
                self.finish_top_tab_drag();
                return;
            }
            let _ = self.cancel_top_tab_drag();
        }
        // Preserve ownership of an in-flight seam drag before resolving a new
        // junction press. This keeps releases routed to the gesture that armed.
        if self.rail_seam_drag && self.handle_rail_seam_button(state, button) {
            return;
        }
        if self.tab_bar_seam_drag && self.handle_tab_bar_seam_button(state, button) {
            return;
        }
        // A new press on the drawn top seam wins at the rail junction, matching
        // the RowResize hover affordance across the complete horizontal line.
        if self.handle_tab_bar_seam_button(state, button) {
            return;
        }
        // The rail seam owns the remaining vertical grab band and keeps its
        // existing divider/tab priority away from the junction.
        if self.handle_rail_seam_button(state, button) {
            return;
        }
        // Multi-pane left press: grab a divider to drag, else focus the clicked
        // pane (focus-follows-click) and resolve the press cell in
        // that pane. `multipane_geometry()` is `None` for a single-pane tab, so
        // this whole branch is skipped there and the press path stays
        // byte-identical.
        //
        // Gated on the press landing inside the content rect's top, left and
        // right edges (there is no bottom bound; no chrome sits below it):
        // the tab strip sits above the content rect (`content.y == pad + tab_h`)
        // and a side workspace rail sits beside it (`content.x` is the rail's
        // inner edge), so a click on either chrome band fails this guard and
        // falls through to the chrome routing below instead of being swallowed by
        // an unconditional `return` here. Under rail auto-hide the floating rail
        // reserves no columns, so its revealed overlay lies inside the content
        // rect; the helper excludes that visible band (reveal-state aware, so a
        // press in the same columns while the rail is hidden still focuses the
        // underlying pane).
        //
        // A press that keeps the focused pane continues to the shared content
        // ladder below (open modifier, TUI report gate, button, selection), so a
        // split pane reports clicks to a mouse-reporting program exactly as a
        // single pane does and a Ctrl/Cmd open swallows its paired release.
        let mut split_content_press = false;
        if button == WinitMouseButton::Left
            && state == ElementState::Pressed
            && !self.pointer_in_workspace_rail_band()
            && let Some((content, cell)) = self.multipane_geometry()
            && let Some((x_px, y_px)) = self.pointer_px
            && y_px as f32 >= content.y
            && x_px as f32 >= content.x
            && (x_px as f32) < content.x + content.w
        {
            let (x, y) = (x_px as f32, y_px as f32);
            let cell_px = (cell.width, cell.height);
            if let Some(idx) = self.sessions.active_divider_at_point(
                content,
                PANE_DIVIDER_PX,
                x,
                y,
                DIVIDER_GRAB_PX,
            ) {
                self.divider_drag = Some(idx);
                return;
            }
            // A press in a divider gap resolves to no pane and just returns.
            let Some(token) =
                self.sessions
                    .active_pane_at_point(content, PANE_DIVIDER_PX, cell_px, x, y)
            else {
                return;
            };
            // B3: remember whether THIS press performed the pane focus change;
            // a focus-transfer click must not fire a button.
            let pane_focus_changed = self.sessions.set_active_focus(token);
            if pane_focus_changed {
                self.on_active_session_changed();
            }
            // C11: resolve the anchor from the click coords captured BEFORE the
            // focus switch. `active_pane_pointer_cell()` would re-read
            // `self.pointer_px`, which now derefs to the freshly-focused pane's
            // stale stored coordinate. `x_px`/`y_px` here are the live click
            // position; storing them makes every later reader (pixel reports,
            // click-to-position) see the click, not the stale coordinate.
            self.pointer_px = Some((x_px, y_px));
            let Some(point) = self.active_pane_pointer_cell_at(x_px, y_px) else {
                // The tiled leaf can still receive focus while its padded
                // inner rect is collapsed or the press lies in the pane's
                // padding. It has no drawable terminal cell, so do not reuse a
                // stale cell to open a target, report, or begin a selection.
                self.pointer_cell = None;
                return;
            };
            self.pointer_cell = Some(point);
            // Hover resolution is suppressed while the pointer is over a
            // NON-focused pane, so the latched hover spans would be stale for a
            // pane that was not focused when the pointer moved over it.
            // Re-resolve them against the now-focused pane before any open
            // helper reads them.
            self.update_hover_hyperlink();
            self.update_hover_path();
            self.update_hover_url();
            if pane_focus_changed {
                // A focus-transfer click (#11167 class) focuses the pane and
                // never latches a button. A mouse-reporting program in the newly
                // focused pane does not receive it either: the press belongs to
                // the focus change, so its paired release is swallowed too.
                // Without reporting it runs the historical open/selection
                // ladder.
                self.pressed_button = None;
                if self.should_report_mouse_to_pty() {
                    self.swallow_open_left_release = true;
                    return;
                }
                self.swallow_open_left_release = false;
                if self.try_open_hovered_hyperlink()
                    || self.try_open_hovered_path()
                    || self.try_open_hovered_url()
                {
                    self.swallow_open_left_release = true;
                } else {
                    self.note_possible_path_misclick();
                    self.begin_selection();
                }
                return;
            }
            split_content_press = true;
        }
        if self.any_chrome_shown() {
            match (button, state, self.current_chrome_hit()) {
                // ----- Top tab bar: act on the active workspace's TABS -----
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::TopBar, TabHit::Switch(idx))),
                ) => {
                    self.begin_top_tab_drag(idx);
                    return;
                }
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::TopBar, TabHit::Close(idx))),
                ) => {
                    // The tab-strip `×` closes the WHOLE tab at `idx` - every
                    // pane it holds - mirroring the menu/keyboard "Close Tab".
                    // Exit keys on the last *tab* of the last *workspace*, never
                    // the last *pane*.
                    if let Some(token) = self.sessions.workspaces
                        [self.sessions.active_workspace_index()]
                    .tabs
                    .get(idx)
                    .map(|tab| tab.focused)
                    {
                        self.close_tab_by_token(token);
                    }
                    return;
                }
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::TopBar, TabHit::NewTab)),
                ) => {
                    self.handle_new_tab();
                    return;
                }
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::TopBar, TabHit::NewTabProfilePicker)),
                ) => {
                    self.open_profile_picker_for_new_tab();
                    return;
                }
                // ----- Workspace rail: act on the WORKSPACES -----
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::WorkspaceRail, TabHit::Switch(idx))),
                ) => {
                    // RAIL-DRAG: arm a drag-to-reorder gesture rather than
                    // activating immediately. A press+release without crossing
                    // the movement threshold falls through to `activate_workspace`
                    // in `finish_workspace_drag` (a plain click); motion past the
                    // threshold turns it into a reorder.
                    self.begin_workspace_drag(idx);
                    return;
                }
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::WorkspaceRail, TabHit::Close(idx))),
                ) => {
                    self.close_workspace_at(idx);
                    return;
                }
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::WorkspaceRail, TabHit::NewTab)),
                ) => {
                    self.handle_new_workspace();
                    return;
                }
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::WorkspaceRail, TabHit::NewTabProfilePicker)),
                ) => {
                    self.open_profile_picker_for_new_workspace();
                    return;
                }
                // RAIL-AUTOHIDE-CTL: the bottom-edge toggle flips auto-hide. Plain
                // click only, no drag semantics.
                (
                    WinitMouseButton::Left,
                    ElementState::Pressed,
                    Some((ChromeBand::WorkspaceRail, TabHit::AutohideToggle)),
                ) => {
                    self.toggle_tab_rail_autohide();
                    return;
                }
                (WinitMouseButton::Left, ElementState::Released, Some(_)) => return,
                // ----- Right press: per-surface context menu (F7) -----
                (
                    WinitMouseButton::Right,
                    ElementState::Pressed,
                    Some((ChromeBand::TopBar, hit)),
                ) => {
                    // A right-click on a specific tab opens the tight, tab-scoped
                    // `TabSlot` menu targeting THAT tab's token. A hit on
                    // the `+`/`×` chrome resolves no token → empty-strip menu.
                    let surface = match hit {
                        TabHit::Switch(idx) => self
                            .sessions
                            .token_at_position(idx)
                            .map(ContextMenuSurface::TabSlot)
                            .unwrap_or(ContextMenuSurface::TabStripEmpty),
                        TabHit::Close(_)
                        | TabHit::NewTab
                        | TabHit::NewTabProfilePicker
                        | TabHit::AutohideToggle
                        | TabHit::None => ContextMenuSurface::TabStripEmpty,
                    };
                    self.open_context_menu_for_right_press(surface);
                    return;
                }
                (
                    WinitMouseButton::Right,
                    ElementState::Pressed,
                    Some((ChromeBand::WorkspaceRail, hit)),
                ) => {
                    // A right-click on a workspace slot opens the
                    // `WorkspaceSlot` menu targeting THAT slot; the `+`/gaps open
                    // the rail-empty menu.
                    let surface = match hit {
                        TabHit::Switch(idx) | TabHit::Close(idx) => {
                            ContextMenuSurface::WorkspaceSlot(idx)
                        }
                        TabHit::NewTab
                        | TabHit::NewTabProfilePicker
                        | TabHit::AutohideToggle
                        | TabHit::None => ContextMenuSurface::WorkspaceRailEmpty,
                    };
                    self.open_context_menu_for_right_press(surface);
                    return;
                }
                (WinitMouseButton::Right, ElementState::Released, Some(_)) => return,
                (WinitMouseButton::Right, ElementState::Pressed, None)
                    if self.pointer_in_tab_chrome_band() =>
                {
                    // An empty-chrome right-click opens the
                    // surface for whichever band the pointer sits over instead of
                    // leaking the grid menu over the bar. The classification is
                    // shared with the drawn-edge band bounds, so the neutral
                    // padding strips never take this arm (the guard is false
                    // there) and the press falls through to the grid menu.
                    let surface = self
                        .empty_chrome_menu_surface()
                        .unwrap_or(ContextMenuSurface::TabStripEmpty);
                    self.open_context_menu_for_right_press(surface);
                    return;
                }
                _ => {}
            }
        }
        // B3: a latched button press resolves its paired release HERE - before
        // the selection finish, the swallow arm (which would eat it), and the
        // report gate (which would leak an unpaired release to a TUI that
        // enabled reporting mid-gesture). `finish_button_click` fires only on
        // the same still-live span; drag-off, scroll, and invalidation cancel.
        if button == WinitMouseButton::Left
            && state == ElementState::Released
            && self.pressed_button.is_some()
        {
            self.swallow_open_left_release = false;
            self.finish_button_click();
            return;
        }

        if self.pointer_drag.is_selecting() {
            if button == WinitMouseButton::Left && state == ElementState::Released {
                self.finish_selection();
            }
            return;
        }
        // While a scroll-thumb drag is in progress, swallow
        // button events (the release ends it) so the drag never leaks a press
        // to PTY reporting or local selection. `is_selecting()` is false for the
        // `Scrollbar` variant, so this needs its own guard alongside the one
        // above.
        if self.pointer_drag.scrollbar_grab().is_some() {
            if button == WinitMouseButton::Left && state == ElementState::Released {
                self.pointer_drag = PointerDrag::None;
            }
            return;
        }

        // A left press on the visible scroll thumb grabs it to
        // scrub scrollback. Gated on the `scrollbar_drag` setting and the thumb
        // being visible (`viewport offset > 0`); the hit-test returns `None` at
        // the live tail and when disabled, so this branch is inert there and the
        // press routing below stays byte-identical. Sits before the TUI-report
        // branch so grabbing the thumb wins over mouse reporting - but only when
        // the press actually lands on the thumb; every other press (including in
        // a mouse-reporting app) falls through to exactly the historical path.
        if self.settings.scrollbar_drag
            && !split_content_press
            && button == WinitMouseButton::Left
            && state == ElementState::Pressed
            && let Some(grab_dy) = self.scrollbar_hit_test()
        {
            self.pointer_drag = PointerDrag::Scrollbar { grab_dy };
            return;
        }

        // CTRL-CLICK-OPEN (matches kitty/iTerm2/GNOME Terminal): a left press
        // over a resolved OSC 8 hyperlink, interactive path, or bare URL, with
        // the platform open modifier held (Ctrl on Linux/Windows, Cmd on macOS),
        // opens the target even while a mouse-tracking TUI has mouse reporting
        // enabled. Placed BEFORE the report gate so the open wins over the PTY
        // report for this exact gesture. Every other press - a plain click, or
        // an open-modifier click NOT over a resolved span - fails this guard and
        // falls through to the report gate byte-identically, so a reporting app
        // still receives all of its clicks. With reporting off the open would
        // fire in the left-press arm below anyway; this only moves it one step
        // earlier with the same effect. Pure modifier/hover-state logic, so it
        // is identical on every platform (no PTY/path/spawn surface beyond the
        // existing open ladder).
        //
        // A fresh left press first clears any pending swallow latch: if an
        // earlier open's release was lost (focus change), it must not swallow
        // THIS gesture's release. The latch is re-armed only when this press
        // actually opens a target.
        if button == WinitMouseButton::Left && state == ElementState::Pressed {
            self.swallow_open_left_release = false;
            // B3: a stale button latch (release lost to focus change or
            // swallowed elsewhere) dies at every fresh press too.
            self.pressed_button = None;
            if open_modifier_held(
                self.modifiers,
                self.super_key,
                super::platform_opener::OpenerOs::host(),
            ) {
                // Resolve the targets against the content under the pointer
                // now: output since the last pointer motion or frame may
                // have replaced the text, and a click must never open the
                // old target.
                self.refresh_hover_targets();
            }
            if open_modifier_held(
                self.modifiers,
                self.super_key,
                super::platform_opener::OpenerOs::host(),
            ) && (self.hovered_hyperlink.is_some()
                || self.hovered_path.is_some()
                || self.hovered_url.is_some())
                && (self.try_open_hovered_hyperlink()
                    || self.try_open_hovered_path()
                    || self.try_open_hovered_url())
            {
                // The press opened a target: swallow its paired release too, so
                // the reporting app sees neither half of the gesture.
                self.swallow_open_left_release = true;
                return;
            }
        }

        // Swallow the left release paired with a Ctrl+click that opened a
        // target. Without this the release would fall through to the report gate
        // below (its press did not, so `report_button` is `None` but
        // `should_report_mouse_to_pty` is true) and leak an unpaired release to
        // the app. Off the open path the latch is always `false`, so every other
        // release routes byte-identically.
        if button == WinitMouseButton::Left
            && state == ElementState::Released
            && self.swallow_open_left_release
        {
            self.swallow_open_left_release = false;
            return;
        }

        if (self.should_report_mouse_to_pty() || self.report_button.is_some())
            && let Some(button) = map_winit_mouse_button(button)
        {
            self.handle_reported_mouse_input(state, button);
            return;
        }

        // IN2: a right-click press opens the context menu. This sits AFTER the
        // TUI report gate above (step 6), so inside a TUI with mouse reporting
        // active the right-click is reported to the PTY and this is never
        // reached. Shift+right-click bypasses the report gate (Shift is excluded
        // from `should_report_mouse_to_pty`), so it falls through to here and
        // opens the menu even in a TUI - the same Shift override convention as
        // local selection. In a plain shell the gate is skipped and the menu
        // opens. No enable bool: the report gate IS the off switch (D-IN2-1).
        if button == WinitMouseButton::Right && state == ElementState::Pressed {
            self.open_context_menu_for_right_press(ContextMenuSurface::Content);
            return;
        }

        if button == WinitMouseButton::Left {
            match state {
                ElementState::Pressed => {
                    // B3 button arm - AHEAD of OSC 8: a button is an explicit
                    // UI chip and wins ties with any hyperlink underneath it.
                    // Plain click activates (no modifier; Shift only as the
                    // reporting-TUI override); the arm is a no-op whenever the
                    // `buttons` gate is off, so the historical ladder below
                    // stays byte-identical.
                    if self.try_press_button() {
                        // Press consumed; the paired release fires or cancels
                        // in the release arm above.
                    }
                    // OSC 8 hyperlink wins ties; then a resolved interactive
                    // path (Ctrl+click); then a bare URL (Ctrl+click); else begin
                    // a text selection. Each open helper returns false when its
                    // gate/feature is off, so the selection path stays
                    // byte-identical when none fires.
                    else if !self.try_open_hovered_hyperlink()
                        && !self.try_open_hovered_path()
                        && !self.try_open_hovered_url()
                    {
                        // UX-A (Phase 11): neither open fired. If this was a plain
                        // click on a resolved path (the Ctrl gate failed), note it
                        // as a mis-click so the discoverability hint can raise
                        // after two-in-a-row. No-op off the feature path, so the
                        // selection path stays byte-identical.
                        self.note_possible_path_misclick();
                        self.begin_selection();
                    }
                }
                ElementState::Released => self.finish_selection(),
            }
        } else if button == WinitMouseButton::Middle && state == ElementState::Pressed {
            self.handle_primary_paste();
        }
    }

    fn seam_click_instant(&mut self) -> Instant {
        #[cfg(test)]
        if let Some(at) = self.seam_click_at_for_test.take() {
            return at;
        }
        Instant::now()
    }

    /// Rail seam button routing. Returns `true` when the event was
    /// consumed (so the caller returns without running any tab/selection/PTY
    /// routing):
    /// - while a drag is in progress, a left release ends it and persists the
    ///   dragged width, and any other left event is swallowed;
    /// - a left press on the seam grab band arms a drag (motion sets the manual
    ///   width) - unless it is the second press of a double-click, which resets
    ///   the rail to auto width instead.
    ///
    /// Off a rail (`pointer_over_rail_seam` is false) it consumes nothing, so
    /// the historical press path is byte-identical.
    fn handle_rail_seam_button(&mut self, state: ElementState, button: WinitMouseButton) -> bool {
        if button != WinitMouseButton::Left {
            return false;
        }
        if self.rail_seam_drag {
            if state == ElementState::Released {
                self.rail_seam_drag = false;
                self.persist_rail_width();
            }
            return true;
        }
        if state != ElementState::Pressed {
            return false;
        }
        let Some(cell) = self.resolved_cell() else {
            return false;
        };
        let Some((px_x, _)) = self.window_pointer_px else {
            return false;
        };
        if !self.pointer_over_rail_seam(px_x, cell) {
            return false;
        }
        // Double-click on the seam → reset to auto. Keyed on a fixed synthetic
        // point so two quick seam presses (anywhere on the band) count as a
        // double-click; `drag_rail_seam_to_pointer` resets this tracker on an
        // actual move so a drag-then-grab is never misread as a reset.
        let at = self.seam_click_instant();
        let count = self
            .rail_seam_clicks
            .register_click(CellPoint { row: 0, column: 0 }, at);
        if count >= 2 {
            self.reset_rail_width_to_auto();
            return true;
        }
        // First press: arm the drag; pointer motion sets the manual width.
        self.rail_seam_drag = true;
        true
    }

    /// Left-button handling for the adjustable tab-bar height seam, mirroring
    /// [`Self::handle_rail_seam_button`] on the horizontal edge:
    ///
    /// - while a drag is in progress, a left release ends it and persists the
    ///   dragged height, and any other left event is swallowed;
    /// - a left press on the seam grab band arms a drag (motion sets the manual
    ///   height) - unless it is the second press of a double-click, which resets
    ///   the tab bar to auto height instead.
    ///
    /// Off the seam (`pointer_over_tab_bar_seam` is false) it consumes nothing,
    /// so the historical press path is byte-identical.
    fn handle_tab_bar_seam_button(
        &mut self,
        state: ElementState,
        button: WinitMouseButton,
    ) -> bool {
        if button != WinitMouseButton::Left {
            return false;
        }
        if self.tab_bar_seam_drag {
            if state == ElementState::Released {
                self.tab_bar_seam_drag = false;
                self.persist_tab_bar_height();
            }
            return true;
        }
        if state != ElementState::Pressed {
            return false;
        }
        let Some(cell) = self.resolved_cell() else {
            return false;
        };
        let Some((px_x, px_y)) = self.window_pointer_px else {
            return false;
        };
        if !self.pointer_over_tab_bar_seam(px_x, px_y, cell) {
            return false;
        }
        // Double-click on the seam -> reset to auto. Keyed on a fixed synthetic
        // point so two quick seam presses (anywhere on the band) count as a
        // double-click; `drag_tab_bar_seam_to_pointer` resets this tracker on an
        // actual move so a drag-then-grab is never misread as a reset.
        let at = self.seam_click_instant();
        let count = self
            .tab_bar_seam_clicks
            .register_click(CellPoint { row: 0, column: 0 }, at);
        if count >= 2 {
            self.reset_tab_bar_height_to_auto();
            return true;
        }
        // First press: arm the drag; pointer motion sets the manual height.
        self.tab_bar_seam_drag = true;
        true
    }

    /// Hit-test the last cached pointer position against the draggable scroll
    /// thumb, returning the grab offset within the thumb when
    /// the press lands on the visible thumb's grab band, else `None`. The thumb
    /// is visible only while scrolled back (`viewport offset > 0`), so a press
    /// at the live tail (the default) never grabs - keeping the plain press path
    /// byte-identical. Uses `pointer_px`, the same cached coordinates the
    /// SGR-pixel report path relies on (button events carry no coordinates).
    pub(super) fn scrollbar_hit_test(&self) -> Option<f32> {
        // A split tab draws no scroll thumb (the thumb is a window-grid
        // overlay of the single-pane frame), so there is nothing to grab; the
        // window-grid geometry below would otherwise invent one over a pane.
        if !self.sessions.active_is_single_pane() {
            return None;
        }
        let (x_px, y_px) = self.pointer_px?;
        let cell = self.resolved_cell()?;
        let padding = self
            .gpu
            .as_ref()
            .map(GpuState::window_padding)
            .unwrap_or(WindowPadding::ZERO);
        // Map into content-relative space: subtract the tab chrome (top bar → Y,
        // left rail → X). Byte-identical on the plain path (both offsets 0).
        let (chrome_dx, chrome_dy) = self.tab_chrome_offset_px(cell);
        let x_px = x_px - chrome_dx;
        let y_px = y_px - chrome_dy;
        let scrollback_len = self.scrollback_len();
        scroll_indicator_hit_with_padding(
            x_px as f32,
            y_px as f32,
            self.viewport.offset(),
            scrollback_len,
            self.grid,
            cell,
            padding,
        )
    }

    /// The chrome band and hit under the pointer this frame. The workspace rail
    /// is resolved FIRST: it is a full-height sidebar, so in the top-left corner
    /// (a rail column over the top-bar row) the rail wins. The top tab bar is
    /// then resolved in its own X space - a left rail reserves the left columns,
    /// so the bar is shifted right by that band. `None` off all chrome.
    pub(in crate::native) fn current_chrome_hit(&self) -> Option<(ChromeBand, TabHit)> {
        if !self.any_chrome_shown() {
            return None;
        }
        let (x_px, y_px) = self.window_pointer_px?;
        let cell = self.resolved_cell()?;
        let point = PxPoint::new(x_px, y_px);
        if let Some(geometry) = self.rail_geom_px(cell) {
            let hit = geometry.hit(point);
            if hit != TabHit::None {
                return Some((ChromeBand::WorkspaceRail, hit));
            }
        }
        self.current_top_bar_hit()
    }

    /// The top-bar-only hit under the pointer. Auto-hidden workspace rails use
    /// this for hover so the floating rail remains owned by its reveal-aware
    /// path without suppressing the always-pinned top strip.
    pub(in crate::native) fn current_top_bar_hit(&self) -> Option<(ChromeBand, TabHit)> {
        let (x_px, y_px) = self.window_pointer_px?;
        let cell = self.resolved_cell()?;
        let point = PxPoint::new(x_px, y_px);
        if let Some(geometry) = self.top_strip_geom(cell) {
            let hit = geometry.hit(point);
            if hit != TabHit::None {
                return Some((ChromeBand::TopBar, hit));
            }
        }
        None
    }

    /// The current cell size for pointer geometry. From the GPU in production;
    /// in headless tests (no GPU) a [`App::test_cell`] override stands in. In
    /// non-test builds the override does not exist, so this is exactly
    /// `self.gpu.as_ref().map(GpuState::cell)`.
    pub(in crate::native) fn resolved_cell(&self) -> Option<CellSize> {
        #[cfg(test)]
        if let Some(cell) = self.test_cell {
            return Some(cell);
        }
        self.gpu.as_ref().map(GpuState::cell)
    }

    /// Handle a window-level wheel event (the `WindowEvent::MouseWheel`
    /// dispatch). Precedence is unchanged: an open overlay scrolls its list
    /// first, then TUI reporting, then local scrollback movement at the
    /// configured per-notch multiplier.
    pub(super) fn handle_mouse_wheel(&mut self, delta: MouseScrollDelta) {
        self.sessions.reconcile_active_tab_scrollback_trims();
        // An open overlay captures the wheel to scroll its list,
        // before TUI reporting or scrollback movement.
        if self.overlay.is_open() {
            self.handle_overlay_pointer_wheel(delta);
            return;
        }
        // Modal pointer capture: a mouse-owning modal swallows the wheel beneath
        // the overlay guard so the terminal cannot scroll under a rename/name
        // prompt.
        if self.modal_captures_pointer() {
            return;
        }
        // Full mouse-tracking TUIs (vim with mouse, tmux, htop, Claude Code)
        // own the wheel: the SGR/legacy report carries direction, not
        // magnitude, so `scroll_wheel_lines` deliberately does not apply here.
        if self.should_report_mouse_to_pty() {
            let _ = self.handle_reported_wheel(delta);
            return;
        }

        // MOUSE-WHEEL (zoom): Ctrl+wheel adjusts the font size, but only while
        // mouse reporting is off. The report gate above already returned for a
        // reporting app, so Ctrl+wheel there passes through to the PTY untouched
        // - this branch is never reached in that case. Gated on the `wheel_zoom`
        // setting (default on); when off, Ctrl+wheel falls through to the plain
        // scrollback path below, byte-identical to today. Ctrl+wheel is a zoom
        // gesture, so it is consumed here and never also scrolls scrollback
        // (the early return holds even at the clamp boundary, where the zoom is
        // a no-op).
        // Use the resolved cell (GPU cell in production; the test override
        // headlessly) so the continuous-lane pixel→row conversion and the notch
        // coalescer read a real cell height off the GPU render path.
        let cell_height = self.resolved_cell().map_or(0, |cell| cell.height);
        if self.settings.wheel_zoom && self.modifiers.ctrl {
            // Coalesce the burst before mapping to a font step so
            // one physical notch is exactly one step (cap one per notch). The
            // gesture is consumed unconditionally - even when the carry is still
            // sub-notch or the size is clamped at a bound - so Ctrl+wheel never
            // falls through to scrollback (T-zoom-clamp).
            if let Some(notch) = self.wheel_accum.coalesce_zoom(delta, cell_height) {
                let steps = wheel_zoom_steps(notch);
                if steps != 0 {
                    self.adjust_font_size_by(steps);
                }
            }
            return;
        }

        // High-resolution `PixelDelta` input on an eligible pane (single-pane
        // or split) drives the continuous fractional lane (sub-row
        // pixel-precise), bypassing the notch coalescer entirely. Discrete
        // `LineDelta`, and every ineligible case (pixel_scroll off,
        // alt-screen, Ctrl-zoom, selection-drag), fall through to the
        // unchanged notch path below.
        if let MouseScrollDelta::PixelDelta(pos) = delta {
            // Drive the continuous lane on the pane UNDER THE POINTER (in a split;
            // the active pane on a single-pane tab), not the focused/active pane  -
            // matching the discrete notch lane's `local_wheel_scroll_target` and
            // fixing the focus/pointer mismatch. Eligibility is that pane's own
            // (its screen, the knob, no Ctrl/selection). Ineligible cases
            // (pixel_scroll off, alt-screen, Ctrl-zoom, selection-drag) fall
            // through to the notch path below.
            let target = self.local_wheel_scroll_target();
            if self.continuous_scroll_eligible_of(target) {
                self.drive_continuous_scroll(target, pos.y, cell_height);
                return;
            }
        }

        // Coalesce the burst into discrete
        // notches, then honor the configured per-notch multiplier
        // (`scroll_wheel_lines`, default 6) for BOTH local scrollback and
        // alternate-scroll (DECSET 1007) arrow emulation, so a pager scrolls
        // at the same rows-per-notch as the local viewport. The fixed
        // `WHEEL_STEP_LINES` stays the base only for the mouse-reporting and
        // overlay free-scroll paths, which own the wheel magnitude themselves.
        if let Some(notch) = self.wheel_accum.coalesce_scroll(delta, cell_height) {
            let lines = wheel_lines_scaled(notch, cell_height, self.settings.scroll_wheel_step());
            if lines == 0 {
                return;
            }
            // ALT-SCROLL (DECSET 1007): on the alternate screen (which has no
            // scrollback) a TUI that enables alternate-scroll WITHOUT full mouse
            // tracking - classic pagers like `less`, `man`, `git log` - expects
            // the wheel to move via cursor keys. Reporting is already off here
            // (the report gate returned above), so translate the wheel into
            // Up/Down presses at the SAME multiplied count as local scrollback
            // (`scroll_wheel_lines`), keeping pagers in step with the viewport;
            // otherwise move the local scrollback viewport by that count.
            if self.alternate_scroll_active() {
                self.send_wheel_as_arrows(lines);
            } else {
                let target = self.local_wheel_scroll_target();
                self.scroll_viewport_of(target, lines);
            }
        }
    }

    fn local_wheel_scroll_target(&self) -> SessionToken {
        if let Some((content, cell)) = self.multipane_geometry()
            && let Some((x, y)) = self.pointer_px
            && let Some(token) = self.sessions.active_pane_at_point(
                content,
                PANE_DIVIDER_PX,
                (cell.width, cell.height),
                x as f32,
                y as f32,
            )
        {
            return token;
        }
        self.sessions.active_id()
    }

    /// Adjust the live font size by `steps` pixels (MOUSE-WHEEL Ctrl+wheel
    /// zoom), clamped to the supported range, routed through the existing live
    /// settings-apply seam so the atlas rebuild and grid reflow run exactly as
    /// a `font_size` settings edit would - no separate resize path. A no-op when
    /// the clamp leaves the size unchanged (already at the min/max), so zooming
    /// past the bound does nothing. The change is applied live but not written
    /// to disk: the Settings panel shows the new size as an unsaved edit, the
    /// same as dragging its slider without saving, and its Save persists it.
    /// A panel edit still queued for the next frame is applied first.
    fn adjust_font_size_by(&mut self, steps: i32) {
        let mut zoomed = None;
        self.apply_unsaved_external_edit(|settings| {
            let current = settings.font_size_px;
            let next_px = (current + steps as f32).clamp(
                crate::settings::MIN_FONT_SIZE_PX,
                crate::settings::MAX_FONT_SIZE_PX,
            );
            if (next_px - current).abs() < f32::EPSILON {
                return false;
            }
            settings.font_size_px = next_px;
            zoomed = Some(next_px);
            true
        });
        if let Some(next_px) = zoomed {
            self.show_font_size_hud(next_px);
        }
    }

    fn handle_primary_paste(&mut self) {
        if self.refuse_input_if_read_only() {
            return;
        }
        let Some(text) = self.clipboard.read_primary_text() else {
            return;
        };
        self.route_paste_text(PasteSource::Primary, text);
    }

    #[cfg(test)]
    pub(in crate::native) fn handle_primary_paste_for_test(&mut self) {
        self.handle_primary_paste();
    }

    pub(super) fn current_selection_text(&self) -> Option<String> {
        let range = self.selection.range()?;
        // Extract the FULL absolute selection (spanning scrollback), never
        // clamped to the visible viewport: a selection scrolled partly off
        // screen copies in full. The scrollback-window walk is shared with the
        // copy-mode yank so mouse and keyboard copy can never diverge. This
        // single choke point is shared by PRIMARY, CLIPBOARD, copy-on-select,
        // and keyboard copy; `selection_block` picks the wrapped vs column-band
        // rule.
        self.absolute_selection_text(range, self.selection_block)
    }

    pub(super) fn editable_input_selection_for_context_menu(
        &self,
    ) -> Option<EditableInputSelection> {
        match self.selection_delete_outcome() {
            SelectionDeleteOutcome::Synthesize(selection) => Some(selection),
            SelectionDeleteOutcome::NoOpWithHint | SelectionDeleteOutcome::FallThrough => None,
        }
    }

    /// Resolve the selection-delete fallback ladder for the current selection
    /// against the core-derived input region.
    ///
    /// * [`SelectionDeleteOutcome::Synthesize`]: the selection clamps to a
    ///   non-empty span of input on a single-row `Exact` or single-row
    ///   `RightEdgeUnknown` region (the latter using the heuristic right edge,
    ///   a bounded accepted risk), or on an `Exact` multi-row region whose
    ///   joins are all soft wraps; the edit bytes correspond to a buffer edit.
    /// * [`SelectionDeleteOutcome::NoOpWithHint`]: the selection touches the
    ///   input region but the geometry is not certain enough to synthesize
    ///   (`Unknown` certainty, a multi-row `RightEdgeUnknown` region, or a
    ///   selection entirely over non-input cells such as a right-prompt
    ///   decoration). Consuming the key with a hint is the charter behavior:
    ///   a wrong delete is worse than a no-op.
    /// * [`SelectionDeleteOutcome::FallThrough`] - rung R0 fails (no local
    ///   selection at the live tail) or the selection does not touch the input
    ///   region at all: the key falls through to the normal encode path,
    ///   exactly as before.
    fn selection_delete_outcome(&self) -> SelectionDeleteOutcome {
        if self.selection_block || self.viewport.offset() != 0 {
            return SelectionDeleteOutcome::FallThrough;
        }
        let Some(range) = self.selection.range() else {
            return SelectionDeleteOutcome::FallThrough;
        };
        // Poison recovery, never a blind fall-through: an unrecoverable read
        // would send the key's ordinary bytes past a live input selection.
        let terminal = crate::native::lock_recover(&self.terminal);
        let modes = key_modes_from_core(terminal.keyboard_modes());
        // R1: region geometry is computed in core (B-DESIGN B0/B2). No region
        // means no editable input (mark missing => the caller's separate hint
        // path; mark present but nothing typed => pre-existing fall-through).
        let Some(region) = terminal.input_region() else {
            return SelectionDeleteOutcome::FallThrough;
        };
        let scrollback_len = terminal.screen().scrollback_len();
        let cursor = terminal.screen().cursor();
        // The focused pane's own grid (not the window grid) bounds the visible
        // rows and the selected columns.
        let grid = terminal.screen().dimensions();
        // Scope the ladder to selections that touch the input region's rows;
        // anything else keeps today's fall-through contract (a selection over
        // unrelated output does not hijack Delete/Backspace).
        let touches_region = range.start.row <= region.end_row && range.end.row >= region.start_row;
        if !touches_region {
            return SelectionDeleteOutcome::FallThrough;
        }
        // R2: certainty Unknown (stale mark / hard newlines) can never back a
        // real buffer edit - unconditional no-op.
        if region.certainty == InputCertainty::Unknown {
            return SelectionDeleteOutcome::NoOpWithHint;
        }
        // R3: a SINGLE-ROW RightEdgeUnknown
        // region falls through to the R4 clamp below using the core-computed
        // heuristic right edge (last non-blank cell) - the shipped pre-B2
        // behavior. This deliberately re-accepts the bounded risk that a
        // right-aligned decoration on the input row is treated as input,
        // because the strict edit-region gate made select+Delete a complete no-op
        // for every shell without the private edit-region OSC (PowerShell on
        // Windows, bash, fish mid-edit). MULTI-ROW RightEdgeUnknown stays a
        // no-op: without a trustworthy edge, row joins cannot anchor a
        // synthesized multi-row edit (the multi-row remainder).
        if region.certainty == InputCertainty::RightEdgeUnknown
            && region.start_row != region.end_row
        {
            return SelectionDeleteOutcome::NoOpWithHint;
        }
        // R5 (B1 soft-wrap slice): an Exact multi-row region whose joins are
        // all soft wraps is ONE logical line; flatten the core-provided spans
        // and synthesize horizontal-only motion. Hard newlines never reach
        // here (they force Unknown at R2 under the hard-newline default) and R6
        // remains the gated extension point.
        if region.start_row != region.end_row {
            let snapshot = terminal.snapshot_with_scrollback(0);
            return flattened_selection_delete_outcome(
                &snapshot,
                &region,
                range,
                cursor,
                scrollback_len,
                grid.rows,
                modes,
            );
        }
        let input_row = region.start_row;
        let Some(visible_row) = input_row.checked_sub(scrollback_len) else {
            return SelectionDeleteOutcome::FallThrough;
        };
        if visible_row >= grid.rows {
            return SelectionDeleteOutcome::FallThrough;
        }
        // R4: clamp the selection to the exact input span [start_col, end_col).
        let Some((selected_start, selected_end)) =
            selected_columns_on_row(range, input_row, grid.columns)
        else {
            // Touches the region span but not this row: single-row region, so
            // unreachable in practice; be conservative.
            return SelectionDeleteOutcome::NoOpWithHint;
        };
        let Some(editable_end) = region.end_col.checked_sub(1) else {
            return SelectionDeleteOutcome::NoOpWithHint;
        };
        let start = selected_start.max(region.start_col);
        let end = selected_end.min(editable_end);
        if start > end {
            // Selection is on the input row but entirely over non-input cells
            // (prompt, right-aligned decoration, autosuggestion): ladder
            // default => no-op, never a stray Delete byte.
            return SelectionDeleteOutcome::NoOpWithHint;
        }
        let snapshot = terminal.snapshot_with_scrollback(0);
        let text = snapshot_row_text(&snapshot, visible_row, start, end);
        let delete_count = snapshot_row_cell_count(&snapshot, visible_row, start, end);
        if text.is_empty() || delete_count == 0 {
            return SelectionDeleteOutcome::NoOpWithHint;
        }
        match delete_selection_bytes(&snapshot, visible_row, start, cursor, delete_count, modes) {
            Some(edit_bytes) => {
                SelectionDeleteOutcome::Synthesize(EditableInputSelection { text, edit_bytes })
            }
            None => SelectionDeleteOutcome::NoOpWithHint,
        }
    }

    pub(super) fn prompt_input_mark_missing_for_context_menu(&self) -> bool {
        if self.selection_block || self.viewport.offset() != 0 || self.selection.range().is_none() {
            return false;
        }
        crate::native::lock_recover(&self.terminal)
            .active_prompt_input_start()
            .is_none()
    }

    pub(super) fn handle_context_menu_cut(&mut self) {
        if self.refuse_input_if_read_only() {
            return;
        }
        let Some(selection) = self.editable_input_selection_for_context_menu() else {
            return;
        };
        // Fail-safe: if the clipboard write fails, do not delete the editable
        // input and do not clear the selection - the text stays in-place as
        // if Cut had not been invoked. Only proceed with the delete when the
        // write actually succeeded (D-IN2-CUT-SAFE).
        if self.clipboard.write_text(&selection.text).is_none() {
            return;
        }
        self.delete_editable_input_selection(selection);
    }

    pub(super) fn handle_context_menu_delete(&mut self) {
        let Some(selection) = self.editable_input_selection_for_context_menu() else {
            return;
        };
        self.delete_editable_input_selection(selection);
    }

    /// SELDEL-KEY: delete the selected editable prompt input via the Delete /
    /// Backspace key, sharing the exact gated path as the right-click Delete /
    /// Cut. Returns `true` (the key was consumed) only when a local selection
    /// intersects the current editable input line - i.e. the same condition that
    /// enables the menu's Delete item (shell integration reported the input
    /// boundary, the selection is on the live prompt row, and the viewport is at
    /// the live tail). Returns `false` in every other case so the caller falls
    /// through to the normal key encode and the byte sent to the shell is
    /// unchanged: Delete/Backspace with no selection, with a selection that is
    /// not on editable input, or without shell integration all behave exactly as
    /// before.
    pub(super) fn try_delete_selected_editable_input(&mut self) -> bool {
        if self.selection.range().is_some() && self.refuse_input_if_read_only() {
            return true;
        }
        match self.selection_delete_outcome() {
            SelectionDeleteOutcome::Synthesize(selection) => {
                self.delete_editable_input_selection(selection);
                true
            }
            // Ladder rungs R2/R3 + default (B-DESIGN §4): the selection is on
            // the input region but the geometry cannot back a real buffer
            // edit. Consume the key - never forward a blind Delete/Backspace  -
            // clear the selection, and raise the geometry-unavailable
            // hint. The input mark IS present here, so shell integration is
            // active; pointing at Settings would be misleading.
            SelectionDeleteOutcome::NoOpWithHint => {
                self.selection.clear();
                self.selection_block = false;
                self.show_selection_geometry_hint(std::time::Instant::now());
                self.request_selection_redraw();
                true
            }
            SelectionDeleteOutcome::FallThrough => false,
        }
    }

    pub(super) fn try_handle_unavailable_selection_delete(&mut self) -> bool {
        if !self.prompt_input_mark_missing_for_context_menu() {
            return false;
        }
        self.selection.clear();
        self.selection_block = false;
        self.show_shell_integration_hint(std::time::Instant::now());
        self.request_selection_redraw();
        true
    }

    fn delete_editable_input_selection(&mut self, selection: EditableInputSelection) {
        if self.refuse_input_if_read_only() {
            return;
        }
        self.return_to_live();
        self.write_pty_bytes(&selection.edit_bytes);
        self.selection.clear();
        self.selection_block = false;
        self.request_selection_redraw();
    }

    pub(super) fn write_primary_selection(&mut self) {
        // H4: the PTY pump can trim scrollback on its own thread between redraws,
        // shifting every absolute row address. Reconcile any pending trim (the
        // scrollback-epoch check) before reading the selection, so surviving
        // anchors shift to the new origin and lost anchors cannot read later
        // rows -- the same generation discipline the command-output copy path
        // already applies.
        self.sessions.reconcile_scrollback_trims();
        let Some(text) = self.current_selection_text() else {
            return;
        };
        let _ = self.clipboard.write_primary_text(text.as_str());
    }

    /// Reset terminal-grid pointer state when entering any overlay mode.
    ///
    /// An open overlay captures the pointer, so any in-progress local
    /// selection - and crucially any TUI mouse-report button still held from a
    /// press before the overlay opened - must be cleared on entry. Overlay
    /// presses short-circuit before `handle_reported_mouse_input` and overlay
    /// releases are inert, so a stale `report_button` would otherwise survive
    /// the overlay and re-enter the held-button motion path after it closes.
    /// Clearing on entry is sufficient: nothing can re-arm `report_button` while
    /// the overlay is open, so it is guaranteed `None` on close.
    pub(super) fn reset_pointer_state_for_overlay(&mut self) {
        // A button still held from before the overlay opened is released
        // later; that release belongs to the window, not the program.
        self.own_held_buttons();
        // Settle an owned divider gesture before the overlay captures its
        // release. Settlement is independent of the pointer-state clearing below
        // and synchronizes the model with its local, ConPTY, or attached backend.
        self.finish_divider_drag();
        self.selection.clear();
        self.selection_block = false;
        self.pointer_drag = PointerDrag::None;
        self.drag_anchor_unit = None;
        self.last_selection_autoscroll = None;
        self.report_button = None;
        self.rail_seam_drag = false;
        self.tab_bar_seam_drag = false;
        self.rail_ws_drag = None;
        self.clear_top_tab_drag_for_transition();
        // An open target's press may open an overlay (the image lightbox); the
        // paired release is then consumed by the overlay, so drop the swallow
        // latch here too and never carry it past the overlay.
        self.swallow_open_left_release = false;
        // B3: never carry a latched button press past an overlay either - its
        // release belongs to the overlay now.
        self.pressed_button = None;
        // Clear the wheel carry on overlay entry so a
        // partial grid-scroll notch does not bleed into the overlay list scroll
        // (and vice-versa) once the overlay captures the wheel.
        self.wheel_accum.reset();
        // SCROLL-FEEL Tier 2: drop any sub-row scroll remainder too, so a
        // partial continuous glide does not resume against the overlay.
        let token = self.sessions.active_id();
        self.clear_scroll_frac_of(token);
        // P1-8: clear the overlay damper's pixel carry too, so a partial
        // terminal-scroll flick can't seed the first overlay detent.
        self.overlay_wheel.reset();
    }

    /// On focus loss, abandon any in-progress overlay slider drag.
    ///
    /// A press may arm a drag whose release is then delivered to another window
    /// after an alt-tab; the overlay stays open, so without this the drag
    /// survives and the next bare hover Move on focus regain commits a phantom
    /// value (the overlay-stays-open analogue of the close/reopen lost-release
    /// case). No-op unless the overlay is open with a drag armed.
    pub(super) fn cancel_overlay_drag_on_focus_loss(&mut self) {
        if self.overlay.is_open() {
            self.overlay.cancel_settings_drag();
            // SLIDER-GUARD: clear the held flag so a focus-regain move cannot
            // advance a stale drag even if the Release event was lost.
            self.overlay_left_held = false;
        }
    }

    // -----------------------------------------------------------------------
    // TOP-TAB-DRAG: tab reorder and tear-out in the horizontal strip
    // -----------------------------------------------------------------------

    pub(super) fn begin_top_tab_drag(&mut self, idx: usize) {
        match self.window_pointer_px {
            Some((x, y)) => {
                let mut drag = TopTabDrag::new(idx, x, y);
                drag.origin_token = self.sessions.token_at_position(idx);
                self.top_tab_drag = Some(drag);
                self.invalidate_chrome_drag_frame();
            }
            None => self.activate_tab(idx),
        }
    }

    pub(super) fn drag_top_tab_to_pointer(&mut self, x_px: f64, y_px: f64, cell: CellSize) {
        let Some(mut drag) = self.top_tab_drag else {
            return;
        };
        let geometry = self.top_strip_geom(cell);
        if drag.slot_span_px == 0.0
            && let Some((offset, span)) = geometry.as_ref().and_then(|geometry| {
                geometry.grab_metrics(PxPoint::new(drag.press_x, drag.press_y), drag.origin_idx)
            })
        {
            drag.grab_offset_x = offset;
            drag.slot_span_px = span;
        }
        let armed = drag.update_arm(x_px, y_px);
        drag.tear_out = armed && self.tab_tear_out_at(x_px, y_px);
        let proxy_center_x = x_px - drag.grab_offset_x + drag.slot_span_px / 2.0;
        if armed
            && let Some(insert) = geometry
                .as_ref()
                .and_then(|geometry| geometry.drop_index(proxy_center_x, drag.origin_idx))
        {
            drag.drop_idx = insert;
        }
        self.top_tab_drag = Some(drag);
        if drag.tear_out
            && self.live_tab_follow_enabled()
            && self.live_tab_transport_supported()
            && self.pending_move.is_none()
            && let Some(tab) = drag.origin_token
        {
            self.pending_move = Some(reparent::MoveRequest::LiveTab(tab));
        }
        if armed {
            self.apply_cursor_icon(CursorIcon::Grabbing);
            self.invalidate_chrome_drag_frame();
        }
    }

    pub(super) fn finish_top_tab_drag(&mut self) {
        if matches!(self.pending_move, Some(reparent::MoveRequest::LiveTab(_))) {
            self.pending_move = None;
        }
        let tear_out = self.tab_tear_out_signature();
        let Some(drag) = self.top_tab_drag.take() else {
            return;
        };
        if drag.armed && tear_out {
            if let Some(token) = drag.origin_token {
                self.request_tab_tear_out(token);
            }
        } else if drag.armed {
            let _ = self.sessions.reorder_tab(drag.origin_idx, drag.drop_idx);
        } else {
            self.activate_tab(drag.origin_idx);
        }
        self.apply_cursor_icon(CursorIcon::Default);
        self.invalidate_chrome_drag_frame();
    }

    /// End both chrome drag gestures without committing, before a modal
    /// opens that would otherwise receive their release.
    pub(super) fn cancel_chrome_drags(&mut self) {
        let _ = self.cancel_workspace_drag();
        let _ = self.cancel_top_tab_drag();
    }

    /// Preserve the release-time path exactly when live following is disabled.
    pub(super) fn clear_top_tab_drag_for_transition(&mut self) {
        if self.live_tab_follow_enabled() {
            let _ = self.cancel_top_tab_drag();
        } else {
            self.top_tab_drag = None;
        }
    }

    pub(super) fn cancel_top_tab_drag(&mut self) -> bool {
        if matches!(self.pending_move, Some(reparent::MoveRequest::LiveTab(_))) {
            self.pending_move = None;
        }
        if self.top_tab_drag.take().is_none() {
            return false;
        }
        self.apply_cursor_icon(CursorIcon::Default);
        self.invalidate_chrome_drag_frame();
        true
    }

    fn activate_tab(&mut self, idx: usize) {
        let Some(token) = self.sessions.token_at_position(idx) else {
            return;
        };
        if self.sessions.switch(token) {
            self.on_active_session_changed();
        }
    }

    // -----------------------------------------------------------------------
    // RAIL-DRAG: drag-to-reorder workspaces in the rail
    // -----------------------------------------------------------------------

    /// Arm a drag-to-reorder gesture on the workspace slot at `idx` (RAIL-DRAG).
    /// Records the press position as the threshold origin; the gesture stays a
    /// click (no reorder) until motion crosses `CHROME_DRAG_THRESHOLD_PX`. Setting
    /// `rail_ws_drag` is itself what holds an auto-hide rail open for the
    /// gesture: `rail_pinned_open()` reads `rail_ws_drag.is_some()`, so the rail
    /// stays revealed for the drag's whole lifetime and the drop target can
    /// never vanish mid-drag - this method sets no separate pin flag, the live
    /// drag IS the pin. If the press position is somehow unknown, degrade to a
    /// plain activate so the slot is never left inert.
    pub(super) fn begin_workspace_drag(&mut self, idx: usize) {
        match self.window_pointer_px {
            Some((x, y)) => {
                self.rail_ws_drag = Some(RailWorkspaceDrag::new(idx, x, y));
                self.invalidate_chrome_drag_frame();
            }
            None => self.activate_workspace(idx),
        }
    }

    /// Track pointer motion during a workspace-rail drag (RAIL-DRAG): promote the
    /// gesture to armed past the movement threshold, then recompute the live
    /// drop-target insertion index from the pointer Y and repaint. A no-op when
    /// no rail drag is in flight. Called from the pointer-move path before any
    /// other hover / selection work so a drag owns the pointer.
    pub(super) fn drag_workspace_to_pointer(&mut self, x_px: f64, y_px: f64, cell: CellSize) {
        let Some(mut drag) = self.rail_ws_drag else {
            return;
        };
        if drag.slot_span_px == 0.0
            && let Some((offset, span)) =
                self.workspace_rail_drag_metrics(drag.press_y, drag.origin_idx, cell)
        {
            drag.grab_offset_y = offset;
            drag.slot_span_px = span;
        }
        let armed = drag.update_arm(x_px, y_px);
        let proxy_center_y = y_px - drag.grab_offset_y + drag.slot_span_px / 2.0;
        if armed
            && let Some(insert) =
                self.workspace_rail_drop_index(proxy_center_y, drag.origin_idx, cell)
        {
            drag.drop_idx = insert;
        }
        self.rail_ws_drag = Some(drag);
        if armed {
            // A grabbing cursor and a fresh frame for each armed sample. The
            // rail draws the slot order previewed at `drop_idx` with its gap and
            // insertion indicator; no element follows the pointer between
            // insertion boundaries.
            self.apply_cursor_icon(CursorIcon::Grabbing);
            self.invalidate_chrome_drag_frame();
        }
    }

    /// End a workspace-rail drag on button release (RAIL-DRAG). An armed gesture
    /// commits the reorder (walking the shipped single-step `move_workspace`
    /// engine so active-follow-by-identity and persisted order are reused
    /// verbatim); an un-armed one is a plain click that activates the pressed
    /// workspace. Always clears the drag state (releasing the auto-hide hold) and
    /// repaints so the drop indicator disappears.
    pub(super) fn finish_workspace_drag(&mut self) {
        let Some(drag) = self.rail_ws_drag.take() else {
            return;
        };
        if drag.armed {
            self.commit_workspace_drag(drag.origin_idx, drag.drop_idx);
        } else {
            self.activate_workspace(drag.origin_idx);
        }
        self.apply_cursor_icon(CursorIcon::Default);
        self.invalidate_chrome_drag_frame();
    }

    /// Cancel an in-flight workspace-rail drag (RAIL-DRAG) with the rail order
    /// untouched - the Escape path. Returns `true` when a drag was actually
    /// cancelled (so the key handler can consume the Escape), `false` when none
    /// was in flight (the key falls through to its normal meaning). Releases the
    /// auto-hide hold and repaints to drop the indicator.
    pub(super) fn cancel_workspace_drag(&mut self) -> bool {
        if self.rail_ws_drag.take().is_none() {
            return false;
        }
        self.apply_cursor_icon(CursorIcon::Default);
        self.invalidate_chrome_drag_frame();
        true
    }

    /// Dirty both the frame gate and the retained-geometry signature for rail
    /// drag visuals. `needs_rebuild` alone is insufficient: workspace order and
    /// pinned rail chrome are not terminal revisions, so the renderer can
    /// otherwise classify the rebuilt snapshot as retained and re-present the
    /// previous GPU geometry until an unrelated presentation epoch changes.
    fn invalidate_chrome_drag_frame(&mut self) {
        self.needs_rebuild = true;
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1);
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    /// Commit a rail drag: move the workspace at `from` to insertion index `to`
    /// (0..=count, as the shared chrome geometry returns), by walking the shipped
    /// single-step `move_workspace` one slot at a time. Reusing that engine - not
    /// a bespoke splice - keeps the active-follow-by-identity and shape-snapshot
    /// persistence semantics identical to the context-menu Move Up/Down path.
    /// Flashes the rail and requests a redraw when the order actually changed.
    fn commit_workspace_drag(&mut self, from: usize, to: usize) {
        let count = self.sessions.workspace_count();
        if from >= count {
            return;
        }
        // An insertion index past `from` lands the item one slot lower than the
        // gap index (the item vacates its own slot as it moves down).
        let dest = if to > from { to - 1 } else { to };
        let dest = dest.min(count.saturating_sub(1));
        let mut cur = from;
        let mut moved = false;
        while cur > dest {
            if !self.sessions.move_workspace(cur, true) {
                break;
            }
            cur -= 1;
            moved = true;
        }
        while cur < dest {
            if !self.sessions.move_workspace(cur, false) {
                break;
            }
            cur += 1;
            moved = true;
        }
        if moved {
            self.flash_rail_autohide();
            self.request_selection_redraw();
        }
    }

    /// The live drop-target insertion index for the current pointer Y during a
    /// workspace-rail drag (RAIL-DRAG), resolved against whichever rail geometry
    /// is live this frame: the floating overlay band under auto-hide, else the
    /// pinned reservation. `None` off a rail / with no slots. Mirrors the mode
    /// split in `current_chrome_hit` so the drop math matches the hit-test.
    fn workspace_rail_drop_index(
        &self,
        y_px: f64,
        origin_idx: usize,
        cell: CellSize,
    ) -> Option<usize> {
        self.rail_geom_px(cell)?.drop_index(y_px, origin_idx)
    }

    fn workspace_rail_drag_metrics(
        &self,
        press_y: f64,
        origin_idx: usize,
        cell: CellSize,
    ) -> Option<(f64, f64)> {
        let point = PxPoint::new(self.window_pointer_px?.0, press_y);
        self.rail_geom_px(cell)?.grab_metrics(point, origin_idx)
    }
}
