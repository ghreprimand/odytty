// SPDX-License-Identifier: GPL-3.0-only
//! Configuration lifecycle for the native window: settings reload, settings
//! application through the reload seam, first-run and overlay-driven persistence,
//! and workspace-shape autosave and restore maintenance.
//!
//! Every entry point keeps its existing call site and ordering; `App` remains the
//! single state owner.

use super::*;

/// A profile rename or delete that every window must apply to its workspace
/// bindings. The originating window applies it at once and queues it; the
/// window host hands it to each sibling window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::native) enum ProfileBindingChange {
    Renamed { old: String, new: String },
    Deleted { name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsApplySource {
    ConfigReload,
    OverlayEdit,
    /// A setting mutated by native chrome (a rail/tab-bar affordance) rather
    /// than by the settings panel, but applied through the SAME full reload
    /// seam so the rail reflow / grid recompute run. Unlike [`OverlayEdit`]
    /// (which assumes the panel itself committed the value and keeps the
    /// panel's edit overlay as the source of truth), this rebases the open
    /// panel onto the external value as a fresh clean baseline, so its row
    /// reflects the change instead of showing a stale copy. Any future
    /// out-of-panel toggle that needs the seam uses this variant.
    ExternalChrome,
    /// A live change made outside the panel and not written to odytty.conf
    /// (the right-click bidi rows, the Ctrl+wheel zoom). The open or closed
    /// panel adopts the live value as an unsaved edit over its saved
    /// baseline, so it shows the running value and Save persists it. As an
    /// [`OverlayEdit`] echo the panel would keep its older copy and write it
    /// back on its next edit; as [`ExternalChrome`] it would become the clean
    /// baseline that Save never writes.
    UnsavedExternal,
}

pub(super) fn bloom_options(settings: &Settings) -> BloomOptions {
    BloomOptions {
        enabled: settings.effective_bloom_enabled(),
        threshold: settings.effective_bloom_threshold(),
        intensity: settings.effective_bloom_intensity(),
        radius: settings.effective_bloom_radius(),
    }
}

pub(super) fn crt_options(settings: &Settings) -> CrtOptions {
    CrtOptions {
        enabled: settings.effective_crt_enabled(),
        scanline_intensity: settings.effective_crt_scanline_intensity(),
        scanline_period: settings.crt_scanline_period,
        vignette_strength: settings.effective_crt_vignette_strength(),
        curvature: settings.effective_crt_curvature(),
    }
}

impl App {
    pub(super) fn options_for_settings(&self, settings: &Settings) -> NativeOptions {
        let parsed = NativeOptions::from_settings(settings);
        NativeOptions {
            title: self.options.title.clone(),
            working_directory: self.options.working_directory.clone(),
            command: self.options.command.clone(),
            initial_grid: self.options.initial_grid,
            font_family: parsed.font_family,
            font_weight: parsed.font_weight,
            font_path: parsed.font_path,
            font_path_explicit: parsed.font_path_explicit,
            font_size_px: parsed.font_size_px,
            text_gamma: parsed.text_gamma,
            subpixel: parsed.subpixel,
            window_padding_px: parsed.window_padding_px,
            line_height: parsed.line_height,
            box_thickness: parsed.box_thickness,
            attach_session: self.options.attach_session.clone(),
            bare_launch: self.options.bare_launch,
            profile_name: self.options.profile_name.clone(),
            app_id: self.options.app_id.clone(),
            hold: self.options.hold,
        }
    }

    pub(super) fn poll_config_reload(&mut self, now: Instant) {
        match self.settings_reloader.poll(now) {
            SettingsReloadOutcome::Unchanged | SettingsReloadOutcome::Deleted => {}
            SettingsReloadOutcome::Reloaded { settings, warnings } => {
                // Non-fatal parse notices (unknown/typo'd keys, clamped values)
                // are surfaced but never block the reload: apply the usable
                // settings, consistent with the startup path.
                for warning in warnings {
                    tracing::warn!(warning = %warning, "config reload notice");
                }
                self.apply_reloaded_settings(settings);
            }
            SettingsReloadOutcome::Unreadable { message } => {
                tracing::warn!(message = %message, "config reload ignored");
            }
        }
    }

    pub(super) fn apply_reloaded_settings(&mut self, reloaded: Settings) {
        self.apply_settings_through_reload_seam(reloaded, SettingsApplySource::ConfigReload);
    }

    pub(super) fn apply_overlay_settings(&mut self, reloaded: Settings) {
        self.apply_settings_through_reload_seam(reloaded, SettingsApplySource::OverlayEdit);
    }

    pub(super) fn queue_overlay_settings(&mut self, settings: Settings) {
        self.pending_overlay_settings = Some(settings);
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    pub(super) fn flush_pending_overlay_settings(&mut self) {
        if let Some(settings) = self.pending_overlay_settings.take() {
            self.apply_overlay_settings(settings);
        }
    }

    /// Change settings live from outside the Settings panel (the right-click
    /// bidi rows, the Ctrl+wheel zoom) as an unsaved edit, not written to
    /// odytty.conf. A panel edit still queued for the next frame is applied
    /// first, so the change starts from it and cannot be undone when the
    /// queue is applied later. `edit` returns false to change nothing.
    pub(super) fn apply_unsaved_external_edit(&mut self, edit: impl FnOnce(&mut Settings) -> bool) {
        self.flush_pending_overlay_settings();
        let mut settings = self.settings.clone();
        if edit(&mut settings) {
            self.apply_settings_through_reload_seam(settings, SettingsApplySource::UnsavedExternal);
        }
    }

    /// Persist a first-run marker when the onboarding card is dismissed, so it
    /// does not reshow on the next launch. Onboarding's gate is purely whether
    /// `odytty.conf` exists, so dismissal creates the file here (without
    /// clobbering it if the user already has one).
    ///
    /// Best-effort: a write failure is logged but never blocks dismissal, and
    /// the onboarding overlay has no save UI to surface an error through.
    pub(super) fn persist_first_run_config(&mut self) {
        let Some(path) = self.settings_reloader.config_path() else {
            return;
        };
        if let Err(error) = ensure_config_file_exists_at(path) {
            tracing::warn!(error = %error, "could not record first-run marker");
        }
    }

    pub(super) fn save_overlay_settings(&mut self, changes: &[crate::settings::SettingEdit]) {
        match self.write_overlay_settings(changes) {
            Ok(changed) => self.overlay.save_succeeded(changed),
            Err(error) => self.overlay.save_failed(error),
        }
    }

    /// Write `changes` to odytty.conf and apply them live, returning the number
    /// of changed keys or the failure text. Does not notify the overlay, so a
    /// caller composing its own result message (the profile manager) reports
    /// the real outcome instead of a later unconditional success line.
    pub(super) fn write_overlay_settings(
        &mut self,
        changes: &[crate::settings::SettingEdit],
    ) -> Result<usize, String> {
        self.flush_pending_overlay_settings();
        let Some(path) = self.settings_reloader.config_path() else {
            return Err("could not resolve odytty.conf path".to_owned());
        };
        match write_settings_changes_to_path(path, changes) {
            Ok(result) => {
                // BUG 2 (FONT-SAVE-CORRECTNESS): a Save must also apply LIVE, not
                // only at restart. Re-read the just-written file through the
                // reloader (the path written above, startup env precedence) and
                // route it through the shared reload seam, with no duplicated
                // reload logic. Idempotent: a live-previewed value and the later
                // background poll both no-op.
                // Apply before notifying the overlay: pickers return to Settings
                // on success, and rebasing while their mode is still active keeps
                // the panel's displayed config token aligned with the new theme.
                if result.changed > 0 {
                    self.apply_saved_config();
                }
                Ok(result.changed)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Apply the config file a Save just wrote. The reloader re-reads the
    /// same path the write targeted, with the env snapshot taken at startup,
    /// so the applied settings always describe the saved file. Re-deriving the
    /// path from the live environment could read a different file (or none)
    /// and replace the saved edits with that file's values. A file that
    /// vanished or became unreadable between the write and the re-read keeps
    /// the current settings; the background poll reports it as usual.
    fn apply_saved_config(&mut self) {
        match self.settings_reloader.load_now() {
            SettingsReloadOutcome::Reloaded { settings, warnings } => {
                for warning in warnings {
                    tracing::warn!(warning = %warning, "config save notice");
                }
                self.apply_overlay_settings(settings);
            }
            SettingsReloadOutcome::Unchanged | SettingsReloadOutcome::Deleted => {}
            SettingsReloadOutcome::Unreadable { message } => {
                tracing::warn!(message = %message, "saved config re-read failed");
            }
        }
    }

    /// Point odytty.conf's `default_launch_profile` at `value` (empty unsets).
    fn write_default_launch_profile(&mut self, value: &str) -> Result<usize, String> {
        use crate::settings::{DEFAULT_LAUNCH_PROFILE_ENV, SettingEdit};
        self.write_overlay_settings(&[SettingEdit {
            key: "default_launch_profile",
            env: DEFAULT_LAUNCH_PROFILE_ENV,
            value: value.to_owned(),
        }])
    }

    pub(super) fn save_overlay_profile(
        &mut self,
        profile: crate::profiles::LaunchProfile,
        replace: Option<String>,
    ) {
        let Some(dir) = crate::profiles::profiles_dir_path() else {
            self.overlay
                .save_failed("could not resolve profiles directory".to_owned());
            return;
        };
        let path = match crate::profiles::profile_path_in_dir(&dir, &profile.name) {
            Ok(path) => path,
            Err(error) => {
                self.overlay.save_failed(error.to_string());
                return;
            }
        };
        if let Err(error) = crate::profiles::write_profile_file(&path, &profile) {
            self.overlay.save_failed(error.to_string());
            return;
        }
        let mut problems = Vec::new();
        if let Some(old_name) = replace.as_deref()
            && old_name != profile.name
        {
            // Order matters for coherence: move the global default first, and
            // only once nothing on disk names the old profile retire its file
            // and carry workspace bindings forward. A failed default write
            // keeps the old file and bindings, so no binding ever names a
            // profile that no longer exists.
            let default_moved = if self.settings.default_launch_profile.as_deref() == Some(old_name)
            {
                match self.write_default_launch_profile(&profile.name) {
                    Ok(_) => true,
                    Err(error) => {
                        problems.push(format!(
                            "the global default still names {old_name} ({error}), so {old_name} was kept"
                        ));
                        false
                    }
                }
            } else {
                true
            };
            if default_moved {
                let removed = match crate::profiles::profile_path_in_dir(&dir, old_name) {
                    Ok(old_path) => {
                        crate::profiles::delete_profile_file(&old_path).map_err(|e| e.to_string())
                    }
                    Err(error) => Err(error.to_string()),
                };
                if let Err(error) = removed {
                    problems.push(format!(
                        "the old profile {old_name} could not be removed ({error})"
                    ));
                }
                // A rename carries every workspace-scoped override forward, so
                // the binding follows the new name. When the old file could not
                // be removed both files exist, so the retarget stays coherent.
                self.apply_profile_binding_change(ProfileBindingChange::Renamed {
                    old: old_name.to_owned(),
                    new: profile.name.clone(),
                });
            }
        }
        let message = if problems.is_empty() {
            format!("Saved profile {}", profile.name)
        } else {
            format!(
                "Profile {} was written, but {}",
                profile.name,
                problems.join("; ")
            )
        };
        self.reopen_profile_manager(&dir, message);
    }

    /// Apply a profile rename or delete to this window's workspace bindings,
    /// persist them when this window owns the snapshot, and queue the change
    /// for every sibling window (the profile catalog is shared on disk, so no
    /// window may keep a binding to a name that no longer exists).
    fn apply_profile_binding_change(&mut self, change: ProfileBindingChange) {
        self.apply_sibling_profile_binding_change(&change);
        self.profile_binding_changes.push(change);
    }

    /// Apply a profile rename or delete made in another window to this
    /// window's workspace bindings, persisting them when this window owns the
    /// snapshot. Never re-queues the change.
    pub(in crate::native) fn apply_sibling_profile_binding_change(
        &mut self,
        change: &ProfileBindingChange,
    ) {
        let changed = match change {
            ProfileBindingChange::Renamed { old, new } => {
                self.sessions.rename_launch_profile(old, new)
            }
            ProfileBindingChange::Deleted { name } => {
                self.sessions.clear_launch_profile_named(name)
            }
        };
        if changed {
            let _ = self.write_shape_snapshot();
        }
    }

    /// Drain the profile binding changes this window made, for the window host
    /// to apply to its siblings.
    pub(in crate::native) fn take_profile_binding_changes(&mut self) -> Vec<ProfileBindingChange> {
        std::mem::take(&mut self.profile_binding_changes)
    }

    pub(super) fn set_global_default_launch_profile(&mut self, name: &str) {
        let result = self.write_default_launch_profile(name);
        if let Some(dir) = crate::profiles::profiles_dir_path() {
            let catalog = crate::profiles::load_catalog_from_dir(&dir);
            self.overlay
                .open_profile_manager(catalog, self.settings.default_launch_profile.as_deref());
        }
        let message = match result {
            Ok(_) => format!("{name} is now the global default profile"),
            Err(error) => format!("Could not make {name} the global default: {error}"),
        };
        self.overlay.set_profile_manager_message(message);
        self.request_selection_redraw();
    }

    pub(super) fn delete_overlay_profile(&mut self, name: &str) {
        let Some(dir) = crate::profiles::profiles_dir_path() else {
            self.overlay
                .save_failed("could not resolve profiles directory".to_owned());
            return;
        };
        let path = match crate::profiles::profile_path_in_dir(&dir, name) {
            Ok(path) => path,
            Err(error) => {
                self.overlay.save_failed(error.to_string());
                return;
            }
        };
        // Clear the global default before removing the file (an empty value
        // unsets the key, so New Tab falls back to System Default instead of
        // dead-ending on a missing profile). If that write fails the profile
        // is kept, so the default never names a profile that is gone.
        let default_cleared = if self.settings.default_launch_profile.as_deref() == Some(name) {
            match self.write_default_launch_profile("") {
                Ok(_) => true,
                Err(error) => {
                    self.reopen_profile_manager(
                        &dir,
                        format!(
                            "Profile {name} was kept: the global default could not be cleared ({error})"
                        ),
                    );
                    return;
                }
            }
        } else {
            false
        };
        if let Err(error) = crate::profiles::delete_profile_file(&path) {
            let message = if default_cleared {
                format!(
                    "The global default is now System Default, but profile {name} could not be removed ({error})"
                )
            } else {
                format!("Could not delete profile {name} ({error})")
            };
            self.reopen_profile_manager(&dir, message);
            return;
        }
        // A workspace-scoped launch-profile override naming the deleted profile
        // must not outlive it either; clear it across every workspace of every
        // window and persist the shape so the binding is gone on restart.
        self.apply_profile_binding_change(ProfileBindingChange::Deleted {
            name: name.to_owned(),
        });
        let message = if default_cleared {
            format!("Deleted profile {name}; the global default is now System Default")
        } else {
            format!("Deleted profile {name}")
        };
        self.reopen_profile_manager(&dir, message);
    }

    fn reopen_profile_manager(&mut self, dir: &std::path::Path, message: String) {
        let catalog = crate::profiles::load_catalog_from_dir(dir);
        self.overlay
            .open_profile_manager(catalog, self.settings.default_launch_profile.as_deref());
        self.overlay.set_profile_manager_message(message);
        self.request_selection_redraw();
    }

    pub(super) fn import_overlay_profile(&mut self) {
        let selection = crate::native::save_dialog::choose_open_path_blocking(
            "Named profiles",
            &["profile.json", "json"],
        );
        match selection {
            crate::native::save_dialog::SaveDialogSelection::Selected(path) => {
                match crate::profiles::read_profile_file(&path, None) {
                    Ok(profile) => {
                        // Refuse silent overwrite of an existing catalog entry.
                        // Create/rename/duplicate already guard collisions in
                        // ProfileManager::try_save; import bypasses that path.
                        if let Some(dir) = crate::profiles::profiles_dir_path()
                            && let Ok(dest) =
                                crate::profiles::profile_path_in_dir(&dir, &profile.name)
                            && dest.is_file()
                        {
                            self.overlay.save_failed(format!(
                                "profile {:?} already exists - rename before importing",
                                profile.name
                            ));
                            return;
                        }
                        self.save_overlay_profile(profile, None);
                    }
                    Err(error) => self.overlay.save_failed(error.to_string()),
                }
            }
            crate::native::save_dialog::SaveDialogSelection::Cancelled => {}
            crate::native::save_dialog::SaveDialogSelection::Unavailable => {
                self.overlay
                    .save_failed("Native profile import is unavailable.".to_owned());
            }
        }
    }

    pub(super) fn export_overlay_profile(&mut self, name: &str) {
        let Some(dir) = crate::profiles::profiles_dir_path() else {
            self.overlay
                .save_failed("could not resolve profiles directory".to_owned());
            return;
        };
        let path = match crate::profiles::profile_path_in_dir(&dir, name) {
            Ok(path) => path,
            Err(error) => {
                self.overlay.save_failed(error.to_string());
                return;
            }
        };
        let profile = match crate::profiles::read_profile_file(&path, Some(name)) {
            Ok(profile) => profile,
            Err(error) => {
                self.overlay.save_failed(error.to_string());
                return;
            }
        };
        let suggested = crate::profiles::profile_file_name(name);
        let selection = crate::native::save_dialog::choose_save_path_blocking_for(
            &suggested,
            "Named profiles",
            &["profile.json", "json"],
        );
        match selection {
            crate::native::save_dialog::SaveDialogSelection::Selected(dest) => {
                match crate::profiles::export_profile_file(&dest, &profile) {
                    Ok(()) => {
                        self.overlay
                            .set_profile_manager_message(format!("Exported profile {name}"));
                        self.request_selection_redraw();
                    }
                    Err(error) => self.overlay.save_failed(error.to_string()),
                }
            }
            crate::native::save_dialog::SaveDialogSelection::Cancelled => {}
            crate::native::save_dialog::SaveDialogSelection::Unavailable => {
                self.overlay
                    .save_failed("Native profile export is unavailable.".to_owned());
            }
        }
    }

    pub(super) fn save_overlay_theme(
        &mut self,
        request: crate::native::theme_builder::ThemeBuilderSaveRequest,
    ) {
        let Some(config_path) = self.settings_reloader.config_path() else {
            self.overlay
                .save_failed("could not resolve odytty.conf path".to_owned());
            return;
        };
        let Some(theme_dir) = user_theme_dir_for_config(config_path) else {
            self.overlay
                .save_failed("could not resolve theme directory".to_owned());
            return;
        };
        let saved_name = request.name.clone();
        let path = match save_theme_to_dir(&theme_dir, &request) {
            Ok(path) => path,
            Err(error) => {
                self.overlay
                    .save_failed(format!("could not write theme file: {error}"));
                return;
            }
        };
        let changes = [SettingEdit {
            key: "theme",
            env: THEME_ENV,
            value: saved_name.clone(),
        }];
        match write_settings_changes_to_path(config_path, &changes) {
            Ok(result) => {
                // The theme file itself may have changed even when the config
                // already names it, so always re-read before closing the builder.
                // This also replaces preview-only color state and stale config
                // metadata with the canonical saved theme in one transition.
                self.apply_saved_config();
                self.overlay
                    .theme_builder_save_succeeded(&saved_name, &path, result.changed)
            }
            Err(error) => self.overlay.save_failed(error.to_string()),
        }
    }

    /// Whether a settings reload that touched `shell_integration` should raise
    /// the "applies to new shells" notice. True only on a genuine OFF->ON
    /// transition while a live session exists - silent on startup (no
    /// transition), an ON->ON reload, the ON->OFF reverse toggle, or an OFF->ON
    /// with no running shell to inform. Pure so the gating is exhaustively
    /// unit-tested without standing up an App.
    pub(super) fn should_announce_shell_integration_to_new_shells(
        was_enabled: bool,
        now_enabled: bool,
        has_live_session: bool,
    ) -> bool {
        !was_enabled && now_enabled && has_live_session
    }

    pub(super) fn apply_settings_through_reload_seam(
        &mut self,
        reloaded: Settings,
        source: SettingsApplySource,
    ) {
        // Test-only isolation for every process-global render value this seam
        // republishes. In a test binary the seam runs on a thread that shares
        // that state with every other test, so an unguarded republish is both a
        // race (a parallel reader observes the transient value) and a leak (the
        // value persists for the rest of the binary). The guard is taken at the
        // top of the seam rather than beside the color publish because the
        // stem-darkening gain is republished earlier, through the text-options
        // apply below; a guard placed after that point would snapshot the
        // already-published gain and restore the leak instead of removing it.
        // The reloadable-values helper on the next lines republishes the atlas
        // and shaping switches unconditionally -- before it compares old and
        // new settings -- so the top of the seam is also the only placement
        // that precedes those writes.
        // It restores the prior state when the seam returns, and it is
        // re-entrant, so a test body that already holds it keeps ownership of
        // restoration. Compiled out of the shipping binary: the publishes
        // themselves, and their ordering, are unchanged.
        #[cfg(test)]
        let _render_globals = crate::test_lock::render_globals_lock();
        // A permission prompt is tied to the policy snapshot that produced it.
        // Any live settings apply cancels it before equality checks or model
        // updates, so a stale prompt cannot authorize under changed policy.
        self.cancel_osc52_prompt();
        let mut next_settings = self.settings.clone();
        if !apply_reloadable_values(&mut next_settings, reloaded) {
            return;
        }
        // Capture the prior shell-integration state BEFORE `self.settings` is
        // replaced below, so a genuine OFF->ON toggle can be distinguished from
        // an unchanged reload (the new-shells notice fires only on the
        // transition, never on every reload).
        let shell_integration_was_enabled = self.settings.shell_integration;
        // Capture whether the tab bar is currently shown before the
        // settings swap, so a live `always_show_tab_bar` toggle can recompute the
        // content grid (the bar reserves a row; appearing/disappearing changes
        // the usable height). Nothing else in this reload path touches the tab
        // bar's visibility, so this is the only trigger for that recompute.
        let tab_bar_was_shown = self.should_show_tab_bar();
        // Capture the workspace-rail visibility and side too - a live
        // `workspace_rail` / `tab_bar_placement` change flips the reserved band
        // (columns off a side) without changing the top bar, so it needs the
        // same grid recompute.
        let rail_was_shown = self.should_show_workspace_rail();
        let rail_side_was = self.workspace_rail_side();
        // The full chrome reservation, so a geometry change with unchanged
        // visibility and side (a visible top bar's `tab_bar_height`) reflows too.
        let reserve_was = self.tab_reserve();

        let next_options = self.options_for_settings(&next_settings);
        // A lost device stays untouched: the settings still apply to the
        // model and sessions, and no font, atlas, texture, or pipeline work
        // runs against the lost device.
        let live_gpu = if self.gpu_device_lost {
            None
        } else {
            self.gpu.as_mut()
        };
        let (text_rebuilt, padding_changed) = match live_gpu {
            Some(gpu) => {
                let text_rebuilt = match gpu
                    .apply_text_options(&next_options, next_settings.effective_stem_darken())
                {
                    Ok(changed) => changed,
                    Err(err) => {
                        tracing::warn!(error = %err, "config reload ignored: text options apply failed");
                        // The reload published its switches before the font
                        // load failed; put back the ones still in effect.
                        crate::settings::publish_render_globals(&self.settings);
                        return;
                    }
                };
                let padding_changed = gpu.set_window_padding_px(next_options.window_padding_px);
                (text_rebuilt, padding_changed)
            }
            None => (false, false),
        };

        self.settings = next_settings;
        self.update_settings_applied();
        self.publish_secure_keyboard_wish(self.settings.secure_keyboard_input);
        self.options = next_options;
        // Phase 2 output recording: fan the live `session_replay` state out to
        // every session's recorder so a config-reload / settings-panel toggle
        // takes effect immediately. Off (the default) is a cheap no-op that
        // also frees any buffered frames, so the plain path is unaffected.
        self.sessions
            .set_recording_enabled(self.settings.session_replay);
        self.sessions
            .set_shell_integration_enabled(self.settings.shell_integration);
        self.sessions
            .set_birth_ambiguous_wide(self.settings.ambiguous_width.is_wide());
        // Shell-integration hooks are injected only at spawn time, so enabling
        // the setting mid-session cannot retroactively integrate the shell that
        // is already running - only new tabs/panes pick it up. Surface an honest
        // transient notice on the genuine OFF->ON transition while a shell is
        // live, instead of silently appearing to do nothing.
        if Self::should_announce_shell_integration_to_new_shells(
            shell_integration_was_enabled,
            self.settings.shell_integration,
            !self.sessions.is_empty(),
        ) {
            self.raise_open_notice(
                "Shell integration applies to new shells: open a new tab or split to activate."
                    .to_owned(),
            );
        }
        // WIN-DECOR: apply a live decorations change immediately so the panel
        // toggle takes effect without a restart. `set_decorations` is
        // idempotent (calling it with the current value is a no-op), so this is
        // safe to call unconditionally on every reload. The window always
        // exists before a settings reload can fire.
        if let Some(window) = self.window.as_ref() {
            window.set_decorations(self.settings.window_decorations);
        }
        // OS-THEME: the active theme is the authored `settings.theme` unless an
        // OS dark/light override is active, in which case it wins - so a config
        // reload (which may change the authored theme or the dark/light pair)
        // re-derives the correct active theme rather than clobbering a live OS
        // override back to the authored theme. With `follow_os_theme` off this
        // returns exactly `self.settings.theme`, byte-identical to before.
        // External palette following, when enabled, wins over OS following via
        // last-known-good once a complete palette has been applied.
        self.sync_external_palette_follow(std::time::Instant::now());
        self.theme = self.resolve_active_theme();
        // U4: compute the effective (CVD-adapted) theme once at this change
        // chokepoint and publish IT to every renderer seam below. Off returns
        // the authored theme unchanged (byte-identical plain path); the cache
        // makes an unchanged theme/mode/strength a cheap clone. A later step can
        // route the theme builder's live preview around this compute (via
        // `cvd_theme::effective_theme`) so authoring stays WYSIWYG; that bypass
        // is not wired yet, so a preview is adapted like any other application
        // while a CVD mode is active (off by default).
        self.effective_theme = self.cvd_cache.resolve(
            &self.theme,
            self.settings.cvd_mode,
            self.settings.cvd_strength,
        );
        self.visual = self.settings.visual;
        self.themed_ui_roles = self.settings.themed_ui_roles;
        self.key_bindings = KeyBindings::from_overrides(&self.settings.key_bindings);
        self.prefix_engine = PrefixEngine::from_settings(&self.settings);
        match source {
            SettingsApplySource::ConfigReload => self.overlay.refresh_settings(&self.settings),
            SettingsApplySource::OverlayEdit => self.overlay.apply_settings(&self.settings),
            SettingsApplySource::UnsavedExternal => {
                self.overlay.adopt_unsaved_settings(&self.settings)
            }
            SettingsApplySource::ExternalChrome => self
                .overlay
                .rebase_settings_panel_onto_external(&self.settings),
        }
        // U4: all theme publishes read `effective_theme` (the authored theme
        // after CVD adaptation; identical to it when off), so the renderer sees
        // the adapted colors while `self.theme` keeps the authored one for
        // save/round-trip.
        text::set_default_colors(
            self.effective_theme.foreground,
            self.effective_theme.background,
        );
        text::set_ansi_palette(&self.effective_theme.palette);
        // RV1: republish the minimum-contrast floor so a live `min_contrast`
        // edit takes effect on the next frame (the grid resolve seam reads it
        // per cell). Mirrors the palette republish above; passthrough at 1.0.
        text::set_min_contrast(self.settings.effective_min_contrast());
        // Fan the theme colors, palette, OSC 52 read gate, cursor
        // defaults and scrollback cap over EVERY session, not just the active
        // one through `Deref`. A background tab (or a background workspace's
        // tabs) otherwise answered OSC 4/10/11 with the pre-reload theme, kept a
        // stale cursor default, and carried a model `osc52_read` that could
        // disagree with the app-level answer-time gate. All values are app-global
        // for the reload, so one arena sweep applies the whole model state
        // consistently.
        self.apply_model_state_to_all_sessions();
        if let Some(gpu) = self.gpu.as_mut().filter(|_| !self.gpu_device_lost) {
            gpu.set_theme(self.effective_theme);
            gpu.set_text_gamma(self.settings.text_gamma);
            gpu.set_bloom(bloom_options(&self.settings));
            gpu.set_crt(crt_options(&self.settings));
            // ID3/U5: push the background-image settings. The scrim is computed
            // against `effective_theme` (the same CVD/OS-resolved background the
            // RV1 floor references), so the floor stays valid at any opacity.
            gpu.set_background_image(
                self.settings.effective_background_treatment()
                    == crate::settings::BackgroundTreatment::Image,
                self.settings.background_image.as_deref(),
                self.settings.background_blur_radius,
                self.settings.background_image_scrim,
                self.settings.cell_bg_opacity,
                self.effective_theme,
            );
            // SELECTION-OPACITY: push the independent selection strength so a
            // settings-panel or config change repaints an on-screen selection.
            gpu.set_selection_opacity(self.settings.selection_opacity);
            // COLORED-BG-FLOOR: push the colored-background opacity floor so a
            // settings-panel or config change repaints colored blocks live.
            gpu.set_colored_bg_opacity(self.settings.colored_bg_opacity);
            // TEXT-BRIGHTNESS: push the glyph-foreground lift live.
            gpu.set_text_brightness(self.settings.text_brightness);
        }

        if text_rebuilt || padding_changed {
            let resize = self.gpu.as_ref().and_then(|gpu| {
                let cell = gpu.cell();
                crate::native::lock_recover(&self.terminal)
                    .set_cell_metrics(cell.width, cell.height);
                self.window.as_ref().map(|window| {
                    pending_resize_for_surface(cell, gpu.window_padding(), window.inner_size())
                })
            });
            if let Some(resize) = resize {
                self.apply_grid_resize(resize);
            }
        }

        // If a live change flipped the bar's visibility, its
        // placement (top↔left changes the reserved axis), or the reserved rows
        // or columns themselves (top-bar height), reserve/reclaim the tab chrome
        // now so the content grid matches. No-op when all are unchanged.
        if self.should_show_tab_bar() != tab_bar_was_shown
            || self.should_show_workspace_rail() != rail_was_shown
            || self.workspace_rail_side() != rail_side_was
            || self.tab_reserve() != reserve_was
        {
            self.recompute_grid_for_tab_bar();
        }

        self.last_render_signature = None;
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1);

        self.needs_rebuild = true;
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    /// Record whether this instance holds the primary-instance
    /// lock. Only the primary autosaves and restores the workspace shape; a
    /// second concurrent window stays inert on both.
    pub(in crate::native) fn set_primary_instance(&mut self, primary: bool) {
        self.autosave_is_primary = primary;
    }

    /// Startup ownership of the saved workspace shape. The process window
    /// owns it only when it holds the instance lock AND was launched bare (no
    /// command-line argument). A launch with any argument skips restore, so
    /// its windows never describe the saved layout: letting it autosave would
    /// replace that layout with the argument session's shape on the first
    /// structural change or on quit. Such a process therefore writes no shape
    /// snapshot for its whole lifetime: not the debounced autosave, the cwd
    /// checkpoint, the clean-exit save, nor a profile binding edit, and no
    /// later window inherits ownership because none ever had it. The lock is
    /// still held, so a concurrent bare launch stays secondary as before.
    /// Returns whether this window owns the shape (and may restore it). The
    /// same rule and the same shared persistence path apply on Linux, macOS,
    /// and Windows.
    pub(in crate::native) fn claim_launch_shape_ownership(
        &mut self,
        lock_held: bool,
        bare_launch: bool,
    ) -> bool {
        let owns = lock_held && bare_launch;
        self.set_primary_instance(owns);
        owns
    }

    /// Same-process window merge: when the window being retired (`source`)
    /// owns shape persistence, move that ownership to the surviving window
    /// (`self`), which now holds every merged workspace. Without the transfer
    /// the survivor stays non-primary and neither the debounced autosave nor
    /// the clean-exit save writes anything for the rest of the process.
    ///
    /// The survivor takes the merged arena's current fingerprint as its
    /// baseline and arms one debounced write, so the first save after the
    /// merge captures the merged shape (the survivor's workspaces followed by
    /// the appended ones) rather than waiting for an unrelated mutation or
    /// exit. The source's pending write is dropped: it described a shape that
    /// no longer exists. A non-primary source changes nothing; a primary
    /// survivor keeps its ownership and its ordinary fingerprint check arms the
    /// write for the appended workspaces.
    pub(in crate::native) fn adopt_autosave_ownership_from(
        &mut self,
        source: &mut App,
        now: Instant,
    ) {
        if !source.autosave_is_primary {
            return;
        }
        source.autosave_is_primary = false;
        source.autosave_deadline = None;
        self.autosave_is_primary = true;
        self.autosave_fingerprint = Some(self.sessions.structural_fingerprint());
        self.autosave_deadline = Some(now + SHAPE_AUTOSAVE_DEBOUNCE);
    }

    /// SECONDARY-INSTANCE-NOTICE: a second concurrent window cannot own session
    /// restore or autosave - a live primary holds the instance lock - and that
    /// suppression is otherwise silent, which reads as "restore didn't work"
    /// after relaunching over a still-running (or wedged) first window. When
    /// this instance is secondary and the user expects restore
    /// (`restore_workspaces` on), raise the one-line banner once at startup so
    /// the behavior is legible. Purely a notice: ownership is unchanged. A stale
    /// lock cannot reach here - the advisory instance lock is released the
    /// instant its owner exits or crashes, so a non-primary election always
    /// means a live peer still holds it (the same std lock API on every
    /// platform, so this is platform-agnostic). Keyed on the lock, not on shape
    /// ownership: a lock holder launched with an argument owns no shape either,
    /// but no other window is to blame, so it raises nothing.
    pub(in crate::native) fn notice_secondary_instance_if_suppressed(&mut self, lock_held: bool) {
        if lock_held || !self.settings.restore_workspaces {
            return;
        }
        self.raise_open_notice(SECONDARY_INSTANCE_NOTICE.to_owned());
    }

    /// Apply the current app-global presentation/model state - theme base
    /// colors, palette, cursor defaults, OSC 52 read gate and scrollback cap - to
    /// EVERY session's terminal. Live-created sessions receive this through
    /// [`Self::initialize_session_with`] right after spawn; sessions built by
    /// snapshot restore-on-launch or layout append never pass through that path,
    /// so without this sweep they keep the `DynamicColors::default()` palette and
    /// render every `Color::Default` / `Color::Indexed` surface with the wrong
    /// colors. That is most visible on context menus and overlays, which paint in
    /// the terminal palette (`panel_attrs` etc.): a restored workspace's menu drew
    /// in the default grey while a live workspace's drew in the theme palette, so
    /// the two diverged in one window even though every setting is app-global.
    /// All values here are app-global, so one arena sweep is consistent, and it
    /// is idempotent - re-applying to an already-seeded session is a no-op.
    pub(super) fn apply_model_state_to_all_sessions(&mut self) {
        // ID1: with themed UI roles on, the cursor default comes from the theme
        // `cursor` role; otherwise it stays the foreground (today's behavior). A
        // live OSC 12 override is a separate core mechanism and still wins.
        // Resolved per session below so a profile tab keeps its own theme.
        let osc52_read = self.settings.osc52_read;
        let kitty_named_transports = self.settings.kitty_named_transports;
        let cursor_style = self.settings.cursor_style;
        let cursor_blink = self.settings.cursor_blink.enabled();
        let scrollback_limit = self.settings.scrollback_limit();
        let button_gates = self.button_gates();
        let cvd_mode = self.settings.cvd_mode;
        let cvd_strength = self.settings.cvd_strength;
        let global = self.effective_theme;
        let themed_ui_roles = self.themed_ui_roles;
        let global_ambiguous = self.settings.ambiguous_width;
        let profile_catalog = super::profile_launch::load_profile_catalog();
        for session in self.sessions.iter() {
            // Per-session theme: a profile tab keeps its profile theme (CVD
            // applied on top), so a global settings write does not flatten it to
            // the global theme; a plain tab uses the global effective theme.
            let theme = match session.profile_theme.as_ref() {
                Some(profile) => {
                    crate::native::cvd_theme::effective_theme(profile, cvd_mode, cvd_strength)
                }
                None => global,
            };
            let session_cursor_default = if themed_ui_roles {
                rgb(theme.cursor)
            } else {
                rgb(theme.foreground)
            };
            let base_fg = rgb(theme.foreground);
            let base_bg = rgb(theme.background);
            // C29: OSC 4 replies report the theme palette, not the xterm table.
            let base_palette = theme.palette.map(rgb);
            let profile_width = session.launch_profile.as_deref().and_then(|name| {
                profile_catalog
                    .get(name)
                    .and_then(|profile| profile.appearance.ambiguous_width.as_deref())
            });
            let ambiguous_wide =
                crate::settings::AmbiguousWidth::from_profile(profile_width, global_ambiguous)
                    .is_wide();
            {
                let mut terminal = crate::native::lock_recover(&session.terminal);
                terminal.set_base_colors(base_fg, base_bg, session_cursor_default);
                terminal.set_base_palette(base_palette);
                terminal.set_osc52_read_enabled(osc52_read);
                terminal.set_kitty_named_transports_enabled(kitty_named_transports);
                terminal.set_cursor_defaults(cursor_style, cursor_blink);
                terminal.set_scrollback_limit(scrollback_limit);
                terminal.set_ambiguous_wide(ambiguous_wide);
                button_gates.apply(&mut terminal);
            }
        }
        // Keep the window chrome/GPU theme aligned with the active pane after a
        // sweep: a profile tab presents its theme, a plain tab the global one.
        self.present_active_session_chrome();
    }

    /// Restore on launch. Called once at startup, and
    /// only when this is the primary instance, the launch was a bare `odytty`,
    /// and `restore_workspaces` is on. Rebuilds the saved shape; on a stale
    /// directory it lands that pane at home with ONE compact notice, and on an
    /// unreadable / version-skewed snapshot it starts fresh with a notice.
    /// Never produces a broken or empty window - worst case is the launch
    /// layout that was already on screen.
    pub(in crate::native) fn restore_workspaces_on_launch(&mut self) {
        use crate::native::persistence::{self, LoadOutcome};
        use crate::native::session::RestoreReport;
        match persistence::load_snapshot() {
            LoadOutcome::Loaded(snapshot) => {
                let home = persistence::restore_home_dir();
                let settings = self.settings.clone();
                let grid = self.grid;
                let ctx = self.remote_restore_context();
                let report = self.sessions.restore_from_snapshot_with(
                    &snapshot,
                    home.as_deref(),
                    |set, leaf| {
                        super::profile_launch::spawn_restored_local_leaf(&settings, grid, set, leaf)
                    },
                    |set, identity| ctx.spawn(set, grid, identity),
                );
                if let RestoreReport::Restored {
                    stale_cwd,
                    reattached,
                    reattach_attempted,
                    remote_fallback,
                    ..
                } = report
                {
                    let mut extras: Vec<String> = Vec::new();
                    if reattach_attempted > 0 {
                        // 8h: one compact "N of M sessions reattached" line.
                        extras.push(format!(
                            "{reattached} of {reattach_attempted} sessions reattached"
                        ));
                    }
                    if remote_fallback > 0 {
                        extras.push(format!("{remote_fallback} opened locally"));
                    }
                    if stale_cwd > 0 {
                        extras.push("some panes opened at home".to_owned());
                    }
                    if !extras.is_empty() {
                        self.raise_open_notice(format!(
                            "Restored your layout: {}.",
                            extras.join("; ")
                        ));
                    }
                }
            }
            // First launch or nothing ever saved: start fresh, no notice.
            LoadOutcome::Absent => {}
            // Unreadable or from a newer build: start fresh, one quiet notice.
            LoadOutcome::Skew { .. } | LoadOutcome::Corrupt(_) => {
                self.raise_open_notice(
                    "Couldn't read the saved layout. Starting fresh.".to_owned(),
                );
            }
        }
        // Seed the restored sessions with the current theme palette / cursor
        // defaults / scrollback cap. Restore spawns terminals inside the session
        // arena without routing them through `initialize_session_with`, so
        // without this they would render menus, overlays and terminal content in
        // the `DynamicColors::default()` palette instead of the theme's - a
        // per-workspace presentation divergence in one window. Idempotent for the
        // launch session on the no-restore arms.
        self.apply_model_state_to_all_sessions();
        // Establish the post-restore fingerprint baseline so the restored shape
        // does not itself trigger an immediate redundant autosave.
        self.autosave_fingerprint = Some(self.sessions.structural_fingerprint());
    }

    /// Arm / flush the debounced shape autosave. Runs every
    /// maintenance pass; inert on non-primary instances and when the structure
    /// is unchanged. A structural mutation re-arms the debounce so a burst (e.g.
    /// a split-ratio drag) coalesces into one write when it settles.
    pub(super) fn run_shape_autosave(&mut self, now: Instant) {
        if !self.autosave_is_primary {
            return;
        }
        let fingerprint = self.sessions.structural_fingerprint();
        match self.autosave_fingerprint {
            // Establish the baseline on the first pass without scheduling a write.
            None => self.autosave_fingerprint = Some(fingerprint),
            Some(previous) if previous != fingerprint => {
                self.autosave_fingerprint = Some(fingerprint);
                self.autosave_deadline = Some(now + SHAPE_AUTOSAVE_DEBOUNCE);
            }
            Some(_) => {}
        }
        if let Some(deadline) = self.autosave_deadline
            && now >= deadline
        {
            // A failed write keeps the shape unsaved and retries later instead
            // of looking saved until the next mutation.
            self.autosave_deadline =
                (!self.write_shape_snapshot()).then_some(now + SHAPE_SAVE_RETRY);
        }
        self.run_cwd_checkpoint(now);
    }

    /// Cwd-only crash checkpoint. The structural fingerprint deliberately
    /// ignores cwd so an OSC 7 update never triggers a shape write, which left
    /// a crash restoring the cwd of the last structural save. A cwd change now
    /// arms one checkpoint write after [`CWD_CHECKPOINT_SETTLE`], and never
    /// sooner than [`CWD_CHECKPOINT_MIN_INTERVAL`] after the previous one, so a
    /// burst of cwd reports costs at most one write per interval. A structural
    /// write captures the cwds too and satisfies a pending checkpoint.
    fn run_cwd_checkpoint(&mut self, now: Instant) {
        let fingerprint = self.sessions.cwd_fingerprint();
        let Some(saved) = self.saved_cwd_fingerprint else {
            self.saved_cwd_fingerprint = Some(fingerprint);
            return;
        };
        if fingerprint == saved {
            self.cwd_checkpoint_deadline = None;
            return;
        }
        let deadline = *self.cwd_checkpoint_deadline.get_or_insert_with(|| {
            let settled = now + CWD_CHECKPOINT_SETTLE;
            self.last_cwd_checkpoint.map_or(settled, |last| {
                settled.max(last + CWD_CHECKPOINT_MIN_INTERVAL)
            })
        });
        if now >= deadline {
            self.last_cwd_checkpoint = Some(now);
            if !self.write_shape_snapshot() {
                self.cwd_checkpoint_deadline = Some(now + SHAPE_SAVE_RETRY);
            }
        }
    }

    /// Unconditional shape save on a clean exit (primary only).
    /// Skips an empty window so quitting after closing every tab cannot clobber a
    /// good snapshot with nothing.
    pub(in crate::native) fn save_shape_on_exit(&mut self) {
        if !self.autosave_is_primary || self.sessions.is_empty() {
            return;
        }
        let _ = self.write_shape_snapshot();
    }

    /// Capture the live workspace shape and persist it atomically.
    /// Best-effort: a write error is logged, never fatal. Returns whether the
    /// snapshot was saved; the saved-cwd baseline and the pending cwd
    /// checkpoint are settled only then. Under `cfg(test)` the disk write is
    /// replaced by a counter bump (or an injected failure) so the
    /// debounce-coalescing tests can assert exactly-once behavior without
    /// touching the filesystem.
    pub(super) fn write_shape_snapshot(&mut self) -> bool {
        // Ownership is enforced here, not only by the callers: every path that
        // persists the shared snapshot (autosave, exit, profile binding edits)
        // goes through this writer, and only the primary window owns it.
        if !self.autosave_is_primary {
            return false;
        }
        let cwd_fingerprint = self.sessions.cwd_fingerprint();
        #[cfg(test)]
        let saved = if self.autosave_fail_writes {
            false
        } else {
            self.autosave_saves += 1;
            true
        };
        #[cfg(not(test))]
        let saved = {
            let snapshot = self.sessions.capture_shape();
            match crate::native::persistence::save_snapshot(&snapshot) {
                Ok(()) => true,
                Err(err) => {
                    tracing::warn!("workspace shape autosave failed: {err}");
                    false
                }
            }
        };
        if saved {
            // Every snapshot captures the current cwds, so it also satisfies
            // any pending cwd-only checkpoint.
            self.saved_cwd_fingerprint = Some(cwd_fingerprint);
            self.cwd_checkpoint_deadline = None;
        }
        saved
    }
}
