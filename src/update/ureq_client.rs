// SPDX-License-Identifier: GPL-3.0-only
//! The production transport: a blocking `ureq` client with rustls.
//!
//! This is the only file that names `ureq`. A fresh agent is built for every
//! attempt, so no connection or cookie state outlives one request, and the
//! agent is wrapped so that [`StartGate::begin`] runs immediately before name
//! resolution (the first observable egress) and again before the connection is
//! made. A revoke that lands in either window leaves the network untouched.
//!
//! The wrappers use ureq's `unversioned` module (`Agent::with_parts`,
//! `Resolver`, `Connector`), which carries no stability promise. That is why
//! the crate is pinned with an exact `=` requirement and why the counting-double
//! tests below prove the ordering. There is no weaker fallback: if a future
//! ureq moves these hooks, the update client does not ship on that version
//! until the boundary is re-established and re-verified.
//!
//! Proxy handling is ureq's default (environment only). Certificate roots are
//! the bundled webpki roots on every platform. Redirects are off, only HTTPS is
//! accepted, and the request carries only the request line, `Host`,
//! `User-Agent` and `Accept`.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ureq::Agent;
use ureq::Error;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};

use super::gate::{NetworkPermit, StartGate};
use super::outcome::FailureClass;
use super::release::LATEST_RELEASE_URL;
use super::transport::{
    MAX_BODY_BYTES, MAX_HEADER_BYTES, RawResponse, ReleaseTransport, TransportError,
};

/// The fixed User-Agent. It names the tool and nothing else: no version, no
/// operating system.
pub(crate) const USER_AGENT: &str = "OdyTTY-update-check";
const ACCEPT: &str = "application/vnd.github+json";

/// Time bounds for one attempt.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClientLimits {
    pub(crate) global: Duration,
    pub(crate) connect: Duration,
    pub(crate) resolve: Duration,
}

impl ClientLimits {
    /// Five seconds overall, two to resolve, two to connect.
    pub(crate) const PRODUCTION: Self = Self {
        global: Duration::from_secs(5),
        connect: Duration::from_secs(2),
        resolve: Duration::from_secs(2),
    };
}

/// A resolver that asks the gate before resolving anything.
#[derive(Debug)]
pub(crate) struct GatedResolver<R> {
    inner: R,
    gate: Arc<StartGate>,
    permit: NetworkPermit,
    denied: Arc<AtomicBool>,
}

impl<R: Resolver> Resolver for GatedResolver<R> {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        if self.gate.begin(&self.permit).is_err() {
            self.denied.store(true, Ordering::SeqCst);
            return Err(denied_error());
        }
        self.inner.resolve(uri, config, timeout)
    }
}

/// A connector that asks the gate again immediately before connecting.
#[derive(Debug)]
pub(crate) struct GatedConnector<C> {
    inner: C,
    gate: Arc<StartGate>,
    permit: NetworkPermit,
    denied: Arc<AtomicBool>,
}

impl<C> Connector<()> for GatedConnector<C>
where
    C: Connector<(), Out = Box<dyn Transport>>,
{
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, Error> {
        if self.gate.begin(&self.permit).is_err() {
            self.denied.store(true, Ordering::SeqCst);
            return Err(denied_error());
        }
        self.inner.connect(details, chained)
    }
}

fn denied_error() -> Error {
    Error::Io(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "update check no longer authorized",
    ))
}

/// The production [`ReleaseTransport`].
#[derive(Debug)]
pub(crate) struct UreqTransport {
    url: String,
    limits: ClientLimits,
    https_only: bool,
    /// Test builds talking to 127.0.0.1 ignore the environment's proxy
    /// settings, so a developer's or CI runner's proxy cannot capture them.
    #[cfg(test)]
    loopback: bool,
    #[cfg(test)]
    proxy: Option<String>,
}

impl UreqTransport {
    /// The real endpoint, HTTPS only.
    pub(crate) fn production() -> Self {
        Self {
            url: LATEST_RELEASE_URL.to_owned(),
            limits: ClientLimits::PRODUCTION,
            https_only: true,
            #[cfg(test)]
            loopback: false,
            #[cfg(test)]
            proxy: None,
        }
    }

    /// A loopback server over plain HTTP. Test builds only: no production code
    /// path can point the client elsewhere or allow plain HTTP.
    #[cfg(test)]
    pub(crate) fn for_loopback(url: String, limits: ClientLimits) -> Self {
        Self {
            url,
            limits,
            https_only: false,
            loopback: true,
            proxy: None,
        }
    }

    /// Refuse plain HTTP even on the loopback test constructor.
    #[cfg(test)]
    pub(crate) fn require_https(mut self) -> Self {
        self.https_only = true;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_proxy(mut self, proxy: String) -> Self {
        self.proxy = Some(proxy);
        self
    }

    /// The production-equivalent agent configuration, with the endpoint-specific
    /// parts parameterized for tests.
    pub(crate) fn config(&self) -> Config {
        let builder = Agent::config_builder()
            .https_only(self.https_only)
            .max_redirects(0)
            .http_status_as_error(false)
            .max_response_header_size(MAX_HEADER_BYTES)
            .timeout_global(Some(self.limits.global))
            .timeout_connect(Some(self.limits.connect))
            .timeout_resolve(Some(self.limits.resolve))
            .user_agent(USER_AGENT)
            .accept(ACCEPT);
        #[cfg(test)]
        let builder = match &self.proxy {
            Some(proxy) => match ureq::Proxy::new(proxy) {
                Ok(proxy) => builder.proxy(Some(proxy)),
                Err(_) => builder,
            },
            None if self.loopback => builder.proxy(None),
            None => builder,
        };
        builder.build()
    }

    /// Fetch through the given connector and resolver, each wrapped by the
    /// gate. Production passes ureq's defaults; tests pass counting doubles.
    pub(crate) fn fetch_with<C, R>(
        &self,
        permit: &NetworkPermit,
        gate: &Arc<StartGate>,
        connector: C,
        resolver: R,
    ) -> Result<RawResponse, TransportError>
    where
        C: Connector<(), Out = Box<dyn Transport>>,
        R: Resolver,
    {
        let denied = Arc::new(AtomicBool::new(false));
        let agent = Agent::with_parts(
            self.config(),
            GatedConnector {
                inner: connector,
                gate: Arc::clone(gate),
                permit: *permit,
                denied: Arc::clone(&denied),
            },
            GatedResolver {
                inner: resolver,
                gate: Arc::clone(gate),
                permit: *permit,
                denied: Arc::clone(&denied),
            },
        );
        let result = self.run(&agent);
        if denied.load(Ordering::SeqCst) {
            return Err(TransportError::Denied);
        }
        result
    }

    fn run(&self, agent: &Agent) -> Result<RawResponse, TransportError> {
        let mut response = agent.get(self.url.as_str()).call().map_err(classify)?;
        let status = response.status().as_u16();
        if status != 200 {
            // Never read the body of a non-200 answer.
            return Ok(RawResponse {
                status,
                body: Vec::new(),
            });
        }
        let declared = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|text| text.trim().parse::<u64>().ok());
        if declared.is_some_and(|length| length > MAX_BODY_BYTES as u64) {
            return Err(TransportError::Failed(FailureClass::TooLarge));
        }
        // ureq's limit reader errors on the read that follows the limit-th
        // byte, even when the body ends there, so a limit of N accepts at most
        // N - 1 bytes. Read one byte past the cap and check the length, which
        // makes the cap exact: MAX_BODY_BYTES is accepted, one more is not.
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY_BYTES as u64 + 1)
            .read_to_vec()
            .map_err(classify)?;
        if body.len() > MAX_BODY_BYTES {
            return Err(TransportError::Failed(FailureClass::TooLarge));
        }
        Ok(RawResponse { status, body })
    }
}

impl ReleaseTransport for UreqTransport {
    fn fetch_latest(
        &self,
        permit: &NetworkPermit,
        gate: &Arc<StartGate>,
    ) -> Result<RawResponse, TransportError> {
        self.fetch_with(
            permit,
            gate,
            DefaultConnector::new(),
            DefaultResolver::default(),
        )
    }
}

/// Map a client error to a failure class. Never includes error text.
fn classify(error: Error) -> TransportError {
    let class = match error {
        Error::Timeout(_) | Error::BodyStalled => FailureClass::Timeout,
        Error::Tls(_) | Error::Rustls(_) | Error::Pem(_) | Error::TlsRequired => {
            FailureClass::TlsFailure
        }
        Error::BodyExceedsLimit(_) | Error::LargeResponseHeader(..) => FailureClass::TooLarge,
        Error::TooManyRedirects | Error::RedirectFailed => FailureClass::Redirected,
        Error::StatusCode(_) => FailureClass::UnexpectedStatus,
        Error::Http(_) | Error::BadUri(_) | Error::Protocol(_) | Error::RequireHttpsOnly(_) => {
            FailureClass::Malformed
        }
        _ => FailureClass::Offline,
    };
    TransportError::Failed(class)
}
