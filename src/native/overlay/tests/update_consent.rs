// SPDX-License-Identifier: GPL-3.0-only
//! The two update cards through the overlay coordinator: how they draw at
//! several sizes, which keys and clicks they take, and that what they show
//! joins the render signature so the cache repaints.

use super::*;
use crate::update::card;
use crate::update::channel::Channel;
use crate::update::consent::{CARD, Decision, NO, YES};
use crate::update::view::UpdateAction;

fn open_card() -> OverlayUi {
    let mut overlay = OverlayUi::default();
    overlay.open_update_consent();
    overlay
}

fn drawn(overlay: &mut OverlayUi, columns: usize, rows: usize) -> Vec<String> {
    let mut rendered = snapshot(columns, rows);
    apply_overlay(&mut rendered, overlay);
    (0..rows)
        .map(|row| {
            (0..columns)
                .map(|column| rendered.cells[row * columns + column].ch)
                .collect::<String>()
        })
        .collect()
}

fn key(overlay: &mut OverlayUi, input: OverlayInput) -> OverlayOutcome {
    if overlay.update_card_size == (0, 0) {
        overlay.set_update_card_size(70, 40);
    }
    overlay.handle_input(input)
}

#[test]
fn the_card_draws_its_title_the_host_and_both_buttons() {
    let mut overlay = open_card();
    let text = drawn(&mut overlay, 100, 40).join("\n");
    for needle in [
        "Check for updates?",
        "api.github.com",
        "network address",
        NO,
        YES,
        "Settings, Updates",
    ] {
        assert!(text.contains(needle), "missing {needle:?}:\n{text}");
    }
}

#[test]
fn a_forty_column_window_keeps_the_words_whole_and_the_buttons_reachable() {
    let mut overlay = open_card();
    let text = drawn(&mut overlay, 40, 30).join("\n");
    assert!(text.contains("api.github.com"), "{text}");
    key(&mut overlay, OverlayInput::PageDown);
    let text = drawn(&mut overlay, 40, 30).join("\n");
    assert!(text.contains(NO) && text.contains("Yes"), "{text}");
}

#[test]
fn a_short_window_shows_the_summary_and_still_both_buttons() {
    let mut overlay = open_card();
    let text = drawn(&mut overlay, 80, 24).join("\n");
    assert!(text.contains("api.github.com"), "{text}");
    assert!(text.contains(NO) && text.contains("Yes"), "{text}");
}

#[test]
fn pointer_wheel_reaches_the_choices_in_a_short_window() {
    let mut overlay = open_card();
    let rect = overlay_rect(&overlay, 40, 10).expect("rect");
    for _ in 0..80 {
        let card = card::viewport(
            &CARD,
            rect.body_width,
            rect.body_height,
            None,
            overlay.update_card_scroll,
        );
        if card.buttons_visible() {
            let cell = CellPoint {
                row: rect.body_top + card.button_row,
                column: rect.body_left + card.buttons[0].1.start + 1,
            };
            assert_eq!(
                overlay.handle_pointer(
                    OverlayPointer::Press {
                        cell,
                        button: PointerButton::Left,
                        x_in_body: None
                    },
                    rect
                ),
                OverlayOutcome::UpdateConsent(Decision::Enable)
            );
            return;
        }
        overlay.handle_pointer(OverlayPointer::Wheel { lines: 1 }, rect);
    }
    panic!("wheel did not reach the choices");
}

#[test]
fn enter_and_space_do_nothing_until_an_answer_is_selected() {
    let mut overlay = open_card();
    for input in [OverlayInput::Activate, OverlayInput::Char(' ')] {
        assert_eq!(key(&mut overlay, input), OverlayOutcome::Consumed);
        assert!(overlay.is_open(), "still asking");
    }
    for mover in [OverlayInput::Left, OverlayInput::Right, OverlayInput::Tab] {
        for (moves, decision) in [(1, Decision::KeepOff), (2, Decision::Enable)] {
            let mut overlay = open_card();
            for _ in 0..moves {
                assert_eq!(key(&mut overlay, mover), OverlayOutcome::Consumed);
            }
            assert_eq!(
                key(&mut overlay, OverlayInput::Activate),
                OverlayOutcome::UpdateConsent(decision),
                "{mover:?} x{moves}"
            );
            assert!(!overlay.is_open(), "the card closes itself");
        }
    }
}

#[test]
fn escape_is_no_thanks_whatever_is_selected() {
    for moves in 0..3 {
        let mut overlay = open_card();
        for _ in 0..moves {
            key(&mut overlay, OverlayInput::Tab);
        }
        assert_eq!(
            key(&mut overlay, OverlayInput::Close),
            OverlayOutcome::UpdateConsent(Decision::KeepOff)
        );
    }
}

#[test]
fn letters_and_other_keys_never_answer() {
    let mut overlay = open_card();
    for input in [
        OverlayInput::Char('y'),
        OverlayInput::Char('e'),
        OverlayInput::Char('n'),
        OverlayInput::Char('\r'),
        OverlayInput::Up,
        OverlayInput::Down,
        OverlayInput::PageDown,
        OverlayInput::Backspace,
        OverlayInput::Save,
        OverlayInput::ActivateAlt,
        OverlayInput::Command('e'),
    ] {
        assert_eq!(
            key(&mut overlay, input),
            OverlayOutcome::Consumed,
            "{input:?}"
        );
        assert!(overlay.is_open());
    }
}

#[test]
fn a_click_on_each_button_answers_with_that_button_and_elsewhere_is_inert() {
    let columns = 100;
    let rows = 40;
    let mut probe = open_card();
    let rect = overlay_rect(&probe, columns, rows).expect("rect");
    let card = card::layout(&CARD, rect.body_width, rect.body_height, None);
    let row = rect.body_top + card.button_row;
    let click = |overlay: &mut OverlayUi, row: usize, column: usize| {
        overlay.handle_pointer(
            OverlayPointer::Press {
                cell: CellPoint { row, column },
                button: PointerButton::Left,
                x_in_body: None,
            },
            rect,
        )
    };
    let enable_column = rect.body_left + card.buttons[0].1.start + 2;
    assert_eq!(
        click(&mut probe, row, enable_column),
        OverlayOutcome::UpdateConsent(Decision::Enable)
    );
    let mut overlay = open_card();
    assert_eq!(
        click(
            &mut overlay,
            row,
            rect.body_left + card.buttons[1].1.start + 2
        ),
        OverlayOutcome::UpdateConsent(Decision::KeepOff)
    );
    // The gap, the text, and the right button are inert on a miss; a
    // right-click never answers.
    let mut overlay = open_card();
    assert_eq!(
        click(
            &mut overlay,
            row,
            rect.body_left + card.buttons[0].1.end + 1
        ),
        OverlayOutcome::Consumed
    );
    assert_eq!(
        click(&mut overlay, rect.body_top, rect.body_left),
        OverlayOutcome::Consumed
    );
    assert!(overlay.is_open());
    let right_click = overlay.handle_pointer(
        OverlayPointer::Press {
            cell: CellPoint {
                row,
                column: rect.body_left + 2,
            },
            button: PointerButton::Right,
            x_in_body: None,
        },
        rect,
    );
    assert_eq!(right_click, OverlayOutcome::Consumed);
    assert!(overlay.is_open());
}

#[test]
fn a_selection_changes_the_render_signature_and_reopening_clears_it() {
    let mut overlay = open_card();
    let before = overlay.render_signature();
    key(&mut overlay, OverlayInput::Right);
    assert_ne!(before, overlay.render_signature());
    overlay.open_update_consent();
    assert_eq!(before, overlay.render_signature());
}

// ----- How to update -----

fn open_steps(channel: Channel) -> OverlayUi {
    let mut overlay = OverlayUi::default();
    overlay.open_update_steps(channel.steps());
    overlay
}

#[test]
fn the_steps_card_shows_the_command_and_every_button_acts() {
    let mut overlay = open_steps(Channel::Aur);
    let text = drawn(&mut overlay, 80, 24).join("\n");
    for needle in [
        "How to update",
        "installed from the AUR",
        "  paru -Syu",
        "[>Copy command<]   [ Install guide ]   [ Close ]",
    ] {
        assert!(text.contains(needle), "missing {needle:?}:\n{text}");
    }
    assert_eq!(
        key(&mut overlay, OverlayInput::Activate),
        OverlayOutcome::UpdateAction(UpdateAction::CopyCommand)
    );
    let before = overlay.render_signature();
    overlay.note_update_command_copied();
    assert_ne!(before, overlay.render_signature());
    assert!(
        drawn(&mut overlay, 80, 24)
            .join("\n")
            .contains("[>Copied<]")
    );
    key(&mut overlay, OverlayInput::Tab);
    assert_eq!(
        key(&mut overlay, OverlayInput::Activate),
        OverlayOutcome::UpdateAction(UpdateAction::InstallGuide)
    );
    key(&mut overlay, OverlayInput::Tab);
    assert_eq!(
        key(&mut overlay, OverlayInput::Activate),
        OverlayOutcome::Close
    );
}

#[test]
fn a_copy_with_no_known_command_offers_the_guide_only() {
    let mut overlay = open_steps(Channel::Other);
    let text = drawn(&mut overlay, 80, 24).join("\n");
    assert!(text.contains("Update the way you installed OdyTTY."));
    assert!(!text.contains("Copy command"));
    assert!(text.contains("[>Install guide<]"));
}

#[test]
fn a_long_command_is_whole_on_a_narrow_card_and_its_buttons_are_reachable() {
    let mut overlay = open_steps(Channel::Deb);
    let rect = overlay_rect(&overlay, 40, 12).expect("rect");
    let mut seen = String::new();
    for _ in 0..30 {
        let rows = drawn(&mut overlay, 40, 12);
        for row in &rows {
            seen.extend(row.chars().filter(|ch| !ch.is_whitespace() && *ch != '|'));
        }
        if let Some(row) = rows.iter().position(|row| row.contains("[>Copy<]")) {
            let line: Vec<char> = rows[row].chars().collect();
            let column = line.iter().position(|ch| *ch == 'C').expect("label");
            assert_eq!(
                overlay.handle_pointer(
                    OverlayPointer::Press {
                        cell: CellPoint { row, column },
                        button: PointerButton::Left,
                        x_in_body: None,
                    },
                    rect,
                ),
                OverlayOutcome::UpdateAction(UpdateAction::CopyCommand)
            );
            assert!(seen.contains("install.sh"), "{seen}");
            return;
        }
        key(&mut overlay, OverlayInput::Down);
    }
    panic!("the buttons were never visible: {seen}");
}
