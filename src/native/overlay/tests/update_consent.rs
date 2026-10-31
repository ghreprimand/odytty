// SPDX-License-Identifier: GPL-3.0-only
//! The first-launch update-check card through the overlay coordinator: how it
//! draws at several sizes, which keys and clicks answer it, and that its focus
//! joins the render signature so the cache repaints.

use super::*;
use crate::update::consent::{Decision, ENABLE, KEEP_OFF};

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
    if overlay.update_consent_size == (0, 0) {
        overlay.set_update_consent_size(70, 40);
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
        KEEP_OFF,
        ENABLE,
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
    assert!(text.contains(KEEP_OFF) && text.contains(ENABLE), "{text}");
}

#[test]
fn a_short_window_shows_the_summary_and_still_both_buttons() {
    let mut overlay = open_card();
    let text = drawn(&mut overlay, 80, 24).join("\n");
    assert!(text.contains("api.github.com"), "{text}");
    assert!(text.contains(KEEP_OFF) && text.contains(ENABLE), "{text}");
}

#[test]
fn pointer_wheel_reaches_the_choices_in_a_short_window() {
    let mut overlay = open_card();
    let rect = overlay_rect(&overlay, 40, 10).expect("rect");
    for _ in 0..80 {
        let card = crate::update::consent::viewport(
            rect.body_width,
            rect.body_height,
            Decision::KeepOff,
            overlay.update_consent_scroll,
        );
        if card.button_row != usize::MAX {
            let cell = CellPoint {
                row: rect.body_top + card.button_row,
                column: rect.body_left + card.enable.start + 1,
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
fn initial_focus_is_keep_off_and_both_confirm_keys_answer_with_it() {
    for input in [OverlayInput::Activate, OverlayInput::Char(' ')] {
        let mut overlay = open_card();
        assert_eq!(
            key(&mut overlay, input),
            OverlayOutcome::UpdateConsent(Decision::KeepOff)
        );
        assert!(!overlay.is_open(), "the card closes itself");
    }
}

#[test]
fn escape_is_keep_off_whatever_the_focus() {
    let mut overlay = open_card();
    key(&mut overlay, OverlayInput::Right);
    assert_eq!(
        key(&mut overlay, OverlayInput::Close),
        OverlayOutcome::UpdateConsent(Decision::KeepOff)
    );
}

#[test]
fn left_right_and_tab_move_focus_and_enter_follows_it() {
    for mover in [OverlayInput::Left, OverlayInput::Right, OverlayInput::Tab] {
        let mut overlay = open_card();
        assert_eq!(key(&mut overlay, mover), OverlayOutcome::Consumed);
        assert_eq!(
            key(&mut overlay, OverlayInput::Activate),
            OverlayOutcome::UpdateConsent(Decision::Enable),
            "{mover:?}"
        );
    }
    let mut overlay = open_card();
    key(&mut overlay, OverlayInput::Right);
    key(&mut overlay, OverlayInput::Left);
    assert_eq!(
        key(&mut overlay, OverlayInput::Activate),
        OverlayOutcome::UpdateConsent(Decision::KeepOff)
    );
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
    let card = crate::update::consent::layout(rect.body_width, rect.body_height, Decision::KeepOff);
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
    let enable_column = rect.body_left + card.enable.start + 2;
    assert_eq!(
        click(&mut probe, row, enable_column),
        OverlayOutcome::UpdateConsent(Decision::Enable)
    );
    let mut overlay = open_card();
    assert_eq!(
        click(&mut overlay, row, rect.body_left + 2),
        OverlayOutcome::UpdateConsent(Decision::KeepOff)
    );
    // The gap, the text, and the right button are inert on a miss; a
    // right-click never answers.
    let mut overlay = open_card();
    assert_eq!(
        click(&mut overlay, row, rect.body_left + card.keep_off.end + 1),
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
fn focus_changes_the_render_signature_so_the_cache_repaints() {
    let mut overlay = open_card();
    let before = overlay.render_signature();
    key(&mut overlay, OverlayInput::Right);
    assert_ne!(before, overlay.render_signature());
    key(&mut overlay, OverlayInput::Left);
    assert_eq!(before, overlay.render_signature());
}

#[test]
fn reopening_always_starts_on_keep_off() {
    let mut overlay = open_card();
    key(&mut overlay, OverlayInput::Right);
    overlay.open_update_consent();
    assert_eq!(
        key(&mut overlay, OverlayInput::Activate),
        OverlayOutcome::UpdateConsent(Decision::KeepOff)
    );
}
