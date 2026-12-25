# OdyTTY Feature Reference

Use this guide to understand OdyTTY's terminal behavior, configure the native
app, and work with tabs, panes, workspaces, remote hosts, and shell integration.
For installation and a shorter overview, start with the
[README](../README.md).

## Contents

- [Platform Support And Known Gaps](#platform-support-and-known-gaps)
- [Configuring OdyTTY](#configuring-odytty)
- [Terminal Compatibility](#terminal-compatibility)
  - [Query The Running Font](#query-the-running-font)
  - [Paste Safety](#paste-safety)
  - [Drop Local File Paths](#drop-local-file-paths)
- [Text, Emoji, And Graphics](#text-emoji-and-graphics)
  - [Render Text And Symbols](#render-text-and-symbols)
  - [Ambiguous Character Width](#ambiguous-character-width)
  - [Ligatures, Shaping, And Bidirectional Text](#ligatures-shaping-and-bidirectional-text)
  - [How Text Is Drawn](#how-text-is-drawn)
  - [Render Color Emoji](#render-color-emoji)
  - [Display Inline Graphics](#display-inline-graphics)
- [Tab And Pane Workflow](#tab-and-pane-workflow)
  - [Open, Close, And Switch Tabs](#open-close-and-switch-tabs)
  - [Adjust The Tab Bar](#adjust-the-tab-bar)
  - [Split A Tab Into Panes](#split-a-tab-into-panes)
  - [Stacked And Floating Pane Layouts](#stacked-and-floating-pane-layouts)
  - [Make A Pane Read-Only](#make-a-pane-read-only)
  - [Secure Keyboard Input](#secure-keyboard-input)
  - [Broadcast Input](#broadcast-input)
  - [Export Scrollback](#export-scrollback)
  - [Organize Workspaces And The Rail](#organize-workspaces-and-the-rail)
  - [Close Workspaces And Handle Shell Exit](#close-workspaces-and-handle-shell-exit)
  - [Restore Workspaces And Open Layouts](#restore-workspaces-and-open-layouts)
  - [Save And Reopen Named Layouts](#save-and-reopen-named-layouts)
  - [Open Local Tools](#open-local-tools)
  - [Summon A Quick Terminal](#summon-a-quick-terminal)
  - [Merge Windows From The Keyboard](#merge-windows-from-the-keyboard)
  - [Move Tabs And Panes Between Windows](#move-tabs-and-panes-between-windows)
  - [Control OdyTTY Locally](#control-odytty-locally)
- [Shell Integration](#shell-integration)
  - [Enable Prompt-Aware Actions](#enable-prompt-aware-actions)
  - [Command-Output Actions](#command-output-actions)
  - [Notifications And Pane Monitors](#notifications-and-pane-monitors)
  - [Prompt Key Enhancement (bash/zsh)](#prompt-key-enhancement-bashzsh)
  - [Search Actions, History, And Directories](#search-actions-history-and-directories)
  - [Replay Recent Output](#replay-recent-output)
  - [Connect To Saved Or Ad-Hoc Hosts](#connect-to-saved-or-ad-hoc-hosts)
  - [Control Remote Sessions](#control-remote-sessions)
  - [Paste Images Into Remote Sessions](#paste-images-into-remote-sessions)
  - [Manage Detached Sessions](#manage-detached-sessions)
  - [Open Interactive Paths](#open-interactive-paths)
  - [Rebind Local Actions](#rebind-local-actions)
- [Settings And Themes](#settings-and-themes)
  - [Cursor Presentation](#cursor-presentation)
  - [Electric Blue](#electric-blue)
  - [Follow A Local Palette](#follow-a-local-palette)
  - [Follow The Desktop Theme](#follow-the-desktop-theme)
  - [Change Or Disable The Background Image](#change-or-disable-the-background-image)
  - [Make The Window Transparent](#make-the-window-transparent)
- [Update Notifications](#update-notifications)

## Platform Support And Known Gaps

OdyTTY is a broad pre-1.0 terminal. Each release's additions and platform results
are in its [release notes](releases/README.md).

- **Linux:** the primary target. Wayland first, X11 supported, x86_64 packages.
- **macOS:** Apple Silicon releases. Intel Macs use the
  [source build](install.md#build-from-source).
- **Windows:** x86_64 releases through Scoop or the portable zip.

Windows sessions use bundled Microsoft ConPTY 1.25.260930003 to carry graphics
through the native console transport. Keep the complete Windows package
folder when installing or upgrading. Offline integrity checks reject missing
or changed native files before creating a PTY. Automated fixed Sixel coverage
checks transport and core image/cursor state; native pixel and IME acceptance
remain separate from those checks.

Known gaps include the following:

- Windows detached and resumable session hosting.
- Font shaping outside the tuned script groups has HarfBuzz reference
  fixtures for 17 scripts (see the [shaping roadmap](shaping-roadmap.md)); other
  scripts' owners are shaped without a recorded reference.

## Configuring OdyTTY

Most customization happens inside OdyTTY. Hand-editing a config file is
optional: the settings panel, pickers, and command palette provide the primary
in-app paths. For a shorter tour of what ships enabled and which opt-ins fit
particular workflows, start with the [settings guide](settings-guide.md).

| Task | Where to do it | What happens |
| --- | --- | --- |
| Browse and edit settings | `Ctrl+Shift+,` | Changes apply live in the terminal behind the panel |
| Find a setting | Press `/` inside Settings | Filters by name, config key, description, or group |
| Save changes | `Ctrl+S` inside Settings | Writes only changed rows to `odytty.conf` |
| Choose a theme | `Ctrl+Shift+H` or Settings → Themes | Opens the theme picker |
| Choose a font | Open a font row in Settings → Fonts | Opens the bundled and system font picker |
| Run an action | `Ctrl+Shift+P` | Opens the command palette |
| Configure tabs and panes | Settings → Layout | Groups Tabs, Workspace rail, Panel, and Panes |

The settings panel is keyboard- and pointer-driven. Arrow keys move through
sections and rows, `Enter` activates a choice, and `Esc` clears a search or
closes the panel. Clicking a numeric row starts text entry; the first keystroke
replaces the prefilled value so a new number can be typed directly. Left and
Right step numeric rows on the same grid as the pointer buttons. In settings
search, Left and Right leave both the query and settings unchanged. Background
visibility accepts only finite numbers from 0 to 1; invalid input leaves the
current value unchanged. Choosing an image enables its treatment and default
visibility together; choosing no image preserves those dependent settings.
No-image and automatic readability choices survive later edits.

`Ctrl+Shift+,` and Settings from the terminal content menu open the section
list. Settings from the empty tab strip, a workspace slot, or the empty
workspace rail opens Layout directly.

Edits apply live, but the config file is not changed until you press `Ctrl+S`.
A selected row whose startup environment variable is present names that
variable ahead of its help text. Save still writes the edit, while the
startup variable wins when the saved file is reloaded. Remove the variable
for the saved value to take effect on next launch. The notice shows names
only and is available on Linux Wayland, Linux X11, macOS, and Windows.
A configuration reload preserves pending edits, open text entry, search, and
navigation. Pending values stay in the editor even when the same setting
changes in the file; other settings adopt the reloaded values. Theme-builder
drafts also survive reloads, and cancelling restores the reloaded theme.
The keybinding editor keeps accepted overrides and in-progress capture or
confirmation across configuration reloads. Discard restores the reloaded
bindings and other settings. Wheel scrolling moves the list and highlight while
browsing, and is inert during chord capture, conflict confirmation, and the
unsaved-close prompt on Linux Wayland, Linux X11, macOS, and Windows.
Conflict and close questions retain their controls
while a reload notice appears separately. Theme text edits keep their Enter/Esc
instructions alongside reload and validation feedback. The edited color role and
its input buffer remain visible whenever at least one role row fits.
Saving uses a preservation-first writeback: comments, blank lines, key order,
and unknown or future keys stay in place, while changed keys are rewritten and
missing changed keys are appended. OdyTTY saves through a same-directory
temporary file and rename instead of truncating the file in place.

`odytty.conf` and `hosts.conf` share a single-writer, temporary-file, sync, and
atomic-rename path. On Unix, a new file is created with mode `0644`; a stricter
existing mode is preserved, while group/other-write and execute bits are
clamped back to that `0644` ceiling. Windows preserves inherited ACLs.

Settings resolve in this order:

| Priority | Source | Intended use |
| --- | --- | --- |
| 1 | Built-in defaults | A complete usable setup |
| 2 | `odytty.conf` | Durable preferences |
| 3 | `ODYTTY_*` environment variables | Session-scoped overrides |

On Unix, the config path is `$XDG_CONFIG_HOME/odytty/odytty.conf`, falling back
to `~/.config/odytty/odytty.conf`. On Windows it is
`%APPDATA%\odytty\odytty.conf`. OdyTTY polls the resolved file about once per
second and applies valid external edits live; environment-pinned values remain
pinned for that session.

The optional file format is dependency-free `key = value` text with `#`
comments:

```conf
theme = odyssey-default
font_family = Victor Mono
font_size = 20.0
render_quality = high
```

See [Runtime Knobs](runtime-knobs.md) for every config key, environment
variable, range, default, and reload rule. The
[annotated config](odytty.conf.example) is a starting point for readers who
prefer to edit the file.

## Terminal Compatibility

The Unix-only diagnostic `--interactive` frontend has bounded reader queues,
services input and resize between output drains, and refuses host-terminal
pastes over 8 MiB whole. Resize failures are logged and retried while retaining
the previous geometry. Child-exit completion drains captured output through
in-order EOF, with a 250 ms reader-EOF fallback for held-open descendants.
Forced EOF drains up to 256 KiB of currently readable master bytes, retries
nonblocking wake requests, and presents the final state on reader disconnect.
It is available on Linux and macOS; Windows rejects it.
See the [CLI reference](runtime-knobs.md#introspection-and-shell-integration-commands)
for the exact bounds.

OdyTTY owns its parser and terminal model. The supported surface covers common
shells and full-screen terminal applications:

| Area | Supported behavior |
| --- | --- |
| Text and attributes | Printing, UTF-8 chunking, SGR attributes including legacy SGR 21 double underline, 256-color, and truecolor |
| Cursor and editing | Cursor movement including CNL/CPL line-relative redraw controls, erase, insert/delete character and line, insert/replace mode (IRM), repeat, and reverse index |
| Screen state | Scroll regions, origin mode, tab stops, bracketed paste, focus reporting, and alternate-screen modes 47/1047/1048/1049 |
| Character sets | G0/G1 designation, SO/SI selection, and DEC Special Graphics mapping for ncurses ACS line drawing |
| OSC sequences | OSC 0/2 titles, OSC 7 working directories, OSC 8 hyperlinks, bounded OSC 9/777 notifications, OSC 9;4 progress, OSC 52 clipboard write plus opt-in read, OSC 133 prompt marks, and OSC 4/10/11/12 dynamic colors |
| Queries and controls | DSR status and cursor position reports, including DECXCPR (`CSI ? 6 n`, answered as `CSI ? row ; column R` for the single page), DECRQM/DECRPM, XTWINOPS, XTGETTCAP, DECRQSS, rectangle operations, selective erase, synchronized output mode 2026, and grapheme cluster mode 2027 (reported permanently set, under the cluster profile and its listed differences from UAX #29 in [SPEC](../SPEC.md#grapheme-cluster-mode-dec-private-mode-2027)) |
| Pointer input | Broad mouse reporting, including X10, normal, button-event, any-event, focus events, UTF-8, SGR, urxvt, legacy encodings, and SGR-pixel mode 1016 |
| Keyboard input | Mode-aware legacy encoding, negotiated Kitty keyboard protocol, and IME composition |

DECSERA erases character and cluster payloads while retaining stored cell
rendition and protection, including blanks produced by wide-pair boundary
repair. Erased hyperlink metadata is cleared. DECERA, DECSEL and DECSED keep
the current-blank rendition policy; the [specification](../SPEC.md)
records the VT510 basis and compatibility choice.
These terminal-core rules are shared by Linux Wayland, Linux X11, macOS and
Windows.

SGR-pixel mode reports true physical pixel coordinates from the native window.
In a split, coordinates are relative to the focused pane and clamped to that
pane's own pixel size, so a drag past its edge never reports a point outside
its screen.
Alternate scroll mode 1007 is on by default and translates the wheel into
cursor-key presses on the alternate screen. Full-screen applications that do
not track the mouse therefore scroll at the configured `scroll_wheel_lines`
rows per notch.

The Kitty keyboard protocol is a negotiated overlay. With no Kitty flags
active, legacy bytes are preserved. Under the disambiguate flag, modified
`Enter`/`Tab`/`Backspace` (for example `Ctrl+Enter`, `Shift+Enter`,
`Ctrl+Backspace`) become distinct CSI-u sequences while the unmodified keys
stay on their legacy bytes.

A key press that OdyTTY itself handles (typing in search, the multiplexer
prefix and its pane command, a shortcut, or dismissing a held pane) is not
sent to the pane, and neither are that key's repeats or its release, so a
program using Kitty event reporting or Windows Win32-input mode never sees a
release without its press. A key pressed while the pane had input keeps
sending its release to that pane. Bound navigation and scrolling shortcuts repeat while held. Actions that create,
close, duplicate, toggle, launch, copy, paste, select, export, or clear input
act once per press. Active search and overlays retain their own repeat handling.

xterm's modifyOtherKeys (`XTMODKEYS`, levels 1 and 2) is supported as a
compatibility layer for applications that select it by `TERM` - Vim's default
`keyprotocol` and emacs both do under `xterm-256color`, and tmux negotiates
extended keys through it. Modified keys encode as
`CSI 27 ; modifier ; codepoint ~`, the level is per-screen with the same
reset behavior as the Kitty flags, and `XTQMODKEYS` reports it. When an
application enables both protocols (fish does), non-zero Kitty flags win.

On Windows, a console application can request ConPTY Win32 input with DEC
private mode 9001. While that mode is active, OdyTTY sends complete Win32 key
records, including key-up state, virtual-key and scan codes, Unicode text,
modifier flags, and repeat counts. The Unicode text is the text Windows
produced for the key, so a dead key that cannot combine with the next letter
sends both the accent and the letter. A key whose text needs more than one
UTF-16 unit (an emoji or other supplementary character, composed text, or that
dead-key pair) sends one key-down record per unit with the same key identity;
its key-up is one record. This preserves input such as
`Ctrl+Backspace` word deletion in PowerShell and distinct `Shift+Enter`.
The application requests the mode; there is no OdyTTY setting, and the mode is
inert on Unix. When it is inactive, Kitty, modifyOtherKeys, and legacy input
continue through their normal selection rules.

On Linux display stacks, editing keys are normalized before shortcut and PTY
dispatch whether the compositor reports a named key or its translated control
character. Backspace, Tab, Shift+Tab, Enter, Escape, and forward Delete retain
their ordinary behavior; at an enhanced Bash or Zsh prompt,
`Ctrl+Backspace` remains distinct and word-deletes. Fish continues to manage
its own keyboard protocol.

Clipboard consent owns consumed physical keys through their releases, so held
keys do not leak into the shell when the prompt closes. Only fresh presses
make consent decisions. About diagnostics copy shows the clipboard result.

A mouse drag selects the cells between its ends, a double-click selects a
word, and a triple-click selects the whole logical line under the pointer:
every row the terminal joined by wrapping one long line, including rows
scrolled above or below the window, up to the line breaks around it. Copying
it gives the line without inserted newlines, the same text a drag across the
wrap gives, with bidirectional reordering on or off. Dragging after a
double-click or triple-click grows the selection by whole words or lines.
Rows a program separated with its own line breaks stay separate lines, as in
xterm. Linux, macOS, and Windows share this behavior.

### Query The Running Font

A program inside a pane can ask OdyTTY for the font the window is drawing with,
without reading any configuration file. The query is an XTGETTCAP request
(`DCS + q`) for either or both of two OdyTTY-specific names:

| Name | Value |
| --- | --- |
| `odytty-font-family` | The family name of the loaded primary face |
| `odytty-font-size-px` | The live font size in logical pixels, as a decimal number |

A reply is `DCS 1 + r name=value ST` with the name and value hex-encoded, and
`DCS 0 + r ST` for a name that cannot be answered. The family is read from the
face that was actually loaded, so a requested family that was not found reports
the bundled fallback, and an explicit font file reports its own name. The size
follows the same resolution as the window: `font_size` in the configuration,
profile and `ODYTTY_FONT_SIZE` overrides, and the live zoom. These names use
pixels and a family name, so they are separate from the Kitty `font_family` and
`font_size` capabilities, which mean a PostScript name and points and are not
answered.

For a pane attached to a detached session on Unix, several windows can show one
session with different fonts. The window that most recently had focus answers,
and it stays the answering window while unfocused; before any window has had
focus, the first attached reporting window answers. When it detaches or
disconnects, the next most recently focused window takes over. Windows report to the session
host only if the host advertises the capability in its attach reply, so an
older window or `odytty attach` client keeps working unchanged and is never
the answering window. A window that loses its loaded face withdraws its report, and the next
reporting window answers. A session with no reporting window, such as a
headless host, answers `DCS 0 + r ST`. Windows has no detached session host, so there
only a local pane answers.

### Paste Safety

OdyTTY's risky-paste confirmation is a structural safeguard for text entering
a child that has **not** enabled terminal bracketed-paste mode. It does not try
to understand shell syntax or decide whether a command is safe. The child
application controls bracketed-paste mode; interactive shells and editors such
as Fish commonly enable it while their input editor is active. In that normal
case OdyTTY preserves the existing bracketed transaction without adding a
second confirmation dialog.

With `warn_on_risky_paste = on` (the default), the dialog opens only when all
of these conditions are true:

1. A native text paste is requested for the active pane.
2. The destination child currently reports bracketed-paste mode as disabled.
3. The original text contains a CR or LF line break, a Unicode control
   character other than Tab, or a direction embedding, override, or isolate
   control (U+202A to U+202E, U+2066 to U+2069), which can make a command
   display in a different order from the bytes the shell receives.

| Original text and destination state | Result |
| --- | --- |
| Single line with ordinary text, Unicode, or tabs; bracketed paste off | Paste directly |
| CR, LF, CRLF, empty lines, another control character, or a direction override or isolate; bracketed paste off | Show the risky-paste dialog |
| Any text while the child has bracketed paste on | Preserve the existing bracketed-paste path; no dialog |
| Any text with `warn_on_risky_paste = off` | Use the historical encoder; no dialog |

Classification examines the complete original transaction before any line
ending normalization. The dialog escapes controls and invisible format
characters (direction marks, overrides and isolates, zero-width space,
byte-order mark, soft hyphen) for display, wraps the preview by display
columns, caps the rendered preview at 512 UTF-8 bytes, and reports exact original line and byte
counts even when the preview is truncated. Raw clipboard text stays in
transient application state: it is not logged, persisted in a workspace,
placed in diagnostics, or copied into notification text.

The choices have explicit behavior:

- **Paste** sends the held original text through the existing encoder. It does
  not append Enter or split the confirmation into implicit commands.
- **Paste as One Line** is offered only for multiline text without another
  disallowed control and when the reversible result is at most 32 MiB. It
  displays CR/LF as visible `\r`/`\n` text and doubles existing backslashes;
  it does not silently discard or merge source bytes.
- **Cancel** writes nothing. Focus loss, a destination-pane ownership change,
  pane exit, window close, preview setup failure, or a stale bracketed-paste
  state also cancels the held paste. The focus-loss cancel is applied once the
  event batch that delivered the loss is complete, so a compositor that re-sends
  keyboard focus at drop time (Hyprland) does not discard the preview a file
  drop just raised; a loss that is not regained in the same batch still cancels.

Shortcut, command-palette/menu, context-menu, and Linux PRIMARY paste use the
same policy. PRIMARY has no platform surface on macOS or Windows. Native path
drops always stage a bounded preview and require explicit
confirmation, even when bracketed paste is enabled. Confirmation rechecks the
same pane, mode, focus, Unix PTY foreground group, sole group membership, and
launch-shell executable; it never appends Enter. Remote and attached panes
refuse local paths, and
Windows refuses insertion because ConPTY exposes no equivalent foreground-group
authority. External text-drop and automation-paste functions remain reserved
entry points with test coverage, not live user input routes: `winit` delivers
`DroppedFile(PathBuf)` for native paths on X11, macOS, and Windows, but no
text-drop window event. On Wayland, winit emits no drop event; a companion
non-owning `wl_data_device` supplies path delivery instead. Backend delivery
still requires per-platform hands-on validation. The v0.15.0
automation protocol exposes no input operation. See the
[development boundaries](v0.15.0-foundation.md). The setting can be changed through
Settings, `warn_on_risky_paste` in `odytty.conf`, or
`ODYTTY_WARN_ON_RISKY_PASTE`; disabling it is an advanced global opt-out.

### Drop Local File Paths

OdyTTY handles OS file-drop events as path text, not as open, read,
upload, or execute. Dropped local paths share the paste-safety confirmation
path above: bounded preview, explicit **Paste** or **Cancel**, and never an
appended Enter. **Paste as One Line** is not offered for file-drop batches.
A path with a control character, a line or paragraph separator, or a direction
embedding, override or isolate control (U+202A..U+202E, U+2066..U+2069) is
inserted as visible byte escapes in Bash, Zsh and Fish, so the command line
shows what the shell receives; PowerShell refuses such a path. Other Unicode,
including combining marks, emoji and the left-to-right and right-to-left marks,
stays literal. Paste keeps its own preview rules.

Linux and macOS insert only when an eligible local launch shell owns and is the
sole member of the PTY foreground group and its current executable still
matches that shell family. On Linux, a process record retained across task
release gets one fresh read: a vanished PID is ignored, and a live record is
checked normally. Unresolved, malformed or unreadable process metadata and
additional foreground-group members still refuse insertion.
Remote and attached panes refuse local paths. Open
overlays refuse with `Close the current dialog before dropping files.` Windows
refuses insertion with
`File drop insertion is not available on Windows in this version. Copy the path manually.`
because ConPTY exposes no foreground-process-group authority. On Wayland,
winit emits no drop event, so a companion non-owning `wl_data_device` on
winit's display supplies it. OdyTTY requests the Copy action and only Copy.
If the compositor answers that request, only an unambiguous Copy answer admits
the drop; Move, Ask, or an ambiguous answer refuses it with an actionable
notice. If the compositor never answers (Hyprland, which ignores destination
action requests and also never reports an action to the source), the drop is
admitted only when the source itself advertised Copy as an allowed action;
a Move-only source is refused. OdyTTY performs no file operation in any case:
it inserts quoted path text after confirmation and nothing else, so no branch
of this rule moves or deletes a file. The full mechanism, the Hyprland
specifics, and the exact residual are in the
[v0.15.0 contracts](v0.15.0-foundation.md#drag-action-negotiation-and-the-hyprland-admission-rule).
X11, macOS, and Windows keep their existing winit drop events. Device evidence
on native Hyprland, nested KWin, Windows, and macOS is recorded in
[acceptance/v0.15.0.md](acceptance/v0.15.0.md); acceptance on additional
compositors and hardware beyond those remains open. A native Wayland
`text/uri-list` is one bounded collection: more than 128 files or 256 KiB of
path bytes refuses the whole gesture and does not leave a leftover confirm.
A batch inside those limits is also refused whole when its paths, quoted for
the shell, exceed 1 MiB; byte escapes can make a quoted path several times
longer than the raw path.
A later Wayland uri-list may start a fresh transaction after that refusal.
A Wayland uri-list that names no local file (another scheme, another host, a
query or fragment, or a malformed escape) inserts nothing and shows a notice
saying so.
X11, macOS, and Windows still see one `DroppedFile` per path, so overflow stays
refused until cancel or focus-loss; leftover events do not open a fresh
preview. See
[Paste Safety](#paste-safety) and the
[v0.15.0 contracts](v0.15.0-foundation.md#file-drop-insertion).

A bracketed paste is queued as one transaction containing the opening marker,
sanitized text, and closing marker, so unrelated input cannot split the frame.
A bracketed paste whose complete framed payload exceeds
`MAX_BRACKETED_PASTE_BYTES` = 8 MiB is refused whole, before it is encoded,
with a failure notice. The limit equals the attached-session input frame
limit, so local and attached sessions accept the same pastes. Plain,
non-bracketed paste has no comparable whole-payload rejection and remains
deliberately chunked; it is normalized and written one chunk at a time, so
the text is not copied whole before it reaches the outbound queue, and a
broadcast paste shares one copy of the text among receivers in other windows. Input that is lost after it was written (the outbound
queue overflowing behind a stalled program, or an attached session dropping a
frame while its host is not reading) raises an "Input lost" notice with the
byte count, and the log records `pty_write_overflow` or `pty_input_dropped`. A
typed key, IME commit, mouse report, or pointer, palette, prefix or
selection-edit write whose write to the session fails raises an "Input not
delivered" notice. With child bracketed-paste mode off, original multiline or
control-bearing text is held behind a bounded escaped preview before PTY
writing. The dialog reports original line and byte counts and offers Paste,
reversible Paste as One Line when available, or Cancel. Safe single-line and
child-enabled bracketed paste retain their existing byte behavior.

IME pre-edit appears inline at the cursor and committed text is sent to the
shell. This supports CJK input methods and compose-key or dead-key accents.
The input method's candidate window anchors at the focused pane's cursor
cell and follows it while a composition shows text: a window resize or a
program moving the cursor relocates it on the next frame, at the cursor cell
that frame draws. A split, close or other pane layout change ends the
composition, as switching panes does. A commit from a composition that ended
on another pane is never typed into the newly active pane, however late it
arrives; a commit without a composition (an emoji picker or on-screen
keyboard) reaches the active pane after a key press, a click or a window focus
change there.

The terminal bell (`BEL`) has no audible mode:

| `bell` value | Behavior |
| --- | --- |
| `urgent` | Requests window attention when unfocused; this is the default |
| `visual` | Shows a brief, readability-safe screen flash |
| `all` | Requests attention and shows the flash |
| `off` | Disables bell feedback |

## Text, Emoji, And Graphics

### Render Text And Symbols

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

Victor Mono is bundled and selected by default at 20 logical pixels with line
height `1.0`. JetBrains Mono is also bundled and selectable through
`font_family`.

The font picker separates always-available **Bundled Fonts** from host
**System Fonts**. Its bundled symbol fallback is a chain of Nerd Fonts v3 and
v2 faces, so PUA prompt icons work without a host-installed Nerd font and
remain compatible with configs from either Nerd Font era. Family names are
measured and cut in terminal cells (wide and combining names fit their row), a
filter with no match reads "no family matches the filter", and moving back to
the top keeps the **Bundled Fonts** header in view.

Bundled and discovered system families both resolve without hand-written
configuration. A partial family name filters to fixed-pitch faces, then chooses
one matching family: shortest normalized name first, then alphabetical order.
Bold, italic, and bold-italic
faces come from that family and prefer normal width before weight distance.
This selection rule is shared by Linux, macOS, and Windows.

On Linux and other fontconfig hosts, runtime fallback resolves
missing glyphs off the render path. A resolver panic or a helper deadline or
output-limit failure disables runtime fallback for that session and wakes the
windows, so later requests settle without a face. Windows and macOS run the
same worker for script faces, described next.

Printable ASCII keeps its prebuilt cell positions. A primary face that maps an
ASCII glyph keeps its original raster; a missing glyph uses the first covering
face in the configured fallback chain. If the static chain misses, runtime
fallback is requested when that ASCII cell is ensured for drawing. Latin-1
glyphs continue through the dynamic scalar fallback path.

Ordinary spacing glyphs drawn from fallback faces are fitted and centered
inside their one- or two-cell span, including missing ASCII, styled text and
Latin-1. Narrow primary-font cells do not let fallback letters or digits
overlap adjacent cells. Cell metrics, logical text and cursor advances stay
unchanged. Symbol/SYMMAP icons and combining marks keep their overflow
placement; covered primary glyphs keep their original rasterization.

Windows and macOS script fallback. After the static chain misses (bundled
faces, host Nerd face, and the platform symbol tail: Segoe UI Symbol, Segoe
MDL2 Assets and Cambria Math on Windows; Menlo, Apple Symbols and STIX Two Math
on macOS; whose providers do not change), the codepoint's script selects stock
system faces by filename stem under the platform font folders, and the first
that maps the codepoint with a monochrome outline wins. On Windows, Hebrew and
Arabic consult Segoe UI then Arial; Armenian and Georgian, Segoe UI then
Sylfaen; Devanagari through Sinhala and Chakma, Nirmala UI; Thai, Lao and Khmer,
Leelawadee UI; Myanmar, Myanmar Text; Tibetan, Microsoft Himalaya; Javanese,
Javanese Text; Ethiopic, N'Ko, Tifinagh and Vai, Ebrima then Nyala; Cherokee
and Canadian syllabics, Gadugi; Grantha, Tai Tham and the Vedic extensions, the
Sans Serif Collection that Windows 11 ships. On macOS (System, Supplemental and
Library font folders), Hebrew uses SF Hebrew then Arial Hebrew, Arabic SF Arabic
then Geeza Pro, Armenian SF Armenian, Georgian SF Georgian; Devanagari uses
Kohinoor then Devanagari Sangam MN; Bengali, Gurmukhi, Gujarati, Odia, Tamil,
Telugu, Kannada, Malayalam and Sinhala use Kohinoor Bangla, Mukta Mahee,
Kohinoor Gujarati, Noto Sans Oriya, Tamil Sangam MN then InaiMathi, Kohinoor
Telugu, Noto Sans Kannada, Malayalam Sangam MN and Sinhala Sangam MN, each
followed by its Sangam MN face where it has one; Thai uses Thonburi, Lao Lao
Sangam MN, Khmer Khmer Sangam MN, Myanmar Noto Sans Myanmar then Myanmar Sangam
MN, Tibetan Kailasa, Javanese, Chakma, Tai Tham, N'Ko, Tifinagh and Vai their
Noto Sans faces, Ethiopic Kefa, Cherokee Plantagenet Cherokee, and Canadian
syllabics Euphemia CAS then Noto Sans Canadian Aboriginal. The joining scripts
Syriac, Mandaic, Adlam, Hanifi Rohingya, and Mongolian, and the shaped scripts
Balinese, Sundanese, Batak, Buginese, Cham, Lepcha, Limbu, Newa, Sharada,
Tirhuta, Siddham, Takri, Ahom, Tai Viet, and Kharoshthi use their Noto Sans
faces on macOS (Noto Serif for Balinese and Ahom). On Windows, Adlam uses
Ebrima, Mongolian uses Mongolian Baiti, Buginese Leelawadee UI, Kharoshthi
Segoe UI Historic, Syriac Estrangelo Edessa (installed with the optional Syriac
Supplemental Fonts feature) and otherwise the stock Segoe UI Historic, and the
rest the Windows 11 Sans Serif Collection. Windows 10 therefore keeps the box
for Mandaic, Hanifi Rohingya, Balinese, Sundanese, Batak, Cham, Lepcha, Limbu,
Newa, Sharada, Tirhuta, Siddham, Takri, Ahom, Tai Viet, Grantha, and Tai Tham.
A run of joining letters the
text font lacks joins from the fallback face that maps them all. On macOS,
Grantha resolves from the Grantha Sangam MN face inside the Tamil Sangam MN
collection file. A face absent from a given system leaves its script boxed, and a script outside these ranges keeps the box. Faces
are read on first need on the runtime worker thread, never at startup or on the
render path, each at most once per run (a failed load is not retried), and the
font folders are scanned once, on that thread. Complex-script clusters take the
same faces through the same fallback call, so a shaped run is fitted to the em
size of the face that resolves its base. Disabling symbol fallback turns this
off with the rest of the chain. Linux fontconfig fallback is unchanged.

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

Collection faces load independently under the 256 MiB retained
font limit, including discovery in larger collections. Extracted faces repair
standalone checksums and discard invalidated digital signatures. Font paths
follow regular-file symlinks and validate the opened file on every platform.

Monochrome glyph coverage refuses invalid scales and rasters
larger than 4,096 pixels on either axis before allocation. The bound is per
axis, so the largest accepted raster needs about 64 MiB of transient
scan-converter memory (one `f32` per pixel) while that glyph is drawn. Non-finite contrast
and brightness inputs preserve the original colors. These bounds apply on
Linux, macOS, and Windows.

Linux discovery honors absolute `XDG_DATA_HOME` and
`XDG_DATA_DIRS` font directories, retaining standard system font roots as
lower-priority fallbacks when not explicitly configured. Common profile font
directories are also
checked when present. At most 64 configured XDG system roots are considered.
Windows and macOS keep their platform font directories. Aliased roots and
files are scanned once; depth limits report truncation. Entry limits admit a
filesystem-order prefix, then sort that prefix by name. Directories known only
to custom fontconfig configuration are outside the picker scan.

Host symbol faces and the Linux/Windows static symbol tails
prefer explicit Regular variants, then shorter filename stems, within each
provider hint. Unloadable candidates still fall through under the same attempt
limit. Runtime fontconfig fallback on Linux requests a sorted Regular-style
preference, filters it by `fc-list` coverage before the cap, and discards
malformed UTF-8 records individually. macOS keeps its fixed
system-tail order and shares the host Nerd-face preference; Windows and macOS
do not run fontconfig queries.

Font-family, weight, proportional-face rejection and symbol
precedence regressions use embedded licensed fixtures on every platform.
Selected host inventory and color-font exercises are explicit ignored extras.
Refused SVG color-glyph tests count render attempts, so repeated refusal cannot
hide behind an unchanged failure-cache size.

With `wheel_zoom` enabled, `Ctrl`+wheel changes the live font size when the
running application has not claimed mouse reporting. Each effective step shows
a compact centered font-size HUD, replaces the previous value during a gesture,
and clears after one bounded delay without animation.

| Text control | Support |
| --- | --- |
| Font sources | Bundled families, system families, and direct font files |
| Styling | Font-weight variants, synthetic styles, and subpixel antialiasing |
| Legibility | Optional off-by-default alternate zero (the font's OpenType `zero` feature); no other font features are exposed |
| Programming ligatures | Default-on `calt`+`liga` for ASCII plus a curated non-ASCII operator allowlist; optional off-by-default `ss01`/`ss02`; independent of Script shaping; grid-aligned source cells |
| Fallback | Per-range symbol maps and bundled Nerd Font v3/v2 faces |
| Readability | Linear-light color composition, glyph coverage gamma, stem darkening, and minimum-contrast enforcement |

### Ambiguous Character Width

East Asian Ambiguous characters use one column unless `ambiguous_width` is
`wide`. The default `narrow` is today's width table. A profile may set
`appearance.ambiguous_width` to `narrow` or `wide`; a missing profile value
uses the global setting, and each pane follows the profile that launched it.
Every new session starts with its effective value: the launch session, new
tabs, split panes, new workspaces, profile tabs, SSH tabs and attached
sessions are measured with it from the first byte, so the first cursor
position report a program receives already counts with it, and a restored
layout is re-measured when it is applied. An attached session's cursor
reports come from its session host, which starts with the width of the
window that launched it (Detach & switch) or, for `odytty new`, the
configured width. A later change to the setting does not reach a running
host: the window redraws the session at the new width, while the program's
cursor reports keep the host's starting width. Applying settings repeats each
pane's value; a value that does not change leaves the grid untouched, so a
combining mark that arrives in the next read still joins its base.
Greek and Cyrillic letters stay one column with `wide` on: they are Neutral in
the width table used, not East Asian Ambiguous. Characters such as the
plus-minus sign (U+00B1), the inverted exclamation mark (U+00A1) and the black
star (U+2605) are the ones that widen.

Changing the value reflows the existing scrollback of the panes that use it.
The cursor moves with the new column count. A selection or a search hit can
land on different cells because the grid is remeasured; bytes already stored
are not rewritten. The change applies immediately. The PTY is not resized and
the shell is not told, so a prompt that wrapped under the old width stays as
the shell last drew it until the shell redraws it. An active alternate screen
is left for the application to repaint. Overlay chrome, the tab bar, the
search status line, and the glyph atlas stay on the narrow table, because one
shared atlas cannot store two slot widths for the same codepoint. IME
pre-edit follows the pane's policy.

### Ligatures, Shaping, And Bidirectional Text

Fresh profiles enable Programming ligatures for Latin/operator runs and the
independent Script shaping setting for the joining scripts and the complex
scripts listed below. Both rows sit in Settings > Rendering, reachable from the
right-click Settings item. Shaping runs cover eligible ASCII graphics, a curated
allowlist of common non-ASCII operators and arrows, the joining letters of
Arabic, Syriac, N'Ko, Mandaic, Adlam, Hanifi Rohingya, and Mongolian, and the
multi-scalar width owners of the complex scripts, and change only presentation:
the terminal model's logical cells and source text are unchanged, so copying,
selection, search, cursor placement, and wide-cell behavior retain their
ordinary semantics. Latin/operator runs enable OpenType `calt` and `liga`
together; optional stylistic sets `ss01` and `ss02` are off by default (`ss01 =
on` / `ODYTTY_LIGATURE_SS01=on`, and likewise for `ss02`). Arabic joining is
shaped in **logical left-to-right cell order** unless bidirectional reordering
is on (below). In logical order each letter takes the contextual form its typed
neighbors give it, but the letters sit left to right, so their connecting
strokes face away from each other and a word does not draw as one connected
shape; with reordering on it does. Each joined glyph is drawn from its own
cell's left edge, so strokes connect only when the text font's joining forms
advance exactly one cell, as in a monospace face; a proportional face loaded
through the `font` path setting, which is not checked for monospace, draws gaps
between joined letters. Arabic letters carrying harakat (fatha, kasra, shadda,
and the other Arabic nonspacing marks) stay in their joining run when the
shaping face maps their base and every mark, and the marks are drawn where the
font's mark positioning places them. An uncovered base or mark splits the run
and keeps that cell on scalar fallback. Syriac, N'Ko, Mandaic, Adlam, and Hanifi
Rohingya letters form joining runs of their own script by the same rules, shaped
with `harfrust` in their right-to-left direction so each letter takes the form
of its logical position, including the Syriac final alaph forms; horizontal
Mongolian does the same left to right, with its free variation selectors and
vowel separator riding their letter. Each script's own vowel points and tone
marks ride their letter, and an Inherited mark (such as a Latin diaeresis over
Syriac) keeps that cell on the per-cell path. Shaping caches validate the
regular, bold, italic and bold-italic faces before reusing glyph plans.
Unsupported fonts and runs render through the normal per-cell path. Set
`ligatures = off` in Settings or configuration, or `ODYTTY_LIGATURES=off` for
one launch, to restore per-cell Latin/operator rendering. Set `script_shaping =
off` or `ODYTTY_SCRIPT_SHAPING=off` to restore per-cell Arabic and
complex-script glyphs. Both settings reload live on Linux Wayland, Linux X11,
macOS, and Windows. Disabling programming ligatures no longer disables Arabic
joining or complex-script shaping, which remain on by default.

The alternate zero is a separate legibility control. `font_zero = on`
(Settings > Fonts > Alternate zero, reachable from the right-click menu's
Settings item; or `ODYTTY_FONT_ZERO=on`) draws `0` with the body font's
OpenType `zero` feature, a slashed or dotted zero as that font designs it. It
is off by default and reloads live. It applies to the regular, bold, italic,
and bold-italic faces, with ligatures on or off. A `0` drawn on its own uses
the alternate glyph, and contextual shaping runs apply the same feature, so a
`0` never differs between the two paths and the setting never creates or
removes a ligature. Fonts without a `zero` substitution, including the
default bundled Victor Mono, render unchanged; bundled JetBrains Mono provides
one. Cell width, cell height, and the baseline never change, because cell
metrics come from `M` and the face's ascent and descent rather than from `0`.
Glyphs drawn from symbol-fallback, symbol-map, or color emoji faces are
unaffected. Stylistic sets other than `ss01`/`ss02` and raw OpenType feature
tags are not exposed.

Window-level menus, panels, pickers, dialogs, and rename fields keep the
terminal display map beneath them. Their own text draws in logical order.
Turning reordering on changes none of them: a rename field opened over a menu
or panel shows both, the field on top, as it does with reordering off.
Inline IME pre-edit, the search query band, and status text keeps the painted
row in logical order.

Bidirectional text is an opt-in display setting. `bidi_reorder = on` (Settings >
Rendering > Bidirectional text, the right-click **Reorder Right-to-Left Text**
toggle, or `ODYTTY_BIDI_REORDER=on`) draws right-to-left runs such as Hebrew and
Arabic in display order. It is off by default and applies live; menu changes
affect the running window, the Settings panel shows them as unsaved changes, and
Save in Settings persists them. Right-to-left joining runs (Arabic, Syriac,
N'Ko, Mandaic, Adlam, and Hanifi Rohingya) are then drawn right to left,
programming ligatures form only within one direction (a `->` inside
right-to-left text draws as separate, mirrored characters), and mirrored
brackets draw their mirrored glyphs. Cells, cursor addressing and movement,
selection, copy, search, scrollback export, and mouse reports stay logical: a
selection that crosses a direction boundary can show as separate segments on
screen, and copy returns the logical text. The pointer, hyperlink hover, and
cursor effects follow the cells as drawn. Each paragraph takes its direction
from `bidi_direction` (Settings > Rendering > Paragraph direction, the
right-click **Left-to-Right Paragraphs**, **Right-to-Left Paragraphs**, and
**Automatic Paragraph Direction** rows shown below the reordering toggle while
it is on, or `ODYTTY_BIDI_DIRECTION`: `ltr`, the default; `rtl`, where lines
start at the right edge; or `auto`, where the first strong letter decides),
unless a program selects one with the BiDi escape sequence SCP (`CSI 1 SP k`
left to right, `CSI 2 SP k` right to left, `CSI 0 SP k` back to the setting). A
program that arranges its own text sends `CSI 8 l` (explicit mode): its
paragraphs are then never reordered, only mirrored column for column when right
to left, and draw without contextual joining; `CSI 8 h` restores the default
implicit mode. Full-screen programs on the alternate screen are reordered the
same way; the explicit mode applies to rows stamped after it, so a program sends
`CSI 8 l` before entering the alternate screen or clears the screen after
sending it. The mode and direction are terminal-wide and are not
restored when the alternate screen closes: a program that exits in explicit
mode leaves later primary-screen paragraphs explicit until it, RIS, or DECSTR
resets them. Images never move with text: a row covered by a Sixel, iTerm2, or
Kitty image (including Kitty Unicode placeholder cells) keeps its logical order,
so text beside an image reads left to right. A shaped complex-script owner is
never split: inside a right-to-left isolate it moves as one unit, keeps its
cells adjacent and in order, and draws its shaped glyphs across their visual
columns.
Reordering stays off by default because of its measured cost on plain text.
On the Linux benchmark machine, a four-pane frame of plain ASCII text with
reordering on takes 1.05 times as long as with it off when nothing changed,
1.34 times as long when new output arrived, and 1.00 times as long when
scrolled into history. Mixed Hebrew, Arabic, and Latin text takes 1.17, 4.08,
and 1.02 times as long. A frame where nothing changed reuses the last plan
(figures in the
[shaping roadmap](shaping-roadmap.md#bidirectional-layout)). Windows and macOS
cost is unmeasured.

The support boundary is explicit:

| Surface | Current support | Standing position |
| --- | --- | --- |
| Latin and programming operators | ASCII `calt`+`liga`, a curated non-ASCII operator allowlist, opt-in `ss01`/`ss02` overlays, and an opt-in alternate zero (`zero`) | More curated operators and named, bounded legibility features are candidates within the current overlay model; open-ended stylistic sets and raw feature tags are not |
| Arabic | Contextual joining forms in logical left-to-right cell order, or shaped right to left in display order while `bidi_reorder` is on; harakat ride their base into the joining run with the font's mark positioning | Letters the text font does not map join from the fallback face that maps them all; Arabic marks outside the supported harakat set, and harakat the run's face does not map, keep the monochrome path |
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

Complex-script fallback owners start at the primary em size regardless of fallback
line metrics. One ink fit uses the fixed cell span and vertical overflow
allowance, with a 0.6 scale floor and clipping beyond it.

Reordering and owner shaping change presentation only: cursor addressing,
selection, search, and copy keep the logical text, and no display order or
shaping is applied outside the bounds above. The detailed prerequisites, acceptance boundaries, and
measurement are in [the text shaping roadmap](shaping-roadmap.md).

The independent 2026-08-16 review's `ucs-detect` run covered 85 languages and
recorded an aggregate 81.2% check pass rate. Failures appeared in 22 language
cases, all Brahmic or derived from Southeast Asian Brahmic scripts; the run
reported none in its Latin, Cyrillic, Greek, CJK, Hebrew, or non-conjunct Arabic
cases. This is a result for that corpus, not a percentage of languages OdyTTY
claims to support.

Source owners retain up to seventeen scalars, including their base. Ordinary leading
marks and overflow extensions start new one-cell owners rather than disappearing.
Cursor movement, controls, edits, hard breaks, and resize terminate extension;
SGR preserves it. Thai/Lao consonant plus SARA AM owns two cells. Tone marks,
Tibetan subjoined letters, and pre-base-vowel positions keep their prior widths.
Snapshot v5 preserves these scalars, the extension boundary, and pending wrap.
Northern and southern Indic, Sinhala, Khmer, Myanmar, Chakma, Javanese,
Grantha, and Tai Tham spacing signs and
linked consonants share bounded two-cell owners. ZWJ preserves virama/stacker
links, while Chakma U+11134 keeps prior separate owners with ZWJ. A Tai Tham
spacing sign before SAKOT stays in the owner. ZWNJ breaks it. Terminal width ownership can cross grapheme boundaries and does not
itself shape glyphs; complex-script owner shaping is the separate
presentation layer in the table above. Listed VS16 bases,
modifier-base skin tones, VS16 keycaps, regional-indicator pairs, and fully
qualified RGI ZWJ sequences share two-cell source owners. Every other script
follows Unicode 17 extended grapheme clusters plus the same virama link, with
widths from the frozen wcwidth reference and at most two cells per owner.
Unattached width-zero format controls and selectors occupy zero columns and
are still not retained. They extend source text when an eligible owner exists.

Decomposed combining marks stay attached to their base glyph in the monochrome
text path. Wrapped and rectangular selection copy the base followed by its marks
in stored order. If the active font lacks a combining mark, OdyTTY omits that
mark instead of drawing a tofu box over the base glyph. The glyph atlas treats
exactly the Unicode 17.0.0 nonspacing and enclosing marks (General_Category
Mn and Me) as marks drawn over the base cell; spacing marks (Mc) draw from
their own pen position like other glyphs. On this per-cell path a spacing mark
(Grapheme_Cluster_Break SpacingMark) of a two-cell owner draws in the owner's
second cell, after its base, rather than over the base. A resident nonspacing
or enclosing mark with a positive font advance compensates that advance at
the pen, so its ink stays over the base on content and block-cursor redraws,
including bidi display. Zero-advance marks keep their existing placement.

Supported box-drawing, block and shade elements, Braille, Powerline separators,
and Symbols for Legacy Computing sextants, octants, diagonal-edged blocks
(`U+1FB3C..U+1FB67`), and negative diagonals (`U+1FBBD..U+1FBBF`) use OdyTTY's
procedural cell coverage instead of font outlines. The coverage meets its cell
edges exactly, keeping TUI borders, graphs, and prompt separators crisp and
seamless at every font size. Diagonal edges are antialiased from the exact
polygon area in each pixel, so a lower diagonal fill and its upper complement
tile into one solid cell. Sextants and octants fill the cells their Unicode
names list, numbered row by row; triangular blocks fill the quarters between
the cell diagonals. Releases v0.1.6 through v0.16.1 drew sextants and octants
transposed, the triangular blocks with the wrong triangle, and `U+1FB82` and
`U+1FB87` at one eighth instead of one quarter. `geometric_boxdraw` is on by
default; `box_thickness` tunes line weight when a different visual density is
preferred.

Text colors are composed in linear light, with an sRGB surface preferred for
correct antialiased edges. `text_gamma` controls coverage weight independently,
and optional subpixel antialiasing uses dual-source blending on capable GPUs.

### How Text Is Drawn

Ordinary terminal text follows the same path on Linux, macOS, and Windows:

1. **Choose a font.** The bundled Victor Mono, JetBrains Mono, and Nerd Font
   symbol faces are built into the binary. System families and fallback faces
   come from the platform font directories. On Linux, a character missing from
   every loaded face is looked up through Fontconfig (`fc-match` and `fc-list`)
   on a background worker, showing a placeholder box until the answer arrives,
   and the result is checked for real coverage before use; macOS and Windows
   use a fixed list of system symbol faces.
2. **Read the font.** Font files are parsed with `skrifa`, part of the
   maintained Fontations Rust font stack, behind a small OdyTTY-owned font
   handle. It supplies family and style names, metrics, character coverage,
   and glyph outlines, and it rejects malformed files without panicking.
3. **Rasterize.** Outlines are converted to grayscale coverage by
   `ab_glyph_rasterizer`, with synthetic bold or italic and stem darkening
   applied, then cached once per glyph and size in a GPU atlas.
4. **Compose.** The GPU applies the `text_gamma` coverage weight and blends the
   coverage with the text color in linear light, optionally with subpixel
   antialiasing.

Box drawing, blocks, Braille, Powerline separators, and legacy-computing cells
skip steps 2 and 3 and use OdyTTY's procedural cell coverage. Programming
ligatures are shaped with `swash`, and color emoji use `swash`, Fontations, and
a separate color atlas (see [Render Color Emoji](#render-color-emoji)).

The window title bar is separate from terminal text. macOS and Windows draw it
natively, and X11 window managers and most Wayland compositors draw their own.
When a Wayland compositor asks the application to draw its own title bar, the
title text is rendered through the system FreeType and Fontconfig libraries
(`crossfont`), so Linux builds link those two libraries.

Version 0.15.5 moved font reading from `ttf-parser` and `ab_glyph` to `skrifa`
while keeping the same rasterizer. On the sampled bundled faces, sizes, and
positions, the new path produced identical glyph pixels, and controlled
before/after window captures were byte-identical.

### Render Color Emoji

Color emoji uses `swash`, Fontations, and a dedicated premultiplied-RGBA atlas.
It supports bitmap strikes through Noto Color Emoji (CBDT/CBLC) and Apple Color
Emoji (sbix), static COLR/CPAL v0 layers, and COLR v1 Paint graphs including
solid fills, linear/radial/sweep gradients, affine transforms, clipping, and
the standard composite modes. Gradient colors interpolate in premultiplied
linear-light RGB. Radial gaps stay transparent. Nondegenerate sweep padding
respects both sides of the callback interval, including equivalent rays shifted
by one turn. A COLR v1 glyph whose Paint graph would exceed the fixed visit,
pixel-work, or live-buffer budget at its slot size uses the monochrome fallback.
Directory discovery recognizes stock Windows Segoe UI Emoji and other parseable
COLR/CPAL faces. The shared raster and atlas
logic is platform-neutral. Atlas admission checks both texture dimensions
against the device limit and requires matching key/bitmap cell spans.
Oversized atlases decline color lookups without discarding resident pixels.

Colour-glyph residency is capped at 16,384 slots, the GPU texture limit, and a
256 MiB CPU bitmap. Initial allocation and later growth are checked before
reservation. An initial page that cannot fit uses a transparent 1x1 texture
and monochrome fallback; resident compatible glyphs survive later refusal.
This policy is shared by Linux Wayland, Linux X11, macOS and Windows.
The CPU reservation fallback does not cover GPU allocation or upload failure.
Growth recreates and uploads the whole texture; the bitmap ceiling is not a
total-memory bound. The separate monochrome bitmap budget is 192 MiB.

Variation selectors, flags, keycaps, skin tones, and common ZWJ clusters are
supported by the color-glyph renderer. Unicode 17 listed VS16 bases, supported
modifier-base skin tones, VS16 keycaps, regional-indicator pairs, and fully
qualified RGI ZWJ sequences also share bounded two-cell grid owners. Width is
independent of color-font coverage. A VS16 keycap shapes without its selector
unless the color font's ligature consumes the selector, so a font that ligates
only base and keycap, such as Apple Color Emoji, draws it in color. Unrecognized
continuations start separate owners. VS15 does not demote; standalone regional indicators and keycaps
without VS16 stay one cell. Those compatibility choices differ from the
frozen Python wcwidth reference.

When a flag pair, modifier sequence or ZWJ sequence reaches the renderer as
separate cells, the next cell joins the color cluster only while it is not
hidden and has the same rendition (colours, attributes, hyperlink) as the
first; otherwise each cell keeps its own run, so a hidden or restyled part of
a sequence is not painted away. A selection, search match or copy-mode caret
that covers only part of such a sequence recolours cells at draw time and does
not split it, and does not hide a colour change the application stored there:
each pass records, before it recolours a cell, whether the stored foreground,
background or inverse changes at that cell's edges, and the join reads those
records. Source-owned clusters are unaffected.

VS16 keycaps resolve the font's base-plus-enclosing-keycap color ligature
when present. The selector remains in logical text and cluster identity;
missing ligatures retain visible fallback. This shared path applies on Linux
Wayland, Linux X11, macOS, and Windows.

Text-default symbols stay on the monochrome fallback path, missing color
glyphs fall back there instead of becoming tofu, and emoji pixels are not
SGR-tinted. Cluster coverage is bounded by the host font: stock Windows
Segoe UI Emoji ships no regional-indicator flag glyphs, so flag clusters
use visible coverage fallback rather than a color flag. Adjacent source-owned
flags retain separate two-cell render spans.

Source preference is bitmap strike, then COLR v0, then COLR v1, then
SVG-in-OpenType. The first two paths retain their established byte output; v1
is attempted only when they do not cover the glyph, and an SVG document only
when no COLR source draws it. The Windows CI assertion records how many glyphs in the
installed Segoe build expose v0, v1, and v1-only coverage instead of assuming a
specific system-font revision. The synthetic v1-only fixture is the portable
correctness evidence when no stock v1-only glyph is observed. An SVG glyph is
the element whose id is `glyph<ID>`, or the whole document when the root `svg`
element carries that id, as SVG emoji fonts commonly do. An SVG document
is parsed with DTDs refused and checked before conversion: at most 1 MiB raw
and after gzip decompression, 20,000 XML nodes, nesting depth 64, and 80,000
nodes once `use`, `href`, and `url(#id)` references are expanded, with
reference cycles, patterns, filters (including CSS filter functions), masks,
markers, and stylesheet `url(` references refused; OpenType leaves support for
patterns, filters, masks, and markers optional, and OdyTTY refuses them because
their raster cost is outside the budget model. The converted document
is then costed before its canvas is allocated: one that would need more than
2^30 pixels of raster work or 256 MiB of live layer and clip buffers at its
slot size is refused. External
files, network URLs, and embedded images are never loaded, scripts and
animation have no effect, and SVG text is not drawn. A refused document keeps
the monochrome path, and a glyph that fails to rasterize is not retried. When
no named or COLR/CPAL face is installed, directory discovery accepts a face
whose only color data is an `SVG ` table; such faces rank after every named and
COLR/CPAL face. Synthetic SVG-only fixtures cover these paths on all three
platforms.

### Display Inline Graphics

| Protocol | Supported surface |
| --- | --- |
| Kitty graphics | Still-image actions `t`, `T`, `p`, `d`, and `q`, plus animation frame/control/composition actions `f`, `a`, and `c`; raw RGB, raw RGBA, and PNG data; direct and chunked-inline transports; opt-in file, temporary-file, and Unix POSIX shared-memory transports; image and placement ids; z-index; crop; cell scaling; pixel offsets; the `C=` cursor movement policy; and Unicode placeholders (`U=1` virtual placements resolved from U+10EEEE placeholder cells) |
| Sixel | DEC/xterm data language, RGB/HLS color introducers, repeat, raster attributes, transparency, VT340 palette, and DECSDM |
| iTerm2 inline images | `OSC 1337 ; File=` with `inline`, `size`, `width`, `height` (cell / `px` / `%` / `auto` units), and `preserveAspectRatio`; PNG, JPEG, and WebP containers; cursor advances below the image. Payloads are bounded by the 128 KiB OSC cap (~96 KiB of encoded file bytes) and an over-cap command is rejected whole. `inline=0` downloads are never honored - no escape sequence writes files. |

Kitty, iTerm2, and OSC 52 base64 decoding caps allocation and byte appends by
the decoded limit. Valid padded and unpadded tails are accepted; lone trailing
sextets, nonzero unused bits, and mismatched padding are rejected on Linux
Wayland, Linux X11, macOS, and Windows.

Erase in display keeps graphics and text history aligned: `ED 2` preserves
placements wholly in scrollback, while `ED 3` also removes active history
placements. Both keep stored image data and inactive-screen placements.

Animation is supported: frame transmission (`a=f`), playback control (`a=a`),
frame composition (`a=c`), and single-frame deletion (`d=f`/`d=F`, requiring
an image id). Frames share the image store's byte budget, visible placements in
every active split pane advance, and a session with no animated image schedules
no extra work. Animated container formats (APNG, GIF) are still decoded as a
single still frame - animation comes from the protocol's frame commands.

## Tab And Pane Workflow

OdyTTY can run many shells in one window. Tabs hold one or more panes, while
workspaces group complete sets of tabs.

### Open, Close, And Switch Tabs

| Task | Shortcut |
| --- | --- |
| Open a new tab | `Ctrl+Shift+T` |
| Close the active tab | `Ctrl+Shift+W` |
| Switch to the next tab | `Ctrl+PageDown` or `Ctrl+Shift+'` |
| Switch to the previous tab | `Ctrl+PageUp` or `Ctrl+Shift+;` |

Closing a tab closes the whole tab, including every pane it holds. Closing a
single pane is a separate action, and closing the last tab in the last
workspace quits OdyTTY.

The punctuation alternatives use the physical `;` and `'` keys for keyboards
without PageUp/PageDown. They are unavailable on layouts where those positions
produce letters, such as German O-umlaut/A-umlaut layouts; use the command
palette in that case.

**Rename a tab** from its right-click menu or with **Rename Tab** in the command
palette. The custom name overrides shell title updates until an empty name
clears it, and names are session-local rather than saved across restarts.

When more than one workspace exists, a tab's right-click menu adds **Move to
Workspace…**. The picker lists the other workspaces by name and moves the
clicked tab to the selected destination.

**Duplicate Tab** in the tab menu, or `Ctrl+Shift+D`, opens a fresh shell at the
active pane's working directory. It does not copy scrollback or the running
program, and a pane without a tracked directory opens in the default one.
Windows refuses network/device cwd prefixes before filesystem probes or child
creation, including restored layouts and profile launches. Refused OSC 7
reports leave the previous directory unchanged. OSC 7 refuses decoded controls,
backslashes, and paths starting with two slashes on every platform. A supplied
local hostname must match in full, case-insensitively; a shared first DNS label
is insufficient. Invalid spawn directories fall back to a local home or the
default directory.

### Adjust The Tab Bar

The bar appears when two or more sessions exist. A single unnamed shell keeps
the full-grid view, while a renamed single tab always shows the bar so its
workflow name remains visible.

| Tab-bar control | Behavior |
| --- | --- |
| **Always show tab bar** | Keeps the bar visible with one unnamed tab; `always_show_tab_bar` is off by default |
| Drag the bottom edge | Sets `tab_bar_height` from one to five text rows |
| Double-click the bottom edge | Resets `tab_bar_height` to `auto`, the default one-row height |

The bar and a pinned workspace rail form one continuous, pixel-snapped chrome
surface with no exposed background gutter. Their shared junction has one
intentional resize seam, while the rail-to-content gap remains content padding.
The band stays opaque enough for labels to remain legible over images and
effects. Inactive tabs are dimmed; the active tab is marked by a selection-role
fill and a bright, bold label. A static dot marks unseen bell activity on a
background tab and clears through the existing view/switch semantics.

Labels stay centered vertically when the bar grows. Inline image placements
use the same reserved rows as text, so inline graphics remain aligned with the
visible grid.

### Split A Tab Into Panes

| Task | Direct path |
| --- | --- |
| Split into columns, with the new pane on the right | `Ctrl+Shift+E` or **Split Right** |
| Split into rows, with the new pane below | `Ctrl+Shift+O` or **Split Down** |
| Close only the focused pane | **Close Pane**, labeled with `Ctrl+b x`, in a multi-pane content menu |
| Resize adjacent panes | Drag their divider |

The direct split chords follow common Linux terminal conventions and work in
both single-pane and multi-pane tabs. **Close Pane** is hidden for a single-pane
tab, where closing the tab is the only close action.

Once a tab has multiple panes, a tmux-style prefix enters a transient pane
command mode. The prefix is `Ctrl+b` by default and is configurable through
`pane_prefix`.

| Key after the prefix | Action |
| --- | --- |
| `%` | Split the focused pane into columns |
| `"` | Split the focused pane into rows |
| `←` / `→` / `↑` / `↓` | Move focus to the neighboring pane |
| `o` | Cycle focus to the next pane |
| `x` | Close the focused pane |
| `z` | Zoom or unzoom the focused pane while preserving its layout |
| `Space` / `=` | Equalize split sizes |
| `Ctrl+b` | Send a literal prefix to the focused pane for a nested multiplexer |

The prefix is captured only in a multi-pane tab. A single-pane shell receives
`Ctrl+b` unchanged, and `pane_prefix=off` frees it in multi-pane tabs as well.

Each pane owns an independent PTY, terminal model, scrollback, viewport,
selection, search, and cursor. Selection and search highlights render in their
own pane, while the search query bar stays on the focused pane. A query too
long for the bar shows its last characters behind an ellipsis, so the match
counter stays visible. Page scrolling,
search jumps, copy-mode caret following, line selection, and the touchpad
scroll bound measure the focused pane's own rows and columns.

A click in the focused pane behaves as in a single-pane tab: a program with
mouse reporting on receives it, Shift selects locally instead, and a
Ctrl/Cmd click opens a link without sending either half to the program. A
click in another pane only moves focus there; a mouse-reporting program in
that pane does not receive the press or its release. The pointer maps to the
cell drawn under it, including the sub-cell margin a split leaves beside the
grid, which holds no cell. While a menu, dialog, the rename prompt, or copy
mode is open, pointer motion over any pane goes to it, never to a program's
mouse reports. The scroll-indicator thumb is grabbed only in a single-pane
tab.

`window_padding` applies at divider-facing edges as well as the outside window
and chrome edges. After a window resize or divider drag settles, every affected
pane is reconciled to the final whole-cell geometry. A pane narrowed below one
drawable cell keeps a valid one-cell PTY backing model but clips terminal
rendering and rejects cell input until it expands again.

During interactive window resize, a centered transient HUD reports the final
debounced terminal geometry as `columns × rows`. The initial nonzero configure
is silent, minimize events are ignored, and later updates clear 750 ms after the
last applied resize. The same static treatment, with a fully opaque chip
background under window transparency or a translucent cell background, works in
single- and multi-pane, plain-theme, effects, and reduced-motion paths without
changing PTY state.

Inline image placements are also per-pane and clipped to the pane's
sub-rectangle. Optional inactive-pane dimming uses `inactive_pane_dim`, defaults
to `0.0`, and is disabled by `render_quality=plain`; the no-dim frame remains
byte-identical.

The terminal content menu includes Settings plus **Keyboard Shortcuts**,
**Connection Manager**, **Command Palette**, **Session Replay**, **Manage
Sessions**, and **Detach & switch** in a launcher section. Items with a bound
chord show it right-aligned. A tab's own menu provides New Tab, optional New
Local Tab for a host-bound workspace, Duplicate Tab, Rename Tab, Close Tab,
Close Other Tabs, **Connect to Host…**, **Replace with Host…**, optional **Move
to Workspace…**, **Move Tab to New Window** and **Move Tab to Window...** when
they apply, and New Window. The terminal content menu also lists scrollback
export, **Move Pane to New Window** and **Move Pane to Window...** in a split
tab, and the layout rows described under stacked and floating layouts.

When a menu is taller than the window, the arrow marks on its top and bottom
border show that more items are hidden; clicking a mark scrolls the menu one
row. The mouse wheel and trackpad also scroll the menu by whole rows (a
trackpad keeps partial travel toward the next row), and the highlight follows
the item under the pointer. The visible rows stay put while the pointer or the
arrow keys move within them, and move only when the highlight would leave them.

**Connect to Host…** opens a saved host in a new tab immediately after the
clicked tab without changing the clicked shell. **Replace with Host…** replaces
the clicked tab and asks for confirmation when that tab still has a program
running.

Right-clicking the empty tab strip offers New Tab, New Workspace, Open Layout,
**Merge This Window Into...** and **Pull Window Into This One...** (only when
another window exists), Command Palette, and Settings.

### Stacked And Floating Pane Layouts

| Task | Command palette | Terminal right-click menu |
| --- | --- | --- |
| Show one pane at a time | **Stack Panes** | **Stack Panes** |
| Place the panes as overlapping rectangles | **Float Panes** | **Float Panes** |
| Go back to the split layout | **Tile Panes** | **Tile Panes** |
| Move or resize the focused floating pane from the keyboard | **Arrange Floating Pane** | **Arrange Floating Pane** |
| Reach any pane, including a buried one | **Focus Pane k of n**, or **Focus Next Pane** (`Ctrl+b o`) | |

The menu rows run the palette actions. They show in a tab with two or more
panes, hide the arrangement the tab already has, and **Arrange Floating Pane**
shows only in a floating tab; **Tile Panes** shows whenever the tab is not tiled.

A tab is tiled by default, and every tab saved by an older version opens
tiled. The layouts need two or more panes; on a single pane the palette rows
show a notice and change nothing. Switching layouts never restarts a shell: the
split tree stays underneath, so **Tile Panes** restores the split geometry the
tab had before the layout change. Splitting or closing panes, or resizing the
window, while a tab is stacked or floating changes the tree or its size in the
usual way.

Stacked and floating are layouts inside one window's content area. They are not
native windows and never ask the desktop to place or float anything, so one
implementation serves Linux (Wayland, including Hyprland, and X11), macOS, and
Windows.

**Stacked.** The focused pane fills the content area and the others keep
running behind it, with their scrollback, images, and output intact. Focus
cycles in the tab's stable pane order (the order the panes were split into the
tab) and wraps, so pressing `Ctrl+b o` or choosing a **Focus Pane k of n** row
brings each pane to the front in turn. The palette rows list every pane in that
same order and mark the one in front, so no pane depends on a pointer to be
reached. A pane that comes to the front is resized to the full content area.

**Floating.** Each pane is a rectangle in whole terminal cells. Switching from
tiled starts every pane exactly where its tile was, snapped to cells, so
nothing moves at the moment of switching. Rectangles may overlap. The focused
pane is always painted on top, and focusing a pane (a click on any visible part
of it, **Focus Next Pane**, or a **Focus Pane k of n** row) raises it. A pane
added while floating (a split, or a pane moved in from another window) joins
at a default position in front. A frame is drawn around every pane, brighter
for the focused one, and a frame is cut away where a pane in front covers it.
A rectangle is at least 8 columns by 2 rows and always stays inside the content
area. Shrinking the window moves and resizes rectangles to fit and never
removes a pane; growing it again uses the stored rectangles. A move or resize
that changes nothing (a key held against the content edge) stores nothing, so a
pane that follows the default position keeps following it.

**Arrange Floating Pane** arms a keyboard mode on a floating tab. While it is
armed, `←` `→` `↑` `↓` move the focused pane one cell, `Shift` with an arrow
resizes it one cell from its top-left corner (`→` and `↓` grow, `←` and `↑`
shrink), `Tab` focuses the next pane, and
`Esc` or `Enter` ends the mode. Every other key is swallowed rather than typed
into the shell, and the focused pane shows an `ARRANGE` label while the mode is
armed. Outside the mode, bare arrows go to the shell as usual. Switching tabs
ends the mode, and it never re-arms on its own. Dragging a floating frame with
the pointer is not implemented; clicking still focuses and raises a pane.

Inline images are not drawn in a floating pane while another floating pane
covers any part of its drawable area; they return when it is uncovered. A pane
moved from another window joins the destination window's active tab as a
floating pane only when that tab is already floating; otherwise it becomes a
new tab, as described under moving panes. A whole moved tab arrives as a tab and
keeps its layout.

The layout mode, each floating pane's rectangle, and the stacking order are
saved with the workspace layout and restored deterministically: the same file
at the same window size gives the same rectangles. A tiled tab writes none of
these fields, so its saved layout is unchanged. A layout with an unknown mode,
or a floating list that does not name each pane exactly once, restores tiled
rather than applying part of it. Only the primary window's layout is saved, as
for every other layout.

### Make A Pane Read-Only

| Task | Direct path |
| --- | --- |
| Stop input to the focused pane | **Make Pane Read-Only** in the terminal menu, or **Toggle Read-Only Pane** in the command palette |
| Allow input again | **Make Pane Writable**, or the same palette entry |
| Bind a chord | `keybinds = <chord>=toggle-read-only` (no default chord) |

A read-only pane shows a `READ-ONLY` label at its top-right corner for as long
as the mode is on. Narrow panes show `RO`. While it is on, nothing typed or
pasted reaches that pane's shell or program. This covers key presses, repeats,
and releases (including Windows Win32-input and Kitty release events), IME
commits, clipboard and middle-click paste, the paste confirmation, remote image
paste, dropped file paths, click-to-position, button clicks, and mouse reports
to a mouse-aware program. Mouse clicks and drags select text locally instead.
Copy, search, scrollback, selection, resize, and focus reports keep working. A
paste or drop on a read-only pane shows a short notice. Turning the mode on
cancels a pending paste or drop confirmation for that pane. Input blocked while
the pane was read-only is discarded, not replayed. Refused input does not
move the scrollback viewport, clear the selection, or read the clipboard.
This also applies to clipboard and middle-click primary paste, Clear Input, a
doubled multiplexer prefix, palette text, context-menu Cut, click-to-position
in the prompt, and deleting selected prompt input.

The mode belongs to the pane. Other panes, tabs, and windows are unaffected.
Workspace restore and named layouts keep it, so a restored pane shows the label
before the first key. Older state files load as writable. Duplicate Tab and
Duplicate Workspace start fresh shells that keep the source pane's read-only
mode; New Tab, New Local Tab, and splits open writable. Local automation
cannot send text to any pane, so it has nothing to bypass. One implementation
serves Linux (Wayland and X11), macOS, and Windows.

### Secure Keyboard Input

| Task | Direct path |
| --- | --- |
| Turn secure input on or off | **Toggle Secure Keyboard Input** in the command palette, or the **Secure keyboard input** settings row |
| See that it is on | A `SECURE INPUT` label at the top-left of the focused window |

This exists only on macOS, and only when the setting is turned on. It is never turned on because a program printed a password prompt, and there is no default key. The setting is one wish for the whole process: the palette toggle and a config reload set it for every window. A window created later in the same process adopts the wish already in force, including a wish turned on after startup. macOS secure event input is enabled only while that wish is on and an OdyTTY window has keyboard focus. While it is enabled, keyboard-intercept tools (event taps such as text expanders, and some accessibility and automation tools) do not receive keystrokes. Hotkey and key-remapping apps that use those taps stop working too, including any shortcut they provide (for example a remapped quit or window chord), exactly as with Terminal.app's Secure Keyboard Entry. The app's own menu shortcuts are unaffected. Other apps still receive keys. Keys typed in OdyTTY still reach the focused pane, and broadcast receivers when that set is active. Each window that holds the mode shows a `SECURE INPUT` label at its top-left; in a split, stacked, or floating tab the label is on the focused pane, beside that pane's arrange, read-only, and broadcast labels instead of over them. A crash while secure input is enabled can leave it reported as active, and those intercept tools blocked, until logout. Normal typing in other apps is unaffected. Turning the wish off, moving focus to another application, closing the last focused window, or quitting releases it.

Windows and Linux have no equivalent primitive. The settings row and the palette action are absent there. A `secure_keyboard_input` line in a shared config file is kept and not applied. The mode is not simulated.

### Broadcast Input

| Task | Direct path |
| --- | --- |
| Add the focused pane to the receivers | **Broadcast to This Pane** in the terminal menu or the command palette |
| Remove it again | **Remove Pane from Broadcast** in the terminal menu, or the same palette entry |
| Stop broadcasting to every pane | `Ctrl+Shift+X`, or **Stop Broadcast** in the terminal menu or the command palette |
| Bind chords | `keybinds = <chord>=toggle-broadcast` (no default chord) and `keybinds = <chord>=stop-broadcast` |

Broadcast is off until panes are added one at a time. While any pane is a
receiver, keys typed into the focused pane, IME commits, and paste also go to
every receiver. The focused pane receives the input once whether or not it is
a receiver itself. Panes are never added on their own: a split, a new tab, a
restored workspace, or an opened layout starts outside the set. The set lives
only in the running process and is never saved, so quitting, a crash, or a
restore starts with broadcast off. A pane in another window of the same
process can be a receiver. Closing a receiver pane, or its window, removes it.

The focused pane shows `BROADCAST n` at its top-right while the set is
non-empty, followed by ` hidden m` when m receivers are not on screen (another
tab, workspace, or window, or behind a zoomed or stacked pane) and ` remote k` when k
receivers are SSH or attached sessions. When the focused pane is the only
receiver, so typing reaches no other pane, it shows `BROADCAST this pane only`
instead (compact `BC self`); a single receiver that is another pane still shows
`BROADCAST 1`. Every other visible receiver shows `RECV`. Narrow panes show a
compact form such as `BC 3 h1 r1`. The labels sit beside a `READ-ONLY` label
when both apply.

Pasting text that contains a line break always opens a confirmation that names
the receiver, hidden, and remote counts, or reads `Broadcast to this pane
only.` when the focused pane is the only receiver. **Paste** sends it to every pane;
**Cancel** or `Esc` sends nothing to any pane, the focused pane included. Each
receiver frames the paste for its own bracketed-paste mode. A single line goes
out without asking unless the usual suspicious-paste check would ask for the
focused pane anyway.

Escape is ordinary input here: it reaches every receiver, so shells and editors
still see it. `Ctrl+Shift+X` is the escape hatch. It empties the set, withdraws a
pending broadcast paste confirmation, works while a menu or confirmation is
open, and is never sent to any shell. Any change to the set, made in any
window while a broadcast paste confirmation is open, withdraws it the same
way; a confirmation accepted just before the change reached this window sends
nothing to any pane. Both show the notice `Broadcast receivers changed; paste
not sent.`

Keys are encoded once, for the focused pane's keyboard mode, and every
receiver gets those same bytes; a receiver whose program asked for a different
keyboard protocol (for example the Kitty keyboard protocol, or Windows
Win32-input mode) receives the focused pane's encoding. Paste is the
exception: each receiver frames it for its own bracketed-paste mode. Clear
Input, the doubled multiplexer prefix, palette text, dropped files, and
deleting selected prompt input act on the focused pane only.

A read-only receiver never receives broadcast input, and a read-only focused
pane sends nothing to any pane. If writing to a receiver fails, that receiver
is removed and a short notice names its title; the others keep receiving.
Mouse reports, focus reports, resizes, and click-to-position stay on the
focused pane. Local automation has no send-text action and does not consult
the set. One implementation serves Linux (Wayland and X11), macOS (the chord
stays on Ctrl like the other default chords), and Windows.

### Export Scrollback

The command palette offers **Export Scrollback As Text** and **Export Scrollback
As HTML**, and the terminal right-click menu has the same two rows (**Export
Scrollback As Text...** and **Export Scrollback As HTML...**). Each saves the focused pane's scrollback followed by its current
screen through the native save dialog. The content is captured when the action
runs.

- **Text** is UTF-8 with `\n` line endings, one line per logical line: soft
  wraps are joined and trailing blanks are trimmed.
- **HTML** is one self-contained file. It has a single style block and a
  Content-Security-Policy that blocks scripts and network fetches. Text is
  escaped, and colors and bold, dim, italic, underline, and strikethrough are
  kept. Default and ANSI colors resolve against the focused pane's theme, so
  a pane opened from a profile with its own theme exports that theme. There are no scripts, event handlers, frames, embedded objects, images,
  external stylesheets, or fonts. OSC 8 links become clickable only for `http`
  and `https` URLs that have a host and no embedded user name or password.
  Every other link, including `file:` and `javascript:`, stays plain text. Plain
  text never includes link targets.

Inline images (Kitty, iTerm2, sixel, and Kitty Unicode placeholders) appear as
a single `[image]` line. Image data is never embedded. Neither format adds application
metadata: the working directory, host, user, profile, window title, and
environment are not written. The terminal text itself is exported as stored,
so anything sensitive on screen or in scrollback is in the file, and an allowed
`http` or `https` link target is kept as written. Concealed (SGR 8) text is
exported as ordinary text, the same as copy and command-output export return
it, even though the screen does not show it.

Exports share the command-output export limits and writer. A file over 32 MiB
is refused whole, never truncated, before the dialog opens; the file is encoded
line by line and stops as soon as it would pass the limit. The suggested file
name is neutral (`scrollback.txt` or `scrollback.html`), and only one save
dialog is open at a time: a second export is refused before any capture. The
file is written privately and atomically on a background thread, and a symlink
at the destination is refused. Cancelling writes nothing. Linux uses the XDG
portal on Wayland and X11; macOS and Windows use their native dialogs.

The capture takes one consistent snapshot while the window waits. Its cost
grows linearly with the scrollback, so a very long scrollback pauses the window
while it is captured. That pause is not measured, and the size cap limits the
file size, not the time.

### Organize Workspaces And The Rail

Every workspace keeps its own tabs and remembers which tab was active.
Switching workspaces swaps the complete tab strip, while a one-workspace
session adds no extra chrome.

| Task | Shortcut or control |
| --- | --- |
| Create a workspace | `Ctrl+Shift+Enter` or the rail's `+` slot |
| Open the workspace picker | `Ctrl+Shift+G` |
| Switch to the next workspace | `Ctrl+Shift+PageDown` |
| Switch to the previous workspace | `Ctrl+Shift+PageUp` |
| Duplicate a workspace | `Ctrl+Shift+Alt+D` or **Duplicate Workspace** |

The vertical workspace rail appears when a second workspace exists. Its `+`
slot rests at a visible brightness, and a dead gap row above it prevents clicks
past the last workspace from opening one accidentally. A static edge dot rolls
up unseen activity from that workspace's tabs; it coexists with the independent
remote-binding marker and uses no motion effect.

An always-visible chevron at the rail's bottom edge toggles auto-hide and saves
the choice. The same control remains available while an auto-hidden rail is
temporarily revealed, so it can be pinned again without opening Settings.

Drag the rail's inner edge to adjust its width.

| `workspace_rail` value | Rail placement |
| --- | --- |
| `auto` | Reveals the rail after a second workspace exists; this is the default |
| `always` | Pins the rail even with one workspace |
| `left` | Pins the rail on the left |
| `right` | Pins the rail on the right |

**Drag a rail slot** to reorder workspaces. A bright rule marks the destination;
release drops the slot, while `Esc` or a dialog that opens during the drag
cancels without changing the order.

A short press that stays below the drag threshold remains a normal workspace
switch. Auto-hide keeps the rail revealed throughout a drag, and the shared
pointer path behaves the same on Linux, Windows, and macOS.

The workspace menu offers **Move Up** and **Move Down** as a non-drag reorder
path with no bindable chord. It also offers New, **Duplicate**, Rename, Close
Workspace, **Bind to Host…**, **Unbind from Host**, and Settings.

Either reorder path follows the active workspace by identity, so focus does not
change, and the order persists across restart. Rename edits the label in place.
Every action in a rail-slot menu, and the host picker it opens, acts on the
workspace that was right-clicked, followed by identity: if another workspace
closes or the rail reorders while the menu is open, the action still reaches
that workspace, even when another workspace has the same name. If the clicked
workspace has closed, the action does nothing.

Binding a workspace routes its future tabs to the chosen saved host without
changing existing tabs. The terminal content menu exposes the same New, Rename,
Close Workspace, and Bind or Unbind actions for the active workspace.

Duplicating a workspace starts a fresh workspace whose first shell uses the
active pane's working directory. Like Duplicate Tab, it creates a new shell
rather than cloning scrollback or the running program.

The working-directory path is shared by New Tab, Duplicate Tab, and Duplicate
Workspace. It behaves consistently on Linux, macOS, and Windows, where ConPTY
honors the selected directory.

### Close Workspaces And Handle Shell Exit

Closing the last tab in a workspace closes that workspace. Closing the last
workspace quits the app.

Typing `exit` or pressing `Ctrl+D` follows `shell_exit_closes`:

| Value | Behavior |
| --- | --- |
| `workspace` | Follows the normal tab-to-workspace-to-app cascade; this is the default |
| `app` | Quits OdyTTY whenever the exit would close a workspace |

The `app` value pairs with **Restore workspaces** when the entire saved shape
should reopen on the next launch.

For a short-lived initial local command, launch with `--hold`,
`--hold=true`, or `--hold=false`. Hold is off by default. When enabled, the
exited pane reports its numeric exit status, or an explicit unknown/
possible-signal result, and remains until the next keypress. Dismissal follows
the same pane-to-tab-to-workspace-to-app cascade above. Later sessions do not
inherit hold, and a dropped remote session still shows its reconnect prompt
first.

### Restore Workspaces And Open Layouts

Turn on `restore_workspaces` in Settings → Sessions or with
`ODYTTY_RESTORE_WORKSPACES` to reopen the previous window shape. It is off by
default.

Launching `odytty` with no arguments restores the primary instance's
workspaces, tabs, pane splits, and each pane's recorded working directory. Any
command-line argument suppresses restore, and that process then never writes
the saved layout: not while it runs, not on quit, and not from a window opened
or merged later in it. The layout saved by the last bare launch is kept for
the next one. The same rule applies on Linux, macOS, and Windows.

On Unix, OdyTTY validates its final state-directory leaves as owner-private,
non-symlink directories and uses owner-private regular files for layouts,
snapshots, and diagnostics. State JSON is written through a private temporary
sibling and atomic rename. Existing direct layout JSON files are the only
entries migrated; unknown children are left untouched. A failed validation
disables the affected disk sink instead of following or repairing an unexpected
object. macOS preserves inherited ACL entries while tightening mode bits;
Windows retains its inherited-ACL behavior.

A second window leaves restore ownership with the first and shows this notice:

> Another OdyTTY window owns session restore: this window won't restore or
> autosave workspaces.

The snapshot records structure only. It never saves terminal output,
scrollback, environment, or the commands that were running. A plain local pane
therefore restores as a fresh shell at its captured directory; the live-host
and remote reconnect paths below do not re-execute captured commands.

A restored remote pane reconnects through the same `ssh` path and opens a fresh
remote login shell at the host's default directory. It does not re-enter the
recorded remote directory or restart anything that was running.

If a remote host no longer resolves, OdyTTY opens a local shell instead. If a
local directory has vanished or denies access, OdyTTY retries at the home
directory; snapshots from before remote restore support also reopen those panes
locally.

On Unix, a restored or instantiated pane reattaches when its detached session
host is still alive. A dead host silently opens a fresh shell and OdyTTY shows
a compact "N of M sessions reattached" notice.

Restore and named layouts use `%LOCALAPPDATA%` on Windows. Session-host
reattachment is Unix-only, so Windows restores always open fresh shells.

### Save And Reopen Named Layouts

A named layout can capture either the whole app or one workspace:

| Scope | Save paths |
| --- | --- |
| Every workspace, tab, split, directory, and host binding | **Save as Layout…** in the content, rail-slot, or empty-rail menu; **Save All Workspaces as Layout** in the command palette |
| One clicked or active workspace | **Save Workspace as Layout…** in a rail-slot or content menu; **Save Workspace as Layout** in the command palette |

Reusing a layout name prompts to replace the existing layout, choose another
name, or cancel. If the saved workspace closes during either the collision
dialog or the name prompt, the save is refused with a notice.

Open **Open Layout** from the command palette, or **Open Layout…** from the
empty rail, empty tab strip, or content menu. The list checks at most 1,024
entries of the layouts folder without creating directories or changing file
permissions; when the folder holds more, the picker says so. Saving also checks
at most 1,024 entries, including files other than layouts. A folder above that
limit refuses every save, including a new name, because the collision check
is incomplete. When the current window already
contains real state, choose how to apply it:

| Choice | Result |
| --- | --- |
| **Replace** | Tears down the current workspaces and installs the saved set |
| **Add** | Appends the saved workspaces beside the current ones |
| **Cancel** | Leaves the window untouched |

A fresh window skips this prompt and replaces its placeholder only when it
holds one untouched default workspace whose single tiled tab has one writable
local shell, opened without a launch profile, that is idle at its prompt. A
running program, a remote or attached session, a launch profile, a read-only
pane, or a stacked, floating, or zoomed tab is real state and gets the prompt.
On Windows the shell's foreground job cannot be read, so opening a layout always
asks; choose **Replace** there to swap out the untouched default workspace,
because **Add** keeps it beside the saved set. When no layouts exist, the picker
explains how to create one.

**Delete Layout: NAME** in the command palette deletes the layout listed under
that name when the palette opened, never a layout that took its place in the
list. When that file was removed or rewritten after the palette opened,
nothing is deleted and a notice says so. If its identity could not be verified
when the palette opened, deletion is refused with a verification notice rather
than a claim that the file is absent. Every palette row that names a
workspace, pane, host, profile, or layout acts on what it named when the
palette opened and does nothing when that target has gone. Layout lists show
regular files whose stems are valid sanitized layout names or existing
COM0/LPT0 legacy aliases; a file such as `a.b.json` added to the layouts folder
by other means is not listed.

### Open Local Tools

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+F` | Search scrollback |
| `Ctrl+Shift+,` | Open Settings |
| `Ctrl+Shift+H` | Open the theme picker |
| `Ctrl+Shift+B` | Open the theme builder |
| `Ctrl+Shift+P` | Open the command palette |
| `Ctrl+Shift+S` | Open the connection manager |
| `Ctrl+Shift+R` | Open session replay |
| `Ctrl+Shift+A` | Open the Session Navigator (detached sessions Unix-only) |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy or paste |
| `Shift+PageUp` / `Shift+PageDown` | Scroll the local viewport |
| `Ctrl+Shift+L` | Open keyboard quick-select hints |
| `Ctrl+Shift+Space` | Enter keyboard copy mode |
| `Ctrl+Shift+Up` / `Ctrl+Shift+Down` | Jump to the previous or next prompt mark |
| `Ctrl+Shift+K` | Clear the current shell input line (sends readline Ctrl+A, Ctrl+K; no shell integration required) |
| `Ctrl+Shift+X` | Stop [broadcast input](#broadcast-input) (never sent to the shell) |
| `Delete` / `Backspace` | Delete selected editable prompt input when shell integration allows it |

The command palette, connection manager, session replay, theme builder, and
Manage Sessions each have a discoverable menu entry and a default
`Ctrl+Shift+<letter>` shortcut. These local bindings take precedence over
terminal input, including enhanced keyboard protocols that distinguish those
chords. Rebind conflicting actions as described in [keybindings.md](keybindings.md).

Launcher actions appear in the content menu, while Settings → Themes includes
an **Open Theme Builder** entry. The command palette also carries **Create
Theme From Current Colors**, which captures the focused pane's live
dynamic-color state into a theme draft and opens the builder on it; inside the
builder, `C` does the same for the draft already being edited, so the capture
is also reachable from Settings through Settings → Themes → **Open Theme
Builder**, then `C`. It has no content-menu row of its own. See
[themes.md](themes.md#create-theme-from-current-colors) for what is captured
versus derived.

Prompt navigation uses `Ctrl+Shift+Up` and `Ctrl+Shift+Down`. Rebind any local
action through Settings → Input, in the **Key bindings** row, or `keybinds`:

```conf
keybinds = ctrl+alt+p=command-palette
```

At the scrollback limit, new output keeps the viewed text in place until it
is evicted, then pins the view at the oldest retained row. An open search query
survives and its saved return position follows the same anchor. If history
shrinks, the offset is clamped. Matches refresh for the surviving text; a command-scoped
search remains restricted to its original revision. Mouse selections and held
drags, hint matches and copy-mode carets follow surviving text across whole-row
eviction. Lost endpoints clear a selection; surviving hint labels keep their
names, and a copy-mode caret can stay active after its selection anchor is lost.
An evicted caret or a hint prefix with no surviving candidates closes its mode. Hover and button hits
refresh. Explicit clears, resizing and partial oversized-line cell truncation retain the full
coordinate reset. Alternate-screen frames preserve the primary history baseline
and saved search-return offset, so scrolling immediately after a TUI exits does
not jump to the oldest row. These rules apply on all four display platforms.

### Summon A Quick Terminal

Settings > Sessions lists the fixed edge choices `top`, `bottom`, `left` and
`right`, and the animation choices `slide` and `instant`. Both rows remain
startup-only: edit `odytty.conf` and restart to change them on Linux, macOS
and Windows.

`quick_terminal` is off by default. When on, OdyTTY keeps a dedicated summonable
window with its own geometry (`quick_terminal_edge`, `quick_terminal_coverage`,
`quick_terminal_span`, `quick_terminal_monitor`), optional profile, animation,
and `quick_terminal_hide_on_focus_loss`. The default global accelerator is
`quick_terminal_shortcut = F12`. An accelerator joins modifiers and one key with
`+` or `-`; write the minus key as `minus` or a final `-` (`ctrl+-`) and the
equals key as `equal` or `=`. On X11, holding the shortcut summons once, as on
Windows and macOS. Registration is confirmed by the platform after
the first ordinary frame: Linux X11 grabs in-process, Wayland uses the
`org.freedesktop.portal.GlobalShortcuts` portal or shows an actionable
limitation, and macOS/Windows use their native global-shortcut paths. Hide keeps
the same session; repeated summons do not create a second quick window. The
platform must confirm the binding before OdyTTY reports success. A denial,
shortcut conflict, or unavailable backend instead raises an actionable in-app
notice and records the same stable guidance in the log. The palette exposes
**Toggle Quick Terminal** when the setting is enabled. See
[runtime knobs](runtime-knobs.md) and the
[quick-terminal contract](v0.15.0-foundation.md#quick-terminal-role).

Wayland's standard xdg-toplevel protocol does not let an application hide or
absolutely position its own window. OdyTTY therefore hides the quick terminal
by releasing only its native window and GPU surface; the session, tabs, panes,
and stable identity remain live, and the presentation objects are recreated on
summon. Hiding performs the same focus-loss cleanup as a native focus event and
stops render-only timer wakes until a surface exists again; session and
lifecycle maintenance continue while hidden. OdyTTY requests the configured
size and focus, but the compositor
controls the edge, absolute position, monitor, virtual desktop, floating state,
and stacking. A failed quick-window recreation is contained to that secondary
window: its sessions are reaped, its identity is released for a later retry,
and ordinary windows keep running. Ordinary startup presentation failures
remain fatal. Slide motion resolves to instant on Wayland. If an anchored
drop-down is required, configure compositor window rules; OdyTTY reports this
limitation in the quick window instead of claiming that placement succeeded.

On Wayland compositors without the portal, enable both `quick_terminal` and
`automation_endpoint`, then bind the typed local-control command. For Sway:

```text
bindsym F12 exec odytty control quick-terminal toggle
```

For Hyprland:

```text
bind = , F12, exec, odytty control quick-terminal toggle
```

Where the portal is present, OdyTTY registers itself with
`org.freedesktop.host.portal.Registry` as `io.unfinished_works.odytty` before
requesting the shortcut. Some portal backends attach the key themselves; on
Hyprland the portal accepts the shortcut and the key is attached in the
compositor configuration instead:

```text
bind = , F12, global, io.unfinished_works.odytty:odytty_quick_terminal_summon
```

On Unix, the bare toggle probes at most 32 owner-private PID endpoints for one
second and proceeds only when exactly one advertises the capability. Linux
scans `$XDG_RUNTIME_DIR/odytty`; macOS scans OdyTTY's owner-private state
`control` directory. It refuses zero or multiple eligible instances. Discovery
skips stale sockets; it refuses without mutation when any live socket cannot be
classified. Select a specific instance with `--endpoint PATH` when several are
running or classification is uncertain. Windows requires the explicit local pipe path
`--endpoint \\.\pipe\odytty-control-<pid>` and does not enumerate pipes.

### Merge Windows From The Keyboard

**New Window** (default `Ctrl+Shift+N`, also the context menu) opens another
ordinary window in the same process so keyboard merge has a reachable target.
The chord's letter is not inserted into that window: the key-up, a following
press of the same letter, and a one-character IME commit of it are dropped.
The next press of the letter is ordinary typing. A context-menu New Window
does not drop a letter. If the new window's surface cannot be created (for
example a GPU or window-system error), only that window is discarded: the
window that asked shows a notice and every open window keeps running.
Closing one window closes only that window; closing the last window exits
OdyTTY. With two or more ordinary windows, the command palette and the empty tab-strip
right-click menu offer **Merge This Window Into...** and **Pull Window Into This
One...**. Merge and pull move the source window's workspaces whole: each arrives
as its own workspace in the destination rail, rather than as tabs in the
current workspace; to add one tab to the current workspace, use **Move Tab to
Window...** instead. The Session Navigator legend adds `Ctrl+I merge window` and `Ctrl+P pull window` when targets exist.
Candidates show temporary numerals painted inside each window surface, including
decoration-less tiling compositors without compositor plugins. The window that
opened the picker paints a banner naming the numerals to press and the Escape
cancel (`Merge picker: press 1 in the other window, Esc cancels`), so the open
picker is visible even when the candidate windows are stacked behind it. The quick
terminal is never a merge origin or candidate. Tabs, panes, PTYs, profiles, and
attach handles move with the transfer; the source window closes only after
success. When the source window owns the saved workspace layout, the surviving
window takes over that role and saves the merged layout. A `--hold` launch
session moves with its hold: its later exit is still held, and an already
held, exited pane still closes on its first key. When the source window had
focus, its focused pane receives a focus-out report once the merge commits,
as a tab or pane move sends. Escape cancels. The digit or Escape that answers
the picker never reaches a terminal, nor do its repeats and release; text of
more than one character, and keys from a window that has already closed, do
not answer it. See the [window-merge contract](v0.15.0-foundation.md).

### Move Tabs And Panes Between Windows

| Task | Command palette | Right-click menu |
| --- | --- | --- |
| Open a tab in its own window | **Move Tab to New Window** (the active tab) | **Move Tab to New Window** on the right-clicked tab |
| Send a tab to another window | **Move Tab to Window...** (the active tab), then press the numeral shown in that window | **Move Tab to Window...** on the right-clicked tab |
| Open the focused pane in its own window | **Move Pane to New Window** | **Move Pane to New Window** in the terminal menu |
| Send the focused pane to another window | **Move Pane to Window...**, then press the numeral | **Move Pane to Window...** in the terminal menu |

The tab menu rows make the right-clicked tab the active tab and then run the
palette action, so the move acts on that tab even when another tab was active.
Cancelling the window picker leaves the right-clicked tab active.

The moved shell keeps running: its PTY or attached session, scrollback, images,
selection, search, replay recording, profile, and `--hold` state move with it,
and nothing is restarted. Recorded replay frames and the recording on/off state
are kept whether the new window opens or fails to open and the tab returns. A
new window opened for a move uses the source window's current settings. A moved tab keeps its panes and layout. A moved
pane becomes the only pane of a new tab, and the pane it leaves behind takes
over its tab; when the destination window's active tab is floating, the pane
joins that tab instead (see [Stacked and floating pane
layouts](#stacked-and-floating-pane-layouts)). The moved tab becomes the active tab of the destination window,
which takes focus and resizes the panes to its own size; a resize clears a
selection or search, as any resize does.

The "to Window..." rows use the merge picker: each other window shows ` Press N
to move here ` and the window that opened it names the keys, with Escape to
cancel. They appear only when another ordinary window exists. The "to New
Window" rows appear only when something stays behind, and the pane rows only
when the active tab is split. Moving a window's last tab to another window
closes the emptied window; when that window owned the saved workspace layout,
the destination takes over that role, as does the oldest remaining window when
the owning window is simply closed. Otherwise only the primary window's
layout is saved, so a tab moved into another window is not restored on the
next launch. If a new window cannot be created, the tab or pane stays where it
was and a notice says so. The quick terminal never sends or receives a tab or
pane. A session attached in another window is not attached a second time; the
attach list says it is already open elsewhere.

Drag a tab from the horizontal strip at least 16 physical pixels beyond a
window edge to show **New window**, then release to move that tab and its panes
into a new window. Its terminal sessions, PTYs, history, images and selection
stay intact. For release-time creation, Escape, source focus loss, or a dialog that opens
during the drag, such as the close confirmation, cancels; returning inside the window keeps
ordinary tab reorder. A lone tab can tear out, closing its empty source window.
The command palette, right-click menu and merge picker remain available; their
existing lone-tab refusal is unchanged. Dragging individual panes out is
unsupported, and so is dragging a workspace out of the rail: a rail slot drag
only reorders workspaces.

`live_tab_drag` (Settings > Layout > Tabs, default on) follows the pointer
with a provisional window on X11, Hyprland, macOS, Windows and Wayland with
advertised `xdg-toplevel-drag`. The X11 preview is unmanaged and never requests
focus while held. Release retires it and creates an ordinary input-capable
window around the same session and PTY. A converted preview is never reused.
Completion commits once; failed ordinary window creation restores the source.
Escape, returning to the source strip, a window close or a failed creation
restores the exact tab order, active identity and pane tree. Focus changes
within OdyTTY keep custody alive. On the X11, Hyprland, macOS and Windows
transports, if no OdyTTY window gains focus within
150 ms after focus loss, the drag cancels; later loss from the provisional
window uses the same bound. Cancellation requests source focus only while
OdyTTY already holds focus. Ordinary input at the source or provisional window
cancels the preview and routes through the restored source. Returning to the
strip resumes the held reorder gesture. Source resizing updates the return
bounds without ending custody. Modifier-only events, synthetic presses and
automation polling preserve the drag; real key presses and mutating automation
commands cancel. Release requests focus only while OdyTTY holds focus. A lone
source stays alive until commit. The provisional surface leaves terminal
geometry, PTYs, recorders and saved-layout ownership intact until completion.
Turning the setting off retains creation on release.

The source retains its last presented frame during custody, including when
its sole tab leaves the session arena empty. Its maintenance and painting
pause until settlement; the preview owns the live sessions without duplicating
PTY or pump ownership. Disposing of a provisional App returns those sessions
for exactly-once rollback. If a removed App is still alive, cancellation waits
for it to return custody instead of discarding the transaction.

Placement follows the platform:

| Platform | New-window placement |
| --- | --- |
| Linux X11 (including Xwayland) | An unmanaged DND preview follows the pointer without tiling or focus transfer. Release retires it and creates an ordinary window around the same session. Floating window managers can honor its requested drop position; tiling window managers choose placement. With live tab drag off, the window is created on release. |
| Linux Hyprland Wayland | A floating provisional window follows the logical global cursor through bounded IPC. Release tiles it on the cursor monitor and workspace. With live tab drag off, release-time creation and tiling remain unchanged. |
| Linux Wayland with advertised `xdg-toplevel-drag` | The compositor moves the attached provisional window and determines its release placement. |
| Linux Wayland without `xdg-toplevel-drag` | Creation waits for release; the compositor chooses placement. |
| macOS | A provisional window follows the pointer with the grabbed tab offset, clamped to the monitor under the cursor. With live tab drag off, the global release point is used. |
| Windows | A provisional window follows the pointer with the grabbed tab offset, clamped to the monitor under the cursor. With live tab drag off, the global release point is used. |

A new-window failure restores the tab to its source. If Hyprland placement is
unavailable, the tab still moves safely and its new window shows a notice.
Hyprland placement reads only the current user session's socket, clamps replies
and deadlines, and targets the new window by creation identity rather than
focus. No shell command is spawned. Special-workspace names longer than 128
UTF-8 bytes or containing commas, semicolons, quotes, backslashes, or control
characters cannot be used for placement. Follow effects name a unique initial
title for that surface incarnation; delayed commands cannot target a replacement
surface. On IPC failure, the floating preview is retired before release-time
replacement. Its terminal stays in reversible custody until release or cancel.
A failed replacement restores the source.

The `xdg-toplevel-drag` transport captures the original seat, left-button serial,
source surface incarnation, tab token and tab geometry. Missing or ambiguous
capture retains release-time creation. The attached provisional toplevel cannot
present its first buffer before the protocol acknowledgement. Attachment includes
its strip origin at the destination display scale, preserving the grabbed tab
point. Target updates require the initiating seat. Compositor drop
completion commits once; raw pointer release and expected DnD focus changes do
not commit or cancel custody. Return to the source strip restores held reorder;
leaving it during DnD reattaches a fresh provisional window. Window placement
belongs to the compositor, without global monitor clamping by the client.
Local cancellation restores the terminal immediately while retaining unresolved
protocol objects until their legal completion. One unresolved transaction blocks
further live protocol drags until completion or display close. At most 64 windows
and 4,096 published tab hit regions participate. The private offer contains no
terminal text, and external URI drops retain their Copy-only admission policy.

### Control OdyTTY Locally

`automation_endpoint` is an opt-in setting, also available as
`ODYTTY_AUTOMATION_ENDPOINT`. It is off by default; the ordinary startup path
creates no automation socket or worker. After the first presented frame, Linux
binds an owner-only socket at `$XDG_RUNTIME_DIR/odytty/control-<pid>.sock` and
macOS binds below OdyTTY's owner-private state directory. A missing Linux
runtime directory is an actionable refusal with no `/tmp` fallback. Windows
binds `\\.\pipe\odytty-control-<pid>` with an owner-only DACL, remote-client
rejection, and mutual process-token SID verification before protocol I/O.

The endpoint lists and focuses existing windows, workspaces, tabs, and panes,
opens profiles, creates tabs, workspaces, and splits, and renames supported
objects through the same native ownership and action routes as the interface.
It can also queue a quick-terminal visibility toggle when `quick_terminal` is
enabled. The accepted reply means queued, not visible or hidden. It cannot send
terminal input or read terminal contents. Live disable and clean shutdown cancel
queued work and remove only the endpoint instance owned by the current process.
Windows cancels pending named-pipe reads and writes with a terminal I/O error,
so an incomplete client frame cannot trap shutdown in a framing retry loop.

A transient `accept` failure on Unix (too many open files, memory or buffer
pressure, or a client that gave up first) is retried rather than stopping the
endpoint; one that persists for about a second of consecutive failures still
stops it with a notice, while an idle poll in between starts the count again.
A client that finds the endpoint's accept queue full retries until its
connect deadline, sleeping no longer than the time left, and starts no retry
after it. A mutation that failed
before any byte was sent, including that connect timeout, is reported as
`unavailable` and is safe to retry; a failure after sending stays
`outcome_unknown`.

The Windows CLI accepts only the explicit local OdyTTY pipe form; remote UNC
pipe names are rejected before opening. Windows has no endpoint discovery, so
every command there, including `quick-terminal toggle`, needs `--endpoint`.
The Windows client opens the pipe at identification impersonation level, so
the server cannot act as the client. Windows CI covers same-user round trips,
exclusive-name collision, and malformed-frame refusal. Remote-machine and
second-account permission checks remain hands-on release acceptance.

GL windows in one presentation instance share their GPU device and queue.
Closing a sibling, cancelling tab tear-out, merging windows or hiding a quick
terminal releases the retired surface and window resources without deleting
the shared GL draw state. Device loss pauses all attached GL windows until
OdyTTY restarts. Vulkan, Metal and DX12 keep separate devices per window.

## Shell Integration

### Enable Prompt-Aware Actions

OSC 133 prompt marks enable prompt jumps, deleting selected editable prompt
input, command-status gutters, click-to-position support when the shell
advertises it, and verified command-output actions.

Malformed recognized edit-region reports disable selection-delete and
click-to-position until a valid report or a new prompt boundary. Reports
with extra fields, duplicate or unordered newline offsets, or an offset at
the buffer end are refused. Unknown signal names remain ignored on all
platforms.

Shell integration is on by default. Newly spawned local `bash`, `zsh`, and
`fish` shells load OdyTTY's wrapper after their normal shell config; the
wrapper only adds prompt-mark hooks and never edits your rc files. Set
`shell_integration = off` in Settings or `odytty.conf` to disable it, in which
case OdyTTY still parses marks a shell emits on its own but injects no hooks.

Existing shells do not change until restarted. Bash uses an interactive
`--rcfile`, so login-shell-only startup files remain the shell's responsibility.
Existing Bash DEBUG hooks remain active with their incoming command status
and last argument (`$_`); integration also preserves `$_` without a prior hook.
Zsh startup wrappers honor user `.zshenv` changes to `ZDOTDIR` and restore
the user's directory for the session. Normal `.zlogin` and `.zlogout` reads
then use that directory directly. A profile that
sets `HOME` without an inherited `ZDOTDIR` has zsh read its startup files from
that home. Fish retains
explicit vendor data paths or the XDG defaults when no paths are configured.

| Windows shell | Integration behavior |
| --- | --- |
| `powershell` / `pwsh` | Loads an OdyTTY PowerShell profile through `-NoExit -Command`; PSReadLine drives the command-start mark |
| `cmd.exe` | Unsupported because it has no OSC 133 hook surface |

The single switch means different things per shell, so the Settings section
lists what each one delivers rather than implying a uniform capability:

| Shell | What the switch delivers |
| --- | --- |
| `bash` | Prompt marks, cwd, click-to-position, button emitters; optional prompt key enhancement |
| `zsh` | The bash set plus per-keystroke edit-region reports; optional prompt key enhancement |
| `fish` | Prompt marks, cwd, edit region, click-to-position, button emitters; fish 4+ drives the keyboard protocol itself |
| `powershell` / `pwsh` | Windows only: prompt marks, cwd, click-to-position, button emitters; key bindings use the PSReadLine/Console API, not a VT protocol |
| `nushell` | Configure natively: set `$env.config.shell_integration.osc133`/`osc7`/`osc2` and `use_kitty_protocol` in your nushell config; OdyTTY injects nothing |

The command-status gutter is on by default. Each visible pane derives its own
thin green or red bar from completed OSC 133 command marks, its own scrollback
viewport, and its pane origin. Bash status capture spans existing
`PROMPT_COMMAND` helpers, while PowerShell preserves native exit codes and maps
a failed cmdlet with no nonzero `$LASTEXITCODE` to failure. Turning
`command_status_gutter` off leaves the margin untouched without disabling the
underlying prompt marks.

For manual setup, SSH or login shells, or explicit rc management, print and
source the integration:

```sh
eval "$(odytty shell-integration bash)"
eval "$(odytty shell-integration zsh)"
odytty shell-integration fish | source
```

Until prompt input marks are active, the content menu disables Cut and Delete
for prompt input and shows an **Enable shell integration in Settings** hint.
A plain `Delete` or `Backspace` with no selection still reaches the shell.

With a selection but no known prompt boundary, OdyTTY does not send blind edit
bytes. It clears the stale selection and shows the same hint instead of risking
a corrupted command line.

Integration applies only to shells OdyTTY launches. Nested shells, `sudo`, and
`exec`-swaps are not covered; `fish` survives a plain nested launch through
`XDG_DATA_DIRS`, and SSH tabs keep the bash bootstrap.

All four injected shell snippets percent-encode OSC 7 working-directory paths,
including non-ASCII names. The Bash encoder and prompt hooks are compatible
with the Bash 3.2 that ships on older macOS systems.

### Command-Output Actions

The command palette and terminal context menu expose these actions when the
current selection is wholly inside a complete OSC 133 command range, or for the
latest complete command when no selection exists:

| Action | Result |
| --- | --- |
| Select Command Output | Select visible output only |
| Select Command With Prompt | Select the prompt, command line, and visible output |
| Copy Command Output | Copy visible output only |
| Copy Command With Prompt | Copy the prompt, command line, and visible output |
| Search Command Output | Open search restricted to that output range |
| Jump To Previous/Next Failed Command | Navigate only explicit nonzero OSC 133 exit statuses; repeating the action steps through each failure in turn while the view stays where the last jump left it |
| Export Command Output | Choose a native save destination and write bounded plain text |

Each range-targeting action revalidates an opaque, generation-bound handle
against the live grid; failed-command navigation derives only from the current
verified range set. Missing, partial, malformed, evicted, reset, reflowed, or
otherwise stale marks disable the action instead of deriving a range from
terminal text. Alternate-screen content has no command-output actions.

Export has a 32 MiB UTF-8 cap and never exports control sequences, OSC
metadata, hyperlink targets, inline-image payloads, or private cwd metadata.
The native dialog uses an application-owned neutral filename; terminal output
cannot choose a path. Cancellation writes nothing. The writer leaves the
selected parent directory untouched, refuses final symlinks or Windows reparse
points, and uses private atomic replacement. Linux uses the XDG portal on both
Wayland and X11; macOS and Windows use their native dialog implementations.

### Notifications And Pane Monitors

Later monitor notices preserve unseen command-failure badges until the pane is
viewed or its attention is cleared.

OSC 9 and OSC 777 requests produce bounded, pane-owned attention state. OSC
9;4 produces typed progress with a bounded lifetime. Terminal-authored text is
never copied into trusted OdyTTY or desktop-notification chrome; generic
application wording is used instead. The command palette provides one-shot
command-finish, activity, silence, bell, process-finish, and command-failure
monitors plus an explicit clear action. See
[`notifications.md`](notifications.md) for exact sequences, caps, policy, and
independent platform behavior.

### Prompt Key Enhancement (bash/zsh)

Set `shell_key_enhancement = on` (with `shell_integration` on) to make modified
keys reachable at the `bash` and `zsh` prompt. While the prompt is active the
shell enables the Kitty keyboard protocol in disambiguate mode, then turns it off
before each command runs so the programs the shell launches see the terminal's
default keyboard mode. Modified keys such as
`Ctrl+Enter`, `Shift+Enter`, and `Ctrl+Backspace` then arrive as distinct
escape sequences you can bind:

```sh
# bash (~/.inputrc)
"\e[13;5u": "run-this-command\n"   # Ctrl+Enter

# zsh (~/.zshrc)
bindkey '^[[13;5u' accept-line     # Ctrl+Enter
```

When the knob is on, the integration also ships default bindings so the keys do
something out of the box: `Ctrl+Backspace` deletes the previous word,
`Shift+Enter` inserts a literal newline for multi-line edits, and `Ctrl+Enter`
submits the line. Each default is skipped when you have already bound the
sequence - your `~/.bashrc`/`~/.inputrc` and `~/.zshrc` are read before the
integration, so a personal rebind always wins. To override afterwards, rebind
the sequence with `bind`/`bindkey` (for example
`bind '"\e[127;5u": kill-whole-line'`).

`fish` manages the protocol itself (use `bind ctrl-enter ...`), and PowerShell
key bindings use `Set-PSReadLineKeyHandler` through the Console API, so neither
needs this knob.

**Off by default, and the reason is a correctness boundary rather than taste.**
Kitty keyboard flag `0x1` is defined to re-encode every `Ctrl+key` as a CSI-u
sequence - the protocol specification states that with disambiguation on,
`Ctrl+C` no longer generates SIGINT and is delivered as an escape code instead.
OdyTTY implements that faithfully, so for as long as the flag is set the terminal
emits no `0x03`, the tty line discipline never sees an INTR byte, and no
interrupt is raised. `Ctrl+D` (`0x04`, EOF) and `Ctrl+Z` (`0x1a`, SIGTSTP) go the
same way.

That is survivable only for a line editor that speaks CSI-u, and neither
readline nor ZLE does out of the box - unbound CSI-u arrives at the prompt as
literal text. Zsh can at least be taught to recover, because `send-break` is
bindable:

```zsh
bindkey '^[[99;5u' send-break     # Ctrl+C
```

Readline has no equivalent: it exposes no function that raises SIGINT, so Bash
has no route back to a working `Ctrl+C` while the flag is set. Turning this on is
a deliberate trade - three enhanced binds in exchange for hand-binding every
`Ctrl+key` your prompt still needs.

Bash 4.4 and newer remove the prompt-only disambiguation flag through `PS0`
after readline accepts a command and before it runs. Bash 3.2 and other older
versions do not expand `PS0`, so the wrapper uses a prompt-guarded first-real-
command DEBUG boundary instead. Both paths remove the flag before child
programs run and preserve existing scalar or array-valued `PROMPT_COMMAND`
hooks.

### Search Actions, History, And Directories

The command palette fuzzy-filters local actions, bounded read-only shell
history, and recent OSC 7 directories. A history or directory choice types its
text into the active pane without pressing Enter; an action runs after the
overlay closes. History discovery requires `SHELL` and `HOME`; the palette
omits history when either is absent. Windows has no native PowerShell history
discovery or `USERPROFILE` fallback. Actions and recent directories remain
available on all platforms. History and directory entries
containing a control character are refused: the palette stays open with a
notice, and no bytes are sent. There is no confirm-and-send exception.
Labels show control characters as visible escapes (`\n`, `\r`, `\t`, or
`\xHH`) instead of hiding them. Backslashes display literally, so a Windows
path such as `C:\Users\example` reads unchanged, and ordinary entries retain
their exact input bytes.

Use an environment override for one session:

```sh
ODYTTY_KEYBINDS="ctrl+alt+p=command-palette" odytty
```

Environment values win for that session.

### Replay Recent Output

Session replay is the `session-replay` action, bound to `Ctrl+Shift+R`. Recording
is off by default, so enable `session_replay` before opening the scrub overlay:

```conf
session_replay = on
keybinds = ctrl+alt+r=session-replay
```

For a one-session override:

```sh
ODYTTY_SESSION_REPLAY=on ODYTTY_KEYBINDS="ctrl+alt+r=session-replay" odytty
```

The local-only ring never touches disk or the network. It is capped at 600
frames or 24 MiB, whichever limit is reached first.

The overlay is presentation-only while the live session continues underneath.
Use `←` or `→` to step, `PgUp` or `PgDn` to jump ten frames, and `Home` or `End`
to move to either end. Reopening replay distinguishes stored frames whose
retained marks or cell ownership differ, even when the frame count is unchanged.
The monochrome preview shows each recorded character with its combining marks
and cluster scalars in the cells the recording gave it, so a character recorded
two cells wide (including an ambiguous-width character with
`ambiguous_width = wide`) keeps both cells. Attributes and colors are not
shown, except that an emoji draws as the same color glyph the terminal draws
for it; an emoji the color emoji font does not cover keeps its monochrome
glyph. With Reorder
Right-to-Left Text on, or in a split tab, the preview draws other script
clusters cell by cell rather than shaped.

### Connect To Saved Or Ad-Hoc Hosts

The `connection-manager` action opens a type-to-filter host list with
`Ctrl+Shift+S`. Rebind it if desired:

```conf
keybinds = ctrl+alt+h=connection-manager
```

For a one-session override:

```sh
ODYTTY_KEYBINDS="ctrl+alt+h=connection-manager" odytty
```

The replace-tab confirmation fits its host alias in terminal cells, keeping
combining owners whole. Bodies at least 45 cells wide retain the closing
question mark and shortening ellipsis even with no room for alias text.
Narrower bodies display a cell-fitted prefix. The rendering rule is shared by
Linux Wayland, Linux X11, macOS and Windows.

Hosts come from OdyTTY's `hosts.conf`. When `ssh_config_hosts = on`, the manager
also shows name-only entries from the OpenSSH config; while it is off, OdyTTY
does not reference `~/.ssh`. As in OpenSSH, the first value of a keyword wins
and `Host` blocks naming the same alias are merged; a config longer than the
read limit is read up to its last whole line. Once the entry limit is reached
no further alias is listed, but later blocks for aliases already listed still
merge.

The manager is presentation-only. Selecting a host starts the system `ssh`
client in a new session.

**Connect without saving.** Type a valid `[user@]host[:port]` that matches no
saved host, including when the saved-host catalog is empty. The displayed
**Connect to: …** row connects with `Enter` or a click, while
`Shift+Enter` or `Ctrl+S` connects and atomically appends a matching `Host`
block to `hosts.conf`.

Existing contents are preserved. If the alias already exists, OdyTTY connects
and reports "already saved"; embedded spaces, a leading `-`, and out-of-range
ports are rejected to prevent option injection.

**Add or edit a host.** Press `Tab` for a blank form, or the right arrow to edit
the selected OdyTTY-owned host. OpenSSH-imported rows are read-only. Both keys
belong to the connection manager: the saved-host pickers opened for binding a
workspace, connecting from a tab or replacing a tab ignore them, so a pending
action is never dropped for the form. A saved host with no `HostName` shows its
alias as the host beside a user or port (`deploy@box:2200`), and the picker's
"No matches" line is cut to a narrow body like every other row.

| Form area | Fields and behavior |
| --- | --- |
| Connection | Alias, host, user, and port |
| Identity | `IdentityFile` path, passed to `ssh` with `-i`; it is a path, never a stored secret |
| Overrides | Integration, Reuse, and Tmux, each set to inherit, on, or off |
| Appearance | Theme, font, and title |

The identity-key browser scrolls to keep its selected candidate visible. Only
visible candidate rows accept a click; its prompt and footer are inert. The
`~/.ssh` scan reads at most 4,096 directory entries, skips names over 255
bytes, and lists at most 256 candidates. Raw directory results, including
errors, count toward the entry bound. A bound or an entry-enumeration or
file-type error raises an incomplete-list notice; typing a path still reaches
any other key. Missing or initially unreadable directories retain the empty
list and manual-entry hint. This scan is shared across Linux, macOS, and Windows.

The `[Browse]` chip is located from the row's own layout, not by searching the
drawn text, so a key path that itself contains `[Browse` is never mistaken for
it; a chip is a click target while its `[Browse` opening is fully drawn. Clicks
use the last rendered chip span before changing focus, including a partly
clipped chip. A
replaced candidate list, a host's theme or source tag and the picker purpose
all repaint the overlay even when the query, selection and row count match.

In short windows, the form scrolls to keep the focused control visible,
including expanded Advanced fields and Save / Cancel. Help collapses before
controls, and clicks target only the displayed fields.

Saving appends a new block or edits the existing block in place while
preserving every other block, comment, and unknown field byte-for-byte.
`ssh-copy-id` remains the once-only path away from password prompts.

**Test a host.** The form runs a non-interactive background probe and reports
key/agent authentication success, available interactive authentication,
rejected authentication, untrusted host key, changed host key, or an
unreachable endpoint. Interactive authentication availability does not
guarantee that credentials will be accepted. Results apply only to the requesting form and unchanged values.
Editing, retrying, or reopening invalidates an earlier probe. An interrupted
worker reports an error instead of leaving the form testing.
OdyTTY never handles a password. A normal connection can prompt for the
interactive methods advertised by the server.

Connection-launch and probe-start failures are shown in the pane or form rather
than leaving a selection with no visible result.

**Use the host-row menu.** Right-click a row for **Open in New Tab**, **Open in
New Workspace**, or **Bind Current Workspace**. A new host workspace is
pre-bound so its later tabs use that host too.

OdyTTY-owned rows also offer **Edit…** and confirmed **Remove…** actions.
Imported OpenSSH rows hide both actions, and dismissing the menu preserves the
manager's selection.

### Control Remote Sessions

Saved hosts support these connection behaviors:

| Setting | Default | Behavior |
| --- | --- | --- |
| `remote_integration` | `on` | Sends a temporary bash-only integration wrapper and opens an interactive shell against it |
| `remote_reuse` | `on` | Reuses a shared ControlMaster connection for later tabs to the same effective SSH endpoint |
| `remote_persist` | 10 minutes | Keeps the master socket alive after the last tab closes |
| `remote_tmux` | `off` | Wraps the remote shell in a persistent tmux session named `odytty` |

Imported OpenSSH entries connect through their alias on Linux, macOS and
Windows. OpenSSH resolves the Host stanza, including its user, port, keys and
jump route, for connections, probes, image uploads and cleanup.

Remote integration requires a POSIX `sh` on the server. Its quoted command
also works when the remote login shell is fish. It selects Bash when present,
loads `/etc/profile` and the first readable `.bash_profile`, `.bash_login` or
`.profile`, then loads `.bashrc` and the prompt hooks. Local Bash startup is
unchanged. The temporary wrapper deletes itself on startup. Missing Bash or
base64 and setup failures fall back to the remote login shell. Disable
integration for servers without POSIX sh. Image uploads also enter POSIX sh
so noclobber refuses an existing path regardless of the login shell.
Windows clients use the same alias and remote-command builders through
OpenSSH and ConPTY; connection multiplexing remains disabled on Windows.

The tmux behavior is equivalent to:

```sh
tmux new-session -A -s odytty
```

The session name is fixed: every integrated tab to the same host and remote
user attaches to that one session and mirrors the others. Turn Tmux off for a
host where tabs must be independent shells.

Each saved host can override Integration, Reuse, and Tmux in `hosts.conf`.
Connection reuse is available on Unix clients; Windows clients authenticate
each connection independently through `ssh.exe`. Unix socket names use
OpenSSH's `%C` hash of the effective host, port, and user, keeping different
endpoints isolated while preserving a fixed-width path.

When a remote connection drops, the tab stays open with a reconnect prompt.
`Enter` reconnects in place, while `Esc` or `Ctrl+D` closes the tab. If the
connection command cannot be started again, the pane says `reconnect failed`
and the prompt stays, so `Enter` retries; each later failure adds a line
naming its attempt number. On Linux and macOS the reconnected session's
terminal size carries the pane's pixel size at once, as a new tab's does; the
Windows console size has no pixel field.

### Paste Images Into Remote Sessions

Pasting a clipboard image into an integrated remote tab follows
`remote_image_paste`, which defaults to `ask`. OdyTTY first shows this
confirmation in the pane:

> upload image <size> to user@host? Enter: upload · Esc: cancel

Only `Enter` starts the transfer. The image streams over the authenticated
`ssh` connection, reusing ControlMaster when available, into an unguessable
`0600` file under `/tmp`.

This upload path begins only from an explicit Paste action when the clipboard
has no text. Native file drops never enter it: local paths are not interpreted
as remote paths, and remote, attached, or reconnecting panes refuse them.

Nothing executes remotely, and files above 10 MiB are refused. After a
successful upload, OdyTTY shows
`image uploaded <path> · copied to clipboard`, copies the remote path to the
local clipboard, and does not type it into the shell.

Paste the copied path with `Ctrl+Shift+V` where it belongs as a command
argument. Uploaded files are cleaned up best-effort when the tab closes, and
the path works for reconnected and restored remote tabs. At most two uploads
run at once, and an upload that stalls for 120 seconds or whose tab closes is
stopped; its remote file is still cleaned up.

### Manage Detached Sessions

On Unix, detached sessions can be managed inside the window as well as from the
CLI. Opt-in navigator previews redact shell-quoted Authorization credentials
and all Cookie and Set-Cookie header pairs using the same rules as unquoted
headers, with or without a space after the colon. A Digest or AWS4 credential
is redacted through the end of its comma-separated parameter list even when a
quoted value holds an escaped quote and a space.
The `session-attach` action, `Ctrl+Shift+A`, and **Manage Sessions** all open the
Session Navigator, whose rows include the live detached-session registry
alongside workspaces, tabs, and panes (see
[v0.14.0-session-navigator.md](v0.14.0-session-navigator.md)). Choosing an
already-open session switches to its tab; another session prompts for **New
tab** or **Replace**. Stale or errored registry entries show
`session unavailable` and cannot be attached. A host that exists but does not
take a connection is listed as `unresponsive`; opening the navigator never
waits on it.

Typing always filters the list, including names that start with a command
letter. Row commands are Ctrl chords that act on the highlighted row with or
without a query: `Ctrl+R` rename, `Ctrl+D` duplicate, `Ctrl+M` move, `Ctrl+X`
close (a live tab or workspace after confirmation) or kill (a detached session
after confirmation), and `Ctrl+O` reopen the last closed row. A host that does
not answer a kill is reported with a notice and stays listed. **Detach &
switch** gives the focused pane's working directory to a fresh managed session.

Right-clicking a navigator row opens a context menu with only the actions that
apply to that row. A right-click selects the row without focusing or attaching
it, and the navigator stays open underneath; dismissing the menu returns to the
navigator with the selection unchanged. A workspace, tab, or pane row offers
Focus, Rename, Duplicate, Move, and Close; a detached session row offers Attach
(when the session is still available) and Close. Every menu action matches its
keyboard shortcut, and a right-click that misses a row does nothing.

Attaching reconnects the live PTY and terminal model. Unix control-client frame
polls have a total per-call deadline and retain partial frames for retry. Its
post-handshake commands have a two-second total send deadline; a zero-progress
timeout drops only that frame, while a partial send closes the connection and
reports unknown delivery. Closing an attached tab or window first waits up to
two seconds for input that is still queued, such as the end of a paste. If the
host is not reading, input still queued after that is lost, without an "Input
lost" notice. Quitting OdyTTY while a closed tab is still waiting ends that
wait. The session host keeps both alive through detach
and attach cycles until the child exits or the idle timeout reaps it.
Spawned Unix hosts have null standard streams and a separate process session,
so capturing `odytty new --detached` returns its id without waiting for the
host to exit. Early host failures use the existing private rotated log;
the caller's startup error names that log destination when readiness fails.
The host also installs the standard panic hook: a host panic is recorded in
`panic.log` and the rotated log, and the host aborts. A host process that
exits before its socket is ready fails the start at once with its exit status
instead of waiting out the startup timeout. The Detach & switch failure notice
shows the full cause, not only the diagnostics pointer.
This isolation also applies to Detach & switch. Windows has no session host.

Generated wide-glyph wrap padding occupies a visual cell without adding text
to search, copy, or scrollback export. Typed spaces at soft-wrap boundaries
remain logical source text. Eager and lazy reflow preserve this distinction
on Linux Wayland, Linux X11, macOS, and Windows. DEC selective erases and
rectangle erase, fill, and copy destination writes sever an overwritten right
edge before reflow; a protected surviving edge and attribute-only edits retain
the existing logical line. Wide-pair repair that blanks the edge severs it too.

Snapshot format v6 preserves layout-padding provenance and G0/G1 character-set
designation and SO/SI selection, so an ACS box-drawing run survives reattach.
Formats v1 through v5 remain readable. Formats v1 and v2 restore the power-on
ASCII character-set state. Formats v1 through v3 restore blanks as logical
spaces because they carry no padding provenance. Version 4 retains padding;
versions 1 through 4 restore with the streaming extension boundary disabled.
Version 5 retains that boundary and pending wrap. Version 6 also retains the
SGR rendition, DECSCA protection, and the leading bytes of a UTF-8 scalar the
output had not finished, so output resumed after reattach prints with the same
attributes and a split scalar completes. Older formats restore the default
rendition with nothing pending. A partial escape sequence is not carried.

On Windows, the Session Navigator lists live local and integrated SSH panes only;
detached sessions and attach stay unavailable until a Windows detached
session-host surface exists.

### Open Interactive Paths

Interactive paths are off by default through `interactive_paths`. When enabled,
Ctrl+click on Linux/Windows or Cmd+click on macOS opens a detected path. A path
followed by `:line` or `:line:col` opens in the configured editor at that
position, png, jpg, jpeg, and webp files open in an in-app lightbox, and any
other file or directory opens with the system default application.

On macOS, a terminal-originated local file sent to the system default opener
requires a fresh confirmation. The dialog shows the decoded effective path with
spaces and non-ASCII or control characters escaped. Scroll to view the whole
destination, then select Open; Enter and Escape cancel. Relative file URLs
need a verified local, idle shell cwd. Explicit editor or Open With selections
and the in-app image viewer keep their existing behavior. A window smaller
than 40 columns by 13 rows cannot confirm an open.

Dismiss the lightbox with `Esc` or a click outside. A click hint and the path
menu expose Open, **Open With…**, Copy Path, Copy File, and Reveal in File
Manager. Linux Open With keeps higher-priority added and cached MIME
handlers when a lower-priority file removes them. Same-file removals retain
the established refusal policy, and defaults stay first. A desktop entry may
put spaces around `=`, and `Name` decodes the `\s`, `\n`, `\t`, `\r` and `\\`
escapes; `Exec` keeps its own quoting rules. An id such as
`foo-bar-editor.desktop` also resolves to `foo-bar/editor.desktop` (up to six
dashes are tried independently, longer ids only as a leading prefix of
separators). macOS uses
`NSWorkspace`; Windows application enumeration remains unsupported.

Holding the open modifier over a detected path underlines it, in single-pane,
split, stacked, and floating tabs alike; in a multi-pane tab the underline is
drawn on the focused pane, the only pane that tracks the pointer. The
bottom-left click hint appears only in single-pane tabs: a split, stacked, or
floating tab does not show it.

Path detection currently recognizes POSIX path shapes (`/`, `~/`, `./`, `../`).
Windows drive-absolute (`C:\`, `C:/`), UNC (`\\server\share`), and
backslash-relative paths are also recognized. A UNC or device path is
recognized as a path shape but never probed, so hovering it offers no open
action and contacts no host. Drive-relative forms such as
`C:folder` are deliberately not detected because their meaning depends on
per-drive process state.

Opening uses `xdg-open` on Linux, `open` on macOS, or `explorer` on Windows,
each with a scheme allowlist. OdyTTY passes the target as a single argument and
never interpolates a path into a shell command line. On macOS a local file or
directory first shows a confirmation with the full decoded path, with Cancel
focused; a path detected relative to the pane's working directory opens only
while that directory is still the verified local one. Linux and Windows open
without a confirmation. A URL or path that soft-wraps onto further rows opens
in full from any of its rows.

### Rebind Local Actions

The `keybinds` setting and `ODYTTY_KEYBINDS` override local actions:

| Scope | Actions |
| --- | --- |
| Global | `search`, `settings`, `theme-picker`, `theme-builder`, `copy`, `paste`, `scroll-up`, `scroll-down`, `jump-prompt-prev`, `jump-prompt-next`, `select-command-output`, `select-command-with-prompt`, `copy-command-output`, `copy-command-with-prompt`, `search-command-output`, `jump-failed-command-prev`, `jump-failed-command-next`, `export-command-output`, `notify-command-finished`, `copy-mode`, `hints`, `clear-input`, `toggle-read-only`, `toggle-broadcast`, `stop-broadcast`, `command-palette`, `session-replay`, `connection-manager`, `session-attach`, `new-tab`, `new-window`, `next-tab`, `prev-tab`, `close-tab`, and `duplicate-tab` |
| Workspace | `new-workspace`, `duplicate-workspace`, `close-workspace`, `rename-workspace`, `next-workspace`, `prev-workspace`, and `workspace-picker` |
| Pane | `split-columns`, `split-rows`, `focus-pane-left`, `focus-pane-right`, `focus-pane-up`, `focus-pane-down`, `focus-pane-next`, `close-pane`, `zoom-pane`, and `equalize-panes` |

For pane actions, the binding is the key pressed after the prefix:

```conf
keybinds = ctrl+f=zoom-pane
```

See [Keybindings](keybindings.md) for every default chord, the pane prefix,
copy mode, hints, overlay navigation, and rebinding.

## Settings And Themes

Use [Configuring OdyTTY](#configuring-odytty) for the in-app settings workflow.
This section covers theme selection, background images, and transparency.

Backspace in Settings value edits, profile and connection form values, and
Theme Builder save names removes a whole terminal text owner, including its
retained marks or emoji sequence. The first Backspace in a selected Settings
prefill still clears that prefill. Theme Builder keeps its ASCII name and
hex input policies.

### Cursor Presentation

Fresh profiles use a blinking Block cursor with cursor slide, trail, blink
fade, and the restrained shape-aware glow enabled. Nearby eligible moves glide
while the logical cursor and input remain immediate. Stable jumps beyond the
six-cell glide range use the selected `cursor_trail_strength` presentation
profile (`balanced` by default): one cursor-shaped follower stretches into the
destination without delaying terminal state or input.

Keyboard and IME activity keep a requested blinking cursor visible; blinking
resumes after a short quiet period and parks visibly on after prolonged idle.
In an unfocused window, a Block cursor becomes a hollow outline while Bar and
Underline keep their normal forms. The block, hollow outline, glow and motion
effects cover both cells of a wide owner; color emoji retain their RGBA ink.
One-cell owners keep one-cell blocks. A Block cursor on a font-shaped cluster or
on a letter of a joining script redraws the shaped glyphs, clipped to the
block, so the cluster keeps its shaped form under the cursor; inside a Latin
ligature it redraws the single character under it. Cursor motion, trail,
glow, easing, and follower presentation advance only in the focused pane of a
split, where they stay clipped and do not wake idle panes.

The aura follows the active Block, Bar, or Underline geometry without changing
terminal state or input behavior. Its strength is adjustable through
`cursor_glow_intensity` on a `0.0..=1.0` scale, independent of the whole-scene
bloom: `0.0` removes the aura while leaving the glow toggle on, the default is a
restrained peak, and higher values stay bounded so text remains readable. Each
presentation control remains independently configurable in Settings or
[Runtime Knobs](runtime-knobs.md); `reduced_motion =
on` makes slide, trail, glow, easing, and new-output fade static or instant
while preserving their saved choices.

Single-pane new-output fading uses pushed rows, including full history, and
snaps on width-only resize; split panes do not apply the fade.

### Electric Blue

OdyTTY includes `odyssey-electric-blue`, with a blue-black background, lavender
text, cyan accents, and distinct ANSI colors. Select it in the Theme Picker or
set `theme = odyssey-electric-blue`. See
[Electric Blue](themes.md#electric-blue) for palette and readability details.

### Follow A Local Palette

External palette following uses an explicit local source configured in Settings.
Flat palette files accept bare, single-quoted and double-quoted colours followed
by a whitespace-separated `#` comment. Returning to identical valid bytes
clears the retained-error status without reapplying the theme. This parsing and
status behavior is shared by Linux, macOS and Windows. See the
[palette-following contract](v0.14.0-external-palette.md).

### Follow The Desktop Theme

Set `theme = system` or `ODYTTY_THEME=system` to follow the desktop dark or
light preference. The default mapping uses `odyssey-classic` for dark mode and
`odyssey-light` for light mode.

Use `follow_os_theme`, `os_theme_dark`, and `os_theme_light` to choose custom
mappings.

### Change Or Disable The Background Image

Since v0.6.0, OdyTTY's default look has its own theme and background image. The
`odyssey-default` theme is a deep forest-green palette and is also available
through the `odyssey-jungle` alias.

The original "Dark Waves" image is bundled into the binary and shown behind the
grid. It works without an external file in source builds, AppImages, and distro
packages, and carries the repository license described in
[assets/backgrounds/LICENSE](../assets/backgrounds/LICENSE).

Draw only the theme background:

```conf
background_treatment = color
```

Alternatively, keep image treatment available without selecting an image:

```conf
background_image = none
```

Choose a custom image instead:

```conf
background_treatment = image
background_image = /path/to/your/wallpaper.png
background_image_scrim = 0.5
```

PNG, JPEG, and WebP images are supported. `background_image_scrim` ranges from
`0` for no scrim to `1` for an opaque scrim, while `auto` selects a
floor-safe value. Any image, bundled or custom, is resampled to the window
before it reaches the GPU, so a large wallpaper costs what the window displays
rather than what the file contains.

`background_image = default`, including the unset state, selects the bundled
image again.

### Make The Window Transparent

Window transparency lets the desktop show through the terminal background.
Text, the cursor, menus, pickers, and the settings panel remain fully opaque, so
only the background fades. The selection is fully opaque by default
(`selection_opacity = 1.0`), tuned by its own strength control
(`selection_opacity`, below) independent of the window opacity.

Transparency is on by default at `window_opacity = 80`, so the desktop shows
through the background a little out of the box. Where the display server offers
no alpha compositing the window simply presents opaque. Turn it off, or set a
fully-opaque look, from Settings → Rendering or in `odytty.conf`:

```conf
window_transparency = off
# or keep it on and go fully opaque, which matches the opaque render path:
window_opacity = 100
```

`selection_opacity` tunes the text-selection highlight strength on its own axis,
from `0.0` (invisible) through `1.5` (strongest), independent of
`window_opacity`, the theme colours, and `min_contrast`. The default `1.0` is
the authored fully opaque selection. Below `1.0` is a translucent tint that
reads as a highlight rather than a solid block yet stays clearly visible over a
transparent or busy backdrop, because a selected cell's surface alpha is lifted
toward opaque as the knob rises so the selection never falls weaker than the
surrounding content. Above `1.0` the surface stays fully opaque and the
highlight colour is pushed stronger along the backdrop-to-selection vector,
bounded and in gamut. Text under the selection stays legible through the
minimum-contrast floor.

`window_opacity` is a percentage from 20 through 100 in steps of 5, with 100
fully opaque.

Two controls keep content readable as the window grows more transparent.
`colored_bg_opacity` (default `0.9`) holds a minimum background strength for
cells whose colour differs from the theme default, so colored blocks - prompt
powerline segments, button chips, and highlighted status runs - stay solid
while the plain background still lets the desktop through; `1.0` removes the
window-opacity attenuation from those cells so they keep their full configured
background opacity (literally opaque only where the cell background already is),
`0.0` disables the floor, and it has no effect at `window_opacity = 100`. `text_brightness` (default `1.0`) lifts glyph ink
toward white so text stays legible over busy backdrops, applied after the
minimum-contrast floor and leaving colour emoji unchanged. Both live in
Settings → Rendering.

Wayland and macOS support compositing natively; X11 requires a compositor.
Windows transparency now works through DX12 DirectComposition with a matching
window style. The default stays on at 80; `window_opacity = 100` keeps the
window solid. `WGPU_DX12_PRESENTATION_SYSTEM=Hwnd` requests the ordinary opaque
DX12 path; `Visual` requests DirectComposition. An unavailable Visual window,
surface or initial configuration is retired before retrying in a new ordinary
window. Vulkan and GL on Windows keep their opaque path. When transparency is
on but a surface offers only Opaque, Settings shows a plain notice next to
Window transparency; this also applies on X11 without alpha compositing.
The log records backend, adapter and alpha mode once per surface and warns
when requested transparency is unavailable. DirectComposition cannot be
captured with RenderDoc; use the Hwnd override for that tool.

An open menu, picker, or settings panel remains the same themed, opaque surface
in one-pane and split-pane tabs without making the whole window opaque, also
when only `cell_bg_opacity` is below 1.0. The terminal behind it continues to
show the desktop.

A configured background image is part of the background layer. With
transparency enabled, it also becomes translucent and composes over the
desktop.

Further reference:

The profile catalog keeps an explicit mouse-wheel scroll position through
redraws. Keyboard navigation and filtering resume following the selected row.
Catalog filters and form text fields ignore control characters. Labels preserve
exact fits and truncate to the overlay renderer's display-cell width.

Saved-layout names preserve non-ASCII text on Linux, macOS and Windows, within
96 UTF-8 bytes. ASCII letters, digits, spaces, hyphens and underscores remain;
ZWJ, ZWNJ, VS15 and VS16 remain after visible text. Other ASCII punctuation,
controls, Unicode line/paragraph separators and remaining default-ignorable
Unicode scalars become underscores. Truncation ends before a complete scalar
would exceed the byte limit. Existing underscore aliases stay usable and are
not renamed automatically.

Path-picker starting probes and directory listings share a four-worker limit
on Linux, macOS and Windows. A timed-out probe retains its slot until it exits;
a full limit falls back to the home directory without starting another probe.
Short picker bodies prioritize loading, entries and notices over the footer hint.
Backspace in an empty profile launch field preserves the opposite launch choice.

Profile saves refuse incomplete case-collision scans. Malformed-file recovery
claims non-replacing hard-link backups and preserves the source on inspection
or claim errors. Strict profile JSON admits at most 4,096 members per object.
See `docs/profiles.md` for filesystem limits and recovery behavior.

- [Named profiles](profiles.md) is the complete guide: the schema, the Profile
  Manager editor (launch, appearance, cursor, effects, layout, switching, and
  platform fields with bounded add/edit/remove rows), defaults, precedence,
  every launch surface, import/export, and security. The
  [profiles foundation](v0.14.0-profiles-foundation.md) records the internal
  design contract.

- [Runtime Knobs](runtime-knobs.md) lists every config key, environment
  variable, range, default, and reload behavior.
- [Annotated Config](odytty.conf.example) is a complete commented example.
- [Themes](themes.md) documents the theme format and built-in roster.
- [Effects](effects.md) covers bloom, CRT, retro, background, and motion
  effects.
- [Keybindings](keybindings.md) is the complete keyboard and rebinding
  reference.
- [Accessibility](accessibility.md) covers minimum contrast, color-vision
  modes, dimming, and the bell.

The Move to Workspace picker follows the chosen workspace's immutable identity
through rail reorders and ignores destinations that have closed. Duplicate
workspace names do not change the destination.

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
the replace check; the new stored name keeps those characters. Incomplete
collision scans refuse the save. Profiles retain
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

Desktop notification helpers use a ten-second timeout with kill and reap.
Windows toast requests distinguish the four application-owned notification
kinds through fixed scripts; terminal-authored text never enters those scripts.

Config writeback follows up to 40 symlinks and creates a missing final target.
Unresolved or cyclic chains and link-read errors fail before replacing a link.
The resolver is shared on Linux, macOS, and Windows; symlink fixtures
exercise Unix.

## Update Notifications

OdyTTY can tell you when a newer release exists. It is off by default on every
platform, and it never downloads or installs an
update.

- **Turning it on.** OdyTTY asks once: after the welcome card on a new install,
  or at the first ordinary launch after an update. No answer is selected when
  the question opens. Click **Yes, check for updates** or **No thanks**, or
  select one with Tab or the left and right arrow keys and press Enter; the
  first press selects No thanks. Esc means No thanks. A click outside the card
  does nothing. Typing clears the selection, and the keys other than Esc then
  wait until you have not pressed one for a second. In a short window, use the
  up and down arrow keys, Page Down, or the mouse wheel to read the full text and
  reach the choices. A window too narrow for both choices must be widened before
  answering. The question is not asked if the setting is already in the config
  file or the environment, if OdyTTY was started to run a command (`-e`, or a
  `--profile` that runs one) or attach to a session, in a second window or process, or if its state directory
  cannot be used. If you type before it opens, it waits for the next launch.
  The same switch is in Settings,
  Updates, **Automatic update checks**,
  or set `update_checks_enabled = on` in `odytty.conf`. The environment
  variable `ODYTTY_UPDATE_CHECKS_ENABLED` overrides the config file, on or off;
  Settings says so when it is in charge.
- **What a check does.** An automatic check runs at most once a day on a
  background thread. OdyTTY makes one HTTPS request to api.github.com for the
  public latest-release record, with a 5 second limit and a 64 KiB size cap, and reads only the
  version number from it. The request carries a fixed name (`OdyTTY-update-check`)
  and no OdyTTY version, system, session, or user or device identifier supplied
  by OdyTTY; no cookies are stored. GitHub sees the network address and the
  time; a proxy or network operator on the path can see the host. Proxies are read from
  `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` only. A failure is
  quiet and backs off (a day, then two, four, and seven days).
- **Check for updates.** Settings, Updates, **Check for updates** (also in
  About and the command palette as `Update: Check for updates`) makes one
  explicit request, works with automatic checks off, and never changes that
  setting. Manual checks have a 30-second cooldown. Its result is shown in plain
  words, including why nothing was checked.
- **The notice.** A newer stable release shows a one-row banner over the top
  row with **How to update**, **View release**, **Skip this version** and
  **Dismiss**. A narrow window drops Dismiss first and How to update last. The
  banner stays for 30 seconds, counted only while the window has focus. If you
  use none of its actions, it comes back, at most once a day, until you do, skip
  the version, turn checks off, or update. A version that v0.17.6 already
  announced is not announced again. How to update, View release and Skip this
  version are also in Settings, Updates (rows **Update step**,
  **View release** and **Skip this version**, the last two while the result
  remains current), and in the command palette. An automatic result is never shown
  for a skipped version or while checks are off. A manual result
  is shown even when automatic checks are off, until a later revocation or skip.
  If a skip cannot be saved, the result stays available and a notice says to
  try again.
- **How to update.** Shows the steps for this copy, a button that copies the
  command, and a button that opens the [install guide](install.md#update-notifications).
  OdyTTY never runs the command. It knows the steps for the AppImage, Scoop, and
  the Homebrew cask and formula, and for the project's own `.deb`, `.rpm` and AUR
  packages, which install a small file, `/usr/share/odytty/install-method`, that
  says which one they are. Any other copy, including a package from v0.17.6 or
  earlier or one built from your own recipe, is told to update the way it was
  installed. The Update step row in Settings shows the same text.
  Package sources can lag a release by a short time.
- **Turning it off.** Switching the setting off stops new requests at once,
  discards a result that was still arriving, and removes the banner. The
  stored result is then cleared in the background, so turning checks back on or
  restarting does not bring an old result back; the next check finds it afresh.
  The attempt and failure schedule is kept, so turning the setting off and on
  is not a way around the check interval.
- **State.** A small file in the state directory (`update-state`, owner-private
  on Unix) holds the once-only question marker, the skipped, announced
  and settled versions, the schedule, and the last result. It never holds the setting.

See [Privacy And Data Posture](../SPEC.md#privacy-and-data-posture) and the
[threat model](threat-model.md#b26---optional-update-check).
