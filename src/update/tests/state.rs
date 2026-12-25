// SPDX-License-Identifier: GPL-3.0-only
use std::time::Duration;

use crate::test_dirs::ScratchDir;
use crate::update::state::{
    FailPoint, MAX_LINES, MAX_STATE_BYTES, NoticeState, StateStore, UpdateState,
};
use crate::update::version::Version;

fn full_state() -> UpdateState {
    UpdateState {
        notice: Some(NoticeState::Declined),
        skipped: Some(Version::new(0, 18, 0)),
        notified: Some(Version::new(0, 18, 1)),
        announced: Some(Version::new(0, 18, 2)),
        announced_at: 1_700_000_050,
        last_attempt: 1_800_000_000,
        in_flight_until: 1_800_000_010,
        last_manual: 1_800_000_005,
        failures: 3,
        latest: Some(Version::new(0, 19, 0)),
        latest_checked: 1_800_000_001,
        epoch: 7,
    }
}

#[test]
fn the_state_round_trips_through_its_text() {
    let state = full_state();
    let loaded = UpdateState::parse(state.render().as_bytes());
    assert!(loaded.well_formed);
    assert_eq!(loaded.state, state);
    let defaults = UpdateState::default();
    let loaded = UpdateState::parse(defaults.render().as_bytes());
    assert!(loaded.well_formed);
    assert_eq!(loaded.state, defaults);
}

#[test]
fn malformed_files_yield_defaults_and_are_flagged() {
    let long_key = format!("{}=1\n", "k".repeat(25));
    let long_value = format!("notice={}\n", "x".repeat(33));
    let too_many: String = (0..=MAX_LINES).map(|_| "extra=1\n").collect();
    let oversize = format!("format=1\n{}", "a".repeat(MAX_STATE_BYTES));
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("no format", b"last_attempt=5\n".to_vec()),
        ("future format", b"format=2\nlast_attempt=5\n".to_vec()),
        (
            "duplicate key",
            b"format=1\nfailures=1\nfailures=2\n".to_vec(),
        ),
        ("duplicate format", b"format=1\nformat=1\n".to_vec()),
        ("no equals", b"format=1\nbogus\n".to_vec()),
        ("bad number", b"format=1\nlast_attempt=12x\n".to_vec()),
        ("negative", b"format=1\nlast_attempt=-1\n".to_vec()),
        ("empty number", b"format=1\nlast_attempt=\n".to_vec()),
        (
            "21 digits",
            b"format=1\nlast_attempt=100000000000000000000\n".to_vec(),
        ),
        (
            "u64 overflow",
            b"format=1\nlast_attempt=99999999999999999999\n".to_vec(),
        ),
        (
            "failures overflow",
            b"format=1\nfailures=4294967296\n".to_vec(),
        ),
        ("bad version", b"format=1\nskipped=0.18\n".to_vec()),
        ("v-prefixed version", b"format=1\nlatest=v0.18.0\n".to_vec()),
        (
            "prerelease version",
            b"format=1\nnotified=0.18.0-rc1\n".to_vec(),
        ),
        ("bad notice", b"format=1\nnotice=maybe\n".to_vec()),
        ("non-utf8", vec![b'f', b'o', 0xff, b'=', b'1', b'\n']),
        ("long key", long_key.into_bytes()),
        ("long value", long_value.into_bytes()),
        ("too many lines", too_many.into_bytes()),
        ("oversize", oversize.into_bytes()),
    ];
    for (name, bytes) in cases {
        let loaded = UpdateState::parse(&bytes);
        assert!(!loaded.well_formed, "{name}");
        assert_eq!(loaded.state, UpdateState::default(), "{name}");
    }
}

#[test]
fn unknown_keys_are_ignored_so_a_newer_build_does_not_invalidate_the_file() {
    let loaded = UpdateState::parse(b"format=1\nfuture_key=whatever\nfailures=2\n");
    assert!(loaded.well_formed);
    assert_eq!(loaded.state.failures, 2);
}

fn store(dir: &ScratchDir) -> StateStore {
    StateStore::new(dir.path().join("state")).with_lock_budget(3, Duration::from_millis(10))
}

#[test]
fn a_missing_file_is_the_defaults_and_peek_creates_nothing() {
    let dir = ScratchDir::new("oust");
    let store = store(&dir);
    let loaded = store.peek().expect("peek");
    assert!(loaded.well_formed);
    assert_eq!(loaded.state, UpdateState::default());
    assert!(
        !dir.path().join("state").exists(),
        "peek must not create the folder"
    );
}

#[test]
fn save_and_load_round_trip_under_the_lock() {
    let dir = ScratchDir::new("oust");
    let store = store(&dir);
    let state = full_state();
    {
        let guard = store.lock().expect("lock");
        guard.save(&state).expect("save");
        assert_eq!(guard.load().expect("load").state, state);
    }
    assert_eq!(store.peek().expect("peek").state, state);
    // No temp file is left behind by the atomic write.
    let names: Vec<String> = std::fs::read_dir(dir.path().join("state"))
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(
        names
            .iter()
            .all(|name| name == "update-state" || name == "update-state.lock"),
        "unexpected files: {names:?}"
    );
}

#[cfg(unix)]
#[test]
fn the_state_file_and_folder_are_owner_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = ScratchDir::new("oust");
    let store = store(&dir);
    store
        .lock()
        .expect("lock")
        .save(&full_state())
        .expect("save");
    let file_mode = std::fs::metadata(dir.path().join("state/update-state"))
        .expect("file")
        .permissions()
        .mode()
        & 0o777;
    let dir_mode = std::fs::metadata(dir.path().join("state"))
        .expect("dir")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(file_mode, 0o600);
    assert_eq!(dir_mode, 0o700);
}

#[test]
fn a_second_locker_waits_its_budget_then_fails_and_the_first_unlock_frees_it() {
    let dir = ScratchDir::new("oust");
    let store = store(&dir);
    let held = store.lock().expect("first lock");
    let started = std::time::Instant::now();
    let error = store.lock().expect_err("second lock must fail while held");
    assert_eq!(error.stage, "lock-busy");
    assert!(started.elapsed() >= Duration::from_millis(15), "it retried");
    drop(held);
    store.lock().expect("lock is free after drop");
}

#[test]
fn a_directory_in_place_of_the_state_file_is_an_error_not_a_panic() {
    let dir = ScratchDir::new("oust");
    let store = store(&dir);
    std::fs::create_dir_all(dir.path().join("state/update-state")).expect("mkdir");
    assert!(store.peek().is_err());
    let guard = store.lock().expect("lock");
    assert!(guard.load().is_err());
    assert!(guard.save(&full_state()).is_err());
}

#[cfg(unix)]
#[test]
fn a_symlink_in_place_of_the_state_file_is_refused() {
    let dir = ScratchDir::new("oust");
    let store = store(&dir);
    let target = dir.path().join("elsewhere");
    std::fs::write(&target, b"format=1\nfailures=9\n").expect("target");
    std::fs::create_dir_all(dir.path().join("state")).expect("mkdir");
    std::os::unix::fs::symlink(&target, dir.path().join("state/update-state")).expect("symlink");
    assert!(
        store.peek().is_err(),
        "a final-component symlink is not followed"
    );
}

#[cfg(unix)]
#[test]
fn an_unwritable_folder_denies_the_lock() {
    use std::os::unix::fs::PermissionsExt;
    let dir = ScratchDir::new("oust");
    let parent = dir.path().join("ro");
    std::fs::create_dir(&parent).expect("mkdir");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let store = StateStore::new(parent.join("state"));
    let denied = store.lock().is_err();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).expect("restore");
    // Root ignores directory permissions; the assertion is about everyone else.
    if unsafe { libc::geteuid() } != 0 {
        assert!(denied);
    }
}

#[test]
fn fail_points_fail_each_stage_closed() {
    let dir = ScratchDir::new("oust");
    let store = store(&dir);
    store.set_fail_point(FailPoint::Lock);
    assert!(store.lock().is_err());
    store.set_fail_point(FailPoint::Load);
    assert!(store.peek().is_err());
    assert!(store.lock().expect("lock").load().is_err());
    store.set_fail_point(FailPoint::Save);
    assert!(store.lock().expect("lock").save(&full_state()).is_err());
    store.set_fail_point(FailPoint::None);
    store
        .lock()
        .expect("lock")
        .save(&full_state())
        .expect("save works again");
}
