// SPDX-License-Identifier: GPL-3.0-only
//! The running window's effective font, published for tools inside a pane.
//!
//! A local pane answers the OdyTTY font query from its own terminal model, which
//! this module keeps in step with the renderer's loaded primary face and live
//! logical size (settings, profile, environment and zoom included). A pane
//! attached to a detached session host instead sends the same report, with this
//! window's focus, to a host that advertised the extension; the host picks one
//! authoritative view. Nothing is sent to a host that did not advertise it, and
//! no report is published when the renderer has no trustworthy face name: a
//! local pane then answers unsupported, and an attached view withdraws the
//! report it gave before.

use super::*;
use crate::native::session::SessionSource;

/// What one session was last told: the report (family and size in thousandths
/// of a pixel) and the window focus it was sent with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SentFontReport {
    report: Option<(String, u32)>,
    focused: bool,
}

impl App {
    /// The renderer's current report, or `None` without a live face name.
    fn current_font_report(&self) -> Option<(String, u32)> {
        let (family, size_px) = self.gpu.as_ref()?.font_report()?;
        let millipx = (f64::from(size_px) * 1000.0).round();
        (millipx >= 0.0 && millipx <= f64::from(u32::MAX)).then_some((family, millipx as u32))
    }

    /// Bring every session's font report up to date. Cheap when nothing
    /// changed: one comparison per session. A transient send failure leaves
    /// the session unrecorded so the next call retries it.
    pub(super) fn sync_font_report(&mut self) {
        let report = self.current_font_report();
        self.sync_font_report_with(report);
    }

    /// [`Self::sync_font_report`] for an explicit renderer report. Tests drive
    /// this directly, because a headless window has no loaded face.
    pub(in crate::native) fn sync_font_report_with(&mut self, report: Option<(String, u32)>) {
        let focused = self.focused;
        let live: std::collections::HashSet<SessionToken> =
            self.sessions.sessions.keys().copied().collect();
        self.font_report_sent
            .retain(|token, _| live.contains(token));
        let wanted = SentFontReport { report, focused };
        for (token, session) in &self.sessions.sessions {
            if self.font_report_sent.get(token) == Some(&wanted) {
                continue;
            }
            match &session.source {
                #[cfg(unix)]
                SessionSource::Attached { client } => {
                    let Ok(mut client) = client.lock() else {
                        continue;
                    };
                    if !client.supports_font_report() {
                        // Legacy host: unsupported, and nothing to retry.
                        self.font_report_sent.insert(*token, wanted.clone());
                        continue;
                    }
                    // A view that loses its face withdraws its last report,
                    // so the host stops answering from it and falls back to
                    // another reporting view or to unsupported.
                    let sent = match wanted.report.as_ref() {
                        Some((family, millipx)) => {
                            client.send_font_report(focused, family, *millipx as f32 / 1000.0)
                        }
                        // Nothing was reported before: nothing to withdraw.
                        None if self
                            .font_report_sent
                            .get(token)
                            .is_none_or(|sent| sent.report.is_none()) =>
                        {
                            Ok(())
                        }
                        None => client.send_font_withdraw(),
                    };
                    if sent.is_ok() {
                        self.font_report_sent.insert(*token, wanted.clone());
                    }
                }
                SessionSource::Local { .. } => {
                    set_terminal_report(&session.terminal, wanted.report.as_ref());
                    self.font_report_sent.insert(*token, wanted.clone());
                }
                #[cfg(test)]
                SessionSource::Headless { .. } => {
                    set_terminal_report(&session.terminal, wanted.report.as_ref());
                    self.font_report_sent.insert(*token, wanted.clone());
                }
            }
        }
    }
}

fn set_terminal_report(
    terminal: &std::sync::Mutex<crate::core::Terminal>,
    report: Option<&(String, u32)>,
) {
    let mut terminal = terminal.lock().unwrap_or_else(|e| e.into_inner());
    match report {
        Some((family, millipx)) => terminal.set_font_report(family, *millipx as f32 / 1000.0),
        None => terminal.clear_font_report(),
    }
}
