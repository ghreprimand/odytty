// SPDX-License-Identifier: GPL-3.0-only
//! Native window-as-client attach to a detached session-host.
//!
//! This is the GUI consumer of the session-host's documented attach wire
//! sequence (see `docs/panes-and-sessions-design.md` §6.1/§6.2). It is built
//! directly against the **public** [`crate::session_host::protocol`] contract and
//! the public socket helpers, not by extending the CLI/diagnostic
//! [`crate::session_host::SessionHostClient`] - two separate consumers of one
//! stable wire protocol, which keeps file ownership clean and lets the GUI split
//! read/write across threads.
//!
//! Flow:
//! 1. [`AttachClient::connect_within`] performs the handshake, reads exactly one initial
//!    [`HostFrame::Snapshot`], decodes it under bounded caps, and restores a live
//!    [`Terminal`] - the "close window, reopen, full scrollback intact" step.
//! 2. The connected `UnixStream` is `try_clone`d: the original is the write side
//!    (App thread: input/resize/detach), the clone is the read side, driven by
//!    [`spawn_attach_pump`] on a dedicated thread. Both share one kernel
//!    socket, so frame ordering is preserved; keystrokes take the shared
//!    client mutex that serializes writes. This mirrors the local-PTY pump in
//!    [`super::pty`].
//! 3. The client terminal is a **render mirror**: the host owns the authoritative
//!    model and already answered device queries against its own terminal, so the
//!    mirror's `take_host_output` is intentionally discarded (sending it back
//!    would double-respond).
//!
//! Attach is an additive alternate session **source**; a normal locally-spawned
//! session is untouched, so the single-session / single-pane render path stays
//! byte-identical.
//!
//! Wiring: the live App consumption (making an attached source a tab) lands in
//! [`super::session::WorkspaceSet::attach_in_new_tab`], which builds the input
//! [`PtyWriter`] from [`attach_input_writer`] so an attached session reuses the
//! exact same app-side input path as a local PTY (see design doc §6.2).

use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::event_waker::EventWaker;
use anyhow::{Context, Result, bail};

use crate::core::{SnapshotEnvelope, SnapshotEnvelopeCaps, Terminal};
use crate::session_host::protocol::{
    ClientFrame, ClientHello, HostFrame, HostFrameReader, MAX_CLIENT_INPUT_LEN, ProtocolError,
    read_host_hello, write_client_frame, write_client_hello, write_client_input,
};
use crate::session_host::{
    DeadlineWriter, SocketReadDeadline, existing_runtime_dir, session_socket_path,
    validate_socket_parent,
};

use super::pty::{PtyWriter, UserEvent};
use super::pty_writer::{DroppedInputReason, InputDrain, dropped_input_error};
use super::session::SessionToken;

/// Absolute budget for one whole frame written to the host. Every
/// write to the host (input, resize, detach) shares this budget; a resize is issued
/// from the MAIN thread (`resize_all_panes_impl`) while input flows on the pump's
/// writer thread, and both take the shared `AttachClient` mutex. If the host is
/// stopped (SIGSTOP / paging / D-state) the socket send buffer fills and an
/// untimed `sendmsg` parks forever: the main thread then freezes on a window
/// resize, or behind the mutex the writer thread is holding while parked. The
/// budget bounds the whole frame, not each kernel write, so a host that drains
/// slowly but never stops cannot hold the lock across a large paste either: a
/// frame that cannot finish in time is dropped when nothing was sent and
/// poisons the client when it was cut short. A wedged host degrades to a
/// dropped frame (the mirror already resized locally; input to a wedged shell
/// is moot) instead of an unbounded UI freeze. Generous enough that ordinary
/// backpressure never trips it. Each kernel write is set through
/// [`DeadlineWriter`], which reports an option failure instead of discarding it.
const ATTACH_WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// A sink the attach pump uses to wake the UI when a frame lands. Implemented for
/// the window's [`EventWaker`] in production and for an `mpsc` sender in tests, so
/// the whole pump is exercisable without a running event loop.
pub(super) trait AttachEventSink: Send + 'static {
    /// New host output (or an invalidate) landed in the mirror terminal; the
    /// window should rebuild + redraw the given session.
    fn redraw(&self, session: SessionToken);
    /// The hosted session ended (or the link dropped); the window should treat
    /// this session as exited.
    fn exited(&self, session: SessionToken);
}

impl AttachEventSink for EventWaker {
    fn redraw(&self, session: SessionToken) {
        let _ = self.send_event(UserEvent::Redraw { session });
    }

    fn exited(&self, session: SessionToken) {
        let _ = self.send_event(UserEvent::ShellExited { session });
    }
}

/// Where this client's clean `Detach` stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DetachState {
    /// Not sent yet, or only a send timeout that wrote nothing: may be tried.
    Pending,
    /// Sent whole; later calls succeed without sending again.
    Sent,
    /// Refused or cut off; later calls report the same failure and never
    /// resend, since a partly written frame must not be followed by another.
    Failed(String),
}

/// The write half of an attach connection: the App thread sends input, resize,
/// and detach frames through it. Reading is done by the [`AttachReader`] pump on
/// a separate thread over a clone of the same socket, through a resumable
/// [`HostFrameReader`].
#[derive(Debug)]
pub(super) struct AttachClient {
    stream: UnixStream,
    detach: DetachState,
    /// Set once a non-transient write error (a `ProtocolError::TruncatedWrite`
    /// after a partial kernel write, or a dead-link fd error) leaves a truncated
    /// frame on the wire. All three write paths (input, resize, detach) share
    /// this one client and therefore one socket, so a desync on any of them must
    /// poison the others: continuing to write would feed the host parser garbage.
    /// `AttachInputWriter::write` still treats a transient send timeout as
    /// non-fatal (drop the frame, keep the writer), which never sets this flag.
    poisoned: bool,
    /// Absolute budget for one whole frame ([`ATTACH_WRITE_TIMEOUT`] in
    /// production; tests shorten it).
    write_budget: Duration,
    /// Whether the host advertised the font-report extension in its accepted
    /// hello. Only then may a font report be sent; an older host would drop the
    /// client on the unknown frame kind.
    font_ext: bool,
    /// The input queue that writes through this client, once one exists.
    input: Option<InputDrain>,
}

impl AttachClient {
    /// Connect to a hosted session by socket path and id, complete the handshake,
    /// receive and decode the initial snapshot, and restore a mirror terminal,
    /// bounding the wait for the host's initial snapshot by `deadline`.
    ///
    /// Returns the write-side client, the read-side reader (hand to
    /// [`spawn_attach_pump`]), and the restored [`Terminal`]. The hosted session
    /// is never mutated by a rejected attach (the host guarantees this). The
    /// restore/reattach batch passes whatever remains of its aggregate budget so
    /// K panes cannot each cost the full [`super::session::SNAPSHOT_DEADLINE`] (a `K * 5s` UI
    /// freeze); an interactive single attach passes [`super::session::SNAPSHOT_DEADLINE`].
    pub(super) fn connect_within(
        socket_path: &Path,
        session_id: &str,
        deadline: Duration,
    ) -> Result<(Self, AttachReader, Terminal)> {
        Self::connect_with(
            socket_path,
            session_id,
            SnapshotEnvelopeCaps::default(),
            deadline,
        )
    }

    /// [`Self::connect_within`] with explicit decode caps and snapshot
    /// deadline, for tests.
    fn connect_with(
        socket_path: &Path,
        session_id: &str,
        caps: SnapshotEnvelopeCaps,
        deadline: Duration,
    ) -> Result<(Self, AttachReader, Terminal)> {
        validate_socket_parent(socket_path)?;
        // One deadline covers connect, hello write, and hello read. The connect
        // is nonblocking (see `session_host::connect`): a full listen backlog
        // must not block before any deadline applies.
        let hello_end = Instant::now() + deadline;
        let stream = crate::session_host::connect::connect_within(socket_path, deadline)
            .with_context(|| format!("connect session-host {}", socket_path.display()))?;
        crate::session_host::connect::bound_hello_write(&stream, hello_end, || {
            let mut writer = &stream;
            write_client_hello(&mut writer, &ClientHello::current(session_id))
        })
        .context("bound session-host client hello")?
        .context("write session-host client hello")?;
        // Bound the hello read by the attach budget. `connect` succeeds
        // against a wedged host via the listen backlog even though the host never
        // `accept()`s, so an unbounded read here freezes the MAIN THREAD forever
        // (session manager, kill-session, and launch restore all attach on it).
        // Scope the deadline reader so its borrow ends before the snapshot read.
        let hello = {
            let mut guarded = SocketReadDeadline::new(&stream, hello_end);
            read_host_hello(&mut guarded)
        }
        .context("read session-host hello")?
        .into_result()
        .context("session-host attach rejected")?;
        let font_ext = hello.advertises_font_report();

        let snapshot = read_initial_snapshot(&stream, hello_end)?;
        let envelope =
            SnapshotEnvelope::decode(&snapshot, caps).context("decode session snapshot")?;
        let terminal =
            Terminal::from_snapshot_envelope(&envelope).context("restore session terminal")?;

        let read_stream = stream
            .try_clone()
            .context("clone session-host attach stream")?;
        // The pump reads with blocking semantics; clear any poll timeout left on
        // the shared fd from the snapshot wait. Best-effort, matching the pump
        // thread's own clear in `run_attach_pump` (which governs the actual read
        // semantics): on macOS `set_read_timeout(None)` on a `try_clone`d stream
        // returns EINVAL, so propagating it with `?` would fail the whole attach
        // for no reason - the pump re-clears the timeout before its first read, so
        // nothing is lost. On Linux the call succeeds and ignoring success is a
        // no-op → byte-identical.
        // A residual timeout is harmless there: the pump reads through the
        // resumable frame reader, which keeps a partial frame across one.
        let _ = read_stream.set_read_timeout(None);
        // Bound every write to the host so a stopped host can never park the
        // main thread (resize) or the mutex-holding writer thread indefinitely.
        // The bound is mandatory, so only the documented peer-closed case may
        // pass unset: macOS reports EINVAL for a timeout on a socket whose peer
        // already closed, and every write to such a socket fails at once rather
        // than blocking. The shared session-host policy tolerates that raw
        // EINVAL only on macOS and only when a nonblocking poll proves the peer
        // hung up; any other failure refuses the attach instead of leaving
        // writes unbounded.
        settle_write_timeout(
            &stream,
            stream.set_write_timeout(Some(ATTACH_WRITE_TIMEOUT)),
        )
        .context("bound session-host attach writes")?;
        Ok((
            Self {
                stream,
                detach: DetachState::Pending,
                poisoned: false,
                write_budget: ATTACH_WRITE_TIMEOUT,
                font_ext,
                input: None,
            },
            AttachReader {
                stream: read_stream,
            },
            terminal,
        ))
    }

    /// Forward keystrokes / pasted bytes to the hosted PTY as an `Input` frame.
    /// A no-op for empty input.
    pub(super) fn send_input(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.guard_not_poisoned()?;
        // Preflight: an input over the protocol limit is refused before any
        // copy or wire byte. Nothing was written, so the stream stays
        // framing-clean and the client is NOT poisoned; the next keystroke
        // still flows.
        if bytes.len() > MAX_CLIENT_INPUT_LEN {
            return Err(anyhow::Error::new(ProtocolError::FrameTooLarge {
                len: bytes.len(),
                max: MAX_CLIENT_INPUT_LEN,
            }));
        }
        let result = write_client_input(&mut self.deadline_writer(), bytes)
            .context("write session-host input frame");
        self.note_write_result(&result);
        result
    }

    /// Forward a window resize to the host (which applies `TIOCSWINSZ` + reflow on
    /// its side). Dimensions must be nonzero.
    pub(super) fn resize(&mut self, columns: u32, rows: u32) -> Result<()> {
        if columns == 0 || rows == 0 {
            bail!("session-host resize dimensions must be nonzero");
        }
        self.guard_not_poisoned()?;
        let result = write_client_frame(
            &mut self.deadline_writer(),
            &ClientFrame::Resize { columns, rows },
        )
        .context("write session-host resize frame");
        self.note_write_result(&result);
        result
    }

    /// Retry a resize from the idle maintenance path without ever blocking
    /// the calling (main) thread. The frame goes through [`NonBlockingSend`]: a
    /// full send buffer (the host still stalled) returns `WouldBlock` with nothing
    /// written, which stays a transient failure the caller retries later. The
    /// zero-progress versus partial-progress contract is unchanged: a send that
    /// wrote part of the frame is a `TruncatedWrite` and poisons the client.
    pub(super) fn try_resize_now(&mut self, columns: u32, rows: u32) -> Result<()> {
        if columns == 0 || rows == 0 {
            bail!("session-host resize dimensions must be nonzero");
        }
        self.guard_not_poisoned()?;
        let result = write_client_frame(
            &mut NonBlockingSend(&self.stream),
            &ClientFrame::Resize { columns, rows },
        )
        .context("write session-host resize frame");
        self.note_write_result(&result);
        result
    }

    /// Whether the host understands font reports.
    pub(super) fn supports_font_report(&self) -> bool {
        self.font_ext
    }

    /// Tell a host that advertised the extension this view's loaded family,
    /// logical size (pixels) and focus, without ever waiting: a full send buffer
    /// returns a transient error the caller retries. `Ok` and nothing sent for a
    /// host that did not advertise it.
    pub(super) fn send_font_report(
        &mut self,
        focused: bool,
        family: &str,
        size_px: f32,
    ) -> Result<()> {
        if !self.font_ext {
            return Ok(());
        }
        let millipx = (f64::from(size_px) * 1000.0).round();
        if !(0.0..=f64::from(u32::MAX)).contains(&millipx) {
            bail!("font size is out of range");
        }
        // Refused before any wire byte, so an out-of-bounds report never
        // poisons the shared stream.
        crate::session_host::protocol::validate_font_report(family, millipx as u32)
            .context("font report is out of bounds")?;
        self.guard_not_poisoned()?;
        let result = write_client_frame(
            &mut NonBlockingSend(&self.stream),
            &ClientFrame::FontReport {
                focused,
                size_millipx: millipx as u32,
                family: family.to_owned(),
            },
        )
        .context("write session-host font report frame");
        self.note_write_result(&result);
        result
    }

    /// Withdraw this view's font report from a host that advertised the
    /// extension, without waiting, as [`Self::send_font_report`] does. `Ok` and
    /// nothing sent for a host that did not advertise it.
    pub(super) fn send_font_withdraw(&mut self) -> Result<()> {
        if !self.font_ext {
            return Ok(());
        }
        self.guard_not_poisoned()?;
        let result = write_client_frame(
            &mut NonBlockingSend(&self.stream),
            &ClientFrame::FontWithdraw,
        )
        .context("write session-host font withdraw frame");
        self.note_write_result(&result);
        result
    }

    /// A writer bounding the next whole frame by an absolute deadline.
    fn deadline_writer(&self) -> DeadlineWriter<'_> {
        DeadlineWriter::new(&self.stream, self.write_budget, self.write_budget)
    }

    /// Reject a write onto a stream already desynced by a prior partial write.
    fn guard_not_poisoned(&self) -> Result<()> {
        if self.poisoned {
            bail!("session-host stream is desynced by a prior truncated write");
        }
        Ok(())
    }

    /// Poison the shared client on any non-transient write failure so the input,
    /// resize, and detach paths that share this socket all fail closed. A
    /// transient send timeout (nothing on the wire) is deliberately not fatal.
    fn note_write_result(&mut self, result: &Result<()>) {
        if let Err(error) = result
            && !is_transient_send_timeout(error)
        {
            self.poisoned = true;
        }
    }

    /// Send a clean `Detach`: this client leaves but the hosted PTY + terminal
    /// model stay alive for later attach by id. Idempotent - repeated calls (and
    /// the `Drop` best-effort detach) send at most one frame, and report the
    /// same outcome: once sent, `Ok`; once refused or cut off, the same error.
    /// Only a send timeout that wrote nothing leaves it pending, so the `Drop`
    /// attempt can still deliver it.
    pub(super) fn detach(&mut self) -> Result<()> {
        match &self.detach {
            DetachState::Sent => return Ok(()),
            DetachState::Failed(message) => bail!("{message}"),
            DetachState::Pending => {}
        }
        // A stream already desynced by a truncated write cannot carry a clean
        // Detach frame. The host then sees the socket close without a Detach
        // and removes this client; the error is propagated like the input
        // writer's rather than swallowed.
        let result = self.guard_not_poisoned().and_then(|()| {
            write_client_frame(&mut self.deadline_writer(), &ClientFrame::Detach)
                .context("write session-host detach frame")
        });
        self.note_write_result(&result);
        self.detach = match &result {
            Ok(()) => DetachState::Sent,
            Err(error) if is_transient_send_timeout(error) => DetachState::Pending,
            Err(error) => DetachState::Failed(format!("{error:#}")),
        };
        result
    }
}

impl Drop for AttachClient {
    fn drop(&mut self) {
        // Window close without an explicit detach still leaves the host alive.
        let _ = self.detach();
    }
}

/// A [`Write`] over the attach socket that never waits: a full send buffer
/// returns `WouldBlock` instead of parking the caller for the socket's send
/// timeout. Nothing touches the shared file status flags, so the pump reader
/// and the input writer sharing the socket keep their blocking semantics.
///
/// Linux honors `MSG_DONTWAIT` on `send`. macOS/BSD document that flag for
/// receives only and a stream `send` still sleeps for buffer space until
/// `SO_SNDTIMEO`, so on those targets a zero-timeout `poll` for `POLLOUT`
/// gates the send first. Writability there means at least the low-water mark
/// (2 KiB by default) is free, far more than a resize frame, and only this
/// process writes to the socket (under the client lock), so the space cannot
/// shrink between the poll and the send. The send timeout remains the outer
/// bound either way.
struct NonBlockingSend<'a>(&'a UnixStream);

#[cfg(any(target_os = "linux", target_os = "android"))]
const NONBLOCKING_SEND_FLAGS: libc::c_int = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
// SIGPIPE is ignored process-wide by the Rust runtime on these targets, so a
// closed peer surfaces as `EPIPE` without the Linux-only `MSG_NOSIGNAL`.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const NONBLOCKING_SEND_FLAGS: libc::c_int = libc::MSG_DONTWAIT;

impl Write for NonBlockingSend<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        use std::os::fd::AsRawFd;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        if !send_buffer_has_room(self.0.as_raw_fd())? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        loop {
            // SAFETY: a valid socket fd and a readable buffer of `buf.len()`
            // bytes that outlives the call.
            let sent = unsafe {
                libc::send(
                    self.0.as_raw_fd(),
                    buf.as_ptr().cast(),
                    buf.len(),
                    NONBLOCKING_SEND_FLAGS,
                )
            };
            if let Ok(sent) = usize::try_from(sent) {
                return Ok(sent);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Zero-timeout `POLLOUT` probe for targets whose `send` ignores
/// `MSG_DONTWAIT`. A hung-up or errored socket reports ready so the send that
/// follows surfaces the real error instead of a transient `WouldBlock`.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn send_buffer_has_room(fd: std::os::fd::RawFd) -> io::Result<bool> {
    let mut poll_fd = libc::pollfd {
        fd,
        events: libc::POLLOUT,
        revents: 0,
    };
    loop {
        // SAFETY: one valid `pollfd` for the duration of the call; a zero
        // timeout never sleeps.
        let ready = unsafe { libc::poll(&mut poll_fd, 1, 0) };
        if ready >= 0 {
            return Ok(ready > 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// A [`Write`] sink that forwards bytes to a hosted session as `Input` frames.
///
/// This is the key to byte-identity: an attached session is given a [`PtyWriter`]
/// (`Arc<Mutex<Box<dyn Write + Send>>>`) wrapping this writer, so **every**
/// app-side input site (`handle_key_event_with_text`, IME, paste, bracketed-paste) writes
/// through the exact same `self.writer` path as a local PTY - the input routing
/// code is unchanged and the local path is untouched. Only the boxed sink
/// differs: a local session boxes the PTY master, an attached session boxes this.
pub(super) struct AttachInputWriter {
    client: Arc<Mutex<AttachClient>>,
}

impl Write for AttachInputWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // A poisoned client mutex means a thread panicked mid-send: the
        // stream state is unknown, so this is a real failure, never a
        // reported delivery.
        let mut client = self
            .client
            .lock()
            .map_err(|_| io::Error::other("session-host client lock poisoned"))?;
        let Err(error) = client.send_input(buf) else {
            return Ok(buf.len());
        };
        if is_transient_send_timeout(&error) {
            // C-4 degradation: the host is wedged and the send buffer is
            // full, with NOTHING of this frame on the wire (a partial write
            // surfaces as `TruncatedWrite`, which is not transient - see
            // below). The frame is dropped, and that is reported as a
            // dropped-input error rather than a delivery: the outbound
            // writer loop counts and surfaces the loss but keeps running,
            // so a transient stall never turns into a session whose input
            // is discarded forever. When the host resumes, later frames flow.
            return Err(dropped_input_error(DroppedInputReason::SendTimeout));
        }
        if matches!(
            error.downcast_ref::<ProtocolError>(),
            Some(ProtocolError::FrameTooLarge { .. })
        ) {
            // Preflight refusal: nothing reached the wire and the client is
            // not poisoned, so the stream stays usable for later input.
            return Err(dropped_input_error(DroppedInputReason::TooLarge));
        }
        // Real fd errors (BrokenPipe, ConnectionReset, ...) stay fatal: the
        // link is gone and teardown is correct. So does
        // `ProtocolError::TruncatedWrite`: a send timeout AFTER a partial
        // kernel write leaves a truncated frame on the wire, the stream is
        // permanently desynced, and continuing to write would feed the host
        // parser garbage.
        Err(io::Error::other(error))
    }

    fn flush(&mut self) -> io::Result<()> {
        // `send_input` already framed-and-flushed each write to the socket.
        Ok(())
    }
}

/// Whether a `send_input` failure is the bounded send timeout
/// rather than a dead link. The `SO_SNDTIMEO` set on the attach stream
/// surfaces a full-buffer timeout as `WouldBlock` (Linux `EAGAIN`) or
/// `TimedOut`, wrapped in [`ProtocolError::Io`] under `anyhow` context layers.
/// Everything else - including every non-IO protocol error - is fatal.
fn is_transient_send_timeout(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<ProtocolError>(),
        Some(ProtocolError::Io(io_error))
            if matches!(
                io_error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
    )
}

/// Build the input [`PtyWriter`] for an attached session: a boxed
/// [`AttachInputWriter`] sharing the same [`AttachClient`] the resize/detach path
/// uses, so input/resize/detach all serialize through one socket lock.
pub(super) fn attach_input_writer(
    client: Arc<Mutex<AttachClient>>,
    session: SessionToken,
) -> std::io::Result<PtyWriter> {
    let sink = AttachInputWriter {
        client: client.clone(),
    };
    queue_input_through(&client, Box::new(sink), session)
}

/// Start the session's input queue over `sink` and record it on `client`, so a
/// detach can wait for it.
fn queue_input_through(
    client: &Mutex<AttachClient>,
    sink: Box<dyn Write + Send>,
    session: SessionToken,
) -> std::io::Result<PtyWriter> {
    let (boxed, drain) = super::pty_writer::writer_shim_with_drain(sink, session)?;
    super::lock_recover(client).input = Some(drain);
    Ok(Arc::new(Mutex::new(boxed)))
}

/// Detach after the input already accepted for this session. Input is written
/// by the session's writer thread, so a `Detach` sent directly can overtake it,
/// and the host, which keeps running, would never receive the end of a paste or
/// the last keys. The wait is bounded by [`ATTACH_WRITE_TIMEOUT`] and holds no
/// lock. It blocks, so callers run it off the main thread.
pub(super) fn detach_after_input(client: &Mutex<AttachClient>) -> Result<()> {
    let input = super::lock_recover(client).input.take();
    if let Some(input) = input
        && !input.wait(ATTACH_WRITE_TIMEOUT)
    {
        tracing::warn!("detaching with input still queued: the session host is not reading");
    }
    super::lock_recover(client).detach()
}

/// Resolve a hosted session id to its per-user socket path, mirroring the CLI's
/// `attach` id resolution (existing runtime dir → per-id socket → existence
/// check). `runtime_base` is `None` in production (derived from
/// `XDG_RUNTIME_DIR`) and set explicitly only by tests. Errors when the session
/// is not found so the caller can surface a clean "session not found" message.
pub(super) fn resolve_session_socket(
    runtime_base: Option<&Path>,
    session_id: &str,
) -> Result<PathBuf> {
    let Some(runtime_dir) = existing_runtime_dir(runtime_base)? else {
        bail!("session not found: {session_id}");
    };
    let socket = session_socket_path(&runtime_dir, session_id)?;
    if !socket.exists() {
        bail!("session not found: {session_id}");
    }
    Ok(socket)
}

/// The read half of an attach connection: a clone of the connected socket, owned
/// by the pump thread.
#[derive(Debug)]
pub(super) struct AttachReader {
    stream: UnixStream,
}

/// Settle the attach write-timeout setup through the session-host socket
/// policy: success passes, raw EINVAL passes only on macOS with a proven
/// closed peer, and every other failure is returned, because an unset send
/// timeout would leave writes unbounded.
fn settle_write_timeout(stream: &UnixStream, result: io::Result<()>) -> io::Result<()> {
    crate::session_host::checked_socket_timeout(stream, result)
}

/// Read frames until the host's initial [`HostFrame::Snapshot`] arrives, or the
/// absolute `end` instant passes. Per the contract the snapshot is the first
/// frame, but any `Output`/`Invalidate` seen first is tolerated and ignored;
/// `SessionExit` or `Error` before the snapshot is a hard failure.
///
/// `end` is the same instant that bounded connect and the hello exchange, so the
/// whole attach exchange shares one budget. Every read goes through
/// [`SocketReadDeadline`], which checks that instant before each receive: a peer
/// that trickles one frame slowly cannot keep a single frame read running past
/// it, and a snapshot that completes after `end` is refused rather than returned.
fn read_initial_snapshot(stream: &UnixStream, end: Instant) -> Result<Vec<u8>> {
    // Resumable reader: a deadline expiry firing mid-frame keeps the partial
    // frame, so a snapshot split under backpressure resumes instead of
    // desyncing on leftover payload bytes. Polling inside
    // `SocketReadDeadline` avoids any dependency on `SO_RCVTIMEO`, which macOS
    // rejects on a socket whose peer has already closed.
    let mut frame_reader = HostFrameReader::default();
    let mut reader = SocketReadDeadline::new(stream, end);
    loop {
        match frame_reader.read(&mut reader) {
            Ok(HostFrame::Snapshot(bytes)) => {
                if Instant::now() > end {
                    bail!("session attach timed out before snapshot");
                }
                return Ok(bytes);
            }
            Ok(HostFrame::Output(_))
            | Ok(HostFrame::Invalidate { .. })
            | Ok(HostFrame::Resized { .. }) => {}
            Ok(HostFrame::SessionExit { .. }) => bail!("session exited before snapshot"),
            Ok(HostFrame::Error(message)) => {
                bail!("session-host error before snapshot: {message}")
            }
            Err(ProtocolError::Io(io_err)) if io_err.kind() == io::ErrorKind::TimedOut => {
                bail!("session attach timed out before snapshot")
            }
            Err(err) => return Err(err).context("read session-host snapshot frame"),
        }
    }
}

/// Spawn the pump thread that drives the attached session's mirror terminal from
/// live host frames and wakes the UI through `sink`.
pub(super) fn spawn_attach_pump(
    reader: AttachReader,
    terminal: Arc<Mutex<Terminal>>,
    sink: impl AttachEventSink,
    session: SessionToken,
) -> io::Result<JoinHandle<()>> {
    // A spawn failure (thread ceiling / address-space exhaustion) is a
    // per-attach condition returned to the caller - one failed attach, not a
    // process panic (the same recoverable-error contract as the writer-shim
    // spawn).
    std::thread::Builder::new()
        .name("odytty-attach-pump".to_owned())
        .spawn(move || run_attach_pump(reader, terminal, sink, session))
}

/// The pump loop body (separated so tests can run it inline). Blocks on the
/// socket; returns when the session exits, the link drops, or a fatal protocol
/// error occurs.
fn run_attach_pump(
    reader: AttachReader,
    terminal: Arc<Mutex<Terminal>>,
    sink: impl AttachEventSink,
    session: SessionToken,
) {
    let mut stream = reader.stream;
    // Blocking reads on the dedicated pump thread: a clean EOF surfaces as an
    // UnexpectedEof disconnect and ends the loop. Clearing the timeout is
    // best-effort; frames go through the resumable reader, so a timeout that
    // stays set only returns control between slices and never drops the
    // bytes of a partly read frame.
    let _ = stream.set_read_timeout(None);
    let mut frame_reader = HostFrameReader::default();
    loop {
        match frame_reader.read(&mut stream) {
            Ok(HostFrame::Output(bytes)) => {
                {
                    let mut term = crate::native::lock_recover(&terminal);
                    term.advance(&bytes);
                    // Render mirror: the host already answered device queries
                    // against its own authoritative terminal, so discard any
                    // reply bytes the mirror produced rather than double-respond.
                    let _ = term.take_host_output();
                }
                sink.redraw(session);
            }
            Ok(HostFrame::Invalidate { .. }) => sink.redraw(session),
            Ok(HostFrame::Resized { columns, rows, .. }) => {
                // A peer (or this client) resized the shared session; sync
                // this mirror's grid to the host's authoritative dimensions so it
                // stops advancing at a stale width. Guarded on a genuine change:
                // the client that requested the resize already applied it to its
                // own mirror locally, so echoing identical dimensions here would
                // re-drive the column reflow (whose trailing-blank trim can nudge
                // the cursor) for no reason. Zero dimensions are ignored.
                if columns != 0 && rows != 0 {
                    let mut term = crate::native::lock_recover(&terminal);
                    let current = term.screen().dimensions();
                    let cols = columns as usize;
                    let target_rows = rows as usize;
                    if current.columns != cols || current.rows != target_rows {
                        term.resize(cols, target_rows);
                    }
                }
                sink.redraw(session);
            }
            Ok(HostFrame::Snapshot(bytes)) => {
                // Per the contract only one snapshot is sent (at attach), but if
                // the host ever re-snapshots mid-stream, restore from it rather
                // than mis-applying envelope bytes as raw output. A snapshot that
                // does not decode or restore leaves the mirror out of step with
                // the host, so the attachment ends visibly, as a protocol error
                // does, instead of redrawing a stale mirror as if it were live.
                let restored = SnapshotEnvelope::decode(&bytes, SnapshotEnvelopeCaps::default())
                    .map_err(anyhow::Error::from)
                    .and_then(|envelope| {
                        crate::native::lock_recover(&terminal)
                            .restore_from_envelope(&envelope)
                            .map_err(anyhow::Error::from)
                    });
                if let Err(error) = restored {
                    eprintln!("odytty: session-host snapshot not applied: {error}");
                    sink.exited(session);
                    break;
                }
                sink.redraw(session);
            }
            Ok(HostFrame::SessionExit { .. }) => {
                sink.exited(session);
                break;
            }
            Ok(HostFrame::Error(message)) => {
                eprintln!("odytty: session-host error: {message}");
                sink.exited(session);
                break;
            }
            Err(err) if err.is_disconnect() => {
                sink.exited(session);
                break;
            }
            Err(err) if is_would_block(&err) => continue,
            // EINTR is a retry, not an error: a signal delivery mid-read must
            // not surface as a spurious session disconnect. Frame-body reads
            // already retry internally (`read_exact`), so an escaping
            // interrupt can only land at a frame boundary, where resuming is
            // safe. Same arm the local PTY output pumps use.
            Err(err) if is_interrupted(&err) => continue,
            Err(err) => {
                eprintln!("odytty: attach pump read error: {err}");
                sink.exited(session);
                break;
            }
        }
    }
}

fn is_would_block(err: &ProtocolError) -> bool {
    matches!(
        err,
        ProtocolError::Io(io_err)
            if matches!(io_err.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
    )
}

fn is_interrupted(err: &ProtocolError) -> bool {
    matches!(
        err,
        ProtocolError::Io(io_err) if io_err.kind() == io::ErrorKind::Interrupted
    )
}

#[cfg(test)]
mod pump_tests;
#[cfg(test)]
mod tests;
