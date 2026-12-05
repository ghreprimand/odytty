// SPDX-License-Identifier: GPL-3.0-only
//! App-level tests for bare URLs and paths that soft-wrap onto several rows.
//!
//! A target longer than the grid is wide continues on the next rows. These
//! drive the production hover and click path headlessly and pin that the
//! target resolves over the whole soft-wrapped logical line from any of its
//! rows, including rows already scrolled above the viewport, that the armed
//! underline and its render signature cover every row, and that a hard line
//! break is never joined.
//!
//! Synthetic only: text is printed into an in-memory grid, URLs are opened
//! through the recording fake opener, and paths resolve against a `MapProbe`.

use super::*;
use crate::native::app::interactive_paths::MapProbe;
use crate::native::render_helpers::OverlayFragment;
use crate::paths::FsKind;

const COLS: usize = 20;
const ROWS: usize = 6;
const CELL_W: u32 = 8;
const CELL_H: u32 = 10;

/// "go " then a 50-character URL then " end": the URL starts at column 3 of
/// row 0, fills row 1, and ends at column 12 of row 2.
const URL: &str = "https://example.com/abcdefghijklmnopqrstuvwxyz0123";
const WRAPPED: &str = "go https://example.com/abcdefghijklmnopqrstuvwxyz0123 end";

fn build_app(content: &[u8]) -> App {
    build_app_with_terminal(content).0
}

fn build_app_with_terminal(
    content: &[u8],
) -> (App, std::sync::Arc<std::sync::Mutex<crate::core::Terminal>>) {
    let dims = Dimensions::new(COLS, ROWS);
    let (mut app, terminal) =
        headless_app_with(NativeOptions::default(), dims, Settings::default());
    {
        let mut t = terminal.lock().expect("terminal");
        t.advance(content);
    }
    app.set_test_cell_for_test(cell(CELL_W, CELL_H));
    (app, terminal)
}

fn hover(app: &mut App, row: usize, column: usize) {
    app.pointer_move_for_test(
        f64::from(CELL_W) * (column as f64 + 0.5),
        f64::from(CELL_H) * (row as f64 + 0.5),
    );
}

/// Click with the open modifier through the recording macOS opener, which
/// opens an `https` URL directly with `open <url>` on every host.
fn open_click(app: &mut App) -> Vec<Vec<String>> {
    app.enable_fake_macos_opener_for_test();
    app.set_super_key_for_test(true);
    app.mouse_left_press_for_test();
    app.fake_opened_for_test().to_vec()
}

#[test]
fn wrapped_url_resolves_in_full_with_a_multi_row_underline() {
    let (mut app, terminal) = build_app_with_terminal(WRAPPED.as_bytes());
    hover(&mut app, 0, 10);
    assert_eq!(
        app.hovered_url_for_test(),
        Some(URL),
        "hovering the first row resolves the whole soft-wrapped URL"
    );

    hold_open_modifier(&mut app, true);
    assert_eq!(
        app.armed_underline_span_for_test(),
        Some((0, 3, 2, 13)),
        "the armed underline runs from row 0 column 3 to row 2 column 13"
    );
    assert_eq!(
        app.armed_path_overlay_signature(),
        OverlayFragment::ArmedPath {
            row: 0,
            start: 3,
            end_row: 2,
            end: 13,
        },
        "the render signature carries both ends of the span"
    );

    let mut snapshot = crate::native::lock_recover(&terminal).snapshot();
    app.paint_armed_path_underline_cells(&mut snapshot);
    let underlined =
        |row: usize, column: usize| snapshot.cells[row * COLS + column].attrs.underline();
    for (row, columns) in [(0, 3..COLS), (1, 0..COLS), (2, 0..13)] {
        for column in columns {
            assert!(underlined(row, column), "row {row} column {column}");
        }
    }
    assert!(!underlined(0, 2), "text before the URL stays plain");
    assert!(!underlined(2, 13), "text after the URL stays plain");

    assert_eq!(
        open_click(&mut app),
        vec![vec!["open".to_owned(), URL.to_owned()]],
        "a click on the first row opens the whole URL"
    );
}

#[test]
fn click_on_a_continuation_row_opens_the_whole_url() {
    for (row, column) in [(1, 4), (2, 5)] {
        let mut app = build_app(WRAPPED.as_bytes());
        hover(&mut app, row, column);
        assert_eq!(app.hovered_url_for_test(), Some(URL), "row {row}");
        assert_eq!(
            open_click(&mut app),
            vec![vec!["open".to_owned(), URL.to_owned()]],
            "a click on row {row} opens the whole URL"
        );
    }
}

#[test]
fn wrapped_url_resolves_from_rows_above_the_viewport() {
    // Three more lines scroll the URL's first two rows into history, so the
    // top visible row is its last row.
    let mut app = build_app(format!("{WRAPPED}\r\nl1\r\nl2\r\nl3\r\nl4\r\nl5").as_bytes());
    hover(&mut app, 0, 5);
    assert_eq!(
        app.hovered_url_for_test(),
        Some(URL),
        "context rows above the viewport join the logical line"
    );
    hold_open_modifier(&mut app, true);
    assert_eq!(
        app.armed_underline_span_for_test(),
        Some((0, 0, 0, 13)),
        "the span is clipped to the visible rows"
    );
}

#[test]
fn hard_line_break_is_not_joined() {
    // The 18-character URL fits on row 0; "def ghi" follows a hard break.
    let mut app = build_app(b"https://ex.com/abc\r\ndef ghi");
    hover(&mut app, 1, 1);
    assert_eq!(
        app.hovered_url_for_test(),
        None,
        "text after a hard line break is not part of the URL above it"
    );
    assert!(open_click(&mut app).is_empty(), "the click opens nothing");

    let mut app = build_app(b"https://ex.com/abc\r\ndef ghi");
    hover(&mut app, 0, 5);
    assert_eq!(
        app.hovered_url_for_test(),
        Some("https://ex.com/abc"),
        "the URL ends at the hard line break"
    );
}

#[test]
fn url_reaching_past_the_join_bound_is_not_resolved() {
    // A grid tall enough to show a URL longer than the join bound. Hovered on
    // its first row, the join stops `bound` rows below and the line is cut, so
    // the URL stays inert rather than opening a truncated fragment. One row
    // shorter fits within the bound and resolves.
    let bound = App::max_hover_wrap_rows_for_test(COLS);
    let tall = |url: &str| {
        let dims = Dimensions::new(COLS, bound + 4);
        let (mut app, terminal) =
            headless_app_with(NativeOptions::default(), dims, Settings::default());
        terminal
            .lock()
            .expect("terminal")
            .advance(format!("{url} end").as_bytes());
        app.set_test_cell_for_test(cell(CELL_W, CELL_H));
        hover(&mut app, 0, 5);
        app.hovered_url_for_test().map(str::to_owned)
    };
    // The scheme and host fill row 0; each further row is COLS more characters.
    let url = |rows: usize| format!("https://example.com/{}", "a".repeat(COLS * rows - 1));
    assert_eq!(tall(&url(bound)), Some(url(bound)), "within the bound");
    assert_eq!(tall(&url(bound + 1)), None, "past the bound");
    // Punctuation the scanner trims sits in the last joined column and the
    // URL continues past the bound: the trimmed prefix is a fragment too, so
    // it must not resolve.
    let punctuated = format!(
        "https://example.com/{}.com/rest",
        "a".repeat(COLS * bound - 1)
    );
    assert_eq!(
        tall(&punctuated),
        None,
        "trailing punctuation at the cut does not hide the continuation"
    );
    // A whole joined row of punctuation the scanner trims: the trimmed URL
    // ends on the row above the last joined row, and the token still runs on
    // past the bound, so it must not resolve either.
    let dotted_row = format!(
        "https://example.com/{}{}com/rest",
        "a".repeat(COLS * (bound - 1)),
        ".".repeat(COLS)
    );
    assert_eq!(
        tall(&dotted_row),
        None,
        "a full row of trailing punctuation at the cut does not hide the continuation"
    );
}

#[test]
fn scrolled_back_url_continuing_below_the_viewport_resolves() {
    // Ten lines before and after the URL, then scroll back so the URL's
    // first row is the bottom visible row: its other two rows are below the
    // viewport but well within the join bound, so the whole URL resolves and
    // opens, and the underline is clipped to the visible rows.
    let before: String = (0..10).map(|n| format!("p{n}\r\n")).collect();
    let after: String = (0..10).map(|n| format!("\r\nl{n}")).collect();
    let mut app = build_app(format!("{before}{WRAPPED}{after}").as_bytes());
    // The URL opens on absolute row 10; the viewport's bottom row is absolute
    // row `scrollback - offset + ROWS - 1`.
    let scrollback = app.scrollback_len_for_test();
    app.scroll_up_for_test(scrollback + ROWS - 1 - 10);
    hover(&mut app, ROWS - 1, 5);
    assert_eq!(
        app.hovered_url_for_test(),
        Some(URL),
        "rows below the viewport join the logical line"
    );
    hold_open_modifier(&mut app, true);
    assert_eq!(
        app.armed_underline_span_for_test(),
        Some((ROWS - 1, 3, ROWS - 1, COLS)),
        "the span is clipped to the visible rows"
    );
    assert_eq!(
        open_click(&mut app),
        vec![vec!["open".to_owned(), URL.to_owned()]],
        "the click opens the whole URL"
    );
}

#[test]
fn wrapped_path_resolves_in_full_from_its_continuation_row() {
    // "see " then a 29-character path: row 0 columns 4..20, row 1 columns 0..13.
    let path = "/proj/src/very/long/name/a.rs";
    let mut app = build_app(format!("see {path} ok").as_bytes());
    app.set_interactive_paths_for_test(true);
    app.set_test_path_probe_for_test(MapProbe::new([(path, FsKind::File)]));
    hover(&mut app, 1, 3);
    assert_eq!(
        app.hovered_path_for_test().map(|p| p.abs.as_str()),
        Some(path),
        "the continuation row resolves the whole soft-wrapped path"
    );
    hold_open_modifier(&mut app, true);
    assert_eq!(
        app.armed_underline_span_for_test(),
        Some((0, 4, 1, path.len() + 4 - COLS)),
    );
}

#[test]
fn macos_file_confirmation_captures_the_whole_wrapped_url() {
    // A 41-character file URL wraps onto three rows; a click on its middle row
    // asks for confirmation of the whole decoded path and opens only that.
    let path = "/tmp/a-very-long-file-name-here.txt";
    let mut app = build_app(format!("file://{path}").as_bytes());
    app.enable_fake_macos_opener_for_test();
    hover(&mut app, 1, 3);
    assert_eq!(open_click(&mut app), Vec::<Vec<String>>::new());
    let rows = app.render_overlay_rows_for_test(80, 24).join("\n");
    assert!(rows.contains(path), "{rows}");
    app.drive_overlay_key_for_test(winit::keyboard::Key::Character("o".into()), false, false);
    assert_eq!(
        app.fake_opened_for_test(),
        &[vec!["open".to_owned(), path.to_owned()]]
    );
}

#[test]
fn spaced_path_reaching_past_the_join_bound_opens_nothing() {
    // "/d/a " then one token running past the rows joined below the pointer
    // row (the pointer row plus `bound` more). Stat-guided span
    // expansion tries the spaced candidate "/d/a bbb..." first; it reaches
    // the cut, so the real name may continue beyond the bound. The shorter
    // "/d/a" exists on disk, but resolving it would open a different file
    // than the one on screen, so the hover resolves nothing, arms no
    // underline, and the click opens nothing.
    let bound = App::max_hover_wrap_rows_for_test(COLS);
    let dims = Dimensions::new(COLS, bound + 4);
    let (mut app, terminal) =
        headless_app_with(NativeOptions::default(), dims, Settings::default());
    terminal
        .lock()
        .expect("terminal")
        .advance(format!("/d/a {} end", "b".repeat(COLS * (bound + 1))).as_bytes());
    app.set_test_cell_for_test(cell(CELL_W, CELL_H));
    app.set_interactive_paths_for_test(true);
    app.set_test_path_probe_for_test(MapProbe::new([("/d/a", FsKind::File)]));
    app.enable_fake_macos_opener_for_test();
    app.set_opener_os_for_test(crate::native::app::platform_opener::OpenerOs::Linux);
    hover(&mut app, 0, 1);
    assert_eq!(
        app.hovered_path_for_test().map(|p| p.abs.as_str()),
        None,
        "a prefix of a candidate that reaches the cut does not resolve"
    );
    app.set_ctrl_modifier_for_test(true);
    assert_eq!(
        app.armed_underline_span_for_test(),
        None,
        "no underline is armed"
    );
    app.mouse_left_press_for_test();
    assert_eq!(
        app.fake_opened_for_test(),
        &[] as &[Vec<String>],
        "the click opens nothing"
    );
}

#[test]
fn spaced_path_within_the_join_bound_still_resolves_its_prefix() {
    // The same shape ending inside the joined rows: no candidate reaches the
    // cut, so the existing "/d/a" resolves and opens as before.
    let bound = App::max_hover_wrap_rows_for_test(COLS);
    let dims = Dimensions::new(COLS, bound + 4);
    let (mut app, terminal) =
        headless_app_with(NativeOptions::default(), dims, Settings::default());
    terminal
        .lock()
        .expect("terminal")
        .advance(format!("/d/a {} end", "b".repeat(COLS * (bound - 1))).as_bytes());
    app.set_test_cell_for_test(cell(CELL_W, CELL_H));
    app.set_interactive_paths_for_test(true);
    app.set_test_path_probe_for_test(MapProbe::new([("/d/a", FsKind::File)]));
    app.enable_fake_macos_opener_for_test();
    app.set_opener_os_for_test(crate::native::app::platform_opener::OpenerOs::Linux);
    hover(&mut app, 0, 1);
    assert_eq!(
        app.hovered_path_for_test().map(|p| p.abs.as_str()),
        Some("/d/a")
    );
    app.set_ctrl_modifier_for_test(true);
    app.mouse_left_press_for_test();
    assert_eq!(app.fake_opened_for_test().len(), 1, "the prefix opens");
}
