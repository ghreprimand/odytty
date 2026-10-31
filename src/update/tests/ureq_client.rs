// SPDX-License-Identifier: GPL-3.0-only
//! The production client against counting doubles and a loopback server.
//!
//! Nothing here reaches a real host: the gate-ordering tests replace the
//! resolver and connector with doubles, and the wire tests talk to a server
//! bound to 127.0.0.1. The real TLS handshake with the real endpoint is not
//! exercised by any test.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ureq::Error;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};

use crate::update::gate::{NetworkPermit, StartGate};
use crate::update::outcome::{FailureClass, Trigger};
use crate::update::transport::{MAX_BODY_BYTES, ReleaseTransport, TransportError};
use crate::update::ureq_client::{ClientLimits, USER_AGENT, UreqTransport};

const PATH: &str = "/repos/ghreprimand/odytty/releases/latest";

fn on_gate() -> (Arc<StartGate>, NetworkPermit) {
    let gate = Arc::new(StartGate::new());
    gate.set_vote(1, true);
    let permit = gate.permit(Trigger::Auto).expect("permit");
    (gate, permit)
}

// ----- counting doubles -----

#[derive(Debug)]
struct CountingResolver {
    calls: Arc<AtomicUsize>,
    hosts: Arc<Mutex<Vec<String>>>,
    answer: SocketAddr,
    /// Revoke this gate from inside the first resolution, after it was entered.
    revoke_during: Option<Arc<StartGate>>,
}

impl Resolver for CountingResolver {
    fn resolve(
        &self,
        uri: &Uri,
        _config: &Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.hosts
            .lock()
            .expect("hosts")
            .push(uri.host().unwrap_or_default().to_owned());
        if let Some(gate) = &self.revoke_during {
            gate.revoke();
        }
        let mut addrs = self.empty();
        addrs.push(self.answer);
        Ok(addrs)
    }
}

#[derive(Debug)]
struct CountingConnector {
    calls: Arc<AtomicUsize>,
}

impl Connector<()> for CountingConnector {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        _details: &ConnectionDetails,
        _chained: Option<()>,
    ) -> Result<Option<Self::Out>, Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(Error::ConnectionFailed)
    }
}

struct Doubles {
    resolves: Arc<AtomicUsize>,
    connects: Arc<AtomicUsize>,
    hosts: Arc<Mutex<Vec<String>>>,
}

fn doubles(
    revoke_during_resolve: Option<Arc<StartGate>>,
) -> (Doubles, CountingConnector, CountingResolver) {
    let resolves = Arc::new(AtomicUsize::new(0));
    let connects = Arc::new(AtomicUsize::new(0));
    let hosts = Arc::new(Mutex::new(Vec::new()));
    let resolver = CountingResolver {
        calls: Arc::clone(&resolves),
        hosts: Arc::clone(&hosts),
        answer: "127.0.0.1:443".parse().expect("addr"),
        revoke_during: revoke_during_resolve,
    };
    let connector = CountingConnector {
        calls: Arc::clone(&connects),
    };
    (
        Doubles {
            resolves,
            connects,
            hosts,
        },
        connector,
        resolver,
    )
}

#[test]
fn an_allowed_request_asks_the_resolver_then_the_connector_in_order() {
    let (gate, permit) = on_gate();
    let (seen, connector, resolver) = doubles(None);
    let result = UreqTransport::production().fetch_with(&permit, &gate, connector, resolver);
    assert_eq!(result, Err(TransportError::Failed(FailureClass::Offline)));
    assert_eq!(seen.resolves.load(Ordering::SeqCst), 1);
    assert_eq!(seen.connects.load(Ordering::SeqCst), 1);
    assert_eq!(*seen.hosts.lock().expect("hosts"), ["api.github.com"]);
}

#[test]
fn a_revoke_before_the_request_stops_it_before_resolution() {
    let (gate, permit) = on_gate();
    gate.revoke();
    let (seen, connector, resolver) = doubles(None);
    let result = UreqTransport::production().fetch_with(&permit, &gate, connector, resolver);
    assert_eq!(result, Err(TransportError::Denied));
    assert_eq!(
        seen.resolves.load(Ordering::SeqCst),
        0,
        "the begin check precedes the first resolve"
    );
    assert_eq!(seen.connects.load(Ordering::SeqCst), 0);
}

#[test]
fn a_revoke_between_resolution_and_connection_stops_the_connection() {
    let (gate, permit) = on_gate();
    let (seen, connector, resolver) = doubles(Some(Arc::clone(&gate)));
    let result = UreqTransport::production().fetch_with(&permit, &gate, connector, resolver);
    assert_eq!(result, Err(TransportError::Denied));
    assert_eq!(
        seen.resolves.load(Ordering::SeqCst),
        1,
        "resolution had started"
    );
    assert_eq!(
        seen.connects.load(Ordering::SeqCst),
        0,
        "the second begin precedes the connect"
    );
}

#[test]
fn a_window_turning_off_before_the_request_is_a_denial_not_a_failure() {
    let (gate, permit) = on_gate();
    gate.set_vote(1, false);
    let (seen, connector, resolver) = doubles(None);
    let result = UreqTransport::production().fetch_with(&permit, &gate, connector, resolver);
    assert_eq!(result, Err(TransportError::Denied));
    assert_eq!(
        seen.resolves.load(Ordering::SeqCst) + seen.connects.load(Ordering::SeqCst),
        0
    );
}

// ----- loopback server -----

struct Loopback {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Loopback {
    /// Serve `connections` connections, each with `handler`.
    fn serve(connections: usize, handler: impl Fn(&mut TcpStream) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let handle = thread::spawn(move || {
            for _ in 0..connections {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let mut raw = Vec::new();
                let mut chunk = [0u8; 1024];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => raw.extend(chunk.iter().copied().take(n)),
                    }
                }
                log.lock()
                    .expect("log")
                    .push(String::from_utf8_lossy(&raw).into_owned());
                handler(&mut stream);
            }
        });
        Self {
            port,
            requests,
            handle: Some(handle),
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}{PATH}", self.port)
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("log").clone()
    }

    fn finish(mut self) -> Vec<String> {
        if let Some(handle) = self.handle.take() {
            handle.join().expect("server thread");
        }
        self.requests()
    }
}

fn limits(global_ms: u64) -> ClientLimits {
    ClientLimits {
        global: Duration::from_millis(global_ms),
        connect: Duration::from_millis(global_ms),
        resolve: Duration::from_millis(global_ms),
    }
}

fn fetch(
    server: &Loopback,
    global_ms: u64,
) -> Result<crate::update::transport::RawResponse, TransportError> {
    let (gate, permit) = on_gate();
    UreqTransport::for_loopback(server.url(), limits(global_ms)).fetch_latest(&permit, &gate)
}

fn reply(stream: &mut TcpStream, head: &str, body: &[u8]) {
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

#[test]
fn a_valid_answer_comes_back_whole() {
    let body = super::release_body("v0.18.0");
    let sent = body.clone();
    let server = Loopback::serve(1, move |s| {
        reply(
            s,
            &format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                sent.len()
            ),
            &sent,
        );
    });
    let response = fetch(&server, 3000).expect("response");
    assert_eq!((response.status, response.body), (200, body));
    server.finish();
}

#[test]
fn the_request_carries_exactly_the_request_line_host_user_agent_and_accept() {
    let server = Loopback::serve(1, |s| {
        reply(
            s,
            "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            b"",
        );
    });
    let port = server.port;
    fetch(&server, 3000).expect("response");
    let requests = server.finish();
    let text = requests.first().expect("one request");
    let mut lines = text.split("\r\n");
    assert_eq!(lines.next(), Some(format!("GET {PATH} HTTP/1.1").as_str()));
    let mut headers: Vec<(String, String)> = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    headers.sort();
    assert_eq!(
        headers,
        [
            (
                "accept".to_owned(),
                "application/vnd.github+json".to_owned()
            ),
            ("host".to_owned(), format!("127.0.0.1:{port}")),
            ("user-agent".to_owned(), USER_AGENT.to_owned()),
        ],
        "no cookie, authorization, referer, accept-encoding, version, or OS text"
    );
    assert!(
        !text
            .to_ascii_lowercase()
            .contains(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn response_cookies_are_not_kept_for_the_next_request() {
    let server = Loopback::serve(2, |s| {
        reply(
            s,
            "HTTP/1.1 404 Not Found\r\nset-cookie: a=b; Path=/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            b"",
        );
    });
    fetch(&server, 3000).expect("first");
    fetch(&server, 3000).expect("second");
    for request in server.finish() {
        assert!(!request.to_ascii_lowercase().contains("cookie"));
    }
}

#[test]
fn a_non_200_answer_returns_its_status_and_never_reads_its_body() {
    for (status_line, status) in [
        ("404 Not Found", 404),
        ("403 Forbidden", 403),
        ("503 Service Unavailable", 503),
    ] {
        let head = format!(
            "HTTP/1.1 {status_line}\r\ncontent-length: 2000000\r\nconnection: close\r\n\r\n"
        );
        let server = Loopback::serve(1, move |s| {
            reply(s, &head, &vec![b'x'; 200_000]);
        });
        let response = fetch(&server, 3000).expect("response");
        assert_eq!(
            (response.status, response.body.len()),
            (status, 0),
            "{status}"
        );
        server.finish();
    }
}

#[test]
fn a_redirect_is_returned_as_a_status_and_not_followed() {
    let server = Loopback::serve(1, |s| {
        reply(
            s,
            "HTTP/1.1 302 Found\r\nlocation: https://evil.example/x\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            b"",
        );
    });
    let response = fetch(&server, 3000).expect("response");
    assert_eq!((response.status, response.body.len()), (302, 0));
    assert_eq!(
        server.finish().len(),
        1,
        "exactly one request: the redirect was not followed"
    );
}

#[test]
fn the_body_cap_is_exact_and_enforced_while_reading() {
    // Exactly at the cap is accepted.
    let at_cap = vec![b'a'; MAX_BODY_BYTES];
    let sent = at_cap.clone();
    let server = Loopback::serve(1, move |s| {
        reply(
            s,
            &format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                sent.len()
            ),
            &sent,
        );
    });
    let response = fetch(&server, 5000).expect("at the cap");
    assert_eq!(response.body.len(), MAX_BODY_BYTES);
    server.finish();

    // One byte over, declared: refused before reading.
    let over = vec![b'a'; MAX_BODY_BYTES + 1];
    let server = Loopback::serve(1, move |s| {
        reply(
            s,
            &format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                over.len()
            ),
            &over,
        );
    });
    assert_eq!(
        fetch(&server, 5000),
        Err(TransportError::Failed(FailureClass::TooLarge))
    );
    server.finish();

    // Chunked, never declared, 1 MiB: refused while reading.
    let server = Loopback::serve(1, |s| {
        let _ = s.write_all(
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n",
        );
        let chunk = vec![b'a'; 4096];
        for _ in 0..256 {
            if s.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .is_err()
                || s.write_all(&chunk).is_err()
                || s.write_all(b"\r\n").is_err()
            {
                return;
            }
        }
        let _ = s.write_all(b"0\r\n\r\n");
    });
    assert_eq!(
        fetch(&server, 5000),
        Err(TransportError::Failed(FailureClass::TooLarge))
    );
    server.finish();

    // Close-delimited, no length at all, 1 MiB.
    let server = Loopback::serve(1, |s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n");
        let chunk = vec![b'a'; 4096];
        for _ in 0..256 {
            if s.write_all(&chunk).is_err() {
                return;
            }
        }
    });
    assert_eq!(
        fetch(&server, 5000),
        Err(TransportError::Failed(FailureClass::TooLarge))
    );
    server.finish();
}

#[test]
fn a_declared_oversize_body_is_refused_without_waiting_for_it() {
    // The server promises 10 MiB, sends only the headers, and then stalls. A
    // client that read the body would wait for the timeout; this one refuses
    // on the declared length.
    let started = Instant::now();
    let server = Loopback::serve(1, |s| {
        reply(
            s,
            "HTTP/1.1 200 OK\r\ncontent-length: 10485760\r\nconnection: close\r\n\r\n",
            b"",
        );
        thread::sleep(Duration::from_millis(4000));
    });
    assert_eq!(
        fetch(&server, 5000),
        Err(TransportError::Failed(FailureClass::TooLarge))
    );
    assert!(
        started.elapsed() < Duration::from_millis(3500),
        "refused before reading"
    );
    drop(server); // the stalled handler is left to finish on its own
}

#[test]
fn an_oversize_header_block_is_refused() {
    let server = Loopback::serve(1, |s| {
        let big = "a".repeat(40 * 1024);
        reply(
            s,
            &format!(
                "HTTP/1.1 200 OK\r\nx-big: {big}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            ),
            b"",
        );
    });
    assert_eq!(
        fetch(&server, 5000),
        Err(TransportError::Failed(FailureClass::TooLarge))
    );
    server.finish();
}

#[test]
fn a_silent_or_dribbling_server_ends_within_the_global_budget() {
    let started = Instant::now();
    let server = Loopback::serve(1, |_s| thread::sleep(Duration::from_millis(4000)));
    assert_eq!(
        fetch(&server, 300),
        Err(TransportError::Failed(FailureClass::Timeout))
    );
    assert!(
        started.elapsed() < Duration::from_millis(3500),
        "ended at the budget, not at the server"
    );
    drop(server); // the stalled handler is left to finish on its own

    let started = Instant::now();
    let server = Loopback::serve(1, |s| {
        for byte in b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nabcde" {
            if s.write_all(&[*byte]).is_err() {
                return;
            }
            let _ = s.flush();
            thread::sleep(Duration::from_millis(40));
        }
    });
    assert_eq!(
        fetch(&server, 400),
        Err(TransportError::Failed(FailureClass::Timeout))
    );
    assert!(started.elapsed() < Duration::from_millis(3500));
    drop(server); // the stalled handler is left to finish on its own
}

#[test]
fn a_connection_closed_mid_headers_or_refused_is_a_quiet_failure() {
    let server = Loopback::serve(1, |s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-le");
    });
    let result = fetch(&server, 3000);
    assert!(
        matches!(
            result,
            Err(TransportError::Failed(
                FailureClass::Offline | FailureClass::Malformed
            ))
        ),
        "{result:?}"
    );
    server.finish();

    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        listener.local_addr().expect("addr").port()
    };
    let (gate, permit) = on_gate();
    let transport =
        UreqTransport::for_loopback(format!("http://127.0.0.1:{port}{PATH}"), limits(8000));
    assert_eq!(
        transport.fetch_latest(&permit, &gate),
        Err(TransportError::Failed(FailureClass::Offline))
    );
}

#[test]
fn plain_http_is_refused_by_the_https_only_configuration_without_connecting() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let port = listener.local_addr().expect("addr").port();
    let (gate, permit) = on_gate();
    let transport =
        UreqTransport::for_loopback(format!("http://127.0.0.1:{port}{PATH}"), limits(2000))
            .require_https();
    let result = transport.fetch_latest(&permit, &gate);
    assert!(
        matches!(result, Err(TransportError::Failed(_))),
        "{result:?}"
    );
    thread::sleep(Duration::from_millis(100));
    assert!(listener.accept().is_err(), "no connection was attempted");
}

#[test]
fn an_http_proxy_sees_a_connect_for_the_api_host_and_the_resolver_is_asked_about_the_proxy_only() {
    let server = Loopback::serve(1, |s| {
        let _ = s.write_all(
            b"HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        );
    });
    let proxy = format!("http://127.0.0.1:{}", server.port);
    let transport = UreqTransport::production().with_proxy(proxy);
    let (gate, permit) = on_gate();
    let resolves = Arc::new(AtomicUsize::new(0));
    let hosts = Arc::new(Mutex::new(Vec::new()));
    let resolver = CountingResolver {
        calls: Arc::clone(&resolves),
        hosts: Arc::clone(&hosts),
        answer: format!("127.0.0.1:{}", server.port).parse().expect("addr"),
        revoke_during: None,
    };
    let result = transport.fetch_with(&permit, &gate, DefaultConnector::new(), resolver);
    assert!(
        matches!(result, Err(TransportError::Failed(_))),
        "{result:?}"
    );
    let requests = server.finish();
    assert_eq!(
        requests.first().and_then(|r| r.lines().next()),
        Some("CONNECT api.github.com:443 HTTP/1.1")
    );
    // Record what the local resolver was asked: with an HTTP proxy configured,
    // the host the proxy is told about is the API host.
    let asked = hosts.lock().expect("hosts").clone();
    assert_eq!(
        asked,
        ["127.0.0.1"],
        "only the proxy host is resolved locally"
    );
}

#[test]
fn the_default_resolver_and_connector_types_are_the_ones_the_gate_wraps() {
    // Compile-time proof that the production pairing is the one under test.
    fn assert_pair<C: Connector<(), Out = Box<dyn Transport>>, R: Resolver>(_: &C, _: &R) {}
    assert_pair(&DefaultConnector::new(), &DefaultResolver::default());
}
