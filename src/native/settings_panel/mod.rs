// SPDX-License-Identifier: GPL-3.0-only
use crate::settings::{
    DEFAULT_CELL_BG_OPACITY, MAX_TAB_BAR_ROWS, MIN_TAB_BAR_ROWS, SettingEdit, SettingInfo,
    SettingKind, Settings, SettingsEditOverlay, TabBarHeight,
};

use super::about::{ABOUT_LINKS, AboutInfo};
use super::overlay::OverlayInput;
use crate::update::view::{PanelView as UpdatePanelView, UpdateAction};

mod coordination;
mod editing;
mod input;
mod navigation;
mod path_picker;
mod pointer;
mod rendering;
mod sections;

use path_picker::{PathPickerOutcome, PathPickerSignature, PathPickerState, resolve_start_dir};
use rendering::{edit_options, matches_query, setting_detail, settings_detail_footer_reserve};
pub(in crate::native) use rendering::{ellipsize, wrap_words};
use sections::SECTIONS;

/// Count of actionable rows in the About view: one per project link, the
/// Check-for-updates row, and the Copy-diagnostics row. `selected` indexes
/// these while at `SettingsLevel::About`.
#[cfg(test)]
const ABOUT_ACTION_ROWS: usize = ABOUT_LINKS.len() + 2;
/// The index of the Check-for-updates action row (after the project links).
const ABOUT_CHECK_ROW: usize = ABOUT_LINKS.len();
/// The index of the Copy-diagnostics action row (last actionable row).
#[cfg(test)]
const ABOUT_COPY_ROW: usize = ABOUT_LINKS.len() + 1;

/// Synthetic entry key for the "Open Theme Builder" action row injected at the
/// end of the Themes section's Level-2 list (v0.3.1 discoverability). It is not
/// a real setting: it carries no value, is excluded from live value-sync, and on
/// Activate emits [`SettingsPanelOutcome::OpenThemeBuilder`]. The sentinel key
/// must not collide with any real setting key.
const THEME_BUILDER_ACTION_KEY: &str = "__action_open_theme_builder";
const PROFILE_MANAGER_ACTION_KEY: &str = "__action_open_profile_manager";

/// Synthetic rows of the Updates section. Like the action rows above they are
/// not real settings: they carry no stored value and are excluded from the
/// live value-sync. Their text comes from the [`UpdatePanelView`] the
/// application last pushed.
const UPDATE_CHECK_KEY: &str = "__action_update_check";
const UPDATE_STATUS_KEY: &str = "__info_update_status";
const UPDATE_VIEW_KEY: &str = "__action_update_view";
const UPDATE_SKIP_KEY: &str = "__action_update_skip";
const UPDATE_STEP_KEY: &str = "__info_update_step";
const UPDATE_GUIDE_KEY: &str = "__action_update_guide";

fn update_row(
    key: &'static str,
    name: &'static str,
    value: String,
    description: &'static str,
) -> SettingInfo {
    SettingInfo {
        group: "Updates",
        key,
        env: "",
        name,
        value,
        description,
        kind: SettingKind::String,
        range: None,
        numeric: None,
        options: &[],
        reloadable: true,
    }
}

/// The Updates section's rows after the real setting row, in order: the check
/// action, the status line, View release and Skip this version (only while a
/// newer release is held), the update step, and the install guide.
fn update_rows(view: &UpdatePanelView) -> Vec<SettingInfo> {
    const ARROW: &str = "\u{2192}";
    let mut rows = Vec::new();
    if !view.compiled {
        rows.push(update_row(
            UPDATE_STATUS_KEY,
            "Status",
            view.status.clone(),
            "This build does not include the update client, so OdyTTY makes no update requests.",
        ));
        return rows;
    }
    rows.push(update_row(
        UPDATE_CHECK_KEY,
        "Check for updates",
        if view.checking { "Checking...".to_owned() } else { ARROW.to_owned() },
        "Ask api.github.com for the latest release once, now. This works with automatic checks off and does not change that setting. No update is downloaded or installed.",
    ));
    rows.push(update_row(
        UPDATE_STATUS_KEY,
        "Status",
        view.status.clone(),
        "The result of the most recent check.",
    ));
    if view.newer.is_some() {
        rows.push(update_row(
            UPDATE_VIEW_KEY,
            "View release",
            ARROW.to_owned(),
            "Open the release page in your browser.",
        ));
        rows.push(update_row(
            UPDATE_SKIP_KEY,
            "Skip this version",
            ARROW.to_owned(),
            "Stop announcing this version. A later check for a newer version is unaffected, and Check for updates shows it again.",
        ));
    }
    rows.push(update_row(
        UPDATE_STEP_KEY,
        "Update step",
        view.step.clone(),
        "How to update the way this copy was installed. Press Enter to show the steps and copy the command.",
    ));
    rows.push(update_row(
        UPDATE_GUIDE_KEY,
        "Install guide",
        ARROW.to_owned(),
        "Open the install guide, which lists the update steps for each install method.",
    ));
    rows
}

fn is_synthetic_key(key: &str) -> bool {
    key.starts_with("__")
}

/// Build the synthetic "Open Theme Builder" action entry. Rendered as an action
/// row (a `→` affordance in the value column) rather than an editable setting;
/// `reloadable` is `true` so the activation is not blocked by the startup-only
/// guard.
fn theme_builder_action_entry() -> SettingInfo {
    SettingInfo {
        group: "Theme",
        key: THEME_BUILDER_ACTION_KEY,
        env: "",
        name: "Open Theme Builder",
        value: "\u{2192}".to_owned(),
        description: "Clone the active theme and edit its colors, then save it as a new theme.",
        kind: SettingKind::String,
        range: None,
        numeric: None,
        options: &[],
        reloadable: true,
    }
}

fn profile_manager_action_entry() -> SettingInfo {
    SettingInfo {
        group: "Profiles",
        key: PROFILE_MANAGER_ACTION_KEY,
        env: "",
        name: "Open Profile Manager",
        value: "\u{2192}".to_owned(),
        description: "Create, duplicate, rename, edit, import, export, or delete named launch profiles.",
        kind: SettingKind::String,
        range: None,
        numeric: None,
        options: &[],
        reloadable: true,
    }
}

/// Two-level navigation state for `SettingsPanel`.
///
/// Level 1 (`SectionList`) renders the short section menu; Level 2
/// (`SectionDetail`) renders the group-filtered setting entries for one
/// section. Entering Level 2 resets the entry scroll/selection to the top;
/// returning to Level 1 restores `section_selected`/`section_scroll`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsLevel {
    /// Level 1: the section list (`SECTIONS.len()` rows).
    SectionList,
    /// Level 2: the entry list for the section at `section_index`.
    SectionDetail { section_index: usize },
    /// Level 2 (ABOUT): the read-only About view. Reached by drilling into the
    /// synthetic "About" row appended after `SECTIONS`. Has no setting entries;
    /// `selected` indexes its actionable rows (links + Copy diagnostics).
    About,
}

#[derive(Debug, Clone)]
pub(super) struct SettingsPanel {
    edits: SettingsEditOverlay,
    environment_overrides: Vec<&'static str>,
    surface_opaque: bool,
    /// Full setting roster; the base for both the section filter and the search
    /// filter. With no active filters, `entries == all_entries` (identical).
    all_entries: Vec<SettingInfo>,
    /// The active visible entry list. At Level 1 this is `all_entries`; at
    /// Level 2 it is filtered to the current section's groups.
    entries: Vec<SettingInfo>,
    /// Two-level navigation state.
    level: SettingsLevel,
    /// What the Updates section shows; pushed by the application.
    update: UpdatePanelView,
    /// Read-only About data, populated when the overlay opens (ABOUT). `None`
    /// until set; the About row still renders, showing a not-initialized note.
    about: Option<AboutInfo>,
    /// Focused section row in Level 1 (index into `SECTIONS`).
    section_selected: usize,
    /// Scroll offset for Level 1 (usually 0 since sections fit in one screen).
    section_scroll: usize,
    /// Whether the save-or-discard close prompt is showing (dirty Esc at L1).
    pending_close_prompt: bool,
    /// Active path-picker sub-state (for `Path`-kind rows). `None` when not in
    /// use. `path_picker` and `editing` are mutually exclusive.
    path_picker: Option<PathPickerState>,
    selected: usize,
    scroll: usize,
    editing: Option<RowEdit>,
    message: Option<String>,
    /// In-overlay search state.
    query: String,
    search_active: bool,
    /// Body dimensions from the most recent render call.
    last_body_height: usize,
    last_body_width: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SettingsPanelSignature {
    pub(super) selected: usize,
    pub(super) scroll: usize,
    pub(super) editing_key: Option<&'static str>,
    /// Live contents of the in-progress row edit. MUST be in the signature so
    /// each typed character (and Backspace) reclassifies the render cache to a
    /// repaint; without it the edited row's `[buffer]` echo stayed frozen until
    /// Enter/Esc because `entries` carries the committed value, not the buffer.
    pub(super) editing_buffer: Option<String>,
    pub(super) changed_count: usize,
    pub(super) environment_overrides: Vec<&'static str>,
    pub(super) surface_opaque: bool,
    pub(super) message: Option<String>,
    pub(super) entries: Vec<SettingsPanelEntrySignature>,
    pub(super) query: String,
    pub(super) search_active: bool,
    /// Two-level navigation state.
    pub(super) level: SettingsLevel,
    pub(super) section_selected: usize,
    /// Level-1 section-list scroll offset. MUST be in the signature so a
    /// wheel/keyboard scroll that moves only the view (not the selection)
    /// still reclassifies the render cache to a repaint (OVERLAY-SMALL-WINDOW:
    /// its absence left the Level-1 list visually frozen on a small window).
    pub(super) section_scroll: usize,
    pub(super) pending_close_prompt: bool,
    pub(super) path_picker: Option<PathPickerSignature>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SettingsPanelEntrySignature {
    pub(super) key: &'static str,
    pub(super) value: String,
    pub(super) description: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SettingsPanelLine {
    pub(super) text: String,
    pub(super) focused: bool,
    /// Whether to render this line in bold. True for primary setting name/value
    /// rows; false for group headers, detail/help text, and notice lines.
    pub(super) bold: bool,
}

// `Apply` carries a full `Settings` by value; boxing it would ripple through
// every construction and match site for no runtime gain on this cold path.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub(super) enum SettingsPanelOutcome {
    Consumed,
    Apply(Settings),
    Save(Vec<SettingEdit>),
    OpenThemePicker,
    OpenThemeBuilder,
    /// Open the named-profile manager (v0.14.0 A2). Emitted from the Profiles
    /// section's action row.
    OpenProfileManager,
    OpenKeyBindings,
    /// An Updates row was activated (Settings or About).
    UpdateAction(UpdateAction),
    /// Open the font-family picker. Emitted from the Fonts section's
    /// `font_family` row.
    OpenFontPicker,
    /// Save all pending changes and close the overlay.
    SaveAndClose(Vec<SettingEdit>),
    /// Discard all pending changes and close the overlay.
    DiscardAndClose,
    /// Open a project URL from the About view (ABOUT). The host opens it through
    /// the same allowlisted opener the bare-URL/OSC 8 paths use.
    OpenUrl(String),
    /// Copy the About diagnostics block to the clipboard (ABOUT). The host
    /// writes it via the native clipboard.
    CopyToClipboard(String),
    /// Close the overlay (emitted at Level 1 with no pending edits / dirty
    /// prompt already shown).
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RowEdit {
    key: &'static str,
    buffer: String,
    /// Replace the pre-filled current value on the first typed character.
    /// The buffer opens holding the current value as a hint; the first
    /// keystroke (or a Backspace) clears it, giving a select-all-on-focus
    /// feel. Without this, typed characters append to the pre-filled value
    /// and a re-typed numeric value concatenates and clamps to the range max.
    replace_on_char: bool,
}

impl RowEdit {
    fn for_entry(entry: &SettingInfo) -> Self {
        Self {
            key: entry.key,
            buffer: entry.value.clone(),
            replace_on_char: true,
        }
    }
}

fn stepped_tab_bar_height(value: &str, direction: isize) -> String {
    let min = MIN_TAB_BAR_ROWS as u16;
    let max = MAX_TAB_BAR_ROWS as u16;
    let manual = value
        .trim()
        .parse::<u16>()
        .ok()
        .map(|rows| rows.clamp(min, max));
    let next = match (manual, direction.cmp(&0)) {
        (None, std::cmp::Ordering::Greater) => TabBarHeight::Manual(min),
        (None, _) => TabBarHeight::Auto,
        (Some(rows), std::cmp::Ordering::Less) if rows <= min => TabBarHeight::Auto,
        (Some(rows), std::cmp::Ordering::Less) => TabBarHeight::Manual(rows - 1),
        (Some(rows), std::cmp::Ordering::Greater) => {
            TabBarHeight::Manual(rows.saturating_add(1).min(max))
        }
        (Some(rows), std::cmp::Ordering::Equal) => TabBarHeight::Manual(rows),
    };
    next.as_config_string()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod environment_note_tests;
