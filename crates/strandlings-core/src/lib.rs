//! Strandlings core: shared contracts and the deterministic game engine.
//! No I/O, no clocks, no model calls. Everything non-deterministic is injected.

pub mod content;
pub mod contract;
pub mod engine;
pub mod fashion;
pub mod model;
pub mod passport;
pub mod render;
pub mod runner;
pub mod sched;
pub mod util;

pub use content::Content;
pub use engine::{Engine, GameError};
pub use model::*;
