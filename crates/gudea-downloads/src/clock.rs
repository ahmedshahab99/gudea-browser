//! Caller-injected clock. The download manager never reads a wall clock.

use std::cell::Cell;
use std::rc::Rc;

/// Source of "now" for every timestamp and speed calculation.
///
/// The manager stores a `Clock` supplied by the embedder and reads nothing
/// else: no `SystemTime`, no global time source. Inject [`ManualClock`] for
/// fully deterministic tests, or implement `Clock` over your own monotonically
/// increasing engine clock (frame counter, simulated time, etc.).
pub trait Clock {
    /// Current time in milliseconds. Only *differences* matter to speed math;
    /// the absolute domain is chosen by the implementer.
    fn now_ms(&self) -> u64;
}

/// Deterministic [`Clock`] for tests and simulations.
///
/// Clones share the same value, so a manager holding one clone observes
/// `set`/`advance` calls made through another handle. Backed by
/// `Rc<Cell<u64>>` — deliberately single-threaded; a multi-threaded embedder
/// should supply its own atomic `Clock` implementation.
#[derive(Clone, Debug)]
pub struct ManualClock {
    now: Rc<Cell<u64>>,
}

impl ManualClock {
    /// A clock starting at `now`.
    pub fn new(now: u64) -> Self {
        ManualClock {
            now: Rc::new(Cell::new(now)),
        }
    }

    /// Jump to an absolute time.
    pub fn set(&self, now: u64) {
        self.now.set(now);
    }

    /// Move forward by `delta` (saturating at `u64::MAX`).
    pub fn advance(&self, delta: u64) {
        let next = self.now.get().saturating_add(delta);
        self.now.set(next);
    }

    /// Read the current value directly.
    pub fn value(&self) -> u64 {
        self.now.get()
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.now.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_clock_is_shared_between_clones() {
        let a = ManualClock::new(100);
        let b = a.clone();
        assert_eq!(b.now_ms(), 100);
        b.advance(50);
        assert_eq!(a.now_ms(), 150);
        a.set(7);
        assert_eq!(b.value(), 7);
    }

    #[test]
    fn advance_saturates() {
        let c = ManualClock::new(u64::MAX - 1);
        c.advance(10);
        assert_eq!(c.value(), u64::MAX);
    }
}
