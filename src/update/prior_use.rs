// SPDX-License-Identifier: GPL-3.0-only
//! The prior-use snapshot: has OdyTTY run on this machine before?
//!
//! A missing config file alone is not evidence of a new install: startup itself
//! creates OdyTTY state (the log folder, session and workspace files). The
//! snapshot is therefore taken once, as the first thing `main` does and before
//! logging or anything else can create or rotate that state, and is read later
//! as a plain value.
//!
//! The inputs are existence checks only (`Path::try_exists`) on four places:
//! the config file, the config folder, the state and log folder, and the saved
//! workspace file. Nothing is opened, read, listed, written, or logged beyond a
//! one-word outcome per place; no path or file name is ever recorded.
//!
//! - any place exists: [`PriorUse::Prior`];
//! - else any check failed or any place could not be resolved:
//!   [`PriorUse::Indeterminate`];
//! - else every place is known to be absent: [`PriorUse::FreshKnown`].
//!
//! Only `FreshKnown` can lead to the first-launch consent card; the other two
//! never do (Settings still offers the control). The check is conservative on
//! purpose: deleting every OdyTTY file can make a machine look fresh again,
//! and a first launch that ends before the welcome card is dismissed leaves a
//! log folder behind that makes the next launch look used.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The saved-workspace file name in the state folder. The persistence layer
/// uses this same constant, so the snapshot cannot drift from the file it asks
/// about.
pub(crate) const WORKSPACES_FILE: &str = "workspaces.json";

/// What the snapshot found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PriorUse {
    Prior,
    Indeterminate,
    FreshKnown,
}

/// One-word outcome per place, for the single debug log line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Exists,
    Absent,
    Error,
    Unresolved,
}

impl Outcome {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Exists => "exists",
            Self::Absent => "absent",
            Self::Error => "error",
            Self::Unresolved => "unresolved",
        }
    }
}

/// The result and the outcomes behind it, in the order: config file, config
/// folder, state folder, workspace file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) result: PriorUse,
    pub(crate) outcomes: [Outcome; 4],
}

/// Existence check, injected so tests need no file system.
pub(crate) trait ExistsProbe {
    fn try_exists(&self, path: &Path) -> io::Result<bool>;
}

/// The real check: metadata only.
pub(crate) struct RealExists;

impl ExistsProbe for RealExists {
    fn try_exists(&self, path: &Path) -> io::Result<bool> {
        path.try_exists()
    }
}

/// Classify the four places. `None` is a place that could not be resolved.
pub(crate) fn classify(places: [Option<PathBuf>; 4], probe: &dyn ExistsProbe) -> Snapshot {
    let outcomes = places.map(|place| match place {
        None => Outcome::Unresolved,
        Some(path) => match probe.try_exists(&path) {
            Ok(true) => Outcome::Exists,
            Ok(false) => Outcome::Absent,
            Err(_) => Outcome::Error,
        },
    });
    let result = if outcomes.contains(&Outcome::Exists) {
        PriorUse::Prior
    } else if outcomes
        .iter()
        .any(|outcome| matches!(outcome, Outcome::Error | Outcome::Unresolved))
    {
        PriorUse::Indeterminate
    } else {
        PriorUse::FreshKnown
    };
    Snapshot { result, outcomes }
}

/// The four places on this machine, resolved without creating anything.
pub(crate) fn real_places() -> [Option<PathBuf>; 4] {
    let state_dir = crate::logging::state_log_dir();
    [
        crate::settings::config_file_path(),
        crate::settings::config_dir(),
        Some(state_dir.clone()),
        Some(state_dir.join(WORKSPACES_FILE)),
    ]
}

static CAPTURED: OnceLock<Snapshot> = OnceLock::new();

/// Take the snapshot. Called first in `main`; later calls keep the first
/// result. Reads existence only.
pub(crate) fn capture() {
    let _ = CAPTURED.get_or_init(|| classify(real_places(), &RealExists));
}

/// The captured snapshot. A process that never captured one (a test, another
/// binary) reads as indeterminate, which never shows the card.
pub(crate) fn captured() -> Snapshot {
    CAPTURED.get().copied().unwrap_or(Snapshot {
        result: PriorUse::Indeterminate,
        outcomes: [Outcome::Unresolved; 4],
    })
}
