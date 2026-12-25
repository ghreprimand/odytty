// SPDX-License-Identifier: GPL-3.0-only
//! Narrow resolution of `update_checks_enabled` from the environment and the
//! config file on disk.
//!
//! The update service re-resolves the setting at the moment a request would be
//! reserved, so a process whose in-memory settings are stale (a hand edit that
//! has not reloaded yet, or another process that turned checks off) can never
//! start a request after the value changed. The rule is the same one the full
//! settings resolution applies: environment over config over default. This
//! function does not build a full [`super::Settings`] (no font or theme
//! discovery) and never prints.
//!
//! Every doubt resolves to off: an unreadable or malformed config contributes
//! nothing, and an unparsable value falls back to the default, which is off.

use std::ffi::OsString;
use std::path::Path;

use super::config::ConfigValues;
use super::consts::{DEFAULT_UPDATE_CHECKS_ENABLED, UPDATE_CHECKS_ENABLED_ENV};
use super::values::parse_bool_setting;

/// Which input decided the effective value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateChecksSource {
    /// `ODYTTY_UPDATE_CHECKS_ENABLED` is set in the process environment.
    Environment,
    /// `update_checks_enabled` is set in the config file.
    Config,
    /// Neither is set: the default (off).
    Default,
}

/// The effective value and where it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UpdateChecksResolution {
    pub(crate) enabled: bool,
    pub(crate) source: UpdateChecksSource,
}

/// Pure core: environment value first, then config value, then the default.
/// A value that is set but empty or unparsable resolves to the default (off),
/// exactly as the full settings resolution does, and does not fall through to
/// the next source.
pub(crate) fn resolve_update_checks_from(
    env_value: Option<OsString>,
    config_value: Option<OsString>,
) -> UpdateChecksResolution {
    let (raw, source) = match (env_value, config_value) {
        (Some(value), _) => (Some(value), UpdateChecksSource::Environment),
        (None, Some(value)) => (Some(value), UpdateChecksSource::Config),
        (None, None) => (None, UpdateChecksSource::Default),
    };
    let enabled = parse_bool_setting(
        raw.as_deref(),
        UPDATE_CHECKS_ENABLED_ENV,
        DEFAULT_UPDATE_CHECKS_ENABLED,
        &mut |_| {},
    );
    UpdateChecksResolution { enabled, source }
}

/// The value the update gate's per-window vote uses. When the environment
/// variable is set it decides (it wins over the stored value in this process,
/// on or off, and an unparsable value is off); otherwise it is the window's
/// in-memory setting, which includes a live Settings edit, so turning checks
/// off takes effect at once. The durable reservation still re-resolves from
/// disk, so a vote can only ever make a check less likely, never allow one the
/// config forbids.
pub(crate) fn resolve_vote(
    settings_value: bool,
    env_value: Option<OsString>,
) -> UpdateChecksResolution {
    match env_value {
        Some(value) => resolve_update_checks_from(Some(value), None),
        None => UpdateChecksResolution {
            enabled: settings_value,
            source: UpdateChecksSource::Config,
        },
    }
}

/// Read the config file at `config_path` (bounded, owner-agnostic) and overlay
/// the given environment value. A missing, unreadable, or oversize file counts
/// as "no config value".
pub(crate) fn resolve_update_checks_at(
    config_path: Option<&Path>,
    env_value: Option<OsString>,
) -> UpdateChecksResolution {
    let config_value = config_path
        .and_then(|path| ConfigValues::read(path, |_| {}).ok())
        .and_then(|values| values.get(UPDATE_CHECKS_ENABLED_ENV).cloned());
    resolve_update_checks_from(env_value, config_value)
}

/// Whether the config file at `path` states `update_checks_enabled`, on, off or
/// otherwise. `None` when the file exists but cannot be read.
pub(crate) fn config_states_update_checks(path: &Path) -> Option<bool> {
    match ConfigValues::read(path, |_| {}) {
        Ok(values) => Some(values.get(UPDATE_CHECKS_ENABLED_ENV).is_some()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Resolve from the real process environment and the real config path.
#[cfg(not(test))]
pub(crate) fn resolve_update_checks_from_disk_and_env() -> UpdateChecksResolution {
    resolve_update_checks_at(
        super::config_file_path().as_deref(),
        std::env::var_os(UPDATE_CHECKS_ENABLED_ENV),
    )
}
