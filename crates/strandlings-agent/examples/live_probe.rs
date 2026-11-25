//! Live probe against Amazon Bedrock through Strands Harness (Rust).
//!   AWS_PROFILE=... AWS_REGION=us-east-2 cargo run -p strandlings-agent --example live_probe
use std::sync::Arc;
use std::time::Duration;

use strandlings_agent::*;
use strandlings_core::model::*;
use strandlings_core::*;
use tracing_subscriber as _;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter("strandlings::model=debug").init();
    let mut e = Engine::new(Arc::new(Content::builtin()), b"probe".to_vec());
    let p = Actor::Presenter("probe".into());
    e.register_device(&p, "byte-001", None, "curious", None, None, "d".into(), "o".into(), 1).unwrap();
    let game = Game::new(e, Arc::new(SystemClock));
    let model = std::env::var("STRANDLINGS_MODEL").unwrap_or_else(|_| "bedrock/us.amazon.nova-lite-v1:0".into());
    let brain = StrandsBrain::new(StrandsConfig { model: ModelChoice::Id(model), data_dir: None, timeout: Duration::from_secs(40) });
    for locale in ["en", "ja"] {
        let g = brain.greeting(&game, "byte-001", locale).await;
        println!("[{locale}] source={:?} text={}", g.source, g.value);
    }
    for ev in game.lock().world.events.iter().filter(|e| e.kind == "model_turn") {
        println!("{}", ev.data);
    }
}
