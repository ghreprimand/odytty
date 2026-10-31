// SPDX-License-Identifier: GPL-3.0-only
//! Install-channel detection, for the one-line "how to update" hint.
//!
//! The hint names a package tool only when the evidence ties **the running
//! binary** to that tool. Everything ambiguous gets the neutral text. Detection
//! is a pure function over injected inputs; the production inputs read
//! metadata only (canonicalize, directory existence, symlink targets) and never
//! spawn a process or query a package manager. OdyTTY never downloads,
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

/// File-system facts the detector may ask about. Metadata only.
pub(crate) trait FsProbe {
    /// The canonical form of `path`, or `None` if it cannot be resolved.
    fn canonicalize(&self, path: &Path) -> Option<PathBuf>;
    fn is_dir(&self, path: &Path) -> bool;
    /// The canonical targets of the symbolic links found one level inside each
    /// subdirectory of `dir` (the Homebrew `Caskroom/odytty/<version>/`
    /// layout). Bounded; unreadable entries are skipped.
    fn link_targets_in_subdirs(&self, dir: &Path) -> Vec<PathBuf>;
}

/// How this copy of OdyTTY appears to have been installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    AppImage,
    Scoop,
    HomebrewCask,
    HomebrewFormula,
    /// Everything else, including every ambiguous case.
    Other,
}

/// The install guide, always offered next to the hint.
pub(crate) const INSTALL_GUIDE_URL: &str =
    "https://github.com/ghreprimand/odytty/blob/master/docs/install.md";

const LAG_NOTE: &str = "Package sources can lag a release by a short time.";

impl Channel {
    /// One or two sentences. Never an instruction OdyTTY performs itself.
    pub(crate) fn hint(self) -> String {
        match self {
            Self::AppImage => "Replace the AppImage with the newest release, or update it with \
                               AppImageUpdate (install guide, Updating)."
                .to_owned(),
            Self::Scoop => format!("Run: scoop update, then: scoop update odytty. {LAG_NOTE}"),
            Self::HomebrewCask => format!("Run: brew upgrade --cask odytty. {LAG_NOTE}"),
            Self::HomebrewFormula => format!("Run: brew upgrade odytty. {LAG_NOTE}"),
            Self::Other => "Update the way you installed OdyTTY. The install guide lists the \
                            steps for each method."
                .to_owned(),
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
        Platform::Linux => detect_appimage(env, exe, fs).unwrap_or(Channel::Other),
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

/// Real file-system metadata, bounded.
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
}

/// Detect the channel of the running binary. Metadata reads only.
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
