// SPDX-License-Identifier: GPL-3.0-only
//! `update_checks_enabled`: off by default everywhere, one canonical key, and a
//! narrow resolver that agrees with the full settings resolution.

use super::*;
use crate::settings::update_checks::{
    UpdateChecksSource, resolve_update_checks_at, resolve_update_checks_from,
};

fn resolved(values: &[(&str, &str)]) -> (Settings, Vec<String>) {
    let mut warnings = Vec::new();
    let settings = Settings::from_source(
        |key| {
            values
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| OsString::from(value))
        },
        |message| warnings.push(message.to_owned()),
        |_| None,
        |_| None,
    );
    (settings, warnings)
}

#[test]
fn checks_are_off_by_default_and_the_default_constant_says_so() {
    const { assert!(!DEFAULT_UPDATE_CHECKS_ENABLED) };
    assert!(!Settings::default().update_checks_enabled);
    let (settings, warnings) = resolved(&[]);
    assert!(!settings.update_checks_enabled);
    assert!(warnings.is_empty());
}

#[test]
fn every_boolean_spelling_parses_and_garbage_falls_back_to_off() {
    for on in ["on", "1", "true", "yes", "enabled"] {
        let (settings, warnings) = resolved(&[(UPDATE_CHECKS_ENABLED_ENV, on)]);
        assert!(settings.update_checks_enabled, "{on}");
        assert!(warnings.is_empty(), "{on}");
    }
    for off in ["off", "0", "false", "no", "disabled", ""] {
        let (settings, _) = resolved(&[(UPDATE_CHECKS_ENABLED_ENV, off)]);
        assert!(!settings.update_checks_enabled, "{off:?}");
    }
    let (settings, warnings) = resolved(&[(UPDATE_CHECKS_ENABLED_ENV, "maybe")]);
    assert!(!settings.update_checks_enabled);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn the_key_is_known_to_the_env_list_aliases_and_edit_values() {
    assert!(SETTING_ENV_KEYS.contains(&UPDATE_CHECKS_ENABLED_ENV));
    assert_eq!(
        env_to_config_key(UPDATE_CHECKS_ENABLED_ENV),
        Some("update_checks_enabled")
    );
    assert_eq!(
        config_key_to_env("update_checks_enabled"),
        Some(UPDATE_CHECKS_ENABLED_ENV)
    );
    assert_eq!(
        config_key_to_env("update-checks"),
        Some(UPDATE_CHECKS_ENABLED_ENV)
    );

    // The editing value map carries the setting, so a save or a panel edit
    // round-trips it under its canonical key.
    let on = Settings {
        update_checks_enabled: true,
        ..Settings::default()
    };
    let values = on.to_edit_values();
    assert_eq!(
        values.get(UPDATE_CHECKS_ENABLED_ENV).map(String::as_str),
        Some("on")
    );
    assert_eq!(
        Settings::default()
            .to_edit_values()
            .get(UPDATE_CHECKS_ENABLED_ENV)
            .map(String::as_str),
        Some("off")
    );
    let rebuilt = Settings::from_edit_values(&values).expect("edit values rebuild");
    assert!(rebuilt.update_checks_enabled);
}

/// The narrow resolver must agree with the full resolution for every
/// combination of environment and config values, or the durable
/// authorization could disagree with what Settings shows.
#[test]
fn the_narrow_resolver_agrees_with_the_full_resolution() {
    let values = [
        None,
        Some(""),
        Some("on"),
        Some("off"),
        Some("1"),
        Some("0"),
        Some("maybe"),
        Some("TRUE"),
    ];
    for env in values {
        for config in values {
            let narrow =
                resolve_update_checks_from(env.map(OsString::from), config.map(OsString::from));
            let full = Settings::from_source(
                |key| {
                    (key == UPDATE_CHECKS_ENABLED_ENV)
                        .then(|| env.or(config).map(OsString::from))
                        .flatten()
                },
                |_| {},
                |_| None,
                |_| None,
            );
            assert_eq!(
                narrow.enabled, full.update_checks_enabled,
                "env={env:?} config={config:?}"
            );
            let expected_source = match (env, config) {
                (Some(_), _) => UpdateChecksSource::Environment,
                (None, Some(_)) => UpdateChecksSource::Config,
                (None, None) => UpdateChecksSource::Default,
            };
            assert_eq!(
                narrow.source, expected_source,
                "env={env:?} config={config:?}"
            );
        }
    }
}

#[test]
fn the_resolver_reads_the_config_file_and_every_doubt_is_off() {
    let scratch = crate::test_dirs::ScratchDir::new("odytty-update-checks-resolve-");
    let path = scratch.path().join(CONFIG_FILE_NAME);

    // No file, no path: the default.
    assert!(!resolve_update_checks_at(Some(&path), None).enabled);
    assert!(!resolve_update_checks_at(None, None).enabled);

    fs::write(&path, "update_checks_enabled = on\n").unwrap();
    let on = resolve_update_checks_at(Some(&path), None);
    assert_eq!((on.enabled, on.source), (true, UpdateChecksSource::Config));

    // An alias spelling in the file counts.
    fs::write(&path, "update-checks = true\n").unwrap();
    assert!(resolve_update_checks_at(Some(&path), None).enabled);

    // The environment wins in both directions, even over a malformed value.
    fs::write(&path, "update_checks_enabled = on\n").unwrap();
    let off = resolve_update_checks_at(Some(&path), Some("off".into()));
    assert_eq!(
        (off.enabled, off.source),
        (false, UpdateChecksSource::Environment)
    );
    fs::write(&path, "update_checks_enabled = off\n").unwrap();
    assert!(resolve_update_checks_at(Some(&path), Some("on".into())).enabled);
    fs::write(&path, "update_checks_enabled = on\n").unwrap();
    assert!(!resolve_update_checks_at(Some(&path), Some("garbage".into())).enabled);

    // A config the reader cannot use contributes nothing.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(
        !resolve_update_checks_at(Some(&path), None).enabled,
        "a directory is not a config"
    );
}

#[test]
fn the_catalog_row_is_a_reloadable_bool_in_its_own_group() {
    let row = Settings::default()
        .setting_info()
        .into_iter()
        .find(|row| row.key == "update_checks_enabled")
        .expect("update_checks_enabled panel row");
    assert_eq!(row.group, "Updates");
    assert_eq!(row.env, UPDATE_CHECKS_ENABLED_ENV);
    assert_eq!(row.value, "off");
    assert!(row.reloadable);
    assert!(matches!(row.kind, SettingKind::Bool));
    assert_eq!(row.options, &["on", "off"]);
    for required in [
        "api.github.com",
        "no update is downloaded or installed",
        "Off by default",
    ] {
        assert!(row.description.contains(required), "{required}");
    }
    assert!(!row.description.contains('\u{2014}'), "no em-dash");
    let on = Settings {
        update_checks_enabled: true,
        ..Default::default()
    };
    let shown = on
        .setting_info()
        .into_iter()
        .find(|row| row.key == "update_checks_enabled")
        .expect("row");
    assert_eq!(shown.value, "on");
}

#[test]
fn the_vote_follows_the_environment_when_set_and_the_window_otherwise() {
    use crate::settings::update_checks::resolve_vote;
    // No environment: the in-memory value, including a live edit.
    let on = resolve_vote(true, None);
    assert_eq!((on.enabled, on.source), (true, UpdateChecksSource::Config));
    let off = resolve_vote(false, None);
    assert_eq!(
        (off.enabled, off.source),
        (false, UpdateChecksSource::Config)
    );
    // Environment on beats a window toggled off: OdyTTY cannot turn it off.
    let forced_on = resolve_vote(false, Some(OsString::from("on")));
    assert_eq!(
        (forced_on.enabled, forced_on.source),
        (true, UpdateChecksSource::Environment)
    );
    // Environment off beats a window that says on.
    let forced_off = resolve_vote(true, Some(OsString::from("off")));
    assert_eq!(
        (forced_off.enabled, forced_off.source),
        (false, UpdateChecksSource::Environment)
    );
    // An unparsable value is off, never "fall through to the window".
    let junk = resolve_vote(true, Some(OsString::from("maybe")));
    assert_eq!(
        (junk.enabled, junk.source),
        (false, UpdateChecksSource::Environment)
    );
}
