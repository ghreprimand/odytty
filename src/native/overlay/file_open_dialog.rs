// SPDX-License-Identifier: GPL-3.0-only
//! Confirmation for a captured local file destination.

use super::contracts::{FileOpenDialog, OverlayInput, OverlayMode, OverlayOutcome};
use super::render::OverlayLine;
use super::state::OverlayUi;

const ACTIONS: &str = "[Esc / Enter] Cancel   [O] Open";

impl OverlayUi {
    pub(in crate::native) fn is_confirm_file(&self) -> bool {
        self.open && self.mode == OverlayMode::ConfirmFileOpen
    }

    pub(in crate::native) fn open_confirm_file(&mut self, target: String, display: String) {
        self.close();
        if !display.bytes().all(|byte| byte.is_ascii_graphic()) {
            return;
        }
        self.file_open = Some(FileOpenDialog {
            target,
            display,
            offset: 0,
            seen: std::cell::Cell::new(0),
        });
        self.mode = OverlayMode::ConfirmFileOpen;
        self.open = true;
    }

    pub(super) fn handle_file_open_input(&mut self, input: OverlayInput) -> OverlayOutcome {
        match input {
            OverlayInput::Close | OverlayInput::Activate | OverlayInput::Char('c' | 'C') => {
                self.close();
                OverlayOutcome::Close
            }
            OverlayInput::Char('o' | 'O') => {
                if self
                    .file_open
                    .as_ref()
                    .is_none_or(|dialog| dialog.seen.get() < dialog.display.len())
                {
                    return OverlayOutcome::Consumed;
                }
                let target = self.file_open.take().map(|dialog| dialog.target);
                self.close();
                target.map_or(OverlayOutcome::Close, OverlayOutcome::ConfirmFileOpen)
            }
            OverlayInput::Up | OverlayInput::PageUp => {
                if let Some(dialog) = self.file_open.as_mut() {
                    dialog.offset = dialog.offset.saturating_sub(32);
                }
                OverlayOutcome::Consumed
            }
            OverlayInput::Down | OverlayInput::PageDown => {
                if let Some(dialog) = self.file_open.as_mut() {
                    dialog.offset = dialog
                        .offset
                        .saturating_add(32)
                        .min(dialog.display.len().saturating_sub(1));
                }
                OverlayOutcome::Consumed
            }
            OverlayInput::Home => {
                if let Some(dialog) = self.file_open.as_mut() {
                    dialog.offset = 0;
                }
                OverlayOutcome::Consumed
            }
            OverlayInput::End => {
                if let Some(dialog) = self.file_open.as_mut() {
                    dialog.offset = dialog.display.len().saturating_sub(1);
                }
                OverlayOutcome::Consumed
            }
            _ => OverlayOutcome::Consumed,
        }
    }

    pub(super) fn file_open_click(&mut self, row: usize, col: usize) -> OverlayOutcome {
        if row != 2 {
            return OverlayOutcome::Consumed;
        }
        let open = ACTIONS.find("[O]").unwrap_or(ACTIONS.len());
        if col >= open && col < ACTIONS.len() {
            self.handle_file_open_input(OverlayInput::Char('o'))
        } else if col < "[Esc / Enter] Cancel".len() {
            self.handle_file_open_input(OverlayInput::Close)
        } else {
            OverlayOutcome::Consumed
        }
    }

    pub(super) fn file_open_lines(&self, width: usize, height: usize) -> Vec<OverlayLine> {
        let line = |text: String, focused| OverlayLine {
            text,
            focused,
            swatch: None,
            bold: false,
        };
        let mut chunks = Vec::new();
        let mut ready = false;
        if let Some(dialog) = &self.file_open {
            let width = width.max(1);
            if dialog.offset <= dialog.seen.get() {
                let end = dialog
                    .offset
                    .saturating_add(width.saturating_mul(height.saturating_sub(3)))
                    .min(dialog.display.len());
                dialog.seen.set(dialog.seen.get().max(end));
            }
            ready = dialog.seen.get() >= dialog.display.len();
            let remaining = &dialog.display[dialog.offset..];
            chunks.extend(
                remaining
                    .as_bytes()
                    .chunks(width)
                    .take(height.saturating_sub(3))
                    .map(|chunk| line(String::from_utf8_lossy(chunk).into_owned(), false)),
            );
        }
        let actions = if ready {
            ACTIONS
        } else {
            "[Esc / Enter] Cancel   Review all"
        };
        let mut lines = vec![
            line("Opening may run apps or scripts.".to_owned(), false),
            line("Review all; Up/Down to scroll:".to_owned(), false),
            line(actions.to_owned(), true),
        ];
        lines.extend(chunks);
        lines
    }
}
