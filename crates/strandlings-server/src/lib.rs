//! Strandlings server library: HTTP API, live dashboard stream, scheduler and the demo runner.

pub mod api;
pub mod demo;
pub mod flow;
pub mod state;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use strandlings_agent::{Brain, Game, ModelChoice, OfflineBrain, StrandsBrain, StrandsConfig};
use strandlings_core::{Content, Engine};
use tokio::sync::broadcast;

use crate::state::{AppState, Config, Store, hash_token, new_token};

fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn root() -> PathBuf {
    // The binary lives in <repo>/target/...; fall back to the working directory.
    let cwd = std::env::current_dir().unwrap_or_default();
    if cwd.join("web").exists() { cwd } else { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..") }
}

pub fn build_state(cfg: Config, clock: Arc<dyn strandlings_agent::Clock>) -> (Arc<AppState>, Store) {
    let store = Store::new(&cfg.data_dir).expect("data dir is writable");
    let mut content = Content::builtin();
    let extra = cfg.data_dir.join("personalities");
    if extra.exists() {
        match content.extend_personalities(&extra) {
            Ok(n) => tracing::info!("loaded {n} extra personality profiles"),
            Err(e) => tracing::error!("personality extension ignored: {e}"),
        }
    }
    let content = Arc::new(content);
    let engine = match store.load() {
        Some(world) => {
            tracing::info!("restored {} creatures from {}", world.strandlings.len(), cfg.data_dir.display());
            Engine::with_world(content, store.secret(), world)
        }
        None => Engine::new(content, store.secret()),
    };
    let game = Game::new(engine, clock);
    if cfg.demo_mode {
        game.lock().world.demo_mode = true;
    }
    let primary: Arc<dyn Brain> = if cfg.brain == "strands" {
        Arc::new(StrandsBrain::new(StrandsConfig { model: ModelChoice::Id(cfg.model.clone()), data_dir: Some(cfg.data_dir.join("agents")), timeout: Duration::from_secs(25) }))
    } else {
        Arc::new(OfflineBrain)
    };
    let (tx, _) = broadcast::channel(512);
    let st = Arc::new(AppState {
        game,
        presenter_hash: hash_token(&cfg.presenter_token),
        config: cfg,
        primary_brain: primary,
        offline: OfflineBrain,
        tx,
        dedup: Arc::new(state::MemDedup::default()),
        turns: None,
        cloud: false,
        next_due: Mutex::new(HashMap::new()),
        failed_auth: Mutex::new(VecDeque::new()),
    });
    (st, store)
}

/// Pushes new events to SSE subscribers and persists the world when it changed.
pub async fn pump(st: Arc<AppState>, store: Store) {
    let (mut last_seq, mut last_audit, mut saved_seq) = {
        let e = st.game.lock();
        (e.world.seq, e.world.audit_seq, 0u64)
    };
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (events, audits, snapshot) = {
            let e = st.game.lock();
            let events: Vec<_> = e.world.events.iter().filter(|ev| ev.seq > last_seq).cloned().collect();
            let audits: Vec<_> = e.world.audit.iter().filter(|a| a.seq > last_audit).cloned().collect();
            let changed = e.world.seq + e.world.audit_seq != saved_seq;
            (events, audits, if changed { Some((e.world.clone(), e.world.seq + e.world.audit_seq)) } else { None })
        };
        for ev in events {
            last_seq = ev.seq;
            let _ = st.tx.send(ev);
        }
        for a in audits {
            last_audit = a.seq;
            store.append_audit(&serde_json::to_value(&a).unwrap_or_default());
        }
        if let Some((world, marker)) = snapshot {
            if let Err(e) = store.save(&world) {
                tracing::error!("persisting world failed: {e}");
            } else {
                saved_seq = marker;
            }
        }
    }
}

pub fn config_from_env() -> Config {
    let root = root();
    let addr = env("STRANDLINGS_ADDR", "127.0.0.1:8787");
    let token = std::env::var("STRANDLINGS_PRESENTER_TOKEN").unwrap_or_else(|_| {
        let t = new_token();
        eprintln!("STRANDLINGS_PRESENTER_TOKEN not set. Generated for this run: {t}");
        t
    });
    Config {
        base_url: env("STRANDLINGS_BASE_URL", &format!("http://{addr}")),
        addr,
        data_dir: PathBuf::from(env("STRANDLINGS_DATA", root.join("data").to_str().unwrap_or("data"))),
        web_dir: root.join("web"),
        assets_dir: root.join("assets"),
        locale: env("STRANDLINGS_LOCALE", "en"),
        brain: env("STRANDLINGS_BRAIN", "offline"),
        model: env("STRANDLINGS_MODEL", "bedrock/us.amazon.nova-lite-v1:0"),
        presenter_token: token,
        demo_mode: env("STRANDLINGS_DEMO_MODE", "1") == "1",
        pace_ms: env("STRANDLINGS_PACE_MS", "2500").parse().unwrap_or(2500),
    }
}

