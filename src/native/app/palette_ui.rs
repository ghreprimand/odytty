// SPDX-License-Identifier: GPL-3.0-only
//! App-side command-palette integration.
//!
//! The overlay owns query/display state. This module owns the side effects that
//! happen only after the overlay accepts and closes: typing literal text into
//! the focused pane or dispatching an existing local action.

use super::floating_ui::PaneLayoutMode;
use super::*;
use crate::native::merge_picker::MergeDirection;
use crate::native::palette_overlay::{
    LAYOUT_SAVE_ALL_ID, LAYOUT_SAVE_ID, MERGE_WINDOW_INTO_ID, MERGE_WINDOW_PULL_ID,
    MOVE_PANE_NEW_WINDOW_ID, MOVE_PANE_TO_WINDOW_ID, MOVE_TAB_NEW_WINDOW_ID, MOVE_TAB_TO_WINDOW_ID,
    MovePaletteRows, QUICK_TERMINAL_TOGGLE_ID, WORKSPACE_NEW_ID, WORKSPACE_NEW_LOCAL_TAB_ID,
    WORKSPACE_RENAME_ID, WORKSPACE_UNBIND_ID, WorkspacePaletteContext, parse_layout_delete_id,
    parse_layout_open_id, parse_profile_bind_id, parse_profile_launch_id, parse_workspace_bind_id,
    parse_workspace_switch_id,
};
use crate::palette_catalog::PaletteAction;
use crate::settings::BindableAction;

/// What the open command palette's indexed rows refer to, captured when the
/// palette opens. A row id carries only an index (`layout-delete-1`); the index
/// selects from these captured lists, never from a listing re-read on accept,
/// so a list that changes while the palette is open (a workspace or pane
/// closing, another window saving or deleting a layout, a profile or host file
/// edited) can never retarget a row at a neighbour. A target that has gone by
/// accept time is refused.
#[derive(Debug, Default)]
pub(super) struct PaletteTargets {
    /// The workspace that was active, which the rename, bind, and unbind rows
    /// act on.
    active_workspace: Option<SessionToken>,
    /// `workspace-switch-<idx>`: workspace identities in rail order.
    workspaces: Vec<SessionToken>,
    /// `pane-focus-<idx>`: the active tab's panes in stable order.
    panes: Vec<SessionToken>,
    /// `workspace-bind-<idx>`: host aliases.
    hosts: Vec<String>,
    /// `profile-launch-<idx>` and `profile-bind-<idx>`: profile names.
    profiles: Vec<String>,
    /// `layout-open-<idx>` and `layout-delete-<idx>`: names with the file
    /// identity seen when listed (`None` when it could not be read).
    layouts: Vec<(String, Option<crate::native::persistence::LayoutStamp>)>,
}

impl App {
    /// Capture the in-memory palette targets (workspaces and panes) plus the
    /// given host, profile, and layout lists.
    pub(super) fn capture_palette_targets(
        &mut self,
        hosts: Vec<String>,
        profiles: Vec<String>,
        layouts: Vec<(String, Option<crate::native::persistence::LayoutStamp>)>,
    ) {
        let active = self.sessions.active_workspace_index();
        self.palette_targets = PaletteTargets {
            active_workspace: self.sessions.workspace_identity(active),
            workspaces: (0..self.sessions.workspace_names().len())
                .filter_map(|idx| self.sessions.workspace_identity(idx))
                .collect(),
            panes: if self.pane_focus_row_labels().is_empty() {
                Vec::new()
            } else {
                self.sessions
                    .active_pane_order()
                    .into_iter()
                    .map(|(token, _)| token)
                    .collect()
            },
            hosts,
            profiles,
            layouts,
        };
    }

    /// Whether the workspace that was active when the palette opened is still
    /// the active one, so a rename or binding row cannot land on whichever
    /// workspace became active after it closed.
    fn palette_workspace_still_active(&self, targets: &PaletteTargets) -> bool {
        targets.active_workspace.is_some_and(|identity| {
            self.sessions.workspace_index_of(identity)
                == Some(self.sessions.active_workspace_index())
        })
    }

    pub(super) fn open_command_palette_overlay(&mut self) {
        if self.search.is_open() {
            self.close_search(true);
        }
        let cwd = crate::native::lock_recover(&self.terminal)
            .current_working_directory()
            .map(str::to_owned);
        self.reset_pointer_state_for_overlay();
        let workspaces = self.sessions.workspace_names();
        // Offer the known-host aliases for binding, and the current
        // binding so the palette can show the unbind + New Local Tab escape rows.
        let host_aliases: Vec<String> = self
            .load_connection_entries()
            .into_iter()
            .map(|host| host.alias)
            .collect();
        let bound_profile = self
            .sessions
            .active_workspace_default_profile()
            .map(str::to_owned);
        let bound_launch_profile = self
            .sessions
            .active_workspace_launch_profile()
            .map(str::to_owned);
        let layout_names = crate::native::persistence::list_layout_names();
        let catalog = super::profile_launch::load_profile_catalog();
        let profile_names = super::profile_launch::profile_display_names(&catalog);
        let pane_rows = self.pane_focus_row_labels();
        self.capture_palette_targets(
            host_aliases.clone(),
            profile_names.iter().map(|(name, _)| name.clone()).collect(),
            layout_names
                .iter()
                .map(|name| {
                    let stamp = crate::native::persistence::layout_stamp(name);
                    (name.clone(), stamp)
                })
                .collect(),
        );
        let context = WorkspacePaletteContext {
            update_rows: self.update_palette_rows(),
            names: &workspaces,
            host_aliases: &host_aliases,
            bound_profile: bound_profile.as_deref(),
            layout_names: &layout_names,
            profile_names: &profile_names,
            bound_launch_profile: bound_launch_profile.as_deref(),
            merge_targets_available: self.merge_targets_available(),
            quick_terminal_enabled: self.settings.quick_terminal,
            move_rows: self.move_palette_rows(),
            pane_rows: &pane_rows,
        };
        self.overlay.open_command_palette(cwd.as_deref(), &context);
        self.request_selection_redraw();
    }

    pub(super) fn handle_palette_type_text(&mut self, text: String) {
        if text.is_empty() || self.refuse_input_if_read_only() {
            return;
        }
        // Recheck at the write boundary even for callers outside the overlay.
        if !crate::palette::literal_text_is_safe_to_type(&text) {
            self.raise_neutral_notice(
                crate::native::palette_overlay::CONTROL_TEXT_NOTICE.to_owned(),
            );
            return;
        }
        self.return_to_live();
        self.write_pty_bytes(text.as_bytes());
    }

    pub(super) fn handle_palette_action(&mut self, id: String) {
        // Indexed rows resolve against the targets captured when the palette
        // opened; they are consumed here so a later dispatch never reuses them.
        let targets = std::mem::take(&mut self.palette_targets);
        if self.handle_indexed_palette_action(&id, &targets) {
            return;
        }
        if id == WORKSPACE_NEW_ID {
            self.new_workspace_from_palette();
            return;
        }
        if id == WORKSPACE_RENAME_ID {
            if self.palette_workspace_still_active(&targets) {
                self.enter_rename_workspace(self.sessions.active_workspace_index());
            }
            return;
        }
        if id == WORKSPACE_UNBIND_ID {
            if self.palette_workspace_still_active(&targets) {
                self.unbind_active_workspace();
            }
            return;
        }
        if id == WORKSPACE_NEW_LOCAL_TAB_ID {
            self.handle_new_local_tab_plain();
            return;
        }
        if let Some(request) = move_request_for_palette_id(&id) {
            match request {
                PaletteMove::NewWindow(scope) => self.request_move_to_new_window(scope),
                PaletteMove::Picker(direction) => self.request_merge_picker(direction),
            }
            return;
        }
        if id == MERGE_WINDOW_INTO_ID {
            self.request_merge_picker(MergeDirection::MergeThisInto);
            return;
        }
        if id == MERGE_WINDOW_PULL_ID {
            self.request_merge_picker(MergeDirection::PullIntoThis);
            return;
        }
        if id == QUICK_TERMINAL_TOGGLE_ID {
            self.request_quick_toggle();
            return;
        }
        if id == LAYOUT_SAVE_ALL_ID {
            self.save_all_workspaces_as_layout(None);
            return;
        }
        if id == LAYOUT_SAVE_ID {
            self.save_active_workspace_as_layout();
            return;
        }
        let Some(action) = PaletteAction::from_id(&id) else {
            return;
        };
        match action {
            PaletteAction::CheckForUpdates => {
                self.apply_update_action(crate::update::view::UpdateAction::CheckNow)
            }
            PaletteAction::HowToUpdate => {
                self.apply_update_action(crate::update::view::UpdateAction::HowToUpdate)
            }
            PaletteAction::ViewRelease => {
                self.apply_update_action(crate::update::view::UpdateAction::ViewRelease)
            }
            PaletteAction::SkipVersion => {
                self.apply_update_action(crate::update::view::UpdateAction::SkipVersion)
            }
            PaletteAction::Search => self.toggle_search(),
            PaletteAction::OpenSettings => self.toggle_settings_overlay(),
            PaletteAction::OpenThemePicker => self.open_theme_picker_overlay(),
            PaletteAction::CreateThemeFromColors => self.open_theme_capture_overlay(),
            PaletteAction::CopySelection => self.handle_copy_shortcut(),
            PaletteAction::Paste => self.handle_paste_shortcut(),
            PaletteAction::ScrollPageUp => self.scroll_viewport(self.page_lines() as isize),
            PaletteAction::ScrollPageDown => self.scroll_viewport(-(self.page_lines() as isize)),
            PaletteAction::JumpPromptPrev => {
                let _ = self.jump_prompt_prev();
            }
            PaletteAction::JumpPromptNext => {
                let _ = self.jump_prompt_next();
            }
            PaletteAction::SelectCommandOutput => {
                self.select_command_range(crate::core::CommandRangePart::Output);
            }
            PaletteAction::SelectCommandWithPrompt => {
                self.select_command_range(crate::core::CommandRangePart::PromptAndCommand);
            }
            PaletteAction::CopyCommandOutput => {
                self.copy_command_range(crate::core::CommandRangePart::Output);
            }
            PaletteAction::CopyCommandWithPrompt => {
                self.copy_command_range(crate::core::CommandRangePart::PromptAndCommand);
            }
            PaletteAction::SearchCommandOutput => self.search_current_command_output(),
            PaletteAction::JumpFailedCommandPrev => {
                self.jump_failed_command(crate::core::CommandDirection::Prev);
            }
            PaletteAction::JumpFailedCommandNext => {
                self.jump_failed_command(crate::core::CommandDirection::Next);
            }
            PaletteAction::ExportCommandOutput => self.begin_command_output_export(),
            PaletteAction::ExportScrollbackText => self.begin_scrollback_export(
                crate::native::scrollback_export::ScrollbackFormat::PlainText,
            ),
            PaletteAction::ExportScrollbackHtml => self
                .begin_scrollback_export(crate::native::scrollback_export::ScrollbackFormat::Html),
            PaletteAction::NotifyCommandFinished => self.notify_when_current_command_finishes(),
            PaletteAction::MonitorPaneActivity => {
                self.arm_pane_monitor(crate::native::notifications::PaneMonitorKind::Activity)
            }
            PaletteAction::MonitorPaneSilence => {
                self.arm_pane_monitor(crate::native::notifications::PaneMonitorKind::Silence)
            }
            PaletteAction::MonitorPaneBell => {
                self.arm_pane_monitor(crate::native::notifications::PaneMonitorKind::Bell);
            }
            PaletteAction::MonitorPaneProcessFinish => {
                self.arm_pane_monitor(crate::native::notifications::PaneMonitorKind::ProcessFinish)
            }
            PaletteAction::MonitorPaneCommandFailure => {
                self.arm_pane_monitor(crate::native::notifications::PaneMonitorKind::CommandFailure)
            }
            PaletteAction::ClearPaneMonitors => self.clear_pane_monitors(),
            PaletteAction::CopyMode => {
                let _ = self.enter_copy_mode();
            }
            PaletteAction::Hints => {
                let _ = self.activate_hints();
            }
            PaletteAction::ClearInput => {
                if !self.refuse_input_if_read_only() {
                    self.return_to_live();
                    self.write_pty_bytes(&[0x01, 0x0b]);
                }
            }
            PaletteAction::ToggleReadOnly => self.toggle_active_pane_read_only(),
            PaletteAction::ToggleSecureInput => self.toggle_secure_keyboard_input(),
            PaletteAction::ToggleBroadcast => self.toggle_broadcast_for_active_pane(),
            PaletteAction::StopBroadcast => self.stop_broadcast(),
            PaletteAction::NewTab => self.handle_new_tab(),
            PaletteAction::CloseTab => {
                let _ = self.close_active_tab();
            }
            PaletteAction::NextTab => self.switch_to_next_tab(),
            PaletteAction::PrevTab => self.switch_to_prev_tab(),
            PaletteAction::RenameTab => self.enter_rename_tab(self.sessions.active_id()),
            PaletteAction::SplitPaneColumns => self.apply_pane_action(BindableAction::SplitColumns),
            PaletteAction::SplitPaneRows => self.apply_pane_action(BindableAction::SplitRows),
            PaletteAction::FocusPaneLeft => self.apply_pane_action(BindableAction::FocusPaneLeft),
            PaletteAction::FocusPaneRight => self.apply_pane_action(BindableAction::FocusPaneRight),
            PaletteAction::FocusPaneUp => self.apply_pane_action(BindableAction::FocusPaneUp),
            PaletteAction::FocusPaneDown => self.apply_pane_action(BindableAction::FocusPaneDown),
            PaletteAction::FocusPaneNext => self.apply_pane_action(BindableAction::FocusPaneNext),
            PaletteAction::ClosePane => self.apply_pane_action(BindableAction::ClosePane),
            PaletteAction::ZoomPane => self.apply_pane_action(BindableAction::ZoomPane),
            PaletteAction::EqualizePanes => self.apply_pane_action(BindableAction::EqualizePanes),
            PaletteAction::TilePanes => self.set_pane_layout(PaneLayoutMode::Tiled),
            PaletteAction::StackPanes => self.set_pane_layout(PaneLayoutMode::Stacked),
            PaletteAction::FloatPanes => self.set_pane_layout(PaneLayoutMode::Floating),
            PaletteAction::ArrangeFloatingPane => self.enter_float_arrange(),
            PaletteAction::SessionNavigator => self.open_session_navigator_overlay(),
        }
    }
}

/// A palette move row resolved to its request.
enum PaletteMove {
    NewWindow(crate::native::session::MoveScope),
    Picker(MergeDirection),
}

fn move_request_for_palette_id(id: &str) -> Option<PaletteMove> {
    use crate::native::session::MoveScope;
    match id {
        MOVE_TAB_NEW_WINDOW_ID => Some(PaletteMove::NewWindow(MoveScope::ActiveTab)),
        MOVE_PANE_NEW_WINDOW_ID => Some(PaletteMove::NewWindow(MoveScope::ActivePane)),
        MOVE_TAB_TO_WINDOW_ID => Some(PaletteMove::Picker(MergeDirection::MoveTabInto)),
        MOVE_PANE_TO_WINDOW_ID => Some(PaletteMove::Picker(MergeDirection::MovePaneInto)),
        _ => None,
    }
}

impl App {
    /// The move rows this window offers. A window the owner reports no
    /// siblings for (including the quick terminal, which never has any) gets
    /// no "to Window..." rows; "to New Window" needs other content left
    /// behind; pane rows need a split tab.
    pub(in crate::native) fn move_palette_rows(&self) -> MovePaletteRows {
        use crate::native::session::MoveScope;
        let siblings = self.merge_targets_available();
        let split = self.active_tab_is_split();
        MovePaletteRows {
            tab_to_new_window: !self.move_empties_window(MoveScope::ActiveTab),
            tab_to_window: siblings,
            pane_to_new_window: split,
            pane_to_window: split && siblings,
        }
    }
}

impl App {
    /// The window, layout, and move facts the right-click menu rows depend on,
    /// built from the same helpers the command palette uses
    /// ([`Self::move_palette_rows`], [`Self::merge_targets_available`]) so a
    /// menu row is offered exactly when its palette row is.
    pub(in crate::native) fn context_menu_window_actions(
        &self,
    ) -> crate::native::context_menu_ui::WindowMenuActions {
        use crate::native::context_menu_ui::{MenuLayout, WindowMenuActions};
        let rows = self.move_palette_rows();
        let layout = if self.sessions.active_is_floating() {
            MenuLayout::Floating
        } else if self.sessions.active_arrangement_is_tiled() {
            MenuLayout::Tiled
        } else {
            MenuLayout::Stacked
        };
        WindowMenuActions {
            layout,
            tab_to_new_window: rows.tab_to_new_window,
            tab_to_window: rows.tab_to_window,
            pane_to_new_window: rows.pane_to_new_window,
            pane_to_window: rows.pane_to_window,
            merge: self.merge_targets_available(),
        }
    }

    /// Dispatch a palette row whose id carries an index (workspace, pane,
    /// host, profile, and layout rows) through the captured `targets`. Returns
    /// whether `id` was such a row; an index with no captured target, or a
    /// target that has since gone, does nothing.
    fn handle_indexed_palette_action(&mut self, id: &str, targets: &PaletteTargets) -> bool {
        if let Some(idx) = parse_workspace_switch_id(id) {
            if let Some(idx) = targets
                .workspaces
                .get(idx)
                .and_then(|identity| self.sessions.workspace_index_of(*identity))
            {
                self.switch_to_workspace(idx);
            }
            return true;
        }
        if let Some(idx) = crate::native::palette_overlay::parse_pane_focus_id(id) {
            if let Some(token) = targets.panes.get(idx).copied() {
                self.focus_pane_token(token);
            }
            return true;
        }
        if let Some(idx) = parse_workspace_bind_id(id) {
            if let Some(alias) = targets.hosts.get(idx)
                && self.palette_workspace_still_active(targets)
            {
                self.bind_active_workspace_to_host_alias(alias.clone());
            }
            return true;
        }
        if let Some(idx) = parse_profile_launch_id(id) {
            if let Some(name) = targets.profiles.get(idx) {
                self.handle_new_tab_with_profile(name);
            }
            return true;
        }
        if let Some(idx) = parse_profile_bind_id(id) {
            if let Some(name) = targets.profiles.get(idx)
                && self.palette_workspace_still_active(targets)
            {
                self.sessions
                    .set_active_workspace_launch_profile(Some(name.clone()));
            }
            return true;
        }
        if let Some(idx) = parse_layout_open_id(id) {
            if let Some((name, _)) = targets.layouts.get(idx) {
                self.open_layout(name);
            }
            return true;
        }
        if let Some(idx) = parse_layout_delete_id(id) {
            if let Some((name, stamp)) = targets.layouts.get(idx) {
                self.delete_layout(name, *stamp);
            }
            return true;
        }
        false
    }

    /// Run a palette move row on the right-clicked tab. The move requests act on
    /// the active tab, so the clicked tab becomes the active one first, exactly
    /// as a click on it would, and the shared palette handler then runs. A tab
    /// that no longer exists in this window's active workspace does nothing.
    pub(super) fn run_tab_menu_palette_row(&mut self, token: SessionToken, id: &'static str) {
        if self.sessions.position_of_token(token).is_none() {
            return;
        }
        self.finish_divider_drag();
        if self.sessions.switch(token) {
            self.on_active_session_changed();
        }
        self.handle_palette_action(id.to_owned());
    }
}
