// SPDX-License-Identifier: GPL-3.0-only
//! Optional, consent-based update notifications.
//!
//! Automatic checks are off by default on every platform and for every existing
//! config. Nothing in this module contacts the network until the user turns
//! checks on or presses Check for updates, and then only to read the public
//! latest-release metadata (`release::LATEST_RELEASE_URL`). No update is ever
//! downloaded or installed.
//!
//! - [`version`]: strict stable versions.
//! - [`outcome`]: triggers, failure classes, denials.
//! - [`gate`]: the in-process start boundary, ordered against revocation.
//! - [`state`]: the bounded state file and its cross-process lock.
//! - [`policy`]: pure scheduling and accounting.
//! - [`schedule`]: the durable eligibility-and-reservation transaction.
//! - [`transport`]: the network seam.
//! - `release`, `ureq_client`: typed validation and the blocking HTTPS client,
//!   compiled with the `update-check` feature (the only place `ureq` and
//!   `serde_json` are named).
//! - [`service`]: one check from trigger to recorded result, the retained
//!   completions, and the revocation guarantees.
//! - [`runtime`]: the two process-wide values the shell installs (the wake
//!   function and the primary flag).
//! - [`prior_use`]: the snapshot taken first in `main` that decides whether the
//!   first-launch card may ever appear.
//! - [`consent`]: the first-launch card's words, layout, and eligibility.
//! - [`channel`]: how this copy appears to have been installed, for the hint.
//! - [`view`]: the status text, Settings view, and banner layout every surface
//!   shares.
//!
//! The native shell (`native::app::update_ui`) consumes
//! [`service::UpdateService`]; the first-launch card, the Settings rows, the
//! availability banner, the command palette entries and the About button are
//! all views of the same service.
//!
//! Windows, macOS, and Linux share this code. Proxy handling is the client's
//! default (environment only) and certificate roots are the bundled webpki
//! roots on every platform. State lives in the per-user state directory
//! (`%LOCALAPPDATA%\odytty`, `~/Library/Logs/odytty`, or
//! `$XDG_STATE_HOME/odytty`).

pub(crate) mod channel;
pub(crate) mod consent;
pub(crate) mod gate;
pub(crate) mod outcome;
pub(crate) mod policy;
pub(crate) mod prior_use;
#[cfg(feature = "update-check")]
pub(crate) mod release;
pub(crate) mod runtime;
pub(crate) mod schedule;
pub(crate) mod service;
pub(crate) mod state;
pub(crate) mod transport;
#[cfg(feature = "update-check")]
pub(crate) mod ureq_client;
pub(crate) mod version;
pub(crate) mod view;

#[cfg(test)]
mod tests;
