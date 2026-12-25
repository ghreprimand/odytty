// SPDX-License-Identifier: GPL-3.0-only
//! The question "Check for updates?": key and pointer handling.
//!
//! No answer is selected when it opens. Tab, Left and Right select one; Enter
//! or Space gives the selected answer and does nothing before that; Esc is No
//! thanks; a click on an answer gives it, and a click anywhere else does
//! nothing. There are no letter chords. Only key presses reach here (the
//! application drops repeats and releases before the overlay), so a held Enter
//! from the welcome card cannot answer it.
//!
//! Someone who has not noticed the question may type a command line at it. Any
//! key it has no use for clears the selection, and from then on every key but
//! Esc is ignored until [`QUIET`] has passed without a key press.

use std::time::{Duration, Instant};

use super::contracts::{OverlayInput, OverlayMode, OverlayOutcome};
use super::state::OverlayUi;
use crate::update::card;
use crate::update::consent::{self, CARD, Decision};

/// How long the keyboard must rest after typing before the question's keys
/// work again.
const QUIET: Duration = Duration::from_secs(1);

impl OverlayUi {
    /// Text meant for the shell arrived while the question is open.
    pub(in crate::native) fn note_typing_at_update_question(&mut self, now: Instant) {
        if self.is_update_consent() {
            self.update_consent_focus = None;
            self.update_consent_typed_at = Some(now);
        }
    }

    /// Whether the user is typing, so that this key press is not for the
    /// question. The press keeps it that way for another [`QUIET`].
    pub(in crate::native) fn typing_at_update_question(&mut self, now: Instant) -> bool {
        let typing = self
            .update_consent_typed_at
            .is_some_and(|at| now.saturating_duration_since(at) < QUIET);
        self.update_consent_typed_at = typing.then_some(now);
        typing
    }

    /// Take a key press before the question sees it; true when it was typing.
    /// `input` is `None` for a key no overlay uses.
    pub(in crate::native) fn intercept_update_question_key(
        &mut self,
        input: Option<OverlayInput>,
        now: Instant,
    ) -> bool {
        if input == Some(OverlayInput::Close) {
            return false;
        }
        if self.typing_at_update_question(now) {
            return true;
        }
        let used = match input {
            Some(
                OverlayInput::Up
                | OverlayInput::Down
                | OverlayInput::PageUp
                | OverlayInput::PageDown
                | OverlayInput::Left
                | OverlayInput::Right
                | OverlayInput::Tab
                | OverlayInput::Activate,
            ) => true,
            // Space answers only when an answer is selected.
            Some(OverlayInput::Char(' ')) => self.update_consent_focus.is_some(),
            _ => false,
        };
        if !used {
            self.note_typing_at_update_question(now);
        }
        !used
    }

    /// Open the question with no answer selected.
    pub(in crate::native) fn open_update_consent(&mut self) {
        self.close();
        self.update_card_scroll = 0;
        self.update_card_size = (0, 0);
        self.mode = OverlayMode::UpdateConsent;
        self.open = true;
    }

    /// Whether one of the two update cards is open.
    pub(in crate::native) fn is_update_card(&self) -> bool {
        self.open
            && matches!(
                self.mode,
                OverlayMode::UpdateConsent | OverlayMode::UpdateSteps
            )
    }

    /// The body size an open update card is drawn at. Keeps its scroll offset
    /// inside the card.
    pub(in crate::native) fn set_update_card_size(&mut self, width: usize, height: usize) {
        self.update_card_size = (width, height);
        let max = match (&self.mode, &self.update_steps) {
            (OverlayMode::UpdateSteps, Some(steps)) => steps.max_offset(width, height),
            _ => card::max_offset(&CARD, width, height),
        };
        self.update_card_scroll = self.update_card_scroll.min(max);
    }

    /// Scroll an update card for a scroll key; false for any other key.
    pub(super) fn scroll_update_card(&mut self, input: OverlayInput) -> bool {
        let (width, height) = self.update_card_size;
        let page = height.saturating_sub(1).max(1) as isize;
        let rows = match input {
            OverlayInput::Down => 1,
            OverlayInput::Up => -1,
            OverlayInput::PageDown => page,
            OverlayInput::PageUp => -page,
            _ => return false,
        };
        self.update_card_scroll = self.update_card_scroll.saturating_add_signed(rows);
        self.set_update_card_size(width, height);
        true
    }

    pub(super) fn handle_update_consent_input(&mut self, input: OverlayInput) -> OverlayOutcome {
        if self.scroll_update_card(input) {
            return OverlayOutcome::Consumed;
        }
        let (width, height) = self.update_card_size;
        match input {
            OverlayInput::Left | OverlayInput::Right | OverlayInput::Tab => {
                self.update_consent_focus =
                    Some(consent::next_selection(self.update_consent_focus));
                OverlayOutcome::Consumed
            }
            OverlayInput::Activate | OverlayInput::Char(' ') => {
                let view = card::viewport(
                    &CARD,
                    width,
                    height,
                    self.update_consent_focus,
                    self.update_card_scroll,
                );
                match self.update_consent_focus {
                    Some(decision) if view.buttons_visible() => {
                        self.answer_update_consent(decision)
                    }
                    _ => OverlayOutcome::Consumed,
                }
            }
            OverlayInput::Close => self.answer_update_consent(Decision::KeepOff),
            _ => OverlayOutcome::Consumed,
        }
    }

    pub(super) fn update_consent_click(
        &mut self,
        row_in_body: usize,
        col_in_body: usize,
        body_width: usize,
        body_height: usize,
    ) -> OverlayOutcome {
        self.set_update_card_size(body_width, body_height);
        let view = card::viewport(
            &CARD,
            body_width,
            body_height,
            self.update_consent_focus,
            self.update_card_scroll,
        );
        match view.hit(row_in_body, col_in_body) {
            Some(decision) => self.answer_update_consent(decision),
            None => OverlayOutcome::Consumed,
        }
    }

    fn answer_update_consent(&mut self, decision: Decision) -> OverlayOutcome {
        self.close();
        OverlayOutcome::UpdateConsent(decision)
    }
}
