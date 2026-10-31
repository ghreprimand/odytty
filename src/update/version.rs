// SPDX-License-Identifier: GPL-3.0-only
//! Strict release versions.
//!
//! Only plain `MAJOR.MINOR.PATCH` releases are ever offered. Everything that
//! reaches this parser is untrusted (a release tag from the network, or a value
//! read back from the state file), so the grammar is deliberately narrow and
//! every function is total: no panics, no indexing, no unchecked arithmetic.

use std::fmt;

/// Prefix of the one release page address that is ever offered or opened.
pub(crate) const RELEASE_TAG_URL_PREFIX: &str =
    "https://github.com/ghreprimand/odytty/releases/tag/";

/// Longest release tag considered at all, in bytes (`v9999.9999.9999` is 15).
pub(crate) const MAX_TAG_BYTES: usize = 24;

/// A stable release version. Ordering is the tuple order of its components.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Version {
    major: u16,
    minor: u16,
    patch: u16,
}

/// Why a string is not a stable release version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VersionError {
    /// Longer than [`MAX_TAG_BYTES`].
    TooLong,
    /// A valid version followed by a `-` or `+` suffix (a prerelease or build
    /// tag). Never offered.
    NotStable,
    /// Any other shape.
    Unrecognized,
}

impl Version {
    #[cfg(test)]
    pub(crate) const fn new(major: u16, minor: u16, patch: u16) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Parse a release tag: a mandatory `v`, then `D+.D+.D+`.
    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(crate) fn parse_tag(tag: &str) -> Result<Self, VersionError> {
        if tag.len() > MAX_TAG_BYTES {
            return Err(VersionError::TooLong);
        }
        let Some(rest) = tag.strip_prefix('v') else {
            return Err(VersionError::Unrecognized);
        };
        Self::parse_with_suffix_check(rest)
    }

    /// Parse a bare version (no `v`), as stored in the state file and in
    /// `CARGO_PKG_VERSION`.
    pub(crate) fn parse_plain(text: &str) -> Result<Self, VersionError> {
        if text.len() > MAX_TAG_BYTES {
            return Err(VersionError::TooLong);
        }
        Self::parse_with_suffix_check(text)
    }

    /// The running build's version. `None` only if the package version is not a
    /// plain release (a development suffix), in which case nothing is offered.
    pub(crate) fn running() -> Option<Self> {
        Self::parse_plain(env!("CARGO_PKG_VERSION")).ok()
    }

    fn parse_with_suffix_check(text: &str) -> Result<Self, VersionError> {
        match text.split_once(['-', '+']) {
            Some((core, _suffix)) => {
                Self::parse_triple(core)?;
                Err(VersionError::NotStable)
            }
            None => Self::parse_triple(text),
        }
    }

    fn parse_triple(text: &str) -> Result<Self, VersionError> {
        let mut parts = text.split('.');
        let (Some(major), Some(minor), Some(patch), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(VersionError::Unrecognized);
        };
        Ok(Self {
            major: parse_component(major)?,
            minor: parse_component(minor)?,
            patch: parse_component(patch)?,
        })
    }

    /// The release page address, built locally from the integers. The only
    /// address that is ever offered; server text is never opened.
    pub(crate) fn release_url(self) -> String {
        format!("{RELEASE_TAG_URL_PREFIX}{}", self.tag())
    }

    /// The tag text, built locally from the integers (`v0.18.0`).
    pub(crate) fn tag(self) -> String {
        format!("v{self}")
    }
}

/// One to four ASCII digits, no leading zero except for `0` itself.
fn parse_component(text: &str) -> Result<u16, VersionError> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > 4 || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(VersionError::Unrecognized);
    }
    if bytes.len() > 1 && bytes.first() == Some(&b'0') {
        return Err(VersionError::Unrecognized);
    }
    text.parse::<u16>().map_err(|_| VersionError::Unrecognized)
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}
