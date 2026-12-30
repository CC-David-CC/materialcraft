//! A large map set declined before the first VRAM reading arrived gets one more device attempt for
//! the same view once a reading exists. The CPU frame stays up meanwhile.
use std::time::{Duration, Instant};

use materialcraft_render::gpu_viewport::RenderError;

use super::memory_check::MemoryCheck;

// Outlasts the driver query's own timeout and the sampler's refresh interval
const PATIENCE: Duration = Duration::from_secs(5);

// Polls only while waiting, never faster than this
const POLL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct MemoryWait {
    waiting: Option<(u64, Instant)>,
    retried: Option<u64>,
}

impl MemoryWait {
    /// A device frame for `key` failed. Only a missing reading starts a wait, once per view.
    pub(super) fn failed(&mut self, key: u64, error: RenderError, now: Instant) {
        self.waiting = (error == RenderError::MemoryPending && self.retried != Some(key)).then_some((key, now + PATIENCE));
    }

    /// Called for the wanted view when a device frame could start; `reading` reports whether a reading is available now.
    pub(super) fn check(&mut self, key: u64, now: Instant, reading: impl FnOnce() -> bool) -> MemoryCheck {
        let Some((_, deadline)) = self.waiting.filter(|(waiting, _)| *waiting == key) else {
            self.waiting = None;
            return MemoryCheck::Idle;
        };

        if reading() {
            self.waiting = None;
            self.retried = Some(key);
            return MemoryCheck::Retry;
        }
        match deadline.checked_duration_since(now).filter(|left| !left.is_zero()) {
            Some(left) => MemoryCheck::Wait(left.min(POLL)),
            None => {
                self.waiting = None;
                MemoryCheck::Idle
            }
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[test]
fn a_pending_reading_retries_once_when_it_arrives_and_otherwise_stops_without_spinning() {
    // Polls until the reading arrives or the wait ends, collecting the poll delays
    fn poll(wait: &mut MemoryWait, key: u64, start: Instant, mut reading: impl FnMut(Instant) -> bool) -> (MemoryCheck, Vec<Duration>) {
        let mut now = start;
        let mut delays = Vec::new();
        loop {
            match wait.check(key, now, || reading(now)) {
                MemoryCheck::Wait(delay) => {
                    delays.push(delay);
                    now += delay;
                }
                outcome => return (outcome, delays),
            }
        }
    }

    let start = Instant::now();
    let arrives = start + Duration::from_millis(700);

    // Pending, then a reading arrives: one retry of the same view
    let mut wait = MemoryWait::default();
    wait.failed(7, RenderError::MemoryPending, start);
    let (outcome, delays) = poll(&mut wait, 7, start, |now| now >= arrives);

    assert_eq!(outcome, MemoryCheck::Retry);
    assert!(!delays.is_empty() && delays.iter().all(|delay| !delay.is_zero()));
    assert_eq!(wait.check(7, arrives, || true), MemoryCheck::Idle, "the retry is granted once");
    wait.failed(7, RenderError::MemoryPending, arrives);
    assert_eq!(wait.check(7, arrives, || true), MemoryCheck::Idle, "a second missing reading declines the view");

    // No reading ever: bounded polling, then no more looking
    let mut wait = MemoryWait::default();
    wait.failed(7, RenderError::MemoryPending, start);
    let (outcome, delays) = poll(&mut wait, 7, start, |_| false);

    assert_eq!(outcome, MemoryCheck::Idle);
    assert!(delays.iter().all(|delay| !delay.is_zero()));
    assert!(delays.iter().sum::<Duration>() <= PATIENCE);
    let mut asked = false;
    wait.check(7, start + PATIENCE, || {
        asked = true;
        true
    });
    assert!(!asked, "the expired wait stops looking for the reading");
}

#[test]
fn another_view_does_not_inherit_a_memory_wait() {
    let start = Instant::now();
    let mut wait = MemoryWait::default();

    wait.failed(7, RenderError::MemoryPending, start);

    assert_eq!(wait.check(8, start, || true), MemoryCheck::Idle);
    assert_eq!(wait.check(7, start, || true), MemoryCheck::Idle);
}

#[test]
fn a_confirmed_memory_shortfall_never_polls() {
    let start = Instant::now();
    let mut wait = MemoryWait::default();

    wait.failed(7, RenderError::Unsupported, start);
    let mut asked = false;
    let outcome = wait.check(7, start, || {
        asked = true;
        true
    });

    assert_eq!(outcome, MemoryCheck::Idle);
    assert!(!asked);
}
