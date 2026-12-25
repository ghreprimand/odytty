# Text Shaping Roadmap

Windows graphics transport uses the required bundled ConPTY 1.25.260930003
runtime. The default-route fixed Sixel test observes bytes before parsing and
checks the unchanged core image and cursor. This does not establish renderer
pixels, script shaping, bidi performance or device acceptance; their existing
validation requirements remain in force.

Companion to the shaping summary in [`docs/features.md`](features.md). This document states
the current model, its measured limit, the standing scope boundaries, and the
work that remains possible without weakening terminal semantics.

## The model

OdyTTY's terminal model keeps logical source owners on a fixed cell grid. That
invariant is not negotiable: cursor addressing, selection, search, copy,
scrollback, and transcript export all address the grid by cell, and every one
of them has to stay exact regardless of how a cell's glyph is drawn.

Generated wide-glyph wrap padding has no logical scalar. Its provenance
survives history and snapshot storage, so resizing does not inject spaces into
search, copy, or export. Typed spaces remain logical source text. This does not
change glyph placement.

Each source owner now retains up to seventeen scalars. Ordinary leading marks and
extensions beyond that bound start new owners without synthetic source text.
Controls, cursor movement, edits, hard breaks, and resize terminate extension;
SGR preserves it. Thai/Lao consonant plus SARA AM extends to a two-cell owner.
Tone marks, Tibetan subjoined letters, and pre-base vowels retain their prior
widths. Northern and southern Indic, Sinhala, Khmer, Myanmar, Chakma, Javanese,
Grantha, and Tai Tham spacing
signs and linked consonants share bounded two-cell owners using Unicode 17
properties. ZWJ preserves virama/stacker links; Chakma U+11134 keeps prior
separate owners with ZWJ. A Tai Tham spacing sign before SAKOT stays in the
owner. ZWNJ ends consonant joining. Gurmukhi,
Tamil, Sinhala, Chakma, and Grantha width units can cross extended-grapheme boundaries.
Exact VS16 keycaps shape without their selector unless the color font's
ligature consumes it. A font that maps VS16 but ligates only base and keycap,
such as Apple Color Emoji, can therefore draw the keycap in color. Logical
source ranges, width and cache identity retain the selector. Capability probes
and live rendering share this seam; flag, modifier and ZWJ inputs are unchanged.

Listed VS16 bases and recognized emoji modifier, keycap, flag, and RGI ZWJ
sequences use two-cell owners. Northern and southern Indic, Sinhala, Khmer,
Myanmar, Thai, Lao, Tibetan, Chakma, Javanese, Grantha, and Tai Tham owners are
shaped with the font (see Complex Indic and Brahmic shaping below), and so
are the multi-scalar owners of every other script outside the exclusion list
there.
Unattached width-zero format controls and selectors occupy zero columns and
are still not retained. They extend source text when an eligible owner exists.

Shaped presentation is layered on top of that grid as anchored overlay spans
(`LigatureRun`) rather than by letting shaping change the grid itself. A run
covers a contiguous span of source cells; the shaped glyphs it produces are
clipped to that span's pixel box and never advance into a neighboring cell.
Shaped advances never move terminal columns -- a ligature or contextual
substitution can change what is drawn, never which column it is drawn in or
what character copy/paste reports for that cell.

The consequence is a real one: OdyTTY's shaping is a presentation overlay on a
monospace-cell grid, not a full text-shaping engine that can reflow glyph
advances or cell counts. That covers ASCII contextual ligatures, curated
operator ligatures, contextual joining forms of Arabic and the other joining
scripts, static color glyphs, and font-backed shaping inside the multi-scalar
owners of the complex scripts (see the matrix below for the paths Latin, Greek,
Cyrillic, Han, and Kana keep). Optional bidirectional layout moves whole owners
in display order while keeping their cells together. Shaping across owner
boundaries other than joining runs, and single scalars, which draw per cell,
remain outside this model (see Standing scope boundaries, below).

## Current support boundary

Ordinary spacing glyphs drawn from fallback faces are fitted and centered
inside their one- or two-cell span, including missing ASCII, styled text and
Latin-1. Narrow primary-font cells do not let fallback letters or digits
overlap adjacent cells. Cell metrics, logical text and cursor advances stay
unchanged. Symbol/SYMMAP icons and combining marks keep their overflow
placement. Retained primary nonspacing/enclosing marks compensate any positive
font advance at their pen so their ink stays over the owner instead of being
clipped in the atlas gutter. Zero-advance marks and covered spacing glyphs
keep their original placement. This applies to normal/styled content and
block-cursor redraw, including bidi display; source text and widths do not change.

The correction was compared against 4ba0cb36 on the frozen internal-1
protocol on the Linux AMD Ryzen 9 9950X3D desktop class, using thirty paired
runs. Of 67 rows, 62 were neutral, two classified as improved, and three
exceeded their 3% regression thresholds: `resize reflow (deep scrollback)`
rose from 181.475 to 189.848 microseconds (+4.614%); `resize reflow
(height-only, deep)` rose from 156.848 to 163.283 microseconds (+4.103%);
and `CI documentation guard` rose from 31.863 to 34.179 milliseconds
(+7.270%). No cause for those movements or speedup is established. Cold
positive-advance mark insertion, native GPU work and macOS/Windows runtime
remain unmeasured.

Form-value editing uses the same terminal owner boundaries: Backspace removes
the final owner in profile and connection fields, Settings edits, and Theme
Builder save names. This does not change shaping, terminal input encoding,
or the ASCII typing policies for Theme Builder names and hex values.

Monochrome glyph atlases admit cell geometry before bitmap allocation. Invalid
or oversized font metrics use an 8 by 16 pixel fallback cell. Very small
texture limits use a 1 by 1 pixel fallback cell. Physical raster
sizes are bounded to 512 pixels; admitted cell width is at most 512 pixels
and height at most 1024 pixels.
Initial construction has an 8192 pixel texture-axis ceiling and a 192 MiB
coverage-bitmap budget, with the active GPU limit applied before native
construction and rebuilds. Dynamic growth uses the device texture limit and
the same byte budget, preserving capacity on devices with larger textures.
Headless construction and growth default to the 8192 pixel axis limit.
Exhausted dynamic residency uses the existing missing-glyph path. These bounds apply on Linux Wayland, Linux X11, macOS and
Windows; terminal text, logical cell ownership and copying are unchanged.

This matrix is the same support statement carried by [`docs/features.md`](features.md):

| Surface | Current support | Standing position |
| --- | --- | --- |
| Latin and programming operators | ASCII `calt`+`liga`, a curated non-ASCII operator allowlist, opt-in `ss01`/`ss02` overlays, and an opt-in alternate zero (`zero`) | More curated operators and named, bounded legibility features are candidates within the current overlay model; open-ended stylistic sets and raw feature tags are not |
| Arabic | Contextual joining forms in logical left-to-right cell order, or shaped right to left in display order while `bidi_reorder` is on; harakat ride their base into the joining run with the font's mark positioning | Letters the text font does not map join from the fallback face that maps them all; Arabic marks outside the supported harakat set, and bases or harakat no face maps, keep the monochrome path |
| Syriac, N'Ko, Mandaic, Adlam, Hanifi Rohingya, Mongolian | Contextual joining forms with `script_shaping` on, each letter in the form of its logical position, in logical cell order or in display order while `bidi_reorder` is on; the script's own transparent marks (and the Mongolian free variation selectors and vowel separator) ride their letter with the font's mark positioning; HarfBuzz references cover every script, including Syriac final alaph and N'Ko lajanyalan | A joining run whose letters the text font does not map joins from the fallback face that maps them all, as it would from the text font; Inherited marks and marks of another script keep the per-cell path; a proportional face draws gaps between joined letters; Mongolian is horizontal only, vertical text is not supported; the historic joining scripts (Phags-pa, Manichaean, Sogdian, Psalter Pahlavi, Chorasmian, Old Uyghur) are not joined |
| Bidirectional layout | Opt-in `bidi_reorder` (off by default): right-to-left runs drawn in display order, each paragraph left to right, right to left, or auto (`bidi_direction`, or SCP from the program), and explicit mode (`CSI 8 l`) for programs that arrange their own text, on the primary and alternate screens; cells, cursor addressing, selection, copy, search, and protocol values stay logical | Rows an image covers keep their logical order. Complex-script owners move as whole spans, keeping their cells adjacent and in order |
| Northern and southern Indic shaping | With `script_shaping` on, Devanagari, Bengali, Gurmukhi, Gujarati, Odia, Tamil, Telugu, Kannada, and Malayalam owners are shaped with the font (conjuncts, reph, below-base and pre-base forms, ZWJ/ZWNJ requests) and drawn inside the owner's one or two cells, centered, or scaled to a 0.6 floor and then clipped; a wider owner borrows a following blank cell | Owners keep the per-cell path when no font maps every scalar, where a spacing mark of a two-cell owner draws in the second cell; the Block cursor covers the full owner and redraws its shaped glyphs; shaping never crosses owners |
| Khmer/Myanmar shaping | With `script_shaping` on, Khmer and Myanmar owners are shaped with the font (coeng stacks, below-base ro, pre-base and split vowels, medial ra, kinzi, stacker forms, ZWJ requests) and fitted inside the owner's cells by the same rule | Same limits as Indic owner shaping |
| Thai/Lao/Tibetan shaping | With `script_shaping` on, Thai, Lao, and Tibetan owners are shaped with the font (SARA AM decomposition, tone-mark and descender alternates, stacked tone and vowel marks, precomposed Tibetan subjoined stacks) and fitted inside the owner's cells by the same rule | Same limits as Indic owner shaping; widths are unchanged, so tone marks and Tibetan subjoined letters stay in their one-cell owners |
| Sinhala shaping | With `script_shaping` on, Sinhala owners are shaped with the font (ZWJ conjunct requests, pre-base and split vowels) and fitted inside their one or two cells by the same rule | Shaping never crosses owners; ZWNJ breaks ownership; widths and logical copy stay unchanged |
| Chakma/Javanese/Grantha/Tai Tham shaping | With `script_shaping` on, the four scripts' owners are shaped with the font (stacked and conjunct forms, pre-base and split vowels, cakra and medials) and fitted inside their one or two cells | Shaping never crosses owners; Chakma U+11134 with ZWJ keeps separate owners; widths and logical copy stay unchanged |
| Other complex-script shaping | With `script_shaping` on, every other script's multi-scalar owners are shaped with the font in the script's own direction (right to left for Hebrew, Kharoshthi, and the other right-to-left scripts) and fitted inside their one or two cells by the same rule; reference fixtures cover Balinese, Sundanese, Batak, Buginese, Cham, Lepcha, Limbu, Newa, Sharada, Tirhuta, Siddham, Takri, Ahom, Tai Viet, old Hangul jamo syllables, Hebrew with points, and Kharoshthi | Latin, Greek, Cyrillic, and Common marks keep the per-cell mark path; Arabic and the joining scripts (Syriac, N'Ko, Mongolian, Adlam, Hanifi Rohingya, Mandaic), Han, and Kana keep their own paths; single scalars and owners whose marks come from another script stay per cell; same face and fallback limits as Indic owner shaping |
| Northern Indic terminal widths | Devanagari, Bengali, Gurmukhi, Gujarati, and Odia spacing signs and virama-linked consonants share bounded two-cell owners | Terminal width ownership is distinct from Unicode segmentation and font-backed shaping |
| Southern Indic terminal widths | Tamil, Telugu, Kannada, and Malayalam spacing signs and virama-linked consonants share bounded two-cell owners | Tamil width units can cross grapheme boundaries; font-backed shaping remains within each owner |
| Sinhala terminal widths | Dependent spacing signs and virama-linked consonants share bounded two-cell owners, with ZWJ preserving the link and ZWNJ breaking it | Sinhala terminal width units can cross grapheme boundaries; font-backed shaping stays inside each owner |
| Khmer/Myanmar terminal widths | Dependent spacing signs and coeng/invisible-stacker-linked consonants share bounded two-cell source owners; Khmer U+17A4 and U+17D8 occupy one cell | ZWJ preserves linking, ZWNJ breaks it; font-backed shaping is the separate Khmer/Myanmar shaping row |
| Additional measured script widths | Chakma, Javanese, Grantha, and Tai Tham spacing signs and measured linked consonants share bounded two-cell owners | Chakma U+11134 links directly but keeps separate owners with ZWJ; Javanese/Grantha viramas alone keep one cell; font-backed shaping stays within each owner |
| Other scripts' terminal widths | Every other script follows Unicode 17 extended grapheme clusters (spacing marks, prepended concatenation marks, Hangul syllable sequences) plus the virama link: a same-script consonant after a Virama or Invisible_Stacker joins its owner, ZWJ keeps the link and ZWNJ breaks it. Widths follow the frozen wcwidth reference, at most two cells | An owner never exceeds two cells, so a cluster measured wider (two leading Hangul jamo) splits where its width would overflow; emoji and the tuned groups above keep their own rules; zero-width scalars attach as before; their multi-scalar owners are font-shaped (other complex-script shaping row) |
| Emoji cluster rendering | Unicode 17 listed VS16 bases, fully qualified RGI ZWJ sequences, modifier-base skin tones, VS16 keycaps, and regional-indicator pairs share bounded two-cell source owners | Color glyphs remain font-dependent; VS15 does not demote, standalone regional indicators and keycaps without VS16 stay one cell, and non-RGI joins keep separate owners |
| SVG-in-OpenType | SVG documents draw glyphs that no bitmap, COLR v0, or COLR v1 source covers, in the same one- or two-cell color slot | Documents over the size, node, nesting, reference-expansion, pixel-work, or live-buffer limits, and documents with patterns, filters, masks, markers (as elements, attributes, or CSS declarations; the words elsewhere in style text are allowed), or stylesheet `url(` references, use monochrome fallback; no file, network, or embedded image loads, and SVG text is not drawn |

## What the overlay model supports

- **Shaping-run infrastructure.** The presentation shaper now groups cells
  into shaping runs by grapheme cluster, with a byte-to-column map that anchors
  each shaped glyph back to the source cell(s) it came from, and compatible-run
  boundary detection. Runs break at wide continuations, hidden cells,
  color-glyph coverage, cells carrying combining marks, bold/italic face
  changes, and shaping-kind changes (Latin, or one joining script), so those
  categories never merge into a shaped span. Live overlay eligibility covers
  ASCII-graphic bases, a curated allowlist of common non-ASCII programming
  operators and arrows (`SHAPING_OPERATOR_ALLOWLIST`), and the joining letters
  of Arabic, Syriac, N'Ko, Mandaic, Adlam, Hanifi Rohingya, and Mongolian. Plain
  ASCII content without allowlisted scalars or Arabic letters stays
  byte-identical to the pre-allowlist path, pinned by a differential test.
  Optional stylistic sets are limited to explicit `ss01`/`ss02` settings (off by
  default); open-ended `ssXX` remains deferred.
- **Static color glyphs (COLR/CPAL v0).** The color-glyph path renders static
  COLR/CPAL v0 layer compositions in addition to the existing bitmap-strike
  formats, including stock Windows Segoe UI Emoji, which previously fell back
  to the monochrome path. See [`docs/features.md`](features.md) for the full color-emoji
  support statement.
- **COLR v1 Paint graphs.** The same color-glyph atlas now accepts v1-only
  glyphs through Fontations' guarded graph traversal. Solid fills, gradients,
  transforms, clips, and composites rasterize into premultiplied RGBA after
  bitmap and v0 sources decline the glyph, preserving both established paths.
  Gradient interpolation uses premultiplied linear-light RGB; radial gaps
  remain transparent. Nondegenerate sweeps admit equivalent rays inside intervals
  below zero or above one turn, pad to the nearest boundary outside them, and
  retain the signed outside parameter for repeat/reflect extension.
  Atlas admission checks both device dimensions and the bitmap/key cell span
  before reusing a color slot.
- **Extended ligature coverage beyond ASCII.** Landed as the curated allowlist
  above, not an open feature-tag surface.
- **Latin `liga` alongside `calt`.** Eligible Latin/operator runs enable both
  OpenType tags when programming ligatures are on. The off/on differential
  still emits overlays only where newly enabled features change glyphs, so
  plain content without substitutions stays byte-identical to the scalar path.
- **Optional `ss01` / `ss02`.** Explicit settings (`ss01` / `ss02`, env
  `ODYTTY_LIGATURE_SS01` / `ODYTTY_LIGATURE_SS02`), both off by default, apply
  only while programming ligatures are enabled. No other `ssXX` tags are
  exposed.
- **Alternate zero (`zero`).** The named legibility control `font_zero` (env
  `ODYTTY_FONT_ZERO`), off by default, applies the body font's OpenType `zero`
  feature with ligatures on or off. Each body face resolves its `zero`
  substitution for `0` once when the control is applied, and the scalar atlas
  path draws that glyph. Contextual runs set `zero` identically in both shaping
  passes, so the control never creates an overlay and a shaped `0` matches the
  scalar one. Cell metrics are unchanged, and a face without the feature renders
  byte-identically, pinned by atlas fixtures on the bundled JetBrains Mono
  (which has `zero`) and Victor Mono (which does not).
- **Independent script shaping control.** `script_shaping` (env
  `ODYTTY_SCRIPT_SHAPING`), on by default, controls Arabic joining/harakat, the
  joining of the other joining scripts, and complex-script owner forms. The live
  Settings > Rendering row sits next to Programming ligatures, reachable from
  the right-click Settings item. `ligatures` controls Latin/operator forms and
  their optional `ss01`/`ss02` features. Turning either setting off restores
  per-cell glyphs for its scope; Alternate zero remains independent. Disabling
  ligatures no longer disables Arabic joining, as it did since v0.11.0. Linux
  Wayland, Linux X11, macOS, and Windows use the same settings and rendering
  paths.
- **Arabic contextual joining forms.** Compatible Arabic runs are shaped with
  `Script::Arabic` under **logical left-to-right cell order**, or right to
  left in display order while `bidi_reorder` is on (see Bidirectional layout).
  OpenType init/medi/fina/isol (and length-changing joining ligatures such as
  lam-alef) become `LigatureRun` overlays clipped to their source-cell spans.
  Selection, copy, search, and cursor addressing still report the logical
  characters in cell order. In logical order the connecting strokes of
  adjacent letters face away from each other, so a word draws as one connected
  shape only with `bidi_reorder` on. Each joined glyph is drawn from its own
  cell's left edge, so strokes connect only when the text font's joining forms
  advance exactly one cell, as in a monospace face; a proportional face loaded
  through the `font` path setting, which is not checked for monospace, draws
  gaps between joined letters. When the active text font does not map a run's
  letters, the run joins from the fallback face that maps them all. When no face
  does, the shaper emits no overlay and the ordinary per-cell path remains (no
  invented tofu).
- **Arabic harakat inside joining runs.** An Arabic joining letter whose
  retained marks are all Arabic harakat (the Arabic and Arabic Extended-A
  nonspacing marks, except U+08CA through U+08D2, which the shaping engine's
  character data does not treat as transparent) stays in its joining run, so
  the letter takes its contextual form and its neighbors keep theirs. The
  font's composition (for example shadda with fatha) and mark-to-base
  positioning apply: each mark is drawn at its shaped offset from its base,
  clipped to the run's cells, and is not drawn a second time by the monochrome
  combining path. Within a run of two or more Arabic cells every marked letter
  draws this way, including one whose form joining leaves unchanged; a marked
  letter with no adjacent Arabic letter keeps the monochrome path. A mark
  without an attachment is drawn from its base's advance, which matches the
  monochrome placement when the letter is one cell wide. A cell whose base or
  marks the text font does not map, and any other combining mark on an Arabic
  letter, keep the monochrome combining path and split the run there. Copy,
  search, selection, and cursor addressing are unchanged. Mark ink stays
  within the run's cells horizontally and within the glyph slot's overflow
  margin vertically.
- **Joining runs beyond Arabic.** Joining letters of Syriac, N'Ko, Mandaic,
  Adlam, Hanifi Rohingya, and Mongolian (Joining_Type D, R, L, or C in
  Unicode 17.0.0) form runs of their own script, separate from Arabic and
  from each other, and are shaped with `harfrust` 0.14.0 in the script's
  horizontal direction (right to left, or left to right for Mongolian)
  whether the row is drawn in logical cell order or in display order: each
  letter takes the form of its logical position, including the Syriac final
  alaph forms and N'Ko lajanyalan extensions, and the glyphs are placed on
  their source cells exactly as Arabic joining forms are. Shaping a
  right-to-left script left to right would treat the cells as visual order
  and give the first letter its final form. A letter's own transparent marks
  (Joining_Type T, for example Syriac pthaha, N'Ko tone marks, Adlam nukta,
  and the Mongolian free variation selectors) ride it into the run at the
  font's mark offsets, as does the Mongolian vowel separator, which the
  terminal keeps with its preceding letter; an Inherited mark or a mark of
  another script keeps that cell on the per-cell path and splits the run.
  Mongolian is drawn horizontally only. As for Arabic, a run whose letters the
  text font does not map joins from the fallback face that maps them all; when
  no face does, its cells keep the per-cell path. Licensed Noto subsets with HarfBuzz 14.5.1
  references (`tests/fixtures/fonts/s5b/joining` and `joining-ltr`) pin
  every glyph and mark offset of 38 project-authored runs in both layouts.
  Explicit-mode paragraphs draw these scripts cell by cell, as they do
  Arabic.

## Measured extent

The independent 2026-08-16 review included a `ucs-detect` run covering 85
languages. Its aggregate check pass rate was 81.2%. Failures appeared in 22
language cases, all Brahmic or derived from Southeast Asian Brahmic scripts.
The run reported no failures for its Latin, Cyrillic, Greek, CJK, Hebrew, or
non-conjunct Arabic cases.

That result measures the tested corpus on that machine. It is not a claim that
81.2% of languages are supported, that every unfailed script is complete, or
that the renderer implements Unicode shaping generally. It does locate the
observed boundary in the same class predicted by the model: scripts that need
conjunct formation, glyph reordering, or cluster reassembly across logical
cells.

### Text correction costs

The combined printable-ASCII fallback, macOS Grantha fallback, Chakma label,
wide-owner cursor and macOS locale corrections were compared against
1cc645a8 on the Linux AMD Ryzen 9 9950X3D desktop class. The frozen
[internal-1 protocol](internal-benchmark-protocol.md) retained thirty
alternating paired runs, all 67 original rows, and their original operation
counts, units and thresholds. Four rows crossed their frozen 3% regression
thresholds:

| Row | Change |
| --- | ---: |
| `decfra fill 2000 ops` | +3.078% |
| `decsera mixed-prot 2000 ops` | +4.391% |
| `cursor_tail_only()` | +19.623%, from 7.695 to 9.205 ns per call |
| `bidi ascii live on four-pane frame` | +3.240% |

These combined measurements do not identify a cause or attribute a change to
an individual correction. No speedup is claimed. CPU geometry and cursor-tail
rows use ordinary ASCII content; initial atlas creation is outside their
frame timings. Cold fallback when the primary lacks ASCII, wide-owner glyph
redraw as a distinct endpoint, RGBA cursor rebuild/upload, native cursor
effects, GPU submission/presentation, macOS/Windows execution and macOS locale
startup remain unmeasured. These Linux CPU results make no native or
cross-platform cost claim.

### Narrow-primary fallback fit cost

The narrow-primary fallback fit correction was compared against 943557f2
with the frozen internal-1 protocol on the Linux AMD Ryzen 9 9950X3D desktop
class, using thirty paired runs. Of 67 rows, 63 were neutral, three classified
as improved, and one exceeded its regression threshold: `parser scroll churn
10000` moved from 254.798 to 314.214 microseconds, +23.319% against a 5.199%
threshold. This comparison does not establish a cause for that movement; no
speedup is claimed. Cold narrow-primary fallback/atlas construction, native
GPU work and macOS/Windows runtime remain unmeasured.

## Standing scope boundaries

### Bidirectional layout

Bidirectional display reordering is a bounded, opt-in setting:
`bidi_reorder` (Settings > Rendering > Bidirectional text, the right-click
**Reorder Right-to-Left Text** toggle, or `ODYTTY_BIDI_REORDER=on`), off by
default. While it is on, the primary and alternate screens draw right-to-left
runs (Hebrew, Arabic) in display order, each paragraph at the direction a
program selected with SCP or else at `bidi_direction` (`ltr`, `rtl`, or `auto`);
paragraphs a program marks explicit with `CSI 8 l` are never reordered, only
reversed column for column when right to left. With it off, right-to-left input
is stored and drawn in logical cell order, exactly as before; Arabic joining
forms are then shaped within that order. While reordering is on, the menu also
offers the three paragraph directions as check-marked rows. Menu changes
affect the running window and show in Settings as unsaved changes; Save in
Settings persists them.

Window-level menus, panels, pickers, dialogs, and rename fields keep the
terminal display map beneath them. Their own text draws in logical order.
Turning reordering on changes none of them: a rename field opened over a menu
or panel shows both, the field on top, as it does with reordering off.
Inline IME pre-edit, the search query band, and status text keeps the painted
row in logical order.

The setting changes presentation only. Cells, cursor addressing and movement,
selection endpoints, copy, search results, scrollback export, and every
terminal protocol value stay logical. Plain limits: a full-screen program opts
out with `CSI 8 l` only for rows stamped after it (on entering the alternate
screen, or by a clear or line feed); shaped complex-script owners move as whole
spans without splitting or changing their internal cell order; a mirrored
character without a Unicode mirroring counterpart draws unmirrored;
block-selection export is not reordered or specially handled; a row covered by
an image keeps its logical order, so images never move with text and the text
beside them is not reordered.

The plan comes from a headless module, `src/core/bidi`: for one
wrapped logical line it resolves UAX #9 levels at a left-to-right,
right-to-left, or auto paragraph level (or reverses each row of an
explicit-mode right-to-left paragraph without resolving levels), applies the line rules to each physical row, and returns
reversible owner-to-visual-span and visual-column-to-owner maps with
mirrored-glyph flags. Paragraphs over its owner, byte, or row cap get the
complete identity layout. It passes every case of the Unicode 17.0.0
BidiCharacterTest.txt and BidiTest.txt files, with a committed subset
asserted in the test suite. Its bidi class, bracket-pair, and mirroring data
is Unicode 17.0.0, the same version as the width tables, generated from the
Unicode Character Database by `scripts/unicode-bidi-data.py`. Bidi format
controls (embeddings, overrides, isolates, LRM, RLM, and ALM) can be passed as
width-0 owners that keep their logical position, take part in level
resolution, and cover no visual column.

The renderer draws a snapshot through those plans. It treats each
run of soft-wrapped rows as one paragraph and draws every cell at its visual
column; a wide cell keeps its lead and continuation cells together. A mirrored
character in right-to-left text draws its Unicode 17.0.0 Bidi_Mirroring_Glyph
counterpart. Each glyph on a reordered row is clipped to its own visual cells.
Contextual shaping runs split wherever the resolved level changes, so no
ligature crosses a direction boundary. Right-to-left joining runs (Arabic,
Syriac, N'Ko, Mandaic, Adlam, and Hanifi Rohingya) are shaped right to left, and
each joined glyph is placed on the visual cells of its source characters.
Left-to-right ligatures are not formed inside right-to-left text. Pixel fixtures
use a project-authored font. They compare each mixed-direction line against the
unchanged renderer drawing the hand-ordered visual string, covering Hebrew with
Latin and digits, a mirrored bracket pair, wide cells, a ligature across a
direction boundary, Arabic lam-alef joining, and color glyphs. A paragraph that
begins above the visible rows is resolved together with the soft-wrapped rows
above it, from scrollback or the screen above a scrolled viewport, up to the
plan's row and owner caps; a longer paragraph keeps the identity layout, as any
over-cap paragraph does. A mirrored character with no mirroring counterpart
(U+2211, for example) draws unmirrored.

While the setting is on, the live frame draws its content grid in
display order, and each pane of a split tab plans its own map. Tab-bar and
rail cells stay in logical order, and so does any row an overlay draws text
over. The cursor stays on its logical cell and draws at that cell's visual
column. The pointer over a screen column addresses the logical cell drawn
there, in the single pane or the focused split pane, so a drag selects
logical cells, which can appear as separate segments on screen when the
selection crosses a direction boundary. Mouse reports to applications name
that logical cell in every cell encoding, and an SGR-pixel report moves by
whole cells onto it while keeping its offset inside the cell. Hyperlink hover
follows the logical cell under the pointer. The input method candidate window
anchors at the screen column the cursor cell is drawn at. The single-pane
frame cache key includes the placement, so a placement change alone redraws.
Selection and search highlights draw on the visual cells of their logical
cells. The cursor slide, trail, follower, and aura move between the screen
cells the cursor is drawn at, so a move on a reordered line animates as the
same screen move on an unreordered one. A frame whose overlay writes text into
the cursor's row draws that row in logical order and snaps the cursor effects
instead of gliding. The open-modifier underline, link hover, and button chips
address logical cells through the pointer; underlines and chip fills draw on
the visual cells of their logical cells, while a chip pill cap or the click
hint writes text, so its row draws in logical order. Copy, search results, and
cursor addressing stay logical. The map is planned from the rows on screen
and the paragraph above them and reused while nothing it reads changes, so
after a width change, at any history scroll position, in a session restored
from a snapshot, and for output delivered in any split of reads, cells are
placed exactly as in a terminal that shows the same rows directly.
Scrollback export stays in logical order. Image placements are not part of
the plan.

Planning projects only the visible rows and the rows of the paragraph that
opens above them. A paragraph that is not right to left, is in implicit mode,
and holds no character that can raise a level (a right-to-left letter, an
Arabic number, or an embedding, override, or isolate control) keeps the
identity layout without building its owners. Each terminal's last plan is
kept with the terminal, its render revision, the viewport offset, the
dimensions, and the `bidi_direction` setting, and a frame where none of them
changed reuses it, so only frames after output, scrolling, a resize, or a
setting change plan again. On the Linux baseline class of the internal
benchmark protocol (AMD Ryzen 9 9950X3D), the median four-pane 80x24 frame
with reordering on against off measured, in microseconds: plain ASCII text 179
against 169 at the live screen, 207 against 154 with a new line of output in
each pane per frame, and 2,196 against 2,193 scrolled 1,000 rows into history;
mixed Hebrew, Arabic, and Latin text 191 against 163, 630 against 154, and
2,339 against 2,303. Before rows were planned this way the same frames with
reordering on took 2,186 (ASCII, live) to 11,296 (mixed, history)
microseconds. Windows and macOS bidi cost is unmeasured.
Reordering stays off by default for that cost: plain ASCII text with it on
takes 1.05 times as long at the live screen, 1.34 times as long on frames with
new output, and 1.00 times as long in history, and the output row is above
the benchmark protocol's threshold.

### Complex Indic and Brahmic shaping

Correct conjuncts can require several source characters to form one cluster,
glyphs to reorder around the cluster, and marks to attach at positions that do
not correspond to their source cells. The retained width owner makes that
tractable without a per-glyph cell mapping: every source scalar of a conjunct,
reph, or split vowel already lives in one owner of one or two cells, so the
owner is the shaping unit and its cells are the only place its glyphs may
draw. Editing, erase, resize, reflow, scrollback, selection, search, cursor
movement, snapshot, and export keep operating on owners and never see glyphs.

Northern and southern Indic owners (Devanagari, Bengali, Gurmukhi, Gujarati,
Odia, Tamil, Telugu, Kannada, and Malayalam) are
shaped that way while `script_shaping` is on. Each owner is shaped on its own with
`harfrust` 0.14.0, the HarfBuzz project's Rust port; `swash`, which shapes the
Latin, Arabic, and emoji paths, does not form reph and mishandles ZWJ/ZWNJ
requests in these scripts. The face is the first that maps every scalar: a
`symbol_map` override, the style face, then the fallback chain and runtime
resolver. On Linux, both Wayland and X11 runtime candidates are filtered by
fontconfig coverage before the eight-face load cap; Windows and macOS add a
stock script-face lookup after their static chains (Windows and macOS script
fallback in `docs/features.md`). Fallback owner runs start at the primary em
size; tall fallback line metrics do not shrink them beforehand. Shaped glyphs
keep their pen positions; the run is centered in the owner's span when it
fits, otherwise fitted once using actual ink and the vertical overflow
allowance, scaled uniformly down to a 0.6 floor, then clipped at the span
edges. A run wider than its owner's cells borrows the following blank cell,
when there is one, and is fitted to the owner's cells plus that one by the
same rule (SPEC owner shaping lists what counts as blank). Widths, the
cursor, selection, and copy do not change. An owner with no covering face, a
pending runtime answer, a `.notdef` result, or no atlas room keeps the
per-cell path. A stray mark that starts an owner is shaped with a dotted
circle when the face maps U+25CC, and alone otherwise. A Block cursor on a
shaped owner or a joining letter redraws the run's shaped glyphs clipped to
the block; under a Latin ligature it redraws the cell's own glyph. On the
per-cell path a spacing mark of a two-cell owner draws in the owner's second
cell. Shaping never crosses owners. Display reordering
never splits an owner: a left-to-right owner inside a right-to-left isolate
moves as one unit, keeps its cells adjacent and in order, and its shaped run
draws whole at their visual columns.

Khmer and Myanmar owners take the same path: coeng stacks, below-base ro,
pre-base and split vowels, medial ra, kinzi, and stacker forms come from the
font's own shaping tables.

Thai, Lao, and Tibetan owners take it as well: SARA AM decomposition,
tone-mark and descender alternates, stacked tone and vowel marks, and
precomposed Tibetan subjoined stacks come from the font.

Sinhala owners use the same path for ZWJ conjunct requests and pre-base
and split vowels. The ZWNJ control keeps separate owners.

Chakma, Javanese, Grantha, and Tai Tham owners take the same path for stacked
and conjunct forms, pre-base and split vowels, cakra and medials. Shaping
respects the retained width boundaries, including separate Chakma owners
when U+11134 is followed by ZWJ.

Licensed fixtures (OFL subsets of the Noto faces) carry HarfBuzz 14.5.1
references for all 49 northern and 33 southern Indic samples; all match
exactly, including Bengali ka, virama, ra, which `harfrust` 0.8.4 shaped
differently and 0.14.0 matches. Pixel-oracle comparisons cover every row. Every Khmer, Myanmar, Thai, Lao, and Tibetan sample matches exactly. All eight Sinhala samples match exactly. All 27 Chakma, Javanese, Grantha, and Tai Tham samples match exactly.

Every other script's owners take the same path when they hold more than one
scalar and every retained scalar has the base's script, the Inherited script,
or is ZWJ, ZWNJ, or a Vedic Extensions mark. Excluded bases keep their own
paths: Latin, Greek, Cyrillic, and Common (the per-cell mark path), Arabic and
the contextual joining scripts Syriac, N'Ko, Mongolian, Adlam, Hanifi
Rohingya, and Mandaic (the joining overlay), and Han, Hiragana, and Katakana.
A single scalar gains nothing from shaping and stays per cell. Each owner is
shaped in its script's horizontal direction and its glyphs are placed left to
right in visual order across the owner's span, so a Kharoshthi stack (two
clusters) draws its second consonant on the left. HarfBuzz 14.5.1 references
cover 49 Balinese, Sundanese, Batak, Buginese, Cham, Lepcha, and Limbu samples
and 44 Newa, Sharada, Tirhuta, Siddham, Takri, Ahom, and Tai Viet samples
(conjuncts, reph, stackers, below-base ra, pre-base, split and subjoined
vowels and medials, killers, finals, tone and vowel stacks, joiner requests),
seven old Hangul jamo syllables (composed by the font's jamo features), and 14
Hebrew and Kharoshthi samples shaped right to left; all match exactly, and
every single-owner sample draws differently from the per-cell path.

### SVG-in-OpenType

SVG-in-OpenType glyphs rasterize through resvg into the same bounded one-cell
or two-cell color atlas slot used by bitmap, COLR v0, and COLR v1 sources, and
only for glyphs none of those sources draws. The logical grid does not change.
The glyph element's ink box, or the whole document's when the root `svg`
element carries the glyph id (the layout SVG emoji fonts commonly use), is
fitted into the slot the way COLR v1 glyphs are.

Documents are untrusted: the `SVG ` index is read with checked arithmetic; a
document is at most 1 MiB raw and after gzip decompression; XML is parsed with
DTDs refused and at most 20,000 nodes; nesting is at most 64 deep; `use`,
`href`, and `url(#id)` references may expand to at most 80,000 nodes, and
cycles are refused; documents with patterns, filters (including CSS filter
functions), masks, markers, or stylesheet `url(` references are refused, since
OpenType leaves support for the first four optional and their raster cost is
outside the budget model; and a converted
document that would need more than 2^30 pixels of raster work or 256 MiB of
live layer and clip buffers at its slot size is refused before its canvas is
allocated. No file, network, or embedded image is loaded, scripts and animation
have no effect, and SVG text is not drawn. Output is premultiplied RGBA no
larger than the slot. A refused or empty document keeps the monochrome
fallback, and a key that fails is remembered so it is not reparsed each frame.
Synthetic SVG-only fixtures cover these paths on Linux, macOS, and Windows.

The row-run and owner-run caches validate every style face before reuse.
Changing a face invalidates its prior glyph plans and parsed shaping data;
clones of the same immutable face preserve their generation. Collection-face
indices participate in shaping and atlas identity. These cache rules are
shared across Linux, macOS and Windows, and do not change logical cell,
selection or copy semantics.

## Width ownership details and candidate work

Sequence-aware width uses bounded source ownership without cross-cell visual
reordering. Unicode 17 listed VS16 bases promote to two cells. Modifier-base
skin tones, VS16 keycaps, regional-indicator pairs, and fully qualified RGI
ZWJ sequences share two-cell owners. The color renderer uses the same owned
span; glyph coverage remains font-dependent. Unrecognized continuations start
separate owners. Scripts outside the tuned groups and emoji follow Unicode
17.0.0 extended grapheme clusters through an incremental segmenter
(`src/core/grapheme`, checked against the whole GraphemeBreakTest file), plus
the virama link, with widths measured as the frozen wcwidth reference measures
them. Owners differ from Unicode clusters only at declared profile points:
controls, emoji sequences, the tuned groups, the two-cell owner limit, zero-width
attachment, and the seventeen-scalar bound. An owner-level run of the whole
GraphemeBreakTest file pins the number of lines each profile point explains.

VS15 deliberately does not demote. Standalone regional indicators remain one
cell and keycaps without VS16 remain one cell. These choices differ from the
frozen Python wcwidth reference; they are explicit compatibility limits.

A Tai Tham medial or spacing vowel sign written before SAKOT (U+1A60) stays
inside its consonant's owner, so the stacked consonant joins that owner
instead of starting a new one. Other scripts still end consonant linking at a
retained spacing sign. Two frozen `ucs-detect` corpus rows keep three cells
where the wcwidth reference reports two: Tai Tham U+1A63 U+1A60 U+1A32
U+1A71 and Malayalam U+0D7B U+0D4D U+0D31 U+0D46. OdyTTY links a virama or
stacker only back to a same-script consonant in its linking table, which
includes neither a dependent vowel nor a chillu
(a dead consonant), so each keeps a separate leading owner. These
are deliberate differences from the reference, not passes.

Other candidates that fit the anchored overlay model are:

- more operators added through the reviewed scalar allowlist;
- more explicit, opt-in OpenType features with bounded settings, rather than an
  unrestricted tag surface.

Each candidate must preserve logical cells, copy/search output, cursor columns,
wide-cell boundaries, and fallback behavior. A candidate moves to supported
only with differential tests proving those properties.

## Other deferred extensions

- **Open-ended stylistic sets** beyond the explicit `ss01`/`ss02` settings.
  The named alternate-zero control (`font_zero`) is the only legibility
  feature exposed; an unrestricted `ssXX` or raw feature-tag surface stays
  deferred.

## Sequencing rationale

The shaping-run infrastructure was sequenced before broader ligature coverage
and Arabic joining because both need the same grapheme-cluster and
byte-to-column substrate to anchor overlays correctly. Arabic joining followed
because it is a script-tagged feature application on that same overlay model in
logical cell order.

Sequence-aware width follows the cell-storage work because it changes cluster
ownership without requiring visual reordering. Owner-run shaping follows it,
because the owner bounds every glyph a cluster can draw. BiDi display order is
a separate opt-in plan over the same logical cells. SVG-in-OpenType is
independent of that sequence.
