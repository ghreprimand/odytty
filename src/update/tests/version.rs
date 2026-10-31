// SPDX-License-Identifier: GPL-3.0-only
use crate::update::version::{MAX_TAG_BYTES, RELEASE_TAG_URL_PREFIX, Version, VersionError};

#[test]
fn accepted_tags_parse_to_the_expected_integers() {
    for (tag, expected) in [
        ("v0.17.5", Version::new(0, 17, 5)),
        ("v0.0.0", Version::new(0, 0, 0)),
        ("v1.2.3", Version::new(1, 2, 3)),
        ("v9999.9999.9999", Version::new(9999, 9999, 9999)),
        ("v10.20.30", Version::new(10, 20, 30)),
    ] {
        assert_eq!(Version::parse_tag(tag), Ok(expected), "{tag}");
    }
}

#[test]
fn hostile_tags_are_refused_with_the_right_class() {
    use VersionError::{NotStable, Unrecognized};
    let cases: &[(&str, VersionError)] = &[
        ("0.17.5", Unrecognized),
        ("V0.17.5", Unrecognized),
        ("v0.17", Unrecognized),
        ("v0.17.5.1", Unrecognized),
        ("v00.1.2", Unrecognized),
        ("v1.02.3", Unrecognized),
        ("v1.2.03", Unrecognized),
        ("v0.17.5-rc1", NotStable),
        ("v0.17.5+meta", NotStable),
        ("v0.17.5-rc1+meta", NotStable),
        ("v-1.0.0", Unrecognized),
        ("v+1.0.0", Unrecognized),
        ("v99999.0.0", Unrecognized),
        ("v1.2.3 ", Unrecognized),
        (" v1.2.3", Unrecognized),
        ("v1.2.3\n", Unrecognized),
        ("v1..3", Unrecognized),
        ("v.1.3", Unrecognized),
        ("v1.2.", Unrecognized),
        ("v", Unrecognized),
        ("", Unrecognized),
        ("v1.2.\u{0663}", Unrecognized),
        ("v\u{ff11}.2.3", Unrecognized),
        ("v1.2.3-", NotStable),
        ("latest", Unrecognized),
    ];
    for (tag, expected) in cases {
        assert_eq!(Version::parse_tag(tag), Err(*expected), "{tag:?}");
    }
}

#[test]
fn over_long_tags_are_refused_before_parsing() {
    let long = format!("v1.2.{}", "9".repeat(60_000));
    assert_eq!(Version::parse_tag(&long), Err(VersionError::TooLong));
    let at_limit = format!("v{}", "1".repeat(MAX_TAG_BYTES - 1));
    assert_eq!(
        Version::parse_tag(&at_limit),
        Err(VersionError::Unrecognized)
    );
    let over = format!("v{}", "1".repeat(MAX_TAG_BYTES));
    assert_eq!(Version::parse_tag(&over), Err(VersionError::TooLong));
}

#[test]
fn plain_versions_have_no_v_and_the_same_grammar() {
    assert_eq!(Version::parse_plain("0.18.0"), Ok(Version::new(0, 18, 0)));
    assert_eq!(
        Version::parse_plain("v0.18.0"),
        Err(VersionError::Unrecognized)
    );
    assert_eq!(
        Version::parse_plain("0.18.0-dev"),
        Err(VersionError::NotStable)
    );
    assert_eq!(Version::parse_plain(""), Err(VersionError::Unrecognized));
}

#[test]
fn ordering_is_numeric_not_textual() {
    let a = Version::new(0, 9, 0);
    let b = Version::new(0, 10, 0);
    let c = Version::new(0, 10, 1);
    assert!(a < b && b < c);
    assert!(Version::new(1, 0, 0) > Version::new(0, 9999, 9999));
}

#[test]
fn display_tag_and_url_are_built_from_the_integers() {
    let version = Version::new(0, 18, 2);
    assert_eq!(version.to_string(), "0.18.2");
    assert_eq!(version.tag(), "v0.18.2");
    assert_eq!(
        version.release_url(),
        "https://github.com/ghreprimand/odytty/releases/tag/v0.18.2"
    );
    assert!(version.release_url().starts_with(RELEASE_TAG_URL_PREFIX));
}

#[test]
fn the_running_package_version_parses() {
    // A release build must be comparable; a development suffix would silently
    // disable the comparison.
    assert!(Version::running().is_some());
}
