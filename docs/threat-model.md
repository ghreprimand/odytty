# OdyTTY Terminal Threat Model

A terminal emulator is an interpreter for untrusted input. Every byte arriving
on the pseudoterminal is attacker-controlled the moment a user runs `cat` on a
downloaded file, pipes a hostile log, or connects to a compromised host over
SSH. This document enumerates each external-input and privilege boundary in
OdyTTY, states what an attacker controls at that boundary, what OdyTTY assumes,
what it caps, how it fails, and what risk remains.

This is a description of the code as it exists at the revision this document
landed, not a statement of intent. Where a mitigation is planned rather than
present, it is labeled as planned. Where a risk is unresolved, it is recorded
as unresolved rather than softened.

## Contents

- [Method and scope](#method-and-scope)
- [Threat actors and trust levels](#threat-actors-and-trust-levels)
- [Assets and security goals](#assets-and-security-goals)
- [Supported and unsupported boundaries](#supported-and-unsupported-boundaries)
- [Boundary catalog](#boundary-catalog)
- [Planned workflow boundaries](#planned-workflow-boundaries)
- [Platform process and privilege boundaries](#platform-process-and-privilege-boundaries)
- [Test and fuzz coverage map](#test-and-fuzz-coverage-map)
- [Residual risks and completed closures](#residual-risks-and-completed-closures)
- [What this model does not cover](#what-this-model-does-not-cover)

## Method and scope

Each boundary below is described with nine fields:

| Field | Meaning |
| --- | --- |
| Attacker control | What an adversary can choose at this boundary |
| Trust assumption | What OdyTTY takes on faith, and why that is defensible |
| Current default | Shipped behavior with no configuration changes |
| Validation and caps | Enforced bounds, with source anchors |
| Failure behavior | What happens when a bound is exceeded or input is malformed |
| Diagnostic exposure | What reaches logs, and whether it can carry attacker data |
| Existing tests | Test coverage present today |
| Planned fuzz target | Coverage-guided target that should exist |
| Residual risk | What is still not addressed |

Source anchors are file paths and symbol names rather than line numbers where
the symbol is unambiguous, so the anchors survive ordinary refactoring. Facts
about current behavior are separated from proposed mitigations throughout: the
"planned" label marks everything that does not exist yet.

Protocol and platform semantics that are not self-evident are taken from
primary sources: the xterm control-sequence documentation, the Kitty graphics
protocol specification, the OpenSSH `ssh_config` manual page, POSIX, and
Microsoft's pseudoconsole and process-creation documentation.

## Threat actors and trust levels

Four actors, in descending order of assumed capability at the terminal
boundary:

**A1 - Hostile output producer.** Controls the byte stream written to the
pseudoterminal. This covers a remote host over SSH, a compromised or malicious
program run locally, a file whose contents get printed, and any network payload
that ends up on standard output. This is the primary actor: it is unprivileged
with respect to OdyTTY, it is remote in the common case, and it requires no
user mistake beyond displaying data. Every escape-sequence, graphics, clipboard,
hyperlink, and shell-integration boundary faces A1.

**A2 - Hostile local file.** Controls the contents of a file OdyTTY reads:
configuration, theme, session state, workspace snapshot, font, image, SSH
configuration, or connection-host list. A2 is same-user in the common case, so
it is materially weaker than A1 - a same-user attacker can usually replace the
binary. A2 matters because these files can be synchronized from elsewhere,
restored from a backup, or shared, and because a parse failure that panics or
allocates without bound is a defect regardless of who wrote the file.

**A3 - Hostile co-resident process.** Runs as another user on the same
machine, or as the same user with fewer privileges. Relevant to shared-memory
graphics transports, temporary-file transports, session sockets, and runtime
state directories.

**A4 - Hostile input device or window-system peer.** Supplies clipboard
contents, window-system events, or display-server messages. Weak in practice
because the window system is inside the trust boundary of the session, but the
clipboard is an untrusted channel: its contents originate anywhere.

The user running OdyTTY is trusted. Anything the user can already do without
OdyTTY - read their own files, run arbitrary programs - is not a vulnerability
when OdyTTY does it on their instruction. The interesting failures are those
where A1 through A4 cause an effect the user did not request.

## Assets and security goals

The assets worth protecting, in priority order:

1. **The user's ability to run commands deliberately.** The single worst
   failure mode for a terminal is executing something the user did not type.
   Nothing displayed on screen may become a command.
2. **Local file confidentiality.** Terminal output must not be able to read
   arbitrary local files and transmit their contents back over the same stream.
3. **Clipboard integrity.** Terminal output must not silently overwrite the
   clipboard, and must not read it.
4. **Credential material.** SSH keys, key paths, and authentication tokens must
   not be read, logged, or transmitted by OdyTTY on terminal instruction.
5. **Availability.** Displaying hostile output must not hang, crash, or exhaust
   the machine.
6. **Session isolation.** One session's state must not be readable or
   controllable from another user's process.

The corresponding goals:

- **G-EXEC:** no path from terminal output to command execution without an
  explicit human gesture.
- **G-READ:** no path from terminal output to reading an arbitrary local path.
- **G-CLIP:** no silent clipboard write, no clipboard read, by default.
- **G-CRED:** no credential material is parsed, stored, or logged.
- **G-AVAIL:** every untrusted length, count, and payload is bounded.
- **G-ISO:** session state is owner-only and ownership is verified.

## Supported and unsupported boundaries

**In scope.** Pseudoterminal output parsing; escape, control, and string
sequences; clipboard sequences; hyperlink sequences and the external opener;
inline graphics in every transport; image decoding; shell integration fields;
environment handling at spawn; SSH configuration import and connection
invocation; session sockets, metadata, and state files; settings, theme, and
workspace persistence; font loading; resource exhaustion; and the process and
privilege differences between Linux, macOS, and Windows.

**Out of scope, by design.**

- **A same-user attacker who can already write to the OdyTTY binary, its
  configuration directory, or its state directory.** Such an attacker has
  already won by simpler means. Boundaries against A2 are hardening, not a
  security perimeter.
- **The window system and display server.** A compromised compositor can read
  the screen and synthesize input; no terminal can defend against that.
- **The shell and the programs the user runs.** OdyTTY does not sandbox child
  processes, and does not claim to.
- **Network transport security for SSH.** Connection security belongs to the
  `ssh` binary that OdyTTY invokes. OdyTTY builds argv; it does not implement
  the protocol, parse keys, or handle authentication.
- **Cryptographic guarantees of any kind.** OdyTTY ships no cryptography.

## Boundary catalog

### B1 - Hostile pseudoterminal output, UTF-8 decoding, and escape parsing

The widest boundary and the one an attacker reaches with no user action beyond
displaying data.

- **Attacker control:** every byte, at any chunk boundary, in any order, at any
  rate, indefinitely. Split multi-byte sequences across reads are fully under
  attacker control.
- **Trust assumption:** none. The parser treats the stream as adversarial and
  is expected to remain in a well-defined state for every byte sequence,
  including invalid UTF-8 and truncated sequences.
- **Current default:** parsing is always on; there is no reduced-trust mode.
  Reads use a fixed 8 KiB stack buffer (`src/native/pty.rs`).
- **Validation and caps:** the two-layer pipeline separates UTF-8 handling from
  control parsing. `src/parser/segmenter.rs` owns ground state and all UTF-8,
  carrying partial code points across chunk boundaries without byte loss;
  `src/parser/machine.rs` is an 8-bit-clean control automaton with a flat
  state/class transition table, so no input reaches an undefined state.
  Parameters are bounded at `MAX_PARAMS` = 32 with saturating accumulation and
  no heap allocation (`src/parser/params.rs`). String payloads are bounded:
  operating-system commands at `MAX_OSC_RAW` = 128 KiB and at most
  `MAX_OSC_PARAMS` = 16 parameters (`src/parser/driver.rs`); application program
  commands at `MAX_APC_RAW` = 1 MiB, dropped rather than truncated when
  exceeded, so a partial payload is never dispatched as if complete; device
  control strings stream through without parser buffering, and device-control
  query responses are bounded at `MAX_DCS_QUERY_BYTES` = 4096
  (`src/core/screen/query.rs`). Keyboard-protocol mode stacking is bounded at
  `KITTY_KEYBOARD_STACK_LIMIT` = 16 (`src/core/screen/ops.rs`). Scrollback is
  bounded at `DEFAULT_SCROLLBACK_LIMIT` = 10,000 lines, an aggregate budget of
  `RETAINED_CELLS_PER_LINE` = 1,024 cells per allowed line (whole oldest lines
  are evicted past it; an unbounded limit has no budget), and a per-logical-line
  ceiling of `MAX_LOGICAL_LINE_CELLS` = 2^20 (`src/core/scrollback.rs`). A
  history-row request materializes only the requested rows of a long line.
  Combining marks per cell are capped at `MAX_COMBINING` = 16
  (`src/core/types.rs`). Program-defined clickable regions are bounded at
  `MAX_BUTTON_SPANS_PER_LINE` = 16, `MAX_BUTTON_ENTRIES` = 8192, and
  `MAX_CODE_DIGITS` = 10 (`src/core/button.rs`).
- **Failure behavior:** over-cap string payloads are dropped and the parser
  returns to ground. Invalid UTF-8 produces replacement characters rather than
  a decode error. Out-of-range parameters saturate. No input path is expected to
  panic; a panic here would be a defect, not a documented failure mode.
- **Diagnostic exposure:** the parser does not log payload bytes. Screen content
  never reaches the log by this path.
- **Existing tests:** a parser transition oracle asserting byte-identical screen
  state across a fixture corpus fed whole and at every byte split
  (`src/core/parser_oracle_tests.rs`); state-machine and segmenter unit suites
  (`src/parser/machine_tests.rs`, `src/parser/segmenter_tests.rs`,
  `src/parser/params_tests.rs`, `src/parser/driver_tests.rs`); three
  deterministic protocol fuzzers with a configurable iteration budget and a
  deep tier behind an ignore attribute (`tests/protocol_fuzz.rs`).
- **Planned fuzz target:** a coverage-guided target over the segmenter and
  machine pair with a retained public corpus, asserting no panic, bounded
  allocation, and identical final state for whole versus split feeds. The
  existing deterministic fuzzers are seed-driven, not coverage-guided; this is
  the gap.
- **Residual risk:** the deterministic fuzzers explore a structured space, so
  coverage is shaped by their generators. Until coverage-guided fuzzing with a
  retained corpus exists, unexplored transition combinations cannot be ruled
  out. Sustained maximum-rate output is bounded per-payload but not
  rate-limited overall; a fast producer can keep the parser busy indefinitely,
  which is a responsiveness concern rather than a memory one.

### B2 - Clipboard write and read sequences (OSC 52)

The sequence that lets terminal output set the system clipboard. Historically
the source of clipboard-injection attacks in other terminals, where a clipboard
write plants a command that the user later pastes into a shell.

- **Attacker control:** the selection target and the full base64 payload; the
  timing; unlimited repetition.
- **Trust assumption:** none. A clipboard write is treated as a request, not an
  instruction.
- **Current default:** reads are **denied**. `osc52_read` defaults to `false`
  (`src/settings.rs`), so a clipboard-read request is refused regardless of the
  write policy - terminal output cannot exfiltrate clipboard contents. Writes go
  through an explicit policy type (`Osc52WritePolicy`, `src/settings.rs`) and a
  native authority check.
- **Validation and caps:** payload bounded at `OSC52_CLIPBOARD_MAX_BYTES` =
  64 KiB with bounded base64 decoding (`src/core/screen/mod.rs`). Terminal
  parsing stays model-only: the core never touches the system clipboard. The
  final authority check lives in `src/native/app/osc52.rs` and requires that the
  emitting pseudoterminal is still active, that the application window is still
  focused, and that the live write policy permits the request. Consent decisions
  are tracked per session (allow once, allow for the session, deny for the
  session, cancel). Notices are rate-limited at one per second
  (`NOTICE_RATE_LIMIT`).
- **Failure behavior:** over-cap payloads and invalid base64 are discarded. A
  write from an unfocused window or a dead session is discarded. A denied read
  produces no reply at all rather than an empty one, so the absence of clipboard
  access is not itself a probe signal.
- **Diagnostic exposure:** clipboard payload bytes are not logged.
- **Existing tests:** screen-level clipboard sequence tests under
  `src/core/tests`; native policy and consent-state tests in
  `src/native/app/osc52.rs`.
- **Fuzz coverage:** `tests/protocol_fuzz.rs` generates OSC 52 set/query traffic
  biased toward invalid and oversized base64. The coverage-guided
  `terminal_stream` target also feeds arbitrary bounded OSC input through the
  owned parser and terminal model under multiple chunk schedules.
- **Residual risk:** the focus requirement is a strong mitigation but not a
  complete one - output rendered while the window is focused is the normal case,
  and a user who leaves a hostile process running in a focused window can still
  be prompted repeatedly. The rate limit bounds nuisance, not intent.

### B3 - Hyperlinks (OSC 8) and external openers

Where displayed data becomes a URL and a URL becomes a spawned process. The
highest-consequence boundary in the model, because it is the shortest path from
attacker-chosen bytes to process execution.

- **Attacker control:** the full URI, the link identifier, the displayed text,
  and the number of distinct links. Displayed text and destination need not
  agree, so the visible label is not evidence of the target.
- **Trust assumption:** the user's explicit modified click selects the action.
  A macOS default open of a terminal-originated local file also needs a fresh
  confirmation. Nothing opens a link automatically.
- **Current default:** links are recorded and underlined on hover, and open only
  on an explicit modified click - Ctrl and click on Linux and Windows, Command
  and click on macOS. There is no plain-click open, no hover-open, and no
  automatic open.
- **Validation and caps:** URIs bounded at `MAX_URI_BYTES` = 2083; the link
  table bounded at `MAX_TABLE_BYTES` = 4 MiB and `MAX_LINK_ENTRIES` = 8192 with
  a per-entry overhead charge of `ENTRY_OVERHEAD_BYTES` = 64, so link storage
  cannot be inflated by many tiny entries (`src/core/hyperlink.rs`). A scheme
  allowlist - `http`, `https`, `file`, `mailto`, matched case-insensitively -
  gates opening (`uri_has_openable_scheme`); everything else, including
  `javascript:`, is refused. The opener path is argv-only: every opener builds a
  string vector and never constructs a shell command line
  (`src/native/app/platform_opener.rs`), with a single spawn point
  (`src/native/app/interactive_paths.rs`). Platform dispatch is keyed on an
  explicit enumeration rather than scattered compile-time conditionals, so the
  macOS and Windows argv branches are unit-tested on any host. Desktop-entry
  reads for the open-with path are bounded at `MAX_DESKTOP_FILE_BYTES` =
  256 KiB (a longer file is read as its complete lines inside the cap, so a
  command line cut by the cap is never parsed), and content-type sniffing reads at most `MIME_SNIFF_BYTES` = 32 bytes
  (`src/native/app/open_with_ui.rs`, `src/native/app/platform_opener.rs`).
- **Failure behavior:** a disallowed scheme, an over-length URI, or an
  unresolvable target does not open and does not spawn. Unknown editor
  specifications degrade to opening the file without position rather than
  guessing a flag that could be read as a filename.
- **Diagnostic exposure:** a refused open can be logged with the scheme; full
  URIs are attacker-controlled and should not be logged at levels enabled by
  default.
- **Existing tests:** scheme-allowlist tests including the case-insensitivity
  and `javascript:` rejection cases (`src/core/hyperlink.rs`); argv-construction
  tests for all three platform branches
  (`src/native/app/platform_opener.rs`).
- **Planned fuzz target:** a URI-shaped target over scheme parsing plus argv
  construction, asserting that no generated input produces a shell
  metacharacter-sensitive command line on any platform branch.
- **Residual risk:** A confirmed local file can execute an application or
  script through its system handler. On macOS the dialog presents the captured
  decoded path with invisible and non-ASCII characters escaped; it cannot
  establish that the file or its handler is safe. Linux and Windows retain the
  existing modified-click behavior.

### B4 - Inline graphics payloads (direct transport)

- **Attacker control:** the full base64 payload, declared dimensions, format,
  chunk count, and placement parameters.
- **Trust assumption:** none. Declared dimensions are treated as claims and
  validated against the actual payload.
- **Current default:** the direct inline transport is enabled; it carries data
  in-band and touches no filesystem state.
- **Validation and caps:** pending encoded payload bounded at
  `MAX_PENDING_ENCODED_BYTES` = 96 MiB across chunks (`src/core/kitty.rs`), so a
  chunked transmission cannot grow without limit. The decoded image store
  applies its own bound of 64 MiB (`src/graphics/store.rs`). Sixel decoding is
  bounded at `MAX_WIDTH` and `MAX_HEIGHT` = 10,000, `MAX_PIXELS` = 16,777,216,
  `MAX_COLOR_REG` = 1024 color registers, and `MAX_PARAM` = 99,999,999
  (`src/graphics/sixel.rs`). The pixel cap applies to the drawn extent;
  buffer slack never refuses an image whose drawn pixels fit, because the
  decoder repacks to a tighter row stride instead. Row re-layouts are
  bounded per DCS at 16 canvases of pixels, a widening band re-lays out in
  geometric steps, and a band that only adds height keeps the most height
  headroom the drawn width allows, so a small payload cannot repeat near-64 MiB
  repacks while a filled rectangle needs about one.
  Dimension arithmetic uses
  checked multiplication because a `u32` squared fits in `u64` but the
  four-byte-per-pixel product does not (`src/graphics/store.rs`).
- **Failure behavior:** over-cap or malformed payloads produce a protocol error
  response and are discarded; the image is not partially placed.
- **Diagnostic exposure:** payload bytes are not logged.
- **Existing tests:** `src/core/kitty_tests.rs`,
  `src/core/kitty_delete_tests.rs`, `src/core/graphics_tests.rs`,
  `src/graphics/sixel_tests.rs`, `src/graphics/store_tests.rs`,
  `src/graphics/placement_tests.rs`, and a graphics fuzz suite
  (`src/core/graphics_fuzz_tests.rs`).
- **Planned fuzz target:** a coverage-guided target over the graphics envelope
  and Sixel decoder with a retained public corpus, bounded allocation, and
  deterministic crash reproduction.
- **Residual risk:** the 96 MiB pending bound is generous. A stream that
  repeatedly approaches it produces sustained allocation churn without ever
  tripping a cap.

### B5 - Named and shared-memory graphics transports

- **Attacker control:** the object name, and - for a co-resident attacker (A3) -
  the object contents.
- **Trust assumption:** that a named object inside the allowed prefix set was
  created by a cooperating program. This assumption is why the transport is off
  by default.
- **Current default:** **disabled.** `kitty_named_transports` defaults to
  `false` (`src/settings.rs`); named transports require explicit opt-in. Shared
  memory is Unix-only: the non-Unix implementation returns a transport error
  because `shm_open` and `mmap` have no portable analogue
  (`src/core/kitty_transport.rs`).
- **Validation and caps:** reads bounded at `MAX_TRANSPORT_READ_BYTES` = 96 MiB,
  enforced before any decode attempt, so a small file claiming enormous
  dimensions cannot become a decode bomb. Objects are opened read-only, then
  validated for size and content, and only then unlinked - a rejected object
  keeps its name rather than being destroyed by a failed read. The unlink also
  requires the name to still bind the object that was read, proven by its
  object number; where the platform reports none, the name is retained. Paths must be
  valid UTF-8 with no embedded null bytes.
- **Failure behavior:** validation failure produces the standard protocol error
  response. Rejected objects are not unlinked.
- **Diagnostic exposure:** transport errors carry a category, not payload
  content.
- **Existing tests:** `src/core/kitty_transport_tests.rs`.
- **Planned fuzz target:** a name-shaped target over path validation, asserting
  that no generated name escapes the allowed prefix set on either platform
  family.
- **Residual risk:** off by default, so the residual risk applies only to
  opt-in users. A co-resident attacker who can create an object in the allowed
  prefix set before the legitimate producer does can substitute pixel data. The
  read-only-then-unlink ordering limits this to content substitution rather than
  destruction.

### B6 - Temporary-file and ordinary-file graphics transports

The transport where terminal output names a host path and OdyTTY reads it. The
mechanism most directly opposed to G-READ, and deliberately narrowed relative to
the reference implementation.

- **Attacker control:** the path string, and whether a deletion marker is
  present.
- **Trust assumption:** that files inside the system temporary directories are
  not sensitive. This is why the allowlist exists rather than a general path
  filter.
- **Current default:** disabled together with the named transports
  (`kitty_named_transports` = `false`).
- **Validation and caps:** reads are restricted to a canonical temporary-
  directory allowlist - `/tmp`, `/dev/shm`, a canonicalizable `TMPDIR`, and on
  Windows the canonicalized system temporary directory (`allowed_temp_dirs`,
  `src/core/kitty_transport.rs`). Containment is verified by canonicalizing the
  *parent* directory and checking the prefix, because the file itself may not
  exist at validation time. On Unix the directory is then opened by walking
  those canonical components from `/` with `O_NOFOLLOW`: a link met during
  that walk refuses admission, and a pathname change after the directory is
  bound cannot redirect the read. Files are opened with `O_NOFOLLOW` on Unix so
  the kernel rejects symlinks. Windows opens the final component with
  `FILE_FLAG_OPEN_REPARSE_POINT` and rejects an opened handle carrying
  `FILE_ATTRIBUTE_REPARSE_POINT`. Both checks prevent a final-component link
  from being followed before the regular-file check. The temporary-file
  transport additionally requires the
  reference `tty-graphics-protocol` marker in the path and deletes the file
  before decode, so a decode failure still leaves nothing behind; rejected
  special files are never deleted. The size cap is applied to the raw file read
  before any decode.
- **Failure behavior:** a path outside the allowlist, a symlink, a missing
  marker, an oversized file, or a special file is refused with a protocol error
  and no read.
- **Diagnostic exposure:** transport errors name a category. Paths are
  attacker-controlled and should not be logged by default.
- **Existing tests:** `src/core/kitty_transport_tests.rs` covers path
  validation, prefix containment, symlink rejection, marker enforcement, and
  cap behavior.
- **Planned fuzz target:** as B5, plus a path-shaped target exercising
  parent-canonicalization against traversal and mixed-separator inputs.
- **Residual risk:** named transports remain off by default. The resolved
  final-component behavior is recorded as finding **E** below.

### B7 - Image decoding and resource bounds

- **Attacker control:** the full encoded byte stream and every header field,
  including declared dimensions and compression parameters.
- **Trust assumption:** none. File extensions are not trusted; content is
  sniffed.
- **Current default:** decoding is enabled for inline graphics and for the image
  viewer path.
- **Validation and caps:** decoding runs under an explicit limits object -
  `MAX_IMAGE_DIM` = 12,000 pixels per axis and `MAX_IMAGE_ALLOC_BYTES` = 256 MiB
  decoder allocation budget for native wallpaper/viewer reads
  (`src/native/image_decode.rs`). Subsequent RGBA conversion and resize buffers
  are outside that limits object; it is not a peak-memory cap for the pipeline.
  Format is determined by content sniffing rather than by filename, so a text
  file named with an image extension is classified by its bytes. The post-decode
  graphics store applies its own 64 MiB bound on what is actually uploaded, and
  background images are separately bounded at `MAX_BG_IMAGE_DIM` = 4096
  (`src/native/gpu/image.rs`).
- **Failure behavior:** reported I/O and decode errors return no image. These
  limits do not rule out dependency panics, later allocation failure, or a
  blocked filesystem read.
- **Diagnostic exposure:** decode failures are logged as a category without
  payload content.
- **Existing tests:** decode-bound tests in `src/native/image_decode.rs`;
  graphics fuzz coverage in `src/core/graphics_fuzz_tests.rs`.
- **Planned fuzz target:** a coverage-guided decoder target with a retained
  public corpus of malformed encodings, run under bounded memory.
- **Residual risk:** decoding delegates to a third-party image library. The
  limits object constrains decoder allocation but does not cover all conversion
  or resize allocations, and does not bound decode *time*. A pathological image
  within the dimension limits can still consume substantial memory or CPU.
  Advisory exposure through the image and font dependency graph is tracked by
  the dependency audit gate,
  not by this document.

### B8 - Clipboard channel, paste, and drag-and-drop

- **Attacker control:** clipboard contents (A4), which may include control
  characters and newlines intended to execute on paste.
- **Trust assumption:** paste is a user-initiated gesture, but its *content* is
  untrusted.
- **Current default:** bracketed paste is used where the application enables it,
  which is the standard mitigation against paste-executes-immediately.
  Native OS file-drop events are handled as path-text insertion under the
  confirm-first paste-safety policy; the dedicated file-drop contract lives in
  **B18**. Clipboard image paste into remote sessions remains a separate
  confirm-first path and is not file drop.
- **Validation and caps:** bracketed paste is bounded at
  `MAX_BRACKETED_PASTE_BYTES` = 8 MiB (equal to the attach-frame input limit,
  `MAX_CLIENT_INPUT_LEN`) and queued as one transaction so its
  framing can never tear mid-payload (`src/native/clipboard.rs`,
  `src/native/pty.rs`). An over-cap bracketed paste is refused whole rather than
  truncated, because a partial command line is still a command line. Plain
  paste has no comparable whole-payload cap and is deliberately written in
  `PASTE_CHUNK_SIZE` = 16 KiB chunks while one writer lock preserves ordering.
- **Failure behavior:** an over-cap bracketed paste is refused with a notice;
  no partial bytes are written to the pseudoterminal. Plain paste retains its
  existing chunked behavior.
- **Diagnostic exposure:** paste contents are not logged.
- **Existing tests:** paste chunking, framing, and cap tests in
  `src/native/clipboard.rs`.
- **Planned fuzz target:** a paste-shaped target asserting that chunk framing is
  never split across a bracketed-paste boundary for any input length.
- **Residual risk:** when bracketed-paste mode is inactive, multiline or
  control-bearing text can still be interpreted immediately by the child.
  v0.13.0 adds the confirmation boundary specified in B15 without trying to
  classify shell commands as safe or dangerous. The platform clipboard library acquires its RGBA buffer
  before handing it to OdyTTY; dimensions, raw bytes, and PNG output are bounded
  immediately after that handoff (finding **B**). Bracketed paste depends on the
  receiving application enabling it; a shell that does not is outside OdyTTY's
  control.

### B9 - Shell integration, environment, and process launch

- **Attacker control:** for A1, the contents of shell-integration report
  sequences - working directory, command text, exit status. For A2, the contents
  of the integration wrapper files.
- **Trust assumption:** integration fields are display and navigation data, not
  instructions. A reported working directory changes where a new tab starts; it
  never causes execution.
- **Current default:** integration wrappers are written into OdyTTY's own
  configuration directory and the detected shell is pointed at them; if any part
  fails, the command is left unchanged so shell startup never depends on
  integration plumbing (`src/shell_integration.rs`). Windows integration is
  provided for PowerShell.
- **Validation and caps:** working-directory reporting parses a
  `file://host/path` form, percent-decodes the path, and accepts only an empty
  or local host - a remote host in the field is not resolved or contacted.
  Drive-letter working directories are handled on Windows. Decoded paths with
  two leading slash/backslash separators are refused on Windows, including UNC
  and device forms. The same guard precedes metadata probes for interactive and
  restored cwds, the interactive path hover probe, the canonicalizing call that
  admits a Kitty named-transport path, and ConPTY child creation for direct
  callers. A directory the user typed (a profile `working_directory` or the
  command-line one) is the only exception: it is kept as typed, is not probed by
  the profile form or the missing-directory fallback, and reaches ConPTY child
  creation, so a hostile terminal program, saved layout or inherited directory
  can never aim a probe or child at a share while the user's own choice works.
  Fallback home directories also pass the guard. Unix double-slash paths keep
  their local semantics. Prompt marks are
  bounded by the same string caps as other operating-system commands (B1).
  Snapshot string fields are bounded at `DEFAULT_MAX_STRING_BYTES` = 4096
  (`src/core/snapshot_envelope.rs`).
- **Failure behavior:** an unparseable or non-local working-directory report is
  ignored. A failed integration write leaves the spawn command untouched.
- **Diagnostic exposure:** integration failures are logged as categories.
  Reported command text is attacker-controlled and must not be logged by
  default.
- **Existing tests:** `src/shell_integration.rs` unit tests; prompt-mark tests
  in `src/core/prompt_marks.rs`.
- **Planned fuzz target:** a field-shaped target over working-directory and
  prompt-mark parsing, asserting no panic and no path escape for arbitrary
  percent-encoded input, with Windows drive-letter and separator forms included.
- **Residual risk:** a hostile remote can set an arbitrary local-looking working
  directory, so a new tab may open somewhere unexpected. This is a usability
  surprise rather than an execution path, but it is real.

### B10 - SSH configuration import and connection invocation

The boundary that touches credential-adjacent data, and therefore the one with
the most deliberate omissions.

- **Attacker control:** for A2, the contents of an imported configuration file.
  For A1, nothing directly - terminal output cannot trigger a connection.
- **Trust assumption:** the configuration file is a display source, not an
  execution source.
- **Current default:** OdyTTY **never discovers a configuration path on its
  own** and **never follows `Include`** (`src/ssh_config.rs`). A caller must
  pass the exact path or bytes. Only quick-connect display fields are surfaced:
  `Host` aliases plus optional `HostName`, `User`, and `Port`. Key-material
  directives such as `IdentityFile` are ignored entirely - not parsed, not
  stored, not displayed.
- **Validation and caps:** `DEFAULT_SSH_CONFIG_MAX_BYTES` = 256 KiB,
  `DEFAULT_SSH_CONFIG_MAX_ENTRIES` = 1024, and
  `DEFAULT_SSH_CONFIG_MAX_FIELD_CHARS` = 512. Connection invocation is
  argv-only, never a shell string (`src/ssh_connect.rs`). On Unix, multiplexed
  connections use OpenSSH's `%C` hash of `%l%h%p%r` as their socket identity,
  keeping the effective local host, remote host, port, and remote user in the
  connection boundary without exposing them in the pathname. The containing
  directory is effective-UID-owned, non-symlink, and mode `0700`. Reachability
  probes use `BatchMode=yes` so no authentication prompt can be triggered by a
  probe. Probe error output is read to its end one line at a time and
  reduced to a few flags and the last offered-method list; at most
  `PROBE_EVIDENCE_LINE_CAP` = 2 KiB of one line is held at once
  (`src/ssh_connect.rs`, `src/native/app/connection_probe.rs`). Remote image-paste uploads and their
  cleanup are one-shot `ssh` commands with `ConnectTimeout=10`; each child is
  killed and reaped at its deadline (120 s for an upload, 15 s for cleanup) or
  when its tab closes, at most two uploads run at once, and an upload that
  settles after its tab closed removes its own remote file
  (`src/native/session/upload_lifecycle.rs`). No `BatchMode` is added there:
  without a multiplexed master, an upload may still authenticate through the
  user's askpass or agent.
- **Failure behavior:** over-cap files are truncated at the entry level rather
  than partially parsed into malformed entries; unparseable lines are skipped.
- **Diagnostic exposure:** host aliases and user names are personal data.
  Connection diagnostics must not record a combined user-and-host string at
  default log levels.
- **Existing tests:** parser and limit tests in `src/ssh_config.rs`; argv,
  `%C` socket-template/path-budget, directory-boundary, and probe classification
  tests in `src/ssh_connect.rs`.
- **Planned fuzz target:** a configuration-shaped target asserting bounded
  parsing, no panic, and no field leakage across entries for arbitrary bytes.
- **Residual risk:** low. The connection-host parser and every mutation path now
  share the bounded regular-file policy recorded in finding **D**.

### B11 - Session sockets, metadata, and state files

- **Attacker control:** for A3, attempts to connect to or squat on the session
  socket. For A2, the contents of metadata and snapshot files.
- **Trust assumption:** the runtime directory is owner-only and owner-verified.
- **Current default:** detachable session hosting is **Unix-only**; the module
  is compile-time gated and has no Windows implementation
  (`src/session_host/mod.rs`).
- **Validation and caps:** the runtime directory is created with mode 0700 and
  then validated: it must be a directory (checked with a non-following stat) and
  it must be owned by the current effective user, or startup fails
  (`src/session_host/socket.rs`). A stale path is only removed after confirming
  it is actually a socket - a non-socket path at the socket location is refused
  rather than deleted. Snapshot persistence is bounded at `MAX_SNAPSHOT_BYTES` =
  8 MiB, `MAX_WORKSPACES` = 512, `MAX_TABS_PER_WORKSPACE` = 512,
  `MAX_PANE_DEPTH` = 48, `MAX_TOTAL_LEAVES` = 8192
  (`src/native/persistence.rs`), with parse depth bounded at `MAX_PARSE_DEPTH` =
  128 (`src/native/persistence/json.rs`). State reads stop at the byte cap plus
  one, so a file that grows after its descriptor-length check is still rejected
  without an unbounded allocation. The host's PTY reader feeds a fixed 256-event
  queue (about 2 MiB at the 8 KiB read size), and each host-loop pass processes
  at most that many events before returning to client input, shutdown, child-exit,
  and idle handling. A continuously-writing child therefore receives normal PTY
  backpressure instead of growing userspace memory or starving host control flow.
  Attach input has a separate 8 MiB per-frame ceiling validated from the frame
  header before payload allocation, a fixed 16-event queue, and the same bounded
  per-pass processing rule. An attached peer therefore cannot create an
  unbounded event backlog or monopolize the loop with a continuous frame stream.
  Admission is bounded the same way: at most eight connections are accepted
  per pass, a hello is read without blocking under a two-second deadline and
  consumes only its own bytes, at most eight handshakes are pending (a further
  connection receives a rejected hello), and every host frame has a two-second
  whole-frame deadline written in 64 KiB chunks, so a connection that never
  sends its hello, dribbles it, or reads a snapshot slowly cannot hold the
  loop (`src/session_host/handshake.rs`).
  The two directions follow different write policies. For host-to-client
  frames, a deadline hit before any byte is a plain timeout and one hit
  mid-frame is a `TruncatedWrite`, and the host evicts the client in both
  cases: a client that accepts nothing would otherwise stall every later
  broadcast to the other attached clients. For client-to-host frames, the
  writer contract distinguishes a zero-progress send timeout (drop the frame,
  keep the stream) from a partial-progress timeout (`TruncatedWrite`: the
  stream is desynchronized and tears down visibly), so a stalled host cannot
  silently desynchronize the protocol (`src/session_host/protocol.rs`). Both client writers (the control client and the native attach client) bound a whole frame by one absolute budget, so a host that drains slowly cannot hold a writer or its lock across a large frame. Cell and row wire sizes are fixed and
  bounded (`src/core/snapshot_envelope.rs`). A restored snapshot whose scrollback holds a
  logical line over the live per-line ceiling of 2^20 source cells is refused
  before its history is rebuilt (`src/core/snapshot_envelope/validate.rs`).
- **Failure behavior:** ownership or type validation failure aborts rather than
  proceeding. A corrupt metadata file causes that one session to list with
  reduced information rather than aborting enumeration.
- **Diagnostic exposure:** session names are user-chosen and may be personal;
  paths in error context include the runtime directory.
- **Existing tests:** `src/session_host/tests.rs`, including deterministic
  stalling-writer tests that pin the progress-versus-teardown distinction;
  `src/session_host/admission_tests.rs` measures PTY output, attach, and
  shutdown latency against silent, dribbling, and slow-reading connections, and
  `src/session_host/handshake.rs` pins the handshake and frame-deadline rules;
  `src/session_host/host.rs` asserts the PTY queue capacity and per-pass fairness
  budget, the client-event queue and fairness budget, and the client protocol's
  input-frame boundary; `src/native/persistence/tests.rs` asserts the exact
  state-read byte boundary and boundary plus one.
- **Planned fuzz target:** a state-file target over metadata and snapshot
  parsing, asserting fail-closed behavior with no panic, no unbounded
  allocation, and no file access outside the runtime directory.
- **Residual risk:** low. Metadata reads now use the bounded, owner-validated,
  final-component-nonfollowing boundary recorded in finding **A**.

### B12 - Settings, theme, and workspace files

- **Attacker control:** for A2, full file contents.
- **Trust assumption:** none beyond same-user provenance.
- **Current default:** every configuration and theme read goes through one
  bounded helper.
- **Validation and caps:** `read_capped` bounds every read at
  `MAX_CONFIG_BYTES` = 1 MiB by reading at most the cap plus one byte, so an
  oversized file is detected without loading it (`src/settings/fs_read.rs`).
  Non-regular files produce an invalid-data error rather than blocking on a
  device. Warning accumulation is bounded at `MAX_WARNINGS` = 100 so a hostile
  file cannot produce unbounded log output on the reload thread. **The cap and
  behavior are identical on Linux, macOS, and Windows** - this is stated in the
  module and is a deliberate uniformity guarantee, not an accident of the Unix
  path.
- **Failure behavior:** an over-cap file is not loaded at all; the previous
  settings remain in effect. Parse failures degrade to defaults per field rather
  than rejecting the whole file.
- **Diagnostic exposure:** warnings name the setting and the problem, not the
  full file contents.
- **Existing tests:** `src/settings/fs_read.rs` cap tests and the suites under
  `src/settings/tests`.
- **Planned fuzz target:** a settings-shaped target asserting fail-closed
  parsing with no panic and no unintended file access, including Windows path
  and encoding forms.
- **Residual risk:** low. The same cap-plus-one and regular-file pattern now
  covers the sibling readers closed in findings A, C, and D.

### B13 - Hostile fonts

- **Attacker control:** for A2, the full font file - tables, offsets, lengths,
  and glyph programs.
- **Trust assumption:** installed system fonts are assumed well-formed. This
  assumption is weak: font files are complex binary formats parsed by
  third-party code.
- **Current default:** system font enumeration reads candidate files to extract
  family metadata, and the configured font is loaded at startup.
- **Validation and caps:** parsing is memory-safe Rust (`skrifa` for
  metadata and outlines behind an OdyTTY-owned font handle, `swash` for
  shaping and color glyphs, `ab_glyph_rasterizer` for coverage), and a parse
  failure returns an error rather than panicking
  (`src/text/face_meta.rs`). Every production whole-font read shares the 256 MiB
  regular-file boundary in `src/font_file.rs`; glyph rasterization output is
  bounded by atlas capacity. A font *collection* is read one face at a time
  rather than whole. Every offset and length in the collection header and the
  face's table directory is untrusted input: each is bounds-checked against the
  real file length before any seek, the table count is capped before it can size
  a directory read, and the assembled face size is checked against the same
  256 MiB boundary *before* any buffer is reserved -- so a corrupt or hostile
  header cannot drive an allocation from its own declared numbers.
  SVG-in-OpenType documents (`src/emoji/svg.rs`, rendered by `resvg` with
  every default feature off) are read through a checked `SVG ` index, capped
  at 1 MiB raw and after gzip decompression, parsed with DTDs refused and at
  most 20,000 XML nodes, and refused before conversion when nesting exceeds 64,
  reference expansion exceeds 80,000 nodes, a reference cycle exists, or the
  document uses patterns, filters (including CSS filter functions), masks,
  markers, or stylesheet `url(` references. Style text is read as CSS
  declarations with the `simplecss` parser `usvg` itself uses, so a filter,
  mask, or marker declaration is refused while the same words in a selector,
  value, or comment are not. The converted tree is then costed
  the way resvg renders it (nested isolation layers, clip buffers and masks,
  path coverage, and dashes) and refused when its raster work would exceed
  2^30 pixels or its live buffers 256 MiB at the slot size. Every image
  resolver returns nothing, so no file or network resource is read, and the
  raster is the color atlas slot.
- **Failure behavior:** an unparseable font is skipped during enumeration or
  falls back to the next candidate at load time.
- **Diagnostic exposure:** font paths may include a user's home directory and
  must not be logged at default levels.
- **Existing tests:** glyph corpus and rasterization smoke tests
  (`tests/glyph_corpus.rs`, `tests/stem_raster_smoke.rs`,
  `tests/emoji_pixel_smoke.rs`).
- **Planned fuzz target:** a font-shaped target over metadata extraction with a
  corpus of malformed and truncated font files, run under bounded memory.
- **Residual risk:** the unmaintained `ttf-parser` advisory exception was
  removed on 2026-09-19, when normal-text parsing moved to skrifa and the crate
  left both lockfiles. `.github/scripts/rustsec-audit.sh` treats a return of
  that crate as a regression. Finding **C** records the closed file-read
  boundary rather than an outstanding unbounded allocation.

### B14 - Resource exhaustion

Cross-cutting. Availability failures rarely come from one boundary; they come
from a bound that was applied to one path and missed on a sibling.

- **Attacker control:** volume, rate, and repetition at every boundary above.
- **Current defaults and caps:** the per-boundary caps listed throughout, plus
  the pseudoterminal write queue bounded at `QUEUE_BYTE_CAP` = 4 MiB
  (`src/native/pty_writer.rs`), output recording bounded at `MAX_FRAMES` = 600
  and `MAX_BYTES` = 24 MiB (`src/native/output_recorder.rs`), directory listing
  bounded at `MAX_DIR_ENTRIES` = 1024 (`src/native/settings_panel/path_picker.rs`),
  and picker result lists bounded at 40 entries across the overlay surfaces.
  Frame-recreation retry is bounded at `MAX_SKIPPED_FRAME_RECREATES` = 2 and
  `MAX_SKIPPED_RETRIES` = 8 (`src/native/app/frame.rs`) so a failing device cannot
  produce an unbounded retry loop.
- **Failure behavior:** bounded degradation. Frames are dropped rather than
  queued without limit; over-cap payloads are refused rather than truncated.
- **Existing tests:** cap tests colocated with each bounded module.
- **Planned mitigation:** continue systematic sibling-path review. Findings A,
  C, and D were instances of a guard applied to one of several parallel
  operations while its twins were missed; their closures route the sibling
  paths through shared bounded readers.
- **Residual risk:** unbounded *time* is less well covered than unbounded
  memory. Several boundaries cap allocation without capping work. Waits on
  external objects are bounded on interaction and render paths: files named by
  shell history, desktop entries, images, ssh config, and settings are opened
  through one regular-file gate (`src/bounded_io.rs`) that refuses FIFOs and
  devices without blocking; helper programs (`xdg-mime`, `fc-match`, `fc-list`,
  `wsl.exe`) run with a deadline and an output cap; runtime glyph lookup runs on
  a worker thread; and detached-session listing and kill use a nonblocking
  connect with a deadline. Decoding a large regular image file remains bounded
  CPU work on the opening thread.

## Planned workflow boundaries

The boundaries in this section are forward contracts. They describe behavior
that is planned but not necessarily implemented at the revision carrying this
document. Each implementation must replace its planned statements with source
anchors, exact caps, failure behavior, diagnostics, and executed tests before it
can be described as shipped.

Three prohibitions apply to every boundary below:

1. OdyTTY does not create a network listener for automation or terminal
   control.
2. Terminal output cannot confirm, authorize, arm, or trigger input to a child.
3. OdyTTY does not store credentials, authentication tokens, API keys, or other
   secrets for these features.

### B15 - Risky clipboard and PRIMARY paste

- **Attacker control:** A4 controls every pasted byte and may choose newlines,
  carriage returns, tabs, escape bytes, terminal controls, direction
  overrides that reorder how a command displays, empty lines, and an oversized
  payload. A focus change can race a confirmation UI.
- **Trust assumption:** the paste gesture selects the destination pane, not the
  safety of the clipboard contents. A string is never classified by shell
  meaning.
- **Current default and source anchors:** `src/native/paste_policy.rs` and
  `src/native/app/paste.rs` hold multiline, disallowed-control-bearing, or
  direction-override-bearing text before any byte reaches the PTY when the child has not enabled
  bracketed-paste mode. The overlay receives only escaped presentation data and
  original byte/line counts; raw text remains in App-owned transient state. The
  UI offers Paste, a lossless explicit one-line transform when available, or
  Cancel. Child-enabled bracketed paste and ordinary single-line text preserve
  the existing writer path. `warn_on_risky_paste` defaults on; `off` is an
  advanced global opt-out.
- **Validation and caps:** the predicate operates on the complete transaction,
  inspecting the original source text before the shipped plain-paste encoder
  normalizes LF, CRLF, and CR to CR. It normalizes no bytes merely for
  classification. The escaped preview is capped at 512 UTF-8 bytes after
  escaping. The reversible one-line output is offered only for multiline text
  without other disallowed controls and only when its computed allocation is at
  most 32 MiB. Shortcut, palette/menu, PRIMARY, and reserved automation or text-
  drop sources use one authority. PRIMARY is unsupported on macOS and Windows
  because those platforms have no such selection surface.
- **Failure behavior:** cancel, focus/owner change, pane exit, preview setup
  failure, a window-close request, or stale bracketed-paste state writes nothing.
  A confirmed transaction never gains an implicit Enter and is not split into
  implicit commands. Paste passes the held original text unchanged into the
  historical encoder; Paste as One Line visibly escapes CR/LF and doubles
  existing backslashes.
- **Privacy:** clipboard bytes are not logged, persisted in workspaces, copied
  into diagnostics, or included in notification text. The bounded escaped
  preview exists only in overlay state and is cleared on dismissal; raw text is
  dropped from App state at the same boundary.
- **Executed automated coverage:** `src/native/paste_policy.rs`,
  `src/native/tests/clipboard_paste.rs`, and the overlay input tests cover CR,
  LF, CRLF, empty lines, tabs, C0/C1/escape bytes, large payloads, cancellation,
  focus changes, alternate screen, bracketed mode, shortcut, palette, context-
  menu, PRIMARY, reserved-source parity, opt-out, and action routing. Independent
  Linux Wayland/X11, macOS, and Windows acceptance was performed for the release
  rather than inferred from hosted CI.
- **Residual risk:** after explicit confirmation, the child interprets the
  bytes according to its own input rules. Confirmation reduces accidental
  execution; it does not make a command safe.

### B16 - OSC notifications and progress

- **Attacker control:** A1 controls payload text, progress values, repetition,
  timing, malformed separators, spoofed titles, terminal controls, and attempts
  to keep an indicator alive forever.
- **Trust assumption:** none. An OSC notification/progress sequence is an
  untrusted request for bounded presentation, never a privileged application
  instruction.
- **Default:** supported OSC 9, OSC 777, and OSC 9;4 variants are
  explicitly enumerated. Unknown variants are consumed or ignored according to
  the parser contract. Output-derived state is owned by the emitting pane and
  rolls up only to that pane's tab, workspace, and session entry. Desktop
  notifications default to explicit one-shot requests or background/unfocused
  owners under user policy.
- **Validation and caps:** text is limited to 1,024 wire bytes with control
  characters stripped, but terminal-authored text is not copied into trusted
  app or OS chrome. It cannot become markup, a URL, a command, an action, or
  persistent chrome. Progress numbers are parsed into a bounded state
  machine, not rendered from attacker-supplied markup. Per-pane and global rate
  limits, deduplication, expiry, and dismissal are mandatory.
- **Failure behavior:** malformed or over-cap requests are discarded. Native
  adapter absence, permission denial, or API failure leaves in-app state only
  and is not reported as a native-delivery pass. Completion never steals focus.
- **Privacy:** OS notifications use generic application-owned wording by
  default. Raw OSC text, remote identities, credential-shaped text, and
  unredacted working-directory paths are not copied into desktop-notification
  chrome. Raw OSC payloads are not logged or persisted.
- **Required coverage:** hostile controls, maximum lengths, malformed progress,
  floods, focus/unfocus, owner exit, clear/reset, restoration, and independent
  Linux Wayland, Linux X11, macOS, and Windows adapter seams.
- **Residual risk:** sanitization cannot determine whether ordinary plain text
  is socially deceptive. The defense is untrusted-source labeling, bounded
  presentation, ownership, and policy rather than content guessing.

### B17 - Local automation

- **Attacker control:** A3 may attempt to connect, impersonate the user, replay
  frames, send oversized requests, address stale pane identities, or race
  application shutdown. A1 may print text resembling an automation request.
- **Trust assumption:** only a verified same-user local peer is eligible to
  request an operation. Same-user eligibility is necessary but does not turn a
  request into terminal-output authority.
- **Current default:** `automation_endpoint` is off. When enabled after the
  first presented frame, Linux and macOS use owner-private Unix sockets and
  Windows uses a local `\\.\pipe\odytty-control-<pid>` named pipe with an
  owner-only DACL, remote-client rejection, and mutual process-token SID
  checks. No TCP, UDP, HTTP, WebSocket, or other network listener exists.
  Requests use a versioned typed schema and structural object identities
  rather than shell command strings.
- **Quick-terminal visibility:** an opted-in same-user process may queue a
  quick-terminal visibility toggle. This is the same trust boundary as the
  existing structural actions: it grants no terminal input or content access.
  Bare Unix discovery is fail-closed, bounded to 32 owner-private candidates
  and one second, and refuses multiple eligible instances or any unclassified
  live socket rather than choosing by PID. Only definitive stale-connect and
  clean incompatibility results are skipped. Windows remains endpoint-explicit.
- **Validation and caps:** endpoint ownership/ACL, peer identity, frame length,
  field lengths, object generation, action authorization, and per-client rate
  are checked before mutation. The v0.15.0 protocol has no text-insertion or terminal-content-read capability;
  any future capability needs a separately reviewed contract.
- **Failure behavior:** unverifiable peers, stale identities, unknown actions,
  partial frames, and over-cap requests fail closed without changing terminal
  state. Shutdown removes or invalidates the endpoint.
- **Privacy:** the protocol does not expose scrollback, clipboard contents,
  environment, credentials, command history, private paths, or terminal output
  by default. It stores no bearer secret.
- **Required coverage:** wrong-user/ACL fixtures, stale and replayed IDs,
  oversized/partial frames, authorization changes, startup and shutdown races,
  and Windows-native lifecycle tests separate from Unix.
- **Residual risk:** a fully compromised same-user process can usually control
  the desktop session by other means. The boundary still prevents accidental
  cross-user and output-driven control and keeps capability scope reviewable.

### B18 - External file drop

- **Attacker control:** A4 chooses path text, path count, separators, shell
  metacharacters, newlines, invalid encodings, network/UNC forms, and drop
  timing. A path may name a symlink, device, or file whose contents are hostile.
- **Trust assumption:** a drop gesture selects path text for a pane. It does not
  authorize opening, reading, uploading, executing, or submitting the path.
- **Current default:** quote each path for the positively identified shell
  family, combine paths as inert arguments, and insert them through the shared
  paste-safety policy with no implicit Enter. Insertion proceeds only when the
  eligible local Unix launch shell owns and is the sole member of the PTY
  foreground group and its current executable still matches that shell family;
  OSC 133 and other terminal-authored output are never authority. An unknown
  shell, remote or attached pane, overlay, over-cap batch, or unsupported
  encoding refuses. Windows refuses path insertion with an explicit
  platform-unsupported notice because ConPTY has no foreground-group
  equivalent. On Wayland, winit emits no drop event; a companion non-owning
  `wl_data_device` supplies delivery. OdyTTY requests Copy only. An answered
  request admits only an unambiguous Copy; an unanswered request (Hyprland
  never handles destination `set_actions` and never sends the source any
  action) admits only a source that advertised Copy; Move-only or absent
  source actions refuse. OdyTTY never moves, copies, or deletes a file; only
  a source told "move" may delete, and no branch of this rule can produce
  that report on a known compositor. Accepted residual, stated in full in the
  [v0.15.0 contracts](v0.15.0-foundation.md#drag-action-negotiation-and-the-hyprland-admission-rule):
  a future compositor that reports Move to the source while still ignoring
  destination requests combined with a source that deletes uri-list data on
  Move. Neither condition is known to exist; both would have to hold at once.
  Native Wayland delivers one
  `text/uri-list` collection, so an over-cap drop (more than 128 files or
  256 KiB of path bytes) refuses the whole gesture; a later uri-list may start
  a fresh transaction. X11, macOS, and Windows still see one `DroppedFile` per
  path; overflow stays refused until cancel or focus-loss rather than opening a
  leftover preview. Additional OS and compositor device acceptance remain open.
- **Validation and caps:** cap collections at 128 paths and 256 KiB of path
  bytes before building preview text. Quoters are argv/text transformations with
  synthetic tests for Bash, Zsh, Fish, PowerShell, Windows drive paths, and UNC
  paths.
- **Failure behavior:** unknown shell, invalid path encoding, over-cap input,
  focus change, or cancellation writes nothing. The confirm dialog offers Paste
  or Cancel only.
- **Privacy:** dropped paths are not logged, restored, included in workspace
  metadata, or exposed through notifications. File contents are never read by
  the drop path.
- **Required coverage:** spaces, quotes, newlines, leading dashes, shell
  metacharacters, multiple paths, drive letters, UNC paths, missing files,
  focus changes, and all four platform legs.
- **Residual risk:** a correctly quoted path may still name a dangerous file;
  only the user's later shell command determines what happens to it.

### B19 - Broadcast input

Version 0.16.0 implements this boundary. Membership is an explicit,
in-memory set. It is never saved, and a new pane does not join on its own.

- **Attacker control:** A1 can print convincing prompts or instructions and can
  try to trigger terminal modes. A4 can synthesize ordinary input events within
  the limits of the trusted desktop session.
- **Trust assumption:** only an explicit user gesture may select panes and arm
  broadcast. Focus alone is not authorization.
- **Current default:** off. The user adds one pane at a time from the command
  palette or the terminal menu (`toggle-broadcast`, no default chord).
  `Ctrl+Shift+X` (`stop-broadcast`) empties the set and is not sent to a
  shell. `BROADCAST n` and `RECV` labels show the set. A read-only receiver
  is skipped. A paste that contains a line break is confirmed with receiver,
  hidden, and remote counts. Receivers in other windows of the process are
  included. Local automation has no send-text action.
- **Validation and caps:** pane membership is resolved by stable identities at
  every transaction. Paste traverses the risky-paste policy before fan-out.
  Per-pane bracketed mode is honored independently; one destination failure does
  not silently change the bytes for the others.
- **Failure behavior:** owner/window change, pane exit, restoration, or stale
  membership disarms or removes the affected target. Terminal output and
  automation without the explicit capability cannot arm or confirm broadcast.
- **Privacy:** input bytes are not logged. Broadcast membership is transient
  unless a future explicit persistence contract says otherwise.
- **Required coverage:** group edits, mixed bracketed modes, pane exit, window
  moves, focus changes, paste cancellation, partial writer failure, and
  restoration.
- **Residual risk:** a user can intentionally broadcast destructive input. The
  defense is explicit scope and durable visibility, not command classification.

### B20 - Presentation triggers

- **Attacker control:** A1 controls all matchable output and can flood, overlap,
  or conceal trigger text with terminal controls.
- **Trust assumption:** trigger matching is presentation-only.
- **Planned default:** disabled until the user defines a bounded literal or
  regular-expression rule. A match may highlight or request a bounded
  notification. It may not send input, run a command, open a URL, upload a
  file, mutate a profile, call automation, or arm broadcast.
- **Validation and caps:** cap rule count, pattern length/complexity, scan
  window, matches per update, retained state, and notification rate. Matching
  uses logical plain text and never raw OSC metadata.
- **Failure behavior:** invalid or over-budget rules are disabled with a
  bounded diagnostic. Output continues through the ordinary terminal path.
- **Privacy:** matched text is not persisted or logged unless separately and
  explicitly exported under the logging boundary.
- **Required coverage:** pathological patterns, output floods, overlapping
  matches, reflow, scrollback eviction, restore, and proof that every prohibited
  side effect is unreachable.
- **Residual risk:** a hostile program can intentionally produce configured
  match text and cause visual noise within rate limits.

### B21 - Session logging and replay export

- **Attacker control:** A1 controls terminal content, including secrets printed
  by programs, private paths, control sequences, and high-volume output. A2 may
  control a selected destination file.
- **Trust assumption:** logging is an explicit user decision with a visible
  active state. Merely opening replay does not authorize persistence.
- **Planned default:** off and private. Export is plain text or an explicitly
  versioned sanitized format, never a hidden background transcript.
- **Validation and caps:** require an explicit destination, owner-private file
  creation where the platform supports it, total and per-session byte limits,
  rotation/stop policy, and control-sequence stripping for plain text. Existing
  files are not silently overwritten.
- **Failure behavior:** write error, cap exhaustion, destination replacement,
  or loss of permission stops logging visibly. Terminal I/O continues and no
  expected output is regenerated.
- **Privacy:** logs may contain highly sensitive user data. They are excluded
  from workspace/layout snapshots, diagnostics, crash reports, test corpora,
  and notifications. OdyTTY stores no encryption key or secret for them.
- **Required coverage:** exact cap, cap plus one, symlink/reparse-point sibling
  paths, disk-full/write failure, rotation, control stripping, shutdown, and
  platform permissions.
- **Residual risk:** explicit logs can capture secrets that applications print.
  The product cannot reliably redact arbitrary terminal content.

### B22 - Serial devices

- **Attacker control:** a connected device controls every incoming byte and may
  stall reads/writes, disconnect mid-frame, change identity, or emit hostile
  terminal sequences. A4/A2 may influence the selected device path.
- **Trust assumption:** device selection and permission grant are explicit.
  Device output is as untrusted as PTY output.
- **Planned default:** no serial support ships without real Linux, macOS, and
  Windows hardware validation. No automatic device discovery result opens a
  session or writes bytes.
- **Validation and caps:** a future implementation must pin supported device
  identity rules, permissions, baud/framing options, bounded queues, timeout and
  disconnect behavior, and platform-specific enumeration. It reuses the parser
  bounds but not PTY lifecycle assumptions.
- **Failure behavior:** unavailable hardware, permission denial, or unsupported
  platform behavior is reported distinctly and does not fall back to a guessed
  device.
- **Privacy:** device names and serial numbers are personal identifiers and are
  not logged or committed in fixtures. Synthetic aliases are used in tests.
- **Required coverage:** real hardware on all claimed platforms plus synthetic
  disconnect, stall, flood, encoding, and permission fixtures.
- **Residual risk:** until those gates exist, serial remains deferred rather
  than described as supported.

### B23 - Restored workflow metadata

- **Attacker control:** A2 controls workspace, layout, profile, future monitor,
  and session metadata files. A1 may have supplied OSC titles, cwd values,
  prompt marks, or notification text before the snapshot was written.
- **Trust assumption:** restored data is descriptive structure, not an
  instruction to replay commands or recreate output-derived authority.
- **Planned default:** workspace/layout restore continues to create fresh
  shells except for an authenticated supported detached-session reattach.
  Transient notification text, automation grants, broadcast armed state,
  trigger matches, risky-paste confirmations, and logging-active state are not
  restored. A profile is referenced by name and resolved through current policy.
- **Validation and caps:** existing state-file size/depth/count and ownership
  bounds remain. Every new field is versioned, length-bounded, and has a safe
  absent/default value. Stable object IDs are never trusted without a current
  generation and owner check.
- **Failure behavior:** unknown, stale, hostile, or unsupported fields are
  ignored or degrade that pane to a fresh shell. No field causes input, URL
  opening, file upload, notification delivery, automation, or profile mutation.
- **Privacy:** command text, scrollback, environment, clipboard contents,
  notification bodies, dropped paths, logs, and secrets remain excluded.
  Named-profile files may contain user-authored commands, directories, host
  aliases, and non-secret environment values, so they are written atomically as
  owner-private metadata. The profile schema has no credential field and
  rejects secret-shaped keys and private-key material recursively before parse
  or write succeeds. Benign unknown keys round-trip at every schema-owned
  object without becoming executable authority.
- **Required coverage:** malformed and oversized metadata, stale IDs, missing
  profiles, Unix reattach, Windows fresh-shell restore, partial version upgrades,
  and proof that transient authority does not survive restart.
- **Residual risk:** user-chosen titles, host aliases, and working directories
  remain personal metadata. Existing owner-private storage and public-fixture
  rules continue to apply.

### B24 - Command-output export egress

- **Attacker control:** A1 controls the displayed command output, including
  escape sequences, hyperlinks, inline images, OSC metadata, private paths,
  large Unicode text, and attempts to conceal content. A2/A3 may race or replace
  the user-selected destination with a symlink, Windows reparse point, or
  different file before completion.
- **Trust assumption:** an explicit export action authorizes one verified OSC
  133 command range, and the native dialog authorizes one destination. Neither
  action makes terminal metadata trustworthy. Terminal output cannot choose the
  path, filename, overwrite decision, or export format.
- **Implemented default:** export is unavailable without a current non-stale command
  range. The internal `rfd` adapter in AD-13-11 obtains a destination through the
  platform-native save dialog. Cancellation writes nothing. Only sanitized
  plain text from the canonical cell-text projection crosses the egress
  boundary. Scrollback export is a separate pair of palette actions. It uses
  the same writer, 32 MiB cap, and native dialog, and it can also write
  sanitized self-contained HTML: text is escaped, only `http` and `https`
  links become anchors, and images and scripts are not embedded.
  Command-output export itself stays plain text.
- **Content validation and cap:** the export includes visible logical text and
  line breaks only. Terminal escape bytes, OSC/DCS/APC payloads, hidden prompt
  metadata, hyperlinks' targets/IDs, image payloads/placement data, private cwd
  metadata, and session fields are excluded. UTF-8 output is capped at
  `MAX_COMMAND_EXPORT_BYTES` = 32 MiB before any destination is created. An
  over-cap export is refused whole and never truncated. Grapheme clusters are
  not split at range or size boundaries.
- **Destination validation:** the application supplies only a neutral suggested
  filename. The selected destination's parent and final component are opened or
  inspected without following the final component. An existing Unix symlink or
  Windows reparse point is refused. An existing regular file is replaced only
  after explicit native-dialog overwrite consent and a final identity/type
  recheck; a raced or changed destination fails closed.
- **Private atomic write:** create a same-directory, unpredictable,
  create-exclusive temporary regular file with mode 0600 on Linux/macOS and an
  owner-restricting security descriptor on Windows. Write the complete bounded
  bytes, flush and sync according to the platform contract, then atomically
  rename/replace the validated destination. Failure or cancellation leaves no
  partial final file and removes the temporary file best-effort. If the
  filesystem cannot provide the required atomic replacement semantics, export
  fails rather than falling back to truncate-in-place.
- **Platform contract:** Linux Wayland and Linux X11 independently exercise the
  XDG-portal dialog plus the same Unix writer boundary. macOS exercises the
  native windowed dialog, Unix no-follow/private-mode writer, and atomic rename.
  Windows exercises the native dialog, reparse-point refusal, owner-restricted
  creation, replacement consent, and Windows atomic replacement behavior. No
  platform result is inferred from another leg.
- **Failure behavior:** stale range, over-cap output, dialog unavailability,
  cancellation, invalid parent, symlink/reparse destination, missing overwrite
  consent, create/write/sync/rename error, or destination race writes no partial
  final file and surfaces a bounded in-app error. Terminal operation continues.
- **Privacy and diagnostics:** exported text can contain secrets that were
  visibly printed, so export is always explicit. Content, destination paths,
  suggested names derived from terminal output, and temporary names are not
  logged, restored, notified, or added to test corpora. No secret or credential
  is stored to support export.
- **Required coverage:** sanitized controls/OSC/DCS/APC, hyperlinks, images,
  cwd metadata, exact 32 MiB/cap-plus-one behavior, combining/ZWJ boundaries,
  cancel, new file, overwrite accept/deny, symlink/reparse refusal, destination
  race, short write, sync/rename failure, temp cleanup, and all four platform
  legs.
- **Residual risk:** plain visible output may itself contain sensitive content;
  OdyTTY cannot infer or redact arbitrary secrets without changing the requested
  text. The explicit action, destination choice, bounded private write, and lack
  of background export are the security boundary.

### B25 - Owner shaping and bidirectional planning

- **Attacker control:** A1 controls the scalars of every cell: which scripts
  appear, how many extension scalars a cell retains, joiners and invisible
  controls, and right-to-left runs of any length and nesting. Installed fonts
  and their shaping tables are an A2-controlled input to the same code
  (B13).
- **Trust assumption:** terminal text and font tables are untrusted. Shaping
  and reordering are presentation only: they never decide cell ownership, width,
  cursor position, selection, copy, search, or export, which stay logical.
- **Current default:** font-backed owner shaping (`script_shaping`, on by
  default) shapes one width owner at a time with `harfrust` and draws the result
  as an overlay over the owner's cells, extended by at most one following blank
  cell when the ink is wider than the owner (the borrowed cell keeps its own
  content, selection, hit target, and copy). Bidirectional display order
  (`bidi_reorder`) is opt-in and off by default.
- **Validation and caps:** an owner is shaped only when its scalars belong to a
  tuned script group plus ZWJ, ZWNJ, and Vedic marks, or when it holds more than
  one scalar of one script outside the exclusion list (with Inherited marks and
  those joiners), and it retains at most `OWNER_SCALARS` = 17
  (`src/complex_shaping/mod.rs`; the extension count is capped at
  `MAX_COMBINING` = 16, `src/core/types.rs`). A shaping result holding
  `.notdef`, a glyph id past `u16`, or more than `MAX_RUN_GLYPHS` = 64 glyphs is
  discarded. A contextual joining run never crosses a row, a script, a face, or
  a bidi level; it is shaped on the text face, or on a fallback face that maps
  every letter (at most `MAX_JOINING_FACES` = 64 distinct fallback faces per
  atlas, `src/atlas/mod.rs`), a result holding `.notdef`
  or a glyph id past `u16` draws per cell, mark offsets are clamped to the `i16`
  range, and an overlay covers at most 255 cells, longer runs splitting at
  cluster boundaries (`src/ligature.rs`, `src/ligature/joining.rs`). The bidi
  planner (`src/core/bidi/mod.rs`) accepts a paragraph of at most
  `MAX_BIDI_PARAGRAPH_OWNERS` = 16,384 owners, `MAX_BIDI_PARAGRAPH_BYTES` = 16
  bytes per owner, and `MAX_BIDI_PARAGRAPH_ROWS` = 16,384 physical rows, and an
  owner at most `MAX_BIDI_OWNER_WIDTH` = 4 cells wide.
- **Failure behavior:** bounded degradation. An owner that cannot be shaped, or
  whose font is missing or still resolving, keeps the per-cell path for that
  frame. A paragraph over any bidi cap, or with malformed owner widths, gets
  identity layout (logical order) rather than an error. Neither path truncates
  or alters terminal content.
- **Platform contract:** the same code runs on Linux Wayland, Linux X11, macOS,
  and Windows; host fonts differ per platform and no result is inferred from
  another leg.
- **Required coverage:** over-cap and malformed owners, extension-scalar
  boundaries, `.notdef` and oversized shaping results, paragraph, byte, row, and
  owner-width caps with identity layout, mixed-direction paragraphs, and
  logical copy and selection under both shaping and reordering.
- **Residual risk:** `harfrust` and the font tables it reads are third-party
  parsing of untrusted font data inside the process; the per-owner glyph cap and
  the bounded paragraph size limit the work, but a hostile installed font can
  still make a shaping call slow.

### B26 - Optional update check

- **Attacker control:** the network path and the server's answer (a captive
  portal, a TLS-inspecting proxy, or a hostile server): any status, header
  block, body, redirect, TLS behavior, or delay. A2 for the state file, which
  a same-user attacker can edit.
- **Trust assumption:** the answer is untrusted text that is reduced to one
  version number, and nothing else from it is kept. The check never downloads,
  installs, or runs anything, and never opens an address taken from the answer:
  the release page is built locally from the parsed version.
- **Current default:** off. The only outbound connection OdyTTY makes by
  itself is the optional update check: one HTTPS GET to api.github.com, with
  redirects and cookies off, a 32 KiB header limit, a 64 KiB body limit,
  strict typed parsing of four fields, a 5 second limit, and a fixed
  User-Agent. OdyTTY asks once whether to turn it on, new and existing
  installs alike, with no answer selected; the answer is
  reversible in Settings, and `ODYTTY_UPDATE_CHECKS_ENABLED` overrides the
  config file. A manual Check for updates makes one request and changes no
  setting.
- **Validation and caps:** a durable reservation under one cross-process lock
  (fresh setting resolution, eligibility, and the reservation write together;
  any lock or write failure means no request) and an in-process start gate that
  is asked immediately before name resolution and again before the connection,
  ordered against revocation by one mutex. A result whose permit was revoked is
  dropped and never displayed; the persisted result is shown only while checks
  are on. The automatic daily cap, backoff after failures, and a 30-second
  manual cooldown bound the rate. The state file is at most 1 KiB, owner-private on Unix, and rewritten
  when malformed.
- **Failure behavior:** quiet. Automatic failures show nothing; manual
  failures name the class in plain words. An oversize, malformed, redirected,
  or unexpected answer is a counted failure with backoff, never a partial
  result.
- **Privacy:** GitHub sees the network address and timing; a proxy or network
  operator can see the host. No terminal content, usage data, OdyTTY version,
  system, or user or device identifier is supplied by OdyTTY, and no cookies
  are stored. Only an outcome class is logged.
- **Required coverage:** offline injected-transport tests for revocation at
  every boundary, hostile response and state-file tables, clock rollback,
  cross-process reservation races, and a structural audit
  (`tests/network_audit_boundaries.rs`) that pins where the HTTP and JSON
  crates, sockets, name resolution, and the single fetched address may appear.
- **Residual risk:** the TLS stack (rustls with bundled roots) and the HTTP
  parser are third-party code handling untrusted bytes in process, and an
  abort-on-panic hook means a latent parser panic would end the process; the
  update code itself contains no panicking construct on untrusted data (pinned
  by test).

## Platform process and privilege boundaries

### Linux

Child processes are launched through OdyTTY's own pseudoterminal layer using
`openpt`, `grantpt`, `unlockpt`, and `TIOCGPTPEER`, with the window size set via
`TIOCSWINSZ`. Children become session leaders with a controlling terminal, so
the POSIX foreground process group is available and signal delivery follows
standard semantics. Master end-of-file behavior is normalized. Session sockets
are Unix domain sockets in a 0700 owner-verified runtime directory.

### macOS

The same POSIX pseudoterminal path as Linux. The opener is the `open` command
(and `open -R` for reveal) rather than the freedesktop utilities; application
enumeration for the open-with path uses the platform workspace interface, which
is content-type aware, so the magic-byte sniffing fallback has no caller there.
Session hosting follows the Unix path.

### Windows

Windows behavior is stated explicitly rather than inferred from the Unix path,
because the process model differs at the foundation.

- **Process creation.** There is no fork-and-exec, no controlling terminal, and
  no process group. A child is launched with `CreateProcessW`, attaching the
  pseudoconsole through the pseudoconsole thread attribute on an extended
  startup information structure (`src/pty/windows.rs`). Because the shape
  differs, the Unix pseudoterminal-pair entry point has no Windows analogue and
  stays compile-time gated; pseudoconsole creation happens inside the spawn
  path instead.
- **Argument handling.** Command lines are built from argument vectors through
  the standard library's own quoting. That quoting is correct for the documented
  `CommandLineToArgvW` rules but does **not** escape command-interpreter
  metacharacters. Therefore untrusted strings are never routed through the
  command interpreter: the default-open path uses an argument-vector form
  targeting the file explorer specifically for this reason
  (`src/native/app/platform_opener.rs`).
- **Console-window suppression.** OdyTTY ships as a graphical-subsystem binary
  with no attached console, so spawning a console child with no creation flags
  would allocate a fresh console and flash a window. Every such spawn - SSH
  probes, SSH uploads, openers - routes through one helper that sets
  `CREATE_NO_WINDOW` (`src/native/app/win_spawn.rs`). The flag is a harmless
  no-op for graphical children, so the helper guards every spawn site uniformly.
  A new spawn site that bypasses it is a defect.
- **Helper program lookup.** On Windows a helper started by name (`ssh`,
  `wsl.exe`, the notification `powershell.exe`, the file opener, a bare editor
  name) goes through `win_spawn::helper_command`, which resolves the name to an
  absolute file in the executable's directory, `System32`, the Windows directory
  or an absolute `PATH` entry, and refuses a name found nowhere. `std` alone
  would also search relative `PATH` entries, so a planted helper there could run
  before a later genuine one. A program given with a directory part (a
  configured editor path) is the user's own choice and is used as given. A Store
  app execution alias counts as a program file; a directory, a dangling link or
  a link to a directory does not. The
  `%ProgramFiles%` and `%SystemRoot%` bases of the default shell lookup must be
  drive-absolute. Unix and macOS lookup is unchanged.
- **Process containment.** Terminating a child tree uses a per-session job
  object with the kill-on-job-close limit, which is the pseudoconsole answer to
  the missing POSIX process-group kill. This is **best-effort**: if job creation
  or assignment failed at spawn time, termination degrades to terminating the
  root process only, and descendants may survive. There is no Windows equivalent
  of the POSIX foreground process group, so foreground-job detection always
  reports an unknown state. The close confirmations treat it as idle and do
  not prompt; opening a saved layout treats it as busy, so it asks before
  replacing the window's only pane instead of closing it silently.
- **Environment and paths.** Environment variables are inherited and augmented
  at spawn. Path handling accommodates drive letters throughout, including
  drive-letter working directories reported by shell integration, and file
  reference construction converts separators and inserts the leading slash the
  URI form requires so that a drive letter is never parsed as a URI authority
  (`src/paths/file_uri.rs`).
- **Session persistence.** Detachable session hosting is **not available on
  Windows.** The session-host module is Unix-gated in its entirety; there is no
  detached host process, no Unix domain socket, and no resumable session. A
  Windows user's sessions end with the window.
- **Connection multiplexing.** Connection reuse through `ControlMaster`,
  `ControlPersist`, and socket multiplexing is compiled out on Windows because
  the OpenSSH client there does not implement it (`src/ssh_connect.rs`). Windows
  connections are therefore independent; the socket-directory boundary that
  exists on Unix has no Windows counterpart.
- **Graphics transports.** The shared-memory transport is unavailable and
  returns a transport error. The temporary-file transport uses the canonicalized
  system temporary directory as its allowed prefix. The `O_NOFOLLOW` symlink
  rejection is Unix-only; see finding **E**.
- **Shell integration.** PowerShell integration emits the standard prompt-mark
  sequences. The integration wrapper mechanism used for Unix shells does not
  apply.

Windows correctness is verified by the blocking `windows-latest` continuous-
integration leg, which builds and runs the full automated suite. That leg is
authoritative for automated behavior on Windows and is the only automated
authority available. It cannot confirm manual, perceptual, or hardware-dependent
behavior, and a Linux or macOS result is never a substitute for a Windows one.

## Test and fuzz coverage map

| Boundary | Present today | Planned coverage-guided target |
| --- | --- | --- |
| B1 parser and UTF-8 | transition oracle, split-feed corpus, three deterministic fuzzers | segmenter and machine pair, retained public corpus |
| B2 clipboard sequences | screen and native policy tests | reached through the operating-system-command arm of B1 |
| B3 hyperlinks and openers | allowlist and three-platform argv tests | URI plus argv construction |
| B4 inline graphics | protocol, delete, store, placement, Sixel suites, graphics fuzz | graphics envelope and Sixel decoder |
| B5 named and shared memory | transport validation tests | transport name validation |
| B6 file transports | path, symlink, marker, cap tests | path validation including Windows forms |
| B7 image decoding | decode-bound tests | malformed-encoding corpus |
| B8 paste and drag-drop | chunking and framing tests | paste framing invariants |
| B9 shell integration | unit and prompt-mark tests | field parsing with Windows path forms |
| B10 SSH configuration | parser, limit, argv, probe tests | configuration parsing |
| B11 sessions and state | stalling-writer and protocol tests | metadata and snapshot parsing |
| B12 settings and themes | cap and parse tests | settings parsing with Windows forms |
| B13 fonts | glyph corpus and raster smoke tests | malformed font corpus |
| B15 risky paste | shared original-text predicate, bounded escaped preview, cancellation/owner checks, opt-out, and clipboard/PRIMARY/future-source routing tests | independent four-leg native acceptance and hostile platform-event fixtures |
| B16 notifications/progress | bounded OSC 9/777/9;4 parsing, generic trusted chrome, pane ownership, rate/expiry, restoration-default, and native-adapter command fixtures | manual native-delivery acceptance on each platform |
| B17 local automation | Unix socket + Windows named-pipe transport, owner-bridge, hostile-client, and CLI fixtures | same-user IPC, authorization, schema, stale-ID, and lifecycle fixtures |
| B18 file drop | shell quoting, paste-policy routing, Unix ownership, Windows platform refusal, and App-route fixtures | platform event delivery and hostile-path fixtures on each OS |
| B19 broadcast input | `native::tests::broadcast_input` and the multi-window broadcast tests: explicit membership, read-only skip, receiver failure, cross-window delivery, stop chord | coverage-guided fan-out of mixed bracketed modes, paste cancellation, and partial writer failure |
| B20 triggers | no product surface | bounded matching and proof of prohibited side-effect isolation |
| B21 session logging | transient in-memory replay bounds only | private file creation, cap, write-failure, rotation, and sanitization fixtures |
| B22 serial devices | no product surface | real-hardware gates plus bounded disconnect, stall, and flood fixtures |
| B23 restored workflow metadata | current bounded workspace/session restore suites | new-field versioning, transient-authority exclusion, and platform restore fixtures |
| B24 command-output export | plain-text command export, plus scrollback text and HTML tests in `scrollback_export` and `scrollback_export_app`; the writer, cap, and dialog are shared | sanitized cap, native dialog, no-follow/reparse, overwrite, private atomic writer, cleanup, and four-leg fixtures |
| B25 owner shaping and bidi planning | owner-shaping and bidi unit and conformance tests (`complex_shaping`, `core::bidi`); no dedicated fuzz target | bounded-time owner and paragraph fuzz target covering the caps above, including identity-layout fallback |

Every planned target must retain a provenance-safe public corpus, run under
bounded allocation and bounded time, reproduce crashes deterministically, and
minimize each crash to a permanent regression fixture before the finding is
closed. No private terminal transcript is ever ingested as corpus material.

## Residual risks and completed closures

An external public review in 2026-09 reported 14 further findings; their
per-item dispositions, code citations, and regression evidence are recorded in
[security-review-2026-09.md](security-review-2026-09.md).

Five issues were identified by source inspection at the revision this document
describes and are stated at exactly the scope demonstrated - no exploitation
beyond that scope is claimed. Findings A through E are now closed with focused
tests. Each closure carries its own tests and sibling-path sweep.

### Finding A - Session metadata reads are bounded and reject final-component symlinks

- **Anchor:** `read_session_metadata` in `src/session_host/registry.rs` opens
  metadata through the owner/private sensitive-file boundary. On Unix the open
  uses `O_NOFOLLOW | O_NONBLOCK`, validates the opened descriptor as a regular
  file owned by the effective user, and reads no more than 64 KiB plus one
  detection byte.
- **Scope demonstrated:** focused tests accept valid metadata exactly at the
  cap, reject cap plus one, and reject a final-component symlink without reading
  or modifying its sibling target. The containing runtime directory remains
  mode 0700 and owner-validated (`src/session_host/socket.rs`).
- **Why the boundary matters:** descriptor validation prevents a pathname swap
  from turning a checked path into a different object, while the second
  cap-plus-one read check catches a regular file that grows after its metadata
  length is observed.
- **Unix and Windows:** Unix-only, because session hosting is Unix-only.
- **Status:** resolved for the session-metadata read boundary.

### Finding B - Clipboard image processing is bounded before PNG encoding

- **Anchor:** `read_image_png` in `src/native/clipboard.rs` validates the
  platform-provided dimensions and RGBA length against the shared 12,000-pixel
  and 256 MiB image limits before compression. PNG output writes through a
  fixed-cap buffer and stops one byte past the 10 MiB upload ceiling.
- **Scope demonstrated:** focused tests cover the exact raw-byte boundary,
  boundary plus one, excessive dimensions, malformed RGBA shape, and the PNG
  output detection byte. The platform clipboard API necessarily owns its RGBA
  acquisition before returning it; OdyTTY performs no further unbounded
  allocation or compression work after that handoff.
- **Why the boundary matters:** clipboard contents are an untrusted channel
  (A4). Oversized dimensions or buffers now stop before compression, while an
  incompressible image cannot grow the encoded buffer without limit.
- **Unix and Windows:** all platforms with clipboard image support.
- **Status:** resolved for OdyTTY-owned clipboard image processing after the
  platform clipboard handoff.

### Finding C - Font-file reads share one regular-file and size boundary

- **Anchors:** direct text-font loading, metadata enumeration, and emoji-font
  loading all route through `read_font_file` in `src/font_file.rs`.
- **Scope demonstrated:** the shared reader validates both the path metadata and
  the opened object as regular files, rejects a known oversized file before
  allocation, and stops at 256 MiB plus one detection byte if the file grows.
  Focused tests cover the exact cap boundary, non-regular paths, and the
  preserved symlink-to-regular-file behavior used by system font installs.
- **Why the boundary matters:** enumeration can inspect many filesystem entries
  during startup. One audited policy now bounds every production whole-font
  read before the parser receives owned bytes.
- **Unix and Windows:** all platforms; font enumeration runs on each.
- **Status:** resolved for production font-file reads.

### Finding D - Connection-host reads share one bounded regular-file policy

- **Anchors:** normal parsing plus `append_adhoc_host`, `edit_host_block`, and
  `remove_host_block` in `src/connection_hosts.rs` route through
  `read_hosts_file`. The parser retains its bounded-prefix behavior, keeping
  only the complete lines of a cut prefix; mutations reject a file over 256 KiB
  because truncating unseen bytes would be unsafe, and refuse a file that is
  not valid UTF-8 rather than rewrite it from a lossy decode.
- **Scope demonstrated:** the shared reader validates the path and opened object
  as regular files, uses a nonblocking open on Unix, and detects growth with one
  byte beyond the mutation ceiling. Focused tests cover the exact boundary,
  boundary plus one, and all three mutation paths leaving oversized input
  unchanged. Mutation output is also prevented from crossing the same ceiling.
- **Why the boundary matters:** parsing and mutation now apply one whole-file
  allocation policy, while editing continues to preserve every accepted byte.
- **Unix and Windows:** all platforms.
- **Status:** resolved for every production `hosts.conf` reader and mutation.

### Finding E - Windows file transports reject final-component reparse points

- **Anchor:** `read_regular_file` in `src/core/kitty_transport.rs` opens the
  final component with `FILE_FLAG_OPEN_REPARSE_POINT` on Windows, then rejects
  the opened handle when `FILE_ATTRIBUTE_REPARSE_POINT` is present. Unix keeps
  its `O_NOFOLLOW | O_NONBLOCK` descriptor boundary. `validate_path` separately
  canonicalizes and allowlists the parent directory on every platform.
- **Scope demonstrated:** a `cfg(windows)` integration test constructs a real
  file symlink inside the platform temporary directory, drives it through the
  public Kitty graphics surface, and requires the `symlink-rejected` response,
  no placed image, and an unchanged target. The test is part of the blocking
  `windows-latest` suite and fails rather than skipping when the runner cannot
  construct its fixture.
- **Why the boundary matters:** opening the reparse point itself makes the
  decision about the opened object rather than about a pathname checked before
  open. A final-component redirect therefore stops before size inspection or
  content read.
- **Unix and Windows:** Unix rejects final-component links at `open`; Windows
  rejects an opened final-component reparse-point handle. Other non-Unix
  platforms retain the regular-file check.
- **Status:** resolved in implementation and guarded by blocking Windows-only
  coverage; the Windows CI result remains the authoritative execution evidence.

## What this model does not cover

- **Quantitative risk.** No likelihood or impact scores are assigned. The
  findings above are ordered by boundary, not by severity.
- **Dependency advisories.** Third-party advisory exposure is tracked by the
  dependency audit gate and its recorded exceptions, not duplicated here.
- **Guarantees.** This document describes bounds that exist and gaps that
  remain. It does not assert that the enumerated boundaries are the complete
  set; a boundary absent from this catalog is an omission to be corrected, not
  an implicit statement that none exists.
- **Platform-specific verification.** Finding E carries a blocking Windows-only
  regression because Linux and macOS execution cannot establish Windows reparse-
  point behavior. Findings A through D carry the focused closure evidence stated
  above.
