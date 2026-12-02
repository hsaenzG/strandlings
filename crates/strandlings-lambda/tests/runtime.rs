//! The AgentCore Runtime contract (HTTP protocol) and the one-creature-one-session rule.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use strandlings_lambda::agentcore::session_id_for;
use strandlings_lambda::runtime_server::{TurnRunner, router};
use strandlings_server::state::TurnOp;
use tower::ServiceExt;

/// Records every turn, can fail on demand, and detects overlapping turns.
struct Fake {
    seen: std::sync::Mutex<Vec<TurnOp>>,
    running: AtomicUsize,
    max_running: AtomicUsize,
    fail: bool,
}

#[async_trait::async_trait]
impl TurnRunner for Fake {
    async fn run(&self, op: &TurnOp) -> Result<String, String> {
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_running.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.running.fetch_sub(1, Ordering::SeqCst);
        self.seen.lock().unwrap().push(op.clone());
        if self.fail { Err("model unavailable".into()) } else { Ok(format!("done {op:?}")) }
    }
}

fn fake(fail: bool) -> Arc<Fake> {
    Arc::new(Fake { seen: Default::default(), running: AtomicUsize::new(0), max_running: AtomicUsize::new(0), fail })
}

async fn send(app: axum::Router, method: &str, path: &str, body: &str) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn ping_reports_healthy_without_resetting_the_idle_timer() {
    let (s, v) = send(router(fake(false)), "GET", "/ping", "").await;
    assert_eq!((s, v["status"].clone()), (StatusCode::OK, json!("Healthy")));
    assert!(v.get("time_of_last_update").is_none(), "setting it on every ping would stop idle sessions from being released");
}

#[tokio::test]
async fn invocations_run_the_turn_and_report_the_summary() {
    let f = fake(false);
    let (s, v) = send(router(f.clone()), "POST", "/invocations", r#"{"op":"ambient","agent":"byte-001"}"#).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], json!(true));
    assert!(v["summary"].as_str().unwrap().contains("byte-001"));
    assert_eq!(f.seen.lock().unwrap().as_slice(), [TurnOp::Ambient { agent: "byte-001".into() }]);
    let (s, _) = send(router(f.clone()), "POST", "/invocations", r#"{"op":"introduce","from":"byte-001","to":"nova-001"}"#).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn bad_input_is_rejected_and_failures_are_reported_as_errors() {
    let f = fake(false);
    for bad in ["", "not json", r#"{"op":"delete_everything"}"#, r#"{"op":"ambient"}"#] {
        let (s, v) = send(router(f.clone()), "POST", "/invocations", bad).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad:?}: {v}");
        assert_eq!(v["ok"], json!(false));
    }
    assert!(f.seen.lock().unwrap().is_empty(), "nothing runs for an unreadable request");
    let big = format!(r#"{{"op":"ambient","agent":"{}"}}"#, "x".repeat(40_000));
    let (s, _) = send(router(f.clone()), "POST", "/invocations", &big).await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE, "request bodies are capped");
    // a failing turn is a 500, which the forwarder turns into an SQS retry
    let (s, v) = send(router(fake(true)), "POST", "/invocations", r#"{"op":"ambient","agent":"byte-001"}"#).await;
    assert_eq!((s, v["ok"].clone()), (StatusCode::INTERNAL_SERVER_ERROR, json!(false)));
    assert_eq!(v["error"], json!("model unavailable"));
}

#[tokio::test]
async fn turns_never_overlap_inside_one_microvm() {
    let f = fake(false);
    let app = router(f.clone());
    let mut set = tokio::task::JoinSet::new();
    for i in 0..6 {
        let app = app.clone();
        set.spawn(async move { send(app, "POST", "/invocations", &format!(r#"{{"op":"ambient","agent":"c-{i}"}}"#)).await });
    }
    while let Some(r) = set.join_next().await {
        assert_eq!(r.unwrap().0, StatusCode::OK);
    }
    assert_eq!(f.max_running.load(Ordering::SeqCst), 1, "the shared engine world is swapped per turn, so turns are serialized");
    assert_eq!(f.seen.lock().unwrap().len(), 6);
}

#[test]
fn one_creature_gets_one_stable_valid_session_id() {
    let a = session_id_for(&TurnOp::Ambient { agent: "byte-001".into() });
    assert_eq!(a, session_id_for(&TurnOp::Ambient { agent: "byte-001".into() }), "stable, so a creature's turns share a microVM while it is warm");
    assert_eq!(a, session_id_for(&TurnOp::Introduce { from: "byte-001".into(), to: "nova-001".into() }), "an introduction runs in the session of the creature that speaks");
    assert_ne!(a, session_id_for(&TurnOp::Ambient { agent: "nova-001".into() }), "different creatures never share a microVM");
    for id in ["a", "ab", "x".repeat(24).as_str()] {
        let s = session_id_for(&TurnOp::Ambient { agent: id.into() });
        assert!(s.len() >= 33, "AgentCore requires at least 33 characters, got {} for {id:?}", s.len());
        assert!(s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "{s}");
    }
    assert!(!session_id_for(&TurnOp::Ambient { agent: "../etc;drop".into() }).contains(['/', ';', '.']), "untrusted ids are cleaned");
}
