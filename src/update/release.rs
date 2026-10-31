// SPDX-License-Identifier: GPL-3.0-only
//! Release metadata: typed JSON, strict validation, local URL construction.
//!
//! The response is untrusted. It is deserialized into a fixed record (no
//! hand-written parser), unknown fields are ignored, duplicate or mistyped
//! fields are rejected, and what the user sees is built locally from the parsed
//! integers: server text is never displayed and never opened.

use serde::Deserialize;

use super::outcome::{FailureClass, ReleaseOutcome};
use super::version::{Version, VersionError};

/// Where the latest-release metadata is read. A compile-time constant: no
/// environment variable, config key, or flag changes it.
pub(crate) const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/ghreprimand/odytty/releases/latest";
/// Longest `html_url` considered, in bytes.
pub(crate) const MAX_URL_BYTES: usize = 128;

#[derive(Debug, Deserialize)]
struct ReleaseRecord {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    html_url: String,
}

/// Interpret an HTTP status and (for 200) body.
pub(crate) fn evaluate_response(status: u16, body: &[u8]) -> Result<ReleaseOutcome, FailureClass> {
    match status {
        200 => evaluate_body(body),
        403 | 429 => Err(FailureClass::RateLimited),
        300..=399 => Err(FailureClass::Redirected),
        404 => Err(FailureClass::NoRelease),
        _ => Err(FailureClass::UnexpectedStatus),
    }
}

/// Validate a 200 body.
pub(crate) fn evaluate_body(body: &[u8]) -> Result<ReleaseOutcome, FailureClass> {
    let record: ReleaseRecord =
        serde_json::from_slice(body).map_err(|_| FailureClass::Malformed)?;
    if record.draft || record.prerelease {
        return Ok(ReleaseOutcome::NotOffered);
    }
    let version = Version::parse_tag(&record.tag_name).map_err(|error| match error {
        VersionError::NotStable => FailureClass::NotStable,
        VersionError::TooLong | VersionError::Unrecognized => FailureClass::Malformed,
    })?;
    if record.html_url.len() > MAX_URL_BYTES || record.html_url != version.release_url() {
        return Err(FailureClass::UrlMismatch);
    }
    Ok(ReleaseOutcome::Stable(version))
}
