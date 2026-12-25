// SPDX-License-Identifier: GPL-3.0-only
//! Channel detection: a tool is named only on evidence tying the running binary
//! to it; every ambiguous case is the generic text.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::update::channel::{
    Channel, ChannelEnv, FsProbe, INSTALL_GUIDE_URL, PACKAGE_MARKER, Platform, detect,
};

#[derive(Default)]
struct FakeFs {
    files: HashMap<String, Vec<u8>>,
    canonical: HashMap<String, String>,
    dirs: HashSet<String>,
    links: HashMap<String, Vec<String>>,
    /// Every path the detector asked about, in order, exactly as passed.
    asked: RefCell<Vec<String>>,
}

impl FakeFs {
    fn ask(&self, path: &Path) -> String {
        let key = path.to_string_lossy().into_owned();
        self.asked.borrow_mut().push(key.clone());
        key
    }
}

impl FsProbe for FakeFs {
    fn read_small(&self, path: &Path, cap: usize) -> Option<Vec<u8>> {
        self.files
            .get(&path.to_string_lossy().into_owned())
            .filter(|bytes| bytes.len() <= cap)
            .cloned()
    }

    fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
        let key = self.ask(path);
        Some(PathBuf::from(
            self.canonical.get(&key).cloned().unwrap_or(key),
        ))
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.contains(&self.ask(path))
    }

    fn link_targets_in_subdirs(&self, dir: &Path) -> Vec<PathBuf> {
        self.links
            .get(&self.ask(dir))
            .map(|targets| targets.iter().map(PathBuf::from).collect())
            .unwrap_or_default()
    }
}

fn env(appimage: Option<&str>, appdir: Option<&str>) -> ChannelEnv {
    ChannelEnv {
        appimage: appimage.map(OsString::from),
        appdir: appdir.map(OsString::from),
    }
}

fn detect_at(env: &ChannelEnv, exe: &str, os: Platform, fs: &FakeFs) -> Channel {
    detect(env, Path::new(exe), os, fs)
}

#[test]
fn an_appimage_is_named_only_when_the_binary_is_under_appdir() {
    let fs = FakeFs::default();
    let both = env(Some("/home/u/OdyTTY.AppImage"), Some("/tmp/.mount_odyabc"));
    assert_eq!(
        detect_at(
            &both,
            "/tmp/.mount_odyabc/usr/bin/odytty",
            Platform::Linux,
            &fs
        ),
        Channel::AppImage
    );
    // A deb-installed OdyTTY started from a shell inside an AppImage inherits
    // the variables but its executable is elsewhere.
    assert_eq!(
        detect_at(&both, "/usr/bin/odytty", Platform::Linux, &fs),
        Channel::Other
    );
    // A sibling mount whose name merely starts the same is not "under" APPDIR.
    assert_eq!(
        detect_at(
            &both,
            "/tmp/.mount_odyabcd/usr/bin/odytty",
            Platform::Linux,
            &fs
        ),
        Channel::Other
    );
    // Either variable missing or empty is no evidence.
    for partial in [
        env(None, Some("/tmp/.mount_odyabc")),
        env(Some("/x.AppImage"), None),
        env(Some(""), Some("/tmp/.mount_odyabc")),
        env(Some("/x.AppImage"), Some("")),
    ] {
        assert_eq!(
            detect_at(
                &partial,
                "/tmp/.mount_odyabc/usr/bin/odytty",
                Platform::Linux,
                &fs
            ),
            Channel::Other
        );
    }
    // The evidence is Linux-only.
    assert_eq!(
        detect_at(
            &both,
            "/tmp/.mount_odyabc/usr/bin/odytty",
            Platform::MacOs,
            &fs
        ),
        Channel::Other
    );
}

#[test]
fn scoop_needs_the_apps_layout_and_the_shims_folder() {
    let mut fs = FakeFs::default();
    fs.dirs.insert(r"C:\Users\u\scoop\shims".to_owned());
    let none = env(None, None);
    let exe = r"C:\Users\u\scoop\apps\odytty\0.17.5\odytty.exe";
    assert_eq!(
        detect_at(&none, exe, Platform::Windows, &fs),
        Channel::Scoop
    );
    // Verbatim prefix as returned by canonicalize on Windows.
    let mut verbatim = FakeFs::default();
    verbatim
        .dirs
        .insert(r"\\?\C:\Users\u\scoop\shims".to_owned());
    assert_eq!(
        detect_at(
            &none,
            r"\\?\C:\Users\u\scoop\apps\odytty\0.17.5\odytty.exe",
            Platform::Windows,
            &verbatim
        ),
        Channel::Scoop
    );
    // A portable zip with the same file name, no shims folder: generic.
    assert_eq!(
        detect_at(
            &none,
            r"C:\Tools\odytty\odytty.exe",
            Platform::Windows,
            &FakeFs::default()
        ),
        Channel::Other
    );
    // The apps layout without a shims folder is not Scoop's.
    assert_eq!(
        detect_at(&none, exe, Platform::Windows, &FakeFs::default()),
        Channel::Other
    );
    // A different app under Scoop's folder, or a wrong file name.
    for other in [
        r"C:\Users\u\scoop\apps\other\1.0\odytty.exe",
        r"C:\Users\u\scoop\apps\odytty\0.17.5\other.exe",
        r"C:\Users\u\scoop\apps\odytty\odytty.exe",
    ] {
        assert_eq!(
            detect_at(&none, other, Platform::Windows, &fs),
            Channel::Other,
            "{other}"
        );
    }
}

#[test]
fn a_cask_needs_a_link_whose_target_is_the_running_bundle() {
    let none = env(None, None);
    let exe = "/Applications/OdyTTY.app/Contents/MacOS/odytty";
    let mut fs = FakeFs::default();
    fs.links.insert(
        "/opt/homebrew/Caskroom/odytty".to_owned(),
        vec!["/Applications/OdyTTY.app".to_owned()],
    );
    assert_eq!(
        detect_at(&none, exe, Platform::MacOs, &fs),
        Channel::HomebrewCask
    );
    // The Intel prefix works the same way.
    let mut intel = FakeFs::default();
    intel.links.insert(
        "/usr/local/Caskroom/odytty".to_owned(),
        vec!["/Applications/OdyTTY.app".to_owned()],
    );
    assert_eq!(
        detect_at(&none, exe, Platform::MacOs, &intel),
        Channel::HomebrewCask
    );
    // A direct-zip copy in another location next to a cask install: the link
    // points at the other bundle, so this one is not the cask's.
    assert_eq!(
        detect_at(
            &none,
            "/Users/u/Downloads/OdyTTY.app/Contents/MacOS/odytty",
            Platform::MacOs,
            &fs
        ),
        Channel::Other
    );
    // A stale or unrelated Caskroom entry (no link to this bundle).
    let mut stale = FakeFs::default();
    stale.links.insert(
        "/opt/homebrew/Caskroom/odytty".to_owned(),
        vec![
            "/Applications/Old.app".to_owned(),
            "/tmp/elsewhere".to_owned(),
        ],
    );
    assert_eq!(
        detect_at(&none, exe, Platform::MacOs, &stale),
        Channel::Other
    );
    // No Caskroom at all, and a bundle name that only starts the same.
    assert_eq!(
        detect_at(&none, exe, Platform::MacOs, &FakeFs::default()),
        Channel::Other
    );
    assert_eq!(
        detect_at(
            &none,
            "/Applications/OdyTTY.app.bak/Contents/MacOS/odytty",
            Platform::MacOs,
            &fs
        ),
        Channel::Other
    );
    // Other platforms never read cask evidence.
    assert_eq!(detect_at(&none, exe, Platform::Linux, &fs), Channel::Other);
}

#[test]
fn a_formula_needs_the_cellar_path_under_a_known_prefix() {
    let none = env(None, None);
    let fs = FakeFs::default();
    for exe in [
        "/opt/homebrew/Cellar/odytty/0.17.5/bin/odytty",
        "/usr/local/Cellar/odytty/0.17.5/bin/odytty",
    ] {
        assert_eq!(
            detect_at(&none, exe, Platform::MacOs, &fs),
            Channel::HomebrewFormula,
            "{exe}"
        );
    }
    for exe in [
        // A custom prefix is ambiguous.
        "/Users/u/brew/Cellar/odytty/0.17.5/bin/odytty",
        // Another formula, or the Cellar directory itself.
        "/opt/homebrew/Cellar/other/1.0/bin/odytty",
        "/opt/homebrew/Cellar/odytty",
        "/opt/homebrew/bin/odytty",
        // A symlink that was not resolved is not evidence.
        "/usr/local/bin/odytty",
    ] {
        assert_eq!(
            detect_at(&none, exe, Platform::MacOs, &fs),
            Channel::Other,
            "{exe}"
        );
    }
}

#[test]
fn unknown_packages_get_the_generic_text_with_the_guide() {
    let none = env(None, None);
    let fs = FakeFs::default();
    for (exe, os) in [
        ("/usr/bin/odytty", Platform::Linux),
        ("/usr/local/bin/odytty", Platform::Linux),
        ("/home/u/.local/bin/odytty", Platform::Linux),
        ("/home/u/odytty/target/release/odytty", Platform::Linux),
        (r"C:\Program Files\odytty\odytty.exe", Platform::Windows),
        ("/whatever/odytty", Platform::Other),
    ] {
        assert_eq!(detect_at(&none, exe, os, &fs), Channel::Other, "{exe}");
    }
    let generic = Channel::Other.steps();
    assert!(generic.about.contains("install guide"));
    assert!(generic.commands.is_empty() && generic.copy_text().is_none());
    assert!(INSTALL_GUIDE_URL.starts_with("https://github.com/ghreprimand/odytty/"));
}

fn packaged(marker: &[u8]) -> FakeFs {
    let mut fs = FakeFs::default();
    fs.files
        .insert(PACKAGE_MARKER.to_owned(), marker.to_owned());
    fs
}

#[test]
fn our_own_package_marker_names_the_package_and_nothing_else_does() {
    let none = env(None, None);
    let at = |exe, fs: &FakeFs| detect_at(&none, exe, Platform::Linux, fs);
    for (marker, channel) in [
        (&b"deb\n"[..], Channel::Deb),
        (b"rpm\n", Channel::Rpm),
        (b"aur\n", Channel::Aur),
        (b"aur", Channel::Aur),
        (b"", Channel::Other),
        (b"DEB\n", Channel::Other),
        (b"deb\n\n", Channel::Other),
        (b"deb and a great deal more text", Channel::Other),
    ] {
        assert_eq!(at("/usr/bin/odytty", &packaged(marker)), channel);
    }
    // A copy elsewhere is not the one the package installed.
    for exe in ["/usr/local/bin/odytty", "/home/u/.local/bin/odytty"] {
        assert_eq!(at(exe, &packaged(b"deb\n")), Channel::Other, "{exe}");
    }
    // No marker: a home-made package, or one from before the marker existed.
    assert_eq!(at("/usr/bin/odytty", &FakeFs::default()), Channel::Other);
}

#[test]
fn each_package_installs_its_marker_where_the_detector_reads_it() {
    let manifest = include_str!("../../../Cargo.toml");
    let recipe = include_str!("../../../dist/aur/PKGBUILD");
    let relative = PACKAGE_MARKER.trim_start_matches('/');
    assert!(manifest.contains(&format!(
        "[\"dist/linux/install-method/deb\", \"{relative}\", \"644\"]"
    )));
    assert!(manifest.contains(&format!(
        "source = \"dist/linux/install-method/rpm\", dest = \"{PACKAGE_MARKER}\""
    )));
    assert!(recipe.contains(&format!(
        "printf 'aur\\n' | install -Dm644 /dev/stdin \"$pkgdir{PACKAGE_MARKER}\""
    )));
    assert_eq!(
        include_str!("../../../dist/linux/install-method/deb").trim_end(),
        "deb"
    );
    assert_eq!(
        include_str!("../../../dist/linux/install-method/rpm").trim_end(),
        "rpm"
    );
}

#[test]
fn every_command_is_in_the_install_guide_word_for_word() {
    let guide = include_str!("../../../docs/install.md");
    for channel in [
        Channel::AppImage,
        Channel::Scoop,
        Channel::HomebrewCask,
        Channel::HomebrewFormula,
        Channel::Deb,
        Channel::Rpm,
        Channel::Aur,
        Channel::Other,
    ] {
        let steps = channel.steps();
        for command in steps.commands {
            assert!(guide.contains(command), "docs/install.md lacks {command}");
            assert!(steps.text().contains(command), "{channel:?}");
        }
        assert!(!steps.text().contains('\u{2014}'), "{channel:?}");
    }
    assert!(guide.contains("AppImageUpdate") && guide.contains("yay -Syu"));
    assert_eq!(
        Channel::Scoop.steps().text(),
        "This copy was installed with Scoop. Package sources can lag a release by a short time. \
         Run: scoop update, then: scoop update odytty"
    );
    assert_eq!(
        Channel::Scoop.steps().copy_text().as_deref(),
        Some("scoop update\nscoop update odytty")
    );
}

#[test]
fn probes_use_the_target_platforms_paths_on_every_build_host() {
    // The detector decides for the `Platform` it is given, so the paths it
    // asks the file system about must not change with the build host. A host
    // separator would make a macOS probe ask about `/opt/homebrew\Caskroom`
    // on a Windows build host, which is how the cask case once failed there.
    let none = env(None, None);
    let mac = FakeFs::default();
    assert_eq!(
        detect_at(
            &none,
            "/Applications/OdyTTY.app/Contents/MacOS/odytty",
            Platform::MacOs,
            &mac
        ),
        Channel::Other
    );
    assert_eq!(
        *mac.asked.borrow(),
        [
            "/opt/homebrew/Caskroom/odytty",
            "/usr/local/Caskroom/odytty"
        ]
    );

    let windows = FakeFs::default();
    for exe in [
        r"C:\Users\u\scoop\apps\odytty\0.17.5\odytty.exe",
        r"\\?\C:\Users\u\scoop\apps\odytty\0.17.5\odytty.exe",
    ] {
        assert_eq!(
            detect_at(&none, exe, Platform::Windows, &windows),
            Channel::Other
        );
    }
    assert_eq!(
        *windows.asked.borrow(),
        [r"C:\Users\u\scoop\shims", r"\\?\C:\Users\u\scoop\shims"]
    );

    let linux = FakeFs::default();
    let both = env(Some("/home/u/OdyTTY.AppImage"), Some("/tmp/.mount_odyabc"));
    assert_eq!(
        detect_at(
            &both,
            "/tmp/.mount_odyabc/usr/bin/odytty",
            Platform::Linux,
            &linux
        ),
        Channel::AppImage
    );
    assert_eq!(*linux.asked.borrow(), ["/tmp/.mount_odyabc"]);
}

#[test]
fn production_path_building_never_uses_the_host_separator() {
    // Structural guard for the same rule, so a regression is caught on every
    // host and not only on the one whose separator differs. Production code
    // builds probe paths as text in the target platform's form; `Path::join`,
    // `PathBuf::push`, and `MAIN_SEPARATOR` all follow the build host. A path
    // joined with a string literal is the pattern this rejects.
    let source = include_str!("../channel.rs");
    let code: Vec<&str> = source
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect();
    for (index, line) in code.iter().enumerate() {
        for forbidden in [".join(\"", "MAIN_SEPARATOR", "Path::join", "PathBuf::push"] {
            assert!(
                !line.contains(forbidden),
                "src/update/channel.rs:{}: {forbidden} builds a host-dependent path",
                index + 1
            );
        }
    }
}
