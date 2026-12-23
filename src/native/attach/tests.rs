// SPDX-License-Identifier: GPL-3.0-only
//! Hermetic tests for the native window-as-client attach path.
//!
//! Each test stands up an in-process fake session-host: a `UnixListener` under a
//! synthetic `0700` runtime dir that speaks the public wire protocol. It does the
//! handshake plus the initial snapshot, then runs a per-test script. No real
//! session-host process and no host-specific data are involved.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::*;
use crate::core::{Dimensions, SnapshotCaptureLimits, Terminal};
use crate::native::app::App;
use crate::native::layout::PaneRect;
use crate::native::options::NativeOptions;
use crate::native::session::{Session, WorkspaceSet};
use crate::native::viewport::WindowPadding;
use crate::session_host::protocol::{
    ClientFrame, HostFrame, HostHello, read_client_frame, read_client_hello, write_host_frame,
    write_host_hello,
};
use crate::session_host::{runtime_dir_path, session_socket_path};
use winit::event::MouseButton as WinitMouseButton;

/// A fresh `0700` runtime dir owned by the current uid, satisfying
/// `validate_socket_parent`, removed with everything in it when dropped.
struct RuntimeDir(PathBuf);

impl RuntimeDir {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for RuntimeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_runtime_dir() -> RuntimeDir {
    let dir = crate::test_dirs::fresh_socket_dir("oda");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 0700 runtime dir");
    RuntimeDir(dir)
}

/// How long a fake host waits for the client to connect, and for each single
/// read or write on the accepted stream. A host that hits it panics or sees an
/// error and drops the stream, so the client's pump reaches EOF. The bound is
/// per accept and per blocking operation, not a whole-host lifetime: a host
/// that keeps receiving frames keeps running. Helper joins have their own
/// [`JOIN_DEADLINE`].
const FAKE_HOST_DEADLINE: Duration = Duration::from_secs(10);

/// Accept one client within `deadline`, panicking (inside the host thread, so
/// [`join_within`] re-raises it) if none connects. The accepted stream reads
/// and writes under the same deadline.
fn accept_within(listener: &UnixListener, deadline: Duration) -> UnixStream {
    listener
        .set_nonblocking(true)
        .expect("nonblocking fake host listener");
    let give_up = Instant::now() + deadline;
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    Instant::now() < give_up,
                    "no attach client connected within {deadline:?}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("accept attach client: {error}"),
        }
    };
    stream
        .set_nonblocking(false)
        .expect("blocking accepted stream");
    stream
        .set_read_timeout(Some(deadline))
        .expect("fake host read deadline");
    stream
        .set_write_timeout(Some(deadline))
        .expect("fake host write deadline");
    stream
}

/// A known hosted terminal: 20x4 grid with three printed lines and the cursor
/// parked after a prompt, so live output appends predictably.
fn sample_host_terminal() -> Terminal {
    let mut terminal = Terminal::new(20, 4);
    terminal.set_scrollback_limit(100);
    terminal.advance(b"line-one\r\nline-two\r\nPROMPT$ ");
    terminal
}

/// The sample screen with two earlier lines already scrolled into history.
fn host_terminal_with_history() -> Terminal {
    let mut terminal = Terminal::new(20, 4);
    terminal.set_scrollback_limit(100);
    terminal.advance(b"hist-one\r\nhist-two\r\nhist-three\r\nline-one\r\nline-two\r\nPROMPT$ ");
    terminal
}

/// The trimmed text of the top visible row with the view scrolled `offset`
/// rows into history.
fn history_row_text(terminal: &Terminal, offset: usize) -> String {
    let snapshot = terminal.snapshot_with_scrollback(offset);
    let cols = snapshot.dimensions.columns;
    snapshot.cells[..cols]
        .iter()
        .map(|cell| cell.ch)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn snapshot_bytes(terminal: &Terminal) -> Vec<u8> {
    SnapshotEnvelope::from_terminal(terminal, SnapshotCaptureLimits::default())
        .encode()
        .expect("encode")
}

/// The trimmed text of one visible row of a terminal's snapshot.
fn row_text(terminal: &Terminal, row: usize) -> String {
    let snapshot = terminal.snapshot();
    let cols = snapshot.dimensions.columns;
    snapshot.cells[row * cols..(row + 1) * cols]
        .iter()
        .map(|cell| cell.ch)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Stand up the fake host: bind the socket, then on a thread accept one client,
/// complete the handshake, send `snapshot`, and run `script` against the accepted
/// stream. Returns the socket path and the host thread handle (its join value is
/// whatever `script` returns).
fn spawn_fake_host<T, F>(snapshot: Vec<u8>, script: F) -> (PathBuf, JoinHandle<T>)
where
    T: Send + 'static,
    F: FnOnce(UnixStream) -> T + Send + 'static,
{
    spawn_fake_host_within(snapshot, FAKE_HOST_DEADLINE, script)
}

/// [`spawn_fake_host`] with an explicit host deadline. The runtime dir is
/// removed when the host thread finishes.
fn spawn_fake_host_within<T, F>(
    snapshot: Vec<u8>,
    deadline: Duration,
    script: F,
) -> (PathBuf, JoinHandle<T>)
where
    T: Send + 'static,
    F: FnOnce(UnixStream) -> T + Send + 'static,
{
    let dir = unique_runtime_dir();
    let socket_path = dir.path().join("attach.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind fake host");
    let handle = std::thread::spawn(move || {
        let _dir = dir;
        let mut stream = accept_within(&listener, deadline);
        let _hello = read_client_hello(&mut stream).expect("read client hello");
        write_host_hello(&mut stream, &HostHello::accepted()).expect("write host hello");
        write_host_frame(&mut stream, &HostFrame::Snapshot(snapshot)).expect("write snapshot");
        script(stream)
    });
    (socket_path, handle)
}

/// Stand up a fake host at the production session-id path beneath a synthetic
/// runtime base, so the App's resolve-by-id attach path is exercised unchanged.
fn spawn_resolved_fake_host<T, F>(
    id: &str,
    snapshot: Vec<u8>,
    script: F,
) -> (RuntimeDir, JoinHandle<T>)
where
    T: Send + 'static,
    F: FnOnce(UnixStream) -> T + Send + 'static,
{
    spawn_resolved_fake_host_hello(id, HostHello::accepted(), snapshot, script)
}

/// [`spawn_resolved_fake_host`] answering with an explicit accepted hello.
fn spawn_resolved_fake_host_hello<T, F>(
    id: &str,
    hello: HostHello,
    snapshot: Vec<u8>,
    script: F,
) -> (RuntimeDir, JoinHandle<T>)
where
    T: Send + 'static,
    F: FnOnce(UnixStream) -> T + Send + 'static,
{
    let base = unique_runtime_dir();
    let runtime_dir = runtime_dir_path(base.path());
    std::fs::create_dir_all(&runtime_dir).expect("create runtime dir");
    std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 0700 runtime dir");
    let socket_path = session_socket_path(&runtime_dir, id).expect("session socket path");
    let listener = UnixListener::bind(&socket_path).expect("bind fake host");
    let handle = std::thread::spawn(move || {
        let mut stream = accept_within(&listener, FAKE_HOST_DEADLINE);
        let _hello = read_client_hello(&mut stream).expect("read client hello");
        write_host_hello(&mut stream, &hello).expect("write host hello");
        write_host_frame(&mut stream, &HostFrame::Snapshot(snapshot)).expect("write snapshot");
        script(stream)
    });
    (base, handle)
}

fn test_caps() -> SnapshotEnvelopeCaps {
    SnapshotEnvelopeCaps::default()
}

fn test_deadline() -> Duration {
    Duration::from_secs(5)
}

/// Upper bound on awaiting a spawned helper thread (the attach pump or the fake
/// host) to finish. Generous; purely a safety net so a wedged pump that never
/// EOFs fails the test fast with a clear message instead of hanging the suite.
const JOIN_DEADLINE: Duration = Duration::from_secs(30);

/// Join a spawned thread with a hard deadline, re-raising its panic if it
/// panicked, or panicking with a clear message if it does not finish in time. A
/// timed-out thread is left detached on purpose: the goal is to convert a silent
/// infinite hang into a loud, attributable failure.
fn join_within<T: Send + 'static>(handle: JoinHandle<T>, what: &str) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(handle.join());
    });
    match rx.recv_timeout(JOIN_DEADLINE) {
        Ok(Ok(value)) => value,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(_) => panic!(
            "{what} did not finish within {JOIN_DEADLINE:?}: the attach pump or \
             fake host is wedged (never EOFed). Failing fast instead of hanging \
             the suite."
        ),
    }
}

/// Shuts down both directions of a socket when dropped, including on unwind,
/// so a peer thread blocked in a read reaches EOF even while another copy of
/// the descriptor (a retained alias, or one a concurrent fork inherited) keeps
/// the socket itself open.
struct ShutdownOnDrop(UnixStream);

impl Drop for ShutdownOnDrop {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// A write-side client over `stream` whose whole-frame budget is test-sized.
fn budgeted_client(stream: UnixStream, detached: bool, budget: Duration) -> AttachClient {
    AttachClient {
        stream,
        detach: if detached {
            DetachState::Sent
        } else {
            DetachState::Pending
        },
        poisoned: false,
        write_budget: budget,
        font_ext: false,
        input: None,
    }
}

/// Poll `cond` every 5ms until it returns true or a generous CI-aware timeout
/// elapses; returns whether it became true. Replaces fixed `sleep` + assert-once
/// so a slow runner that pumps a frame late still observes the expected state.
fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return cond();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Host-side teardown that holds the connection open until the attach client
/// disconnects (a clean `Detach` frame or EOF), then returns so the stream drops.
/// Because the host does not close until the client has finished, the client's
/// read pump can never EOF mid-frame on a slow runner - every host-written frame
/// is consumed before the socket closes (the ACK-based teardown the flaky fixed
/// `sleep(150ms); drop` lacked).
fn drain_until_disconnect(mut stream: UnixStream) {
    loop {
        match read_client_frame(&mut stream) {
            // A clean `Detach` is the client signaling it is done. It arrives
            // before the client's write half is dropped (the app's
            // `Session::close` sends `Detach` and then *joins* the pump before
            // the socket drops), so we must return here rather than waiting for
            // EOF - otherwise the host never drops, the pump never EOFs, and the
            // join deadlocks.
            Ok(ClientFrame::Detach) => return,
            // Input / resize before the detach: keep holding the link open.
            Ok(_) => continue,
            // EOF / disconnect / protocol end: the client is gone, safe to drop.
            Err(_) => return,
        }
    }
}

fn collect_until_detach(mut stream: UnixStream) -> Vec<ClientFrame> {
    let mut frames = Vec::new();
    loop {
        match read_client_frame(&mut stream) {
            Ok(frame) => {
                let detached = frame == ClientFrame::Detach;
                frames.push(frame);
                if detached {
                    return frames;
                }
            }
            Err(_) => return frames,
        }
    }
}

/// Channel-backed event sink so the pump is exercisable without a winit loop.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ev {
    Redraw(SessionToken),
    Exited(SessionToken),
}

#[derive(Clone)]
struct ChannelSink(mpsc::Sender<Ev>);

impl AttachEventSink for ChannelSink {
    fn redraw(&self, session: SessionToken) {
        let _ = self.0.send(Ev::Redraw(session));
    }
    fn exited(&self, session: SessionToken) {
        let _ = self.0.send(Ev::Exited(session));
    }
}

/// A fake host that no client ever reaches gives up at its own deadline, so
/// its join fails fast instead of waiting out [`JOIN_DEADLINE`].
#[test]
fn fake_host_without_a_client_gives_up_within_its_deadline() {
    let (_socket, host) = spawn_fake_host_within(Vec::new(), Duration::from_millis(200), |_| ());
    let start = Instant::now();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        join_within(host, "unconnected fake host")
    }));
    assert!(outcome.is_err(), "the host reports that no client came");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "took {:?}",
        start.elapsed()
    );
}

/// A fake host waiting on a client that never writes stops reading at its
/// deadline and drops the stream, so nothing waiting on the host or the
/// client's pump stays blocked.
#[test]
fn fake_host_read_gives_up_within_its_deadline_on_a_silent_client() {
    let (socket, host) = spawn_fake_host_within(
        snapshot_bytes(&sample_host_terminal()),
        Duration::from_millis(300),
        drain_until_disconnect,
    );
    let (_client, _reader, _terminal) =
        AttachClient::connect_with(&socket, "silent", test_caps(), test_deadline())
            .expect("attach connects");
    let start = Instant::now();
    join_within(host, "silent-client fake host");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "took {:?}",
        start.elapsed()
    );
}

#[test]
fn snapshot_decode_repaints_full_state() {
    let host_terminal = sample_host_terminal();
    let expected = host_terminal.snapshot();
    let (socket_path, handle) = spawn_fake_host(snapshot_bytes(&host_terminal), |stream| {
        // Hold the connection open briefly so the client finishes decoding.
        std::thread::sleep(Duration::from_millis(20));
        drop(stream);
    });

    let (_client, _reader, terminal) =
        AttachClient::connect_with(&socket_path, "snap", test_caps(), test_deadline())
            .expect("attach connects and decodes snapshot");

    assert_eq!(terminal.snapshot().dimensions, expected.dimensions);
    assert_eq!(row_text(&terminal, 0), "line-one");
    assert_eq!(row_text(&terminal, 1), "line-two");
    assert_eq!(row_text(&terminal, 2), "PROMPT$");
    // Full mirror equality: the restored client terminal matches the host grid.
    assert_eq!(terminal.snapshot().cells, expected.cells);
    join_within(handle, "fake host thread");
}

#[test]
fn live_output_incremental_repaint() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            write_host_frame(&mut stream, &HostFrame::Output(b"XYZ".to_vec()))
                .expect("write output");
            // Close so the pump sees EOF and returns.
            drop(stream);
        });

    let (_client, reader, terminal) =
        AttachClient::connect_with(&socket_path, "live", test_caps(), test_deadline())
            .expect("attach connects");
    let terminal = Arc::new(Mutex::new(terminal));
    let (tx, rx) = mpsc::channel();
    let token = SessionToken(7);
    // Run the pump on its own thread and join it under a deadline: a wedged pump
    // that never EOFs must fail this test fast, not hang the suite.
    let pump_terminal = terminal.clone();
    let pump = std::thread::spawn(move || {
        run_attach_pump(reader, pump_terminal, ChannelSink(tx), token);
    });
    join_within(pump, "attach pump");

    // Output landed and appended at the restored cursor (after "PROMPT$ ").
    let term = terminal.lock().unwrap();
    assert_eq!(row_text(&term, 2), "PROMPT$ XYZ");
    drop(term);

    let events: Vec<Ev> = rx.try_iter().collect();
    assert!(
        events.contains(&Ev::Redraw(token)),
        "live output must trigger a redraw: {events:?}"
    );
    assert!(
        events.contains(&Ev::Exited(token)),
        "EOF after output must signal exit: {events:?}"
    );
    join_within(handle, "fake host thread");
}

#[test]
fn resized_frame_syncs_the_mirror_dimensions() {
    // The mirror starts at the host's snapshot dims (20x4). A `Resized`
    // frame from the host -- as broadcast when ANOTHER client resizes the shared
    // session -- must resize this client's mirror so it stops advancing at the
    // stale width, even though this client never resized its own window.
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            write_host_frame(
                &mut stream,
                &HostFrame::Resized {
                    columns: 80,
                    rows: 10,
                    render_revision: 42,
                },
            )
            .expect("write resized");
            drop(stream);
        });

    let (_client, reader, terminal) =
        AttachClient::connect_with(&socket_path, "resize-sync", test_caps(), test_deadline())
            .expect("attach connects");
    // Mirror starts at the snapshot dimensions.
    assert_eq!(terminal.screen().dimensions().columns, 20);
    assert_eq!(terminal.screen().dimensions().rows, 4);

    let terminal = Arc::new(Mutex::new(terminal));
    let (tx, rx) = mpsc::channel();
    let token = SessionToken(11);
    let pump_terminal = terminal.clone();
    let pump = std::thread::spawn(move || {
        run_attach_pump(reader, pump_terminal, ChannelSink(tx), token);
    });
    join_within(pump, "attach pump");

    // The mirror converged to the peer-applied dimensions.
    let dims = terminal.lock().unwrap().screen().dimensions();
    assert_eq!(dims.columns, 80, "mirror must adopt the host's new width");
    assert_eq!(dims.rows, 10, "mirror must adopt the host's new height");

    let events: Vec<Ev> = rx.try_iter().collect();
    assert!(
        events.contains(&Ev::Redraw(token)),
        "a resize must trigger a redraw: {events:?}"
    );
    join_within(handle, "fake host thread");
}

#[test]
fn session_exit_is_handled() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            write_host_frame(&mut stream, &HostFrame::SessionExit { exit_code: Some(0) })
                .expect("write session exit");
            drop(stream);
        });

    let (_client, reader, terminal) =
        AttachClient::connect_with(&socket_path, "exit", test_caps(), test_deadline())
            .expect("attach connects");
    let (tx, rx) = mpsc::channel();
    let token = SessionToken(3);
    // Pump must return (not hang) after SessionExit. Run it on its own thread and
    // join under a deadline so a regression here fails fast instead of hanging.
    let pump = std::thread::spawn(move || {
        run_attach_pump(
            reader,
            Arc::new(Mutex::new(terminal)),
            ChannelSink(tx),
            token,
        );
    });
    join_within(pump, "attach pump");

    let events: Vec<Ev> = rx.try_iter().collect();
    assert_eq!(events, vec![Ev::Exited(token)]);
    join_within(handle, "fake host thread");
}

#[test]
fn window_close_detaches_and_host_survives() {
    // The host reads one client frame after the handshake and reports it. A clean
    // Detach (not an abrupt EOF) is what lets the host keep the session alive.
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            read_client_frame(&mut stream).expect("read client frame")
        });

    let (mut client, _reader, _terminal) =
        AttachClient::connect_with(&socket_path, "detach", test_caps(), test_deadline())
            .expect("attach connects");
    client.detach().expect("send detach");
    // A second detach is a no-op (idempotent), and Drop must not double-send.
    client.detach().expect("idempotent detach");

    let frame = join_within(handle, "fake host thread");
    assert_eq!(frame, ClientFrame::Detach);
}

#[test]
fn resize_is_forwarded() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            read_client_frame(&mut stream).expect("read client frame")
        });

    let (mut client, _reader, _terminal) =
        AttachClient::connect_with(&socket_path, "resize", test_caps(), test_deadline())
            .expect("attach connects");
    client.resize(80, 24).expect("send resize");

    let frame = join_within(handle, "fake host thread");
    assert_eq!(
        frame,
        ClientFrame::Resize {
            columns: 80,
            rows: 24
        }
    );
}

#[test]
fn input_is_forwarded() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            read_client_frame(&mut stream).expect("read client frame")
        });

    let (mut client, _reader, _terminal) =
        AttachClient::connect_with(&socket_path, "input", test_caps(), test_deadline())
            .expect("attach connects");
    client.send_input(b"ls\n").expect("send input");

    let frame = join_within(handle, "fake host thread");
    assert_eq!(frame, ClientFrame::Input(b"ls\n".to_vec()));
}

#[test]
fn empty_input_sends_no_frame() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            // Expect the first real frame to be the resize, never an empty input.
            read_client_frame(&mut stream).expect("read client frame")
        });

    let (mut client, _reader, _terminal) =
        AttachClient::connect_with(&socket_path, "empty", test_caps(), test_deadline())
            .expect("attach connects");
    client.send_input(b"").expect("empty input is a no-op");
    client.resize(10, 5).expect("send resize");

    let frame = join_within(handle, "fake host thread");
    assert_eq!(
        frame,
        ClientFrame::Resize {
            columns: 10,
            rows: 5
        }
    );
}

#[test]
fn rejected_attach_errors_without_terminal() {
    let dir = unique_runtime_dir();
    let socket_path = dir.path().join("attach.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind fake host");
    let handle = std::thread::spawn(move || {
        let mut stream = accept_within(&listener, FAKE_HOST_DEADLINE);
        let _hello = read_client_hello(&mut stream).expect("read client hello");
        write_host_hello(&mut stream, &HostHello::rejected("busy")).expect("write reject");
    });

    let result = AttachClient::connect_with(&socket_path, "reject", test_caps(), test_deadline());
    assert!(result.is_err(), "rejected attach must surface an error");
    join_within(handle, "fake host thread");
}

#[test]
fn wedged_host_that_never_accepts_fails_within_the_deadline() {
    // Regression: `UnixStream::connect` succeeds against a host that is bound
    // but never `accept()`s (the listen backlog absorbs the connection), and the
    // client hello lands in the socket buffer. Before the fix, the subsequent
    // `read_host_hello` had no timeout and blocked the calling thread - the MAIN
    // thread, including launch restore - forever. The bounded hello read must now
    // surface an error within the attach deadline instead of hanging.
    let dir = unique_runtime_dir();
    let socket_path = dir.path().join("attach.sock");
    // Bind but NEVER accept: the listener sits idle for the whole test.
    let _listener = UnixListener::bind(&socket_path).expect("bind wedged host");

    let short_deadline = Duration::from_millis(300);
    let start = Instant::now();
    let result = AttachClient::connect_with(&socket_path, "wedged", test_caps(), short_deadline);
    let elapsed = start.elapsed();

    assert!(
        result.is_err(),
        "attach to a wedged (never-accepting) host must error, not hang"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "attach to a wedged host took {elapsed:?}; the hello read was not bounded"
    );
}

#[test]
fn resize_rejects_zero_dimensions() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |stream| {
            std::thread::sleep(Duration::from_millis(20));
            drop(stream);
        });
    let (mut client, _reader, _terminal) =
        AttachClient::connect_with(&socket_path, "zero", test_caps(), test_deadline())
            .expect("attach connects");
    assert!(client.resize(0, 24).is_err());
    assert!(client.resize(80, 0).is_err());
    join_within(handle, "fake host thread");
}

// ---------------------------------------------------------------------------
// Live-wiring tests: an attached session is a real `Session`/`WorkspaceSet` source.
// These prove the source generalization routes resize/input/close to the
// socket while the local-PTY path stays byte-identical (the latter is guarded
// by `local_session_resize_routes_to_pty_unchanged` in
// `session/tests/transport.rs`).
// ---------------------------------------------------------------------------

/// Build an attached [`Session`] (no pump) connected to a fake host at `socket`,
/// for tests that drive resize/input/close directly and read the single frame
/// the host receives.
fn attached_session_over(socket: &std::path::Path, id: &str) -> Session {
    attached_session_token(socket, id, 0)
}

/// Like [`attached_session_over`] but with an explicit token, so several
/// attached sessions can coexist in one [`WorkspaceSet`] without a token collision
/// (the test-only `push` does not mint fresh tokens). Used by the dedup and
/// replace tests.
fn attached_session_token(socket: &std::path::Path, id: &str, token: u64) -> Session {
    let (client, _reader, terminal) =
        AttachClient::connect_with(socket, id, test_caps(), test_deadline())
            .expect("attach connects");
    let terminal = Arc::new(Mutex::new(terminal));
    let client = Arc::new(Mutex::new(client));
    let writer =
        attach_input_writer(client.clone(), SessionToken(token)).expect("writer thread spawns");
    Session::new_attached(SessionToken(token), terminal, writer, client, id, None)
}

/// A local [`Session`] over a headless backing, to seed a [`WorkspaceSet`] for
/// the present-live-tab test (the attached tab is grafted on top of it).
/// Mirrors the session-arena test builder. It owns no shell, so the tests that
/// use it assert tab bookkeeping only.
fn build_local_session() -> Session {
    let dims = Dimensions::new(20, 8);
    let writer: PtyWriter = crate::native::test_support::headless_writer();
    let terminal = Arc::new(Mutex::new(Terminal::new(dims.columns, dims.rows)));
    let headless = Arc::new(crate::native::session::HeadlessSession::new(dims));
    Session::new_headless(SessionToken(0), terminal, writer, headless)
}

/// An [`App`] over a headless session with the given grid.
fn build_attach_app(dims: Dimensions) -> App {
    let options = NativeOptions {
        initial_grid: dims,
        ..NativeOptions::default()
    };
    let (app, _terminal) = crate::native::test_support::headless_app_with(
        options,
        dims,
        crate::settings::Settings::default(),
    );
    app
}

#[test]
fn app_attach_reconciles_host_dimensions_to_the_window_once() {
    let host_dims = Dimensions::new(80, 24);
    let window_dims = Dimensions::new(100, 30);
    let id = "attach-reconcile";
    let host_terminal = Terminal::new(host_dims.columns, host_dims.rows);
    let (base, host) =
        spawn_resolved_fake_host(id, snapshot_bytes(&host_terminal), collect_until_detach);
    let mut app = build_attach_app(window_dims);
    app.set_test_cell_for_test(crate::text::CellSize {
        width: 10,
        height: 20,
        baseline: 0,
    });
    // Two tabs show the one-row top bar, leaving a 100x30 content grid.
    app.set_test_surface_for_test(1000, 620, WindowPadding::ZERO);
    let (tx, _rx) = mpsc::channel();
    app.attach_session_with_sink_for_test(Some(base.path()), id, ChannelSink(tx))
        .expect("attach presents the hosted tab");

    assert_eq!(app.grid_dims_for_test(), (100, 30));
    assert_eq!(app.active_session_grid_dims_for_test(), (100, 30));
    app.close_all_sessions_for_test();
    assert_eq!(
        join_within(host, "dimension-reconcile fake host"),
        vec![
            ClientFrame::Resize {
                columns: 100,
                rows: 30,
            },
            ClientFrame::Detach,
        ],
        "a mismatched attached mirror receives exactly one window-size frame"
    );
}

#[test]
fn app_attach_sends_no_resize_when_host_dimensions_already_match() {
    let dims = Dimensions::new(100, 30);
    let id = "attach-equal";
    let host_terminal = Terminal::new(dims.columns, dims.rows);
    let (base, host) =
        spawn_resolved_fake_host(id, snapshot_bytes(&host_terminal), collect_until_detach);
    let mut app = build_attach_app(dims);
    app.set_test_cell_for_test(crate::text::CellSize {
        width: 10,
        height: 20,
        baseline: 0,
    });
    app.set_test_surface_for_test(1000, 620, WindowPadding::ZERO);
    let (tx, _rx) = mpsc::channel();
    app.attach_session_with_sink_for_test(Some(base.path()), id, ChannelSink(tx))
        .expect("attach presents the hosted tab");

    assert_eq!(app.active_session_grid_dims_for_test(), (100, 30));
    app.close_all_sessions_for_test();
    assert_eq!(
        join_within(host, "equal-dimension fake host"),
        vec![ClientFrame::Detach],
        "an already-correct mirror must not receive a redundant resize"
    );
}

#[test]
fn attached_tab_resize_forwards_to_socket() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            read_client_frame(&mut stream).expect("read client frame")
        });
    let session = attached_session_over(&socket_path, "resize-tab");
    let mut set = WorkspaceSet::new(session, None);
    // 800x400 content, 10x20 cell → 80 cols, 20 rows: routed to a `Resize` frame.
    set.resize_all_panes(PaneRect::new(0.0, 0.0, 800.0, 400.0), 10, 20, 1.0, 0.0);
    let frame = join_within(handle, "fake host thread");
    assert_eq!(
        frame,
        ClientFrame::Resize {
            columns: 80,
            rows: 20
        }
    );
}

#[test]
fn attached_divider_drag_release_sends_one_final_resize_frame() {
    let hosted_dims = Dimensions::new(50, 30);
    let hosted_terminal = Terminal::new(hosted_dims.columns, hosted_dims.rows);
    let (socket_path, host) =
        spawn_fake_host(snapshot_bytes(&hosted_terminal), collect_until_detach);
    let attached = attached_session_token(&socket_path, "drag-resize", 1);
    let mut app = build_attach_app(Dimensions::new(100, 30));
    let cell = crate::text::CellSize {
        width: 10,
        height: 20,
        baseline: 0,
    };
    app.set_test_cell_for_test(cell);
    app.set_test_surface_for_test(1000, 600, WindowPadding::ZERO);
    app.seed_attached_split_pane_for_test(true, attached);
    app.set_test_cell_for_test(cell);
    app.set_test_surface_for_test(1000, 600, WindowPadding::ZERO);
    app.reflow_active_panes_for_test();

    // The initial split gives the hosted (second) pane exactly its advertised
    // 50x30 grid, so setup emits no socket resize. Production pointer motion
    // reflows the mirror only; release must flush the dirty attached backend
    // even though that final pass observes the already-reflowed mirror model.
    app.set_pointer_px_for_test(499.0, 300.0);
    app.dispatch_mouse_button_for_test(true, WinitMouseButton::Left);
    app.pointer_move_for_test(400.0, 300.0);
    assert_eq!(app.active_session_grid_dims_for_test(), (59, 30));
    app.dispatch_mouse_button_for_test(false, WinitMouseButton::Left);
    assert!(!app.divider_drag_active_for_test());
    assert!(!app.finish_divider_drag_for_test());

    app.close_all_sessions_for_test();
    let frames = join_within(host, "attached drag fake host");
    let resizes: Vec<_> = frames
        .into_iter()
        .filter(|frame| matches!(frame, ClientFrame::Resize { .. }))
        .collect();
    assert_eq!(
        resizes,
        vec![ClientFrame::Resize {
            columns: 59,
            rows: 30,
        }],
        "live drag suppression must end with exactly one hosted resize"
    );
}

#[test]
fn attached_input_writer_forwards_to_socket() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            read_client_frame(&mut stream).expect("read client frame")
        });
    let session = attached_session_over(&socket_path, "input-tab");
    // The app-side input path writes to `session.writer`; for an attached session
    // that is the `AttachInputWriter`, so bytes arrive as an `Input` frame - the
    // proof the input path is byte-identical (same `writer`, different sink).
    {
        let mut writer = session.writer.lock().expect("writer lock");
        writer.write_all(b"ls\n").expect("write input");
        writer.flush().expect("flush input");
    }
    let frame = join_within(handle, "fake host thread");
    assert_eq!(frame, ClientFrame::Input(b"ls\n".to_vec()));
}

/// The C-4 send timeout must degrade to a DROPPED frame, not a dead session:
/// `AttachInputWriter::write` returns a dropped-input error on a
/// ZERO-progress `WouldBlock`/`TimedOut`, which the dedicated writer loop
/// counts and surfaces without tearing down its queue, so input flows again
/// once the host drains. A fatal error here would mark the outbound queue
/// closed permanently and discard every later keystroke while the session
/// stays displayed; an `Ok` would report the dropped frame as delivered.
/// Zero progress means nothing of the frame reached the wire, so the stream
/// stays framing-clean and dropping is safe (a PARTIAL write is the fatal
/// desync path, tested separately below).
#[test]
fn transient_send_timeout_drops_frame_and_keeps_input_flowing() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    // A short timeout stands in for ATTACH_WRITE_TIMEOUT; same SO_SNDTIMEO
    // mechanism, test-sized.
    ours.set_write_timeout(Some(Duration::from_millis(50)))
        .expect("set write timeout");
    // Wedge the host BEFORE the frame write: fill the socket's send buffer to
    // capacity with raw junk so the frame write below makes zero progress
    // before its timeout fires.
    let fill = ours.try_clone().expect("clone stream for fill");
    {
        let mut fill_ref = &fill;
        let junk = [b'j'; 64 * 1024];
        loop {
            match std::io::Write::write(&mut fill_ref, &junk) {
                Ok(_) => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(e) => panic!("unexpected fill error: {e}"),
            }
        }
    }
    let client = Arc::new(Mutex::new(budgeted_client(
        ours,
        true,
        Duration::from_millis(50),
    )));
    let mut writer = AttachInputWriter {
        client: client.clone(),
    };

    // With the buffer full, the frame write accepts nothing and times out at
    // zero progress. The write reports the frame as dropped input (never as
    // delivered), which the outbound writer loop counts without closing.
    let dropped = writer
        .write(b"ls\n")
        .expect_err("a dropped frame is not reported as delivered");
    assert_eq!(
        crate::native::pty_writer::dropped_input_reason(&dropped),
        Some(crate::native::pty_writer::DroppedInputReason::SendTimeout),
        "the timeout is a counted drop, not a fatal error: {dropped}"
    );
    assert!(
        !client.lock().expect("client").poisoned,
        "a zero-progress drop leaves the stream framing-clean"
    );

    // Host un-wedges: drain everything buffered (the junk fill; nothing of
    // the dropped frame is on the wire).
    theirs
        .set_read_timeout(Some(Duration::from_millis(100)))
        .expect("set read timeout");
    let mut drain = [0u8; 64 * 1024];
    let mut reader = &theirs;
    while let Ok(n) = std::io::Read::read(&mut reader, &mut drain) {
        if n == 0 {
            break;
        }
    }

    // The writer is still alive: a later keystroke goes out as a clean,
    // complete Input frame (single-buffer framing: kind, length, payload).
    assert_eq!(writer.write(b"ls\n").expect("later input flows"), 3);
    let mut frame = [0u8; 8];
    std::io::Read::read_exact(&mut reader, &mut frame).expect("read recovered frame");
    assert_eq!(&frame, &[101, 0, 0, 0, 3, b'l', b's', b'\n']);
}

#[test]
fn poisoned_attach_client_does_not_report_input_as_delivered() {
    let (ours, _peer) = UnixStream::pair().expect("socketpair");
    let client = Arc::new(Mutex::new(budgeted_client(
        ours,
        true,
        ATTACH_WRITE_TIMEOUT,
    )));
    let poison = Arc::clone(&client);
    let _ = std::thread::spawn(move || {
        let _guard = poison.lock().expect("initial client lock");
        panic!("synthetic mutex poison");
    })
    .join();

    let mut writer = AttachInputWriter { client };
    assert!(
        writer.write(b"synthetic-keystroke").is_err(),
        "a poisoned attach client must not return a successful byte count"
    );
}

#[test]
fn oversized_input_rejection_does_not_poison_the_next_keystroke() {
    use crate::session_host::protocol::MAX_CLIENT_INPUT_LEN;

    let (ours, mut peer) = UnixStream::pair().expect("socketpair");
    let mut client = budgeted_client(ours, true, ATTACH_WRITE_TIMEOUT);
    let oversized = vec![b'x'; MAX_CLIENT_INPUT_LEN + 1];

    let error = client
        .send_input(&oversized)
        .expect_err("oversized frame is rejected before transport");
    assert!(
        matches!(
            error.downcast_ref::<ProtocolError>(),
            Some(ProtocolError::FrameTooLarge { .. })
        ),
        "expected the local frame-size rejection, got {error:#}"
    );

    client
        .send_input(b"k")
        .expect("preflight rejection must leave the stream usable");
    assert_eq!(
        read_client_frame(&mut peer).expect("read following key frame"),
        ClientFrame::Input(b"k".to_vec())
    );
}

/// A send timeout AFTER partial progress is a desynced stream, not a
/// droppable frame: the truncated frame's length header promises bytes that
/// never arrived, so any later "clean" frame would be consumed as its payload
/// by the host parser and forwarded to the shell as garbage. The input writer
/// must return a fatal error after partial progress, which is what lets the
/// session tear down visibly; this test drives the writer only.
#[test]
fn partial_write_timeout_tears_session_down() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    let client = Arc::new(Mutex::new(budgeted_client(
        ours,
        true,
        Duration::from_millis(50),
    )));
    let mut writer = AttachInputWriter { client };

    // Empty socket buffer + a frame far larger than it: the kernel accepts
    // what fits, then the send times out mid-frame - partial progress.
    let oversized = vec![b'x'; 8 * 1024 * 1024];
    let err = writer
        .write(&oversized)
        .expect_err("partial write then timeout must be fatal");
    assert_eq!(err.kind(), std::io::ErrorKind::Other);
    drop(theirs);
}

/// Real link errors stay fatal: with the peer gone, `send_input` fails with
/// `BrokenPipe`, which must surface so the writer loop tears the session
/// down - only the bounded-timeout kinds are the drop-and-continue path.
#[test]
fn broken_pipe_on_input_write_stays_fatal() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    drop(theirs);
    let client = Arc::new(Mutex::new(budgeted_client(
        ours,
        true,
        ATTACH_WRITE_TIMEOUT,
    )));
    let mut writer = AttachInputWriter { client };
    // Bounded retry rather than a single write: under a parallel test run,
    // a concurrent fork (PTY-spawning tests) can transiently duplicate the
    // dropped peer fd in the pre-exec window, letting one small write buffer
    // successfully. The duplicate closes at exec; the error must surface
    // within the deadline and the drop-and-continue path must never eat it.
    let deadline = Instant::now() + Duration::from_secs(2);
    let surfaced = loop {
        if writer.write(b"ls\n").is_err() {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(surfaced, "a dead link must surface as an error");
}

/// Kind classification for the drop-vs-fatal split, including the anyhow
/// context layers `send_input` wraps around [`ProtocolError`].
#[test]
fn transient_send_timeout_classification() {
    let wrap = |kind: std::io::ErrorKind| {
        anyhow::Error::new(ProtocolError::Io(std::io::Error::new(kind, "test")))
            .context("write session-host input frame")
    };
    assert!(is_transient_send_timeout(&wrap(
        std::io::ErrorKind::WouldBlock
    )));
    assert!(is_transient_send_timeout(&wrap(
        std::io::ErrorKind::TimedOut
    )));
    assert!(!is_transient_send_timeout(&wrap(
        std::io::ErrorKind::BrokenPipe
    )));
    assert!(!is_transient_send_timeout(&wrap(
        std::io::ErrorKind::ConnectionReset
    )));
    assert!(!is_transient_send_timeout(
        &anyhow::Error::new(ProtocolError::BadMagic).context("write session-host input frame")
    ));
    // A partial-progress timeout is NOT transient: the stream is desynced.
    assert!(!is_transient_send_timeout(
        &anyhow::Error::new(ProtocolError::TruncatedWrite {
            written: 3,
            len: 12
        })
        .context("write session-host input frame")
    ));
}

#[test]
fn window_close_detaches_attached_tab_host_survives() {
    let (socket_path, handle) =
        spawn_fake_host(snapshot_bytes(&sample_host_terminal()), |mut stream| {
            read_client_frame(&mut stream).expect("read client frame")
        });
    let session = attached_session_over(&socket_path, "close-tab");
    let mut set = WorkspaceSet::new(session, None);
    // Closing the (only) attached session sends a clean Detach, not a kill - the
    // host keeps the session alive for later reattach.
    let was_last = set.close(SessionToken(0));
    assert!(was_last, "closing the only session reports last");
    let frame = join_within(handle, "fake host thread");
    assert_eq!(frame, ClientFrame::Detach);
}

// --- Attach dedup (WorkspaceSet level) and Replace current (App route) ---

/// Dedup (the reported triple-open fix): an attached session records its host
/// id, `find_attached_tab` locates the open tab, and re-selecting it switches
/// instead of appending a duplicate.
#[test]
fn attach_dedup_finds_open_tab_and_switch_adds_no_tab() {
    let (sock, host) = spawn_fake_host(
        snapshot_bytes(&sample_host_terminal()),
        drain_until_disconnect,
    );
    let mut set = WorkspaceSet::new(build_local_session(), None); // local tab, token 0
    let tok = set.push(attached_session_token(&sock, "s-0001-aaaa", 1)); // + attached
    assert_eq!(set.len(), 2);

    // The host id is recorded, so dedup can locate the open tab; an unrelated id
    // is not found.
    assert_eq!(set.find_attached_tab("s-0001-aaaa"), Some(tok));
    assert_eq!(
        set.find_attached_tab("s-9999-zzzz"),
        None,
        "an id with no open tab is not found"
    );

    // Dedup path: re-selecting an already-open session switches to its tab and
    // adds NO duplicate tab.
    let before = set.len();
    let found = set.find_attached_tab("s-0001-aaaa").expect("already open");
    set.switch(found);
    assert_eq!(
        set.len(),
        before,
        "selecting an already-open session adds no tab"
    );
    assert_eq!(set.active_id(), tok, "and focuses the existing tab");

    set.close(tok); // clean Detach so the fake host EOFs
    join_within(host, "dedup fake host");
}

/// Cross-workspace dedup: an attached session living in a BACKGROUND
/// workspace is still located by `find_attached_tab` (the arena scan spans every
/// workspace), and re-selecting it deep-switches the active workspace + tab +
/// pane focus rather than appending a duplicate.
#[test]
fn attach_dedup_deep_switches_across_workspaces() {
    let (sock, host) = spawn_fake_host(
        snapshot_bytes(&sample_host_terminal()),
        drain_until_disconnect,
    );
    // ws0: the local current tab (token 0). ws1: an attached session (token 1).
    let mut set = WorkspaceSet::new(build_local_session(), None);
    let attached = set.push_workspace(attached_session_token(&sock, "s-0002-bbbb", 1));
    assert_eq!(set.workspace_count(), 2);
    // ws0 stays active (push_workspace never switches).
    assert_eq!(set.active_workspace_index(), 0);
    assert_eq!(set.len(), 2);

    // The arena scan finds the attached session even though it lives in a
    // background workspace.
    assert_eq!(set.find_attached_tab("s-0002-bbbb"), Some(attached));

    // Re-selecting it deep-switches to ws1 and adds no duplicate tab.
    let before = set.len();
    let found = set.find_attached_tab("s-0002-bbbb").expect("already open");
    assert!(set.switch(found));
    assert_eq!(set.len(), before, "no duplicate tab");
    assert_eq!(set.active_workspace_index(), 1, "deep-switched to ws1");
    assert_eq!(set.active_id(), attached, "and focuses the attached pane");

    set.close(attached); // clean Detach so the fake host EOFs
    join_within(host, "cross-workspace dedup fake host");
}

/// A headless App with the geometry the attach presentation path reconciles to.
fn build_replace_app() -> App {
    let mut app = build_attach_app(Dimensions::new(20, 8));
    app.set_test_cell_for_test(crate::text::CellSize {
        width: 10,
        height: 20,
        baseline: 0,
    });
    app.set_test_surface_for_test(200, 180, WindowPadding::ZERO);
    app
}

/// "Replace current" over a LOCAL current tab, through the App route: the
/// attach adds one tab, the local tab it replaces is closed, and the attached
/// tab keeps focus.
#[test]
fn app_replace_current_closes_local_current_and_focuses_attached() {
    let id = "s-0003-cccc";
    let (base, host) = spawn_resolved_fake_host(
        id,
        snapshot_bytes(&sample_host_terminal()),
        drain_until_disconnect,
    );
    let mut app = build_replace_app();
    let old_active = app.sessions_mut_for_test().active_id();
    let (tx, _rx) = mpsc::channel();
    app.attach_session_replacing_current_with_sink_for_test(Some(base.path()), id, ChannelSink(tx));

    let set = app.sessions_mut_for_test();
    assert_eq!(set.len(), 1, "replace nets exactly one tab");
    let attached = set.find_attached_tab(id).expect("the attached tab is open");
    assert_eq!(set.active_id(), attached, "the attached tab stays focused");
    assert!(set.position_of_token(old_active).is_none());

    app.close_all_sessions_for_test();
    join_within(host, "replace-local fake host");
}

/// "Replace current" over a HOSTED current tab, through the App route: the
/// replaced tab sends a clean `Detach` (the host keeps the session for a later
/// reattach) rather than a kill, and the new attached tab is focused.
#[test]
fn app_replace_current_detaches_hosted_current_host_survives() {
    let (cur_id, new_id) = ("s-cur-0001", "s-new-0002");
    let (cur_base, host_cur) = spawn_resolved_fake_host(
        cur_id,
        snapshot_bytes(&sample_host_terminal()),
        collect_until_detach,
    );
    let (new_base, host_new) = spawn_resolved_fake_host(
        new_id,
        snapshot_bytes(&sample_host_terminal()),
        drain_until_disconnect,
    );
    let mut app = build_replace_app();
    let (tx, _rx) = mpsc::channel();
    app.attach_session_with_sink_for_test(Some(cur_base.path()), cur_id, ChannelSink(tx.clone()))
        .expect("the hosted current tab attaches");
    assert_eq!(app.sessions_mut_for_test().len(), 2);

    app.attach_session_replacing_current_with_sink_for_test(
        Some(new_base.path()),
        new_id,
        ChannelSink(tx),
    );

    // The attach first resized the mirror to the window; the replace then
    // ends the link with exactly one clean Detach.
    let frames = join_within(host_cur, "replaced hosted current");
    assert_eq!(
        frames.last(),
        Some(&ClientFrame::Detach),
        "the hosted current detaches cleanly: {frames:?}"
    );
    assert_eq!(
        frames
            .iter()
            .filter(|frame| **frame == ClientFrame::Detach)
            .count(),
        1,
        "{frames:?}"
    );
    let set = app.sessions_mut_for_test();
    assert_eq!(
        set.len(),
        2,
        "the local tab and the new attached tab remain"
    );
    assert_eq!(set.find_attached_tab(cur_id), None);
    let attached = set.find_attached_tab(new_id).expect("the new tab is open");
    assert_eq!(set.active_id(), attached, "the new attached tab is focused");

    app.close_all_sessions_for_test();
    join_within(host_new, "replace-hosted new host");
}

// --- Detach & switch orchestration (WorkspaceSet level) ---
//
// The App reads the focused pane's cwd, spawns a FRESH managed session in it,
// attaches + focuses it, then (Swap only) closes the ORIGINAL focused pane via
// the existing close path. These tests stand the spawned managed session in
// with an attached session over a fake host (the spawn itself is exercised at
// the App level via the spawn-failure seam; here the focus is the close/keep
// orchestration shape). The capture-original → attach → close-original ordering
// mirrors Phase 14 Replace, but the close is PANE-scoped (`close`), not
// whole-tab.

/// "Swap" over a single-pane original: after the managed session is attached and
/// focused, closing the original focused pane removes its (single-pane) tab,
/// netting exactly one tab with the managed session focused.
#[test]
fn detach_switch_swap_closes_single_pane_original_and_focuses_managed() {
    let (sock, host) = spawn_fake_host(
        snapshot_bytes(&sample_host_terminal()),
        drain_until_disconnect,
    );
    let mut set = WorkspaceSet::new(build_local_session(), None); // original, token 0
    let original = set.active_id();
    assert_eq!(original, SessionToken(0));

    // Capture original → attach managed (appends + focus) → close original pane.
    let managed = set.push(attached_session_token(&sock, "s-0001-aaaa", 1));
    assert_eq!(set.len(), 2, "attach adds exactly one tab");
    set.switch(managed);
    let was_last = set.close(original);
    assert!(!was_last, "the managed tab keeps the set non-empty");

    assert_eq!(set.len(), 1, "swap nets exactly one tab");
    assert_eq!(
        set.active_id(),
        managed,
        "the managed session stays focused"
    );

    set.close(managed);
    join_within(host, "detach-switch swap fake host");
}

/// "Keep both": after the managed session is attached and focused, the original
/// pane is left untouched - two tabs, managed focused, original still present.
#[test]
fn detach_switch_keep_both_leaves_original_and_adds_one() {
    let (sock, host) = spawn_fake_host(
        snapshot_bytes(&sample_host_terminal()),
        drain_until_disconnect,
    );
    let mut set = WorkspaceSet::new(build_local_session(), None); // original, token 0
    let original = set.active_id();

    let managed = set.push(attached_session_token(&sock, "s-0002-bbbb", 1));
    set.switch(managed);
    // Keep both: no close.

    assert_eq!(set.len(), 2, "keep both adds exactly one tab");
    assert_eq!(set.active_id(), managed, "the managed session is focused");
    assert!(
        set.position_of_token(original).is_some(),
        "the original pane is left untouched"
    );

    set.close(managed);
    set.close(original);
    join_within(host, "detach-switch keep-both fake host");
}

#[test]
fn attach_by_id_presents_live_tab_and_repaints() {
    // Lay out the runtime tree the id resolver expects:
    // <base>/<runtime-dir>/<id>.sock, all 0700-owned by this uid.
    let base = unique_runtime_dir();
    let runtime_dir = runtime_dir_path(base.path());
    std::fs::create_dir_all(&runtime_dir).expect("create runtime dir");
    std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 0700 runtime dir");
    let id = "live-tab";
    let socket_path = session_socket_path(&runtime_dir, id).expect("socket path");
    let listener = UnixListener::bind(&socket_path).expect("bind fake host");

    let snapshot = snapshot_bytes(&host_terminal_with_history());
    let handle = std::thread::spawn(move || {
        let mut stream = accept_within(&listener, FAKE_HOST_DEADLINE);
        let _hello = read_client_hello(&mut stream).expect("read client hello");
        write_host_hello(&mut stream, &HostHello::accepted()).expect("write host hello");
        write_host_frame(&mut stream, &HostFrame::Snapshot(snapshot)).expect("write snapshot");
        // Live output after the snapshot, then hold the link open until the
        // client detaches - ACK-based teardown, never an abrupt drop that could
        // EOF the pump mid-frame on a slow runner.
        write_host_frame(&mut stream, &HostFrame::Output(b"XYZ".to_vec())).expect("write output");
        drain_until_disconnect(stream);
    });

    let mut set = WorkspaceSet::new(build_local_session(), None);
    let (tx, rx) = mpsc::channel();
    let token = set
        .attach_in_new_tab_for_test(Some(base.path()), id, ChannelSink(tx))
        .expect("attach-by-id presents a tab");

    // A second (attached) session/tab now exists.
    assert_eq!(set.len(), 2, "attach grafts a new tab");
    // History rows and the screen are restored from the host snapshot at
    // connect time.
    {
        let term = set
            .get(token)
            .expect("attached session")
            .terminal
            .lock()
            .unwrap();
        // The snapshot is restored synchronously at `connect` time; the live
        // `Output("XYZ")` frame is applied later by the pump thread, which may
        // already have appended it. The history rows and rows 0 to 2 are never
        // touched by the append, so they are exact. Row 3 is the prompt line the
        // output appends to, so only its restored prefix is checked here; the
        // appended form is polled for below.
        assert_eq!(term.screen().scrollback_len(), 2, "both history rows");
        assert_eq!(history_row_text(&term, 2), "hist-one");
        assert_eq!(history_row_text(&term, 1), "hist-two");
        assert_eq!(row_text(&term, 0), "hist-three");
        assert_eq!(row_text(&term, 1), "line-one");
        assert!(
            row_text(&term, 3).starts_with("PROMPT$"),
            "snapshot must restore the prompt line (row 3 = {:?})",
            row_text(&term, 3)
        );
    }

    // Live output repaints the mirror. Wait for the pump's redraw event AND
    // poll the mirror until the appended bytes actually land - a redraw can be
    // observed independently of the lock-ordering of the apply, so the content
    // poll is the deterministic gate (not a single assert after the first
    // event). Both together prove the pump signaled a redraw and the output was
    // applied.
    let saw_redraw = wait_until(|| {
        while let Ok(ev) = rx.try_recv() {
            if ev == Ev::Redraw(token) {
                return true;
            }
        }
        false
    });
    assert!(saw_redraw, "live output must repaint the attached tab");
    let applied = wait_until(|| {
        let term = set
            .get(token)
            .expect("attached session")
            .terminal
            .lock()
            .unwrap();
        row_text(&term, 3) == "PROMPT$ XYZ"
    });
    assert!(
        applied,
        "live output must append to the mirror at the cursor"
    );

    // Closing the attached tab cleanly detaches and reaps its pump; the clean
    // Detach also unblocks the host's `drain_until_disconnect`.
    assert!(!set.close(token), "two tabs: closing one is not last");
    join_within(handle, "fake host thread");
}

#[test]
fn an_attached_mirror_lays_out_its_first_bytes_at_the_birth_width() {
    // The snapshot and the attach protocol carry no ambiguous width, so the
    // mirror takes the window's birth width before its pump starts. The
    // ambiguous plus-minus sign in the first live frame then fills two cells.
    let base = unique_runtime_dir();
    let runtime_dir = runtime_dir_path(base.path());
    std::fs::create_dir_all(&runtime_dir).expect("create runtime dir");
    std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 0700 runtime dir");
    let id = "birth-width";
    let socket_path = session_socket_path(&runtime_dir, id).expect("socket path");
    let listener = UnixListener::bind(&socket_path).expect("bind fake host");

    let snapshot = snapshot_bytes(&Terminal::new(20, 4));
    let handle = std::thread::spawn(move || {
        let mut stream = accept_within(&listener, FAKE_HOST_DEADLINE);
        let _hello = read_client_hello(&mut stream).expect("read client hello");
        write_host_hello(&mut stream, &HostHello::accepted()).expect("write host hello");
        write_host_frame(&mut stream, &HostFrame::Snapshot(snapshot)).expect("write snapshot");
        write_host_frame(
            &mut stream,
            &HostFrame::Output("\u{b1}X".as_bytes().to_vec()),
        )
        .expect("write output");
        drain_until_disconnect(stream);
    });

    let mut set = WorkspaceSet::new(build_local_session(), None);
    set.set_birth_ambiguous_wide(true);
    let (tx, _rx) = mpsc::channel();
    let token = set
        .attach_in_new_tab_for_test(Some(base.path()), id, ChannelSink(tx))
        .expect("attach-by-id presents a tab");
    let column_after_output = || {
        let term = set
            .get(token)
            .expect("attached session")
            .terminal
            .lock()
            .unwrap();
        row_text(&term, 0)
            .contains('X')
            .then(|| (term.ambiguous_wide(), term.screen().cursor().column))
    };
    assert!(
        wait_until(|| column_after_output().is_some()),
        "the live frame reaches the mirror"
    );
    assert_eq!(
        column_after_output(),
        Some((true, 3)),
        "the mirror is wide and the plus-minus sign took two cells"
    );

    assert!(!set.close(token), "two tabs: closing one is not last");
    join_within(handle, "fake host thread");
}

/// Regression: a mid-frame read timeout must not desync the snapshot
/// poll loop. A stateless `read_exact`-based reader loses the bytes consumed
/// before a stall when a frame's payload arrives split, and a retry parses
/// leftover payload as a fresh frame header (permanent desync). The writer here
/// stalls 150ms mid-payload on an Output frame and again mid-payload on the
/// Snapshot frame; the reader must resume both frames and return the intact
/// snapshot bytes.
#[test]
fn initial_snapshot_survives_mid_frame_stall() {
    fn encode_frame(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(5 + payload.len());
        bytes.push(kind);
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    let (mut writer_end, reader_end) = UnixStream::pair().expect("socketpair");
    let snapshot_payload: Vec<u8> = (0..64u8).cycle().take(4096).collect();
    let expected = snapshot_payload.clone();

    let writer = std::thread::spawn(move || {
        use std::io::Write;
        // Output frame (tolerated + ignored before the snapshot), split
        // mid-payload with a stall.
        let output = encode_frame(2, b"FIRSThALF!");
        writer_end.write_all(&output[..10]).expect("output half 1");
        writer_end.flush().expect("flush");
        std::thread::sleep(Duration::from_millis(150));
        writer_end.write_all(&output[10..]).expect("output half 2");
        // Snapshot frame, also split mid-payload with a stall.
        let snapshot = encode_frame(1, &snapshot_payload);
        let split = 5 + snapshot_payload.len() / 2;
        writer_end
            .write_all(&snapshot[..split])
            .expect("snapshot half 1");
        writer_end.flush().expect("flush");
        std::thread::sleep(Duration::from_millis(150));
        writer_end
            .write_all(&snapshot[split..])
            .expect("snapshot half 2");
        writer_end.flush().expect("flush");
        // Keep the write end open until the reader is done; dropping early
        // could race an EOF into the poll loop.
        std::thread::sleep(Duration::from_millis(500));
    });

    let result = read_initial_snapshot(&reader_end, Instant::now() + Duration::from_secs(5));
    join_within(writer, "snapshot writer thread");
    let bytes = result.expect("snapshot must survive mid-frame stalls without desync");
    assert_eq!(bytes, expected, "snapshot payload must arrive intact");
}

/// A peer that keeps delivering one frame in slices, each arriving
/// well inside any per-read timeout, must still be cut off at the absolute
/// deadline. Before the fix the incremental frame read never returned control to
/// the outer elapsed check, so the wait outlived its budget for as long as the
/// slices kept coming.
#[test]
fn initial_snapshot_trickle_is_cut_off_at_the_absolute_deadline() {
    let (mut writer_end, reader_end) = UnixStream::pair().expect("socketpair");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer_stop = std::sync::Arc::clone(&stop);
    let writer = std::thread::spawn(move || {
        use std::io::Write;
        // Snapshot header announcing a payload far larger than will ever arrive.
        let mut header = vec![1u8];
        header.extend_from_slice(&(1_000_000u32).to_be_bytes());
        writer_end.write_all(&header).expect("header");
        while !writer_stop.load(std::sync::atomic::Ordering::Relaxed) {
            if writer_end.write_all(&[7u8; 16]).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let start = Instant::now();
    let result = read_initial_snapshot(&reader_end, start + Duration::from_millis(300));
    let elapsed = start.elapsed();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    drop(reader_end);
    join_within(writer, "snapshot writer thread");
    let error = result.expect_err("a trickling frame must not outlive the deadline");
    assert!(
        format!("{error:#}").contains("timed out"),
        "unexpected error: {error:#}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "trickle held the snapshot wait for {elapsed:?}"
    );
}

/// A snapshot that completes after the deadline is refused, not
/// returned as a success past the budget.
#[test]
fn initial_snapshot_completed_after_the_deadline_is_refused() {
    let (mut writer_end, reader_end) = UnixStream::pair().expect("socketpair");
    let mut frame = vec![1u8];
    frame.extend_from_slice(&(4u32).to_be_bytes());
    frame.extend_from_slice(b"snap");
    std::io::Write::write_all(&mut writer_end, &frame).expect("frame");
    // The frame is fully buffered, but the budget is already spent.
    let result = read_initial_snapshot(&reader_end, Instant::now());
    assert!(result.is_err(), "an expired budget must not return success");
    drop(writer_end);
}

/// The hello exchange and the snapshot wait share one budget. A host
/// that spends most of the budget on the hello and the rest again on the
/// snapshot used to pass (each phase got its own full clock); it must now fail
/// within roughly one budget.
#[test]
fn delayed_hello_and_delayed_snapshot_share_one_attach_budget() {
    let dir = unique_runtime_dir();
    let socket_path = dir.path().join("attach.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind fake host");
    let budget = Duration::from_millis(800);
    let handle = std::thread::spawn(move || {
        let mut stream = accept_within(&listener, FAKE_HOST_DEADLINE);
        let _hello = read_client_hello(&mut stream).expect("read client hello");
        std::thread::sleep(Duration::from_millis(500));
        write_host_hello(&mut stream, &HostHello::accepted()).expect("write host hello");
        std::thread::sleep(Duration::from_millis(500));
        let _ = write_host_frame(
            &mut stream,
            &HostFrame::Snapshot(snapshot_bytes(&sample_host_terminal())),
        );
    });
    let start = Instant::now();
    let result = AttachClient::connect_with(&socket_path, "budget", test_caps(), budget);
    let elapsed = start.elapsed();
    join_within(handle, "fake host thread");
    assert!(
        result.is_err(),
        "hello (0.5s) plus snapshot (0.5s) must not fit one 0.8s budget"
    );
    assert!(
        elapsed < Duration::from_millis(1_000),
        "attach outlived its single budget: {elapsed:?}"
    );
}

/// `resize` shares the one socket with input and detach. A partial write
/// (`TruncatedWrite`) desyncs the stream, so a later resize must fail closed
/// even after the peer drains, rather than writing another frame onto a stream
/// that already carries a truncated one.
#[test]
fn resize_truncated_write_poisons_client_against_further_writes() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    let mut client = budgeted_client(ours, true, Duration::from_millis(50));
    // Reliable partial-progress path (same shape as the input-writer regression):
    // an oversized Input frame fills what the kernel accepts then times out.
    let oversized = vec![b'x'; 8 * 1024 * 1024];
    let err = client
        .send_input(&oversized)
        .expect_err("partial input write must surface");
    assert!(
        err.chain().any(|cause| cause
            .downcast_ref::<ProtocolError>()
            .is_some_and(|error| { matches!(error, ProtocolError::TruncatedWrite { .. }) })),
        "precondition: TruncatedWrite on shared stream, got {err:#}"
    );
    // Drain the peer so a non-poisoned client could write again; poison must
    // still refuse resize onto the desynced stream.
    {
        theirs
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("set read timeout");
        let mut drain = [0u8; 64 * 1024];
        let mut reader = &theirs;
        while let Ok(n) = std::io::Read::read(&mut reader, &mut drain) {
            if n == 0 {
                break;
            }
        }
    }
    assert!(
        client.resize(80, 24).is_err(),
        "AttachClient must refuse resize after TruncatedWrite on the shared stream"
    );
    drop(theirs);
}

/// The same poison must make `detach` fail closed after a `TruncatedWrite`,
/// so the detach frame is never written onto a desynced stream.
#[test]
fn detach_truncated_write_poisons_client_against_further_writes() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    let mut client = budgeted_client(ours, false, Duration::from_millis(50));
    let oversized = vec![b'x'; 8 * 1024 * 1024];
    let err = client
        .send_input(&oversized)
        .expect_err("partial input write must surface");
    assert!(
        err.chain().any(|cause| cause
            .downcast_ref::<ProtocolError>()
            .is_some_and(|error| { matches!(error, ProtocolError::TruncatedWrite { .. }) })),
        "precondition: TruncatedWrite on shared stream, got {err:#}"
    );
    {
        theirs
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("set read timeout");
        let mut drain = [0u8; 64 * 1024];
        let mut reader = &theirs;
        while let Ok(n) = std::io::Read::read(&mut reader, &mut drain) {
            if n == 0 {
                break;
            }
        }
    }
    assert!(
        client.detach().is_err(),
        "AttachClient must refuse detach after TruncatedWrite on the shared stream"
    );
    drop(theirs);
}

/// The budget bounds the WHOLE frame, not each kernel write. A host that keeps
/// draining a little at a time lets every individual write make progress, so a
/// per-write timeout never fires while the client mutex stays held for as long
/// as the large paste takes. Cut short mid-frame, the stream is desynced and the
/// client must be poisoned.
#[test]
fn input_to_a_slowly_draining_host_stops_at_the_whole_frame_budget() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    // The retained alias keeps the client endpoint open after `client` drops,
    // so the drainer's EOF comes from the explicit shutdown, not the last close.
    let alias = ShutdownOnDrop(ours.try_clone().expect("client endpoint alias"));
    let mut client = budgeted_client(ours, true, Duration::from_millis(300));
    theirs
        .set_read_timeout(Some(FAKE_HOST_DEADLINE))
        .expect("drainer read deadline");
    let drainer = std::thread::spawn(move || {
        let mut reader = &theirs;
        let mut buffer = [0u8; 4096];
        // A few kilobytes per tick keeps every kernel write progressing, and
        // the loop ends at EOF once the client endpoint is shut down, or at
        // the read deadline.
        while let Ok(read) = std::io::Read::read(&mut reader, &mut buffer) {
            if read == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let error = client
        .send_input(&vec![b'x'; 1024 * 1024])
        .expect_err("a frame that cannot finish inside the budget is cut short");
    assert!(
        error.chain().any(|cause| cause
            .downcast_ref::<ProtocolError>()
            .is_some_and(|error| matches!(error, ProtocolError::TruncatedWrite { .. }))),
        "partial delivery surfaces as TruncatedWrite: {error:#}"
    );
    assert!(client.poisoned, "a truncated frame poisons the client");
    drop(client);
    drop(alias);
    join_within(drainer, "slow drainer");
}

/// Control for the budget: ordinary backpressure on a host that keeps up still
/// delivers a large frame whole and leaves the client usable.
#[test]
fn large_input_to_a_draining_host_completes_inside_the_budget() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    let mut client = budgeted_client(ours, true, ATTACH_WRITE_TIMEOUT);
    let reader = std::thread::spawn(move || {
        let mut stream = &theirs;
        read_client_frame(&mut stream).expect("whole frame")
    });
    client
        .send_input(&vec![b'y'; 1024 * 1024])
        .expect("a draining host receives the frame");
    assert!(!client.poisoned);
    match join_within(reader, "frame reader") {
        ClientFrame::Input(bytes) => {
            assert_eq!(bytes.len(), 1024 * 1024);
            assert!(bytes.iter().all(|byte| *byte == b'y'));
        }
        other => panic!("expected an input frame, got {other:?}"),
    }
}

/// Idle resize retry: a resize sent while the host is still stalled (send
/// buffer full) returns at once as a transient failure without poisoning the
/// client, and a retry after the host drains delivers exactly one frame.
#[test]
fn nonblocking_resize_retry_never_waits_and_recovers_after_the_host_drains() {
    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    ours.set_nonblocking(true).expect("fill without blocking");
    let filler = [0u8; 4096];
    let mut filled = 0usize;
    // Large writes first, then single bytes, so no room is left even for a
    // 13-byte resize frame (macOS and Linux account buffer space differently).
    for size in [filler.len(), 1] {
        loop {
            match std::io::Write::write(&mut &ours, &filler[..size]) {
                Ok(written) => filled += written,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("fill: {error}"),
            }
        }
    }
    ours.set_nonblocking(false).expect("blocking again");
    ours.set_write_timeout(Some(ATTACH_WRITE_TIMEOUT))
        .expect("write timeout");
    let mut client = budgeted_client(ours, true, ATTACH_WRITE_TIMEOUT);

    let start = Instant::now();
    let error = client
        .try_resize_now(100, 30)
        .expect_err("a full send buffer refuses the retry");
    assert!(start.elapsed() < Duration::from_millis(200), "never waits");
    assert!(is_transient_send_timeout(&error), "{error:#}");
    assert!(!client.poisoned, "nothing reached the wire");

    // The host drains its backlog; the retry now delivers one whole frame.
    theirs
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let mut drained = 0usize;
    let mut buffer = [0u8; 4096];
    while drained < filled {
        let want = (filled - drained).min(buffer.len());
        let read = std::io::Read::read(&mut &theirs, &mut buffer[..want]).expect("drain");
        assert_ne!(read, 0, "the client end closed before the backlog drained");
        drained += read;
    }
    client.try_resize_now(100, 30).expect("retry succeeds");
    let mut reader = &theirs;
    assert!(matches!(
        read_client_frame(&mut reader).expect("frame"),
        ClientFrame::Resize {
            columns: 100,
            rows: 30
        }
    ));
}

/// Input is written by the session's writer thread, so a close right after a
/// paste must not let the `Detach` overtake what is still queued: the hosted
/// program keeps running and would miss it. The writer is held at a gate until
/// the close had time to send a `Detach` too early.
#[test]
fn closing_an_attached_session_delivers_queued_input_before_the_detach() {
    struct Gated(mpsc::Receiver<()>, AttachInputWriter);
    impl Write for Gated {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            // Blocks until the gate opens, which drops the sender.
            let _ = self.0.recv();
            self.1.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.1.flush()
        }
    }

    let (ours, theirs) = UnixStream::pair().expect("socketpair");
    let client = Arc::new(Mutex::new(budgeted_client(
        ours,
        false,
        ATTACH_WRITE_TIMEOUT,
    )));
    let (gate, gate_rx) = mpsc::channel();
    let sink = Gated(
        gate_rx,
        AttachInputWriter {
            client: client.clone(),
        },
    );
    let writer =
        queue_input_through(&client, Box::new(sink), SessionToken(1)).expect("writer thread");
    for chunk in [b"first", b"later"] {
        writer.lock().unwrap().write_all(chunk).expect("queued");
    }
    let terminal = Arc::new(Mutex::new(sample_host_terminal()));
    let attached = Session::new_attached(SessionToken(1), terminal, writer, client, "drain", None);
    let mut set = WorkspaceSet::new(build_local_session(), None);
    set.push(attached);
    set.close(SessionToken(1));

    let (frames_tx, frames) = mpsc::channel();
    let host = std::thread::spawn(move || {
        let mut stream = theirs;
        while let Ok(frame) = read_client_frame(&mut stream) {
            let _ = frames_tx.send(frame);
        }
    });
    assert!(
        frames.recv_timeout(Duration::from_millis(100)).is_err(),
        "no frame may pass the queued input"
    );
    drop(gate);
    join_within(host, "fake host");
    assert_eq!(
        frames.try_iter().collect::<Vec<_>>(),
        [
            ClientFrame::Input(b"first".to_vec()),
            ClientFrame::Input(b"later".to_vec()),
            ClientFrame::Detach,
        ]
    );
}

#[test]
fn attached_cr_pastes_wait_for_confirmation_and_cancel_sends_no_input() {
    for text in ["alpha\rbeta", "alpha\r\nbeta"] {
        let dims = Dimensions::new(80, 24);
        let terminal = Terminal::new(dims.columns, dims.rows);
        let (frames_tx, frames_rx) = mpsc::channel();
        let id = "paste-attach";
        let (base, host) =
            spawn_resolved_fake_host(id, snapshot_bytes(&terminal), move |mut stream| {
                loop {
                    let frame = read_client_frame(&mut stream).expect("read frame");
                    let done = matches!(frame, ClientFrame::Detach);
                    frames_tx.send(frame).unwrap();
                    if done {
                        break;
                    }
                }
            });
        let mut app = build_attach_app(dims);
        let (tx, _rx) = mpsc::channel();
        app.attach_session_with_sink_for_test(Some(base.path()), id, ChannelSink(tx))
            .unwrap();
        app.inject_paste_text_for_test(text);
        app.handle_paste_shortcut_for_test();
        assert!(app.risky_paste_pending_for_test());
        app.cancel_risky_paste_for_test();
        app.inject_paste_text_for_test(text);
        app.handle_paste_shortcut_for_test();
        assert!(app.risky_paste_pending_for_test());
        // The writer can send resize frames during attach, but no input may precede consent.
        for frame in frames_rx.try_iter() {
            assert!(
                !matches!(frame, ClientFrame::Input(_)),
                "input before confirmation: {frame:?}"
            );
        }
        app.confirm_risky_paste_for_test(false);
        app.close_all_sessions_for_test();
        join_within(host, "paste fake host");
        let input: Vec<_> = frames_rx
            .try_iter()
            .filter_map(|frame| match frame {
                ClientFrame::Input(bytes) => Some(bytes),
                _ => None,
            })
            .collect();
        assert_eq!(input, [b"alpha\rbeta".to_vec()]);
    }
}

fn font_report_frame(focused: bool, size_millipx: u32, family: &str) -> ClientFrame {
    ClientFrame::FontReport {
        focused,
        size_millipx,
        family: family.to_owned(),
    }
}

#[test]
fn a_font_report_reaches_only_a_host_that_advertised_the_extension() {
    for (hello, expected) in [
        (
            HostHello::accepted_with_font_report(),
            vec![
                font_report_frame(true, 20_000, "Victor Mono"),
                ClientFrame::Detach,
            ],
        ),
        // An older host would drop the client on the unknown frame kind, so
        // nothing is sent and the call is a successful no-op.
        (HostHello::accepted(), vec![ClientFrame::Detach]),
    ] {
        let id = "font-neg";
        let (base, host) = spawn_resolved_fake_host_hello(
            id,
            hello,
            snapshot_bytes(&sample_host_terminal()),
            collect_until_detach,
        );
        let socket = resolve_session_socket(Some(base.path()), id).expect("socket");
        let (mut client, _reader, _terminal) =
            AttachClient::connect_with(&socket, id, test_caps(), test_deadline()).expect("attach");
        client
            .send_font_report(true, "Victor Mono", 20.0)
            .expect("report");
        client.detach().expect("detach");
        assert_eq!(join_within(host, "fake host"), expected);
    }
}

#[test]
fn an_out_of_bounds_font_report_is_refused_without_poisoning_the_stream() {
    let id = "font-bounds";
    let (base, host) = spawn_resolved_fake_host_hello(
        id,
        HostHello::accepted_with_font_report(),
        snapshot_bytes(&sample_host_terminal()),
        collect_until_detach,
    );
    let socket = resolve_session_socket(Some(base.path()), id).expect("socket");
    let (mut client, _reader, _terminal) =
        AttachClient::connect_with(&socket, id, test_caps(), test_deadline()).expect("attach");
    for (family, size) in [
        ("", 20.0),
        ("bad\u{1b}name", 20.0),
        ("Victor Mono", 0.0),
        ("Victor Mono", f32::NAN),
        ("Victor Mono", f32::INFINITY),
        ("Victor Mono", -5.0),
        ("Victor Mono", 5000.0),
    ] {
        assert!(
            client.send_font_report(true, family, size).is_err(),
            "{family:?} {size}"
        );
    }
    client.resize(90, 30).expect("the stream is still usable");
    client.detach().expect("detach");
    assert_eq!(
        join_within(host, "fake host"),
        vec![
            ClientFrame::Resize {
                columns: 90,
                rows: 30
            },
            ClientFrame::Detach
        ]
    );
}

#[test]
fn an_attached_window_publishes_its_font_and_focus_once_per_change() {
    let id = "font-app";
    let host_terminal = Terminal::new(80, 24);
    let (base, host) = spawn_resolved_fake_host_hello(
        id,
        HostHello::accepted_with_font_report(),
        snapshot_bytes(&host_terminal),
        collect_until_detach,
    );
    let mut app = build_attach_app(Dimensions::new(80, 24));
    let (tx, _rx) = mpsc::channel();
    app.attach_session_with_sink_for_test(Some(base.path()), id, ChannelSink(tx))
        .expect("attach presents the hosted tab");
    let report = |size| Some(("Victor Mono".to_owned(), size));

    app.on_window_focus_changed_for_test(true);
    app.sync_font_report_with(report(20_000));
    // Unchanged: nothing more is sent, whatever number of ticks pass.
    app.sync_font_report_with(report(20_000));
    app.sync_font_report_with(report(20_000));
    // Live zoom changes the size.
    app.sync_font_report_with(report(24_000));
    // Focus loss alone is reported so the host retains this view as owner.
    // The focus handler's own sync runs without a loaded face in this headless
    // window, so it withdraws first; the explicit report then restores it.
    app.on_window_focus_changed_for_test(false);
    app.sync_font_report_with(report(24_000));
    // No trustworthy face: the earlier report is withdrawn, once, and
    // nothing is invented.
    app.sync_font_report_with(None);
    app.sync_font_report_with(None);
    app.close_all_sessions_for_test();

    let frames: Vec<ClientFrame> = join_within(host, "fake host")
        .into_iter()
        .filter(|frame| {
            matches!(
                frame,
                ClientFrame::FontReport { .. } | ClientFrame::FontWithdraw | ClientFrame::Detach
            )
        })
        .collect();
    assert_eq!(
        frames,
        vec![
            font_report_frame(true, 20_000, "Victor Mono"),
            font_report_frame(true, 24_000, "Victor Mono"),
            ClientFrame::FontWithdraw,
            font_report_frame(false, 24_000, "Victor Mono"),
            ClientFrame::FontWithdraw,
            ClientFrame::Detach,
        ]
    );
}

#[test]
fn an_attached_window_without_a_face_sends_nothing_to_withdraw() {
    let id = "font-none";
    let (base, host) = spawn_resolved_fake_host_hello(
        id,
        HostHello::accepted_with_font_report(),
        snapshot_bytes(&Terminal::new(80, 24)),
        collect_until_detach,
    );
    let mut app = build_attach_app(Dimensions::new(80, 24));
    let (tx, _rx) = mpsc::channel();
    app.attach_session_with_sink_for_test(Some(base.path()), id, ChannelSink(tx))
        .expect("attach presents the hosted tab");
    app.sync_font_report_with(None);
    app.close_all_sessions_for_test();
    let frames: Vec<ClientFrame> = join_within(host, "fake host")
        .into_iter()
        .filter(|frame| {
            matches!(
                frame,
                ClientFrame::FontReport { .. } | ClientFrame::FontWithdraw
            )
        })
        .collect();
    assert_eq!(frames, Vec::<ClientFrame>::new());
}

#[test]
fn a_local_window_answers_the_font_query_from_its_live_font() {
    const QUERY: &[u8] =
        b"\x1bP+q6f64797474792d666f6e742d66616d696c79;6f64797474792d666f6e742d73697a652d7078\x1b\\";
    let (mut app, terminal) = crate::native::test_support::headless_app_for_test();
    let ask = |terminal: &Arc<Mutex<Terminal>>| {
        let mut terminal = terminal.lock().expect("terminal");
        terminal.advance(QUERY);
        String::from_utf8(terminal.take_host_output()).expect("ascii reply")
    };
    // No loaded face: unsupported rather than a fabricated default.
    app.sync_font_report_with(None);
    assert_eq!(ask(&terminal), "\x1bP0+r\x1b\\\x1bP0+r\x1b\\");
    app.sync_font_report_with(Some(("Victor Mono".to_owned(), 20_000)));
    let reply = ask(&terminal);
    assert!(reply.contains("=566963746f72204d6f6e6f"), "{reply}");
    assert!(reply.contains("=3230"), "{reply}");
    // Zoom replaces the size in place.
    app.sync_font_report_with(Some(("Victor Mono".to_owned(), 24_000)));
    assert!(ask(&terminal).contains("=3234"));
    // Losing the face clears the answer again.
    app.sync_font_report_with(None);
    assert_eq!(ask(&terminal), "\x1bP0+r\x1b\\\x1bP0+r\x1b\\");
}
