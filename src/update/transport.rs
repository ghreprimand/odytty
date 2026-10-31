// SPDX-License-Identifier: GPL-3.0-only
//! The network seam. Tests inject a scripted transport; production uses the
//! `ureq` client in `ureq_client`.

use std::sync::Arc;

use super::gate::{NetworkPermit, StartGate};
use super::outcome::FailureClass;

/// Largest response body accepted, in bytes. The transport enforces it while
/// reading; the live latest-release metadata is about half of this.
#[cfg_attr(not(feature = "update-check"), allow(dead_code))]
pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;
/// Largest response header block accepted, in bytes.
#[cfg_attr(not(feature = "update-check"), allow(dead_code))]
pub(crate) const MAX_HEADER_BYTES: usize = 32 * 1024;

/// A response, already bounded. The body is empty for any non-200 status (it is
/// never read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawResponse {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

/// Why a fetch produced no response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransportError {
    /// The start gate refused: the permit was revoked before the network was
    /// touched. Not a failure; nothing is counted.
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    Denied,
    /// A reached-or-tried failure, classified.
    Failed(FailureClass),
}

/// Fetch the latest-release metadata.
///
/// An implementation that touches the network must call
/// [`StartGate::begin`] with the permit immediately before name resolution and
/// again before the connection; the production client does it inside gated
/// resolver and connector wrappers.
pub(crate) trait ReleaseTransport: Send + Sync + 'static {
    fn fetch_latest(
        &self,
        permit: &NetworkPermit,
        gate: &Arc<StartGate>,
    ) -> Result<RawResponse, TransportError>;
}
