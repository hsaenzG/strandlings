//! Request handling shared by the API Lambda and the tests: load the scope, run the existing axum router
//! against the deterministic engine, commit the differences, retry on a conflict.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderName, HeaderValue, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use strandlings_server::state::AppState;
use tokio::sync::Mutex;
use tower::ServiceExt;

use crate::scope::scope_for;
use crate::store::{Store, StoreError};

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    fn json(status: StatusCode, v: Value) -> Self {
        Self { status: status.as_u16(), headers: vec![("content-type".into(), "application/json".into())], body: v.to_string().into_bytes() }
    }
}

pub struct ApiCtx {
    pub store: Arc<Store>,
    pub st: Arc<AppState>,
    router: Router,
    /// One request at a time per Lambda instance: the engine is a single in-memory world per request.
    gate: Mutex<()>,
}

const ATTEMPTS: usize = 4;

impl ApiCtx {
    pub fn new(store: Arc<Store>, st: Arc<AppState>) -> Self {
        let router = strandlings_server::api::router(st.clone());
        Self { store, st, router, gate: Mutex::new(()) }
    }

    pub async fn serve(&self, method: &str, uri: &str, headers: &[(String, String)], body: Vec<u8>) -> Reply {
        let path = uri.split('?').next().unwrap_or(uri);
        let json_body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let Some(scope) = scope_for(method, path, &json_body) else {
            return Reply::json(StatusCode::NOT_IMPLEMENTED, json!({"error": "not available on AWS: the dashboard subscribes to AppSync Events"}));
        };
        let _one_at_a_time = self.gate.lock().await;
        let mut last = String::new();
        for attempt in 0..ATTEMPTS {
            let now = self.st.game.now();
            let mut loaded = match self.store.load(&scope, now).await {
                Ok(l) => l,
                Err(StoreError::Conflict(m)) => {
                    last = m;
                    continue;
                }
                Err(StoreError::Other(m)) => {
                    tracing::error!("load failed: {m}");
                    return Reply::json(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": "storage unavailable"}));
                }
            };
            self.st.game.lock().world = loaded.take_world();

            let mut req = Request::builder().method(method).uri(uri);
            for (k, v) in headers {
                if let (Ok(k), Ok(v)) = (HeaderName::try_from(k.as_str()), HeaderValue::from_str(v)) {
                    req = req.header(k, v);
                }
            }
            let Ok(req) = req.body(Body::from(body.clone())) else {
                return Reply::json(StatusCode::BAD_REQUEST, json!({"error": "bad request"}));
            };
            let res = match self.router.clone().oneshot(req).await {
                Ok(r) => r,
                Err(never) => match never {},
            };
            let (parts, rbody) = res.into_parts();
            let bytes = match rbody.collect().await {
                Ok(b) => b.to_bytes().to_vec(),
                Err(e) => {
                    tracing::error!("reading the response failed: {e}");
                    return Reply::json(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": "internal error"}));
                }
            };

            let world = std::mem::take(&mut self.st.game.lock().world);
            match self.store.commit(&loaded, &world, now).await {
                Ok(stats) => {
                    tracing::info!(target: "strandlings::commit", method, path, status = parts.status.as_u16(), ops = stats.ops, events = stats.events, attempt, "committed");
                    return Reply {
                        status: parts.status.as_u16(),
                        headers: parts.headers.iter().filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string()))).collect(),
                        body: bytes,
                    };
                }
                Err(StoreError::Conflict(m)) => {
                    tracing::warn!(target: "strandlings::commit", attempt, "conflict, reloading: {m}");
                    last = m;
                    tokio::time::sleep(Duration::from_millis(20 * (attempt as u64 + 1))).await;
                }
                Err(StoreError::Other(m)) => {
                    tracing::error!("commit failed: {m}");
                    return Reply::json(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": "could not save"}));
                }
            }
        }
        tracing::error!("giving up after {ATTEMPTS} conflicting attempts: {last}");
        Reply::json(StatusCode::CONFLICT, json!({"error": "busy, try again"}))
    }
}
