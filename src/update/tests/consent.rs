// SPDX-License-Identifier: GPL-3.0-only
//! The question: wording, who is asked, and the layout both cards share.

use crate::update::card::{layout, viewport};
use crate::update::consent::{
    CARD, Decision, Eligibility, NO, PARAGRAPHS, TITLE, YES, next_selection,
};

fn all_text() -> String {
    let mut text = String::from(TITLE);
    for part in PARAGRAPHS {
        text.push('\n');
        text.push_str(part);
    }
    text
}

#[test]
fn the_card_states_what_is_sent_who_sees_it_and_the_limits() {
    let text = all_text();
    for required in [
        "api.github.com",
        "once a day",
        "never downloads or installs an update",
        "GitHub sees your network address",
        "that OdyTTY is asking",
        "nothing about you, your system or your terminal",
        "stay off unless you say yes",
        "Settings, Updates",
    ] {
        assert!(text.contains(required), "missing: {required}");
    }
}

#[test]
fn the_facts_too_long_for_the_card_are_in_both_guides() {
    for guide in [
        include_str!("../../../docs/features.md"),
        include_str!("../../../docs/install.md"),
    ] {
        let from = guide.find("## Update Notifications").expect("section");
        let text = guide[from..]
            .split_whitespace()
            .take(700)
            .collect::<Vec<_>>()
            .join(" ");
        for required in [
            "network address",
            "proxy or network operator",
            "user or device identifier",
            "`OdyTTY-update-check`",
            "no cookies are stored",
        ] {
            assert!(text.contains(required), "missing: {required}");
        }
    }
}

#[test]
fn the_card_makes_no_claim_the_design_forbids() {
    let text = all_text().to_ascii_lowercase();
    for forbidden in [
        "sends no identifier",
        "no identifier",
        "nothing is downloaded",
        "downloads nothing",
        "update ping",
        "telemetry",
        "\u{2014}",
    ] {
        assert!(!text.contains(forbidden), "forbidden phrase: {forbidden}");
    }
}

#[test]
fn every_size_gets_whole_words_and_whole_buttons_or_none() {
    for width in [20, 30, 36, 40, 50, 66, 70, 100] {
        for height in [4, 6, 8, 12, 18, 30] {
            let card = layout(&CARD, width, height, None);
            let visible = viewport(&CARD, width, height, None, 0);
            assert!(visible.lines.len() <= height, "{width}x{height}");
            assert!(
                visible
                    .lines
                    .iter()
                    .all(|line| line.chars().count() <= width)
            );
            if visible.buttons_visible() {
                let row = &visible.lines[visible.button_row];
                assert!(row.contains("Yes") && row.contains(NO), "{row:?}");
            }
            // No word of the source text is lost.
            let shown = card.lines[..card.button_row].join(" ");
            let shown = shown.split_whitespace().collect::<String>();
            let expected = PARAGRAPHS.join(" ");
            assert_eq!(shown, expected.split_whitespace().collect::<String>());
        }
    }
}

#[test]
fn the_labels_get_shorter_when_the_window_is_narrow() {
    let wide = layout(&CARD, 72, 30, None);
    assert_eq!(wide.lines[wide.button_row], format!("[ {YES} ]   [ {NO} ]"));
    let narrow = layout(&CARD, 36, 30, None);
    assert_eq!(narrow.lines[narrow.button_row], format!("[ Yes ] [ {NO} ]"));
}

#[test]
fn clicks_land_on_the_button_they_cover_and_nowhere_else() {
    for width in [36, 70] {
        let card = layout(&CARD, width, 30, None);
        let row = card.button_row;
        let chars: Vec<char> = card.lines[row].chars().collect();
        for (decision, columns) in &card.buttons {
            let label: String = chars[columns.clone()].iter().collect();
            let expected = match decision {
                Decision::Enable => "Yes",
                Decision::KeepOff => NO,
            };
            assert!(label.contains(expected), "{label:?}");
            for col in columns.clone() {
                assert_eq!(card.hit(row, col), Some(*decision));
            }
            assert_eq!(card.hit(row, columns.end), None);
            assert_eq!(card.hit(row - 1, columns.start), None);
        }
    }
}

#[test]
fn nothing_is_selected_at_first_and_the_first_move_is_to_no_thanks() {
    let card = layout(&CARD, 70, 30, None);
    assert!(!card.lines[card.button_row].contains('>'));
    assert_eq!(next_selection(None), Decision::KeepOff);
    assert_eq!(next_selection(Some(Decision::KeepOff)), Decision::Enable);
    assert_eq!(next_selection(Some(Decision::Enable)), Decision::KeepOff);
    let yes = layout(&CARD, 70, 30, Some(Decision::Enable));
    assert!(yes.lines[yes.button_row].contains("[>Yes, check for updates<]"));
}

#[test]
fn the_question_is_asked_only_when_every_condition_holds() {
    let all = Eligibility {
        ordinary_launch: true,
        typed: false,
        unanswered: true,
        setting_unwritten: true,
        primary: true,
        provisional: false,
        env_set: false,
        compiled: true,
    };
    assert!(all.asks());
    type Breaker = (&'static str, fn(&mut Eligibility));
    let breakers: [Breaker; 8] = [
        ("a command, an attach or a later window", |e| {
            e.ordinary_launch = false
        }),
        ("typing has started", |e| e.typed = true),
        ("asked before", |e| e.unanswered = false),
        ("setting written", |e| e.setting_unwritten = false),
        ("second process", |e| e.primary = false),
        ("provisional window", |e| e.provisional = true),
        ("environment decided", |e| e.env_set = true),
        ("no client", |e| e.compiled = false),
    ];
    for (name, break_it) in breakers {
        let mut case = all;
        break_it(&mut case);
        assert!(!case.asks(), "{name}");
    }
}
