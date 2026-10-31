// SPDX-License-Identifier: GPL-3.0-only
//! Transient, non-blocking native status notices.
//!
//! When an open/reveal spawn fails (a missing or broken opener such as
//! `xdg-open` or `open`), the App raises a short message that paints as a
//! one-row banner over the top of the grid and auto-expires, so the failure is
//! distinguishable from the feature being off. Routine security status reuses
//! the same bounded surface with a neutral tone.
//!
//! * Non-blocking: it never captures focus, pauses the loop, or eats input; it
//!   is a painted row plus a wake deadline.
//! * Open failures only: [`App::spawn_open_or_notice`] sets its notice from the
//!   `Err` arm; the success path never touches it.
//! * Unchanged when absent: both the painter ([`App::paint_open_notice_cells`])
//!   and the cache signature ([`App::open_notice_overlay_signature`]) return
//!   early when `open_notice` is `None`.

/// Failure notice for typed or committed input the session writer refused.
pub(in crate::native) const INPUT_NOT_DELIVERED_NOTICE: &str =
    "Input not delivered: the session is not accepting input";

use std::time::{Duration, Instant};

use crate::core::{Attrs, Cell, Color, Snapshot};

use super::super::render_helpers::NoticeSurface;
use super::interactive_paths::spawn_detached;
use super::{App, OverlayFragment};

/// How long a notice stays on screen before it auto-expires. Long enough to
/// read a one-line failure message, short enough to not linger over the shell.
pub(in crate::native) const NOTICE_DURATION: Duration = Duration::from_millis(4000);

/// A raised notice: message, tone, and the instant used by the auto-expiry
/// clock. Presentation-only.
#[derive(Debug, Clone)]
pub(in crate::native) struct OpenNotice {
    message: String,
    raised_at: Instant,
    tone: NoticeTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeTone {
    Failure,
    Neutral,
}

impl OpenNotice {
    #[cfg(test)]
    pub(in crate::native) fn message_for_test(&self) -> &str {
        &self.message
    }

    #[cfg(test)]
    pub(in crate::native) fn raised_at_for_test(&self) -> Instant {
        self.raised_at
    }
}

impl App {
    /// Spawn an open/reveal `argv` through the single argv-only spawn point and,
    /// on failure, raise a transient [`OpenNotice`]. The success path is
    /// a pure spawn with NO notice - byte-identical to the old behaviour. A
    /// missing opener (`xdg-open`/`open` not found) is the common failure and is
    /// reported with the program name so the user knows what to install/repair.
    pub(in crate::native) fn spawn_open_or_notice(&mut self, argv: &[String]) {
        #[cfg(test)]
        if let Some(opened) = self.test_opened_argv.as_mut() {
            opened.push(argv.to_vec());
            return;
        }
        if let Err(error) = spawn_detached(argv) {
            let program = argv.first().map(String::as_str).unwrap_or("opener");
            let message = if error.kind() == std::io::ErrorKind::NotFound {
                format!("Couldn't open: '{program}' not found (is it installed?)")
            } else {
                format!("Couldn't open: {program} failed: {error}")
            };
            self.raise_open_notice(message);
        }
    }

    /// Raise a transient notice now. Replaces any in-flight notice (the newest
    /// failure is the relevant one) and requests a redraw so the banner appears
    /// without waiting for another event.
    pub(in crate::native) fn raise_open_notice(&mut self, message: String) {
        self.open_notice = Some(OpenNotice {
            message,
            raised_at: Instant::now(),
            tone: NoticeTone::Failure,
        });
        self.request_selection_redraw();
    }

    /// Raise a neutral transient status notice. The caller owns rate limiting;
    /// this keeps the established one-notice, one-expiry-wake bound.
    pub(in crate::native) fn raise_neutral_notice(&mut self, message: String) {
        self.open_notice = Some(OpenNotice {
            message,
            raised_at: Instant::now(),
            tone: NoticeTone::Neutral,
        });
        self.request_selection_redraw();
    }

    /// Show a failure notice when input written to one of this window's
    /// sessions was lost after the write returned (an outbound queue overflow
    /// or an attached session dropping a frame). The count comes from the
    /// session writers; one relaxed load when nothing is pending.
    pub(in crate::native) fn raise_input_not_delivered_notice(&mut self) {
        // Input refused over a dead pipe is refused once per event (a drag
        // reports every motion). The notice already on screen keeps its window:
        // re-raising would extend its expiry and redraw for each event.
        if self.open_notice.as_ref().is_some_and(|notice| {
            notice.tone == NoticeTone::Failure && notice.message == INPUT_NOT_DELIVERED_NOTICE
        }) {
            return;
        }
        self.raise_open_notice(INPUT_NOT_DELIVERED_NOTICE.to_owned());
    }

    pub(in crate::native) fn surface_input_loss(&mut self) {
        let sessions = &self.sessions;
        let lost = crate::native::pty_writer::take_input_loss(|token| sessions.owns_session(token));
        if lost == 0 {
            return;
        }
        self.raise_open_notice(format!(
            "Input lost: {} was not delivered to the session",
            super::format_byte_size(usize::try_from(lost).unwrap_or(usize::MAX)),
        ));
    }

    /// Clear the notice once it has outlived [`NOTICE_DURATION`]. Called from the
    /// frame clock alongside the other transient-overlay updates. No-op when no
    /// notice is in flight (the default path).
    pub(in crate::native) fn update_open_notice(&mut self, now: Instant) {
        if let Some(notice) = self.open_notice.as_ref()
            && now.saturating_duration_since(notice.raised_at) >= NOTICE_DURATION
        {
            self.open_notice = None;
        }
    }

    /// The next wake instant while a notice is visible (its expiry), or `None`
    /// when none is in flight - so an at-rest terminal schedules no extra wakes.
    pub(in crate::native) fn open_notice_deadline(&self) -> Option<Instant> {
        self.open_notice
            .as_ref()
            .map(|notice| notice.raised_at + NOTICE_DURATION)
    }

    /// The update banner owns the row only when higher-priority notices are absent.
    pub(super) fn update_banner_owns_notice_row(&self) -> bool {
        self.open_notice.is_none() && self.osc52_prompt_overlay_signature().is_none()
    }

    /// Render-cache fragment: the live message and its painted surface while a
    /// notice is visible (so the banner repaints when the text or the tone
    /// changes or it clears), `Inert` otherwise.
    /// `Inert` on the default path keeps the geometry-update decision unchanged.
    pub(in crate::native) fn open_notice_overlay_signature(&self) -> OverlayFragment {
        if let Some(prompt) = self.osc52_prompt_overlay_signature() {
            return prompt;
        }
        match self.open_notice.as_ref() {
            Some(notice) => OverlayFragment::OpenNotice {
                text: notice.message.clone(),
                surface: match notice.tone {
                    NoticeTone::Failure => NoticeSurface::Failure,
                    NoticeTone::Neutral => NoticeSurface::Neutral,
                },
            },
            None => match self.update_banner_signature() {
                Some(text) => OverlayFragment::OpenNotice {
                    text,
                    surface: NoticeSurface::Neutral,
                },
                None => OverlayFragment::Inert,
            },
        }
    }

    /// Paint the notice as a single banner row of direct foreground and
    /// background colors across the top of
    /// the grid. No-op when no notice is in flight (the default path emits
    /// nothing, so the frame is byte-identical). Overwrites only row 0 for the
    /// notice's lifetime; the shell content underneath is untouched in the model
    /// and reappears when the banner clears.
    pub(in crate::native) fn paint_open_notice_cells(&self, snapshot: &mut Snapshot) {
        if self.paint_osc52_prompt_cells(snapshot) {
            return;
        }
        let Some(notice) = self.open_notice.as_ref() else {
            // No transient notice: the update banner may own the row.
            self.paint_update_banner_cells(snapshot);
            return;
        };
        let columns = snapshot.dimensions.columns;
        let rows = snapshot.dimensions.rows;
        if columns == 0 || rows == 0 {
            return;
        }
        let attrs = notice_attrs(notice.tone);
        // Fill the whole top row so the banner reads as a solid bar.
        for column in 0..columns {
            snapshot.cells[column] = Cell::new(' ', attrs);
        }
        // Write the message from column 1 by terminal owners (the overlay
        // row painter): controls are dropped, a combining mark or emoji
        // sequence stays one glyph, a wide owner takes a real wide tail, and
        // an owner that does not fit before the right edge is left out whole.
        crate::native::overlay::write_text(
            snapshot,
            0,
            1,
            columns.saturating_sub(1),
            &notice.message,
            attrs,
        );
    }
}

/// Banner attributes: a direct foreground/background pair (no inverse bit) in
/// an attention color. Indexed colors keep it
/// theme-portable (the active palette supplies the actual RGB).
fn notice_attrs(tone: NoticeTone) -> Attrs {
    let mut attrs = Attrs::default();
    match tone {
        NoticeTone::Failure => {
            // Bright-red background and near-black foreground keep failures
            // visually distinct from routine status updates.
            attrs.foreground = Color::Indexed(0);
            attrs.background = Color::Indexed(9);
        }
        NoticeTone::Neutral => {
            attrs.foreground = Color::Indexed(15);
            attrs.background = Color::Indexed(4);
        }
    }
    attrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_duration_is_a_few_seconds() {
        // Sanity bound: long enough to read, short enough to not linger.
        assert!(NOTICE_DURATION >= Duration::from_secs(2));
        assert!(NOTICE_DURATION <= Duration::from_secs(8));
    }

    #[test]
    fn notice_attrs_use_direct_attention_colors() {
        let a = notice_attrs(NoticeTone::Failure);
        assert_eq!(a.background, Color::Indexed(9));
        assert_eq!(a.foreground, Color::Indexed(0));
    }

    #[test]
    fn neutral_notice_uses_status_colors() {
        let a = notice_attrs(NoticeTone::Neutral);
        assert_eq!(a.background, Color::Indexed(4));
        assert_eq!(a.foreground, Color::Indexed(15));
    }
}
