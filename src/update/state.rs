// SPDX-License-Identifier: GPL-3.0-only
//! The update state file and its cross-process lock.
//!
//! The file lives in the owner-private state directory next to the other
//! OdyTTY state (`update-state`, with `update-state.lock`). It holds only local
//! bookkeeping: whether the consent notice was handled, which version the user
//! skipped, the schedule, and the last cached result. It never holds the
//! setting itself (that lives in the config file) and nothing is ever enabled
//! from it.
//!
//! The file is untrusted input: at most [`MAX_STATE_BYTES`] bytes, at most
//! [`MAX_LINES`] lines, short keys and values, strict numbers and versions.
//! Anything malformed yields the defaults and is rewritten by the next
//! reservation. Every read that decides anything, and every write, happens
//! while holding the lock file, on a worker thread, never the UI thread.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::version::Version;
use crate::state_dir::{self, WriteMode};

/// Largest state file read, in bytes.
pub(crate) const MAX_STATE_BYTES: usize = 1024;
/// Most lines a state file may have.
pub(crate) const MAX_LINES: usize = 16;
const MAX_KEY_BYTES: usize = 24;
const MAX_VALUE_BYTES: usize = 32;
/// A `u64` has at most 20 decimal digits.
const MAX_NUMBER_DIGITS: usize = 20;
const FORMAT: &str = "1";

const STATE_FILE: &str = "update-state";
const LOCK_FILE: &str = "update-state.lock";

/// How the once-only question about update checks was handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeState {
    /// The card was presented (written before it opens).
    Shown,
    /// The user answered No thanks.
    Declined,
    /// The user answered Yes.
    Enabled,
    /// Not asked yet. Saved as `existing`, the word earlier versions reserved.
    NotAsked,
}

impl NoticeState {
    /// The question was shown, answered or not, so it is not asked again.
    pub(crate) fn asked(self) -> bool {
        match self {
            Self::Shown | Self::Declined | Self::Enabled => true,
            Self::NotAsked => false,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Shown => "shown",
            Self::Declined => "declined",
            Self::Enabled => "enabled",
            Self::NotAsked => "existing",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "shown" => Some(Self::Shown),
            "declined" => Some(Self::Declined),
            "enabled" => Some(Self::Enabled),
            "existing" => Some(Self::NotAsked),
            _ => None,
        }
    }
}

/// The persisted bookkeeping. All times are Unix seconds; zero means never.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UpdateState {
    pub(crate) notice: Option<NoticeState>,
    /// A version the user chose to skip.
    pub(crate) skipped: Option<Version>,
    /// The highest version whose notice is settled: the user acted on it, or
    /// v0.17.6, which announced each version once, showed it. Never announced
    /// again.
    pub(crate) notified: Option<Version>,
    /// The version whose notice was last shown, and when. Until it is settled
    /// it comes back, at most once a day.
    pub(crate) announced: Option<Version>,
    pub(crate) announced_at: u64,
    pub(crate) last_attempt: u64,
    /// Cross-process single-flight marker; expires on its own.
    pub(crate) in_flight_until: u64,
    pub(crate) last_manual: u64,
    pub(crate) failures: u32,
    /// The latest stable version seen by a counted check.
    pub(crate) latest: Option<Version>,
    pub(crate) latest_checked: u64,
    /// Cache epoch. Bumped, with the cached result cleared, whenever checks
    /// are turned off. A reservation remembers the epoch it was made in, and a
    /// result is recorded only if the epoch is unchanged, so a stale result
    /// from before a revoke can never repopulate the cache, in this process or
    /// another.
    pub(crate) epoch: u64,
}

/// A parsed state file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Loaded {
    pub(crate) state: UpdateState,
    /// False when the file was malformed, oversize, of an unknown format, or
    /// empty; `state` is then the defaults.
    pub(crate) well_formed: bool,
}

impl UpdateState {
    /// Parse a state file. Total: any input yields a [`Loaded`].
    pub(crate) fn parse(bytes: &[u8]) -> Loaded {
        match Self::parse_strict(bytes) {
            Some(state) => Loaded {
                state,
                well_formed: true,
            },
            None => Loaded {
                state: Self::default(),
                well_formed: false,
            },
        }
    }

    fn parse_strict(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_STATE_BYTES {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        let mut state = Self::default();
        let mut seen: Vec<&str> = Vec::new();
        let mut format_seen = false;
        for (index, line) in text.lines().enumerate() {
            if index >= MAX_LINES {
                return None;
            }
            if line.is_empty() {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            if key.len() > MAX_KEY_BYTES || value.len() > MAX_VALUE_BYTES {
                return None;
            }
            if seen.contains(&key) {
                return None;
            }
            seen.push(key);
            match key {
                "format" => {
                    if value != FORMAT {
                        return None;
                    }
                    format_seen = true;
                }
                "notice" => state.notice = Some(NoticeState::parse(value)?),
                "skipped" => state.skipped = Some(Version::parse_plain(value).ok()?),
                "notified" => state.notified = Some(Version::parse_plain(value).ok()?),
                "announced" => state.announced = Some(Version::parse_plain(value).ok()?),
                "announced_at" => state.announced_at = parse_number(value)?,
                "latest" => state.latest = Some(Version::parse_plain(value).ok()?),
                "last_attempt" => state.last_attempt = parse_number(value)?,
                "in_flight_until" => state.in_flight_until = parse_number(value)?,
                "last_manual" => state.last_manual = parse_number(value)?,
                "latest_checked" => state.latest_checked = parse_number(value)?,
                "epoch" => state.epoch = parse_number(value)?,
                "failures" => state.failures = u32::try_from(parse_number(value)?).ok()?,
                // Unknown keys are ignored so a newer build's additions do not
                // invalidate the file.
                _ => {}
            }
        }
        format_seen.then_some(state)
    }

    /// The file text, in a fixed key order.
    pub(crate) fn render(&self) -> String {
        let mut out = format!("format={FORMAT}\n");
        if let Some(notice) = self.notice {
            out.push_str(&format!("notice={}\n", notice.as_str()));
        }
        if let Some(version) = self.skipped {
            out.push_str(&format!("skipped={version}\n"));
        }
        if let Some(version) = self.notified {
            out.push_str(&format!("notified={version}\n"));
        }
        if let Some(version) = self.announced {
            out.push_str(&format!("announced={version}\n"));
            out.push_str(&format!("announced_at={}\n", self.announced_at));
        }
        out.push_str(&format!("last_attempt={}\n", self.last_attempt));
        out.push_str(&format!("in_flight_until={}\n", self.in_flight_until));
        out.push_str(&format!("last_manual={}\n", self.last_manual));
        out.push_str(&format!("failures={}\n", self.failures));
        if let Some(version) = self.latest {
            out.push_str(&format!("latest={version}\n"));
        }
        out.push_str(&format!("latest_checked={}\n", self.latest_checked));
        if self.epoch != 0 {
            out.push_str(&format!("epoch={}\n", self.epoch));
        }
        out
    }
}

fn parse_number(text: &str) -> Option<u64> {
    if text.is_empty()
        || text.len() > MAX_NUMBER_DIGITS
        || !text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}

/// The state folder could not be used. Carries no path or content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StateError {
    pub(crate) stage: &'static str,
    pub(crate) kind: Option<io::ErrorKind>,
}

impl StateError {
    fn at(stage: &'static str, error: &io::Error) -> Self {
        Self {
            stage,
            kind: Some(error.kind()),
        }
    }

    fn plain(stage: &'static str) -> Self {
        Self { stage, kind: None }
    }
}

/// Where the state lives and how patiently to wait for its lock.
#[derive(Debug)]
pub(crate) struct StateStore {
    dir: PathBuf,
    lock_tries: u32,
    lock_delay: Duration,
    #[cfg(test)]
    fail: std::sync::atomic::AtomicU8,
}

/// Lock attempts: three tries over about 200 ms.
const LOCK_TRIES: u32 = 3;
const LOCK_DELAY: Duration = Duration::from_millis(100);

/// Flag bit on a stored fail point: fail once, then clear.
#[cfg(test)]
const FAIL_ONCE: u8 = 0x80;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailPoint {
    None = 0,
    Lock = 1,
    Load = 2,
    Save = 3,
}

impl StateStore {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            lock_tries: LOCK_TRIES,
            lock_delay: LOCK_DELAY,
            #[cfg(test)]
            fail: std::sync::atomic::AtomicU8::new(0),
        }
    }

    /// The real per-user state directory (no directory is created here).
    #[cfg(not(test))]
    pub(crate) fn production() -> Self {
        Self::new(crate::logging::state_log_dir())
    }

    fn state_path(&self) -> PathBuf {
        self.dir.join(STATE_FILE)
    }

    fn lock_path(&self) -> PathBuf {
        self.dir.join(LOCK_FILE)
    }

    #[cfg(test)]
    pub(crate) fn with_lock_budget(mut self, tries: u32, delay: Duration) -> Self {
        self.lock_tries = tries;
        self.lock_delay = delay;
        self
    }

    #[cfg(test)]
    pub(crate) fn set_fail_point(&self, point: FailPoint) {
        self.fail
            .store(point as u8, std::sync::atomic::Ordering::SeqCst);
    }

    /// Fail at `point` once, then behave normally again.
    #[cfg(test)]
    pub(crate) fn set_fail_point_once(&self, point: FailPoint) {
        self.fail
            .store(point as u8 | FAIL_ONCE, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    fn failing(&self, point: FailPoint) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        let armed = self.fail.load(SeqCst);
        if armed == point as u8 {
            return true;
        }
        // A one-shot point fails only the first caller that reaches it.
        armed == point as u8 | FAIL_ONCE
            && self.fail.compare_exchange(armed, 0, SeqCst, SeqCst).is_ok()
    }

    /// Take the cross-process lock: up to the configured tries, then fail. The
    /// state directory is created (owner-private) if needed.
    pub(crate) fn lock(&self) -> Result<StateGuard<'_>, StateError> {
        #[cfg(test)]
        if self.failing(FailPoint::Lock) {
            return Err(StateError::plain("lock"));
        }
        state_dir::prepare_private_dir(&self.dir).map_err(|e| StateError::at("prepare", &e))?;
        let file = state_dir::open_read_write_sensitive(&self.lock_path())
            .map_err(|e| StateError::at("lock-open", &e))?;
        for attempt in 0..self.lock_tries {
            match file.try_lock() {
                Ok(()) => {
                    return Ok(StateGuard {
                        store: self,
                        _file: file,
                    });
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    if attempt + 1 < self.lock_tries {
                        thread::sleep(self.lock_delay);
                    }
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(StateError::at("lock", &e));
                }
            }
        }
        Err(StateError::plain("lock-busy"))
    }

    /// Read without locking or creating anything, for display only. Never use
    /// the result to authorize a request.
    pub(crate) fn peek(&self) -> Result<Loaded, StateError> {
        self.read_state()
    }

    fn read_state(&self) -> Result<Loaded, StateError> {
        #[cfg(test)]
        if self.failing(FailPoint::Load) {
            return Err(StateError::plain("load"));
        }
        read_bounded(&self.state_path())
    }
}

/// A held lock. Dropping it releases the OS advisory lock.
#[derive(Debug)]
pub(crate) struct StateGuard<'a> {
    store: &'a StateStore,
    _file: File,
}

impl StateGuard<'_> {
    /// Read the state while holding the lock. A missing file is the defaults.
    pub(crate) fn load(&self) -> Result<Loaded, StateError> {
        self.store.read_state()
    }

    /// Replace the state atomically (owner-private on Unix).
    pub(crate) fn save(&self, state: &UpdateState) -> Result<(), StateError> {
        #[cfg(test)]
        if self.store.failing(FailPoint::Save) {
            return Err(StateError::plain("save"));
        }
        state_dir::write_atomic(
            &self.store.state_path(),
            state.render().as_bytes(),
            WriteMode::Sensitive,
        )
        .map_err(|e| StateError::at("save", &e))
    }
}

/// Read at most [`MAX_STATE_BYTES`] bytes of a regular file the user owns.
fn read_bounded(path: &Path) -> Result<Loaded, StateError> {
    let file = match state_dir::inspect_existing_sensitive(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Loaded {
                state: UpdateState::default(),
                well_formed: true,
            });
        }
        Err(e) => return Err(StateError::at("open", &e)),
    };
    let metadata = file.metadata().map_err(|e| StateError::at("stat", &e))?;
    if !metadata.is_file() {
        return Err(StateError::plain("not-regular"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_STATE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| StateError::at("read", &e))?;
    Ok(UpdateState::parse(&bytes))
}
