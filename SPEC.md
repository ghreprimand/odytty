# OdyTTY - Spec

Windows PTY creation uses the required bundled Microsoft ConPTY
1.25.260930003 runtime with exact offline native-file integrity checks before
loading. Create, resize and close retain the same provider and existing
lifecycle semantics. Missing or changed assets fail with a complete-folder
reinstall instruction. Linux and macOS retain their existing PTY backends.
Windows source builds stage the runtime explicitly; build.rs does not fetch it.

Published release: **v0.17.7**.

Current development work is tracked in [TODO.md](TODO.md). Release evidence
and historical corrections are listed in the [release index](docs/releases/README.md).

Dependency changes keep both the root and standalone fuzz workspace lockfiles
synchronized. Blocking Linux CI checks the fuzz target API with `--locked`;
this compile check does not constitute a fuzz campaign.

This specification defines OdyTTY's product boundaries, owned architecture,
shipped scope, platform model, and rendering stack.

## Contents

- [The Spark](#the-spark)
- [Concept](#concept)
- [The Case](#the-case)
- [Privacy And Data Posture](#privacy-and-data-posture)
- [Build Direction](#build-direction)
- [Ownership Boundary](#ownership-boundary)
- [Graphics Architecture](#graphics-architecture)
- [Configuration Architecture](#configuration-architecture)
- [Interaction Architecture](#interaction-architecture)
- [Scope](#scope)
- [Cross-Platform Architecture](#cross-platform-architecture)
- [Post-Process Pipeline Architecture](#post-process-pipeline-architecture)
- [Stack](#stack)

## The Spark

OdyTTY began with a question: what would a terminal feel like if it were built
from the ground up, with its own look, rather than skinned from something else?
It is a public, Linux-first terminal emulator with shipped macOS and Windows
builds. The name comes from OdysseyOS, the Linux From Scratch system for which
the project began.

The open questions that drive the project: can a terminal emulator add richer
visual effects, better themes, a stronger sense of identity, and features that
make command-line work feel more alive - while staying fast, correct, and
trustworthy for real daily use?

The project pursues genuinely original terminal work. If that path cannot
produce something interesting, useful, and reliable enough to justify itself,
it should be rethought rather than becoming a re-skinned version of another
terminal.

## Concept

OdyTTY is a reliable terminal emulator with its own retro visual
identity, exploring how motion, themes, effects, and interface details can make
command-line work feel more alive without weakening core terminal behavior. Its
central question is whether a terminal can add useful, nonstandard features and
a richer experience while staying fast, solid, and practical for daily use.

## The Case

### Why Build It

OdyTTY is worth exploring because the terminal is a daily operating surface, not
just a utility, and there is room for one with a more personal, visually
distinctive identity that does not compromise trust. It is for people who want
command-line work to feel more expressive, polished, and alive while remaining
dependable enough for daily use.

The project tests whether reliable terminal behavior and a personal visual
environment can coexist.

### Protect Terminal Fundamentals

Scope stops before novelty damages terminal fundamentals. Speed,
compatibility, input correctness, readable text, stable rendering, and
predictable behavior matter more than effects, themes, or nonstandard features.

## Privacy And Data Posture

The privacy guarantees are structural:

- **Local by default.** OdyTTY runs on the local machine and has no telemetry,
  analytics, crash-reporting, or product-improvement data path. The single
  outbound request it can make on its own is the optional update check below.
  It is off by default and makes no network access until the user enables it
  or presses Check for updates.

- **No account layer.** There is no sign-in, cloud sync, or server-side
  component.

- **User-owned state.** Settings, themes, and terminal state stay on the local
  machine. Configuration is plain text the user can inspect; live grids and
  bounded scrollback remain in process memory unless the user explicitly uses
  a local persistence feature. Routine logs name a profile when its starting
  directory is missing; they do not record that path or the fallback directory.

- **Verifiable behavior.** GPL-3.0 source makes the absence of data collection
  auditable from the implementation.

- **Optional update check.** With `update_checks_enabled` on (or on a manual
  Check for updates), OdyTTY makes an unauthenticated HTTPS request to
  api.github.com for the public latest-release record on a background thread,
  with a 5 second limit and a 64 KiB size cap. Automatic checks run at most once
  a day. Manual checks work with automatic checks off and have a 30-second
  cooldown. The request carries a fixed User-Agent and an Accept header, and no
  OdyTTY version, platform, session, or user or device identifier supplied by
  OdyTTY; no cookies are stored.
  GitHub sees the connection's network address and timing, and a proxy or
  network operator on the path can see that api.github.com was contacted. The
  response is parsed strictly and reduced to a version number; nothing else
  from it is kept. The notice offers How to update, View release and Skip this
  version. OdyTTY never downloads or installs an update and never runs an update
  command. A question at launch explains this once, on new and existing installs
  alike; the answer is recorded in the state directory
  and the choice is reversible in Settings. An environment variable
  (`ODYTTY_UPDATE_CHECKS_ENABLED`) takes precedence over the configuration
  file, as for every setting.

Connection-manager data follows the same local boundary:

- OdyTTY-owned hosts live in the user's OdyTTY config directory.

- OpenSSH host-name import is opt-in, read-only, name-only, and bounded.

- Imported data excludes identity files, key material, and credentials.

- Authentication stays with the system `ssh` client and its credential helper.

- OdyTTY never reads, stores, requests, or passes passwords, private keys, or
  passphrases.

This stance is durable. Any future feature that transmits data without an explicit
setting or an explicit action is out of scope.

Network-capable actions are explicit and user-initiated. The update check
runs only after the user enables it or presses Check for updates. Ctrl+click on
Linux/Windows or Cmd+click on macOS sends an allowlisted hyperlink to the
platform default opener, while connection entries delegate to system `ssh`;
on macOS, a local file requires a separate confirmation. Links never open
automatically from terminal output.

## Build Direction

The project owns its full byte path from PTY to glyph quad. Shell process and
PTY handling, escape-sequence parsing, input mapping, text layout, renderer
geometry, and shaders are OdyTTY-originated code. The visual experience layer
(themes, visual effects, and identity treatments) sits above that core; visual
experiments must not destabilize terminal correctness and must be
off-switch-able at all times.

Mature terminal emulators are compatibility references, not implementation
sources. Visual ambition stays open, but every effect and
workflow layer must be isolated from terminal correctness and bounded by
readability and performance.

## Ownership Boundary

Every byte from the PTY to the glyph quad passes through OdyTTY-owned code.
The owned path is not aspirational - it is in production.

### What OdyTTY owns

**PTY layer** (`src/pty/`). A platform-neutral contract in `src/pty/mod.rs`
selects a per-OS backend by `#[cfg]`; every consumer imports `crate::pty::PtySession`
and is unaware of which backend is live. All PTY semantics are OdyTTY's own
code; `portable-pty` and `crossterm` are gone from the dependency tree.

- **Unix backend** (`src/pty/unix.rs`, `#[cfg(unix)]`). PTY allocation via
  `openpt`/`grantpt`/`unlockpt`/`TIOCGPTPEER` through `rustix`. Child spawn as a
  new session leader with a controlling terminal. `TIOCSWINSZ` resize.

  Reader and writer use cloned blocking file descriptors. The reader waits in
  `poll` alongside a teardown self-pipe before reading, so a forced-close can
  wake it to EOF without touching healthy-session bytes; PTY `EIO` is
  normalized to EOF. Foreground-job detection via the controlling-terminal
  process group. Child reaping on drop.

- **Windows backend** (`src/pty/windows.rs`, `#[cfg(windows)]`). A pseudoconsole
  (ConPTY) via `CreatePseudoConsole` fed by a `CreatePipe` pair; the child is
  launched with `CreateProcessW` attaching the pseudoconsole through
  `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE` on a `STARTUPINFOEXW` attribute list.
  `ResizePseudoConsole` for resize; `TerminateJobObject` on a kill-on-close Job
  Object for whole-tree kill, with root-only `TerminateProcess` as the degraded
  fallback if job assignment failed. Closing the pseudoconsole then lets the
  output reader hit EOF, mirroring the Unix `EIO`→EOF teardown. There is no
  POSIX process group, so `foreground_job` returns the contract's
  `ForegroundJob::Unknown` indeterminate default.

  The
  default interactive shell prefers PowerShell to match Windows Terminal's
  command surface - `pwsh.exe` (PowerShell 7) if present, else Windows
  PowerShell 5.1 (resolved by its fixed `%SystemRoot%\System32\WindowsPowerShell\v1.0\`
  path), else `%ComSpec%` (cmd.exe) as a last resort, which is always an
  absolute path (`%SystemRoot%\System32\cmd.exe` when `%ComSpec%` is not
  drive-absolute). A bare program name from a profile or `--exec` is pinned to
  the absolute file found in the executable's directory, `System32`, the Windows
  directory and `PATH`, never the launch directory; a bare name found in none
  of them is refused with a "was not found" error before any pseudoconsole is
  created, rather than left for `CreateProcessW` to search the launch
  directory. A program given with a directory part is used as given. The
  `%ProgramFiles%` and `%SystemRoot%` bases used to find PowerShell must be
  drive-absolute paths; an empty, relative or drive-relative value is ignored
  (`C:\Windows` replaces an unusable `%SystemRoot%`), so no candidate can lie
  under the launch directory. The helper programs OdyTTY itself starts (`ssh`
  for probes, uploads and cleanup, `wsl.exe`, the notification `powershell.exe`
  and the file opener or a bare editor name) are resolved the same way, from
  the executable's directory, `System32`, the Windows directory and absolute
  `PATH` entries only: a relative or empty `PATH` entry never supplies a helper,
  and a bare helper found nowhere is not started. A Microsoft Store app execution
  alias on `PATH` counts as a program file, so a program available only as an
  alias still starts. Dropping a
  session waits at most one second for a killed child before detaching its
  waiter thread. `spawn_shell_command`
  selects the one-shot flag by shell family - `cmd /C <command>` for cmd,
  `powershell -NoProfile -Command <command>` for PowerShell - the Windows
  analogue of the Unix `$SHELL -lc` split, not a `-lc` login shell. The
  pseudoconsole handle is owned by an RAII guard so it cannot leak.

The `PtySession` surface (`spawn_default_shell{,_in}`, `spawn_shell_command`,
`spawn_exec`, `spawn_command`, `resize`, `start_held` (a no-op on Unix; see
Windows Held First Launch), `try_clone_reader`, `take_writer`,
`foreground_job`, `try_wait`, `wait`, `kill`, `read_to_end`) is identical across
backends; reader/writer are erased to `Box<dyn Read + Send>` / `Box<dyn Write +
Send>` so the PTY pump and all native consumers are platform-agnostic. The
`open_pty_pair` helper returns a POSIX `(File, File)` master/slave and therefore
stays `#[cfg(unix)]`-only (a ConPTY has no termios-capable slave `File`); its
sole caller is a Unix-only termios test.

**VT parser** (`src/parser/`). A clean-room two-layer pipeline built solely
from primary specifications (vt100.net DEC ANSI state diagram, ECMA-48, xterm
`ctlseqs`). Neither `vte` source nor other terminal implementations were
consulted during design or implementation. `vte` is absent from `Cargo.toml`
and `Cargo.lock`; the owned parser is the sole production parser.

- **Layer 1 - segmenter** (`src/parser/segmenter.rs`). Walks input in Ground
  state, splits maximal printable-text runs from single control scalars/bytes,
  and owns all UTF-8 decoding - including partial-codepoint carry across
  arbitrary `advance()` chunk boundaries. C1 scalars arriving via the two-byte
  UTF-8 encoding execute uniformly regardless of chunk splits.

- **Layer 2 - control state machine** (`src/parser/machine.rs`). A byte-only
  automaton driven by `classify(byte) → ByteClass` (~13 classes) and a single
  flat `match (state, class) → Action` discriminator. Not a per-state-method
  decomposition; not a `[state][256]` data table. UTF-8 is absent because
  Layer 1 resolved it.

- **Action vocabulary** (`src/parser/action.rs`). Pure values emitted by the
  state machine, keeping it sink-agnostic.

- **Driver** (`src/parser/driver.rs`). Stitches Layer 1 and Layer 2, buffers
  OSC (128 KiB cap) and APC (1 MiB cap, drop-not-truncate), and adapts the
  action stream to the `VtDispatch` sink. DCS payloads pass through as a
  streaming hook/put/unhook sequence without buffering in the parser. CAN or
  SUB inside an OSC, DCS, or APC string cancels it: the buffered OSC or APC
  is dropped undispatched, a DCS ends with `cancel_hook` instead of `unhook`
  so its handler discards the capture (no Sixel placed, no DECRQSS or
  XTGETTCAP reply), and the cancel byte then executes. A string ended by ST,
  BEL, or ESC dispatches as before.

**Terminal state machine** (`src/core/`). Screen grid (primary + alternate),
lazy scrollback with logical-line storage, scroll regions, resize/reflow, all
VT sequence semantics. The `Screen` type implements `VtDispatch` and is the
parser's sole sink. The core module never imports windowing, GPU, or rendering
code.

CSI commands dispatch only in the forms they are implemented for. Cursor
movement (CUU through CHA, CUP/HVP, VPA), editing (ICH, DCH, ECH, IL, DL, ED,
EL, REP, SU, SD), TBC, DECSTBM, SGR, window reports, and SCOSC/SCORC run only
with no private marker (`?`, `>`, `<`, `=`) and no intermediate byte. Other
forms with the same final byte are distinct commands (xterm's XTSAVE
`CSI ? Pm s` and XTRESTORE `CSI ? Pm r`, the `CSI Ps SP @`/`CSI Ps SP A`
column shifts) and are ignored unless implemented separately.

Scrollback search (`src/core/search.rs`) returns at most 10,000 matches in
reading order and stops scanning when the limit is reached, including inside
one long soft-wrapped line. A scoped search (Search Command Output) applies its
range while matching, so matches before the range never use up the limit.

**Renderer geometry** (`src/grid.rs`). Builds the CPU vertex buffer consumed by
the GPU pipeline: background quads, per-glyph quads with bearing-aware ink
bounds, underline/strikethrough/decoration quads, cursor quads, search/selection
highlights. Wide-glyph (width-2) quads span two cell columns. Extended underline
decoration is rendered per-cell from the `UnderlineStyle` enum (`None`,
`Straight`, `Double`, `Curly`, `Dotted`, `Dashed`): double emits two parallel
quads offset by a fraction of cell height; curly emits a stepped square-wave
approximation confined within the cell.

Underline color is taken from the cell's
`underline_color` attribute when set, or falls back to the effective foreground;
this is resolved in the vertex builder, not in the shader. An explicit color
passes the same minimum-contrast floor and `text_brightness` lift as the
foreground, and underline and strikethrough lines follow the glyph's centering
shift and its crop at the pinned-chrome seam.

**GPU shader pipeline** (`src/native/gpu.rs` facade over
`src/native/gpu/{frame,resources,pipelines,pipeline_policy,present_mode,scene,post}.rs`).
The `wgpu` render pass lives in `gpu/frame.rs`; resource/surface/clear state
in `gpu/resources.rs`; pipeline descriptors and the inlined color-glyph WGSL
in `gpu/pipelines.rs`; text coverage correction (gamma uniform) and the
optional dual-source-blending policy for subpixel AA in `gpu/pipeline_policy.rs`;
scene and color-glyph segment rebuilding in `gpu/scene.rs`; post-processing in
`gpu/post.rs`.

**Present mode** (`gpu/present_mode.rs`). A Wayland surface uses `Mailbox`
when the surface offers it; Windows, macOS, Linux X11, and a Wayland surface
without `Mailbox` use `Fifo`. On Wayland, NVIDIA's proprietary Vulkan driver
paces `Fifo` presents through the compositor's `wp_commit_timing_v1` and
`wp_fifo_v1` protocols. After a window returned from a hidden workspace, that
driver was observed to put a presentation target several seconds ahead on the
wire, and a stalled window's compositor-held target was about 3.5 hours ahead.
A compositor that honors the target (Hyprland does, unclamped) holds every
later commit of the surface until then, so the window stops updating. Under
`Mailbox` that driver issues no commit-timing or FIFO-barrier requests.
Recreating the swapchain cannot release such a hold, because the held commits
belong to the `wl_surface`. Mesa's Wayland WSI uses the FIFO protocol for
Vulkan `Fifo` and, since Mesa 24.3.2, sends commit-timing requests only for
presents that carry a presentation time; the far-future targets have not been
reproduced on Mesa drivers. The rule is uniform because frame pacing does not
depend on the present mode: redraws are on demand, and winit withholds
`RedrawRequested` on Wayland until the frame callback requested before each
present arrives, so the extra throttle of `Fifo` is redundant on Wayland and
`Mailbox` adds no free-running render loop. Frame-callback pacing without
driver vsync is common practice for Wayland clients. The GL backend offers only
`Fifo` outside Windows and keeps it. A recreated surface keeps the chosen mode
only when it still offers it and otherwise falls back to `Fifo`. Device
validation covers NVIDIA's proprietary driver on Hyprland only; AMD, Intel, and
NVK were not tested on device. The startup log names the chosen and offered
modes (at warning level when the mode is not `Fifo`).

**GL window lifetime.** Native windows on the GL backend share one adapter,
device and queue per presentation instance. Each window retains its own surface,
pipelines, buffers and atlases. Closing a window or cancelling a provisional
drag releases those window resources without deleting the GL device's bound
vertex array. A shared device loss pauses every attached GL window and requires
restarting OdyTTY. Vulkan, Metal and DX12 retain separate devices per window.
The same lifetime rule applies to Linux Wayland and X11 and to an explicitly
selected GL backend on another OS.

**DCS query surface** (`src/core/screen/query.rs`). XTGETTCAP (`DCS +q`)
and DECRQSS (`DCS $q`) capture ride the same parser hook/put/unhook seam used
for graphics DCS payloads - no parser changes required. `dcs_query_hook`
dispatches on the intermediate byte (`+` vs `$`) and returns a typed
`DcsQueryCapture`; `dcs_query_put` buffers bytes up to 4 KiB; the screen
dispatches the result via `dispatch_dcs_query`. XTGETTCAP answers only the
conservative truth set the terminal can currently claim (`TN`, `Co`, `RGB`) plus
the OdyTTY-specific `odytty-font-family` and `odytty-font-size-px` (loaded
primary family and live logical pixel size, the xterm invalid reply
`DCS 0 + r ST` when unknown; see
[features](docs/features.md#query-the-running-font)); unknown names receive the
xterm invalid response.

DECRQSS reports live SGR
(including extended underline styles and underline color), DECSCUSR, and
DECSTBM and DECSCA protection state (`"q`); unimplemented selectors respond
invalid per xterm convention.

**Rectangle operations** (`src/core/screen/rect.rs`). DECCRA, DECFRA, DECERA,
and DECSERA are implemented. DECSERA clears erasable character and cluster
payloads while retaining each cell's stored SGR and protection attributes.
DECERA uses the current blank rendition. The [VT510 programmer manual](https://vt100.net/mirror/mds-199909/cd3/term/vt510rmb.pdf),
DECERA (printed page 5-50), explicitly erases visual attributes; DECSERA
(page 5-126) explicitly retains SGR and protection attributes. DECSEL and
DECSED (page 5-125) specify erasable characters and extent but do not specify
SGR retention. OdyTTY keeps its existing current-blank policy for those line
and display forms; this is a compatibility choice, not a claim that the manual
requires their rendition policy.
DECCRA uses a snapshot-copy strategy: the source cells are copied into a temporary buffer before the destination write, so
overlapping regions produce correct results without requiring a scratch page.
Rectangle coordinates are 1-based, inclusive, and clamp to the visible page.
Erases, fills, and copy destination writes that reach the right edge sever the
old soft-wrap seam before reflow. Selective erase retains the seam when the
protected edge survives. Wide-pair repair that blanks the edge also severs it;
interior writes and attribute-only changes preserve the seam.

With DECOM active, row coordinates are relative to the active vertical scroll
margins; columns remain screen-relative (horizontal margins are not implemented).
After every rectangle write, affected rows use the shared wide-pair sanitizer:
any wide glyph whose pair is severed at a rectangle boundary has both cells
cleared, preventing orphan continuation cells. DECSERA repair blanks retain
each half's stored SGR and protection; other rectangle writes use the current
blank. Erased hyperlink metadata is cleared. The `Cell` protection bit is set
by DECSCA (`CSI Ps " q`): Ps=1 protects, Ps=0/2 clears.
The bit is omitted from `Cell`'s `Debug` output when `false` so existing oracle
golden fixtures remain stable across code changes that add new cells.

DECCARA and DECRARA apply attribute changes to a rectangle (or stream extent
per DECSACE). `RectAttrMask` collects the requested SGR codes: `change_rect_attr_mask`
builds a set/clear mask for DECCARA (0 resets all four, 1/4/5/7 set bold/
underline/blink/inverse, 22/24/25/27 clear them); `reverse_rect_attr_mask`
builds a toggle mask for DECRARA (0 toggles all, 1/4/5/7 each flip their bit).
Both operate on bold, plain underline, blink, and inverse only; `4:x` extended
underline subparameters are silently ignored per xterm; the DECSCA protection
bit is never touched by either op per xterm convention. DECSACE (`CSI Ps * x`)
selects stream (Ps=0/1) or exact-rectangle (Ps=2) extent for subsequent DECCARA/
DECRARA calls.

The `rect_attr_extent` field lives on each `Screen`; it is carried
across alternate-screen entry and exit (same extent restored), and both RIS and
DECSTR reset it to `Stream` (the default). The `blink` field on `Attrs`
follows the same `Debug` omission policy as `protected`: `Attrs::fmt`
omits `blink: false` so oracle golden fixtures remain stable.

**Graphics protocol decode and placement pipeline** (`src/graphics/`,
`src/core/graphics_routing.rs`). See the Graphics Architecture section.

### What OdyTTY deliberately does not own

These sit below the product line. Re-owning them would add maintenance burden
without adding identity or capability. The boundary is a deliberate design
decision, not a trade-off pending revisitation.

| Concern | Crate |
|---------|-------|
| Font file parsing and glyph outlines | `skrifa` |
| Glyph coverage rasterization | `ab_glyph_rasterizer` |
| Complex-script owner shaping; contextual joining beyond Arabic | `harfrust` |
| Latin ligature, Arabic joining, and emoji shaping; bitmap and COLR v0 glyph rasterization | `swash` |
| COLR v1 and SVG glyph rasterization | `tiny-skia` |
| Kitty graphics payload decompression, bounded at the call site | `flate2` |
| GPU API and device management | `wgpu` |
| Window creation and event loop | `winit` |
| Clipboard transport | `arboard` |
| Unicode character-width tables | `unicode-width` |
| Unicode bidi paragraph level resolution (UAX #9), over generated Unicode 17.0.0 class, bracket, and mirroring tables | `unicode-bidi` |
| SVG-in-OpenType color glyph rasterization, with every default feature off | `resvg` |

## Graphics Architecture

Kitty graphics protocol and Sixel both land on OdyTTY-owned APC/DCS plumbing.
Because OdyTTY owns its parser, APC strings (Kitty) and DCS hook/put/unhook
sequences (Sixel) surface to the terminal core as first-class events. No
external parser dependency is needed.

**ImageStore** (`src/graphics/store.rs`). A bounded LRU store for decoded
RGBA8 images keyed by OdyTTY-internal ids. Default limits: 64 MiB decoded
bytes and 1024 images. Insertions evict least-recently-used records until the
new image fits.

The store is renderer-independent - decoded pixel data lives in
CPU memory until the GPU image layer uploads it.

**Placement scene** (`src/graphics/placement.rs`). Cell-anchored placement
records associating a stored image with a terminal grid position, source
rectangle, display cell dimensions, anchor pixel offset, z-index, and
generation counter. Placements scroll with terminal content and project into
the scrollback viewport. Primary and alternate screens maintain independent
placement scenes; alternate-screen entry does not disturb primary placements.

**Render order** (canonical, implemented in `src/native/gpu/frame.rs`):

1. Cell background quads (all cells)

2. Negative-z image placements (`z < 0`) - appear behind text

3. Glyph, decoration, cursor, and overlay quads

4. Non-negative-z image placements (`z ≥ 0`) - appear in front of text

This is the order specified by the Kitty graphics protocol. Placements with
equal z-index keep transmission order within each draw segment. The text
pipeline is re-bound between the two image segments so the render pass is
always in a defined state when switching between image and cell geometry.

**Multi-pane graphics.** Inline graphics composite into the per-pane render
path: each pane collects its own visible placements (namespaced by session so
two panes' independent image id spaces never collide) and draws them relative to
the pane's origin, clipped by a per-pane scissor rect that bounds both axes so a
placement cannot bleed across a vertical or horizontal divider into a neighbour.
The single-pane texture cache belongs to one session at a time: when a
different session renders through it (a tab switch, or a split collapsing to
one pane) the resident textures are released and that session's images upload
fresh, so equal image ids in two sessions never share a texture. A session
restored from a snapshot continues its image id and generation counters rather
than restarting them.
Text, cursor, selection focus, search highlighting, dividers, resize, smooth
scroll, and Kitty/Sixel images all work in splits.

**Kitty graphics protocol.** Actions `a=t` (transmit), `a=T` (transmit and
display), `a=p` (display existing by id), `a=d` (delete), `a=q` (query), `a=f`
(frame transmission), `a=a` (animation control), and `a=c` (frame composition)
are supported. Formats `f=24` (raw RGB), `f=32` (raw RGBA), and `f=100` (PNG
image) are supported. Transports `t=d` (direct), `t=f` (file), and `t=t`
(temp file) and `t=s` (POSIX shared memory on Unix) share an explicit named-
transport gate. Direct and chunked transfers are always available; named
transports default off and are rejected before host I/O unless
`kitty_named_transports` enables them. Once enabled, file paths remain limited
to approved temporary roots, Unix opens no-follow regular-file handles without
blocking on FIFOs, `t=t` requires its protocol marker before deletion, and
`t=s` unlinks only after validation succeeds and only where an object number
proves the name still binds the object read. POSIX shared memory is unsupported
on Windows. File transports carry the fuller security rationale in
[`docs/graphics.md`](docs/graphics.md). Chunked transfer (`m=1`/`m=0`) is supported under a 96 MiB
encoded-payload cap.

Placement ids,
z-index, source-rectangle crop, cell-box scaling, and anchor pixel offset are
all wired through. `ED 2` keeps placements wholly in scrollback while removing
those reaching the active screen; `ED 3` also removes active history placements.
Stored image data and inactive-screen placements survive both erase modes.
Unicode placeholder rendering (`U=1`) creates virtual
placements resolved from placeholder cells. Animation frames share the decoded
image quota, only visible placements advance, and a still session schedules no
animation wake. Animation commands address an image by either `i=` image id or
`I=` image number, resolving a number to the newest image carrying it; naming
both in one command is rejected. Payloads may be zlib-compressed (`o=z`) in any
format, on any transport, with inflation bounded by the image store's
decoded-byte budget and truncated streams refused. Display (`a=p`) and delete
(`d=n`/`d=N`) commands also accept `I=`, through the same newest-image lookup,
acting on that one image only. Retransmitting
under an `i=` id that is already stored replaces the image and deletes all of
its placements, real and virtual, as the protocol requires; a retransmission
that fails validation leaves the old image in place.

**Sixel.** The complete DCS `q` data language is supported: raster attributes,
RGB and HLS color introducers, repeat introducer, VT340 16-color default
palette, transparent background (`P2=1`). DECSDM (private mode 80) controls
cursor-after-sixel behavior: reset (default) moves cursor to the row below the
image; set keeps the cursor in place. Hard caps: 10,000 × 10,000 pixels and
16,777,216 total pixels (64 MiB of RGBA, the image store's decoded bound).

**iTerm2 protocol.** `OSC 1337 ; File=` displays bounded PNG, JPEG, and WebP
payloads through the shared image layer. `inline=0` download requests are never
honored, and animated containers decode as one still frame.

See [`docs/graphics.md`](docs/graphics.md) for user-facing protocol detail, security rationale, and
examples.

## Configuration Architecture

Settings follow a three-level precedence chain, lowest to highest:

1. **Built-in defaults** - compiled-in values for every setting.

2. **Config file** - on Unix, `$XDG_CONFIG_HOME/odytty/odytty.conf` (falling
   back to `~/.config/odytty/odytty.conf`); on Windows, `%APPDATA%\odytty\odytty.conf`.
   The same resolved path is used for live reload, in-app writeback, theme files,
   and the first-run marker, so persistence works identically on every platform.
   A missing or unreadable file is silently skipped; malformed lines and unknown
   keys warn to stderr and are skipped.

3. **Environment variables** (`ODYTTY_*`) - always win over both defaults and
   the config file.

The config format is a dependency-free `key = value` text file with `#`
comments, mirroring every runtime knob. See [`docs/runtime-knobs.md`](docs/runtime-knobs.md) for the
full key reference and `docs/odytty.conf.example` for an annotated example.

The accepted forward precedence and ownership decisions for named profiles,
command ranges, notifications, quick-terminal ownership, automation, file
drop, window movement, Unicode, and Windows session hosting are recorded in
[`docs/v0.13.0-foundation.md`](docs/v0.13.0-foundation.md). That record is a
design contract, not a claim that the later-release features already ship.

**In-app writeback.** The settings panel is a presentation-only overlay until
the user explicitly saves. `Ctrl+S` writes only changed rows back to the
resolved config file, preserving comments, blank lines, key order, and
unknown/future keys. The selected Settings row names its startup environment
variable ahead of the help text when that variable is present. Save still
writes the edited config value; the startup variable wins when the saved file
is reloaded. Removing the variable allows the saved value to take effect on
next launch. Only variable names appear in this notice, never their values.
This behavior applies on Linux Wayland, Linux X11, macOS, and Windows.
Missing changed keys are appended under an OdyTTY settings
section. Saves use a same-directory temporary file followed by rename; OdyTTY
does not truncate the config file in place. Config writeback follows up to 40
symlinks, including a missing final target; unresolved or cyclic chains and
link-read errors fail before replacing a link. This resolver is shared on
Linux, macOS, and Windows; symlink fixtures exercise Unix. The keybinding
editor preserves accepted overrides, active chord capture, conflict
confirmation, and the unsaved-close prompt during configuration reload.
Discard restores the newly loaded bindings and other settings. Conflict and
close questions stay visible with their controls; reload feedback appears
separately. Theme text-entry
instructions also remain visible during reload. When a role row fits, the edited
color and input buffer remain visible as feedback changes the role-list height.
Numeric keyboard steps and pointer
buttons share the catalog step grid. Background visibility rejects invalid or
out-of-range input before converting it to cell opacity. Image selection and
its dependent treatment and opacity changes are applied together. Selecting
no image does not change the treatment or opacity. Disabled images and
automatic wallpaper readability retain explicit tokens through later edits.

**Live reload.** The native app polls the resolved config path at a one-second
cadence from the existing event-loop wake path, without a watcher thread or
`inotify` dependency. When the file changes, new settings are applied
immediately. Pending in-app settings edits and open text edits survive a reload;
pending values take precedence in the editor when the same key changes in the
file. Unedited keys adopt the new configuration. Unsaved theme-builder drafts
also survive, with Cancel restoring the newly loaded theme. Env-pinned keys are preserved: any setting that was supplied via
`ODYTTY_*` at startup is held at that value for the session lifetime; live
reload cannot override it.

All settings in [`docs/runtime-knobs.md`](docs/runtime-knobs.md) except `native_autoclose_ms`,
`quick_terminal` and the `quick_terminal_*` keys are live-reloadable when their
environment variable was not set at startup. Font path, family, size, weight, line height, subpixel, synthetic style, stem
darkening, symbol fallback, and geometric box-drawing changes rebuild or
re-rasterize the glyph atlas as needed, recompute cell metrics when those
metrics change, and push PTY `TIOCSWINSZ` through the same path used for HiDPI
scale changes. Presentation-only knobs apply on the next frame/event.
`window_decorations` is immediate on Wayland and best-effort on X11.

A bad
rewrite is a no-op; a deleted config file keeps the current settings; reload
never panics.

**Startup-only settings.** `native_autoclose_ms` is not reloadable. Changing a
lifecycle smoke timer mid-session would make manual and automated test behavior
ambiguous. `quick_terminal` and the `quick_terminal_*` keys apply at the next
launch.

**CLI introspection.** Startup flags (`src/cli.rs`) print information and exit
without opening a window: `--list-themes` prints built-in themes,
`--list-fonts` inventories discoverable system font files, and `--show-config`
prints the current stable effective-config dump. [`docs/runtime-knobs.md`](docs/runtime-knobs.md) remains
the full settings authority.

**Launch-scoped CLI controls.** `--app-id` and `--class` are equivalent Linux
window-identity options and accept both space and equals forms. Their value
becomes the Wayland `app_id` and the class half of X11 `WM_CLASS`; the X11
instance remains `odytty`. Without either option, the packaged
`io.unfinished_works.odytty` identity is unchanged. The override does not
rename the desktop entry, icon, or `StartupWMClass`.

`--hold`, `--hold=true`, and `--hold=false` control the initial local session
only and default to `false`. A held command writes its numeric exit status, or
an explicit unknown/possible-signal result, into the pane after EOF. The next
non-release key event closes that pane through the ordinary shell-exit policy;
later sessions do not inherit hold, and dropped-remote reconnect handling takes
precedence.

**Settings search.** Typing `/` while the in-app settings panel is open
filters the displayed roster by name, config key, description, or group label.
`Esc` once clears the filter; a second `Esc` closes the panel. Left and Right do not apply settings while searching. Theme-picker
search is a separate future slice.

**First-run onboarding.** On first launch - detected by the absence of a
config file, or overridden with `ODYTTY_ONBOARDING=1` - OdyTTY shows a
welcome overlay with the core keyboard shortcuts before the shell starts. All
shortcut labels are read live from the active bindings at display time, so the
card reflects any prior customization correctly. The overlay is dismissed with
`Enter`, `Esc`, or `Space`. First-run state is stored as the config file's
existence - there is no separate flag file, no telemetry, and no account
requirement; the first-run state is therefore controlled entirely by a plain
local file the user owns. The question about update checks follows the welcome
card, or opens at the first ordinary launch after an upgrade. It is asked once:
its marker is saved in the state directory before it opens. It is not asked when
the marker cannot be saved or the state cannot be read, when
`update_checks_enabled` is already written in the config file or set in the
environment, when OdyTTY was started to run a command or attach to a session, in
a later window or process, or once something has been typed at the prompt. A
saved default launch profile that runs a command does not prevent it; `-e` and a
`--profile` that runs a command do. No answer is selected when it opens and the
first selection is No thanks. Typing or pasting clears the selection, and then
only Esc, which means No thanks, and the mouse work until one second passes
without a key press. A click outside the card does nothing.

## Interaction Architecture

### OSC 8 Hyperlinks

OSC 8 (`ESC ] 8 ; params ; uri ST`) interns each unique `(uri, osc-id)` pair
into a compact `HyperlinkTable` in the terminal core, assigning it a stable
`LinkId` (`NonZeroU32`). Every printed cell records the active `LinkId` (or
none); no URI string is stored per cell. URI payloads are capped at 2083 bytes;
longer URIs are silently dropped so a hostile process cannot grow the table
with arbitrarily large strings.

The native layer tracks the hovered `LinkId` from cursor position. On hover,
all visible cells sharing that id have their underline attribute set in the
render snapshot - no change to the terminal model state. On explicit Ctrl+click
on Linux/Windows or Cmd+click on macOS, the native app calls the platform
default opener after verifying its scheme against an allowlist (`http`, `https`, `mailto`, and `file` only for a local
authority: an empty host or `localhost`, never a backslash or UNC shape). Mouse reporting does
not add a Shift requirement. On macOS, a terminal-originated local file needs
a fresh confirmation showing its decoded effective path before the default
opener runs. Enter and Escape cancel; Open becomes available after the entire
escaped destination has been viewed. An unverified relative cwd is refused.
Explicit editor and application choices and inline image viewing retain their
existing paths. No shell interpolation occurs.

Links are never followed automatically; the allowlist check and platform-opener
call only happen on deliberate user action.

### OSC 52 Clipboard

OSC 52 clipboard writes (`ESC ] 52 ; selector ; base64 ST`) decode bounded
UTF-8 text in the terminal core and surface a native clipboard request through
an explicit queue. Selectors `c` and `p` target the regular clipboard and
PRIMARY selection; an empty selector defaults to the regular clipboard. Decoded
payloads are capped at 64 KiB and invalid base64 or non-UTF-8 payloads are
dropped without grid leakage or a host reply.
The shared Kitty, iTerm2, and OSC 52 base64 decoder bounds its initial reserve
and each append by the decoded limit. Valid padded and unpadded tails remain
accepted; lone trailing sextets, nonzero unused bits, and mismatched padding
are rejected on Linux Wayland, Linux X11, macOS, and Windows.

Writes use the `osc52_write` policy (`ask` by default; `on` or `off` available)
at the native authority boundary. Every permitted write must originate from the
active PTY while an OS-focused window has been observed; unknown or lost focus
fails closed. The default `ask` path requests consent, stores that consent only
for the lifetime of the emitting PTY session, and rechecks authority when the
response is accepted. `on` is a compatibility opt-in that permits writes without
a prompt and emits only a bounded, content-free notice. Linux PRIMARY remains a
separate target; macOS and Windows have no PRIMARY surface.

The consent prompt retains each consumed physical key until its release, even
when the request is canceled or the active session changes. Repeats cannot
approve or deny a request; consent requires a fresh press. Tracking is capped
at 256 distinct held keys. Overflow consumes all input until an OS focus
boundary settles that exceptional state. Regular held keys retain ownership
across focus cancellation until release.

OSC 52 reads (`... ; ? ST`) are disabled by default because replying with
clipboard contents lets a remote program exfiltrate local data. With the
default `osc52_read = off`, the core queues no request and sends no reply.

Only an explicit `osc52_read = on` / `ODYTTY_OSC52_READ=on` opt-in lets native
clipboard reads produce an OSC 52 reply. The reply is bounded by the same
64 KiB `OSC52_CLIPBOARD_MAX_BYTES` limit that caps inbound OSC 52 writes:
clipboard text over the limit is refused whole, with no reply sent (a
truncated reply would hand the requester corrupted contents), and a failure
notice names the size.

About diagnostics copy reports success only after the clipboard write succeeds;
a rejected write shows a failure message in the same panel.

### Private State And Diagnostic Files

Unix persistent state and diagnostic writers validate their final OdyTTY-owned
leaf through no-follow handles: it must be a directory owned by the effective
UID and is kept at mode `0700`. Known sensitive files must be owned regular
files at mode `0600`; unexpected types, symlinks, foreign ownership, and write
failures leave the corresponding disk sink unavailable rather than being
followed or repaired. Atomic JSON uses a fresh private sibling, synchronization,
and rename. Layout permissions are repaired only for the file being loaded,
saved or deleted, never by scanning sibling files or an arbitrary recursive
tree. macOS mode repairs preserve inherited ACL entries;
Windows retains its inherited-ACL behavior.

### Dynamic Colors

OdyTTY supports xterm-style runtime color controls: OSC 10/11/12 set and query
default foreground, background, and cursor colors; OSC 4 sets and queries
palette entries; OSC 104/110/111/112 reset palette/default overrides. Runtime
colors live in terminal state and are included in render snapshots. The active
theme remains the base presentation; resets return to that theme rather than
rewriting the theme itself.

### DEC G0/G1 Character Sets

`ESC (` and `ESC )` designate the G0 and G1 sets, while SO and SI select which
set supplies GL characters. ASCII and DEC Special Graphics are modeled, so
terminfo and ncurses ACS output becomes real box-drawing glyphs. Reset restores
ASCII in both slots with G0 selected; save/restore and session snapshots retain
the designation and shift state.

### Kitty Keyboard Protocol

#### Track Negotiated Flags

OdyTTY implements the Kitty keyboard protocol as a progressive enhancement on
top of its existing DEC/xterm key encoder. The terminal core tracks active
keyboard protocol flags per screen buffer: `CSI > flags u` pushes the current
flags and applies a new set, `CSI < n u` pops saved states, `CSI = flags ;
mode u` sets/adds/removes flags, and `CSI ? u` replies with `CSI ? flags u` on
the host-output path.

The stack is bounded at 16 entries with oldest-entry
eviction, and `RIS`/`DECSTR` reset it. Primary and alternate screen maintain
separate Kitty keyboard flag stacks so full-screen TUIs cannot leak negotiated
keyboard behavior back to the shell prompt.

#### Encode Native Input

The native layer still resolves terminal-local key bindings before encoding a
key for the PTY. With no Kitty flags active, OdyTTY emits the exact legacy
bytes. With disambiguation active, ambiguous control/Alt text and named keys
use CSI-u forms with the Kitty `+1` modifier encoding; report-all uses the same
encoder for ordinary text and recovery keys. Event-type reporting uses the
modifier subfield for repeat (`:2`) and release (`:3`) events, with release
bytes emitted only when negotiated.

Alternate-key reporting adds shifted and
base-layout key-code subfields for character CSI-u events. The native keyboard
reports the key by what it produces unshifted on the active layout, and gives
the base-layout field from the physical key (what a standard US layout has in
that position, omitted when it equals the produced character or the position
has no US key); composed text with no single key behind it carries no
alternate fields. Keys synthesized without layout data (alternate scroll,
click-to-position) fold shifted punctuation back to its US-layout key only
while Shift is held, and a punctuation character that arrives without Shift
keeps its own key code and carries no alternate fields. Associated-text reporting appends printable
generated text code points as the third CSI-u parameter when combined with
report-all.

### ConPTY Win32 Input Mode

On Windows, DEC private mode 9001 switches native input to complete Win32
`KEY_EVENT_RECORD` values, including key-up state, virtual-key and scan codes,
Unicode text, modifier flags, and repeat counts. Key-down and repeat records
carry the text the platform produced (one record per UTF-16 unit), so an
uncombinable dead key sends its accent as well as the letter; key-up and Ctrl
chords stay one record. Application-requested Win32
input takes precedence over Kitty and modifyOtherKeys encoding while active,
which preserves inputs such as `Ctrl+Backspace` and `Shift+Enter` for console
applications. The mode has no user setting and is inert on Unix.

On Unix front ends, named editing keys and compositor-translated control-text
forms normalize to the same logical key before shortcut and protocol selection.
This keeps Backspace, Tab, Shift+Tab, Enter, Escape, and forward Delete stable
across Wayland/X11 delivery shapes while preserving a distinct
`Ctrl+Backspace` at an enhanced shell prompt. Other valid control-modified
character events continue to the PTY instead of disappearing.

### Grapheme Cluster Mode (DEC Private Mode 2027)

Terminal Unicode Core mode 2027 asks for cell ownership that follows extended
grapheme clusters. Ownership always does so here, under the declared profile in
Combining Marks, so the mode is permanently set: `DECRQM` (`CSI ? 2027 $ p`)
replies `CSI ? 2027 ; 3 $ y`, `DECSET ?2027h` and `DECRST ?2027l` are accepted
and change nothing, and `RIS` and `DECSTR` leave the report at 3. The draft
defines a reset mode as undefined behavior and asks only that the report be
accurate. Profile points where owners differ from Unicode clusters (declared
under UAX #29 conformance clause C1-2): controls end an owner; emoji sequences
keep their own ownership, so a ZWJ join that is not a recommended (RGI)
sequence keeps separate owners and VS15 does not demote; the tuned script
groups keep their width units, which can join scalars across a cluster
boundary, as the generalized virama link does; zero-width scalars attach to the
open owner; an owner never exceeds two cells or seventeen scalars.

### Synchronized Output (DEC Private Mode 2026)

#### Track The Core Mode

DEC private mode 2026 (`DECSET ?2026h` / `DECRST ?2026l`) is tracked as a
boolean field on the terminal screen; `RIS` and `DECSTR` both reset it to off.
`DECRQM` (`CSI ? 2026 $ p`) reports the current mode status through the normal
mode-query path in `src/core/screen/ops.rs`.

#### Hold Native Presentation

The native layer owns the presentation-hold policy. `SynchronizedOutputHold`
(`src/native/app/`) monitors the core mode flag and, while it is set, defers
GPU content uploads - the terminal model continues to advance and process PTY
bytes without interruption, but grid snapshots are not uploaded or rendered.
After `SYNCHRONIZED_OUTPUT_TIMEOUT` (150 ms in `src/native/app/mod.rs`), the hold
is released unconditionally and will not re-engage until the application resets
the mode and sets it again. The timeout deadline is registered with the event
loop so the release fires promptly at the deadline without additional polling.

A crashed application that never sends the DECRST therefore cannot freeze the
display for longer than 150 ms. Cursor blink remains live during the hold: the
hold path calls `update_held_cursor_frame`, which re-renders the cursor blink
delta against the last presented snapshot without touching grid content.

In a split tab each visible pane holds on its own. A pane inside a batch
presents its previous frame (cells, labels, status-gutter bars, display map,
and image placements) while the other panes keep updating, and each pane's
150 ms release deadline is registered with the event loop. A pane that has no
frame from the immediately preceding split render at its current size draws
live. A held split pane keeps its cursor as last presented; the blink and
cursor effects resume when its hold ends. The previous frame includes the
decorations drawn into it (focus treatment, selection, search highlights), so
a focus, selection or palette change made while a pane is held shows on that
pane when its hold ends, at most 150 ms later.

### Semantic Prompt Marking (OSC 133)

#### Parse Prompt Phases

OSC 133 (`ESC ] 133 ; <letter> [; k=v ...] ST`) marks four shell phases:

| Mark | Meaning |
| --- | --- |
| `A` | Prompt start |
| `B` | Prompt end and command-input start |
| `C` | Command-output start |
| `D[;exit]` | Command end with an optional exit status |

The parser uses the same `dispatch_osc` seam as OSC 7, 8, and 52.
`src/core/prompt_marks.rs` owns `PromptKind` and the `handle_osc133` setters.

Auxiliary `k=v` fields are accepted and ignored. The `D` status is parsed
digits-only into `Option<i32>`; absent, non-numeric, or overflowing values
become `None`, while malformed payloads are consumed without a reply. The
letter must be the whole first field: `AX`, `CX`, or `DX` is not a mark and
changes no prompt, click-to-position, or edit-region state.

#### Inject Shell Hooks

The supported way to enable marks for local shells is `shell_integration = on`.
The setting is on by default. Set it to `off` to stop injecting hooks into new
shells. For a one-off Bash hook, run:

```console
odytty shell-integration bash
```

Substitute `zsh` or `fish` for another supported Unix shell. When enabled, new
local default-shell spawns receive wrapper hooks that source the user's normal
config first, then emit the same OSC 133 A/B/C/D marks. On Windows, a
`powershell`/`pwsh` default-shell spawn is injected with a PowerShell profile via
`-NoExit -Command`: a wrapped `prompt` emits `D` (carrying `$LASTEXITCODE`), `A`,
the user's original prompt, then `B`, while a PSReadLine Enter hook emits `C`.

The Windows snippet builds its ESC/BEL bytes from `[char]27`/`[char]7` for
Windows PowerShell 5.1 compatibility and guards against double-wrapping with a
set-once `ODYTTY_SHELL_INTEGRATION` export. `cmd.exe` has no equivalent OSC 133
hook surface and is deliberately unsupported; unknown shells degrade to normal
startup. Manual snippets remain useful for SSH and login-shell setups.

The Bash wrapper is also compatible with Bash 3.2. Bash 4.4+ removes the
prompt-only Kitty disambiguation flag through `PS0` after readline accepts a
command; older Bash uses a prompt-guarded first-real-command DEBUG boundary.
Both paths remove the flag before child execution and retain existing scalar or
array-valued `PROMPT_COMMAND` hooks. Existing DEBUG traps run in the
DEBUG context with the incoming command status and last argument (`$_`)
preserved. Integration also preserves `$_` when no DEBUG hook existed. The
shared Bash wrapper gives local spawns and SSH bootstrap the same hook chaining.
Windows local PowerShell integration is unchanged.

Unix zsh injection writes `.zshenv`, `.zprofile`, `.zlogin`, and `.zlogout`
wrappers alongside `.zshrc` before changing the spawn environment. The first
two forward while `ZDOTDIR` names the wrapper directory. After `.zshrc`
restores the user directory, normal `.zlogin` and `.zlogout` reads use that
directory directly. The additional login/logout wrapper files remain present.
Changes to `ZDOTDIR` in user startup files are carried into later files; the
user's directory is restored before sourcing `.zshrc` and remains restored
for the interactive session. Unset and explicitly empty directory states
remain distinct. With no inherited `ZDOTDIR`, the user's directory is the
child's `HOME`, including a profile's `HOME` override. A failed wrapper write
leaves the spawn command unchanged.
Fish prepends its integration data directory to explicit `XDG_DATA_DIRS`, or
to `/usr/local/share:/usr/share` when that variable is unset or empty.
These Unix startup paths do not change Windows PowerShell injection.

#### Store Logical-Line Marks

Marks are **logical-line-anchored**: a mark is stored as `Option<PromptKind>`
on the cursor's logical line (carried on the first physical row), so it survives
scroll-out into scrollback and width-changing reflow. `RIS`, `ED 2/3`, `EL 2`,
resize, and alternate-screen transitions clear or re-anchor marks as the rows
they sit on change. A read-only poll API (`prompt_mark_at`,
`take_prompt_marks_changed`) exposes the marks; the change flag is conservative
(fires on any stamp, clear, or reposition).

#### Consume Marks Without Changing Rendering

The core mark model stays render-neutral: `prompt_mark` is never read by the
render path and is deliberately absent from `Snapshot`, so the plain renderer is
byte-identical with or without OSC 133 in the stream. The command-aware UX that
consumes these marks reads them through the poll API instead. Jump-to-prompt is
wired - `Ctrl+Shift+Up` / `Ctrl+Shift+Down` (and the matching command-palette
actions) move the viewport between prompt marks - and a `command_status_gutter`
setting, on by default, marks command success/failure in every visible pane.
Each gutter uses that pane's prompt marks, viewport, origin, and clip rectangle.

Complete ordered A/C/D boundaries now mint an opaque command-range handle bound
to the terminal's current render generation. Select Command Output, Select
Command With Prompt, both copy variants, Search Command Output, previous/next
failed-command navigation, and Export Command Output resolve that handle against
the live grid before acting. Missing, duplicated, partial, evicted, reset,
alternate-screen, or otherwise stale boundaries make the action unavailable;
OdyTTY never infers a command from visible text. The range remains metadata over
the existing grid and scrollback rather than a second block-document model.
When `C`, an offset-bearing `D`, and optionally the following `A` share one
soft-wrapped logical line, a composite mark preserves the explicit output start,
end offset, exit status, and next-prompt boundary. A zero-offset `C`/`D`
collision still represents no addressable output and fails closed.

Export opens an explicit native save dialog and then re-resolves the range. Only
the canonical visible cell-text projection is written: terminal controls, OSC
metadata, hyperlink targets, inline-image data, and working-directory metadata
do not cross the boundary. The output is capped at 32 MiB, written through an
exclusive owner-private sibling temporary file, and atomically replaced after
the selected destination is revalidated. Cancellation and any validation,
range, or write failure leave no partial export.

#### Gate Prompt-Aware Editing

Two features consume the
input boundary (`B` mark): selecting prompt text and pressing Delete/Backspace
deletes only the selected editable input through shell-edit bytes, and (with the
`sh_click` setting, on by default) clicking in the typed command line repositions
the shell cursor to the nearest character boundary (a click in a glyph's right
half lands the caret after it, the left half before it) - including across
soft-wrapped lines. Both require shell integration, because OdyTTY must know the prompt
boundary before it can safely edit or position within shell input - it never
guesses with a no-OSC heuristic that could corrupt the command line. When the
boundary is unknown (integration off, or no prompt mark yet), a selection-delete
does **not** send blind edit bytes: it clears the stale visual selection and
raises a hint pointing at shell integration, so the UX is honest about why the
action did not run. Click-to-position additionally requires the shell snippet to
advertise `click_events=1` on its `A` mark - the bundled bash/zsh/fish and
PowerShell snippets all do, so the capability is live out of the box with shell
integration on.

These are deliberately fail-safe: no boundary means no prompt-aware
deletion, no advertised click support means no click-to-position, and stale local
state is cleared rather than acted on speculatively.

Recognized `OSC 133;P;odytty-edit` reports require exactly `len`, `cur`,
and at most one `nl` field. Newline offsets must increase strictly and be
less than `len`. Malformed reports invalidate editable geometry until a
valid report or a prompt boundary arrives, so selection-delete and
click-to-position send no edit bytes. Unknown signal names remain ignored.
This parser behavior is shared by Linux, macOS, and Windows.

### Cursor Keys & Paste Pass-Through

Cursor-key and paste handling is intentionally a thin pass-through, so the shell
line editor - not OdyTTY - owns multiline navigation within an editable command.
Unmodified arrows encode as CSI (`ESC[A`) in normal cursor-key mode and SS3
(`ESC O A`) under DECCKM application cursor mode; modified arrows use xterm-style
CSI-with-modifier encoding first, so e.g. Ctrl+Right stays CSI-with-modifier
regardless of cursor-key mode. Bare arrows are **not** bound in the flat global
keymap; they reach the PTY.

They are bound only as the pane-multiplexer prefix's
second key (default `Ctrl-B`, then an arrow, focuses the adjacent pane), and copy
mode or an open overlay consumes arrows only while explicitly active. Bracketed
paste is emitted as one write-queue transaction: `ESC[200~`, the sanitized
payload, and `ESC[201~`. Embedded end markers are stripped so a paste cannot
self-terminate early, and a bracketed paste whose complete framed payload
(start marker plus sanitized body plus end marker) exceeds
`MAX_BRACKETED_PASTE_BYTES` = 8 MiB is refused whole, before the payload is
encoded or copied. The limit equals the attach protocol's client input limit,
so one policy holds for local and attached sessions: an accepted paste always
fits one attached input frame. A refused or undelivered paste raises a
failure notice. Plain paste has no comparable whole-payload rejection and
remains deliberately chunked. Because
the correct cursor-key bytes and a single
paste envelope reach the PTY, Up/Down
navigation inside a pasted multiline buffer is owned by readline/zle/PSReadLine/
fish, which is working as designed rather than a terminal defect.

### Bell (BEL)

BEL (`0x07`) is split across the ownership boundary the same way clipboard and
prompt marks are. The terminal core (`src/core/screen/mod.rs`) does nothing
audible or visual: `dispatch_execute` sets a one-shot `bell_pending` latch, and
`Terminal::take_bell()` drains it edge-not-level (coalesced, cleared on read).
BEL never touches the grid or moves the cursor - a regression suite
(`src/core/tests/bell.rs`) pins that invariant.

The native layer decides presentation, gated by the `bell` setting
(`BellMode`): `off` (drain and ignore), `visual` (a brief full-viewport flash
that decays to transparent over 150 ms on an ease-out curve, painted as a single
`SolidQuad` overlay so the cells beneath stay at full opacity - the RV1
readability floor is preserved by construction), `urgent` (the **default** -
`Window::request_user_attention` when unfocused, no pixels change while focused,
so a foreground shell never flashes on tab-completion bells), or `all`. OdyTTY
has no audio backend, so there is no audible mode. The flash joins the existing
overlay-registry animation infrastructure: a `BellFlash { epoch }` render-cache
fragment and an `animation_deadline` contributor, both `Inert`/`None` on the off
and urgent-only paths so the default render path is byte-identical.

### Notifications, Progress, And Pane Monitors

The core recognizes only bounded OSC 9 notification requests, OSC 777
`notify;title;body`, and Windows Terminal-compatible OSC 9;4 progress states.
Notification payloads are capped at 1,024 wire bytes and the pending queue at
eight events. OSC 9;4 accepts clear, normal, error, indeterminate, and paused
states with determinate values restricted to `0..100`; malformed or unsupported
variants are ignored.

Output-derived state is a transient sidecar owned by the emitting pane. It does
not alter the grid, scrollback, snapshots, or restoration. Trusted app and OS
chrome use generic OdyTTY-owned wording rather than terminal-authored payloads.
Per-pane deduplication, per-pane and application rate limits, notice/progress
expiry, focus policy, and explicit dismissal bound spoofing and floods.

`notifications = off|in-app|attention|desktop` controls presentation and
defaults to `in-app`. Native delivery is on demand and never participates in
startup readiness. Linux uses the available freedesktop `notify-send` helper
on Wayland and X11, macOS uses an argv-separated `osascript` request, and
Windows uses a fixed Windows toast request. Adapter failure leaves in-app state
and is not reported as native delivery success.

The command palette provides one-shot command completion and pane activity,
30-second silence, BEL, process-finish, and explicit OSC 133 failure monitors,
plus a clear action. BEL presentation remains governed separately by `bell`.
Monitor notices preserve an unseen command-failure badge until viewing or
clearing the pane. No notification or monitor steals keyboard focus. The full protocol and
platform contract is in [`docs/notifications.md`](docs/notifications.md).

### Transient Window Feedback

Short-lived status feedback belongs to the native layer, never to the terminal
model. One reusable surface (`src/native/app/transient_hud.rs`) owns a single
message and a single expiry deadline, so every producer shares one timer and one
visual treatment instead of introducing its own.

The surface is deliberately static. It has no animation phase, which means
reduced-motion and plain rendering need no separate branch, and it contributes
no frame-paced wakeup - an idle terminal stays idle because the only scheduled
wake is the one expiry. A repeated gesture replaces the message and refreshes
that single deadline rather than stacking surfaces. Painting is suppressed while
a modal overlay or the rename field owns the frame, so a late chip can never
overwrite an authoritative surface. In a split tab the chip is centered over the
whole terminal content area rather than inside one pane.

Two producers ship. Effective `Ctrl`+wheel font-size changes show the resulting
size for 1.5 seconds. Interactive window resize shows the settled
`columns × rows` geometry for 750 ms, published only after the existing
debounce applies the final whole-cell geometry, so the feedback reports what the
PTY was actually resized to and adds no resize path of its own. The first
nonzero surface configure is suppressed so opening a window is silent, and a
minimize notification neither publishes nor consumes that suppression.

Unseen activity uses the terminal's existing per-tab latch. A background tab and
each workspace rail row carry a static theme-role dot, the rail row deriving its
state from the rollup of that workspace's tabs. This introduces no new escape
sequence, protocol, or activity heuristic; the marker coexists with the
remote-binding badge and clears only through the already-defined tab and
workspace viewing semantics.

### Scrollback Front Eviction

When history reaches its cap, new output advances a scrolled pane's offset
by the number of physical rows pushed, preserving the viewed text until it
is evicted. The view then pins at the oldest retained row. Live views remain
at the bottom. The saved search-return offset follows the same anchor, while
an open search retains its query and options. Search matches are discarded
and refreshed against the new row origin. A command-scoped search keeps its
revision guard and cannot widen after eviction. Whole-row front eviction
shifts surviving selection endpoints, drag anchors, hint matches and
copy-mode coordinates to the new origin. Lost selection endpoints cancel
that selection; a lost copy anchor clears its selection while retaining a
surviving caret. Hint labels and the typed prefix stay stable for retained
matches. Lost carets and hints with no surviving prefix candidates close
their modes. Hover and button hits are resolved afresh. A grid change,
complete clears, partial oversized-line cell truncation or an unprovable row
delta keeps the full coordinate-reset fallback. Copy extraction refuses a
range if another eviction occurred after reconciliation.

Alternate-screen frames preserve the primary push baseline and saved
search-return offset; returning to the primary screen does not count its
lifetime output again. Eviction does not reset visible-row fade state. Grid
reflow keeps its full layout reset. Front-eviction bookkeeping applies to
background panes too; below the cap, tab activation retains the existing offset
relative to the current bottom. These rules apply on Linux Wayland, Linux X11,
macOS and Windows, without changing PTY or ConPTY input transport.

### IME Composition

IME input is enabled at window creation (`Window::set_ime_allowed(true)`) so
`winit` delivers the four `Ime` events. `src/native/app/ime.rs` routes them:
`Enabled`/`Disabled` clear any stale pre-edit; `Preedit(text, _)` stores the
in-progress composition and positions the IME candidate area at the cursor
cell drawn on screen (in a split, the focused pane's cursor cell);
`Commit(text)` writes the finalized UTF-8 to the active PTY exactly like typed
`Character` input and clears the pre-edit. The pre-edit is rendered inline at the
cursor cell with a straight underline (an `ImePreedit` overlay fragment forces a
full repaint per composition keystroke); it is never sent to the shell until
commit. The preview lays the text out with the terminal's own cluster and width
rules, so combining marks, emoji sequences and script clusters occupy the same
cells they will after commit, and an owner that does not fit before the right
edge is left out whole; a composition longer than the remaining columns keeps
its first owners. Each redraw moves the candidate area to the cursor cell that
frame draws while composition text exists. A composition that ended on another
pane never commits into the active pane: its late commit is refused until a
key press, pointer press or window focus change, after which a commit without
a pre-edit (an emoji picker, an on-screen keyboard) is delivered. This makes CJK
input methods and compose-key/dead-key accents work.

With no composition in progress the pre-edit is empty and the render path is
unchanged.

## Internal regression measurement

The [internal measurement protocol](docs/internal-benchmark-protocol.md) keeps
headless model, snapshot, CPU geometry, bidi, script-shaping and local tooling
samples separate from comparative product benchmarks. Per-row thresholds are
frozen from a baseline noise pass before a candidate is measured. Missing
native GPU, launch and platform measurements remain explicit limitations.

## Scope

Release preparation validates that indexed versioned notes match the package
version and contain a publishable opening summary. Generated release descriptions
prepend that summary and the tagged notes link while preserving the download and
verification guide and automatically generated change list.

The first prototype foundation is complete, and the Stage 5 and Stage 6
sections in [`TODO.md`](TODO.md) record the state of file-based configuration
with live reload and of graphics protocols, wide glyphs, subpixel AA, and text
quality.

Version 0.10.0 completed its architecture, compatibility, correctness,
security, evidence, documentation, and release-convergence scope. Bounded
post-release checks completed on the shipped Linux, macOS, and Windows packages,
including a matched visual pass against comparable terminal emulators.

Version 0.11.0 closed the separately recorded external-review response scope:
documentation-accuracy corrections, Minisign release signing, COLR/CPAL v0 and
v1 color glyphs, shaping-run infrastructure with extended ligatures and Arabic
contextual joining, Kitty Unicode placeholders and animation, iTerm2 inline
images, instanced cell rendering, theme capture from live dynamic colors, and
a published preregistered W6 idle-resource comparison
([`docs/benchmark-results.md`](docs/benchmark-results.md)).

Version 0.12.0 completed the memory, measurement, provenance, and throughput
scope recorded in [`TODO.md`](TODO.md): attributed and substantially reduced resident
memory; denser scrollback storage; bounded font-fallback reconstruction; Kitty
compressed payload and image-number support; honest shaping boundaries;
protocol 1.5.4 W6 and software-endpoint results; GitHub OIDC artifact
provenance alongside Minisign; and verified Linux, Homebrew, Scoop, and source
distribution paths. W7 remains explicitly deferred at its recorded execution
cost rather than being represented as measured.

Version 0.12.1 is a narrow security patch. Unix SSH connection reuse delegates
its socket identity to OpenSSH's effective local host, remote host, port, and
remote user, preventing distinct endpoints from aliasing one ControlMaster.
The AUR publication workflow receives only its dedicated secret. The release
passed its three-platform CI, signed-manifest, provenance, and package-channel
gates, followed by bounded post-publish checks on macOS, Windows, and the Linux
channels. No fresh performance measurement is attributed to this patch.

Version 0.12.2 is a narrow terminal-compatibility patch. The platform-neutral
CSI dispatcher implements cursor-next-line (`CSI Ps E`) and cursor-preceding-
line (`CSI Ps F`) as CUD/CUU-style vertical movement followed by a return to
column zero. Omitted and zero counts mean one; movement respects the same
screen and DECSTBM bounds as CUD/CUU and clears pending wrap. This restores
in-place redraws for pacman's parallel-download interface on every platform
without a locale-specific CJK rule. Rendering, storage, GPU allocation, and
presentation timing remain unchanged, so v0.12.0 remains the applicable
performance evidence.

The tagged v0.12.2 release passed same-commit blocking Linux, macOS, and Windows
CI, artifact smoke tests, the locked dependency audit, Minisign checksum signing,
and GitHub provenance verification. Homebrew, Scoop, and AUR publication also
completed. These are automated release-path results; the original live pacman
workload has not yet been rerun against the published binary.

Version 0.13.0 adds safer paste, semantic command-output actions, and bounded
completion and progress awareness under the contracts in
[`docs/v0.13.0-foundation.md`](docs/v0.13.0-foundation.md). One shared policy
holds risky non-bracketed text behind a bounded escaped preview without
changing ordinary single-line or child-enabled bracketed paste. Durable OSC 133
ranges remain metadata over the existing grid and fail closed when boundaries
are absent or stale. Their actions select, copy, search, navigate explicit
failures, and export bounded visible plain text. OSC notification and progress
state is transient, rate-limited, pane-owned, and presented with OdyTTY-authored
chrome; it cannot type input, steal focus, or persist terminal-authored text.
Native notification delivery is attempted on demand and degrades to in-app
state when unavailable, so it adds no startup discovery to the default local
terminal path.

Tag `v0.13.0` identifies the release commit that passed exact-commit blocking
Linux, macOS, and Windows CI. The release workflow passed all seven artifact
producers and smoke tests, the locked dependency audit, Minisign checksum
signing, constrained GitHub provenance verification, and Scoop, Homebrew, and
AUR publication. Independent post-publish checks verified all 16 asset hashes,
seven byte-identical alias pairs, the checksum signature, Linux/macOS/Windows
artifact attestations, and a clean source-archive build. Native macOS and
Windows on-device runtime checks remain unperformed because maintainer hardware
was unavailable; automated evidence is not a substitute.

Version 0.14.0 adds named launch profiles, external palette following, and a
unified Session Navigator, and closes an external security review. Named
profiles use a versioned no-secret on-disk schema with deterministic precedence,
atomic storage, malformed-file recovery, and a Profile Manager exposing the
complete schema, while plain New Tab and New Workspace stay one-click on the
effective default profile and profile discovery never delays the first local
terminal. External palette following applies a complete local palette file
through the existing theme seam with fail-closed parsing and last-known-good
retention. The Session Navigator searches workspaces, tabs, panes, and
detachable sessions with a redacted opt-in preview. Rendering, terminal storage,
GPU allocation, and presentation timing are unchanged, so the v0.12.0
performance evidence carries forward. Tag `v0.14.0` identifies commit
`15a688844393225d50252af05b45a7ef7ae89351`. Blocking three-platform CI,
publication, signed checksums for all 17 assets, seven byte-identical alias
pairs, platform provenance, and Scoop/Homebrew/AUR propagation passed. Profile
and navigator acceptance and release-image testing are complete. The isolated
source-archive clean release build passed on Linux with Rust 1.97.1; this checks
source packaging, not the Rust 1.96 MSRV floor. Per-cell color-resolution
consolidation and scrollback-search rescan frequency remain deferred efficiency
work, not completed v0.14.0 changes.

Version 0.15.0 adds stable tab and workspace identities, same-process window
ownership and merge routing, quick-terminal settings and platform shortcut
backends, and an opt-in bounded structural-control endpoint with an explicit
local CLI. Device acceptance was performed on Linux, Windows, and macOS. Native
Wayland quick-terminal hide releases presentation objects after focus-loss
cleanup and recreates them on summon, retaining sessions and stable identities.
Placement remains compositor-controlled. The endpoint remains off by default
and binds after the first presented frame; live requests resolve through the
existing native window owners. Windows uses an owner-DACL local named pipe,
rejects remote clients at creation, and verifies client and server
process-token SIDs before protocol I/O. Pending Windows control-pipe I/O
cancellation is terminal to framing and does not retry after shutdown begins.
Windows CI passes; second-account and second-machine refusal are owner-DACL
guarantees not reproducible on the available hardware. Native path drops use
confirm-first shell-aware insertion only when an eligible local Unix launch
shell still owns the PTY foreground group, is its sole process, and has a
matching current executable. ConPTY provides no equivalent authority, so
Windows insertion is refused. On Wayland, winit emits no drop event, so a
companion non-owning `wl_data_device` on winit's display supplies one. It
requests the Copy action only. An answered request admits only an unambiguous
Copy; an unanswered request (Hyprland ignores destination `set_actions` and
never reports an action to the source) admits only a source that advertised
Copy; Move-only or absent source actions refuse with an actionable notice.
OdyTTY performs no file operation on any branch. The mechanism and residual are
stated in the [v0.15.0
contracts](docs/v0.15.0-foundation.md#drag-action-negotiation-and-the-hyprland-admission-rule).
A Wayland `text/uri-list` is one bounded collection: overflow refuses the whole
gesture; a later uri-list may start a fresh transaction. Per-file `DroppedFile`
on X11, macOS, and Windows has no OS transaction, so overflow stays refused
until cancel or focus-loss. The [v0.15.0 ownership and platform
contracts](docs/v0.15.0-foundation.md) record the exact implemented and
remaining boundaries.

Versions 0.15.5 through 0.16.1 are recorded in their notes under
[`docs/releases`](docs/releases/README.md). In short, v0.15.5 moved text font
reading to a maintained library and fixed two Wayland reliability problems;
v0.15.8 stopped an untouched macOS window from staying busy; v0.16.0 added
read-only panes, guarded broadcast input, macOS secure keyboard input, moving
tabs and panes between windows, stacked and floating layouts, scrollback export,
and an East Asian Ambiguous width preference; and v0.16.1 added AppImage update
information with no behavior change.

The project remains pre-1.0; any later milestone requires a separately recorded
scope rather than silently inheriting deferred work from a prior release.

### Parser And Protocols

- Owned platform PTY layer (Unix PTY and Windows ConPTY backends) and owned VT
  parser (clean-room from primary specs)

- File-based configuration with live reload; env always wins

- Broad escape-sequence compatibility (SGR including 256-color, truecolor
  semicolon and colon forms (`38:2::r:g:b`, `48:2::r:g:b`), alternate screen,
  mouse modes, wide characters, combining marks, and more)

### Graphics Protocols

- Kitty graphics protocol: `a=t/T/p/d/q`, `f=24/32/100`, `t=d/f/t/s`,
  chunked transfer, placement ids, z-index, source crop, cell scaling, pixel
  offset, delete specifiers

- Sixel graphics: full decoder, terminal integration, DECSDM, GPU image rendering

### Text And Rendering

Backspace in profile and connection form values, Settings value edits, and
Theme Builder save names removes the final terminal text owner. Retained marks,
emoji sequences, and bounded script clusters stay together. Settings retains
its first-Backspace prefill clearing. Theme Builder name typing remains ASCII
alphanumeric with hyphens and underscores; color and seed input remains ASCII
hex. A captured name can retain Unicode from the active theme until edited.

- HiDPI-correct text rasterization across scale factors

- Wide-glyph 2-cell atlas slots; bearing-aware glyph quad geometry

- Optional subpixel anti-aliasing and tunable text gamma/contrast

- Configurable font family and bold/italic style faces with synthetic fallback
  (double-strike bold, 12° shear italic) when real faces are absent

- Full text attribute rendering: bold, dim, italic, extended underline styles
  (`SGR 4:0`–`4:5`, straight/double/curly/dotted/dashed), underline color
  (`SGR 58`/`59`, colon and semicolon forms), strikethrough, inverse, hidden

### Input And Interaction

Bound navigation and scrolling shortcuts repeat while held. Shortcuts that
create, close, duplicate, toggle, launch an editor, copy, paste, select, export,
or clear input act once per press. Settings steppers, active search editing,
and overlay navigation retain their own repeat handling. Prefix pane commands
remain one command per prefix transaction.

- Scrollback search with match navigation and highlights

- Refined selection: double-click word, triple-click logical line (every
  soft-wrapped row of the line under the pointer, in or out of the viewport),
  drag-scroll, scrollback-aware anchors

- Clipboard hardening: atomic bracketed paste with an 8 MiB ceiling, chunked
  plain paste, PRIMARY selection, consent-gated OSC 52 write support, and
  default-deny OSC 52 read policy

- OSC 8 hyperlinks: hover underline, Ctrl+click on Linux/Windows or Cmd+click on
  macOS through the platform opener, scheme allowlist
  (`http`/`https`/`mailto`, and `file` only for a local authority), with a
  separate macOS confirmation for local files, never auto-opened from input

- Dynamic colors: OSC 10/11/12, OSC 4 palette entries, and reset/query support

- Right-edge scroll position indicator

- Configurable cursor shapes and blink policy (DECSCUSR + settings)

- Configurable terminal-local key bindings; `keybinds` / `ODYTTY_KEYBINDS`
  supports all bindable local, tab, palette, and pane actions. The in-app
  key-remap editor in the settings panel covers every bindable action (the full
  `BindableAction::ALL` set, currently 52)
  (select a row and press `Enter` to capture a new chord, `Backspace` resets to
  default, `R` resets all, conflict prompt on clash, writes to `odytty.conf` via
  the preservation-first writeback path). Wheel scrolling moves the list and
  highlight while browsing, and is inert during chord capture, conflict
  confirmation, and the unsaved-close prompt on Linux Wayland, Linux X11,
  macOS, and Windows. A global action never takes an
  unmodified typing key (a character, Space, Tab, Backspace, Enter, or Escape
  without Ctrl, Alt, or Super); the editor refuses it, the config skips it with
  a warning, and the live binding table ignores it. Other named keys, such as
  Delete, Home, End, and the arrows, stay bindable alone. See
  [`docs/keybindings.md`](docs/keybindings.md) for the full keyboard reference.

- Keyboard copy mode (`copy-mode` action, `Ctrl+Shift+Space` by default): a
  keyboard-driven scrollback selection mode. `h/j/k/l`, `w/b/e`, `0/^/$`,
  `gg/G` move the
  caret (a run of wide glyphs is one word); `v` and `V` start character and line
  selection; `y` / Enter yanks the selected text to the clipboard (with the caret
  still on the anchor, the one character under it); `Esc`/`q` cancel. Arrow keys, PageUp/Down,
  Home/End, and `Ctrl-u/d/b/f` paging are also bound. Terminal state is never
  modified while copy mode is active.

- Mouse reporting: tracking modes 9 (X10), 1000 (normal), 1002 (button-event),
  1003 (any-event), focus reporting (1004); encodings 1005 (UTF-8 coordinate
  extension), 1006 (SGR decimal), 1015 (urxvt decimal); legacy byte protocol
  as default. Only one tracking mode and one encoding mode are active at a time;
  `DECRST` clears back to the default. SGR-pixel encoding (mode 1016) is
  supported core-side: `DECSET`/`DECRST`/`DECRQM` are wired, and a
  pure pixel encoder emits `CSI < Cb ; Px ; Py M|m` from caller-owned 1-based
  pixel coordinates. The native pixel seam is closed end-to-end: when
  1016 is active the native mouse handler routes true 1-based physical pixel
  coordinates (floored from the winit cursor position, clamped to the grid
  pixel extent) to the core pixel encoder, while every other encoding keeps the
  cell path.

- Window title from OSC 0/2; DECSET 1004 focus reporting

- Synchronized output (DEC private mode 2026): presentation hold with 150 ms
  safety timeout; cursor blink live during hold

- Keyboard mode-awareness: DECCKM, keypad modes, modified named keys, Kitty
  keyboard protocol disambiguation, event-type, alternate-key, report-all, and
  associated-text flags

- Device status: `CSI 5 n` and `CSI 6 n` are answered. `CSI ? 6 n` with
  exactly one parameter and no sub-parameter is answered as `CSI ? row ; column R`
  for the single page, using the same origin and margins as the plain cursor
  report. Other private forms are ignored.

- Terminal capability queries: XTGETTCAP (conservative truth set: `TN`,
  `Co=256`, `RGB=1`, plus `odytty-font-family` and `odytty-font-size-px`;
  unknown names → xterm invalid response) and DECRQSS (live
  SGR including extended underlines + underline color, DECSCUSR `" q`, DECSCA
  `"q`, DECSTBM; unimplemented selectors → invalid per xterm)

- Rectangle operations: DECCRA (snapshot-copy, overlap-safe), DECFRA, DECERA,
  DECSERA; DECCARA/DECRARA attribute rectangle ops (bold, underline, blink,
  inverse; stream and exact extents via DECSACE); DECSCA character protection;
  DECSED/DECSEL selective erase; wide-pair edge sanitization

- Lazy scrollback re-wrap and resize fast paths

- Bounded scrollback (`scrollback_lines` / `ODYTTY_SCROLLBACK_LINES`, default
  10,000 logical lines): oldest history is evicted past the cap so a process
  streaming unbounded output cannot grow memory until the OS OOM-kills it. `0`
  means unbounded. A bounded store also keeps an aggregate cell budget of 1,024
  cells per allowed line on average (10,240,000 cells at the default), so
  history made of very long wrapped lines is evicted, oldest whole line first,
  before it can grow with line length; the newest line is never evicted by the
  budget and ordinary output never reaches it. A defensive per-line cell
  ceiling (1,048,576 cells) bounds the pathological no-terminator stream
  (`cat /dev/zero`); restoring a session snapshot whose history holds a line
  over that ceiling, counted in source cells (layout padding and the blank
  fill of a line's final row are not counted), is refused. A request for a few history rows (the rendered viewport,
  a row lookup, an export range) materializes only those rows of a long
  wrapped line, not the whole line. Live-reloadable; lowering the cap
  trims existing history immediately, and the cap applies to every session
  (including background tabs), not just the focused one.

- IRM (insert/replace mode, ANSI mode 4): `CSI 4 h` makes a printed glyph shift
  the cells at and right of the cursor toward the right edge instead of
  overwriting in place; `CSI 4 l` (the default) overwrites. Reset by RIS and
  DECSTR; DECRQM reports the live set/reset state. Required by line editors such
  as Apple's `pico`/`nano` that lean on IRM for incremental line redraw.

### Native UI And Workspaces

The Move to Workspace picker captures the destination's creation identity.
Accept follows that workspace after a rail reorder and ignores a destination
that closed while the picker was open, including when names are duplicated.

- East Asian Ambiguous width (v0.16.0): `ambiguous_width`
  (`ODYTTY_AMBIGUOUS_WIDTH`, profile `appearance.ambiguous_width`) is
  `narrow` (default, one column, the ordinary width table) or `wide` (two
  columns). A pane uses the profile that launched it; a missing profile
  value uses the global setting. Changing it reflows that pane's primary
  grid and scrollback in place. The PTY is not resized and the shell is not
  told. An active alternate screen is left for the application to repaint.
  Overlay chrome, the tab bar, the search status line, and the glyph atlas
  stay on the narrow table. IME pre-edit follows the pane's policy.
- Read-only panes (v0.16.0): a per-pane input-disabled flag, toggled from
  the command palette, the terminal context menu, or the unbound
  `toggle-read-only` action. One policy helper (`pane_accepts_input`) gates
  every user-input PTY write: keys (including Win32 and Kitty releases), IME,
  every paste source and its confirmation, remote image paste, file-drop
  text, pointer edits, and mouse reports. Focus reports, terminal replies,
  resize, copy, search, and scrollback stay available. The flag is persisted
  per leaf in the workspace shape. It is written only when set, and a missing
  or non-boolean value loads writable. A persistent `READ-ONLY` label is
  painted in the pane and is keyed into the frame cache. Refused input is
  checked before viewport/selection effects or clipboard access, including
  clipboard and primary-selection paste, prefix passthrough, clear-input
  actions, context-menu cut, click-to-position, and selected-input deletion.
- Secure keyboard input (v0.16.0): a process-wide macOS wish, off by default,
  toggled from the command palette or the settings row. A window created
  later adopts the wish already in force. There is no default
  chord and no password-prompt detection. The primitive is
  `EnableSecureEventInput` / `DisableSecureEventInput`, paired by a process
  counter, and it runs only while the wish is on and an OdyTTY window has
  keyboard focus. The enable runs for the first such window and the disable
  runs when the last hold is released, including focus leaving every window,
  the last window closing, and process exit. While it is enabled,
  keyboard-intercept tools (event taps such as text expanders, and some
  accessibility and automation tools) do not receive keystrokes. Hotkey and
  key-remapping apps that use those taps stop working too, including any
  shortcut they provide (for example a remapped quit or window chord),
  exactly as with Terminal.app's Secure Keyboard Entry. The app's own menu
  shortcuts are unaffected. Other apps
  still receive keys. A `SECURE INPUT` label on each holding window is keyed
  into the frame cache; a split, stacked, or floating tab has no frame cache,
  so the toggle marks a rebuild and the label is painted on the focused pane.
  Keys still go to the focused pane and to broadcast receivers. Windows and Linux do not offer the row or the palette action
  and do not simulate the mode; a config key is stored and ignored. A crash
  while the primitive is enabled can leave secure input reported as active,
  and those intercept tools blocked, until logout. Normal typing in other
  apps is unaffected.
- Moving tabs and panes between windows (v0.16.0): palette actions and
  right-click menu rows (the tab menu acts on the right-clicked tab, which the
  row makes active first; the terminal menu acts on the focused pane) move the
  active tab, or the focused pane as a new tab, to a new window or to a window
  chosen with the merge picker. Each menu row dispatches the palette row of the
  same name through the one palette handler, and is offered only when that
  palette row is. The arena transaction
  (`session::reparent`) preflights the destination, detaches the content
  with an exact restore point, attaches it as the destination's active tab,
  and restores the source on any refusal; sessions move as values with
  unchanged tokens, so pumps keep routing to the new owner. A moved tab keeps
  its identity; a moved pane's tab and a new window's workspace mint fresh
  identities from the destination's token range. The source settles
  window-scoped state that names a leaving pane (focus-out report, pending
  paste and image-paste confirmations, IME composition, context-menu command
  target, open overlay, drags) and the `--hold` state moves with the pane.
  A whole-window merge sends the same focus-out report for the source
  window's focused pane once it commits. The merge picker's answering digit
  or Escape, with its repeats and release, never reaches a terminal.
  The destination drops the moved panes' presentation caches, parks their
  timers, applies its presentation policy, and activates the tab. A new
  window is built around the content with no shell spawn and its surface is
  created before it joins the window list; on failure the content returns to
  its source. The menu refuses moving a window's only tab to a new window. An
  emptied source window is retired and hands its primary autosave role to
  the destination. The quick terminal never sends or receives. The window
  owner shares every window's attached host-session ids with its siblings so
  attach dedup spans the process. A horizontal-strip tab drag at least 16
  physical pixels beyond a surface edge shows a New window badge. Releasing
  there reparents that tab, including its panes, into a new window without
  spawning a shell. With release-time creation, Escape, source focus loss, or
  a dialog that opens mid-drag cancels, and a left press arriving while a tab or workspace drag is still
  recorded ends that drag uncommitted; returning inside keeps tab
  reorder. A lone tab can tear out and transfers the saved-layout role when
  its source closes; the menu's lone-tab refusal remains unchanged. Pane
  tear-out is unsupported, and workspace rail slot drags only reorder
  workspaces. On X11, Hyprland, macOS and Windows, the default-on
  `live_tab_drag` setting creates a provisional window while the pointer is
  held outside.
  The X11 preview uses override-redirect and the DND window type. While the
  button is held, the window manager does not tile, place, or focus it.
  Release retires the preview and creates an ordinary input-capable window
  through the existing tear-out transaction, retaining the same session, PTY
  and history. The new window requests the release position; floating window
  managers can honor it, while tiling window managers choose placement. X11
  and Xwayland use this path unconditionally: a former override-redirect
  preview is never converted into a managed client. If ordinary window
  creation fails, the tab returns to its source. A failed preview setup or
  move cancels safely. Debug logging records cancellation.
  Its grabbed tab follows the pointer with scale-aware offsets and monitor
  clamping. The source, including a sole-tab source, survives until release
  commits once. Escape, returning to the strip, source or destination close,
  suspension and failed creation roll the move back. Focus loss is classified
  after the event batch, with a 150 ms bound: a focused OdyTTY window keeps
  custody alive; no focused process window cancels. A release during a focus
  gap waits for classification. Cancellation requests source focus only while
  the process already holds focus. Ordinary input at either custody window
  cancels first and routes to the restored source.
  Returning to the strip resumes the held reorder gesture.
  During custody the source retains its last presented frame, including when
  its sole tab leaves an empty arena. Source maintenance and painting pause;
  session and PTY ownership stay unique in the preview. A provisional App
  disposed of outside the normal close route returns its sessions into a
  recovery slot. Cancellation waits while a removed App still owns them and
  restores them exactly once when it returns custody.
  Source resizing updates the return bounds without ending custody.
  Modifier-only events,
  synthetic presses and automation polling preserve the drag; real key
  presses and mutating automation commands cancel. Release requests focus
  only while OdyTTY holds process focus.
  Tab order, source active identity, split tree, terminal objects, PTYs,
  recorders and autosave ownership survive cancellation. Provisional painting
  cannot resize terminal grids or claim shape persistence. Setting it off
  keeps the release-time creation and global release-point placement.
  Hyprland follows the global logical cursor with a floating provisional
  window through bounded IPC, then tiles it on the release monitor/workspace.
  Follow effects use a unique surface-incarnation initial title. An IPC failure
  retires that preview and keeps its terminal in reversible custody until
  release-time replacement or cancellation, leaving no follow-created floating
  surface. Release destination is captured before queuing work; failed
  replacement creation restores the source. With live drag off, the existing
  release-time tiling path remains unchanged. The client is
  identified by its unique initial title and process id, never current focus.
  Visible special workspaces take precedence over the regular workspace;
  their selectors are capped at 128 UTF-8 bytes and reject IPC delimiters.
  Wayland with advertised xdg-toplevel-drag uses a seat-owned original button
  serial, source surface incarnation and tab token. The provisional toplevel
  attaches before its first buffer, using the destination strip origin and scale
  to preserve the grabbed tab offset. Target updates belong to the initiating
  seat, and only compositor drag completion commits custody. Raw pointer release
  and expected DnD focus changes do not commit or cancel it. Returning to the
  source strip restores reorder; leaving it during DnD reattaches a fresh
  provisional toplevel. The protocol supplies window
  placement, without client-side global monitor clamping. A missing or ambiguous
  original press, disabled setting, withdrawn capability or failed creation
  retains release-time fallback or restores the source. One unresolved protocol
  transaction blocks further live protocol drags until legal completion or
  display close; no timeout destroys an ongoing drag. At most 64 windows and
  4,096 published tab hit regions participate. Wayland without the protocol
  keeps release-time creation and compositor-chosen placement. Windows performs no child spawn
  for either transfer path and keeps ConPTY dimensions unchanged until commit.
  A refused surface creation restores the tab; unavailable Hyprland placement
  leaves the tab in its new window and shows a notice.
- Stacked and floating layouts (v0.16.0): a tab keeps its binary split tree
  as the single source of truth for which panes exist and their stable order,
  and carries an arrangement beside it: tiled (default; the only mode older
  layouts know), stacked, or floating. Stacked renders only the focused pane
  over the whole content rectangle (the render, resize, redraw, and hit-test
  paths treat it like zoom, but it persists across splits and closes); the
  other panes keep their sessions and tiled sizes. Floating stores one cell
  rectangle per pane plus the z-order (back to front); a rectangle is at least
  8 x 2 cells and is clamped inside the content grid at resolution time, so a
  smaller window never deletes a pane and the stored rectangle returns when the
  window grows. A pane with no stored rectangle (added while floating) takes a
  deterministic cascade slot. The focused pane is always painted on top and
  every focus change raises it; pane hit-tests scan paint order from the top;
  focus cycling stays in tree order so every pane is reachable. Switching mode
  never restarts a pane, and Tile restores the tiled geometry exactly because
  the tree was never discarded. Floating panes overlap, so the multi-pane
  vertex build cuts each pane's backgrounds, glyphs, colour glyphs, and
  overlays around the rectangles painted above it (the frame quads likewise);
  the inline-image layer cannot be cut, so a covered floating pane draws no
  images until it is uncovered. Pane padding insets a floating pane on every
  side. Geometry for resize comes from the same resolver as render
  (`Tab::pane_rects`). The keyboard arrange mode is an `ActiveModal` owned by
  the tab it was armed on (identity-keyed, cleared on any other tab becoming
  active, never persisted). Persistence adds an `arrangement` object to a tab
  only when it is not tiled (`mode` plus, for floating, `panes` by tree-order
  leaf index with optional `col`/`row`/`cols`/`rows`); a missing key, an unknown
  mode, a malformed pane entry, a partial rectangle, or a pane list that is not a
  permutation of the restored leaves yields tiled or an unplaced pane, never a
  partial rectangle. The structural fingerprint includes the mode, rectangles,
  and z-order. A moved pane joins the destination's active tab as a floating
  pane only when that tab is floating. Pointer drag of a floating frame is not
  implemented. In-window layouts need no compositor cooperation, so there is
  no Wayland-specific path.
- Broadcast input (v0.16.0): an explicit, process-wide set of receiver panes,
  held in memory only (never persisted, so quit, crash, and restore start
  empty). Panes join one at a time from the palette, the context menu, or the
  unbound `toggle-broadcast` action; splits, new tabs, restored panes, and
  opened layouts never join on their own. `stop-broadcast` (default
  `Ctrl+Shift+X`, dispatched above the overlay, search, and modal guards and
  never written to a PTY) empties the set. The PTY-encode tail of key
  handling, IME commits, and paste fan out through one helper to every
  receiver other than the focused pane, which keeps its own single write.
  Key bytes are encoded once for the focused pane's keyboard mode; Clear
  Input, prefix passthrough, palette text, file drops, and selected-input
  deletion stay on the focused pane.
  Receivers are gated by `pane_accepts_input`; a read-only focused pane
  originates nothing. Paste is encoded per receiver against its own
  bracketed-paste mode with the shared encoder. Any paste containing a line
  break opens the confirmation with receiver, hidden, and remote counts;
  Cancel sends nothing anywhere, and Escape is otherwise ordinary input. A
  change to the set in any window withdraws an open confirmation, or voids
  one accepted before the change was seen, with the notice `Broadcast
  receivers changed; paste not sent.` and nothing sent to any pane. A
  receiver whose write fails is dropped with a notice naming its title.
  Receivers in other windows are queued and delivered by the process window
  owner after each event; a receiver whose pane no window owns is dropped.
  Mouse reports, focus reports, resize, and click-to-position stay on the
  focused pane, and automation has no send-text action. The focused pane
  paints `BROADCAST n` (plus ` hidden m` / ` remote k`), or
  `BROADCAST this pane only` when it is the only receiver, and other visible
  receivers paint `RECV`; both are keyed into the frame cache.
- Scrollback export (v0.16.0): two palette actions, also rows of the terminal
  right-click menu, save the focused pane's
  scrollback plus screen as plain text or as sanitized, self-contained HTML.
  The document is built from cells only: logical lines with soft wraps joined,
  `[image]` for image anchors, and no separate cwd, host, title, or environment
  metadata. Terminal text is exported as shown, and permitted link targets are
  kept.
  Writing reuses the command-output save dialog adapter, request routing,
  32 MiB cap, and private atomic writer. The capture walks the buffer front to
  back in bounded chunks (`Screen::export_chunk`), projecting each scrollback
  row once, so its cost is linear in the buffer. Each line is encoded as it
  closes and the output never passes the cap; an over-cap export is refused
  whole, and a second export while a dialog is open is refused before capture.
  The capture runs on the UI thread under the terminal lock, so a capture that
  reaches the cap pauses the window while it runs (the duration is unmeasured and
  the cap bounds size, not time). The HTML carries a CSP that blocks
  scripts and fetches, and a bounded palette- and class-based style. It
  contains no active content, and only `http` and `https` OSC 8 targets with
  a host and no credentials become links.
- Stable tab and workspace creation identities (v0.15.0);
  Navigator actions resolve the current owner after pane closure, tab movement,
  and same-process window transfer, while restoration creates fresh identities

- Theme system: full 16-color ANSI palette + semantic roles (cursor, selection,
  search highlight, reserved border/inactive) per theme; a curated,
  contrast-validated 145-theme library, including the v0.15.0
  `odyssey-electric-blue` preset,
  plus user `.theme` files through one shared dependency-free parse path (see
  [`docs/themes.md`](docs/themes.md) for the current roster and file format);
  `ODYTTY_THEME` accepts a built-in name, directory-relative name, or file path;
  OSC-4 / OSC-10/11/12 dynamic overrides layer on top with correct precedence;
  optional CRT scanline visual effect (`visual=ambient`/`scanlines` are
  back-compat aliases for the CRT path when no explicit `crt` setting is
  present; explicit `crt` always wins). The community roster includes the
  published `red-planet` palette and the lower-glare `red-planet-dark`, which
  pairs a deeper canvas with dusty iron-red text and clearer ANSI blues.

- In-window overlay framework (`src/native/overlay.rs`): a native multi-row
  panel layer rendered through the existing cell path - text fields, lists,
  toggles, keyboard-driven navigation; presentation-only, never mutates terminal
  state

- Transient window feedback: one shared static readout reports the settled
  `columns × rows` geometry during interactive resize and the effective font
  size during `Ctrl`+wheel zoom, then clears itself; it never changes terminal
  state or input routing (see
  [Transient Window Feedback](#transient-window-feedback))

- In-app settings panel: `Ctrl+Shift+,` opens a keyboard-driven editor
  covering font, theme, cursor, keybinds, and all runtime knobs; edits apply
  live through the existing reload seam; `Ctrl+S` writes changed rows back to
  `odytty.conf` with preservation-first writeback (comments, blank lines, and
  unknown keys untouched; same-directory atomic rename). Live theme picker:
  `Ctrl+Shift+H` lists built-ins, previews each theme on arrow or wheel
  navigation, persists the selected built-in with `Enter`, and restores the
  originally active theme with `Esc`. The custom theme builder has landed:
  clone/tweak/author with live preview, OKLCH sliders, and direct hex entry by
  clicking a displayed role value or pressing `Enter`, saved to a user `.theme`
  file. Successful picker and builder saves re-read the canonical config before
  leaving the child overlay, so the resolved colors and displayed theme token
  cannot retain different preview states. A draft can also be captured from a
  pane's live dynamic-color state (OSC 4 palette overrides and OSC 10/11/12
  fg/bg/cursor, theme-seeded where no override exists), with the remaining
  semantic roles derived by documented luminance-based heuristics.

- Multi-session tabs: the native app runs multiple PTY/terminal sessions in a
  `WorkspaceSet`, routes PTY output by session id, and shows a one-row tab bar
  once two or more sessions exist. `Ctrl+Shift+T` opens a tab,
  `Ctrl+Shift+W` closes one, and `Ctrl+PageDown` / `Ctrl+PageUp` switch, with
  `Ctrl+Shift+'` / `Ctrl+Shift+;` secondary physical-key alternatives for
  keyboards without PageUp/PageDown. The
  single-session view stays visually identical to the original full-grid view.
  Inline graphics use the same reserved top-row offset as cell geometry, so
  Kitty/Sixel placements remain aligned with text while the tab bar is visible.
  An inactive tab and its workspace rail row show a static unseen-activity dot
  drawn from the existing latch (see
  [Transient Window Feedback](#transient-window-feedback)).

  The tab context menu can assign a session-lifetime custom tab name; while set,
  shell title updates refresh the underlying title but do not replace the
  displayed custom label. Submitting an empty rename clears the override.
  Tabs live inside **workspaces**: a `WorkspaceSet` holds one or more
  workspaces, each an independent list of tabs with its own active-tab focus,
  while every PTY session stays in one flat arena keyed by session id (so
  pump-thread lookup never walks the hierarchy). A single-workspace set is
  behaviourally identical to the prior single tab-list model.

  Lifecycle
  invariants: a workspace is never empty - closing a workspace's last tab closes
  that workspace; the last tab of the last workspace exits the app; a new
  workspace opens with exactly one single-pane tab. This typed-exit escalation
  is configurable through `shell_exit_closes`: with `app`, a shell exit (typed
  `exit` or Ctrl-D) that would close any workspace quits OdyTTY instead, without
  reaping that workspace first, so a `restore_workspaces` snapshot still
  captures it.

- Launch-scoped command exit hold: `--hold` can retain only the initial local
  pane after its child reaches EOF. The terminal model receives a truthful exit
  status line, and the first non-release key event dismisses the pane through
  the same shell-exit cascade described above. Later panes, tabs, and workspaces
  retain the ordinary exit behavior. A dropped remote session still enters its
  reconnect state before hold is considered.

- Workspace-shape persistence (`restore_workspaces`, default off): OdyTTY can
  snapshot the window's **shape** - workspace names, tab titles and order, the
  pane split tree and ratios, each pane's working directory, and the remote
  host a remote pane was connected to - to an atomic
  temp-and-rename file in the platform state dir (`%LOCALAPPDATA%` on Windows).
  The snapshot is a strict privacy boundary: it records structure only and
  **never** grid content, scrollback, environment, or the commands that were
  running, so a restore can never replay a command. Restore fires only for the
  primary instance (elected via a state-dir lock file) on a bare `odytty`
  launch; any CLI argument suppresses it, and a fresh shell is always spawned
  per pane. A process launched with any CLI argument also never writes the
  snapshot (autosave, cwd checkpoint, exit, profile edit, or a later window
  inheriting ownership), so the saved layout survives it; it still holds the
  instance lock. Only the primary window of a bare launch writes the snapshot; the ownership check
  sits in the snapshot writer itself, so no path (autosave, exit, or a profile
  edit) can let another window replace it. Ownership moves only on a window
  merge, on moving the last content out of the owning window, and on closing
  the owning window while others remain, where the oldest remaining ordinary
  window (never the quick terminal) takes it and arms one write of its own
  layout. Structural changes save after a
  1.5 s debounce. A cwd-only change is checkpointed after 5 s of quiet and at
  most once a minute, so a crash restores recent working directories without
  a write per directory change. A profile rename or delete in any window
  updates the workspace bindings of every open window. Named layouts persist
  the same shape under a chosen name. Listing named layouts never creates state
  directories or changes existing permissions; save and open retain private-state
  preparation.

  Opening a
  layout onto a window that already holds real state prompts for how it lands -
  **Replace** the current workspaces with the saved set, **Add** the saved
  workspace(s) beside them, or **Cancel** - while a fresh window holding a single
  untouched default workspace skips the prompt and lets the layout consume that
  workspace. Untouched means one tiled, unzoomed tab with one writable local
  shell, opened without a launch profile on the pane or workspace, whose
  foreground job is known to be idle; a running or unreadable job (always on
  Windows) prompts. On Unix a pane may
  carry a detached session-host id and reattach on restore when that host is
  still alive (falling back to a fresh shell silently); Windows stores no ids
  and always restores fresh. A pane opened on a remote host records
  the connection - the saved-profile alias, or the literal
  `[user@]host[:port]` for an ad-hoc destination - and restore reconnects it
  through the `ssh` path as a fresh remote login shell. The remote cwd is not
  restored (the shell lands at the host's own default), and no command is ever
  re-run.

  A host that no longer resolves opens a local shell instead, and a
  local pane whose captured directory exists but denies a shell retries at home
  rather than aborting the whole restore - a layout comes back in full or
  degrades per pane, never wholesale.

- Readability pipeline: visual enhancements are explicit settings with
  individual opt-outs, and `render_quality=plain` preserves the pixel-identical
  plain/fast path that bypasses extras. Three delivered knobs:
  - **Perceptual color pipeline** (`src/color.rs`): linear-space blending is
    active in the render path, and OKLab / OKLCH dim/fade/mix helpers
    (`dim_perceptual`, `mix_oklab`) are in place so equal numeric steps can
    produce equal perceived steps. These back the minimum-contrast lift below,
    and the live SGR dim/faint text path dims through `dim_perceptual`
    (OKLab, hue-preserving). Honest note: `dim_perceptual` applies a *uniform*
    OKLab scale, which reduces algebraically to a uniform linear-RGB scale
    (`(1-amount)^3 * rgb`) - so for the uniform-dim case it is output-identical
    to naive per-channel halving (both preserve hue). The perceptual pipeline's
    payoff is in the *non-uniform* fade/mix paths, not uniform dim; a test pins
    this equivalence so the claim cannot silently drift.
  - **Minimum-contrast floor** (`ODYTTY_MIN_CONTRAST`, `min_contrast`): a
    configurable WCAG contrast ratio floor between foreground and background,
    applied at render time. Default `17.0` is the fresh-install readability
    floor (range `1.0`–`21.0`); `1.0` disables the floor and is the exact
    passthrough opt-out. Higher values lift underpowered foregrounds toward
    legibility. The floor is measured
    via WCAG relative luminance on the displayed colour (channels clamped to the
    sRGB cube and rounded to bytes). The lift is applied by bisecting OKLab
    lightness while preserving hue. A colour that already meets the floor as
    displayed is never changed, however saturated. Chroma is never reduced: a
    saturated colour whose lightness move alone cannot reach the floor as
    displayed keeps its hue-preserving lift and may display below the floor;
    if no colour at all can reach it against the background, pure black or pure
    white is used (`src/color.rs:enforce_min_contrast`). Theme generation, CVD adaptation and
    the theme author floor roles with the unclamped search
    (`enforce_min_contrast_unclamped`) and then gamut-map and re-check the
    bytes themselves, so their results are unchanged.
  - **Stem darkening** (`ODYTTY_STEM_DARKEN`, `stem_darken`): a coverage boost
    that keeps glyph stroke weight on light-on-dark displays. Default `0.7`;
    range `0.0`–`1.0`, where `0.0` is the
    byte-identical opt-out to the classic raster. Applied at rasterization time
    (`src/atlas/mod.rs`).

- Shell working-directory tracking: OSC 7 (`file://host/path`) is parsed and
  stored as advisory string state on the terminal core (`Screen::current_working_directory`,
  `Screen::take_working_directory_changed`). The parser requires the `file://`
  scheme (case-insensitive), splits the authority, and percent-decodes the path.
  An empty host, `localhost`, or the front end's supplied local hostname is
  accepted. Matching requires the full name, case-insensitively; shared DNS
  labels and short/FQDN substitutions are refused. Foreign
  hosts are ignored rather than stored as misleading local paths; the core
  never resolves hostnames and remains deterministic and filesystem-free.
  Robustness: non-`file://` URLs,
  missing path, malformed or truncated percent-escapes, decoded control
  characters, backslashes, and paths starting with two slashes
  all ignore the OSC and leave the stored path unchanged; non-UTF-8 bytes are
  replaced lossily; payloads are bounded by the parser's 128 KiB OSC cap.

  Windows rejects decoded paths with two leading slash/backslash separators,
  including UNC and device paths. Restored and interactive cwd validation, the
  interactive path probe, Kitty named-transport path admission, and ConPTY spawn
  apply the same check before filesystem probes or child creation;
  an invalid directory falls back to a permitted home or the default directory.
  OSC 7 refuses double-slash paths on every platform before storing them.
  An explicit directory, a profile `working_directory` or the command-line
  working directory, is the exception: on Windows it may name a UNC or WSL
  network or device directory, which is kept as typed, never probed by the
  profile form or the missing-directory fallback, and passed to ConPTY child
  creation. Directories reported by OSC 7, restored from saved layouts or
  inherited from the focused pane stay refused.

  No
  response is emitted and no filesystem access occurs. RIS leaves the stored
  path untouched (it reflects the foreground process's state, not resettable
  terminal state - mirroring the title decision). The native layer now consumes
  the tracked cwd: Detach & switch spawns the fresh session in the focused
  pane's working directory, and the command palette feeds recent OSC 7
  directories into its picker. OSC 6 is accepted-and-ignored.

- Post-process pipeline foundation: lazy offscreen render target +
  fullscreen-triangle passthrough composite; default path stays
  direct-to-swapchain (byte-identical); GPU readback smoke guards the seam

- Cursor presentation effects (purely visual, never move the logical cursor).
  The v0.9 defaults enable cursor blink fade (`cursor_easing`), cursor slide
  (`cursor_motion`, snapping on large jumps, resize, and scrollback), the
  cursor trail (`cursor_trail`, a short fading after-image in the theme cursor
  color), and cursor glow (`cursor_glow`, one shape-aware analytic aura behind
  the Block, Bar, or Underline glyph). Each is independently disableable with
  `= off`; reduced motion makes the presentation static without overwriting
  saved settings.

#### Cursor Render Parameter Parity

  `CursorRenderParams` carries the presentation-only sub-cell offset, opacity,
  focus state, and large-jump follower state from the native animation sample to
  the grid cursor builder. Every Full rebuild, CursorOnly rebuild, and focused
  split-pane rebuild receives the same sampled parameters. The render-cache
  signature includes a stable quantization of those parameters, so a visible
  animation sample cannot be mistaken for unchanged cursor geometry. This keeps
  cursor slide, blink fade, trail alignment, focus appearance, and follower
  suppression continuous while terminal output requires a Full rebuild.

  Focus changes are part of the same parameter contract. A focused Block is the
  ordinary inverse block; an unfocused Block is four one-pixel border quads with
  its normal glyph left visible. Bar and Underline retain their established
  geometry. None of these presentation values changes terminal state, copy,
  selection, or input routing.

#### Multi-Pane Cursor Scope

  Cursor slide, trail, analytic aura, opacity easing, blink activity, and the
  large-jump follower are consumers only for the focused pane of the active
  split. Their quads use that pane's origin and clip rectangle, and only that
  pane contributes a cursor-animation deadline. Background and idle panes keep
  their independent terminal output behavior but never receive cursor-animation
  wakes without an active consumer.

- New-output fade (`new_output_fade`, on by default): in single-pane rendering,
  freshly pushed rows fade at the live tail, including when history is full.
  Only foreground ink ramps from a visible floor; backgrounds render normally.
  Scrollback viewing and all grid-size changes snap. Split panes do not apply
  this fade.

- Themed window border (`window_border`, off by default): an optional thin
  border around the terminal content in the theme's `border` role color, drawn
  inside the window padding band, DPI-scaled, purely visual. A split tab keeps
  one border around the whole pane area in every arrangement, drawn by the
  same code path. Tests pin the ring for tiled and zoomed splits at scale 1.0
  with no tab bar or rail shown, and the DPI scaling and padding cap on a
  single pane; stacked and floating tabs, a split under the tab bar or rail,
  and a split at scale 2.0 have no test.

- Follow-OS dark/light theme (`follow_os_theme`, off by default): switches
  between `os_theme_dark` and `os_theme_light` based on the desktop
  color-scheme preference. Live on Wayland via the compositor
  `org.freedesktop.portal.Settings` `color-scheme` property. On X11 there is no
  live signal - seed direction at launch with `ODYTTY_APPEARANCE=dark|light`.
  When either theme name is unset the authored `theme` value is kept unchanged
  for that direction.

- Close confirmation (`confirm_close`, default on): shows a brief in-window
  prompt before closing if a foreground program is still running. An idle shell
  closes without prompting. Off disables the guard unconditionally.

- Suspicious-paste confirmation (`warn_on_risky_paste`, default on): before a
  native text paste reaches a child with bracketed-paste mode disabled, inspect
  the original source text for CR/LF line breaks, control characters other
  than tab, or direction embedding, override, and isolate controls
  (U+202A..U+202E, U+2066..U+2069). Risky text is held behind a bounded
  escaped preview, which also shows invisible format characters, with exact
  original line and byte counts. Paste sends the original text through the
  existing encoder; Paste as One Line, when offered, uses reversible visible
  escaping of line endings and backslashes; Cancel sends nothing. Focus loss,
  pane-owner change, or stale bracketed-paste state cancels. Shortcut, palette,
  context-menu, and Linux PRIMARY paste share the policy; PRIMARY is unsupported
  on macOS and Windows. The predicate never classifies shell commands or appends
  Enter. Child applications own bracketed-paste mode, so a shell or editor such
  as Fish can enable the protected path and suppress the additional dialog.
  `off` is an advanced opt-out restoring the historical direct encoder. The
  maintained user-facing trigger matrix is
  [`docs/features.md#paste-safety`](docs/features.md#paste-safety).

- Pixel-precise scrolling (`pixel_scroll`, on by default): high-resolution
  wheels and touchpads that emit pixel deltas scroll the viewport by a
  continuous sub-row amount tracking physical finger travel 1:1, instead of
  quantizing to whole notches. Continuous pixel input is tracked directly rather
  than eased, avoiding sawtoothing on high-resolution devices. `scroll_pixel_speed`
  (default `1.0`, range `0.25..=4.0`) tunes the sensitivity. Classic detented
  wheels emit line deltas and are unaffected, keeping `scroll_wheel_lines` as the
  per-notch multiplier.

  The continuous direct-tracking pixel lane is per-pane: in
  a split it drives the pane under the pointer (without stealing focus), the
  overflowing partial row clipped to that pane so the sub-cell shift never smears
  across the divider.

- Animated scroll glide (`scroll_glide`, on by default): discrete wheels emit
  whole notches with no sub-step data, so smoothness between notches can only
  come from animating them. When on, a notch moves the integer viewport offset
  instantly (governing selection, scrollbar, and return-to-live as always) while
  the rendered view eases toward it with a forward-chase follower that only ever
  moves in the scroll direction, so continuous input cannot sawtooth. On by
  default; primary screen only. In a split each pane glides independently as an
  eased follower with pixel-precise sub-cell smoothness - the pane under the
  pointer, without stealing focus - its overflowing partial row clipped to the
  pane so it never smears across the divider into a neighbour.

  High-resolution
  direct-tracking input uses `pixel_scroll`, which is likewise per-pane in a split.

- Wheel scroll amount (`scroll_wheel_lines`, default `6` rows per notch): sets
  how far one wheel notch moves local scrollback, and the same amount drives
  alternate-scroll (DECSET 1007) arrow emulation, so pagers like `less`, `man`,
  and `git log` scroll at the same rows-per-notch as the viewport. Full
  mouse-reporting applications own the wheel (their report carries direction,
  not magnitude), and continuous pixel input is never multiplied.

- Font weight control (`font_weight`, empty = regular by default): selects a
  named base weight face (e.g. `Light`, `Medium`, `SemiBold`) for normal text,
  independently of the SGR bold attribute; bold SGR still contrasts against your
  chosen base. Uses real font weight faces only - an unresolvable weight name
  falls back to the regular face. Changes rebuild the glyph atlas through the
  same path as `font_family`. An explicit `font` file supplies every style
  while it is set, so neither `font_weight` nor `font_family` is searched and
  bold and italic are synthesized from that file.

- Window decorations toggle (`window_decorations`, on by default): shows or
  hides the native window titlebar and borders. On Wayland, client-side
  decoration negotiation removes decorations reliably. On X11, this is a hint
  to the window manager; whether borderless takes effect depends on the WM and
  compositor - borderless is not guaranteed on X11. Purely a window chrome
  preference; never affects terminal model state or PTY behavior.

- Basic native tabs: each tab owns an independent local PTY session, terminal
  model, scrollback, and title. The default bindings are `Ctrl+Shift+T` for a
  new tab, `Ctrl+Shift+W` to close, and `Ctrl+PageUp` / `Ctrl+PageDown` to
  switch. `Ctrl+Shift+;` selects the previous tab and `Ctrl+Shift+'` the next
  on layouts where those physical punctuation keys are available; no secondary
  workspace chord is assigned because `Ctrl+Shift+G` opens the workspace picker.

- Native splits / panes: a tab owns a binary layout tree whose leaves are
  independent local PTY sessions, so one tab can hold several panes side-by-side
  or stacked, each with its own PTY, terminal model, scrollback, viewport,
  selection, search, and cursor. Panes are driven by a tmux-style prefix
  (default `Ctrl+b`, configurable via `pane_prefix`; press it twice to send a
  literal prefix to a nested multiplexer once a tab is split): `%`/`"` split
  columns/rows, arrows or `o` move focus, `x` close, `z` zoom (toggle the
  focused pane full-bleed while preserving the layout underneath),
  `Space`/`=` equalize. Dividers are drag-resizable. The prefix is captured only
  when the active tab has more than one pane; on a single-pane tab, `Ctrl+b` and
  ordinary input pass through byte-identically, and a single-pane tab is
  byte-identical to the pre-panes render path.

  Optional inactive-pane dimming is implemented by `inactive_pane_dim`, defaults
  off, is forced off in plain render quality, and leaves the no-dim path
  byte-identical. Interactive overlays (selection / search) render per pane, so
  a selection or a search match shows in the correct pane regardless of focus
  (the interactive search query bar stays on the focused pane). Inline graphics
  also composite within each pane's origin and clip rectangle, whatever
  protocol delivered them.

#### Rail And Tab Chrome

  The top tab band and either pinned workspace-rail side are one continuous,
  pixel-snapped chrome surface. Their shared junction and the content-facing
  rail edge use one intentional resize seam; each drawn top-seam segment owns
  the matching resize hit target. The rail-to-content gap is retained as content
  padding, not exposed background.

  Auto-hidden rails remain floating overlays without content reflow, while
  active and reorder overlays survive the auto-hide path on both sides. The
  component treatment changes only presentation geometry: workspace and tab
  semantics, resize behavior, auto-hide behavior, and existing hit targets stay
  intact.

### Sessions And SSH

- Unix resumable-session substrate: a hidden root-level `session_host` module
  owns the first detached-host foundation outside `src/native/`. The internal
  `odytty session-host` mode hosts one PTY + terminal model, exposes only a
  per-user Unix-domain socket under `$XDG_RUNTIME_DIR/odytty/`, requires a
  `0700` current-user runtime directory, rejects incompatible protocol/snapshot
  versions (a session keeps the versions of the binary that started it, so after
  an upgrade that changes them the newer client cannot attach to it; the
  rejection says so, and the session stays usable from the version that started
  it until it ends), sends a current `SnapshotEnvelope` on every attach, streams
  output/invalidation frames, and reaps the child process. Snapshot format v6
  retains layout-padding provenance as well as G0/G1 designation and SO/SI
  selection. Formats v1 through v5 remain readable; v1 and v2 restore the
  power-on ASCII character-set state. Formats v1 through v3 restore blanks as logical
  spaces because they carry no padding provenance. Version 4 retains padding;
  versions 1 through v4 restore with streaming extension disabled. Version 5
  retains the extension boundary and pending wrap. Version 6 retains the print
  state output resumes from: the SGR rendition, DECSCA protection, and up to
  three leading bytes of a UTF-8 scalar the stream had not finished, so a
  scalar split across the snapshot completes after attach. Versions 1 through
  5 restore at the default rendition, unprotected, with nothing pending. A
  snapshot taken inside an escape sequence does not carry the partial sequence.
  The envelope carries cells
  but not the OSC 8 link table, the button table, or the graphics scene, so a
  restored screen drops those references instead of letting later output
  reuse them: link ids are cleared (the text stays, inert), Kitty Unicode
  placeholder cells become blanks that keep their attributes, and the fresh
  link table never issues an id that the snapshot or the replaced screen
  used. Runtime-dir
  resolution: an explicitly-set `XDG_RUNTIME_DIR` always wins on Unix
  (Linux uses its standard `/run/user/<uid>`, byte-identical). On macOS, which
  has no `XDG_RUNTIME_DIR`, the host falls back to the per-user Darwin temp
  directory (`confstr(_CS_DARWIN_USER_TEMP_DIR)`, for example
  `/var/folders/.../T/`);
  the `odytty/` socket subdirectory is still created `0700` and validated
  owner-private, so the macOS runtime directory upholds the same local-only,
  owner-private privacy charter - the socket never touches the network and
  nothing leaves the machine.

  Because `AF_UNIX` socket paths are bounded
  (`sun_path` is 104 bytes on macOS, 108 on Linux), the host rejects a runtime
  base that would overflow the limit with a clear error rather than an opaque
  `bind()` failure. Attach admission never blocks the host loop: at most
  eight connections are accepted per loop pass, each client hello is read
  without blocking under a two-second deadline, at most eight handshakes wait
  at once (a further connection is rejected with a message), and every frame
  the host writes (hello, snapshot, output) must finish within two seconds or
  the client is evicted, whether the deadline passes before any byte or
  mid-frame, so a silent, dribbling, or slow-reading connection cannot delay
  PTY output, input, or shutdown for attached clients. The Unix control client
  bounds each post-handshake command by a two-second total send deadline. Its
  frame polls use one nonzero per-call deadline, retaining partial frames for
  an exact retry. Buffered final frames remain readable after peer close. The
  client writer's policy stays: a zero-progress timeout drops that frame and
  keeps the stream, and a partial write tears it down. A resize frame that
  fails to send is retried from idle maintenance with a backoff
  from 250 ms to 5 s, without blocking the window. Closing an attached session
  waits up to two seconds, off the main thread, for input already queued before
  it sends `Detach`; if the host is not reading, input still queued after that
  is lost. At window shutdown the existing two-second total teardown limit
  includes this wait. Closing the last pane, tab or workspace is a window
  shutdown. Quitting the application while an earlier pane or tab close is
  still waiting ends that wait. Client detach or
  socket close removes only that client; the hosted PTY and bounded terminal
  model continue until the child exits or the detached idle timeout kills and
  reaps it. Public CLI commands now cover `odytty new --detached`,
  `odytty list`, and `odytty attach [--diagnostic] ID`. Spawned Unix hosts
  disconnect all three standard streams and create their own process session,
  so they cannot hold command-substitution pipes or the caller's terminal job
  control. Startup errors retain the kill-and-reap path and name the existing
  private rotated log, where early host failures are recorded. Windows has no
  detached host surface.

  `odytty new` accepts `--app-id` and `--class` in space and equals forms for
  launcher-parser compatibility. Detached creation has no window, so the value
  is not written into host metadata and does not affect a later `odytty attach`
  window, which retains the packaged default identity.

  `list` prints
  metadata-only rows and never scrollback/command output. `odytty attach <id>`
  opens a live native window, boots the normal initial local session, then
  reattaches the hosted session as a focused tab repainted from the host
  snapshot. On a missing or dead id, the window still opens and stderr reports
  `odytty: attach session <id> failed: <err>`. `odytty attach --diagnostic <id>`
  is the headless script/CI variant: it prints the one-line status dump and
  exits without opening a window.

- Command-palette substrate: pure modules outside `src/native/` provide a
  dependency-free fuzzy scorer, stable action catalog, source composer, and
  read-only candidate sources. Shell history reads are bounded to a 1 MiB tail
  window, 20,000 physical lines scanned, 5,000 returned entries, and 4,096
  characters per entry by default. Supported history formats are bash/plain
  line history, zsh history (extended rows, multi-line commands whose final
  backslash marks the newline while earlier backslashes stay literal, and
  metafied non-ASCII bytes), and Fish `- cmd:` rows
  with Fish's `\\` and `\n` escapes decoded and quotes kept as typed. Recent
  directories are fed from already-parsed OSC 7 cwd values; the source layer
  never writes history files, never logs history contents, and never sends
  candidates over the network.

- Native command-palette overlay: exposed as the `command-palette` bindable
  action, which ships a default `Ctrl+Shift+P` chord (a `Ctrl+Shift+<letter>`
  chord a full-screen TUI cannot itself receive) and remains rebindable. It
  presents a
  keyboard-driven fuzzy picker over local actions, bounded shell history, and
  recent OSC 7 directories. Accepting a history or directory row types that
  text into the active pane without appending a newline; accepting an action
  dispatches the local action after the overlay closes. Control-bearing
  direct-type entries are refused before any PTY or viewport mutation and
  keep the palette open with a notice. Labels show control characters as
  visible escapes; backslashes stay literal, so ordinary paths render
  unchanged. The same eligibility policy guards overlay activation and the
  final App input path.

- Output replay overlay: opt-in per-session output recording (`session_replay`,
  off by default) keeps a bounded in-memory ring of recent screen frames -
  capped by both 600 frames and 24 MiB, whichever binds first, with the oldest
  evicted - recorded by the PTY pump off the render path. The `session-replay`
  bindable action (default chord `Ctrl+Shift+R`, rebindable) opens a
  keyboard-scrubbable overlay over a frozen, fully decoupled clone of the ring:
  `←`/`→` step, `PgUp`/`PgDn` jump ten, `Home`/`End` go to the ring ends. Replay
  cache identity includes retained cluster scalars, continuation ownership, and
  layout padding, so reopening an equal-length ring distinguishes changed owners.
  The monochrome preview paints each recorded owner with its retained marks
  and cluster scalars in the cells the recording gave it, without measuring
  it again, so an emoji sequence, a script cluster or an ambiguous-width
  character recorded as wide takes the same cells as on screen, and a cluster
  the recording split with a control sequence stays split; attributes and
  colors are not reproduced, but an emoji draws as the color glyph the terminal
  draws for it (an emoji without color-font coverage stays monochrome). When the
  preview is a separate window layer (bidi reordering on, or a split tab), each
  layer draws its color glyphs over its own panel and below any later layer,
  and other script clusters draw per cell rather than shaped. Replay
  is presentation-only - it never mutates live core terminal state, so the live
  frame is byte-identical whether or not the overlay is active. Recording is
  local-only: frames live only in memory, never written to disk or sent over the
  network, and are dropped when the session closes or recording is turned off.

- Connection-manager overlay: exposed as the `connection-manager` bindable
  action, which ships a default `Ctrl+Shift+S` chord (also reachable from the
  right-click menu) and remains rebindable. It presents
  a keyboard-driven, type-to-filter list of saved hosts merged from the
  OdyTTY-owned `hosts.conf` and, only when `ssh_config_hosts` is enabled, the
  name-only OpenSSH-config import; fuzzy matching ranks over alias, host name,
  and user. Selecting a host hands the connect action a name-only target to
  spawn (system `ssh`); the overlay itself is presentation-only and never
  mutates live core terminal state, so the live frame is byte-identical whether
  or not it is active. With the opt-in off, the overlay shows OdyTTY-owned hosts
  only and OdyTTY never reads or references `~/.ssh`.

  Replace-tab confirmation measures host aliases in terminal cells and retains
  whole combining owners. A body of at least 45 cells reserves the closing
  question mark and ellipsis for a shortened alias, including a zero-cell
  alias budget. Narrower bodies display a cell-fitted prefix. This rendering
  rule is shared by Linux Wayland, Linux X11, macOS and Windows.

  Beyond quick-connect, the
  overlay reaches saved hosts several ways: typing a `[user@]host[:port]` that
  matches no saved host offers an ad-hoc **Connect to: …** row, including
  when no connections are saved (Enter connects,
  Shift+Enter connects and appends a `hosts.conf` block); an in-app **Add / Edit
  connection** form writes or edits a single block with a byte-span splice that
  leaves every other block, comment, and unknown field byte-for-byte untouched,
  carries an optional `IdentityFile` path (adds `ssh -i`, never a stored secret)
  and a reserved `Protocol` field. The identity-key browser keeps the selected
  candidate visible and accepts clicks only on rendered candidate rows. An
  incomplete directory scan, including an entry-enumeration or file-type error,
  raises a notice while retaining candidates and manual path entry. The
  form scrolls to keep the focused control visible in short windows, collapses
  help before controls, and maps clicks only to rendered fields. It offers a **Test connection** probe that
  reports authentication, host-key and reachability outcomes without ever handling a password. Probe
  results apply only to the requesting form and unchanged values; interrupted
  workers show an error instead of leaving the form testing. A host-row
  right-click menu opens the selected host in a new tab or a fresh host-bound
  workspace, binds the current workspace to it, or (for OdyTTY-owned rows) edits
  or removes it.

- Imported OpenSSH hosts use their alias as the SSH operand for connections,
  probes, image uploads and cleanup on Linux, macOS and Windows. OpenSSH
  resolves alias-specific user, port, identity and routing. Probes distinguish
  authentication rejection, offered interactive methods, untrusted and changed
  keys, and connection failures without promising credential success.

- Remote shell integration (`remote_integration`, default on; `remote_reuse`,
  default on; `remote_tmux`, default off): the connect path builds the remote
  `ssh` argv through a single owned builder (`src/ssh_connect.rs`). With
  integration on it injects a bash-only bootstrap - an inline base64 rcfile
  materialized to a temp file on the remote and exec'd as an interactive shell,
  carrying OdyTTY's OSC 133 boundaries onto the remote with nothing persisted
  there. The remote command enters POSIX `sh`, including through a fish login
  shell. Remote Bash sources the system profile and first readable Bash login
  file before its interactive config; local Bash startup remains unchanged.
  Missing Bash or base64 and setup errors fall back to the remote login shell;
  servers without POSIX sh require integration off. Reuse layers `ControlMaster=auto`/`ControlPersist` over an
  OdyTTY-owned control socket so repeat tabs to the same effective SSH endpoint
  skip the handshake. The socket template delegates identity to OpenSSH's `%C`
  hash of its effective local host, remote host, port, and remote user; OdyTTY
  never substitutes a shorter destination-only discriminator that could alias
  separate endpoints.
  Tmux wraps the remote shell in `tmux new-session -A -s odytty` for
  reconnect-survivable persistence; the session name is fixed, so tabs to one
  host and remote user share that single tmux session. Each is globally configurable and
  per-host-overridable in `hosts.conf` (`Integration`/`Reuse`/`Tmux`).

  A
  dropped remote tab is held open with an in-pane reconnect prompt
  (Enter re-establishes in the same tab, Esc/Ctrl+D closes). Pasting a
  clipboard image into an integrated remote tab arms a confirm-first upload
  (`remote_image_paste`, default `ask`): the image is streamed over the existing
  `ssh` connection to a `0600` private temp file on the remote, then a one-line
  notice reports the path and copies it to the local clipboard - the path is not
  typed into the shell, so no stray command runs. The name uses operating-system
  cryptographic randomness and the POSIX remote create uses noclobber, so an
  existing path or symlink fails rather than being reused. A size cap and
  best-effort cleanup apply. At most two uploads run at once, and an `ssh`
  that could not be stopped keeps counting until it is seen to have exited;
  the upload `ssh` uses a 10-second connect timeout and is stopped after 120
  seconds or when its tab closes. An upload that finishes after its tab
  closed removes its own remote file. Reconnected and restored remote tabs
  support image paste.
  A workspace can be bound
  to a saved host so **New Tab** connects there, with a **New Local Tab**
  escape.

  ControlMaster reuse is compiled out on a Windows client (OpenSSH
  there has no connection multiplexing); integration, tmux, reconnect, image
  paste-through, and workspace binding are cross-platform.

  On Unix, the final ControlMaster directory is accepted only when it is a
  non-symlink directory owned by the effective UID. Permission repair occurs
  through a no-follow directory handle, so a foreign, special, or swapped leaf
  fails closed without changing its target. When the state directory is too deep
  for the Unix-domain socket path limit (107 bytes on Linux, 103 on macOS, less
  the 17-byte temporary suffix OpenSSH binds first), the sockets use a private
  `/tmp/odytty-<uid>` directory under the same checks. Windows has no
  ControlMaster surface.

### Platform Integration

- Interactive / clickable file paths (`interactive_paths`, master gate, default
  off): when enabled, OdyTTY syntactically detects file and directory spans in
  the visible line under the pointer and stat-gates them against the filesystem
  (`std::fs::symlink_metadata`, no symlink traversal), so only real paths arm.
  Ctrl+click (Cmd+click on macOS) opens a resolved path through the platform
  default opener. On macOS every terminal-originated file target sent to the
  system opener first shows a confirmation with the escaped, decoded full path,
  Cancel focused by default, and closing it opens nothing; a path detected
  relative to the reported working directory opens only while that directory
  is still the verified local one. Linux and Windows open without it. A path or
  bare URL that soft-wraps is resolved over its wrapped line, bounded on each
  side of the pointer row; a
  `:line[:col]` suffix routes to an editor by an editor-argument matrix
  (`vim`/`nvim`/`vi`, `code`, `emacs`/`emacsclient`, `hx`/`helix`/`subl`/
  `micro`, `nano`, with an open-and-drop-position fallback) chosen by
  `interactive_paths_editor` (empty by default → `$EDITOR` → `$VISUAL`; on
  Windows a `.cmd` or `.bat` editor or opener is refused when it has a file-name
  argument, since the name would pass through `cmd.exe`). Three
  sub-keys default on but are inert until the master gate is on:
  `interactive_paths_barewords` (also detect basename-plus-extension tokens),
  `interactive_paths_click_hint` (a transient platform-specific Ctrl/Cmd-click
  teaching chip after repeated plain mis-clicks on a resolved path), and
  `interactive_paths_image_inline` (route image paths to the in-app viewer). The
  right-click menu adds **Open**, **Open in OdyTTY**, **Open With…**, **Copy
  Path**, **Copy File** (`file://` URI), and **Reveal in File Manager**. Open
  With uses freedesktop MIME/desktop enumeration on Linux and `NSWorkspace` on
  macOS; Windows currently opens an empty picker because application enumeration
  is not implemented there. Linux association removals apply only at their
  own or lower priority, preserving higher-priority added or cached handlers
  and the defaults-first picker ordering.

  Every open routes through a single argv-only detached-spawn point - never
  `sh -c` - so a filename containing `;`, `$()`, backticks, or spaces is an inert
  argv element. A desktop entry that would hand the file to a recognized
  interpreter as code (such as `sh -c %f` or `python3 -c %f`) is not offered.

- In-app image lightbox: Ctrl+clicking a resolved `png`/`jpg`/`jpeg`/`webp` path
  on Linux/Windows, Cmd+clicking it on macOS, or choosing **Open in OdyTTY** opens
  a decoded image in a free-floating
  overlay drawn after the post-process pass directly onto the swapchain, so CRT
  and bloom never touch it. The image is aspect-fit to a fraction of the
  viewport and never upscaled past source, behind a dark scrim. Dismiss with
  `Esc` or a click outside the image rect. Decode is bounded
  (`12_000` px per axis, `256 MiB` allocation) and content-sniffed, so a lying
  `.png` extension cannot mislead the decoder.

- Keyboard hints / quick-select (`hints` bindable action, default `Ctrl+Shift+L`,
  rebindable): a pattern scanner labels URLs, paths, and SHA hashes in the
  focused pane's visible viewport (joining soft-wrapped rows) with home-row
  letter labels; completing a label copies the exact matched text to the
  clipboard and closes. Presentation-only - terminal state is never modified, and
  a zero-match activation consumes the chord without leaking it to the PTY.

- Session Navigator (`session-attach` bindable action, default
  `Ctrl+Shift+A`, rebindable; also reachable from the command palette and
  right-click menu): an on-demand, type-to-filter snapshot of the live
  `WorkspaceSet` plus Unix detached sessions. Workspace, tab, and pane rows
  expose bounded title, class, directory or redacted remote host, status,
  progress, unread state, and profile. The default collects no command output;
  opt-in `navigator_preview` shows at most eight frozen, redacted live-pane
  lines without polling or mutation. Shell-quoted Authorization and Cookie headers
  follow the same redaction rules as unquoted headers. Cookie and Set-Cookie
  headers redact the rest of the row with or without a space after the colon.
  Selecting a live row focuses its stable token.
  Typing always filters; row commands are Ctrl chords (`Ctrl+R`, `Ctrl+D`,
  `Ctrl+M`, `Ctrl+X`, `Ctrl+O`, and `Ctrl+I`/`Ctrl+P` with a sibling window).
  Navigator `Ctrl+X` closes live tab/workspace rows only after an explicit
  confirm and kills a detached session only after confirmation; `Ctrl+O`
  relaunches a fresh shell at the last closed row's directory and profile
  from a bounded process-lifetime history, never resurrecting its process.
  Selecting a detached session attaches it; an already-open session is de-duplicated to its existing tab instead of
  opening a second copy, and otherwise a New-tab / Replace-current dialog
  chooses placement (Replace attaches the new session, then cleanly detaches the
  old hosted tab so it stays reattachable). Right-clicking a row requests a kill
  with a "Terminate session" confirm; on confirm OdyTTY kills the host (a
  missing or stale socket is treated as already-gone) and reopens the manager
  so the dead row disappears. A host that is alive but does not answer within
  the two-second handshake deadline stays listed and raises a "did not respond"
  notice. Listing detached sessions never attaches or waits: each socket gets
  one nonblocking, handshake-free connect probe, a host that does not take it
  is listed as `unresponsive`, and a registry that cannot be read raises a
  notice instead of showing no detached sessions. On Windows live local and integrated SSH rows remain available;
  detached attachment and preview stay unavailable until a Windows detached
  session-host surface exists.

- Detach & switch (Unix-only right-click menu item): spawns a **fresh**
  managed session - honestly a spawn, not live-process migration, because the
  focused pane's shell is this window's own child and cannot be handed off - in
  the focused pane's OSC 7 working directory, attaches it in a new tab, and
  switches. A three-way dialog chooses Swap (close the original pane once the
  managed session is live), Keep both, or Cancel. The order is always
  spawn → attach → (Swap only) close-original, so the original pane is never
  closed before the new session confirms live; spawn or attach failure raises a
  transient notice and leaves the pane untouched.

### Accessibility

- Color-vision-deficiency accessibility (`cvd_mode`, default off, values
  `off`/`protan`/`deutan`/`tritan`; `cvd_strength`, default `1.0`): OKLab
  daltonization of the theme palette (the 16 ANSI slots plus cursor/selection/
  search roles), neutralizing the lost opponent axis and steering the cue onto a
  retained one, then re-flooring against a WCAG-AA authoring gate. Palette-only:
  indexed-256 and application truecolor are not remapped. `cvd_mode = off` or
  `cvd_strength = 0.0` is a pixel-identical passthrough. See
  [`docs/accessibility.md`](docs/accessibility.md) for the accessibility knobs
  (CVD modes, `min_contrast`, `focus_dim`, bell).

### Platform And Packaging

The Apple Silicon Homebrew cask requires Homebrew 7.0 or newer and uses
`postflight_steps` for its disclosed quarantine-clearing step.

Linux, macOS, and Windows behavior is defined in
[Cross-Platform Architecture](#cross-platform-architecture). Published package
formats and install channels are defined in the
[Install Guide](docs/install.md).

From v0.16.1, the AppImage embeds the GitHub latest-release update channel
and ships `odytty-x86_64.AppImage.zsync` for the always-latest alias. The
alias and version-pinned image are byte-identical; the control file is
checksummed and attested. OdyTTY checks for updates only when the user has turned that on (see
Privacy And Data Posture). Update
tools use zsync for transfer integrity; the signed SHA256SUMS remains the
release-authentication boundary. Version 0.16.0 and earlier lack update info.

### Named Profiles And External Palette Following

Saved-layout names preserve non-ASCII text on Linux, macOS and Windows, within
96 UTF-8 bytes. ASCII letters, digits, spaces, hyphens and underscores remain;
ZWJ, ZWNJ, VS15 and VS16 remain after visible text. Other ASCII punctuation,
controls, Unicode line/paragraph separators and remaining default-ignorable
Unicode scalars become underscores. Truncation ends before a complete scalar
would exceed the byte limit. Existing underscore aliases stay usable and are
not renamed automatically.

Profile-form shell and command edits are mutually exclusive. Clearing a command
program selects the default shell; choosing a shell replaces the command and
its arguments. Workspace snapshot versions must be integral unsigned 32-bit
values before version-skew classification.


The profile catalog keeps an explicit mouse-wheel scroll position through
redraws. Keyboard navigation and filtering resume following the selected row.
Catalog filters and form text fields ignore control characters. Labels preserve
exact fits and truncate to the overlay renderer's display-cell width.

Path-picker starting probes and directory listings share a four-worker limit
on Linux, macOS and Windows. A timed-out probe retains its slot until it exits;
a full limit falls back to the home directory without starting another probe.
Short picker bodies prioritize loading, entries and notices over the footer hint.
Backspace in an empty profile launch field preserves the opposite launch choice.

Profile saves refuse incomplete case-collision scans. Malformed-file recovery
claims non-replacing hard-link backups and preserves the source on inspection
or claim errors. Strict profile JSON admits at most 4,096 members per object.
See `docs/profiles.md` for filesystem limits and recovery behavior.

The v0.14.0 named-profile foundation (versioned on-disk schema, local
catalog, precedence resolver, migration helpers) and settings Profile Manager
CRUD are documented in `docs/v0.14.0-profiles-foundation.md`. The editor
exposes every schema field, including bounded list fields through explicit
add/edit/remove rows and platform applicability through supported enum values.
Launch routing,
workspace `launch_profile` binding, per-pane restoration, saved-layout open,
`--profile` CLI selection, and opt-in host/directory auto-switch follow the
precedence contract in `docs/v0.13.0-foundation.md`. Plain New Tab / New
Workspace resolve the workspace `launch_profile`, then the global
`default_launch_profile` (Profile Manager "Set as Default"), then the
built-in System Default; the first window applies `--profile`, then the
global default. A missing or invalid default falls back with a bounded
warning and never rewrites the saved value; deleting or renaming the profile
named as the global default clears or rewrites the saved key, and a
workspace-scoped override naming it is cleared or rewritten to match. The
adjacent chevron beside `+` and the context-menu "with Profile" rows open a
lazily loaded searchable chooser. A launched profile applies its bounded
environment overrides even with no shell or command, falls back to home with a
notice when its starting directory is missing rather than failing the tab or
workspace, and carries its selected theme as per-session state that survives
global theme sweeps and drives the window chrome while the pane is active. This
holds for New Tab, New Workspace, and an auto-switch: switching to a profile
with no theme clears the previous profile's theme. Auto-switch recency is kept
per pane, so a switch in one pane never suppresses another pane at the same
host and directory.
External palette following (opt-in complete local palette file, content-hash
reload, last-known-good retention) is documented in
`docs/v0.14.0-external-palette.md`. Flat palette values accept whitespace-separated
`#` comments after bare or single/double-quoted colours. A successful read of
unchanged valid bytes restores the applied status after an error or source
reconfiguration without reapplying the theme.

### Out Of Scope

- Kitty `S=`/`O=` partial reads (a range other than the whole object is refused)

- Shaping across owner boundaries

- Open-ended font-feature selection beyond the bounded supported set

- Cross-session multiplexing
  (panes/splits within a window and Unix detached-session attachment are the
  supported boundaries described above).

- Shell integration beyond OSC 7 cwd tracking and OSC 133 prompt/command marks
  plus the current command-aware native actions

- Plugin systems, AI features, rich dashboards, or nonstandard terminal
  semantics

- Heavy animation or effects that compromise readability or latency

- Flatpak packaging; the AppImage is the portable single-file Linux option

The Unix-only diagnostic `--interactive` frontend uses 16-chunk bounded PTY
and stdin reader queues with backpressure. A loop consumes at most 16 PTY
messages before servicing input and resize. Host-terminal bracketed pastes
over 8 MiB of raw body bytes are refused whole and discarded through their
closing marker, with a logged warning. A failed PTY resize retains the previous
model geometry and retries no faster than every 250 ms. Linux and macOS use
this frontend; Windows rejects `--interactive`.
On child exit, the interactive frontend drains captured PTY output through
in-order EOF and presents the final terminal state. After a 250 ms grace,
the PTY wake pipe requests reader EOF to bound descendant-held output. Wake
requests are nonblocking and retried until EOF. The reader drains up to 256 KiB
of currently readable master bytes using zero-timeout polls before EOF; later
descendant output is outside this bound. Unexpected reader disconnects also
present the final state. The loop continues polling input and resize between
finite drains; a temporary empty queue never completes the session while the
reader remains alive.

## Cross-Platform Architecture

Linux is the primary target. macOS and Windows are additional build targets,
each exercised on its own CI runner; all three legs (`ubuntu-latest`,
`macos-latest`, `windows-latest`) are blocking regression gates. The
platform-divergent surface is small, localized, and `#[cfg]`-gated, so Windows
code is physically absent from a Linux/macOS build and cannot regress it - the
Linux/macOS byte path is unchanged by the port.

These platform labels describe shipped implementation, blocking automated
gates, and a bounded post-release package smoke pass on each shipped platform.
They do not claim that every physical device, GPU backend, compositor, IME,
font, or application combination has been validated.

### Platform Summary

- **Linux:** The primary target uses the Unix PTY backend, XDG paths, and the
  complete detachable-session feature set. A window announces
  `io.unfinished_works.odytty` as its default Wayland `app_id` and X11
  `WM_CLASS` class (`odytty` remains the X11 instance); `--app-id` and
  `--class` provide a launch-scoped override without changing installed
  metadata.

- **macOS:** The Unix PTY backend remains in use, with Darwin-native runtime
  directory handling and a dedicated blocking CI runner. At final child-command
  conversion, if LANG, LC_ALL and LC_CTYPE are all unset, LANG defaults to
  `<AppleLocale>.UTF-8` when installed under `/usr/share/locale`, after
  removing preference modifiers and script subtags, otherwise
  `en_US.UTF-8`. Explicit inherited and profile locale values are preserved.
  This includes session-host, quick-terminal and local SSH child processes;
  it does not configure remote SSH locale forwarding. Linux and Windows
  receive no locale environment changes.

- **Windows:** ConPTY, native paths, and Windows-specific open and reveal
  behavior support the current terminal surface. Unix socket features remain
  gated off.

### Select The PTY Backend

The PTY layer is the largest platform divergence and is documented under the
Ownership Boundary above. `src/pty/mod.rs` defines a neutral `PtySession`
contract and `#[cfg]`-selects `unix.rs` (rustix/termios PTY) or `windows.rs`
(ConPTY `CreatePseudoConsole`). Every consumer is backend-agnostic.

### Resolve Windows Runtime Resources

Where Unix uses XDG/POSIX paths, the Windows build substitutes platform-native
equivalents, all behind `#[cfg]`:

- **Config & themes** resolve under `%APPDATA%\odytty\` (see Configuration
  Architecture); persistence, live reload, writeback, and the first-run marker
  all function.

- **Kitty image temp transports** (`t=f`/`t=t`) consult `std::env::temp_dir()`
  (`%TEMP%`) instead of `/tmp` + `/dev/shm`, so file-based image transport works;
  the POSIX shared-memory transport (`t=s`) has no Windows analogue and its
  backend body is `#[cfg(unix)]`-only, returning a transport error elsewhere.

- **Host font discovery** scans `%WINDIR%\Fonts` (machine) and
  `%LOCALAPPDATA%\Microsoft\Windows\Fonts` (per-user) in addition to the always-
  present bundled fonts, so host families (Consolas, Cascadia Code, …) are
  selectable. The scan is the same bounded walk on every platform: depth 6,
  20,000 font files, 100,000 directory entries examined, and 10,000
  directories read, with each directory's entries visited in name order. A
  symlink counts when it points at a regular font file; directory symlinks are
  not followed. A scan that stops at a bound logs one warning with the counts.

- **Clickable paths** recognize Windows path shapes - drive-letter absolute
  (`C:\…`, `C:/…`), UNC (`\\server\share`), and backslash separators - with a
  drive-letter-aware `:line:col` suffix split so `C:\src\main.rs:10:5` peels the
  position without consuming the drive colon.

- **Default-open & reveal** route through `explorer <target>` (open) and
  `explorer /select,` (reveal) instead of `xdg-open`. The open launcher is
  `explorer` with the target as a single argv element, never a `cmd.exe`
  command line, so a path or URI carrying shell metacharacters (`&`, `|`,
  `%VAR%`) can never be re-parsed as a command.

### Gate Unix-Only Subsystems

Detachable and resumable sessions and the attach UI rest on Unix-domain sockets
and POSIX runtime-directory semantics. The `session_host` transport
(`socket.rs`/`host.rs`/`client.rs`/`registry.rs`),
`src/native/attach.rs`, the attach overlays, the
`SessionSource::Attached` Session variant and its match arms, and the
`--interactive` headless raw-mode path (`src/app.rs`, a wholly POSIX module) are
all `#[cfg(unix)]`-gated.

The pure pieces stay cross-platform on purpose: the `session_host` wire
`protocol.rs` (neutral core types), the `SessionCliCommand` parser (so
`--help`/usage strings stay byte-identical), and the
`BindableAction::SessionAttach` keybind variant. On Windows that action opens an
empty presentation overlay and any attach attempt is rejected cleanly, keeping
the shared keybind catalog and its test identical.

The CLI execution boundary prints a clean "not supported on Windows yet" rather
than panicking. Non-detached SSH-in-a-tab still works on Windows because it uses
the local ConPTY path, not `session_host`.

### Windows Platform Scope

- **Supported:** Local terminal behavior including tabs, splits, rendering,
  themes, effects, and per-pane images; persistent config via `%APPDATA%`;
  host-font scanning of `%WINDIR%\Fonts` and
  `%LOCALAPPDATA%\Microsoft\Windows\Fonts`; Windows clickable-path detection;
  default-open and reveal; and non-detached SSH-in-a-tab.

- **Deferred:** Detachable sessions, detached or resumable SSH,
  `--interactive` headless mode, the full "Open With…" application list
  (desktop-entry enumeration is freedesktop-only), registry font display-name
  parsing, and PowerShell/PSReadLine history in the command palette.

- **Silent fallbacks:** Command-palette shell history is empty; panic and
  application logs land in `%LOCALAPPDATA%\odytty`. Hostname resolution uses
  `GetComputerNameExW`, so OSC 7 foreign-host checks remain available.

### Windows Natural-Exit Teardown

Every successful ConPTY spawn starts a child-process waiter on a duplicated
process handle. A natural child exit closes the pseudoconsole, wakes the output
reader through EOF, and lets the tab follow the normal session teardown path.

### Windows Held First Launch

A window spawns its first shells before it has measured its real grid, at the
80x24 placeholder that also sizes the initial window request. Those spawns (the
launch session, `-e` commands, a launch profile, every pane of a layout restored
at startup, a reconnect before the first grid, and a new window's first session)
run inside `pty::spawn_held`: the ConPTY child is created suspended and, in
the normal case, resumed only after the window's first surface-derived grid has
reached its pseudoconsole (`WorkspaceSet::start_held_launches`, called from the
surface grid path); the five-second backstop described below can start it
earlier. When the surface is created, the window applies the size it
already has, and the new window is registered before that creation, so a
resize event delivered before registration is not the only way the grid is
reached. A child starts only once its backend holds the model's size: its
resize in that pass succeeded, or none was needed. A child whose resize failed
stays held until the bounded resize retry succeeds, which releases it. A
released shell therefore starts at the window's grid. PSReadLine otherwise
keeps the pre-resize width for its own cursor arithmetic when the resize lands
after it has drawn the prompt, and echoes the first typed command at the old
wrapped column.

The fallback is armed when the window and its renderer exist, so ordinary
startup never counts toward it. After that, a held child that no successful
resize releases (a window that stays minimized, or a resize that keeps failing)
starts after five seconds at its current size and logs a warning; this is a
backstop, not delivery of the window's grid. The five-second start does not
cancel a pending backend resize: a later successful retry can still resize a
shell the backstop already started, and if that shell has drawn its prompt the
first-command offset can still appear, so the backstop does not prevent the
defect. The retry stays because dropping it can leave the model size and the
pseudoconsole size different indefinitely. A held child that is closed is
terminated without running. The startup-failure window counts from a
successful resume, whose outcome is published under the same lock as the
resume, so a shell that fails at once after a long hold is still reported; a
failed resume is reported as such. Spawns after the first surface grid (new tabs, splits,
reconnects) are not held. The session host is exempt (its sizes come from the
attaching client, not the placeholder), as are the Unix-only interactive
frontend and the fixed-grid `--dump-command` one-shot. Unix spawns are never held:
POSIX shells repaint on `SIGWINCH`, and the placeholder causes no known defect
there.

## Post-Process Pipeline Architecture

*Source: `src/native/gpu/post.rs` (`PostProcessResources`, post composite
encode path), `src/native/gpu/frame.rs` (`post_active`, `draw_scene`,
`encode_scene_pass`), `src/shaders/bloom.wgsl`, `tests/gpu_composite_smoke.rs`.*

### Preserve The Plain Bypass

The renderer carries a **lazy post-process scaffold**: an offscreen render
target, a nearest-clamp sampler, and a fullscreen-triangle composite pipeline.
In the plain/fast profile the pipeline is **dormant**: `post_active()` returns `false`, the
`PostProcessResources` are `None`, no offscreen texture is allocated, and
rendering writes directly to the swapchain surface. The direct path and the
offscreen path share one scene-draw sequence (`draw_scene()` /
`encode_scene_pass()`); the branch point is a single `if post_active()` in the
`render()` method. When dormant, the renderer is byte-identical to the
pre-pipeline renderer.

A GPU readback smoke (`tests/gpu_composite_smoke.rs`,
`passthrough_composite_matches_direct_render_bytes`) renders the same checker
scene both direct-to-swapchain and through offscreen→composite and asserts
exact byte equality. This test is adapter-gated and runs in the default suite;
it guards the passthrough seam against regressions as effects land.

### Sequence The Tier-3 Pipeline

Tier-3 atmospheric effects land in this order:

1. **Post-process scaffold (landed):** offscreen scaffold + passthrough
   composite, sRGB-8 intermediate. Default dormant; zero visible change.
   Foundation for all subsequent effects.

2. **Linear HDR intermediate (landed):** the offscreen intermediate is a linear
   `Rgba16Float` format with a filterable-format probe and graceful auto-disable
   on adapters that cannot support it. This was the **hard prerequisite for
   bloom**: an sRGB-8 intermediate clamps all values at 1.0 and quantizes,
   destroying the HDR overshoot (>1.0 linear) that additive glow needs. The
   composite pass performs the final linear→sRGB encode at store time; the
   swapchain surface stays `Rgba8UnormSrgb`.

   When a post-process pass is active
   the scene pipelines (cell, color-glyph, image) are rebuilt to render into
   the HDR offscreen format and rebuilt back when it is disabled, so the default
   path stays on the swapchain format and byte-identical.

3. **Bloom / phosphor glow (landed):** bright-pass threshold + half-res
   separable blur + additive composite, enabled in the fresh-install ambient
   baseline behind the `bloom` setting and gated on adapter HDR support. The
   built-in threshold is fixed at `0.70`; `auto` resolves to that fixed default.

4. **CRT / retro profile core (landed):** bounded scanlines + vignette, enabled
   in the fresh-install ambient baseline behind `crt` and sharing the same
   offscreen scene render and final composite pass as bloom. Because
   post-composite dimming cannot feed back into the CPU minimum-contrast
   resolver, the shader clamps scanline/vignette strength and enforces a
   brightness floor so lit cells are never zeroed.
   `retro=on` is a stronger preset over the same bloom/CRT path but does not
   force any screen curvature. Configurable curvature ships as `crt_curvature`
   (`0.0`–`0.12`, default `0.0`), a configuration-file / environment-only knob
   with no settings-panel control that takes effect while either CRT profile is
   active; chromatic aberration is deferred.

Cursor motion trail (`cursor_trail`, on by default since v0.6.0): a short fading
after-image that trails the cursor as it glides between cells, drawn behind the cursor block
in the theme cursor color. Only visible while cursor slide (`cursor_motion`) is
also on; fully decays as the glide settles. New-output fade (`new_output_fade`,
on by default): newly pushed rows fade at the live tail in single-pane
rendering, including full history. Foreground ink alone ramps; backgrounds
are never veiled. Width/height reflow snaps instead of fading old rows.

The Settings panel has controls for render quality and for each effect.

### Gate Visual Effects For Readability

The **minimum-contrast floor** (`enforce_min_contrast`,
`src/color.rs:enforce_min_contrast`) runs at **CPU color-resolve time** - the
last step of the per-cell resolve closure inside `build_cell_vertices_with_focus_dim_into`
- before the vertex buffer is written and long before any GPU scene or
post-process pass executes. There is no within-frame feedback path from the GPU
composite back to the CPU resolve step.

**Consequence (binding design rule):** post-process effects **cannot** rely on
the minimum-contrast floor to clean up legibility after the fact. Every Tier-3 effect must
be **structurally unable** to harm body-text legibility by construction:

- **Bloom / additive glow:** the threshold floor is fixed at `0.70`, above the
  luminance of normal body text, so body text is never in the bright set that
  glow acts on. Composition is additive (never replace), so background regions
  brighten but existing foreground coverage is only increased, not reduced.

- **CRT scanlines / vignette:** modulate brightness uniformly; paired with
  an intensity cap that keeps the worst-case dimming above the body-text
  legibility floor. The user-configured `min_contrast` floor is the explicit
  safety net at the CPU level; effects must not require it.

- **Background treatments** (`background_treatment`, `off`/`color`/`gradient`/`vignette`,
  `image`, **default `image`** since v0.6.0): position-based per-cell background
  darkening (gradient toward the bottom; vignette toward the edges/corners) and
  static PNG/JPEG/WebP background images behind the grid. OdyTTY ships an original
  "Dark Waves" background **embedded into the binary** (`assets/backgrounds/`,
  selected by the `background_image = default` sentinel) and shown by default, so
  the default look is the same on every install target with
  no external asset to resolve. The opt-out is `background_treatment = color`
  (theme background only) or `background_image = none`. Legibility is
  safe-by-construction: gradient/vignette darken is applied to the per-cell
  background **before** the minimum-contrast floor resolves, and image backgrounds
  use a readability scrim plus `cell_bg_opacity` so the floor sees a bounded
  background.

  The knob is forced off under the plain renderer profile. Whole-window
  transparency ships separately (`window_transparency` / `window_opacity`,
  on by default at opacity 80): only background layers scale toward the desktop while text,
  cursor, and overlays stay fully opaque; selection strength is independent and
  defaults to fully opaque. Blur-behind (acrylic) compositing remains a planned
  future extension.

- Any new Tier-3 effect must document its structural legibility guarantee
  before landing.

## Stack

### Core Crates

OdyTTY is a Linux-first Rust application built around these primary crates:

| Crate | Role |
| --- | --- |
| `winit` | Windowing |
| `wgpu` | GPU rendering through Vulkan and other platform backends |
| `skrifa` | Font metadata, metrics, and glyph outlines for normal text |
| `ab_glyph_rasterizer` | Coverage rasterization of normal-text outlines |
| `swash` | Emoji discovery, Latin ligature and Arabic shaping, bitmap and COLR v0 rasterization, and color-font probing |
| `harfrust` | Shaping for the complex-script groups the classifier enables |
| `tiny-skia` | COLR v1 and SVG color glyph rasterization |
| `flate2` | Bounded zlib decompression for Kitty graphics payloads |
| `unicode-width` | Terminal cell widths |
| `unicode-bidi` | UAX #9 levels for the bidi display plan the renderer uses while `bidi_reorder` is on; built without its bundled Unicode 16.0.0 tables |
| `resvg` | SVG-in-OpenType color glyphs (with its `usvg` parser), built without text layout, system fonts, or raster image decoding |
| `simplecss` | Reads SVG style declarations with the parser `usvg` uses, so the filter, mask, and marker refusal checks the declarations that would render |
| `arboard` | Clipboard integration |
| `rustix` | Unix PTY and termios access |
| `png` | PNG decoding for Kitty `f=100` |
| `image` | PNG, JPEG, and WebP wallpaper decoding |
| `ureq` | HTTPS client for the optional update check, with `rustls` for TLS |
| `rfd` | Native file dialogs |
| `zbus` | Desktop portal access for the quick terminal's global shortcut on Linux |

Normal text parses fonts and reads outlines through `skrifa` behind an
OdyTTY-owned font handle and rasterizes coverage with `ab_glyph_rasterizer`;
`swash` supplies the emoji and color-font
path plus default programming-ligature shaping. Platform syscall crates are
split by target:
`rustix`/`libc` sit under `[target.'cfg(unix)'.dependencies]`, while the
`windows` crate supports the ConPTY backend under
`[target.'cfg(windows)'.dependencies]`.

The `windows` crate is pinned to the `0.62` line already locked by `wgpu`, so
the dependency graph does not gain a second copy.

### Keep Core And Native Boundaries Separate

The terminal core is a distinct boundary from the native app. The `core` module
never imports windowing, GPU, or rendering code; it consumes VT bytes via the
owned parser and exposes a `Snapshot` for the renderer to consume. The native
module owns the `winit` event loop, `wgpu` surface, glyph atlas, grid vertex
builder, and image layer, consuming core snapshots through a narrow seam.

### Render Cell-Based Text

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

Text is cell-based: each printable base scalar occupies one or two columns
(`unicode-width` consistent with core), zero-width combining marks attach to
their base cell, and all coordinate systems are per-cell. The default
body font is bundled **Victor Mono** (SIL OFL 1.1) at 20 logical pixels;
**JetBrains Mono** is also bundled and remains selectable. SGR italic maps to
Victor Mono's roman-slant Oblique faces. The font picker lists families in two
subgroups - **Bundled Fonts** (Victor Mono, JetBrains Mono - always present,
loaded from compiled-in bytes) and **System Fonts** (host monospace families); a
host copy of a bundled family is shown once, in the bundled group.

Either group
resolves with zero further config. Symbol/Nerd-font icons - both the Private Use
Area sets and the standard symbol blocks body fonts lack (arrows, power symbols,
Dingbats such as the prompt `❯`, …) - resolve through a bundled **Symbols Nerd
Font fallback chain** (enabled by default). The chain order is **explicit >
bundled > host**, where *bundled* is **two** version-pinned faces - Nerd Fonts
**v3.4.0** then **v2.3.3** - so the glyph pack covers both codepoint eras out of
the box (v3 relocated PUA icons such as the archway `U+F557` and python `U+F81F`
into new slots; the v2 face fills the ones it emptied). The atlas walks the chain
per glyph and rasterizes from the first face that has it, so coverage is the
union of every face: an explicit `ODYTTY_SYMBOL_FONT` / `symbol_font` override
leads, the bundled faces guarantee the out-of-the-box path never depends on
host-installed Nerd fonts, and a host-discovered face can extend coverage at the
tail.

Ordinary spacing glyphs drawn from fallback faces are fitted and centered
inside their one- or two-cell span, including missing ASCII, styled text and
Latin-1. Narrow primary-font cells do not let fallback letters or digits
overlap adjacent cells. Cell metrics, logical text and cursor advances stay
unchanged. Symbol/SYMMAP icons and combining marks keep their overflow
placement; covered primary glyphs keep their original rasterization.

Every host-discovered face in this chain, the color-emoji face, and a
configured `font_weight` face is chosen from a ranked candidate list rather
than a single best match: a candidate that fails to load (unreadable, over
the font-file size cap, or not a font) falls through to the next one, up to
eight load attempts. The host Nerd face ranks the dedicated Symbols Nerd Font
first; each Linux or Windows static-tail hint tries its matching files in
scan order and still adds nothing when its first match is a face an earlier
hint already loaded; color emoji tries fontconfig's answer on Linux, then
files named after a known color-emoji face, then other COLR/CPAL faces; a
weight face that never loads leaves the regular face in place. The body
family's regular and style faces are exempt: they are chosen only among
faces whose metadata was already read and parsed. The runtime per-codepoint
query already tried fontconfig's candidates in order.

`symbol_map` per-range overrides and the settings toggle remain in effect.
`--show-config` reports the live `symbol_fallback` state and the resolved
`symbol_font_source` as the full chain, joined with ` > ` (e.g.
`bundled > bundled > host:<path>`, or `disabled`). The glyph atlas uses one
monospace face for regular text, with bold/italic/bold-italic faces selected
from matching family metadata when they are available.

When a style face is absent,
`StyleFonts::synthetic_mask()` derives a per-face synthesis flag by comparing
loaded `Arc` identities; `GlyphAtlas::set_synthetic_styles` receives those bits
and applies a `SynthTransform` during rasterization - italic via horizontal
shear (tan 12° ≈ 0.2126), bold via double-strike at a sub-pixel embolden offset,
bold-italic by composing both. Real faces always take precedence; synthesis
activates only for genuinely absent slots. The ordinary path remains one base
glyph, plus any resident combining marks, rasterized into its cell or two-cell
slot. Default programming
ligatures and complex-script owner shaping use the bounded, cell-preserving
designs recorded below; complex-text shaping beyond them remains outside this
terminal-grid model.

#### Programming Ligatures

`ligatures` is a default-on presentation setting. Eligible same-style ASCII runs
are shaped with `swash::ShapeContext` and contextual alternates, while the
terminal model retains its source owners and fixed cell positions.
`ligatures = off` restores per-cell Latin/operator glyphs exactly. Contextual
joining (Arabic, Syriac, N'Ko, Mandaic, Adlam, Hanifi Rohingya, and horizontal
Mongolian) and complex-script owner forms follow the separate default-on
`script_shaping` setting (`ODYTTY_SCRIPT_SHAPING`). Each setting applies live
from Settings > Rendering, reachable from the right-click menu. Script shaping
off restores per-cell glyphs for its scripts. Arabic joining and complex-script
owner forms are independent of `ligatures`. Complex-script fallback owner runs
start at the primary face's em size, then fit their actual ink once to the
reserved span and vertical overflow allowance, with a 0.6 scale floor and
clipping beyond it. Tall fallback line metrics do not impose an earlier
reduction. Optional stylistic sets `ss01` and `ss02` (off by default) apply to
ligature shaping. Both switches share the same paths on Linux Wayland, Linux
X11, macOS, and Windows.

The renderer caches deterministic per-row shape plans, bounded to 512 rows, so
unchanged rows are not reshaped in the render hot loop. Contextual atlas entries
are keyed by face and style, shaped glyph identifier, source span, and source
cell anchor. Their ink may span the source cells but is clipped to that span;
shaped advances never move terminal columns. Wide-cell boundaries, style-face
changes, and unsupported runs fall back to the ordinary per-cell path.

Logical cells remain authoritative for cursor placement, copy, search,
selection, synchronized output, and terminal protocol behavior. Selection and
search colors are compositing inputs rather than artificial shaping boundaries,
so they do not split a contextual glyph outline. Each pane shapes independently
inside its own origin and clip rectangle. This keeps the terminal grid stable
even when the selected font lacks the requested alternates.

#### Alternate Zero

`font_zero` (default off) is the one named legibility font feature. When it is
on, each body face (regular, bold, italic, bold-italic) resolves its OpenType
`zero` substitution for a lone `0` once, through the same shaper, and maps `0`
to that glyph for atlas rasterization and coverage. A face whose `zero`
lookup is absent, or that yields anything other than one real glyph different
from the cmap glyph, keeps its cmap glyph. Cell width comes from `M` and cell
height and baseline from the face's ascent and descent, so the control never
changes cell metrics. Contextual shaping sets `zero` to the same value in its
plain and contextual passes, so it neither creates nor removes an overlay. A
toggle re-derives the body faces and rebuilds the glyph atlas and shape-plan
cache through the text-options seam. Symbol fallback, symbol-map override, and
color-glyph faces are unaffected. Other stylistic sets beyond `ss01`/`ss02`
and raw feature tags are not exposed.

#### Bidirectional Text

`bidi_reorder` (default off; `ODYTTY_BIDI_REORDER`; Settings > Rendering >
Bidirectional text; the right-click Reorder Right-to-Left Text toggle, shown
with a check mark while on) draws right-to-left runs in display order. It
stays off by default because of its measured frame cost on plain text (see the
shaping roadmap; Windows and macOS are unmeasured). The primary or alternate
screen is drawn through a display map planned from the visible rows and the
soft-wrapped paragraph above them, each paragraph at its own direction (see
below) and within the plan's row and owner caps, and reused while nothing it
reads changes; an over-cap paragraph keeps the identity layout. The alternate
screen is planned the same way: entering it stamps the current paragraph
properties on every fresh row, so a full-screen program that sends `CSI 8 l`
before entering, or clears the screen after sending it, keeps its own
arrangement, and leaving it restores the primary rows with their own
properties. The current mode and direction that BDSM and SCP select are
terminal-wide: leaving the alternate screen does not restore them,
so a program that leaves in explicit mode leaves the primary screen's next
paragraphs explicit until it, RIS, or DECSTR resets them. Window-level menus,
panels, pickers, dialogs,
and rename fields composite in logical order above the terminal without changing
its display map. Inline text such as IME pre-edit, the search query band, and
status labels returns its painted row to logical order. The tab bar, the rail,
and split-pane chrome draw in logical order. The map is presentation only:
cells, the cursor position, selection endpoints, copy, search, scrollback
export, and every protocol value stay logical. The pointer, mouse reports,
hyperlink hover, the input method anchor, and cursor effects map through the
presented map, so a report names the logical cell drawn under the pointer. The
setting applies live and joins the frame cache key; with it off, no map is
planned and frames are unchanged.

Each paragraph (logical line) also carries the bidi properties of the
terminal-wg BiDi recommendation: implicit or explicit mode and a direction
(default, left to right, or right to left). BDSM sets the mode (`CSI 8 h`
implicit, the default; `CSI 8 l` explicit), and ANSI DECRQM (`CSI 8 $ p`)
reports 1 or 2. SCP sets the direction (`CSI Ps SP k`: 0 or omitted the
terminal default, 1 left to right, 2 right to left); a second parameter other
than 0 is ignored with the sequence, and other first values are ignored. The
terminal keeps a current value and stamps it as the recommendation describes:
at once on the cursor's paragraph when the cursor is at the paragraph's first
position, on a line feed into a new paragraph, and on rows ED 0, 1 or 2, SU,
SD, IL, DL, reverse index or a scroll create. A wrap that joins two paragraphs
keeps the first one's value, and an erase that splits one leaves both halves
with it. The value survives reflow, scrollback, alternate-screen entry and
exit of the primary rows, and snapshots (an optional section written only when
some value is not the default). RIS and DECSTR restore implicit mode and the
default direction. Box mirroring (`?2500`), autodetection (`?2501`), arrow
swapping (`?1243`), and SPD are not implemented and report 0.

While `bidi_reorder` is on, the display follows these properties. A paragraph
takes the properties of its first row, including a first row in scrollback
above the viewport. In implicit mode its paragraph level is 0 for left to
right, 1 for right to left, and for the default direction the `bidi_direction`
setting (`ODYTTY_BIDI_DIRECTION`, Settings > Rendering > Paragraph direction, or
the right-click Left-to-Right Paragraphs, Right-to-Left Paragraphs, and
Automatic Paragraph Direction rows, shown below Reorder Right-to-Left Text while
it is on with a check mark on the current direction; `ltr`, the default; `rtl`;
or `auto`, UAX #9 rules P2 and P3, the first strong character outside isolates,
left to right without one). A right-to-left paragraph starts at the
right edge: logical column 0, and trailing blanks, which rule L1 returns to
the paragraph level, fill the row from the left. In explicit mode the
application has already arranged the text: a left-to-right paragraph keeps
the identity layout, and a right-to-left one is the exact reversal of each row's
owners, every owner at level 1 so mirrored characters draw mirrored, with no
level resolution. Neither takes contextual joining: the runs of every joining
script on an explicit row draw cell by cell. Auto counts as left to right in
explicit mode. Layout padding cells take no part in level resolution and sit at
the row end in the paragraph direction. With `bidi_reorder` off every paragraph
keeps the identity layout whatever its properties; the properties are still
tracked and reported.

A row an image covers keeps the identity layout: every row of a visible
Sixel, iTerm2, or Kitty placement (one row more where a Kitty pixel offset
moves the image into a neighbor) and every reordered row holding a Kitty
Unicode placeholder cell. Images are placed in logical screen geometry and
can span rows, which a per-row permutation cannot keep whole, so image, text,
and pointer stay aligned; text on such a row reads in logical order. This
applies to the single-pane frame and to every split pane.

#### Wide-Glyph Wrap Padding

When a two-column owner does not fit at the right edge, the generated blank
carries layout-padding provenance. It occupies a visual cell but contributes
no logical scalar to search, copy, or transcript export. Both live-grid and
scrollback reflow discard its old layout position before wrapping again.
Typed spaces remain source text, including spaces at a soft-wrap boundary.
Overwrite and erase replace padding with ordinary content. Insert/delete
character edits materialize row padding as ordinary blanks; rectangular copy
materializes padding at the destination. An unattached mark starts a new
source owner rather than attaching to generated padding. Snapshot format v5 and later store ownership flags in
the existing spacer byte and rejects malformed padding at decode.
The same core policy applies on Linux Wayland, Linux X11, macOS, and Windows.

#### Combining Marks

An owner retains its first scalar and up to sixteen extension scalars in source
order. Further extensions start another one-cell owner. An unattached ordinary leading mark also starts a one-cell owner with the mark
itself as source text, without a synthetic space or dotted-circle scalar.
Controls, cursor movement, edits, hard line breaks, and resize terminate the
streaming extension boundary. SGR preserves it. Thai and Lao SARA AM following
a consonant extends the preceding owner to two cells; tone marks and Tibetan
subjoined letters retain their existing widths. Pre-base vowels stay separate.
Snapshot format v5 and later retain the extension boundary and pending-wrap state;
versions 1 through 4 decode with extension disabled and retain their original
four-extension storage limit. The format caps counts before allocating.
Unattached width-zero default-ignorable scalars, including format controls and
variation selectors, occupy zero columns and are still not retained. With an
eligible owner they extend its source text. Ordinary leading marks previously
disappeared and now occupy one cell, without an invented base.
The default 32 MiB snapshot section budget bounds the visible grid by 91 bytes
per maximum-size encoded cell instead of 43, allowing about 368,000 cells.
Devanagari, Bengali, Gurmukhi, Gujarati, Odia, Tamil, Telugu, Kannada, and
Malayalam, Sinhala, Khmer, Myanmar, Chakma, Javanese, Grantha, and Tai Tham
use Unicode 17.0.0 Script,
General_Category, and Indic_Syllabic_Category data. A same-script spacing mark
following a measured letter or a virama/invisible-stacker-linked consonant promotes its owner
to two cells. Further joined consonants remain within those two cells.
Khmer and Myanmar also accept linked Unicode InCB Consonant scalars,
including independent vowels. ZWJ preserves the virama link; ZWNJ prevents the next consonant from joining.
Gurmukhi, Tamil, Sinhala, Chakma, and Grantha terminal width units can cross an extended-grapheme boundary; width
ownership is distinct from segmentation. Khmer U+17A4 and U+17D8 are explicit
one-cell scalar compatibility cases in both ambiguous-width modes. Every other
script follows Unicode 17.0.0 extended grapheme clusters (UAX #29 GB3 to GB13)
plus a generalized virama link: a same-script Consonant after a Virama or
Invisible_Stacker joins the owner, ZWJ keeps the link and ZWNJ breaks it. Such
an owner is as wide as the frozen wcwidth reference measures its scalars, and
never wider than two cells: a cluster measured wider splits where its width
would overflow. Emoji sequences and the groups above keep their own rules, and
zero-width scalars attach as before. Font-backed shaping of
enabled owner groups is presentation only, is described with the renderer's
mark rules below, and never changes these widths. The source bound remains seventeen scalars per owner, with lossless
bounded-owner overflow. Unicode fixtures exercise bounded northern and southern
Indic, Sinhala, Khmer, and Myanmar property subsets, plus bounded northern and Khmer/Myanmar GraphemeBreakTest subsets. The
segmenter passes the whole Unicode 17.0.0 GraphemeBreakTest file; owners
differ from its clusters only at the profile points above, and a test pins
how many lines each one explains.

Chakma, Javanese, Grantha, and Tai Tham use bounded same-script spacing-sign
and linked-consonant owners. Chakma U+11134 (Pure_Killer) has an explicit direct
consonant-link exception. With intervening ZWJ it keeps prior separate owners;
this sequence remains outside the measured-width corrections. Javanese and
Grantha Mc viramas do not promote the base on their own: a following linked
consonant promotes the complete source unit to two cells. The other measured
G6 virama/invisible-stacker links preserve ZWJ and break at ZWNJ. A Tai Tham
spacing sign retained before SAKOT (U+1A60) does not end the stacker's
consonant scan; other scripts keep a retained spacing sign as that boundary. No other
Pure_Killer category or unmeasured script is collapsed into a source owner.

Emoji width ownership uses pinned Unicode 17 emoji data. Listed emoji-style
VS16 bases promote to two cells. Modifier bases with one skin-tone modifier
(optionally preceded by VS16), VS16 keycaps, regional-indicator pairs, and
listed fully qualified RGI ZWJ sequences share one two-cell source owner.
Non-RGI joins and malformed sequences keep separate owners. VS15 does not
demote existing widths; standalone regional indicators remain one cell, and
keycaps without VS16 remain one cell. These compatibility choices differ from
the frozen wcwidth reference. Ordinary trailing combining marks do not undo
an already established width. The seventeen-scalar bound, lossless overflow,
streaming extension, control barriers, logical copy/search and reflow rules
apply to emoji owners. Renderer cluster assembly respects owned spans and
does not combine adjacent flag owners. Font coverage cannot change grid width.

Zero-width combining marks remain stored with their base cell in arrival order.
The monochrome renderer subtracts a resident nonspacing/enclosing mark's
positive font advance from its one-cell pen anchor, keeping its complete ink
over the base instead of clipping it in the atlas gutter. Zero-advance marks,
spacing-mark positions and fitted symbol overrides retain their placement.
The renderer suppresses a
missing-mark tofu fallback, so a missing font glyph cannot obscure the base.
With script shaping on, Arabic harakat on an Arabic letter inside a
joining run of two or more cells are drawn instead by the shaping overlay at
the font's mark-positioned offsets, and only when the run's face maps the base
and every mark on that cell; the monochrome path does not draw them again (see
[`docs/shaping-roadmap.md`](docs/shaping-roadmap.md)). In the other joining
scripts (Syriac, N'Ko, Mandaic, Adlam, Hanifi Rohingya, and Mongolian), marks
of the letter's own script (Joining_Type T in Unicode 17.0.0, and the Mongolian
vowel separator) ride their letter into its joining run the same way;
Inherited marks and marks of another script keep the monochrome path.
A joining run whose letters the text font does not map is shaped with the face
the owner fallback would choose for those letters (a SYMMAP override, the
static chain, or the runtime resolver for its first letter, which must map
every letter): it joins exactly as from the text font, in logical and display
order, and every cell of the run draws through the overlay at the run's size.
A run whose face is still being resolved draws per cell until it resolves.

With script shaping on, each width owner of a tuned script group is
shaped on its own with `harfrust` 0.14.0 (script and horizontal direction
from the content, no language, cluster level 0) and drawn as one
overlay over exactly its one or two cells. The tuned groups are
Devanagari, Bengali, Gurmukhi, Gujarati, Odia, Tamil, Telugu, Kannada, and
Malayalam;
Khmer and Myanmar;
Thai, Lao, and Tibetan;
Sinhala;
Chakma, Javanese, Grantha, and Tai Tham.
The base scalar must belong to one
of those scripts, and every retained scalar to one of them or be ZWJ, ZWNJ, or
a Vedic Extensions mark. Every other script's owner is eligible when it holds
more than one scalar, its base's script is not excluded, and every retained
scalar has the base's script, the Inherited script, or is ZWJ, ZWNJ, or a
Vedic Extensions mark. Excluded: Latin, Greek, Cyrillic, and Common (the
per-cell mark path), Arabic, Syriac, N'Ko, Mongolian, Adlam, Hanifi Rohingya,
and Mandaic (the joining overlay), and Han, Hiragana, and Katakana. The script
table is generated from Unicode 17.0.0 `Scripts.txt` by
`scripts/unicode-script-data.py`. A right-to-left script's owner is shaped
right to left and its glyphs are placed left to right in visual order, which
only matters for an owner of more than one cluster (a Kharoshthi stack). The
shaping face is the first that maps every scalar:
a `symbol_map` override for the base, the style face, then the fallback chain
and runtime resolver for the base. Glyphs keep their shaped pen positions; the
run's ink box is centered in the span when it fits, otherwise scaled uniformly
to fit with a floor of 0.6, and clipped at the span edges below that floor.
Vertical overflow beyond the glyph slot margin scales the same way. A run wider
than its owner's cells borrows the following cell when that cell is blank: the
span is fitted as the owner's cells plus that one, by the same rule. The blank
is a space with no retained scalars, not hidden, not wide, and not under a
color glyph; it lies in the same row and pane, never past the last column, on a
row no image covers and no overlay painter rewrote, outside window chrome, and,
on a reordered row, immediately to the right of an even-level owner. The
cursor cell counts as blank. The borrowed cell keeps its own content,
background, selection, hit target, and copy text; a Block cursor on it redraws
the borrowed ink clipped to the block. Ink never reaches further than that one
cell. Style faces keep synthetic bold and
italic; fallback faces draw without synthesis, as on the scalar path. An owner
without a covering face, with a pending runtime answer, with `.notdef` in its
shaped result, or whose slot does not fit in a full atlas keeps the per-cell
path for that frame. Backgrounds, decorations, selection, search highlights,
copy, search, and widths stay cell-owned. A Block cursor and its outline and
effects cover the complete one- or two-cell owner; a borrowed blank does not
enlarge that owner. Color emoji redraw above the block and below window
overlays. Bars and underlines keep one-cell geometry. A Block cursor on
a shaped owner or on a letter of a joining run redraws that run's shaped
glyphs, clipped to the block, in the cursor's contrast color; under a Latin
ligature it redraws the cell's own glyph. On the per-cell path, a spacing mark
(Grapheme_Cluster_Break SpacingMark, for example U+0903 visarga) of a two-cell
owner draws in the owner's second cell instead of over its base, in the
content pass and under the cursor alike. Runs never cross owners.
Every Indic, Khmer, Myanmar, Thai, Lao, Tibetan, Sinhala, Chakma, Javanese,
Grantha, and Tai Tham fixture row matches HarfBuzz 14.5 exactly, including
Bengali ka, virama, ra, which `harfrust` 0.8.4 shaped differently, and so does
every Balinese, Sundanese, Batak, Buginese, Cham, Lepcha, Limbu, Newa,
Sharada, Tirhuta, Siddham, Takri, Ahom, Tai Viet, old Hangul jamo, Hebrew, and
Kharoshthi row (the last two shaped right to left).
Pixel-oracle comparisons use every row.
A stray mark that starts an owner is shaped with a dotted circle when the
shaping face maps U+25CC and alone otherwise.
Wrapped and rectangular selection copy the base followed by those stored marks.

### Store Cell Attributes Compactly

`Attrs` stores its eight boolean display flags (bold, dim, italic, underline,
blink, strikethrough, inverse, hidden) in a single private `flags: u16`
bitfield. The public API is `&self` getters (`bold()` … `hidden()`) and `&mut
self` setters (`set_bold()` … `set_hidden()`). `Attrs` is 20 B and the live-grid
`Cell` is 92 B; scrollback uses a 28 B `StoredCell` plus a per-line combining-mark
side table, so the grid stays self-describing while ordinary history does not
pay for sixteen empty extension slots per cell. `protected` and `wide_continuation`
remain public `bool` fields on `Cell`. The
hand-written `Debug` impl reads through the getters and emits the same field
names and values as the previous `#[derive(Debug)]` output, so parser-oracle
golden fixtures do not need to change when the representation does - the same
rationale that governs the `protected`-omit and `blink:false`-omit golden
decisions elsewhere.

Font-family resolution matches real OpenType family names. Exact normalized
matches take precedence; a partial name filters to fixed-pitch faces before
selecting the shortest normalized family name, with alphabetical ties, before
choosing regular and style faces. Style
faces prefer normal width before canonical weight, as regular faces do. These
rules apply on Linux, macOS, and Windows; missing styles use the regular face.

Runtime symbol discovery on Linux and other fontconfig hosts runs on one
bounded background worker. Resolver panics and helper deadline or output-limit
failures disable runtime fallback for that session, clear pending work, and
wake windows; subsequent requests return no runtime face. Windows and macOS run
the same worker to resolve script faces (see Windows and macOS script fallback
below); they have no helper process to stall.

Windows and macOS script fallback consults, only after the static chain
(bundled faces, host Nerd face, and the platform symbol tail: Segoe UI Symbol,
Segoe MDL2 Assets, Cambria Math on Windows; Menlo, Apple Symbols, STIX Two Math
on macOS) misses, the stock face list for the codepoint's script. Windows: Segoe
UI then Arial for Hebrew and Arabic; Segoe UI then Sylfaen for Armenian and
Georgian; Nirmala UI for the Devanagari through Sinhala blocks and Chakma;
Leelawadee UI for Thai, Lao and Khmer; Myanmar Text; Microsoft Himalaya for
Tibetan; Javanese Text; Ebrima then Nyala for Ethiopic, N'Ko, Tifinagh and Vai;
Gadugi for Cherokee and Canadian syllabics; and the Sans Serif Collection
(Windows 11) for Grantha, Tai Tham and the Vedic extensions. macOS: SF Hebrew
then Arial Hebrew; SF Arabic then Geeza Pro; SF Armenian; SF Georgian; Kohinoor
then Devanagari Sangam MN; Kohinoor Bangla, Mukta Mahee, Kohinoor Gujarati,
Noto Sans Oriya, Tamil Sangam MN then InaiMathi, Kohinoor Telugu, Noto Sans
Kannada, Malayalam Sangam MN and Sinhala Sangam MN, each followed by its Sangam
MN face where it has one; Thonburi; Lao, Khmer and Myanmar Sangam MN (Noto Sans
Myanmar first for Myanmar); Kailasa; Noto Sans for Javanese, Chakma, Tai Tham,
N'Ko, Tifinagh and Vai; Kefa; Plantagenet Cherokee; and Euphemia CAS then Noto
Sans Canadian Aboriginal. The joining scripts Syriac, Mandaic, Adlam, Hanifi
Rohingya and Mongolian and the shaped scripts Balinese, Sundanese, Batak,
Buginese, Cham, Lepcha, Limbu, Newa, Sharada, Tirhuta, Siddham, Takri, Ahom,
Tai Viet and Kharoshthi use their Noto Sans faces on macOS (Noto Serif for
Balinese and Ahom); on Windows, Ebrima for Adlam, Mongolian Baiti, Leelawadee
UI for Buginese, Segoe UI Historic for Kharoshthi, Estrangelo Edessa (the
optional Syriac Supplemental Fonts feature) then the stock Segoe UI Historic
for Syriac, and the Sans Serif
Collection (Windows 11) for the rest. Grantha on macOS resolves from the
Grantha Sangam MN face, which is face 1 of `Tamil Sangam MN.ttc` rather than a
file of its own; Tamil keeps face 0 of the same file. Candidates are
filename-stem hints under the platform font roots (macOS: System, its
Supplemental folder and Library) with the symbol tail's Regular-first ranking
and eight-candidate cap; a hint that prefixes a sibling script's stem relies on
that ranking and on the coverage check. A face counts only if it maps the
codepoint with a monochrome outline. The font roots are scanned and each face
read on first need on the worker thread, each at most once per run, failures
included, so startup and the render path do not wait. Codepoints outside these
script ranges keep the box and settle at once without queueing the worker. A face absent from a system leaves its script boxed there.
Complex-script owners use the same call, so the chosen face must map every
scalar of the owner and is fitted by the owner em-size rule.

CJK uses the same lazy script lookup when the primary and static fallback
faces miss. For Han, shared CJK punctuation and Bopomofo, Windows tries
Microsoft YaHei, Microsoft JhengHei, Yu Gothic, then Malgun Gothic. For kana
it tries Yu Gothic, MS Gothic, then Microsoft YaHei; for Hangul, Malgun Gothic.
For Han and shared CJK forms, macOS tries PingFang, installed Hiragino faces
in a fixed filename order, then Apple SD Gothic Neo. For kana it tries those
Hiragino faces in the same order, then PingFang; for Hangul, Apple SD Gothic
Neo. This fixed order does not infer a language or choose regional Han
forms from the locale. The corresponding system fonts must be installed;
OdyTTY does not download language font packs, and missing coverage still draws
the missing-glyph box. Existing static-chain providers and terminal cell
widths, cursor movement, selection, copy, wrapping and reflow are unchanged.
Disabling symbol fallback disables this lookup. Linux retains fontconfig
fallback.

Monochrome glyph coverage validates finite positive scales and finite
positions, and refuses pixel bounds larger than 4,096 pixels on either axis
before scan conversion. Degenerate font metrics cannot request an unbounded
coverage allocation. Non-finite contrast and brightness controls use exact
color passthrough. These guards apply on Linux, macOS, and Windows.

Font discovery on Linux honors absolute `XDG_DATA_HOME` and `XDG_DATA_DIRS`
font directories, retaining standard system font roots at lower priority when
not explicitly configured, and checks common profile font directories when
present. It considers at most 64
configured XDG system roots. macOS and Windows keep their platform roots.
Canonical roots and font files are admitted once; exceeding the depth limit
reports truncation without dropping eligible shallower siblings. Directory
entries admitted before the entry bound are sorted by name, but a truncated
directory's admitted prefix follows filesystem order. Custom fontconfig-only
directories are not included in this scan.

Host symbol selection preserves provider-hint priority and prefers explicit
Regular variants, then shorter normalized filename stems within a hint. The
Linux and Windows static symbol tails use the same preference; macOS keeps its
fixed system-tail paths, and its script faces use the same preference. Unloadable faces fall through under the existing
eight-candidate cap. Linux runtime fontconfig candidates use the sorted
fallback list with a Regular-style preference request, filtered by `fc-list`
coverage before the cap, and omit malformed UTF-8 records individually,
so one record cannot discard every usable provider. Windows and macOS do not
run these queries.

The default regression suite uses portable embedded font fixtures for family
and weight selection, proportional-face rejection, symbol precedence and
monochrome format detection. Host inventory and host color-font extras are
marked ignored separately. Refused SVG cache coverage observes actual render
attempts across repeated redraws, not only the number of remembered failures.

Shaping caches validate all four immutable style-face generations before
reusing row plans or owner presentations. A changed face invalidates those
plans and parsed-face entries; clones of an unchanged face keep their cache
identity. Raw collection shaping uses the selected face index, which also
participates in the shaping-cache font fingerprint. Zero-column public snapshots produce
no shaping runs. Terminal cells, logical copy and selection remain unchanged.

### Render Color Emoji

The accepted direction is a separate
premultiplied-RGBA color-glyph path, distinct from the current monochrome
coverage shader. `swash` is chosen for emoji shaping and rasterization: it
covers CBDT/CBLC bitmap strikes (Noto Color Emoji's format on Linux),
COLR/CPAL, and sbix, while providing full cluster shaping - VS15/VS16
selectors, modifier sequences, ZWJ sequences, flags, and keycaps. Font
rasterization remains external per the project boundary; atlas management,
placement, blending policy, fallback routing, and terminal-cell behavior are
OdyTTY-owned. A dedicated `ColorGlyphAtlas` stores premultiplied-RGBA source
pixels keyed by shaped cluster, font identity, and physical cell size alongside
the existing coverage atlas.

Emoji cells sample source pixels directly and are never tinted by SGR
foreground color. Linux font discovery probes fontconfig for Noto Color Emoji;
directory scanning recognizes Noto Color Emoji, Apple Color Emoji, stock
Windows Segoe UI Emoji (`seguiemj.ttf`), and other COLR/CPAL faces, and a
candidate that fails to load falls through to the next. A file not named after
a known color-emoji face is checked for COLR and CPAL through its first face's
table directory only (sfnt or collection magic and each table's byte range
inside the opened regular file), not by reading the whole file. Standalone
files and retained collection faces are capped at 256 MiB; directory-only
collection probes do not apply a whole-collection size cap. Extracted faces
recompute table checksums and the standalone `head.checksumAdjustment`, and
remove signatures invalidated by reconstruction. Font symlinks remain
supported on Linux, macOS, and Windows; all font reads validate the opened
handle's type and length. Rasterization
prefers existing CBDT/CBLC or sbix bitmap strikes, then static COLR/CPAL v0
layers, then COLR v1 Paint graphs, then SVG-in-OpenType documents. The v1
evaluator covers solid fills, gradients, transforms, clips, and composites
while the earlier paths retain byte-identical output. Gradient stops interpolate
in premultiplied linear-light RGB before conversion to the sRGB atlas. Radial
samples without a positive-radius intersection remain transparent. Nondegenerate
sweep samples use an equivalent ray inside the callback interval, including
intervals below zero or above one turn. Outside the interval, pad uses the nearest
boundary and repeat/reflect retain the signed ray parameter. This evaluator is
shared by Linux Wayland, Linux X11, macOS, and Windows. Before either v1 traversal
starts, the glyph's Paint graph is costed once per distinct paint:
a glyph that would expand past 65,536 paint visits, 2^30 raster pixel passes,
or 256 MiB of live raster buffers at its slot size uses the monochrome
fallback. Compatible Segoe glyphs
leave the monochrome fallback on a stock Windows install. An SVG document is
used only for a glyph no earlier source draws; its glyph element, or the whole
document when the root `svg` element carries the glyph id, is fitted into the
same one- or two-cell color slot. Documents are bounded: 1 MiB raw and
after gzip decompression, DTDs refused, 20,000 XML nodes, nesting depth 64,
80,000 nodes once `use`, `href`, and `url(#id)` references are expanded,
reference cycles refused, documents with patterns, filters (including CSS
filter functions), masks, markers, or stylesheet `url(` references refused, and
a document whose raster work would exceed 2^30 pixels or whose live layer and
clip buffers would exceed 256 MiB at its slot size refused before rendering.
No file, network, or embedded image is loaded, scripts and animation have no
effect, and SVG text is not drawn. A refused or empty
document leaves the monochrome fallback, and a key that fails to rasterize is
suppressed while present in the bounded failure cache. Cache clearing permits
a later attempt. When no named or COLR/CPAL face exists, directory discovery
accepts a face whose only color data is an `SVG ` table. VS15 (`U+FE0E`)
forces the text path; VS16 (`U+FE0F`) forces the emoji path; characters with Unicode
`Emoji_Presentation=Yes` default to emoji; others default to text. The
predicate must not claim whole symbol blocks: text-default Dingbats/geometric
markers stay on the monochrome coverage/symbol fallback path.

RGI clusters are
treated as atomic if `swash` shapes them to a single color glyph; unsupported
clusters degrade per-codepoint to the existing fallback path.
Draw order: cell backgrounds → below-text images → coverage glyphs and line
decorations → color emoji glyphs → cursor and overlays. SVG-in-OT glyphs follow
the same boundary rule (rasterization external, placement owned). The delivery
ladder is tracked in [`TODO.md`](TODO.md).

### First Emoji Increment

The first `src/emoji/` increment was a renderer-free probe
module: no atlas, GPU, shader, or core terminal code. Discovery runs in two
stages. First, `fc-match -f '%{file}\n%{family}' 'Noto Color Emoji'` is invoked
directly (limited to one second and 16 KiB of output, so a stalled helper falls
through to the scan instead of delaying the first window); the returned path and family string are checked against a strict
identity predicate (normalized filename or family must contain `notocoloremoji`),
so generic fontconfig substitution fonts are rejected. If fontconfig is
unavailable or returns a non-matching result, a bounded directory scan covers
the standard Linux directories, the macOS system/user font directories, or the
Windows machine/per-user font directories through the shared font scan
described under host font discovery, matching only Noto Color Emoji or Apple Color Emoji by normalized filename
stem. The Windows scan therefore finds no supported stock color face.

When no Noto Color Emoji is found, the module returns `None` and
all downstream code skips the emoji path without error. On a successful find,
the module loads the face as a borrowed `swash::FontRef` and probes: detected
color-table set (CBDT/CBLC, sbix, COLR/CPAL, SVG), OpenType family name string,
and per representative-sequence records: shaped glyph ids, cluster structure
(source byte range, advance, ligature/complex flags), and per-sequence fallback
outcome (`Resolved` when any shaped glyph id is non-zero, `MissingGlyph`
otherwise). Default tests are hermetic (temp-dir filename discovery, fixed
sequence list, non-color format detection for a monospace outline font).

The host-dependent full probe is `#[ignore]`-gated. Run it with:

```console
cargo test emoji -- --ignored
```

The test exits cleanly when the font is absent.

### Second Emoji Increment

`src/emoji/color_atlas.rs` adds the OdyTTY-owned
`ColorGlyphAtlas`: a grow-only `Rgba8Unorm` atlas for premultiplied source
pixels, keyed by `(font identity, glyph-or-cluster id, physical px size,
scale, cell span)` rather than by character. Insertion requires matching key
and bitmap spans. Both atlas dimensions must fit the bound device limit;
oversized atlases decline lookups and inserts while preserving resident data.
The texture built for such an atlas is clamped to the limit and holds only its
in-limit corner, so construction neither panics nor raises a GPU validation
error.
Growth stops at the last complete page within the limit. Slots span one or
two terminal cells; wide color glyphs draw once from the lead cell and
continuation cells emit nothing.
The native renderer owns a dedicated color-glyph texture, vertex buffer, WGSL
shader, and premultiplied-alpha blend state. At this increment the segment
received no live runs because the real decoder had not yet supplied decoded
swash glyphs, but synthetic tests pinned the atlas bookkeeping, UVs, dirty
revision, pass ordering, and wide-cell contract. The third increment below
activates the live path.

Selection/search backgrounds render under color glyphs; OdyTTY does not tint or
recolor source emoji pixels with SGR foreground colors.

### Third Emoji Increment

`src/emoji/render.rs` activates the first live color emoji
path for Linux Noto Color Emoji CBDT/CBLC bitmaps. `EmojiRasterizer` discovers
the Noto face, shapes each eligible terminal-cell grapheme with `swash`, renders
single-glyph color bitmaps with best-fit strike selection, scales/centers them
into the one- or two-cell atlas slot, and premultiplies RGBA before insertion.
VS15 (`U+FE0E`) forces the text/coverage path; VS16 (`U+FE0F`) and default
emoji-presentation codepoints request color. The default presentation gate uses
the Unicode property ranges rather than whole Dingbats/Misc Symbols blocks, so
text-default markers such as `U+2731` and `U+25CF` remain eligible for normal
monochrome font fallback.

The native renderer computes runs
from the snapshot before coverage-atlas insertion, skips normal monochrome
foreground quads only for resident color runs, uploads dirty color-atlas pixels,
and draws the dedicated color segment in the established draw order. If
discovery, shaping, bitmap rendering, color-face coverage, or atlas insertion
fails, no color run is emitted and the existing coverage/fallback path remains
visible.

### Fourth Emoji Increment

The live color path shapes source-owned multi-codepoint emoji clusters within
their actual grid span. For legacy snapshots with independent component cells,
it still reconstructs bounded clusters before shaping. Flags are assembled from
adjacent regional indicators, skin-tone sequences from the base emoji plus
modifier cell, keycaps from the base cell's VS16/keycap combining marks, and
ZWJ chains from successive cells whose graphemes carry trailing ZWJ marks. A
cluster that shapes to one nonzero Noto color bitmap glyph is inserted into the
atlas with a `ColorGlyphId::Cluster` key and draws once from the owning cell,
using a one- or two-cell atlas slot while recording every source column whose
foreground should be suppressed. If shaping or color bitmap rasterization does
not resolve, no cluster run is emitted; the existing per-cell coverage/color
fallback remains visible.

Exact digit, `#`, or `*` plus VS16 plus U+20E3 keycaps shape without VS16
unless the color font's ligature consumes the selector. This lets a font that
maps VS16 but ligates only base and keycap, such as Apple Color Emoji, draw
the keycap in color while preserving explicit base-plus-selector-plus-keycap
substitutions. Probe diagnostics and live rendering use the same input seam
and retain the original source byte range. Logical text, two-cell ownership, cache identity,
and monochrome fallback remain unchanged. Missing ligatures still fall back.
The shared path applies on Linux Wayland, Linux X11, macOS, and Windows;
color coverage depends on the selected font.

### Bound Emoji Atlas Capacity

`ColorGlyphAtlas` holds at most 16,384 resident color glyph/cluster slots,
four times the former 4,096 limit. It uses 16 columns and grows in complete
four-row pages. Both texture dimensions stay within the active device limit;
the CPU bitmap is also capped at 256 MiB. Checked size arithmetic and fallible
reservation precede allocation and growth. Zero, overflowing, over-budget or
device-incompatible initial cell geometry declines color residency and uses a
transparent 1x1 texture, preserving cell metrics and monochrome fallback.
Startup and scale/font rebuilds use the same device-bound constructor.

The 256 MiB color budget preserves the separate RGBA cache's admitted
capacity; the 192 MiB monochrome budget bounds its separate coverage cache.
Each ceiling bounds one CPU bitmap and the equally sized GPU texture,
not total process or device memory. CPU reallocation can temporarily retain
old and new buffers. GPU growth recreates the texture and uploads the entire
bitmap, so old textures and upload staging also add temporary memory.
CPU admission or reservation failure preserves monochrome fallback. GPU
allocation and upload failures use the renderer's existing GPU error handling;
they do not provide a guaranteed per-glyph monochrome fallback.

At a slot, bitmap or device limit, a new insertion returns
`ColorGlyphAtlasError::Full`; existing compatible slots stay lookupable,
no slot is overwritten, `revision` is unchanged, and a failed insert does not
mark the atlas dirty. The renderer omits refused color runs and leaves fallback
rendering visible. No eviction policy is added. The bound applies on Linux
Wayland, Linux X11, macOS and Windows; this is a capacity change, with no
measured performance claim.

Settings path pickers include hidden directories and matching hidden files on
Linux, macOS and Windows. Symlinks use their target type while retaining the
selected path; broken links are omitted. Display labels omit controls and
default-ignorable Unicode scalars without changing the selected path. Listings
show an inert notice when the 1,024-entry limit is reached. Keyboard selection
stays visible in short viewports, with entries taking priority over headings.

Saved layout and profile filenames share a portable Windows device-stem rule.
New layouts prefix reserved stems with an underscore, including superscript
numbered COM/LPT ports and conservative COM0/LPT0 handling. Existing COM0/LPT0
regular layout files remain listed, openable and deletable under their original
names. Saving a colliding legacy name asks to replace, then writes the safe
name and removes the unchanged legacy file. Names containing non-ASCII
visible text compare by exact scalar identity, preserving distinct emoji and
script forms. ASCII labels equal after removing ZWJ, ZWNJ, VS15 and VS16 share
the replace check; the new stored name keeps those characters. Collision scans
examine at most 1,024 folder entries, counting
non-layout entries too. A folder above that limit refuses every save, including
a new name, because the collision check is incomplete. Profiles retain
ASCII-only validation and reject reserved stems.
Layout names retain ZWJ, ZWNJ, VS15 and VS16 after visible text. Leading
modifiers, bidi controls, other default-ignorables and Unicode line/paragraph
separators become underscores.

Saved-layout schema versions must be whole unsigned 32-bit numbers in their
original decimal spelling. A fractional literal that rounds to a supported
version is refused as malformed on Linux, macOS and Windows. Equivalent whole
number spellings remain accepted.

Layout preparation validates the directory without scanning or repairing sibling
files. Load, save and delete enforce the sensitive-file policy on their own
target; one stray JSON directory or symlink cannot disable other layouts.
A workspace save reports a refused save if its target closes during the
collision dialog or name prompt. A Delete Layout row without a captured file
identity refuses deletion and reports that verification was unavailable; it
does not claim the file is absent. These notices apply on Linux, macOS and
Windows.

Desktop notification helpers use a ten-second timeout with kill and reap.
Windows toast requests distinguish the four application-owned notification
kinds through fixed scripts; terminal-authored text never enters those scripts.

The profile editor preserves environment value whitespace, including values
made entirely of spaces. Empty values still require completing or clearing
the row. Schema length, NUL and secret validation remains enforced. Profile
form theme suggestions retain all built-ins and examine at most 1,024 user
theme-directory entries before filtering or sorting. Typing a valid theme
name remains available beyond the suggestion bound. These rules apply on
Linux, macOS and Windows.

Quick-terminal settings metadata classifies `quick_terminal_edge` and
`quick_terminal_animation` as fixed choices. Settings > Sessions lists exactly
`top`, `bottom`, `left`, `right` and `slide`, `instant`, respectively. Both
remain startup-only on Linux, macOS and Windows.
