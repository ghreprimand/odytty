// SPDX-License-Identifier: GPL-3.0-only
//! Native-side named profile resolution and lazy catalog loading.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::native::options::NativeOptions;
use crate::profiles::{
    EffectiveLaunch, LaunchCliOverrides, LiveLaunchOverrides, LocalLaunchPlan, ProfileCatalog,
    RestoredLaunchOverrides, load_catalog_from_dir, precedence, profiles_dir_path,
};
use crate::settings::{ConfigValues, SETTING_ENV_KEYS, Settings};

/// Resolve startup launch inputs for the first window.
///
/// The selected profile is the CLI `--profile` name when present, otherwise the
/// saved global `default_launch_profile`. Returns merged settings, an optional
/// local spawn plan, and any resolver warnings. When neither names a profile
/// the input settings pass through unchanged and no catalog load occurs, so the
/// System Default startup path never scans the profile directory. A configured
/// default performs one bounded local catalog read; a missing or invalid name
/// falls back to the built-in System Default with a warning and never rewrites
/// the saved default.
pub(crate) fn resolve_startup_launch(
    options: &NativeOptions,
    settings: Settings,
) -> (Settings, Option<LocalLaunchPlan>, Vec<String>) {
    let Some(profile_name) = pick_default_profile_name(
        options.profile_name.as_deref(),
        settings.default_launch_profile.as_deref(),
    ) else {
        return (settings, None, Vec::new());
    };
    let effective = resolve_startup_with_catalog(options, profile_name, &load_profile_catalog());
    let plan = LocalLaunchPlan::from_effective(&effective);
    (effective.settings, Some(plan), effective.warnings)
}

/// Whether this launch was asked on the command line to run a command: `-e`, or
/// a `--profile` that runs one. A saved default profile that runs a command
/// does not count: every launch of that user looks like that.
pub(crate) fn asked_to_run_command(
    options: &NativeOptions,
    plan: Option<&LocalLaunchPlan>,
) -> bool {
    options.command.is_some()
        || (options.profile_name.is_some()
            && plan
                .is_some_and(|plan| matches!(plan.spawn, crate::profiles::LocalSpawnKind::Exec(_))))
}

pub(crate) fn load_profile_catalog() -> ProfileCatalog {
    profiles_dir_path()
        .map(|dir| load_catalog_from_dir(&dir))
        .unwrap_or_default()
}

/// Resolve the startup launch for `profile_name` against `catalog`. A
/// command-line working directory outranks every source below the live UI, so
/// the exact OS path the user passed replaces the precedence result: the
/// Unicode profile schema carries it only as lossy text, which would name a
/// different directory for a non-UTF-8 Unix path or a Windows path with an
/// unpaired surrogate.
fn resolve_startup_with_catalog(
    options: &NativeOptions,
    profile_name: &str,
    catalog: &ProfileCatalog,
) -> EffectiveLaunch {
    let cli = launch_cli_from_options(options, Some(profile_name));
    let mut effective =
        resolve_effective_launch(catalog, &cli, &RestoredLaunchOverrides::default());
    if let Some(dir) = options.working_directory.as_ref() {
        effective.working_directory = Some(dir.clone());
        effective.working_directory_source = crate::cwd::DirectorySource::Explicit;
    }
    effective
}

pub(crate) fn launch_cli_from_options(
    options: &NativeOptions,
    profile_name: Option<&str>,
) -> LaunchCliOverrides {
    LaunchCliOverrides {
        profile_name: profile_name
            .map(str::to_owned)
            .or_else(|| options.profile_name.clone()),
        working_directory: options
            .working_directory
            .as_ref()
            .map(|path| path.display().to_string()),
        command: options
            .command
            .as_ref()
            .map(|command| crate::profiles::ProfileCommand {
                program: command.program.to_string_lossy().into_owned(),
                args: command
                    .args
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect(),
                preserved: Default::default(),
            }),
        title: Some(options.title.clone()).filter(|title| title != "OdyTTY"),
        ..LaunchCliOverrides::default()
    }
}

pub(crate) fn resolve_effective_launch(
    catalog: &ProfileCatalog,
    cli: &LaunchCliOverrides,
    restored: &RestoredLaunchOverrides,
) -> EffectiveLaunch {
    resolve_effective_launch_with_workspace(catalog, cli, restored, None)
}

pub(crate) fn resolve_effective_launch_with_workspace(
    catalog: &ProfileCatalog,
    cli: &LaunchCliOverrides,
    restored: &RestoredLaunchOverrides,
    workspace_launch_profile: Option<&str>,
) -> EffectiveLaunch {
    let config = load_config_values();
    let env = process_env_for_settings();
    precedence::resolve_effective_launch(
        config.as_ref(),
        &env,
        catalog,
        cli,
        restored,
        &LiveLaunchOverrides::default(),
        workspace_launch_profile,
    )
}

/// Resolve launch context for a new local tab or live auto-switch.
///
/// `inherited_cwd` is the active pane's OSC 7 directory when known. It is a
/// fallback only: profile, restored, and true CLI working-directory overrides
/// outrank it via the precedence resolver.
pub(crate) fn resolve_for_new_local_tab(
    settings: &Settings,
    workspace_launch_profile: Option<&str>,
    inherited_cwd: Option<PathBuf>,
    explicit_profile: Option<&str>,
) -> EffectiveLaunch {
    resolve_local_tab_launch(
        settings,
        &load_profile_catalog(),
        workspace_launch_profile,
        inherited_cwd,
        explicit_profile,
        &RestoredLaunchOverrides::default(),
    )
}

/// Pick the profile name for plain New Tab / New Workspace before catalog load.
pub(crate) fn pick_default_profile_name<'a>(
    workspace_launch_profile: Option<&'a str>,
    global_default: Option<&'a str>,
) -> Option<&'a str> {
    workspace_launch_profile
        .filter(|name| !name.is_empty())
        .or_else(|| global_default.filter(|name| !name.is_empty()))
}

/// Resolve launch context for plain New Tab / New Workspace when the workspace
/// has a `launch_profile` override or the global default is configured.
/// Returns `None` when neither applies (System Default / bare local spawn).
pub(crate) fn resolve_default_launch_for_new_tab(
    settings: &Settings,
    workspace_launch_profile: Option<&str>,
    inherited_cwd: Option<PathBuf>,
) -> Option<EffectiveLaunch> {
    let picked = pick_default_profile_name(
        workspace_launch_profile,
        settings.default_launch_profile.as_deref(),
    )?;
    if workspace_launch_profile.is_some_and(|name| !name.is_empty()) {
        return Some(resolve_for_new_local_tab(
            settings,
            workspace_launch_profile,
            inherited_cwd,
            None,
        ));
    }
    Some(resolve_for_new_local_tab(
        settings,
        None,
        inherited_cwd,
        Some(picked),
    ))
}

/// Resolve launch context when restoring a persisted local leaf with a named
/// profile. Captured cwd travels through [`RestoredLaunchOverrides`] so it
/// outranks the profile's configured starting directory without masquerading
/// as a CLI override.
pub(crate) fn resolve_for_restored_local_leaf(
    settings: &Settings,
    launch_profile: &str,
    restored_cwd: Option<PathBuf>,
) -> EffectiveLaunch {
    let restored = RestoredLaunchOverrides {
        profile_name: Some(launch_profile.to_owned()),
        working_directory: restored_cwd.as_ref().map(|path| path.display().to_string()),
        ..RestoredLaunchOverrides::default()
    };
    resolve_local_tab_launch(
        settings,
        &load_profile_catalog(),
        None,
        None,
        None,
        &restored,
    )
}

pub(crate) fn resolve_local_tab_launch(
    settings: &Settings,
    catalog: &ProfileCatalog,
    workspace_launch_profile: Option<&str>,
    inherited_cwd: Option<PathBuf>,
    explicit_profile: Option<&str>,
    restored: &RestoredLaunchOverrides,
) -> EffectiveLaunch {
    let mut cli = LaunchCliOverrides::default();
    if let Some(name) = explicit_profile.filter(|name| !name.is_empty()) {
        cli.profile_name = Some(name.to_owned());
    }
    let mut effective =
        resolve_effective_launch_with_workspace(catalog, &cli, restored, workspace_launch_profile);
    effective.settings.shell_integration = settings.shell_integration;
    if effective.working_directory.is_none() {
        effective.working_directory = inherited_cwd;
    }
    effective
}

pub(crate) fn connection_profile_rows_for_manager(
    catalog: &ProfileCatalog,
) -> Vec<crate::native::connection_overlay::ConnectionProfileRow> {
    let mut rows: Vec<_> = catalog
        .profiles
        .values()
        .filter(|profile| profile.applies_on_current_platform())
        .map(
            |profile| crate::native::connection_overlay::ConnectionProfileRow {
                name: profile.name.clone(),
                label: profile
                    .display_name
                    .clone()
                    .unwrap_or_else(|| profile.name.clone()),
                connection: profile.connection.clone(),
            },
        )
        .collect();
    rows.sort_by(|left, right| left.name.cmp(&right.name));
    rows
}

pub(crate) fn profile_display_names(catalog: &ProfileCatalog) -> Vec<(String, String)> {
    let mut names: Vec<_> = catalog
        .profiles
        .values()
        .filter(|profile| profile.applies_on_current_platform())
        .map(|profile| {
            (
                profile.name.clone(),
                profile
                    .display_name
                    .clone()
                    .unwrap_or_else(|| profile.name.clone()),
            )
        })
        .collect();
    names.sort_by(|(a, _), (b, _)| a.cmp(b));
    names
}

pub(crate) fn profile_picker_entries(
    catalog: &ProfileCatalog,
) -> Vec<crate::native::profile_picker::ProfilePickerEntry> {
    profile_display_names(catalog)
        .into_iter()
        .map(|(name, label)| crate::native::profile_picker::ProfilePickerEntry { name, label })
        .collect()
}

/// Validate the resolved cwd; an unusable directory falls back to home/default
/// with a path-free warning. A derived Windows network/device path is refused
/// before probing; an explicit profile/CLI path is retained without a probe.
/// At most one metadata probe runs; an unset or valid cwd is unchanged.
pub(crate) fn apply_missing_cwd_fallback(effective: &mut EffectiveLaunch) {
    apply_missing_cwd_fallback_with(
        effective,
        crate::native::persistence::dir_exists_for_spawn,
        crate::native::persistence::restore_home_dir,
    );
}

/// [`apply_missing_cwd_fallback`] with the directory check and the home
/// lookup supplied, so the Windows network-path rule is testable everywhere.
/// A fallback directory is derived, never explicit.
fn apply_missing_cwd_fallback_with(
    effective: &mut EffectiveLaunch,
    usable: impl FnOnce(&std::path::Path, crate::cwd::DirectorySource) -> bool,
    home: impl FnOnce() -> Option<PathBuf>,
) {
    let Some(dir) = effective.working_directory.clone() else {
        return;
    };
    if usable(&dir, effective.working_directory_source) {
        return;
    }
    let home = home();
    let profile = effective
        .profile_name
        .clone()
        .unwrap_or_else(|| "profile".to_owned());
    let destination = if home.is_some() {
        "the home directory"
    } else {
        "the default directory"
    };
    effective.warnings.push(format!(
        "profile {profile}: working directory does not exist; started in {destination}"
    ));
    effective.working_directory = home;
    effective.working_directory_source = crate::cwd::DirectorySource::Derived;
}

pub(crate) fn spawn_restored_local_leaf(
    settings: &Settings,
    grid: crate::core::Dimensions,
    set: &mut crate::native::session::WorkspaceSet,
    leaf: crate::native::session::RestoredLocalLeaf,
) -> Option<crate::native::session::SessionToken> {
    if let Some(name) = leaf.launch_profile.as_deref() {
        let mut effective = resolve_for_restored_local_leaf(settings, name, leaf.cwd.clone());
        // Validate the chosen restored cwd after precedence resolution;
        // an unusable directory falls back to home or the process default.
        apply_missing_cwd_fallback(&mut effective);
        for warning in &effective.warnings {
            tracing::warn!(warning = %warning, "restored profile launch notice");
        }
        set.insert_restored_session_with_effective(
            grid,
            effective.working_directory.clone(),
            &effective,
        )
        .ok()
    } else {
        set.insert_restored_session(grid, leaf.cwd).ok()
    }
}

fn load_config_values() -> Option<ConfigValues> {
    let path = crate::settings::spawn_config_file_path()?;
    let contents = crate::settings::fs_read::read_capped(&path).ok()?;
    Some(ConfigValues::parse(&contents, |_| {}))
}

/// Test seam: the config values and setting environment a launch resolved
/// on this thread would read.
#[cfg(test)]
pub(crate) fn launch_inputs_for_test() -> (bool, HashMap<&'static str, OsString>) {
    (load_config_values().is_some(), process_env_for_settings())
}

fn process_env_for_settings() -> HashMap<&'static str, OsString> {
    SETTING_ENV_KEYS
        .iter()
        .filter_map(|&key| crate::settings::spawn_env_var(key).map(|value| (key, value)))
        .collect()
}

#[cfg(test)]
mod tests {
    //! Catalog wiring: the connection-manager picker/launch route
    //! data builders. `connection_profile_rows_for_manager` feeds the Connect
    //! picker's profile rows; `profile_display_names` feeds the palette/menu
    //! surfaces. Both must filter by the current platform, sort deterministically
    //! by name, carry the display-name fallback, and surface the connection
    //! reference so the picker can show `-> host` vs `(local)`.
    use super::{
        connection_profile_rows_for_manager, profile_display_names, resolve_local_tab_launch,
    };
    use crate::profiles::{
        LaunchProfile, ProfileCatalog, ProfileCommand, ProfilePlatform, RestoredLaunchOverrides,
    };
    use crate::settings::Settings;
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    #[test]
    fn a_default_profile_that_runs_a_command_is_still_an_ordinary_launch() {
        use super::{asked_to_run_command, resolve_startup_with_catalog};
        use crate::native::options::{NativeCommand, NativeOptions};
        let mut catalog = catalog();
        let mut runs = LaunchProfile::new("runs").expect("profile");
        runs.launch.command = Some(ProfileCommand {
            program: "htop".to_owned(),
            args: Vec::new(),
            preserved: Default::default(),
        });
        catalog.profiles.insert("runs".to_owned(), runs);
        let asked = |options: &NativeOptions, name: &str| {
            let effective = resolve_startup_with_catalog(options, name, &catalog);
            let plan = crate::profiles::LocalLaunchPlan::from_effective(&effective);
            asked_to_run_command(options, Some(&plan))
        };
        let plain = NativeOptions::default();
        assert!(!asked(&plain, "runs"), "the saved default profile");

        let named = |name: &str| NativeOptions {
            profile_name: Some(name.to_owned()),
            ..NativeOptions::default()
        };
        assert!(
            asked(&named("runs"), "runs"),
            "--profile that runs a command"
        );
        assert!(!asked(&named("alpha"), "alpha"), "--profile that does not");
        let command = NativeOptions {
            command: Some(NativeCommand {
                program: "true".into(),
                args: Vec::new(),
            }),
            ..NativeOptions::default()
        };
        assert!(asked_to_run_command(&command, None), "-e");
    }

    fn catalog() -> ProfileCatalog {
        let mut catalog = ProfileCatalog::default();
        // Inserted out of alphabetical order, though the catalog's BTreeMap
        // already iterates by key, so these tests pin the resulting order
        // rather than exercising the sort itself.
        let mut zeta = LaunchProfile::new("zeta").expect("profile");
        zeta.display_name = Some("Zeta Edge".to_owned());
        zeta.connection = Some("edge-host".to_owned());
        catalog.profiles.insert("zeta".to_owned(), zeta);

        // No display_name -> falls back to the name; no connection -> local.
        let alpha = LaunchProfile::new("alpha").expect("profile");
        catalog.profiles.insert("alpha".to_owned(), alpha);
        catalog
    }

    #[test]
    fn connection_rows_sort_by_name_and_carry_label_and_connection() {
        let rows = connection_profile_rows_for_manager(&catalog());
        assert_eq!(rows.len(), 2);
        // Deterministic order by profile name.
        assert_eq!(rows[0].name, "alpha");
        assert_eq!(rows[1].name, "zeta");
        // display_name fallback: absent -> the profile name itself.
        assert_eq!(rows[0].label, "alpha");
        assert_eq!(rows[0].connection, None);
        // Present display_name + connection reference are surfaced verbatim.
        assert_eq!(rows[1].label, "Zeta Edge");
        assert_eq!(rows[1].connection.as_deref(), Some("edge-host"));
    }

    #[test]
    fn profile_display_names_sort_and_fall_back_to_name() {
        let names = profile_display_names(&catalog());
        assert_eq!(
            names,
            vec![
                ("alpha".to_owned(), "alpha".to_owned()),
                ("zeta".to_owned(), "Zeta Edge".to_owned()),
            ],
        );
    }

    #[test]
    fn platform_scoped_profile_is_excluded_from_both_launch_surfaces() {
        // A profile whose platform set names only the two NON-current platforms
        // must not appear in either launch surface. The set is built by cfg so
        // the fixture is genuinely off-platform on Linux, macOS, and Windows
        // alike (an empty set, by contrast, means "applies everywhere").
        #[cfg(target_os = "linux")]
        let others = [ProfilePlatform::Macos, ProfilePlatform::Windows];
        #[cfg(target_os = "macos")]
        let others = [ProfilePlatform::Linux, ProfilePlatform::Windows];
        #[cfg(windows)]
        let others = [ProfilePlatform::Linux, ProfilePlatform::Macos];

        let mut catalog = ProfileCatalog::default();
        let mut scoped = LaunchProfile::new("scoped").expect("profile");
        scoped.platforms = Some(others.into_iter().collect::<BTreeSet<ProfilePlatform>>());
        catalog.profiles.insert("scoped".to_owned(), scoped);
        let mut always = LaunchProfile::new("always").expect("profile");
        always.platforms = None;
        catalog.profiles.insert("always".to_owned(), always);

        let rows = connection_profile_rows_for_manager(&catalog);
        assert_eq!(rows.len(), 1, "the off-platform profile is filtered out");
        assert_eq!(rows[0].name, "always");

        let names = profile_display_names(&catalog);
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].0, "always");
    }

    fn cwd_test_catalog() -> ProfileCatalog {
        let mut catalog = ProfileCatalog::default();
        let mut with_cwd = LaunchProfile::new("with-cwd").expect("profile");
        with_cwd.launch.working_directory = Some("/from/profile".to_owned());
        catalog.profiles.insert("with-cwd".to_owned(), with_cwd);
        let bare = LaunchProfile::new("bare").expect("profile");
        catalog.profiles.insert("bare".to_owned(), bare);
        catalog
    }

    #[test]
    fn pick_default_profile_prefers_workspace_override() {
        assert_eq!(
            super::pick_default_profile_name(Some("work"), Some("global")),
            Some("work")
        );
    }

    #[test]
    fn pick_default_profile_falls_back_to_global() {
        assert_eq!(
            super::pick_default_profile_name(None, Some("global")),
            Some("global")
        );
    }

    #[test]
    fn pick_default_profile_none_when_unset() {
        assert_eq!(super::pick_default_profile_name(None, None), None);
    }

    #[test]
    fn profile_starting_directory_outranks_inherited_pane_cwd() {
        let settings = Settings::default();
        let catalog = cwd_test_catalog();
        let effective = resolve_local_tab_launch(
            &settings,
            &catalog,
            None,
            Some(PathBuf::from("/from/pane")),
            Some("with-cwd"),
            &RestoredLaunchOverrides::default(),
        );
        assert_eq!(
            effective.working_directory,
            Some(PathBuf::from("/from/profile"))
        );
    }

    #[test]
    fn inherited_pane_cwd_falls_back_when_profile_has_no_starting_directory() {
        let settings = Settings::default();
        let catalog = cwd_test_catalog();
        let effective = resolve_local_tab_launch(
            &settings,
            &catalog,
            None,
            Some(PathBuf::from("/from/pane")),
            Some("bare"),
            &RestoredLaunchOverrides::default(),
        );
        assert_eq!(
            effective.working_directory,
            Some(PathBuf::from("/from/pane"))
        );
    }

    #[test]
    fn restored_cwd_outranks_profile_starting_directory() {
        let settings = Settings::default();
        let catalog = cwd_test_catalog();
        let effective = resolve_local_tab_launch(
            &settings,
            &catalog,
            None,
            None,
            None,
            &RestoredLaunchOverrides {
                profile_name: Some("with-cwd".to_owned()),
                working_directory: Some("/from/restored".to_owned()),
                ..RestoredLaunchOverrides::default()
            },
        );
        assert_eq!(
            effective.working_directory,
            Some(PathBuf::from("/from/restored"))
        );
    }

    /// A command-line working directory that is not valid Unicode reaches
    /// the startup plan byte for byte when a profile is selected.
    #[test]
    fn startup_profile_launch_keeps_a_non_unicode_cli_working_directory() {
        #[cfg(unix)]
        let dir = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(b"/odytty-test/\xff-dir"))
        };
        #[cfg(windows)]
        let dir = {
            use std::os::windows::ffi::OsStringExt;
            let wide: Vec<u16> = r"C:\odytty-test\"
                .encode_utf16()
                .chain([0xD800, 0x64])
                .collect();
            PathBuf::from(std::ffi::OsString::from_wide(&wide))
        };
        assert!(dir.to_str().is_none(), "the fixture path is not Unicode");
        let options = crate::native::options::NativeOptions {
            working_directory: Some(dir.clone()),
            ..crate::native::options::NativeOptions::default()
        };
        let mut catalog = ProfileCatalog::default();
        let mut profile = LaunchProfile::new("dev").expect("profile");
        profile.launch.working_directory = Some("/from/profile".to_owned());
        catalog.profiles.insert("dev".to_owned(), profile);
        let effective = super::resolve_startup_with_catalog(&options, "dev", &catalog);
        assert_eq!(effective.working_directory, Some(dir));
        assert_eq!(effective.profile_name.as_deref(), Some("dev"));
    }

    #[test]
    fn missing_cwd_falls_back_to_home_with_warning() {
        // A resolved profile cwd that does not exist must not reach the spawn:
        // it falls back to home and records a warning that names the profile
        // but not the missing path or the fallback path (those strings are logged).
        // Platform twin of `restore_home_dir`: `$HOME` on Unix, `%USERPROFILE%`
        // on Windows. Setting only HOME leaves Windows CI reading the real
        // USERPROFILE and failing the expected-temp assertion.
        let _guard = crate::test_lock::test_env_lock();
        let home = std::env::temp_dir();
        #[cfg(windows)]
        let key = "USERPROFILE";
        #[cfg(not(windows))]
        let key = "HOME";
        /// Restores the variable on drop, pass or fail, before the lock
        /// guard declared above it is released.
        struct Restore(&'static str, Option<std::ffi::OsString>);
        impl Drop for Restore {
            fn drop(&mut self) {
                // SAFETY: still under `test_env_lock` (dropped after this).
                unsafe {
                    match self.1.take() {
                        Some(value) => std::env::set_var(self.0, value),
                        None => std::env::remove_var(self.0),
                    }
                }
            }
        }
        let _restore = Restore(key, std::env::var_os(key));
        // SAFETY: held under `test_env_lock`; `_restore` puts it back.
        unsafe {
            std::env::set_var(key, &home);
        }
        let mut effective = super::resolve_local_tab_launch(
            &Settings::default(),
            &ProfileCatalog::default(),
            None,
            None,
            None,
            &RestoredLaunchOverrides::default(),
        );
        effective.profile_name = Some("dev".to_owned());
        effective.working_directory = Some(PathBuf::from("/nonexistent/odytty/profile/dir"));
        super::apply_missing_cwd_fallback(&mut effective);
        let home_text = home.display().to_string();
        assert_eq!(effective.working_directory, Some(home));
        assert!(
            effective.warnings.iter().any(|w| {
                w.contains("does not exist")
                    && w.contains("dev")
                    && !w.contains("/nonexistent/odytty/profile/dir")
                    && !w.contains(&home_text)
            }),
            "a missing cwd must record a profile notice without either path"
        );
    }

    #[test]
    fn existing_cwd_is_left_untouched_and_warns_nothing() {
        let existing = std::env::temp_dir();
        let mut effective = super::resolve_local_tab_launch(
            &Settings::default(),
            &ProfileCatalog::default(),
            None,
            None,
            None,
            &RestoredLaunchOverrides::default(),
        );
        effective.working_directory = Some(existing.clone());
        let before = effective.warnings.len();
        super::apply_missing_cwd_fallback(&mut effective);
        assert_eq!(effective.working_directory, Some(existing));
        assert_eq!(
            effective.warnings.len(),
            before,
            "an existing cwd warns nothing"
        );
    }

    #[test]
    fn a_command_line_directory_is_explicit_and_an_inherited_one_is_derived() {
        let options = crate::native::options::NativeOptions {
            working_directory: Some(PathBuf::from("/from/cli")),
            ..crate::native::options::NativeOptions::default()
        };
        let mut catalog = ProfileCatalog::default();
        let mut profile = LaunchProfile::new("dev").expect("profile");
        profile.launch.working_directory = Some("/from/profile".to_owned());
        catalog.profiles.insert("dev".to_owned(), profile);
        let startup = super::resolve_startup_with_catalog(&options, "dev", &catalog);
        assert_eq!(
            startup.working_directory_source,
            crate::cwd::DirectorySource::Explicit
        );
        let inherited = resolve_local_tab_launch(
            &Settings::default(),
            &ProfileCatalog::default(),
            None,
            Some(PathBuf::from("/from/osc7")),
            None,
            &RestoredLaunchOverrides::default(),
        );
        assert_eq!(
            inherited.working_directory,
            Some(PathBuf::from("/from/osc7"))
        );
        assert_eq!(
            inherited.working_directory_source,
            crate::cwd::DirectorySource::Derived
        );
    }

    #[test]
    fn a_network_directory_survives_the_missing_directory_fallback_only_when_explicit() {
        use crate::cwd::DirectorySource;
        let share = PathBuf::from(r"\\wsl.localhost\Distro\home");
        let home = PathBuf::from(r"C:\fixture");
        // The Windows rule, injected: a missing local directory is unusable,
        // and a network directory is unusable only when it was not typed.
        let windows_usable = |path: &std::path::Path, source: DirectorySource| {
            crate::cwd::launch_dir_usable_for(path, source, true, |_| false)
        };
        for (source, kept) in [
            (DirectorySource::Explicit, true),
            (DirectorySource::Derived, false),
        ] {
            let mut effective = resolve_local_tab_launch(
                &Settings::default(),
                &ProfileCatalog::default(),
                None,
                None,
                None,
                &RestoredLaunchOverrides::default(),
            );
            effective.working_directory = Some(share.clone());
            effective.working_directory_source = source;
            super::apply_missing_cwd_fallback_with(&mut effective, windows_usable, || {
                Some(home.clone())
            });
            if kept {
                assert_eq!(effective.working_directory, Some(share.clone()));
                assert!(effective.warnings.is_empty(), "{:?}", effective.warnings);
            } else {
                assert_eq!(effective.working_directory, Some(home.clone()));
                assert_eq!(effective.working_directory_source, DirectorySource::Derived);
                assert_eq!(effective.warnings.len(), 1);
            }
        }
        // A missing explicit local directory still falls back.
        let mut effective = resolve_local_tab_launch(
            &Settings::default(),
            &ProfileCatalog::default(),
            None,
            None,
            None,
            &RestoredLaunchOverrides::default(),
        );
        effective.working_directory = Some(PathBuf::from(r"C:\gone"));
        effective.working_directory_source = DirectorySource::Explicit;
        super::apply_missing_cwd_fallback_with(&mut effective, windows_usable, || {
            Some(home.clone())
        });
        assert_eq!(effective.working_directory, Some(home));
        assert_eq!(
            effective.working_directory_source,
            DirectorySource::Derived,
            "the home fallback is never explicit"
        );
    }
}
