// SPDX-License-Identifier: GPL-3.0-only
//! App-level wiring tests for bare-URL hover + Ctrl+click open.
//!
//! These drive the production pointer/hover path headlessly to pin the WIRING:
//! that an openable bare URL under the pointer latches `hovered_url` when the
//! feature is on, that the off path never scans (byte-identical), that a
//! non-openable scheme and an OSC 8 hyperlink cell never latch the bare-URL
//! decoration, and that Ctrl+hover arms the shared underline over the URL span.
//! The URL detection itself (scheme set, trailing-trim, spans) is unit-tested in
//! `crate::hints`; this only pins the App glue.
//!
//! Synthetic only: a bare URL is printed into the grid and resolved against the
//! in-memory snapshot - no network, no filesystem.

use super::*;
use winit::window::CursorIcon;

const COLS: usize = 80;
const ROWS: usize = 24;
const CELL_W: u32 = 8;
const CELL_H: u32 = 10;

// "see https://example.com here" - the URL occupies columns 4..=22.
const LINE: &[u8] = b"see https://example.com here";
const URL: &str = "https://example.com";
const URL_START_COL: usize = 4;
const URL_END_COL: usize = 22; // inclusive last cell of the 19-char URL

fn build_app(content: &[u8]) -> App {
    let dims = Dimensions::new(COLS, ROWS);
    let (mut app, terminal) =
        headless_app_with(NativeOptions::default(), dims, Settings::default());
    {
        let mut t = terminal.lock().expect("terminal");
        t.advance(content);
    }
    app.set_test_cell_for_test(cell(CELL_W, CELL_H));
    app
}

/// Move the pointer onto the middle of the URL span at row 0.
fn hover_on_url(app: &mut App) {
    let col = (URL_START_COL + URL_END_COL) / 2;
    app.pointer_move_for_test(
        f64::from(CELL_W) * (col as f64 + 0.5),
        f64::from(CELL_H) * 0.5,
    );
}

#[test]
fn bare_url_latches_when_on_by_default() {
    let mut app = build_app(LINE);
    // interactive_urls defaults on, so no explicit enable.
    hover_on_url(&mut app);
    assert_eq!(
        app.hovered_url_for_test(),
        Some(URL),
        "an openable bare URL under the pointer latches hovered_url"
    );
}

#[test]
fn bare_url_inert_when_off() {
    let mut app = build_app(LINE);
    app.set_interactive_urls_for_test(false);
    hover_on_url(&mut app);
    assert_eq!(
        app.hovered_url_for_test(),
        None,
        "with interactive_urls off the scan never runs and nothing latches"
    );
}

#[test]
fn non_openable_scheme_does_not_latch() {
    // ftp:// is detected by the hints scanner but is not on the open allowlist,
    // so it must not light the interactive-URL affordance.
    let mut app = build_app(b"get ftp://example.com/file now");
    app.pointer_move_for_test(f64::from(CELL_W) * 10.5, f64::from(CELL_H) * 0.5);
    assert_eq!(
        app.hovered_url_for_test(),
        None,
        "a non-openable scheme (ftp) never latches the interactive-URL affordance"
    );
}

#[test]
fn osc8_hyperlink_cell_wins_no_bare_url() {
    // An explicit OSC 8 hyperlink is handled by the OSC 8 path; the bare-URL
    // scan must not also latch on the same cell (no double-decoration).
    let mut app = build_app(b"\x1b]8;;https://example.com\x07LINK\x1b]8;;\x07");
    // Hover over the linked text (columns 0..=3 = "LINK").
    app.pointer_move_for_test(f64::from(CELL_W) * 1.5, f64::from(CELL_H) * 0.5);
    assert_eq!(
        app.cursor_icon_for_test(),
        CursorIcon::Pointer,
        "precondition: the OSC 8 hyperlink is hovered (hand cursor)"
    );
    assert_eq!(
        app.hovered_url_for_test(),
        None,
        "the OSC 8 path wins; the bare-URL scan does not double-decorate the cell"
    );
}

#[test]
fn ctrl_hover_arms_underline_over_url() {
    let mut app = build_app(LINE);
    hover_on_url(&mut app);

    // Plain hover: hand cursor only, no armed underline.
    assert_eq!(
        app.armed_underline_cells_for_test(),
        None,
        "plain hover does not arm the underline"
    );

    // Open-modifier + hover: the shared armed underline lights the exact URL
    // span. The open modifier is platform-aware (Cmd on macOS, Ctrl on Linux,
    // per `open_modifier_held`), so arm whichever the host actually checks.
    #[cfg(target_os = "macos")]
    app.set_super_key_for_test(true);
    #[cfg(not(target_os = "macos"))]
    app.set_ctrl_modifier_for_test(true);
    assert_eq!(
        app.armed_underline_cells_for_test(),
        Some((0, URL_START_COL, URL_END_COL + 1)),
        "open-modifier hover arms the underline over the bare-URL span"
    );
}

#[test]
fn macos_osc8_file_requires_confirmation_and_captures_the_destination() {
    let mut app = build_app(b"\x1b]8;;file:///tmp/name%20with%20space\x07misleading\x1b]8;;\x07");
    app.enable_fake_macos_opener_for_test();
    app.set_super_key_for_test(true);
    app.pointer_move_for_test(f64::from(CELL_W) * 1.5, f64::from(CELL_H) * 0.5);
    app.mouse_left_press_for_test();
    assert!(app.fake_opened_for_test().is_empty());
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/tmp/name\\x20with\\x20space"), "{rows}");
    assert!(!rows.contains("misleading"), "{rows}");
    app.drive_overlay_key_for_test(
        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
        false,
        false,
    );
    assert!(
        app.fake_opened_for_test().is_empty(),
        "Enter defaults to cancel"
    );
    app.pointer_move_for_test(f64::from(CELL_W) * 1.5, f64::from(CELL_H) * 0.5);
    app.mouse_left_press_for_test();
    let _ = app.render_overlay_rows_for_test(80, 24);
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["open".to_owned(), "/tmp/name with space".to_owned()]]
    );
}

#[test]
fn macos_detected_file_url_does_not_open_before_confirmation() {
    let mut app = build_app(b"file:///tmp/readme");
    app.enable_fake_macos_opener_for_test();
    app.set_super_key_for_test(true);
    app.pointer_move_for_test(f64::from(CELL_W) * 5.5, f64::from(CELL_H) * 0.5);
    app.mouse_left_press_for_test();
    assert!(app.fake_opened_for_test().is_empty());
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/tmp/readme"), "{rows}");
    app.drive_overlay_key_for_test(
        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape),
        false,
        false,
    );
    assert!(app.fake_opened_for_test().is_empty());
}

#[test]
fn macos_context_path_and_replacement_keep_only_the_confirmed_target() {
    use crate::native::overlay::OverlayOutcome;
    use crate::paths::{FsKind, Resolved};
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    let path = |abs: &str| Resolved {
        abs: abs.to_owned(),
        kind: FsKind::File,
        line: None,
        col: None,
        cwd_base: None,
    };
    app.apply_overlay_outcome_for_test(OverlayOutcome::ContextMenuOpenPath(Box::new(path(
        "/tmp/first",
    ))));
    assert!(app.fake_opened_for_test().is_empty());
    app.apply_overlay_outcome_for_test(OverlayOutcome::ContextMenuOpenPath(Box::new(path(
        "/tmp/link",
    ))));
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/tmp/link"), "{rows}");
    assert!(!rows.contains("/tmp/first"), "{rows}");
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["open".to_owned(), "/tmp/link".to_owned()]]
    );
}

#[test]
fn macos_unanchored_or_malformed_file_uri_never_launches() {
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    for uri in [
        "file:relative",
        "file:///tmp/%",
        "file://remote.invalid/tmp/a",
        "file:///tmp/%00",
    ] {
        assert!(!app.open_terminal_uri_for_test(uri), "{uri}");
        assert!(app.fake_opened_for_test().is_empty());
    }
}

#[test]
fn macos_preview_escapes_invisible_and_line_breaking_characters() {
    use crate::paths::{FsKind, Resolved};
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    let path = Resolved {
        abs: "/tmp/one\n\u{202e}two".to_owned(),
        kind: FsKind::File,
        line: None,
        col: None,
        cwd_base: None,
    };
    app.open_terminal_path_for_test(&path);
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/tmp/one\\u{A}\\u{202E}two"), "{rows}");
    assert!(app.fake_opened_for_test().is_empty());
}

#[test]
fn macos_relative_target_uses_local_cwd_and_refuses_remote_session() {
    let mut app = build_app(b"\x1b]7;file://localhost/work\x07");
    app.enable_fake_macos_opener_for_test();
    app.set_local_cwd_trusted_for_test(true);
    assert!(app.open_terminal_uri_for_test("file:child%20name"));
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/work/child\\x20name"), "{rows}");
    app.drive_overlay_key_for_test(
        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape),
        false,
        false,
    );
    app.mark_remote_session_for_test();
    assert!(!app.open_terminal_uri_for_test("file:child%20name"));
    assert!(app.fake_opened_for_test().is_empty());
}

#[test]
fn macos_file_confirmation_rejects_when_clipped_by_resize() {
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    assert!(app.open_terminal_uri_for_test("file:///tmp/readme"));
    assert!(app.resize_grid(cell(CELL_W, CELL_H), 160, 50));
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert!(app.fake_opened_for_test().is_empty());
}

#[test]
fn non_macos_default_open_behavior_and_macos_web_are_preserved() {
    use crate::native::app::platform_opener::OpenerOs;
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    app.set_opener_os_for_test(OpenerOs::Linux);
    assert!(app.open_terminal_uri_for_test("file:///tmp/local"));
    app.set_opener_os_for_test(OpenerOs::Windows);
    assert!(app.open_terminal_uri_for_test("file:///tmp/local"));
    app.set_opener_os_for_test(OpenerOs::Macos);
    assert!(app.open_terminal_uri_for_test("https://example.com"));
    assert_eq!(
        app.fake_opened_for_test(),
        &[
            vec!["xdg-open".to_owned(), "file:///tmp/local".to_owned()],
            vec!["explorer".to_owned(), "file:///tmp/local".to_owned()],
            vec!["open".to_owned(), "https://example.com".to_owned()],
        ]
    );
}

#[test]
fn replacing_a_pending_file_with_a_refused_target_cancels_the_first() {
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    assert!(app.open_terminal_uri_for_test("file:///tmp/first"));
    assert!(!app.open_terminal_uri_for_test("file:///tmp/%"));
    assert!(!app.overlay_open_for_test());
    assert!(app.fake_opened_for_test().is_empty());
}

#[test]
fn macos_detected_path_click_uses_the_same_confirmation() {
    use crate::native::app::interactive_paths::MapProbe;
    use crate::paths::FsKind;
    let mut app = build_app(b"/tmp/link");
    app.enable_fake_macos_opener_for_test();
    app.set_test_path_probe_for_test(MapProbe::new([("/tmp/link", FsKind::File)]));
    app.set_interactive_paths_for_test(true);
    app.set_super_key_for_test(true);
    app.pointer_move_for_test(f64::from(CELL_W) * 2.5, f64::from(CELL_H) * 0.5);
    app.mouse_left_press_for_test();
    assert!(app.fake_opened_for_test().is_empty());
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/tmp/link"), "{rows}");
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["open".to_owned(), "/tmp/link".to_owned()]]
    );
}

#[test]
fn macos_file_confirmation_real_pointer_open_and_cancel() {
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    assert!(app.open_terminal_uri_for_test("file:///tmp/one"));
    let _ = app.render_overlay_rows_for_test(80, 24);
    let cell = app.file_confirmation_cell_for_test(3);
    app.set_pointer_cell_for_test(cell.row, cell.column);
    app.mouse_left_press_for_test();
    assert!(app.fake_opened_for_test().is_empty());
    assert!(!app.overlay_open_for_test());
    assert!(app.open_terminal_uri_for_test("file:///tmp/two"));
    let _ = app.render_overlay_rows_for_test(80, 24);
    let cell = app.file_confirmation_cell_for_test(25);
    app.set_pointer_cell_for_test(cell.row, cell.column);
    app.mouse_left_press_for_test();
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["open".to_owned(), "/tmp/two".to_owned()]]
    );
}

#[test]
fn macos_explicit_editor_selection_remains_direct() {
    use crate::paths::{FsKind, Resolved};
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    app.set_interactive_paths_editor_for_test("custom-editor");
    let target = Resolved {
        abs: "/tmp/file".to_owned(),
        kind: FsKind::File,
        line: Some(7),
        col: None,
        cwd_base: None,
    };
    assert!(app.open_terminal_path_for_test(&target));
    assert!(!app.overlay_open_for_test());
    assert_eq!(app.fake_opened_for_test().len(), 1);
    assert_eq!(app.fake_opened_for_test()[0][0], "custom-editor");
}

#[cfg(target_os = "macos")]
#[test]
fn macos_native_opener_selects_the_confirming_platform_policy() {
    assert_eq!(
        crate::native::app::platform_opener::OpenerOs::host(),
        crate::native::app::platform_opener::OpenerOs::Macos
    );
}

#[cfg(unix)]
#[test]
fn macos_symlink_path_is_confirmed_as_the_captured_link() {
    use crate::paths::{FsKind, Resolved};
    use std::os::unix::fs::symlink;
    let scratch = crate::test_dirs::ScratchDir::new("open-link");
    let link = scratch.path().join("link");
    symlink("target", &link).expect("symlink fixture");
    let path = link.to_str().expect("utf8 fixture").to_owned();
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    let target = Resolved {
        abs: path.clone(),
        kind: FsKind::File,
        line: None,
        col: None,
        cwd_base: None,
    };
    app.open_terminal_path_for_test(&target);
    assert!(app.fake_opened_for_test().is_empty());
    let _ = app.render_overlay_rows_for_test(80, 24);
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(app.fake_opened_for_test(), &[vec!["open".to_owned(), path]]);
}

#[test]
fn macos_relative_target_refuses_unverified_foreground_cwd() {
    let mut app = build_app(b"\x1b]7;file://localhost/work\x07");
    app.enable_fake_macos_opener_for_test();
    app.set_local_cwd_trusted_for_test(false);
    assert!(!app.open_terminal_uri_for_test("file:child"));
    assert!(app.fake_opened_for_test().is_empty());
}

#[test]
fn macos_file_confirmation_ignores_key_repeat() {
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    assert!(app.open_terminal_uri_for_test("file:///tmp/file"));
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert!(
        app.fake_opened_for_test().is_empty(),
        "the target has not been rendered"
    );
    let _ = app.render_overlay_rows_for_test(80, 24);
    app.drive_overlay_repeat_key_for_test(
        winit::keyboard::Key::Character("o".into()),
        false,
        false,
    );
    assert!(app.fake_opened_for_test().is_empty());
    assert!(app.overlay_open_for_test());
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(app.fake_opened_for_test().len(), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_host_default_opener_requires_file_confirmation() {
    let mut app = build_app(b"");
    app.enable_native_fake_opener_for_test();
    assert!(app.open_terminal_uri_for_test("file:///tmp/local"));
    assert!(app.fake_opened_for_test().is_empty());
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/tmp/local"));
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["open".to_owned(), "/tmp/local".to_owned()]]
    );
}

#[test]
fn macos_explicit_open_with_selection_remains_direct() {
    use crate::native::overlay::OverlayOutcome;
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    app.apply_overlay_outcome_for_test(OverlayOutcome::OpenWithApp(vec![
        "custom-app".to_owned(),
        "/tmp/file".to_owned(),
    ]));
    assert!(!app.overlay_open_for_test());
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["custom-app".to_owned(), "/tmp/file".to_owned()]]
    );
}

/// A pane whose OSC 7 cwd is `/work`, showing the relative path `./notes.txt`
/// that resolves to `/work/notes.txt`, hovered with the open modifier armed on
/// the recording macOS opener.
fn relative_path_app() -> App {
    use crate::native::app::interactive_paths::MapProbe;
    let mut app = build_app(b"\x1b]7;file://localhost/work\x07see ./notes.txt");
    app.enable_fake_macos_opener_for_test();
    app.set_interactive_paths_for_test(true);
    app.set_test_path_probe_for_test(MapProbe::new([(
        "/work/notes.txt",
        crate::paths::FsKind::File,
    )]));
    app.set_super_key_for_test(true);
    app.pointer_move_for_test(f64::from(CELL_W) * 8.5, f64::from(CELL_H) * 0.5);
    app
}

#[test]
fn macos_relative_detected_path_keeps_its_cwd_provenance() {
    let mut app = relative_path_app();
    let hovered = app.hovered_path_for_test().cloned().expect("hovered path");
    assert_eq!(hovered.abs, "/work/notes.txt");
    assert_eq!(hovered.cwd_base.as_deref(), Some("/work"));

    // A verified local cwd that still matches: confirm, then open.
    app.set_local_cwd_trusted_for_test(true);
    app.mouse_left_press_for_test();
    assert!(app.fake_opened_for_test().is_empty());
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains("/work/notes.txt"), "{rows}");
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["open".to_owned(), "/work/notes.txt".to_owned()]]
    );
}

#[test]
fn macos_relative_detected_path_refuses_a_remote_or_unverified_cwd() {
    // A remote session's OSC 7 cwd names a remote directory: neither the
    // click nor the context-menu Open may open the local path it maps to.
    let mut app = relative_path_app();
    app.set_local_cwd_trusted_for_test(true);
    app.mark_remote_session_for_test();
    let hovered = app.hovered_path_for_test().cloned().expect("hovered path");
    app.mouse_left_press_for_test();
    assert!(!app.overlay_open_for_test(), "no confirmation is offered");
    app.apply_overlay_outcome_for_test(
        crate::native::overlay::OverlayOutcome::ContextMenuOpenPath(Box::new(hovered.clone())),
    );
    assert!(!app.overlay_open_for_test());
    assert!(app.fake_opened_for_test().is_empty());

    // A local session whose foreground is not a verified shell.
    let mut app = relative_path_app();
    app.set_local_cwd_trusted_for_test(false);
    assert!(!app.open_terminal_path_for_test(&hovered));
    assert!(!app.overlay_open_for_test());

    // A verified cwd that moved since the path was detected.
    let mut app = relative_path_app();
    app.set_local_cwd_trusted_for_test(true);
    let moved = crate::paths::Resolved {
        cwd_base: Some("/elsewhere".to_owned()),
        ..hovered
    };
    assert!(!app.open_terminal_path_for_test(&moved));
    assert!(!app.overlay_open_for_test());
    assert!(app.fake_opened_for_test().is_empty());
}

#[test]
fn macos_relative_path_with_an_explicit_editor_stays_direct() {
    let mut app = build_app(b"");
    app.enable_fake_macos_opener_for_test();
    app.set_interactive_paths_editor_for_test("custom-editor");
    app.mark_remote_session_for_test();
    let target = crate::paths::Resolved {
        abs: "/work/notes.txt".to_owned(),
        kind: crate::paths::FsKind::File,
        line: Some(3),
        col: None,
        cwd_base: Some("/work".to_owned()),
    };
    assert!(app.open_terminal_path_for_test(&target));
    assert_eq!(app.fake_opened_for_test().len(), 1);
    assert_eq!(app.fake_opened_for_test()[0][0], "custom-editor");
}
