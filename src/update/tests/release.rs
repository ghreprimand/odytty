// SPDX-License-Identifier: GPL-3.0-only
use super::release_body;
use crate::update::outcome::{FailureClass, ReleaseOutcome};
use crate::update::release::{evaluate_body, evaluate_response};
use crate::update::version::Version;

fn stable(major: u16, minor: u16, patch: u16) -> Result<ReleaseOutcome, FailureClass> {
    Ok(ReleaseOutcome::Stable(Version::new(major, minor, patch)))
}

fn body(tag: &str, draft: &str, prerelease: &str, url: &str) -> Vec<u8> {
    format!(r#"{{"tag_name":{tag},"draft":{draft},"prerelease":{prerelease},"html_url":{url}}}"#)
        .into_bytes()
}

const GOOD_URL: &str = r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.0""#;

#[test]
fn a_real_shaped_response_is_accepted() {
    assert_eq!(evaluate_body(&release_body("v0.18.0")), stable(0, 18, 0));
}

#[test]
fn the_requested_fields_are_typed_and_required() {
    let cases: &[(&str, Vec<u8>)] = &[
        ("tag number", body("5", "false", "false", GOOD_URL)),
        ("tag array", body("[1]", "false", "false", GOOD_URL)),
        ("tag null", body("null", "false", "false", GOOD_URL)),
        (
            "draft string",
            body(r#""v0.18.0""#, r#""false""#, "false", GOOD_URL),
        ),
        (
            "prerelease number",
            body(r#""v0.18.0""#, "false", "0", GOOD_URL),
        ),
        ("url number", body(r#""v0.18.0""#, "false", "false", "1")),
        (
            "missing tag",
            br#"{"draft":false,"prerelease":false,"html_url":"x"}"#.to_vec(),
        ),
        (
            "missing draft",
            br#"{"tag_name":"v0.18.0","prerelease":false,"html_url":"x"}"#.to_vec(),
        ),
        (
            "missing prerelease",
            br#"{"tag_name":"v0.18.0","draft":false,"html_url":"x"}"#.to_vec(),
        ),
        (
            "missing url",
            br#"{"tag_name":"v0.18.0","draft":false,"prerelease":false}"#.to_vec(),
        ),
    ];
    for (name, bytes) in cases {
        assert_eq!(evaluate_body(bytes), Err(FailureClass::Malformed), "{name}");
    }
}

#[test]
fn duplicate_fields_are_rejected() {
    let bytes = br#"{"tag_name":"v0.18.0","tag_name":"v9.9.9","draft":false,"prerelease":false,"html_url":"https://github.com/ghreprimand/odytty/releases/tag/v0.18.0"}"#;
    assert_eq!(evaluate_body(bytes), Err(FailureClass::Malformed));
    let bytes =
        br#"{"tag_name":"v0.18.0","draft":false,"draft":true,"prerelease":false,"html_url":"x"}"#;
    assert_eq!(evaluate_body(bytes), Err(FailureClass::Malformed));
}

#[test]
fn truncated_empty_binary_and_bom_bodies_are_malformed() {
    let good = release_body("v0.18.0");
    let mut cases: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"{".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        vec![0xff, 0xfe, 0x00, 0x7b],
        vec![0xef, 0xbb, 0xbf, b'{', b'}'],
    ];
    for cut in [1, 10, good.len() / 2, good.len() - 1] {
        cases.push(good.iter().copied().take(cut).collect());
    }
    // Invalid UTF-8 inside a string value.
    cases.push(
        b"{\"tag_name\":\"v0.\xff.0\",\"draft\":false,\"prerelease\":false,\"html_url\":\"x\"}"
            .to_vec(),
    );
    for bytes in cases {
        assert_eq!(evaluate_body(&bytes), Err(FailureClass::Malformed));
    }
}

#[test]
fn deep_nesting_never_crashes_the_parser() {
    let mut open = br#"{"x":"#.to_vec();
    open.extend(std::iter::repeat_n(b'[', 100_000));
    assert_eq!(evaluate_body(&open), Err(FailureClass::Malformed));

    // Closed nesting inside an ignored field is skipped without recursion, at
    // any depth the body cap allows; it never crashes or overflows the stack.
    for depth in [100usize, 129, 200, 5_000, 30_000] {
        let mut closed = br#"{"tag_name":"v0.18.0","draft":false,"prerelease":false,"html_url":"https://github.com/ghreprimand/odytty/releases/tag/v0.18.0","x":"#.to_vec();
        closed.extend(std::iter::repeat_n(b'[', depth));
        closed.extend(std::iter::repeat_n(b']', depth));
        closed.push(b'}');
        assert_eq!(evaluate_body(&closed), stable(0, 18, 0), "depth {depth}");
    }
    // Nesting inside a field the record reads is refused.
    let mut typed = br#"{"tag_name":"#.to_vec();
    typed.extend(std::iter::repeat_n(b'[', 5_000));
    typed.extend(std::iter::repeat_n(b']', 5_000));
    typed.extend_from_slice(br#","draft":false,"prerelease":false,"html_url":"x"}"#);
    assert_eq!(evaluate_body(&typed), Err(FailureClass::Malformed));
}

#[test]
fn oversize_strings_are_refused_not_stored() {
    let long_tag = format!("v0.{}.0", "9".repeat(60_000));
    let bytes = body(&format!("\"{long_tag}\""), "false", "false", GOOD_URL);
    assert_eq!(evaluate_body(&bytes), Err(FailureClass::Malformed));

    let long_url = format!(
        "\"https://github.com/ghreprimand/odytty/releases/tag/v0.18.0{}\"",
        "a".repeat(60_000)
    );
    let bytes = body(r#""v0.18.0""#, "false", "false", &long_url);
    assert_eq!(evaluate_body(&bytes), Err(FailureClass::UrlMismatch));
}

#[test]
fn unstable_and_unrecognized_tags_are_classified() {
    for (tag, expected) in [
        ("v0.18.0-rc1", FailureClass::NotStable),
        ("v0.18.0+x", FailureClass::NotStable),
        ("v0.18", FailureClass::Malformed),
        ("0.18.0", FailureClass::Malformed),
        ("v00.18.0", FailureClass::Malformed),
        ("v1.2.3 ", FailureClass::Malformed),
    ] {
        let bytes = body(&format!("\"{tag}\""), "false", "false", GOOD_URL);
        assert_eq!(evaluate_body(&bytes), Err(expected), "{tag:?}");
    }
}

#[test]
fn the_url_must_equal_the_one_built_locally() {
    let tag = r#""v0.18.0""#;
    for url in [
        r#""http://github.com/ghreprimand/odytty/releases/tag/v0.18.0""#,
        r#""https://github.com@evil.example/ghreprimand/odytty/releases/tag/v0.18.0""#,
        r#""https://evil.example/ghreprimand/odytty/releases/tag/v0.18.0""#,
        r#""https://github.com/other/odytty/releases/tag/v0.18.0""#,
        r#""https://github.com/ghreprimand/other/releases/tag/v0.18.0""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.1""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.0?x=1""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.0#frag""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.0/""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/../v0.18.0""#,
        r#""https://GITHUB.com/ghreprimand/odytty/releases/tag/v0.18.0""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.0\u0000""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.0\n""#,
        r#""https://github.com/ghreprimand/odytty/releases/tag/v0.18.0\u00e9""#,
        r#""""#,
    ] {
        assert_eq!(
            evaluate_body(&body(tag, "false", "false", url)),
            Err(FailureClass::UrlMismatch),
            "{url}"
        );
    }
}

#[test]
fn drafts_and_prereleases_succeed_with_nothing_offered() {
    for (draft, pre) in [("true", "false"), ("false", "true"), ("true", "true")] {
        assert_eq!(
            evaluate_body(&body(r#""v0.18.0""#, draft, pre, GOOD_URL)),
            Ok(ReleaseOutcome::NotOffered)
        );
    }
}

#[test]
fn http_statuses_map_to_classes_and_only_200_reads_the_body() {
    let good = release_body("v0.18.0");
    assert_eq!(evaluate_response(200, &good), stable(0, 18, 0));
    for (status, class) in [
        (403, FailureClass::RateLimited),
        (429, FailureClass::RateLimited),
        (301, FailureClass::Redirected),
        (302, FailureClass::Redirected),
        (304, FailureClass::Redirected),
        (404, FailureClass::NoRelease),
        (204, FailureClass::UnexpectedStatus),
        (500, FailureClass::UnexpectedStatus),
        (503, FailureClass::UnexpectedStatus),
        (418, FailureClass::UnexpectedStatus),
        (0, FailureClass::UnexpectedStatus),
    ] {
        assert_eq!(evaluate_response(status, &good), Err(class), "{status}");
    }
}
