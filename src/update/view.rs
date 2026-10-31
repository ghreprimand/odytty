// SPDX-License-Identifier: GPL-3.0-only
//! What the user sees: the update status line, the Settings rows, and the
//! banner text and click zones. Pure functions over plain data, so every
//! surface (Settings, About, banner, palette) says the same thing and is
//! tested without a window.
//!
//! All text here is logical text: one logical line per string, no manual
//! wrapping and no padding. The painters clip at terminal-owner boundaries.

use std::ops::Range;

use super::channel::Channel;
use super::outcome::{Denial, ReleaseOutcome, Trigger};
use super::service::{CheckReport, CheckRun};
use super::version::Version;
use crate::settings::UpdateChecksSource;

/// The environment variable that overrides the stored setting.
pub(crate) const ENV_NAME: &str = "ODYTTY_UPDATE_CHECKS_ENABLED";

/// How the last manual attempt ended, as far as the UI shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ManualOutcome {
    /// A finished check: the report.
    Done(CheckReport),
    /// No request was made, for this reason.
    Denied(Denial),
}

impl ManualOutcome {
    /// Reduce a published manual completion. A dropped attempt shows nothing.
    pub(crate) fn from_run(run: &CheckRun) -> Option<Self> {
        match run {
            CheckRun::Done(report) if report.trigger == Trigger::Manual => {
                Some(Self::Done(report.clone()))
            }
            CheckRun::Denied(denial) => Some(Self::Denied(*denial)),
            CheckRun::Done(_) | CheckRun::Dropped => None,
        }
    }
}

/// Everything the status text depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Inputs {
    /// The update client is compiled into this build.
    pub(crate) compiled: bool,
    /// The effective `update_checks_enabled` and where it came from.
    pub(crate) enabled: bool,
    pub(crate) source: UpdateChecksSource,
    /// A manual or automatic worker is running now.
    pub(crate) checking: bool,
    /// The newest manual outcome held in memory.
    pub(crate) manual: Option<ManualOutcome>,
    /// The cached newer version from automatic checks (already empty while
    /// checks are off), and when it was checked.
    pub(crate) cached: Option<Version>,
    /// Seconds since the last counted check, if any.
    pub(crate) checked_ago: Option<u64>,
    pub(crate) running: Option<Version>,
    pub(crate) skipped: Option<Version>,
    /// The user skipped the version found by the current manual result.
    pub(crate) manual_skipped: bool,
    pub(crate) channel: Channel,
}

/// A newer release the UI can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) version: Version,
    /// The user asked for this result with Check for updates.
    pub(crate) manual: bool,
}

impl Inputs {
    /// The newer release to offer View release and Skip this version for.
    ///
    /// A manual result is held whatever the stored skip says (the user asked,
    /// even for a skipped version and even with automatic checks off), until
    /// the user skips it from this very result. An automatic result is held
    /// only while checks are on and the version was not skipped.
    pub(crate) fn held(&self) -> Option<Held> {
        if let Some(ManualOutcome::Done(report)) = &self.manual
            && let Some(version) = report.newer
        {
            return (!self.manual_skipped).then_some(Held {
                version,
                manual: true,
            });
        }
        let version = self.cached?;
        (self.enabled && self.skipped != Some(version)).then_some(Held {
            version,
            manual: false,
        })
    }

    /// The single status line. Precedence: checking, manual result, automatic
    /// result, then the setting state.
    pub(crate) fn status(&self) -> String {
        if !self.compiled {
            return "Update checks are not available in this build".to_owned();
        }
        if self.checking {
            return "Checking...".to_owned();
        }
        if let Some(manual) = &self.manual
            && let Some(text) = self.manual_text(manual)
        {
            return text;
        }
        if let Some(held) = self.held() {
            return available_text(held.version);
        }
        if let Some(version) = self.cached
            && self.skipped == Some(version)
        {
            return format!("Version {version} skipped");
        }
        if self.enabled {
            match self.checked_ago {
                Some(secs) => format!("Automatic checks are on (checked {})", ago(secs)),
                None => "Automatic checks are on (not checked yet)".to_owned(),
            }
        } else {
            "Automatic checks are off".to_owned()
        }
    }

    fn manual_text(&self, manual: &ManualOutcome) -> Option<String> {
        match manual {
            ManualOutcome::Done(report) => Some(match (&report.result, report.newer) {
                (Err(class), _) => format!("Update check failed. {}", class.describe()),
                (Ok(_), Some(version)) if self.manual_skipped => {
                    format!("Version {version} skipped")
                }
                (Ok(_), Some(version)) => available_text(version),
                (Ok(ReleaseOutcome::Stable(latest)), None) => match self.running {
                    Some(running) if *latest == running => format!(
                        "OdyTTY {running} is the latest release (checked {})",
                        ago(self.checked_ago.unwrap_or(0))
                    ),
                    _ => format!(
                        "No newer release was found (latest is {latest}, checked {})",
                        ago(self.checked_ago.unwrap_or(0))
                    ),
                },
                (Ok(ReleaseOutcome::NotOffered), None) => format!(
                    "No newer release was found (checked {})",
                    ago(self.checked_ago.unwrap_or(0))
                ),
            }),
            ManualOutcome::Denied(denial) => Some(denial_text(*denial)),
        }
    }

    /// Whether the Settings rows `View release` and `Skip this version` exist.
    pub(crate) fn newer_rows(&self) -> Option<Version> {
        self.held().map(|held| held.version)
    }

    /// The effective-value note for the setting row, when the environment
    /// decides it; `None` when the stored value is in charge.
    pub(crate) fn environment_note(&self) -> Option<String> {
        if self.source != UpdateChecksSource::Environment {
            return None;
        }
        Some(if self.enabled {
            format!(
                "Automatic checks are on because {ENV_NAME}=on is set. Unset it to turn them off."
            )
        } else {
            format!(
                "Automatic checks are off because {ENV_NAME}=off is set. Unset it to use the \
                 stored setting."
            )
        })
    }

    /// The "how to update" hint, wrapped by the caller.
    pub(crate) fn step(&self) -> String {
        self.channel.hint()
    }
}

fn available_text(version: Version) -> String {
    format!("OdyTTY {version} is available")
}

/// A manual attempt that made no request, in plain words.
pub(crate) fn denial_text(denial: Denial) -> String {
    match denial {
        Denial::StateUnavailable => {
            "Couldn't check for updates: OdyTTY could not use its state folder.".to_owned()
        }
        Denial::ClockUnavailable => {
            "Couldn't check for updates: the system clock could not be read.".to_owned()
        }
        Denial::ManualCooldown => "Checked a moment ago. Try again in a few seconds.".to_owned(),
        Denial::InFlight => {
            "Another check is already running. Try again in a few seconds.".to_owned()
        }
        Denial::Disabled | Denial::NotDue { .. } => "No check was made.".to_owned(),
    }
}

/// A coarse, human age: never more precise than the data deserves.
pub(crate) fn ago(secs: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    fn plural(count: u64, unit: &str) -> String {
        if count == 1 {
            format!("1 {unit} ago")
        } else {
            format!("{count} {unit}s ago")
        }
    }
    if secs < MINUTE {
        "just now".to_owned()
    } else if secs < HOUR {
        plural(secs / MINUTE, "minute")
    } else if secs < DAY {
        plural(secs / HOUR, "hour")
    } else {
        plural(secs / DAY, "day")
    }
}

/// What the user can ask for from Settings, About, the banner, or the palette.
/// Every action exists as a Settings row; the others are shortcuts to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateAction {
    /// Make one explicit check now (works with automatic checks off).
    CheckNow,
    /// Open the release page of the held newer version.
    ViewRelease,
    /// Skip the held newer version.
    SkipVersion,
    /// Open the install guide.
    InstallGuide,
}

/// The plain data the Settings Updates section renders from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PanelView {
    /// The update client is compiled in; otherwise the section is one line.
    pub(crate) compiled: bool,
    pub(crate) checking: bool,
    pub(crate) status: String,
    /// A newer release is held, so View release and Skip this version exist.
    pub(crate) newer: Option<Version>,
    /// The "how to update" hint.
    pub(crate) step: String,
    /// Set when the environment decides the setting.
    pub(crate) env_note: Option<String>,
}

impl PanelView {
    /// The view before the application has told the panel anything.
    pub(crate) fn initial() -> Self {
        Self {
            compiled: super::service::CLIENT_COMPILED,
            checking: false,
            status: "Automatic checks are off".to_owned(),
            newer: None,
            step: Channel::Other.hint(),
            env_note: None,
        }
    }
}

impl Inputs {
    pub(crate) fn panel_view(&self) -> PanelView {
        PanelView {
            compiled: self.compiled,
            checking: self.checking,
            status: self.status(),
            newer: self.newer_rows(),
            step: self.step(),
            env_note: self.environment_note(),
        }
    }
}

/// A clickable region of the banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BannerZone {
    ViewRelease,
    SkipVersion,
    Dismiss,
}

/// The banner's text and its hit zones, in columns of grid row 0. One function
/// feeds the painter and the hit-test, so they cannot drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BannerLayout {
    pub(crate) text: String,
    /// First column the text is written at.
    pub(crate) origin: usize,
    pub(crate) zones: Vec<(BannerZone, Range<usize>)>,
}

impl BannerLayout {
    pub(crate) fn zone_at(&self, column: usize) -> Option<BannerZone> {
        self.zones
            .iter()
            .find(|(_, range)| range.contains(&column))
            .map(|(zone, _)| *zone)
    }
}

const BANNER_ORIGIN: usize = 1;

/// One piece of banner text and, if it is clickable, its zone.
type Part = (String, Option<BannerZone>);

fn part(text: &str, zone: Option<BannerZone>) -> Part {
    (text.to_owned(), zone)
}

/// The sentence with View release, Skip this version and Dismiss.
fn full_parts(version: Version, dismiss: bool) -> Vec<Part> {
    let mut parts = vec![
        (format!("OdyTTY {version} is available. "), None),
        part("View release", Some(BannerZone::ViewRelease)),
        part(" | ", None),
        part("Skip this version", Some(BannerZone::SkipVersion)),
    ];
    if dismiss {
        parts.push(part(" | ", None));
        parts.push(part("Dismiss", Some(BannerZone::Dismiss)));
    }
    parts
}

/// The short form for narrow windows.
fn short_parts(version: Version) -> Vec<Part> {
    vec![
        (format!("{version} available | "), None),
        part("View", Some(BannerZone::ViewRelease)),
        part(" | ", None),
        part("Skip", Some(BannerZone::SkipVersion)),
    ]
}

fn width_of(parts: &[Part]) -> usize {
    parts.iter().map(|(text, _)| text.chars().count()).sum()
}

/// Lay the banner out for `columns` cells. Wide: the full sentence with all
/// three actions. Narrower: drop `Dismiss` first, then the short form.
pub(crate) fn banner_layout(version: Version, columns: usize) -> BannerLayout {
    let usable = columns.saturating_sub(BANNER_ORIGIN);
    for parts in [full_parts(version, true), full_parts(version, false)] {
        if width_of(&parts) <= usable {
            return assemble(parts);
        }
    }
    // The short form; clipped by the painter if even that does not fit.
    assemble(short_parts(version))
}

fn assemble(parts: Vec<Part>) -> BannerLayout {
    let mut text = String::new();
    let mut zones = Vec::new();
    let mut column = BANNER_ORIGIN;
    for (piece, zone) in parts {
        let width = piece.chars().count();
        if let Some(zone) = zone {
            zones.push((zone, column..column + width));
        }
        text.push_str(&piece);
        column += width;
    }
    BannerLayout {
        text,
        origin: BANNER_ORIGIN,
        zones,
    }
}

/// Every string a user can read about the feature, for the copy guard test.
#[cfg(test)]
pub(crate) fn all_ui_strings() -> Vec<String> {
    use super::outcome::FailureClass;
    let mut out = vec![
        "Update checks are not available in this build".to_owned(),
        "Checking...".to_owned(),
        "Automatic checks are off".to_owned(),
    ];
    for denial in [
        Denial::StateUnavailable,
        Denial::ClockUnavailable,
        Denial::ManualCooldown,
        Denial::InFlight,
        Denial::Disabled,
    ] {
        out.push(denial_text(denial));
    }
    for class in [
        FailureClass::Offline,
        FailureClass::Timeout,
        FailureClass::TlsFailure,
        FailureClass::RateLimited,
        FailureClass::Redirected,
        FailureClass::NoRelease,
        FailureClass::UnexpectedStatus,
        FailureClass::TooLarge,
        FailureClass::Malformed,
        FailureClass::NotStable,
        FailureClass::UrlMismatch,
    ] {
        out.push(class.describe().to_owned());
    }
    out
}
