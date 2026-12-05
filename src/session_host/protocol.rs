// SPDX-License-Identifier: GPL-3.0-only
//! Versioned binary protocol for local session-host attach clients.

use std::fmt;
use std::io::{self, Read, Write};

use crate::core::{SNAPSHOT_FORMAT_VERSION, SNAPSHOT_PROTOCOL_VERSION};

pub const HOST_PROTOCOL_MAGIC: &[u8; 11] = b"ODYTTY-HOST";
pub const HOST_PROTOCOL_VERSION: u16 = 1;
pub const MAX_HANDSHAKE_STRING: usize = 4096;
pub const MAX_FRAME_LEN: usize = 64 * 1024 * 1024;
/// A client input frame is interactive terminal data, not a snapshot. Keep a
/// generous paste allowance while preventing one attached peer from allocating
/// the host-wide 64 MiB frame ceiling per message.
pub const MAX_CLIENT_INPUT_LEN: usize = 8 * 1024 * 1024;

/// Accepted-hello message a host sends to advertise the optional font-report
/// extension. Clients that predate it ignore an accepted hello's message, and
/// a client sends [`ClientFrame::FontReport`] only after seeing exactly this
/// token, so a host that does not know the frame is never sent it.
pub const FONT_REPORT_CAPABILITY: &str = "odytty-ext font-report-1";

/// Longest family name a font report may carry, in bytes.
pub const MAX_FONT_REPORT_FAMILY: usize = 256;
/// Smallest and largest logical font size a report may carry, in thousandths
/// of a pixel.
pub const MIN_FONT_REPORT_MILLIPX: u32 = 1_000;
pub const MAX_FONT_REPORT_MILLIPX: u32 = 4_096_000;

/// A live detached session as surfaced to the attach overlay and the `list`
/// CLI. This is a **pure data type** with no platform dependency, so it lives in
/// `protocol` (always compiled) rather than in `registry` (Unix-only): the
/// always-compiled attach overlay (`SessionAttachOverlay`) holds a
/// `Vec<ListedSession>`, which on Windows is simply always empty (the Unix-only
/// `registry::list_live_sessions` is the only producer). Keeping the type here
/// lets the overlay and the `list` formatter compile cross-platform while the
/// socket-backed data source stays `#[cfg(unix)]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedSession {
    pub id: String,
    pub name: String,
    pub state: &'static str,
    pub age_ms: u128,
    pub pane_count: usize,
}

#[derive(Debug)]
pub enum ProtocolError {
    Io(io::Error),
    BadMagic,
    InvalidStatus(u8),
    InvalidFrameKind(u8),
    FrameTooLarge {
        len: usize,
        max: usize,
    },
    StringTooLarge {
        len: usize,
        max: usize,
    },
    InvalidUtf8,
    InvalidPayload(&'static str),
    Rejected(String),
    /// A frame write made partial progress and then hit the bounded send
    /// timeout: the peer has a truncated frame on its wire and the stream is
    /// permanently desynced. Distinct from a zero-progress timeout (plain
    /// [`Self::Io`] with `WouldBlock`/`TimedOut`), which callers may safely
    /// treat as "frame not sent, stream still clean".
    TruncatedWrite {
        written: usize,
        len: usize,
    },
}

impl ProtocolError {
    pub fn is_disconnect(&self) -> bool {
        match self {
            Self::Io(error) => matches!(
                error.kind(),
                io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
            ),
            _ => false,
        }
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::BadMagic => write!(f, "bad session-host protocol magic"),
            Self::InvalidStatus(status) => write!(f, "invalid session-host status {status}"),
            Self::InvalidFrameKind(kind) => write!(f, "invalid session-host frame kind {kind}"),
            Self::FrameTooLarge { len, max } => {
                write!(f, "session-host frame too large: {len} > {max}")
            }
            Self::StringTooLarge { len, max } => {
                write!(f, "session-host string too large: {len} > {max}")
            }
            Self::InvalidUtf8 => write!(f, "session-host string is not valid UTF-8"),
            Self::InvalidPayload(name) => write!(f, "invalid {name} payload"),
            Self::Rejected(reason) => write!(f, "session-host rejected attach: {reason}"),
            Self::TruncatedWrite { written, len } => write!(
                f,
                "session-host frame write truncated by send timeout: {written} of {len} bytes sent, stream desynced"
            ),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<io::Error> for ProtocolError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientHello {
    pub host_protocol_version: u16,
    pub snapshot_format_version: u16,
    pub snapshot_protocol_version: u16,
    pub session_id: String,
}

impl ClientHello {
    pub fn current(session_id: impl Into<String>) -> Self {
        Self {
            host_protocol_version: HOST_PROTOCOL_VERSION,
            snapshot_format_version: SNAPSHOT_FORMAT_VERSION,
            snapshot_protocol_version: SNAPSHOT_PROTOCOL_VERSION,
            session_id: session_id.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelloStatus {
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostHello {
    pub status: HelloStatus,
    pub host_protocol_version: u16,
    pub snapshot_format_version: u16,
    pub snapshot_protocol_version: u16,
    pub message: String,
}

impl HostHello {
    pub fn accepted() -> Self {
        Self {
            status: HelloStatus::Accepted,
            host_protocol_version: HOST_PROTOCOL_VERSION,
            snapshot_format_version: SNAPSHOT_FORMAT_VERSION,
            snapshot_protocol_version: SNAPSHOT_PROTOCOL_VERSION,
            message: String::new(),
        }
    }

    /// An accepted hello advertising the optional font-report extension.
    pub fn accepted_with_font_report() -> Self {
        Self {
            message: FONT_REPORT_CAPABILITY.to_owned(),
            ..Self::accepted()
        }
    }

    /// Whether this accepted hello advertises exactly the font-report token.
    pub fn advertises_font_report(&self) -> bool {
        self.status == HelloStatus::Accepted && self.message == FONT_REPORT_CAPABILITY
    }

    pub fn rejected(message: impl Into<String>) -> Self {
        Self {
            status: HelloStatus::Rejected,
            host_protocol_version: HOST_PROTOCOL_VERSION,
            snapshot_format_version: SNAPSHOT_FORMAT_VERSION,
            snapshot_protocol_version: SNAPSHOT_PROTOCOL_VERSION,
            message: message.into(),
        }
    }

    pub fn into_result(self) -> Result<Self, ProtocolError> {
        match self.status {
            HelloStatus::Accepted => Ok(self),
            HelloStatus::Rejected => Err(ProtocolError::Rejected(self.message)),
        }
    }
}

pub fn versions_compatible(hello: &ClientHello) -> bool {
    hello.host_protocol_version == HOST_PROTOCOL_VERSION
        && hello.snapshot_format_version == SNAPSHOT_FORMAT_VERSION
        && hello.snapshot_protocol_version == SNAPSHOT_PROTOCOL_VERSION
}

pub fn write_client_hello(
    writer: &mut impl Write,
    hello: &ClientHello,
) -> Result<(), ProtocolError> {
    writer.write_all(HOST_PROTOCOL_MAGIC)?;
    write_u16(writer, hello.host_protocol_version)?;
    write_u16(writer, hello.snapshot_format_version)?;
    write_u16(writer, hello.snapshot_protocol_version)?;
    write_string(writer, &hello.session_id, MAX_HANDSHAKE_STRING)?;
    writer.flush()?;
    Ok(())
}

pub fn read_client_hello(reader: &mut impl Read) -> Result<ClientHello, ProtocolError> {
    read_magic(reader)?;
    let host_protocol_version = read_u16(reader)?;
    let snapshot_format_version = read_u16(reader)?;
    let snapshot_protocol_version = read_u16(reader)?;
    let session_id = read_string(reader, MAX_HANDSHAKE_STRING)?;
    Ok(ClientHello {
        host_protocol_version,
        snapshot_format_version,
        snapshot_protocol_version,
        session_id,
    })
}

pub fn write_host_hello(writer: &mut impl Write, hello: &HostHello) -> Result<(), ProtocolError> {
    writer.write_all(HOST_PROTOCOL_MAGIC)?;
    writer.write_all(&[match hello.status {
        HelloStatus::Accepted => 0,
        HelloStatus::Rejected => 1,
    }])?;
    write_u16(writer, hello.host_protocol_version)?;
    write_u16(writer, hello.snapshot_format_version)?;
    write_u16(writer, hello.snapshot_protocol_version)?;
    write_string(writer, &hello.message, MAX_HANDSHAKE_STRING)?;
    writer.flush()?;
    Ok(())
}

pub fn read_host_hello(reader: &mut impl Read) -> Result<HostHello, ProtocolError> {
    read_magic(reader)?;
    let mut status = [0u8; 1];
    reader.read_exact(&mut status)?;
    let status = match status[0] {
        0 => HelloStatus::Accepted,
        1 => HelloStatus::Rejected,
        value => return Err(ProtocolError::InvalidStatus(value)),
    };
    let host_protocol_version = read_u16(reader)?;
    let snapshot_format_version = read_u16(reader)?;
    let snapshot_protocol_version = read_u16(reader)?;
    let message = read_string(reader, MAX_HANDSHAKE_STRING)?;
    Ok(HostHello {
        status,
        host_protocol_version,
        snapshot_format_version,
        snapshot_protocol_version,
        message,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFrame {
    Snapshot(Vec<u8>),
    Output(Vec<u8>),
    Invalidate {
        render_revision: u64,
    },
    /// The host applied a resize (its own TIOCSWINSZ + model reflow) and the new
    /// grid dimensions must propagate to EVERY attached client, not just the one
    /// that requested it. Without this a peer's resize silently
    /// garbles the other clients' mirrors, which keep advancing at their old
    /// width against output the host formatted for the new width. Carries the
    /// post-resize dimensions plus the same `render_revision` an `Invalidate`
    /// would, so a client both resizes its mirror and repaints from one frame.
    ///
    /// Wire kind 6. A host built before this frame never emits it, so an older
    /// client attached to an older host is unaffected; a newer client attached
    /// to an older host simply never receives it (the mirror stays as-is, the
    /// pre-fix behavior). The only skew that drops a client is a newer host
    /// emitting kind 6 to an older client (a binary downgrade with a live host),
    /// which decodes as `InvalidFrameKind` -- the same accepted degradation the
    /// `ClientFrame::Shutdown` frame documents.
    Resized {
        columns: u32,
        rows: u32,
        render_revision: u64,
    },
    SessionExit {
        exit_code: Option<i32>,
    },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientFrame {
    Input(Vec<u8>),
    Resize {
        columns: u32,
        rows: u32,
    },
    Detach,
    /// Ask the host to terminate the whole session: reap the shell, exit the
    /// run loop, and unlink the socket + lock so the session disappears from the
    /// registry. Emitted by "kill session" from the manager (kind 104, empty
    /// payload). A host from an OLDER binary that predates this frame decodes it
    /// as [`ProtocolError::InvalidFrameKind`] and drops the client without dying -
    /// acceptable degradation; the idle timeout still reaps it.
    Shutdown,
    /// Optional extension (kind 105): the view's loaded primary family and
    /// logical font size in thousandths of a pixel, and whether the view has
    /// input focus. Sent only to a host that advertised
    /// [`FONT_REPORT_CAPABILITY`]; an older host would drop the client on the
    /// unknown kind.
    FontReport {
        focused: bool,
        size_millipx: u32,
        family: String,
    },
    /// Optional extension (kind 106, empty payload): the view no longer has a
    /// trustworthy font to report, so the host must stop answering font
    /// queries from its last report. Sent only to a host that advertised
    /// [`FONT_REPORT_CAPABILITY`], like [`ClientFrame::FontReport`].
    FontWithdraw,
}

pub fn write_host_frame(writer: &mut impl Write, frame: &HostFrame) -> Result<(), ProtocolError> {
    match frame {
        HostFrame::Snapshot(bytes) => write_frame(writer, 1, bytes),
        HostFrame::Output(bytes) => write_frame(writer, 2, bytes),
        HostFrame::Invalidate { render_revision } => {
            write_frame(writer, 3, &render_revision.to_be_bytes())
        }
        HostFrame::Resized {
            columns,
            rows,
            render_revision,
        } => {
            let mut payload = Vec::with_capacity(16);
            payload.extend_from_slice(&columns.to_be_bytes());
            payload.extend_from_slice(&rows.to_be_bytes());
            payload.extend_from_slice(&render_revision.to_be_bytes());
            write_frame(writer, 6, &payload)
        }
        HostFrame::SessionExit { exit_code } => {
            let mut payload = Vec::with_capacity(5);
            match exit_code {
                Some(code) => {
                    payload.push(1);
                    payload.extend_from_slice(&code.to_be_bytes());
                }
                None => payload.push(0),
            }
            write_frame(writer, 4, &payload)
        }
        HostFrame::Error(message) => write_frame(writer, 5, message.as_bytes()),
    }
}

pub fn read_host_frame(reader: &mut impl Read) -> Result<HostFrame, ProtocolError> {
    let (kind, payload) = read_frame(reader)?;
    decode_host_frame(kind, payload)
}

fn decode_host_frame(kind: u8, payload: Vec<u8>) -> Result<HostFrame, ProtocolError> {
    match kind {
        1 => Ok(HostFrame::Snapshot(payload)),
        2 => Ok(HostFrame::Output(payload)),
        3 => {
            if payload.len() != 8 {
                return Err(ProtocolError::InvalidPayload("invalidate"));
            }
            Ok(HostFrame::Invalidate {
                render_revision: u64::from_be_bytes(payload.try_into().expect("len checked")),
            })
        }
        6 => {
            if payload.len() != 16 {
                return Err(ProtocolError::InvalidPayload("resized"));
            }
            let columns = u32::from_be_bytes(payload[0..4].try_into().expect("len checked"));
            let rows = u32::from_be_bytes(payload[4..8].try_into().expect("len checked"));
            let render_revision =
                u64::from_be_bytes(payload[8..16].try_into().expect("len checked"));
            if !resized_dimensions_acceptable(columns, rows) {
                return Err(ProtocolError::InvalidPayload("resized"));
            }
            Ok(HostFrame::Resized {
                columns,
                rows,
                render_revision,
            })
        }
        4 => match payload.as_slice() {
            [0] => Ok(HostFrame::SessionExit { exit_code: None }),
            [1, a, b, c, d] => Ok(HostFrame::SessionExit {
                exit_code: Some(i32::from_be_bytes([*a, *b, *c, *d])),
            }),
            _ => Err(ProtocolError::InvalidPayload("session-exit")),
        },
        5 => Ok(HostFrame::Error(
            String::from_utf8(payload).map_err(|_| ProtocolError::InvalidUtf8)?,
        )),
        value => Err(ProtocolError::InvalidFrameKind(value)),
    }
}

pub fn write_client_frame(
    writer: &mut impl Write,
    frame: &ClientFrame,
) -> Result<(), ProtocolError> {
    match frame {
        ClientFrame::Input(bytes) => write_client_input(writer, bytes),
        ClientFrame::Resize { columns, rows } => {
            let mut payload = Vec::with_capacity(8);
            payload.extend_from_slice(&columns.to_be_bytes());
            payload.extend_from_slice(&rows.to_be_bytes());
            write_frame(writer, 102, &payload)
        }
        ClientFrame::Detach => write_frame(writer, 103, &[]),
        ClientFrame::Shutdown => write_frame(writer, 104, &[]),
        ClientFrame::FontReport {
            focused,
            size_millipx,
            family,
        } => {
            validate_font_report(family, *size_millipx)?;
            let mut payload = Vec::with_capacity(7 + family.len());
            payload.push(u8::from(*focused));
            payload.extend_from_slice(&size_millipx.to_be_bytes());
            payload.extend_from_slice(&(family.len() as u16).to_be_bytes());
            payload.extend_from_slice(family.as_bytes());
            write_frame(writer, 105, &payload)
        }
        ClientFrame::FontWithdraw => write_frame(writer, 106, &[]),
    }
}

/// Whether a font report is within the wire bounds: a non-empty control-free
/// family up to [`MAX_FONT_REPORT_FAMILY`] bytes and a size in range.
pub fn validate_font_report(family: &str, size_millipx: u32) -> Result<(), ProtocolError> {
    if family.is_empty()
        || family.len() > MAX_FONT_REPORT_FAMILY
        || family.chars().any(char::is_control)
        || !(MIN_FONT_REPORT_MILLIPX..=MAX_FONT_REPORT_MILLIPX).contains(&size_millipx)
    {
        return Err(ProtocolError::InvalidPayload("font report"));
    }
    Ok(())
}

/// Write one `Input` frame straight from a borrowed payload. The length is
/// validated against [`MAX_CLIENT_INPUT_LEN`] before any buffer is built or any
/// byte reaches the wire, so an oversized input is refused without allocation
/// and leaves the stream framing-clean.
pub fn write_client_input(writer: &mut impl Write, bytes: &[u8]) -> Result<(), ProtocolError> {
    validate_client_frame_len(101, bytes.len())?;
    write_frame(writer, 101, bytes)
}

pub fn read_client_frame(reader: &mut impl Read) -> Result<ClientFrame, ProtocolError> {
    let mut header = [0u8; FRAME_HEADER_LEN];
    reader.read_exact(&mut header)?;
    let kind = header[0];
    let len = u32::from_be_bytes(header[1..5].try_into().expect("header is 5 bytes")) as usize;
    validate_client_frame_len(kind, len)?;
    let mut payload = vec![0; len];
    reader.read_exact(&mut payload)?;
    decode_client_frame(kind, payload)
}

fn validate_client_frame_len(kind: u8, len: usize) -> Result<(), ProtocolError> {
    let expected = match kind {
        101 => {
            if len > MAX_CLIENT_INPUT_LEN {
                return Err(ProtocolError::FrameTooLarge {
                    len,
                    max: MAX_CLIENT_INPUT_LEN,
                });
            }
            return Ok(());
        }
        102 => 8,
        103 | 104 | 106 => 0,
        105 => {
            // flags + size + family length, then at most the family bytes.
            if (7..=7 + MAX_FONT_REPORT_FAMILY).contains(&len) {
                return Ok(());
            }
            return Err(ProtocolError::InvalidPayload("font report"));
        }
        value => return Err(ProtocolError::InvalidFrameKind(value)),
    };
    if len == expected {
        Ok(())
    } else {
        Err(ProtocolError::InvalidPayload(match kind {
            102 => "resize",
            103 => "detach",
            104 => "shutdown",
            106 => "font withdraw",
            _ => unreachable!("validated client frame kind"),
        }))
    }
}

/// Interpret a raw `(kind, payload)` pair as a [`ClientFrame`]. Shared by the
/// blocking [`read_client_frame`] and the poll-with-timeout [`ClientFrameReader`].
fn decode_client_frame(kind: u8, payload: Vec<u8>) -> Result<ClientFrame, ProtocolError> {
    match kind {
        101 => Ok(ClientFrame::Input(payload)),
        102 => {
            if payload.len() != 8 {
                return Err(ProtocolError::InvalidPayload("resize"));
            }
            let columns = u32::from_be_bytes(payload[0..4].try_into().expect("len checked"));
            let rows = u32::from_be_bytes(payload[4..8].try_into().expect("len checked"));
            Ok(ClientFrame::Resize { columns, rows })
        }
        103 if payload.is_empty() => Ok(ClientFrame::Detach),
        103 => Err(ProtocolError::InvalidPayload("detach")),
        104 if payload.is_empty() => Ok(ClientFrame::Shutdown),
        104 => Err(ProtocolError::InvalidPayload("shutdown")),
        105 => decode_font_report(&payload),
        106 if payload.is_empty() => Ok(ClientFrame::FontWithdraw),
        106 => Err(ProtocolError::InvalidPayload("font withdraw")),
        value => Err(ProtocolError::InvalidFrameKind(value)),
    }
}

fn decode_font_report(payload: &[u8]) -> Result<ClientFrame, ProtocolError> {
    const BAD: ProtocolError = ProtocolError::InvalidPayload("font report");
    if payload.len() < 7 {
        return Err(BAD);
    }
    let focused = match payload[0] {
        0 => false,
        1 => true,
        _ => return Err(BAD),
    };
    let size_millipx = u32::from_be_bytes(payload[1..5].try_into().expect("len checked"));
    let family_len = u16::from_be_bytes(payload[5..7].try_into().expect("len checked")) as usize;
    if payload.len() != 7 + family_len {
        return Err(BAD);
    }
    let family = std::str::from_utf8(&payload[7..]).map_err(|_| BAD)?;
    validate_font_report(family, size_millipx)?;
    Ok(ClientFrame::FontReport {
        focused,
        size_millipx,
        family: family.to_owned(),
    })
}

fn read_magic(reader: &mut impl Read) -> Result<(), ProtocolError> {
    let mut magic = [0u8; HOST_PROTOCOL_MAGIC.len()];
    reader.read_exact(&mut magic)?;
    if &magic == HOST_PROTOCOL_MAGIC {
        Ok(())
    } else {
        Err(ProtocolError::BadMagic)
    }
}

fn write_frame(writer: &mut impl Write, kind: u8, payload: &[u8]) -> Result<(), ProtocolError> {
    if payload.len() > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge {
            len: payload.len(),
            max: MAX_FRAME_LEN,
        });
    }
    // One contiguous buffer: with a send timeout armed on the socket (both
    // attach directions), three separate header/payload writes could time out
    // between them and leave a truncated frame that desyncs the peer's
    // parser. A single buffered write narrows that window to the one
    // unavoidable partial-write case inside the kernel.
    let mut frame = Vec::with_capacity(1 + 4 + payload.len());
    frame.push(kind);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    // Manual write loop instead of `write_all`: `write_all` discards HOW MUCH
    // was written before an error, but that distinction is load-bearing here.
    // A send timeout with zero progress leaves the stream clean (nothing on
    // the wire; callers may drop the frame and retry later), while a timeout
    // AFTER partial progress leaves a truncated frame on the peer's wire -
    // the stream is permanently desynced and must be torn down, so it
    // surfaces as the distinct [`ProtocolError::TruncatedWrite`] that no
    // caller treats as transient.
    let mut written = 0;
    while written < frame.len() {
        match writer.write(&frame[written..]) {
            Ok(0) => {
                return Err(ProtocolError::Io(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "session-host stream accepted no bytes",
                )));
            }
            Ok(n) => written += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if written > 0
                    && matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
            {
                return Err(ProtocolError::TruncatedWrite {
                    written,
                    len: frame.len(),
                });
            }
            Err(error) => return Err(ProtocolError::Io(error)),
        }
    }
    writer.flush()?;
    Ok(())
}

fn read_frame(reader: &mut impl Read) -> Result<(u8, Vec<u8>), ProtocolError> {
    let mut kind = [0u8; 1];
    reader.read_exact(&mut kind)?;
    let len = read_u32(reader)? as usize;
    if len > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge {
            len,
            max: MAX_FRAME_LEN,
        });
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok((kind[0], payload))
}

/// Wire size of a frame header: 1-byte kind + 4-byte big-endian payload length.
const FRAME_HEADER_LEN: usize = 5;

/// Stateful, resumable host-frame reader for **poll-with-timeout** callers.
///
/// The stateless [`read_host_frame`] frames with sequential `read_exact` calls,
/// and `std::io::Read::read_exact` DISCARDS the bytes it already consumed when it
/// errors partway through a buffer - e.g. when `SO_RCVTIMEO` fires mid-frame. A
/// caller that treats the timeout as "no frame yet" and retries on the same
/// stream then parses leftover payload bytes as a fresh frame header, silently
/// and permanently desyncing the stream. The stateless path is safe only for a
/// blocking reader with no read timeout, where `read_exact` waits for the whole
/// payload.
///
/// This reader keeps partial progress across calls: a `WouldBlock`/`TimedOut`
/// error preserves every byte read so far, and the next call resumes exactly
/// where the previous one left off, so the poll-retry pattern is correct. After
/// any error **other** than `WouldBlock`/`TimedOut` the stream is undefined
/// mid-frame (exactly as with the stateless path) and the reader must be
/// discarded together with the stream.
#[derive(Debug, Default)]
pub struct HostFrameReader {
    header: [u8; FRAME_HEADER_LEN],
    header_filled: usize,
    header_complete: bool,
    declared_len: usize,
    payload: Vec<u8>,
}

impl HostFrameReader {
    /// Read (or resume reading) one host frame. On `WouldBlock`/`TimedOut` the
    /// partial frame is retained and a later call resumes it.
    pub fn read(&mut self, reader: &mut impl Read) -> Result<HostFrame, ProtocolError> {
        let (kind, payload) = self.read_raw(reader)?;
        decode_host_frame(kind, payload)
    }

    fn read_raw(&mut self, reader: &mut impl Read) -> Result<(u8, Vec<u8>), ProtocolError> {
        while self.header_filled < FRAME_HEADER_LEN {
            let count = read_nonzero(reader, &mut self.header[self.header_filled..])?;
            self.header_filled += count;
            if self.header_filled == FRAME_HEADER_LEN {
                let len =
                    u32::from_be_bytes(self.header[1..5].try_into().expect("header is 5 bytes"))
                        as usize;
                if len > MAX_FRAME_LEN {
                    // Fatal for the stream; reset so the reader is not left with
                    // a header that has no matching payload buffer.
                    self.reset();
                    return Err(ProtocolError::FrameTooLarge {
                        len,
                        max: MAX_FRAME_LEN,
                    });
                }
                self.declared_len = len;
                self.header_complete = true;
                self.payload = Vec::new();
            }
        }
        // Grow the payload only as bytes actually arrive (capped per read), like
        // `ClientFrameReader`, so a host that declares a near-`MAX_FRAME_LEN`
        // payload and then withholds the body never forces this attach client to
        // hold a ~64 MiB zeroed allocation while it waits.
        while self.payload.len() < self.declared_len {
            let start = self.payload.len();
            let want = (self.declared_len - start).min(CLIENT_PAYLOAD_GROWTH_CHUNK);
            self.payload.resize(start + want, 0);
            match read_nonzero(reader, &mut self.payload[start..start + want]) {
                Ok(count) => self.payload.truncate(start + count),
                Err(error) => {
                    // Keep only the bytes genuinely read; drop this chunk's
                    // speculative tail so resume state stays exact.
                    self.payload.truncate(start);
                    return Err(error);
                }
            }
        }
        let kind = self.header[0];
        let payload = std::mem::take(&mut self.payload);
        self.reset();
        Ok((kind, payload))
    }

    fn reset(&mut self) {
        self.header_filled = 0;
        self.header_complete = false;
        self.declared_len = 0;
        self.payload = Vec::new();
    }
}

/// Largest payload slice grown per read by [`ClientFrameReader`]. The declared
/// frame length is honoured incrementally in chunks of this size, so a client
/// that announces a near-`MAX_FRAME_LEN` payload but withholds the body never
/// forces a large up-front allocation.
const CLIENT_PAYLOAD_GROWTH_CHUNK: usize = 64 * 1024;

/// Outcome of a single non-blocking client-frame read.
#[derive(Debug)]
pub enum ClientFramePoll {
    /// A whole frame was received and decoded.
    Frame(ClientFrame),
    /// The read timed out (or would block) while a frame was only partially
    /// received. The caller may bound how long a frame is allowed to stay in
    /// this state before reclaiming the connection.
    PartialTimeout,
    /// The read timed out (or would block) with no frame in progress - the peer
    /// is simply idle between frames, which is legitimate and must not detach.
    IdleTimeout,
}

/// Stateful, resumable **client**-frame reader for poll-with-timeout callers.
///
/// The per-client host reader must stay attached through arbitrary idle periods
/// (a user who is not typing) yet must not let a peer that starts a frame and
/// then withholds the rest wedge the reader thread and its slot forever. This
/// reader distinguishes the two: a timeout with no bytes buffered reports
/// [`ClientFramePoll::IdleTimeout`] (keep waiting), while a timeout mid-frame
/// reports [`ClientFramePoll::PartialTimeout`] (a stall the host can bound).
/// Partial progress is retained across calls exactly like [`HostFrameReader`],
/// so a `WouldBlock`/`TimedOut` never desyncs the stream.
#[derive(Debug, Default)]
pub struct ClientFrameReader {
    header: [u8; FRAME_HEADER_LEN],
    header_filled: usize,
    header_complete: bool,
    declared_len: usize,
    payload: Vec<u8>,
}

impl ClientFrameReader {
    /// Read (or resume reading) one client frame. Returns a decoded frame, or a
    /// timeout variant that tells the caller whether a frame is mid-flight.
    pub fn read(&mut self, reader: &mut impl Read) -> Result<ClientFramePoll, ProtocolError> {
        match self.read_raw(reader) {
            Ok((kind, payload)) => decode_client_frame(kind, payload).map(ClientFramePoll::Frame),
            Err(ProtocolError::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if self.in_progress() {
                    Ok(ClientFramePoll::PartialTimeout)
                } else {
                    Ok(ClientFramePoll::IdleTimeout)
                }
            }
            Err(error) => Err(error),
        }
    }

    /// Whether any bytes of a frame are currently buffered.
    fn in_progress(&self) -> bool {
        self.header_filled > 0 || self.header_complete
    }

    fn read_raw(&mut self, reader: &mut impl Read) -> Result<(u8, Vec<u8>), ProtocolError> {
        while self.header_filled < FRAME_HEADER_LEN {
            let count = read_nonzero(reader, &mut self.header[self.header_filled..])?;
            self.header_filled += count;
            if self.header_filled == FRAME_HEADER_LEN {
                let kind = self.header[0];
                let len =
                    u32::from_be_bytes(self.header[1..5].try_into().expect("header is 5 bytes"))
                        as usize;
                if let Err(error) = validate_client_frame_len(kind, len) {
                    self.reset();
                    return Err(error);
                }
                self.declared_len = len;
                self.header_complete = true;
                self.payload = Vec::new();
            }
        }
        // Grow the payload only as bytes actually arrive (capped per read), so a
        // withheld body never reserves the whole declared length up front.
        while self.payload.len() < self.declared_len {
            let start = self.payload.len();
            let want = (self.declared_len - start).min(CLIENT_PAYLOAD_GROWTH_CHUNK);
            self.payload.resize(start + want, 0);
            match read_nonzero(reader, &mut self.payload[start..start + want]) {
                Ok(count) => self.payload.truncate(start + count),
                Err(error) => {
                    // Keep only the bytes genuinely read; drop this chunk's
                    // speculative tail so resume state stays exact.
                    self.payload.truncate(start);
                    return Err(error);
                }
            }
        }
        let kind = self.header[0];
        let payload = std::mem::take(&mut self.payload);
        self.reset();
        Ok((kind, payload))
    }

    fn reset(&mut self) {
        self.header_filled = 0;
        self.header_complete = false;
        self.declared_len = 0;
        self.payload = Vec::new();
    }
}

/// One `read` into `buf`, retrying `Interrupted` (as `read_exact` does) and
/// mapping a zero-byte read to `UnexpectedEof`. `buf` is never empty here.
fn read_nonzero(reader: &mut impl Read, buf: &mut [u8]) -> Result<usize, ProtocolError> {
    loop {
        match reader.read(buf) {
            Ok(0) => {
                return Err(ProtocolError::Io(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "failed to fill whole buffer",
                )));
            }
            Ok(count) => return Ok(count),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(ProtocolError::Io(error)),
        }
    }
}

fn write_string(writer: &mut impl Write, value: &str, max: usize) -> Result<(), ProtocolError> {
    let bytes = value.as_bytes();
    if bytes.len() > max {
        return Err(ProtocolError::StringTooLarge {
            len: bytes.len(),
            max,
        });
    }
    write_u32(writer, bytes.len() as u32)?;
    writer.write_all(bytes)?;
    Ok(())
}

fn read_string(reader: &mut impl Read, max: usize) -> Result<String, ProtocolError> {
    let len = read_u32(reader)? as usize;
    if len > max {
        return Err(ProtocolError::StringTooLarge { len, max });
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|_| ProtocolError::InvalidUtf8)
}

fn write_u16(writer: &mut impl Write, value: u16) -> Result<(), ProtocolError> {
    writer.write_all(&value.to_be_bytes())?;
    Ok(())
}

fn write_u32(writer: &mut impl Write, value: u32) -> Result<(), ProtocolError> {
    writer.write_all(&value.to_be_bytes())?;
    Ok(())
}

fn read_u16(reader: &mut impl Read) -> Result<u16, ProtocolError> {
    let mut bytes = [0u8; 2];
    reader.read_exact(&mut bytes)?;
    Ok(u16::from_be_bytes(bytes))
}

fn read_u32(reader: &mut impl Read) -> Result<u32, ProtocolError> {
    let mut bytes = [0u8; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

/// Upper bound on client-supplied resize dimensions. The wire protocol carries
/// raw `u32` columns/rows and the socket is reachable by any same-user process,
/// so the host must not trust them: unclamped, a hostile `Resize` frame
/// (e.g. `0xFFFFFFFF × 0xFFFFFFFF`) drives `Terminal::resize` into a
/// multi-exabyte grid allocation that aborts the host and kills the session for
/// every attached client. 4096 columns/rows comfortably exceeds any real
/// display while keeping the worst-case grid a few hundred MB. The per-axis
/// bound alone is not enough: 4096 x 4096 is ~16.7M visible cells, four times
/// the default snapshot decoder's total-cell cap, so an accepted resize could
/// make the host emit snapshots its own consumers reject. Resizes are therefore
/// also clamped to the total-cell budget derived from the decoder caps
/// ([`SnapshotEnvelopeCaps::max_self_decodable_visible_cells`]).
pub(crate) const MAX_CLIENT_RESIZE_DIM: usize = 4096;

/// Clamp untrusted wire dimensions to the model bound. The socket is reachable
/// by any same-user process, so raw `u32` columns/rows must be bounded before a
/// resize allocates the grid. Beyond the per-axis bound, the total cell count
/// is clamped to the largest visible grid the default snapshot decoder is
/// guaranteed to accept: a grid past that budget would make every future
/// snapshot of this session undecodable for its own attach/CLI consumers.
/// Rows give way (columns are kept) because a shell reflows to narrow heights
/// far more gracefully than to sub-width columns.
pub(crate) fn clamp_client_dimensions(columns: u32, rows: u32) -> crate::core::Dimensions {
    let columns = (columns as usize).min(MAX_CLIENT_RESIZE_DIM);
    let rows = (rows as usize).min(MAX_CLIENT_RESIZE_DIM);
    let budget = crate::core::SnapshotEnvelopeCaps::default().max_self_decodable_visible_cells();
    let rows = match columns.checked_mul(rows) {
        Some(cells) if cells <= budget => rows,
        _ => (budget / columns.max(1)).clamp(1, rows),
    };
    crate::core::Dimensions::new(columns, rows)
}

/// Whether host-announced `Resized` dimensions are ones the host can have
/// applied: [`clamp_client_dimensions`] leaves them unchanged. The host only
/// ever resizes to clamped dimensions, so anything else on the wire is a
/// malformed or hostile frame and is refused at decode, before a client
/// mirror allocates a grid for it. Zero dimensions pass (the consumer ignores
/// them).
fn resized_dimensions_acceptable(columns: u32, rows: u32) -> bool {
    if columns == 0 || rows == 0 {
        return true;
    }
    let clamped = clamp_client_dimensions(columns, rows);
    clamped.columns == columns as usize && clamped.rows == rows as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client_roundtrip(frame: &ClientFrame) -> ClientFrame {
        let mut buffer = Vec::new();
        write_client_frame(&mut buffer, frame).expect("write client frame");
        read_client_frame(&mut buffer.as_slice()).expect("read client frame")
    }

    #[test]
    fn shutdown_client_frame_round_trips() {
        assert_eq!(
            client_roundtrip(&ClientFrame::Shutdown),
            ClientFrame::Shutdown
        );
    }

    #[test]
    fn detach_client_frame_round_trips() {
        // Sibling of the Shutdown frame; the empty-payload kinds must not alias.
        assert_eq!(client_roundtrip(&ClientFrame::Detach), ClientFrame::Detach);
    }

    #[test]
    fn client_input_length_has_its_own_boundary() {
        assert!(validate_client_frame_len(101, MAX_CLIENT_INPUT_LEN).is_ok());
        assert!(matches!(
            validate_client_frame_len(101, MAX_CLIENT_INPUT_LEN + 1),
            Err(ProtocolError::FrameTooLarge { len, max })
                if len == MAX_CLIENT_INPUT_LEN + 1 && max == MAX_CLIENT_INPUT_LEN
        ));
    }

    #[test]
    fn client_reader_rejects_an_oversized_input_from_its_header() {
        let mut header = vec![101];
        header.extend_from_slice(&((MAX_CLIENT_INPUT_LEN as u32) + 1).to_be_bytes());

        let mut blocking = header.as_slice();
        assert!(matches!(
            read_client_frame(&mut blocking),
            Err(ProtocolError::FrameTooLarge { .. })
        ));

        let mut resumable = ClientFrameReader::default();
        let mut input = header.as_slice();
        assert!(matches!(
            resumable.read(&mut input),
            Err(ProtocolError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn shutdown_kind_with_payload_is_invalid() {
        // Hand-craft a kind-104 frame carrying a byte; the empty-payload guard
        // (mirroring Detach) must reject it rather than mis-decode.
        let mut buffer = Vec::new();
        write_frame(&mut buffer, 104, b"x").expect("write frame");
        let err = read_client_frame(&mut buffer.as_slice()).expect_err("payload must be rejected");
        assert!(matches!(err, ProtocolError::InvalidPayload("shutdown")));
    }

    /// A scripted `Write`: accepts a fixed byte budget then reports the
    /// bounded send timeout, modeling `SO_SNDTIMEO` firing after a partial
    /// kernel write. Deterministic - no sockets, no sleeps.
    struct StallingWriter {
        accept: usize,
        written: Vec<u8>,
    }

    impl Write for StallingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.accept == 0 {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "send timeout"));
            }
            let n = buf.len().min(self.accept);
            self.accept -= n;
            self.written.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn zero_progress_send_timeout_stays_plain_io() {
        // Nothing accepted before the timeout: the stream is framing-clean,
        // so the error must remain the plain transient Io kind callers may
        // treat as "frame not sent, drop and continue".
        let mut writer = StallingWriter {
            accept: 0,
            written: Vec::new(),
        };
        let err = write_frame(&mut writer, 101, b"payload").expect_err("must time out");
        assert!(matches!(
            err,
            ProtocolError::Io(e) if e.kind() == io::ErrorKind::WouldBlock
        ));
        assert!(writer.written.is_empty(), "nothing may reach the wire");
    }

    #[test]
    fn partial_progress_send_timeout_is_truncated_write() {
        // Three bytes of the 12-byte frame (1 kind + 4 length + 7 payload)
        // land before the timeout: the peer's wire holds a truncated frame,
        // so the distinct fatal variant must surface with the progress count.
        let mut writer = StallingWriter {
            accept: 3,
            written: Vec::new(),
        };
        let err = write_frame(&mut writer, 101, b"payload").expect_err("must time out");
        assert!(matches!(
            err,
            ProtocolError::TruncatedWrite {
                written: 3,
                len: 12
            }
        ));
        assert_eq!(writer.written.len(), 3);
    }

    #[test]
    fn resize_frame_partial_write_is_truncated_write() {
        let mut writer = StallingWriter {
            accept: 3,
            written: Vec::new(),
        };
        let err = write_client_frame(
            &mut writer,
            &ClientFrame::Resize {
                columns: 80,
                rows: 24,
            },
        )
        .expect_err("partial resize write must time out");
        assert!(matches!(err, ProtocolError::TruncatedWrite { .. }));
    }

    #[test]
    fn detach_frame_partial_write_is_truncated_write() {
        let mut writer = StallingWriter {
            accept: 2,
            written: Vec::new(),
        };
        let err = write_client_frame(&mut writer, &ClientFrame::Detach)
            .expect_err("partial detach write must time out");
        assert!(matches!(err, ProtocolError::TruncatedWrite { .. }));
    }

    #[test]
    fn unknown_client_frame_kind_errors_without_panicking() {
        // Version-skew safety: an unknown kind decodes to InvalidFrameKind, never
        // a panic, so a reader thread can drop the client cleanly.
        let mut buffer = Vec::new();
        write_frame(&mut buffer, 200, &[]).expect("write frame");
        let err = read_client_frame(&mut buffer.as_slice()).expect_err("unknown kind must error");
        assert!(matches!(err, ProtocolError::InvalidFrameKind(200)));
    }

    /// A scripted `Read`: replays a fixed sequence of byte chunks and
    /// `WouldBlock` timeouts, modeling a socket with `SO_RCVTIMEO` whose peer
    /// stalls mid-frame. Deterministic - no sockets, no sleeps.
    enum Step {
        Bytes(Vec<u8>),
        Timeout,
    }

    struct ScriptedReader {
        steps: std::collections::VecDeque<Step>,
    }

    impl Read for ScriptedReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.steps.front_mut() {
                None => Ok(0), // EOF
                Some(Step::Timeout) => {
                    self.steps.pop_front();
                    Err(io::Error::from(io::ErrorKind::WouldBlock))
                }
                Some(Step::Bytes(bytes)) => {
                    let count = bytes.len().min(buf.len());
                    buf[..count].copy_from_slice(&bytes[..count]);
                    bytes.drain(..count);
                    if bytes.is_empty() {
                        self.steps.pop_front();
                    }
                    Ok(count)
                }
            }
        }
    }

    fn encoded_host_frame(frame: &HostFrame) -> Vec<u8> {
        let mut bytes = Vec::new();
        write_host_frame(&mut bytes, frame).expect("encode host frame");
        bytes
    }

    fn is_would_block(err: &ProtocolError) -> bool {
        matches!(err, ProtocolError::Io(error) if error.kind() == io::ErrorKind::WouldBlock)
    }

    #[test]
    fn host_frame_reader_does_not_allocate_full_declared_length_up_front() {
        let declared = MAX_FRAME_LEN - 16;
        let mut header = vec![2u8]; // Output kind
        header.extend_from_slice(&(declared as u32).to_be_bytes());
        let mut reader = ScriptedReader {
            steps: [Step::Bytes(header), Step::Timeout].into(),
        };
        let mut frame_reader = HostFrameReader::default();
        let err = frame_reader
            .read(&mut reader)
            .expect_err("withheld body must time out");
        assert!(is_would_block(&err), "expected WouldBlock, got {err:?}");
        assert!(
            frame_reader.payload.capacity() <= CLIENT_PAYLOAD_GROWTH_CHUNK,
            "HostFrameReader reserved {} bytes for a withheld near-max frame; cap is {}",
            frame_reader.payload.capacity(),
            CLIENT_PAYLOAD_GROWTH_CHUNK
        );
    }

    #[test]
    fn client_frame_reader_does_not_allocate_full_declared_length_up_front() {
        // A valid large Input length under the client cap, then withhold the
        // body: the reader must grow incrementally, not reserve it all.
        let declared = CLIENT_PAYLOAD_GROWTH_CHUNK * 4;
        let mut header = vec![101u8];
        header.extend_from_slice(&(declared as u32).to_be_bytes());
        let mut reader = ScriptedReader {
            steps: [Step::Bytes(header), Step::Timeout].into(),
        };
        let mut frame_reader = ClientFrameReader::default();
        let poll = frame_reader
            .read(&mut reader)
            .expect("timeout mid-frame is a poll outcome");
        assert!(
            matches!(poll, ClientFramePoll::PartialTimeout),
            "expected PartialTimeout, got {poll:?}"
        );
        assert!(
            frame_reader.payload.capacity() <= CLIENT_PAYLOAD_GROWTH_CHUNK,
            "ClientFrameReader reserved {} bytes; cap is {}",
            frame_reader.payload.capacity(),
            CLIENT_PAYLOAD_GROWTH_CHUNK
        );
    }

    /// A `Resized` frame naming dimensions the host could never have applied
    /// (past the per-axis or total-cell bound) is refused at decode, before a
    /// client mirror allocates a grid; every clamped size still decodes.
    #[test]
    fn resized_host_frame_outside_the_resize_bound_is_refused_at_decode() {
        let resized = |columns: u32, rows: u32| {
            let mut payload = Vec::with_capacity(16);
            payload.extend_from_slice(&columns.to_be_bytes());
            payload.extend_from_slice(&rows.to_be_bytes());
            payload.extend_from_slice(&7u64.to_be_bytes());
            decode_host_frame(6, payload)
        };
        let max = MAX_CLIENT_RESIZE_DIM as u32;
        for (columns, rows) in [
            (u32::MAX, u32::MAX),
            (max + 1, 10),
            (10, max + 1),
            (max, max),
        ] {
            assert!(
                matches!(
                    resized(columns, rows),
                    Err(ProtocolError::InvalidPayload("resized"))
                ),
                "{columns}x{rows}"
            );
        }
        for (columns, rows) in [(80, 24), (0, 0), (max, 1)] {
            assert!(resized(columns, rows).is_ok(), "{columns}x{rows}");
        }
        let clamped = clamp_client_dimensions(u32::MAX, u32::MAX);
        assert!(resized(clamped.columns as u32, clamped.rows as u32).is_ok());
    }

    /// Regression: the `Resized` host frame round-trips its
    /// dimensions and render revision through the wire codec, and an older
    /// client (one that predates kind 6) rejects it as an unknown frame kind
    /// rather than misdecoding it as another frame.
    #[test]
    fn resized_host_frame_round_trips_and_is_rejected_by_older_decoders() {
        let frame = HostFrame::Resized {
            columns: 120,
            rows: 40,
            render_revision: 987_654_321,
        };
        let bytes = encoded_host_frame(&frame);
        let mut cursor = io::Cursor::new(bytes.clone());
        assert_eq!(read_host_frame(&mut cursor).expect("decode resized"), frame);
        // Wire kind 6, 16-byte payload (u32 columns + u32 rows + u64 revision).
        assert_eq!(bytes[0], 6, "resized frame is wire kind 6");
        // A wrong-length payload is a hard decode error, never a silent partial.
        assert!(matches!(
            decode_host_frame(6, vec![0u8; 15]),
            Err(ProtocolError::InvalidPayload("resized"))
        ));
        // An older decoder with no arm for kind 6 rejects it as an unknown kind
        // rather than misreading it (models a binary-downgrade skew).
        let mut unknown = bytes.clone();
        unknown[0] = 200;
        let mut cursor = io::Cursor::new(unknown);
        assert!(matches!(
            read_host_frame(&mut cursor),
            Err(ProtocolError::InvalidFrameKind(200))
        ));
    }

    /// Regression: a read timeout firing mid-frame must not desync
    /// the stream. The stateless reader loses the bytes `read_exact` already
    /// consumed and the retry decodes leftover payload as a frame header; the
    /// resumable reader keeps partial progress, so the poll-retry pattern
    /// yields both frames intact.
    #[test]
    fn host_frame_reader_resumes_after_mid_frame_timeout() {
        let first = HostFrame::Output(b"FIRSThALF!".to_vec());
        let second = HostFrame::Invalidate { render_revision: 7 };
        let first_bytes = encoded_host_frame(&first);
        // Stall points: mid-header (after 3 of 5 header bytes) and mid-payload
        // (after 5 of 10 payload bytes) - both read_exact loss sites.
        let mut reader = ScriptedReader {
            steps: [
                Step::Bytes(first_bytes[..3].to_vec()),
                Step::Timeout,
                Step::Bytes(first_bytes[3..10].to_vec()),
                Step::Timeout,
                Step::Bytes(first_bytes[10..].to_vec()),
                Step::Bytes(encoded_host_frame(&second)),
            ]
            .into(),
        };
        let mut frames = Vec::new();
        let mut timeouts = 0;
        let mut frame_reader = HostFrameReader::default();
        while frames.len() < 2 {
            match frame_reader.read(&mut reader) {
                Ok(frame) => frames.push(frame),
                Err(err) if is_would_block(&err) => timeouts += 1,
                Err(err) => panic!("desync: {err}"),
            }
        }
        assert_eq!(timeouts, 2, "both scripted mid-frame timeouts must fire");
        assert_eq!(frames, vec![first, second]);
    }

    /// The same script against the stateless `read_host_frame` poll pattern
    /// documents WHY the resumable reader exists: the retry after a mid-frame
    /// timeout mis-parses leftover bytes. Guards against someone "simplifying"
    /// a poll site back to the free function.
    #[test]
    fn stateless_read_host_frame_desyncs_on_mid_frame_timeout() {
        let first_bytes = encoded_host_frame(&HostFrame::Output(b"FIRSThALF!".to_vec()));
        let mut reader = ScriptedReader {
            steps: [
                Step::Bytes(first_bytes[..10].to_vec()),
                Step::Timeout,
                Step::Bytes(first_bytes[10..].to_vec()),
            ]
            .into(),
        };
        let mut outcome = Vec::new();
        for _ in 0..4 {
            match read_host_frame(&mut reader) {
                Ok(frame) => outcome.push(Ok(frame)),
                Err(err) if is_would_block(&err) => continue,
                Err(err) => {
                    outcome.push(Err(err));
                    break;
                }
            }
        }
        // The retry parsed payload bytes "hALF!" as a frame header: kind 0x68
        // ('h') with a bogus multi-GB length - never the real Output frame.
        assert!(
            matches!(
                outcome.as_slice(),
                [Err(ProtocolError::FrameTooLarge { .. })]
                    | [Err(ProtocolError::InvalidFrameKind(_))]
                    | [Err(ProtocolError::Io(_))]
            ),
            "stateless poll must desync (got {outcome:?})"
        );
    }

    /// An oversized frame length is fatal but must leave the reader reset, not
    /// holding a header with no payload buffer.
    #[test]
    fn host_frame_reader_rejects_oversized_frame_and_resets() {
        let mut bytes = vec![2u8];
        bytes.extend_from_slice(&((MAX_FRAME_LEN as u32) + 1).to_be_bytes());
        let follow_on = encoded_host_frame(&HostFrame::Output(b"ok".to_vec()));
        let mut reader = ScriptedReader {
            steps: [Step::Bytes(bytes), Step::Bytes(follow_on)].into(),
        };
        let mut frame_reader = HostFrameReader::default();
        let err = frame_reader
            .read(&mut reader)
            .expect_err("oversized frame must be rejected");
        assert!(matches!(err, ProtocolError::FrameTooLarge { .. }));
        // After the fatal error the reader starts a fresh frame (the stream is
        // undefined per the docs, but the reader's own state must be clean).
        let frame = frame_reader.read(&mut reader).expect("fresh frame decodes");
        assert_eq!(frame, HostFrame::Output(b"ok".to_vec()));
    }
}
