//! Strands agents for Strandlings: typed tools, the harness-backed brain and the offline fallback.
pub mod brain;
pub mod game;
pub mod tools;

pub use brain::{Brain, Generated, ModelChoice, OfflineBrain, StrandsBrain, StrandsConfig, TurnReport};
pub use game::{Clock, Game, ManualClock, SystemClock};
pub use tools::GenesisTools;
