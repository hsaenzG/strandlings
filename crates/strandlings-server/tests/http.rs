use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use strandlings_agent::ManualClock;
use strandlings_core::model::Source;
use strandlings_server::state::{AppState, Config};
use strandlings_server::{api, build_state};
use tower::ServiceExt;

const PRESENTER: &str = "test-presenter-token";

struct App {
    router: Router,
    st: Arc<AppState>,
    clock: Arc<ManualClock>,
}

fn app() -> App {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::temp_dir().join(format!("strandlings-http-{}-{}", std::process::id(), rand_suffix()));
    let cfg = Config {
        addr: "127.0.0.1:0".into(),
        data_dir: dir,
        web_dir: root.join("web"),
        assets_dir: root.join("assets"),
        base_url: "http://localhost:8787".into(),
        locale: "en".into(),
        brain: "offline".into(),
        model: "none".into(),
        presenter_token: PRESENTER.into(),
        demo_mode: true,
        pace_ms: 0,
    };
    let clock = ManualClock::new(1_800_000_000_000);
    let (st, _store) = build_state(cfg, clock.clone());
    App { router: api::router(st.clone()), st, clock }
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::SeqCst)
}

impl App {
    async fn req(&self, method: Method, path: &str, headers: &[(&str, &str)], body: Option<Value>) -> (StatusCode, Value, axum::http::HeaderMap) {
        let mut b = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let body = match body {
            Some(v) => {
                b = b.header("content-type", "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let res = self.router.clone().oneshot(b.body(body).unwrap()).await.unwrap();
        let (parts, body) = res.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes();
        let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (parts.status, v, parts.headers)
    }
    async fn raw(&self, path: &str) -> (StatusCode, Vec<u8>) {
        let res = self.router.clone().oneshot(Request::builder().uri(path).body(Body::empty()).unwrap()).await.unwrap();
        let s = res.status();
        (s, res.into_body().collect().await.unwrap().to_bytes().to_vec())
    }
    async fn admin(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let auth = format!("Bearer {PRESENTER}");
        let (s, v, _) = self.req(method, &format!("/api/admin{path}"), &[("authorization", &auth)], body).await;
        (s, v)
    }
    async fn register(&self, id: &str, personality: &str) -> (String, String) {
        let (s, v) = self.admin(Method::POST, "/devices", Some(json!({"agent_id": id, "personality": personality}))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        (v["device_token"].as_str().unwrap().to_string(), v["owner_token"].as_str().unwrap().to_string())
    }
    async fn device(&self, id: &str, tok: &str, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (s, v, _) = self.req(method, &format!("/api/device/{id}{path}"), &[("x-device-token", tok)], body).await;
        (s, v)
    }
    async fn owner(&self, id: &str, tok: &str, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (s, v, _) = self.req(method, &format!("/api/owner/{id}{path}"), &[("x-owner-token", tok)], body).await;
        (s, v)
    }
}

#[tokio::test]
async fn admin_endpoints_require_the_presenter_token_and_failures_are_audited() {
    let a = app();
    let (s, _, _) = a.req(Method::GET, "/api/admin/devices", &[], None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = a.req(Method::POST, "/api/admin/devices", &[("authorization", "Bearer wrong")], Some(json!({"agent_id": "byte-001", "personality": "curious"}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(a.st.game.lock().world.audit.iter().any(|e| e.action == "presenter_auth_failed" && !e.ok));
    assert!(a.st.game.lock().world.strandlings.is_empty(), "nothing was registered");
    // brute force is throttled
    for _ in 0..12 {
        a.req(Method::GET, "/api/admin/devices", &[("authorization", "Bearer nope")], None).await;
    }
    let (s, v) = a.admin(Method::GET, "/devices", None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
}

#[tokio::test]
async fn registration_assigns_unique_serials_and_tokens_are_shown_once() {
    let a = app();
    let (_, v) = a.admin(Method::POST, "/devices", Some(json!({"agent_id": "byte-001", "personality": "curious"}))).await;
    assert_eq!(v["serial_number"], "GEN-0001");
    assert_eq!(v["device_token"].as_str().unwrap().len(), 48);
    let (s, v) = a.admin(Method::POST, "/devices", Some(json!({"agent_id": "kern-001", "personality": "sarcastic", "serial": "GEN-0001"}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    let (_, list) = a.admin(Method::GET, "/devices", None).await;
    assert!(!list.to_string().contains("token"), "listing never shows credentials");
}

#[tokio::test]
async fn device_tokens_are_per_device_and_awakening_runs_once() {
    let a = app();
    let (bt, _) = a.register("byte-001", "curious").await;
    let (kt, _) = a.register("kern-001", "sarcastic").await;
    let (s, _) = a.device("byte-001", &kt, Method::POST, "/activate", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "another device's token must not work");
    let (s, _) = a.device("byte-001", "", Method::GET, "/commands", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, v) = a.device("byte-001", &bt, Method::POST, "/activate", None).await;
    assert_eq!((s, v["first_time"].clone()), (StatusCode::OK, json!(true)), "{v}");
    assert_eq!(v["greeting_source"], "offline");
    let (_, v2) = a.device("byte-001", &bt, Method::POST, "/activate", None).await;
    assert_eq!(v2["first_time"], json!(false));
    let (_, cmds) = a.device("byte-001", &bt, Method::GET, "/commands?after=0", None).await;
    let awaken = cmds["commands"].as_array().unwrap().iter().filter(|c| c["actions"][0]["type"] == "PLAY_AWAKENING").count();
    assert_eq!(awaken, 1);
    // acknowledging removes the commands; hardware execution is observable
    let seq = cmds["commands"].as_array().unwrap().iter().map(|c| c["seq"].as_u64().unwrap()).max().unwrap();
    let (_, ack) = a.device("byte-001", &bt, Method::POST, "/ack", Some(json!({"seq": seq}))).await;
    assert!(ack["acked"].as_u64().unwrap() >= 2);
    assert!(a.st.game.lock().world.events.iter().any(|e| e.kind == "command_acked"));
}

#[tokio::test]
async fn duplicate_device_events_are_ignored_and_invalid_envelopes_rejected() {
    let a = app();
    let (bt, _) = a.register("byte-001", "curious").await;
    a.device("byte-001", &bt, Method::POST, "/activate", None).await;
    let ev = |id: &str| json!({"schema_version": 1, "event_id": id, "device_id": "byte-001", "event_type": "BUTTON_PRESSED", "timestamp": 1, "payload": {"button": "middle"}});
    let (_, v) = a.device("byte-001", &bt, Method::POST, "/events", Some(ev("e-1"))).await;
    assert_eq!(v["interactions"], 1);
    let (_, v) = a.device("byte-001", &bt, Method::POST, "/events", Some(ev("e-1"))).await;
    assert_eq!(v["duplicate"], true);
    assert_eq!(a.st.game.lock().get("byte-001").unwrap().stats.interactions, 1, "a retry did not count twice");
    let mut bad = ev("e-2");
    bad["device_id"] = json!("someone-else");
    assert_eq!(a.device("byte-001", &bt, Method::POST, "/events", Some(bad)).await.0, StatusCode::BAD_REQUEST);
    let mut bad = ev("e-3");
    bad["schema_version"] = json!(99);
    assert_eq!(a.device("byte-001", &bt, Method::POST, "/events", Some(bad)).await.0, StatusCode::BAD_REQUEST);
    let huge = json!({"schema_version": 1, "event_id": "x".repeat(70_000), "device_id": "byte-001", "event_type": "HEARTBEAT", "timestamp": 1, "payload": {}});
    assert!(a.device("byte-001", &bt, Method::POST, "/events", Some(huge)).await.0.is_client_error(), "oversized bodies are refused");
}

async fn two_friends(a: &App) -> ((String, String), (String, String)) {
    let b = a.register("byte-001", "curious").await;
    let n = a.register("nova-001", "energetic").await;
    for (id, t) in [("byte-001", &b.0), ("nova-001", &n.0)] {
        a.device(id, t, Method::POST, "/activate", None).await;
    }
    let (s, v) = a.admin(Method::POST, "/proximity", Some(json!({"a": "byte-001", "b": "nova-001"}))).await;
    assert_eq!((s, v["friends"].clone()), (StatusCode::OK, json!(true)), "{v}");
    (b, n)
}

#[tokio::test]
async fn full_genesis_flow_over_http_and_dashboard_shows_it_without_private_data() {
    let a = app();
    let (b, n) = two_friends(&a).await;
    a.clock.advance(5_000);
    let (s, v) = a.admin(Method::POST, "/quests/trigger", Some(json!({"a": "byte-001", "b": "nova-001", "template": "first-encounter", "autoplay": true}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["quest"]["state"], "completed", "{v}");
    let (_, state) = a.req(Method::GET, "/api/state", &[], None).await.1.pipe_ok();
    assert_eq!(state["totals"]["activated"], 2);
    assert_eq!(state["totals"]["friendships"], 1);
    assert_eq!(state["totals"]["quests_completed"], 1);
    let text = state.to_string();
    for secret in [&b.0, &b.1, &n.0, &n.1] {
        assert!(!text.contains(secret.as_str()), "dashboard leaked a token");
    }
    assert!(!text.contains("token_hash") && !text.contains("event_memories"));
    // hardware commands for the synchronized celebration were queued for both devices
    for (id, t) in [("byte-001", &b.0), ("nova-001", &n.0)] {
        let (_, c) = a.device(id, t, Method::GET, "/commands", None).await;
        assert!(c["commands"].as_array().unwrap().iter().any(|c| c["actions"][0]["type"] == "CELEBRATE"));
    }
}

trait PipeOk {
    fn pipe_ok(self) -> (StatusCode, Value);
}
impl PipeOk for Value {
    fn pipe_ok(self) -> (StatusCode, Value) {
        (StatusCode::OK, self)
    }
}

#[tokio::test]
async fn devices_play_their_own_half_of_the_challenge_over_the_device_api() {
    let a = app();
    let (b, n) = two_friends(&a).await;
    let (_, q) = a.admin(Method::POST, "/quests/trigger", Some(json!({"a": "byte-001", "b": "nova-001", "template": "first-encounter"}))).await;
    assert_eq!(q["quest"]["state"], "active", "{q}");
    let qid = q["quest"]["id"].as_str().unwrap().to_string();
    let (_, cb) = a.device("byte-001", &b.0, Method::GET, &format!("/quest/{qid}/clue"), None).await;
    let (_, cn) = a.device("nova-001", &n.0, Method::GET, &format!("/quest/{qid}/clue"), None).await;
    assert_eq!(cb["clue"].as_array().unwrap().len() + cn["clue"].as_array().unwrap().len(), 4);
    assert!(!cb.to_string().contains(cn["clue"][0][1].as_str().unwrap()) || cb["clue"][0][1] == cn["clue"][0][1], "each device sees only its own steps (symbols may coincide)");
    let seq = a.st.game.lock().world.quests[&qid].sequence.clone();
    for (i, sym) in seq.iter().enumerate() {
        let (id, t) = if i % 2 == 0 { ("byte-001", &b.0) } else { ("nova-001", &n.0) };
        let (s, v) = a.device(id, t, Method::POST, &format!("/quest/{qid}/submit"), Some(json!({"step": i, "symbol": sym}))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    assert_eq!(a.st.game.lock().totals().quests_completed, 1);
    // a third device cannot read or submit someone else's clue
    let k = a.register("kern-001", "sarcastic").await;
    assert!(!a.device("kern-001", &k.0, Method::GET, &format!("/quest/{qid}/clue"), None).await.0.is_success());
    assert!(!a.device("kern-001", &k.0, Method::POST, &format!("/quest/{qid}/submit"), Some(json!({"step": 0, "symbol": "left"}))).await.0.is_success());
}

#[tokio::test]
async fn public_passport_requires_consent_and_cards_require_approval_of_the_exact_preview() {
    let a = app();
    let (b, _n) = two_friends(&a).await;
    let pid = a.st.game.lock().public_id("byte-001").unwrap();
    assert_eq!(a.raw(&format!("/api/public/{pid}")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(a.raw(&format!("/p/{pid}")).await.0, StatusCode::NOT_FOUND);
    // a device token is not an owner token
    assert!(!a.owner("byte-001", &b.0, Method::POST, "/consent", Some(json!({"consent": true}))).await.0.is_success());
    // previews need consent first
    let (s, _, _) = a.req(Method::GET, "/api/owner/byte-001/card/square", &[("x-owner-token", &b.1)], None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, v) = a.owner("byte-001", &b.1, Method::POST, "/consent", Some(json!({"consent": true}))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["public_link"].as_str().unwrap().ends_with(&pid));
    let (s, body) = a.raw(&format!("/api/public/{pid}")).await;
    assert_eq!(s, StatusCode::OK);
    let text = String::from_utf8(body).unwrap();
    for secret in [&b.0, &b.1] {
        assert!(!text.contains(secret.as_str()));
    }
    assert!(!text.contains("byte-001"), "the public profile does not expose the device id");
    assert_eq!(a.raw(&format!("/p/{pid}")).await.0, StatusCode::OK);
    assert_eq!(a.raw(&format!("/api/public/{pid}/qr.png")).await.0, StatusCode::OK);
    assert_eq!(a.raw(&format!("/api/public/{pid}/qr.svg")).await.0, StatusCode::OK);
    // not approved yet: not public
    assert_eq!(a.raw(&format!("/api/public/{pid}/card/square.png")).await.0, StatusCode::NOT_FOUND);
    let (s, _, h) = a.req(Method::GET, "/api/owner/byte-001/card/square", &[("x-owner-token", &b.1)], None).await;
    assert_eq!(s, StatusCode::OK);
    let hash = h.get("x-card-sha256").unwrap().to_str().unwrap().to_string();
    let (s, _) = a.owner("byte-001", &b.1, Method::POST, "/card/square/approve", Some(json!({"sha256": "0".repeat(64)}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "approving something other than the preview is refused");
    let (s, v) = a.owner("byte-001", &b.1, Method::POST, "/card/square/approve", Some(json!({"sha256": hash}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["published_automatically"], false);
    let (s, png) = a.raw(&format!("/api/public/{pid}/card/square.png")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(&png[..4], b"\x89PNG");
    // changing the outfit invalidates the approval
    a.admin(Method::POST, "/devices/byte-001/grant", Some(json!({"item_id": "golden-bow-tie"}))).await;
    a.owner("byte-001", &b.1, Method::POST, "/equip", Some(json!({"item_id": "golden-bow-tie"}))).await;
    assert_eq!(a.raw(&format!("/api/public/{pid}/card/square.png")).await.0, StatusCode::CONFLICT);
    // revoking consent kills every public URL
    a.owner("byte-001", &b.1, Method::POST, "/consent", Some(json!({"consent": false}))).await;
    assert_eq!(a.raw(&format!("/api/public/{pid}")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(a.raw(&format!("/api/public/{pid}/qr.png")).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn presenter_controls_are_authorized_audited_and_effective() {
    let a = app();
    let (_bt, _) = a.register("byte-001", "curious").await;
    let (s, v) = a.admin(Method::POST, "/config", Some(json!({"cloud_enabled": false, "offline_mode": true, "frequency": "high", "max_inferences_per_device_per_hour": 3}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["cloud_enabled"].clone(), v["offline_mode"].clone(), v["frequency"].clone()), (json!(false), json!(true), json!("high")));
    assert_eq!(a.st.brain().name(), "offline", "kill switch routes every decision to the rules");
    assert!(a.admin(Method::POST, "/devices/byte-001/grant", Some(json!({"item_id": "genesis-crown"}))).await.0.is_client_error(), "not awakened yet");
    let (s, _) = a.admin(Method::POST, "/devices/byte-001/activate", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(a.admin(Method::POST, "/devices/byte-001/grant", Some(json!({"item_id": "genesis-crown"}))).await.1["granted"], true);
    assert_eq!(a.admin(Method::POST, "/devices/byte-001/reset", None).await.0, StatusCode::OK);
    assert!(a.st.game.lock().get("byte-001").unwrap().awakened_at.is_none());
    a.admin(Method::POST, "/demo-mode", Some(json!({"on": false}))).await;
    assert!(!a.admin(Method::POST, "/devices/byte-001/reset", None).await.0.is_success(), "resets are blocked outside demo mode");
    let (_, audit) = a.admin(Method::GET, "/audit", None).await;
    let actions: Vec<&str> = audit["audit"].as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    for expected in ["register_device", "configure_autonomy", "activate_awakening", "grant_item", "reset_device", "set_demo_mode"] {
        assert!(actions.contains(&expected), "audit is missing {expected}: {actions:?}");
    }
}

#[tokio::test]
async fn owner_wardrobe_beats_the_agent_and_exchanges_need_human_approval() {
    let a = app();
    let (b, n) = two_friends(&a).await;
    a.admin(Method::POST, "/devices/byte-001/grant", Some(json!({"item_id": "golden-bow-tie"}))).await;
    a.admin(Method::POST, "/devices/nova-001/grant", Some(json!({"item_id": "agent-builder-backpack"}))).await;
    let (s, _) = a.owner("byte-001", &b.1, Method::POST, "/equip", Some(json!({"item_id": "golden-bow-tie"}))).await;
    assert_eq!(s, StatusCode::OK);
    let now = a.st.game.now();
    assert!(a.st.game.lock().equip(&strandlings_core::model::Actor::Agent("byte-001".into()), "byte-001", "golden-bow-tie", now).is_err(), "the human choice locks the outfit against the agent");
    let id = {
        let now = a.st.game.now();
        a.st.game.lock().propose_exchange(&strandlings_core::model::Actor::Agent("byte-001".into()), "byte-001", "golden-bow-tie", "nova-001", "agent-builder-backpack", now).unwrap()
    };
    assert!(!a.owner("byte-001", &n.1, Method::POST, &format!("/exchange/{id}/approve"), None).await.0.is_success(), "a non-party cannot approve");
    let (_, v1) = a.owner("byte-001", &b.1, Method::POST, &format!("/exchange/{id}/approve"), None).await;
    assert_eq!(v1["state"], "proposed");
    let (_, v2) = a.owner("nova-001", &n.1, Method::POST, &format!("/exchange/{id}/approve"), None).await;
    assert_eq!(v2["state"], "completed");
    assert!(a.st.game.lock().get("nova-001").unwrap().owns("golden-bow-tie"));
}

#[tokio::test]
async fn responses_carry_security_headers_and_the_static_pages_are_served() {
    let a = app();
    let (s, _, h) = a.req(Method::GET, "/api/state", &[], None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h.get("x-content-type-options").unwrap(), "nosniff");
    assert!(h.get("content-security-policy").unwrap().to_str().unwrap().contains("script-src 'self'"));
    for page in ["/", "/dashboard.html", "/sim.html", "/owner.html", "/style.css", "/dashboard.js", "/lib/sprites.js", "/assets/sprites.json", "/assets/font5x7.json"] {
        assert_eq!(a.raw(page).await.0, StatusCode::OK, "{page}");
    }
    assert!(a.raw("/api/admin/devices").await.0 == StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn state_survives_a_restart() {
    let a = app();
    a.register("byte-001", "curious").await;
    a.admin(Method::POST, "/devices/byte-001/activate", None).await;
    let world = a.st.game.lock().world.clone();
    let store = strandlings_server::state::Store::new(&a.st.config.data_dir).unwrap();
    store.save(&world).unwrap();
    let (st2, _) = build_state(a.st.config.clone(), ManualClock::new(1_800_000_100_000));
    let e = st2.game.lock();
    assert_eq!(e.get("byte-001").unwrap().serial_number, "GEN-0001");
    assert!(e.get("byte-001").unwrap().awakened_at.is_some());
    assert!(strandlings_server::state::ct_eq(&e.get("byte-001").unwrap().device_token_hash, &world.strandlings["byte-001"].device_token_hash), "device auth survives restarts");
}

#[tokio::test]
async fn runner_world_is_created_once_progress_unlocks_in_order_and_the_owner_can_change_the_theme() {
    let a = app();
    let (bt, ot) = a.register("byte-001", "curious").await;
    let (st, _) = a.device("byte-001", &bt, Method::POST, "/runner/open", None).await;
    assert_ne!(st, StatusCode::OK, "a creature that has not hatched has no runner world yet");
    a.device("byte-001", &bt, Method::POST, "/activate", None).await;

    let (s, v) = a.device("byte-001", &bt, Method::POST, "/runner/open", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["created"], json!(true));
    let title = v["pack"]["title"].clone();
    assert_eq!(v["pack"]["levels"].as_array().unwrap().len(), 5);
    assert_eq!(v["pack"]["cleared"], json!([false, false, false, false, false]));
    let speeds: Vec<i64> = v["pack"]["levels"].as_array().unwrap().iter().map(|l| l["speed"].as_i64().unwrap()).collect();
    assert!(speeds.windows(2).all(|w| w[1] > w[0]), "speed rises: {speeds:?}");
    let (_, again) = a.device("byte-001", &bt, Method::POST, "/runner/open", None).await;
    assert_eq!((again["created"].clone(), again["pack"]["title"].clone()), (json!(false), title), "the world is created once");

    // progress: screen 2 is locked until screen 1 is cleared; a badge cannot report someone else's run
    let (s, _) = a.device("byte-001", &bt, Method::POST, "/runner/result", Some(json!({"level": 1, "cleared": true}))).await;
    assert_ne!(s, StatusCode::OK);
    let (s, r) = a.device("byte-001", &bt, Method::POST, "/runner/result", Some(json!({"level": 0, "cleared": false, "progress": 55}))).await;
    assert_eq!((s, r["best_pct"][0].clone()), (StatusCode::OK, json!(55)), "{r}");
    let (_, r) = a.device("byte-001", &bt, Method::POST, "/runner/result", Some(json!({"level": 0, "cleared": true}))).await;
    assert_eq!(r["cleared"][0], json!(true));
    assert!(r["achievements"].as_array().unwrap().contains(&json!("first-dash")), "{r}");
    let k = a.register("kern-001", "sarcastic").await;
    let (s, _) = a.device("byte-001", &k.0, Method::POST, "/runner/result", Some(json!({"level": 1, "cleared": true}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // the owner tells the world what they like: new theme, progress is kept
    let (s, t) = a.owner("byte-001", &ot, Method::POST, "/runner", Some(json!({"tastes": "I love space and stars"}))).await;
    assert_eq!(s, StatusCode::OK, "{t}");
    assert_eq!((t["skin"].clone(), t["levels"][0]["background"].clone()), (json!("crystals"), json!("space")));
    let (_, p) = a.device("byte-001", &bt, Method::POST, "/runner/open", None).await;
    assert_eq!(p["pack"]["cleared"][0], json!(true), "progress survives a new theme");
    // the presenter can also create a world (audited)
    let (s, _) = a.admin(Method::POST, "/devices/byte-001/runner", Some(json!({"tastes": "desert"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(a.st.game.lock().world.audit.iter().any(|e| e.action == "create_runner_world"));
}

#[tokio::test]
async fn a_software_partner_lets_one_badge_finish_a_relay_quest_alone() {
    let a = app();
    let (b, _n) = two_friends(&a).await;
    let (s, q) = a.admin(Method::POST, "/quests/trigger", Some(json!({"a": "byte-001", "b": "nova-001", "template": "first-encounter", "auto": ["nova-001"]}))).await;
    assert_eq!(s, StatusCode::OK, "{q}");
    let qid = q["quest"]["id"].as_str().unwrap().to_string();
    assert_eq!(q["quest"]["auto_players"], json!(["nova-001"]));
    let (_, clue) = a.device("byte-001", &b.0, Method::GET, &format!("/quest/{qid}/clue"), None).await;
    let mine: Vec<(u64, String)> = clue["clue"].as_array().unwrap().iter().map(|c| (c[0].as_u64().unwrap(), c[1].as_str().unwrap().to_string())).collect();
    assert_eq!(mine.len(), 2);
    for (step, sym) in mine {
        let (s, v) = a.device("byte-001", &b.0, Method::POST, &format!("/quest/{qid}/submit"), Some(json!({"step": step, "symbol": sym}))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    assert_eq!(a.st.game.lock().totals().quests_completed, 1, "the partner played its own steps");
}

#[tokio::test]
async fn an_outfit_can_be_taken_off_from_the_badge_and_the_owner_app_and_a_human_lock_applies() {
    let a = app();
    let (bt, ot) = a.register("byte-001", "curious").await;
    a.device("byte-001", &bt, Method::POST, "/activate", None).await;
    let (s, _) = a.admin(Method::POST, "/devices/byte-001/grant", Some(json!({"item_id": "genesis-crown"}))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, st0) = a.device("byte-001", &bt, Method::GET, "/state", None).await;
    let inv: Vec<String> = st0["inventory"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    assert!(inv.contains(&"genesis-crown".to_string()), "{inv:?}");
    let (s, _) = a.device("byte-001", &bt, Method::POST, "/equip", Some(json!({"item_id": "genesis-crown"}))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, st1) = a.device("byte-001", &bt, Method::GET, "/state", None).await;
    assert_eq!(st1["equipped"]["head"], "genesis-crown");

    let (s, v) = a.device("byte-001", &bt, Method::POST, "/unequip", Some(json!({"slot": "head"}))).await;
    assert_eq!((s, v["unequipped"].clone()), (StatusCode::OK, json!("head")), "{v}");
    let (_, st2) = a.device("byte-001", &bt, Method::GET, "/state", None).await;
    assert!(st2["equipped"].get("head").is_none(), "{st2}");
    let (_, cmds) = a.device("byte-001", &bt, Method::GET, "/commands?after=0", None).await;
    assert!(cmds["commands"].as_array().unwrap().iter().any(|c| c["actions"][0]["type"] == "EQUIP_ITEM" && c["actions"][0]["item_id"].is_null()), "the badge is told to clear the slot");
    // taking off an empty slot is harmless, and another device's token is rejected
    let (s, _) = a.device("byte-001", &bt, Method::POST, "/unequip", Some(json!({"slot": "head"}))).await;
    assert_eq!(s, StatusCode::OK);
    let k = a.register("kern-001", "sarcastic").await;
    let (s, _) = a.device("byte-001", &k.0, Method::POST, "/unequip", Some(json!({"slot": "head"}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // the owner app can do the same
    a.owner("byte-001", &ot, Method::POST, "/equip", Some(json!({"item_id": "genesis-crown"}))).await;
    let (s, _) = a.owner("byte-001", &ot, Method::POST, "/unequip", Some(json!({"slot": "head"}))).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn the_presenter_can_tell_one_creature_to_dance_wave_or_sleep() {
    let a = app();
    a.register("byte-001", "curious").await;
    assert!(!a.admin(Method::POST, "/devices/byte-001/activity", Some(json!({"activity": "dance"}))).await.0.is_success(), "needs an awakened creature");
    assert_eq!(a.admin(Method::POST, "/devices/byte-001/activate", None).await.0, StatusCode::OK);
    for act in ["dance", "wave_at_nearby", "sleep"] {
        let (s, v) = a.admin(Method::POST, "/devices/byte-001/activity", Some(json!({"activity": act}))).await;
        assert_eq!(s, StatusCode::OK, "{act}: {v}");
        let cur = a.st.game.lock().get("byte-001").unwrap().activity.clone().unwrap();
        assert_eq!((cur.activity.as_str(), cur.source), (act, Source::Presenter));
    }
    let (s, _) = a.admin(Method::POST, "/devices/byte-001/activity", Some(json!({"activity": "moonwalk"}))).await;
    assert!(s.is_client_error(), "unknown activities are rejected");
    // without the presenter token nothing happens
    let (s, _, _) = a.req(Method::POST, "/api/admin/devices/byte-001/activity", &[], Some(json!({"activity": "dance"}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (_, audit) = a.admin(Method::GET, "/audit", None).await;
    let actions: Vec<&str> = audit["audit"].as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    assert!(actions.contains(&"start_activity"), "{actions:?}");
}
