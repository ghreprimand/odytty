// SPDX-License-Identifier: GPL-3.0-only
//! Process-wide hooks the native shell installs once: how a finished worker
//! wakes the event loop, and whether this process is the primary instance.
//!
//! Both are plain values behind `OnceLock`/atomics so the service owns no
//! thread, no proxy type, and nothing windowing-specific. Nothing here runs at
//! startup unless the shell installs it, and an uninstalled waker is a no-op
//! (tests, other binaries).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

type Waker = Box<dyn Fn() + Send + Sync>;

static WAKER: OnceLock<Waker> = OnceLock::new();
static PRIMARY: AtomicBool = AtomicBool::new(false);

/// Install the function that wakes the event loop with "the update service
/// changed". The first install wins.
pub(crate) fn install_waker(waker: impl Fn() + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(waker));
}

/// Wake the event loop, if a waker is installed.
pub(crate) fn wake() {
    if let Some(waker) = WAKER.get() {
        waker();
    }
}

/// Record whether this process holds the primary-instance lock. Only the
/// primary schedules automatic checks.
pub(crate) fn set_primary(primary: bool) {
    PRIMARY.store(primary, Ordering::SeqCst);
}

pub(crate) fn is_primary() -> bool {
    PRIMARY.load(Ordering::SeqCst)
}
