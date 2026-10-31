// SPDX-License-Identifier: GPL-3.0-only
//! The prior-use snapshot: classification, what it may touch, and that it runs
//! before anything in `main` can create state.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::update::prior_use::{ExistsProbe, Outcome, PriorUse, classify};

#[derive(Default)]
struct Probe {
    answers: HashMap<String, Result<bool, io::ErrorKind>>,
    asked: Mutex<Vec<String>>,
}

impl ExistsProbe for Probe {
    fn try_exists(&self, path: &Path) -> io::Result<bool> {
        let key = path.to_string_lossy().into_owned();
        self.asked.lock().expect("asked").push(key.clone());
        match self.answers.get(&key) {
            Some(Ok(answer)) => Ok(*answer),
            Some(Err(kind)) => Err(io::Error::from(*kind)),
            None => Ok(false),
        }
    }
}

fn places() -> [Option<PathBuf>; 4] {
    [
        Some(PathBuf::from("/c/odytty.conf")),
        Some(PathBuf::from("/c")),
        Some(PathBuf::from("/s")),
        Some(PathBuf::from("/s/workspaces.json")),
    ]
}

#[test]
fn only_known_absence_everywhere_is_fresh() {
    let probe = Probe::default();
    let snapshot = classify(places(), &probe);
    assert_eq!(snapshot.result, PriorUse::FreshKnown);
    assert_eq!(snapshot.outcomes, [Outcome::Absent; 4]);
    assert_eq!(probe.asked.lock().expect("asked").len(), 4);
}

#[test]
fn any_existing_place_is_prior_use_even_with_no_config_file() {
    for index in 0..4 {
        let mut probe = Probe::default();
        let path = places()[index].clone().expect("place");
        probe
            .answers
            .insert(path.to_string_lossy().into_owned(), Ok(true));
        assert_eq!(
            classify(places(), &probe).result,
            PriorUse::Prior,
            "place {index}"
        );
    }
    // Prior wins over an error elsewhere.
    let mut probe = Probe::default();
    probe.answers.insert("/s".to_owned(), Ok(true));
    probe
        .answers
        .insert("/c".to_owned(), Err(io::ErrorKind::PermissionDenied));
    assert_eq!(classify(places(), &probe).result, PriorUse::Prior);
}

#[test]
fn an_error_or_an_unresolvable_place_is_indeterminate_never_fresh() {
    for index in 0..4 {
        let mut probe = Probe::default();
        let path = places()[index].clone().expect("place");
        probe.answers.insert(
            path.to_string_lossy().into_owned(),
            Err(io::ErrorKind::PermissionDenied),
        );
        let snapshot = classify(places(), &probe);
        assert_eq!(snapshot.result, PriorUse::Indeterminate, "place {index}");
        assert_eq!(snapshot.outcomes[index], Outcome::Error);
    }
    for index in 0..4 {
        let mut unresolved = places();
        unresolved[index] = None;
        let snapshot = classify(unresolved, &Probe::default());
        assert_eq!(snapshot.result, PriorUse::Indeterminate, "place {index}");
        assert_eq!(snapshot.outcomes[index], Outcome::Unresolved);
    }
}

#[test]
fn outcomes_are_one_word_each_and_carry_no_path() {
    for outcome in [
        Outcome::Exists,
        Outcome::Absent,
        Outcome::Error,
        Outcome::Unresolved,
    ] {
        let word = outcome.word();
        assert!(word.chars().all(|c| c.is_ascii_lowercase()), "{word}");
        assert!(!word.contains('/') && !word.contains('\\'));
    }
}

#[test]
fn a_process_that_never_captured_reads_as_indeterminate() {
    // Test binaries never call `capture`, so the consent card can never open
    // from a snapshot nobody took.
    assert_eq!(
        crate::update::prior_use::captured().result,
        PriorUse::Indeterminate
    );
}

#[test]
fn the_snapshot_is_the_first_statement_in_main_before_logging() {
    let main = include_str!("../../../src/main.rs");
    let body = &main[main.find("fn main()").expect("fn main")..];
    let statements: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with("fn main"))
        .collect();
    assert_eq!(
        statements.first().copied(),
        Some("odytty::capture_prior_use();"),
        "the snapshot must be the first thing main does"
    );
    let snapshot_at = body.find("odytty::capture_prior_use();").expect("snapshot");
    let logging_at = body.find("odytty::logging::init()").expect("logging init");
    assert!(snapshot_at < logging_at, "the snapshot precedes logging");
    // Nothing in main before the snapshot creates state: the text before it is
    // only the function header and comments.
    let before = &body[..snapshot_at];
    assert!(
        before
            .lines()
            .skip(1)
            .all(|line| line.trim().is_empty() || line.trim().starts_with("//")),
        "no code precedes the snapshot"
    );
}

#[test]
fn persistence_and_the_snapshot_agree_on_the_workspace_file_name() {
    assert_eq!(crate::update::prior_use::WORKSPACES_FILE, "workspaces.json");
}
