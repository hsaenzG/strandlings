//! Shared handle to the game engine plus an injectable clock.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use strandlings_core::Engine;
use strandlings_core::model::Ms;

pub trait Clock: Send + Sync {
    fn now(&self) -> Ms;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Ms {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
    }
}

/// Deterministic clock for tests and the headless demo.
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn new(start: Ms) -> Arc<Self> {
        Arc::new(Self(AtomicI64::new(start)))
    }
    pub fn advance(&self, ms: Ms) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Ms {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Clone)]
pub struct Game {
    pub engine: Arc<Mutex<Engine>>,
    pub clock: Arc<dyn Clock>,
}

impl Game {
    pub fn new(engine: Engine, clock: Arc<dyn Clock>) -> Self {
        Self { engine: Arc::new(Mutex::new(engine)), clock }
    }
    /// Locks the engine. A poisoned lock is recovered: the engine mutates state atomically per call.
    pub fn lock(&self) -> MutexGuard<'_, Engine> {
        self.engine.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn now(&self) -> Ms {
        self.clock.now()
    }
}
