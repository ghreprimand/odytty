// SPDX-License-Identifier: GPL-3.0-only
//! Offline tests for the update foundation. No test touches the real network,
//! the real state folder, or the real config: time, transport, state, and the
//! setting are all injected.

mod channel;
#[cfg(feature = "update-check")]
mod clear;
mod consent;
mod gate;
#[cfg(feature = "update-check")]
mod linearize;
mod policy;
mod prior_use;
mod schedule;
mod service;
mod state;
mod version;
mod view;

#[cfg(feature = "update-check")]
mod release;
#[cfg(feature = "update-check")]
mod ureq_client;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::gate::{NetworkPermit, StartGate};
use super::service::{Clock, UpdateService};
use super::state::StateStore;
use super::transport::{RawResponse, ReleaseTransport, TransportError};
use super::version::Version;
use crate::test_dirs::ScratchDir;

/// A clock the test moves by hand.
#[derive(Debug)]
pub(super) struct FakeClock(pub(super) AtomicU64);

impl FakeClock {
    pub(super) fn at(now: u64) -> Arc<Self> {
        Arc::new(Self(AtomicU64::new(now)))
    }

    #[cfg_attr(not(feature = "update-check"), allow(dead_code))]
    pub(super) fn set(&self, now: u64) {
        self.0.store(now, Ordering::SeqCst);
    }

    pub(super) fn advance(&self, secs: u64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_unix(&self) -> Option<u64> {
        Some(self.0.load(Ordering::SeqCst))
    }
}

/// A clock that cannot be read.
#[derive(Debug)]
pub(super) struct BrokenClock;

impl Clock for BrokenClock {
    fn now_unix(&self) -> Option<u64> {
        None
    }
}

/// A scripted transport. Like the production client, it asks the gate
/// immediately before "connecting"; `connections` counts requests that got
/// past it, which is what a real socket would see.
#[derive(Default)]
pub(super) struct Scripted {
    pub(super) calls: AtomicUsize,
    pub(super) connections: AtomicUsize,
    script: Mutex<VecDeque<Result<RawResponse, TransportError>>>,
    during_request: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Scripted {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(super) fn push(&self, answer: Result<RawResponse, TransportError>) {
        self.script.lock().expect("script lock").push_back(answer);
    }

    pub(super) fn push_release(&self, tag: &str) {
        self.push(Ok(RawResponse {
            status: 200,
            body: release_body(tag),
        }));
    }

    /// Run `hook` after the gate allowed the connection, before answering.
    pub(super) fn on_during_request(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.during_request.lock().expect("hook lock") = Some(Box::new(hook));
    }
}

impl ReleaseTransport for Scripted {
    fn fetch_latest(
        &self,
        permit: &NetworkPermit,
        gate: &Arc<StartGate>,
    ) -> Result<RawResponse, TransportError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        gate.begin(permit).map_err(|_| TransportError::Denied)?;
        self.connections.fetch_add(1, Ordering::SeqCst);
        if let Some(hook) = self.during_request.lock().expect("hook lock").as_ref() {
            hook();
        }
        self.script
            .lock()
            .expect("script lock")
            .pop_front()
            .unwrap_or(Err(TransportError::Failed(
                super::outcome::FailureClass::Offline,
            )))
    }
}

/// A valid latest-release body for `tag`, with the extra fields GitHub sends.
pub(super) fn release_body(tag: &str) -> Vec<u8> {
    format!(
        concat!(
            r#"{{"url":"x","tag_name":"{tag}","draft":false,"prerelease":false,"#,
            r#""html_url":"https://github.com/ghreprimand/odytty/releases/tag/{tag}","#,
            r#""assets":[{{"name":"a","size":1,"nested":[1,2,{{"b":null}}]}}]}}"#
        ),
        tag = tag
    )
    .into_bytes()
}

/// A service over a scratch state folder with the setting resolving to
/// `enabled` (shared so a test can flip the "disk" value).
pub(super) struct Rig {
    pub(super) service: Arc<UpdateService>,
    pub(super) transport: Arc<Scripted>,
    pub(super) clock: Arc<FakeClock>,
    pub(super) enabled: Arc<std::sync::atomic::AtomicBool>,
    pub(super) dir: ScratchDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.service.wait_for_test_workers();
    }
}

pub(super) const T0: u64 = 1_800_000_000;

impl Rig {
    pub(super) fn new(enabled: bool, running: Version) -> Self {
        let dir = ScratchDir::new("oupd");
        let transport = Scripted::new();
        let clock = FakeClock::at(T0);
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(enabled));
        let resolver = Arc::clone(&flag);
        let service = Arc::new(UpdateService::new(
            StateStore::new(dir.path().join("state")),
            transport.clone(),
            clock.clone(),
            Arc::new(move || resolver.load(Ordering::SeqCst)),
            Some(running),
        ));
        Self {
            service,
            transport,
            clock,
            enabled: flag,
            dir,
        }
    }

    pub(super) fn store(&self) -> StateStore {
        StateStore::new(self.dir.path().join("state"))
    }

    pub(super) fn state(&self) -> super::state::UpdateState {
        self.store().peek().expect("peek state").state
    }
}
