// SPDX-License-Identifier: GPL-3.0-only
//! The question "Check for updates?": its words, its two answers, and who is
//! asked.
//!
//! It is asked once of everyone who has not chosen yet, at an ordinary launch.
//! No answer is selected when it opens, the first Tab or arrow selects No
//! thanks, and typing clears the selection, so keys meant for the shell cannot
//! turn checks on. Escape means No thanks; a click outside the card does
//! nothing.

use super::card::{Button, Card};

pub(crate) const TITLE: &str = "Check for updates?";

/// Paragraphs of the card, in order. The full privacy text (the request name,
/// proxies, cookies) is in docs/features.md and docs/install.md.
pub(crate) const PARAGRAPHS: &[&str] = &[
    "OdyTTY can look for a new version once a day and tell you when there is one. It never \
     downloads or installs an update.",
    "It asks GitHub (api.github.com) for the latest version number. GitHub sees your network \
     address, as with any website you visit, and that OdyTTY is asking. OdyTTY sends nothing \
     about you, your system or your terminal.",
    "Checks stay off unless you say yes. You can change this any time in Settings, Updates.",
];

pub(crate) const YES: &str = "Yes, check for updates";
pub(crate) const NO: &str = "No thanks";

/// The two answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Enable,
    KeepOff,
}

pub(crate) const CARD: Card<'static, Decision> = Card {
    paragraphs: PARAGRAPHS,
    buttons: &[
        Button {
            action: Decision::Enable,
            label: YES,
            short: "Yes",
        },
        Button {
            action: Decision::KeepOff,
            label: NO,
            short: NO,
        },
    ],
    keys: "Click, or press Tab and then Enter. Esc means No thanks.",
    escape: NO,
};

/// The selection after Tab, Left or Right. The first of these always selects
/// No thanks: a stray Tab and Enter meant for the shell must not turn checks
/// on.
pub(crate) fn next_selection(current: Option<Decision>) -> Decision {
    match current {
        None | Some(Decision::Enable) => Decision::KeepOff,
        Some(Decision::KeepOff) => Decision::Enable,
    }
}

/// Everything that must hold for the question to be asked. Any `false` (or a
/// set environment variable) means it is not, with checks left off and
/// Settings still available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Eligibility {
    /// The launch window of an ordinary launch: not `-e`, not a `--profile` that
    /// runs a command, not an attach, not a later window. A saved default
    /// profile that runs a command is still an ordinary launch.
    pub(crate) ordinary_launch: bool,
    /// Something was typed or pasted into this window's terminal.
    pub(crate) typed: bool,
    /// The state file was read and holds no showing and no answer.
    pub(crate) unanswered: bool,
    /// `update_checks_enabled` is not written in the config file, on or off,
    /// and the file could be read (or does not exist).
    pub(crate) setting_unwritten: bool,
    /// This process holds the primary-instance lock.
    pub(crate) primary: bool,
    /// The window is not a provisional drag destination.
    pub(crate) provisional: bool,
    /// `ODYTTY_UPDATE_CHECKS_ENABLED` is set, either way: an explicit decision.
    pub(crate) env_set: bool,
    /// The update client is compiled in.
    pub(crate) compiled: bool,
}

impl Eligibility {
    pub(crate) fn asks(&self) -> bool {
        self.ordinary_launch
            && !self.typed
            && self.unanswered
            && self.setting_unwritten
            && self.primary
            && !self.provisional
            && !self.env_set
            && self.compiled
    }
}
