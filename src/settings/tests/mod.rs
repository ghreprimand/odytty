// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use crate::atlas::SubpixelMode;
use crate::core::CursorStyle;
use crate::test_source_lex::{calls, declared_modules, string_consts, test_functions, tokenize};
use crate::theme::Theme;

use super::config::ConfigValues;
use super::config::{config_key_to_env, env_to_config_key};
use super::reload::{ConfigFileFingerprint, ConfigPollEvent};
use super::*;

// Tests in this directory that call `apply_reloadable_values` - or that read
// one of the process-global switches it republishes - take
// `crate::test_lock::render_globals_lock`, the single coordinating guard for
// that state, never a directory-local mutex: two locks over one class of state
// exclude nothing from each other. The shared guard also snapshots and
// restores on every exit path, including a panicking one, so these tests do
// not hand-restore a baseline.
mod automation;
mod bidi_direction;
mod config_quoting;
mod cursor;
mod font_zero;
mod info;
mod keybinds;
mod kitty;
mod legacy;
mod ligature;
mod mouse;
mod numeric;
mod osc52_write;
mod overlay;
mod profiles;
mod quick_terminal;
mod sh2;
mod system_theme;
mod update_checks;

/// Count the `#[test]` functions in `source` that call
/// `apply_reloadable_values` and name those that never take
/// `render_globals_lock`. Only code is read: a comment or string naming either
/// call neither makes a test a reload test nor stands in for the lock, and a
/// helper written after a test does not lend it a lock.
fn reload_tests_without_lock(source: &str) -> (usize, Vec<String>) {
    let tokens = tokenize(source);
    let mut checked = 0;
    let mut missing = Vec::new();
    for (name, body) in test_functions(&tokens) {
        if !calls(body, "apply_reloadable_values") {
            continue;
        }
        checked += 1;
        if !calls(body, "render_globals_lock") {
            missing.push(name.to_owned());
        }
    }
    (checked, missing)
}

/// The `ODYTTY_*` values of the `*_ENV` string constants declared in `source`,
/// however rustfmt wrapped the declaration.
fn declared_env_keys(source: &str) -> Vec<String> {
    string_consts(&tokenize(source))
        .into_iter()
        .filter(|(name, _)| name.ends_with("_ENV"))
        .map(|(_, value)| value.to_owned())
        .collect()
}

#[cfg(test)]
mod source_scan_tests {
    use super::{declared_env_keys, reload_tests_without_lock};

    #[test]
    fn a_comment_or_string_naming_the_reload_call_is_not_a_reload_test() {
        let source = r#"
            #[test]
            fn plain() {
                // apply_reloadable_values(&values) is described here only
                let note = "apply_reloadable_values(";
                assert!(note.len() > 1);
            }
        "#;
        assert_eq!(reload_tests_without_lock(source), (0, Vec::new()));
    }

    #[test]
    fn a_comment_naming_the_lock_does_not_stand_in_for_taking_it() {
        let source = r#"
            #[test]
            fn reloads() {
                // let _guard = render_globals_lock();
                apply_reloadable_values(&values);
            }
            #[test]
            fn locked() {
                let _guard = render_globals_lock();
                apply_reloadable_values(&values);
            }
        "#;
        assert_eq!(
            reload_tests_without_lock(source),
            (2, vec!["reloads".to_owned()])
        );
    }

    #[test]
    fn a_helper_after_a_test_does_not_lend_it_the_lock() {
        let source = r#"
            #[test]
            fn reloads() {
                apply_reloadable_values(&values);
            }
            fn helper() {
                let _guard = render_globals_lock();
            }
        "#;
        assert_eq!(
            reload_tests_without_lock(source),
            (1, vec!["reloads".to_owned()])
        );
    }

    #[test]
    fn a_test_marker_inside_a_string_is_not_a_test() {
        let source = r##"
            const NOTE: &str = "#[test] fn fake() { apply_reloadable_values(1); }";
        "##;
        assert_eq!(reload_tests_without_lock(source), (0, Vec::new()));
    }

    #[test]
    fn env_consts_split_over_lines_are_declared_and_commented_ones_are_not() {
        let source = r#"
            pub const ONE_ENV: &str = "ODYTTY_ONE";
            pub const TWO_ENV: &str =
                "ODYTTY_TWO";
            // pub const GONE_ENV: &str = "ODYTTY_GONE";
            pub const LIMIT: usize = 3;
            pub const NOTE: &str = "ODYTTY_NOTE_ENV";
        "#;
        assert_eq!(declared_env_keys(source), ["ODYTTY_ONE", "ODYTTY_TWO"]);
    }
}

/// Every test in this directory that calls `apply_reloadable_values` holds
/// `render_globals_lock` for its whole body, because the call republishes the
/// process-wide render switches. The check reads each test source at compile
/// time, so a new test that forgets the lock fails here instead of racing the
/// render tests at the default test thread count.
///
/// Scope: direct calls written in a `#[test]` body in this directory. A test
/// that reaches the call through a helper, a reload test elsewhere (the
/// application-level tests reach it through `config_lifecycle.rs`), and a
/// test that only reads the globals are not seen by this scan and rely on the
/// rule in the module comment above. The file table is checked against this
/// module's `mod` lines and the directory listing, so a new test file cannot
/// be left out of the scan.
#[test]
fn every_reload_test_holds_the_render_globals_lock() {
    let sources = [
        ("automation.rs", include_str!("automation.rs")),
        ("bidi_direction.rs", include_str!("bidi_direction.rs")),
        ("config_quoting.rs", include_str!("config_quoting.rs")),
        ("cursor.rs", include_str!("cursor.rs")),
        ("font_zero.rs", include_str!("font_zero.rs")),
        ("info.rs", include_str!("info.rs")),
        ("keybinds.rs", include_str!("keybinds.rs")),
        ("kitty.rs", include_str!("kitty.rs")),
        ("legacy.rs", include_str!("legacy.rs")),
        ("ligature.rs", include_str!("ligature.rs")),
        ("mouse.rs", include_str!("mouse.rs")),
        ("numeric.rs", include_str!("numeric.rs")),
        ("osc52_write.rs", include_str!("osc52_write.rs")),
        ("overlay.rs", include_str!("overlay.rs")),
        ("profiles.rs", include_str!("profiles.rs")),
        ("quick_terminal.rs", include_str!("quick_terminal.rs")),
        ("sh2.rs", include_str!("sh2.rs")),
        ("system_theme.rs", include_str!("system_theme.rs")),
        ("update_checks.rs", include_str!("update_checks.rs")),
    ];
    let mut scanned: Vec<String> = sources.iter().map(|(file, _)| (*file).to_owned()).collect();
    scanned.sort();
    let mut declared: Vec<String> = declared_modules(&tokenize(include_str!("mod.rs")))
        .into_iter()
        .map(|name| format!("{name}.rs"))
        .collect();
    declared.sort();
    assert_eq!(
        scanned, declared,
        "the scan table must list every `mod` line"
    );
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/settings/tests");
    let mut on_disk: Vec<String> = fs::read_dir(&directory)
        .expect("settings tests directory")
        .map(|entry| entry.expect("directory entry").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.ends_with(".rs") && name != "mod.rs")
        .collect();
    on_disk.sort();
    assert_eq!(
        on_disk, declared,
        "every test file must be a declared module"
    );

    let mut missing = Vec::new();
    let mut checked = 0;
    for (file, source) in sources {
        let (count, lacking) = reload_tests_without_lock(source);
        checked += count;
        missing.extend(lacking.into_iter().map(|name| format!("{file}: {name}")));
    }
    assert!(checked > 0, "the scan found no reload test at all");
    assert!(
        missing.is_empty(),
        "reload tests without render_globals_lock: {missing:?}"
    );
}

/// C14 (structural): every `ODYTTY_*` env-key const declared in
/// `settings/consts.rs` must be listed in [`SETTING_ENV_KEYS`]. That list is
/// the reload snapshot's source of truth (`reload::env_snapshot`), so a key
/// missing from it silently loses its env override on every config reload -
/// exactly what happened to `ODYTTY_COMMAND_STATUS_GUTTER`. The test parses
/// the consts source at compile time, so declaring a new `*_ENV` const
/// without listing it fails here instead of shipping the same bug again.
#[test]
fn setting_env_keys_lists_every_declared_env_const() {
    let declared = declared_env_keys(include_str!("../consts.rs"));

    assert!(
        declared.len() >= 70,
        "the consts parse found only {} env keys: parser broken?",
        declared.len()
    );
    let missing: Vec<&String> = declared
        .iter()
        .filter(|key| !SETTING_ENV_KEYS.contains(&key.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "env-key consts missing from SETTING_ENV_KEYS (their env overrides \
         are silently dropped on config reload): {missing:?}"
    );

    // Inverse direction: the list must not contain strays that no const
    // declares (a typo'd literal would never match the real env var).
    let stray: Vec<&&str> = SETTING_ENV_KEYS
        .iter()
        .filter(|key| !declared.iter().any(|d| d == **key))
        .collect();
    assert!(
        stray.is_empty(),
        "SETTING_ENV_KEYS entries with no declaring const: {stray:?}"
    );
}

/// Every setting env key must have a canonical config-file spelling, and that
/// spelling must map back to the same env key. Otherwise settings-panel saves
/// can report success while silently omitting the setting from `odytty.conf`.
#[test]
fn setting_env_keys_have_symmetric_config_mappings() {
    for &env_key in SETTING_ENV_KEYS {
        let config_key = env_to_config_key(env_key)
            .unwrap_or_else(|| panic!("{env_key} has no canonical config-file key"));
        assert_eq!(
            config_key_to_env(config_key),
            Some(env_key),
            "canonical config key {config_key:?} does not map back to {env_key}"
        );
    }
}

/// Keep the exhaustive runtime reference coupled to the canonical setting
/// table. A setting is not discoverable enough if its config-file spelling or
/// environment override silently disappears from the maintained reference.
#[test]
fn runtime_reference_documents_every_setting_identity() {
    let reference = include_str!("../../../docs/runtime-knobs.md");

    for &env_key in SETTING_ENV_KEYS {
        let config_key = env_to_config_key(env_key)
            .unwrap_or_else(|| panic!("{env_key} has no canonical config-file key"));
        assert!(
            reference.contains(&format!("`{config_key}`")),
            "docs/runtime-knobs.md does not document config key {config_key:?}"
        );
        assert!(
            reference.contains(&format!("`{env_key}`")),
            "docs/runtime-knobs.md does not document environment key {env_key:?}"
        );
    }
}

#[test]
fn annotated_config_mentions_every_canonical_config_key() {
    let example = include_str!("../../../docs/odytty.conf.example");

    for &env_key in SETTING_ENV_KEYS {
        let config_key = env_to_config_key(env_key)
            .unwrap_or_else(|| panic!("{env_key} has no canonical config-file key"));
        assert!(
            example.lines().any(|line| {
                line.trim_start()
                    .strip_prefix('#')
                    .unwrap_or(line.trim_start())
                    .trim_start()
                    .starts_with(&format!("{config_key} ="))
            }),
            "docs/odytty.conf.example does not mention config key {config_key:?}"
        );
    }
}

#[test]
fn annotated_config_active_values_parse_without_warning() {
    let example = include_str!("../../../docs/odytty.conf.example");
    let mut warnings = Vec::new();
    let config = ConfigValues::parse(example, |message| warnings.push(message));
    let _settings = Settings::from_source(
        |key| config.get(key).cloned(),
        |message| warnings.push(message.to_owned()),
        |_| Some(PathBuf::from("/synthetic/font.ttf")),
        |_| None,
    );

    assert!(
        warnings.is_empty(),
        "docs/odytty.conf.example produced warnings: {warnings:?}"
    );
}

#[cfg(not(windows))]
#[test]
fn config_base_dir_resolves_xdg_then_home() {
    // D-12 refactor guard on the unix legs: XDG_CONFIG_HOME wins, else
    // $HOME/.config, else nothing. (APPDATA is ignored off Windows.)
    let via_xdg = config_base_dir_from_env(
        None,
        Some(OsString::from("/xdg")),
        Some(OsString::from("/home/tester")),
    );
    assert_eq!(via_xdg, Some(PathBuf::from("/xdg").join(CONFIG_DIR_NAME)));

    let via_home = config_base_dir_from_env(None, None, Some(OsString::from("/home/tester")));
    assert_eq!(
        via_home,
        Some(
            PathBuf::from("/home/tester")
                .join(".config")
                .join(CONFIG_DIR_NAME)
        )
    );

    // An empty XDG value falls through to HOME.
    let empty_xdg = config_base_dir_from_env(
        None,
        Some(OsString::from("")),
        Some(OsString::from("/home/tester")),
    );
    assert_eq!(
        empty_xdg,
        Some(
            PathBuf::from("/home/tester")
                .join(".config")
                .join(CONFIG_DIR_NAME)
        )
    );

    assert_eq!(config_base_dir_from_env(None, None, None), None);
}

#[cfg(windows)]
#[test]
fn config_base_dir_prefers_appdata_on_windows() {
    // On Windows the config base resolves under %APPDATA%\odytty; an
    // empty/unset APPDATA falls through to XDG_CONFIG_HOME then HOME. Runs on
    // the windows-latest leg.
    let via_appdata = config_base_dir_from_env(
        Some(OsString::from("C:\\Users\\tester\\AppData\\Roaming")),
        None,
        None,
    )
    .expect("appdata base");
    assert_eq!(
        via_appdata,
        PathBuf::from("C:\\Users\\tester\\AppData\\Roaming").join(CONFIG_DIR_NAME)
    );

    // Empty APPDATA falls through to XDG, then HOME.
    let via_xdg = config_base_dir_from_env(
        Some(OsString::from("")),
        Some(OsString::from("D:\\xdg")),
        None,
    );
    assert_eq!(
        via_xdg,
        Some(PathBuf::from("D:\\xdg").join(CONFIG_DIR_NAME))
    );

    let via_home = config_base_dir_from_env(None, None, Some(OsString::from("C:\\Users\\tester")));
    assert_eq!(
        via_home,
        Some(
            PathBuf::from("C:\\Users\\tester")
                .join(".config")
                .join(CONFIG_DIR_NAME)
        )
    );

    assert_eq!(config_base_dir_from_env(None, None, None), None);
}
