// SPDX-License-Identifier: GPL-3.0-only
//! The first-launch update-check card: key and pointer handling.
//!
//! Keys: Left, Right and Tab move focus between the two buttons; Enter or
//! Space activates the focused one; Esc is Keep off. Focus starts on Keep off.
//! There are no letter chords. Only key presses reach here (the application
//! drops repeats and releases before the overlay), so a held Enter from the
//! previous card cannot answer it.

use super::contracts::{OverlayInput, OverlayMode, OverlayOutcome};
use super::state::OverlayUi;
use crate::update::consent::{self, Decision};

impl OverlayUi {
    /// Open the card with focus on Keep off. Idempotent: closes first so a
    /// repeated open cannot stack.
    pub(in crate::native) fn open_update_consent(&mut self) {
        self.close();
        self.update_consent_focus = Decision::KeepOff;
        self.update_consent_scroll = 0;
        self.update_consent_size = (0, 0);
        self.mode = OverlayMode::UpdateConsent;
        self.open = true;
    }

    pub(in crate::native) fn set_update_consent_size(&mut self, width: usize, height: usize) {
        self.update_consent_size = (width, height);
        let full = consent::layout(width, height, self.update_consent_focus);
        let available = height.saturating_sub(1);
        self.update_consent_scroll = self
            .update_consent_scroll
            .min(full.lines.len().saturating_sub(available));
    }

    pub(super) fn handle_update_consent_input(&mut self, input: OverlayInput) -> OverlayOutcome {
        let (width, height) = self.update_consent_size;
        match input {
            OverlayInput::Down | OverlayInput::PageDown => {
                self.update_consent_scroll =
                    self.update_consent_scroll
                        .saturating_add(if input == OverlayInput::Down {
                            1
                        } else {
                            height.saturating_sub(1).max(1)
                        });
                self.set_update_consent_size(width, height);
                OverlayOutcome::Consumed
            }
            OverlayInput::Up | OverlayInput::PageUp => {
                self.update_consent_scroll =
                    self.update_consent_scroll
                        .saturating_sub(if input == OverlayInput::Up {
                            1
                        } else {
                            height.saturating_sub(1).max(1)
                        });
                OverlayOutcome::Consumed
            }
            OverlayInput::Left | OverlayInput::Right | OverlayInput::Tab => {
                self.update_consent_focus = self.update_consent_focus.other();
                OverlayOutcome::Consumed
            }
            OverlayInput::Activate | OverlayInput::Char(' ') => {
                let card = consent::viewport(
                    width,
                    height,
                    self.update_consent_focus,
                    self.update_consent_scroll,
                );
                if card.button_row == usize::MAX {
                    OverlayOutcome::Consumed
                } else {
                    self.answer_update_consent(self.update_consent_focus)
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
        self.update_consent_size = (body_width, body_height);
        let card = consent::viewport(
            body_width,
            body_height,
            self.update_consent_focus,
            self.update_consent_scroll,
        );
        match consent::hit(&card, row_in_body, col_in_body) {
            Some(decision) => self.answer_update_consent(decision),
            None => OverlayOutcome::Consumed,
        }
    }

    fn answer_update_consent(&mut self, decision: Decision) -> OverlayOutcome {
        self.close();
        OverlayOutcome::UpdateConsent(decision)
    }
}
