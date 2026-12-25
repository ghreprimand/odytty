// SPDX-License-Identifier: GPL-3.0-only
//! Structural pins for the one place OdyTTY can reach the network.
//!
//! These read the source tree as text. They keep the optional update check
//! contained: the HTTP and JSON crates are named in one directory, no other
//! code opens sockets, the service is constructed only by the native shell,
//! the user-initiated token has a short list of makers, and the update code
//! has no panicking construct on untrusted data (the process aborts on any
//! panic, so a panic there would end every local terminal).

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn source_files() -> Vec<(String, String)> {
    let mut paths = Vec::new();
    rust_files(&root().join("src"), &mut paths);
    paths
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).expect("read source");
            let rel = path
                .strip_prefix(root())
                .expect("relative")
                .to_string_lossy()
                .replace('\\', "/");
            (rel, text)
        })
        .collect()
}

/// Return the end of a Rust string or character literal beginning at `at`.
/// A lifetime such as `'a` is not a character literal.
fn literal_end(text: &str, at: usize) -> Option<(usize, bool)> {
    let tail = &text[at..];
    if let Some(raw) = tail.strip_prefix('r') {
        let hashes = raw.bytes().take_while(|&b| b == b'#').count();
        if raw.as_bytes().get(hashes) == Some(&b'"') {
            let start = at + 2 + hashes;
            let ending = format!("\"{}", "#".repeat(hashes));
            let ending = ending.as_str();
            let end = text[start..].find(ending).expect("closed raw string") + start + ending.len();
            return Some((end, true));
        }
    }
    if let Some(quoted) = tail.strip_prefix('"') {
        let mut escaped = false;
        for (offset, ch) in quoted.char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return Some((at + 1 + offset + 1, true));
            }
        }
        panic!("unclosed string");
    }
    if let Some(inner) = tail.strip_prefix('\'') {
        let mut chars = inner.char_indices();
        let (_, first) = chars.next()?;
        if first == '\\' {
            let (_, escaped) = chars.next()?;
            match escaped {
                'u' => {
                    if chars.next()?.1 != '{' {
                        return None;
                    }
                    loop {
                        if chars.next()?.1 == '}' {
                            break;
                        }
                    }
                }
                'x' => {
                    let _ = chars.next()?;
                    let _ = chars.next()?;
                }
                _ => {}
            }
        }
        if let Some((offset, '\'')) = chars.next() {
            return Some((at + 1 + offset + 1, false));
        }
    }
    None
}

/// Remove nested comments, and optionally string contents, while recognizing
/// raw strings and character literals so source text cannot hide later code.
fn strip(text: &str, strings: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let tail = &text[at..];
        if tail.starts_with("//") {
            at += tail.find('\n').unwrap_or(tail.len());
            out.push(' ');
        } else if tail.starts_with("/*") {
            let mut depth = 1usize;
            at += 2;
            while depth > 0 {
                let rest = &text[at..];
                assert!(!rest.is_empty(), "unclosed block comment");
                if rest.starts_with("/*") {
                    depth += 1;
                    at += 2;
                } else if rest.starts_with("*/") {
                    depth -= 1;
                    at += 2;
                } else {
                    at += rest.chars().next().expect("character").len_utf8();
                }
            }
            out.push(' ');
        } else if let Some((end, string)) = literal_end(text, at) {
            if strings && string {
                out.push_str("\"\"");
            } else {
                out.push_str(&text[at..end]);
            }
            at = end;
        } else {
            let ch = tail.chars().next().expect("character");
            out.push(ch);
            at += ch.len_utf8();
        }
    }
    out
}

/// Whether `code` uses `word` as a whole identifier (so `ureq_client`, a module
/// name, does not count as naming the `ureq` crate).
fn names(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + word.len()..].chars().next();
        let is_ident = |c: char| c.is_alphanumeric() || c == '_';
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

fn marker_outside_string(text: &str, marker: &str) -> Option<usize> {
    let mut at = 0;
    while at < text.len() {
        if let Some((end, _)) = literal_end(text, at) {
            at = end;
        } else if text[at..].starts_with(marker) {
            return Some(at);
        } else {
            at += text[at..].chars().next().expect("character").len_utf8();
        }
    }
    None
}

/// Remove each test-only item while retaining production code that follows it.
/// This operates on comment-free source and respects strings and nested groups.
fn production_part(text: &str) -> String {
    let source = strip(text, false);
    let marker = "#[cfg(test)]";
    let mut result = String::new();
    let mut rest = source.as_str();
    while let Some(at) = marker_outside_string(rest, marker) {
        result.push_str(&rest[..at]);
        let item = &rest[at + marker.len()..];
        let mut stack = Vec::new();
        let mut end = None;
        let mut i = 0;
        while i < item.len() {
            if let Some((after, _)) = literal_end(item, i) {
                i = after;
                continue;
            }
            let c = item[i..].chars().next().expect("character");
            match c {
                '(' | '[' | '{' => stack.push(c),
                ')' | ']' | '}' => {
                    let opening = stack.pop().expect("balanced test-only item");
                    assert!(matches!((opening, c), ('(', ')') | ('[', ']') | ('{', '}')));
                    if c == '}' && stack.is_empty() {
                        end = Some(i + c.len_utf8());
                        break;
                    }
                }
                ';' | ',' if stack.is_empty() => {
                    end = Some(i + c.len_utf8());
                    break;
                }
                _ => {}
            }
            i += c.len_utf8();
        }
        rest = &item[end.expect("complete test-only item")..];
    }
    result.push_str(rest);
    result
}

#[test]
fn guard_sees_production_after_raw_strings_and_nested_comments() {
    let source = r####"
        /* outer /* inner */ still a comment #[cfg(test)] */
        const S: &str = r###"quote: " #[cfg(test)]"###;
        #[cfg(test)] use test_only::helper;
        #[cfg(test)] fn helper() { let _ = '\u{2014}'; panic!("test only"); }
        fn production() { panic!("must detect"); }
    "####;
    let code = strip(&production_part(source), true);
    assert!(code.contains("panic!"), "production panic remains visible");
    assert!(!code.contains("test_only"));
    let selected = production_part(source);
    assert!(selected.contains("must detect"));
    assert!(!selected.contains("test only"));
}

#[test]
fn production_selection_keeps_code_after_test_only_items() {
    let source = r##"
struct Example {
    #[cfg(test)]
    hook: usize,
    value: usize,
}
#[cfg(test)]
fn test_helper() { panic!("test only"); }
fn production() { let _ = "#[cfg(test)]"; panic!("must detect"); }
"##;
    let code = production_part(source);
    assert!(code.contains("must detect"));
    assert!(!code.contains("test only"));
}

fn is_update_test_file(rel: &str) -> bool {
    rel.starts_with("src/update/tests/")
}

#[test]
fn the_http_and_json_crates_are_named_only_in_the_update_directory() {
    for (rel, text) in source_files() {
        let code = strip(&text, true);
        for needle in ["ureq", "serde_json"] {
            if names(&code, needle) {
                assert!(
                    rel.starts_with("src/update/"),
                    "{rel} names `{needle}` outside src/update/"
                );
            }
        }
        if names(&code, "ureq") {
            assert!(
                rel == "src/update/ureq_client.rs" || rel == "src/update/tests/ureq_client.rs",
                "{rel} names `ureq`; only the client file and its tests may"
            );
        }
        // serde derive is the typed-response record's business alone.
        if code.contains("serde::") || code.contains("serde(") {
            assert!(rel == "src/update/release.rs", "{rel} uses serde");
        }
    }
}

#[test]
fn no_other_code_opens_sockets_or_resolves_names() {
    for (rel, text) in source_files() {
        if is_update_test_file(&rel) {
            continue; // loopback servers for the client's wire tests
        }
        let code = strip(&text, true);
        for needle in [
            "TcpStream",
            "TcpListener",
            "UdpSocket",
            "ToSocketAddrs",
            "to_socket_addrs",
            "TcpSocket",
        ] {
            assert!(!code.contains(needle), "{rel} names `{needle}`");
        }
    }
}

#[test]
fn the_service_is_built_only_by_the_native_shell() {
    for (rel, text) in source_files() {
        if rel.starts_with("src/update/") || rel.starts_with("src/native/") {
            continue;
        }
        let code = strip(&text, true);
        assert!(
            !code.contains("UpdateService") && !code.contains("crate::update"),
            "{rel} reaches the update service; only src/native/ may"
        );
    }
    // The headless session host, the CLI, and the entry point stay network-free.
    for (rel, text) in source_files() {
        if rel.starts_with("src/session_host/") || rel == "src/cli.rs" || rel == "src/main.rs" {
            let code = strip(&text, true);
            assert!(
                !code.contains("update::"),
                "{rel} reaches the update module"
            );
        }
    }
}

#[test]
fn only_the_update_window_code_starts_workers_or_builds_the_shared_service() {
    for (rel, text) in source_files() {
        if rel.starts_with("src/update/") {
            continue;
        }
        let code = strip(&text, true);
        for needle in ["spawn_manual(", "spawn_auto(", "UpdateService::shared("] {
            if code.contains(needle) {
                assert!(
                    rel.starts_with("src/native/app/update_")
                        || rel.starts_with("src/native/tests/"),
                    "{rel} uses `{needle}`"
                );
            }
        }
    }
}

#[test]
fn only_the_explicit_handlers_may_make_a_manual_request_token() {
    for (rel, text) in source_files() {
        let code = strip(&text, true);
        if !code.contains("user_initiated(") {
            continue;
        }
        let allowed = rel == "src/update/gate.rs"
            || is_update_test_file(&rel)
            || rel.starts_with("src/native/app/update_");
        assert!(allowed, "{rel} makes a ManualRequest token");
    }
}

#[test]
fn only_the_listed_github_addresses_exist_in_the_update_code_and_only_one_is_fetched() {
    let mut found = Vec::new();
    for (rel, text) in source_files() {
        if !rel.starts_with("src/update/") || is_update_test_file(&rel) {
            continue;
        }
        let code = strip(&production_part(&text), false);
        for part in code.split("https://").skip(1) {
            let end = part.find(['"', ' ', '\n']).unwrap_or(part.len());
            found.push(format!("{rel}: https://{}", &part[..end]));
        }
        assert!(
            !code.contains("http://"),
            "{rel} names a plain http address"
        );
    }
    found.sort();
    assert_eq!(
        found,
        [
            // Opened in the user's browser on request, never fetched.
            "src/update/channel.rs: https://github.com/ghreprimand/odytty/blob/master/docs/install.md",
            // Part of the installer command the user copies, never fetched.
            "src/update/channel.rs: https://raw.githubusercontent.com/ghreprimand/odytty/master/dist/install.sh",
            // The one address OdyTTY fetches.
            "src/update/release.rs: https://api.github.com/repos/ghreprimand/odytty/releases/latest",
            // The release page, built from the parsed version and opened on request.
            "src/update/version.rs: https://github.com/ghreprimand/odytty/releases/tag/",
        ]
    );
    // Only the HTTP client names the fetched address.
    for (rel, text) in source_files() {
        if rel.starts_with("src/update/") && !is_update_test_file(&rel) {
            let code = strip(&production_part(&text), false);
            let uses_fetch_address = code.contains("LATEST_RELEASE_URL");
            let allowed = rel == "src/update/release.rs" || rel == "src/update/ureq_client.rs";
            assert!(
                !uses_fetch_address || allowed,
                "{rel} uses the fetch address"
            );
        }
    }
}

#[test]
fn update_code_has_no_panicking_construct_on_untrusted_data() {
    let forbidden = [
        ".unwrap()",
        ".expect(",
        "panic!",
        "unreachable!",
        "todo!",
        "unimplemented!",
        "assert!",
        "assert_eq!",
        "assert_ne!",
    ];
    let mut scanned = 0;
    for (rel, text) in source_files() {
        let direct_child = rel
            .strip_prefix("src/update/")
            .is_some_and(|rest| !rest.contains('/'));
        if !direct_child {
            continue;
        }
        scanned += 1;
        let code = strip(&production_part(&text), true);
        for needle in forbidden {
            assert!(!code.contains(needle), "{rel} contains `{needle}`");
        }
        // An index or slice expression: `[` directly after an identifier or a
        // closing bracket, as in `bytes[3]` or `&text[..n]`. `vec![`, `#[`,
        // types, patterns and array literals all have another character
        // before the bracket.
        let chars: Vec<char> = code.chars().collect();
        for (at, &c) in chars.iter().enumerate() {
            if c != '[' || at == 0 {
                continue;
            }
            let before = chars[at - 1];
            assert!(
                !(before.is_alphanumeric() || before == '_' || before == ')' || before == ']'),
                "{rel} indexes or slices near byte {at}"
            );
        }
    }
    assert!(
        scanned >= 10,
        "the scan found the update modules ({scanned})"
    );
}

#[test]
fn the_http_client_is_pinned_exactly_with_only_the_rustls_feature() {
    let manifest = fs::read_to_string(root().join("Cargo.toml")).expect("manifest");
    let line = manifest
        .lines()
        .find(|line| line.starts_with("ureq = "))
        .expect("ureq dependency");
    assert!(
        line.contains(r#"version = "=3.5.0""#),
        "exact equals pin: {line}"
    );
    assert!(line.contains("default-features = false"), "{line}");
    assert!(line.contains(r#"features = ["rustls"]"#), "{line}");
    assert!(line.contains("optional = true"), "{line}");
    let features = manifest
        .lines()
        .find(|line| line.starts_with("update-check = "))
        .expect("update-check feature");
    assert!(features.contains("dep:ureq"), "{features}");
}

#[test]
fn the_fuzz_crate_stays_free_of_the_network_stack() {
    let lock = fs::read_to_string(root().join("fuzz/parser_graphics/Cargo.lock")).expect("lock");
    for name in ["ureq", "ring", "rustls", "serde_json", "webpki-roots"] {
        assert!(
            !lock.contains(&format!("name = \"{name}\"")),
            "fuzz lock resolves `{name}`"
        );
    }
    let manifest =
        fs::read_to_string(root().join("fuzz/parser_graphics/Cargo.toml")).expect("manifest");
    assert!(manifest.contains("default-features = false"));
}
