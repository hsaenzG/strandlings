//! The agent turn as an Amazon Bedrock AgentCore Runtime container (HTTP protocol).
//!
//! AgentCore's HTTP contract is `GET /ping` and `POST /invocations` on port 8080. Every `runtimeSessionId` runs in its
//! own microVM, so the forwarder uses one session per creature: one creature, one session. The microVM is only a cache
//! and a place to run: the engine's state stays in DynamoDB (`Store`), because session state is ephemeral by design.

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use strandlings_server::state::TurnOp;
use tokio::sync::Mutex;

use crate::turn::TurnCtx;

/// Anything that can run one queued turn: the Lambda itself, or AgentCore Runtime.
#[async_trait::async_trait]
pub trait TurnRunner: Send + Sync {
    async fn run(&self, op: &TurnOp) -> Result<String, String>;
}

#[async_trait::async_trait]
impl TurnRunner for TurnCtx {
    async fn run(&self, op: &TurnOp) -> Result<String, String> {
        TurnCtx::run(self, op).await
    }
}

pub struct RuntimeState {
    runner: Arc<dyn TurnRunner>,
    /// `TurnCtx` swaps one shared engine world in and out of the store, so turns must not overlap inside a microVM.
    gate: Mutex<()>,
}

pub fn router(runner: Arc<dyn TurnRunner>) -> Router {
    let st = Arc::new(RuntimeState { runner, gate: Mutex::new(()) });
    Router::new()
        .route("/ping", get(ping))
        .route("/invocations", post(invocations))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(st)
}

async fn ping() -> Json<Value> {
    // No `time_of_last_update`: the platform tracks status changes itself and releases idle sessions on time.
    Json(json!({"status": "Healthy"}))
}

async fn invocations(State(st): State<Arc<RuntimeState>>, body: axum::body::Bytes) -> (StatusCode, Json<Value>) {
    let op: TurnOp = match serde_json::from_slice(&body) {
        Ok(op) => op,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"ok": false, "error": format!("unreadable turn: {e}")}))),
    };
    let _one_at_a_time = st.gate.lock().await;
    match st.runner.run(&op).await {
        Ok(summary) => {
            tracing::info!(target: "strandlings::turn", %summary, "turn done");
            (StatusCode::OK, Json(json!({"ok": true, "summary": summary})))
        }
        Err(error) => {
            tracing::error!(target: "strandlings::turn", %error, "turn failed");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"ok": false, "error": error})))
        }
    }
}
