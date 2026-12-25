// SPDX-License-Identifier: GPL-3.0-only
//! Install-channel detection, and the steps that update each kind of copy.
//!
//! The steps name a package tool only when the evidence ties **the running
//! binary** to that tool. Everything ambiguous gets the neutral text. Detection
//! is a pure function over injected inputs; the production inputs read
//! metadata (canonicalize, directory existence, symlink targets) and one small
//! marker file that OdyTTY's own packages install. They never spawn a process
//! or query a package manager: finding pacman, dpkg or rpm on a system says
//! nothing about how this copy was installed. OdyTTY never downloads,
//! installs, or runs an update tool.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The operating system the evidence is read for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Linux,
    MacOs,
    Windows,
    Other,
}

impl Platform {
    pub(crate) fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Other
        }
    }
}

/// Environment values the AppImage evidence reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChannelEnv {
    pub(crate) appimage: Option<OsString>,
    pub(crate) appdir: Option<OsString>,
}

impl ChannelEnv {
    pub(crate) fn from_process() -> Self {
        Self {
            appimage: std::env::var_os("APPIMAGE"),
            appdir: std::env::var_os("APPDIR"),
        }
    }
}

/// File-system facts the detector may ask about.
pub(crate) trait FsProbe {
    /// The canonical form of `path`, or `None` if it cannot be resolved.
    fn canonicalize(&self, path: &Path) -> Option<PathBuf>;
    fn is_dir(&self, path: &Path) -> bool;
    /// The canonical targets of the symbolic links found one level inside each
    /// subdirectory of `dir` (the Homebrew `Caskroom/odytty/<version>/`
    /// layout). Bounded; unreadable entries are skipped.
    fn link_targets_in_subdirs(&self, dir: &Path) -> Vec<PathBuf>;
    /// The bytes of a regular file of at most `cap` bytes, else `None`.
    fn read_small(&self, path: &Path, cap: usize) -> Option<Vec<u8>>;
}

/// How this copy of OdyTTY appears to have been installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    AppImage,
    Scoop,
    HomebrewCask,
    HomebrewFormula,
    Deb,
    Rpm,
    Aur,
    /// Everything else, including every ambiguous case.
    Other,
}

/// The install guide, always offered next to the steps.
pub(crate) const INSTALL_GUIDE_URL: &str =
    "https://github.com/ghreprimand/odytty/blob/master/docs/install.md";

/// The one-line installer, word for word as in docs/install.md. It installs the
/// newest release over an installed `.deb` or `.rpm`.
const ONE_LINE_INSTALLER: &str =
    "curl -fsSL https://raw.githubusercontent.com/ghreprimand/odytty/master/dist/install.sh | bash";

const THEN: &str = ", then: ";
const NEWLINE: &str = "\n";

const LAG_NOTE: &str = "Package sources can lag a release by a short time.";
const SCRIPT_NOTE: &str = "This downloads the installer script and runs it. The install guide \
                           shows how to check the script first.";
/// The package's dependencies have Fedora names, so zypper refuses it.
const RPM_NOTE: &str = "This downloads the installer script and runs it. The install guide shows \
                        how to check the script first. On openSUSE this package does not install; \
                        use the binary tarball there.";

/// How to update one kind of copy. The How to update card and the Settings
/// Update step row both show this. OdyTTY never runs the commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UpdateSteps {
    /// How this copy was installed, or the whole advice when there is no
    /// command.
    pub(crate) about: &'static str,
    /// Commands to run, in order. Each is in docs/install.md word for word.
    pub(crate) commands: &'static [&'static str],
    /// Anything to know before running them; may be empty.
    pub(crate) note: &'static str,
}

impl UpdateSteps {
    /// The steps as one line, commands last so nothing runs into them.
    pub(crate) fn text(&self) -> String {
        let mut text = self.about.to_owned();
        if !self.note.is_empty() {
            text.push(' ');
            text.push_str(self.note);
        }
        if !self.commands.is_empty() {
            text.push_str(" Run: ");
            text.push_str(&self.commands.join(THEN));
        }
        text
    }

    /// The commands exactly as they are copied, one per line.
    pub(crate) fn copy_text(&self) -> Option<String> {
        (!self.commands.is_empty()).then(|| self.commands.join(NEWLINE))
    }
}

impl Channel {
    pub(crate) fn steps(self) -> UpdateSteps {
        let (about, commands, note): (_, &'static [&'static str], _) = match self {
            Self::AppImage => (
                "This copy is an AppImage. Replace it with the newest release, or update it with \
                 AppImageUpdate (install guide, Updating).",
                &[],
                "",
            ),
            Self::Scoop => (
                "This copy was installed with Scoop.",
                &["scoop update", "scoop update odytty"],
                LAG_NOTE,
            ),
            Self::HomebrewCask => (
                "This copy was installed with Homebrew.",
                &["brew upgrade --cask odytty"],
                LAG_NOTE,
            ),
            Self::HomebrewFormula => (
                "This copy was installed with Homebrew.",
                &["brew upgrade odytty"],
                LAG_NOTE,
            ),
            Self::Deb => (
                "This copy was installed from the .deb package.",
                &[ONE_LINE_INSTALLER],
                SCRIPT_NOTE,
            ),
            Self::Rpm => (
                "This copy was installed from the .rpm package.",
                &[ONE_LINE_INSTALLER],
                RPM_NOTE,
            ),
            Self::Aur => (
                "This copy was installed from the AUR.",
                &["paru -Syu"],
                "This updates the rest of the system too. With yay, run yay -Syu instead. The \
                 install guide has the steps without a helper.",
            ),
            Self::Other => (
                "Update the way you installed OdyTTY. The install guide lists the steps for each \
                 method.",
                &[],
                "",
            ),
        };
        UpdateSteps {
            about,
            commands,
            note,
        }
    }
}

/// Path segments, splitting on both separators so a Windows path is read the
/// same on every host (the detector is tested everywhere).
fn segments(path: &Path) -> Vec<String> {
    path.to_string_lossy()
        .split(['/', '\\'])
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

fn lower(segment: &str) -> String {
    segment.to_ascii_lowercase()
}

fn is_under(path: &Path, root: &Path) -> bool {
    let (path, root) = (segments(path), segments(root));
    !root.is_empty()
        && path.len() > root.len()
        && path.iter().zip(&root).all(|(left, right)| left == right)
}

const BREW_PREFIXES: [&str; 2] = ["/opt/homebrew", "/usr/local"];

/// Decide the channel from injected inputs. `exe` must be the canonical path of
/// the running executable.
pub(crate) fn detect(env: &ChannelEnv, exe: &Path, os: Platform, fs: &dyn FsProbe) -> Channel {
    match os {
        Platform::Linux => detect_appimage(env, exe, fs)
            .or_else(|| detect_package(exe, fs))
            .unwrap_or(Channel::Other),
        Platform::Windows => detect_scoop(exe, fs).unwrap_or(Channel::Other),
        Platform::MacOs => detect_homebrew(exe, fs).unwrap_or(Channel::Other),
        Platform::Other => Channel::Other,
    }
}

fn detect_appimage(env: &ChannelEnv, exe: &Path, fs: &dyn FsProbe) -> Option<Channel> {
    let appimage = env.appimage.as_ref().filter(|value| !value.is_empty())?;
    let appdir = env.appdir.as_ref().filter(|value| !value.is_empty())?;
    let _ = appimage;
    let appdir = fs.canonicalize(Path::new(appdir))?;
    // A deb-installed OdyTTY started from a shell inside an AppImage inherits
    // both variables, but its executable is not under APPDIR.
    is_under(exe, &appdir).then_some(Channel::AppImage)
}

/// Where OdyTTY's own `.deb`, `.rpm` and AUR packages say which one they are,
/// and the only executable that file speaks for.
pub(crate) const PACKAGE_MARKER: &str = "/usr/share/odytty/install-method";
const PACKAGED_EXE: &str = "/usr/bin/odytty";
/// Longer than any known word and its newline.
const MARKER_CAP: usize = 16;

fn detect_package(exe: &Path, fs: &dyn FsProbe) -> Option<Channel> {
    // A copy in /usr/local or a home folder is not the packaged one, whatever
    // another package left behind.
    if exe.to_string_lossy() != PACKAGED_EXE {
        return None;
    }
    let bytes = fs.read_small(Path::new(PACKAGE_MARKER), MARKER_CAP)?;
    match bytes.strip_suffix(b"\n").unwrap_or(&bytes) {
        b"deb" => Some(Channel::Deb),
        b"rpm" => Some(Channel::Rpm),
        b"aur" => Some(Channel::Aur),
        _ => None,
    }
}

fn detect_scoop(exe: &Path, fs: &dyn FsProbe) -> Option<Channel> {
    let text = exe.to_string_lossy();
    let separator = if text.contains('\\') { '\\' } else { '/' };
    let mut parts: Vec<&str> = text.split(['/', '\\']).collect();
    // <root> \ apps \ odytty \ <version> \ odytty.exe
    let file = parts.pop()?;
    let version = parts.pop()?;
    let name = parts.pop()?;
    let apps = parts.pop()?;
    if lower(apps) != "apps"
        || lower(name) != "odytty"
        || version.is_empty()
        || lower(file) != "odytty.exe"
    {
        return None;
    }
    let root = parts.join(&separator.to_string());
    if root.is_empty() {
        return None;
    }
    let shims = PathBuf::from(format!("{root}{separator}shims"));
    fs.is_dir(&shims).then_some(Channel::Scoop)
}

fn detect_homebrew(exe: &Path, fs: &dyn FsProbe) -> Option<Channel> {
    let parts = segments(exe);
    // Formula: <prefix>/Cellar/odytty/<version>/... under a known prefix.
    for prefix in BREW_PREFIXES {
        let prefix_parts = segments(Path::new(prefix));
        let mut rest = parts.iter().map(String::as_str);
        let under_prefix = prefix_parts
            .iter()
            .all(|expected| rest.next() == Some(expected.as_str()));
        if under_prefix
            && rest.next() == Some("Cellar")
            && rest.next() == Some("odytty")
            && rest.next().is_some()
            && rest.next().is_some()
        {
            return Some(Channel::HomebrewFormula);
        }
    }
    // Cask: the running .app bundle is the target of a link inside
    // <prefix>/Caskroom/odytty/<version>/. A stale Caskroom entry, or a direct
    // copy of the app somewhere else, has no link to this bundle.
    let bundle_end = parts.iter().position(|segment| segment.ends_with(".app"))?;
    let bundle: Vec<&String> = parts.iter().take(bundle_end + 1).collect();
    for prefix in BREW_PREFIXES {
        // Built as text with `/`: these are macOS paths whatever the build
        // host, and `Path::join` would insert the host separator (a
        // backslash on Windows), so the probe would ask about a path that
        // cannot exist.
        let caskroom = PathBuf::from(format!("{prefix}/Caskroom/odytty"));
        let linked = fs.link_targets_in_subdirs(&caskroom).iter().any(|target| {
            let target = segments(target);
            target.len() == bundle.len() && target.iter().zip(&bundle).all(|(a, b)| a == *b)
        });
        if linked {
            return Some(Channel::HomebrewCask);
        }
    }
    None
}

/// The real file system, bounded.
pub(crate) struct RealFs;

impl FsProbe for RealFs {
    fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
        std::fs::canonicalize(path).ok()
    }

    fn is_dir(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_dir())
    }

    fn link_targets_in_subdirs(&self, dir: &Path) -> Vec<PathBuf> {
        const MAX_ENTRIES: usize = 32;
        let mut targets = Vec::new();
        let Ok(versions) = std::fs::read_dir(dir) else {
            return targets;
        };
        for version in versions.flatten().take(MAX_ENTRIES) {
            let Ok(entries) = std::fs::read_dir(version.path()) else {
                continue;
            };
            for entry in entries.flatten().take(MAX_ENTRIES) {
                let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
                if is_link && let Ok(target) = std::fs::canonicalize(entry.path()) {
                    targets.push(target);
                }
            }
        }
        targets
    }

    fn read_small(&self, path: &Path, cap: usize) -> Option<Vec<u8>> {
        use std::io::Read;
        // Asked before opening, so a pipe in its place cannot block the open.
        if !std::fs::metadata(path).ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(cap as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() <= cap).then_some(bytes)
    }
}

/// Detect the channel of the running binary. Bounded local reads only.
pub(crate) fn detect_current() -> Channel {
    let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|path| std::fs::canonicalize(path).ok())
    else {
        return Channel::Other;
    };
    detect(
        &ChannelEnv::from_process(),
        &exe,
        Platform::current(),
        &RealFs,
    )
}
