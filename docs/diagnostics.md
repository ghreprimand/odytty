# Diagnostics, Logging, and Crash Reporting

OdyTTY keeps a small, local diagnostics trail so a misbehaving session can be
investigated after the fact. Routine diagnostics are designed to exclude typed
input and program output; panic payloads and error strings need separate review
before sharing. Everything here is a local file or stderr: there is no
telemetry, no crash-reporting service, and no upload of logs or records.
Diagnostics never leave the machine. OdyTTY's only automatic network request is
the optional update check. It is off by default and fetches public release
metadata from api.github.com with a fixed User-Agent and no user or device
identifier of its own. GitHub sees the network address and timing; a proxy or
network operator can see the host. No update is downloaded or installed. The
check logs only an outcome class (never headers, response text, addresses, or
proxy settings). Diagnostics stay local. The check runs only if the user enables
automatic checks or requests a manual check.

This document covers where the logs live on each platform, how large they can
grow, what is and is not captured, and the opt-in trace gates.

## Contents

- [The privacy floor (read this first)](#the-privacy-floor-read-this-first)
- [Where the logs live](#where-the-logs-live)
- [Size bounds](#size-bounds)
- [What is captured](#what-is-captured)
- [Log level and trace gates](#log-level-and-trace-gates)
- [Recovery behavior](#recovery-behavior)
- [Retrieving logs for a support request](#retrieving-logs-for-a-support-request)

## The privacy floor (read this first)

Routine diagnostics are designed not to record:

- PTY bytes (program output),
- scrollback,
- keystrokes or typed input,
- window/tab titles,
- the working directory or file paths from your session. A missing profile
  starting directory is the same class of path: the launch notice names the
  profile and says the directory was missing. It does not record the missing
  path or the directory used instead.

The diagnostics sinks record *program state*: panic metadata, a freeze
watchdog's latch snapshot, GPU adapter identity (hardware metadata), and
bounded application log lines. The privacy boundary is enforced by construction
and pinned by tests - the watchdog's state record, for example, is built from
booleans and counters that have no way to hold a string, so terminal text
cannot flow into it even by mistake.

Operating-system **error strings** are logged as-is and can contain filesystem
paths. The panic hook also records the panic payload verbatim: standard-library
or dependency panics can include the value that triggered the failure, including
user-controlled text. The logger does not redact these strings. Review logs for
private information before sharing them; state-only watchdog records do not
establish a privacy guarantee for every logging caller or panic payload.

## Where the logs live

Three diagnostic files live in a per-user state directory, namespaced to
`odytty` on every platform:

- `odytty.log` - the rotated application log (warnings and above by default).
- `odytty.log.1` - the single rotated predecessor of `odytty.log`.
- `panic.log` - written only when the process crashes to abort.

| Platform | Log directory | Source | Fallback |
|---|---|---|---|
| **Linux / BSD** | `$XDG_STATE_HOME/odytty` | `XDG_STATE_HOME` | `~/.local/state/odytty`, then `<temp>/odytty-<uid>` (e.g. `/tmp/odytty-1000`) |
| **macOS** | `~/Library/Logs/odytty` | `HOME` | `<temp>/odytty-<uid>` |
| **Windows** | `%LOCALAPPDATA%\odytty` | `LOCALAPPDATA` | `%TEMP%\odytty` |

**Windows is first-class here.** The log directory resolves to
`%LOCALAPPDATA%\odytty`, which is persistent per-user storage. This is
deliberate:

- Earlier Windows builds fell through to `%TEMP%`, which Windows periodically
  cleans, so a log could vanish before it could be retrieved for a support
  request.
- Windows runs as a GUI-subsystem application with no visible stderr, so the
  on-disk `odytty.log` is the primary way to see what the build reported at
  startup.
- The path resolution is unit-tested on the Windows CI leg.

The directory is created lazily, on the first actual log write - a quick
`odytty --version` or `--show-config` never touches it. If every candidate
environment-based location is unset, resolution uses the temp fallback shown
above. An I/O failure at a selected location disables that disk sink; it does not
retry every alternate directory.

## Size bounds

The application log rotates; the panic and opt-in diagnostic files have different
retention behavior:

- **`odytty.log` rotates at a 2 MiB threshold.** When a write would exceed it,
  the current file is rotated to `odytty.log.1` (replacing any prior `.1`) and a
  fresh `odytty.log` is started. With one predecessor kept, on-disk usage
  normally stays around **4 MiB total**. A single record larger than the
  threshold is cut to it and ends with `[record truncated]`. Separate OdyTTY
  processes appending to the same log read its size on disk before each write,
  so the threshold counts every process's records, and a process whose file was
  appears rotated away by a size comparison reopens the current file. A
  replacement of the same length can evade that comparison. Rotation or reopen
  failure disables that process's disk sink while stderr continues; Windows
  uses the same failure policy without retrying a failed replacement. Two processes rotating at
  the same moment can still replace each other's `.1`, so this is a best-effort
  bound, not a strict aggregate cap. An oversized file left by an earlier run
  rotates before the first new append.
- **`panic.log` is intentionally uncapped.** It is written only on an actual
  crash-to-abort, and the process exits immediately after a single record (one
  metadata line plus a backtrace), so it does not grow during normal use. This
  is a deliberate choice, not an oversight: a crash record must never be dropped
  or truncated to satisfy a rotation cap.

Logging is also infallible: every I/O error while writing or rotating is
swallowed, so a full disk or an unwritable directory degrades to "no log," never
to a crash.

The reflow and memory diagnostic files append while their opt-in gates are
enabled and do not rotate. Repeated runs also append to `panic.log`. Remove or
archive these files when their diagnostic purpose is complete.

## What is captured

- **Panic hook.** Installed before the event loop starts, process-wide. On a
  panic it records the panic message, source location (`file:line:column`), the
  thread name, and a forced backtrace, then aborts the process. It writes three
  independent sinks - stderr, `odytty.log`, and a structured `panic.log` line -
  each guarded so the report is still emitted even if one sink fails. The
  process aborts rather than exiting so a panicking render or worker thread dies
  visibly instead of stranding a frozen, zero-CPU window, and so a debugger or
  coredump still sees the crash site.
- **Freeze watchdog.** A lightweight monitor thread watches for the signature of
  a hang: a redraw genuinely owed yet no frame presented for about ten seconds.
  Pending work on an idle or background window that owes no frame is not a hang
  and is never logged, so the record is reserved for a real stall (the event
  loop alive but the render path dead, redraws owed but never presented). When
  it fires it emits a single log record naming its internal latch state - no
  dump, no signal, no process action - so the next freeze is diagnosable from
  the log rather than requiring a live debugger. It is
  rate-limited to at most one record per minute per stall, costs a few atomic
  stores per event on the healthy path, and re-arms as soon as a frame is
  presented.
  A window that is unfocused or occluded and has spent the renderer's fast
  skipped-frame retries is a hidden surface the windowing system is not
  presenting, not a freeze. While its slow (about one per second) retries keep
  delivering redraws, the watchdog logs one `info` record starting
  `window in skipped-frame slow retry` instead of the stall record. If the
  delivered-redraw count stops advancing for several seconds the retry timer
  itself is dead and the normal stall record applies. A focused, visible
  window stuck in the slow retry still reports a stall. The classification is
  platform-independent logic; it was observed on macOS and has no
  platform-specific code on Linux or Windows (a minimized window schedules no
  retries and is outside the class).
- **GPU adapter identity.** At startup OdyTTY records the selected GPU adapter's
  name, backend, and device class - hardware metadata only, no user
  content. If the selected adapter is a software rasterizer (llvmpipe, lavapipe,
  SwiftShader, or WARP), it logs a prominent software-rendering warning pointing
  at the "Slow rendering / software adapter" section of
  [`install.md`](install.md). These startup lines go to `odytty.log` as well as
  stderr, so the adapter identity and the software-render warning survive even
  when a launcher discards stderr - and are retrievable on Windows, where there
  is no visible stderr at all. The About panel shows those details plus the
  driver name and version, which the startup log omits.
- **Present mode.** At startup OdyTTY records the swapchain present mode it
  chose and the modes the surface offered. The line is informational for the
  default `Fifo` and logged at warning level (so it reaches `odytty.log` by
  default) when a different mode was chosen, which happens on Wayland when the
  surface offers `Mailbox`.
- **Input delivery.** Each session writer reports lost input as counters and
  a numeric session id only, never the bytes: `pty_write_stall` for a write in
  flight over three seconds, `pty_write_overflow` when the bounded outbound
  queue dropped its oldest input behind a stalled program, and
  `pty_input_dropped` when an attached session dropped a frame (the host was
  not reading, or the frame exceeded the protocol limit). The window also shows
  an "Input lost" notice with the byte count. Closing an attached session
  while its host is not reading logs
  `detaching with input still queued: the session host is not reading` after a
  two-second wait, with no byte count or notice; at window shutdown the process
  can exit before that line is written. The detached session host logs
  its own queue overflow with a discarded byte count, at most once every five
  seconds with no count lost between warnings.
- **Build provenance.** The About panel and its **Copy diagnostics** block show
  the commit embedded at build time. OdyTTY resolves it from a validated
  `ODYTTY_BUILD_SHA` supplied by an official or package build, then from the
  current checkout's short Git commit (with `-dirty` when modified), then from
  the `.git_archival.txt` token substituted into a `git archive` source
  tarball. A build with none of those sources reports `unavailable`; the old
  ambiguous `unknown` commit value is no longer used. This identity is displayed
  on request and is not added to the application log.
- **Application log.** Warnings and above from across the app, teed to stderr and
  the rotated `odytty.log`.

## Log level and trace gates

### `RUST_LOG` - runtime log level

`RUST_LOG` sets the log level. It accepts a **bare level token** only -
`error`, `warn`, `info`, `debug`, or `trace` (any case), or the numeric
equivalents `1` through `5`. The default is `warn`.

```sh
RUST_LOG=info odytty
```

This is a bare-level parser, **not** the full `tracing_subscriber` per-target
directive syntax. Per-target filters such as `RUST_LOG=odytty::reflow=warn` are
**not** supported - an unparseable value falls back to `warn` rather than
silencing anything (a typo must never hide errors).

### Opt-in traces

Three targeted trace gates exist. All are inert unless explicitly set and are
meant for reproducing a specific issue or taking a measurement, not for everyday
use.

| Gate | Value | Destination | Purpose |
|---|---|---|---|
| `ODYTTY_REFLOW_TRACE` | `1` or `true` | `odytty-reflow-trace.log` in the state directory listed above | Permanent passive diagnostic: one geometry/cursor line per terminal resize. |
| `ODYTTY_KEY_EVENT_DIAGNOSTICS` | `1`, `on`, or `true` | `odytty.log` and stderr | Temporary keyboard/IME route trace for compositor-dependent editing-key issues. |
| `ODYTTY_MEMORY_REPORT` | `1`/`true` (10 s), or a period in seconds (1-3600) | `odytty-memory-report.log` in the state directory listed above | Permanent passive diagnostic: one memory-attribution line per sample, naming what each subsystem holds. |

`ODYTTY_REFLOW_TRACE` costs a single atomic load when off and appends one line
per resize when on; it records geometry and cursor coordinates only, never cell
contents, paths, or environment values. It writes a file because the Windows
GUI build has no visible stderr, so the file is retrieved afterward. The file
lives in the state directory from the table above, which is owner-private on
Linux and macOS and protected by its inherited per-user ACL on Windows. On
Linux and macOS it is opened without following a symlink and without blocking
on a FIFO, and an object that is not a regular file owned by the current user
is refused. A refused or failed write skips the trace line and never affects
the resize. Earlier builds wrote this
file to the OS temp directory; that location is no longer used.

`ODYTTY_KEY_EVENT_DIAGNOSTICS` records raw logical and physical key identities,
modifier and press state, IME event shape, and a sampled `backspace-route`
through protocol selection and the PTY writer. Printable key and IME text is
always reduced to character and UTF-8 byte counts; a single control character
is identified only by its Unicode code point. Repeated empty IME pre-edit
events are sampled at powers of two so a feedback loop cannot flood the log.
Each time typed input, an IME commit, or a paste reaches broadcast fan-out
(every typed key, whether or not broadcast is on), the same gate also records
one `broadcast-fanout` line: the payload kind and byte count, the focused pane's numeric token, and
each receiver's token with its outcome (`delivered`, `skipped-focused`,
`skipped-read-only`, `skipped-unresolved`, `queued-other-window`,
`write-failed`, `refused-too-large`, or `pruned`). `receivers=0` means input
reached fan-out while the receiver set was empty; no `broadcast-fanout` line at
all means the input never reached fan-out. Typed bytes, text, titles, and paths
are never recorded, and nothing is logged while the gate is off.

The physical key codes are not redacted: on a typical layout they spell out
what was typed, including a password entered at a prompt, so a log captured
with this gate on is a keystroke trace. Enable it only to reproduce the issue,
avoid typing secrets while it is on, and review or trim the log before
attaching it to a report.

The gate uses warning-level application logging so it remains retrievable from
`odytty.log`, including on Windows. Turn it off after the keyboard issue has
been captured.

`ODYTTY_MEMORY_REPORT` records byte totals for the subsystems OdyTTY itself
decides the size of - glyph and colour-glyph atlases, the background image, the
post-process render targets, per-pane grid and scrollback, the graphics-protocol
image store, and the vertex buffers - alongside the process resident set and its
peak. The difference between the attributed total and the resident set is
reported as an explicitly labelled remainder rather than distributed across the
named subsystems, and GPU-object bytes are reported beside the resident set
rather than subtracted from it. Every field is a byte total, a count, or a fixed
identifier from a closed set; there is no string field, so terminal content,
titles, paths, and environment values cannot enter the log. Off, it costs a
single atomic load and adds no event-loop wake, so an idle terminal's behavior is
unchanged; on, it wakes once per period to read counters and never requests a
redraw, because forcing a frame in order to measure an idle process would change
what is being measured. The process-level figures come from
`/proc/self/status` on Linux, `GetProcessMemoryInfo` on Windows, and `getrusage`
on macOS (peak only; the current resident set is reported `unmeasured` there
rather than approximated). See [`memory.md`](memory.md) for the memory model this
diagnostic serves and for the companion host-side capture script.

## Recovery behavior

- A config or theme file larger than 1 MiB, or a path that is not a regular
  file, is rejected on load and reload; the previously loaded configuration
  stays active, and reload warnings are capped so a single suppressed-count
  record replaces any flood.
- A lost GPU surface is recreated automatically. If the GPU device itself is
  lost, rendering pauses and a clear error is logged rather than the window
  crashing. With Vulkan, Metal, and DX12 the device belongs to the window, so
  rendering resumes in a window that is closed and reopened. OpenGL windows
  share one device, so OpenGL rendering resumes only after OdyTTY is restarted.
- After the window sits idle, the first frame on return can briefly stall while
  a starved compositor swapchain releases buffers. The surface is reconfigured
  on window focus/restore to shorten that recovery. Each run of skipped frames
  is summarized in a single state-only record - its duration, the skip count,
  and whether the window was focused or minimized, never any terminal content -
  logged at `debug` level, escalating to `warn` once an episode reaches ten
  seconds. Under the default `warn` log level only the escalated records appear;
  shorter episodes stay silent unless `RUST_LOG=debug` is set.

## Retrieving logs for a support request

Review `odytty.log` (and `odytty.log.1` if present) from the log directory for
your platform above before attaching them to a support request. On Windows that
is `%LOCALAPPDATA%\odytty`. Redact private paths and any sensitive values in
error or panic payloads. Review `panic.log` separately when a crash record is
requested.
