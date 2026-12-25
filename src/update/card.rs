// SPDX-License-Identifier: GPL-3.0-only
//! The layout shared by the two update cards (the question and How to update):
//! wrapped paragraphs over one row of buttons, for any window size.
//!
//! The words are logical text, wrapped at layout time to the width given. When
//! they do not fit, the card scrolls. The buttons work only while the whole
//! button row is visible, so nobody answers a card they cannot read.

use std::ops::Range;

/// One button: what it does, its label, and the label for a narrow window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Button<T> {
    pub(crate) action: T,
    pub(crate) label: &'static str,
    pub(crate) short: &'static str,
}

/// The words and buttons of a card.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Card<'a, T> {
    /// Paragraphs, in order. A paragraph that starts with a space (a command)
    /// keeps that indent on every wrapped row.
    pub(crate) paragraphs: &'a [&'a str],
    pub(crate) buttons: &'a [Button<T>],
    /// One row under the buttons naming the keys, shown when there is room.
    pub(crate) keys: &'a str,
    /// What Esc does, for the row shown while the buttons are out of view.
    pub(crate) escape: &'a str,
}

/// A card laid out for a body size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CardLayout<T> {
    pub(crate) lines: Vec<String>,
    /// Index of the button row, or `usize::MAX` while it is out of view.
    pub(crate) button_row: usize,
    /// Each button and its body columns, in order.
    pub(crate) buttons: Vec<(T, Range<usize>)>,
    /// Paragraph gaps were removed to make better use of space.
    pub(crate) compact: bool,
}

impl<T: Copy + PartialEq> CardLayout<T> {
    /// Which button, if any, a click at body (`row`, `col`) lands on.
    pub(crate) fn hit(&self, row: usize, col: usize) -> Option<T> {
        if row != self.button_row {
            return None;
        }
        self.buttons
            .iter()
            .find(|(_, columns)| columns.contains(&col))
            .map(|(action, _)| *action)
    }

    pub(crate) fn buttons_visible(&self) -> bool {
        self.button_row != usize::MAX
    }

    fn buttons_end(&self) -> usize {
        self.buttons.last().map_or(0, |(_, columns)| columns.end)
    }
}

/// Word-wrap `text` to `width` columns (at least 12), keeping its indent.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let indent = text.len() - text.trim_start_matches(' ').len();
    let width = width.max(12) - indent.min(4);
    let indent = " ".repeat(indent.min(4));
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
        .into_iter()
        .map(|line| format!("{indent}{line}"))
        .collect()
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

/// The button row and each button's columns, with full or short labels.
fn button_row<T: Copy + PartialEq>(
    buttons: &[Button<T>],
    focus: Option<T>,
    short: bool,
) -> (String, Vec<(T, Range<usize>)>) {
    let mut text = String::new();
    let mut columns = Vec::new();
    for button in buttons {
        if !text.is_empty() {
            text.push_str(if short { " " } else { "   " });
        }
        let start = text.chars().count();
        let label = if short { button.short } else { button.label };
        if focus == Some(button.action) {
            text.push_str(&format!("[>{label}<]"));
        } else {
            text.push_str(&format!("[ {label} ]"));
        }
        columns.push((button.action, start..text.chars().count()));
    }
    (text, columns)
}

/// Lay a card out in full for a body `width` columns by `height` rows, with
/// `focus` on one button or on none.
pub(crate) fn layout<T: Copy + PartialEq>(
    card: &Card<'_, T>,
    width: usize,
    height: usize,
    focus: Option<T>,
) -> CardLayout<T> {
    let mut compact = false;
    let mut lines = wrapped(card.paragraphs, width, true);
    // The buttons sit after a blank row.
    if lines.len() + 2 > height {
        compact = true;
        lines = wrapped(card.paragraphs, width, false);
    }
    lines.push(String::new());
    let (mut text, mut buttons) = button_row(card.buttons, focus, false);
    if text.chars().count() > width {
        (text, buttons) = button_row(card.buttons, focus, true);
    }
    let button_row = lines.len();
    lines.push(text);
    if lines.len() + 2 <= height && card.keys.chars().count() <= width {
        lines.push(String::new());
        lines.push(card.keys.to_owned());
    }
    CardLayout {
        lines,
        button_row,
        buttons,
        compact,
    }
}

/// The part of the card a body shows when scrolled by `offset` rows. The whole
/// card when it fits.
pub(crate) fn viewport<T: Copy + PartialEq>(
    card: &Card<'_, T>,
    width: usize,
    height: usize,
    focus: Option<T>,
    offset: usize,
) -> CardLayout<T> {
    let full = layout(card, width, height, focus);
    let fits_across = full.buttons_end() <= width;
    if full.lines.len() <= height && fits_across {
        return full;
    }
    let available = height.saturating_sub(1);
    let offset = offset.min(full.lines.len().saturating_sub(available));
    let end = offset.saturating_add(available).min(full.lines.len());
    let mut lines: Vec<String> = full
        .lines
        .get(offset..end)
        .unwrap_or_default()
        .iter()
        .map(|line| line.chars().take(width).collect())
        .collect();
    if height > 0 {
        let escape = card.escape;
        let hint = if !fits_across {
            format!("Resize; Esc: {escape}")
        } else if end < full.lines.len() {
            format!("Down/wheel: more; Esc: {escape}")
        } else {
            format!("Up/wheel: review; Esc: {escape}")
        };
        lines.push(hint.chars().take(width).collect());
    }
    let visible = fits_across && (offset..end).contains(&full.button_row);
    CardLayout {
        lines,
        button_row: if visible {
            full.button_row - offset
        } else {
            usize::MAX
        },
        buttons: full.buttons,
        compact: full.compact,
    }
}

/// The largest useful scroll offset for a body of this size.
pub(crate) fn max_offset<T: Copy + PartialEq>(
    card: &Card<'_, T>,
    width: usize,
    height: usize,
) -> usize {
    layout(card, width, height, None)
        .lines
        .len()
        .saturating_sub(height.saturating_sub(1))
}
