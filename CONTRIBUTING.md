# Contributing to OdyTTY

The [build tools for each platform](docs/install.md#install-the-build-tools) are
listed in the install guide.

Windows source builds and tests need the explicitly staged native runtime.
Use PowerShell 7.4 or later and .NET SDK 10.0.100 to run
`scripts/conpty-runtime/Prepare.ps1 -Destination ./target/verified-conpty`, then
`scripts/conpty-runtime/Stage.ps1 -Runtime ./target/verified-conpty -Destination
@('./target/debug', './target/debug/deps', './target/release')`.
CI uses these same helpers. Cargo builds stay independent of native downloads.
Runtime updates must change all native hashes, the exact package allowlist,
notices and inventory together, repeat signature and native transport/package
checks, and retain explicit unknown source-build provenance where applicable.
RustSec covers the Rust dependency graph; maintain the native runtime's
publisher advisory and version checks separately.

OdyTTY is developed in the open in a public repository. These are the working
conventions for changes and commits. See the [`DEVLOG.md`](DEVLOG.md) index for
the monthly development record, [`TODO.md`](TODO.md) for the milestone
checklist, and [`SPEC.md`](SPEC.md) for durable product/architecture decisions.

## Contents

- [Quick guide](#quick-guide)
- [Project status and contributions](#project-status-and-contributions)
- [Reporting bugs and coordinating fixes](#reporting-bugs-and-coordinating-fixes)
- [Developer Certificate of Origin (DCO)](#developer-certificate-of-origin-dco)
- [Scope discipline](#scope-discipline)
- [Ownership boundary](#ownership-boundary)
- [Module map](#module-map)
- [Platform targets and the per-platform backend pattern](#platform-targets-and-the-per-platform-backend-pattern)
- [Test battery](#test-battery)
- [Pre-commit gate](#pre-commit-gate)
- [Public repository safety](#public-repository-safety)
- [Commit, push, and devlog cadence](#commit-push-and-devlog-cadence)
- [Visual-enhancement contributions](#visual-enhancement-contributions)
- [Adding a built-in theme](#adding-a-built-in-theme)
- [Performance benchmarks](#performance-benchmarks)

## Quick guide

Choose the route that matches the work:

- **OdyTTY behaves incorrectly:** search open and closed issues, then use the
  [bug-report form](https://github.com/ghreprimand/odytty/issues/new?template=bug_report.yml)
  with a minimal reproduction and sanitized diagnostics.
- **You want to propose a feature, refactor, or substantial documentation
  change:** use the
  [change-proposal form](https://github.com/ghreprimand/odytty/issues/new?template=change_proposal.yml)
  and wait for scope agreement before beginning substantial implementation.
- **You have a usage, configuration, packaging, or contribution question:**
  check the [documentation index](docs/README.md), then use the
  [question form](https://github.com/ghreprimand/odytty/issues/new?template=question.yml)
  if the answer is still unclear.
- **You want to implement an accepted issue:** comment on that issue to
  coordinate, keep the patch focused, follow the test and DCO requirements
  below, and open a pull request that links the issue.
- **You found a security vulnerability:** use GitHub's
  [private vulnerability report](https://github.com/ghreprimand/odytty/security/advisories/new),
  never a public issue.

OdyTTY does not require a contributor vouch. Agreement is about the proposed
scope, not the contributor's identity. The issue tracker is the single public
coordination queue; GitHub Discussions and the Wiki are intentionally disabled
so questions, proposals, decisions, and maintained documentation do not split
across duplicate surfaces.

## Project status and contributions

OdyTTY is a maintainer-led project with a specific design vision (see
[`SPEC.md`](SPEC.md)). Contributions are welcome within
that vision - the project is developed in the open, and outside eyes make it
better.

The lowest-friction contributions, likely to land quickly:

- **Bug reports** - especially terminal-compatibility findings (an application
  that misbehaves in OdyTTY but not elsewhere, with a reproduction) and
  anything from daily use on Windows or macOS, where real-hardware reports are
  particularly valuable.
- **Bug fixes with a test.**
- **Documentation corrections.**
- **Built-in themes** - see [Adding a built-in
  theme](#adding-a-built-in-theme) below for the recipe.

For anything larger, use the
[change-proposal form](https://github.com/ghreprimand/odytty/issues/new?template=change_proposal.yml)
and ask before writing code, so effort isn't sunk into something that won't
land. The design vision and the
owned-core boundary are not up for renegotiation by PR: changes that stray
from [`SPEC.md`](SPEC.md), the roadmap ([`TODO.md`](TODO.md),
[`docs/full-build-roadmap.md`](docs/full-build-roadmap.md)), or the ownership
boundary will be declined regardless of quality. Review is
best-effort - small, self-contained changes get reviewed fastest; large
unsolicited changes may wait.

If you want to take OdyTTY in a different direction, **fork it** - that is
what the license is for. The code is GPL-3.0-only; the OdyTTY name and
branding are not (see the README license note), so a fork should ship under
its own name.

Security vulnerabilities are different: please do **not** open a public issue
for one. See [`SECURITY.md`](SECURITY.md) for private reporting.

## Reporting bugs and coordinating fixes

Use the
[public bug-report form](https://github.com/ghreprimand/odytty/issues/new?template=bug_report.yml)
for non-security defects. It asks whether the reporter wants to implement the
fix:

- `yes - confirm approach` means the reporter wants to contribute a fix after
  agreeing on the approach and scope with a maintainer.
- `maybe - guidance wanted` means the reporter is interested but needs guidance
  before deciding whether to implement it.
- `no - report only` means no contributor implementation is planned and the
  report is available for someone else to address.

An expressed intent is a coordination signal, not an automatic assignment.
When a contributor is actively pursuing an agreed approach, maintainers avoid
starting a duplicate implementation and coordinate changes through the issue.
Maintainers may take an urgent correctness or release-blocking fix when delay
would put users or a release at risk; when practical, they will state that in
the issue before starting so effort is not duplicated.

## Developer Certificate of Origin (DCO)

OdyTTY uses the Developer Certificate of Origin (DCO) for outside
contributions - the same mechanism used by the Linux kernel and many major
open-source projects - instead of a Contributor License Agreement (CLA). By
signing off a commit, you certify that you wrote the patch or have the right to
submit it under the project's license.

**How to sign off:** pass `-s` to `git commit`:

```sh
git commit -s -m "your commit message"
```

This appends a line to the commit message:

```
Signed-off-by: Your Name <your@email.com>
```

The sign-off name and email must match your commit author identity. All
contributions are accepted under **GPL-3.0-only**; contributors retain
copyright on their own contributions.

The full DCO 1.1 text is reproduced below for reference:

```
Developer Certificate of Origin
Version 1.1

Copyright (C) 2004, 2006 The Linux Foundation and its contributors.

Everyone is permitted to copy and distribute verbatim copies of this
license document, but changing it is not allowed.


Developer's Certificate of Origin 1.1

By making a contribution to this project, I certify that:

(a) The contribution was created in whole or in part by me and I
    have the right to submit it under the open source license
    indicated in the file; or

(b) The contribution is based upon previous work that, to the best
    of my knowledge, is covered under an appropriate open source
    license and I have the right under that license to submit that
    work with modifications, whether created in whole or in part
    by me, under the same open source license (unless I am
    permitted to submit under a different license), as indicated
    in the file; or

(c) The contribution was provided directly to me by some other
    person who certified (a), (b) or (c) and I have not modified
    it.

(d) I understand and agree that this project and the contribution
    are public and that a record of the contribution (including all
    personal information I submit with it, including my sign-off) is
    maintained indefinitely and may be redistributed consistent with
    this project or the open source license(s) involved.
```

## Scope discipline

- Keep changes small and reviewable, tied to a milestone in [`TODO.md`](TODO.md).
- Preserve the separation between terminal correctness (the owned core) and the
  visual experience layer. Visual experiments must not destabilize core
  behavior.
- Prefer adding deterministic tests for new terminal behavior over manual checks.
- Keep source files below 2000 lines (enforced by the production-file guard). Prefer new focused modules
  over growing large files; extract large test suites into sibling test files
  named `{module}_tests.rs`.
- Give every new source file the mandatory license header. Each `.rs` file
  under `src/`, `tests/`, `benches/`, `build_support/` and `fuzz/` (and the root
  `build.rs`), and each `.wgsl` under `src/`, must have
  `// SPDX-License-Identifier: GPL-3.0-only` as its literal first line. Each
  `.py` file under `scripts/`, `.github/scripts/` and `tests/` must have
  `# SPDX-License-Identifier: GPL-3.0-only` as its first line, or its second
  after a shebang. The `source_files_carry_gpl_spdx_header` test in
  `tests/license_headers.rs` fails `cargo test` otherwise, so a new module or
  `{module}_tests.rs` file without it reports a "missing GPL SPDX header"
  failure. The shipped installers and packaging manifests under `dist/`,
  workflow YAML and TOML configuration are outside the check.

## Ownership boundary

Every byte from the PTY to the glyph quad passes through OdyTTY-owned code.
Changes to `src/pty/`, `src/parser/`, `src/core/`, `src/grid.rs`, and the
GPU shaders in `src/shaders/` must preserve that boundary - no new
terminal-semantic dependencies belong inside it. External crates for font
rasterization, GPU API, windowing, clipboard transport, and Unicode width data
are acceptable below the product line but must not own terminal semantics. See
[`SPEC.md`](SPEC.md) for the full ownership boundary statement.

## Module map

The principal ownership lanes of the source tree are:

| Path | Responsibility |
|------|---------------|
| `src/parser/` | Clean-room VT parser: segmenter, state machine, action dispatch, driver. No external parser crate. |
| `src/core/` | Terminal model, screen, grid state, SGR/mode dispatch, protocol handlers (Kitty, Sixel routing, query, rect ops, search). Core never imports windowing, GPU, or rendering code. |
| `src/grid.rs` + `src/grid/` | Render geometry and color resolution: backgrounds, glyphs, decorations, cursor/selection/search overlays, inverse/dim/minimum-contrast handling, and image/emoji ordering seams. |
| `src/text.rs` + `src/text/` + `src/atlas/` | Font discovery and resolution plus glyph rasterization: R8 and RGBA atlas, coverage/subpixel paths, synthetic bold/italic, and the symbol fallback chain. |
| `src/native/` | GPU renderer (`gpu.rs`, `gpu/`), event loop (`app/mod.rs`), settings panel and overlays (`settings_panel/` directory, `overlay.rs`, `theme_builder.rs`), selection, search, input/keybindings (see [`docs/keybindings.md`](docs/keybindings.md)). |
| `src/shaders/` | WGSL shader sources (`cell.wgsl`, `cell_subpixel.wgsl`, `bloom.wgsl`, `background_image.wgsl`, `cursor_glow.wgsl`, `cursor_streak.wgsl`) consumed by the `src/native/` renderer. |
| `src/theme/` | `Theme` struct, `.theme` file format and parser (`spec.rs`), built-in registry (`builtins.rs`, `builtins/`), contrast validation, live reload. |
| `src/settings/` | `Settings` struct, config file round-trip, live reload, atomic writeback, `SettingInfo` inventory for the in-app panel. |
| `src/color.rs` | Perceptual color primitives: sRGB ↔ linear transfer, OKLab/OKLCH conversions, `dim_perceptual`, `mix_oklab`, `enforce_min_contrast`. Single source of truth for the sRGB transfer. |
| `src/pty/` | Owned PTY layer. `mod.rs` is the platform-neutral `PtySession` contract; `unix.rs` (`#[cfg(unix)]`) is the rustix/termios backend (openpt/grantpt/unlockpt, TIOCGPTPEER, TIOCSWINSZ, session-leader spawn); `windows.rs` (`#[cfg(windows)]`) is the ConPTY backend (CreatePseudoConsole + CreateProcessW). See the per-platform backend pattern below. |
| `src/session_host/` | Detached-session subsystem: host process and socket lifecycle, wire protocol, snapshot envelope. Deliberately kept outside `src/native/`; the `attach` launcher reattaches a live native window to a running host. |
| `src/ssh_config.rs` + `src/connection_hosts.rs` | Connection substrate for the connection manager: name-only host import (alias/HostName/User/Port - never key material), gated behind `ssh_config_hosts` (default off). |
| `src/paths/` | Interactive-paths engine: path/URL detection, `:line:col` editor jump, bareword and image span recognition. Wired live through `src/native/app/interactive_paths.rs`; inert until the `interactive_paths` master gate is on. |

All visual settings flow through the `src/settings.rs` facade and its
responsibility-focused `src/settings/` modules, with `Settings` re-exported to
the renderer; the core is never aware of them.

## Platform targets and the per-platform backend pattern

OdyTTY builds on three targets, each on its own CI runner, and **all three are
blocking regression gates**: `ubuntu-latest`, `macos-latest`, and
`windows-latest` (`.github/workflows/ci.yml`). Linux is the primary target;
macOS and Windows must stay green for a change to merge.

The CI matrix is the enforcement, not discipline: Windows-specific code is
`#[cfg]`-gated, so it is physically absent from a Linux/macOS build and cannot
regress those targets. The invariant the matrix protects is that the Linux/macOS
byte path is unchanged across the port - verified by the same lib-test suite
passing identically on every leg.

**The per-platform backend pattern.** When a subsystem genuinely differs by OS,
follow the PTY layer as the template rather than scattering `#[cfg]` through
shared code:

1. Define a **platform-neutral contract** in a `mod.rs` (`src/pty/mod.rs` - the
   `PtySession` surface, the `Box<dyn Read + Send>` / `Box<dyn Write + Send>`
   erased I/O, the shared enums).
2. Put each OS implementation in its **own sibling file** gated at the module
   declaration: `src/pty/unix.rs` (`#[cfg(unix)]`), `src/pty/windows.rs`
   (`#[cfg(windows)]`). `mod.rs` `#[cfg]`-selects and re-exports the right
   `PtySession` so **no call site changes** - consumers import
   `crate::pty::PtySession` and never see the backend.
3. Adding a future platform = add `src/pty/<os>.rs` implementing the same
   contract surface, plus one `#[cfg]` arm in `mod.rs`. No consumer edits.

Two corollaries from the Windows port worth reusing:

- **Keep pure code cross-platform; gate only the OS boundary.** Wire protocols,
  CLI argument *parsing*, and shared enums (e.g. keybind variants) stay ungated
  so `--help` text, the keybind catalog, and their tests are byte-identical on
  every OS; gate only the *execution*/transport that actually touches the OS,
  and print a clean "not supported on <os> yet" rather than panicking.
- **Runtime correctness ≠ compilation.** Path/resource resolution can compile on
  every OS while behaving wrong on one. Anything that resolves a config dir, temp
  dir, or font dir needs a per-OS `#[cfg]` arm (XDG/POSIX vs `%APPDATA%`/`%TEMP%`/
  `%WINDIR%\Fonts`) and must be verified to actually *function*, not just build.
  See the Cross-Platform Architecture section in [`SPEC.md`](SPEC.md) for the current arms.

A practical CI note: line-ending normalization is pinned by `.gitattributes`
(`* text=auto eol=lf`) so text fixtures (e.g. `.wgsl` shader sources split on
`\n` in tests) check out LF on Windows runners too.

### Application icons

Two distinct icon paths, do not conflate them:

- **`.exe` file icon** (Explorer/taskbar on the executable): a build-time PE
  resource embed in `build.rs` via the `winresource` `cfg(windows)` build-dep,
  from `dist/windows/odytty.ico`. Regenerate the multi-resolution `.ico` from
  the 1024 master if the art changes:
  ```sh
  python3 -c "from PIL import Image; s=Image.open('dist/macos/odytty-1024.png').convert('RGBA'); s.save('dist/windows/odytty.ico', sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(128,128),(256,256)])"
  ```
- **Runtime window icon** (title-bar + Alt-Tab/taskbar on Windows and X11;
  no-op on macOS/Wayland): `src/native/window_icon.rs` `include_bytes!`s the
  256×256 hicolor PNG (`dist/icons/hicolor/256x256/apps/io.unfinished_works.odytty.png`),
  decodes it via the `image` crate to RGBA8, and builds a `winit::window::Icon`.
  Any decode failure yields `None` (logged), never a panic - a bad icon must
  never block window creation. The PNG (~7 KB) is embedded in the binary on all
  platforms.

## Test battery

Headless native tests distinguish tab positions from pane identity. Helpers
named `tab_*_at_position_for_test` resolve the focused pane of a tab in the
active workspace. `all_session_tokens_for_test` enumerates every split leaf
across every workspace; pair those tokens with pane observations rather than
position-based tab switching. A missing pane returns `None`, so attention and
profile assertions must establish that their owner exists before checking its
state. These test contracts apply on Linux, macOS and Windows.

Linux CI installs Mesa Vulkan drivers, zsh, and fish, then runs
`bash scripts/ci-validation.sh`. This required check selects a software Vulkan
adapter and verifies execution markers for the library's headless GPU tests
(shader, pipeline, image, overlay and readback tests, listed in the script)
and four quoting tests in each of bash, zsh, and fish. Missing prerequisites,
missing execution markers, and failed assertions fail the check. Those GPU
tests acquire their device through `src/native/test_support/gpu_device.rs`,
so a new one shares this policy and belongs in the script's list. Two keep
their own setup: the GL sibling-device test and the dual-source subpixel
shader test (it needs an optional adapter feature and skips without it).

The GL sibling-device test, `gl_sibling_release_preserves_drawn_pixels`, is
manual. It is ignored by default and no CI lane runs it on any OS, because it
needs a working headless EGL/GL adapter. Run it on such a host with:

```sh
cargo test --locked --lib gl_sibling_release_preserves_drawn_pixels -- --ignored
```

It is the only test of the shared GL presentation device path, and it covers
the release case; the branches that refuse a lost device or mismatched
requirements have no automated test.

The integration tests in `tests/gpu_composite_smoke.rs` cannot reach the
library's test helpers, so they read `ODYTTY_REQUIRE_GPU_TESTS` themselves: with
it set to `1` (the only value that counts; `0` or empty leaves it off) they select the software Vulkan adapter, and a missing adapter or HDR
render format fails the test instead of reporting unavailable-hardware. The
script runs them in a second `cargo test` invocation and checks their execution
markers in the same way (`composite_names`).

macOS and Windows run a three-test availability smoke of the library GPU tests
instead of the full list; the policy test requires each of its names to be in
the script's list. Their full suites run the rest.

Outside this check, these GPU and quoting tests emit named `VALIDATION_SKIP`
lines for unavailable GPU prerequisites or Unix shells. Use
`cargo test --locked -- --show-output` to retain
those lines; the Rust harness still reports an early-returning test as `ok`,
so that count alone does not establish execution. Dedicated CI validation steps
retain successful test output on Linux, macOS, and Windows. Unix shell round trips
are not compiled on Windows; GPU validation there uses available adapters.

Shell-integration helpers, file-drop shell probes and Unix PTY smoke-test
children use the shared child-directory fixture. The CLI live-session-host test
re-executes in a child with the same private directories. It supplies private HOME, XDG config/data/state/cache,
APPDATA, LOCALAPPDATA, USERPROFILE and history paths without mutating the parent
environment. Explicit shell startup fixtures override their HOME or ZDOTDIR
after those defaults. The fixture stays alive until the child exits and removes
its state on normal return or unwind. Native Windows spawning retains its
existing console-window policy.

Native tab-bar keyboard and pointer persistence tests own scratch config files,
verify the saved value and preserve existing comments. A subprocess regression
runs keyboard edit-and-save, four tab-bar seam releases and the hidden-top-bar
rail release, plus the background-tab input responsiveness case, with private
inherited platform directories. It verifies
that those directories stay untouched. This fixture policy applies on Linux,
macOS and Windows. Windows subprocesses use the console-window suppression
helper; production settings paths remain unchanged.

Test-owned scratch folders live under the platform temp directory and are
removed by a guard on every path, including a panic. The one folder shared by a
whole test process (its config, state, and child home base) cannot have a
guard, so the process removes it from a C `atexit` handler on a normal exit or
a failed run. A process killed by a timeout or signal still leaves that one
folder behind. CI runs the suite through `tests/check_temp_dir_leaks.py`, which
points `TMPDIR` (Linux, macOS) or `TMP` and `TEMP` (Windows) at a private
directory and fails when anything remains in it afterwards; run
`python3 tests/check_temp_dir_leaks.py -- cargo test --locked` to reproduce. On
macOS the private directory sits under `/tmp`, because the per-user temp path
leaves little room for a socket path.

GPU driver shader caches are isolated the same way. The headless GPU fixtures
point `MESA_SHADER_CACHE_DIR` and `__GL_SHADER_DISK_CACHE_PATH` at a folder
inside the test process's own base before the first `wgpu::Instance`, because a
driver fixes its cache location when it initialises (`XDG_CACHE_HOME` is left
alone, since fontconfig also reads it); the GPU smoke test binary uses a folder
under the build output. The same runner snapshots the real cache folders and
fails the Linux leg if a file there was added or changed: `~/.cache/nvidia`,
`~/.nv`, and the Mesa `mesa_shader_cache` folders (under `XDG_CACHE_HOME` when
set). On Windows the drivers use `%LOCALAPPDATA%\D3DSCache` and the NVIDIA
`DXCache` and `GLCache` folders, and on macOS the Metal compiler cache under
`getconf DARWIN_USER_CACHE_DIR`; the environment cannot redirect those, so the
runner reports writes there without failing. Running a bare `cargo test` outside
the runner still redirects the Mesa and NVIDIA variables from inside the test
process, but the runner is what proves nothing leaked.

The test run may also populate fontconfig's own user cache (under
`XDG_CACHE_HOME`, or `~/.cache/fontconfig`) on a host that has never run
fontconfig. That cache is a deterministic index of the installed font
directories, not test output; it is left in place and is not checked for leaks.

Linux CI also installs Xvfb, xauth and the X11 keyboard runtime
`libxkbcommon-x11-0` and runs `bash scripts/ci-display.sh`.
The separate virtual-display check requires the event-loop proof population to
report executed cases and zero unavailable cases. It preserves failed assertions
and does not retry them on another backend. Without Xvfb, a local run can use
an isolated headless Weston instance. These checks establish Linux X11 or Wayland
proxy-backed execution, not acceptance on a physical display. On macOS, where
AppKit requires the event loop on the main thread, the same cases run against a
discarding wake handle, so their model, key-path and session assertions execute
there but nothing about a real loop's wakeups is checked; Windows uses its
existing native event-loop tests. The ordinary full-suite step remains
unchanged.

Headless GPU fixtures retain one process-lifetime instance per backend set.
Native fixtures serialize their full GPU lifetime, including setup, draws and
handle teardown, while each test owns its device, queue, textures and error
scopes. Creation serialization alone does not exclude driver stalls between
concurrent device lifetimes. The composite integration tests retain their own
instance and apply the same lifetime rule in their separate process. The
explicit GL sibling-release fixture keeps its distinct instance flags and runs
separately. These fixture ownership rules apply on Linux, macOS and Windows.

The default `cargo test` run is bounded and deterministic. Platform-gated cases
and PTY smokes that need optional host applications report unavailable or
skipped work separately from executed assertions: a test that cannot run for
want of a GPU adapter, a color-emoji font or a host program prints a fixed
`odytty-test-outcome: unavailable-hardware ...` line with a running count and
returns, so the skip is visible in the captured output and is never read as a
pass of its assertions. The pixel suites use the compiled-in text face and are
never skipped for want of a font. Integration test buckets
include:

- `mouse_protocol` - mouse-tracking protocol coverage.
- `pixel_smoke` - compositor checks across its module set.
- `protocol_fuzz_*_smoke` - quick fuzzer tiers.
- `pty_alt_screen_smoke` - PTY-backed alternate-screen behavior.
- `emoji_pixel_smoke`, `boxdraw_pixel_smoke` - emoji and box-drawing rasterization.
- `transcript_smoke` - headless core transcript replay, plus one ignored live-PTY
  capture check.
- `cli` - command-line surface.

Most of the PTY-backed suite runs in the default `cargo test` (e.g.
`pty_alt_screen_smoke`). Two live-PTY tests need a real PTY and are `#[ignore]`d:
the `transcript_smoke` live-capture check and the clipboard-paste test. Run them
by name, for example `cargo test -- --ignored transcript_smoke`. A bare
`cargo test -- --ignored` runs far more than those two: the ignored tests
also include the deep-fuzz tiers and the multi-gigabyte measurement harnesses, so
prefer naming the specific case rather than sweeping the whole ignored set.

**Pixel-smoke discipline.** `tests/pixel_smoke/` (a directory binary: entry
`main.rs` plus its test modules) rasterizes the real `grid::build_vertices*`
geometry through a headless CPU compositor and asserts structural invariants:

- blank-cell purity
- glyph ink within bounds
- inverse fg/bg swap
- dim luminance drop
- underline/strikethrough rows
- box-drawing seam continuity
- wide-char single-draw
- bar-cursor stripe

The plain/fast profile must stay **byte-identical** when `render_quality=plain`
and relevant feature opt-outs are selected. Default-on readability and identity
settings need explicit identity or bounded-effect coverage. Add a pixel-smoke
case for any default-path change.

**Deep fuzz tiers.** `tests/protocol_fuzz.rs` has `#[ignore]`-gated protocol
tiers that run at 40 000 iterations. Run them before touching the parser or core
protocol handlers:

```sh
ODYTTY_FUZZ_ITERS=40000 cargo test --test protocol_fuzz -- --ignored --nocapture
```

Each fuzzer prints a `fuzz-budget` line with the iteration count and its
source. A value that is not a positive integer is ignored with a warning on
stderr, and the line then reports `source=default-after-invalid-env`. A value
that is not valid Unicode reads as unset and uses the default without a
warning.

The grid scan in that file checks cell ownership, not only the width of the first
scalar: a spacer must follow a head that owns two columns by the model's rule (a
width-2 first scalar, or retained extension scalars), carry no text, and never
follow padding or another spacer. The generators seed the multi-scalar owners
the grapheme work ships (Brahmic conjuncts, Thai and Lao SARA AM, Tibetan marks,
VS16 and keycap sequences, ZWJ, modifier and flag clusters) beside the CJK and
emoji seeds, so a change to cluster ownership is exercised by the rectangle,
erase, resize and chunk-split churn. Add new owner shapes to `CLUSTER_OWNERS`.

The graphics surface has a separate ignored tier covering Kitty/Sixel parsing,
transport paths, mixed streams, and shared-memory lifecycle. Run it for graphics
protocol or image-transport changes:

```sh
ODYTTY_FUZZ_ITERS=40000 cargo test -p odytty graphics_fuzz -- --ignored --nocapture
```

The quick smoke tiers (`*_smoke` suffix) run in the default suite.
The scheduled `.github/workflows/deep-fuzz.yml` workflow runs both 40,000-case
tiers weekly and supports manual dispatch for an additional parser or graphics
check between code changes.

## Pre-commit gate

Public claims must agree across README, SPEC, TODO, user guides, and release
notes. Follow the [documentation maintenance policy](docs/documentation-policy.md);
run `python3 scripts/documentation-guard.py` for status convergence and retain
historical evidence with its original scope.

Before every commit, run through this gate and stop if anything is unclear:

1. **Inspect the staged diff.** Review exactly what is staged
   (`git diff --cached`); stage only the files the change intends. Any new `.rs`
   or `.wgsl` source file must carry `// SPDX-License-Identifier: GPL-3.0-only`
   as its literal first line, enforced by `source_files_carry_gpl_spdx_header`
   in `tests/license_headers.rs`.
2. **Run the test suite.** Run the full bounded battery with
   `RUST_TEST_THREADS=1 cargo test --locked`, then with
   `RUST_TEST_THREADS=4 cargo test --locked` to expose shared-state failures at
   CI parallelism. Run touched test groups five times at `RUST_TEST_THREADS=4`.
   `python3 scripts/ci-validation-test.py` also checks that pushed temporary
   `ci/**` branches enter CI and that this guide retains both parallel checks.
   Every executed assertion must pass. `--locked` keeps a
   dependency bump from silently rewriting `Cargo.lock` and passing locally while
   CI fails. Record unavailable, skipped, and ignored cases separately. If you
   touched the parser, core protocol handlers, or graphics surface, also run the
   deep fuzz tier (see above). CI additionally runs
   `cargo build --release --locked`; run it locally when a change could affect
   the release profile.
3. **Check lints:** `cargo clippy --all-targets --locked -- -D warnings`. This
   is blocking on every CI platform; the default Clippy set is also denied in
   `Cargo.toml`.
4. **Check formatting:** `cargo fmt --check`.
5. **Check whitespace:** `git diff --cached --check` (no trailing whitespace or
   conflict markers).
6. **Scan staged content for secrets.** No credentials, API keys, tokens,
   private hostnames/URLs, personal data, or local-only configuration.
7. **Keep local-only files out.** Machine-local config, generated credentials,
   private notes, `.env*`, and editor/agent scratch files stay untracked.
8. **Check production file sizes.** Every Rust file under `src/` that a normal
   build compiles must stay below 2000 physical lines. The rule is mechanical,
   not a rule of thumb:

   ```
   python3 scripts/production-file-guard.py --baseline scripts/production-file-baseline.tsv
   ```

   The guard decides "a normal build compiles it" by walking the module graph
   from the crate roots, so a filename cannot exempt a file and a `#[cfg(test)]`
   module is measured as what it is. It is blocking in CI. The historical
   ratchet file, `scripts/production-file-baseline.tsv`, now contains no data
   rows, so the CI command above and the bare
   `python3 scripts/production-file-guard.py` command enforce the same limit.
9. **Run the script gates that apply to your change.** CI blocks on several
   checks beyond the Rust gate above, and each fires when the matching files
   change:
   - `scripts/piped-test-guard.sh` runs on the Linux CI test job (it needs GNU
     `timeout`); it is not run on macOS or Windows.
   - `python3 scripts/production-file-guard.py --self-test`,
     `python3 scripts/coverage-surfaces.py --self-test`,
     `python3 scripts/coverage-report-test.py` (Unix with Bash 4 or newer),
     `python3 scripts/bench-protocol/bench-protocol.py --self-test`,
     `python3 scripts/memory-capture.py --self-test`, and
     `python3 scripts/memory-regression-guard.py --self-test` validate the
     tooling; run the self-test for any script you touch.
   - `shellcheck` covers every tracked `*.sh` file; run it when you edit one (CI
     uses the copy preinstalled on the runner).
   - `dist/install.sh --dry-run` guards the installer.
   - `.github/scripts/verify-release-ci-test.sh` and
     `.github/scripts/await-release-ci-test.sh` guard the release workflow.
   - `.github/scripts/rustsec-audit.sh` runs whenever `Cargo.toml` or
     `Cargo.lock` changes; run it after any dependency edit. These are required
     checks, not a claim that an arbitrary current working tree passes them.
   - `python3 scripts/third-party-licenses.py generate` rewrites
     `THIRD-PARTY-LICENSES` from the locked dependency closure; run it after any
     dependency edit and commit the result. `check` (run by CI) and
     `tests/packaging_third_party.rs` fail while the file is stale.
   - `python3 scripts/documentation-guard-test.py` and
     `python3 scripts/documentation-guard.py` check release-status convergence;
     `python3 scripts/release-notes-test.py` checks release-note preparation.

**Toolchain lockstep.** OdyTTY pins a verified Minimum Supported Rust Version:
`rust-toolchain.toml` (`channel = "1.96.0"`) and `Cargo.toml`
(`rust-version = "1.96"`) must stay in step, and CI builds at that floor on every
run. If you adopt a language feature that raises the real floor, bump both files
in the same commit and note it in the current monthly log linked from
[`DEVLOG.md`](DEVLOG.md); treat a mismatch between them as a bug.

The repository toolchain file selects 1.96.0 automatically only when `cargo`
and `rustc` are rustup-managed proxies. A distribution-provided direct compiler
can ignore that selection and use its system version instead. Check
`rustc --version` from the repository before relying on a local MSRV result. A
newer stable compiler is supported for ordinary development, but it neither
verifies the 1.96 floor nor guarantees identical rustfmt and Clippy output; use
the rustup-managed pin or the blocking CI matrix for exact-floor verification.

A newer compiler can deprecate a standard-library name that the 1.96 floor still
needs. Do not move the floor to silence it. Keep the 1.96 spelling behind one
narrowly scoped `allow(deprecated)` and a comment that names the version which
removes the need. Checked atomic updates already do this: call
`fetch_update_compat` from `src/atomic_update.rs` instead of `fetch_update`, and
switch that module to `try_update` in the commit that moves the floor to 1.99.

## Public repository safety

This is a hard publishing boundary. Never commit, push, paste, or summarize
secrets, credentials, private hostnames/URLs, personal data, or local-only
configuration. If anything looks ambiguous, stop and confirm before committing.

## Commit, push, and devlog cadence

- Commit at noteworthy milestones: a completed change, a docs/process
  checkpoint, or a prototype slice. Avoid noisy partial commits, but do not let
  finished work sit uncommitted.
- Update the current `devlog/YYYY-MM.md` archive linked from
  [`DEVLOG.md`](DEVLOG.md) as part of each change (what landed, verified
  `cargo test` / `cargo fmt --check` status, remaining gaps) so the running
  record stays in lockstep with the code. When the month changes, create the
  archive and add its exact relative link to the index in the same commit.
- Write clear commit messages describing what changed and why.
- In prose, make references to other maintained Markdown documents clickable
  with relative links. Reserve plain inline-code paths for non-navigational
  examples, generated evidence, and historical text.
- Push after each completed change, once the tree is clean, `cargo test --locked`,
  `cargo clippy --all-targets --locked -- -D warnings`, and `cargo fmt --check`
  pass, public docs and the current monthly devlog match the state of the project,
  and tracked/staged content has been scanned for secrets or local-only data.
  Frequent pushed commits are preferred so the public history is a living record
  of development; the public-repo safety boundary is the gate, not deliberate
  infrequency.

## Visual-enhancement contributions

OdyTTY's visual work is organized in three tiers. Every tier obeys the same
hard rules:

- **Disable-able.** Every enhancement is behind an explicit setting or env var;
  default behavior may use the OdyTTY visual baseline, but the plain profile and
  per-feature opt-outs must remain available.
- **Plain/fast bypass is pixel-identical.** The grayscale cell pipeline with no
  post-process must produce byte-identical output to the minimal renderer when
  the plain profile and opt-outs are selected. Pixel-smoke tests assert this.
- **Perf-gated.** An adapter that lacks a required capability must auto-downgrade
  to the plain path without visual corruption or a crash. A live per-frame budget
  check is deferred design, not implemented.
- **Readability-gated.** The minimum-contrast floor (`min_contrast`) is the
  safety net. No visual enhancement may make text less legible at the user's
  configured contrast floor. See [`docs/accessibility.md`](docs/accessibility.md) for the contrast floor,
  CVD modes, focus dimming, and bell behavior.

| Tier | Label | Examples | Status |
|------|-------|---------|--------|
| 1 | Readability-first | Minimum-contrast floor, geometric box-drawing, perceptual color pipeline, stem darkening, symbol fallback, smooth scrolling | Delivered behind settings/profile gates |
| 2 | Identity and depth | Themed cursor/selection/search, focus dimming, background treatments, chrome/padding | Delivered for themed roles, focus dimming, padding, border, gradient/vignette, and static image backgrounds; blur-behind remains future |
| 3 | Atmospheric (opt-in) | Post-process pipeline, bloom/glow, CRT profile, cursor motion, GPU quality | Delivered for post-process, bloom, CRT/retro, cursor glow/motion/trail, and new-output fade |

See [`docs/visual-architecture.md`](docs/visual-architecture.md) for the full tier breakdown and source
references.

## Adding a built-in theme

Built-in themes live in `src/theme/builtins/` as `.theme` files.
The `REGISTRY` slice in `src/theme/builtins.rs` maps names to
`include_str!`-embedded sources. Adding a new built-in is five steps:

1. **Write the `.theme` file** in `src/theme/builtins/`. Use an existing file
   as a template; every color role must have a value. See [`SPEC.md`](SPEC.md) for the
   format and [`docs/themes.md`](docs/themes.md) for the family/attribution conventions.
2. **Register it.** Add one line to the `REGISTRY` slice in
   `src/theme/builtins.rs`:
   ```rust
   ("my-theme-name", include_str!("builtins/my-theme-name.theme")),
   ```
3. **Pass the contrast gate.** `cargo test` runs
   `every_builtin_meets_minimum_default_contrast`, which asserts that every
   built-in's default foreground/background pair clears the `MIN_CONTRAST`
   floor (4.0, just below WCAG AA 4.5 to accommodate authentic low-contrast
   community palettes like Solarized). Fix the palette rather than lowering the
   floor.
4. **Update the roster count.** Change `library_has_the_full_roster` in
   `src/theme/builtins.rs` and every public count that names the old total.
5. **Update [`docs/themes.md`](docs/themes.md).** Add the theme to the built-in roster. External
   palettes must include their family, origin, and license attribution; OdyTTY
   originals are covered by the library's project attribution.

User-authored themes (outside the built-in library) can be placed in the
`themes/` directory next to `odytty.conf` and are accessible by name from the
settings panel theme picker or `ODYTTY_THEME`. The in-app theme builder
(`B` on the theme row in the settings panel) is an interactive path to the
same output.

## Performance benchmarks

Performance benchmarks live in `benches/perf.rs` and are excluded from the
default `cargo test` run. Run them with:

```sh
cargo bench --bench perf
```

Any change to the terminal core or parser that might affect throughput should
include a before/after bench comparison in the commit message or linked notes.

The [internal regression protocol](docs/internal-benchmark-protocol.md) retains
single-shot samples and freezes per-row noise thresholds before measuring a
candidate. Use it for adoption decisions; the ordinary best-of harness remains
a quick hotspot probe. Comparative product results follow the separate
[comparative protocol](docs/benchmark-protocol.md).
