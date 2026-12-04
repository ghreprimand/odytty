// SPDX-License-Identifier: GPL-3.0-only

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use crate::test_dirs::ScratchDir;

use crate::core::{
    Dimensions, SnapshotCaptureLimits, SnapshotEnvelope, SnapshotEnvelopeCaps, Terminal,
};

use super::protocol::{
    ClientHello, HOST_PROTOCOL_VERSION, HostFrame, HostHello, ProtocolError, read_client_hello,
    read_host_hello, versions_compatible, write_client_hello, write_host_hello,
};
use super::{
    HostCommand, HostConfig, HostExitReason, SessionHostClient, cleanup_stale_socket, kill_session,
    prepare_runtime_dir, run_host, session_socket_path, validate_runtime_dir,
};

// Frame-read / output-wait budget. Generous so a cold, heavily-parallel CI
// runner (especially macOS) that is slow to schedule the host thread and pump
// frames does not lose the race. Polling stays at a fine interval, so a healthy
// host still completes near-instantly - this only raises the failure ceiling.
const SHORT_WAIT: Duration = Duration::from_secs(15);

// Socket-bind readiness budget. The host thread must spawn its PTY child and
// bind the per-user socket before the first connect; on a cold macOS CI runner
// that cold-start can take several seconds under load. Separated from
// `SHORT_WAIT` and set very generously so `wait_for_socket` never panics with
// "socket did not become ready" on a slow runner.
const SOCKET_READY_WAIT: Duration = Duration::from_secs(30);

// Upper bound on awaiting a spawned helper thread (the session-host) to finish.
// The host is expected to exit in well under a second once the test drives it to
// its terminal condition (child exit or detached idle timeout). This is purely a
// safety net: if `run_host` ever fails to return - the intermittent macOS
// non-exit we are hardening against - the test FAILS FAST with a clear message
// instead of hanging the whole suite (and CI) indefinitely.
const JOIN_DEADLINE: Duration = Duration::from_secs(30);

/// Join a spawned thread with a hard deadline. Returns the thread's value, or
/// panics with a clear message if it does not finish in `JOIN_DEADLINE`
/// (re-raising the thread's own panic if it panicked). A timed-out helper thread
/// is intentionally left detached: the point is to turn a silent infinite hang
/// into a loud, attributable test failure.
fn join_within<T: Send + 'static>(handle: thread::JoinHandle<T>, what: &str) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(handle.join());
    });
    match rx.recv_timeout(JOIN_DEADLINE) {
        Ok(Ok(value)) => value,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(_) => panic!(
            "{what} did not finish within {JOIN_DEADLINE:?}: the session-host \
             loop is wedged (run_host never returned). Failing fast instead of \
             hanging the suite."
        ),
    }
}

#[test]
fn protocol_handshake_round_trip_accepts_current_versions() {
    let (mut client, mut server) = UnixStream::pair().expect("socket pair");
    let server_thread = thread::spawn(move || {
        let hello = read_client_hello(&mut server).expect("read client hello");
        assert!(versions_compatible(&hello));
        write_host_hello(&mut server, &HostHello::accepted()).expect("write host hello");
    });

    write_client_hello(&mut client, &ClientHello::current("demo")).expect("write client hello");
    let hello = read_host_hello(&mut client)
        .expect("read host hello")
        .into_result()
        .expect("accepted");

    assert_eq!(hello.host_protocol_version, HOST_PROTOCOL_VERSION);
    server_thread.join().expect("server thread");
}

#[test]
fn protocol_handshake_rejects_version_mismatch() {
    let (mut client, mut server) = UnixStream::pair().expect("socket pair");
    let server_thread = thread::spawn(move || {
        let mut hello = read_client_hello(&mut server).expect("read client hello");
        hello.host_protocol_version += 1;
        assert!(!versions_compatible(&hello));
        write_host_hello(&mut server, &HostHello::rejected("version mismatch"))
            .expect("write rejection");
    });

    let mut hello = ClientHello::current("demo");
    hello.host_protocol_version += 1;
    write_client_hello(&mut client, &hello).expect("write client hello");
    let error = read_host_hello(&mut client)
        .expect("read host hello")
        .into_result()
        .unwrap_err();

    assert!(matches!(error, ProtocolError::Rejected(message) if message == "version mismatch"));
    server_thread.join().expect("server thread");
}

#[test]
fn connect_to_a_wedged_host_that_never_accepts_fails_within_the_deadline() {
    // Regression: `UnixStream::connect` succeeds against a bound host that
    // never `accept()`s (the listen backlog absorbs the connection); the client
    // hello lands in the socket buffer. Before the fix, `read_host_hello` had no
    // timeout and blocked the caller forever. The bounded hello read must now
    // surface an error within the deadline.
    let temp = ScratchDir::for_sockets("sh-wedged");
    let runtime_dir = prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    let socket_path = session_socket_path(&runtime_dir, "wedged").expect("socket path");
    // Bind but NEVER accept: the listener sits idle for the whole test.
    let _listener = UnixListener::bind(&socket_path).expect("bind wedged host");

    let start = Instant::now();
    let result = SessionHostClient::connect_within_deadline(
        &socket_path,
        "wedged",
        Duration::from_millis(300),
    );
    let elapsed = start.elapsed();

    assert!(
        result.is_err(),
        "connect to a wedged (never-accepting) host must error, not hang"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "connect to a wedged host took {elapsed:?}; the hello read was not bounded"
    );
}

#[test]
fn runtime_dir_validation_requires_owner_private_mode() {
    let temp = ScratchDir::for_sockets("sh-perm");
    let runtime_dir = prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    validate_runtime_dir(&runtime_dir).expect("runtime dir valid");

    fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o755))
        .expect("loosen runtime dir");
    let error = validate_runtime_dir(&runtime_dir).unwrap_err();
    assert!(
        error.to_string().contains("expected 700"),
        "unexpected error: {error}"
    );
}

#[test]
fn stale_socket_cleanup_keeps_live_peer_and_removes_dead_socket() {
    let temp = ScratchDir::for_sockets("sh-stale");
    let runtime_dir = prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    let socket_path = session_socket_path(&runtime_dir, "demo").expect("socket path");

    let listener = UnixListener::bind(&socket_path).expect("bind live socket");
    let error = cleanup_stale_socket(&socket_path).unwrap_err();
    assert!(
        error.to_string().contains("live peer"),
        "unexpected error: {error}"
    );
    drop(listener);

    // A concurrently forked child can retain the listener until exec or exit.
    // Keep the stale-cleanup assertion separate from that inherited ownership.
    crate::test_dirs::wait_until_socket_refuses(&socket_path);

    cleanup_stale_socket(&socket_path).expect("remove stale socket");
    assert!(!socket_path.exists());
}

#[test]
fn host_detach_keeps_session_alive_then_idle_timeout_exits() {
    let temp = ScratchDir::for_sockets("sh-life");
    // The child blocks on `read` until this client (once attached) sends a byte,
    // then prints its marker. This makes the ordering attach-THEN-output
    // deterministic on every platform: without it, a fast scheduler (notably
    // macOS) can run `printf ready` before the attach completes, so "ready" lands
    // in the attach SNAPSHOT and never arrives as a live Output frame, and
    // `wait_for_output` waits forever. Mirrors the input-driven child the
    // real-process e2e test already relies on.
    let config = host_config(
        temp.path(),
        "keepalive",
        "read x; printf ready; sleep 2",
        Duration::from_millis(500),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, "keepalive").expect("attach");
    let snapshot = expect_snapshot(&mut client);
    let decoded =
        SnapshotEnvelope::decode(&snapshot, SnapshotEnvelopeCaps::default()).expect("snapshot");
    assert_eq!(decoded.terminal.dimensions, Dimensions::new(80, 24));
    client
        .send_input(b"\n")
        .expect("trigger child output after attach");
    wait_for_output(&mut client, "ready");
    client.detach().expect("detach");
    drop(client);

    thread::sleep(Duration::from_millis(100));
    let mut reattached = SessionHostClient::connect(&socket_path, "keepalive").expect("reattach");
    let snapshot = expect_snapshot(&mut reattached);
    let decoded =
        SnapshotEnvelope::decode(&snapshot, SnapshotEnvelopeCaps::default()).expect("snapshot");
    let restored = Terminal::from_snapshot_envelope(&decoded).expect("restore");
    assert!(restored.screen().plain_text().contains("ready"));
    reattached.detach().expect("detach reattached");
    drop(reattached);

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::DetachedIdleTimeout);
}

#[test]
fn host_reattach_replays_output_produced_while_detached() {
    let temp = ScratchDir::for_sockets("sh-reat");
    // `read x` gates the first marker on this client's post-attach input so
    // "before" deterministically arrives as a live Output frame (not folded into
    // the attach snapshot by a fast macOS scheduler). "after" is still produced
    // while detached and is asserted via the reattach snapshot below.
    let config = host_config(
        temp.path(),
        "reattach",
        "read x; printf before; sleep 0.2; printf after; sleep 2",
        Duration::from_millis(800),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, "reattach").expect("attach");
    expect_snapshot(&mut client);
    client
        .send_input(b"\n")
        .expect("trigger child output after attach");
    wait_for_output(&mut client, "before");
    client.detach().expect("detach");
    drop(client);

    // Poll the reattach snapshot until the detached-produced "after" lands,
    // instead of betting a fixed sleep is long enough (flaky on loaded macOS CI).
    // "after" implies "before" already replayed, but assert both for clarity.
    let snapshot = reattach_snapshot_with_text(&socket_path, "reattach", "after");
    let text = snapshot_plain_text(&snapshot);
    assert!(
        text.contains("before") && text.contains("after"),
        "reattach snapshot did not replay detached output: {text:?}"
    );

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::DetachedIdleTimeout);
}

/// The cursor report the host answers after a cursor-home and a plus-minus sign
/// (East Asian Ambiguous), with escape bytes shown as `E`.
fn host_cursor_report_after_ambiguous_sign(wide: bool) -> String {
    let temp = ScratchDir::for_sockets("sh-amb");
    let id = if wide { "amb-wide" } else { "amb-narrow" };
    // `read x` holds the probe until this client is attached, so the report
    // arrives as live output.
    let mut config = host_config_with_sh(
        temp.path(),
        id,
        "read x; stty raw -echo; printf '\\033[H\\302\\261\\033[6n'; \
         r=$(dd bs=1 count=6 2>/dev/null); stty sane; \
         printf 'report:%s:end' \"$r\" | tr '\\033' E; sleep 1",
        Duration::from_millis(200),
    );
    config.ambiguous_wide = wide;
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));
    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, id).expect("attach");
    expect_snapshot(&mut client);
    client.send_input(b"\n").expect("release the probe");
    let deadline = Instant::now() + SHORT_WAIT;
    let mut bytes = Vec::new();
    let report = loop {
        assert!(
            Instant::now() < deadline,
            "no cursor report; output={}",
            String::from_utf8_lossy(&bytes)
        );
        if let Some(HostFrame::Output(chunk)) = client
            .read_frame(Duration::from_millis(50))
            .expect("read frame")
        {
            bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&bytes);
        if let Some(start) = text.find("report:")
            && let Some(len) = text[start..].find(":end")
        {
            break text[start + "report:".len()..start + len].to_owned();
        }
    };
    client.detach().expect("detach");
    drop(client);
    let _ = join_within(host, "session-host thread");
    report
}

#[test]
fn a_host_started_wide_counts_an_ambiguous_sign_as_two_columns() {
    assert_eq!(host_cursor_report_after_ambiguous_sign(true), "E[1;3R");
    assert_eq!(host_cursor_report_after_ambiguous_sign(false), "E[1;2R");
}

/// A child prints a DECXCPR request and an image-number display in one write
/// while two clients are attached, then records the reply bytes it receives
/// within the expected length and anything else that follows shortly after.
/// Escape bytes are shown as `E`.
#[test]
fn host_is_the_sole_answer_to_cursor_position_and_image_number_requests() {
    let temp = ScratchDir::for_sockets("sh-xcpr");
    let id = "xcpr";
    let config = host_config_with_sh(
        temp.path(),
        id,
        "read x; stty raw -echo; \
         printf '\\033_Ga=t,f=32,s=1,v=1,I=7,q=2;AAAA/w==\\033\\\\'; \
         printf '\\033[3;5H\\033[?6n\\033_Ga=p,I=7,p=2\\033\\\\'; \
         r=$(dd bs=1 count=22 2>/dev/null); sleep 0.3; stty min 0 time 0; \
         e=$(dd bs=64 count=1 2>/dev/null); stty sane; \
         printf 'report:%s|%s:end' \"$r\" \"$e\" | tr '\\033' E; sleep 1",
        Duration::from_millis(200),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));
    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, id).expect("attach");
    expect_snapshot(&mut client);
    let mut mirror = SessionHostClient::connect(&socket_path, id).expect("second attach");
    expect_snapshot(&mut mirror);
    client.send_input(b"\n").expect("release the probe");
    let deadline = Instant::now() + SHORT_WAIT;
    let mut bytes = Vec::new();
    let report = loop {
        assert!(
            Instant::now() < deadline,
            "no report; output={}",
            String::from_utf8_lossy(&bytes)
        );
        if let Some(HostFrame::Output(chunk)) = client
            .read_frame(Duration::from_millis(50))
            .expect("read frame")
        {
            bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&bytes);
        if let Some(start) = text.find("report:")
            && let Some(len) = text[start..].find(":end")
        {
            break text[start + "report:".len()..start + len].to_owned();
        }
    };
    client.detach().expect("detach");
    mirror.detach().expect("detach mirror");
    drop(client);
    drop(mirror);
    let _ = join_within(host, "session-host thread");
    assert_eq!(report, "E[?3;5RE_GI=7,p=2;OKE\\|");
}

#[test]
fn host_exits_when_child_exits_even_with_client_attached() {
    let temp = ScratchDir::for_sockets("sh-exit");
    // `read x` keeps the child alive until this client is attached and sends a
    // byte; only then does it print "done" and exit 7. Without this gate the
    // child can `printf done; exit 7` and the host can reap it + tear down BEFORE
    // the attach completes (observed deterministically on macOS: the connect then
    // reads EOF mid-handshake), and even when the connect wins the race "done"
    // may already be in the snapshot rather than a live Output frame. Gating on
    // input makes "attach, observe live output, observe SessionExit" reliable on
    // every platform while testing exactly the same propagation path.
    let config = host_config(
        temp.path(),
        "exits",
        "read x; printf done; exit 7",
        Duration::from_secs(10),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, "exits").expect("attach");
    expect_snapshot(&mut client);
    client
        .send_input(b"\n")
        .expect("trigger child output after attach");
    wait_for_output(&mut client, "done");
    expect_session_exit(&mut client, Some(7));

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::SessionExited);
    assert_eq!(exit.exit_code, Some(7));
    assert!(!socket_path.exists(), "host socket must be removed on exit");
}

#[test]
fn host_shutdown_frame_terminates_session_and_cleans_up_socket() {
    let temp = ScratchDir::for_sockets("sh-kill");
    // A long-lived child + long idle timeout: nothing but the Shutdown frame can
    // end this host within the test window, so the assertion is unambiguous.
    let config = host_config(temp.path(), "killme", "sleep 30", Duration::from_secs(3600));
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, "killme").expect("attach");
    expect_snapshot(&mut client);
    client.shutdown().expect("send shutdown frame");
    drop(client);

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::Killed);
    assert!(
        !socket_path.exists(),
        "host socket must be removed after a kill"
    );
}

#[test]
fn host_survives_hostile_resize_dimensions() {
    let temp = ScratchDir::for_sockets("sh-rsz");
    // The child blocks on `read` until this client sends a byte, then prints
    // its marker - proving the host is still serving traffic AFTER the hostile
    // resize frame has been drained.
    let config = host_config(
        temp.path(),
        "resize",
        "read x; printf ready; sleep 2",
        Duration::from_millis(500),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, "resize").expect("attach");
    expect_snapshot(&mut client);
    // Hostile/buggy client: columns=rows=0xFFFFFFFF. The wire protocol carries
    // raw u32 dimensions; unclamped, the host drove `Terminal::resize` into a
    // ~1.8e19-cell grid allocation (capacity-overflow panic / OOM), killing the
    // session for every attached client. The host must clamp and carry on.
    client
        .resize(u32::MAX, u32::MAX)
        .expect("send hostile resize frame");
    client
        .send_input(b"\n")
        .expect("input after hostile resize");
    wait_for_output(&mut client, "ready");
    client.shutdown().expect("send shutdown frame");
    drop(client);

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::Killed);
}

#[test]
fn metadata_with_unknown_version_is_ignored() {
    // `read_session_metadata` skipped the `version=` line entirely,
    // so a future-format (or corrupted-version) file would be parsed with v1
    // semantics instead of being treated as unreadable. An unknown version must
    // read as `None` (same graceful fallback as a missing file).
    let temp = ScratchDir::for_sockets("sh-c27");
    let runtime_dir = prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    super::write_session_metadata(
        &runtime_dir,
        &super::SessionMetadata {
            id: "v".to_owned(),
            name: "Versioned".to_owned(),
            created_unix_ms: 42,
            pane_count: 2,
        },
    )
    .expect("write metadata");
    // Sanity: the v1 file reads back.
    assert!(
        super::read_session_metadata(&runtime_dir, "v")
            .expect("read v1")
            .is_some()
    );

    let path = super::session_metadata_path(&runtime_dir, "v").expect("metadata path");
    let future = fs::read_to_string(&path)
        .expect("read metadata file")
        .replace("version=1", "version=2");
    fs::write(&path, future).expect("rewrite metadata file");
    assert!(
        super::read_session_metadata(&runtime_dir, "v")
            .expect("read v2")
            .is_none(),
        "future-version metadata must not be parsed with v1 semantics"
    );
}

#[test]
fn metadata_read_accepts_the_cap_and_rejects_cap_plus_one() {
    let temp = ScratchDir::for_sockets("sh-metadata-cap");
    let runtime_dir = prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    let path = super::session_metadata_path(&runtime_dir, "cap").expect("metadata path");
    let cap = super::registry::MAX_SESSION_METADATA_BYTES as usize;

    let mut text =
        "version=1\nid=cap\nname=At cap\ncreated_unix_ms=42\npane_count=2\npadding=".to_owned();
    text.extend(std::iter::repeat_n('x', cap - text.len()));
    assert_eq!(text.len(), cap);
    fs::write(&path, &text).expect("write at-cap metadata");
    let metadata = super::read_session_metadata(&runtime_dir, "cap")
        .expect("read at-cap metadata")
        .expect("valid metadata at the cap");
    assert_eq!(metadata.name, "At cap");
    assert_eq!(metadata.created_unix_ms, 42);
    assert_eq!(metadata.pane_count, 2);

    text.push('x');
    fs::write(&path, text).expect("write over-cap metadata");
    let error = super::read_session_metadata(&runtime_dir, "cap")
        .expect_err("metadata over the cap must be rejected");
    let detail = format!("{error:#}");
    assert!(
        detail.contains("over the") && detail.contains("byte limit"),
        "unexpected error: {detail}"
    );
}

#[test]
fn metadata_read_rejects_a_final_symlink_without_touching_its_sibling_target() {
    use std::os::unix::fs::symlink;

    let temp = ScratchDir::for_sockets("sh-metadata-symlink");
    let runtime_dir = prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    let target = runtime_dir.join("sibling-metadata");
    let target_contents =
        "version=1\nid=linked\nname=Redirected\ncreated_unix_ms=42\npane_count=2\n";
    fs::write(&target, target_contents).expect("write sibling target");

    let path = super::session_metadata_path(&runtime_dir, "linked").expect("metadata path");
    symlink(&target, &path).expect("plant final-component symlink");
    assert!(
        super::read_session_metadata(&runtime_dir, "linked").is_err(),
        "session metadata must not follow a final-component symlink"
    );
    assert_eq!(
        fs::read_to_string(&target).expect("read sibling target"),
        target_contents,
        "rejected target must remain untouched"
    );
}

#[test]
fn metadata_read_rejects_a_non_regular_leaf() {
    let temp = ScratchDir::for_sockets("sh-metadata-type");
    let runtime_dir = prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    let path = super::session_metadata_path(&runtime_dir, "directory").expect("metadata path");
    fs::create_dir(&path).expect("plant directory at metadata path");

    assert!(
        super::read_session_metadata(&runtime_dir, "directory").is_err(),
        "session metadata must reject a non-regular final component"
    );
    assert!(path.is_dir(), "rejected directory must remain untouched");
}

#[test]
fn spawn_socket_timeout_reaps_the_spawned_child() {
    // When the freshly spawned host child never binds its socket
    // within the startup timeout, `spawn_host_on_demand` returned the error and
    // DROPPED the `Child` - leaking a live orphan host process (or a zombie if
    // it exited) with no owner ever calling kill/wait. The timeout path must
    // kill and reap the child before surfacing the error.
    let temp = ScratchDir::for_sockets("sh-c26");
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn stand-in child");
    let missing_socket = temp.path().join("never-bound.sock");
    let error =
        super::host::await_host_socket(&mut child, &missing_socket, Duration::from_millis(100))
            .expect_err("socket never appears");
    assert!(
        error.to_string().contains("never-bound.sock"),
        "error should name the socket: {error:#}"
    );
    let status = child
        .try_wait()
        .expect("query stand-in child after timeout");
    assert!(
        status.is_some(),
        "timed-out spawn must kill and reap the child, not leak it"
    );
}

#[test]
fn spawn_fails_fast_when_the_host_child_exits_before_its_socket() {
    // A host that dies at startup (bad arguments, runtime dir refused) never
    // binds. Waiting the whole startup budget for it only delays the failure
    // notice; the child's exit must end the wait at once and say so.
    let temp = ScratchDir::for_sockets("sh-early-exit");
    let mut child = std::process::Command::new("sh")
        .args(["-c", "exit 3"])
        .spawn()
        .expect("spawn stand-in child");
    let missing_socket = temp.path().join("never-bound.sock");
    let started = Instant::now();
    let error =
        super::host::await_host_socket(&mut child, &missing_socket, Duration::from_secs(20))
            .expect_err("socket never appears");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "an exited host must fail fast, took {:?}",
        started.elapsed()
    );
    let text = format!("{error:#}");
    assert!(
        text.contains("exited"),
        "error should say the host exited: {text}"
    );
    assert!(
        text.contains('3'),
        "error should carry the exit status: {text}"
    );
}

const PANIC_PROBE_ENV: &str = "ODYTTY_HOST_PANIC_PROBE";
const PANIC_PROBE_TEST: &str = "session_host::tests::host_panic_probe_entry";

/// Child half of [`host_entry_installs_the_panic_record_hook`]. Without the
/// marker env this is an ordinary passing test that does nothing.
#[test]
fn host_panic_probe_entry() {
    if std::env::var_os(PANIC_PROBE_ENV).is_none() {
        return;
    }
    // The internal host entry runs (and fails on the bad flag, which is fine);
    // whatever hook it leaves installed must record the next panic.
    let _ = super::run_internal_host_from_args(&["--no-such-flag".to_owned()]);
    panic!("host panic probe");
}

#[test]
fn host_entry_installs_the_panic_record_hook() {
    // The detached host has null stderr, so a panic there used to leave no
    // record at all. The entry point installs the shared panic hook, which
    // writes panic.log and aborts.
    let child_env = crate::test_dirs::ChildEnv::new();
    let vars = child_env.vars();
    let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", "--nocapture", PANIC_PROBE_TEST])
        .env(PANIC_PROBE_ENV, "1")
        .envs(vars.iter().map(|(key, path)| (*key, path)))
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run panic probe");
    assert!(
        !output.status.success(),
        "the probe must die: {:?}",
        output.status
    );
    let log = vars
        .iter()
        .filter_map(|(key, path)| match *key {
            "XDG_STATE_HOME" => Some(path.join("odytty/panic.log")),
            "HOME" => Some(path.join("Library/Logs/odytty/panic.log")),
            _ => None,
        })
        .find_map(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    assert!(
        log.contains("host panic probe"),
        "panic.log must record the host panic; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn host_survives_client_that_vanishes_mid_handshake() {
    // A per-connection failure during the attach handshake must
    // log-and-drop THAT connection, not tear down the whole host. The classic
    // trigger: a client that connects, sends a valid hello, and dies before
    // reading the reply - the host's hello/snapshot writes then fail with
    // BrokenPipe, which previously propagated out of accept_pending_clients and
    // killed the session for everyone.
    let temp = ScratchDir::for_sockets("sh-c6");
    let config = host_config(
        temp.path(),
        "c6",
        "read x; printf ready; sleep 2",
        Duration::from_millis(800),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    // The dying client: hello, then close both halves without reading the
    // reply. Connect+write+drop completes long before the host's 10ms accept
    // poll picks the connection up, so by the time the host answers the peer
    // is definitively closed.
    {
        let mut bad = UnixStream::connect(&socket_path).expect("connect dying client");
        write_client_hello(&mut bad, &ClientHello::current("c6")).expect("write hello");
    }

    // A real client must still be able to attach and drive the session.
    let mut client =
        SessionHostClient::connect(&socket_path, "c6").expect("attach after dying client");
    expect_snapshot(&mut client);
    client.send_input(b"\n").expect("input after bad handshake");
    wait_for_output(&mut client, "ready");
    client.shutdown().expect("send shutdown frame");
    drop(client);

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::Killed);
}

#[test]
fn kill_session_terminates_a_live_host() {
    let temp = ScratchDir::for_sockets("sh-rk");
    let config = host_config(temp.path(), "rk", "sleep 30", Duration::from_secs(3600));
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    kill_session(Some(temp.path()), "rk").expect("kill_session");

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::Killed);
    assert!(
        !socket_path.exists(),
        "host socket must be removed after kill_session"
    );
}

#[test]
fn kill_session_on_missing_socket_is_ok() {
    let temp = ScratchDir::for_sockets("sh-reg-gone");
    // The runtime dir exists (owner-private) but no host is bound for this id, so
    // the connect fails and kill_session treats it as already-gone → Ok.
    prepare_runtime_dir(temp.path()).expect("prepare runtime dir");
    kill_session(Some(temp.path()), "never-existed").expect("kill of absent session is Ok");
}

#[test]
fn host_enforces_configured_scrollback_bound_on_reattach() {
    let temp = ScratchDir::for_sockets("sh-scrl");
    let mut config = host_config_with_sh(
        temp.path(),
        "bounded",
        "i=0; while [ \"$i\" -lt 24 ]; do printf 'line%02d\\n' \"$i\"; i=$((i + 1)); done; sleep 2",
        Duration::from_millis(500),
    );
    config.dimensions = Dimensions::new(8, 3);
    config.snapshot_limits = SnapshotCaptureLimits {
        max_scrollback_rows: 4,
    };
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, "bounded").expect("attach");
    expect_snapshot(&mut client);
    client.detach().expect("detach");
    drop(client);

    let snapshot = reattach_snapshot_with_text(&socket_path, "bounded", "line");
    let decoded =
        SnapshotEnvelope::decode(&snapshot, SnapshotEnvelopeCaps::default()).expect("snapshot");
    assert!(
        decoded.terminal.scrollback_rows.len() <= 4,
        "snapshot scrollback exceeded host cap: {}",
        decoded.terminal.scrollback_rows.len()
    );
    let restored = Terminal::from_snapshot_envelope(&decoded).expect("restore");
    assert!(
        restored.screen().scrollback_len() <= 4,
        "restored scrollback exceeded host cap: {}",
        restored.screen().scrollback_len()
    );

    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::DetachedIdleTimeout);
}

fn host_config(
    runtime_base: &Path,
    session_id: &str,
    command: &str,
    idle_timeout: Duration,
) -> HostConfig {
    let mut config = HostConfig::new(session_id);
    config.runtime_base = Some(runtime_base.to_owned());
    config.command = HostCommand::ShellCommand(command.to_owned());
    config.detached_idle_timeout = idle_timeout;
    config.dimensions = Dimensions::new(80, 24);
    config
}

fn host_config_with_sh(
    runtime_base: &Path,
    session_id: &str,
    command: &str,
    idle_timeout: Duration,
) -> HostConfig {
    let mut config = host_config(runtime_base, session_id, ":", idle_timeout);
    config.command = HostCommand::Exec {
        program: "/bin/sh".into(),
        args: vec!["-lc".into(), command.into()],
        working_directory: None,
    };
    config
}

fn expect_snapshot(client: &mut SessionHostClient) -> Vec<u8> {
    let deadline = Instant::now() + SHORT_WAIT;
    loop {
        match client
            .read_frame(Duration::from_millis(50))
            .expect("read frame")
        {
            Some(HostFrame::Snapshot(bytes)) => return bytes,
            Some(_) | None if Instant::now() < deadline => {}
            other => panic!("missing snapshot, got {other:?}"),
        }
    }
}

fn wait_for_output(client: &mut SessionHostClient, needle: &str) {
    let deadline = Instant::now() + SHORT_WAIT;
    let mut bytes = Vec::new();
    while Instant::now() < deadline {
        if let Some(HostFrame::Output(chunk)) = client
            .read_frame(Duration::from_millis(50))
            .expect("read frame")
        {
            bytes.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&bytes).contains(needle) {
                return;
            }
        }
    }
    panic!(
        "timed out waiting for {needle:?}; output={}",
        String::from_utf8_lossy(&bytes)
    );
}

fn expect_session_exit(client: &mut SessionHostClient, expected_code: Option<i32>) {
    let deadline = Instant::now() + SHORT_WAIT;
    loop {
        match client
            .read_frame(Duration::from_millis(50))
            .expect("read frame")
        {
            Some(HostFrame::SessionExit { exit_code }) => {
                assert_eq!(exit_code, expected_code);
                return;
            }
            Some(_) | None if Instant::now() < deadline => {}
            other => panic!("missing session exit, got {other:?}"),
        }
    }
}

fn snapshot_plain_text(snapshot: &[u8]) -> String {
    let decoded =
        SnapshotEnvelope::decode(snapshot, SnapshotEnvelopeCaps::default()).expect("snapshot");
    Terminal::from_snapshot_envelope(&decoded)
        .expect("restore")
        .screen()
        .plain_text()
}

fn reattach_snapshot_with_text(socket_path: &Path, session_id: &str, needle: &str) -> Vec<u8> {
    let deadline = Instant::now() + SHORT_WAIT;
    loop {
        let mut client = SessionHostClient::connect(socket_path, session_id).expect("reattach");
        let snapshot = expect_snapshot(&mut client);
        let text = snapshot_plain_text(&snapshot);
        client.detach().expect("detach reattached");
        drop(client);
        if text.contains(needle) {
            return snapshot;
        }
        if Instant::now() >= deadline {
            panic!("reattach snapshot never contained {needle:?}; last text={text:?}");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_socket(socket_path: &Path) {
    let deadline = Instant::now() + SOCKET_READY_WAIT;
    loop {
        match UnixStream::connect(socket_path) {
            Ok(_) => return,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) if Instant::now() < deadline => {
                let _ = error;
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("socket did not become ready: {error}"),
        }
    }
}

#[test]
fn reattach_restores_shaped_emoji_and_bidi_rows_cell_for_cell() {
    // A shaped Devanagari owner, Hebrew, the family ZWJ cluster, a Khmer
    // owner, and a Latin ligature, written by the child after attach and
    // restored from the reattach snapshot.
    let text = "\u{0915}\u{094D}\u{0937} \u{05D0}\u{05D1} \
                \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466} \
                \u{1780}\u{17D2}\u{1780}\u{17C1} a->bEND";
    let octal: String = text.bytes().map(|byte| format!("\\{byte:03o}")).collect();
    let temp = ScratchDir::for_sockets("sh-script");
    let config = host_config(
        temp.path(),
        "scripts",
        &format!("read x; printf '{octal}'; sleep 2"),
        Duration::from_millis(500),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));

    wait_for_socket(&socket_path);
    let mut client = SessionHostClient::connect(&socket_path, "scripts").expect("attach");
    let _ = expect_snapshot(&mut client);
    client.send_input(b"\n").expect("release the child");
    wait_for_output(&mut client, "END");
    client.detach().expect("detach");
    drop(client);

    thread::sleep(Duration::from_millis(100));
    let mut reattached = SessionHostClient::connect(&socket_path, "scripts").expect("reattach");
    let snapshot = expect_snapshot(&mut reattached);
    let decoded =
        SnapshotEnvelope::decode(&snapshot, SnapshotEnvelopeCaps::default()).expect("snapshot");
    let restored = Terminal::from_snapshot_envelope(&decoded).expect("restore");
    reattached.detach().expect("detach reattached");
    drop(reattached);
    let exit = join_within(host, "session-host thread").expect("host exits cleanly");
    assert_eq!(exit.reason, HostExitReason::DetachedIdleTimeout);

    let mut expected = Terminal::new(80, 24);
    expected.advance(text.as_bytes());
    let expected = expected.snapshot();
    let restored_snapshot = restored.snapshot();
    let row = (0..24)
        .find(|&row| {
            restored_snapshot.cells[row * 80..(row + 1) * 80]
                .iter()
                .any(|cell| cell.ch == '\u{0915}')
        })
        .expect("the written row is restored");
    assert_eq!(
        restored_snapshot.cells[row * 80..(row + 1) * 80],
        expected.cells[..80],
        "the restored row matches a local terminal cell for cell"
    );
    let range = crate::selection::SelectionRange {
        start: crate::selection::CellPoint { row, column: 0 },
        end: crate::selection::CellPoint { row, column: 79 },
    };
    assert_eq!(
        crate::selection::selected_text(&restored_snapshot, range).trim_end(),
        text
    );
    let wrapped: Vec<bool> = restored
        .visible_search_rows(0)
        .iter()
        .map(|row| row.wrapped)
        .collect();
    let map = crate::grid::BidiDisplayMap::plan(&restored_snapshot, &wrapped);
    assert!(map.row_is_reordered(row), "the Hebrew pair still reorders");
}

#[path = "font_report_tests.rs"]
mod font_report_tests;
