// SPDX-License-Identifier: GPL-3.0-only
//! Font-report extension: wire bounds, capability negotiation, the host's
//! choice of query authority, and the end-to-end query through a real host.

use std::os::unix::net::UnixStream;
use std::thread;
use std::time::{Duration, Instant};

use super::super::host::{
    ClientConnection, font_authority, record_font_report, sync_font_authority, withdraw_font_report,
};
use super::*;
use crate::session_host::protocol::{
    ClientFrame, ClientFramePoll, ClientFrameReader, FONT_REPORT_CAPABILITY, HostHello,
    ProtocolError, read_client_frame, read_host_hello, write_client_frame, write_host_hello,
};

fn report(focused: bool, size_millipx: u32, family: &str) -> ClientFrame {
    ClientFrame::FontReport {
        focused,
        size_millipx,
        family: family.to_owned(),
    }
}

fn raw_frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![kind];
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

fn raw_report(flags: u8, size: u32, declared: u16, family: &[u8]) -> Vec<u8> {
    let mut payload = vec![flags];
    payload.extend_from_slice(&size.to_be_bytes());
    payload.extend_from_slice(&declared.to_be_bytes());
    payload.extend_from_slice(family);
    raw_frame(105, &payload)
}

#[test]
fn font_report_frame_round_trips() {
    for frame in [
        ClientFrame::FontWithdraw,
        report(true, 20_000, "Victor Mono"),
        report(false, 13_500, "JetBrains Mono"),
        report(true, 1_000, "é"),
        report(false, 4_096_000, &"a".repeat(256)),
    ] {
        let mut bytes = Vec::new();
        write_client_frame(&mut bytes, &frame).expect("write");
        assert_eq!(
            read_client_frame(&mut bytes.as_slice()).expect("read"),
            frame
        );
        let mut reader = ClientFrameReader::default();
        match reader.read(&mut bytes.as_slice()).expect("poll") {
            ClientFramePoll::Frame(read) => assert_eq!(read, frame),
            other => panic!("expected a frame, got {other:?}"),
        }
    }
}

#[test]
fn hostile_font_reports_are_rejected_on_read() {
    let long = vec![b'a'; 257];
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("bad flags", raw_report(2, 20_000, 1, b"a")),
        ("empty family", raw_report(1, 20_000, 0, b"")),
        ("length mismatch", raw_report(1, 20_000, 5, b"abc")),
        ("trailing bytes", raw_report(1, 20_000, 1, b"abc")),
        ("control character", raw_report(1, 20_000, 3, b"a\x1bb")),
        ("newline", raw_report(1, 20_000, 3, b"a\nb")),
        ("invalid utf8", raw_report(1, 20_000, 2, &[0xff, 0xfe])),
        ("size zero", raw_report(1, 0, 1, b"a")),
        ("size below minimum", raw_report(1, 999, 1, b"a")),
        ("size above maximum", raw_report(1, 4_096_001, 1, b"a")),
        ("oversized family", raw_report(1, 20_000, 257, &long)),
        ("short payload", raw_frame(105, &[1, 0, 0])),
        ("empty payload", raw_frame(105, &[])),
        ("huge declared frame", raw_frame(105, &vec![0; 4096])),
        ("withdraw with a payload", raw_frame(106, &[0])),
    ];
    for (name, bytes) in cases {
        match read_client_frame(&mut bytes.as_slice()) {
            Err(ProtocolError::InvalidPayload(_)) => {}
            other => panic!("{name}: expected InvalidPayload, got {other:?}"),
        }
        let mut reader = ClientFrameReader::default();
        assert!(
            matches!(
                reader.read(&mut bytes.as_slice()),
                Err(ProtocolError::InvalidPayload(_))
            ),
            "{name}: the polling reader must refuse it too"
        );
    }
}

#[test]
fn an_oversized_report_declares_no_large_allocation() {
    // The declared length is checked from the header alone, before any payload
    // is read, so a hostile length never reserves memory.
    let mut header = vec![105u8];
    header.extend_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        read_client_frame(&mut header.as_slice()),
        Err(ProtocolError::InvalidPayload(_))
    ));
}

#[test]
fn the_writer_refuses_an_invalid_report_before_any_byte() {
    for frame in [
        report(true, 20_000, ""),
        report(true, 20_000, "bad\u{7}name"),
        report(true, 0, "Victor Mono"),
        report(true, 4_096_001, "Victor Mono"),
        report(true, 20_000, &"a".repeat(257)),
    ] {
        let mut bytes = Vec::new();
        assert!(write_client_frame(&mut bytes, &frame).is_err());
        assert!(bytes.is_empty(), "nothing may reach the wire: {frame:?}");
    }
}

#[test]
fn only_the_exact_token_advertises_the_extension() {
    assert!(!HostHello::accepted().advertises_font_report());
    assert!(HostHello::accepted_with_font_report().advertises_font_report());
    for message in [
        "",
        "odytty-ext",
        "odytty-ext font-report-2",
        "ODYTTY-EXT FONT-REPORT-1",
        " odytty-ext font-report-1",
    ] {
        let mut hello = HostHello::accepted();
        hello.message = message.to_owned();
        assert!(!hello.advertises_font_report(), "{message:?}");
    }
    let mut rejected = HostHello::rejected(FONT_REPORT_CAPABILITY);
    assert!(!rejected.advertises_font_report());
    rejected.message.clear();

    let mut wire = Vec::new();
    write_host_hello(&mut wire, &HostHello::accepted_with_font_report()).expect("write");
    let read = read_host_hello(&mut wire.as_slice()).expect("read");
    assert!(read.advertises_font_report());
    // An accepted hello still converts as before for a client that ignores
    // the message.
    assert!(read.into_result().is_ok());
}

fn connection(id: u64) -> (ClientConnection, UnixStream) {
    let (host_side, peer) = UnixStream::pair().expect("pair");
    (
        ClientConnection {
            id,
            stream: host_side,
            font: None,
        },
        peer,
    )
}

fn family_of(clients: &[ClientConnection]) -> Option<String> {
    font_authority(clients).map(|font| font.family.clone())
}

#[test]
fn query_authority_is_the_last_focused_view_and_survives_unfocus() {
    let (a, _pa) = connection(1);
    let (b, _pb) = connection(2);
    let (c, _pc) = connection(3);
    let mut clients = vec![a, b, c];

    // Nobody has reported: unsupported.
    assert_eq!(family_of(&clients), None);

    // Unfocused first reports: the first eligible view in attach order.
    record_font_report(&mut clients, 2, false, 18_000, "B");
    assert_eq!(family_of(&clients).as_deref(), Some("B"));
    record_font_report(&mut clients, 1, false, 20_000, "A");
    assert_eq!(
        family_of(&clients).as_deref(),
        Some("A"),
        "first attached wins"
    );

    // A focused report takes ownership.
    record_font_report(&mut clients, 3, true, 22_000, "C");
    assert_eq!(family_of(&clients).as_deref(), Some("C"));
    // It keeps ownership while unfocused, and an unfocused peer cannot steal it.
    record_font_report(&mut clients, 3, false, 22_000, "C");
    record_font_report(&mut clients, 1, false, 20_000, "A");
    assert_eq!(family_of(&clients).as_deref(), Some("C"));
    // Another view gaining focus takes over; a stale unfocused update from the
    // former owner does not take it back.
    record_font_report(&mut clients, 2, true, 18_000, "B");
    assert_eq!(family_of(&clients).as_deref(), Some("B"));
    record_font_report(&mut clients, 3, false, 22_000, "C");
    assert_eq!(family_of(&clients).as_deref(), Some("B"));
    // Live zoom: the owner's new size replaces its old one.
    record_font_report(&mut clients, 2, false, 24_000, "B");
    assert_eq!(
        font_authority(&clients).map(|f| f.size_millipx),
        Some(24_000)
    );
}

#[test]
fn ownership_moves_on_detach_disconnect_and_eviction() {
    let (a, _pa) = connection(1);
    let (b, _pb) = connection(2);
    let (c, _pc) = connection(3);
    let mut clients = vec![a, b, c];
    record_font_report(&mut clients, 1, true, 20_000, "A");
    record_font_report(&mut clients, 2, true, 21_000, "B");
    record_font_report(&mut clients, 3, false, 22_000, "C");
    assert_eq!(family_of(&clients).as_deref(), Some("B"));

    // The owner leaves: the next most recently focused takes over.
    clients.retain(|client| client.id != 2);
    assert_eq!(family_of(&clients).as_deref(), Some("A"));
    // Then the last focused view leaves: the first eligible remaining view.
    clients.retain(|client| client.id != 1);
    assert_eq!(family_of(&clients).as_deref(), Some("C"));
    // No attached view left: unsupported, never a stale answer.
    clients.clear();
    assert_eq!(family_of(&clients), None);
}

#[test]
fn a_report_for_a_detached_client_is_ignored() {
    let (a, _pa) = connection(1);
    let mut clients = vec![a];
    record_font_report(&mut clients, 9, true, 20_000, "Gone");
    assert_eq!(family_of(&clients), None);
}

#[test]
fn a_legacy_view_never_becomes_authority() {
    let (legacy, _pl) = connection(1);
    let (modern, _pm) = connection(2);
    let mut clients = vec![legacy, modern];
    assert_eq!(family_of(&clients), None, "legacy-only is unsupported");
    record_font_report(&mut clients, 2, false, 20_000, "Modern");
    assert_eq!(family_of(&clients).as_deref(), Some("Modern"));
}

#[test]
fn a_withdrawn_report_hands_authority_back_or_answers_unsupported() {
    let (a, _pa) = connection(1);
    let (b, _pb) = connection(2);
    let mut clients = vec![a, b];
    let mut terminal = Terminal::new(10, 4);
    const QUERY: &[u8] = b"\x1bP+q6f64797474792d666f6e742d66616d696c79\x1b\\";
    let mut ask = |clients: &[ClientConnection]| {
        sync_font_authority(clients, &mut terminal);
        terminal.advance(QUERY);
        terminal.take_host_output()
    };
    record_font_report(&mut clients, 1, false, 20_000, "A");
    record_font_report(&mut clients, 2, true, 21_000, "B");
    assert_eq!(family_of(&clients).as_deref(), Some("B"));

    // The focused owner loses its face: the other reporting view answers.
    withdraw_font_report(&mut clients, 2);
    assert_eq!(family_of(&clients).as_deref(), Some("A"));
    assert_eq!(
        ask(&clients),
        b"\x1bP1+r6f64797474792d666f6e742d66616d696c79=41\x1b\\"
    );

    // The last reporting view withdraws too: unsupported, never stale.
    withdraw_font_report(&mut clients, 1);
    assert_eq!(family_of(&clients), None);
    assert_eq!(ask(&clients), b"\x1bP0+r\x1b\\");
    assert_eq!(clients.len(), 2, "withdrawing never detaches a view");
}

#[test]
fn syncing_publishes_and_clears_the_terminal_report() {
    let (a, _pa) = connection(1);
    let mut clients = vec![a];
    let mut terminal = Terminal::new(10, 4);
    const QUERY: &[u8] = b"\x1bP+q6f64797474792d666f6e742d66616d696c79\x1b\\";

    sync_font_authority(&clients, &mut terminal);
    terminal.advance(QUERY);
    assert_eq!(terminal.take_host_output(), b"\x1bP0+r\x1b\\");

    record_font_report(&mut clients, 1, true, 20_000, "Victor Mono");
    sync_font_authority(&clients, &mut terminal);
    terminal.advance(QUERY);
    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1+r6f64797474792d666f6e742d66616d696c79=566963746f72204d6f6e6f\x1b\\"
    );

    clients.clear();
    sync_font_authority(&clients, &mut terminal);
    terminal.advance(QUERY);
    assert_eq!(terminal.take_host_output(), b"\x1bP0+r\x1b\\");
}

// ---- end to end through a real host --------------------------------------

/// Both keys in one query: family then size, as the shell below expects.
const BOTH_KEYS_QUERY: &str =
    "\\033P+q6f64797474792d666f6e742d66616d696c79;6f64797474792d666f6e742d73697a652d7078\\033\\\\";

/// A shell that, for each line it is sent, issues the font query and prints the
/// reply with ESC shown as E. `reply_len` is the exact reply length in bytes.
fn query_script(rounds: usize, reply_len: usize) -> String {
    format!(
        "stty raw -echo; n=0; while [ $n -lt {rounds} ]; do read x; \
         printf '{BOTH_KEYS_QUERY}'; r=$(dd bs=1 count={reply_len} 2>/dev/null); \
         printf 'report%s:%s:end\\n' $n \"$r\" | tr '\\033' E; n=$((n+1)); done; sleep 1"
    )
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn expected_reply(family: &str, size: &str) -> String {
    format!(
        "EP1+r{}={}E\\EP1+r{}={}E\\",
        hex("odytty-font-family"),
        hex(family),
        hex("odytty-font-size-px"),
        hex(size)
    )
}

fn await_report(client: &mut SessionHostClient, round: usize) -> String {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut bytes = Vec::new();
    let tag = format!("report{round}:");
    loop {
        assert!(
            Instant::now() < deadline,
            "no report {round}; output={}",
            String::from_utf8_lossy(&bytes)
        );
        if let Some(HostFrame::Output(chunk)) = client
            .read_frame(Duration::from_millis(50))
            .expect("read frame")
        {
            bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&bytes);
        if let Some(start) = text.find(&tag)
            && let Some(len) = text[start..].find(":end")
        {
            return text[start + tag.len()..start + len].to_owned();
        }
    }
}

#[test]
fn a_host_answers_the_font_query_from_the_reporting_views() {
    let temp = crate::test_dirs::ScratchDir::for_sockets("sh-font");
    let id = "font-e2e";
    // Equal-length families and sizes keep every reply the same length.
    let reply_len = expected_reply("FamA", "20").len();
    let config = host_config_with_sh(
        temp.path(),
        id,
        &query_script(5, reply_len),
        Duration::from_millis(300),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));
    wait_for_socket(&socket_path);

    let mut first = SessionHostClient::connect(&socket_path, id).expect("attach");
    assert!(
        first.supports_font_report(),
        "the host advertises the extension"
    );
    expect_snapshot(&mut first);

    // Round 0: the only view reports focus and answers the query.
    first
        .send_font_report(true, 20_000, "FamA")
        .expect("report");
    first.send_input(b"\n").expect("round 0");
    assert_eq!(await_report(&mut first, 0), expected_reply("FamA", "20"));

    // A second view attaches and reports unfocused: the first stays authority.
    let mut second = SessionHostClient::connect(&socket_path, id).expect("attach second");
    expect_snapshot(&mut second);
    second
        .send_font_report(false, 24_000, "FamB")
        .expect("report");
    second.send_input(b"\n").expect("round 1");
    assert_eq!(await_report(&mut first, 1), expected_reply("FamA", "20"));

    // The second view gains focus; its font answers from then on.
    second
        .send_font_report(true, 24_000, "FamB")
        .expect("focus");
    second.send_input(b"\n").expect("round 2");
    assert_eq!(await_report(&mut first, 2), expected_reply("FamB", "24"));

    // It loses focus but keeps ownership.
    second
        .send_font_report(false, 24_000, "FamB")
        .expect("unfocus");
    second.send_input(b"\n").expect("round 3");
    assert_eq!(await_report(&mut first, 3), expected_reply("FamB", "24"));

    // It loses its face and withdraws: the other reporting view answers.
    second.send_font_withdraw().expect("withdraw");
    second.send_input(b"\n").expect("round 4");
    assert_eq!(await_report(&mut first, 4), expected_reply("FamA", "20"));

    first.detach().expect("detach first");
    second.detach().expect("detach second");
    drop((first, second));
    let _ = join_within(host, "session-host thread");
}

#[test]
fn a_host_with_only_legacy_views_answers_unsupported() {
    let temp = crate::test_dirs::ScratchDir::for_sockets("sh-fontl");
    let id = "font-legacy";
    // A view that never sends a report is what an older client is to the host.
    let config = host_config_with_sh(
        temp.path(),
        id,
        &query_script(1, "EP0+rE\\EP0+rE\\".len()),
        Duration::from_millis(300),
    );
    let socket_path = config.runtime_paths().expect("runtime paths").socket;
    let host = thread::spawn(move || run_host(config));
    wait_for_socket(&socket_path);

    let mut client = SessionHostClient::connect(&socket_path, id).expect("attach");
    expect_snapshot(&mut client);
    client.send_input(b"\n").expect("query");
    // Two keys, each refused with an empty 0+r reply.
    assert_eq!(await_report(&mut client, 0), "EP0+rE\\EP0+rE\\");
    client.detach().expect("detach");
    drop(client);
    let _ = join_within(host, "session-host thread");
}
