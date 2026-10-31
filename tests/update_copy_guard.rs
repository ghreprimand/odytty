// SPDX-License-Identifier: GPL-3.0-only
//! Public text about the update check: every tracked place that describes it
//! names the host, says what is and is not sent in the agreed words, and makes
//! none of the claims the feature would falsify. Historical release notes
//! describe older versions and are not scanned.

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel)).unwrap_or_else(|error| panic!("{rel}: {error}"))
}

/// The text from `start` up to (not including) the next line that begins with
/// `until`, or the end of the file.
fn section(text: &str, start: &str, until: &str) -> String {
    let from = text
        .find(start)
        .unwrap_or_else(|| panic!("section {start:?} not found"));
    let rest = &text[from..];
    let body = &rest[start.len()..];
    let end = body
        .find(&format!("\n{until}"))
        .map_or(rest.len(), |at| at + start.len());
    // Line wraps in the markdown must not hide a phrase from the checks.
    rest[..end].split_whitespace().collect::<Vec<_>>().join(" ")
}

fn markdown_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "releases") {
                continue;
            }
            markdown_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

/// The places that describe the feature, as (label, text).
fn update_texts() -> Vec<(&'static str, String)> {
    let readme = read("README.md");
    let spec = read("SPEC.md");
    let install = read("docs/install.md");
    let features = read("docs/features.md");
    let diagnostics = read("docs/diagnostics.md");
    let threat = read("docs/threat-model.md");
    let catalog = read("src/settings/info/catalog_tail.rs");
    vec![
        (
            "Settings update row",
            section(&catalog, "key: \"update_checks_enabled\"", "        },"),
        ),
        (
            "README privacy bullet",
            section(&readme, "- **Accessibility and privacy:**", "\n## "),
        ),
        (
            "SPEC local by default",
            section(&spec, "- **Local by default.**", "\n- **No account layer."),
        ),
        (
            "SPEC optional update check",
            section(
                &spec,
                "- **Optional update check.**",
                "\nConnection-manager data",
            ),
        ),
        (
            "install guide notifications",
            section(&install, "## Update Notifications", "## Linux"),
        ),
        (
            "features notifications",
            section(&features, "## Update Notifications", "\u{0}never"),
        ),
        (
            "diagnostics lead",
            section(&diagnostics, "OdyTTY keeps a small, local", "\n## Contents"),
        ),
        (
            "threat model B26",
            section(
                &threat,
                "### B26 - Optional update check",
                "## Platform process",
            ),
        ),
        (
            "runtime knobs",
            section(
                &read("docs/runtime-knobs.md"),
                "### Update checks",
                "### Use Startup Smoke Timing",
            ),
        ),
        (
            "example config",
            section(
                &read("docs/odytty.conf.example"),
                "# Update checks.",
                "# Development smoke helper.",
            ),
        ),
        (
            "settings guide",
            section(
                &read("docs/settings-guide.md"),
                "## Update notifications",
                "## How Settings Work",
            ),
        ),
    ]
}

#[test]
fn every_description_of_the_feature_names_the_host() {
    for (label, text) in update_texts() {
        if label == "diagnostics lead" || label == "SPEC local by default" {
            continue;
        }
        assert!(
            text.contains("api.github.com"),
            "{label} does not name api.github.com"
        );
    }
    let catalog = include_str!("../src/settings/info/catalog_tail.rs");
    assert!(catalog.contains("Checks api.github.com once a day"));
}

#[test]
fn the_new_text_makes_no_claim_the_feature_would_falsify() {
    for (label, text) in update_texts() {
        let lower = text.to_ascii_lowercase();
        for forbidden in [
            "sends no identifier",
            "no identifier",
            "nothing is downloaded",
            "downloads nothing",
            "update ping",
            "no network egress",
            "fully local",
            "phones home",
        ] {
            assert!(
                !lower.contains(forbidden),
                "{label}: forbidden phrase {forbidden:?}"
            );
        }
        assert!(!text.contains('\u{2014}'), "{label}: an em-dash");
    }
}

#[test]
fn the_download_claim_is_always_qualified() {
    for (label, text) in update_texts() {
        let lower = text.to_ascii_lowercase();
        if lower.contains("downloaded") {
            assert!(
                lower.contains("no update is downloaded or installed")
                    || lower.contains("never downloads or installs")
                    || lower.contains("never downloads, installs")
                    || lower.contains("fetches only release metadata"),
                "{label}: mentions downloading without the qualifier"
            );
        }
    }
}

#[test]
fn the_identifier_claim_is_the_agreed_one() {
    let mut said = 0;
    for (label, text) in update_texts() {
        let lower = text.to_ascii_lowercase();
        if lower.contains("identifier") {
            said += 1;
            assert!(
                lower.contains("user or device identifier"),
                "{label}: say `user or device identifier` (what OdyTTY itself supplies)"
            );
        }
    }
    assert!(
        said >= 5,
        "the identifier claim appears in the main texts ({said})"
    );
}

#[test]
fn identifier_claims_qualify_what_odytty_supplies() {
    for (label, text) in update_texts() {
        let lower = text.to_ascii_lowercase();
        if lower.contains("user or device identifier") {
            assert!(
                lower.contains("user or device identifier supplied by odytty")
                    || lower.contains("user or device identifier is supplied by odytty")
                    || lower.contains("user or device identifier of its own"),
                "{label}: qualify the identifier claim"
            );
        }
    }
}

#[test]
fn spec_distinguishes_automatic_and_manual_check_limits() {
    let spec = read("SPEC.md");
    let text = section(
        &spec,
        "- **Optional update check.**",
        "Connection-manager data",
    )
    .to_ascii_lowercase();
    assert!(text.contains("automatic checks run at most once a day"));
    assert!(text.contains("manual checks") && text.contains("30-second cooldown"));
    let diagnostics = read("docs/diagnostics.md").to_ascii_lowercase();
    assert!(diagnostics.contains("requests a manual check"));
}

#[test]
fn no_current_doc_still_says_the_update_check_does_not_exist() {
    let mut files = vec![root().join("README.md"), root().join("SPEC.md")];
    markdown_files(&root().join("docs"), &mut files);
    for path in files {
        let text = fs::read_to_string(&path).expect("read");
        let lower = text.to_ascii_lowercase();
        for stale in [
            "does not initiate update checks",
            "performs no automatic update check.",
            "no network egress of any kind",
            "or update ping",
            "no telemetry, no cloud, no account - fully local",
        ] {
            assert!(
                !lower.contains(stale),
                "{} still says {stale:?}",
                path.strip_prefix(root()).unwrap_or(&path).display()
            );
        }
    }
}

#[test]
fn the_catalog_description_and_conf_example_agree_with_the_docs() {
    let example = read("docs/odytty.conf.example");
    assert!(example.contains("update_checks_enabled = off"));
    assert!(example.contains("api.github.com"));
    let knobs = read("docs/runtime-knobs.md");
    assert!(knobs.contains("ODYTTY_UPDATE_CHECKS_ENABLED"));
    assert!(knobs.contains("Update Notifications"));
    for (label, text) in [("example", &example), ("knobs", &knobs)] {
        assert!(
            !text.contains("does not start the check")
                && !text.contains("Settings panel does not list"),
            "{label}: staging text about the shell not starting the check"
        );
    }
}
