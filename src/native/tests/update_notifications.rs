// SPDX-License-Identifier: GPL-3.0-only
// These tests exercise the client; `update_notifications_off.rs` covers a build
// without it.
#![cfg(feature = "update-check")]
//! Optional update notifications through a real `App`: the off-by-default
//! posture, the Settings rows and their actions, the banner, the first-launch
//! card, and revocation reaching the screen. Every service here is private to
//! its window: a scratch state folder, an offline scripted transport, no real
//! config, no real network. Hands-on behavior on each OS is a device item.

use std::sync::MutexGuard;
use std::sync::atomic::Ordering;

use super::*;
use crate::native::UserEvent;
use crate::native::app::ConsentFlow;
use crate::update::runtime;
use crate::update::state::FailPoint;
use crate::update::version::Version;
use crate::update::view::UpdateAction;

const NEWER: Version = Version::new(99, 0, 0);

/// Tests that set the process-wide primary flag take this, so they do not
/// observe each other's setting.
static PRIMARY_GUARD: Mutex<()> = Mutex::new(());

fn primary(is_primary: bool) -> MutexGuard<'static, ()> {
    let guard = PRIMARY_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    runtime::set_primary(is_primary);
    guard
}

fn app_with(settings: Settings) -> App {
    assert!(
        std::env::var_os(crate::settings::UPDATE_CHECKS_ENABLED_ENV).is_none(),
        "these tests need ODYTTY_UPDATE_CHECKS_ENABLED unset"
    );
    let (mut app, _terminal) =
        headless_app_with(NativeOptions::default(), Dimensions::new(80, 24), settings);
    app.on_window_focus_changed_for_test(true);
    app
}

fn app() -> App {
    app_with(Settings::default())
}

fn enabled_settings() -> Settings {
    Settings {
        update_checks_enabled: true,
        ..Default::default()
    }
}

fn settled(app: &mut App) {
    app.pump_update_until_for_test(|app| !app.update_service_for_test().is_checking());
}

fn check_now(app: &mut App) {
    app.apply_update_action(UpdateAction::CheckNow);
    settled(app);
}

fn rows(app: &mut App) -> String {
    app.render_overlay_rows_for_test(100, 30).join("\n")
}

fn press(app: &mut App, key: winit::keyboard::NamedKey) {
    app.drive_overlay_key_for_test(WinitKey::Named(key), false, false);
}

use winit::event::ElementState;
use winit::keyboard::NamedKey;

// ----- off by default: silence at rest -----

#[test]
fn dropping_the_test_window_waits_for_parked_state_workers_before_cleanup() {
    use crate::update::service::{Stage, StateWrite};
    use crate::update::state::NoticeState;
    use std::sync::{Arc, mpsc};
    let _p = primary(true);
    let app = app();
    let scratch = app.update_scratch_path_for_test();
    let service = Arc::clone(app.update_service_for_test());
    service.wait_for_clear_for_test();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    service.set_hook(Stage::BeforeWrite, move || {
        let _ = entered_tx.send(());
        let _ = release_rx
            .lock()
            .expect("lock")
            .recv_timeout(Duration::from_secs(5));
    });
    service
        .spawn_write(StateWrite::Notice(NoticeState::Shown))
        .expect("worker");
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("parked");
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        let _ = release_tx.send(());
    });
    drop(app);
    release.join().expect("release");
    let deadline = Instant::now() + Duration::from_secs(5);
    while service.last_write().is_none() && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(service.last_write().is_some());
    assert!(
        !scratch.exists(),
        "worker must not recreate the removed fixture"
    );
}

#[test]
fn a_default_window_schedules_nothing_reads_nothing_and_makes_no_request() {
    let _p = primary(true);
    let mut app = app();
    assert!(!app.update_vote_for_test().0);
    assert_eq!(app.update_deadline_for_test(), None);
    assert_eq!(app.update_wake_deadline(), None);
    assert!(
        !app.update_state_dir_exists_for_test(),
        "no state folder, file, or lock is created at rest"
    );
    app.update_maintenance(Instant::now() + Duration::from_secs(3600));
    app.handle_update_changed();
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        0
    );
    assert!(!app.update_state_dir_exists_for_test());
    assert_eq!(app.update_status_for_test(), "Automatic checks are off");
}

#[test]
fn the_install_channel_is_looked_up_only_when_settings_is_opened() {
    let _p = primary(true);
    let mut app = app();
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = true);
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = false);
    let _ = app.palette_entry_labels_for_test();
    assert!(
        !app.update_channel_known_for_test(),
        "no file-system lookup for the install channel at rest"
    );
    app.open_settings_section_for_test("Updates");
    assert!(app.update_channel_known_for_test());
}

#[test]
fn a_secondary_process_never_schedules_even_with_checks_on() {
    let _p = primary(false);
    let app = app_with(enabled_settings());
    assert!(app.update_vote_for_test().0);
    assert_eq!(app.update_deadline_for_test(), None);
}

#[test]
fn checks_on_plan_the_first_check_after_the_startup_delay_only() {
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    app.pump_update_until_for_test(|app| app.update_deadline_for_test().is_some());
    let deadline = app.update_deadline_for_test().expect("planned");
    let wait = deadline.saturating_duration_since(Instant::now());
    assert!(
        wait > Duration::from_secs(40) && wait <= Duration::from_secs(46),
        "{wait:?}"
    );
    app.update_maintenance(Instant::now());
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        0,
        "nothing is requested before it is due"
    );
    app.force_update_deadline_due_for_test();
    app.update_maintenance(Instant::now());
    settled(&mut app);
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        1
    );
}

// ----- Settings rows and actions -----

#[test]
fn the_updates_section_lists_its_rows_and_check_for_updates_makes_one_request() {
    let _p = primary(true);
    let mut app = app();
    app.open_settings_section_for_test("Updates");
    let text = rows(&mut app);
    for expected in [
        "Automatic update checks: off",
        "Check for updates:",
        "Status: Automatic checks are off",
        "Update step:",
        "Install guide:",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    assert!(!text.contains("View release:"), "no newer release is held");
    assert!(!text.contains("Skip this version:"));

    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    settled(&mut app);
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        1
    );
    assert!(
        !app.update_vote_for_test().0,
        "the action never flips the setting"
    );
    let after = rows(&mut app);
    assert!(
        after.contains("Status: Update check failed"),
        "status shows the failure in plain words:\n{after}"
    );
}

#[test]
fn a_newer_manual_result_shows_the_rows_the_banner_and_survives_checks_being_off() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
    assert_eq!(app.update_status_for_test(), "OdyTTY 99.0.0 is available");
    let signature = app.open_notice_overlay_signature();
    assert!(matches!(signature, OverlayFragment::OpenNotice { .. }));
    app.open_settings_section_for_test("Updates");
    let text = rows(&mut app);
    assert!(text.contains("View release:"), "{text}");
    assert!(text.contains("Skip this version:"), "{text}");
    assert!(
        text.contains("Status: OdyTTY 99.0.0 is available"),
        "{text}"
    );
}

#[test]
fn skipping_removes_the_banner_and_rows_persists_and_a_manual_check_shows_it_again() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    app.apply_update_action(UpdateAction::SkipVersion);
    app.pump_update_until_for_test(|app| app.update_status_for_test() == "Version 99.0.0 skipped");
    assert_eq!(app.update_banner_for_test(), None);
    assert_eq!(app.update_status_for_test(), "Version 99.0.0 skipped");
    app.pump_update_until_for_test(|app| {
        app.update_service_for_test()
            .peek_state()
            .is_some_and(|state| state.skipped == Some(NEWER))
    });
    app.open_settings_section_for_test("Updates");
    let text = rows(&mut app);
    assert!(!text.contains("Skip this version:"), "{text}");
    assert!(text.contains("Status: Version 99.0.0 skipped"), "{text}");
    app.close_overlay_for_test();
    // The manual cooldown is 30 s of wall time; a fresh service state avoids it.
    app.update_service_for_test()
        .forget_manual_cooldown_for_test();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
}

#[test]
fn blocked_state_read_does_not_block_opening_settings() {
    use crate::update::service::Stage;
    use std::sync::{Arc, mpsc};
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    let service = Arc::clone(app.update_service_for_test());
    app.pump_update_until_for_test(|_| service.display_snapshot().is_some());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    service.set_hook(Stage::BeforeSnapshot, move || {
        let _ = entered_tx.send(());
        let _ = release_rx
            .lock()
            .expect("lock")
            .recv_timeout(Duration::from_secs(2));
    });
    service.request_snapshot().expect("snapshot worker");
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("read parked");
    let start = Instant::now();
    app.open_settings_section_for_test("Updates");
    let elapsed = start.elapsed();
    let _ = release_tx.send(());
    assert!(
        elapsed < Duration::from_millis(500),
        "opening Settings waited for the state read: {elapsed:?}"
    );
}

#[test]
fn another_window_revokes_a_consumed_manual_result_on_all_surfaces() {
    use std::sync::Arc;
    let _p = primary(true);
    let mut first = app_with(enabled_settings());
    let mut second = app_with(enabled_settings());
    second.share_update_service_for_test(Arc::clone(first.update_service_for_test()));
    first.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut first);
    second.handle_update_changed();
    assert!(second.update_status_for_test().contains("99.0.0"));
    second.open_settings_section_for_test("Updates");
    assert!(rows(&mut second).contains("99.0.0"));
    first.open_about_for_test();
    assert!(rows(&mut first).contains("99.0.0"));
    first.apply_unsaved_external_edit_for_test(|s| s.update_checks_enabled = false);
    assert!(!rows(&mut first).contains("99.0.0"));
    assert!(
        !rows(&mut second).contains("99.0.0"),
        "render revalidates before an event is delivered"
    );
    second.handle_update_changed();
    assert!(!second.update_status_for_test().contains("99.0.0"));
    assert!(!rows(&mut second).contains("99.0.0"));
    assert!(
        !second
            .palette_entry_labels_for_test()
            .iter()
            .any(|s| s == "Update: View release")
    );
    assert_eq!(second.update_banner_for_test(), None);
}

#[test]
fn consumed_manual_result_is_hidden_after_revocation() {
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    assert_eq!(app.update_status_for_test(), "OdyTTY 99.0.0 is available");
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = false);
    assert_eq!(app.update_status_for_test(), "Automatic checks are off");
    assert_eq!(app.update_banner_for_test(), None);
    assert!(
        !app.palette_entry_labels_for_test()
            .iter()
            .any(|label| label == "Update: View release")
    );
}

#[test]
fn an_older_skip_event_does_not_dismiss_a_newer_manual_result() {
    use crate::update::service::StateWrite;
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    let service = Arc::clone(app.update_service_for_test());
    app.apply_update_action(UpdateAction::SkipVersion);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !service
        .writes_since(0)
        .iter()
        .any(|done| done.write == StateWrite::Skip(NEWER) && done.ok)
    {
        assert!(Instant::now() < deadline, "skip write did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    service.forget_manual_cooldown_for_test();
    app.update_transport_for_test().push_release("v99.0.0");
    app.apply_update_action(UpdateAction::CheckNow);
    while service.is_checking() {
        assert!(Instant::now() < deadline, "manual check did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    app.handle_update_changed();
    assert_eq!(app.update_status_for_test(), "OdyTTY 99.0.0 is available");
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
}

#[test]
fn a_later_automatic_completion_does_not_undo_a_pending_skip_event() {
    use crate::update::service::{Stage, StateWrite};
    use std::sync::mpsc;
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    let service = Arc::clone(app.update_service_for_test());
    service.forget_auto_schedule_for_test();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    service.set_hook(Stage::AfterRecord, move || {
        let _ = entered_tx.send(());
        let _ = release_rx
            .lock()
            .expect("lock")
            .recv_timeout(Duration::from_secs(10));
    });
    app.update_transport_for_test().push_release("v99.0.0");
    service.spawn_auto(|| {}).expect("automatic worker");
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("automatic worker parked");
    app.apply_update_action(UpdateAction::SkipVersion);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !service
        .writes_since(0)
        .iter()
        .any(|done| done.write == StateWrite::Skip(NEWER) && done.ok)
    {
        assert!(Instant::now() < deadline, "skip write did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    release_tx.send(()).expect("release");
    while service.is_checking() {
        assert!(Instant::now() < deadline, "automatic check did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    app.handle_update_changed();
    assert_eq!(app.update_status_for_test(), "Version 99.0.0 skipped");
}

#[test]
fn a_successful_skip_is_applied_to_other_windows_with_the_same_result() {
    use std::sync::Arc;
    let _p = primary(true);
    let mut first = app();
    let mut second = app();
    second.share_update_service_for_test(Arc::clone(first.update_service_for_test()));
    first.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut first);
    second.handle_update_changed();
    assert!(second.update_status_for_test().contains("99.0.0"));
    first.apply_update_action(UpdateAction::SkipVersion);
    first
        .pump_update_until_for_test(|app| app.update_status_for_test() == "Version 99.0.0 skipped");
    second.handle_update_changed();
    assert_eq!(second.update_status_for_test(), "Version 99.0.0 skipped");
    assert!(
        !second
            .palette_entry_labels_for_test()
            .iter()
            .any(|s| s == "Update: View release")
    );
}

#[test]
fn refused_skip_worker_keeps_the_result_actionable_and_reports_failure() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    app.update_service_for_test().refuse_next_write_for_test();
    app.apply_update_action(UpdateAction::SkipVersion);
    assert!(app.open_notice_message_for_test().is_some());
    assert_eq!(app.update_status_for_test(), "OdyTTY 99.0.0 is available");
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
}

#[test]
fn failed_skip_keeps_the_result_actionable_and_reports_failure() {
    let _p = primary(true);
    let mut other = app();
    let mut app = app();
    other.share_update_service_for_test(Arc::clone(app.update_service_for_test()));
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    app.update_service_for_test()
        .set_fail_point_for_test(FailPoint::Save);
    app.apply_update_action(UpdateAction::SkipVersion);
    app.pump_update_until_for_test(|app| app.open_notice_message_for_test().is_some());
    assert_eq!(app.update_status_for_test(), "OdyTTY 99.0.0 is available");
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
    other.handle_update_changed();
    assert_eq!(other.update_status_for_test(), "OdyTTY 99.0.0 is available");
    assert_eq!(
        app.update_service_for_test()
            .peek_state()
            .expect("state")
            .skipped,
        None
    );
}

#[test]
fn a_manual_denial_reaches_the_settings_status_in_actionable_words() {
    let _p = primary(true);
    let mut app = app();
    app.update_service_for_test()
        .set_fail_point_for_test(FailPoint::Lock);
    check_now(&mut app);
    assert_eq!(
        app.update_status_for_test(),
        "Couldn't check for updates: OdyTTY could not use its state folder."
    );
    assert_eq!(
        app.update_banner_for_test(),
        None,
        "a denial is not a banner"
    );
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        0
    );
}

#[test]
fn two_clicks_never_make_two_overlapping_requests() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v0.1.0");
    app.apply_update_action(UpdateAction::CheckNow);
    app.apply_update_action(UpdateAction::CheckNow);
    settled(&mut app);
    assert!(app.update_transport_for_test().calls.load(Ordering::SeqCst) <= 1);
}

// ----- revocation reaches the screen -----

#[test]
fn a_denied_automatic_attempt_looks_again_at_the_persisted_schedule_not_never() {
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    // Another process (or an earlier run) already spent today's check.
    app.update_transport_for_test().push_release("v0.1.0");
    app.run_due_auto_check_for_test();
    let after_first = app.update_deadline_for_test().expect("re-planned");
    // A second attempt now is denied by the cap and nothing is requested.
    app.force_update_deadline_due_for_test();
    let calls = app.update_transport_for_test().calls.load(Ordering::SeqCst);
    app.update_maintenance(Instant::now());
    app.pump_update_until_for_test(|app| !app.update_service_for_test().is_checking());
    std::thread::sleep(Duration::from_millis(50));
    app.handle_update_changed();
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        calls,
        "the cap denied it before the transport"
    );
    let again = app.update_deadline_for_test().expect("planned again");
    assert!(
        again >= after_first - Duration::from_secs(5),
        "back to roughly the next daily slot, not a hot loop"
    );
    assert!(again > Instant::now() + Duration::from_secs(3600));
}

#[test]
fn turning_checks_off_clears_the_banner_the_schedule_and_the_cached_notice() {
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    app.pump_update_until_for_test(|app| app.update_deadline_for_test().is_some());
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    assert_eq!(app.update_banner_for_test(), Some(NEWER));

    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = false);
    assert!(!app.update_vote_for_test().0);
    assert_eq!(app.update_deadline_for_test(), None);
    assert_eq!(app.update_banner_for_test(), None);
    assert_eq!(app.update_service_for_test().cached_newer(), None);
}

#[test]
fn turning_checks_on_plans_a_check_soon_but_not_instantly() {
    let _p = primary(true);
    let mut app = app();
    assert_eq!(app.update_deadline_for_test(), None);
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = true);
    app.pump_update_until_for_test(|app| app.update_deadline_for_test().is_some());
    let wait = app
        .update_deadline_for_test()
        .expect("planned")
        .saturating_duration_since(Instant::now());
    assert!(
        wait > Duration::from_secs(3) && wait <= Duration::from_secs(6),
        "{wait:?}"
    );
}

#[test]
fn the_update_changed_event_is_handled_and_not_session_scoped() {
    let mut app = app();
    assert!(UserEvent::UpdateChanged.routed_session().is_none());
    let before = app.update_status_for_test();
    app.apply_user_event(UserEvent::UpdateChanged);
    assert_eq!(app.update_status_for_test(), before);
}

// ----- the first-launch card -----

fn scratch_config(app: &mut App) -> crate::test_dirs::ScratchDir {
    let dir = crate::test_dirs::ScratchDir::new("ouconf");
    let path = dir.path().join("odytty.conf");
    std::fs::write(&path, "").expect("config");
    app.set_config_path_for_test(path);
    dir
}

#[test]
fn only_an_eligible_new_install_is_asked_and_the_marker_comes_first() {
    let _p = primary(true);
    let mut plain = app();
    plain.update_after_onboarding();
    assert_eq!(plain.update_consent_flow_for_test(), ConsentFlow::Idle);
    assert!(!plain.update_state_dir_exists_for_test());

    let mut app = app();
    let _config_dir = scratch_config(&mut app);
    app.make_first_run_eligible_for_test();
    app.update_after_onboarding();
    app.pump_update_until_for_test(|app| app.update_consent_flow_for_test() != ConsentFlow::Idle);
    assert!(matches!(
        app.update_consent_flow_for_test(),
        ConsentFlow::AwaitingMarker | ConsentFlow::ReadyToOpen
    ));
    assert!(
        !app.overlay_open_for_test(),
        "the card waits for the marker"
    );
    app.pump_update_until_for_test(|app| {
        app.update_consent_flow_for_test() == ConsentFlow::ReadyToOpen
    });
    assert_eq!(
        app.update_service_for_test()
            .peek_state()
            .expect("state")
            .notice,
        Some(crate::update::state::NoticeState::Shown),
        "the marker is on disk before the card opens"
    );
    app.update_maintenance(Instant::now());
    assert!(app.overlay_is_update_consent_for_test());
    assert!(!app.update_vote_for_test().0, "asking enables nothing");
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        0
    );
}

#[test]
fn a_failed_marker_write_shows_no_card_keeps_checks_off_and_says_so_once() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = scratch_config(&mut app);
    app.make_first_run_eligible_for_test();
    app.update_service_for_test()
        .set_fail_point_for_test(FailPoint::Save);
    app.update_after_onboarding();
    app.pump_update_until_for_test(|app| {
        app.update_consent_flow_for_test() == ConsentFlow::Idle
            && app.open_notice_message_for_test().is_some()
    });
    assert!(!app.overlay_is_update_consent_for_test());
    assert!(!app.update_vote_for_test().0);
    let notice = app.open_notice_message_for_test().expect("notice");
    assert!(notice.starts_with("Update checks stay off:"), "{notice}");
    app.update_maintenance(Instant::now());
    assert!(
        !app.overlay_is_update_consent_for_test(),
        "never opens later either"
    );
}

fn open_card(app: &mut App) -> crate::test_dirs::ScratchDir {
    let dir = scratch_config(app);
    app.make_first_run_eligible_for_test();
    app.update_after_onboarding();
    app.pump_update_until_for_test(|app| {
        app.update_consent_flow_for_test() == ConsentFlow::ReadyToOpen
    });
    app.update_maintenance(Instant::now());
    assert!(app.overlay_is_update_consent_for_test());
    dir
}

#[test]
fn a_clipped_card_cannot_enable_checks_until_its_choices_are_visible() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = open_card(&mut app);
    app.resize_grid_with_padding_for_test(cell(10, 20), WindowPadding::ZERO, 200, 160);
    press(&mut app, NamedKey::ArrowRight);
    press(&mut app, NamedKey::Enter);
    assert!(app.overlay_is_update_consent_for_test());
    assert!(!app.update_vote_for_test().0);
}

#[test]
fn short_card_scrolls_the_full_disclosure_before_reachable_choices() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = open_card(&mut app);
    app.resize_grid_with_padding_for_test(cell(10, 20), WindowPadding::ZERO, 400, 200);
    let mut seen = String::new();
    for _ in 0..60 {
        let text = app.render_overlay_rows_for_test(40, 10).join("\n");
        seen.push_str(&text);
        if text.contains("Enable checks") {
            break;
        }
        press(&mut app, NamedKey::ArrowDown);
    }
    assert!(seen.contains("api.github.com"));
    assert!(seen.contains("terminal content"));
    assert!(seen.contains("usage") && seen.contains("data"));
    assert!(seen.contains("Enable checks"));
    press(&mut app, NamedKey::ArrowRight);
    press(&mut app, NamedKey::Enter);
    assert!(!app.overlay_is_update_consent_for_test());
    assert!(app.update_vote_for_test().0);
}

#[test]
fn escape_and_enter_on_the_initial_focus_keep_checks_off_and_record_it() {
    let _p = primary(true);
    for key in [NamedKey::Escape, NamedKey::Enter] {
        let mut app = app();
        let _config_dir = open_card(&mut app);
        press(&mut app, key);
        assert!(!app.overlay_is_update_consent_for_test());
        assert!(!app.update_vote_for_test().0, "{key:?}");
        assert_eq!(app.update_deadline_for_test(), None);
        app.pump_update_until_for_test(|app| {
            app.update_service_for_test()
                .peek_state()
                .is_some_and(|state| {
                    state.notice == Some(crate::update::state::NoticeState::Declined)
                })
        });
        assert_eq!(
            app.update_transport_for_test().calls.load(Ordering::SeqCst),
            0
        );
    }
}

#[test]
fn enable_checks_writes_the_setting_first_then_votes_on_and_plans_a_check() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = open_card(&mut app);
    let config = app.config_path_for_test().expect("config path");
    press(&mut app, NamedKey::ArrowRight);
    press(&mut app, NamedKey::Enter);
    assert!(!app.overlay_is_update_consent_for_test());
    let written = std::fs::read_to_string(&config).expect("config");
    assert!(written.contains("update_checks_enabled = on"), "{written}");
    assert!(app.update_vote_for_test().0);
    assert!(app.update_deadline_for_test().is_some());
    app.pump_update_until_for_test(|app| {
        app.update_service_for_test()
            .peek_state()
            .is_some_and(|state| state.notice == Some(crate::update::state::NoticeState::Enabled))
    });
}

#[test]
fn enable_with_an_unwritable_config_keeps_checks_off_says_so_and_never_records_enabled() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = open_card(&mut app);
    // A directory where the config file should be: the write must fail.
    let blocked = crate::test_dirs::ScratchDir::new("oublock");
    let directory = blocked.path().join("config-directory");
    std::fs::create_dir(&directory).expect("directory");
    app.set_config_path_for_test(directory);
    press(&mut app, NamedKey::ArrowRight);
    press(&mut app, NamedKey::Enter);
    assert!(!app.update_vote_for_test().0, "checks stay off");
    assert_eq!(app.update_deadline_for_test(), None);
    let notice = app
        .open_notice_message_for_test()
        .expect("a notice says so");
    assert!(notice.starts_with("Update checks stay off:"), "{notice}");
    // The marker stays `shown`: nothing recorded the choice as enabled.
    assert_eq!(
        app.update_service_for_test()
            .peek_state()
            .expect("state")
            .notice,
        Some(crate::update::state::NoticeState::Shown)
    );
}

#[test]
fn key_repeats_and_releases_never_answer_the_card() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = open_card(&mut app);
    app.drive_overlay_repeat_key_for_test(WinitKey::Named(NamedKey::Enter), false, false);
    assert!(
        app.overlay_is_update_consent_for_test(),
        "a repeat is not an answer"
    );
    app.drive_overlay_release_key_for_test(WinitKey::Named(NamedKey::Enter));
    assert!(
        app.overlay_is_update_consent_for_test(),
        "a release is not an answer"
    );
    assert!(!app.update_vote_for_test().0);
}

#[test]
fn the_card_waits_behind_another_overlay_instead_of_replacing_it() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = scratch_config(&mut app);
    app.make_first_run_eligible_for_test();
    app.update_after_onboarding();
    app.open_settings_overlay_for_test();
    app.pump_update_until_for_test(|app| {
        app.update_consent_flow_for_test() == ConsentFlow::ReadyToOpen
    });
    app.update_maintenance(Instant::now());
    assert!(!app.overlay_is_update_consent_for_test());
    assert_eq!(app.update_consent_flow_for_test(), ConsentFlow::ReadyToOpen);
    app.close_overlay_for_test();
    app.update_maintenance(Instant::now());
    assert!(app.overlay_is_update_consent_for_test());
}

#[test]
fn two_windows_cannot_both_claim_the_pending_consent_card() {
    use crate::update::service::Stage;
    use std::sync::{Arc, mpsc};
    let _p = primary(true);
    let mut first = app();
    let mut second = app();
    let service = Arc::clone(first.update_service_for_test());
    second.share_update_service_for_test(Arc::clone(&service));
    let _first_config_dir = scratch_config(&mut first);
    let _second_config_dir = scratch_config(&mut second);
    first.make_first_run_eligible_for_test();
    second.make_first_run_eligible_for_test();
    service.request_snapshot().expect("snapshot worker");
    first.pump_update_until_for_test(|_| service.display_snapshot().is_some());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    service.set_hook(Stage::BeforeWrite, move || {
        let _ = entered_tx.send(());
        let _ = release_rx.lock().expect("lock").recv();
    });
    first.update_after_onboarding();
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("write parked");
    second.update_after_onboarding();
    assert_eq!(second.update_consent_flow_for_test(), ConsentFlow::Idle);
    release_tx.send(()).expect("release");
}

#[test]
fn enabling_while_initial_snapshot_is_parked_never_offers_consent() {
    use crate::update::service::Stage;
    use std::sync::{Arc, mpsc};
    let _p = primary(true);
    let mut app = app();
    let _config_dir = scratch_config(&mut app);
    app.make_first_run_eligible_for_test();
    let service = Arc::clone(app.update_service_for_test());
    service.wait_for_clear_for_test();
    service.reset_snapshot_for_test();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    service.set_hook(Stage::BeforeSnapshot, move || {
        let _ = entered_tx.send(());
        let _ = release_rx
            .lock()
            .expect("lock")
            .recv_timeout(Duration::from_secs(5));
    });
    app.update_after_onboarding();
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("snapshot parked");
    app.apply_unsaved_external_edit_for_test(|s| s.update_checks_enabled = true);
    release_tx.send(()).expect("release");
    app.pump_update_until_for_test(|_| service.display_snapshot().is_some());
    app.handle_update_changed();
    app.update_maintenance(Instant::now());
    assert!(!app.overlay_is_update_consent_for_test());
    assert_ne!(
        app.update_consent_flow_for_test(),
        ConsentFlow::AwaitingMarker
    );
}

#[test]
fn enabling_while_marker_write_is_parked_never_reopens_the_card() {
    use crate::update::service::Stage;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, mpsc};
    let _p = primary(true);
    let mut app = app();
    let _config_dir = scratch_config(&mut app);
    app.make_first_run_eligible_for_test();
    let service = Arc::clone(app.update_service_for_test());
    service.request_snapshot().expect("snapshot worker");
    app.pump_update_until_for_test(|_| service.display_snapshot().is_some());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let first = AtomicBool::new(true);
    service.set_hook(Stage::BeforeWrite, move || {
        if first.swap(false, Ordering::SeqCst) {
            let _ = entered_tx.send(());
            let _ = release_rx.lock().expect("lock").recv();
        }
    });
    app.update_after_onboarding();
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("marker parked");
    app.apply_unsaved_external_edit_for_test(|s| s.update_checks_enabled = true);
    release_tx.send(()).expect("release");
    app.pump_update_until_for_test(|_| service.peek_state().is_some_and(|s| s.notice.is_some()));
    app.handle_update_changed();
    app.update_maintenance(Instant::now());
    assert!(!app.overlay_is_update_consent_for_test());
}

#[test]
fn enabling_while_card_waits_cancels_the_pending_question() {
    let _p = primary(true);
    let mut app = app();
    let _config_dir = scratch_config(&mut app);
    app.make_first_run_eligible_for_test();
    app.open_settings_overlay_for_test();
    app.update_after_onboarding();
    app.pump_update_until_for_test(|app| {
        app.update_consent_flow_for_test() == ConsentFlow::ReadyToOpen
    });
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = true);
    app.close_overlay_for_test();
    app.update_maintenance(Instant::now());
    assert!(!app.overlay_is_update_consent_for_test());
}

// ----- the banner's pointer targets -----

#[derive(Clone, Default)]
struct BannerRecordingWriter(Arc<Mutex<Vec<u8>>>);
impl Write for BannerRecordingWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("recording").extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn banner_pointer_uses_content_geometry_with_rail_and_hidden_tab_bar() {
    let _p = primary(true);
    for (rail, bar) in [(true, true), (false, false), (true, false)] {
        for action in [
            crate::update::view::BannerZone::ViewRelease,
            crate::update::view::BannerZone::SkipVersion,
            crate::update::view::BannerZone::Dismiss,
        ] {
            let recorder = BannerRecordingWriter::default();
            let bytes = Arc::clone(&recorder.0);
            let writer: PtyWriter = Arc::new(Mutex::new(Box::new(recorder)));
            let settings = Settings {
                always_show_tab_bar: bar,
                ..Settings::default()
            };
            let (mut app, terminal) = headless_app_with_writer(
                NativeOptions::default(),
                Dimensions::new(80, 24),
                settings,
                writer,
            );
            app.on_window_focus_changed_for_test(true);
            app.set_test_cell_for_test(cell(10, 20));
            app.set_test_surface_for_test(800, 480, WindowPadding::ZERO);
            app.set_tab_rail_width_manual_for_test(12);
            app.set_workspace_rail_for_test(if rail { "left" } else { "auto" });
            let (top, side) = app.tab_reserve_for_test();
            assert_eq!(top > 0, bar, "bar={bar} rail={rail}");
            assert_eq!(side > 0, rail, "bar={bar} rail={rail}");
            terminal
                .lock()
                .expect("terminal")
                .advance(b"\x1b[?1000h\x1b[?1006h");
            app.update_transport_for_test().push_release("v99.0.0");
            check_now(&mut app);
            let layout = app
                .update_banner_layout_for_test(app.banner_columns_for_test())
                .expect("banner");
            let (offset_x, offset_y) = app.tab_chrome_offset_px_for_test().expect("geometry");
            app.pointer_move_for_test(offset_x + 25.0, offset_y + 12.0);
            app.mouse_left_press_for_test();
            app.mouse_left_release_for_test();
            assert_eq!(
                &*bytes.lock().expect("bytes"),
                b"\x1b[<0;3;1M\x1b[<0;3;1m",
                "bar={bar} rail={rail}"
            );
            bytes.lock().expect("bytes").clear();
            let column = layout
                .zones
                .iter()
                .find(|(zone, _)| *zone == action)
                .expect("zone")
                .1
                .start;
            app.pointer_move_for_test(offset_x + (column as f64 + 0.5) * 10.0, offset_y + 12.0);
            app.mouse_left_press_for_test();
            app.pointer_move_for_test(offset_x + 15.0, offset_y + 25.0);
            app.mouse_left_release_for_test();
            assert!(
                bytes.lock().expect("bytes").is_empty(),
                "banner press owns release: bar={bar} rail={rail}"
            );
            match action {
                crate::update::view::BannerZone::ViewRelease => assert_eq!(
                    app.update_opened_for_test(),
                    Some("https://github.com/ghreprimand/odytty/releases/tag/v99.0.0")
                ),
                crate::update::view::BannerZone::SkipVersion => {
                    app.pump_update_until_for_test(|app| {
                        app.update_status_for_test() == "Version 99.0.0 skipped"
                    })
                }
                crate::update::view::BannerZone::Dismiss => {
                    assert_eq!(app.update_banner_for_test(), None)
                }
            }
        }
    }
}

/// The file-open confirmation is modal: while it is open it owns the pointer
/// and the keyboard, so a press on the banner row never activates View release,
/// Skip or Dismiss, and nothing reaches the terminal or the opener.
#[test]
fn an_open_file_confirmation_owns_input_and_the_banner_row_stays_inert() {
    let _p = primary(true);
    for action in [
        crate::update::view::BannerZone::ViewRelease,
        crate::update::view::BannerZone::SkipVersion,
        crate::update::view::BannerZone::Dismiss,
    ] {
        let recorder = BannerRecordingWriter::default();
        let bytes = Arc::clone(&recorder.0);
        let writer: PtyWriter = Arc::new(Mutex::new(Box::new(recorder)));
        let (mut app, terminal) = headless_app_with_writer(
            NativeOptions::default(),
            Dimensions::new(80, 24),
            Settings::default(),
            writer,
        );
        app.on_window_focus_changed_for_test(true);
        app.set_test_cell_for_test(cell(10, 20));
        app.set_test_surface_for_test(800, 480, WindowPadding::ZERO);
        app.enable_fake_macos_opener_for_test();
        terminal
            .lock()
            .expect("terminal")
            .advance(b"\x1b[?1000h\x1b[?1006h");
        app.update_transport_for_test().push_release("v99.0.0");
        check_now(&mut app);
        assert_eq!(app.update_banner_for_test(), Some(NEWER));
        let layout = app
            .update_banner_layout_for_test(app.banner_columns_for_test())
            .expect("banner");
        let column = layout
            .zones
            .iter()
            .find(|(zone, _)| *zone == action)
            .expect("zone")
            .1
            .start;
        let (offset_x, offset_y) = app.tab_chrome_offset_px_for_test().expect("geometry");
        assert!(app.open_terminal_uri_for_test("file:///tmp/one"));
        let _ = app.render_overlay_rows_for_test(80, 24);
        assert!(app.overlay_open_for_test(), "{action:?}");
        app.pointer_move_for_test(offset_x + (column as f64 + 0.5) * 10.0, offset_y + 12.0);
        app.mouse_left_press_for_test();
        app.mouse_left_release_for_test();
        assert_eq!(app.update_opened_for_test(), None, "{action:?}");
        assert_eq!(app.update_banner_for_test(), Some(NEWER), "{action:?}");
        assert_ne!(
            app.update_status_for_test(),
            "Version 99.0.0 skipped",
            "{action:?}"
        );
        assert!(bytes.lock().expect("bytes").is_empty(), "{action:?}");
        assert!(app.fake_opened_for_test().is_empty(), "{action:?}");
        // The keyboard belongs to the confirmation too: Enter cancels it and
        // still leaves the banner and the opener untouched.
        if app.overlay_open_for_test() {
            app.drive_overlay_key_for_test(
                WinitKey::Named(winit::keyboard::NamedKey::Enter),
                false,
                false,
            );
        }
        assert!(app.fake_opened_for_test().is_empty(), "{action:?}");
        assert_eq!(app.update_opened_for_test(), None, "{action:?}");
        assert_eq!(app.update_banner_for_test(), Some(NEWER), "{action:?}");
    }
}

#[test]
fn a_press_on_a_banner_zone_acts_and_a_press_elsewhere_reaches_the_terminal() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
    app.set_test_cell_for_test(CellSize {
        width: 10,
        height: 20,
        baseline: 15,
    });
    let layout = app.update_banner_layout_for_test(80).expect("banner");
    // Press on the sentence (not a zone): the banner stays.
    app.set_pointer_px_for_test(55.0, 5.0);
    app.set_pointer_cell_for_test(0, 5);
    app.mouse_left_press_for_test();
    app.mouse_left_release_for_test();
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
    // Press on Skip: acts.
    let skip = layout
        .zones
        .iter()
        .find(|(zone, _)| *zone == crate::update::view::BannerZone::SkipVersion)
        .expect("skip zone")
        .1
        .start;
    app.set_pointer_px_for_test(skip as f64 * 10.0 + 2.0, 5.0);
    app.set_pointer_cell_for_test(0, skip);
    app.mouse_left_press_for_test();
    app.pump_update_until_for_test(|app| app.update_status_for_test() == "Version 99.0.0 skipped");
    assert_eq!(app.update_banner_for_test(), None);
    assert_eq!(app.update_status_for_test(), "Version 99.0.0 skipped");
}

#[test]
fn the_banner_owns_its_press_and_the_paired_release_and_nothing_else() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    app.set_test_cell_for_test(CellSize {
        width: 10,
        height: 20,
        baseline: 15,
    });
    let layout = app.update_banner_layout_for_test(80).expect("banner");
    let dismiss = layout
        .zones
        .iter()
        .find(|(zone, _)| *zone == crate::update::view::BannerZone::Dismiss)
        .expect("dismiss zone")
        .1
        .start;
    // A release with no banner press before it is the terminal's.
    assert!(!app.banner_button_for_test(ElementState::Released));
    app.set_pointer_px_for_test(dismiss as f64 * 10.0 + 2.0, 5.0);
    app.set_pointer_cell_for_test(0, dismiss);
    assert!(app.banner_button_for_test(ElementState::Pressed));
    assert_eq!(app.update_banner_for_test(), None, "Dismiss closed it");
    assert!(
        app.banner_button_for_test(ElementState::Released),
        "the release of a press the banner took is the banner's"
    );
    assert!(
        !app.banner_button_for_test(ElementState::Released),
        "and only once"
    );
}

#[test]
fn a_new_non_banner_press_clears_an_unreleased_banner_press() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    let layout = app.update_banner_layout_for_test(80).expect("banner");
    let dismiss = layout
        .zones
        .iter()
        .find(|(zone, _)| *zone == crate::update::view::BannerZone::Dismiss)
        .expect("dismiss")
        .1
        .start;
    app.set_pointer_cell_for_test(0, dismiss);
    assert!(app.banner_button_for_test(ElementState::Pressed));
    app.set_pointer_cell_for_test(1, 3);
    assert!(!app.banner_button_for_test(ElementState::Pressed));
    assert!(!app.banner_button_for_test(ElementState::Released));
}

#[test]
fn an_automatic_result_is_announced_once_and_never_for_a_skipped_version() {
    let _p = primary(true);
    // Control: an unskipped newer version is announced, and marked announced.
    let mut app = app_with(enabled_settings());
    app.update_transport_for_test().push_release("v99.0.0");
    app.run_due_auto_check_for_test();
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
    app.pump_update_until_for_test(|app| {
        app.update_service_for_test()
            .peek_state()
            .is_some_and(|state| state.notified == Some(NEWER))
    });
    // Dismissed and found again by the next day's check: not announced twice.
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = false);
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = true);
    app.update_service_for_test()
        .forget_auto_schedule_for_test();
    app.update_transport_for_test().push_release("v99.0.0");
    app.run_due_auto_check_for_test();
    assert_eq!(app.update_banner_for_test(), None, "already announced");

    // A skipped version is never announced automatically.
    let mut skipped = app_with(enabled_settings());
    skipped
        .update_service_for_test()
        .apply_write(crate::update::service::StateWrite::Skip(NEWER))
        .expect("skip");
    skipped.update_transport_for_test().push_release("v99.0.0");
    skipped.run_due_auto_check_for_test();
    assert_eq!(skipped.update_banner_for_test(), None);
    assert_eq!(
        skipped.update_status_for_test(),
        "Version 99.0.0 skipped",
        "Settings still says so"
    );
}

#[test]
fn a_banner_held_back_by_an_open_overlay_appears_after_it_closes_unless_another_window_took_it() {
    let _p = primary(true);
    for other_window_took_it in [false, true] {
        let mut app = app_with(enabled_settings());
        app.open_settings_overlay_for_test();
        if other_window_took_it {
            assert!(app.update_service_for_test().claim_banner(NEWER));
        }
        app.update_transport_for_test().push_release("v99.0.0");
        app.run_due_auto_check_for_test();
        assert_eq!(
            app.update_banner_for_test(),
            None,
            "nothing is raised over an open overlay"
        );
        app.close_overlay_for_test();
        app.update_maintenance(Instant::now());
        assert_eq!(
            app.update_banner_for_test(),
            if other_window_took_it {
                None
            } else {
                Some(NEWER)
            }
        );
    }
}

// ----- palette -----

#[test]
fn the_palette_lists_check_always_and_the_release_actions_only_while_held() {
    let _p = primary(true);
    let mut app = app();
    let labels = app.palette_entry_labels_for_test();
    assert!(labels.iter().any(|l| l == "Update: Check for updates"));
    assert!(!labels.iter().any(|l| l == "Update: View release"));
    assert!(!labels.iter().any(|l| l == "Update: Skip this version"));
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    let labels = app.palette_entry_labels_for_test();
    assert!(labels.iter().any(|l| l == "Update: View release"));
    assert!(labels.iter().any(|l| l == "Update: Skip this version"));
    app.handle_palette_action_for_test("update-skip-version");
    app.pump_update_until_for_test(|app| app.update_status_for_test() == "Version 99.0.0 skipped");
    assert_eq!(app.update_banner_for_test(), None);
}

// ----- About -----

#[test]
fn about_shows_the_one_line_status_and_a_check_button() {
    let _p = primary(true);
    let mut app = app();
    app.open_about_for_test();
    let text = rows(&mut app);
    assert!(text.contains("Updates: Automatic checks are off"), "{text}");
    assert!(text.contains("[ Check for updates ]"), "{text}");
    for _ in 0..3 {
        press(&mut app, NamedKey::ArrowDown);
    }
    press(&mut app, NamedKey::Enter);
    settled(&mut app);
    assert_eq!(
        app.update_transport_for_test().calls.load(Ordering::SeqCst),
        1
    );
    assert!(rows(&mut app).contains("Updates: Update check failed"));
}

/// A worker retains its outcome and then clears its in-flight flag. When the
/// flag turns false between the handler run and the predicate read of one pump
/// iteration, the outcome must still be handled before the pump returns.
#[test]
fn the_pump_handles_an_outcome_that_lands_between_the_handler_and_the_predicate() {
    use crate::update::service::Stage;
    use std::sync::mpsc;
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go_rx = Mutex::new(go_rx);
    app.update_service_for_test()
        .set_hook(Stage::BeforeCheck, move || {
            let _ = go_rx
                .lock()
                .expect("lock")
                .recv_timeout(Duration::from_secs(10));
        });
    app.apply_update_action(UpdateAction::CheckNow);
    let released = std::cell::Cell::new(false);
    app.pump_update_until_for_test(|app| {
        // The first handler run saw nothing (the worker is parked). Let the
        // worker finish entirely before this predicate reads the flag.
        if !released.replace(true) {
            go_tx.send(()).expect("release");
            while app.update_service_for_test().is_checking() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        !app.update_service_for_test().is_checking()
    });
    assert_eq!(app.update_banner_for_test(), Some(NEWER));
}

#[test]
fn a_finished_check_whose_event_is_still_queued_is_dropped_when_checks_are_turned_off() {
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    app.update_transport_for_test().push_release("v99.0.0");
    app.force_update_deadline_due_for_test();
    app.update_maintenance(std::time::Instant::now());
    // The worker finishes and queues its event; the window does not handle it.
    let give_up = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.update_service_for_test().is_checking() {
        assert!(std::time::Instant::now() < give_up, "worker never ended");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = false);
    // The event is consumed after the revoke: no banner, no result, no cache,
    // and turning checks back on does not bring any of it back.
    app.handle_update_changed();
    assert_eq!(app.update_banner_for_test(), None);
    app.apply_unsaved_external_edit_for_test(|settings| settings.update_checks_enabled = true);
    app.handle_update_changed();
    assert_eq!(app.update_banner_for_test(), None);
    assert_eq!(app.update_service_for_test().cached_newer(), None);
    app.update_service_for_test().wait_for_clear_for_test();
    assert_eq!(
        app.update_service_for_test()
            .peek_state()
            .and_then(|state| state.latest),
        None
    );
}

#[test]
fn higher_priority_notices_never_activate_hidden_banner_targets() {
    let _p = primary(true);
    let mut app = app();
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    let layout = app.update_banner_layout_for_test(80).expect("banner");
    let view = layout
        .zones
        .iter()
        .find(|(zone, _)| *zone == crate::update::view::BannerZone::ViewRelease)
        .expect("view")
        .1
        .start;
    app.set_pointer_cell_for_test(0, view);
    app.raise_open_notice("local notice".to_owned());
    assert!(!app.banner_button_for_test(ElementState::Pressed));
    assert!(!app.banner_button_for_test(ElementState::Released));
    assert_eq!(app.update_opened_for_test(), None);
    app.update_open_notice(Instant::now() + Duration::from_secs(60));
    app.queue_osc52_prompt_for_test();
    assert!(!app.banner_button_for_test(ElementState::Pressed));
    assert!(!app.banner_button_for_test(ElementState::Released));
    assert_eq!(app.update_opened_for_test(), None);
    app.cancel_osc52_prompt();
    assert!(app.banner_button_for_test(ElementState::Pressed));
    app.raise_open_notice("new notice".to_owned());
    assert!(app.banner_button_for_test(ElementState::Released));
    assert!(app.update_opened_for_test().is_some());
}

#[test]
fn hourly_repair_fixes_clock_rollback_after_initial_probe_without_network() {
    use crate::update::service::{Clock, OfflineTransport, UpdateService};
    use crate::update::state::StateStore;
    use std::sync::{Arc, atomic::AtomicU64};
    struct TestClock(AtomicU64);
    impl Clock for TestClock {
        fn now_unix(&self) -> Option<u64> {
            Some(self.0.load(Ordering::SeqCst))
        }
    }
    let _p = primary(true);
    let mut app = app_with(enabled_settings());
    let dir = app.update_scratch_path_for_test().join("rollback");
    let store = StateStore::new(dir);
    crate::update::schedule::transact(&store, |state| state.last_attempt = 1_000_000)
        .expect("seed");
    let clock = Arc::new(TestClock(AtomicU64::new(1_000_000)));
    let transport = Arc::new(OfflineTransport::default());
    let service = Arc::new(UpdateService::new(
        store,
        transport.clone(),
        clock.clone(),
        Arc::new(|| true),
        Version::running(),
    ));
    app.share_update_service_for_test(service.clone());
    let start = Instant::now();
    app.reset_update_schedule_for_test(start);
    service.wait_for_test_workers();
    app.handle_update_changed();
    let before = app.update_deadline_for_test().expect("initial schedule");
    clock.0.store(500_000, Ordering::SeqCst);
    for _ in 0..1000 {
        app.update_maintenance(start + Duration::from_secs(10));
    }
    assert_eq!(app.update_deadline_for_test(), Some(before));
    app.update_maintenance(start + Duration::from_secs(3600));
    service.wait_for_test_workers();
    app.handle_update_changed();
    let state = service.peek_state().expect("state");
    assert_eq!(state.last_attempt, 500_000);
    assert_eq!(
        crate::update::policy::next_due(&state),
        500_000 + crate::update::policy::DAY
    );
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
    let fixed = app.update_deadline_for_test().expect("repaired schedule");
    for _ in 0..1000 {
        app.update_maintenance(start + Duration::from_secs(3601));
    }
    assert_eq!(app.update_deadline_for_test(), Some(fixed));
}

#[test]
fn a_window_turning_off_revokes_manual_results_even_if_another_was_off() {
    use std::sync::Arc;
    let _p = primary(true);
    for consume_first in [false, true] {
        let mut first = app_with(enabled_settings());
        let mut second = app();
        second.share_update_service_for_test(Arc::clone(first.update_service_for_test()));
        first.update_service_for_test().wait_for_clear_for_test();
        first.update_transport_for_test().push_release("v99.0.0");
        first.apply_update_action(UpdateAction::CheckNow);
        first.update_service_for_test().wait_for_test_workers();
        if consume_first {
            first.handle_update_changed();
            second.handle_update_changed();
        }
        first.apply_unsaved_external_edit_for_test(|s| s.update_checks_enabled = false);
        first.apply_unsaved_external_edit_for_test(|s| s.update_checks_enabled = true);
        first.handle_update_changed();
        second.handle_update_changed();
        assert!(!first.update_status_for_test().contains("99.0.0"));
        assert!(!second.update_status_for_test().contains("99.0.0"));
        assert_eq!(first.update_banner_for_test(), None);
        assert_eq!(second.update_banner_for_test(), None);
    }
}

#[test]
fn hidden_banner_click_reaches_terminal_until_generic_notice_expires() {
    let _p = primary(true);
    let recorder = BannerRecordingWriter::default();
    let bytes = Arc::clone(&recorder.0);
    let writer: PtyWriter = Arc::new(Mutex::new(Box::new(recorder)));
    let (mut app, terminal) = headless_app_with_writer(
        NativeOptions::default(),
        Dimensions::new(80, 24),
        Settings::default(),
        writer,
    );
    app.on_window_focus_changed_for_test(true);
    app.set_test_cell_for_test(cell(10, 20));
    app.set_test_surface_for_test(800, 480, WindowPadding::ZERO);
    terminal
        .lock()
        .expect("terminal")
        .advance(b"\x1b[?1000h\x1b[?1006h");
    app.update_transport_for_test().push_release("v99.0.0");
    check_now(&mut app);
    let layout = app
        .update_banner_layout_for_test(app.banner_columns_for_test())
        .expect("banner");
    let view = layout
        .zones
        .iter()
        .find(|(zone, _)| *zone == crate::update::view::BannerZone::ViewRelease)
        .expect("view")
        .1
        .start;
    let (x, y) = app.tab_chrome_offset_px_for_test().expect("geometry");
    app.pointer_move_for_test(x + (view as f64 + 0.5) * 10.0, y + 12.0);
    app.raise_open_notice("local notice".to_owned());
    app.mouse_left_press_for_test();
    app.mouse_left_release_for_test();
    let expected = format!("\x1b[<0;{};1M\x1b[<0;{};1m", view + 1, view + 1);
    assert_eq!(&*bytes.lock().expect("bytes"), expected.as_bytes());
    assert_eq!(app.update_opened_for_test(), None);
    bytes.lock().expect("bytes").clear();
    app.update_open_notice(Instant::now() + Duration::from_secs(60));
    app.mouse_left_press_for_test();
    app.mouse_left_release_for_test();
    assert!(bytes.lock().expect("bytes").is_empty());
    assert!(app.update_opened_for_test().is_some());
}
