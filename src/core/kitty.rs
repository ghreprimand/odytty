// SPDX-License-Identifier: GPL-3.0-only
//! Kitty graphics protocol: APC image transmit/display/delete/query.
//!
//! Supports direct raw RGB/RGBA (`f=24`/`f=32`), PNG (`f=100`), and
//! file-based transports (`t=f`, `t=t`, `t=s`) with security hardening.
//! PNG decode uses the `png` crate's still-image path: grayscale,
//! grayscale+alpha, RGB, RGBA, and indexed images are normalized to 8-bit RGBA;
//! 16-bit samples are stripped to 8-bit.
//!
//! File transports are security-restricted - see `kitty_transport` module docs.
//!
//! Payloads may be zlib-compressed (`o=z`); decompression is bounded before it
//! allocates, so a compression bomb is refused rather than honored. See
//! [`decompress_payload`].
//!
//! Images may be addressed by client-chosen *image number* (`I=`) as well as by
//! terminal-scoped *image id* (`i=`). Numbers are not unique: a transmission
//! carrying a number always creates a new image, and later transmission,
//! frame, and animation commands that address by number act on the newest
//! image holding it. Display (`a=p`) and placement deletes still need `i=`.
//!
//! Platform surface: compression and image-number addressing are both parser
//! and image-store work with no filesystem, process, or environment access, so
//! Windows behaves identically to Unix. Neither affects the transport table  -
//! the shared-memory transport (`t=s`) stays Unix-only, compressed or not.

use crate::graphics::{GraphicsProtocol, ImageScene, PlacementRequest};

use super::kitty_animation;
use super::kitty_transport;
use super::types::CellMetrics;
use std::io::Cursor;

const MAX_PENDING_ENCODED_BYTES: usize = 96 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub(super) struct KittyState {
    pending: Option<PendingTransmission>,
}

#[derive(Debug, Clone)]
struct PendingTransmission {
    control: ControlData,
    encoded_payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct KittyOutcome {
    pub dirty: bool,
    /// Cursor advance target `(row, column)` after a placement, before the
    /// screen wraps, scrolls, and clamps it.
    pub cursor: Option<(usize, usize)>,
    pub response: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ControlData {
    pub(super) action: Option<char>,
    pub(super) format: Option<u32>,
    pub(super) transmission: Option<char>,
    pub(super) more_chunks: bool,
    pub(super) image_id: Option<u32>,
    /// Image number (`I=`): a client-chosen handle for programs that share a
    /// screen with other programs and therefore cannot know which image *ids*
    /// are free. Numbers are deliberately not unique - transmitting with a
    /// number always creates a new image - so every command that addresses by
    /// number resolves to the newest image carrying it. Zero means "absent",
    /// exactly as it does for `image_id`.
    pub(super) image_number: Option<u32>,
    pub(super) placement_id: Option<u32>,
    /// Named-object read offset (`O=`) and size (`S=`). The outer `Option`
    /// records whether the key was sent and the inner one whether its value
    /// parsed. Only a whole-object read is honoured; see [`check_whole_read`].
    /// Direct transmissions ignore both keys, as before.
    pub(super) data_offset: Option<Option<u64>>,
    pub(super) data_size: Option<Option<u64>>,
    /// Payload compression (`o=`). The protocol defines exactly one value,
    /// `z` (RFC 1950 zlib). Any other value is refused rather than ignored: a
    /// payload compressed with a scheme this terminal cannot read would
    /// otherwise be handed to the pixel/PNG decoder as if it were plain data.
    pub(super) compression: Option<char>,
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    pub(super) display_columns: Option<usize>,
    pub(super) display_rows: Option<usize>,
    /// Cursor movement policy (`C=`). Absent or `0` leaves the cursor after the
    /// placed image; `1` leaves it where it was.
    pub(super) cursor_movement: Option<u32>,
    /// Parent image id of a relative placement (`P=`). Relative placement is
    /// not implemented (the image is placed at the cursor); the key is read
    /// only because the protocol forbids a relative placement from moving the
    /// cursor.
    pub(super) parent_image: Option<u32>,
    pub(super) quiet: Option<u32>,
    /// Delete specifier (`d=`): a/A/i/I/c/C/p/P
    pub(super) delete_specifier: Option<char>,
    /// `x=` value. Kitty overloads this key by action: on a delete command
    /// (`a=d`, `d=p/P`) it is the target cell **column**; on a placement
    /// command (`a=p/T`) it is the source-rectangle left edge in **pixels**.
    /// Stored raw and interpreted at the use site.
    pub(super) x: Option<u32>,
    /// `y=` value. Like `x=`: cell **row** for deletes, source-rect top edge in
    /// **pixels** for placements.
    pub(super) y: Option<u32>,
    /// Source-rectangle width in pixels (`w=`), placement crop.
    pub(super) source_w: Option<u32>,
    /// Source-rectangle height in pixels (`h=`), placement crop.
    pub(super) source_h: Option<u32>,
    /// Pixel offset of the image within the anchor cell, x axis (`X=`).
    pub(super) offset_x: Option<i32>,
    /// Pixel offset of the image within the anchor cell, y axis (`Y=`).
    pub(super) offset_y: Option<i32>,
    /// Placement z-index (`z=`), signed; negative renders under text.
    pub(super) z_index: Option<i32>,
    /// Raw `c=` value read as a 1-based frame number. Animation commands
    /// overload `c`: on `a=f` it names the frame used as base data, on `a=a` the
    /// frame to make current, and on `a=c` the destination frame. Kept beside
    /// `display_columns` (the placement reading of the same key) so neither
    /// interpretation has to guess which command it is serving; the use site
    /// picks the field that matches its action.
    pub(super) frame_base: Option<u32>,
    /// Raw `r=` value read as a 1-based frame number: the frame being edited
    /// (`a=f`), the frame whose gap is being set (`a=a`), or the source frame
    /// (`a=c`). The placement reading of `r` stays in `display_rows`.
    pub(super) frame_target: Option<u32>,
    /// Raw `X=` value. Placements read this key as a signed pixel offset
    /// (`offset_x`); animation commands read it unsigned, as a composition mode
    /// (`a=f`) or a source-rectangle left edge (`a=c`).
    pub(super) upper_x: Option<u32>,
    /// Raw `Y=` value. Placements read this key as a signed pixel offset
    /// (`offset_y`); animation commands read it unsigned, as a 32-bit RGBA
    /// canvas background color (`a=f`) or a source-rectangle top edge (`a=c`).
    /// The unsigned reading matters: an opaque background such as `Y=4278190335`
    /// does not fit an `i32`.
    pub(super) upper_y: Option<u32>,
    /// Unicode-placeholder flag (`U=`). `U=1` makes the placement *virtual*:
    /// nothing is drawn at the cursor, and the image is instead displayed
    /// wherever the client prints U+10EEEE placeholder cells naming it.
    pub(super) unicode_placeholder: Option<u32>,
}

impl ControlData {
    fn response_prefix(&self) -> String {
        self.response_prefix_for(self.image_id)
    }

    /// Response prefix with an explicit image id, used by the transmit path
    /// when the client addressed the image only by number (`I=`) and the
    /// terminal allocated the id itself. The protocol's worked example is
    /// `i=99,I=13`, so the id comes first and the number is echoed back
    /// unchanged - that echo is what lets a client correlate the assigned id
    /// with the number it chose.
    fn response_prefix_for(&self, image_id: Option<u32>) -> String {
        let mut parts = Vec::new();
        if let Some(id) = image_id {
            parts.push(format!("i={id}"));
        }
        if let Some(number) = self.image_number {
            parts.push(format!("I={number}"));
        }
        if let Some(id) = self.placement_id {
            parts.push(format!("p={id}"));
        }
        parts.join(",")
    }

    /// The image id (`i=`) treated as present only when non-zero. The protocol
    /// reserves zero as "no id", so a literal `i=0` must never resolve.
    pub(super) fn addressed_image_id(&self) -> Option<u32> {
        self.image_id.filter(|id| *id != 0)
    }

    /// The image number (`I=`) treated as present only when non-zero, mirroring
    /// [`ControlData::addressed_image_id`].
    pub(super) fn addressed_image_number(&self) -> Option<u32> {
        self.image_number.filter(|number| *number != 0)
    }

    /// Per the kitty graphics spec, `q=1` suppresses SUCCESS (OK)
    /// responses and `q=2` suppresses both success and error responses. This
    /// method gates only OK responses, so any explicit quiet level (>= 1)
    /// suppresses; the error path checks `quiet >= 2` separately (C19).
    fn suppress_response(&self) -> bool {
        self.quiet.is_some_and(|quiet| quiet >= 1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum KittyError {
    NotKitty,
    MalformedControl,
    UnsupportedAction,
    UnsupportedFormat,
    UnsupportedPngColor,
    UnsupportedTransmission,
    /// `o=` names a compression scheme this terminal does not implement. Only
    /// `o=z` (RFC 1950 zlib) is defined by the protocol.
    UnsupportedCompression,
    /// A compressed payload did not decompress, or expanded past the store's
    /// decoded-byte budget. Both are refusals, never partial renders.
    CompressedPayloadRejected,
    /// A command named an image by both id (`i=`) and number (`I=`). The
    /// protocol requires this be rejected rather than resolved by precedence.
    IdAndNumber,
    MissingDimensions,
    DimensionMismatch,
    InvalidPayload,
    PayloadTooLarge,
    StoreRejected,
    /// `O=`/`S=` asked a named transport for anything other than the whole
    /// object. Partial reads are not implemented, so the command is refused
    /// rather than shown with the whole object's content.
    UnsupportedRange,
    /// The image or frame an animation command addresses does not exist.
    FrameNotFound,
    /// A frame rectangle falls outside the image canvas, or the payload length
    /// does not match the declared rectangle.
    FrameOutOfBounds,
    /// A composition names one frame as both source and destination with
    /// overlapping rectangles, which the protocol requires be rejected.
    FrameOverlap,
    /// The per-image frame cap is reached.
    FrameLimit,
    /// The frame does not fit the image store's decoded-byte budget.
    FrameQuota,
    TransportFailed(&'static str),
}

impl KittyError {
    fn message(&self) -> &'static str {
        match self {
            KittyError::NotKitty => "not-kitty",
            KittyError::MalformedControl => "malformed-control",
            KittyError::UnsupportedAction => "unsupported-action",
            KittyError::UnsupportedFormat => "unsupported-format",
            KittyError::UnsupportedPngColor => "unsupported-png-color",
            KittyError::UnsupportedTransmission => "unsupported-transmission",
            KittyError::UnsupportedCompression => "EINVAL:unsupported-compression",
            KittyError::CompressedPayloadRejected => "EINVAL:compressed-payload",
            KittyError::IdAndNumber => "EINVAL:id-and-number",
            KittyError::UnsupportedRange => "EINVAL:unsupported-range",
            KittyError::MissingDimensions => "missing-dimensions",
            KittyError::DimensionMismatch => "dimension-mismatch",
            KittyError::InvalidPayload => "invalid-payload",
            KittyError::PayloadTooLarge => "payload-too-large",
            KittyError::StoreRejected => "store-rejected",
            KittyError::FrameNotFound => "ENOENT:frame-not-found",
            KittyError::FrameOutOfBounds => "EINVAL:frame-bounds",
            KittyError::FrameOverlap => "EINVAL:frame-overlap",
            KittyError::FrameLimit => "ENOSPC:frame-limit",
            KittyError::FrameQuota => "ENOSPC:frame-quota",
            KittyError::TransportFailed(msg) => msg,
        }
    }
}

/// Handle one APC payload as delivered by OdyParser. Returns [`KittyError::NotKitty`]
/// when the APC is not a Kitty graphics command, so callers can preserve other
/// APC behavior.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_apc(
    state: &mut KittyState,
    graphics: &mut ImageScene,
    data: &[u8],
    cursor_row: usize,
    cursor_col: usize,
    screen_rows: usize,
    screen_cols: usize,
    cell_metrics: CellMetrics,
    named_transports_enabled: bool,
) -> Result<KittyOutcome, KittyError> {
    let command = parse_apc(data)?;
    if !graphics.accepts_kitty_apc(data) {
        return Err(KittyError::NotKitty);
    }

    // C19: q=2 suppresses ERROR responses as well as OK ones (kitty spec).
    // Capture the quiet level before `command` is consumed; for chunked
    // transmissions the level may live on the FIRST chunk's control data
    // (`state.pending`), since intermediate/final chunks usually carry only
    // `m=`. A command that aborts the pending transfer is not part of it and
    // answers at its own level. Must be read before the error arm clears
    // `state.pending`.
    let continues_pending = state
        .pending
        .as_ref()
        .is_some_and(|pending| continues_transfer(pending, &command.control));
    let suppress_error_response = command
        .control
        .quiet
        .or_else(|| {
            state
                .pending
                .as_ref()
                .filter(|_| continues_pending)
                .and_then(|pending| pending.control.quiet)
        })
        .is_some_and(|quiet| quiet >= 2);

    // An error reply names the request it answers, as an OK reply does: the
    // `i=`, `I=` and `p=` keys the client sent, so a client with several
    // commands in flight can match it. A continuation chunk carries none of
    // them (only the first chunk does), so it answers with the pending
    // transfer's keys. A request that named nothing keeps the bare reply.
    // Read before `handle_command` consumes the command and before the error
    // arm clears `state.pending`.
    let error_prefix = state
        .pending
        .as_ref()
        .filter(|_| continues_pending)
        .map_or_else(
            || command.control.response_prefix(),
            |pending| pending.control.response_prefix(),
        );

    let result = handle_command(
        state,
        graphics,
        command,
        cursor_row,
        cursor_col,
        screen_rows,
        screen_cols,
        cell_metrics,
        named_transports_enabled,
    );
    match result {
        Ok(outcome) => Ok(outcome),
        Err(err) => {
            state.pending = None;
            let response = if suppress_error_response {
                Vec::new()
            } else {
                kitty_response(Some(error_prefix), err.message())
            };
            Ok(KittyOutcome {
                dirty: false,
                cursor: None,
                response,
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_command(
    state: &mut KittyState,
    graphics: &mut ImageScene,
    command: Command,
    cursor_row: usize,
    cursor_col: usize,
    screen_rows: usize,
    screen_cols: usize,
    cell_metrics: CellMetrics,
    named_transports_enabled: bool,
) -> Result<KittyOutcome, KittyError> {
    // Naming an image by both id (`i=`) and number (`I=`) is an error the
    // protocol requires be reported, not resolved by precedence. The two are
    // independent namespaces - a client that sends both has a bug, and picking
    // a winner would hide it and act on an image the client did not mean.
    // Checked before chunk assembly because only the first chunk of a
    // transmission carries these keys.
    if command.control.addressed_image_id().is_some()
        && command.control.addressed_image_number().is_some()
    {
        return Err(KittyError::IdAndNumber);
    }

    // A command that is not a continuation aborts an unfinished transfer and
    // executes normally. Animation-frame chunks are stricter than still-image
    // chunks: every continuation must repeat `a=f`, so a delete or playback
    // control command can never be swallowed as frame payload.
    if state
        .pending
        .as_ref()
        .is_some_and(|pending| !continues_transfer(pending, &command.control))
    {
        state.pending = None;
    }

    if command.control.more_chunks {
        // Intermediate chunks append under MAX_PENDING_ENCODED_BYTES.
        // Transmission metadata comes from the first chunk; the final chunk's
        // quiet, placement, cursor, and parent fields are merged explicitly
        // (`merge_final_chunk_control`). The first
        // chunk's quiet level also applies to chunk acknowledgements.
        let (prefix, suppress_ok) = match state.pending.as_mut() {
            Some(pending) => {
                if pending
                    .encoded_payload
                    .len()
                    .saturating_add(command.payload.len())
                    > MAX_PENDING_ENCODED_BYTES
                {
                    return Err(KittyError::PayloadTooLarge);
                }
                pending.encoded_payload.extend_from_slice(&command.payload);
                (
                    pending.control.response_prefix(),
                    pending.control.suppress_response(),
                )
            }
            None => {
                if command.payload.len() > MAX_PENDING_ENCODED_BYTES {
                    return Err(KittyError::PayloadTooLarge);
                }
                let prefix = command.control.response_prefix();
                let suppress_ok = command.control.suppress_response();
                state.pending = Some(PendingTransmission {
                    control: command.control,
                    encoded_payload: command.payload,
                });
                (prefix, suppress_ok)
            }
        };
        return Ok(KittyOutcome {
            dirty: false,
            cursor: None,
            response: if suppress_ok {
                Vec::new()
            } else {
                kitty_response(Some(prefix), "OK")
            },
        });
    }

    let command = if let Some(mut pending) = state.pending.take() {
        if pending
            .encoded_payload
            .len()
            .saturating_add(command.payload.len())
            > MAX_PENDING_ENCODED_BYTES
        {
            return Err(KittyError::PayloadTooLarge);
        }
        pending.encoded_payload.extend_from_slice(&command.payload);
        let mut control = pending.control;
        control.more_chunks = false;
        merge_final_chunk_control(&mut control, command.control);
        Command {
            control,
            payload: pending.encoded_payload,
        }
    } else {
        command
    };

    if animation_frame_key_unrepresentable(&command.control) {
        return Err(KittyError::MalformedControl);
    }

    // Dispatch by action type.
    match command.control.action {
        Some('d') => process_delete_command(graphics, &command.control, cursor_row, cursor_col),
        Some('q') => process_query_command(graphics, command, named_transports_enabled),
        Some('p') => process_display_command(
            graphics,
            command,
            cursor_row,
            cursor_col,
            screen_rows,
            screen_cols,
            cell_metrics,
        ),
        Some('f') => process_frame_command(graphics, command, named_transports_enabled),
        Some('a') => {
            let dirty = kitty_animation::process_control(graphics, &command.control)?;
            Ok(ok_outcome(&command.control, dirty))
        }
        Some('c') => {
            let dirty = kitty_animation::process_compose(graphics, &command.control)?;
            Ok(ok_outcome(&command.control, dirty))
        }
        _ => process_complete_command(
            graphics,
            command,
            cursor_row,
            cursor_col,
            (screen_rows, screen_cols),
            cell_metrics,
            named_transports_enabled,
        ),
    }
}

/// `c` and `r` are read twice: as bounded placement extents (`usize`) and, for
/// animation commands, as frame indices (`u32`). A value that fits the extent
/// but not a frame index leaves the frame reading absent, which an animation
/// command would take as "key omitted" and run a different command. Refuse it
/// once the action is known; placement commands keep their wider extents.
fn animation_frame_key_unrepresentable(control: &ControlData) -> bool {
    let animation = matches!(control.action, Some('f' | 'a' | 'c'))
        || (control.action == Some('d') && matches!(control.delete_specifier, Some('f' | 'F')));
    animation
        && ((control.display_columns.is_some() && control.frame_base.is_none())
            || (control.display_rows.is_some() && control.frame_target.is_none()))
}

/// Whether `control` continues the pending chunked transfer rather than
/// aborting it. Animation-frame chunks must repeat `a=f`; still-image chunks
/// may omit the action or repeat the first chunk's.
fn continues_transfer(pending: &PendingTransmission, control: &ControlData) -> bool {
    let action = pending.control.action;
    if action == Some('f') {
        control.action == Some('f')
    } else {
        control.action.is_none() || control.action == action
    }
}

fn merge_final_chunk_control(base: &mut ControlData, final_chunk: ControlData) {
    base.quiet = final_chunk.quiet.or(base.quiet);
    base.placement_id = final_chunk.placement_id.or(base.placement_id);
    base.cursor_movement = final_chunk.cursor_movement.or(base.cursor_movement);
    base.parent_image = final_chunk.parent_image.or(base.parent_image);
}

/// Success outcome for a command that neither moves the cursor nor needs a
/// bespoke response: `dirty` says whether the visible scene changed.
fn ok_outcome(control: &ControlData, dirty: bool) -> KittyOutcome {
    KittyOutcome {
        dirty,
        cursor: None,
        response: if control.suppress_response() {
            Vec::new()
        } else {
            kitty_response(Some(control.response_prefix()), "OK")
        },
    }
}

/// `a=f` - transmit animation frame data for an existing image.
///
/// The payload travels the same route as a still image (every transport, both
/// raw formats, PNG, and chunked transfer), so this only resolves the bytes and
/// the frame rectangle and then hands off to the animation module. `s=`/`v=`
/// default to the image's own dimensions, which is how a client transmits a
/// full-canvas frame without restating its size.
fn process_frame_command(
    graphics: &mut ImageScene,
    command: Command,
    named_transports_enabled: bool,
) -> Result<KittyOutcome, KittyError> {
    validate_frame_control(&command.control)?;
    // Resolved through the animation module's own resolver so the canvas this
    // frame is sized against and the image the frame is finally written to can
    // never be two different images - `i=` and `I=` are accepted here exactly
    // as they are there.
    let stored = kitty_animation::resolve_image(graphics, &command.control)?;
    let (canvas_width, canvas_height) = graphics
        .store()
        .get(stored)
        .map(|image| (image.width, image.height))
        .ok_or(KittyError::FrameNotFound)?;

    let mut control = command.control.clone();
    // A frame command's format defaults to 32-bit RGBA, the protocol's
    // documented default. Still transmissions keep requiring an explicit `f=`
    // (see `validate_supported_control`).
    if control.format.is_none() {
        control.format = Some(32);
    }
    if control.width.is_none() {
        control.width = Some(canvas_width);
    }
    if control.height.is_none() {
        control.height = Some(canvas_height);
    }

    let max_decoded = graphics.store().limits().max_decoded_bytes;
    let image_bytes = resolve_transport_bytes(
        &control,
        &command.payload,
        max_decoded,
        named_transports_enabled,
    )?;
    let (rgba, width, height) = rgba_from_payload(&control, image_bytes, max_decoded)?;
    let (frame, dirty) =
        kitty_animation::process_frame(graphics, &command.control, rgba, width, height)?;
    let response = if command.control.suppress_response() {
        Vec::new()
    } else {
        let mut prefix = command.control.response_prefix();
        if !prefix.is_empty() {
            prefix.push(',');
        }
        prefix.push_str(&format!("r={frame}"));
        kitty_response(Some(prefix), "OK")
    };
    Ok(KittyOutcome {
        dirty,
        cursor: None,
        response,
    })
}

/// Formats and transports accepted for frame data. Deliberately the same set
/// the still-image path accepts - a frame is image data, so accepting a
/// different set here would be a second, drifting policy.
fn validate_frame_control(control: &ControlData) -> Result<(), KittyError> {
    match control.format {
        None | Some(24 | 32 | 100) => {}
        _ => return Err(KittyError::UnsupportedFormat),
    }
    match control.transmission.unwrap_or('d') {
        'd' | 'f' | 't' | 's' => {}
        _ => return Err(KittyError::UnsupportedTransmission),
    }
    validate_compression(control)
}

/// Accept only the compression schemes this terminal implements. Absent (`o`
/// unset) and `o=z` are the whole accepted set; anything else is refused at the
/// parse boundary so undecodable bytes never reach the pixel or PNG decoder
/// disguised as plain data.
fn validate_compression(control: &ControlData) -> Result<(), KittyError> {
    match control.compression {
        None | Some('z') => Ok(()),
        Some(_) => Err(KittyError::UnsupportedCompression),
    }
}

/// Inflate one RFC 1950 zlib stream under `max_output`, producing at most one
/// extra byte to detect excess, so a compression bomb is never fully
/// expanded. `StreamEnd` (terminating block and Adler-32 check) is required;
/// no-progress, corrupt, or incomplete streams are refused.
fn decompress_payload(compressed: &[u8], max_output: usize) -> Result<Vec<u8>, KittyError> {
    /// First output reservation. Small enough that a short payload claiming an
    /// enormous expansion reserves next to nothing, large enough that an
    /// ordinary image does not walk the growth path repeatedly.
    const INITIAL_CAPACITY: usize = 8 * 1024;

    // A zero budget cannot hold any image at all, and the ceiling below would
    // then permit a byte the budget does not cover.
    if max_output == 0 {
        return Err(KittyError::CompressedPayloadRejected);
    }
    let ceiling = max_output.saturating_add(1);

    // `true` selects RFC 1950 (zlib) framing, which is exactly what `o=z`
    // names - raw deflate and gzip are different formats and are not accepted.
    let mut inflate = flate2::Decompress::new(true);
    let mut out: Vec<u8> = Vec::new();
    let mut consumed = 0usize;

    loop {
        if out.len() > max_output {
            return Err(KittyError::CompressedPayloadRejected);
        }
        // Geometric growth keeps the amortized copy cost linear; `reserve_exact`
        // under a hard clamp keeps the buffer from overshooting the ceiling the
        // way an amortizing `reserve` would. `max` then `min` rather than
        // `clamp`, because a budget smaller than the initial reservation would
        // make `clamp`'s bounds cross.
        let want = out
            .capacity()
            .saturating_mul(2)
            .max(INITIAL_CAPACITY)
            .min(ceiling);
        if want > out.capacity() {
            out.reserve_exact(want - out.capacity());
        }

        let before_in = inflate.total_in();
        let before_out = out.len();
        let status = inflate
            .decompress_vec(
                &compressed[consumed..],
                &mut out,
                flate2::FlushDecompress::None,
            )
            .map_err(|_| KittyError::CompressedPayloadRejected)?;
        consumed = consumed
            .saturating_add(inflate.total_in().saturating_sub(before_in) as usize)
            .min(compressed.len());

        match status {
            flate2::Status::StreamEnd => break,
            // No end marker yet. Progress means keep going. No progress means
            // the stream cannot complete: either the input ran out mid-stream
            // (a truncated transfer) or the output reached its ceiling. Both
            // are refusals.
            flate2::Status::Ok | flate2::Status::BufError => {
                if inflate.total_in() == before_in && out.len() == before_out {
                    return Err(KittyError::CompressedPayloadRejected);
                }
            }
        }
    }

    if out.len() > max_output {
        return Err(KittyError::CompressedPayloadRejected);
    }
    Ok(out)
}

/// Apply `o=z` decompression when the command asked for it, otherwise pass the
/// bytes through untouched. One helper so every payload-bearing action  -
/// transmit, transmit-and-display, animation frame, and query - decompresses
/// under identical bounds instead of each growing its own copy of the rule.
fn decompress_if_requested(
    control: &ControlData,
    bytes: Vec<u8>,
    max_decoded: usize,
) -> Result<Vec<u8>, KittyError> {
    match control.compression {
        Some('z') => decompress_payload(&bytes, max_decoded),
        None => Ok(bytes),
        Some(_) => Err(KittyError::UnsupportedCompression),
    }
}

/// Resolve the raw (still-undecoded) image bytes a transmit-family command
/// carries, following the transmission medium in `t=`. Shared by still-image
/// transmission and animation frame transmission so both honor exactly the same
/// transport policy, byte ceiling, and named-transport permission gate - a
/// second copy of this logic would be free to drift from the first.
///
/// Compression is applied here, after the medium has produced its bytes and
/// before any format interpretation, because the protocol compresses the image
/// data itself and is silent about the medium carrying it: `o=z` is equally
/// valid on a direct payload, a file, and a shared-memory segment.
fn resolve_transport_bytes(
    control: &ControlData,
    payload: &[u8],
    max_decoded: usize,
    named_transports_enabled: bool,
) -> Result<Vec<u8>, KittyError> {
    let medium = control.transmission.unwrap_or('d');
    let bytes = read_transport_medium(control, payload, max_decoded, named_transports_enabled)?;
    let mut bytes = decompress_if_requested(control, bytes, max_decoded)?;
    // POSIX shm objects are rounded up to a page boundary on macOS, so a
    // segment read whole can be larger than the logical payload. The reader
    // already stops at the exact length of an uncompressed raw payload, and a
    // short segment is refused here. For fixed-size raw formats the length is
    // known from the dimensions, so any bytes past it are trimmed and the
    // strict length check in `rgba_from_payload` still holds. PNG is
    // self-delimiting and unaffected.
    //
    // The trim runs *after* decompression, not before: with `o=z` the segment
    // holds a compressed stream whose length has nothing to do with the raw
    // pixel length, so trimming first would cut the stream mid-way. A zlib
    // stream is self-delimiting, so the decoder stops at its own end marker and
    // the page padding beyond it is discarded without a length rule.
    if medium == 's'
        && let Some(expected) = expected_raw_payload_len(control)
    {
        if bytes.len() < expected {
            return Err(KittyError::InvalidPayload);
        }
        bytes.truncate(expected);
    }
    Ok(bytes)
}

/// The size a named-transport read must cover, after checking that `O=`/`S=`
/// name the whole object. A nonzero or unparsable offset, or an unparsable
/// size, is [`KittyError::UnsupportedRange`]. `S=0` means "the whole object",
/// as an absent `S=` does. Every named medium (`t=f`, `t=t`, `t=s`) goes
/// through this check; direct data (`t=d`) never reads it.
fn check_whole_read(control: &ControlData) -> Result<Option<u64>, KittyError> {
    match control.data_offset {
        None | Some(Some(0)) => {}
        Some(_) => return Err(KittyError::UnsupportedRange),
    }
    match control.data_size {
        None | Some(Some(0)) => Ok(None),
        Some(Some(size)) => Ok(Some(size)),
        Some(None) => Err(KittyError::UnsupportedRange),
    }
}

/// A file read whole must be exactly the size `S=` declared, when it declared
/// one.
fn ensure_declared_file_size(declared: Option<u64>, data: &[u8]) -> Result<(), KittyError> {
    match declared {
        Some(size) if u64::try_from(data.len()).ok() != Some(size) => {
            Err(KittyError::UnsupportedRange)
        }
        _ => Ok(()),
    }
}

/// Read the bytes the transmission medium (`t=`) carries, before any
/// compression or format interpretation is applied.
fn read_transport_medium(
    control: &ControlData,
    payload: &[u8],
    max_decoded: usize,
    named_transports_enabled: bool,
) -> Result<Vec<u8>, KittyError> {
    match control.transmission.unwrap_or('d') {
        'd' => {
            // Direct: payload IS the base64-encoded image data.
            decode_base64(payload, max_decoded)
        }
        'f' => {
            if !named_transports_enabled {
                return Err(KittyError::TransportFailed(
                    "EPERM:named-transport-disabled",
                ));
            }
            // File: payload is base64-encoded file path; read from fs. A
            // range other than the whole file is refused before the read.
            let declared = check_whole_read(control)?;
            let path_bytes = decode_base64(payload, 4096)?;
            let data = kitty_transport::read_file_transport(&path_bytes, max_decoded)
                .map_err(|e| KittyError::TransportFailed(e.kitty_message()))?;
            ensure_declared_file_size(declared, &data)?;
            Ok(data)
        }
        't' => {
            if !named_transports_enabled {
                return Err(KittyError::TransportFailed(
                    "EPERM:named-transport-disabled",
                ));
            }
            // Temp file: like 'f' but delete after read. The range is checked
            // only after the read, so an admitted temp file is deleted whether
            // or not the range is accepted, exactly as when `O=`/`S=` were
            // ignored.
            let path_bytes = decode_base64(payload, 4096)?;
            let data = kitty_transport::read_temp_transport(&path_bytes, max_decoded)
                .map_err(|e| KittyError::TransportFailed(e.kitty_message()))?;
            ensure_declared_file_size(check_whole_read(control)?, &data)?;
            Ok(data)
        }
        's' => {
            if !named_transports_enabled {
                return Err(KittyError::TransportFailed(
                    "EPERM:named-transport-disabled",
                ));
            }
            // Shared memory: payload is base64-encoded shm name. An
            // uncompressed raw-pixel payload has a known length, so only that
            // many bytes are read: on macOS the object's reported size is
            // rounded up to a whole page and can exceed the decode cap even
            // when the image fits. Other payloads read the whole object, and
            // their page padding is handled in `resolve_transport_bytes`.
            // A range other than the whole segment is refused before the
            // read, so the name is kept, as for any refused object. Off Unix
            // the medium is unsupported whatever keys it carries.
            let declared = if cfg!(unix) {
                check_whole_read(control)?
            } else {
                None
            };
            let name_bytes = decode_base64(payload, 4096)?;
            let wanted = control
                .compression
                .is_none()
                .then(|| expected_raw_payload_len(control))
                .flatten();
            kitty_transport::read_shm_transport_declared(&name_bytes, max_decoded, wanted, declared)
                .map_err(|e| match e {
                    kitty_transport::TransportError::RangeUnsupported => {
                        KittyError::UnsupportedRange
                    }
                    e => KittyError::TransportFailed(e.kitty_message()),
                })
        }
        _ => Err(KittyError::UnsupportedTransmission),
    }
}

fn process_complete_command(
    graphics: &mut ImageScene,
    command: Command,
    cursor_row: usize,
    cursor_col: usize,
    screen_dims: (usize, usize),
    cell_metrics: CellMetrics,
    named_transports_enabled: bool,
) -> Result<KittyOutcome, KittyError> {
    validate_supported_control(&command.control)?;
    let max_decoded = graphics.store().limits().max_decoded_bytes;

    // Resolve the image payload depending on the transmission medium.
    let image_bytes = resolve_transport_bytes(
        &command.control,
        &command.payload,
        max_decoded,
        named_transports_enabled,
    )?;

    let (rgba, width, height) = rgba_from_payload(&command.control, image_bytes, max_decoded)?;
    let insert = graphics
        .insert_rgba_numbered(
            command.control.addressed_image_id(),
            command.control.addressed_image_number(),
            width,
            height,
            rgba,
        )
        .map_err(|_| KittyError::StoreRejected)?;
    // When the client addressed the image only by number the terminal allocated
    // the id, and the client learns it from this response. Read it back from
    // the store rather than tracking it separately, so the id echoed to the
    // client is by construction the id the stored image actually carries.
    let assigned_id = graphics
        .store()
        .get(insert.id)
        .and_then(|image| image.protocol_id);

    let mut dirty = true;
    let mut cursor = None;
    if command.control.action == Some('T') {
        let (screen_rows, screen_cols) = screen_dims;
        let (placed, new_cursor) = place_image(
            graphics,
            &command.control,
            insert.id,
            width,
            height,
            cursor_row,
            cursor_col,
            screen_rows,
            screen_cols,
            cell_metrics,
        );
        dirty = placed;
        cursor = new_cursor;
    }

    let response = if command.control.suppress_response() {
        Vec::new()
    } else {
        kitty_response(Some(command.control.response_prefix_for(assigned_id)), "OK")
    };
    Ok(KittyOutcome {
        dirty,
        cursor,
        response,
    })
}

// ---------------------------------------------------------------------------
// Display previously transmitted image (a=p)
// ---------------------------------------------------------------------------

/// `a=p` - display an image already in the store, addressed by its protocol
/// image id (`i=`) or image number (`I=`), without re-transmitting pixel data.
/// Required for icat-style reuse and for placing multiple named placements
/// (`p=`) of one image. A number selects only the newest stored image carrying
/// it, through the same lookup animation commands use. An unknown id or number
/// fails with the same error and places nothing.
fn process_display_command(
    graphics: &mut ImageScene,
    command: Command,
    cursor_row: usize,
    cursor_col: usize,
    screen_rows: usize,
    screen_cols: usize,
    cell_metrics: CellMetrics,
) -> Result<KittyOutcome, KittyError> {
    let stored_id = match (
        command.control.addressed_image_id(),
        command.control.addressed_image_number(),
    ) {
        (Some(protocol_id), _) => graphics.find_by_protocol_id(protocol_id),
        (None, Some(number)) => graphics.find_by_image_number(number),
        (None, None) => return Err(KittyError::MalformedControl),
    }
    .ok_or(KittyError::StoreRejected)?;
    let (width, height) = graphics
        .store()
        .get(stored_id)
        .map(|image| (image.width, image.height))
        .ok_or(KittyError::StoreRejected)?;

    let (placed, cursor) = place_image(
        graphics,
        &command.control,
        stored_id,
        width,
        height,
        cursor_row,
        cursor_col,
        screen_rows,
        screen_cols,
        cell_metrics,
    );

    let response = if command.control.suppress_response() {
        Vec::new()
    } else {
        kitty_response(Some(command.control.response_prefix()), "OK")
    };
    Ok(KittyOutcome {
        dirty: placed,
        cursor,
        response,
    })
}

/// Build and apply a placement from the control data for a resolved stored
/// image. Returns whether the scene changed and, under the default cursor
/// policy, the cursor advance target: the anchor column plus the placement's
/// columns, and the anchor row plus its rows less one. The target column can
/// equal the screen width; the screen wraps, scrolls, and clamps it (see
/// `Screen::apply_kitty_cursor_advance`).
#[allow(clippy::too_many_arguments)]
fn place_image(
    graphics: &mut ImageScene,
    control: &ControlData,
    stored_id: crate::graphics::StoredImageId,
    width: u32,
    height: u32,
    cursor_row: usize,
    cursor_col: usize,
    screen_rows: usize,
    screen_cols: usize,
    cell_metrics: CellMetrics,
) -> (bool, Option<(usize, usize)>) {
    // `U=1`: create a virtual placement instead of a screen-anchored one. It is
    // the sole prototype for Unicode-placeholder display, draws nothing itself,
    // and never moves the cursor - the placeholder text the client prints does
    // both jobs. Both placement entry points (`a=T` transmit-and-display and
    // `a=p` display-previous) funnel through here, so this one branch covers
    // the whole surface.
    if control.unicode_placeholder == Some(1) {
        return (
            place_virtual_image(graphics, control, stored_id, width, height, cell_metrics),
            None,
        );
    }

    // Placement path: x/y/w/h are the source crop rectangle in pixels. A zero
    // width/height means "use the rest of the image" (handled downstream).
    let source = crate::graphics::SourceRect {
        x: control.x.unwrap_or(0),
        y: control.y.unwrap_or(0),
        width: control.source_w.unwrap_or(0),
        height: control.source_h.unwrap_or(0),
    };
    // Default display extent derives from the visible source region. A zero or
    // omitted crop extent means the rest of the image past the crop origin, so
    // both readings measure from `x`/`y`, not from the image's own edge.
    let rest_w = width.saturating_sub(source.x);
    let rest_h = height.saturating_sub(source.y);
    let effective_w = control
        .source_w
        .filter(|w| *w != 0)
        .map_or(rest_w, |w| w.min(rest_w))
        .max(1);
    let effective_h = control
        .source_h
        .filter(|h| *h != 0)
        .map_or(rest_h, |h| h.min(rest_h))
        .max(1);
    let display_columns =
        display_columns(control, effective_w, cursor_col, screen_cols, cell_metrics);
    let display_rows = display_rows(control, effective_h, cursor_row, screen_rows, cell_metrics);

    // Tag the placement with the id the stored image actually carries, not the
    // raw `i=` control field. When the client addressed the image only by
    // number (`I=`), the terminal allocated the id and echoed it; a later
    // `a=d,d=i,i=<that id>` must match this placement. Falls back to
    // the nonzero control id when the store has no protocol id (e.g. an id-only
    // client command against an image without one).
    let effective_image_id = graphics
        .store()
        .get(stored_id)
        .and_then(|image| image.protocol_id)
        .or(control.addressed_image_id());
    let request = PlacementRequest::new(
        stored_id,
        GraphicsProtocol::Kitty,
        cursor_row,
        cursor_col,
        display_columns,
        display_rows,
    )
    .with_source(source)
    .with_pixel_offset(control.offset_x.unwrap_or(0), control.offset_y.unwrap_or(0))
    .with_z_index(control.z_index.unwrap_or(0))
    .with_protocol_ids(effective_image_id, control.placement_id);

    let placed = graphics.place(request).is_some();
    // kitty `handle_put_command`: unless `C=1` or the placement is relative,
    // the cursor moves right by the placement's columns and down by its rows
    // less one. Both extents are already clamped to the screen above, so the
    // target stays within one column of the right edge and on screen.
    let relative = control.parent_image.is_some_and(|id| id != 0);
    let cursor = (placed && control.cursor_movement != Some(1) && !relative).then(|| {
        (
            cursor_row.saturating_add(display_rows.saturating_sub(1)),
            cursor_col.saturating_add(display_columns),
        )
    });
    (placed, cursor)
}

/// Create the virtual placement for a `U=1` command. Returns whether the scene
/// changed.
///
/// A virtual placement is addressed by protocol image id - that id is what a
/// placeholder cell's foreground color encodes - so a command without `i=` (or
/// with `i=0`) has no way to ever be referenced and is dropped. The cell extent
/// comes from `c=`/`r=`; when a client omits one the extent falls back to the
/// image's natural size in cells, and unlike a real placement it is NOT clamped
/// to the screen, because a placeholder grid legitimately extends past the
/// viewport and scrolls into it. `ImageScene::place_virtual` applies the
/// absolute extent cap that bounds the untrusted value instead.
fn place_virtual_image(
    graphics: &mut ImageScene,
    control: &ControlData,
    stored_id: crate::graphics::StoredImageId,
    width: u32,
    height: u32,
    cell_metrics: CellMetrics,
) -> bool {
    // Prefer the id the stored image actually carries: when the client
    // addressed it only by number (`I=`), the terminal allocated the id, and a
    // virtual placement addressed by that allocated id must be created. Falls
    // back to the raw control field. A command with no id at all (neither `i=`
    // nor `I=`) still yields None and is dropped, since a placeholder cell can
    // only ever address a real protocol image id.
    let Some(protocol_image_id) = graphics
        .store()
        .get(stored_id)
        .and_then(|image| image.protocol_id)
        .or(control.addressed_image_id())
    else {
        return false;
    };
    let columns = control
        .display_columns
        .unwrap_or_else(|| width.div_ceil(cell_metrics.width_px) as usize)
        .max(1);
    let rows = control
        .display_rows
        .unwrap_or_else(|| height.div_ceil(cell_metrics.height_px) as usize)
        .max(1);
    graphics.place_virtual(
        stored_id,
        protocol_image_id,
        control.placement_id.filter(|id| *id != 0),
        columns,
        rows,
        control.z_index.unwrap_or(0),
    )
}

// ---------------------------------------------------------------------------
// Delete (a=d)
// ---------------------------------------------------------------------------

fn process_delete_command(
    graphics: &mut ImageScene,
    control: &ControlData,
    cursor_row: usize,
    cursor_col: usize,
) -> Result<KittyOutcome, KittyError> {
    let spec = control.delete_specifier.unwrap_or('a');
    match spec {
        'a' => graphics.delete_all_placements(),
        'A' => graphics.delete_all_placements_and_free(),
        'i' => {
            let id = control
                .addressed_image_id()
                .ok_or(KittyError::MalformedControl)?;
            graphics.delete_by_image_id(id, control.placement_id);
        }
        'I' => {
            let id = control
                .addressed_image_id()
                .ok_or(KittyError::MalformedControl)?;
            graphics.delete_by_image_id_and_free(id, control.placement_id);
        }
        // Image numbers (`I=`) address only the newest stored image carrying
        // that number, resolved by the same lookup animation commands use. A
        // number with no stored image deletes nothing, as `d=i` does for an
        // unknown id. Zero means "no number", like an absent `I=`.
        'n' | 'N' => {
            let number = control
                .addressed_image_number()
                .ok_or(KittyError::MalformedControl)?;
            if let Some(target) = graphics.find_by_image_number(number) {
                graphics.delete_by_stored_image(target, control.placement_id, spec == 'N');
            }
        }
        'f' => {
            kitty_animation::delete_frame(graphics, control, false)?;
        }
        'F' => {
            kitty_animation::delete_frame(graphics, control, true)?;
        }
        'c' => graphics.delete_at_cursor(cursor_row, cursor_col, false),
        'C' => graphics.delete_at_cursor(cursor_row, cursor_col, true),
        'p' => {
            // Delete path: x/y are cell coordinates (column/row), not pixels.
            let col = control.x.map(|v| v as usize).unwrap_or(cursor_col);
            let row = control.y.map(|v| v as usize).unwrap_or(cursor_row);
            graphics.delete_at_position(row, col, false);
        }
        'P' => {
            // Delete path: x/y are cell coordinates (column/row), not pixels.
            let col = control.x.map(|v| v as usize).unwrap_or(cursor_col);
            let row = control.y.map(|v| v as usize).unwrap_or(cursor_row);
            graphics.delete_at_position(row, col, true);
        }
        _ => return Err(KittyError::UnsupportedAction),
    }
    let response = if control.suppress_response() {
        Vec::new()
    } else {
        kitty_response(Some(control.response_prefix()), "OK")
    };
    Ok(KittyOutcome {
        dirty: true,
        cursor: None,
        response,
    })
}

// ---------------------------------------------------------------------------
// Query (a=q)
// ---------------------------------------------------------------------------

fn process_query_command(
    graphics: &mut ImageScene,
    command: Command,
    named_transports_enabled: bool,
) -> Result<KittyOutcome, KittyError> {
    // Validate the image would be accepted without storing it.
    validate_supported_control(&command.control)?;
    let max_decoded = graphics.store().limits().max_decoded_bytes;
    // A query must validate exactly what a transmission would accept, so it
    // reads its medium under the same named-transport permission and
    // decompresses under the same bound. Treating a path or segment name as
    // direct pixel bytes would answer for data the query never named.
    let decoded = resolve_transport_bytes(
        &command.control,
        &command.payload,
        max_decoded,
        named_transports_enabled,
    )?;
    // Validate pixel dimensions / format match.
    let _validated = rgba_from_payload(&command.control, decoded, max_decoded)?;

    let response = if command.control.suppress_response() {
        Vec::new()
    } else {
        kitty_response(Some(command.control.response_prefix()), "OK")
    };
    Ok(KittyOutcome {
        dirty: false,
        cursor: None,
        response,
    })
}

fn validate_supported_control(control: &ControlData) -> Result<(), KittyError> {
    match control.action.unwrap_or('t') {
        't' | 'T' | 'q' => {}
        _ => return Err(KittyError::UnsupportedAction),
    }
    match control.format {
        Some(24 | 32 | 100) => {}
        _ => return Err(KittyError::UnsupportedFormat),
    }
    match control.transmission.unwrap_or('d') {
        'd' | 'f' | 't' | 's' => {}
        _ => return Err(KittyError::UnsupportedTransmission),
    }
    validate_compression(control)?;
    // Raw pixel formats require explicit dimensions; PNG and file transports
    // derive dimensions from the payload/file content.
    if matches!(control.format, Some(24 | 32))
        && matches!(control.transmission.unwrap_or('d'), 'd')
        && (control.width.is_none() || control.height.is_none())
    {
        return Err(KittyError::MissingDimensions);
    }
    Ok(())
}

fn display_columns(
    control: &ControlData,
    width: u32,
    cursor_col: usize,
    screen_cols: usize,
    cell_metrics: CellMetrics,
) -> usize {
    let requested = control
        .display_columns
        .unwrap_or_else(|| width.div_ceil(cell_metrics.width_px) as usize);
    requested.min(screen_cols.saturating_sub(cursor_col)).max(1)
}

fn display_rows(
    control: &ControlData,
    height: u32,
    cursor_row: usize,
    screen_rows: usize,
    cell_metrics: CellMetrics,
) -> usize {
    // Clamped to the rows below the cursor, mirroring `display_columns`: an
    // attacker-chosen `r=` parameter (or an extreme pixel height) must not
    // produce a placement extent that overflows downstream signed row
    // arithmetic or dwarfs the screen.
    let requested = control
        .display_rows
        .unwrap_or_else(|| height.div_ceil(cell_metrics.height_px) as usize);
    requested.min(screen_rows.saturating_sub(cursor_row)).max(1)
}

/// Exact byte length of a fixed-size raw payload (`f=24` / `f=32`) given the
/// declared dimensions, or `None` for variable-size formats (e.g. PNG) or when
/// dimensions are absent. Used to trim page-padding off shared-memory segments
/// (see the `t=s` arm of [`process_complete_command`]).
fn expected_raw_payload_len(control: &ControlData) -> Option<usize> {
    let bpp = match control.format {
        Some(32) => 4,
        Some(24) => 3,
        _ => return None,
    };
    let pixels = (control.width? as usize).checked_mul(control.height? as usize)?;
    pixels.checked_mul(bpp)
}

fn rgba_from_payload(
    control: &ControlData,
    decoded: Vec<u8>,
    max_decoded: usize,
) -> Result<(Vec<u8>, u32, u32), KittyError> {
    match control.format {
        Some(32) => {
            let width = control.width.ok_or(KittyError::MissingDimensions)?;
            let height = control.height.ok_or(KittyError::MissingDimensions)?;
            // `pixel_count` alone is not enough: u32::MAX² still fits u64, so
            // the byte-size multiply must be checked too (an unchecked
            // `pixels * 4` panics in debug builds and wraps in release,
            // spoofing the length check for attacker-chosen dimensions).
            let pixels = pixel_count(width, height)?;
            let expected = pixels.checked_mul(4).ok_or(KittyError::PayloadTooLarge)?;
            if decoded.len() != expected {
                return Err(KittyError::InvalidPayload);
            }
            Ok((decoded, width, height))
        }
        Some(24) => {
            let width = control.width.ok_or(KittyError::MissingDimensions)?;
            let height = control.height.ok_or(KittyError::MissingDimensions)?;
            let pixels = pixel_count(width, height)?;
            let expected = pixels.checked_mul(3).ok_or(KittyError::PayloadTooLarge)?;
            if decoded.len() != expected {
                return Err(KittyError::InvalidPayload);
            }
            // The opaque expansion is refused at the decode budget before it
            // is allocated, the same bound every other decoded image meets.
            let capacity = pixels.checked_mul(4).ok_or(KittyError::PayloadTooLarge)?;
            if capacity > max_decoded {
                return Err(KittyError::PayloadTooLarge);
            }
            let mut rgba = Vec::with_capacity(capacity);
            for rgb in decoded.as_chunks::<3>().0.iter() {
                rgba.extend_from_slice(rgb);
                rgba.push(255);
            }
            Ok((rgba, width, height))
        }
        Some(100) => rgba_from_png(control, &decoded, max_decoded),
        _ => Err(KittyError::UnsupportedFormat),
    }
}

fn rgba_from_png(
    control: &ControlData,
    decoded: &[u8],
    max_decoded: usize,
) -> Result<(Vec<u8>, u32, u32), KittyError> {
    let mut decoder = png::Decoder::new(Cursor::new(decoded));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );

    let header = decoder
        .read_header_info()
        .map_err(|_| KittyError::InvalidPayload)?;
    let width = header.width;
    let height = header.height;
    validate_png_header(control, width, height, max_decoded)?;

    let mut reader = decoder
        .read_info()
        .map_err(|_| KittyError::InvalidPayload)?;
    let output_size = reader
        .output_buffer_size()
        .ok_or(KittyError::PayloadTooLarge)?;
    if output_size > max_decoded {
        return Err(KittyError::PayloadTooLarge);
    }

    let mut buf = vec![0; output_size];
    let output = reader
        .next_frame(&mut buf)
        .map_err(|_| KittyError::InvalidPayload)?;
    let frame_bytes = &buf[..output.buffer_size()];
    let rgba = png_frame_to_rgba(output.color_type, frame_bytes)?;
    if rgba.len() > max_decoded {
        return Err(KittyError::PayloadTooLarge);
    }
    Ok((rgba, output.width, output.height))
}

fn validate_png_header(
    control: &ControlData,
    width: u32,
    height: u32,
    max_decoded: usize,
) -> Result<(), KittyError> {
    if width == 0 || height == 0 {
        return Err(KittyError::InvalidPayload);
    }
    if control.width.is_some_and(|expected| expected != width)
        || control.height.is_some_and(|expected| expected != height)
    {
        return Err(KittyError::DimensionMismatch);
    }
    let pixels = pixel_count(width, height)?;
    if pixels
        .checked_mul(4)
        .is_none_or(|bytes| bytes > max_decoded)
    {
        return Err(KittyError::PayloadTooLarge);
    }
    Ok(())
}

fn png_frame_to_rgba(color_type: png::ColorType, bytes: &[u8]) -> Result<Vec<u8>, KittyError> {
    match color_type {
        png::ColorType::Rgba => Ok(bytes.to_vec()),
        png::ColorType::Rgb => {
            let mut rgba = Vec::with_capacity(bytes.len() / 3 * 4);
            for rgb in bytes.as_chunks::<3>().0.iter() {
                rgba.extend_from_slice(rgb);
                rgba.push(255);
            }
            if bytes.len().is_multiple_of(3) {
                Ok(rgba)
            } else {
                Err(KittyError::InvalidPayload)
            }
        }
        png::ColorType::Grayscale => Ok(bytes
            .iter()
            .flat_map(|gray| [*gray, *gray, *gray, 255])
            .collect()),
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity(bytes.len() / 2 * 4);
            for gray_alpha in bytes.as_chunks::<2>().0.iter() {
                let gray = gray_alpha[0];
                rgba.extend_from_slice(&[gray, gray, gray, gray_alpha[1]]);
            }
            if bytes.len().is_multiple_of(2) {
                Ok(rgba)
            } else {
                Err(KittyError::InvalidPayload)
            }
        }
        png::ColorType::Indexed => Err(KittyError::UnsupportedPngColor),
    }
}

fn pixel_count(width: u32, height: u32) -> Result<usize, KittyError> {
    (width as usize)
        .checked_mul(height as usize)
        .ok_or(KittyError::PayloadTooLarge)
}

fn kitty_response(control: Option<String>, status: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x1b_G");
    if let Some(control) = control
        && !control.is_empty()
    {
        out.extend_from_slice(control.as_bytes());
    }
    out.push(b';');
    out.extend_from_slice(status.as_bytes());
    out.extend_from_slice(b"\x1b\\");
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Command {
    control: ControlData,
    payload: Vec<u8>,
}

fn parse_apc(data: &[u8]) -> Result<Command, KittyError> {
    let rest = data.strip_prefix(b"G").ok_or(KittyError::NotKitty)?;
    let (control, payload) = match rest.iter().position(|byte| *byte == b';') {
        Some(index) => (&rest[..index], &rest[index + 1..]),
        None => (rest, &[][..]),
    };
    Ok(Command {
        control: parse_control(control)?,
        payload: payload.to_vec(),
    })
}

fn parse_control(control: &[u8]) -> Result<ControlData, KittyError> {
    let mut parsed = ControlData::default();
    if control.is_empty() {
        return Ok(parsed);
    }
    for part in control.split(|byte| *byte == b',') {
        if part.is_empty() {
            continue;
        }
        let Some(eq) = part.iter().position(|byte| *byte == b'=') else {
            return Err(KittyError::MalformedControl);
        };
        let key = std::str::from_utf8(&part[..eq]).map_err(|_| KittyError::MalformedControl)?;
        let value =
            std::str::from_utf8(&part[eq + 1..]).map_err(|_| KittyError::MalformedControl)?;
        // A known key whose value does not parse as its type refuses the whole
        // command: defaulting it as if it were absent would run a different
        // command (`a=TT` as a transmit, `t=dd` as direct bytes, `w=x` as the
        // rest of the image). Keys this terminal does not read stay ignored.
        match key {
            "a" => parsed.action = Some(strict(parse_char(value))?),
            "f" => parsed.format = Some(strict(parse_u32(value))?),
            "t" => parsed.transmission = Some(strict(parse_char(value))?),
            "m" => parsed.more_chunks = strict(parse_u32(value))? != 0,
            "i" => parsed.image_id = Some(strict(parse_u32(value))?),
            "I" => parsed.image_number = Some(strict(parse_u32(value))?),
            "O" => parsed.data_offset = Some(value.parse().ok()),
            "S" => parsed.data_size = Some(value.parse().ok()),
            "o" => parsed.compression = Some(strict(parse_char(value))?),
            "p" => parsed.placement_id = Some(strict(parse_u32(value))?),
            "s" => parsed.width = Some(strict(parse_u32(value))?),
            "v" => parsed.height = Some(strict(parse_u32(value))?),
            "c" => {
                parsed.display_columns = Some(strict(parse_usize(value))?);
                parsed.frame_base = parse_u32(value);
            }
            "r" => {
                parsed.display_rows = Some(strict(parse_usize(value))?);
                parsed.frame_target = parse_u32(value);
            }
            "C" => parsed.cursor_movement = Some(strict(parse_u32(value))?),
            "P" => parsed.parent_image = Some(strict(parse_u32(value))?),
            "q" => parsed.quiet = Some(strict(parse_u32(value))?),
            "d" => parsed.delete_specifier = Some(strict(parse_char(value))?),
            "x" => parsed.x = Some(strict(parse_u32(value))?),
            "y" => parsed.y = Some(strict(parse_u32(value))?),
            "w" => parsed.source_w = Some(strict(parse_u32(value))?),
            "h" => parsed.source_h = Some(strict(parse_u32(value))?),
            "X" => {
                parsed.offset_x = parse_i32(value);
                parsed.upper_x = parse_u32(value);
                strict(parsed.offset_x.map(drop).or(parsed.upper_x.map(drop)))?;
            }
            "Y" => {
                parsed.offset_y = parse_i32(value);
                parsed.upper_y = parse_u32(value);
                strict(parsed.offset_y.map(drop).or(parsed.upper_y.map(drop)))?;
            }
            "z" => parsed.z_index = Some(strict(parse_i32(value))?),
            "U" => parsed.unicode_placeholder = Some(strict(parse_u32(value))?),
            _ => {}
        }
    }
    Ok(parsed)
}

/// A known control key's parsed value, or `MalformedControl` when the value did
/// not parse.
fn strict<T>(value: Option<T>) -> Result<T, KittyError> {
    value.ok_or(KittyError::MalformedControl)
}

fn parse_u32(value: &str) -> Option<u32> {
    value.parse().ok()
}

fn parse_i32(value: &str) -> Option<i32> {
    value.parse().ok()
}

fn parse_usize(value: &str) -> Option<usize> {
    value.parse().ok()
}

fn parse_char(value: &str) -> Option<char> {
    let mut chars = value.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

fn decode_base64(input: &[u8], max_decoded: usize) -> Result<Vec<u8>, KittyError> {
    // Named transports can carry large encoded input with a small decoded cap.
    // Bound the reserve as well as each append, including padded inputs.
    let mut out = Vec::with_capacity((input.len().saturating_mul(3) / 4).min(max_decoded));
    let mut accumulator = 0u32;
    let mut bits = 0u8;
    let mut padding = 0u8;

    for &byte in input {
        if byte == b'=' {
            padding = padding.saturating_add(1);
            if padding > 2 {
                return Err(KittyError::InvalidPayload);
            }
            continue;
        }
        if padding > 0 {
            return Err(KittyError::InvalidPayload);
        }
        let value = base64_value(byte).ok_or(KittyError::InvalidPayload)? as u32;
        accumulator = (accumulator << 6) | value;
        bits += 6;
        while bits >= 8 {
            bits -= 8;
            if out.len() >= max_decoded {
                return Err(KittyError::PayloadTooLarge);
            }
            out.push(((accumulator >> bits) & 0xff) as u8);
            accumulator &= (1u32 << bits) - 1;
        }
    }

    // Unpadded tails of two or three sextets are permitted, but a lone sextet
    // cannot encode a byte. Unused bits must be zero and padding, when present,
    // must match the tail rather than silently discard malformed input.
    if bits == 6 || accumulator != 0 || !matches!((padding, bits), (0, _) | (1, 2) | (2, 4)) {
        return Err(KittyError::InvalidPayload);
    }
    Ok(out)
}

pub(crate) fn decode_base64_bytes(input: &[u8], max_decoded: usize) -> Option<Vec<u8>> {
    decode_base64(input, max_decoded).ok()
}

pub(crate) fn encode_base64_bytes(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let triple = ((b0 as u32) << 16) | ((b1 as u32) << 8) | b2 as u32;

        out.push(ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() >= 2 {
            out.push(ALPHABET[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() == 3 {
            out.push(ALPHABET[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn test_parse_apc(data: &[u8]) -> Result<(ControlData, Vec<u8>), &'static str> {
    parse_apc(data)
        .map(|command| (command.control, command.payload))
        .map_err(|err| err.message())
}

#[cfg(test)]
pub(super) fn test_decode_base64(
    input: &[u8],
    max_decoded: usize,
) -> Result<Vec<u8>, &'static str> {
    decode_base64(input, max_decoded).map_err(|err| err.message())
}

/// C3 test seam: drive `handle_command` with an intermediate (`m=1`) chunk of
/// `chunk_len` bytes appended onto a pending accumulation of `pending_len`
/// bytes, without round-tripping ~100 MB of base64 through the parser. Returns
/// the error message, or `None` when the append is accepted.
#[cfg(test)]
pub(super) fn test_intermediate_chunk_append(
    pending_len: usize,
    chunk_len: usize,
) -> Option<&'static str> {
    let mut state = KittyState {
        pending: Some(PendingTransmission {
            control: ControlData::default(),
            encoded_payload: vec![b'A'; pending_len],
        }),
    };
    let mut graphics = ImageScene::default();
    let command = Command {
        control: ControlData {
            more_chunks: true,
            ..ControlData::default()
        },
        payload: vec![b'A'; chunk_len],
    };
    handle_command(
        &mut state,
        &mut graphics,
        command,
        0,
        0,
        4,
        20,
        CellMetrics::default(),
        false,
    )
    .err()
    .map(|err| err.message())
}
