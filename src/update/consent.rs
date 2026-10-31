// SPDX-License-Identifier: GPL-3.0-only
//! The first-launch consent card: its words, its layout for any window size,
//! and which button a click lands on.
//!
//! The words are logical text, wrapped at layout time to the width given, so
//! the full disclosure remains available in a scrollable view. The choices
//! are inactive until they fit and are visible. Escape keeps checks off.
//!
//! Showing the card is decided elsewhere (`prior_use`, the saved notice state,
//! the primary-instance rule, the environment); this module only describes it.

use std::ops::Range;

pub(crate) const TITLE: &str = "Check for updates?";

/// Paragraphs of the full card, in order.
pub(crate) const PARAGRAPHS: &[&str] = &[
    "OdyTTY can check for a newer release once a day and show a notice. This is off unless you \
     turn it on.",
    "It asks api.github.com for the public record of the latest OdyTTY release, a small amount \
     of release information, and reads only the version number from it. No update is \
     downloaded or installed.",
    "Visible to GitHub: your network address, the time of the request, and OdyTTY's fixed name \
     for the request (OdyTTY-update-check). A proxy or network operator on the path can see \
     that api.github.com was contacted.",
    "Not sent: terminal content, usage data, your OdyTTY version, your system, or any user or \
     device identifier supplied by OdyTTY. OdyTTY stores no cookies.",
    "Change this any time in Settings, Updates.",
];

/// The same full disclosure without paragraph gaps when space is limited.
pub(crate) const COMPACT: &[&str] = PARAGRAPHS;

pub(crate) const KEEP_OFF: &str = "Keep off";
pub(crate) const ENABLE: &str = "Enable checks";

/// The two answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    KeepOff,
    Enable,
}

impl Decision {
    /// Left/Right/Tab move between the two buttons.
    pub(crate) fn other(self) -> Self {
        match self {
            Self::KeepOff => Self::Enable,
            Self::Enable => Self::KeepOff,
        }
    }
}

/// The card laid out for a body size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CardLayout {
    /// Every body row, ending with the button row.
    pub(crate) lines: Vec<String>,
    /// Index of the button row (always the last line).
    pub(crate) button_row: usize,
    /// Body columns of the two buttons.
    pub(crate) keep_off: Range<usize>,
    pub(crate) enable: Range<usize>,
    /// Paragraph gaps were removed to make better use of space.
    pub(crate) compact: bool,
}

/// Word-wrap `text` to `width` columns (at least 12).
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(12);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let word_len = word.chars().count();
        let separator = usize::from(!current.is_empty());
        if current.chars().count() + separator + word_len > width && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if word_len > width {
            // A word longer than the row: break it so nothing is lost.
            let mut chunk = String::new();
            for ch in word.chars() {
                if chunk.chars().count() == width {
                    lines.push(std::mem::take(&mut chunk));
                }
                chunk.push(ch);
            }
            current = chunk;
            continue;
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn button(label: &str, focused: bool) -> String {
    if focused {
        format!("[>{label}<]")
    } else {
        format!("[ {label} ]")
    }
}

fn wrapped(paragraphs: &[&str], width: usize, gap: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, paragraph) in paragraphs.iter().enumerate() {
        if gap && index > 0 {
            lines.push(String::new());
        }
        lines.extend(wrap(paragraph, width));
    }
    lines
}

/// Lay the card out for a body `body_width` columns by `body_height` rows,
/// with `focus` on one button.
pub(crate) fn layout(body_width: usize, body_height: usize, focus: Decision) -> CardLayout {
    let mut compact = false;
    let mut lines = wrapped(PARAGRAPHS, body_width, true);
    // The buttons sit after a blank row.
    if lines.len() + 2 > body_height {
        compact = true;
        lines = wrapped(COMPACT, body_width, false);
    }
    lines.push(String::new());
    let keep_text = button(KEEP_OFF, focus == Decision::KeepOff);
    let enable_text = button(ENABLE, focus == Decision::Enable);
    let gap = "   ";
    let keep_off = 0..keep_text.chars().count();
    let enable_start = keep_off.end + gap.len();
    let enable = enable_start..enable_start + enable_text.chars().count();
    lines.push(format!("{keep_text}{gap}{enable_text}"));
    CardLayout {
        button_row: lines.len() - 1,
        lines,
        keep_off,
        enable,
        compact,
    }
}

/// A bounded view of the full disclosure. Arrow keys scroll the logical rows.
pub(crate) fn viewport(width: usize, height: usize, focus: Decision, offset: usize) -> CardLayout {
    let full = layout(width, height, focus);
    if full.lines.len() <= height && full.enable.end <= width {
        return full;
    }
    let available = height.saturating_sub(1);
    let max_offset = full.lines.len().saturating_sub(available);
    let offset = offset.min(max_offset);
    let end = offset.saturating_add(available).min(full.lines.len());
    let mut lines: Vec<String> = full
        .lines
        .get(offset..end)
        .unwrap_or_default()
        .iter()
        .map(|line| line.chars().take(width).collect())
        .collect();
    if height > 0 {
        let hint = if full.enable.end > width {
            "Resize; Esc keeps off"
        } else if end < full.lines.len() {
            "Down/wheel: more; Esc: off"
        } else {
            "Up/wheel: review; Esc: off"
        };
        lines.push(hint.chars().take(width).collect());
    }
    let buttons_visible =
        full.enable.end <= width && full.button_row >= offset && full.button_row < end;
    CardLayout {
        lines,
        button_row: if buttons_visible {
            full.button_row - offset
        } else {
            usize::MAX
        },
        keep_off: full.keep_off,
        enable: full.enable,
        compact: full.compact,
    }
}

/// Which button, if any, a click at body (`row`, `col`) lands on.
pub(crate) fn hit(layout: &CardLayout, row: usize, col: usize) -> Option<Decision> {
    if row != layout.button_row {
        return None;
    }
    if layout.keep_off.contains(&col) {
        Some(Decision::KeepOff)
    } else if layout.enable.contains(&col) {
        Some(Decision::Enable)
    } else {
        None
    }
}

/// Everything that must hold for the card to be offered. Each field is one row
/// of the first-launch failure table; any `false` (or a set environment
/// variable) means no card, with checks left off and Settings still available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Eligibility {
    /// The prior-use snapshot found no OdyTTY state anywhere, with every check
    /// answered (see `prior_use`).
    pub(crate) fresh_known: bool,
    /// The config file did not exist when this process started (the welcome
    /// card opened for that reason, not because it was forced).
    pub(crate) config_absent_at_start: bool,
    /// No saved notice state yet.
    pub(crate) notice_absent: bool,
    /// This process holds the primary-instance lock.
    pub(crate) primary: bool,
    /// The window is not a provisional drag destination.
    pub(crate) provisional: bool,
    /// `ODYTTY_UPDATE_CHECKS_ENABLED` is set, either way: an explicit decision.
    pub(crate) env_set: bool,
    /// The config path resolves, so an answer can be saved.
    pub(crate) config_path_resolvable: bool,
    /// The update client is compiled in.
    pub(crate) compiled: bool,
}

impl Eligibility {
    pub(crate) fn offers_card(&self) -> bool {
        self.fresh_known
            && self.config_absent_at_start
            && self.notice_absent
            && self.primary
            && !self.provisional
            && !self.env_set
            && self.config_path_resolvable
            && self.compiled
    }
}
