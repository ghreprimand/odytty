// SPDX-License-Identifier: GPL-3.0-only
//! Status text, held results, banner layout and zones.

use crate::settings::UpdateChecksSource;
use crate::update::channel::Channel;
use crate::update::outcome::{Denial, FailureClass, ReleaseOutcome, Trigger};
use crate::update::service::CheckReport;
use crate::update::version::Version;
use crate::update::view::{
    BannerZone, Inputs, ManualOutcome, ago, all_ui_strings, banner_layout, denial_text,
};

const RUNNING: Version = Version::new(0, 17, 5);
const NEWER: Version = Version::new(0, 18, 0);

fn inputs() -> Inputs {
    Inputs {
        compiled: true,
        enabled: false,
        source: UpdateChecksSource::Default,
        checking: false,
        manual: None,
        cached: None,
        checked_ago: None,
        running: Some(RUNNING),
        skipped: None,
        manual_skipped: false,
        channel: Channel::Other,
    }
}

fn report(result: Result<ReleaseOutcome, FailureClass>, newer: Option<Version>) -> ManualOutcome {
    ManualOutcome::Done(CheckReport {
        trigger: Trigger::Manual,
        result,
        newer,
        checked_at: 1,
    })
}

#[test]
fn the_status_precedence_is_checking_manual_automatic_then_the_setting() {
    let mut view = inputs();
    assert_eq!(view.status(), "Automatic checks are off");
    view.enabled = true;
    assert_eq!(view.status(), "Automatic checks are on (not checked yet)");
    view.checked_ago = Some(3 * 3600 + 5);
    assert_eq!(
        view.status(),
        "Automatic checks are on (checked 3 hours ago)"
    );
    view.cached = Some(NEWER);
    assert_eq!(view.status(), "OdyTTY 0.18.0 is available");
    view.manual = Some(report(Err(FailureClass::Offline), None));
    assert_eq!(
        view.status(),
        "Update check failed. Couldn't reach GitHub.",
        "a manual result outranks the cached automatic one"
    );
    view.checking = true;
    assert_eq!(view.status(), "Checking...", "checking outranks everything");
    view.compiled = false;
    assert_eq!(
        view.status(),
        "Update checks are not available in this build"
    );
}

#[test]
fn a_newer_manual_result_wins_over_automatic_checks_off() {
    let mut view = inputs();
    view.manual = Some(report(Ok(ReleaseOutcome::Stable(NEWER)), Some(NEWER)));
    assert_eq!(view.status(), "OdyTTY 0.18.0 is available");
    assert_eq!(view.newer_rows(), Some(NEWER), "rows exist with checks off");
    assert!(view.held().expect("held").manual);
}

#[test]
fn current_and_older_results_read_plainly() {
    let mut view = inputs();
    view.checked_ago = Some(5);
    view.manual = Some(report(Ok(ReleaseOutcome::Stable(RUNNING)), None));
    assert_eq!(
        view.status(),
        "OdyTTY 0.17.5 is the latest release (checked just now)"
    );
    view.manual = Some(report(
        Ok(ReleaseOutcome::Stable(Version::new(0, 17, 4))),
        None,
    ));
    assert_eq!(
        view.status(),
        "No newer release was found (latest is 0.17.4, checked just now)"
    );
    view.manual = Some(report(Ok(ReleaseOutcome::NotOffered), None));
    assert_eq!(
        view.status(),
        "No newer release was found (checked just now)"
    );
    assert_eq!(view.newer_rows(), None);
}

#[test]
fn skipping_removes_the_rows_and_a_later_manual_check_shows_them_again() {
    let mut view = inputs();
    view.enabled = true;
    view.cached = Some(NEWER);
    view.skipped = Some(NEWER);
    assert_eq!(
        view.held(),
        None,
        "an automatic result for a skipped version"
    );
    assert_eq!(view.status(), "Version 0.18.0 skipped");

    // The user skips from a manual result: rows disappear, status says so.
    view.skipped = None;
    view.cached = None;
    view.manual = Some(report(Ok(ReleaseOutcome::Stable(NEWER)), Some(NEWER)));
    view.manual_skipped = true;
    assert_eq!(view.held(), None);
    assert_eq!(view.status(), "Version 0.18.0 skipped");
    // A later manual check (the flag resets) shows it even though it is skipped
    // in the stored state.
    view.manual_skipped = false;
    view.skipped = Some(NEWER);
    assert_eq!(view.newer_rows(), Some(NEWER));
    assert_eq!(view.status(), "OdyTTY 0.18.0 is available");
}

#[test]
fn an_automatic_result_is_never_held_while_checks_are_off() {
    let mut view = inputs();
    view.cached = Some(NEWER);
    view.enabled = false;
    assert_eq!(view.held(), None);
    assert_eq!(view.status(), "Automatic checks are off");
}

#[test]
fn every_manual_denial_has_actionable_words() {
    let mut view = inputs();
    for (denial, expected) in [
        (
            Denial::StateUnavailable,
            "Couldn't check for updates: OdyTTY could not use its state folder.",
        ),
        (
            Denial::ClockUnavailable,
            "Couldn't check for updates: the system clock could not be read.",
        ),
        (
            Denial::ManualCooldown,
            "Checked a moment ago. Try again in a few seconds.",
        ),
        (
            Denial::InFlight,
            "Another check is already running. Try again in a few seconds.",
        ),
    ] {
        view.manual = Some(ManualOutcome::Denied(denial));
        assert_eq!(view.status(), expected, "{denial:?}");
        assert_eq!(denial_text(denial), expected);
    }
}

#[test]
fn a_dropped_attempt_shows_nothing() {
    use crate::update::service::CheckRun;
    assert_eq!(ManualOutcome::from_run(&CheckRun::Dropped), None);
    // An automatic Done is not a manual outcome.
    let auto = CheckRun::Done(CheckReport {
        trigger: Trigger::Auto,
        result: Ok(ReleaseOutcome::NotOffered),
        newer: None,
        checked_at: 1,
    });
    assert_eq!(ManualOutcome::from_run(&auto), None);
}

#[test]
fn the_environment_note_names_the_variable_and_the_way_out() {
    let mut view = inputs();
    assert_eq!(view.environment_note(), None);
    view.source = UpdateChecksSource::Config;
    assert_eq!(view.environment_note(), None);
    view.source = UpdateChecksSource::Environment;
    view.enabled = true;
    assert_eq!(
        view.environment_note().as_deref(),
        Some(
            "Automatic checks are on because ODYTTY_UPDATE_CHECKS_ENABLED=on is set. Unset it \
             to turn them off."
        )
    );
    view.enabled = false;
    assert!(
        view.environment_note()
            .expect("note")
            .contains("ODYTTY_UPDATE_CHECKS_ENABLED=off")
    );
}

#[test]
fn ages_are_coarse() {
    assert_eq!(ago(0), "just now");
    assert_eq!(ago(59), "just now");
    assert_eq!(ago(60), "1 minute ago");
    assert_eq!(ago(3599), "59 minutes ago");
    assert_eq!(ago(3600), "1 hour ago");
    assert_eq!(ago(86_399), "23 hours ago");
    assert_eq!(ago(86_400), "1 day ago");
    assert_eq!(ago(10 * 86_400), "10 days ago");
}

#[test]
fn the_banner_drops_dismiss_first_then_uses_the_short_form() {
    let wide = banner_layout(NEWER, 120);
    assert_eq!(
        wide.text,
        "OdyTTY 0.18.0 is available. View release | Skip this version | Dismiss"
    );
    assert_eq!(wide.origin, 1);
    let zones: Vec<_> = wide.zones.iter().map(|(zone, _)| *zone).collect();
    assert_eq!(
        zones,
        [
            BannerZone::ViewRelease,
            BannerZone::SkipVersion,
            BannerZone::Dismiss
        ]
    );

    let medium = banner_layout(NEWER, 62);
    assert_eq!(
        medium.text,
        "OdyTTY 0.18.0 is available. View release | Skip this version"
    );
    assert!(
        medium
            .zones
            .iter()
            .all(|(zone, _)| *zone != BannerZone::Dismiss)
    );

    let narrow = banner_layout(NEWER, 40);
    assert_eq!(narrow.text, "0.18.0 available | View | Skip");
    assert_eq!(narrow.zones.len(), 2);
}

#[test]
fn zones_are_exactly_the_columns_the_text_paints_them_at() {
    for columns in [40, 52, 60, 80, 120] {
        let layout = banner_layout(NEWER, columns);
        let cells: Vec<char> = layout.text.chars().collect();
        for (zone, range) in &layout.zones {
            let label: String = cells[range.start - layout.origin..range.end - layout.origin]
                .iter()
                .collect();
            let expected = match zone {
                BannerZone::ViewRelease if label == "View release" || label == "View" => true,
                BannerZone::SkipVersion if label == "Skip this version" || label == "Skip" => true,
                BannerZone::Dismiss if label == "Dismiss" => true,
                _ => false,
            };
            assert!(expected, "{columns} columns: {zone:?} covers {label:?}");
            // The hit-test agrees with the painter on every covered column.
            for column in range.clone() {
                assert_eq!(layout.zone_at(column), Some(*zone));
            }
        }
        // The separators and the sentence are not zones.
        assert_eq!(layout.zone_at(layout.origin), None);
        assert_eq!(layout.zone_at(0), None);
        assert_eq!(layout.zone_at(layout.origin + cells.len()), None);
        // At 40 columns and up the whole banner fits (the short form at 40).
        assert!(layout.origin + cells.len() <= columns, "{columns}");
    }
}

#[test]
fn the_new_user_strings_have_no_dashes_and_use_the_agreed_vocabulary() {
    for text in all_ui_strings() {
        assert!(!text.contains('\u{2014}'), "{text}");
        assert!(!text.contains(" - "), "{text}");
        assert!(!text.to_ascii_lowercase().contains("telemetry"), "{text}");
    }
}
