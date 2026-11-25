//! Wiring for the real AWS services: DynamoDB, SQS and SSM, built from the Lambda environment.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use strandlings_agent::{Brain, Game, ModelChoice, OfflineBrain, StrandsBrain, StrandsConfig, SystemClock};
use strandlings_core::{Content, Engine};
use strandlings_server::state::{AppState, Config, EventDedup, TurnOp, TurnSink};
use tokio::sync::broadcast;

use crate::handler::ApiCtx;
use crate::kv::{DynamoKv, Kv, KvItem};
use crate::store::Store;

pub fn env(key: &str) -> Result<String, String> {
    std::env::var(key).map_err(|_| format!("environment variable {key} is not set"))
}

pub fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

/// Event ids seen in the last hour, shared by every Lambda instance through DynamoDB conditional writes.
pub struct KvDedup {
    pub kv: Arc<dyn Kv>,
    pub clock: Arc<dyn strandlings_agent::Clock>,
}

#[async_trait]
impl EventDedup for KvDedup {
    async fn first_seen(&self, agent: &str, event_id: &str) -> bool {
        let ttl = self.clock.now() / 1000 + 3600;
        let item = KvItem::new(format!("DEDUP#{agent}#{event_id}"), "META").with("ttl", ttl.to_string());
        // If the store is unreachable, treat the event as new: a repeated button press is harmless, a lost one is not.
        self.kv.put_if_absent(item).await.unwrap_or(true)
    }
}

/// Background turns go to SQS (never `tokio::spawn`: a Lambda is frozen as soon as it responds).
pub struct SqsSink {
    pub client: aws_sdk_sqs::Client,
    pub queue_url: String,
}

#[async_trait]
impl TurnSink for SqsSink {
    async fn enqueue(&self, op: TurnOp) -> Result<(), String> {
        let body = serde_json::to_string(&op).map_err(|e| e.to_string())?;
        self.client.send_message().queue_url(&self.queue_url).message_body(body).send().await.map(|_| ()).map_err(|e| format!("{e:?}").chars().take(300).collect::<String>())
    }
}

pub async fn ssm_parameter(client: &aws_sdk_ssm::Client, name: &str) -> Result<String, String> {
    let r = client.get_parameter().name(name).with_decryption(true).send().await.map_err(|e| format!("reading SSM parameter {name}: {e:?}").chars().take(300).collect::<String>())?;
    r.parameter().and_then(|p| p.value()).map(String::from).ok_or_else(|| format!("SSM parameter {name} is empty"))
}

pub struct Runtime {
    pub store: Arc<Store>,
    pub st: Arc<AppState>,
    pub kv: Arc<dyn Kv>,
    pub sdk: aws_config::SdkConfig,
}

/// Builds the engine, brain and state for one Lambda instance.
pub async fn runtime_from_env(needs_public_secret: bool, brain_timeout_s: u64) -> Result<Runtime, String> {
    let sdk = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
    let table = env("TABLE_NAME")?;
    let stage = env_or("STAGE", "demo");
    let kv: Arc<dyn Kv> = Arc::new(DynamoKv::new(aws_sdk_dynamodb::Client::new(&sdk), table));
    let ssm = aws_sdk_ssm::Client::new(&sdk);
    let (presenter_hash, secret) = if needs_public_secret {
        (ssm_parameter(&ssm, &env("PRESENTER_TOKEN_HASH_PARAM")?).await?, ssm_parameter(&ssm, &env("PUBLIC_SECRET_PARAM")?).await?.into_bytes())
    } else {
        (String::new(), Vec::new())
    };
    let demo_mode = env_or("STRANDLINGS_DEMO_MODE", if stage == "prod" { "0" } else { "1" }) == "1";
    let store = Arc::new(Store::new(kv.clone(), secret.clone(), demo_mode));
    let content = Arc::new(Content::builtin());
    let game = Game::new(Engine::new(content, secret), Arc::new(SystemClock));
    let model = env_or("MODEL_ID", "us.amazon.nova-lite-v1:0");
    let brain: Arc<dyn Brain> = if env_or("BRAIN", "strands") == "strands" {
        Arc::new(StrandsBrain::new(StrandsConfig { model: ModelChoice::Id(format!("bedrock/{model}")), data_dir: None, timeout: Duration::from_secs(brain_timeout_s) }))
    } else {
        Arc::new(OfflineBrain)
    };
    let queue = std::env::var("AGENT_QUEUE_URL").ok();
    let turns: Option<Arc<dyn TurnSink>> = queue.map(|url| Arc::new(SqsSink { client: aws_sdk_sqs::Client::new(&sdk), queue_url: url }) as Arc<dyn TurnSink>);
    let (tx, _) = broadcast::channel(1);
    let st = Arc::new(AppState {
        game: game.clone(),
        config: Config {
            addr: String::new(),
            data_dir: PathBuf::from("/tmp"),
            web_dir: PathBuf::from("/nonexistent"),
            assets_dir: PathBuf::from("/nonexistent"),
            base_url: env_or("PUBLIC_BASE_URL", ""),
            locale: env_or("DISPLAY_LOCALE", "en"),
            brain: env_or("BRAIN", "strands"),
            model,
            presenter_token: String::new(),
            demo_mode,
            pace_ms: 0,
        },
        primary_brain: brain,
        offline: OfflineBrain,
        presenter_hash,
        tx,
        dedup: Arc::new(KvDedup { kv: kv.clone(), clock: game.clock.clone() }),
        turns,
        cloud: true,
        next_due: Mutex::new(Default::default()),
        failed_auth: Mutex::new(VecDeque::new()),
    });
    Ok(Runtime { store, st, kv, sdk })
}

pub async fn api_ctx_from_env() -> Result<ApiCtx, String> {
    let timeout: u64 = env_or("MODEL_TIMEOUT_S", "9").parse().unwrap_or(9);
    let rt = runtime_from_env(true, timeout).await?;
    Ok(ApiCtx::new(rt.store, rt.st))
}
