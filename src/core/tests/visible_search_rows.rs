// SPDX-License-Identifier: GPL-3.0-only
//! Tests for [`Screen::visible_search_rows`] - the windowed, `wrapped`-carrying
//! viewport row accessor that feeds the hint / quick-select scanner. Validates
//! the offset windowing (mirroring `snapshot_with_scrollback`), the soft-wrap
//! flag, the screen-relative row order, and the `as_search_row` borrow.

use super::*;

/// Text of each visible row, trailing blanks trimmed (wide-continuation cells
/// skipped), so a window reads as plain strings.
fn row_text(rows: &[VisibleRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            row.cells
                .iter()
                .filter(|cell| !cell.wide_continuation)
                .map(|cell| cell.ch)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[test]
fn offset_zero_is_the_live_visible_screen() {
    let mut terminal = Terminal::new(5, 2);
    terminal.advance(b"one\r\ntwo\r\nthree\r\nfour");

    // Live tail shows the bottom two rows; scrollback holds "one","two".
    assert_eq!(terminal.screen().scrollback_len(), 2);
    let rows = terminal.visible_search_rows(0);
    assert_eq!(rows.len(), 2, "one row per visible viewport row");
    assert_eq!(row_text(&rows), ["three", "four"]);
}

#[test]
fn positive_offset_pages_up_into_scrollback() {
    let mut terminal = Terminal::new(5, 2);
    terminal.advance(b"one\r\ntwo\r\nthree\r\nfour");

    // Same windowing as snapshot_with_scrollback: offset 1 → "two","three".
    assert_eq!(row_text(&terminal.visible_search_rows(1)), ["two", "three"]);
    // Offset 2 reaches the oldest stored rows.
    assert_eq!(row_text(&terminal.visible_search_rows(2)), ["one", "two"]);
}

#[test]
fn offset_clamps_beyond_history() {
    let mut terminal = Terminal::new(5, 2);
    terminal.advance(b"one\r\ntwo\r\nthree\r\nfour");

    // Any offset past the available scrollback clamps to the oldest window,
    // never panicking or reading past row 0.
    assert_eq!(row_text(&terminal.visible_search_rows(999)), ["one", "two"]);
    assert_eq!(
        row_text(&terminal.visible_search_rows(999)),
        row_text(&terminal.visible_search_rows(2))
    );
}

#[test]
fn carries_the_soft_wrap_flag() {
    // "abcdefgh" at width 5 wraps: row 0 "abcde" (wrapped), row 1 "fgh".
    let mut terminal = Terminal::new(5, 2);
    terminal.advance(b"abcdefgh");

    let rows = terminal.visible_search_rows(0);
    assert_eq!(row_text(&rows), ["abcde", "fgh"]);
    assert!(rows[0].wrapped, "the wrapped first row must report wrapped");
    assert!(
        !rows[1].wrapped,
        "the final row of the logical line is not wrapped"
    );
}

#[test]
fn rows_are_top_to_bottom_in_screen_order() {
    // Row index 0 is the top visible row - the coordinate the renderer paints
    // hint labels in. Verify the order matches the visible snapshot.
    let mut terminal = Terminal::new(5, 3);
    terminal.advance(b"aa\r\nbb\r\ncc");
    assert_eq!(
        row_text(&terminal.visible_search_rows(0)),
        ["aa", "bb", "cc"]
    );
}

#[test]
fn as_search_row_borrows_cells_and_wrapped() {
    let mut terminal = Terminal::new(5, 2);
    terminal.advance(b"abcdefgh");

    let rows = terminal.visible_search_rows(0);
    let borrowed = rows[0].as_search_row();
    assert!(borrowed.wrapped);
    assert_eq!(borrowed.cells.len(), rows[0].cells.len());
    // The borrowed view points at the owned row's cells.
    assert_eq!(borrowed.cells.first().map(|c| c.ch), Some('a'));
    assert!(std::ptr::eq(borrowed.cells, rows[0].cells.as_slice()));
    assert_eq!(borrowed.cells, rows[0].cells.as_slice());
    let final_row = rows[1].as_search_row();
    assert!(!final_row.wrapped);
    assert!(std::ptr::eq(final_row.cells, rows[1].cells.as_slice()));
    assert_eq!(final_row.cells, rows[1].cells.as_slice());
}

#[test]
fn empty_scrollback_any_offset_is_the_visible_screen() {
    // No scrolled-out rows: every offset clamps to the live window, never panics.
    let mut terminal = Terminal::new(5, 2);
    terminal.advance(b"hi\r\nyo");
    assert_eq!(terminal.screen().scrollback_len(), 0);
    assert_eq!(row_text(&terminal.visible_search_rows(0)), ["hi", "yo"]);
    assert_eq!(row_text(&terminal.visible_search_rows(7)), ["hi", "yo"]);
}

#[test]
fn paragraph_rows_below_continue_the_bottom_row_within_the_bound() {
    // Width 5, height 2: "p0", then "abcdefghijkl" (three rows, the first two
    // soft-wrapped), then "z1" and "z2". Six rows, four in scrollback.
    let mut terminal = Terminal::new(5, 2);
    terminal.advance(b"p0\r\nabcdefghijkl\r\nz1\r\nz2");
    // Offset 4 shows "p0" and "abcde": the two continuation rows are below.
    assert_eq!(
        row_text(&terminal.paragraph_rows_below(4, 8)),
        ["fghij", "kl"]
    );
    // The bound stops the projection, leaving the last row still wrapped.
    let bounded = terminal.paragraph_rows_below(4, 1);
    assert_eq!(row_text(&bounded), ["fghij"]);
    assert!(bounded[0].wrapped);
    // A bottom row ending with a hard break has nothing below to join.
    assert!(terminal.paragraph_rows_below(2, 8).is_empty());
    // The live tail has no rows below.
    assert!(terminal.paragraph_rows_below(0, 8).is_empty());
}
