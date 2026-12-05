// SPDX-License-Identifier: GPL-3.0-only
//! Validation and literal display for terminal-originated local file targets.

/// Cap both the captured destination and its escaped display text.
const MAX_TARGET_BYTES: usize = 4096;
const MAX_DISPLAY_BYTES: usize = 16384;

/// A local destination that can be shown and later passed to the default opener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LocalTarget {
    pub(super) absolute: String,
    pub(super) display: String,
}

/// A terminal-originated URI may open directly, require a confirmation, or be refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UriAction {
    Direct(String),
    Confirm(LocalTarget),
    Reject,
}

pub(super) fn classify_uri(
    os: super::platform_opener::OpenerOs,
    uri: &str,
    local_cwd: Option<&str>,
) -> UriAction {
    if !crate::core::uri_has_openable_scheme(uri) {
        return UriAction::Reject;
    }
    let is_file = uri
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("file"));
    if os != super::platform_opener::OpenerOs::Macos || !is_file {
        return UriAction::Direct(uri.to_owned());
    }
    file_uri_target(uri, local_cwd).map_or(UriAction::Reject, UriAction::Confirm)
}

/// Decode a local file URI without guessing at malformed or ambiguous syntax.
/// Relative targets need an explicitly supplied local terminal cwd.
pub(super) fn file_uri_target(uri: &str, local_cwd: Option<&str>) -> Option<LocalTarget> {
    if uri.len() > MAX_TARGET_BYTES {
        return None;
    }
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") || rest.contains(['?', '#', '\\']) {
        return None;
    }
    let path = if let Some(authority_and_path) = rest.strip_prefix("//") {
        let slash = authority_and_path.find('/')?;
        let authority = &authority_and_path[..slash];
        if !(authority.is_empty() || authority.eq_ignore_ascii_case("localhost")) {
            return None;
        }
        &authority_and_path[slash..]
    } else {
        rest
    };
    let mut bytes = Vec::with_capacity(path.len());
    let raw = path.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hi = (*raw.get(i + 1)? as char).to_digit(16)?;
            let lo = (*raw.get(i + 2)? as char).to_digit(16)?;
            let decoded = ((hi << 4) | lo) as u8;
            if decoded == 0 || decoded == b'/' || decoded == b'\\' {
                return None;
            }
            bytes.push(decoded);
            i += 3;
        } else {
            if raw[i] == 0 {
                return None;
            }
            bytes.push(raw[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(bytes).ok()?;
    if decoded.is_empty() || decoded.starts_with("//") {
        return None;
    }
    // These are macOS destinations even when this policy is tested on Windows.
    // Interpret absolute paths as POSIX paths, independently of the host OS.
    let effective = if decoded.starts_with('/') {
        decoded
    } else {
        let cwd = local_cwd.filter(|cwd| {
            cwd.len() <= MAX_TARGET_BYTES && cwd.starts_with('/') && !cwd.starts_with("//")
        })?;
        format!("{}/{}", cwd.trim_end_matches('/'), decoded)
    };
    absolute_target(&effective)
}

/// Capture an already resolved absolute path without following symlinks.
pub(super) fn absolute_target(path: &str) -> Option<LocalTarget> {
    if path.len() > MAX_TARGET_BYTES
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.contains('\0')
    {
        return None;
    }
    let mut display = String::new();
    for ch in path.chars() {
        match ch {
            '\\' => display.push_str("\\\\"),
            ' ' => display.push_str("\\x20"),
            '!'..='~' => display.push(ch),
            _ => display.push_str(&format!("\\u{{{:X}}}", ch as u32)),
        }
        if display.len() > MAX_DISPLAY_BYTES {
            return None;
        }
    }
    Some(LocalTarget {
        absolute: path.to_owned(),
        display,
    })
}

impl super::App {
    pub(super) fn terminal_opener_os(&self) -> super::platform_opener::OpenerOs {
        #[cfg(test)]
        if let Some(os) = self.test_opener_os {
            return os;
        }
        super::platform_opener::OpenerOs::host()
    }

    fn present_file_confirmation(&mut self, target: LocalTarget) {
        self.reset_pointer_state_for_overlay();
        self.overlay
            .open_confirm_file(target.absolute, target.display);
        self.request_selection_redraw();
    }

    /// Dispatch a terminal-originated URI through the shared policy.
    pub(super) fn open_terminal_uri(&mut self, uri: &str) -> bool {
        if self.overlay.is_confirm_file() {
            self.overlay.close();
        }
        let os = self.terminal_opener_os();
        let needs_cwd = os == super::platform_opener::OpenerOs::Macos
            && uri.split_once(':').is_some_and(|(scheme, path)| {
                scheme.eq_ignore_ascii_case("file") && !path.starts_with('/')
            });
        let cwd = if needs_cwd {
            self.verified_local_cwd()
        } else {
            None
        };
        match classify_uri(os, uri, cwd.as_deref()) {
            UriAction::Reject => false,
            UriAction::Direct(uri) => {
                let argv =
                    super::platform_opener::open_default_argv(self.terminal_opener_os(), &uri);
                self.spawn_open_or_notice(&argv);
                true
            }
            UriAction::Confirm(target) => {
                self.present_file_confirmation(target);
                true
            }
        }
    }

    /// The pane's OSC 7 working directory, but only when it can be trusted as
    /// a local path: the session is not remote, reconnecting, uploading, or
    /// attached, and its foreground is an idle, positively identified local
    /// launch shell. Unknown and foreground jobs fail closed.
    fn verified_local_cwd(&self) -> Option<String> {
        let session = self.sessions.active();
        let remote = session.remote_destination.is_some()
            || session.reconnect.is_some()
            || session.upload.is_some()
            || session.attached_session_id.is_some();
        // A plain SSH command need not have an integrated remote marker.
        let trusted_local = !remote && self.file_drop_shell().is_ok();
        #[cfg(test)]
        let trusted_local = self
            .test_local_cwd_trusted
            .map_or(trusted_local, |v| !remote && v);
        if !trusted_local {
            return None;
        }
        crate::native::lock_recover(&self.terminal)
            .current_working_directory()
            .map(str::to_owned)
    }

    /// Apply the same policy to the resolved-path default opener. On macOS a
    /// path detected relative to the terminal-reported working directory opens
    /// only when that directory is still the verified local one, as for a
    /// relative file URI; an explicit editor or app choice is unchanged.
    pub(super) fn open_terminal_path(&mut self, resolved: &crate::paths::Resolved) -> bool {
        if self.overlay.is_confirm_file() {
            self.overlay.close();
        }
        let argv = self.path_open_argv_for(resolved);
        if self.terminal_opener_os() == super::platform_opener::OpenerOs::Macos
            && argv.len() == 2
            && argv.first().is_some_and(|program| program == "open")
            && argv.get(1) == Some(&resolved.abs)
        {
            if let Some(base) = resolved.cwd_base.as_deref()
                && self.verified_local_cwd().as_deref() != Some(base)
            {
                return false;
            }
            if let Some(target) = absolute_target(&resolved.abs) {
                self.present_file_confirmation(target);
            }
            return true;
        }
        self.spawn_open_or_notice(&argv);
        true
    }
}

#[cfg(test)]
impl super::App {
    pub(in crate::native) fn set_opener_os_for_test(
        &mut self,
        os: super::platform_opener::OpenerOs,
    ) {
        self.test_opener_os = Some(os);
    }
    pub(in crate::native) fn file_confirmation_cell_for_test(
        &self,
        col: usize,
    ) -> crate::selection::CellPoint {
        let rect =
            crate::native::overlay::overlay_rect(&self.overlay, self.grid.columns, self.grid.rows)
                .expect("confirmation geometry");
        crate::selection::CellPoint {
            row: rect.body_top + 2,
            column: rect.body_left + col,
        }
    }
    pub(in crate::native) fn set_local_cwd_trusted_for_test(&mut self, trusted: bool) {
        self.test_local_cwd_trusted = Some(trusted);
    }
    pub(in crate::native) fn mark_remote_session_for_test(&mut self) {
        self.sessions.active_mut().remote_destination = Some("remote.example.invalid".to_owned());
    }
    #[cfg(target_os = "macos")]
    pub(in crate::native) fn enable_native_fake_opener_for_test(&mut self) {
        self.test_opened_argv = Some(Vec::new());
    }
    pub(in crate::native) fn enable_fake_macos_opener_for_test(&mut self) {
        self.test_opener_os = Some(super::platform_opener::OpenerOs::Macos);
        self.test_opened_argv = Some(Vec::new());
    }
    pub(in crate::native) fn fake_opened_for_test(&self) -> &[Vec<String>] {
        self.test_opened_argv.as_deref().unwrap_or_default()
    }
    pub(in crate::native) fn open_terminal_uri_for_test(&mut self, uri: &str) -> bool {
        self.open_terminal_uri(uri)
    }
    pub(in crate::native) fn open_terminal_path_for_test(
        &mut self,
        path: &crate::paths::Resolved,
    ) -> bool {
        self.open_terminal_path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injected_platform_distinguishes_macos_file_actions() {
        use super::super::platform_opener::OpenerOs;
        let uri = "file:///tmp/action";
        assert!(matches!(
            classify_uri(OpenerOs::Macos, uri, None),
            UriAction::Confirm(_)
        ));
        assert!(matches!(
            classify_uri(OpenerOs::Linux, uri, None),
            UriAction::Direct(_)
        ));
        assert!(matches!(
            classify_uri(OpenerOs::Windows, uri, None),
            UriAction::Direct(_)
        ));
        assert!(matches!(
            classify_uri(OpenerOs::Macos, "https://example.com/", None),
            UriAction::Direct(_)
        ));
        assert!(matches!(
            classify_uri(OpenerOs::Macos, "mailto:one@example.com", None),
            UriAction::Direct(_)
        ));
        assert_eq!(
            classify_uri(OpenerOs::Macos, "custom:target", None),
            UriAction::Reject
        );
    }

    #[test]
    fn local_uri_decodes_and_anchors_without_following_symlinks() {
        let a = file_uri_target("file://localhost/tmp/link%20name", None).unwrap();
        assert_eq!(a.absolute, "/tmp/link name");
        assert_eq!(a.display, "/tmp/link\\x20name");
        assert_eq!(
            file_uri_target("file:sub/file", Some("/work"))
                .unwrap()
                .absolute,
            "/work/sub/file"
        );
        assert_eq!(absolute_target("/tmp/link").unwrap().absolute, "/tmp/link");
    }

    #[test]
    fn ambiguous_or_unanchored_targets_fail_closed() {
        for uri in [
            "file://other/tmp/a",
            "file:////server/a",
            "file:///tmp/%",
            "file:///tmp/%00",
            "file:///tmp/%2fetc",
            "file:///tmp/a?b",
            "file:///tmp/a#b",
            "file:///tmp/\\x",
            "file://localhost",
        ] {
            assert!(file_uri_target(uri, Some("/work")).is_none(), "{uri:?}");
        }
        assert!(file_uri_target("file:relative", None).is_none());
        assert!(file_uri_target("file:relative", Some("relative-cwd")).is_none());
        assert!(file_uri_target("file:relative", Some("//remote/share")).is_none());
    }

    #[test]
    fn preview_exposes_control_format_and_non_ascii_literally() {
        let target = absolute_target("/tmp/line\n\u{202e}é\\name").unwrap();
        assert_eq!(target.display, "/tmp/line\\u{A}\\u{202E}\\u{E9}\\\\name");
        assert_eq!(target.absolute, "/tmp/line\n\u{202e}é\\name");
    }
}
