// SPDX-License-Identifier: GPL-3.0-only
//! Runtime settings for the prototype.
//!
//! Settings are sourced from a small config file and environment variables, but
//! the rest of the app consumes this typed struct. That keeps runtime
//! configuration in one place without pushing `std::env` or file reads through
//! renderer and terminal code.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use std::path::Path;

use crate::atlas::SubpixelMode;
use crate::core::CursorStyle;
use crate::theme::{Theme, ThemeSpec, VisualEffect};

mod actions;
mod config;
mod consts;
mod descriptions;
mod editing;
pub(crate) mod fs_read;
mod info;
mod model;
mod parsing;
mod paths;
mod reload;
mod resolution;
mod runtime;
mod serialization;
mod update_checks;
mod values;
mod writeback;

pub use actions::*;
pub use consts::*;
pub use descriptions::*;
pub use editing::{bindable_action_display_name, format_key_chord, key_bindings_config_value};
pub use info::{NumericSpec, SettingInfo, SettingKind};
pub use model::*;
#[cfg(test)]
pub(crate) use paths::SpawnConfigDirMark;
#[cfg(unix)]
pub(crate) use paths::spawn_writer_config_dir;
#[cfg(all(unix, test))]
pub(crate) use paths::test_child_home;
#[cfg(test)]
pub(crate) use paths::test_process_base;
pub(crate) use paths::{config_base_dir_from_env, config_dir, resolve_theme_file};
pub use paths::{config_file_path, normalize_name, theme_dir_path};
pub(crate) use paths::{spawn_config_file_path, spawn_env_var};
pub use reload::{
    ConfigReloadPoller, SettingsReloadOutcome, SettingsReloader, apply_reloadable_values,
    publish_render_globals,
};
pub use runtime::*;
pub use writeback::{
    ConfigWritebackError, ConfigWritebackResult, ensure_config_file_exists,
    ensure_config_file_exists_at, write_settings_changes, write_settings_changes_to_path,
};

use self::values::*;
pub(crate) use config::ConfigValues;
pub(crate) use config::env_to_config_key;
pub(crate) use consts::SETTING_ENV_KEYS;
use editing::{font_family_error_message, key_bindings_edit_value};
use parsing::{
    format_symbol_map, parse_font_weight_variant, parse_symbol_font_path, parse_symbol_map,
};
#[cfg(not(test))]
pub(crate) use update_checks::resolve_update_checks_from_disk_and_env;
pub(crate) use update_checks::{UpdateChecksSource, config_states_update_checks, resolve_vote};
#[cfg(test)]
mod tests;
