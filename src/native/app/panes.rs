// SPDX-License-Identifier: GPL-3.0-only
//! Multi-pane render dispatch (design doc §3.2, Phase 1c-3).
//!
//! When the active tab holds more than one pane, the redraw path branches here
//! instead of the single-pane `update_from_snapshot*` machinery. Each visible
//! pane of the active tab is snapshotted from its own terminal at its own
//! scrollback viewport and drawn into its laid-out sub-rect; the focused pane
//! draws a live cursor, the others none. The 1px themed dividers fill the gaps
//! between panes. When two or more *tabs* exist the tab strip is drawn as an
//! extra one-row pane along the top.
//!
//! The **single-pane** path never calls the multi-pane rebuild - the
//! caller only calls [`App::rebuild_multipane`] when `active_is_single_pane()`
//! is false, so the reordering-off single-pane fast path is untouched. This path is
//! deliberately separate. The single-pane bidi frame shares the window-overlay
//! builder so panels do not overwrite terminal display maps.
//!
//! Every pane paints its own selection and search-match highlights, keyed to
//! that pane's own grid/scrollback/viewport rather than the focused pane's.
//! The interactive search query UI and the live cursor remain focus-only.
//! Non-focused panes receive the configured inactive-pane dim; the focused
//! pane is never dimmed. Other focus-owned interactive overlays (hints, copy
//! mode, and similar) remain separately gated and are not claimed here.

use super::scroll_anim::{advance_session_glide, session_glide_render_offset};
use super::*;
use crate::graphics::StoredImageId;

/// Collected inline-graphics inputs for one pane in a split: the pane's
/// session-token `namespace` (disambiguating per-terminal `StoredImageId`s),
/// its visible `placements`, its glide-shifted render `origin`, and its at-rest
/// `scissor` rect (physical px) the images are clipped to.
struct PaneGraphics {
    namespace: u64,
    placements: Vec<VisiblePlacement>,
    origin: [f32; 2],
    scissor: [u32; 4],
}

struct PaneGutterInput {
    pane_index: usize,
    marks: Vec<(usize, crate::core::PromptKind)>,
    viewport_offset: usize,
    scrollback_len: usize,
    geometry: gutter_ui::PaneGutterGeometry,
}

struct OwnedPaneRender {
    snapshot: Snapshot,
    origin: [f32; 2],
    focused: bool,
    cursor_style: crate::core::CursorStyle,
    glide_clip: crate::grid::VClip,
    content_clip: Option<[f32; 4]>,
    /// Outer rectangles of the floating panes painted above this one, cut out
    /// of everything this pane draws. Empty outside a floating tab.
    occluders: Vec<[f32; 4]>,
    /// BIDI: this pane's session, plan, and the snapshot it was planned from;
    /// `None` while reordering is off.
    bidi: Option<(SessionToken, (crate::grid::BidiDisplayMap, Snapshot))>,
    /// The pane's session, so the presented frame can be retained on it.
    token: SessionToken,
    /// Shaped-owner borrowing: the row texts before overlay painting and the
    /// rows this frame's images cover; resolved to blocked rows once the
    /// painters have drawn. `None` for a held pane.
    borrow_capture: Option<(crate::complex_shaping::RowTexts, Vec<VisiblePlacement>)>,
    /// Set while a synchronized-output hold re-presents the previous frame:
    /// the retained decorations, effects, and bidi map, which this frame does
    /// not rebuild.
    held: Option<HeldPaneParts>,
}

/// One pane's presented split-tab frame: the decorated snapshot, its overlay
/// quads, its display map, and its image placements.
#[derive(Debug)]
pub(in crate::native) struct PresentedPane {
    seq: u64,
    snapshot: Snapshot,
    effects: Vec<SolidQuad>,
    bidi: Option<crate::grid::BidiDisplayMap>,
    placements: Vec<VisiblePlacement>,
    /// Rows that may not lend a blank to a shaped owner.
    borrow_blocked: Option<Vec<bool>>,
}

/// The parts of a [`PresentedPane`] a held pane reuses beside its snapshot.
struct HeldPaneParts {
    effects: Vec<SolidQuad>,
    bidi: Option<crate::grid::BidiDisplayMap>,
    borrow_blocked: Option<Vec<bool>>,
}
use crate::graphics::VisiblePlacement;
use crate::native::gpu::{OverlayTop, PaneRender, PanelFrameQuads, RailOverlay};
use crate::native::image_layer::{PaneImageInput, PaneImageUpload};
use crate::native::layout::{PaneRect, divider_rects, grid_dims_for_rect, pane_grid_origin};
use crate::native::overlay::{apply_overlay, overlay_composite_rect};
use crate::native::render_helpers::image_uploads_for_visible;
use std::collections::BTreeMap;

/// Cell size, padding, surface size, and the resident pane-image cache for
/// one multi-pane rebuild.
type MultipaneFrameInputs = (
    CellSize,
    WindowPadding,
    (u32, u32),
    BTreeMap<(u64, StoredImageId), u64>,
);

/// Width of the divider gap between panes, in physical pixels. A crisp hairline
/// matching the §8 pixel-smoke invariants.
pub(super) const PANE_DIVIDER_PX: f32 = 1.0;

/// How far on each side of a 1px divider a press still grabs it, in physical
/// pixels - the hairline divider would be near-impossible to hit otherwise.
pub(super) const DIVIDER_GRAB_PX: f32 = 6.0;

/// The per-pane focus-dim value for the multi-pane render path: the focused
/// pane is never dimmed (`0.0`), the inactive panes recede by `inactive_dim`.
/// When `inactive_dim` is `0.0` (the default, and the value the plain renderer
/// profile forces) this returns `0.0` for every pane, so the assignment is an
/// exact identity and the multi-pane frame is byte-identical to before the knob
/// existed.
pub(super) fn pane_focus_dim(is_focused: bool, inactive_dim: f32) -> f32 {
    if is_focused { 0.0 } else { inactive_dim }
}

/// The tab-chrome reservation: how many cell-rows are taken off the top (the
/// horizontal bar) and how many cell-columns off the left/right (the vertical
/// rail). Top rows and side columns may coexist (a tab bar above content
/// beside a workspace rail), and `NONE` (all zero) is the no-chrome case.
/// Callers build it from [`App::tab_reserve`]; the free `pane_content_rect`
/// stays pure/GPU-free.
///
/// `gap_cols` remains in the geometry carrier for compatibility with pure
/// layout tests, but production chrome now sets it to zero: the rail and content
/// meet at one intentional seam instead of exposing a wallpaper gutter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TabReserve {
    /// Rows reserved off the top (horizontal bar).
    pub(super) top_rows: usize,
    /// Columns reserved off the left (left rail) - the rail's visual band width.
    pub(super) left_cols: usize,
    /// Columns reserved off the right (right rail - R2; always 0 in R1) - the
    /// rail's visual band width.
    pub(super) right_cols: usize,
    /// Compatibility field for generic geometry. Production chrome keeps this
    /// at zero so rail and content share one seam.
    pub(super) gap_cols: usize,
}

impl TabReserve {
    pub(super) const NONE: Self = Self {
        top_rows: 0,
        left_cols: 0,
        right_cols: 0,
        gap_cols: 0,
    };

    /// The classic top horizontal strip reservation (`TAB_BAR_ROWS` rows).
    #[cfg(test)]
    pub(super) fn top() -> Self {
        Self {
            top_rows: TAB_BAR_ROWS as usize,
            left_cols: 0,
            right_cols: 0,
            gap_cols: 0,
        }
    }

    /// Total columns reserved off the left of the content.
    pub(super) fn left_reserved_cols(&self) -> usize {
        if self.left_cols > 0 {
            self.left_cols + self.gap_cols
        } else {
            0
        }
    }

    /// Total columns reserved off the right of the content.
    pub(super) fn right_reserved_cols(&self) -> usize {
        if self.right_cols > 0 {
            self.right_cols + self.gap_cols
        } else {
            0
        }
    }

    /// CHROME-GAP: the pixel gap between the content grid and each PINNED
    /// chrome band this reservation describes. "Content never touches chrome":
    /// the same `window_padding_px` value that separates content from the
    /// window edges also separates it from the rail's content-facing edge and
    /// from the tab bar's bottom edge - one padding value, no extra knob. A
    /// side is zero when its band is absent, and every side is zero at zero
    /// padding, so the padding-0 frame stays byte-identical (flush) and the
    /// auto-hidden rail (which reserves nothing) keeps full-bleed content.
    pub(super) fn chrome_gap(&self, padding: WindowPadding) -> ChromeGap {
        let pad = padding.as_f32();
        ChromeGap {
            left: if self.left_cols > 0 { pad } else { 0.0 },
            right: if self.right_cols > 0 { pad } else { 0.0 },
            top: if self.top_rows > 0 { pad } else { 0.0 },
        }
    }
}

/// CHROME-GAP: per-side pixel gap between the content grid and the pinned
/// chrome bands (left rail / right rail / top bar). Produced by
/// [`TabReserve::chrome_gap`]; all-zero (`Default`) whenever no band is shown
/// or the window padding is zero, which keeps every legacy geometry path
/// byte-identical.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct ChromeGap {
    /// Gap right of a pinned LEFT rail band (content shifts right by this).
    pub(super) left: f32,
    /// Gap left of a pinned RIGHT rail band (the band shifts right by this).
    pub(super) right: f32,
    /// Gap below the top tab-bar band (content shifts down by this).
    pub(super) top: f32,
}

/// The pixel rectangle available to panes: the surface minus window padding on
/// all sides, and minus the tab chrome - the top strip (`reserve.top_rows`) or
/// the side rail (`reserve.left_cols`/`right_cols`) when shown. For a
/// single-pane tab this rect's cell dimensions equal `self.grid`, so the
/// single-pane resize/render geometry is unchanged (it never calls this).
///
/// `TabReserve::NONE` and `TabReserve::top()` reproduce the pre-rail behaviour
/// byte-for-byte (top strip off the top, nothing off the sides).
pub(super) fn pane_content_rect(
    width_px: u32,
    height_px: u32,
    cell: CellSize,
    padding: WindowPadding,
    reserve: TabReserve,
) -> PaneRect {
    let pad = padding.as_f32();
    let tab_h = cell.height as f32 * reserve.top_rows as f32;
    // `gap_cols` is zero in production; the generic carrier remains gap-aware
    // so older serialized/test geometry stays well-defined.
    let left_w = cell.width as f32 * reserve.left_reserved_cols() as f32;
    let right_w = cell.width as f32 * reserve.right_reserved_cols() as f32;
    // CHROME-GAP: the window padding also separates content from each pinned
    // chrome band ("content never touches chrome"). All-zero when no band is
    // shown or padding is zero, so those paths remain byte-identical.
    let gap = reserve.chrome_gap(padding);
    let w = (width_px as f32 - 2.0 * pad - left_w - right_w - gap.left - gap.right).max(0.0);
    let h = (height_px as f32 - 2.0 * pad - tab_h - gap.top).max(0.0);
    PaneRect::new(pad + left_w + gap.left, pad + tab_h + gap.top, w, h)
}

/// Map a physical pointer position to a cell in **window-overlay space** - the
/// content grid an open window-level overlay centers within (multi-pane). Pure
/// so the multi-pane hit-test geometry is unit-testable without a GPU. Returns
/// `None` when the content rect spans no cells. The pointer is clamped into the
/// grid so a press just outside the content area still resolves to the nearest
/// edge cell (matching the single-pane clamp behaviour).
fn window_overlay_cell(
    content: PaneRect,
    cell: CellSize,
    x_px: f64,
    y_px: f64,
) -> Option<CellPoint> {
    let (cols, rows) = grid_dims_for_rect(content, cell.width, cell.height);
    if cols == 0 || rows == 0 {
        return None;
    }
    let col = ((x_px as f32 - content.x).max(0.0) / cell.width.max(1) as f32) as usize;
    let row = ((y_px as f32 - content.y).max(0.0) / cell.height.max(1) as f32) as usize;
    Some(CellPoint {
        row: row.min(rows - 1),
        column: col.min(cols - 1),
    })
}

/// Map an absolute physical pointer position to a cell **relative to a pane's
/// drawn grid**: `inner` is the pane's padded rect, which sizes the grid, and
/// `origin` is where [`pane_grid_origin`] draws its first cell (a sub-cell
/// remainder on a window-margin edge facing a divider shifts it inside
/// `inner`). A point before `origin` lies in that remainder strip, where no
/// cell is drawn, and has no hit; a point in the far remainder clamps to the
/// last cell. Pure, so the per-pane mapping is unit-testable without a GPU.
fn pane_relative_cell(
    inner: PaneRect,
    origin: [f32; 2],
    cell: CellSize,
    x_px: f64,
    y_px: f64,
) -> Option<CellPoint> {
    let (columns, rows) = grid_dims_for_rect(inner, cell.width, cell.height);
    let (x, y) = (x_px as f32, y_px as f32);
    if columns == 0
        || rows == 0
        || x < origin[0]
        || y < origin[1]
        || x >= inner.x + inner.w
        || y >= inner.y + inner.h
    {
        return None;
    }
    let column = ((x - origin[0]) / cell.width.max(1) as f32) as usize;
    let row = ((y - origin[1]) / cell.height.max(1) as f32) as usize;
    Some(CellPoint {
        row: row.min(rows - 1),
        column: column.min(columns - 1),
    })
}

/// Map an absolute physical pointer position to the nearest cell of a pane's
/// drawn grid, for a selection drag that the pane already owns. Unlike
/// [`pane_relative_cell`], a point in the padding, the leading remainder, a
/// divider, another pane, the tab chrome, or past the window edge clamps to
/// the nearest edge cell; only a collapsed grid (no complete cell on either
/// axis) has no cell. New presses and hover keep the strict mapping.
fn pane_clamped_cell(
    inner: PaneRect,
    origin: [f32; 2],
    cell: CellSize,
    x_px: f64,
    y_px: f64,
) -> Option<CellPoint> {
    let (columns, rows) = grid_dims_for_rect(inner, cell.width, cell.height);
    if columns == 0 || rows == 0 {
        return None;
    }
    let column = ((x_px as f32 - origin[0]).max(0.0) / cell.width.max(1) as f32) as usize;
    let row = ((y_px as f32 - origin[1]).max(0.0) / cell.height.max(1) as f32) as usize;
    Some(CellPoint {
        row: row.min(rows - 1),
        column: column.min(columns - 1),
    })
}

/// A window-level modal surface drawn as its own opaque layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModalLayer {
    /// The open overlay: a menu, panel, picker or dialog.
    Overlay,
    /// The tab rename or name prompt band.
    Rename,
}

/// Copy a rectangular sub-region of `src` into a new snapshot of size
/// `width`×`height`, starting at cell `(top, left)`. Used to crop a painted
/// window-overlay snapshot down to the panel's opaque rect so it composites as
/// a clean box over the multi-pane content. A source cell outside either axis
/// of `src` falls back to the default cell, never to a cell of another row
/// (defensive; the caller always passes an in-bounds rect).
pub(in crate::native) fn crop_snapshot(
    src: &Snapshot,
    left: usize,
    top: usize,
    width: usize,
    height: usize,
) -> Snapshot {
    let src_cols = src.dimensions.columns;
    let src_rows = src.dimensions.rows;
    let mut cells = Vec::with_capacity(width.saturating_mul(height));
    for r in 0..height {
        for c in 0..width {
            let sr = top.saturating_add(r);
            let sc = left.saturating_add(c);
            let cell = if sr < src_rows && sc < src_cols {
                src.cells.get(sr * src_cols + sc).copied()
            } else {
                None
            };
            cells.push(cell.unwrap_or_default());
        }
    }
    Snapshot {
        dimensions: Dimensions::new(width, height),
        cursor: Position { row: 0, column: 0 },
        cursor_visible: false,
        colors: src.colors.clone(),
        cells,
    }
}

impl App {
    /// The pane content rect + cell metrics for the active **multi-pane** tab's
    /// pointer math, or `None` when the active tab is single-pane (the
    /// byte-identical path) or there is no GPU yet. Pointer coordinates
    /// (`pointer_px`) share this absolute physical-pixel basis.
    pub(super) fn multipane_geometry(&self) -> Option<(PaneRect, CellSize)> {
        if self.sessions.active_is_single_pane() {
            return None;
        }
        let cell = self.resolved_cell()?;
        let (w, h, padding) = self.resolved_surface()?;
        let content = pane_content_rect(w, h, cell, padding, self.tab_reserve());
        Some((content, cell))
    }

    /// The surface size and window padding for pane geometry: from the GPU in
    /// production; in headless tests (no GPU) a [`App::test_surface`] override
    /// stands in so the multi-pane pointer/cursor path is testable. In non-test
    /// builds the override field does not exist, so this is exactly
    /// `self.gpu.as_ref().map(|g| (g.surface_size(), g.window_padding()))`  -
    /// byte-identical to the previous inline `gpu.surface_size()` /
    /// `gpu.window_padding()` reads.
    ///
    /// `pub(super)` so the close-collapse single-pane reflow in
    /// [`App::reflow_active_panes_and_redraw`] can resolve the full content rect
    /// the same way (it mirrors `multipane_geometry`'s own access).
    pub(super) fn resolved_surface(&self) -> Option<(u32, u32, WindowPadding)> {
        #[cfg(test)]
        if let Some((size, padding)) = self.test_surface {
            return Some((size.0, size.1, padding));
        }
        let gpu = self.gpu.as_ref()?;
        let (w, h) = gpu.surface_size();
        Some((w, h, gpu.window_padding()))
    }

    /// The current physical window-padding inset in pixels (`0.0`
    /// when no GPU/surface is resolved). Per-divider pane breathing room reuses
    /// the exact value the outer content inset already applies, so there is one
    /// padding knob and the padding-0 / single-pane paths stay byte-identical.
    pub(super) fn window_pad_px(&self) -> f32 {
        self.resolved_surface().map_or(0.0, |(_, _, p)| p.as_f32())
    }

    /// The cell dimensions a **window-level overlay** (context menu / settings /
    /// palette / connections / replay) centers within: the whole content grid,
    /// never a focused pane's smaller sub-grid. A multi-pane tab derives it from
    /// the content rect; a single-pane tab returns `self.grid`, the App's
    /// window content grid (an App field, so it is never the focused session's
    /// size).
    pub(super) fn overlay_grid_dims(&self) -> (usize, usize) {
        if let Some((content, cell)) = self.multipane_geometry() {
            grid_dims_for_rect(content, cell.width, cell.height)
        } else {
            (self.grid.columns, self.grid.rows)
        }
    }

    /// The column count the tab-bar strip is laid out across: the **window**
    /// content columns, not a focused pane's sub-grid. The strip renders edge
    /// to edge across the whole window ([`Self::tab_bar_strip`] uses
    /// `(surface_w - 2·pad)/cell.width`), so its hit-test uses the same window
    /// columns, through [`Self::overlay_grid_dims`].
    pub(super) fn tab_bar_grid_cols(&self) -> usize {
        self.overlay_grid_dims().0
    }

    /// The row count the vertical tab rail is laid out across: the
    /// **window** content rows, the exact analog of [`Self::tab_bar_grid_cols`]
    /// on the column axis. The rail render (`tab_rail_strip` / the single-pane
    /// `decorate_snapshot_with_tab_rail`) spans these rows, so its hit-test must
    /// share the basis or the row→slot mapping drifts. Single-pane returns
    /// `self.grid.rows` (a left rail reserves columns, not rows).
    pub(super) fn tab_rail_grid_rows(&self) -> usize {
        // The workspace rail is a full-height sidebar (design doc §7): it spans
        // the content rows PLUS the top tab-bar rows it sits alongside, so its
        // slot layout matches the rail decoration (which paints across the
        // top-bar-decorated snapshot's full height). With no top bar reserved
        // (`top_rows == 0`, the single-band case) this is byte-identical to the
        // content rows.
        self.overlay_grid_dims().1 + self.tab_reserve().top_rows
    }

    /// The pointer position in **window-overlay cell space** (the content grid),
    /// for overlay hit-testing and context-menu spawn. In a single-pane tab this
    /// is exactly `self.pointer_cell` (already window-space), so the single-pane
    /// path is unchanged. In a multi-pane tab `self.pointer_cell` is relative to
    /// the focused pane's sub-grid - wrong for a window-level overlay - so this
    /// recomputes it against the content rect from the window-level physical
    /// pointer cache. Settling a divider invalidates the resized pane's
    /// coordinate-bound UI state, including its per-session `pointer_px`, but
    /// the physical pointer has not moved and a context-menu press still needs
    /// that position.
    pub(super) fn overlay_pointer_cell(&self) -> Option<CellPoint> {
        let Some((content, cell)) = self.multipane_geometry() else {
            return self.pointer_cell;
        };
        let (x_px, y_px) = self.window_pointer_px?;
        window_overlay_cell(content, cell, x_px, y_px)
    }

    /// The pointer cell **relative to the focused pane's sub-rect** in a
    /// multi-pane tab - the basis local text selection anchors and extends
    /// against, since `self.terminal` / `self.selection` operate on the
    /// focused pane's sub-grid, which is offset from the window origin
    /// (`self.grid` is the App's whole-window grid, not the pane's). Returns
    /// `None` on a single-pane tab (where the byte-identical window-origin
    /// mapping in `update_pointer_cell` is correct) or when the
    /// geometry / cached pointer is unavailable. Uses the cached absolute
    /// `pointer_px` - the same physical-pixel basis `multipane_geometry` and the
    /// divider hit-tests use - and the focused pane's rect origin already
    /// includes the tab-bar offset, so no separate tab-bar adjustment is needed.
    pub(super) fn active_pane_pointer_cell(&self) -> Option<CellPoint> {
        let (x_px, y_px) = self.pointer_px?;
        self.active_pane_pointer_cell_at(x_px, y_px)
    }

    /// Resolve the focused pane's cell for an EXPLICIT window-pixel coordinate,
    /// rather than the active session's stored `pointer_px`.
    ///
    /// C11: `pointer_px` is a per-*session* field reached through App's `Deref`
    /// to the active session. After a focus-follows-click `set_active_focus`,
    /// `self.pointer_px` resolves to the newly-focused pane's OWN last-stored
    /// coordinate (stale - from when it was previously focused), not the click
    /// that is switching focus. The caller must therefore capture the live click
    /// coords BEFORE the focus switch and pass them here so the selection anchor
    /// lands under the actual click.
    pub(super) fn active_pane_pointer_cell_at(&self, x_px: f64, y_px: f64) -> Option<CellPoint> {
        let (inner, origin, cell) = self.focused_pane_grid()?;
        // BIDI: the logical cell drawn under the pointer; identity while
        // `bidi_reorder` is off.
        pane_relative_cell(inner, origin, cell, x_px, y_px)
            .map(|point| self.bidi_logical_point(point))
    }

    /// The focused pane's cell nearest an explicit window-pixel coordinate,
    /// for a held selection drag that began in that pane (see
    /// [`pane_clamped_cell`]). `None` on a single-pane tab, when the geometry
    /// is unavailable, or when the focused leaf is collapsed.
    pub(super) fn active_pane_clamped_cell_at(&self, x_px: f64, y_px: f64) -> Option<CellPoint> {
        let (inner, origin, cell) = self.focused_pane_grid()?;
        pane_clamped_cell(inner, origin, cell, x_px, y_px)
            .map(|point| self.bidi_logical_point(point))
    }

    /// The drag-autoscroll basis of the focused pane in a split tab: the
    /// pointer's Y measured from the pane's first drawn row, and the pane's
    /// drawn grid size. The edge bands then sit on the pane's own first and
    /// last rows, not the window's. `None` on a single-pane tab or without a
    /// cached pointer or geometry.
    pub(super) fn focused_pane_autoscroll_basis(&self) -> Option<(f64, Dimensions)> {
        let (_, y_px) = self.pointer_px?;
        let (inner, origin, cell) = self.focused_pane_grid()?;
        let (columns, rows) = grid_dims_for_rect(inner, cell.width, cell.height);
        Some((y_px - f64::from(origin[1]), Dimensions::new(columns, rows)))
    }

    /// Whether the cached window pointer lies inside any split leaf's actual
    /// padded drawable rect and that rect holds at least one complete cell on
    /// both axes. This is presentation-only cursor-shape information: terminal
    /// input still resolves solely through the focused pane's cell mapping.
    pub(super) fn pointer_over_drawable_pane(&self) -> bool {
        let Some((content, cell)) = self.multipane_geometry() else {
            return false;
        };
        let Some((x, y)) = self.pointer_px else {
            return false;
        };
        let pad = self.window_pad_px();
        self.sessions
            .active_pane_rects(content, PANE_DIVIDER_PX, (cell.width, cell.height))
            .into_iter()
            .any(|(_, tiled)| {
                let inner = self.sessions.active_pane_inner_rect(tiled, content, pad);
                let origin = pane_grid_origin(inner, content, cell.width, cell.height);
                pane_relative_cell(inner, origin, cell, x, y).is_some()
            })
    }

    /// The focused pane's **padded drawable rect** (grid region),
    /// the origin its glyphs are drawn from, and the cell metrics, for the
    /// active multi-pane tab; `None` on a single-pane tab / when the geometry is
    /// unavailable. The rect is the tiled sub-rect inset from every
    /// divider-facing edge by [`Self::window_pad_px`], and the origin is
    /// [`pane_grid_origin`] of it, exactly as `rebuild_multipane` derives them,
    /// so a pointer maps to the cell the glyph is drawn at. Zero padding / a
    /// zoomed full-bleed pane yields the tiled rect and its own top-left
    /// (byte-identical pointer mapping). Both fold in the tab-chrome/rail
    /// offset (they come off the content rect), so consumers need no separate
    /// padding subtraction.
    pub(super) fn focused_pane_grid(&self) -> Option<(PaneRect, [f32; 2], CellSize)> {
        let (content, cell) = self.multipane_geometry()?;
        let pad = self.window_pad_px();
        let focused = self.sessions.active_id();
        let rect = self
            .sessions
            .active_pane_rects(content, PANE_DIVIDER_PX, (cell.width, cell.height))
            .into_iter()
            .find(|(token, _)| *token == focused)
            .map(|(_, rect)| rect)?;
        let inner = self.sessions.active_pane_inner_rect(rect, content, pad);
        let origin = pane_grid_origin(inner, content, cell.width, cell.height);
        Some((inner, origin, cell))
    }

    /// Build the topmost window-level modal surface for split frames: a
    /// window-content-grid snapshot with either the rename/name prompt or the
    /// open overlay painted into it, cropped to the surface's rect so it
    /// composites as an opaque box. Rename wins when both states are present:
    /// one cropped box cannot hold two surfaces without blank cells between
    /// them covering the panes. Returns the cropped snapshot plus its
    /// physical-pixel window-space origin, or `None` when neither surface is
    /// open. The cell math matches [`Self::overlay_grid_dims`] /
    /// [`Self::overlay_pointer_cell`] so render and hit-test agree exactly.
    pub(super) fn build_overlay_top(
        &mut self,
        content: PaneRect,
        cell: CellSize,
    ) -> Option<(Snapshot, [f32; 2])> {
        self.build_modal_layer(content, cell, ModalLayer::Rename)
            .or_else(|| self.build_modal_layer(content, cell, ModalLayer::Overlay))
    }

    /// Every open window-level modal surface as its own opaque layer, in paint
    /// order: the open overlay, then the rename/name prompt over it. This is
    /// the single-pane paint order, so a single-pane frame drawing these layers
    /// above a reordered terminal shows the same surfaces as one painting them
    /// into the terminal snapshot.
    pub(super) fn build_modal_layers(
        &mut self,
        content: PaneRect,
        cell: CellSize,
    ) -> Vec<(Snapshot, [f32; 2])> {
        [ModalLayer::Overlay, ModalLayer::Rename]
            .into_iter()
            .filter_map(|layer| self.build_modal_layer(content, cell, layer))
            .collect()
    }

    /// One window-level modal surface, painted into a window-content-grid
    /// snapshot and cropped to its rect, or `None` when that surface is not
    /// open or the grid is empty.
    fn build_modal_layer(
        &mut self,
        content: PaneRect,
        cell: CellSize,
        layer: ModalLayer,
    ) -> Option<(Snapshot, [f32; 2])> {
        match layer {
            ModalLayer::Overlay if !self.overlay.is_open() => return None,
            ModalLayer::Rename if self.rename_state.is_none() => return None,
            _ => {}
        }
        let (cols, rows) = grid_dims_for_rect(content, cell.width, cell.height);
        if cols == 0 || rows == 0 {
            return None;
        }
        // A blank window-content-grid snapshot; `apply_overlay` paints the panel
        // box into it at the rect it computes from these same dims.
        //
        // MENU-THEME PARITY: the panel fill/border/title use `Color::Default`
        // with inverse (see `panel_attrs`), so they resolve against this
        // snapshot's `DynamicColors`. Seed those from the live terminal palette
        // -- the exact colors the single-pane path resolves against, since it
        // paints the overlay onto the terminal snapshot -- so the panel is the
        // same themed color in both paths. `DynamicColors::default()` (light-gray
        // on near-black) resolved the panel to an off-theme gray only in the
        // multi-pane path.
        let overlay_colors = crate::native::lock_recover(&self.terminal)
            .dynamic_colors()
            .clone();
        let mut overlay_snap = Snapshot {
            dimensions: Dimensions::new(cols, rows),
            cursor: Position { row: 0, column: 0 },
            cursor_visible: false,
            colors: overlay_colors,
            cells: vec![crate::core::Cell::default(); cols * rows],
        };
        // Workspace-layout name prompts share `rename_state`, so they take the
        // rename layer too.
        let (left, top, width, height) = match layer {
            ModalLayer::Rename => {
                let rect = self.rename_band_rect_for_dims(cols, rows)?;
                self.paint_rename_tab_cells(&mut overlay_snap);
                rect
            }
            ModalLayer::Overlay => {
                self.sync_update_surfaces();
                apply_overlay(&mut overlay_snap, &mut self.overlay);
                // Crop to the COMPOSITE rect, not the plain overlay rect: a
                // menu-over-overlay context menu (navigator-row / connection-row)
                // paints its still-loaded underlay panel across a larger area than
                // the small menu box `overlay_rect` returns for `ContextMenu`.
                // Cropping to just the menu box would discard every underlay cell
                // and make the navigator vanish behind its own row menu (the
                // single-pane path never crops, so it was unaffected). The union
                // rect keeps both render paths visually identical.
                let rect = overlay_composite_rect(&mut self.overlay, cols, rows)?;
                (rect.left, rect.top, rect.width, rect.height)
            }
        };
        // Crop to the modal rect so only opaque surface cells are composited
        // (blank cells outside the box would otherwise overdraw the panes).
        let cropped = crop_snapshot(&overlay_snap, left, top, width, height);
        let origin = [
            content.x + left as f32 * cell.width as f32,
            content.y + top as f32 * cell.height as f32,
        ];
        Some((cropped, origin))
    }

    /// Apply an in-progress divider drag to the current pointer position,
    /// re-deriving the grabbed split's ratio and reflowing the affected panes'
    /// terminal **models + cell metrics** (via [`WorkspaceSet::reflow_all_panes_for_drag`])
    /// before requesting a repaint. No-op unless a divider is grabbed and the
    /// active tab is multi-pane. The full-window grid is unchanged by a divider
    /// drag, so this reflows pane sub-rects directly rather than through the
    /// window-resize debouncer (which keys on the whole-window grid and would
    /// early-return).
    ///
    /// COALESCING (Phase H): a drag fires one move per pixel; the kernel-side
    /// PTY resize is deliberately NOT issued here. On Linux and macOS the
    /// on-screen grid reflows live per-move while the shell learns its new size
    /// from one coalesced `resize_all_panes` at drag-end; on Windows (ConPTY)
    /// panes also defer their model reflow until release so the model and
    /// ConPTY see the exact same resize sequence.
    pub(super) fn drag_divider_to_pointer(&mut self) {
        let Some(target) = self.divider_drag else {
            return;
        };
        let Some((content, cell)) = self.multipane_geometry() else {
            return;
        };
        let Some((x, y)) = self.pointer_px else {
            return;
        };
        let pad = self.window_pad_px();
        if self
            .sessions
            .drag_active_divider(content, PANE_DIVIDER_PX, target, x as f32, y as f32)
            .is_some()
        {
            self.sessions.reflow_all_panes_for_drag(
                content,
                cell.width,
                cell.height,
                PANE_DIVIDER_PX,
                pad,
            );
            self.sessions.active_mut().needs_rebuild = true;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
    }

    /// Cell size, padding, surface size, and resident pane-image generations
    /// for one multi-pane rebuild. Production reads them from the GPU. A
    /// headless test with `test_cell` and `test_surface` set uses those
    /// instead, and an empty image cache, so the paint path can run without
    /// a device. No GPU and no test surface is the same early return as
    /// before.
    fn multipane_frame_inputs(&self) -> Option<MultipaneFrameInputs> {
        if let Some(gpu) = self.gpu.as_ref() {
            return Some((
                gpu.cell(),
                gpu.window_padding(),
                gpu.surface_size(),
                gpu.cached_pane_image_generations(),
            ));
        }
        #[cfg(test)]
        {
            let cell = self.resolved_cell()?;
            let (surface_w, surface_h, padding) = self.resolved_surface()?;
            Some((cell, padding, (surface_w, surface_h), BTreeMap::new()))
        }
        #[cfg(not(test))]
        None
    }

    /// The earliest synchronized-output release deadline among the panes on
    /// screen: the active pane, or each visible pane of a split tab.
    pub(super) fn synchronized_output_hold_deadline(&self) -> Option<Instant> {
        if self.sessions.active_is_single_pane() {
            return self.synchronized_output_hold.deadline();
        }
        self.sessions
            .active_visible_tokens()
            .into_iter()
            .filter_map(|token| self.sessions.get(token))
            .filter_map(|session| session.synchronized_output_hold.deadline())
            .min()
    }

    /// Whether any on-screen hold has reached its release deadline.
    pub(super) fn synchronized_output_hold_due(&self, now: Instant) -> bool {
        if self.sessions.active_is_single_pane() {
            return self.synchronized_output_hold.is_due(now);
        }
        self.sessions
            .active_visible_tokens()
            .into_iter()
            .filter_map(|token| self.sessions.get(token))
            .any(|session| session.synchronized_output_hold.is_due(now))
    }

    /// Rebuild the GPU geometry for a **multi-pane** active tab. Mirrors the
    /// single-pane rebuild's GPU hand-off but assembles one [`PaneRender`] per
    /// visible pane and calls [`GpuState::update_from_panes`].
    pub(super) fn rebuild_multipane(&mut self) {
        // BIDI: the split frame plans per-pane maps below; never let a
        // single-pane map, or a previous split frame's maps, outlive it.
        self.set_bidi_frame_map(None);
        self.set_bidi_pane_maps(Vec::new());
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.set_bidi_display(None);
        }
        let Some((cell, padding, (surface_w, surface_h), cached_pane_ids)) =
            self.multipane_frame_inputs()
        else {
            return;
        };
        #[cfg(test)]
        {
            self.multipane_chrome_rows_for_test.clear();
            self.multipane_pane_probe_for_test.clear();
        }
        // SCROLL-GLIDE (per-pane): a single frame timestamp for advancing every
        // visible pane's follower below. The follower is frame-rate independent
        // (its step reads each session's own last-tick delta), so one shared
        // `now` for the whole rebuild is correct.
        let now = Instant::now();
        let seq = self.multipane_frame_seq.wrapping_add(1);
        self.multipane_frame_seq = seq;
        let show_tab_bar = self.should_show_tab_bar();
        let reserve = self.tab_reserve();
        let content = pane_content_rect(surface_w, surface_h, cell, padding, reserve);
        let treatment = self.background_treatment_params();
        let focused = self.sessions.active_id();
        let gutter_on = self.settings.command_status_gutter;

        // Per-pane owned snapshots (PaneRender borrows them, so they must
        // outlive the render call). Each pane is snapshotted from its own
        // terminal at its own scrollback offset.
        let rects =
            self.sessions
                .active_pane_rects(content, PANE_DIVIDER_PX, (cell.width, cell.height));
        // Floating panes overlap: each pane's occluders are the outer rects of
        // the panes painted above it (later in `rects`). Empty for a tiled,
        // stacked, or zoomed tab, so those frames are unchanged.
        let floating =
            self.sessions.active_is_floating() && !self.sessions.active_shows_only_focused();
        let occluders_per_pane: Vec<Vec<[f32; 4]>> = rects
            .iter()
            .enumerate()
            .map(|(idx, _)| {
                if floating {
                    rects[idx + 1..]
                        .iter()
                        .map(|(_, above)| crate::native::float_layout::rect_edges(*above))
                        .collect()
                } else {
                    Vec::new()
                }
            })
            .collect();
        let mut panes_owned: Vec<OwnedPaneRender> = Vec::with_capacity(rects.len());
        // Per-pane overlay inputs, captured for EVERY pane (not just the
        // focused one) so each pane paints its own selection + search-match
        // highlights: (index in `panes_owned`, session token, render offset,
        // scrollback length).
        let mut pane_overlays: Vec<(usize, SessionToken, usize, usize)> = Vec::new();
        // Per-pane SH2 gutter inputs captured under the corresponding terminal
        // lock, then translated into window coordinates after all session
        // borrows end. Empty while the gutter setting is off.
        let mut pane_gutter_inputs: Vec<PaneGutterInput> = Vec::new();
        // Focused cursor inputs captured under its terminal lock, then consumed
        // after all session borrows end: (pane index, render offset, scrollback
        // length, blinking style).
        let mut focused_cursor_input: Option<(usize, usize, usize, bool, [f32; 4])> = None;
        // The focused pane's logical cursor, read with its snapshot; a held
        // pane redraws an earlier picture, so it keeps the earlier capture.
        let mut focused_drawn_cursor: Option<crate::core::Position> = None;
        // Per-pane inline graphics. Each pane's visible placements +
        // upload payloads are collected under the pane's session-token namespace
        // (StoredImageId is a per-terminal counter, so panes can share a numeric
        // id for different images - the namespace disambiguates). `origin` is the
        // pane's glide-shifted render origin (images ride the scroll like glyphs);
        // `scissor` is the pane's at-rest content rect so an image cannot bleed
        // across a divider on either axis. Empty on panes with no graphics, so a
        // graphics-free split incurs no image work.
        let mut pane_graphics: Vec<PaneGraphics> = Vec::new();
        let mut pane_uploads: Vec<PaneImageUpload> = Vec::new();
        for (rect_idx, (token, rect)) in rects.iter().enumerate() {
            let inner = self
                .sessions
                .active_pane_inner_rect(*rect, content, padding.as_f32());
            let drawable =
                crate::native::layout::grid_dims_for_rect(inner, cell.width, cell.height);
            // Collapsed padded leaves keep a valid 1x1 terminal/PTY backing
            // grid, but have no cell that fits inside their actual inner rect.
            // Do not snapshot, draw, animate, or collect input-adjacent effects
            // until both axes can hold at least one complete cell.
            if drawable.0 == 0 || drawable.1 == 0 {
                continue;
            }
            let Some(session) = self.sessions.get_mut(*token) else {
                continue;
            };
            // Clone the terminal handle so the pane's viewport bookkeeping can
            // be mutated (`anchor_viewport_for_render` takes `&mut session`)
            // while the terminal snapshot is read under the same lock.
            let terminal_arc = std::sync::Arc::clone(&session.terminal);
            // A poisoned model still renders its pane, like the single-pane
            // snapshot, rather than leaving a hole in the split.
            let terminal = crate::native::lock_recover(&terminal_arc);
            let scrollback_len = terminal.screen().scrollback_len();
            // Synchronized output (DEC 2026), per pane: a pane inside a batch
            // re-presents its previous frame while the other panes update.
            // Each hold keeps its own bounded release. Without a frame from the
            // immediately preceding split render at the current size there is
            // nothing to hold, so the pane draws live.
            let holding = session
                .synchronized_output_hold
                .should_hold(terminal.synchronized_output_enabled(), now);
            let held = if holding {
                session.multipane_presented.take().filter(|presented| {
                    presented.seq.wrapping_add(1) == seq
                        && presented.snapshot.dimensions == terminal.screen().dimensions()
                })
            } else {
                None
            };
            if let Some(held) = held {
                let cursor_style = terminal.cursor_style();
                let namespace = token.0;
                let cached_for_pane: BTreeMap<StoredImageId, u64> = cached_pane_ids
                    .iter()
                    .filter(|((ns, _), _)| *ns == namespace)
                    .map(|((_, id), generation)| (*id, *generation))
                    .collect();
                let uploads =
                    image_uploads_for_visible(&terminal, &held.placements, &cached_for_pane);
                drop(terminal);
                let base_origin = crate::native::layout::pane_grid_origin(
                    inner,
                    content,
                    cell.width,
                    cell.height,
                );
                let inner_edges = crate::native::float_layout::rect_edges(inner);
                let occluders = pane_occluders(&occluders_per_pane[rect_idx], inner_edges);
                if !held.placements.is_empty() && occluders.is_empty() {
                    let scissor = crate::native::layout::pane_image_scissor(
                        base_origin,
                        held.snapshot.dimensions.columns,
                        held.snapshot.dimensions.rows,
                        cell.width as f32,
                        cell.height as f32,
                        inner,
                        surface_w as f32,
                        surface_h as f32,
                    );
                    pane_graphics.push(PaneGraphics {
                        namespace,
                        placements: held.placements,
                        origin: base_origin,
                        scissor,
                    });
                    for upload in uploads {
                        pane_uploads.push(PaneImageUpload { namespace, upload });
                    }
                }
                panes_owned.push(OwnedPaneRender {
                    snapshot: held.snapshot,
                    origin: base_origin,
                    focused: *token == focused,
                    cursor_style,
                    glide_clip: crate::grid::VClip::NONE,
                    content_clip: (padding.as_f32() > 0.0).then_some([
                        inner.x,
                        inner.y,
                        inner.x + inner.w,
                        inner.y + inner.h,
                    ]),
                    occluders,
                    bidi: None,
                    token: *token,
                    borrow_capture: None,
                    held: Some(HeldPaneParts {
                        effects: held.effects,
                        bidi: held.bidi,
                        borrow_blocked: held.borrow_blocked,
                    }),
                });
                continue;
            }
            // Anchor this pane across output growth (mirrors the
            // single-pane render path via the shared helper) so a scrolled-back
            // split or background pane stays pinned to its absolute rows instead
            // of sliding under fresh output, and its baseline stays current so
            // collapsing the split back to a single pane applies no jump.
            let offset = session.anchor_viewport_for_render(
                scrollback_len,
                terminal.screen().pushed_row_count(),
                terminal.on_alternate_screen(),
            );
            // SCROLL-GLIDE (per-pane): advance THIS pane's follower one frame
            // toward its just-anchored offset and snapshot at the FLOORED
            // follower row. The sub-row remainder (`scroll_frac_offset`) is baked
            // into the pane's render origin below and the overflowing partial row
            // is clipped to the pane's content rect, so a
            // split now eases with pixel-precise smoothness AND cannot smear
            // across the divider. Inert at rest / when no glide is armed:
            // `render_offset == offset` and `frac_px == 0.0`, so the frame is
            // byte-identical to before. This runs on the `&mut session` borrow
            // already held here (the terminal lock is on a cloned Arc, so the two
            // do not alias).
            advance_session_glide(session, now, cell.height, offset);
            let render_offset = session_glide_render_offset(session, offset, scrollback_len);
            // The sub-cell remainder to render this frame, read directly from
            // the pane's own `scroll_frac_offset` (mirroring the single-pane
            // render). It carries whichever sub-cell lane is live on this pane:
            // the discrete glide follower's remainder while a glide is in flight,
            // OR the continuous pixel lane's (`pixel_scroll`) sub-cell position
            // when the wheel scrolled THIS pane. The field is zeroed at rest and
            // on every viewport change (`clear_scroll_frac_of`) and left untouched
            // by `advance_session_glide` when no glide is armed, so it is exactly
            // 0.0 unless a lane is actively offsetting this pane - no stale leak.
            let frac_px = session.scroll_frac_offset;
            let snapshot = terminal.snapshot_with_scrollback(render_offset);
            if *token == focused {
                focused_drawn_cursor = Some(terminal.screen().cursor());
            }
            let bidi = self.bidi_pane_plan(&terminal, &snapshot, render_offset);
            let cursor_style = terminal.cursor_style();
            let cursor_blinking = terminal.cursor_blinking();
            let is_focused = *token == focused;
            // Capture this pane's overlay inputs at the RENDER offset so its
            // selection / search highlights stay aligned with the glide-floored
            // content (identical to `offset` when no glide is armed). Captured
            // for every pane; `panes_owned.len()` is the index this pane is about
            // to be pushed at, just below.
            pane_overlays.push((panes_owned.len(), *token, render_offset, scrollback_len));
            // Read this pane's visible graphics + upload payloads under
            // the same lock, at the pane's render offset (so placements track the
            // glide-floored content). `cached_for_pane` is this pane's already
            // resident texture ids (namespaced), so bytes for images already on
            // the GPU are not re-fetched.
            let namespace = token.0;
            let visible = terminal.visible_graphics(render_offset);
            let prompt_marks = gutter_on.then(|| terminal.screen().prompt_marks());
            // This pane's resident textures, de-namespaced, carrying the image
            // generation each was uploaded from so a re-published animation frame
            // is re-fetched while still images are not.
            let cached_for_pane: BTreeMap<StoredImageId, u64> = cached_pane_ids
                .iter()
                .filter(|((ns, _), _)| *ns == namespace)
                .map(|((_, id), generation)| (*id, *generation))
                .collect();
            let uploads = image_uploads_for_visible(&terminal, &visible, &cached_for_pane);
            drop(terminal);
            // Nothing borrows while script shaping is off.
            let borrow_capture = self.settings.script_shaping.then(|| {
                (
                    crate::complex_shaping::RowTexts::capture(&snapshot),
                    visible.clone(),
                )
            });
            // Absorb each pane's sub-cell remainder onto its window-margin side
            // so the grid edge facing a divider sits flush to it: the visible
            // inter-pane separation is then exactly the 1px divider, uniform
            // across both axes (a single-pane / zoomed rect == content yields a
            // zero offset, so the byte-identical path is unchanged). The divider
            // position itself is untouched - only the grid content shifts within
            // the pane - so smooth per-pixel divider drag is preserved.
            // Inset the pane by the window padding on every
            // divider-facing edge so its grid gains breathing room from the
            // divider (the reported "flush against the divider" regression). The
            // render origin, the image scissor, and the PTY size
            // (`resize_all_panes_impl`) all derive from this same inner rect, so
            // the grid, cursor, hit-testing, and shell dimensions stay consistent.
            // Zero padding / single-pane / a zoomed pane yields `inner == *rect`,
            // so those frames are byte-identical.
            let base_origin =
                crate::native::layout::pane_grid_origin(inner, content, cell.width, cell.height);
            // Bake the sub-cell remainder into the pane's
            // render origin and clamp its vertices to the at-rest grid rect so
            // the partial row the shift pushes out cannot cross the divider.
            // Inert (`frac_px == 0.0`) at rest ⇒ base origin + `VClip::NONE`.
            let (origin, clip) = crate::native::layout::pane_glide_origin_and_clip(
                base_origin,
                frac_px,
                snapshot.dimensions.rows,
                cell.height as f32,
            );
            let clip_rect = [
                base_origin[0],
                base_origin[1],
                base_origin[0] + snapshot.dimensions.columns as f32 * cell.width as f32,
                base_origin[1] + snapshot.dimensions.rows as f32 * cell.height as f32,
            ];
            if let Some(marks) = prompt_marks {
                pane_gutter_inputs.push(PaneGutterInput {
                    pane_index: panes_owned.len(),
                    marks,
                    viewport_offset: render_offset,
                    scrollback_len,
                    geometry: gutter_ui::PaneGutterGeometry {
                        dimensions: snapshot.dimensions,
                        cell,
                        origin,
                        clip_rect,
                    },
                });
            }
            if is_focused {
                focused_cursor_input = Some((
                    panes_owned.len(),
                    render_offset,
                    scrollback_len,
                    cursor_blinking,
                    clip_rect,
                ));
            }
            // The pane's scissor rect = its at-rest grid rect (base
            // origin + grid extent), clamped to the surface. Images are clipped
            // to this on both axes; a gliding image's partial edge row is cropped
            // at the pane's own content bottom, never crossing the divider.
            // Inline images are drawn by a separate layer that cannot be cut
            // around an overlapping floating pane, so a pane with another
            // floating pane over any part of its drawable area shows no images
            // until it is uncovered (documented limitation).
            let inner_edges = crate::native::float_layout::rect_edges(inner);
            let occluders = pane_occluders(&occluders_per_pane[rect_idx], inner_edges);
            if !visible.is_empty() && occluders.is_empty() {
                let scissor = crate::native::layout::pane_image_scissor(
                    base_origin,
                    snapshot.dimensions.columns,
                    snapshot.dimensions.rows,
                    cell.width as f32,
                    cell.height as f32,
                    inner,
                    surface_w as f32,
                    surface_h as f32,
                );
                pane_graphics.push(PaneGraphics {
                    namespace,
                    placements: visible,
                    origin,
                    scissor,
                });
                for upload in uploads {
                    pane_uploads.push(PaneImageUpload { namespace, upload });
                }
            }
            let content_clip = (padding.as_f32() > 0.0).then_some([
                inner.x,
                inner.y,
                inner.x + inner.w,
                inner.y + inner.h,
            ]);
            panes_owned.push(OwnedPaneRender {
                snapshot,
                origin,
                focused: is_focused,
                cursor_style,
                glide_clip: clip,
                content_clip,
                occluders,
                bidi: bidi.map(|plan| (*token, plan)),
                token: *token,
                borrow_capture,
                held: None,
            });
        }
        if focused_drawn_cursor.is_some() {
            self.ime_drawn_cursor = focused_drawn_cursor;
        }

        // Paint EACH pane's own selection + search-match highlights onto its
        // own snapshot, keyed to that pane's grid / scrollback / viewport (not
        // the whole-window overlay_ctx). The selection + search state are read
        // from each pane's own Session rather than Deref'd to the focused pane,
        // so a selection or a search match shows in the correct pane regardless
        // of which pane holds focus. Only the focused pane also paints the
        // interactive search query bar (`is_focused`).
        for &(idx, token, viewport_offset, scrollback_len) in &pane_overlays {
            let Some(pane) = panes_owned.get_mut(idx) else {
                continue;
            };
            let is_focused = pane.focused;
            let pane_grid = pane.snapshot.dimensions;
            let Some(session) = self.sessions.get(token) else {
                continue;
            };
            self.paint_session_overlays(
                &mut pane.snapshot,
                pane_grid,
                viewport_offset,
                scrollback_len,
                session,
                is_focused,
            );
            self.paint_pane_attention_cell(
                &mut pane.snapshot,
                session.attention.progress,
                session.attention.unread,
                session.attention.completed,
                session.attention.failed,
            );
            // The secure-input label needs the top row as it stood before the
            // pane chrome below, so it can sit beside the arrange, read-only,
            // and broadcast labels instead of covering one. Only the focused
            // pane carries it, and only while this window holds the hold.
            let secure_baseline = (self.secure_input_held && is_focused).then(|| {
                let columns = pane.snapshot.dimensions.columns;
                pane.snapshot.cells[..columns.min(pane.snapshot.cells.len())].to_vec()
            });
            super::read_only::paint_read_only_label(&mut pane.snapshot, session.read_only);
            super::floating_ui::paint_arrange_label(
                &mut pane.snapshot,
                is_focused && self.float_arrange_active(),
            );
            let label = self.broadcast_label_for(token, is_focused);
            super::broadcast_input::paint_broadcast_label(
                &mut pane.snapshot,
                label.as_ref(),
                session.read_only,
            );
            // Open-modifier underline: the pointer maps only inside the focused
            // pane, so the hovered span is in that pane's own coordinates.
            if is_focused {
                self.paint_armed_path_underline_cells(&mut pane.snapshot);
                // IME pre-edit: the composition shows inline at the focused
                // pane's cursor, as in a single-pane tab; that row then draws
                // in logical order like every overlay-painted row.
                let ambiguous_wide =
                    crate::native::lock_recover(&session.terminal).ambiguous_wide();
                self.paint_ime_preedit_cells(&mut pane.snapshot, ambiguous_wide);
            }
            if let Some(baseline) = secure_baseline {
                super::secure_input::paint_secure_input_label_clear_of(
                    &mut pane.snapshot,
                    &baseline,
                );
            }
            // Merge-picker chrome. The single-pane path paints this in
            // frame.rs. A tiled, stacked, or floating tab never takes that
            // path, so the origin banner and the candidate numeral land on
            // each visible pane here. No-op when this window is not in a picker.
            self.paint_merge_numeral_cells(&mut pane.snapshot);
        }
        // BIDI: overlay-painted rows draw in logical order; the
        // pointer maps through the focused pane's presented map.
        let pane_bidi: Vec<Option<(SessionToken, crate::grid::BidiDisplayMap)>> = panes_owned
            .iter_mut()
            .map(|pane| {
                if let Some(held) = pane.held.as_mut() {
                    return held.bidi.take().map(|map| (pane.token, map));
                }
                let (token, plan) = pane.bidi.take()?;
                super::bidi_gate::finish_bidi_plan(Some(plan), &pane.snapshot)
                    .map(|map| (token, map))
            })
            .collect();
        self.set_bidi_pane_maps(pane_bidi.iter().flatten().cloned().collect());
        // Shaped-owner borrowing: rows the painters rewrote or an image
        // covers never lend a blank; a held pane keeps its presented rows.
        let pane_borrow: Vec<Option<Vec<bool>>> = panes_owned
            .iter_mut()
            .map(|pane| {
                if let Some(held) = pane.held.as_mut() {
                    return held.borrow_blocked.take();
                }
                let (texts, placements) = pane.borrow_capture.take()?;
                Some(texts.blocked_rows(&pane.snapshot, &placements))
            })
            .collect();
        #[cfg(test)]
        {
            self.multipane_chrome_rows_for_test = panes_owned
                .iter()
                .map(|pane| {
                    let columns = pane.snapshot.dimensions.columns;
                    let rows = pane.snapshot.dimensions.rows;
                    if columns == 0 || rows == 0 {
                        return String::new();
                    }
                    let row = if rows >= 3 { 1 } else { 0 };
                    pane.snapshot.cells[row * columns..(row + 1) * columns]
                        .iter()
                        .map(|cell| cell.ch)
                        .collect()
                })
                .collect();
            self.multipane_pane_probe_for_test = panes_owned
                .iter()
                .map(|pane| super::test_seams::pane_paint_probe(&pane.snapshot, pane.focused))
                .collect();
        }

        // Build every pane's status gutter in that pane's own scrollback and
        // window coordinate space. This used to exist only in the single-pane
        // renderer, so splitting a tab silently removed every success/fail bar.
        // The focused pane then appends its cursor trail to the same overlay
        // lane; background panes retain only their gutter quads.
        let mut pane_effects: Vec<Vec<SolidQuad>> =
            (0..panes_owned.len()).map(|_| Vec::new()).collect();
        for input in pane_gutter_inputs {
            let Some(pane_effects) = pane_effects.get_mut(input.pane_index) else {
                continue;
            };
            *pane_effects = gutter_ui::pane_command_status_gutter_quads(
                &input.marks,
                input.viewport_offset,
                input.scrollback_len,
                input.geometry,
                &self.effective_theme.palette,
            );
        }
        for (idx, pane) in panes_owned.iter_mut().enumerate() {
            if let Some(held) = pane.held.as_mut() {
                pane_effects[idx] = std::mem::take(&mut held.effects);
            }
        }
        let mut pane_cursor_glow = vec![None; panes_owned.len()];
        let mut pane_cursor_streak = vec![None; panes_owned.len()];
        if let Some((idx, viewport_offset, scrollback_len, cursor_blinking, clip_rect)) =
            focused_cursor_input
            && let Some(pane) = panes_owned.get_mut(idx)
            && pane.focused
        {
            pane_effects[idx].extend(self.advance_focused_multipane_cursor(
                now,
                &mut pane.snapshot,
                pane.cursor_style,
                cursor_blinking,
                cell,
                pane.origin,
                clip_rect,
                viewport_offset,
                scrollback_len,
            ));
            pane_cursor_glow[idx] = self.cursor_glow_request(clip_rect);
            pane_cursor_streak[idx] = self.cursor_streak_request(now, clip_rect);
        }

        // The tab chrome (only when the bar is shown) is drawn as its own region
        // at the window's top-left, beside/above the content rect: a one-row
        // strip along the top, or the vertical rail down a side. Both
        // sit at `[pad, pad]` and never overlap the content rect (reserved out of
        // it above), so push order relative to the content panes is irrelevant.
        //
        // Under rail auto-hide the pinned strip is suppressed - the rail
        // draws only as the floating overlay (`build_rail_overlay`, below). This
        // guard mirrors the single-pane `decorate_snapshot_with_tab_bar` fix: the
        // `rail_side()` dispatch reads the (zeroed) auto-hide reservation and
        // reports `None`, which would otherwise fall through to `tab_bar_strip`
        // and leak a phantom TOP bar on a side-placed window.
        //
        // Dual-band (design doc §7): the top tab bar (tabs, content width, shifted
        // right of a left rail) and the full-height workspace rail sidebar are
        // independent strips that can coexist. Each is its own owned snapshot +
        // origin + quads, pushed as a chrome pane. Auto-hide floats the rail
        // (drawn below as the overlay), so it contributes no pinned strip.
        let show_top = show_tab_bar;
        let show_rail = self.should_show_workspace_rail() && !self.rail_autohide_active();
        // Each chrome strip carries its own TAB-LABEL-CENTERING sub-row label
        // offset: the top-bar band centers its label row (biased low by the
        // `rows / 2` snap on even heights) and the rail centers its slot label
        // (biased high by the `(slot_rows - 1) / 2` snap). The strip snapshot IS
        // the band, so the offset applies across the whole strip.
        let mut chrome_strips: Vec<ChromeStrip> = Vec::new();
        if show_top && let Some((snapshot, quads)) = self.tab_bar_strip(cell, padding) {
            let band_dy = crate::grid::band_label_descender_safe_dy_rows(
                snapshot.dimensions.rows,
                snapshot.dimensions.rows / 2,
                cell.height,
            );
            chrome_strips.push(ChromeStrip {
                snapshot,
                origin: self.top_bar_origin_px(cell),
                quads,
                band_glyph_dy_rows: band_dy,
                rail_glyph_dy_rows: 0.0,
            });
        }
        if show_rail {
            let side = self.workspace_rail_side();
            if let Some((snapshot, quads)) = self.tab_rail_strip(cell, side) {
                let slot_rows = self.rail_geom().slot_rows;
                let rail_dy = crate::grid::rail_label_descender_safe_dy_rows(
                    slot_rows,
                    slot_rows.saturating_sub(1) / 2,
                    cell.height,
                );
                chrome_strips.push(ChromeStrip {
                    snapshot,
                    origin: self.rail_origin_px(cell),
                    quads,
                    band_glyph_dy_rows: 0.0,
                    rail_glyph_dy_rows: rail_dy,
                });
            }
        }

        // Themed 1px dividers in the gaps between panes. None while zoomed or
        // stacked: the focused pane is full-bleed and the layout tree underneath
        // is hidden, so no divider should overdraw it. A floating tab has no
        // gaps; each pane gets a frame instead.
        let mut divider_quads = if self.sessions.active_shows_only_focused() {
            Vec::new()
        } else if floating {
            self.floating_border_quads(&rects, focused)
        } else {
            self.sessions
                .active_layout()
                .map(|layout| {
                    // Pane dividers are window chrome like the outer border:
                    // present the active pane's theme (`chrome_theme` equals the
                    // global effective theme for a plain tab, so this is
                    // byte-identical to the pre-profile path).
                    let (r, g, b) = self.chrome_theme.border;
                    let mut color = text::foreground_linear(Color::Rgb(r, g, b));
                    color[3] = 1.0;
                    divider_rects(layout, content, PANE_DIVIDER_PX)
                        .into_iter()
                        .map(|d| SolidQuad {
                            rect: [d.x, d.y, d.x + d.w, d.y + d.h],
                            color,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };

        // The optional window border frames the whole pane area, as it frames
        // the single-pane grid, in every arrangement (tiled, zoomed, stacked,
        // floating). It sits in the padding band outside `content`, clear of
        // the panes and of the chrome bands (each separated by the padding).
        self.window_border_ring(
            [
                content.x,
                content.y,
                content.x + content.w,
                content.y + content.h,
            ],
            padding.as_f32(),
            self.gpu
                .as_ref()
                .map(crate::native::gpu::GpuState::scale)
                .unwrap_or(1.0),
            &mut divider_quads,
        );

        // Assemble the borrow-bound `PaneRender` list.
        let mut panes: Vec<PaneRender> =
            Vec::with_capacity(panes_owned.len() + chrome_strips.len());
        // Each chrome strip renders from its own origin: the top bar past a left
        // rail, the rail at the window edge (right rail: far side). They never
        // overlap the content rect (reserved out of it above).
        for strip in &chrome_strips {
            panes.push(PaneRender {
                snapshot: &strip.snapshot,
                origin: strip.origin,
                focused: false,
                cursor_style: crate::core::CursorStyle::default(),
                focus_dim: 0.0,
                overlays: &[],
                treatment: crate::grid::BackgroundTreatmentParams::default(),
                // Chrome strips never glide sub-row.
                clip: crate::grid::VClip::NONE,
                content_clip: None,
                occluders: &[],
                // TAB-LABEL-CENTERING: this strip's own label offset (one axis is
                // always 0.0 - a strip is either the top bar or the rail).
                band_glyph_dy_rows: strip.band_glyph_dy_rows,
                rail_glyph_dy_rows: strip.rail_glyph_dy_rows,
                cursor_glow: None,
                cursor_streak: None,
                // COLORED-BG-FLOOR EXEMPT: chrome strip - band fills stay under
                // `tab_panel_strength`'s opacity contract.
                chrome: true,
                bidi: None,
                borrow_blocked: None,
            });
        }
        // Inactive-pane dimming: the focused pane is never dimmed (`0.0`), the
        // others recede by the configured amount. `0.0` (the default, and the
        // forced value on the plain renderer profile) is an exact identity, so
        // every pane renders undimmed and the multi-pane frame stays
        // byte-identical to before this knob existed.
        let inactive_dim = self.settings.effective_inactive_pane_dim();
        for (idx, pane) in panes_owned.iter().enumerate() {
            panes.push(PaneRender {
                snapshot: &pane.snapshot,
                origin: pane.origin,
                focused: pane.focused,
                cursor_style: pane.cursor_style,
                focus_dim: pane_focus_dim(pane.focused, inactive_dim),
                overlays: &pane_effects[idx],
                treatment,
                clip: pane.glide_clip,
                content_clip: pane.content_clip,
                occluders: &pane.occluders,
                // Content panes carry no chrome label; the offsets are inert.
                band_glyph_dy_rows: 0.0,
                rail_glyph_dy_rows: 0.0,
                cursor_glow: pane_cursor_glow[idx],
                cursor_streak: pane_cursor_streak[idx],
                // COLORED-BG-FLOOR: terminal content - colored backgrounds float
                // to the knob's alpha under a translucent window.
                chrome: false,
                bidi: pane_bidi[idx].as_ref().map(|(_, map)| map),
                borrow_blocked: pane_borrow[idx].as_deref(),
            });
        }

        // Topmost window-level modal surface (rename/name prompt, context menu,
        // settings, palette, connections, replay). Built against the window
        // content grid so it centers over the whole window, not the focused
        // pane, and composited last so it draws over every pane + divider.
        // `None` when no modal surface is open, leaving the multi-pane frame
        // unchanged. Owned here so the `OverlayTop` borrow outlives the GPU call.
        let overlay_top = self
            .build_overlay_top(content, cell)
            .or_else(|| self.build_transient_hud_top(content, cell));
        #[cfg(test)]
        {
            self.overlay_top_probe_for_test = overlay_top.iter().cloned().collect();
        }
        let treatment_for_overlay = treatment;
        // Solid quads composited over the pane snapshots: the inter-pane
        // dividers plus the tab strip's own quads (the active-tab outline). Both
        // draw above the pane content; the active-tab outline lands on the
        // top-row strip and the dividers in the content gaps, so they never
        // overlap. Empty when the strip is hidden / no outline is emitted, so
        // the zoomed and single-tab multi-pane frames are unchanged.
        let mut frame_quads = divider_quads;
        for strip in &chrome_strips {
            frame_quads.extend_from_slice(&strip.quads);
        }
        #[cfg(test)]
        {
            self.multipane_frame_quads_for_test = frame_quads.clone();
        }
        // Unified tab panel + seam: background-segment quads behind the tab
        // chrome (same layer as the edge wash). Empty when the bar is hidden
        // / panel off / seam off, so the multi-pane frame stays byte-identical.
        let tab_bg_quads = self.tab_panel_bg_quads(cell);
        // The revealed rail auto-hide overlay strip (floating over the
        // multi-pane content). Owned here so its snapshot outlives the GPU call;
        // `None` unless the floating rail is currently revealed.
        let rail_overlay_data = self.build_rail_overlay(cell);
        // TRANSPARENCY: window background alpha for this frame, computed before
        // the mutable GPU borrow (opaque whenever an overlay panel is open).
        let win_bg_alpha = {
            let capable = self
                .gpu
                .as_ref()
                .is_some_and(crate::native::gpu::GpuState::transparency_capable);
            self.effective_window_bg_alpha(capable)
        };
        let cursor_params = self.cursor_render_params();
        if let Some(gpu) = self.gpu.as_mut() {
            // Reset the global scroll offset: each pane origin carries its own
            // sub-row fraction, so the chrome pin stays inert here.
            gpu.set_scroll_frac_offset(0.0);
            gpu.set_chrome_pin_geom(None);
            gpu.set_window_bg_alpha(win_bg_alpha);
            // TRANSPARENCY (MENU-OPACITY): the multi-pane overlay panel is
            // composited as a separate opaque `OverlayTop` layer, not merged into
            // a pane snapshot, so no pane cell is force-opaque here.
            gpu.set_overlay_opaque_region(None);
            let overlay = overlay_top.as_ref().map(|(snapshot, origin)| OverlayTop {
                snapshot,
                origin: *origin,
                treatment: treatment_for_overlay,
            });
            let rail_overlay = rail_overlay_data.as_ref().map(|data| RailOverlay {
                snapshot: &data.snapshot,
                origin: data.origin,
                treatment: crate::grid::BackgroundTreatmentParams::default(),
                rail_glyph_dy_rows: data.rail_glyph_dy_rows,
                widget_quads: &data.widget_quads,
                base_gaps: &data.base_gaps,
                wash: data.wash,
                seam: data.seam,
            });
            gpu.update_from_panes(
                &panes,
                cursor_params,
                &frame_quads,
                overlay.as_slice(),
                PanelFrameQuads {
                    base_gaps: &tab_bg_quads.base_gaps,
                    overlays: &tab_bg_quads.overlays,
                },
                rail_overlay,
            );
            // Hand each pane's collected graphics to the image layer,
            // clipped per pane. Empty (no split graphics) leaves the layer's
            // pane draws cleared, so a graphics-free multipane frame issues no
            // image draws.
            let pane_images: Vec<PaneImageInput> = pane_graphics
                .iter()
                .map(|graphics| PaneImageInput {
                    namespace: graphics.namespace,
                    placements: &graphics.placements,
                    origin: graphics.origin,
                    scissor: graphics.scissor,
                })
                .collect();
            gpu.update_pane_image_layers(&pane_images, &pane_uploads);
        }
        // Retain each pane's presented frame for a synchronized-output hold on
        // the next split frame. Moves only: nothing is copied.
        drop(panes);
        let mut placements: BTreeMap<_, Vec<VisiblePlacement>> = pane_graphics
            .into_iter()
            .map(|graphics| (graphics.namespace, graphics.placements))
            .collect();
        for (((pane, effects), bidi), borrow_blocked) in panes_owned
            .into_iter()
            .zip(pane_effects)
            .zip(pane_bidi)
            .zip(pane_borrow)
        {
            let presented = PresentedPane {
                seq,
                snapshot: pane.snapshot,
                effects,
                bidi: bidi.map(|(_, map)| map),
                placements: placements.remove(&pane.token.0).unwrap_or_default(),
                borrow_blocked,
            };
            if let Some(session) = self.sessions.get_mut(pane.token) {
                session.multipane_presented = Some(presented);
            }
        }
        // Multi-pane v1 does not participate in the single-pane render-signature
        // cache; it rebuilds whenever a visible pane requests a redraw. Reset
        // the cache so the first frame after returning to a single-pane tab does
        // a full rebuild rather than trusting a stale signature.
        self.last_render_signature = None;
    }

    /// Build a snapshot of the adjustable-height tab strip (`tab_bar_rows()`
    /// tall) carrying its glyphs, for the multi-pane path to draw as the
    /// topmost pane. Returns the snapshot plus the top bar widget's solid
    /// quads.
    fn tab_bar_strip(
        &self,
        cell: CellSize,
        padding: WindowPadding,
    ) -> Option<(Snapshot, Vec<SolidQuad>)> {
        // The top bar spans the CONTENT columns (window width minus a side rail
        // band); `tab_bar_grid_cols` shares the reserve basis, so the strip and
        // its hit-test agree. With no rail this equals the full window columns
        // (byte-identical to the pre-rail top-only strip).
        let columns = self.tab_bar_grid_cols();
        if columns == 0 {
            return None;
        }
        // Adjustable height: the strip is `rows` tall (one row on the classic
        // path). The label row is centered vertically in the band and each
        // column's background fills the whole band, so a taller bar reads as one
        // solid strip with the labels floating in its middle.
        let rows = self.tab_bar_rows();
        let mut snapshot = Snapshot {
            dimensions: Dimensions::new(columns, rows),
            cursor: Position { row: 0, column: 0 },
            cursor_visible: false,
            colors: crate::core::DynamicColors::default(),
            cells: vec![crate::core::Cell::default(); columns * rows],
        };
        let output = self.render_top_bar_widget(columns, padding.as_f32(), cell, padding);
        place_tab_bar_glyphs(&mut snapshot.cells, output.glyphs, columns, rows, 0);
        Some((snapshot, output.quads))
    }

    /// Build the vertical tab rail as a `rail_cols × grid_rows` snapshot for the
    /// multi-pane path to draw as its own region. Mirrors
    /// [`Self::tab_bar_strip`] but on the column axis: the rail spans the window
    /// content rows and is drawn at the window's top-left (`[pad, pad]`), beside
    /// the content rect. Returns the snapshot plus the rail widget's overlay
    /// quads (the panel wash and seam are separate background-segment quads
    /// built by `tab_panel_bg_quads`).
    fn tab_rail_strip(&self, cell: CellSize, side: RailSide) -> Option<(Snapshot, Vec<SolidQuad>)> {
        let rail_cols = self.rail_cols();
        // Share the exact window-row basis used by pointer geometry. Deriving
        // this independently from surface remainders could shift overflow
        // slots by one row relative to hit testing.
        let grid_rows = self.tab_rail_grid_rows();
        if rail_cols == 0 || grid_rows == 0 {
            return None;
        }
        let mut snapshot = Snapshot {
            dimensions: Dimensions::new(rail_cols, grid_rows),
            cursor: Position { row: 0, column: 0 },
            cursor_visible: false,
            colors: crate::core::DynamicColors::default(),
            cells: vec![crate::core::Cell::default(); rail_cols * grid_rows],
        };
        let output =
            self.render_rail_widget(rail_cols, grid_rows, self.rail_origin_px(cell), cell, side);
        for glyph in output.glyphs {
            if glyph.row < grid_rows && glyph.col < rail_cols {
                let idx = glyph.row * rail_cols + glyph.col;
                snapshot.cells[idx] = glyph.cell();
            }
        }
        Some((snapshot, output.quads))
    }
}

/// One composited chrome strip (the top tab bar or the workspace rail) for the
/// multi-pane render: its own snapshot, physical-pixel origin, solid quads
/// (active-tab outline / rail drop indicator), and TAB-LABEL-CENTERING sub-row
/// label offsets (exactly one axis is non-zero -- a strip is either the top bar
/// or the rail).
struct ChromeStrip {
    snapshot: Snapshot,
    origin: [f32; 2],
    quads: Vec<SolidQuad>,
    band_glyph_dy_rows: f32,
    rail_glyph_dy_rows: f32,
}

/// Place a single-row tab-bar glyph output into a `rows`-tall band starting at
/// `band_top`, filling every column's full-height background from its glyph and
/// centering the one label row vertically in the band. The widget emits one
/// glyph per column (covering the full width), so every column's background
/// fills the whole band and a taller bar reads as one solid strip with the
/// labels floating in its middle. `rows` is clamped to at least one, so a
/// classic single-row bar keeps its label on the only row (`band_top`),
/// byte-identical to the pre-adjustable path.
///
/// The label row is `band_top + rows / 2` - the nearest row to the band's
/// geometric centre, rounding a half-row tie to the lower of the two middle
/// rows so an even-height band never pins the label to the top row. (A plain
/// floor `(rows - 1) / 2` biased every even height upward: a two-row bar sat
/// its label on the top row and a four-row bar one row above centre.)
pub(super) fn place_tab_bar_glyphs(
    cells: &mut [crate::core::Cell],
    glyphs: Vec<super::tab_bar::TabBarGlyph>,
    columns: usize,
    rows: usize,
    band_top: usize,
) {
    let rows = rows.max(1);
    let center = band_top + rows / 2;
    for glyph in glyphs {
        if glyph.col >= columns {
            continue;
        }
        for r in band_top..band_top + rows {
            let idx = r * columns + glyph.col;
            if idx >= cells.len() {
                continue;
            }
            if r == center {
                cells[idx] = glyph.cell();
            } else {
                // Filler rows extend only the slot background. Copying the full
                // label attrs would replicate underline/strikethrough/bold
                // decorations into every row of a taller chrome band.
                let mut background_only = crate::core::Attrs::default();
                background_only.background = glyph.attrs.background;
                cells[idx] = crate::core::Cell::new(' ', background_only);
            }
        }
    }
}

/// The floating-pane rectangles above a pane that overlap its inner rect.
fn pane_occluders(above: &[[f32; 4]], inner_edges: [f32; 4]) -> Vec<[f32; 4]> {
    above
        .iter()
        .copied()
        .filter(|hole| {
            hole[0] < inner_edges[2]
                && hole[2] > inner_edges[0]
                && hole[1] < inner_edges[3]
                && hole[3] > inner_edges[1]
        })
        .collect()
}

#[cfg(test)]
#[path = "panes_tests.rs"]
mod tests;
