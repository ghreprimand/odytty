# OdyTTY Graphics Protocol Support

OdyTTY renders inline images through three protocols: the **Kitty graphics
protocol** (APC-based), **Sixel** (DCS-based), and **iTerm2 inline images**
(`OSC 1337 ; File=`). All three land on the same
shared GPU image layer, so images compose with terminal text using z-order:
cell backgrounds → negative-z images → glyphs → non-negative-z images. The
default `z=0` therefore places an image above text.

**One row rule for all three protocols.** A placement's row extent is bounded
by the rows from its anchor row to the bottom of the screen, whichever protocol
placed it, and placing an image never scrolls the screen to make room. An image
taller than the rows left below the cursor is therefore stored with the smaller
extent: the part below the screen edge is cropped, not scaled, and it does not
scroll into view later. After the image, Sixel and iTerm2 move the cursor to
column 0 of the row below it (the last row when the image reaches the bottom),
and Kitty leaves it on the image's last row. Columns follow the same bound from
the anchor column.

## Contents

- [Kitty graphics protocol](#kitty-graphics-protocol)
- [Security posture for file-based transports](#security-posture-for-file-based-transports)
- [Sixel](#sixel)
- [iTerm2 inline images](#iterm2-inline-images)
- [Protocol availability](#protocol-availability)
- [In-app image viewer (lightbox)](#in-app-image-viewer-lightbox)
- [Try it](#try-it)
- [Color emoji segment](#color-emoji-segment)

---

## Kitty graphics protocol

### Supported actions and formats

| `a=` | Meaning | Status |
|------|---------|--------|
| `t`  | Transmit - store image without displaying it | ✅ supported |
| `T`  | Transmit and display - store and place at cursor | ✅ supported |
| `p`  | Display a previously transmitted image (by `i=`) without re-sending pixels | ✅ supported |
| `d`  | Delete placements (see delete specifiers below) | ✅ supported |
| `q`  | Query - validate control data and payload, no storage; the payload is read through its `t=` medium under the same named-transport gate as a transmission, so a `t=t` query also deletes its temporary file | ✅ supported |
| `f`  | Animation - transmit frame data for an existing image | ✅ supported |
| `a`  | Animation - control playback (state, current frame, gap, loops) | ✅ supported |
| `c`  | Animation - compose a rectangle of one frame onto another | ✅ supported |

The `U=1` key on `a=T` / `a=p` creates a *virtual placement* for Unicode
placeholder display instead of placing at the cursor; see the placeholder
section below.

A key this terminal reads whose value does not parse as that key's type (such
as `a=TT`, `t=dd`, `o=zz`, `w=x`, or a number past its range) refuses the whole
command without a response, instead of treating the key as absent. Keys
OdyTTY does not read are ignored.

| `f=` | Format | Status |
|------|--------|--------|
| `32` | Raw RGBA (4 bytes/pixel, base64-encoded) | ✅ supported |
| `24` | Raw RGB (3 bytes/pixel, expanded to RGBA internally; the expanded size must fit the decoded-image budget) | ✅ supported |
| `100` | PNG still image - grayscale, grayscale+alpha, RGB, and RGBA color types; 16-bit samples normalized to 8-bit | ✅ supported |

Any format may additionally be zlib-compressed with `o=z` - see
[Payload compression](#payload-compression-oz).

**Indexed PNG** (palette color type) is accepted: the decoder normalizes
palette frames to 8-bit RGB/RGBA before they reach the image store, so an
indexed PNG transmits and displays like any other color type. **Multi-frame PNG
containers** (APNG) are not decoded: only the first frame of a PNG is read.
Animation is driven by the protocol's frame commands (`a=f`), not by animated
container formats.

### Transports

| `t=` | Transport | Status |
|------|-----------|--------|
| `d` (default) | Direct - payload is base64-encoded pixel data in the APC itself | ✅ supported |
| `f` | File - payload is a base64-encoded filesystem path | ✅ with security restrictions |
| `t` | Temp file - like `f`, deleted after read | ✅ with security restrictions |
| `s` | POSIX shared memory - payload is a base64-encoded segment name | ✅ on Unix; rejected as unsupported on Windows |

Base64 payloads accept padded and unpadded canonical tails. A lone trailing
sextet, nonzero unused tail bits, and mismatched padding are rejected. The
initial allocation and each decoded-byte append are bounded by the transport's
decoded limit, including the 4,096-byte path and shared-memory name limit.
The same decoder validates iTerm2 image payloads and OSC 52 clipboard text.
These rules apply on Linux Wayland, Linux X11, macOS, and Windows.

Named transports (`t=f`, `t=t`, `t=s`) honour only whole-object reads. An `O=`
offset must be absent or `0`, and an `S=` size must be absent, `0`, or the
object's exact size. For `t=s` the size may also be the exact length an
uncompressed raw payload is read at, and on macOS the payload length whose
page round-up is the segment size. Any other offset or size, or a value that
does not parse, is refused with `EINVAL:unsupported-range` and no image, rather
than displaying the whole object as if the range had been read. A refused
`t=f` file is untouched, an admitted `t=t` temp file is still deleted after its
read exactly as an accepted one is, and a refused `t=s` segment is not read and
keeps its name. Direct (`t=d`) transmissions ignore both keys, as before. On
Windows `t=f` and `t=t` follow the same rule and `t=s` stays unsupported
whatever keys it carries.

### Chunked transfer

Large payloads can be split across multiple APC commands using `m=1` (more
chunks follow) and `m=0` (final chunk). OdyTTY accumulates chunks under a
96 MiB encoded-payload cap. If the cap is exceeded the transmission is
rejected with an explicit error response; incomplete state is cleared. A
command that does not continue the transfer (a different action, or anything
but `a=f` during a frame transfer) abandons it and runs on its own, answering
at its own `q=` level rather than the abandoned transfer's.

### Image ids, placement ids, and display geometry

- **`s=`/`v=`** - source pixel width / height. Both are required for raw
  `f=24` and `f=32` payloads; omitting either returns `missing-dimensions`.
  They are optional for PNG, where a supplied mismatch is rejected.
- **`i=`** - image id assigned by the application. If omitted, one is
  auto-assigned. Transmitting again under an id that is already stored
  replaces that image: the old pixels and all of its placements, including
  Unicode placeholder (virtual) placements, are deleted, and the new image is
  not shown until a placement is created for it (`a=T`, `a=p`, or `U=1`). The
  replaced bytes leave the quota before the new image is counted, so a
  replacement never evicts an unrelated image to make room. A retransmission
  that fails validation leaves the old image and its placements in place. An
  image transmitted with only an `I=` number never replaces another, and `a=q`
  never stores or replaces anything.
- **`p=`** - placement id. A single image may have several named placements at
  once; re-using the same `(i=, p=)` in the active screen buffer replaces the
  previous placement rather than adding a second one. Placements without a `p=`
  always accumulate. Tracked in `a=T`/`a=p`, honored by `a=d` per-id deletes,
  and echoed in responses.
- **`c=`/`r=`** - display width in columns / height in rows (cell-box scaling).
  If omitted, cell extents are derived from the visible image region (the
  source crop when set, otherwise the full image) and the current cell size.
- **`x=`/`y=`/`w=`/`h=`** - source-rectangle crop, in pixels, into the
  transmitted image (left, top, width, height). A zero or omitted width/height
  means "use the rest of the image" past `x=`/`y=`. On a placement command these are pixel
  coordinates; on a delete command (`d=p`/`d=P`) `x=`/`y=` are instead cell
  coordinates.
- **`X=`/`Y=`** - pixel offset of the image within its anchor cell.
- **`z=`** - placement z-index (signed). Negative-z placements render beneath
  the text layer; zero/positive-z placements render above it. The full render
  order is: background cell colors → negative-z images → glyphs → non-negative-z
  images. Placements with equal z-index keep transmission order.
- **`C=`** - cursor movement policy after `a=T`/`a=p`. Default (`C=0` or
  absent): the cursor moves right by the placement's columns and down by its
  rows less one, so it sits just after the image on the image's last row. As
  in kitty, a column at or past the right edge wraps to column 0 of the next
  row, an overshoot past the bottom margin scrolls the region by that many
  lines, and the cursor is then clamped to the screen (to the margins when
  origin mode is set and the image ended inside them). `C=1` leaves the cursor
  where it was. Virtual (`U=1`) and relative (`P=`) placements never move the
  cursor. Because the image extent is clamped to the screen when it is placed,
  an image taller than the rows left below the cursor ends on the bottom row
  and does not scroll the screen to make room.

### Quiet modes

| `q=` | Behavior |
|------|----------|
| `0` or absent | Send `OK` or error response for every command |
| `1` | Suppress `OK` responses; error responses are still sent |
| `2` | Suppress all responses (both `OK` and errors) |

An error response names the command it answers, like an `OK` response: it
carries the `i=`, `I=` and `p=` keys the command sent (for example
`ESC _ G i=31,p=4;EINVAL:... ESC \`), so a client with several commands in
flight can match it. A continuation chunk of a chunked transfer carries none of
those keys, so its error carries the ones from the transfer's first chunk. A
command that named none gets the bare `ESC _ G ; ... ESC \` form.

### Delete specifiers (`a=d`)

| `d=` | What is deleted | Uppercase (`D=`) variant |
|------|-----------------|--------------------------|
| `a`  | Placements in the active screen buffer that reach the screen; placements wholly in scrollback stay | `A` also frees data |
| `i`  | Placements for image `i=` (optionally filtered by `p=`) | `I` also frees data |
| `n`  | Placements for the newest image with number `I=` (optionally filtered by `p=`) | `N` also frees data |
| `c`  | Placements intersecting the current cursor cell | `C` also frees data |
| `p`  | Placements intersecting cell `x=`,`y=` (defaults to cursor) | `P` also frees data |

Lowercase specifiers delete placements only. Uppercase specifiers also free
the stored data of the images whose placements they removed, once no remaining
placement (real or virtual) references them. Images that were transmitted for
later display, or are placed only elsewhere, are kept. `d=I` without `p=`
targets the image itself, so it frees image `i=` even when it has no
placements. `d=n`/`d=N` act on only the newest image carrying the number, never
on every image sharing it; after that image is freed, the next command with the
same number reaches the next newest. A number that matches no image deletes
nothing, as an unknown `i=` does, and a missing or zero `I=` is
`malformed-control`.

Specifiers outside this table - including `f`/`F` beyond the frame deletes
documented under [Animation](#animation), `q`/`Q`, `r`/`R`, `x`/`X`, `y`/`Y` and `z`/`Z` - are
rejected as unsupported. A delete that cannot be honoured exactly is refused
rather than approximated: deleting the wrong image is worse than deleting none.

### Placements and screen operations

Placements move with the text around them. A full-screen scroll moves every
placement of the active screen, including those already in scrollback history,
and drops them once they age past the scrollback limit. A margin scroll that
does not feed scrollback moves only placements wholly inside the region and
removes one when any part leaves it; a placement crossing a margin is removed, and
placements wholly outside the region, such as a header or footer, stay where
they are. Top-anchored margin scrolls feeding scrollback move placements wholly
above or on the bottom margin, and those already in history, as whole
placements; a placement crossing the bottom margin is removed and a footer
wholly below it stays. Erase in display
removes placements that overlap the erased cells:
`ED 0` the cursor row from the cursor on plus every later row, `ED 1` every
earlier row plus the cursor row through the cursor. `ED 2` removes active
placements reaching the screen or below it and keeps those wholly in scrollback.
`ED 3` also removes active history placements. Neither mode removes placements
from the inactive screen or stored image data. A reset (`RIS`) removes placements
from both screens, including a saved primary screen, and keeps stored image data.

### Unicode placeholders (`U=1`)

Virtual placements are supported. `a=T,U=1` (or `a=p,U=1`) stores the image
and its cell-grid extent without drawing anything or moving the cursor; the
image then renders wherever the client prints the placeholder character
U+10EEEE carrying row/column combining diacritics. The image id comes from
the placeholder cell's foreground color (24-bit truecolor or 256-color
palette index, with an optional high byte in a third diacritic) and the
placement id from its underline color; omitted diacritics inherit
left-to-right per the protocol. Because position lives in the text itself,
placeholder images scroll, page into scrollback, and are erased or
overwritten exactly as text is - the placement mode TUI toolkits rely on.
Virtual placements require a nonzero `i=` id, are reachable by id-addressed
deletes (`d=i`/`d=I`) but not location-addressed ones, and count as
references for image garbage collection. Known deviation: tiles split the
image uniformly across the placeholder grid; Kitty letterboxes to preserve
aspect ratio.

Each run of placeholder cells becomes its own tile, so a screen of short runs
can produce up to one tile per visible cell. Consecutive tiles of the same
image at the same z-index are drawn as one GPU draw, so a full grid of runs
for one image costs one draw rather than one per run, with identical pixels.
Runs that alternate between different images still draw separately; their
number is bounded by the visible cells.

GPU textures for images follow the active tab's layout: the single-pane and
split views each keep their own texture cache, and switching between them
releases the other cache, including textures of panes that have since
closed. Images the new view shows are uploaded again: each switch re-uploads
the pixels of every image the entered view shows. The time that upload takes
has not been measured.

### Animation

Animated images are one image id with a list of frames. Frame 1 is the image
transmitted the ordinary way (`a=t`/`a=T`); further frames arrive as `a=f`
commands and are composed onto a background canvas - a previous frame named by
`c=`, or a solid color from `Y=` - either alpha-blended (the default) or copied
over (`X=1`). `r=` edits an existing frame instead of appending one. Frame data
rides every transport and format still images use, chunked transfer included.

`a=a` controls playback: `s=1` stops, `s=2` runs and waits at the last frame for
more frames, `s=3` runs and loops; `c=` makes a frame current; `r=` with `z=`
sets one frame's gap; `v=` sets the loop count (`v=1` is infinite). `a=c`
composes a rectangle from one frame onto another. `d=f` / `d=F` requires an
image address (`i=` or `I=`) and deletes the single frame named by `r=` (the root by default), with
the following frame promoted when the root is removed. If only the root
remains, lowercase is a no-op and uppercase removes the image and placements.

On these animation commands `c=` and `r=` are frame indices, so a value past
4294967295 is refused with a `malformed-control` error instead of being read as
an omitted key. On placements the same
keys stay bounded cell extents.

Gaps behave as the protocol specifies: `z=0` is ignored, a positive `z=` is the
delay in milliseconds before the next frame, and a negative `z=` marks a
*gapless* frame that is never displayed and exists only as base data for frames
composed from it. Playback clamps the effective gap to the 10ms..60s range, so a
1ms gap cannot pin the render loop at its frame ceiling. The root starts with a
zero gap and is skipped until a client assigns it a positive gap; later frames
default to 40ms when no usable gap is supplied. A `s=2` animation waits on its
last *displayable* frame: trailing gapless frames are never stepped onto, so
they are not shown while waiting for the frames they are the base of.

What animation costs and what it does not:

- **Frames share the image budget.** Frame pixels count against the same
  decoded-byte quota as still images (64 MiB by default) rather than a second
  one, and a per-image cap of 64 frames bounds the frame list. A frame that
  would exceed either is refused with `ENOSPC` - the image being animated is
  never evicted to make room for its own frames.
- **Idle cost is zero.** A session with no animated image schedules no timer and
  does no per-frame animation work; the checks are gated on the image store
  holding frames at all.
- **Only what you can see animates.** Playback advances animations referenced by
  a *visible* placement in every pane of the active split. An animation in a
  background tab, a pane hidden by zoom, or outside its viewport holds its frame
  until it becomes visible rather than burning frames off-screen.
- **Reduced motion does not stop animations.** The `reduced_motion` setting
  governs OdyTTY's own decorative motion (cursor easing, trails, fades). An
  animated image is program output, so suppressing it would corrupt what the
  program is displaying rather than calm the interface.
- **Images displayed through Unicode placeholders animate too**, since
  placeholder cells resolve into the same visible-placement list playback reads.

Two deviations from the reference terminal are worth stating. Frames are stored
fully rendered rather than as replayable operations, which trades memory for a
frame flip that is a byte copy. The specification's own description of `a=c` is
internally inconsistent: its frame-key table reverses the prose and example,
and one prose sentence reverses the rectangle offsets used by the example and
key table. OdyTTY follows the worked example for both mappings: `r=` and `X/Y`
name the source, while `c=` and `x/y` name the destination.

### Payload compression (`o=z`)

Payloads may be zlib-compressed (RFC 1950), signalled with `o=z`. Compression is
orthogonal to everything else about a transfer: it applies to any format
(`f=24`, `f=32`, `f=100`), to every transmission medium, to animation frame data
(`a=f`) and to validation-only queries (`a=q`). A chunked transfer is one
compressed stream spanning all of its chunks, decompressed after reassembly, not
one stream per chunk.

`o=z` is the only value the protocol defines and the only one accepted. An
unrecognised `o=` is **refused** (`EINVAL:unsupported-compression`) rather than
ignored, because ignoring it would hand a compressed byte stream to the pixel
decoder as though it were pixels.

Decompression is bounded before it allocates. The limit is the image store's
decoded-byte budget, applied to the output as it is produced rather than to any
size the payload declares about itself, and the buffer is clamped one byte past
that budget - producing that byte is proof the payload exceeds it, so a
compression bomb is refused having allocated the budget, never its full
expansion. A stream that does not reach a valid end-of-stream marker is refused
as well: truncated transfers and corrupt payloads produce
`EINVAL:compressed-payload` and no image, on the same principle as the rest of
the graphics stack - a partial image is worse than none.

### Image numbers (`I=`)

A client that shares the screen with other programs cannot know which image
*ids* are free. It can instead pick an image *number* with `I=`. Numbers are
deliberately not unique: transmitting with a number always creates a new image
rather than replacing an existing one, and the transmission, frame, and
display, delete, and animation commands that accept a number act on the
**newest** image carrying it, one image at a time.

A transmission that carries a number is answered with both the id the terminal
assigned and the number the client chose - `i=<id>,I=<number>` - which is how
the client learns an id it can use directly from then on. The assigned id is the
lowest positive id not already in use, so it never displaces an image the client
addressed by id itself.

Naming an image by both `i=` and `I=` in one command is an error
(`EINVAL:id-and-number`). The two are independent namespaces, so resolving the
conflict by precedence would act on an image the client did not name.

Accepted on: transmission commands, which is where a number is assigned;
display (`a=p`), where an optional `p=` replaces that image's placement with the
same id as it does for `i=`; the `d=n`/`d=N` deletes; and the animation commands
`a=f`, `a=a` and `a=c`. A display whose number matches no image fails with the
same `store-rejected` error as an unknown `i=` and places nothing.

**Platform surface.** Compression and image numbers are both transport- and
platform-independent: they are parser and image-store work with no filesystem,
process, or environment access, and Windows behaves identically to Unix. Neither
changes the transport table above - in particular the shared-memory transport
(`t=s`) remains unsupported on Windows exactly as before, whether or not the
payload it would have carried is compressed.

### What is not yet supported
- **Partial reads with `S=` and `O=`.** Reading part of a file or
  shared-memory segment is not implemented; a range that is not the whole
  object is refused (see [Transports](#transports)).
- **Relative placements (`P=`, `Q=`, `H=`, `V=`).** The parent keys are not
  honored: the image is placed at the cursor like any other placement, and the
  cursor does not move, as the protocol requires for a relative placement.

---

## Security posture for file-based transports

File and shared-memory transports read host filesystem state based on bytes
arriving over the PTY. When a session runs over SSH, those bytes originate from
a remote host. OdyTTY applies restrictions deliberately stricter than the
reference Kitty terminal to limit what terminal output can instruct the host to
read. Named transports are disabled by default. Set
`kitty_named_transports = on` or `ODYTTY_KITTY_NAMED_TRANSPORTS=on` only when
the entire PTY session, including plain SSH output, is trusted with this local
host-I/O authority. With the gate off, `t=f`, `t=t`, and `t=s` are rejected
before file or shared-memory I/O; direct and chunked-inline transfers remain
available.

### Path allowlist (`t=f`, `t=t`)

`t=f` and `t=t` paths must resolve inside an allowlisted canonical temp
directory: `/tmp`, `/dev/shm`, or the resolved value of `$TMPDIR` on any
platform, plus the system temporary directory (`std::env::temp_dir()`) on
Windows. Paths outside this set are rejected
before any file is opened. A Kitty reply contains status only, never the file
bytes. The restriction still prevents terminal output from using `t=f` as a
local readability and image-decodability oracle or rendering an allowed local
image without separate user action.

The reference Kitty terminal allows `t=f` from any path. OdyTTY intentionally
accepts only approved temporary roots so that untrusted terminal output cannot
probe arbitrary local files through this channel, a stricter posture than
Kitty's.

### Symlink rejection and directory binding

On Unix, files are opened with `O_NOFOLLOW`. A symlink inside `/tmp` pointing to
`/etc/shadow` or any other file is rejected at the kernel open call, before
any data is read. The directory is bound to the path that passed the
allowlist check: OdyTTY checks containment on the parent's canonical path, then
opens that directory by walking each of its components from `/` with
`O_NOFOLLOW`, and opens the file relative to the resulting handle. A link met
during that component walk refuses admission with `EPERM:path-not-allowed`. A
pathname change after the directory is bound cannot redirect the read: the
file is still opened in the directory that was admitted.

On Windows, the file is opened as the reparse point itself and a handle that
carries the reparse-point attribute is rejected, so a final-component link is
never followed. The opened handle's own final location, after any directory
junction or link on the way, must lie inside an allowlisted root before any
byte is read.

The reference Kitty terminal follows symlinks. OdyTTY rejects them.

### Regular-file validation (`t=f`, `t=t`)

On Unix, OdyTTY opens candidate files nonblocking and verifies the opened handle
is a regular file before reading. FIFOs, devices, directories, and other special
objects are rejected without reading bytes, so a PTY request cannot block on a
named pipe. Windows retains its regular-file transport behavior; POSIX shared
memory has no Windows surface.

### Delete-before-decode for temp files (`t=t`)

For `t=t`, the full path must contain the reference protocol's
`tty-graphics-protocol` marker. A marked temp file is deleted immediately after
its safe regular-file read, before image decode. Unmarked and rejected objects
are never deleted. Deletion targets only the file that was read: on Unix the
name is unlinked relative to the admitted directory handle, and only while it
still names the object that was read; on Windows the open handle itself is
marked for deletion. If the name was rebound to another object in between, that
object is kept and the transfer fails with `EPERM:object-changed`. POSIX has no
unlink by descriptor, so on Unix a process that can replace entries in the
admitted directory can still rebind the name between the identity check and the
unlink; the unlink then removes whatever entry was placed under the name. The
unlink stays relative to the admitted directory.

### Identity-checked `shm_unlink` (`t=s`, Unix)

POSIX shared memory objects are opened read-only and read within the size cap
before their names are unlinked. An invalid or unreadable object retains its
name. Before the unlink, the name is reopened and compared with the object that
was read (device, object number, owner, mode and size); a name rebound to a
different object is kept and the transfer fails with `EPERM:object-changed`.
Linux reports an object number for shared memory. Owner, mode and size alone
cannot prove identity, because a replacement can share them, so on a platform
that reports no object number for shared memory the name is never unlinked: the
read stands and the name is left for its creator to remove. The same
check-to-unlink window as for `t=t` remains where unlinking happens. Windows
keeps `t=s` unsupported.

An uncompressed raw RGB or RGBA payload (`f=24`, `f=32`) is read at its exact
pixel length, with the object's size only as an upper bound. A PNG or
compressed payload reads the whole object, which must fit the cap. This
matters on macOS, where the reported size includes the page padding (16 KiB
pages on Apple silicon). The segment's size is checked before and after its
bytes are copied, and a segment resized in between is refused, on Linux and
macOS alike. On macOS the
segment can only be mapped, so the copy runs in a short-lived child process
that is always reaped, including when a signal interrupts the wait.

### Size cap before decode

All three file transports enforce the ImageStore limit on the raw read before
any decode is attempted. A file claiming to decode into a large image is
rejected at the read stage; the decoder is never given a hostile payload.

---

## Sixel

OdyTTY decodes the Sixel DCS data language as defined by the DEC VT340 and
extended by xterm and foot, covering the full set of features listed below.

> **Note - Sixel autodetection.** OdyTTY's Primary Device Attributes reply is
> `CSI ? 62 ; 4 ; 6 ; 22 ; 28 c`, and the `4` is the Sixel attribute clients
> probe for, so applications that gate Sixel output on DA1 will emit it.
>
> XTSMGRAPHICS (`CSI ? Pi ; Pa ; Pv S`), the follow-up query for geometry and
> colour-register limits, is **not** implemented and is answered with silence,
> which clients treat as "use your own defaults". It is not treated as a scroll:
> that final byte is shared with SU, and a graphics query must never alter the
> screen it is asking about.
>
> The raster `"Pan;Pad`-form aspect/grid parameters (DEC `P1`/`P3`) are parsed
> but not honored.

### Supported features

| Feature | Status |
|---------|--------|
| Raster attribute header (`"Pan;Pad;Ph;Pv`) | ✅ |
| Color introducer - RGB (`#Pc;2;Px;Py;Pz`) | ✅ |
| Color introducer - HLS (`#Pc;1;Px;Py;Pz`) | ✅ |
| Repeat introducer (`!count byte`) | ✅ |
| Graphics carriage return (`$`) | ✅ |
| Graphics new band (`-`) | ✅ |
| Sixel data bytes (`0x3F`–`0x7E`, 6 vertical pixels per byte) | ✅ |
| VT340 16-color default palette | ✅ |
| Transparent background mode (`P2=1`) | ✅ |

Hard caps: maximum image size is 10,000 × 10,000 pixels and 16,777,216 total
pixels (64 MiB of RGBA, the image store's decoded bound). Malformed or truncated input never panics - unknown
bytes are skipped and partial images are returned for whatever was decoded
before a truncation.

**Memory behavior.** Sixel decoding allocates lazily and stays bounded:

- Raster attribute declarations (`"Pan;Pad;Ph;Pv`) currently clamp each declared
  axis to 10,000 before checking the total pixel cap. An oversized single-axis
  declaration can therefore be accepted with a smaller extent. Declarations do
  not allocate the canvas; the pixel buffer fills lazily as sixel data is painted.
- A header-only stream returns an `Empty` result with zero pixel allocation.
- Row stride grows geometrically (amortized `O(area)`), so wide images decoded
  column-by-column do not incur `O(N²)` buffer re-layouts.
- The pixel and axis caps listed above are unchanged by these optimizations.

### DECSDM (private mode 80)

DECSDM controls cursor behavior after a Sixel image is displayed.

- **DECSDM reset - default (`CSI ? 80 l`)**: after a Sixel image the cursor
  moves to the row below the image at column 0. This is the behavior most
  modern applications and terminals expect.
- **DECSDM set (`CSI ? 80 h`)**: the cursor stays at its position when the
  image is rendered - the image anchors at the cursor and the cursor does not
  advance.

DECSDM resets to off on `RIS` and `DECSTR` along with all other resettable
terminal modes.

A Sixel stream that fails to decode, or whose image the store refuses, places
nothing and leaves the cursor exactly as it was, including a pending wrap at
the right edge, so the next printed character lands where it would have
without the stream.

---

## iTerm2 inline images

The iTerm2 inline-image extension transmits a whole image *file* - PNG, JPEG,
or WebP - as base64 inside an OSC 1337 payload:

```text
OSC 1337 ; File = inline=1 ; width=40 ; preserveAspectRatio=1 : <base64> ST
```

Unlike Kitty (raw pixels or PNG over APC) and Sixel (a pixel data language),
this protocol hands the terminal a container file and lets it decode. OdyTTY
content-sniffs the container rather than trusting any declared type.

### Supported arguments

| Argument | Status | Notes |
|----------|--------|-------|
| `inline=1` | ✅ supported | Required. Without it nothing is displayed. |
| `inline=0` | ❌ never honored | A download request; see below. |
| `size=N` | ✅ supported | Declared file length, cross-checked against the decoded payload. A mismatch beyond a 3-byte slack rejects the command. |
| `width=` / `height=` | ✅ supported | Accepts `auto`, `N` (cells), `Npx` (pixels), and `N%` (percent of the screen). |
| `preserveAspectRatio=` | ✅ supported | Defaults to `1`. With `1`, one specified axis derives the other and two specified axes define a box the image is fitted inside. With `0` the values are used as given and the image stretches. |
| `name=` | ⚠️ parsed, not shown | Validated and ignored: OdyTTY has no downloads UI to display it in. |
| unknown arguments | ⚠️ ignored | Future iTerm2 keys degrade to "ignored", never to "image rejected". |

Supported containers are exactly PNG, JPEG, and WebP - the formats the build
enables in the `image` crate. Animated containers are decoded as one still
frame; Kitty protocol frame commands are a separate animation path. A container
OdyTTY cannot decode is rejected and nothing is drawn.

### Size ceiling

The payload rides inside the OSC accumulator, which is bounded at 128 KiB for
any single OSC. The practical ceiling is therefore roughly **96 KiB of encoded
file bytes** per image (128 KiB of base64 text, minus the argument text).

A command that reaches the accumulator cap is **rejected whole**: the
accumulator drops over-cap bytes, so what would arrive is a truncated file, and
decoding a half-transferred image is worse than drawing nothing. This matches
the APC rule the Kitty path follows. For larger images use the Kitty protocol,
whose APC buffer is 1 MiB and which supports chunked transmission.

### Cursor semantics

The image anchors at the cursor, and the cursor then moves to column 0 of the
row below the image - the same rule as Sixel under DECSDM reset, and what
iTerm2 itself does. There is no "stay put" variant in this protocol (Kitty's
`C=1` has no iTerm2 spelling). The extent is clamped to the screen: columns to
what remains right of the cursor, rows to what remains below it.

### What is not supported

- **`inline=0` downloads.** OdyTTY never writes a file to disk on behalf of a
  terminal escape sequence. A non-inline `File=` command is parsed and dropped:
  no file is created, nothing is displayed.
- **`MultipartFile=` / `FilePart=` / `FileEnd=`** (the chunked download form)
  are unhandled and consumed without state, so an emitter using them produces
  no output rather than a partial image.
- **Non-image `File=` payloads** (the extension also carries arbitrary file
  downloads) are rejected by the container decode.

---

## Protocol availability

Sixel, iTerm2 inline images, and Kitty direct/chunked-inline graphics are
always active. Kitty named
file, temporary-file, and POSIX shared-memory transports are off by default and
share the reloadable `kitty_named_transports` policy gate described above.

---

## In-app image viewer (lightbox)

Separately from the escape-sequence protocols above, OdyTTY can open a resolved
image path directly from terminal output in an in-terminal lightbox overlay. It
is available when the `interactive_paths` master gate is on. The
`interactive_paths_image_inline` sub-setting, which defaults on, controls only
the modifier-click shortcut; the right-click **Open in OdyTTY** entry remains
available while the master gate is on.

- **Open it** by Ctrl+clicking a detected `png` / `jpg` / `jpeg` / `webp` path
  on Linux/Windows, Cmd+clicking on macOS, or choosing **Open in OdyTTY** from
  the right-click menu.
- The file is decoded with the `image` crate and presented as a centered,
  scrim-dimmed overlay composited on top of the terminal.
- The overlay never upscales beyond the source pixels; dismiss it with `Esc` or
  by clicking outside the image.

This viewer is a distinct surface from the Kitty/Sixel inline placements: it is
driven by the path-interaction layer, not by bytes on the PTY. See
[keybindings.md](keybindings.md) for the platform-specific click chord and
[runtime-knobs.md](runtime-knobs.md) for the `interactive_paths` settings.

---

## Try it

### Kitty protocol

If you have Kitty installed, its `icat` kitten uses the Kitty graphics
protocol over the direct (`t=d`) transport:

```sh
kitty +kitten icat /path/to/image.png
```

`icat` sends PNG payloads (`f=100`) with `a=T` for transmit-and-display.
OdyTTY handles direct RGB, RGBA, and PNG transmission including chunked
transfers.

### iTerm2 inline images

iTerm2's `imgcat` script emits the `File=` form and works unchanged, as does
any tool that writes the sequence directly. From a shell:

```sh
printf '\033]1337;File=inline=1;width=40:%s\a' "$(base64 -w0 /path/to/image.png)"
```

Keep the encoded payload under ~96 KiB (see the size ceiling above); larger
images should go through the Kitty protocol instead.

### Sixel

`img2sixel` from the `libsixel` package renders images as Sixel DCS streams:

```sh
img2sixel /path/to/image.png
```

Install `libsixel` from your package manager:

```sh
# Debian / Ubuntu
apt install libsixel-bin

# Arch Linux
pacman -S libsixel
```

For a quick terminal test:

```sh
img2sixel --width=200 /path/to/image.png
```

---

## Color emoji segment

The native renderer owns a dedicated draw segment for premultiplied-RGBA color
glyphs, sitting between the coverage-text/decorations segment and the above-image
layer.

### Live pipeline

**Presentation policy.** For each terminal cell, `src/emoji/render.rs` decides
whether a grapheme should render as a color glyph or fall through to the
monochrome coverage path:

- **VS15 (`U+FE0E`)** anywhere in the grapheme → text presentation forced.
- **VS16 (`U+FE0F`)** anywhere in the grapheme → color presentation forced.
- No variation selector → color if the codepoint has the Unicode
  `Emoji_Presentation` default. That set is the two contiguous pictographic
  ranges `U+1F000`–`U+1FAFF` and `U+1FC00`–`U+1FFFD`, plus a curated list of
  individual emoji-default codepoints and small sub-ranges scattered through the
  `U+231A`–`U+2B55` symbol area (for example `U+231A`–`U+231B`,
  `U+2614`–`U+2615`, `U+2705`, `U+2728`, `U+2B1B`–`U+2B1C`, `U+2B50`). The whole
  `U+2600`–`U+26FF` / `U+2700`–`U+27BF` blocks are deliberately **not** treated
  as color-default - text-default symbols in those blocks (and the playback
  triangles `U+23F4`–`U+23F7`) fall through to the monochrome coverage path.
  Anything not in this set is text otherwise.

**Shaping.** Eligible graphemes are shaped with `swash` using Script=Common,
Direction=LTR, and the cell height as the pixel size. The shaper must produce
exactly one glyph id; if it produces zero (missing glyph) or more than one
(ligature sequence not yet handled), the cell falls back to the monochrome
coverage path without error.

**Rasterization.** The renderer prefers
`Source::ColorBitmap(StrikeWith::BestFit)`, then
`Source::ColorOutline(0)` for static COLR/CPAL v0 layers, then evaluates a
COLR v1 Paint graph through Fontations, and last draws an SVG-in-OpenType
document:

- The strike selection covers both CBDT/CBLC strikes (Noto Color Emoji on Linux)
  and sbix strikes (Apple Color Emoji on macOS).
- The color-outline source composites COLR v0 layers with CPAL palette zero,
  including compatible Segoe UI Emoji glyphs on Windows.
- The v1 evaluator supports solid fills, linear/radial/sweep gradients,
  transforms, clipping, nested color glyphs, and every standard composite
  mode. It writes premultiplied RGBA directly at the atlas-slot dimensions and
  engages only when the bitmap and v0 paths have no result. Fontations bounds
  nesting depth and active-path cycles; total work is bounded before
  traversal starts by costing the Paint graph once per distinct paint, so a
  glyph whose shared subgraphs, repeated glyph clips, or layers would exceed
  65,536 paint visits, 2^30 raster pixel passes, or 256 MiB of live buffers
  at its slot size falls back to monochrome. Measured against the 4,141
  glyphs of the COLR v1 Noto Color Emoji subsets served by Google Fonts, none
  is refused at slot sizes up to 200 by 200 pixels; 2 are refused at 300 by
  300 and 18 at 512 by 512.
- An `SVG ` table document is drawn only when no bitmap, v0, or v1 source covers
  the glyph. Its size, node, nesting, expansion, and raster-work limits are
  listed in [features.md](features.md); a refused document falls back to
  monochrome.
- The returned image must have `Content::Color`; a monochrome strike causes the
  cell to fall back silently.
- The rendered image is scaled and centered into the atlas slot using
  nearest-neighbour resampling (aspect-ratio preserving, letterboxed). Bitmap
  straight alpha is converted to premultiplied RGBA; swash's composited COLR
  pixels are already premultiplied and are preserved.

**Atlas.** `ColorGlyphAtlas` (`src/emoji/color_atlas.rs`) is a grow-only
`Rgba8Unorm` atlas keyed by `(font identity, glyph-or-cluster id, physical px
size, scale, width_cells)`, not by Unicode scalar, so ZWJ sequences, flags, keycap
sequences, and variation-selector variants are each cached by their shaped glyph
identity regardless of their codepoint count.

**Wide glyphs.** If the cell to the right carries a wide-continuation marker,
the lead cell's slot spans two cell widths. The continuation cell emits no
geometry; the atlas UV covers the full two-cell-wide bitmap in one quad.

**Monochrome suppression.** When a cell has a live color glyph run, the
monochrome coverage foreground quad is suppressed (`src/grid.rs`:
`build_cell_vertices_with_color_glyph_runs_into`). Backgrounds, decorations
(underline, strikethrough), and selection/search highlights are still emitted
so SGR styling layers correctly around the color bitmap without tinting it.

**Degradation.** If no supported color-emoji font is installed (Noto Color
Emoji, Apple Color Emoji, stock Windows Segoe UI Emoji, or another parseable
COLR/CPAL face, or a face whose only color data is SVG-in-OT),
`EmojiRasterizer::discover()` returns a rasterizer with no font rather than
failing. An SVG-in-OT document that exceeds a limit or draws nothing takes the
monochrome coverage path. Emoji cells remain readable. See
[accessibility.md](accessibility.md) for the related readability controls and
limits.
