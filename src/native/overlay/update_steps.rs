// SPDX-License-Identifier: GPL-3.0-only
//! The How to update card: the steps for this copy, a button that copies the
//! command, and one that opens the install guide. OdyTTY never runs the
//! command.
//!
//! It is opened only by the user (the update notice, Settings, the palette),
//! so its first button is selected. Copying and opening the guide leave the
//! card open; Esc and Close close it.

use super::contracts::{OverlayInput, OverlayMode, OverlayOutcome};
use super::state::OverlayUi;
use crate::update::card::{self, Button, Card, CardLayout};
use crate::update::channel::UpdateSteps;
use crate::update::view::UpdateAction;

pub(super) const TITLE: &str = "How to update";

/// The card's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native) enum StepsButton {
    Copy,
    Guide,
    Close,
}

/// The open card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UpdateStepsCard {
    pub(super) steps: UpdateSteps,
    pub(super) focus: StepsButton,
    pub(super) copied: bool,
}

impl UpdateStepsCard {
    fn new(steps: UpdateSteps) -> Self {
        let focus = if steps.commands.is_empty() {
            StepsButton::Guide
        } else {
            StepsButton::Copy
        };
        Self {
            steps,
            focus,
            copied: false,
        }
    }

    fn buttons(&self) -> Vec<Button<StepsButton>> {
        let mut buttons = Vec::new();
        if !self.steps.commands.is_empty() {
            buttons.push(if self.copied {
                Button {
                    action: StepsButton::Copy,
                    label: "Copied",
                    short: "Copied",
                }
            } else {
                Button {
                    action: StepsButton::Copy,
                    label: "Copy command",
                    short: "Copy",
                }
            });
        }
        buttons.push(Button {
            action: StepsButton::Guide,
            label: "Install guide",
            short: "Guide",
        });
        buttons.push(Button {
            action: StepsButton::Close,
            label: "Close",
            short: "Close",
        });
        buttons
    }

    /// Run `use_card` on this card's words and buttons.
    fn with_card<R>(&self, use_card: impl FnOnce(&Card<'_, StepsButton>) -> R) -> R {
        let commands: Vec<String> = self
            .steps
            .commands
            .iter()
            .map(|command| format!("  {command}"))
            .collect();
        let about = if commands.is_empty() {
            self.steps.about.to_owned()
        } else {
            format!("{} To update it, run:", self.steps.about)
        };
        let mut paragraphs = vec![about.as_str()];
        paragraphs.extend(commands.iter().map(String::as_str));
        if !self.steps.note.is_empty() {
            paragraphs.push(self.steps.note);
        }
        use_card(&Card {
            paragraphs: &paragraphs,
            buttons: &self.buttons(),
            keys: "Tab moves, Enter presses, Esc closes.",
            escape: "close",
        })
    }

    pub(super) fn viewport(
        &self,
        width: usize,
        height: usize,
        offset: usize,
    ) -> CardLayout<StepsButton> {
        self.with_card(|card| card::viewport(card, width, height, Some(self.focus), offset))
    }

    pub(super) fn max_offset(&self, width: usize, height: usize) -> usize {
        self.with_card(|card| card::max_offset(card, width, height))
    }

    fn move_focus(&mut self, forward: bool) {
        let buttons = self.buttons();
        let at = buttons
            .iter()
            .position(|button| button.action == self.focus)
            .unwrap_or(0);
        let step = if forward { 1 } else { buttons.len() - 1 };
        self.focus = buttons[(at + step) % buttons.len()].action;
    }
}

impl OverlayUi {
    pub(in crate::native) fn open_update_steps(&mut self, steps: UpdateSteps) {
        self.close();
        self.update_steps = Some(UpdateStepsCard::new(steps));
        self.update_card_scroll = 0;
        self.update_card_size = (0, 0);
        self.mode = OverlayMode::UpdateSteps;
        self.open = true;
    }

    /// The command reached the clipboard: the button says so.
    pub(in crate::native) fn note_update_command_copied(&mut self) {
        if let Some(card) = self.update_steps.as_mut() {
            card.copied = true;
        }
    }

    pub(super) fn handle_update_steps_input(&mut self, input: OverlayInput) -> OverlayOutcome {
        if self.scroll_update_card(input) {
            return OverlayOutcome::Consumed;
        }
        let (width, height) = self.update_card_size;
        let offset = self.update_card_scroll;
        let Some(card) = self.update_steps.as_mut() else {
            return OverlayOutcome::Close;
        };
        match input {
            OverlayInput::Right | OverlayInput::Tab => {
                card.move_focus(true);
                OverlayOutcome::Consumed
            }
            OverlayInput::Left => {
                card.move_focus(false);
                OverlayOutcome::Consumed
            }
            OverlayInput::Activate | OverlayInput::Char(' ') => {
                if card.viewport(width, height, offset).buttons_visible() {
                    steps_outcome(card.focus)
                } else {
                    OverlayOutcome::Consumed
                }
            }
            OverlayInput::Close => OverlayOutcome::Close,
            _ => OverlayOutcome::Consumed,
        }
    }

    pub(super) fn update_steps_click(
        &mut self,
        row_in_body: usize,
        col_in_body: usize,
        body_width: usize,
        body_height: usize,
    ) -> OverlayOutcome {
        self.set_update_card_size(body_width, body_height);
        let offset = self.update_card_scroll;
        let Some(card) = self.update_steps.as_mut() else {
            return OverlayOutcome::Close;
        };
        match card
            .viewport(body_width, body_height, offset)
            .hit(row_in_body, col_in_body)
        {
            Some(button) => {
                card.focus = button;
                steps_outcome(button)
            }
            None => OverlayOutcome::Consumed,
        }
    }
}

fn steps_outcome(button: StepsButton) -> OverlayOutcome {
    match button {
        StepsButton::Copy => OverlayOutcome::UpdateAction(UpdateAction::CopyCommand),
        StepsButton::Guide => OverlayOutcome::UpdateAction(UpdateAction::InstallGuide),
        StepsButton::Close => OverlayOutcome::Close,
    }
}
