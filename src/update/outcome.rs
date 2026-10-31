// SPDX-License-Identifier: GPL-3.0-only
//! Shared vocabulary: what started a check, why one did not run, and how one
//! failed.

use super::version::Version;

/// What a valid release response says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReleaseOutcome {
    /// The newest stable release.
    Stable(Version),
    /// A draft or prerelease: the check succeeded, nothing is offered.
    NotOffered,
}

/// What caused a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// The scheduled, consent-gated daily check.
    Auto,
    /// The user pressed Check for updates.
    Manual,
}

/// How a check that reached the network (or tried to) failed. Automatic
/// failures are silent in the UI; manual failures show the class in plain words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "update-check"), allow(dead_code))]
pub(crate) enum FailureClass {
    Offline,
    Timeout,
    TlsFailure,
    RateLimited,
    Redirected,
    NoRelease,
    UnexpectedStatus,
    TooLarge,
    Malformed,
    NotStable,
    UrlMismatch,
}

impl FailureClass {
    /// Plain words for a manual-check result line. Server text is never
    /// included.
    pub(crate) fn describe(self) -> &'static str {
        match self {
            Self::Offline => "Couldn't reach GitHub.",
            Self::Timeout => "The check timed out.",
            Self::TlsFailure => "The secure connection to GitHub failed.",
            Self::RateLimited => "GitHub is limiting requests right now. Try again later.",
            Self::Redirected => "GitHub answered with a redirect, which OdyTTY does not follow.",
            Self::NoRelease => "No release was found.",
            Self::UnexpectedStatus => "GitHub answered with an unexpected status.",
            Self::TooLarge => "GitHub's answer was larger than OdyTTY accepts.",
            Self::Malformed => "GitHub's answer could not be read.",
            Self::NotStable => "The latest release is not a stable version.",
            Self::UrlMismatch => "The release address did not match the expected one.",
        }
    }
}

/// Why no request was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Denial {
    /// Automatic checks are off (or not on in every window).
    Disabled,
    /// The daily cap or the backoff has not elapsed; the next automatic time.
    NotDue { next_at: u64 },
    /// Another attempt (this or another process) is in flight.
    InFlight,
    /// A manual request came within the manual cooldown.
    ManualCooldown,
    /// The state folder could not be locked, read, or written.
    StateUnavailable,
    /// The wall clock could not be read.
    ClockUnavailable,
}
