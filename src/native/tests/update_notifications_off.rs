// SPDX-License-Identifier: GPL-3.0-only
// A build without the `update-check` feature: the client does not exist, so
// nothing can request, schedule, or announce, and Settings says so.
#![cfg(not(feature = "update-check"))]

use super::*;
use crate::update::view::UpdateAction;

fn app() -> App {
    let (mut app, _terminal) = headless_app_with(
        NativeOptions::default(),
        Dimensions::new(80, 24),
        Settings {
            update_checks_enabled: true,
            ..Default::default()
        },
    );
    app.on_window_focus_changed_for_test(true);
    app
}

#[test]
fn without_the_client_nothing_is_scheduled_requested_or_offered() {
    let mut app = app();
    assert_eq!(app.update_deadline_for_test(), None);
    app.apply_update_action(UpdateAction::CheckNow);
    assert!(!app.update_service_for_test().is_checking());
    assert_eq!(
        app.update_status_for_test(),
        "Update checks are not available in this build"
    );
    let labels = app.palette_entry_labels_for_test();
    assert!(
        !labels.iter().any(|label| label.starts_with("Update:")),
        "no palette entry for an action that cannot run"
    );
}

#[test]
fn without_the_client_the_updates_section_is_one_read_only_line() {
    let mut app = app();
    app.open_settings_section_for_test("Updates");
    let text = app.render_overlay_rows_for_test(100, 30).join("\n");
    assert!(
        text.contains("Status: Update checks are not available in this build"),
        "{text}"
    );
    assert!(!text.contains("Check for updates:"), "{text}");
    assert!(!text.contains("Automatic update checks:"), "{text}");
}
