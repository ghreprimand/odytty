// SPDX-License-Identifier: GPL-3.0-only
//! The soft-wrapped logical line under the pointer.
//!
//! A bare URL or path that is longer than the grid is wide soft-wraps onto
//! the following rows. Hover resolution reads the whole logical line around
//! the pointer row, so the target opens in full from any of its rows. Rows
//! are joined only across the `wrapped` flag: a hard line break ends the
//! line. The rows come from the same accessors the hint scanner and the bidi
//! context use ([`crate::core::Terminal::visible_search_rows`] and
//! [`crate::core::Terminal::paragraph_context_rows`]).
//!
//! Bounded: terminal output is untrusted, so at most
//! [`max_rows_each_side`] rows are joined above and below the pointer row.
//! Rows above the viewport top and, while scrolled back, rows below the
//! viewport bottom join within the same bound; only the armed underline is
//! clipped to the visible rows. When a line continues past that bound, or
//! past the live bottom row, the side it continues on is marked cut, and a
//! target whose raw token reaches a cut edge is not resolved: opening a
//! truncated fragment would open the wrong target.

use crate::core::{AbsolutePoint, Cell, SearchRow, Terminal, VisibleRow};

use super::super::click_hint::HoverPathCells;

/// Most rows joined on each side of the pointer row.
const MAX_WRAP_ROWS_EACH_SIDE: usize = 32;
/// Most cells joined on each side of the pointer row, so a very wide grid
/// joins fewer rows.
const MAX_WRAP_CELLS_EACH_SIDE: usize = 4096;

/// How many rows may be joined above and below the pointer row in a grid
/// `columns` wide: at least one, at most [`MAX_WRAP_ROWS_EACH_SIDE`], and no
/// more than about [`MAX_WRAP_CELLS_EACH_SIDE`] cells.
pub(in crate::native) fn max_rows_each_side(columns: usize) -> usize {
    (MAX_WRAP_CELLS_EACH_SIDE / columns.max(1)).clamp(1, MAX_WRAP_ROWS_EACH_SIDE)
}

/// The physical rows of the logical line holding one viewport row.
#[derive(Debug, Clone)]
pub(in crate::native) struct HoveredLine {
    /// The joined rows, top to bottom. Every row but the last soft-wraps.
    pub(in crate::native) rows: Vec<VisibleRow>,
    /// Viewport row of `rows[0]`; negative when the line opens above the
    /// viewport top.
    first_row: isize,
    /// The line continues above `rows[0]` past the join bound.
    cut_above: bool,
    /// The line continues below the last row past the join bound.
    cut_below: bool,
    /// Visible rows in the viewport; joined rows at or past it are below the
    /// viewport and clipped from the underline.
    viewport_rows: usize,
    /// Grid width, the clipped underline's end column.
    columns: usize,
}

/// A cell holding text the scanners treat as a token boundary: blank or
/// whitespace. Padding cells (wide continuations, layout padding) are not
/// text and never end a token.
fn is_blank_text(cell: &Cell) -> bool {
    !(cell.wide_continuation || cell.layout_padding) && (cell.ch == '\0' || cell.ch.is_whitespace())
}

impl HoveredLine {
    /// Read the logical line holding viewport row `row` at scrollback
    /// `offset`, under the caller's terminal lock. `None` when `row` is
    /// outside the viewport.
    pub(in crate::native) fn read(terminal: &Terminal, offset: usize, row: usize) -> Option<Self> {
        let visible = terminal.visible_search_rows(offset);
        if row >= visible.len() {
            return None;
        }
        let columns = terminal.screen().dimensions().columns;
        let each_side = max_rows_each_side(columns);

        let mut top = row;
        while top > 0 && row - top < each_side && visible[top - 1].wrapped {
            top -= 1;
        }
        let mut context = Vec::new();
        let mut cut_above = top > 0 && visible[top - 1].wrapped;
        if top == 0 {
            // The rows above the viewport that open this paragraph, within
            // what is left of the bound. An overflow returns no rows.
            let budget = each_side - (row - top);
            let (rows, overflow) = terminal.paragraph_context_rows(offset, budget);
            cut_above = overflow;
            context = rows;
        }

        let mut bottom = row;
        while bottom + 1 < visible.len() && bottom - row < each_side && visible[bottom].wrapped {
            bottom += 1;
        }
        let mut cut_below = visible[bottom].wrapped;
        let mut below = Vec::new();
        if cut_below && bottom + 1 == visible.len() && bottom - row < each_side {
            // Scrolled back: the rows below the viewport that continue this
            // paragraph, within what is left of the bound. At the live tail
            // there are none and the line stays cut.
            let budget = each_side - (bottom - row);
            below = terminal.paragraph_rows_below(offset, budget);
            cut_below = below.last().is_none_or(|last| last.wrapped);
        }

        let viewport_rows = visible.len();
        let first_row = top as isize - context.len() as isize;
        let mut rows = context;
        rows.extend(visible.into_iter().skip(top).take(bottom - top + 1));
        rows.extend(below);
        Some(Self {
            rows,
            first_row,
            cut_above,
            cut_below,
            viewport_rows,
            columns,
        })
    }

    /// The joined rows as scanner input.
    pub(in crate::native) fn search_rows(&self) -> Vec<SearchRow<'_>> {
        self.rows.iter().map(VisibleRow::as_search_row).collect()
    }

    /// Index into [`Self::rows`] of viewport row `row`.
    pub(in crate::native) fn index_of(&self, row: usize) -> Option<usize> {
        let index = usize::try_from(row as isize - self.first_row).ok()?;
        (index < self.rows.len()).then_some(index)
    }

    /// The cell under viewport `row`, `column`.
    pub(in crate::native) fn cell(&self, row: usize, column: usize) -> Option<&Cell> {
        self.rows.get(self.index_of(row)?)?.cells.get(column)
    }

    /// Whether a target from `start` to `end` (inclusive, line coordinates)
    /// reaches a cut edge, so it may be a fragment of a longer target.
    ///
    /// Judged on the raw token around the target, not the target itself: the
    /// scanners trim trailing punctuation and stop at delimiters, so a target
    /// can end short of the cut while its token runs on into the rows that
    /// were not joined (`example.` at the cut, `com/...` beyond it). A token
    /// ends only at a blank or whitespace cell, so the target reaches the cut
    /// when no such cell separates it from the cut edge.
    pub(in crate::native) fn reaches_cut(&self, start: AbsolutePoint, end: AbsolutePoint) -> bool {
        // Every row between the target and the cut edge is scanned, not only
        // the edge row: trimmed punctuation can fill whole rows, leaving the
        // target's end on an earlier row than the cut.
        let opens_line = || {
            !self
                .rows
                .iter()
                .take(start.row + 1)
                .enumerate()
                .any(|(index, row)| {
                    let before = if index == start.row {
                        start.column
                    } else {
                        row.cells.len()
                    };
                    row.cells.iter().take(before).any(is_blank_text)
                })
        };
        let closes_line = || {
            !self
                .rows
                .iter()
                .enumerate()
                .skip(end.row)
                .any(|(index, row)| {
                    let after = if index == end.row { end.column + 1 } else { 0 };
                    row.cells.iter().skip(after).any(is_blank_text)
                })
        };
        (self.cut_above && opens_line()) || (self.cut_below && closes_line())
    }

    /// The visible-cell span of a target from `start` to `end_exclusive`
    /// (line coordinates; the end column is one past the last cell). Rows
    /// above the viewport are clipped to its top-left cell and rows below it
    /// to the end of its bottom row; `None` when no part is visible.
    pub(in crate::native) fn viewport_span(
        &self,
        start: AbsolutePoint,
        end_exclusive: AbsolutePoint,
    ) -> Option<HoverPathCells> {
        let start_row = start.row as isize + self.first_row;
        let end_row = usize::try_from(end_exclusive.row as isize + self.first_row).ok()?;
        let (row, start) = match usize::try_from(start_row) {
            Ok(row) => (row, start.column),
            Err(_) => (0, 0),
        };
        let bottom = self.viewport_rows.checked_sub(1)?;
        if row > bottom {
            return None;
        }
        let (end_row, end) = if end_row > bottom {
            (bottom, self.columns)
        } else {
            (end_row, end_exclusive.column)
        };
        Some(HoverPathCells {
            row,
            start,
            end_row,
            end,
        })
    }
}
