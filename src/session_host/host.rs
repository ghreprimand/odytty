// SPDX-License-Identifier: GPL-3.0-only
//! PTY-owning session-host loop, one session per host.

use std::env;
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::core::{
    Dimensions, SNAPSHOT_FORMAT_VERSION, SNAPSHOT_PROTOCOL_VERSION, SnapshotCaptureLimits,
    SnapshotEnvelope, Terminal,
};
use crate::pty::PtySession;

use super::pty_writer::HostPtyWriter;

use super::handshake::{DeadlineWriter, HandshakeProgress, PendingHandshake, reject_nonblocking};
use super::protocol::{
    ClientFrame, ClientFramePoll, ClientFrameReader, ClientHello, HostFrame, HostHello,
    ProtocolError, clamp_client_dimensions, versions_compatible, write_host_frame,
    write_host_hello,
};
use super::socket::{RuntimePaths, bind_listener, runtime_paths, validate_socket_parent};

pub const MAX_HOST_SESSIONS: usize = 1;
const DEFAULT_COLUMNS: usize = 80;
const DEFAULT_ROWS: usize = 24;
const DEFAULT_MAX_CLIENTS: usize = 8;
const DEFAULT_DETACHED_IDLE_TIMEOUT: Duration = Duration::from_secs(12 * 60 * 60);
const HOST_LOOP_SLEEP: Duration = Duration::from_millis(10);
/// PTY-reader events are fixed at no more than 8 KiB of output each. Bounding
/// the channel to this many entries caps userspace buffering at roughly 2 MiB
/// and lets normal PTY backpressure slow a child that outpaces the host.
const PTY_EVENT_QUEUE_CAP: usize = 256;
/// Never let a continuously-writing child monopolize the host loop. After this
/// many events, return to client input, shutdown, child-exit, and idle handling.
const MAX_PTY_EVENTS_PER_TICK: usize = PTY_EVENT_QUEUE_CAP;
/// Bound queued attach-client frames and disconnect notices. Input frames have
/// their own byte ceiling in the protocol; this count cap bounds aggregate
/// userspace retention when several clients send concurrently.
const CLIENT_EVENT_QUEUE_CAP: usize = DEFAULT_MAX_CLIENTS * 2;
/// Yield to PTY output, child-exit, accept, and idle handling after one bounded
/// client batch even if an attached peer continues sending.
const MAX_CLIENT_EVENTS_PER_TICK: usize = CLIENT_EVENT_QUEUE_CAP;
/// Grace window between observing the hosted child has exited (via a direct
/// `try_wait`) and forcing host shutdown. It lets the PTY reader thread flush any
/// final buffered output and deliver its own EOF - the normal, in-order exit path -
/// before the fallback fires. On a healthy host the EOF path always wins this
/// race well inside the grace, so the fallback never triggers; it exists only so
/// that a delayed or missing PTY-master EOF (observed on macOS/BSD under load, or
/// if another process transiently holds the slave fd open) can never wedge the
/// host indefinitely. Generous so a slow runner still flushes output in order.
const CHILD_EXIT_DRAIN_GRACE: Duration = Duration::from_secs(2);
pub(super) const ATTACH_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const ATTACH_WRITE_TIMEOUT: Duration = Duration::from_millis(500);
/// Absolute bound on writing one host frame (hello, snapshot, output, exit).
/// The per-write timeout above only bounds a write that makes no progress; a
/// peer reading slowly could otherwise stretch a multi-megabyte snapshot over
/// many successful writes while the whole host loop waits.
pub(super) const FRAME_SEND_DEADLINE: Duration = Duration::from_secs(2);
/// Connections accepted per loop turn. The rest stay in the listen backlog
/// until the next turn, after PTY output and client input have been served.
const MAX_ACCEPTS_PER_TICK: usize = 8;
/// Connections whose hello is still arriving. A connection beyond this is
/// rejected with a visible message rather than tracked.
const MAX_PENDING_HANDSHAKES: usize = DEFAULT_MAX_CLIENTS;
/// Poll granularity for the post-handshake per-client reader. The reader wakes
/// this often to check whether an in-flight frame has stalled; between whole
/// frames a timeout is ignored, so an attached-but-idle client (a user simply
/// not typing) is never detached.
const CLIENT_READ_POLL_TIMEOUT: Duration = Duration::from_secs(2);
/// Maximum time a single client frame may remain partially received before the
/// host reclaims the connection. A same-user peer can send a frame header and
/// withhold the body to pin a reader thread and its client slot indefinitely;
/// bounding the mid-frame stall releases the slot instead of wedging it.
const CLIENT_FRAME_STALL_DEADLINE: Duration = Duration::from_secs(10);
const STARTUP_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub enum HostCommand {
    DefaultShell {
        working_directory: Option<PathBuf>,
    },
    ShellCommand(String),
    Exec {
        program: OsString,
        args: Vec<OsString>,
        working_directory: Option<PathBuf>,
    },
}

impl Default for HostCommand {
    fn default() -> Self {
        Self::DefaultShell {
            working_directory: None,
        }
    }
}

impl HostCommand {
    fn spawn(&self, dimensions: Dimensions) -> Result<PtySession> {
        match self {
            Self::DefaultShell { working_directory } => {
                PtySession::spawn_default_shell_in(dimensions, working_directory.clone())
            }
            Self::ShellCommand(command) => PtySession::spawn_shell_command(dimensions, command),
            Self::Exec {
                program,
                args,
                working_directory,
            } => PtySession::spawn_exec(
                dimensions,
                program.clone(),
                args.clone(),
                working_directory.clone(),
            ),
        }
    }

    fn append_process_args(&self, command: &mut Command) {
        match self {
            Self::DefaultShell { working_directory } => {
                if let Some(path) = working_directory {
                    command.arg("--working-directory").arg(path);
                }
            }
            Self::ShellCommand(shell_command) => {
                command.arg("--shell-command").arg(shell_command);
            }
            Self::Exec {
                program,
                args,
                working_directory,
            } => {
                if let Some(path) = working_directory {
                    command.arg("--working-directory").arg(path);
                }
                command.arg("--exec").arg(program);
                for arg in args {
                    command.arg(arg);
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct HostConfig {
    pub session_id: String,
    pub dimensions: Dimensions,
    pub command: HostCommand,
    pub runtime_base: Option<PathBuf>,
    pub socket_path: Option<PathBuf>,
    pub detached_idle_timeout: Duration,
    pub max_sessions: usize,
    pub max_clients: usize,
    pub snapshot_limits: SnapshotCaptureLimits,
    pub kitty_named_transports: bool,
    /// East Asian Ambiguous width the host's own terminal model is born with.
    /// The host lays out the hosted program's output and answers its cursor
    /// reports with this model, so it is the width of the window (or the
    /// configuration, for `odytty new`) that starts the host. Later setting
    /// changes do not reach a running host.
    pub ambiguous_wide: bool,
}

impl HostConfig {
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            dimensions: Dimensions::new(DEFAULT_COLUMNS, DEFAULT_ROWS),
            command: HostCommand::default(),
            runtime_base: None,
            socket_path: None,
            detached_idle_timeout: DEFAULT_DETACHED_IDLE_TIMEOUT,
            max_sessions: MAX_HOST_SESSIONS,
            max_clients: DEFAULT_MAX_CLIENTS,
            snapshot_limits: SnapshotCaptureLimits::default(),
            kitty_named_transports: false,
            ambiguous_wide: false,
        }
    }

    pub fn runtime_paths(&self) -> Result<RuntimePaths> {
        if let Some(socket_path) = &self.socket_path {
            validate_socket_parent(socket_path)?;
            let lock = socket_path.with_extension("sock.lock");
            let dir = socket_path
                .parent()
                .ok_or_else(|| anyhow::anyhow!("socket path has no parent"))?
                .to_owned();
            return Ok(RuntimePaths {
                dir,
                socket: socket_path.clone(),
                lock,
            });
        }
        runtime_paths(self.runtime_base.as_deref(), &self.session_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostExitReason {
    SessionExited,
    DetachedIdleTimeout,
    /// A client asked the host to terminate via [`ClientFrame::Shutdown`] (the
    /// manager's "kill session"). The shell is killed (SIGKILL to its process group) and reaped, and the
    /// socket + lock are cleaned up through the same teardown the other exit
    /// reasons use, so the session disappears from the registry.
    Killed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostExit {
    pub reason: HostExitReason,
    pub exit_code: Option<i32>,
}

#[derive(Debug)]
pub struct SpawnedHost {
    pub child: Child,
    pub socket_path: PathBuf,
}

pub fn spawn_host_on_demand(config: &HostConfig) -> Result<SpawnedHost> {
    let paths = config.runtime_paths()?;
    if super::connect::connect_within(&paths.socket, Duration::ZERO).is_ok() {
        bail!("session-host is already running for {}", config.session_id);
    }
    validate_scrollback_bound(config.snapshot_limits)?;

    let mut command = host_process_command(
        env::current_exe().context("resolve current executable")?,
        config,
        &paths.socket,
    );
    let mut child = command.spawn().context("spawn session-host process")?;
    await_host_socket(&mut child, &paths.socket, STARTUP_CONNECT_TIMEOUT).with_context(|| {
        format!(
            "session-host startup failed; diagnostics (if writable): {}",
            crate::logging::state_log_dir().join("odytty.log").display()
        )
    })?;
    Ok(SpawnedHost {
        child,
        socket_path: paths.socket,
    })
}

/// The `session-host` process command for `config`, listening on `socket`.
/// Every host option precedes the command arguments, because `--exec` hands
/// the rest of the argument list to the child.
fn host_process_command(
    program: PathBuf,
    config: &HostConfig,
    socket: &std::path::Path,
) -> Command {
    let mut command = Command::new(program);
    // A persistent host must not retain a CLI capture pipe, terminal input,
    // or the launching terminal's foreground job-control session. Logging
    // already has an independent, owner-private rotating file sink.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: after fork this closure calls only the async-signal-safe setsid
    // syscall and reads errno on failure. It allocates nothing, acquires no
    // locks and invokes no logging or other Rust runtime machinery.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    command
        .arg("session-host")
        .arg("--session-id")
        .arg(&config.session_id)
        .arg("--socket")
        .arg(socket)
        .arg("--idle-timeout-ms")
        .arg(config.detached_idle_timeout.as_millis().to_string())
        .arg("--max-scrollback-rows")
        .arg(config.snapshot_limits.max_scrollback_rows.to_string())
        .arg("--cols")
        .arg(config.dimensions.columns.to_string())
        .arg("--rows")
        .arg(config.dimensions.rows.to_string());
    if config.ambiguous_wide {
        command.arg("--ambiguous-wide");
    }
    config.command.append_process_args(&mut command);
    command
}

/// Wait for the just-spawned host child's socket to come up. If it never does,
/// the child is killed and reaped before the error surfaces -
/// previously the `Child` was dropped on the error path, leaking a live orphan
/// host process (or a zombie, if it had already exited) that nothing would ever
/// `wait()` on. Kill-then-wait is safe on both outcomes: `kill` on an
/// already-exited-but-unreaped child is a no-op error we ignore, and `wait`
/// reaps either way.
pub(crate) fn await_host_socket(
    child: &mut Child,
    socket_path: &std::path::Path,
    timeout: Duration,
) -> Result<()> {
    if let Err(error) = wait_for_socket(child, socket_path, timeout) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(())
}

pub fn run_internal_host_from_args(args: &[String]) -> Result<()> {
    // The detached host runs with null stderr, so without a hook a panic
    // leaves no record. The shared hook writes panic.log and the rotated log,
    // then aborts rather than leave a half-dead host holding the socket.
    crate::native::panic_log::install_panic_hook();
    let result = (|| {
        let mut config = parse_internal_host_args(args)?;
        config.kitty_named_transports =
            crate::settings::Settings::from_env().kitty_named_transports;
        run_host(config).map(|_| ())
    })();
    if let Err(error) = &result {
        // main's Result termination prints errors to stderr, which an owned
        // host deliberately disconnects. Preserve its early failure through
        // the existing secure, rotated log even if RUST_LOG disables tracing.
        let record = format!("session-host failed: {error:#}");
        let bounded = record.chars().take(8192).collect::<String>();
        crate::logging::append_record_directly(&format!("{bounded}\n"));
    }
    result
}

/// Unlinks the session socket on ANY exit from [`run_host`] - including the `?`
/// error paths and a panic - so a stale `<id>.sock` never lingers to confuse
/// `resolve_session_socket` into a misleading connect error. The
/// four normal `Ok` exits also unlink explicitly (harmlessly redundant with this
/// guard); this catches the error and panic exits that previously leaked it.
struct SocketUnlinkGuard {
    socket: PathBuf,
}

impl Drop for SocketUnlinkGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

pub fn run_host(config: HostConfig) -> Result<HostExit> {
    if config.max_sessions == 0 || config.max_sessions > MAX_HOST_SESSIONS {
        bail!(
            "session-host supports exactly one session in this slice, got max_sessions={}",
            config.max_sessions
        );
    }
    if config.max_clients == 0 {
        bail!("session-host max_clients must be nonzero");
    }
    validate_scrollback_bound(config.snapshot_limits)?;

    let paths = config.runtime_paths()?;
    let (listener, _lock) = bind_listener(&paths.socket, &paths.lock)?;
    // Guarantee the socket is unlinked on every exit, including the `?`
    // error paths and a panic, not only the four explicit `Ok` teardowns.
    let _socket_guard = SocketUnlinkGuard {
        socket: paths.socket.clone(),
    };
    let mut terminal = Terminal::new(config.dimensions.columns, config.dimensions.rows);
    terminal.set_kitty_named_transports_enabled(config.kitty_named_transports);
    // Empty model: no reflow work. The hosted program's first cursor report
    // already counts ambiguous characters at the starting window's width.
    terminal.set_ambiguous_wide(config.ambiguous_wide);
    terminal.set_local_hostname(crate::local_hostname::get());
    terminal.set_scrollback_limit(config.snapshot_limits.max_scrollback_rows);
    let mut session = config.command.spawn(config.dimensions)?;
    // The raw master fd is a BLOCKING writer. Writing to it inline from the
    // single host loop lets a hosted job that stopped reading its stdin wedge the
    // whole host (no broadcast, no accept, no Shutdown drain). Route every
    // PTY-master write through a bounded writer thread so the loop only enqueues.
    let pty_writer = HostPtyWriter::spawn(session.take_writer()?)
        .context("spawn session-host pty writer thread")?;

    let (pty_tx, pty_rx) = mpsc::sync_channel(PTY_EVENT_QUEUE_CAP);
    spawn_pty_reader(session.try_clone_reader()?, pty_tx)
        .context("spawn session-host pty reader thread")?;

    let (client_tx, client_rx) = mpsc::sync_channel(CLIENT_EVENT_QUEUE_CAP);
    let mut clients = Vec::new();
    let mut pending: Vec<PendingHandshake> = Vec::new();
    let mut next_client_id = 1;
    let mut session_alive = true;
    let mut exit_code = None;
    let mut detached_since = Some(Instant::now());
    // Tracks the first moment a direct `try_wait` observed the child gone, so the
    // PTY-EOF path is given `CHILD_EXIT_DRAIN_GRACE` to deliver final output + its
    // own EOF before the robustness fallback forces shutdown. `None` while the
    // child is still running.
    let mut child_gone_since: Option<Instant> = None;

    loop {
        accept_pending_clients(&listener, &mut pending)?;
        sync_font_authority(&clients, &mut terminal);
        advance_handshakes(
            &mut pending,
            &mut clients,
            &mut next_client_id,
            &client_tx,
            &terminal,
            &config,
        );

        drain_pty_events(
            &pty_rx,
            &mut terminal,
            &pty_writer,
            &mut clients,
            &mut session,
            &mut session_alive,
            &mut exit_code,
        )?;

        if !session_alive {
            let _ = std::fs::remove_file(&paths.socket);
            return Ok(HostExit {
                reason: HostExitReason::SessionExited,
                exit_code,
            });
        }

        // Robustness fallback: detect child exit directly, not only via PTY EOF.
        //
        // The normal exit path is `PtyEvent::Eof` from the reader thread (handled
        // in `drain_pty_events` above), which delivers the child's final output in
        // order and then flips `session_alive`. But a PTY-master read does not
        // always observe EOF promptly when the child exits - on macOS/BSD under
        // scheduler pressure, or whenever another process transiently holds a
        // slave fd open, that EOF can lag badly or never arrive, which would hang
        // the reader and any caller awaiting this host. So we also poll the child
        // directly. When it has gone, we still give the reader `CHILD_EXIT_DRAIN
        // _GRACE` to deliver its buffered output + EOF (the in-order path wins and
        // returns via the `!session_alive` branch above on every healthy run, so
        // this fallback stays inert); only if that grace elapses without EOF do we
        // broadcast `SessionExit` ourselves and shut the host down. On Linux EOF
        // is prompt, so the grace never elapses and this is inert → no behavior
        // change there.
        match session.try_wait() {
            Ok(Some(status)) => {
                let since = *child_gone_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= CHILD_EXIT_DRAIN_GRACE {
                    exit_code = status.code();
                    broadcast(
                        &mut clients,
                        &HostFrame::SessionExit {
                            exit_code: status.code(),
                        },
                    );
                    let _ = std::fs::remove_file(&paths.socket);
                    return Ok(HostExit {
                        reason: HostExitReason::SessionExited,
                        exit_code,
                    });
                }
            }
            Ok(None) => child_gone_since = None,
            Err(_) => {}
        }

        let shutdown_requested = drain_client_events(
            &client_rx,
            &mut clients,
            &pty_writer,
            &mut terminal,
            &mut session,
        )?;

        if shutdown_requested {
            // Manager "kill session": kill + reap the shell, then fall through
            // the same socket-unlink teardown the idle-timeout path uses so the
            // registry row disappears. The lock file is released when `_lock`
            // drops on return.
            let _ = session.kill();
            let status = session.wait().ok();
            let _ = std::fs::remove_file(&paths.socket);
            return Ok(HostExit {
                reason: HostExitReason::Killed,
                exit_code: status.and_then(|status| status.code()),
            });
        }

        if clients.is_empty() {
            let since = *detached_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= config.detached_idle_timeout {
                let _ = session.kill();
                let status = session.wait().ok();
                let _ = std::fs::remove_file(&paths.socket);
                return Ok(HostExit {
                    reason: HostExitReason::DetachedIdleTimeout,
                    exit_code: status.and_then(|status| status.code()),
                });
            }
        } else {
            detached_since = None;
        }

        thread::sleep(HOST_LOOP_SLEEP);
    }
}

/// Accept at most [`MAX_ACCEPTS_PER_TICK`] connections without reading from
/// any of them. Each becomes a [`PendingHandshake`] whose hello is read by
/// [`advance_handshakes`] without blocking, so a peer that connects and never
/// finishes its hello cannot hold the loop; a failure concerns only that one connection.
fn accept_pending_clients(
    listener: &std::os::unix::net::UnixListener,
    pending: &mut Vec<PendingHandshake>,
) -> Result<()> {
    for _ in 0..MAX_ACCEPTS_PER_TICK {
        match listener.accept() {
            Ok((stream, _addr)) => {
                if pending.len() >= MAX_PENDING_HANDSHAKES {
                    reject_nonblocking(&stream, "session-host attach queue is full");
                    continue;
                }
                // A socket that cannot be made non-blocking is dropped; on
                // macOS a peer that already closed can refuse socket options.
                if let Ok(handshake) =
                    PendingHandshake::new(stream, Instant::now() + ATTACH_HANDSHAKE_TIMEOUT)
                {
                    pending.push(handshake);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) => return Err(error).context("accept session-host client"),
        }
    }
    Ok(())
}

/// Advance every pending handshake by whatever bytes have arrived. A complete
/// hello is admitted (or rejected) at once; a failed or expired one is
/// rejected and dropped. Liveness probes that connect and close immediately
/// (`wait_for_socket`, `spawn_host_on_demand`, stale-socket cleanup) fail here
/// harmlessly.
fn advance_handshakes(
    pending: &mut Vec<PendingHandshake>,
    clients: &mut Vec<ClientConnection>,
    next_client_id: &mut u64,
    client_tx: &SyncSender<ClientEvent>,
    terminal: &Terminal,
    config: &HostConfig,
) {
    let now = Instant::now();
    let mut index = 0;
    while index < pending.len() {
        match pending[index].poll(now) {
            HandshakeProgress::Pending => index += 1,
            HandshakeProgress::Failed(message) => pending.swap_remove(index).reject(&message),
            HandshakeProgress::Hello(hello) => {
                let Ok(mut stream) = pending.swap_remove(index).into_stream() else {
                    continue;
                };
                if let Err(error) = handle_attach(
                    &mut stream,
                    &hello,
                    clients,
                    next_client_id,
                    client_tx,
                    terminal,
                    config,
                ) {
                    tracing::warn!("session-host: dropping client after attach failure: {error:#}");
                }
            }
        }
    }
}

/// Write one host frame under [`FRAME_SEND_DEADLINE`].
fn write_frame_bounded(stream: &UnixStream, frame: &HostFrame) -> Result<(), ProtocolError> {
    write_host_frame(
        &mut DeadlineWriter::new(stream, FRAME_SEND_DEADLINE, ATTACH_WRITE_TIMEOUT),
        frame,
    )
}

/// Write one host hello under [`FRAME_SEND_DEADLINE`].
fn write_hello_bounded(stream: &UnixStream, hello: &HostHello) -> Result<(), ProtocolError> {
    write_host_hello(
        &mut DeadlineWriter::new(stream, FRAME_SEND_DEADLINE, ATTACH_WRITE_TIMEOUT),
        hello,
    )
}

/// Admit a connection whose hello has arrived: check the client cap, session
/// id, and versions, then send the accepted hello and the snapshot, each
/// bounded by [`FRAME_SEND_DEADLINE`].
fn handle_attach(
    stream: &mut UnixStream,
    hello: &ClientHello,
    clients: &mut Vec<ClientConnection>,
    next_client_id: &mut u64,
    client_tx: &SyncSender<ClientEvent>,
    terminal: &Terminal,
    config: &HostConfig,
) -> Result<()> {
    // The stream is blocking again (see `PendingHandshake::into_stream`). On
    // macOS/BSD a connection whose peer already closed rejects `SO_SNDTIMEO`
    // with `EINVAL` where Linux accepts it; such a connection is useless, so
    // only it is dropped and the host keeps serving.
    if stream
        .set_write_timeout(Some(ATTACH_WRITE_TIMEOUT))
        .is_err()
    {
        return Ok(());
    }

    if clients.len() >= config.max_clients {
        write_hello_bounded(
            stream,
            &HostHello::rejected("session-host client cap reached"),
        )?;
        return Ok(());
    }
    if hello.session_id != config.session_id {
        write_hello_bounded(stream, &HostHello::rejected("session id mismatch"))?;
        return Ok(());
    }
    if !versions_compatible(hello) {
        write_hello_bounded(
            stream,
            &HostHello::rejected(incompatible_versions_message(hello)),
        )?;
        return Ok(());
    }

    write_hello_bounded(stream, &HostHello::accepted_with_font_report())?;
    // Encoding is fallible for externally constructed envelopes with fields
    // exceeding their wire widths; a capture-derived envelope is structurally
    // bounded, so this only propagates on a genuine invariant break.
    let envelope = SnapshotEnvelope::from_terminal(terminal, config.snapshot_limits)
        .encode()
        .context("encode session snapshot")?;
    write_frame_bounded(stream, &HostFrame::Snapshot(envelope))?;

    let id = *next_client_id;
    *next_client_id += 1;
    // Clone BOTH fds before spawning the reader thread. If the writer-side
    // clone were attempted after the spawn and failed (fd exhaustion is the
    // exact stress this path faces), the `?` would return with the reader
    // thread already running and no ClientConnection entry to evict it
    // through the teardown path, orphaning the thread and its cloned fd.
    // With both clones up front, a clone failure leaves nothing behind.
    let writer = stream.try_clone().context("clone session-host writer")?;
    let reader = stream.try_clone().context("clone session-host client")?;
    admit_client(
        clients,
        id,
        writer,
        spawn_client_reader(id, reader, client_tx.clone()),
    );
    Ok(())
}

/// Final admission step for an accepted client: on a successful reader spawn
/// the connection joins the broadcast set; on a spawn failure ONLY this client
/// is evicted (its socket is shut down so the far side observes a disconnect
/// instead of a silent wedge) and the host keeps serving everyone else. Split
/// from [`handle_attach`] so the failure arm is unit-testable without
/// exhausting real OS threads.
fn admit_client(
    clients: &mut Vec<ClientConnection>,
    id: u64,
    writer: UnixStream,
    spawn_result: io::Result<()>,
) {
    match spawn_result {
        Ok(()) => clients.push(ClientConnection {
            id,
            stream: writer,
            font: None,
        }),
        Err(_) => {
            // Both fd clones close: `writer` drops here and the shutdown
            // reaches the reader clone through the shared socket, mirroring
            // the eviction path in `broadcast`.
            let _ = writer.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// The observable state of the hosted child while reaping it after PTY EOF.
enum ChildWaitState {
    /// The child has been reaped; carries its exit code (may be `None`).
    Exited(Option<i32>),
    /// The child is still running (a process that closed its tty but lingers).
    Alive,
    /// `try_wait` itself failed; treat as terminal so the host stops waiting.
    Errored,
}

/// Poll `probe` until it reports the child gone or `grace` elapses, sleeping
/// `step` between polls. Returns the exit code on exit, or `None` on timeout /
/// error. Split out from [`bounded_child_wait`] so the timeout path is unit
/// testable without a real PTY child.
fn poll_child_exit<F>(mut probe: F, grace: Duration, step: Duration) -> Option<i32>
where
    F: FnMut() -> ChildWaitState,
{
    let deadline = Instant::now() + grace;
    loop {
        match probe() {
            ChildWaitState::Exited(code) => return code,
            ChildWaitState::Errored => return None,
            ChildWaitState::Alive => {
                if Instant::now() >= deadline {
                    return None;
                }
                thread::sleep(step);
            }
        }
    }
}

/// Reap the hosted child within a bounded grace after PTY-master EOF.
///
/// EOF means all slave fds closed, which is normally the child exiting but can
/// also be a process that closed its controlling tty and lingers. Poll
/// `try_wait` up to [`CHILD_EXIT_DRAIN_GRACE`] rather than blocking forever in
/// `wait`; return the child's exit code if it goes, or `None` on timeout so the
/// host still broadcasts `SessionExit` and tears down instead of wedging.
fn bounded_child_wait(session: &mut PtySession) -> Option<i32> {
    poll_child_exit(
        || match session.try_wait() {
            Ok(Some(status)) => ChildWaitState::Exited(status.code()),
            Ok(None) => ChildWaitState::Alive,
            Err(_) => ChildWaitState::Errored,
        },
        CHILD_EXIT_DRAIN_GRACE,
        HOST_LOOP_SLEEP,
    )
}

fn drain_pty_events(
    pty_rx: &Receiver<PtyEvent>,
    terminal: &mut Terminal,
    pty_writer: &HostPtyWriter,
    clients: &mut Vec<ClientConnection>,
    session: &mut PtySession,
    session_alive: &mut bool,
    exit_code: &mut Option<i32>,
) -> Result<()> {
    let mut processed = 0;
    while let Some(event) = next_pty_event(pty_rx, processed) {
        processed += 1;
        match event {
            PtyEvent::Output(bytes) => {
                terminal.advance(&bytes);
                let host_output = terminal.take_host_output();
                if !host_output.is_empty() {
                    // Non-blocking enqueue: never park the host loop on the fd.
                    pty_writer.write(&host_output);
                }
                broadcast(clients, &HostFrame::Output(bytes));
                broadcast(
                    clients,
                    &HostFrame::Invalidate {
                        render_revision: terminal.render_revision(),
                    },
                );
            }
            PtyEvent::Eof => {
                if *session_alive {
                    // Master EOF means every slave fd closed, NOT necessarily
                    // that the child exited. A process that closes its controlling
                    // tty and lingers (a daemonizing wrapper) delivers EOF while it
                    // stays alive, so an unbounded `wait()` here would park the whole
                    // host loop forever. Bound the reap: poll `try_wait` up to the
                    // drain grace, then report exit regardless so clients are freed.
                    *exit_code = bounded_child_wait(session);
                    *session_alive = false;
                    broadcast(
                        clients,
                        &HostFrame::SessionExit {
                            exit_code: *exit_code,
                        },
                    );
                }
            }
            PtyEvent::Error(error) => {
                broadcast(clients, &HostFrame::Error(error.to_string()));
                return Err(error).context("read hosted pty");
            }
        }
    }
    Ok(())
}

/// The rejection sent to a client whose protocol or snapshot versions differ
/// from this host's. A host keeps the versions of the binary that started it, so
/// after an upgrade a session it still hosts cannot be attached by the newer
/// client; the message says which side holds which version and what to do.
fn incompatible_versions_message(hello: &ClientHello) -> String {
    format!(
        "incompatible protocol versions: this client uses host_protocol={} snapshot_format={} \
         snapshot_protocol={}, but this session is hosted by a different OdyTTY version that \
         expects host_protocol={} snapshot_format={} snapshot_protocol={}; keep using the version \
         that started the session until it ends, or end the session from that version",
        hello.host_protocol_version,
        hello.snapshot_format_version,
        hello.snapshot_protocol_version,
        super::protocol::HOST_PROTOCOL_VERSION,
        SNAPSHOT_FORMAT_VERSION,
        SNAPSHOT_PROTOCOL_VERSION
    )
}

/// Fetch one event without exceeding the per-loop fairness budget. Kept
/// separate from event handling so the starvation boundary is unit-testable
/// without constructing a live PTY session.
fn next_pty_event(pty_rx: &Receiver<PtyEvent>, processed: usize) -> Option<PtyEvent> {
    if processed >= MAX_PTY_EVENTS_PER_TICK {
        return None;
    }
    pty_rx.try_recv().ok()
}

/// Drain queued client events into the PTY / terminal. Returns `Ok(true)` when a
/// client asked the host to terminate ([`ClientFrame::Shutdown`]), so `run_host`
/// can break its loop and tear down; `Ok(false)` for normal traffic.
fn drain_client_events(
    client_rx: &Receiver<ClientEvent>,
    clients: &mut Vec<ClientConnection>,
    pty_writer: &HostPtyWriter,
    terminal: &mut Terminal,
    session: &mut PtySession,
) -> Result<bool> {
    // Drain the whole pending batch first, then act. Input is applied in order,
    // but resizes are coalesced: only the last resize from a still-attached
    // client is applied per drain, so a peer flooding column-changing resizes
    // (each of which drives a synchronous reflow) costs a single reflow per host
    // loop tick instead of one per frame.
    let mut batch = Vec::new();
    let mut processed = 0;
    while let Some(event) = next_client_event(client_rx, processed) {
        processed += 1;
        batch.push(event);
    }

    let mut shutdown_requested = false;
    for event in &batch {
        match event {
            ClientEvent::Frame(id, ClientFrame::Input(bytes)) => {
                if has_client(clients, *id) {
                    // Non-blocking enqueue: a client flooding input at a job
                    // that stopped reading stdin can no longer wedge the loop.
                    pty_writer.write(bytes);
                }
            }
            // Resizes are deferred and coalesced after the drain.
            ClientEvent::Frame(_, ClientFrame::Resize { .. }) => {}
            ClientEvent::Frame(
                id,
                ClientFrame::FontReport {
                    focused,
                    size_millipx,
                    family,
                },
            ) => record_font_report(clients, *id, *focused, *size_millipx, family),
            ClientEvent::Frame(id, ClientFrame::FontWithdraw) => {
                withdraw_font_report(clients, *id);
            }
            ClientEvent::Frame(_, ClientFrame::Shutdown) => {
                // Whole-session kill. Keep processing so already-queued frames
                // are handled, but flag the loop to tear down after this batch.
                shutdown_requested = true;
            }
            ClientEvent::Frame(id, ClientFrame::Detach)
            | ClientEvent::Disconnected(id)
            | ClientEvent::Error(id) => {
                clients.retain(|client| client.id != *id);
            }
        }
    }

    sync_font_authority(clients, terminal);

    if let Some(dimensions) = latest_resize_in(&batch, clients) {
        // Clamp happens in `latest_resize_in`, BEFORE the terminal-model resize
        // allocates the grid (the PTY winsize u16 clamp in `session.resize` runs
        // too late to protect it).
        apply_resize(terminal, dimensions, |dimensions| {
            session.resize(dimensions)
        });
        // Broadcast the applied dimensions to EVERY client, not just the one
        // that requested the resize. A bare `Invalidate` only triggers a repaint;
        // the peers' mirrors would keep advancing at their old width against
        // output the host now formats for `dimensions`. `Resized` carries the new
        // grid so each mirror resizes before it repaints (and carries the same
        // render revision an `Invalidate` would, so it doubles as the repaint
        // signal). The requesting client already resized its own mirror locally;
        // its pump guards the echo to a no-op when the dimensions are unchanged.
        broadcast(
            clients,
            &HostFrame::Resized {
                columns: dimensions.columns as u32,
                rows: dimensions.rows as u32,
                render_revision: terminal.render_revision(),
            },
        );
    }
    Ok(shutdown_requested)
}

/// Apply one coalesced resize: the terminal model first (so the grid the
/// clients are told about is the grid the host formats for), then the PTY
/// window size. A PTY resize failure is logged and does not end the host: it
/// races the child's exit (the slave side is already closed) or is a transient
/// ioctl error, and the host loop reports the real end of the session through
/// the child-exit and PTY-EOF paths with its exit code and final output intact.
/// Ending the host here would instead kill a session that would otherwise exit
/// normally. The model and the clients' mirrors stay in step with each other; a
/// later resize repeats the PTY call.
fn apply_resize(
    terminal: &mut Terminal,
    dimensions: Dimensions,
    resize_pty: impl FnOnce(Dimensions) -> Result<()>,
) {
    terminal.resize(dimensions.columns, dimensions.rows);
    if let Err(error) = resize_pty(dimensions) {
        tracing::warn!("session-host: PTY resize failed, keeping the session: {error:#}");
    }
}

fn next_client_event(client_rx: &Receiver<ClientEvent>, processed: usize) -> Option<ClientEvent> {
    if processed >= MAX_CLIENT_EVENTS_PER_TICK {
        return None;
    }
    client_rx.try_recv().ok()
}

/// Select the final resize in a drained batch whose client is still attached,
/// clamped to the model bound. Only this one dimension is applied, collapsing a
/// burst of resize frames into a single reflow.
fn latest_resize_in(batch: &[ClientEvent], clients: &[ClientConnection]) -> Option<Dimensions> {
    batch.iter().rev().find_map(|event| match event {
        ClientEvent::Frame(id, ClientFrame::Resize { columns, rows })
            if has_client(clients, *id) =>
        {
            Some(clamp_client_dimensions(*columns, *rows))
        }
        _ => None,
    })
}

fn broadcast(clients: &mut Vec<ClientConnection>, frame: &HostFrame) {
    clients.retain_mut(|client| {
        if write_frame_bounded(&client.stream, frame).is_ok() {
            return true;
        }
        // A failed write evicts the client, but dropping the write-side clone
        // alone leaves the reader thread's clone open: that thread would spin
        // on its idle-timeout poll forever, orphaning a thread and two fds
        // every time a client is evicted here - repeatable past the client
        // cap. shutdown(Both) closes the shared socket, so the reader
        // observes the disconnect and exits, releasing thread and fds.
        let _ = client.stream.shutdown(std::net::Shutdown::Both);
        false
    });
}

/// Store a client's font report. A focused report makes it the newest focus
/// owner; an unfocused one never takes ownership from another view. A report
/// from a client no longer attached is ignored.
pub(super) fn record_font_report(
    clients: &mut [ClientConnection],
    id: u64,
    focused: bool,
    size_millipx: u32,
    family: &str,
) {
    let newest = clients
        .iter()
        .filter_map(|client| client.font.as_ref().map(|font| font.focus_seq))
        .max()
        .unwrap_or(0);
    let Some(client) = clients.iter_mut().find(|client| client.id == id) else {
        return;
    };
    let previous = client.font.as_ref().map_or(0, |font| font.focus_seq);
    let focus_seq = if focused { newest + 1 } else { previous };
    client.font = Some(ClientFont {
        family: family.to_owned(),
        size_millipx,
        focus_seq,
    });
}

/// Forget a client's font report: the view lost its trustworthy face, so it
/// no longer answers font queries, and authority falls back to another
/// reporting view or to unsupported. The view stays attached.
pub(super) fn withdraw_font_report(clients: &mut [ClientConnection], id: u64) {
    if let Some(client) = clients.iter_mut().find(|client| client.id == id) {
        client.font = None;
    }
}

/// The view that answers font queries: the most recently focused reporting
/// view (retained while it is unfocused), else the first reporting view in
/// attach order. `None` when no attached view has reported, so a headless or
/// legacy-only session answers unsupported.
pub(super) fn font_authority(clients: &[ClientConnection]) -> Option<&ClientFont> {
    let focused = clients
        .iter()
        .filter_map(|client| client.font.as_ref())
        .filter(|font| font.focus_seq > 0)
        .max_by_key(|font| font.focus_seq);
    focused.or_else(|| clients.iter().find_map(|client| client.font.as_ref()))
}

/// Point the terminal's font report at the current authority, or clear it.
pub(super) fn sync_font_authority(clients: &[ClientConnection], terminal: &mut Terminal) {
    match font_authority(clients) {
        Some(font) => terminal.set_font_report(&font.family, font.size_millipx as f32 / 1000.0),
        None => terminal.clear_font_report(),
    }
}

fn has_client(clients: &[ClientConnection], id: u64) -> bool {
    clients.iter().any(|client| client.id == id)
}

/// Spawn the PTY output pump. Fallible: thread creation can fail under
/// resource exhaustion, and a startup spawn failure must surface as a visible
/// host error rather than a panic unwinding the caller.
fn spawn_pty_reader(mut reader: Box<dyn Read + Send>, tx: SyncSender<PtyEvent>) -> io::Result<()> {
    thread::Builder::new()
        .name("odytty-host-pty-reader".to_owned())
        .spawn(move || {
            let mut buffer = [0; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => {
                        let _ = tx.send(PtyEvent::Eof);
                        break;
                    }
                    Ok(len) => {
                        if tx.send(PtyEvent::Output(buffer[..len].to_vec())).is_err() {
                            break;
                        }
                    }
                    // EINTR is a retry, not an error: a signal delivery mid-read
                    // must not tear down the whole session's output pump.
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        let _ = tx.send(PtyEvent::Error(error));
                        break;
                    }
                }
            }
        })
        .map(|_| ())
}

/// Spawn the per-client frame reader. Fallible: this runs in the host main
/// loop AFTER the handshake accepted the client, so a thread-spawn failure
/// under resource exhaustion must reject only this client - a panic here
/// would take down the hosted shell for every attached client at exactly the
/// moment the machine is under stress.
fn spawn_client_reader(
    id: u64,
    mut stream: UnixStream,
    tx: SyncSender<ClientEvent>,
) -> io::Result<()> {
    thread::Builder::new()
        .name(format!("odytty-host-client-{id}"))
        .spawn(move || {
            // Poll with a bounded read timeout instead of blocking forever. A client
            // that sends a frame header and then withholds the body would otherwise
            // pin this thread and its client slot indefinitely (repeatable to the
            // client cap to wedge every slot). Idle time BETWEEN frames stays
            // legitimate: a timeout with no partial frame is ignored, so a quiet
            // attached client is never detached. Best-effort: if the socket rejects
            // the timeout the reader falls back to blocking (the prior behavior).
            let _ = stream.set_read_timeout(Some(CLIENT_READ_POLL_TIMEOUT));
            let mut reader = ClientFrameReader::default();
            let mut frame_started: Option<Instant> = None;
            loop {
                match reader.read(&mut stream) {
                    Ok(ClientFramePoll::Frame(frame)) => {
                        frame_started = None;
                        // Both Detach and Shutdown are terminal for this reader: the
                        // client is going away (detach) or the whole host is (kill).
                        let last = matches!(frame, ClientFrame::Detach | ClientFrame::Shutdown);
                        if tx.send(ClientEvent::Frame(id, frame)).is_err() || last {
                            break;
                        }
                    }
                    Ok(ClientFramePoll::PartialTimeout) => {
                        // A frame is half-received. Start (or continue) the stall
                        // clock; reclaim the slot if the body stays withheld too long.
                        let started = *frame_started.get_or_insert_with(Instant::now);
                        if started.elapsed() >= CLIENT_FRAME_STALL_DEADLINE {
                            let _ = tx.send(ClientEvent::Error(id));
                            break;
                        }
                    }
                    Ok(ClientFramePoll::IdleTimeout) => {
                        // Idle between frames: keep waiting, do not detach.
                        frame_started = None;
                    }
                    Err(error) if error.is_disconnect() => {
                        let _ = tx.send(ClientEvent::Disconnected(id));
                        break;
                    }
                    Err(_) => {
                        let _ = tx.send(ClientEvent::Error(id));
                        break;
                    }
                }
            }
        })
        .map(|_| ())
}

/// Poll for the host's socket until `timeout`. A host child that exits first
/// (bad arguments, refused runtime dir, early panic) will never bind, so its
/// exit ends the wait at once instead of costing the whole budget. The cause
/// is in the rotated log the caller's context points to. Connect is tried
/// before `try_wait`, so a host that bound and then exited still reports its
/// socket result.
fn wait_for_socket(
    child: &mut Child,
    socket_path: &std::path::Path,
    timeout: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        let error = match super::connect::connect_within(socket_path, Duration::ZERO) {
            Ok(_) => return Ok(()),
            Err(error) => error,
        };
        if let Some(status) = child.try_wait().context("poll session-host process")? {
            bail!("session-host exited before its socket was ready ({status})");
        }
        if Instant::now() >= deadline {
            return Err(error).with_context(|| format!("connect {}", socket_path.display()));
        }
        thread::sleep(HOST_LOOP_SLEEP);
    }
}

fn parse_internal_host_args(args: &[String]) -> Result<HostConfig> {
    let mut config = HostConfig::new("default");
    // Applied after the loop so the result does not depend on flag order: the
    // directory belongs to whichever command the arguments finally select.
    let mut working_directory: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session-id" => {
                index += 1;
                config.session_id = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--session-id requires a value"))?
                    .clone();
                index += 1;
            }
            "--socket" => {
                index += 1;
                config.socket_path =
                    Some(PathBuf::from(args.get(index).ok_or_else(|| {
                        anyhow::anyhow!("--socket requires a value")
                    })?));
                index += 1;
            }
            "--runtime-dir" => {
                index += 1;
                config.runtime_base =
                    Some(PathBuf::from(args.get(index).ok_or_else(|| {
                        anyhow::anyhow!("--runtime-dir requires a value")
                    })?));
                index += 1;
            }
            "--idle-timeout-ms" => {
                index += 1;
                let millis = parse_u64(args.get(index), "--idle-timeout-ms")?;
                config.detached_idle_timeout = Duration::from_millis(millis);
                index += 1;
            }
            "--max-scrollback-rows" => {
                index += 1;
                config.snapshot_limits.max_scrollback_rows =
                    parse_usize(args.get(index), "--max-scrollback-rows")?;
                index += 1;
            }
            "--cols" => {
                index += 1;
                let columns = parse_usize(args.get(index), "--cols")?;
                config.dimensions = Dimensions::new(columns, config.dimensions.rows);
                index += 1;
            }
            "--rows" => {
                index += 1;
                let rows = parse_usize(args.get(index), "--rows")?;
                config.dimensions = Dimensions::new(config.dimensions.columns, rows);
                index += 1;
            }
            "--ambiguous-wide" => {
                config.ambiguous_wide = true;
                index += 1;
            }
            "--working-directory" => {
                index += 1;
                working_directory =
                    Some(PathBuf::from(args.get(index).ok_or_else(|| {
                        anyhow::anyhow!("--working-directory requires a value")
                    })?));
                index += 1;
            }
            "--shell-command" => {
                index += 1;
                config.command = HostCommand::ShellCommand(
                    args.get(index)
                        .ok_or_else(|| anyhow::anyhow!("--shell-command requires a value"))?
                        .clone(),
                );
                index += 1;
            }
            "--exec" => {
                index += 1;
                let program = OsString::from(
                    args.get(index)
                        .ok_or_else(|| anyhow::anyhow!("--exec requires a program"))?,
                );
                let rest = args[index + 1..].iter().map(OsString::from).collect();
                config.command = HostCommand::Exec {
                    program,
                    args: rest,
                    working_directory: None,
                };
                // Everything after the program belongs to the child.
                break;
            }
            value => bail!("unknown session-host argument: {value}"),
        }
    }
    if let Some(path) = working_directory {
        match &mut config.command {
            HostCommand::DefaultShell { working_directory }
            | HostCommand::Exec {
                working_directory, ..
            } => *working_directory = Some(path),
            HostCommand::ShellCommand(_) => {
                bail!("--working-directory is not supported with --shell-command")
            }
        }
    }
    Ok(config)
}

fn validate_scrollback_bound(limits: SnapshotCaptureLimits) -> Result<()> {
    if limits.max_scrollback_rows == 0 {
        bail!("session-host max_scrollback_rows must be nonzero");
    }
    Ok(())
}

fn parse_usize(value: Option<&String>, name: &str) -> Result<usize> {
    let parsed = value
        .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))?
        .parse::<usize>()
        .with_context(|| format!("parse {name}"))?;
    if parsed == 0 {
        bail!("{name} must be nonzero");
    }
    Ok(parsed)
}

fn parse_u64(value: Option<&String>, name: &str) -> Result<u64> {
    value
        .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))?
        .parse::<u64>()
        .with_context(|| format!("parse {name}"))
}

#[derive(Debug)]
pub(super) struct ClientConnection {
    pub(super) id: u64,
    pub(super) stream: UnixStream,
    /// The view's last valid font report, present only for a client that
    /// negotiated the font-report extension. Never set for a legacy client.
    pub(super) font: Option<ClientFont>,
}

/// One attached view's reported loaded primary family and logical size, with
/// the order in which it last reported input focus (`0` = never focused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClientFont {
    pub(super) family: String,
    pub(super) size_millipx: u32,
    pub(super) focus_seq: u64,
}

#[derive(Debug)]
enum PtyEvent {
    Output(Vec<u8>),
    Eof,
    Error(io::Error),
}

#[derive(Debug)]
enum ClientEvent {
    Frame(u64, ClientFrame),
    Disconnected(u64),
    Error(u64),
}

#[cfg(test)]
mod hardening_tests {
    use super::super::protocol::{HOST_PROTOCOL_MAGIC, MAX_CLIENT_RESIZE_DIM};
    use super::*;
    use crate::core::SnapshotEnvelopeCaps;
    use std::io::Write;
    use std::os::unix::net::UnixStream;

    // ---- helpers ----

    /// Build a `ClientConnection` with the given id backed by a live socket pair.
    /// The returned peer end must be kept alive for the connection to stay open.
    fn client_connection(id: u64) -> (ClientConnection, UnixStream) {
        let (peer, near) = UnixStream::pair().expect("socketpair");
        (
            ClientConnection {
                id,
                stream: near,
                font: None,
            },
            peer,
        )
    }

    // ---- PTY output queue bounds and loop fairness ----

    #[test]
    fn pty_event_queue_has_a_fixed_capacity() {
        let (tx, _rx) = mpsc::sync_channel(PTY_EVENT_QUEUE_CAP);
        for _ in 0..PTY_EVENT_QUEUE_CAP {
            tx.try_send(PtyEvent::Eof).expect("queue entry fits");
        }
        assert!(matches!(
            tx.try_send(PtyEvent::Eof),
            Err(mpsc::TrySendError::Full(PtyEvent::Eof))
        ));
    }

    #[test]
    fn pty_event_drain_yields_after_the_per_tick_budget() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..=MAX_PTY_EVENTS_PER_TICK {
            tx.send(PtyEvent::Eof).expect("receiver remains live");
        }

        let mut processed = 0;
        while next_pty_event(&rx, processed).is_some() {
            processed += 1;
        }

        assert_eq!(processed, MAX_PTY_EVENTS_PER_TICK);
        assert!(matches!(rx.try_recv(), Ok(PtyEvent::Eof)));
    }

    #[test]
    fn client_event_queue_has_a_fixed_capacity() {
        let (tx, _rx) = mpsc::sync_channel(CLIENT_EVENT_QUEUE_CAP);
        for id in 0..CLIENT_EVENT_QUEUE_CAP as u64 {
            tx.try_send(ClientEvent::Disconnected(id))
                .expect("queue entry fits");
        }
        assert!(matches!(
            tx.try_send(ClientEvent::Disconnected(u64::MAX)),
            Err(mpsc::TrySendError::Full(ClientEvent::Disconnected(
                u64::MAX
            )))
        ));
    }

    #[test]
    fn client_event_drain_yields_after_the_per_tick_budget() {
        let (tx, rx) = mpsc::channel();
        for id in 0..=MAX_CLIENT_EVENTS_PER_TICK as u64 {
            tx.send(ClientEvent::Disconnected(id))
                .expect("receiver remains live");
        }

        let mut processed = 0;
        while next_client_event(&rx, processed).is_some() {
            processed += 1;
        }

        assert_eq!(processed, MAX_CLIENT_EVENTS_PER_TICK);
        assert!(matches!(
            rx.try_recv(),
            Ok(ClientEvent::Disconnected(id)) if id == MAX_CLIENT_EVENTS_PER_TICK as u64
        ));
    }

    // ---- socket unlink guard ----

    #[test]
    fn socket_unlink_guard_removes_the_socket_on_drop() {
        // The guard must unlink the socket on ANY exit, so a stale <id>.sock never
        // lingers after an error/panic exit to confuse the next connect.
        let scratch = crate::test_dirs::ScratchDir::new("odytty-session-unlink");
        let dir = scratch.path();
        let socket = dir.join("session-guard.sock");
        std::fs::write(&socket, b"").expect("create fake socket file");
        assert!(socket.exists(), "precondition: socket file exists");
        {
            let _guard = SocketUnlinkGuard {
                socket: socket.clone(),
            };
        }
        assert!(
            !socket.exists(),
            "SocketUnlinkGuard did not unlink the socket on drop"
        );
        // Dropping a guard for an already-absent socket must not panic.
        {
            let _guard = SocketUnlinkGuard {
                socket: socket.clone(),
            };
        }
    }

    // ---- bounded child wait on PTY EOF ----

    #[test]
    fn poll_child_exit_returns_the_code_once_the_child_is_gone() {
        // A child that exits after a couple of polls yields its code promptly.
        let mut polls = 0;
        let code = poll_child_exit(
            || {
                polls += 1;
                if polls >= 2 {
                    ChildWaitState::Exited(Some(7))
                } else {
                    ChildWaitState::Alive
                }
            },
            Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert_eq!(code, Some(7));
    }

    #[test]
    fn poll_child_exit_times_out_on_a_lingering_child_instead_of_hanging() {
        // A process that closed its controlling tty but stays alive delivers EOF
        // while `try_wait` keeps reporting Alive; the poll must return None within
        // the grace rather than blocking the host loop forever.
        let start = Instant::now();
        let code = poll_child_exit(
            || ChildWaitState::Alive,
            Duration::from_millis(120),
            Duration::from_millis(5),
        );
        assert_eq!(code, None, "a lingering child must time out to None");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "poll_child_exit exceeded its grace: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn poll_child_exit_treats_a_wait_error_as_terminal() {
        let code = poll_child_exit(
            || ChildWaitState::Errored,
            Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert_eq!(code, None);
    }

    // ---- resize coalescing ----

    #[test]
    fn resize_burst_coalesces_to_the_latest_dimensions() {
        let (client, _peer) = client_connection(7);
        let clients = vec![client];
        let batch = vec![
            ClientEvent::Frame(
                7,
                ClientFrame::Resize {
                    columns: 80,
                    rows: 24,
                },
            ),
            ClientEvent::Frame(7, ClientFrame::Input(b"typed".to_vec())),
            ClientEvent::Frame(
                7,
                ClientFrame::Resize {
                    columns: 100,
                    rows: 30,
                },
            ),
            ClientEvent::Frame(
                7,
                ClientFrame::Resize {
                    columns: 120,
                    rows: 40,
                },
            ),
        ];
        // A burst of three resizes collapses to a single applied dimension: the
        // last one from a still-attached client.
        assert_eq!(
            latest_resize_in(&batch, &clients),
            Some(Dimensions::new(120, 40))
        );
    }

    #[test]
    fn resize_from_a_departed_client_is_not_applied() {
        // No attached clients: a resize left in the batch by a client that has
        // since detached must be dropped.
        let clients: Vec<ClientConnection> = Vec::new();
        let batch = vec![ClientEvent::Frame(
            7,
            ClientFrame::Resize {
                columns: 120,
                rows: 40,
            },
        )];
        assert_eq!(latest_resize_in(&batch, &clients), None);
    }

    #[test]
    fn client_resize_dimensions_are_clamped_to_the_model_bound() {
        // Per-axis clamp holds, and the total-cell budget then reduces rows:
        // a 4096 x 4096 request is ~16.7M cells, past what the default
        // snapshot decoder accepts, so accepting it would make every future
        // snapshot of the session undecodable for its own consumers.
        let budget = SnapshotEnvelopeCaps::default().max_self_decodable_visible_cells();
        let clamped = clamp_client_dimensions(u32::MAX, u32::MAX);
        assert_eq!(clamped.columns, MAX_CLIENT_RESIZE_DIM);
        assert!(clamped.rows >= 1);
        assert!(clamped.columns * clamped.rows <= budget);
        // Realistic sizes pass through untouched.
        assert_eq!(clamp_client_dimensions(100, 40), Dimensions::new(100, 40));
        assert_eq!(clamp_client_dimensions(500, 200), Dimensions::new(500, 200));
        // Columns are preserved at the expense of rows.
        let wide = clamp_client_dimensions(4096, 4096);
        assert_eq!(wide.columns, 4096);
        assert_eq!(wide.rows, budget / 4096);
    }

    #[test]
    fn admit_client_pushes_the_connection_on_successful_reader_spawn() {
        let (writer, _peer) = UnixStream::pair().expect("socketpair");
        let mut clients = Vec::new();
        admit_client(&mut clients, 7, writer, Ok(()));
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].id, 7);
    }

    #[test]
    fn admit_client_evicts_only_the_failed_client_on_reader_spawn_error() {
        // A reader-thread spawn failure (resource exhaustion) must reject
        // ONLY the new client: the connection is dropped with a visible
        // shutdown, and every already-attached client keeps its slot. A panic
        // here would kill the hosted shell for everyone at exactly the moment
        // the machine is under stress.
        let (existing_writer, _existing_peer) = UnixStream::pair().expect("socketpair");
        let mut clients = vec![ClientConnection {
            id: 1,
            stream: existing_writer,
            font: None,
        }];
        let (writer, peer) = UnixStream::pair().expect("socketpair");
        // Install the read timeout BEFORE the eviction closes the far end:
        // macOS rejects setsockopt(SO_RCVTIMEO) with EINVAL once the peer has
        // been shutdown(Both) and dropped, while Linux accepts it. Setting it
        // while the pair is still connected is deterministic on both.
        peer.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set peer timeout");
        admit_client(
            &mut clients,
            2,
            writer,
            Err(io::Error::other("thread spawn failed")),
        );
        assert_eq!(clients.len(), 1, "existing client keeps its slot");
        assert_eq!(clients[0].id, 1);
        // The failed client's socket was shut down: the far side observes a
        // clean disconnect instead of a silently wedged attach. Platforms
        // differ on how a shutdown(Both)+drop surfaces to the reader: Linux
        // reports Ok(0) EOF, while macOS/BSD reports ECONNRESET for the same
        // clean teardown. Both count as "disconnect observed"; anything else
        // (data, a timeout, a different error) still fails.
        let mut buffer = [0u8; 8];
        match (&peer).read(&mut buffer) {
            Ok(0) => {}
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
            Ok(n) => panic!("far side must see a disconnect, got {n} bytes"),
            Err(error) => panic!("far side must see a disconnect, got {error}"),
        }
    }

    // ---- total-handshake deadline ----

    #[test]
    fn slow_handshake_hello_is_abandoned_at_the_total_deadline() {
        let (mut client, server) = UnixStream::pair().expect("socketpair");
        // Part of the magic, then silence with the connection kept open, so
        // this exercises the deadline rather than a clean EOF.
        client
            .write_all(&HOST_PROTOCOL_MAGIC[..2])
            .expect("partial magic");
        let deadline = Instant::now() + Duration::from_millis(120);
        let mut pending = PendingHandshake::new(server, deadline).expect("pending");

        let start = Instant::now();
        assert!(matches!(
            pending.poll(Instant::now()),
            HandshakeProgress::Pending
        ));
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "a poll never waits for more bytes"
        );
        match pending.poll(deadline) {
            HandshakeProgress::Failed(message) => assert!(message.contains("deadline")),
            other => panic!("expected the deadline to fail the handshake, got {other:?}"),
        }
        drop(client);
    }

    #[test]
    fn accepts_are_bounded_per_turn_and_excess_handshakes_are_rejected() {
        let dir = crate::test_dirs::fresh_socket_dir("oac");
        let path = dir.join("a.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");
        let peers: Vec<UnixStream> = (0..MAX_PENDING_HANDSHAKES + MAX_ACCEPTS_PER_TICK)
            .map(|_| {
                let peer = UnixStream::connect(&path).expect("connect");
                // Armed before the host can reject and close: macOS refuses
                // `SO_RCVTIMEO` with `EINVAL` on a peer-closed socket.
                peer.set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("timeout");
                peer
            })
            .collect();
        let mut pending = Vec::new();

        accept_pending_clients(&listener, &mut pending).expect("first turn");
        assert_eq!(
            pending.len(),
            MAX_ACCEPTS_PER_TICK,
            "one turn accepts a bounded batch"
        );
        accept_pending_clients(&listener, &mut pending).expect("second turn");
        assert_eq!(
            pending.len(),
            MAX_PENDING_HANDSHAKES,
            "pending handshakes are capped"
        );

        // Every connection past the cap was told why instead of hanging.
        let mut rejected = 0;
        for mut peer in peers.into_iter().skip(MAX_PENDING_HANDSHAKES) {
            let hello = super::super::protocol::read_host_hello(&mut peer).expect("hello");
            assert!(hello.into_result().is_err());
            rejected += 1;
        }
        assert_eq!(rejected, MAX_ACCEPTS_PER_TICK);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- post-handshake reader timeout ----

    #[test]
    fn withheld_frame_payload_surfaces_as_a_partial_timeout() {
        let (client, server) = UnixStream::pair().expect("socketpair");
        server
            .set_read_timeout(Some(Duration::from_millis(40)))
            .expect("set poll timeout");
        let mut server = server;
        let mut reader = ClientFrameReader::default();

        // (a) No bytes yet: idle between frames must not detach.
        match reader.read(&mut server).expect("idle read") {
            ClientFramePoll::IdleTimeout => {}
            other => panic!("expected IdleTimeout with no data, got {other:?}"),
        }

        // (b) Send a frame header claiming a large payload, then withhold it.
        let mut client = client;
        client.write_all(&[101]).expect("kind"); // Input frame
        client
            .write_all(&1000u32.to_be_bytes())
            .expect("declared length");
        client.flush().expect("flush header");

        let mut saw_partial = false;
        for _ in 0..8 {
            match reader.read(&mut server).expect("partial read") {
                ClientFramePoll::PartialTimeout => {
                    saw_partial = true;
                    break;
                }
                ClientFramePoll::IdleTimeout => {}
                other => panic!("unexpected poll while withheld: {other:?}"),
            }
        }
        assert!(
            saw_partial,
            "a received header with a withheld body must report PartialTimeout"
        );

        // (c) Deliver the body: the frame now completes, proving the reader
        // resumed the partial frame rather than desyncing.
        client.write_all(&vec![b'x'; 1000]).expect("body");
        client.flush().expect("flush body");
        loop {
            match reader.read(&mut server).expect("complete read") {
                ClientFramePoll::Frame(ClientFrame::Input(bytes)) => {
                    assert_eq!(bytes.len(), 1000);
                    break;
                }
                ClientFramePoll::PartialTimeout | ClientFramePoll::IdleTimeout => {}
                other => panic!("unexpected poll while completing: {other:?}"),
            }
        }
    }
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn working_directory_of(config: &HostConfig) -> Option<&PathBuf> {
        match &config.command {
            HostCommand::DefaultShell { working_directory }
            | HostCommand::Exec {
                working_directory, ..
            } => working_directory.as_ref(),
            HostCommand::ShellCommand(_) => None,
        }
    }

    #[test]
    fn working_directory_reaches_the_default_shell_in_either_order() {
        for list in [
            &["--working-directory", "/work", "--cols", "90"][..],
            &["--cols", "90", "--working-directory", "/work"][..],
        ] {
            let config = parse_internal_host_args(&args(list)).expect("parse");
            assert_eq!(working_directory_of(&config), Some(&PathBuf::from("/work")));
        }
    }

    #[test]
    fn the_ambiguous_width_reaches_the_host_process_ahead_of_the_child_arguments() {
        for wide in [true, false] {
            let mut config = HostConfig::new("aw");
            config.ambiguous_wide = wide;
            config.command = HostCommand::Exec {
                program: "prog".into(),
                args: vec!["--ambiguous-wide".into()],
                working_directory: None,
            };
            let command = host_process_command(
                PathBuf::from("odytty"),
                &config,
                std::path::Path::new("/run/aw.sock"),
            );
            let argv: Vec<String> = command
                .get_args()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let parsed = parse_internal_host_args(&argv).expect("parse");
            assert_eq!(parsed.ambiguous_wide, wide, "{argv:?}");
            let HostCommand::Exec { args, .. } = &parsed.command else {
                panic!("expected an exec command");
            };
            assert_eq!(
                args,
                &[OsString::from("--ambiguous-wide")],
                "the child keeps its own arguments"
            );
        }
        assert!(
            !parse_internal_host_args(&args(&[]))
                .expect("defaults")
                .ambiguous_wide
        );
    }

    #[test]
    fn zero_dimensions_are_refused_at_the_argument_boundary() {
        for list in [&["--cols", "0"][..], &["--rows", "0"][..]] {
            assert!(parse_internal_host_args(&args(list)).is_err(), "{list:?}");
        }
        let config = parse_internal_host_args(&args(&[])).expect("defaults parse");
        assert!(config.dimensions.columns > 0 && config.dimensions.rows > 0);
    }

    #[test]
    fn working_directory_given_before_exec_reaches_the_program() {
        let config = parse_internal_host_args(&args(&[
            "--working-directory",
            "/work",
            "--exec",
            "prog",
            "--working-directory",
            "belongs-to-the-child",
        ]))
        .expect("parse");
        assert_eq!(working_directory_of(&config), Some(&PathBuf::from("/work")));
        let HostCommand::Exec { program, args, .. } = &config.command else {
            panic!("expected an exec command");
        };
        assert_eq!(program, &OsString::from("prog"));
        assert_eq!(
            args,
            &[
                OsString::from("--working-directory"),
                OsString::from("belongs-to-the-child")
            ],
            "arguments after the program are the child's"
        );
    }

    #[test]
    fn working_directory_with_a_shell_command_is_refused_in_either_order() {
        for list in [
            &["--working-directory", "/work", "--shell-command", "ls"][..],
            &["--shell-command", "ls", "--working-directory", "/work"][..],
        ] {
            let error = parse_internal_host_args(&args(list)).expect_err("refused");
            assert!(
                error
                    .to_string()
                    .contains("not supported with --shell-command"),
                "unexpected error: {error:#}"
            );
        }
    }

    #[test]
    fn a_pty_resize_failure_keeps_the_session_and_the_model_in_step_with_clients() {
        let mut terminal = Terminal::new(80, 24);
        apply_resize(&mut terminal, Dimensions::new(100, 30), |_| {
            Err(anyhow::anyhow!("resize pty: injected failure"))
        });
        let snapshot = terminal.snapshot_with_scrollback(0);
        assert_eq!(snapshot.dimensions, Dimensions::new(100, 30));
    }

    #[test]
    fn a_successful_pty_resize_receives_the_applied_dimensions() {
        let mut terminal = Terminal::new(80, 24);
        let mut seen = None;
        apply_resize(&mut terminal, Dimensions::new(120, 40), |dimensions| {
            seen = Some(dimensions);
            Ok(())
        });
        assert_eq!(seen, Some(Dimensions::new(120, 40)));
        assert_eq!(
            terminal.snapshot_with_scrollback(0).dimensions,
            Dimensions::new(120, 40)
        );
    }

    #[test]
    fn the_version_rejection_names_both_sides_and_the_remedy() {
        let hello = ClientHello {
            host_protocol_version: 9,
            snapshot_format_version: 8,
            snapshot_protocol_version: 7,
            session_id: "s".to_owned(),
        };
        let message = incompatible_versions_message(&hello);
        assert!(message.contains("this client uses host_protocol=9 snapshot_format=8"));
        assert!(message.contains(&format!(
            "expects host_protocol={}",
            super::super::protocol::HOST_PROTOCOL_VERSION
        )));
        assert!(
            message.contains("different OdyTTY version")
                && message.contains("keep using the version that started the session"),
            "the rejection must say why and what to do: {message}"
        );
    }
}
