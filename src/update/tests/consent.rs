// SPDX-License-Identifier: GPL-3.0-only
//! The consent card: wording, layout at every size, and click targets.

use crate::update::consent::{COMPACT, Decision, ENABLE, KEEP_OFF, PARAGRAPHS, TITLE, hit, layout};

fn all_text() -> String {
    let mut text = String::from(TITLE);
    for part in PARAGRAPHS.iter().chain(COMPACT) {
        text.push('\n');
        text.push_str(part);
    }
    text
}

#[test]
fn the_card_names_the_host_the_visible_facts_and_the_limits() {
    let text = all_text();
    for required in [
        "api.github.com",
        "No update is downloaded or installed",
        "network address",
        "the time of the request",
        "OdyTTY-update-check",
        "proxy or network operator",
        "usage data",
        "your OdyTTY version",
        "user or device identifier supplied by OdyTTY",
        "stores no cookies",
        "Settings, Updates",
        "off unless you turn it on",
    ] {
        assert!(
            text.to_ascii_lowercase()
                .contains(&required.to_ascii_lowercase()),
            "missing: {required}"
        );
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

#[cfg(feature = "update-check")]
#[test]
fn the_name_on_the_card_is_the_name_on_the_wire() {
    assert!(all_text().contains(crate::update::ureq_client::USER_AGENT));
}

#[test]
fn every_size_gets_whole_words_and_the_buttons_on_the_last_row() {
    for width in [20, 30, 36, 40, 50, 66, 70, 100] {
        for height in [4, 6, 8, 12, 18, 30] {
            for focus in [Decision::KeepOff, Decision::Enable] {
                let card = layout(width, height, focus);
                assert_eq!(card.button_row, card.lines.len() - 1);
                let visible = crate::update::consent::viewport(width, height, focus, 0);
                assert!(visible.lines.len() <= height, "{width}x{height}");
                assert!(
                    visible
                        .lines
                        .iter()
                        .all(|line| line.chars().count() <= width.max(12))
                );
                let last = &card.lines[card.button_row];
                assert!(last.contains(KEEP_OFF) && last.contains(ENABLE));
                // Every non-button line fits the width.
                for line in &card.lines[..card.button_row] {
                    assert!(line.chars().count() <= width.max(12), "{width}: {line:?}");
                }
                // No word of the source text is lost (full or compact).
                let source: Vec<&str> = if card.compact { COMPACT } else { PARAGRAPHS }
                    .iter()
                    .flat_map(|paragraph| paragraph.split_whitespace())
                    .collect();
                let shown = card.lines[..card.button_row].join(" ");
                let shown = shown.split_whitespace().collect::<Vec<_>>().join("");
                let expected = source.join("");
                assert_eq!(shown, expected, "{width}x{height} dropped text");
            }
        }
    }
}

#[test]
fn a_short_window_falls_back_to_the_three_line_summary() {
    let tall = layout(70, 40, Decision::KeepOff);
    assert!(!tall.compact);
    let short = layout(70, 8, Decision::KeepOff);
    assert!(short.compact);
    let text = short.lines.join(" ");
    for required in [
        "api.github.com",
        "network address",
        "terminal content",
        "usage data",
        "identifier supplied by OdyTTY",
        "Settings, Updates",
    ] {
        assert!(text.contains(required), "missing {required}: {text}");
    }
}

#[test]
fn clicks_land_on_the_button_they_cover_and_nowhere_else() {
    for focus in [Decision::KeepOff, Decision::Enable] {
        let card = layout(70, 30, focus);
        let row = card.button_row;
        for col in card.keep_off.clone() {
            assert_eq!(hit(&card, row, col), Some(Decision::KeepOff));
        }
        for col in card.enable.clone() {
            assert_eq!(hit(&card, row, col), Some(Decision::Enable));
        }
        // The gap, the text above, and past the end are inert.
        assert_eq!(hit(&card, row, card.keep_off.end), None);
        assert_eq!(hit(&card, row, card.enable.end), None);
        assert_eq!(hit(&card, row - 1, 1), None);
        assert_eq!(hit(&card, 0, 1), None);
        assert_eq!(hit(&card, row + 1, 1), None);
        // The painted text really has each label under its columns.
        let chars: Vec<char> = card.lines[row].chars().collect();
        let keep: String = chars[card.keep_off.clone()].iter().collect();
        let enable: String = chars[card.enable.clone()].iter().collect();
        assert!(keep.contains(KEEP_OFF), "{keep:?}");
        assert!(enable.contains(ENABLE), "{enable:?}");
    }
}

#[test]
fn focus_moves_between_the_two_buttons_and_starts_on_keep_off() {
    assert_eq!(Decision::KeepOff.other(), Decision::Enable);
    assert_eq!(Decision::Enable.other(), Decision::KeepOff);
    let keep = layout(70, 30, Decision::KeepOff);
    assert!(keep.lines[keep.button_row].starts_with("[>Keep off<]"));
    let enable = layout(70, 30, Decision::Enable);
    assert!(enable.lines[enable.button_row].contains("[>Enable checks<]"));
}

#[test]
fn a_narrow_window_still_shows_both_buttons_whole() {
    let card = layout(36, 30, Decision::KeepOff);
    let last = &card.lines[card.button_row];
    assert!(last.chars().count() <= 36, "{last:?}");
}

#[test]
fn the_card_is_offered_only_when_every_condition_holds() {
    use crate::update::consent::Eligibility;
    let all = Eligibility {
        fresh_known: true,
        config_absent_at_start: true,
        notice_absent: true,
        primary: true,
        provisional: false,
        env_set: false,
        config_path_resolvable: true,
        compiled: true,
    };
    assert!(all.offers_card());
    let breakers: [(&str, Eligibility); 8] = [
        (
            "prior use",
            Eligibility {
                fresh_known: false,
                ..all
            },
        ),
        (
            "config existed",
            Eligibility {
                config_absent_at_start: false,
                ..all
            },
        ),
        (
            "notice saved",
            Eligibility {
                notice_absent: false,
                ..all
            },
        ),
        (
            "secondary process",
            Eligibility {
                primary: false,
                ..all
            },
        ),
        (
            "provisional window",
            Eligibility {
                provisional: true,
                ..all
            },
        ),
        (
            "environment decided",
            Eligibility {
                env_set: true,
                ..all
            },
        ),
        (
            "no config path",
            Eligibility {
                config_path_resolvable: false,
                ..all
            },
        ),
        (
            "no client",
            Eligibility {
                compiled: false,
                ..all
            },
        ),
    ];
    for (name, case) in breakers {
        assert!(!case.offers_card(), "{name}");
    }
}
