// SPDX-License-Identifier: GPL-3.0-only
//! Unit tests for the settings panel. Kept as the child `mod tests` of
//! `settings_panel`, so `use super::*` still reaches the module's private
//! items -- this is a pure file move for module-size relief, not a behavior
//! or visibility change.

use super::*;
use crate::settings::{FONT_SIZE_ENV, Settings};
use std::collections::BTreeSet;

// ── Helpers ──────────────────────────────────────────────────────────────

/// Navigate to Level 2 for the section containing `key`, then select that
/// entry. Keeps the rest of the panel state (edits, etc.) intact, so callers
/// can test value changes without re-creating the panel.
fn select_key(panel: &mut SettingsPanel, key: &str) {
    let group = panel
        .all_entries
        .iter()
        .find(|e| e.key == key)
        .expect("known key")
        .group;
    let section_index = SECTIONS
        .iter()
        .position(|s| s.groups.contains(&group))
        .expect("known group in SECTIONS");
    // Only drill in if not already in the right section.
    match &panel.level {
        SettingsLevel::SectionDetail { section_index: si } if *si == section_index => {}
        _ => panel.drill_into_section(section_index),
    }
    let idx = panel
        .entries
        .iter()
        .position(|e| e.key == key)
        .expect("key in section entries");
    panel.set_selection(idx);
}

fn clear_edit_buffer(panel: &mut SettingsPanel) {
    let len = panel
        .editing
        .as_ref()
        .map(|edit| edit.buffer.chars().count())
        .unwrap_or(0);
    for _ in 0..len {
        let _ = panel.handle_input(OverlayInput::Backspace);
    }
}

fn poll_path_picker(panel: &mut SettingsPanel) {
    for _ in 0..50 {
        panel.update_body_height(20);
        panel.update_body_width(80);
        if panel
            .build_visible_rows(80, 20)
            .iter()
            .all(|(line, _)| !line.text.contains("Loading..."))
        {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

// ── Existing tests (updated for two-level model) ─────────────────────────

#[test]
fn descriptions_are_complete_for_every_setting() {
    let settings = Settings::default();
    let entries = settings.setting_info();
    assert!(!entries.is_empty());
    assert!(
        entries
            .iter()
            .all(|entry| !entry.description.trim().is_empty())
    );
}

#[test]
fn every_setting_group_has_one_visible_section_unless_expert_only() {
    let settings = Settings::default();
    let catalog_groups = settings
        .setting_info()
        .into_iter()
        .map(|entry| entry.group)
        .collect::<BTreeSet<_>>();

    assert!(!catalog_groups.is_empty());

    for group in catalog_groups {
        let section_count = SECTIONS
            .iter()
            .filter(|section| section.groups.contains(&group))
            .count();
        assert_eq!(
            section_count, 1,
            "setting group {group:?} should map to exactly one visible section"
        );
    }
}

#[test]
fn tab_and_pane_settings_gather_under_the_layout_section() {
    // The tab, rail, panel, and pane knobs all resolve into the single
    // "Layout" Level-1 section (groups Tabs, Workspace rail, Panel, Panes),
    // so a user hunting any layout setting finds them in one discoverable
    // place instead of scattered across Rendering/Input.
    let settings = Settings::default();
    let entries = settings.setting_info();
    let section_index = SECTIONS
        .iter()
        .position(|s| s.name == "Layout")
        .expect("Layout section present");
    for key in [
        "tab_bar_placement",
        "always_show_tab_bar",
        "tab_rail_width",
        "tab_panel_strength",
        "inactive_pane_dim",
        "pane_prefix",
    ] {
        let group = entries
            .iter()
            .find(|e| e.key == key)
            .unwrap_or_else(|| panic!("known key {key}"))
            .group;
        let resolved = SECTIONS
            .iter()
            .position(|s| s.groups.contains(&group))
            .unwrap_or_else(|| panic!("group {group:?} maps to a section"));
        assert_eq!(
            resolved, section_index,
            "{key} (group {group:?}) must land in the Layout section"
        );
    }
}

#[test]
fn programming_ligatures_is_the_first_reachable_rendering_row() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let rendering = SECTIONS
        .iter()
        .position(|section| section.name == "Rendering")
        .expect("Rendering section");
    panel.drill_into_section(rendering);

    let signature = panel.render_signature();
    assert_eq!(signature.selected, 0);
    let row = signature.entries.first().expect("Rendering settings row");
    assert_eq!(row.key, "ligatures");
    assert_eq!(row.value, "on");
}

#[test]
fn panel_navigation_is_bounded_and_scrolls() {
    let mut panel = SettingsPanel::new(&Settings::default());
    // At Level 1, Down moves section_selected.
    assert_eq!(panel.render_signature().section_selected, 0);
    let _ = panel.handle_input(OverlayInput::Down);
    assert_eq!(panel.render_signature().section_selected, 1);

    // Drill into a section; Level-2 navigation uses selected/scroll.
    panel.drill_into_section(2); // Rendering (many entries)
    // Shrink the window so the compact section overflows
    // its content region (the fixed help footer reserves the rest), keeping
    // End's scroll observable.
    panel.update_body_height(14);
    assert_eq!(panel.render_signature().selected, 0);
    let _ = panel.handle_input(OverlayInput::Down);
    assert_eq!(panel.render_signature().selected, 1);
    let _ = panel.handle_input(OverlayInput::End);
    let end = panel.render_signature();
    assert_eq!(end.selected, end.entries.len() - 1);
    assert!(end.scroll > 0);
    let _ = panel.handle_input(OverlayInput::Home);
    assert_eq!(panel.render_signature().selected, 0);
}

#[test]
fn display_rows_include_current_values_and_help_text() {
    let settings = Settings {
        font_size_px: 18.0,
        ..Settings::default()
    };
    let mut panel = SettingsPanel::new(&settings);
    // Drill into Fonts section to see font_size.
    select_key(&mut panel, "font_size");
    let lines = panel.visible_lines(70, 80);
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let font_size_line = lines
        .iter()
        .find(|line| line.text.contains("Font size:"))
        .expect("font size row present");
    assert!(
        font_size_line.text.contains("[<]  18  [>]"),
        "stepper readout shows the live value: {:?}",
        font_size_line.text
    );
    assert!(text.contains(FONT_SIZE_ENV));
}

#[test]
fn tab_bar_height_arrows_cross_the_auto_boundary() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "tab_bar_height");

    let entry = panel.selected_entry().expect("tab height selected");
    assert_eq!(entry.kind, SettingKind::Number);
    assert_eq!(entry.numeric.expect("stepper spec").step, 1.0);

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Right) else {
        panic!("right from auto applies the minimum manual height");
    };
    assert_eq!(settings.tab_bar_height, TabBarHeight::Manual(1));

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Left) else {
        panic!("left below the minimum returns to auto");
    };
    assert_eq!(settings.tab_bar_height, TabBarHeight::Auto);
}

#[test]
fn tab_bar_height_edit_replaces_auto_and_commits_typed_digits() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "tab_bar_height");
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::Consumed
    );
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some("auto")
    );

    assert_eq!(
        panel.handle_input(OverlayInput::Char('3')),
        SettingsPanelOutcome::Consumed
    );
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some("3"),
        "the first digit replaces the auto sentinel instead of appending to it"
    );

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("Enter commits the typed height");
    };
    assert_eq!(settings.tab_bar_height, TabBarHeight::Manual(3));
    assert!(panel.editing.is_none());

    let mut panel = SettingsPanel::new(&Settings {
        tab_bar_height: TabBarHeight::Manual(3),
        ..Settings::default()
    });
    select_key(&mut panel, "tab_bar_height");
    let _ = panel.handle_input(OverlayInput::Activate);
    for ch in "auto".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("Enter commits the typed auto sentinel");
    };
    assert_eq!(settings.tab_bar_height, TabBarHeight::Auto);
}

#[test]
fn click_to_type_edit_replaces_the_prefilled_value_on_the_first_char() {
    // A numeric readout opens pre-filled with the current value shown as a
    // hint. Re-typing a full value must REPLACE the prefill, not append to
    // it: without the replace-on-first-char arm, "500" typed onto "250"
    // concatenated to "250500" and clamped to the range max (1000).
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "new_output_fade_ms");
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::Consumed
    );
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some("250"),
        "the edit opens holding the current value as a hint"
    );

    for ch in "500".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some("500"),
        "the first digit replaces the prefill; the rest append"
    );

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("Enter commits the typed value");
    };
    assert_eq!(
        settings.new_output_fade_ms, 500.0,
        "the exact typed value applies, not the concatenated clamp"
    );
    assert!(panel.editing.is_none());
}

#[test]
fn click_to_type_edit_backspace_first_clears_the_prefill() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "new_output_fade_ms");
    let _ = panel.handle_input(OverlayInput::Activate);
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some("250")
    );

    // Backspace as the first edit clears the whole prefill (select-all feel),
    // not just the trailing character.
    let _ = panel.handle_input(OverlayInput::Backspace);
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some(""),
        "the first Backspace clears the prefill entirely"
    );

    for ch in "300".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("Enter commits the typed value");
    };
    assert_eq!(settings.new_output_fade_ms, 300.0);
}

#[test]
fn click_to_type_edit_appends_after_the_first_char_replaces() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "new_output_fade_ms");
    let _ = panel.handle_input(OverlayInput::Activate);

    let _ = panel.handle_input(OverlayInput::Char('4'));
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some("4"),
        "the first char replaces the prefill"
    );
    let _ = panel.handle_input(OverlayInput::Char('0'));
    let _ = panel.handle_input(OverlayInput::Char('0'));
    assert_eq!(
        panel.editing.as_ref().map(|edit| edit.buffer.as_str()),
        Some("400"),
        "subsequent chars append normally"
    );
}

#[test]
fn render_signature_changes_on_every_typed_char_while_editing() {
    // Pins Bug B: the overlay repaints only on signature change, so the
    // in-progress edit buffer MUST be part of the signature or the typed
    // echo stays frozen until Enter/Esc.
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "new_output_fade_ms");
    let _ = panel.handle_input(OverlayInput::Activate);

    let opened = panel.render_signature();
    assert_eq!(opened.editing_buffer.as_deref(), Some("250"));

    let _ = panel.handle_input(OverlayInput::Char('5'));
    let after_first = panel.render_signature();
    assert_ne!(
        opened, after_first,
        "the first keystroke changes the signature"
    );
    assert_eq!(after_first.editing_buffer.as_deref(), Some("5"));

    let _ = panel.handle_input(OverlayInput::Char('0'));
    let after_second = panel.render_signature();
    assert_ne!(
        after_first, after_second,
        "each subsequent keystroke changes the signature"
    );

    let _ = panel.handle_input(OverlayInput::Backspace);
    let after_backspace = panel.render_signature();
    assert_ne!(
        after_second, after_backspace,
        "Backspace while editing also changes the signature"
    );
}

#[test]
fn bool_toggle_applies_and_revert_clears_diff() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "synthetic_styles");

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("expected bool toggle to apply");
    };
    assert!(!settings.synthetic_styles);
    assert_eq!(panel.render_signature().changed_count, 1);

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("expected bool revert to apply");
    };
    assert!(settings.synthetic_styles);
    assert_eq!(panel.render_signature().changed_count, 0);
}

#[test]
fn themed_ui_roles_row_is_documented_and_editable() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "themed_ui_roles");
    let lines = panel.visible_lines(80, 80);
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    assert!(text.contains("Themed UI roles: on"));
    assert!(text.contains(crate::settings::THEMED_UI_ROLES_ENV));
    assert!(text.contains("legacy foreground cursor"));

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("expected bool toggle to apply");
    };
    assert!(!settings.themed_ui_roles);
    assert_eq!(panel.render_signature().changed_count, 1);
}

#[test]
fn symbol_fallback_rows_are_documented_and_editable() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "symbol_fallback");
    let lines = panel.visible_lines(96, 80);
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    assert!(text.contains("Symbol fallback: on"));
    assert!(text.contains(crate::settings::SYMBOL_FALLBACK_ENV));
    assert!(text.contains("plain missing-glyph path"));

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("expected bool toggle to apply");
    };
    assert!(!settings.symbol_fallback);
    assert_eq!(panel.render_signature().changed_count, 1);

    // symbol_font is a Path row → opens path picker in the new model.
    select_key(&mut panel, "symbol_font");
    let lines = panel.visible_lines(96, 80);
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Symbol font file: auto"));
    assert!(text.contains(crate::settings::SYMBOL_FONT_ENV));
    assert!(text.contains("bundled symbols face"));

    // Enter opens the path picker (new behaviour; was RowEdit).
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::Consumed
    );
    assert!(
        panel.path_picker.is_some(),
        "path picker opened for symbol_font"
    );
    // Esc cancels without changing the value.
    assert_eq!(
        panel.handle_input(OverlayInput::Close),
        SettingsPanelOutcome::Consumed
    );
    assert!(panel.path_picker.is_none(), "picker closed on Esc");
}

#[test]
fn save_reports_changes_and_success_clears_diff() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "visual");
    let SettingsPanelOutcome::Apply(_) = panel.handle_input(OverlayInput::Right) else {
        panic!("expected enum cycle to apply");
    };

    let SettingsPanelOutcome::Save(changes) = panel.handle_input(OverlayInput::Save) else {
        panic!("expected save request");
    };
    assert_eq!(changes.len(), 1);
    panel.save_succeeded(changes.len());
    let signature = panel.render_signature();
    assert_eq!(signature.changed_count, 0);
    assert!(
        signature
            .message
            .as_deref()
            .is_some_and(|message| message.contains("Saved 1"))
    );
}

#[test]
fn enum_cycle_applies_next_value() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "visual");

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Right) else {
        panic!("expected enum cycle to apply");
    };
    assert_eq!(settings.visual.as_str(), "off");
    assert_eq!(panel.render_signature().changed_count, 1);
}

#[test]
fn theme_enter_opens_theme_picker_in_two_level_model() {
    // In the two-level model, Enter on the theme row opens the theme picker,
    // not a text editor (D-S2L-3 decision).
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "theme");

    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::OpenThemePicker
    );
    // No editing started.
    assert_eq!(panel.render_signature().editing_key, None);
}

#[test]
fn theme_row_left_right_cycle_theme_without_opening_picker() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "theme");

    assert!(matches!(
        panel.handle_input(OverlayInput::Right),
        SettingsPanelOutcome::Apply(_)
    ));
    assert!(matches!(
        panel.handle_input(OverlayInput::Left),
        SettingsPanelOutcome::Apply(_)
    ));
}

#[test]
fn theme_row_b_opens_builder() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "theme");

    assert_eq!(
        panel.handle_input(OverlayInput::Char('b')),
        SettingsPanelOutcome::OpenThemeBuilder
    );
}

#[test]
fn themes_section_has_open_theme_builder_action_entry() {
    // v0.3.1 discoverability: the Themes Level-2 list ends with a selectable
    // "Open Theme Builder" action row that emits OpenThemeBuilder on Enter -
    // no `b` press, no row edit (the Theme Builder was hard to discover).
    let mut panel = SettingsPanel::new(&Settings::default());
    let themes = SECTIONS
        .iter()
        .position(|s| s.name == "Themes")
        .expect("Themes section");
    panel.drill_into_section(themes);

    // The action entry is present and last in the list.
    let action_pos = panel
        .entries
        .iter()
        .position(|e| e.key == THEME_BUILDER_ACTION_KEY)
        .expect("action entry present in Themes");
    assert_eq!(
        action_pos,
        panel.entries.len() - 1,
        "the action row sits at the end of the Themes entries"
    );
    assert_eq!(panel.entries[action_pos].name, "Open Theme Builder");

    // Activating it opens the builder directly.
    panel.set_selection(action_pos);
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::OpenThemeBuilder
    );
}

#[test]
fn theme_builder_action_survives_live_value_sync() {
    // A live settings echo (apply_settings) must not drop the synthetic
    // action row - it has no real value, so a naive value-sync would force a
    // group-filter rebuild that loses it.
    let mut panel = SettingsPanel::new(&Settings::default());
    let themes = SECTIONS
        .iter()
        .position(|s| s.name == "Themes")
        .expect("Themes section");
    panel.drill_into_section(themes);
    assert!(
        panel
            .entries
            .iter()
            .any(|e| e.key == THEME_BUILDER_ACTION_KEY)
    );

    panel.apply_settings(&Settings::default());
    assert!(
        panel
            .entries
            .iter()
            .any(|e| e.key == THEME_BUILDER_ACTION_KEY),
        "the action row survives a live value-sync"
    );
}

#[test]
fn font_family_enter_opens_font_picker() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_family");

    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::OpenFontPicker
    );
}

#[test]
fn font_family_left_right_are_no_op_for_picker() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_family");

    assert_eq!(
        panel.handle_input(OverlayInput::Right),
        SettingsPanelOutcome::Consumed
    );
    assert_eq!(
        panel.handle_input(OverlayInput::Left),
        SettingsPanelOutcome::Consumed
    );
}

#[test]
fn number_entry_uses_parser_clamp() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_size");
    let _ = panel.handle_input(OverlayInput::Activate);
    clear_edit_buffer(&mut panel);
    for ch in "200".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Activate) else {
        panic!("expected number edit to apply");
    };
    assert_eq!(settings.font_size_px, crate::settings::MAX_FONT_SIZE_PX);
}

#[test]
fn number_step_is_clamped_and_does_not_reframe_scroll() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_size");
    panel.update_body_height(18);

    for _ in 0..200 {
        let _ = panel.handle_input(OverlayInput::Right);
    }
    let max = panel
        .entries
        .iter()
        .find(|entry| entry.key == "font_size")
        .expect("font_size entry")
        .value
        .parse::<f32>()
        .unwrap_or(f32::NAN);
    assert_eq!(max, crate::settings::MAX_FONT_SIZE_PX);

    let before_scroll = panel.render_signature().scroll;
    let _ = panel.handle_input(OverlayInput::Right);
    assert_eq!(
        panel.render_signature().scroll,
        before_scroll,
        "scroll should not move when a number is clamped at max"
    );

    for _ in 0..220 {
        let _ = panel.handle_input(OverlayInput::Left);
    }
    let min = panel
        .entries
        .iter()
        .find(|entry| entry.key == "font_size")
        .expect("font_size entry")
        .value
        .parse::<f32>()
        .unwrap_or(f32::NAN);
    assert_eq!(min, crate::settings::MIN_FONT_SIZE_PX);

    let before_scroll = panel.render_signature().scroll;
    let _ = panel.handle_input(OverlayInput::Left);
    assert_eq!(
        panel.render_signature().scroll,
        before_scroll,
        "scroll should stay stable at min clamp"
    );
}

#[test]
fn path_entry_opens_path_picker_and_cancel_is_clean() {
    // Path rows open the inline path picker in the two-level model.
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font");
    // Enter opens picker.
    let outcome = panel.handle_input(OverlayInput::Activate);
    assert_eq!(outcome, SettingsPanelOutcome::Consumed);
    assert!(panel.path_picker.is_some(), "path picker opened");
    assert_eq!(
        panel.render_signature().editing_key,
        None,
        "not in text edit"
    );
    // Esc cancels without a value change.
    let _ = panel.handle_input(OverlayInput::Close);
    assert!(panel.path_picker.is_none(), "picker closed on Esc");
    assert_eq!(
        panel.render_signature().changed_count,
        0,
        "no change after cancel"
    );
}

#[test]
fn path_picker_state_is_render_observable() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("odytty-path-sig-{unique}"));
    fs::create_dir(&dir).expect("create temp dir");
    fs::create_dir(dir.join("child")).expect("create child dir");
    fs::write(dir.join("wall.png"), b"not a real png").expect("write image path");

    let mut panel = SettingsPanel::new(&Settings {
        background_image: Some(dir.clone()),
        ..Settings::default()
    });
    select_key(&mut panel, "background_image");

    let before_open = panel.render_signature();
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::Consumed
    );
    let opened = panel.render_signature();
    assert_ne!(before_open, opened, "opening picker must repaint overlay");
    assert!(
        opened.path_picker.is_some(),
        "picker state participates in render signature"
    );

    poll_path_picker(&mut panel);
    let loaded = panel.render_signature();
    assert!(
        loaded.path_picker.as_ref().is_some_and(|sig| !sig.loading),
        "loaded picker state is observable"
    );

    let _ = panel.handle_input(OverlayInput::Down);
    assert_ne!(
        loaded,
        panel.render_signature(),
        "picker selection changes must repaint overlay"
    );

    fs::remove_dir_all(dir).expect("remove temp dir");
}

#[test]
fn path_picker_pointer_click_activates_picker_entry() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("odytty-path-click-{unique}"));
    fs::create_dir(&dir).expect("create temp dir");
    let image_path = dir.join("wall.png");
    fs::write(&image_path, b"not a real png").expect("write image path");

    let mut panel = SettingsPanel::new(&Settings {
        background_image: Some(dir.clone()),
        ..Settings::default()
    });
    select_key(&mut panel, "background_image");
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::Consumed
    );
    assert!(panel.path_picker.is_some(), "path picker opened");
    poll_path_picker(&mut panel);

    let rows = panel.build_visible_rows(80, 20);
    let image_row = rows
        .iter()
        .enumerate()
        .find_map(|(row, (line, hit))| {
            (line.text.contains("wall.png") && hit.entry_index.is_some()).then_some(row)
        })
        .expect("image file row visible");

    let SettingsPanelOutcome::Apply(settings) = panel.handle_pointer_press(
        80,
        20,
        image_row,
        0,
        crate::native::overlay::PointerButton::Left,
        None,
    ) else {
        panic!("path-picker click should commit the clicked path");
    };
    assert_eq!(
        settings.background_image.as_deref(),
        Some(image_path.as_path())
    );
    assert!(panel.path_picker.is_none(), "picker closes after selection");

    fs::remove_dir_all(dir).expect("remove temp dir");
}

#[test]
fn committing_background_image_also_enables_image_treatment() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "background_image");

    let SettingsPanelOutcome::Apply(settings) =
        panel.commit_value("background_image", "/tmp/wall.jpg")
    else {
        panic!("background image commit should apply");
    };

    assert_eq!(
        settings.background_treatment,
        crate::settings::BackgroundTreatment::Image
    );
    assert_eq!(
        settings.background_image.as_deref(),
        Some(std::path::Path::new("/tmp/wall.jpg"))
    );
    assert!(
        (settings.cell_bg_opacity - 0.85).abs() < 1e-3,
        "new wallpapers get a visible default"
    );
    let treatment = panel
        .render_signature()
        .entries
        .into_iter()
        .find(|entry| entry.key == "background_treatment")
        .expect("background treatment entry present");
    assert_eq!(treatment.value, "image");
}

#[test]
fn background_scrim_auto_steps_to_numeric_override() {
    // Start from the `auto` (None) scrim explicitly - the shipped default is
    // now a fixed 0.5, so this sets auto to exercise the auto→numeric step.
    let settings = Settings {
        background_image_scrim: None,
        ..Settings::default()
    };
    let mut panel = SettingsPanel::new(&settings);
    select_key(&mut panel, "background_image_scrim");

    let SettingsPanelOutcome::Apply(settings) = panel.handle_input(OverlayInput::Right) else {
        panic!("scrim step should apply");
    };

    assert_eq!(settings.background_image_scrim, Some(0.05));
    assert_eq!(
        panel.selected_entry().expect("selected entry").value,
        "0.05"
    );
}

#[test]
fn font_family_failure_surfaces_clear_overlay_message() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_family");
    // font_family is now an Enum-like row that opens the font picker (not
    // RowEdit). Activating it emits OpenFontPicker.
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::OpenFontPicker
    );
    // No message about a failed family name - the picker is the UX.
    // Verify the changed_count is still 0.
    assert_eq!(panel.render_signature().changed_count, 0);
}

#[test]
fn invalid_edit_is_rejected_in_panel() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_size");
    let _ = panel.handle_input(OverlayInput::Activate);
    clear_edit_buffer(&mut panel);
    for ch in "nope".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }

    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::Consumed
    );
    let signature = panel.render_signature();
    assert_eq!(signature.changed_count, 0);
    assert!(
        signature
            .message
            .as_deref()
            .is_some_and(|message| message.contains("valid pixel size"))
    );
}

#[test]
fn slash_enters_search_and_filters_to_matches() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let total = panel.render_signature().entries.len();
    // `/` at Level 1 enters search.
    assert!(panel.handle_input(OverlayInput::Char('/')) == SettingsPanelOutcome::Consumed);
    assert!(panel.is_searching());
    for ch in "cursor".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let sig = panel.render_signature();
    assert!(sig.search_active);
    assert_eq!(sig.query, "cursor");
    assert!(!sig.entries.is_empty() && sig.entries.len() < total);
    // Every result matches the query in its key or its description, and the
    // key match itself is among them.
    assert!(sig.entries.iter().all(|entry| {
        entry.key.contains("cursor") || entry.description.to_lowercase().contains("cursor")
    }));
    assert!(sig.entries.iter().any(|entry| entry.key == "cursor_blink"));
    let text = panel
        .visible_lines(80, 80)
        .iter()
        .map(|line| line.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Search: cursor"));
}

#[test]
fn search_matches_against_description_text() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "legacy".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let sig = panel.render_signature();
    assert!(
        !sig.entries.is_empty(),
        "a description-only match is surfaced"
    );
}

#[test]
fn two_step_escape_clears_then_exits_search() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let total = panel.render_signature().entries.len();
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "font".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    assert!(!panel.render_signature().query.is_empty());
    // First Esc clears query, stays in search.
    let _ = panel.handle_input(OverlayInput::Close);
    let sig = panel.render_signature();
    assert!(sig.search_active);
    assert!(sig.query.is_empty());
    assert_eq!(sig.entries.len(), total);
    // Second Esc exits search entirely.
    let _ = panel.handle_input(OverlayInput::Close);
    let sig = panel.render_signature();
    assert!(!sig.search_active);
    assert_eq!(sig.entries.len(), total);
}

#[test]
fn backspace_trims_query_and_refilters() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "cursor".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let narrowed = panel.render_signature().entries.len();
    let _ = panel.handle_input(OverlayInput::Backspace);
    let sig = panel.render_signature();
    assert_eq!(sig.query, "curso");
    assert!(sig.entries.len() >= narrowed);
}

#[test]
fn no_match_query_shows_notice_and_keeps_overlay() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "zzzznosuchsetting".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let sig = panel.render_signature();
    assert!(sig.search_active);
    assert!(sig.entries.is_empty());
    let text = panel
        .visible_lines(80, 80)
        .iter()
        .map(|line| line.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("No settings match"));
}

#[test]
fn selection_clamps_after_filter_narrows_list() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let _ = panel.handle_input(OverlayInput::End);
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "theme".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let sig = panel.render_signature();
    assert!(sig.selected < sig.entries.len().max(1));
}

#[test]
fn empty_query_signature_matches_unsearched_panel() {
    let baseline = SettingsPanel::new(&Settings::default())
        .render_signature()
        .entries;
    let mut panel = SettingsPanel::new(&Settings::default());
    let _ = panel.handle_input(OverlayInput::Char('/'));
    let entries = panel.render_signature().entries;
    assert_eq!(entries, baseline);
}

#[test]
fn editing_a_filtered_row_exits_search_cleanly() {
    // Enter on a search result drills into that result's section and leaves
    // the search; the result stays the selected row. The row is reached through
    // the search results, with real input, not selected behind the search.
    let mut panel = SettingsPanel::new(&Settings::default());
    let total = panel.render_signature().entries.len();
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "font_size".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    let results = panel.render_signature();
    assert!(results.search_active);
    let position = results
        .entries
        .iter()
        .position(|entry| entry.key == "font_size")
        .expect("the search finds font_size");
    for _ in 0..position {
        let _ = panel.handle_input(OverlayInput::Down);
    }
    assert_eq!(panel.render_signature().selected, position);
    let _ = panel.handle_input(OverlayInput::Activate);

    let sig = panel.render_signature();
    assert!(!sig.search_active, "drill exits search");
    assert!(sig.query.is_empty(), "the query is cleared");
    assert!(
        matches!(sig.level, SettingsLevel::SectionDetail { .. }),
        "a result drills into its section: {:?}",
        sig.level
    );
    assert!(
        sig.entries.len() < total,
        "section-filtered roster is shorter than full list"
    );
    assert_eq!(
        sig.entries.get(sig.selected).map(|entry| entry.key),
        Some("font_size"),
        "the chosen result stays selected"
    );
}

#[test]
fn refresh_preserves_active_search() {
    let mut panel = SettingsPanel::new(&Settings::default());
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "cursor".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    assert!(panel.is_searching());
    let before = panel.render_signature();
    panel.refresh(&Settings::default());
    let sig = panel.render_signature();
    assert!(sig.search_active);
    assert_eq!(sig.query, "cursor");
    assert_eq!(sig.entries, before.entries);
}

#[test]
fn arrowing_to_last_entry_keeps_it_visible() {
    let mut panel = SettingsPanel::new(&Settings::default());
    // Drill into Rendering (many entries) for Level-2 behavior.
    panel.drill_into_section(2);
    let body_height = 24;
    panel.update_body_height(body_height);
    let _ = panel.handle_input(OverlayInput::End);
    let sig = panel.render_signature();
    let last = sig.entries.len() - 1;
    assert_eq!(sig.selected, last, "End navigates to the last entry");

    let body_width = 80;
    let lines = panel.visible_lines(body_width, body_height);
    let selected_key = panel.entries[panel.selected].key;
    let hit_map = panel.visible_hit_map(body_width, body_height);
    assert_eq!(lines.len(), hit_map.len());
    let visible_value = hit_map.iter().enumerate().any(|(row_i, hit)| {
        use crate::native::settings_panel::pointer::RowZone;
        hit.entry_index == Some(last)
            && matches!(hit.zone, RowZone::Value { .. } | RowZone::Stepper { .. })
            && lines[row_i].focused
    });
    assert!(
        visible_value,
        "selected entry '{selected_key}' value/stepper row must be in the rendered window \
         (scroll={}, body_height={body_height})",
        sig.scroll,
    );
}

#[test]
fn setting_value_rows_are_bold_and_headers_are_not() {
    let mut panel = SettingsPanel::new(&Settings::default());
    // Drill into Rendering to get a mix of header + value rows.
    panel.drill_into_section(2);
    let lines = panel.visible_lines(80, 40);
    assert!(
        !lines[0].bold,
        "first line (group header) must not be bold: {:?}",
        lines[0].text
    );
    let has_bold = lines.iter().any(|line| line.bold);
    assert!(has_bold, "no bold rows found in settings panel lines");
    // Compact rows carry no inline help; the focused row's help renders in
    // the fixed footer at the panel bottom and is never bold (only the
    // primary value rows are). The last non-empty body line is a footer
    // help line.
    let footer_help = lines
        .iter()
        .rev()
        .find(|line| !line.text.trim().is_empty())
        .expect("footer help line present");
    assert!(!footer_help.bold, "footer help lines must not be bold");
}

// ── Two-level model trap tests ────────────────────────────────────────────

/// T-level-hitmap: Level-1 section rows use `SectionRow` zone; Level-2
/// setting rows use `Value`/`Stepper`. Hit-map switches correctly with level.
#[test]
fn level_hitmap_switches_on_level_change() {
    use crate::native::settings_panel::pointer::RowZone;
    let panel = SettingsPanel::new(&Settings::default());
    // Level 1: expect SectionRow zones.
    let hits = panel.visible_hit_map(80, 20);
    assert!(
        hits.iter().any(|h| h.zone == RowZone::SectionRow),
        "Level 1 must emit SectionRow zones"
    );
    assert!(
        !hits
            .iter()
            .any(|h| matches!(h.zone, RowZone::Value { .. } | RowZone::Stepper { .. })),
        "Level 1 must not emit Value/Stepper zones"
    );

    // Level 2: expect Value/Stepper zones, no SectionRow.
    let mut panel2 = SettingsPanel::new(&Settings::default());
    panel2.drill_into_section(0); // Themes
    let hits2 = panel2.visible_hit_map(80, 20);
    assert!(
        !hits2.iter().any(|h| h.zone == RowZone::SectionRow),
        "Level 2 must not emit SectionRow zones"
    );
    assert!(
        hits2
            .iter()
            .any(|h| matches!(h.zone, RowZone::Value { .. } | RowZone::Stepper { .. })),
        "Level 2 must emit Value/Stepper zones"
    );
}

/// Level-1 section_scroll and Level-2 scroll are
/// independent; entering Level 2 starts at top; returning to Level 1
/// restores section_scroll.
#[test]
fn scroll_is_independent_per_level() {
    let mut panel = SettingsPanel::new(&Settings::default());
    // Move section_selected so section_scroll might change (navigate down).
    for _ in 0..5 {
        let _ = panel.handle_input(OverlayInput::Down);
    }
    let l1_selected = panel.render_signature().section_selected;

    // Drill into Rendering.
    panel.drill_into_section(2);
    assert_eq!(panel.render_signature().scroll, 0, "Level 2 starts at top");

    // Scroll down at Level 2.
    panel.scroll_lines(3);
    assert_eq!(
        panel.render_signature().scroll,
        3,
        "Level 2 scroll advanced"
    );

    // Back to Level 1 (Esc).
    let _ = panel.handle_input(OverlayInput::Close);
    let sig = panel.render_signature();
    assert_eq!(
        sig.level,
        SettingsLevel::SectionList,
        "Esc at Level 2 returns to Level 1"
    );
    assert_eq!(
        sig.section_selected, l1_selected,
        "Level 1 selection is restored"
    );
}

#[test]
fn section_deep_link_keeps_the_level_one_list_at_the_top() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.update_body_height(40);
    panel.update_body_width(80);

    panel.open_section("Layout");
    assert_eq!(
        panel.active_section_name_for_test(),
        Some("Layout"),
        "deep link still enters the requested section"
    );
    assert_eq!(
        panel.section_selected, 3,
        "back navigation preserves the deep-link target as the selection"
    );
    assert_eq!(
        panel.section_scroll, 0,
        "deep linking must not persist a scrolled Level-1 list"
    );

    let _ = panel.handle_input(OverlayInput::Close);
    let listing = body_text(&panel);
    assert!(
        listing.contains("Themes"),
        "a subsequent generic section list starts at the top: {listing}"
    );
    assert!(
        listing.contains("Layout"),
        "the selected target remains visible in the full section list: {listing}"
    );
}

/// T-editing-clears-on-level-change: Esc at Level 2 while editing clears
/// editing before returning to Level 1.
#[test]
fn editing_is_cleared_on_level_change() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_size");
    let _ = panel.handle_input(OverlayInput::Activate); // opens RowEdit
    assert!(panel.render_signature().editing_key.is_some(), "edit open");
    // Esc cancels the edit (stays at Level 2).
    let _ = panel.handle_input(OverlayInput::Close);
    assert!(
        panel.render_signature().editing_key.is_none(),
        "edit cleared after first Esc"
    );
    // Still at Level 2.
    assert!(
        matches!(
            panel.render_signature().level,
            SettingsLevel::SectionDetail { .. }
        ),
        "still at Level 2 after edit cancel"
    );
    // Second Esc returns to Level 1.
    let _ = panel.handle_input(OverlayInput::Close);
    assert_eq!(
        panel.render_signature().level,
        SettingsLevel::SectionList,
        "second Esc returns to Level 1"
    );
    // Editing must be None at Level 1 too.
    assert!(panel.render_signature().editing_key.is_none());
}

/// T-changed-count-survives: pending edits survive drill-in and back.
#[test]
fn changed_count_survives_level_transitions() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "synthetic_styles");
    let _ = panel.handle_input(OverlayInput::Activate); // toggle bool
    assert_eq!(panel.render_signature().changed_count, 1, "1 edit recorded");

    // Back to Level 1.
    let _ = panel.handle_input(OverlayInput::Close);
    assert_eq!(
        panel.render_signature().changed_count,
        1,
        "edit survives return to Level 1"
    );

    // Drill into another section.
    panel.drill_into_section(4); // Cursor
    assert_eq!(
        panel.render_signature().changed_count,
        1,
        "edit survives drill into another section"
    );

    // Back to Level 1 again.
    let _ = panel.handle_input(OverlayInput::Close);
    assert_eq!(
        panel.render_signature().changed_count,
        1,
        "edit survives multiple level transitions"
    );
}

/// path_picker and pending_close_prompt are mutually
/// exclusive; activating one clears the other.
#[test]
fn two_substates_are_mutually_exclusive() {
    let mut panel = SettingsPanel::new(&Settings::default());
    // Open the dirty-close prompt.
    select_key(&mut panel, "synthetic_styles");
    let _ = panel.handle_input(OverlayInput::Activate); // make it dirty
    let _ = panel.handle_input(OverlayInput::Close); // Esc at Level 2 → Level 1
    let _ = panel.handle_input(OverlayInput::Close); // Esc at Level 1 dirty → prompt
    assert!(
        panel.render_signature().pending_close_prompt,
        "dirty prompt opened"
    );
    // While the prompt is showing, path_picker must not be active.
    assert!(
        panel.path_picker.is_none(),
        "no path_picker while prompt is showing"
    );

    // Cancel the prompt.
    let _ = panel.handle_input(OverlayInput::Char('c'));
    assert!(
        !panel.render_signature().pending_close_prompt,
        "prompt cancelled"
    );

    // Open a path picker.
    select_key(&mut panel, "font");
    let _ = panel.handle_input(OverlayInput::Activate);
    assert!(panel.path_picker.is_some(), "path picker opened");
    // pending_close_prompt must not be active.
    assert!(
        !panel.render_signature().pending_close_prompt,
        "no dirty prompt while path picker is open"
    );
}

/// T-search-vs-level: `/` is inert at Level 2; it only opens search at Level 1.
#[test]
fn slash_is_inert_at_level_two() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.drill_into_section(2); // Rendering
    // `/` at Level 2 must not enter search mode.
    let _ = panel.handle_input(OverlayInput::Char('/'));
    assert!(
        !panel.render_signature().search_active,
        "search must not activate at Level 2"
    );
}

/// T-identity: fresh panel + no edits → Esc emits Close (not consumed);
/// Ctrl+S with no changes shows a "no unsaved" message.
#[test]
fn identity_esc_closes_and_save_nops_when_clean() {
    let mut panel = SettingsPanel::new(&Settings::default());
    // Level 1, clean → Esc should return Close.
    assert_eq!(
        panel.handle_input(OverlayInput::Close),
        SettingsPanelOutcome::Close,
        "Esc at Level 1 clean must emit Close"
    );
    // Ctrl+S with no changes.
    let outcome = panel.handle_input(OverlayInput::Save);
    assert_eq!(
        outcome,
        SettingsPanelOutcome::Consumed,
        "Ctrl+S with no changes must be Consumed"
    );
    let msg = panel.render_signature().message;
    assert!(
        msg.as_deref().is_some_and(|m| m.contains("No unsaved")),
        "no-op save shows a message"
    );
}

/// Dirty-close prompt: Esc at Level 1 with pending edits opens the prompt;
/// S saves-and-closes; D discards-and-closes; C cancels.
#[test]
fn dirty_close_prompt_flow() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "synthetic_styles");
    let _ = panel.handle_input(OverlayInput::Activate); // make dirty
    let _ = panel.handle_input(OverlayInput::Close); // Esc at Level 2 → Level 1
    assert_eq!(panel.render_signature().changed_count, 1);

    // Esc at Level 1 with dirty edits → shows the prompt.
    let outcome = panel.handle_input(OverlayInput::Close);
    assert_eq!(outcome, SettingsPanelOutcome::Consumed);
    assert!(
        panel.render_signature().pending_close_prompt,
        "prompt is showing"
    );

    // C (cancel) clears the prompt and returns to settings.
    let _ = panel.handle_input(OverlayInput::Char('c'));
    assert!(
        !panel.render_signature().pending_close_prompt,
        "prompt dismissed"
    );
    assert_eq!(
        panel.render_signature().changed_count,
        1,
        "edits still present"
    );

    // Re-show the prompt.
    let _ = panel.handle_input(OverlayInput::Close); // Level 1 dirty → prompt
    // D discards and closes.
    let outcome = panel.handle_input(OverlayInput::Char('d'));
    assert_eq!(outcome, SettingsPanelOutcome::DiscardAndClose);
    assert!(!panel.render_signature().pending_close_prompt);

    // Start a new panel after DiscardAndClose, as the App layer does.
    panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "visual");
    let _ = panel.handle_input(OverlayInput::Right); // cycle visual → "ambient"
    let _ = panel.handle_input(OverlayInput::Close); // Level 2 → Level 1
    let _ = panel.handle_input(OverlayInput::Close); // Level 1 dirty → prompt
    assert!(
        panel.render_signature().pending_close_prompt,
        "prompt appeared again"
    );

    // S saves-and-closes.
    let outcome = panel.handle_input(OverlayInput::Char('s'));
    let SettingsPanelOutcome::SaveAndClose(changes) = outcome else {
        panic!("expected SaveAndClose from S key in prompt");
    };
    assert_eq!(changes.len(), 1);
    assert!(!panel.render_signature().pending_close_prompt);
}

/// Level-1 Enter drills into the focused section; Level-2 Esc backs out.
#[test]
fn level1_enter_drills_and_level2_esc_backs_out() {
    let mut panel = SettingsPanel::new(&Settings::default());
    assert_eq!(
        panel.render_signature().level,
        SettingsLevel::SectionList,
        "starts at Level 1"
    );

    // Down to Fonts (index 1), then Enter.
    let _ = panel.handle_input(OverlayInput::Down); // section_selected = 1 (Fonts)
    let _ = panel.handle_input(OverlayInput::Activate);
    assert_eq!(
        panel.render_signature().level,
        SettingsLevel::SectionDetail { section_index: 1 },
        "Enter at Level 1 drills into Fonts"
    );
    // Level 2 shows exactly the catalog's Font-group settings, in catalog
    // order, so a new Font setting appears without editing this test and a
    // missing row fails it.
    assert_eq!(SECTIONS[1].name, "Fonts");
    let font_keys: Vec<&str> = Settings::default()
        .setting_info()
        .into_iter()
        .filter(|entry| entry.group == "Font")
        .map(|entry| entry.key)
        .collect();
    assert!(!font_keys.is_empty(), "the catalog has Font settings");
    let shown: Vec<&str> = panel
        .render_signature()
        .entries
        .iter()
        .map(|entry| entry.key)
        .collect();
    assert_eq!(shown, font_keys, "Level 2 Fonts shows the Font group");

    // Esc at Level 2 → Level 1.
    let outcome = panel.handle_input(OverlayInput::Close);
    assert_eq!(
        outcome,
        SettingsPanelOutcome::Consumed,
        "Esc at Level 2 is Consumed"
    );
    assert_eq!(
        panel.render_signature().level,
        SettingsLevel::SectionList,
        "Esc at Level 2 returns to Level 1"
    );
}

// ── SETTINGS-PANEL-STATE-FIX regression tests ────────────────────────────

/// Entry indices whose Value/Stepper row is currently visible at the active
/// scroll, read from the shared row walker (the same source the pointer
/// hit-map and `selected_in_window` consume).
fn visible_entry_indices(panel: &SettingsPanel, w: usize, h: usize) -> Vec<usize> {
    use crate::native::settings_panel::pointer::RowZone;
    panel
        .build_settings_rows(w, h)
        .into_iter()
        .filter_map(|(_, hit)| match hit.zone {
            RowZone::Value { .. } | RowZone::Stepper { .. } => hit.entry_index,
            _ => None,
        })
        .collect()
}

/// Bug A: selecting (e.g. pressing) a row that is already on-screen must NOT
/// recenter the viewport. The old `visible_slack` reframe yanked the view on
/// any selection below the top third - this is what jumped a slider to the
/// bottom the instant you adjusted it.
#[test]
fn selecting_a_visible_row_does_not_recenter_scroll() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.drill_into_section(2); // Rendering (many entries)
    panel.update_body_width(90);
    panel.update_body_height(28);
    let _ = panel.visible_lines(90, 28);
    let vis = visible_entry_indices(&panel, 90, 28);
    let last_visible = *vis.iter().max().expect("some rows visible at top");
    assert!(
        last_visible >= 1,
        "need a non-top visible row to be meaningful"
    );
    // Pointer press path is `set_selection`; start from the top of scroll.
    panel.scroll = 0;
    panel.set_selection(last_visible);
    assert_eq!(
        panel.scroll, 0,
        "an already-visible row must not move the viewport"
    );
    assert!(
        panel.selected_in_window(28),
        "the selected row stays visible"
    );
}

/// Bug A [follow-lag] trap: arrowing the selection BELOW the visible window
/// must still scroll - minimally - to reveal it (no VIEWPORT-FOLLOW-LAG
/// regression), while arrowing within the window does not scroll.
#[test]
fn offscreen_selection_scrolls_minimally_within_window_does_not() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.drill_into_section(2); // Rendering
    panel.update_body_width(90);
    // A short window whose content region (after the fixed
    // help footer reserves its rows) is smaller than the section's compact
    // row count, so the last entry is genuinely off-screen at the top.
    panel.update_body_height(14);
    let _ = panel.visible_lines(90, 14);

    // Arrow within the visible window: no scroll.
    let vis = visible_entry_indices(&panel, 90, 14);
    let last_visible = *vis.iter().max().expect("rows visible");
    panel.set_selection(last_visible);
    assert_eq!(panel.scroll, 0, "still within window: no scroll");

    // Jump to the end: an off-screen selection must be revealed.
    panel.set_selection(panel.entries.len() - 1);
    assert!(
        panel.scroll > 0,
        "off-screen selection scrolls to reveal it"
    );
    assert!(
        panel.scroll <= panel.selected,
        "scroll never overshoots past selection"
    );
    assert!(panel.selected_in_window(14), "End selection is revealed");
}

/// Bug A end-clamp trap: keyboard steps at the numeric min/max saturate the
/// value exactly and never jump the scroll.
#[test]
fn arrow_steps_saturate_at_min_and_max_without_scroll_jump() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_size");
    panel.update_body_width(90);
    panel.update_body_height(28);
    let _ = panel.visible_lines(90, 28);
    let spec = panel.selected_entry().unwrap().numeric.unwrap();

    // Drive to the minimum.
    for _ in 0..200 {
        let _ = panel.step_or_cycle_selected(-1);
    }
    let at_min = panel
        .selected_entry()
        .unwrap()
        .value
        .parse::<f32>()
        .unwrap();
    assert!((at_min - spec.min).abs() < 1e-3, "value saturates at min");
    let scroll_at_min = panel.scroll;
    let _ = panel.step_or_cycle_selected(-1); // already at the floor
    assert_eq!(panel.scroll, scroll_at_min, "no scroll jump at min");
    let still_min = panel
        .selected_entry()
        .unwrap()
        .value
        .parse::<f32>()
        .unwrap();
    assert!((still_min - spec.min).abs() < 1e-3, "value held at min");

    // Drive to the maximum.
    for _ in 0..400 {
        let _ = panel.step_or_cycle_selected(1);
    }
    let at_max = panel
        .selected_entry()
        .unwrap()
        .value
        .parse::<f32>()
        .unwrap();
    assert!((at_max - spec.max).abs() < 1e-3, "value saturates at max");
    let scroll_at_max = panel.scroll;
    let _ = panel.step_or_cycle_selected(1); // already at the ceiling
    assert_eq!(panel.scroll, scroll_at_max, "no scroll jump at max");
    let still_max = panel
        .selected_entry()
        .unwrap()
        .value
        .parse::<f32>()
        .unwrap();
    assert!((still_max - spec.max).abs() < 1e-3, "value held at max");
}

/// Bug B + Bug C: a live apply (the OverlayEdit round-trip seam) while
/// drilled into a section must PRESERVE the section filter (Bug B) and the
/// current level (Bug C), and must not clobber pending dirty edits. This is
/// the bloom-threshold "multi-line slider row" shape.
#[test]
fn live_apply_preserves_section_filter_level_and_dirty_state() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "bloom_threshold");
    let section_keys: Vec<&'static str> = panel.entries.iter().map(|e| e.key).collect();
    assert!(section_keys.contains(&"bloom_threshold"));
    assert!(
        section_keys.len() < panel.all_entries.len(),
        "section view is a strict subset of all settings"
    );
    let level_before = panel.render_signature().level;
    assert!(matches!(level_before, SettingsLevel::SectionDetail { .. }));

    // Commit a value change in this section (creates a pending dirty edit).
    let entry = panel.selected_entry().unwrap().clone();
    let spec = entry.numeric.unwrap();
    let cur = entry.value.parse::<f32>().unwrap();
    let target = if (cur - spec.min).abs() > spec.step {
        spec.min
    } else {
        spec.max
    };
    let outcome = panel.commit_value(entry.key, &format!("{target:.3}"));
    assert!(
        matches!(outcome, SettingsPanelOutcome::Apply(_)),
        "a real value change applies"
    );
    assert_eq!(panel.render_signature().changed_count, 1, "one dirty edit");

    // Simulate the live-apply round-trip seam. The incoming `settings` is the
    // unedited baseline (as a Save's `Settings::from_env` re-read can differ
    // from the in-panel edit overlay) - pre-fix this triggered the spurious
    // level-resetting refresh().
    panel.apply_settings(&Settings::default());

    // Bug B: still only this section's settings.
    let after: Vec<&'static str> = panel.entries.iter().map(|e| e.key).collect();
    assert_eq!(
        after, section_keys,
        "section filter preserved after live apply"
    );
    // Bug C: level unchanged.
    assert_eq!(
        panel.render_signature().level,
        level_before,
        "drilled-in level preserved after live apply"
    );
    // [dirty-preserve]: the pending edit is not silently discarded.
    assert_eq!(
        panel.render_signature().changed_count,
        1,
        "pending dirty edit preserved across live apply"
    );
}

/// Bug B [search-preserve] trap: a live apply while searching must keep the
/// search filter, not reset to the full list or drop search mode.
#[test]
fn live_apply_preserves_active_search_filter() {
    let mut panel = SettingsPanel::new(&Settings::default());
    // Enter search and type a needle that matches a known subset.
    let _ = panel.handle_input(OverlayInput::Char('/'));
    for ch in "bloom".chars() {
        let _ = panel.handle_input(OverlayInput::Char(ch));
    }
    assert!(panel.render_signature().search_active, "search is active");
    let filtered: Vec<&'static str> = panel.entries.iter().map(|e| e.key).collect();
    assert!(!filtered.is_empty() && filtered.len() < panel.all_entries.len());

    panel.apply_settings(&Settings::default());

    assert!(
        panel.render_signature().search_active,
        "search stays active after live apply"
    );
    let after: Vec<&'static str> = panel.entries.iter().map(|e| e.key).collect();
    assert_eq!(after, filtered, "search filter preserved after live apply");
}

#[test]
fn rebase_onto_external_then_commit_does_not_revert_theme() {
    use crate::theme::Theme;

    let base = Settings {
        theme: Theme::PLAIN,
        ..Settings::default()
    };
    let mut panel = SettingsPanel::new(&base);
    select_key(&mut panel, "font_size");

    // Snapshot nav state before the external theme application.
    let (level_before, section_before) = (panel.level, panel.section_selected);
    assert!(
        matches!(level_before, SettingsLevel::SectionDetail { .. }),
        "precondition: drilled into a section"
    );

    // External theme application reconciles into the panel.
    panel.rebase_onto_external(&Settings {
        theme: Theme::ODYSSEY_NOIR,
        ..Settings::default()
    });

    assert_eq!(panel.level, level_before, "level preserved by rebase");
    assert_eq!(
        panel.section_selected, section_before,
        "section preserved by rebase"
    );
    // font_size should still be selected (re-find by key).
    assert_eq!(
        panel.entries.get(panel.selected).map(|e| e.key),
        Some("font_size"),
        "selected key preserved by rebase"
    );

    // Commit a different setting in the panel; this used to rebuild from a
    // stale theme baseline.
    let SettingsPanelOutcome::Apply(first) = panel.handle_input(OverlayInput::Right) else {
        panic!("font_size step should apply");
    };
    let SettingsPanelOutcome::Apply(second) = panel.handle_input(OverlayInput::Right) else {
        panic!("second font_size step should apply");
    };
    // Both commit rounds must carry the new theme (the bug reverted it).
    assert_eq!(first.theme, Theme::ODYSSEY_NOIR);

    assert_eq!(
        second.theme,
        Theme::ODYSSEY_NOIR,
        "panel commit must not revert the externally-applied theme"
    );
    assert_eq!(
        panel.render_signature().changed_count,
        1,
        "dirty count is font_size only, theme is clean baseline"
    );
    // Nav still intact after the commit too.
    assert_eq!(panel.level, level_before);
}

#[test]
fn rebase_onto_external_preserves_pending_dirty_edit() {
    use crate::theme::Theme;

    let mut panel = SettingsPanel::new(&Settings {
        theme: Theme::PLAIN,
        ..Settings::default()
    });
    select_key(&mut panel, "font_size");
    let SettingsPanelOutcome::Apply(_) = panel.handle_input(OverlayInput::Right) else {
        panic!("font_size step should apply");
    };
    assert_eq!(panel.render_signature().changed_count, 1);

    panel.rebase_onto_external(&Settings {
        theme: Theme::ODYSSEY,
        ..Settings::default()
    });

    assert_eq!(panel.render_signature().changed_count, 1, "edit survived");
    assert_eq!(
        panel.edits.settings().theme,
        Theme::ODYSSEY,
        "theme adopted as clean baseline"
    );
    assert_eq!(
        panel
            .edits
            .changes()
            .iter()
            .map(|c| c.key)
            .collect::<Vec<_>>(),
        vec!["font_size"]
    );
}

// ── ABOUT: in-app About view ─────────────────────────────────────────────

/// Build an `AboutInfo` with a fixed synthetic adapter for deterministic
/// assertions (the real adapter varies by host).
fn test_about() -> AboutInfo {
    AboutInfo {
        name: "OdyTTY",
        version: "9.9.9",
        license: "GPL-3.0-only",
        git_sha: "abc1234",
        build_date: "2026-06-27",
        target: "x86_64-unknown-linux-gnu",
        rustc_version: "1.96.0 (test)",
        display_server: "Wayland",
        adapter: Some(crate::native::gpu::AdapterDiagnostics {
            name: "Test GPU".to_owned(),
            backend: "Vulkan".to_owned(),
            device_type: "DiscreteGpu".to_owned(),
            driver: "TestDriver".to_owned(),
            driver_info: "1.2.3".to_owned(),
        }),
    }
}

fn body_text(panel: &SettingsPanel) -> String {
    panel
        .build_visible_rows(80, 40)
        .into_iter()
        .map(|(line, _)| line.text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn about_row_is_the_last_section_row_and_drills_into_about() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.update_body_height(40);
    panel.update_body_width(80);

    // The Level-1 list shows an "About" row past the real sections.
    let listing = body_text(&panel);
    assert!(
        listing.contains("About"),
        "section list shows an About row: {listing}"
    );

    // Selecting the last row (End) and activating drills into About.
    panel.set_about(test_about());
    let _ = panel.handle_input(OverlayInput::End);
    assert_eq!(panel.section_selected, SECTIONS.len(), "About row focused");
    let _ = panel.handle_input(OverlayInput::Activate);
    assert!(
        matches!(panel.level, SettingsLevel::About),
        "activating the About row enters the About level"
    );
}

/// The synthetic About row stays selected and reachable through every clamp a
/// live apply, a refresh or a one-row window runs.
#[test]
fn about_row_survives_clamps_a_live_apply_and_a_one_row_window() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.update_body_height(40);
    panel.update_body_width(80);
    panel.set_about(test_about());
    let _ = panel.handle_input(OverlayInput::End);
    assert_eq!(panel.section_selected, SECTIONS.len());

    panel.clamp();
    panel.apply_settings(&Settings::default());
    assert_eq!(panel.section_selected, SECTIONS.len(), "clamp and apply");

    panel.update_body_height(1);
    panel.clamp();
    assert_eq!(panel.section_selected, SECTIONS.len(), "a one-row window");
    let body = body_text(&panel);
    assert!(
        body.contains("About"),
        "the About row is the visible row: {body}"
    );
}

/// Clearing the image is not choosing one: it must not switch the treatment to
/// `image` or move the visibility, and a typed bad visibility leaves the
/// pending edits untouched.
#[test]
fn clearing_the_background_image_changes_neither_treatment_nor_visibility() {
    let defaults = Settings::default();
    let mut panel = SettingsPanel::new(&defaults);
    select_key(&mut panel, "background_image");
    let outcome = panel.commit_value("background_image", "none");
    let settings = match outcome {
        SettingsPanelOutcome::Apply(settings) => settings,
        other => panic!("clearing the image applies: {other:?}"),
    };
    assert_eq!(settings.background_image, None);
    assert_eq!(settings.background_treatment, defaults.background_treatment);
    assert_eq!(settings.cell_bg_opacity, defaults.cell_bg_opacity);

    let before = panel.edits.settings().clone();
    select_key(&mut panel, "cell_bg_opacity");
    for garbage in ["abc", "", "50%", "NaN", "2"] {
        let outcome = panel.commit_value("cell_bg_opacity", garbage);
        assert!(
            matches!(outcome, SettingsPanelOutcome::Consumed),
            "{garbage:?} is refused"
        );
        assert_eq!(
            panel.edits.settings(),
            &before,
            "{garbage:?} changed nothing"
        );
    }
}

#[test]
fn about_view_shows_version_build_and_gpu_lines() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.update_body_height(40);
    panel.update_body_width(80);
    panel.set_about(test_about());
    panel.drill_into_section(SECTIONS.len()); // enter About

    let body = body_text(&panel);
    assert!(body.contains("OdyTTY 9.9.9"), "version line: {body}");
    assert!(body.contains("abc1234"), "commit line present");
    assert!(body.contains("Test GPU"), "gpu name present");
    assert!(body.contains("Vulkan"), "backend present");
    // The three project links and the Copy row are actionable rows.
    assert!(body.contains("Homepage"), "homepage link present");
    assert!(body.contains("Copy diagnostics"), "copy row present");
}

#[test]
fn about_diagnostics_block_has_facts_but_no_home_paths() {
    let about = test_about();
    let block = about.diagnostics_block();
    assert!(block.contains("OdyTTY 9.9.9"));
    assert!(block.contains("x86_64-unknown-linux-gnu"));
    assert!(block.contains("Test GPU"));
    assert!(block.contains("Wayland"));
    // Privacy: the copy blob must not carry filesystem/home paths.
    assert!(
        !block.contains("/home/") && !block.contains("$HOME"),
        "diagnostics block must not leak home paths: {block}"
    );
}

#[test]
fn about_copy_row_emits_copy_outcome_with_diagnostics() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.set_about(test_about());
    panel.drill_into_section(SECTIONS.len());
    // Focus the Copy row (last actionable row) and activate.
    let _ = panel.handle_input(OverlayInput::End);
    let outcome = panel.handle_input(OverlayInput::Activate);
    match outcome {
        SettingsPanelOutcome::CopyToClipboard(text) => {
            assert!(text.contains("OdyTTY 9.9.9"), "copies diagnostics: {text}");
        }
        other => panic!("expected CopyToClipboard, got {other:?}"),
    }
}

#[test]
fn about_link_row_emits_open_url_outcome() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.set_about(test_about());
    panel.drill_into_section(SECTIONS.len());
    // First actionable row is the first project link.
    let _ = panel.handle_input(OverlayInput::Home);
    let outcome = panel.handle_input(OverlayInput::Activate);
    match outcome {
        SettingsPanelOutcome::OpenUrl(url) => {
            assert_eq!(url, ABOUT_LINKS[0].url, "opens the first project link");
        }
        other => panic!("expected OpenUrl, got {other:?}"),
    }
}

#[test]
fn external_palette_status_row_syncs_from_live_follower() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "external_palette_status");
    assert_eq!(
        panel.displayed_value_for_test("external_palette_status"),
        Some("off".to_owned())
    );
    panel.sync_external_palette_status("applied");
    assert_eq!(
        panel.displayed_value_for_test("external_palette_status"),
        Some("applied".to_owned())
    );
    panel.sync_external_palette_status("error: palette file missing: /nope");
    let value = panel
        .displayed_value_for_test("external_palette_status")
        .expect("status");
    assert!(value.starts_with("error:"));
}

#[test]
fn about_esc_returns_to_section_list() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.set_about(test_about());
    panel.drill_into_section(SECTIONS.len());
    assert!(matches!(panel.level, SettingsLevel::About));
    let _ = panel.handle_input(OverlayInput::Close);
    assert!(
        matches!(panel.level, SettingsLevel::SectionList),
        "Esc from About returns to the section list"
    );
}

#[test]
fn visibility_rejects_invalid_text_without_pending_changes() {
    for value in ["abc", "", "50%", "NaN", "inf", "-0.1", "1.1"] {
        let mut panel = SettingsPanel::new(&Settings::default());
        let before = panel.edits.settings().clone();
        assert_eq!(
            panel.commit_value("cell_bg_opacity", value),
            SettingsPanelOutcome::Consumed,
            "{value:?}"
        );
        assert_eq!(panel.edits.settings(), &before, "{value:?}");
        assert_eq!(panel.edits.changed_count(), 0);
        assert!(panel.message.as_deref().unwrap().contains("0"));
    }
}

#[test]
fn background_disable_aliases_do_not_enable_image_treatment() {
    for value in ["off", "false", "NONE", ""] {
        let settings = Settings {
            background_treatment: crate::settings::BackgroundTreatment::Off,
            ..Settings::default()
        };
        let mut panel = SettingsPanel::new(&settings);
        let SettingsPanelOutcome::Apply(applied) = panel.commit_value("background_image", value)
        else {
            panic!("disable should apply");
        };
        assert!(applied.background_image.is_none());
        assert_eq!(applied.background_treatment, settings.background_treatment);
        assert_eq!(applied.cell_bg_opacity, settings.cell_bg_opacity);
        assert_eq!(panel.edits.changed_count(), 1);
    }
}

#[test]
fn about_selection_survives_live_apply_and_one_row_scroll() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.update_body_height(1);
    panel.handle_input(OverlayInput::End);
    assert_eq!(panel.section_selected, SECTIONS.len());
    assert_eq!(panel.section_scroll, SECTIONS.len());
    panel.apply_settings(&Settings::default());
    assert_eq!(panel.section_selected, SECTIONS.len());
    assert_eq!(panel.section_scroll, SECTIONS.len());
}

#[test]
fn search_arrows_leave_settings_and_query_unchanged() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.handle_input(OverlayInput::Char('/'));
    for ch in "font_size".chars() {
        panel.handle_input(OverlayInput::Char(ch));
    }
    let before = panel.render_signature();
    for input in [OverlayInput::Left, OverlayInput::Right] {
        assert_eq!(panel.handle_input(input), SettingsPanelOutcome::Consumed);
        assert_eq!(panel.render_signature(), before);
    }
}

#[test]
fn reload_preserves_pending_settings_navigation_and_text_edit() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "font_size");
    panel.handle_input(OverlayInput::Right);
    let pending = panel.edits.changes();
    panel.handle_input(OverlayInput::Activate);
    panel.handle_input(OverlayInput::Char('2'));
    let before = panel.render_signature();
    let reloaded = Settings {
        window_opacity: 55.0,
        ..Settings::default()
    };
    panel.refresh(&reloaded);
    let after = panel.render_signature();
    assert_eq!(panel.edits.changes(), pending);
    assert_eq!(after.level, before.level);
    assert_eq!(after.editing_key, before.editing_key);
    assert_eq!(after.editing_buffer, before.editing_buffer);
    assert_eq!(panel.edits.settings().window_opacity, 55.0);
}

#[test]
fn reload_keeps_conflicting_pending_value_and_accepts_external_baseline() {
    let base = Settings::default();
    let mut panel = SettingsPanel::new(&base);
    panel.commit_value("font_size", "24");
    let reloaded = Settings {
        font_size_px: 30.0,
        ..base
    };
    panel.refresh(&reloaded);
    assert_eq!(panel.edits.settings().font_size_px, 24.0);
    assert_eq!(panel.edits.changed_count(), 1);
    panel.commit_value("font_size", "30");
    assert_eq!(panel.edits.changed_count(), 0);
}

#[test]
fn reload_keeps_settings_close_choices_visible() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "synthetic_styles");
    panel.handle_input(OverlayInput::Activate);
    panel.handle_input(OverlayInput::Close);
    panel.handle_input(OverlayInput::Close);
    assert!(panel.pending_close_prompt);
    panel.refresh(&Settings::default());
    let rendered = panel
        .visible_lines(80, 30)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");
    for choice in ["[S] Save", "[D] Discard", "[C] Cancel"] {
        assert!(rendered.contains(choice), "{rendered}");
    }
    panel.handle_input(OverlayInput::Char('c'));
    assert!(!panel.pending_close_prompt);
}

#[test]
fn query_backspace_removes_one_terminal_owner() {
    for owner in [
        "e\u{301}",
        "\u{1f469}\u{200d}\u{1f4bb}",
        "\u{1f1fa}\u{1f1f8}",
        "\u{915}\u{94d}\u{937}\u{93f}",
        "\u{0e01}\u{0e49}",
    ] {
        let mut field = SettingsPanel::new(&Settings::default());
        field.search_active = true;
        for ch in format!("x{owner}").chars() {
            field.handle_input(OverlayInput::Char(ch));
        }
        assert_eq!(field.query, format!("x{owner}"));
        field.handle_input(OverlayInput::Backspace);
        assert_eq!(field.query, "x", "{owner:?}");
        field.handle_input(OverlayInput::Backspace);
        assert_eq!(field.query, "");
        field.handle_input(OverlayInput::Backspace);
        assert_eq!(field.query, "");
    }
}

#[test]
fn form_values_backspace_removes_whole_owners() {
    for owner in [
        "e\u{301}",
        "\u{1f469}\u{200d}\u{1f4bb}",
        "\u{1f1fa}\u{1f1f8}",
        "\u{915}\u{94d}\u{937}",
        "\u{e01}\u{e33}",
    ] {
        let mut panel = SettingsPanel::new(&Settings::default());
        select_key(&mut panel, "new_output_fade_ms");
        panel.handle_input(OverlayInput::Activate);
        for ch in format!("x{owner}").chars() {
            panel.handle_input(OverlayInput::Char(ch));
        }
        let before = panel.render_signature();
        panel.handle_input(OverlayInput::Backspace);
        assert_eq!(
            panel.render_signature().editing_buffer.as_deref(),
            Some("x"),
            "{owner:?}"
        );
        assert_ne!(panel.render_signature(), before);
        for _ in 0..2 {
            panel.handle_input(OverlayInput::Backspace);
        }
        assert_eq!(panel.render_signature().editing_buffer.as_deref(), Some(""));
    }
}

/// The dirty-close prompt adds every row, its fixed lines included, only while
/// the body has room: a one-row body shows one row.
#[test]
fn the_close_prompt_never_exceeds_a_short_body() {
    let mut panel = SettingsPanel::new(&Settings::default());
    select_key(&mut panel, "synthetic_styles");
    panel.handle_input(OverlayInput::Activate);
    panel.handle_input(OverlayInput::Close);
    panel.handle_input(OverlayInput::Close);
    assert!(panel.pending_close_prompt);
    for height in 0..=8usize {
        let rows = panel.visible_lines(80, height);
        let hits = panel.visible_hit_map(80, height);
        assert!(rows.len() <= height, "height {height}: {} rows", rows.len());
        assert_eq!(rows.len(), hits.len(), "height {height}");
        assert_eq!(rows.len(), height.min(5), "height {height}");
    }
}

/// The wheel in the About view scrolls the About rows, not the length of an
/// unrelated entry list, so a short panel can reach the Copy diagnostics row.
#[test]
fn the_about_wheel_is_bounded_by_the_about_rows() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.update_body_height(3);
    panel.update_body_width(80);
    panel.set_about(test_about());
    let _ = panel.handle_input(OverlayInput::End);
    let _ = panel.handle_input(OverlayInput::Activate);
    assert!(matches!(panel.level, SettingsLevel::About));

    let rows = panel.about_rows(80).len();
    // An entry list shorter than the About view must not cap the scroll, and
    // an empty one must not pin it at the top.
    for entries in [0usize, 2] {
        panel.entries.truncate(entries);
        panel.scroll = 0;
        panel.scroll_lines(1);
        assert_eq!(panel.scroll, 1, "{entries} entries: one step scrolls");
        let mut reached_copy = false;
        for _ in 0..rows {
            if panel
                .visible_lines(80, 3)
                .iter()
                .any(|line| line.text.contains("Copy diagnostics"))
            {
                reached_copy = true;
                break;
            }
            panel.scroll_lines(1);
        }
        assert!(reached_copy, "{entries} entries: the Copy row is reachable");
    }
    panel.scroll_lines(10_000);
    assert_eq!(panel.scroll, rows - 1, "the scroll stops at the last row");
}

// ── Updates section ──────────────────────────────────────────────────────

fn view(newer: Option<crate::update::version::Version>) -> UpdatePanelView {
    UpdatePanelView {
        compiled: true,
        checking: false,
        status: "Automatic checks are off".to_owned(),
        newer,
        step: "Update the way you installed OdyTTY. The install guide lists the steps for each method."
            .to_owned(),
        env_note: None,
    }
}

fn updates_panel() -> SettingsPanel {
    let mut panel = SettingsPanel::new(&Settings::default());
    // Explicit, so the rows are the same whether or not the client is built in.
    panel.set_update_view(view(None));
    panel.open_section("Updates");
    panel
}

fn entry_keys(panel: &SettingsPanel) -> Vec<&'static str> {
    panel.entries.iter().map(|entry| entry.key).collect()
}

#[test]
fn the_updates_section_holds_the_setting_then_the_actions_in_order() {
    let mut panel = updates_panel();
    assert_eq!(
        entry_keys(&panel),
        [
            "update_checks_enabled",
            UPDATE_CHECK_KEY,
            UPDATE_STATUS_KEY,
            UPDATE_STEP_KEY,
            UPDATE_GUIDE_KEY,
        ]
    );
    assert!(panel.set_update_view(view(Some(crate::update::version::Version::new(1, 2, 3)))));
    assert_eq!(
        entry_keys(&panel),
        [
            "update_checks_enabled",
            UPDATE_CHECK_KEY,
            UPDATE_STATUS_KEY,
            UPDATE_VIEW_KEY,
            UPDATE_SKIP_KEY,
            UPDATE_STEP_KEY,
            UPDATE_GUIDE_KEY,
        ]
    );
    assert!(!panel.set_update_view(view(Some(crate::update::version::Version::new(1, 2, 3)))));
}

#[test]
fn a_view_change_keeps_the_focused_row_by_name() {
    let mut panel = updates_panel();
    panel.set_update_view(view(Some(crate::update::version::Version::new(1, 2, 3))));
    let at = panel
        .entries
        .iter()
        .position(|entry| entry.key == UPDATE_GUIDE_KEY)
        .expect("guide row");
    panel.set_selection(at);
    // The newer release goes away: two rows disappear above the focus.
    panel.set_update_view(view(None));
    assert_eq!(panel.entries[panel.selected].key, UPDATE_GUIDE_KEY);
}

#[test]
fn the_action_rows_emit_their_actions_by_keyboard_and_pointer_paths() {
    let mut panel = updates_panel();
    panel.set_update_view(view(Some(crate::update::version::Version::new(1, 2, 3))));
    for (key, action) in [
        (UPDATE_CHECK_KEY, UpdateAction::CheckNow),
        (UPDATE_VIEW_KEY, UpdateAction::ViewRelease),
        (UPDATE_SKIP_KEY, UpdateAction::SkipVersion),
        (UPDATE_GUIDE_KEY, UpdateAction::InstallGuide),
    ] {
        let at = panel
            .entries
            .iter()
            .position(|entry| entry.key == key)
            .expect("row");
        panel.set_selection(at);
        assert_eq!(
            panel.handle_input(OverlayInput::Activate),
            SettingsPanelOutcome::UpdateAction(action),
            "{key}"
        );
    }
    // The read-only rows do nothing.
    for key in [UPDATE_STATUS_KEY, UPDATE_STEP_KEY] {
        let at = panel
            .entries
            .iter()
            .position(|entry| entry.key == key)
            .expect("row");
        panel.set_selection(at);
        assert_eq!(
            panel.handle_input(OverlayInput::Activate),
            SettingsPanelOutcome::Consumed,
            "{key}"
        );
    }
}

#[test]
fn check_for_updates_is_refused_while_a_check_runs() {
    let mut panel = updates_panel();
    let mut checking = view(None);
    checking.checking = true;
    panel.set_update_view(checking);
    let at = panel
        .entries
        .iter()
        .position(|entry| entry.key == UPDATE_CHECK_KEY)
        .expect("row");
    panel.set_selection(at);
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::Consumed
    );
    assert_eq!(panel.entries[at].value, "Checking...");
}

#[test]
fn synthetic_update_rows_never_force_a_full_value_rebuild() {
    let mut panel = updates_panel();
    panel.set_update_view(view(Some(crate::update::version::Version::new(1, 2, 3))));
    assert!(
        !panel.sync_all_entry_values_in_place(),
        "an unknown key would trigger a full setting_info rebuild on every echo"
    );
}

#[test]
fn without_the_client_the_section_is_one_read_only_line() {
    let mut panel = updates_panel();
    let mut off = view(None);
    off.compiled = false;
    off.status = "Update checks are not available in this build".to_owned();
    panel.set_update_view(off);
    assert_eq!(entry_keys(&panel), [UPDATE_STATUS_KEY]);
    assert_eq!(
        panel.entries[0].value,
        "Update checks are not available in this build"
    );
}

#[test]
fn rows_and_footer_read_at_forty_and_eighty_columns() {
    for width in [40, 80] {
        let mut panel = updates_panel();
        panel.set_update_view(view(Some(crate::update::version::Version::new(1, 2, 3))));
        let lines = panel.visible_lines(width, 18);
        assert!(
            lines
                .iter()
                .all(|line| line.text.chars().count() <= width + 2),
            "{width}: a row is wider than the panel"
        );
        let text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for name in [
            "Automatic update checks",
            "Check for updates",
            "Install guide",
        ] {
            assert!(text.contains(name), "{width}: {name} missing:\n{text}");
        }
        for line in &lines {
            for name in ["Check for updates", "Install guide"] {
                if line.text.contains(name) {
                    assert!(
                        name.chars().count() <= 30,
                        "labels stay readable at 40 columns"
                    );
                }
            }
        }
    }
}

#[test]
fn the_footer_carries_the_live_status_the_environment_note_and_the_step() {
    let mut panel = updates_panel();
    let mut shown = view(None);
    shown.status = "OdyTTY 1.2.3 is available".to_owned();
    shown.env_note = Some(
        "Automatic checks are on because ODYTTY_UPDATE_CHECKS_ENABLED=on is set. Unset it to turn them off."
            .to_owned(),
    );
    panel.set_update_view(shown);
    let status = panel
        .entries
        .iter()
        .position(|entry| entry.key == UPDATE_STATUS_KEY)
        .expect("status");
    panel.set_selection(status);
    let detail = panel.detail_for(&panel.entries[status].clone());
    assert!(detail.contains("OdyTTY 1.2.3 is available"));
    assert!(detail.contains("ODYTTY_UPDATE_CHECKS_ENABLED=on is set"));
    let setting = panel
        .entries
        .iter()
        .position(|entry| entry.key == "update_checks_enabled")
        .expect("setting");
    let detail = panel.detail_for(&panel.entries[setting].clone());
    assert!(detail.starts_with("Automatic checks are on because"));
    assert!(detail.contains("api.github.com"));
}

#[test]
fn about_gains_a_check_button_after_the_links_and_the_copy_row_moves_down() {
    assert_eq!(ABOUT_CHECK_ROW, ABOUT_LINKS.len());
    assert_eq!(ABOUT_COPY_ROW, ABOUT_LINKS.len() + 1);
    assert_eq!(ABOUT_ACTION_ROWS, ABOUT_LINKS.len() + 2);
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.set_about(test_about());
    panel.set_update_view(view(None));
    panel.drill_into_section(SECTIONS.len());
    panel.selected = ABOUT_CHECK_ROW;
    assert_eq!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::UpdateAction(UpdateAction::CheckNow)
    );
    panel.selected = ABOUT_COPY_ROW;
    assert!(matches!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::CopyToClipboard(_)
    ));
    let text = panel
        .visible_lines(80, 40)
        .iter()
        .map(|line| line.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Updates: Automatic checks are off"), "{text}");
    assert!(text.contains("[ Check for updates ]"), "{text}");
}

#[test]
fn every_synthetic_update_text_is_free_of_dashes() {
    let all = update_rows(&view(Some(crate::update::version::Version::new(1, 2, 3))));
    for row in all {
        assert!(!row.description.contains('\u{2014}'), "{}", row.key);
        assert!(!row.name.contains('\u{2014}'));
        assert!(row.name.chars().count() <= 30, "{}", row.name);
    }
}

#[test]
fn about_without_update_client_has_no_invisible_keyboard_row() {
    let mut panel = SettingsPanel::new(&Settings::default());
    panel.set_about(test_about());
    let mut shown = view(None);
    shown.compiled = false;
    panel.set_update_view(shown);
    panel.drill_into_section(SECTIONS.len());
    panel.handle_input(OverlayInput::End);
    assert_eq!(panel.selected, ABOUT_LINKS.len());
    assert!(matches!(
        panel.handle_input(OverlayInput::Activate),
        SettingsPanelOutcome::CopyToClipboard(_)
    ));
}
