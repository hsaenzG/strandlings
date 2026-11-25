//! Shared server state, configuration, token handling and persistence.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use sha2::{Digest, Sha256};
use strandlings_agent::{Brain, Game, OfflineBrain};
use strandlings_core::engine::World;
use strandlings_core::model::{Actor, Event};
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub struct Config {
    pub addr: String,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub base_url: String,
    pub locale: String,
    pub brain: String,
    pub model: String,
    pub presenter_token: String,
    pub demo_mode: bool,
    /// Pause between demo steps so an audience can follow.
    pub pace_ms: u64,
}

/// Duplicate detection for device events. In-memory for the single-host server, DynamoDB conditional writes on Lambda.
#[async_trait]
pub trait EventDedup: Send + Sync {
    /// True the first time `(agent, event_id)` is seen.
    async fn first_seen(&self, agent: &str, event_id: &str) -> bool;
}

#[derive(Default)]
pub struct MemDedup(Mutex<VecDeque<String>>);

#[async_trait]
impl EventDedup for MemDedup {
    async fn first_seen(&self, agent: &str, event_id: &str) -> bool {
        let key = format!("{agent}/{event_id}");
        let mut seen = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if seen.iter().any(|s| *s == key) {
            return false;
        }
        seen.push_back(key);
        while seen.len() > 2048 {
            seen.pop_front();
        }
        true
    }
}

/// Work that must not run inside a request (a Lambda freezes once it responds): handed to a queue instead of `tokio::spawn`.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TurnOp {
    Introduce { from: String, to: String },
    Ambient { agent: String },
}

#[async_trait]
pub trait TurnSink: Send + Sync {
    async fn enqueue(&self, op: TurnOp) -> Result<(), String>;
}

pub struct AppState {
    pub game: Game,
    pub config: Config,
    pub primary_brain: Arc<dyn Brain>,
    pub offline: OfflineBrain,
    pub presenter_hash: String,
    pub tx: broadcast::Sender<Event>,
    pub dedup: Arc<dyn EventDedup>,
    /// Present on Lambda: background turns go to SQS instead of `tokio::spawn`.
    pub turns: Option<Arc<dyn TurnSink>>,
    /// True on AWS: no SSE, no long-running demo task, no in-process scheduler.
    pub cloud: bool,
    pub next_due: Mutex<HashMap<String, (i64, i64)>>,
    pub failed_auth: Mutex<VecDeque<i64>>,
}

pub fn hash_token(t: &str) -> String {
    format!("{:x}", Sha256::digest(t.as_bytes()))
}

/// Constant-time comparison of two hex digests.
pub fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn new_token() -> String {
    let bytes: [u8; 24] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl AppState {
    /// The brain for new decisions: the presenter's offline / cloud switches win over the configured brain.
    pub fn brain(&self) -> &dyn Brain {
        let cfg = self.game.lock().world.config.clone();
        if cfg.offline_mode || !cfg.cloud_enabled || !cfg.enabled {
            &self.offline
        } else {
            self.primary_brain.as_ref()
        }
    }

    pub fn presenter(&self, id: &str) -> Actor {
        Actor::Presenter(id.to_string())
    }
}

// ---------------------------------------------------------------- persistence

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self { dir: dir.to_path_buf() })
    }
    fn world_path(&self) -> PathBuf {
        self.dir.join("world.json")
    }
    pub fn load(&self) -> Option<World> {
        let text = std::fs::read_to_string(self.world_path()).ok()?;
        serde_json::from_str(&text).map_err(|e| tracing::error!("world.json is corrupt, starting fresh: {e}")).ok()
    }
    /// Atomic write: temp file then rename, so a crash never leaves a half-written snapshot.
    pub fn save(&self, world: &World) -> std::io::Result<()> {
        let tmp = self.dir.join("world.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(world).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, self.world_path())
    }
    pub fn append_audit(&self, entry: &Value) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("audit.jsonl")) {
            let _ = writeln!(f, "{entry}");
        }
    }
    /// Reads or creates the HMAC secret used for public profile ids.
    pub fn secret(&self) -> Vec<u8> {
        let path = self.dir.join("secret.key");
        if let Ok(s) = std::fs::read_to_string(&path) {
            return s.trim().as_bytes().to_vec();
        }
        let s = format!("{}{}", new_token(), new_token());
        let _ = std::fs::write(&path, &s);
        s.into_bytes()
    }
}
