//! The serverless runtime against an in-memory DynamoDB twin: many "Lambda instances" (independent engines)
//! sharing one table must behave like one consistent game.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use strandlings_agent::{Brain, Clock, Game, ManualClock, OfflineBrain};
use strandlings_core::model::Actor;
use strandlings_core::{Content, Engine};
use strandlings_lambda::cloud::KvDedup;
use strandlings_lambda::handler::ApiCtx;
use strandlings_lambda::kv::{Kv, KvItem, MemKv};
use strandlings_lambda::store::{Scope, Store};
use strandlings_lambda::tick::tick;
use strandlings_lambda::turn::TurnCtx;
use strandlings_server::state::{AppState, Config, TurnOp, TurnSink, hash_token};
use tokio::sync::broadcast;

const TOKEN: &str = "presenter-secret";
const SECRET: &[u8] = b"public-secret";

struct Rig {
    kv: Arc<MemKv>,
    clock: Arc<ManualClock>,
}

#[derive(Default)]
struct Recorder(Mutex<Vec<TurnOp>>);

#[async_trait]
impl TurnSink for Recorder {
    async fn enqueue(&self, op: TurnOp) -> Result<(), String> {
        self.0.lock().unwrap().push(op);
        Ok(())
    }
}

fn state(rig: &Rig, sink: Option<Arc<dyn TurnSink>>) -> Arc<AppState> {
    let game = Game::new(Engine::new(Arc::new(Content::builtin()), SECRET.to_vec()), rig.clock.clone());
    let (tx, _) = broadcast::channel(1);
    let brain: Arc<dyn Brain> = Arc::new(OfflineBrain);
    Arc::new(AppState {
        game: game.clone(),
        config: Config {
            addr: String::new(),
            data_dir: PathBuf::from("/tmp"),
            web_dir: PathBuf::from("/nonexistent"),
            assets_dir: PathBuf::from("/nonexistent"),
            base_url: "https://web.example".into(),
            locale: "en".into(),
            brain: "offline".into(),
            model: "none".into(),
            presenter_token: String::new(),
            demo_mode: true,
            pace_ms: 0,
        },
        primary_brain: brain,
        offline: OfflineBrain,
        presenter_hash: hash_token(TOKEN),
        tx,
        dedup: Arc::new(KvDedup { kv: rig.kv.clone(), clock: game.clock.clone() }),
        turns: sink,
        cloud: true,
        next_due: Mutex::new(Default::default()),
        failed_auth: Mutex::new(VecDeque::new()),
    })
}

fn store(rig: &Rig) -> Arc<Store> {
    Arc::new(Store::new(rig.kv.clone(), SECRET.to_vec(), true))
}

/// A brand-new Lambda instance (cold start): fresh engine, nothing cached.
fn lambda(rig: &Rig) -> ApiCtx {
    ApiCtx::new(store(rig), state(rig, None))
}

fn rig() -> Rig {
    Rig { kv: Arc::new(MemKv::new()), clock: ManualClock::new(1_800_000_000_000) }
}

async fn call(ctx: &ApiCtx, method: &str, path: &str, headers: &[(&str, &str)], body: Option<Value>) -> (u16, Value) {
    let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let bytes = match body {
        Some(b) => {
            h.push(("content-type".into(), "application/json".into()));
            b.to_string().into_bytes()
        }
        None => vec![],
    };
    let r = ctx.serve(method, path, &h, bytes).await;
    (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
}

async fn admin(ctx: &ApiCtx, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let auth = format!("Bearer {TOKEN}");
    call(ctx, method, &format!("/api/admin{path}"), &[("authorization", &auth)], body).await
}

async fn register(rig: &Rig, id: &str, personality: &str) -> (String, String, String) {
    let (s, v) = admin(&lambda(rig), "POST", "/devices", Some(json!({"agent_id": id, "personality": personality}))).await;
    assert_eq!(s, 200, "{v}");
    (v["serial_number"].as_str().unwrap().into(), v["device_token"].as_str().unwrap().into(), v["owner_token"].as_str().unwrap().into())
}

#[tokio::test]
async fn concurrent_registrations_on_different_instances_get_distinct_serials() {
    let rig = rig();
    let (a, b, c) = (lambda(&rig), lambda(&rig), lambda(&rig));
    let auth = format!("Bearer {TOKEN}");
    let h = [("authorization", auth.as_str())];
    let body = |id: &str| Some(json!({"agent_id": id, "personality": "curious"}));
    let (f1, f2, f3) = (
        call(&a, "POST", "/api/admin/devices", &h, body("byte-001")),
        call(&b, "POST", "/api/admin/devices", &h, body("nova-001")),
        call(&c, "POST", "/api/admin/devices", &h, body("null-001")),
    );
    let ((s1, v1), (s2, v2), (s3, v3)) = tokio::join!(f1, f2, f3);
    let (r1, r2, r3) = (("byte-001", s1, v1), ("nova-001", s2, v2), ("null-001", s3, v3));
    let mut serials = vec![];
    for (id, s, v) in [r1, r2, r3] {
        assert_eq!(s, 200, "{id}: {v}");
        serials.push(v["serial_number"].as_str().unwrap().to_string());
    }
    serials.sort();
    assert_eq!(serials, ["GEN-0001", "GEN-0002", "GEN-0003"], "the database, not the process, guarantees uniqueness");
    let rows = rig.kv.query("SERIALS", None, None, false).await.unwrap();
    assert_eq!(rows.len(), 3);
}

#[tokio::test]
async fn a_full_genesis_run_over_cold_starting_instances() {
    let rig = rig();
    let (_, bt, _) = register(&rig, "byte-001", "curious").await;
    let (_, nt, _) = register(&rig, "nova-001", "energetic").await;
    for (id, t) in [("byte-001", &bt), ("nova-001", &nt)] {
        let (s, v) = call(&lambda(&rig), "POST", &format!("/api/device/{id}/activate"), &[("x-device-token", t)], None).await;
        assert_eq!((s, v["first_time"].clone()), (200, json!(true)), "{v}");
        // the second activation, on yet another instance, never replays the awakening
        let (_, again) = call(&lambda(&rig), "POST", &format!("/api/device/{id}/activate"), &[("x-device-token", t)], None).await;
        assert_eq!(again["first_time"], json!(false));
    }
    rig.clock.advance(5_000);
    let (s, v) = admin(&lambda(&rig), "POST", "/proximity", Some(json!({"a": "byte-001", "b": "nova-001"}))).await;
    assert_eq!((s, v["friends"].clone()), (200, json!(true)), "{v}");
    rig.clock.advance(5_000);
    let (s, v) = admin(&lambda(&rig), "POST", "/quests/trigger", Some(json!({"a": "byte-001", "b": "nova-001", "template": "first-encounter", "autoplay": true}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["quest"]["state"], "completed", "{v}");

    let (_, st) = call(&lambda(&rig), "GET", "/api/state", &[], None).await;
    assert_eq!((st["totals"]["activated"].clone(), st["totals"]["friendships"].clone(), st["totals"]["quests_completed"].clone()), (json!(2), json!(1), json!(1)), "{st}");
    // the dashboard sees the events that every instance wrote, in a strictly increasing, duplicate-free order
    let seqs: Vec<u64> = st["events"].as_array().unwrap().iter().map(|e| e["seq"].as_u64().unwrap()).collect();
    assert!(seqs.len() > 20, "{} events", seqs.len());
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "event order: {seqs:?}");
    for k in ["celebration", "quest_completed", "friendship_established", "awakened"] {
        assert!(st["events"].as_array().unwrap().iter().any(|e| e["kind"] == k), "missing {k}");
    }
    // the ledger holds the idempotency keys; hardware commands are waiting for the badges
    let ledger = rig.kv.query("LEDGER#byte-001", None, None, false).await.unwrap();
    assert!(ledger.iter().any(|i| i.sk.contains("reward:quest:first-encounter:genesis-commemorative-badge")), "{:?}", ledger.iter().map(|i| &i.sk).collect::<Vec<_>>());
    let (_, cmds) = call(&lambda(&rig), "GET", "/api/device/byte-001/commands", &[("x-device-token", &bt)], None).await;
    assert!(cmds["commands"].as_array().unwrap().iter().any(|c| c["actions"][0]["type"] == "CELEBRATE"));
}

#[tokio::test]
async fn replaying_a_completed_quest_grants_nothing_twice() {
    let rig = rig();
    let (_, bt, bo) = register(&rig, "byte-001", "curious").await;
    let (_, nt, _) = register(&rig, "nova-001", "energetic").await;
    for (id, t) in [("byte-001", &bt), ("nova-001", &nt)] {
        call(&lambda(&rig), "POST", &format!("/api/device/{id}/activate"), &[("x-device-token", t)], None).await;
    }
    admin(&lambda(&rig), "POST", "/proximity", Some(json!({"a": "byte-001", "b": "nova-001"}))).await;
    let (_, v) = admin(&lambda(&rig), "POST", "/quests/trigger", Some(json!({"a": "byte-001", "b": "nova-001", "autoplay": true}))).await;
    let qid = v["quest"]["id"].as_str().unwrap().to_string();
    let inventory = |ctx: ApiCtx, tok: String| async move { call(&ctx, "GET", "/api/owner/byte-001/passport", &[("x-owner-token", &tok)], None).await.1["inventory"].as_array().unwrap().len() };
    let before = inventory(lambda(&rig), bo.clone()).await;
    assert!(before >= 4);
    let (s, _) = admin(&lambda(&rig), "POST", &format!("/quests/{qid}/autoplay"), None).await;
    assert!(s >= 400, "a completed quest accepts no more steps");
    let (s, _) = admin(&lambda(&rig), "POST", "/quests/trigger", Some(json!({"a": "byte-001", "b": "nova-001", "template": "first-encounter"}))).await;
    assert_eq!(s, 409, "the First Encounter happens once per pair");
    assert_eq!(inventory(lambda(&rig), bo).await, before);
}

#[tokio::test]
async fn a_conflict_is_retried_transparently_and_applied_once() {
    let rig = rig();
    *rig.kv.inject_conflicts.lock().unwrap() = 2;
    let (serial, ..) = register(&rig, "byte-001", "curious").await;
    assert_eq!(serial, "GEN-0001");
    assert_eq!(rig.kv.query("SERIALS", None, None, false).await.unwrap().len(), 1);
    assert!(rig.kv.get("CREATURE#byte-001", "META").await.unwrap().is_some());
}

#[tokio::test]
async fn duplicate_device_events_are_detected_across_instances() {
    let rig = rig();
    let (_, bt, _) = register(&rig, "byte-001", "curious").await;
    call(&lambda(&rig), "POST", "/api/device/byte-001/activate", &[("x-device-token", &bt)], None).await;
    let ev = json!({"schema_version": 1, "event_id": "evt-1", "device_id": "byte-001", "event_type": "BUTTON_PRESSED", "timestamp": 1, "payload": {}});
    let (_, first) = call(&lambda(&rig), "POST", "/api/device/byte-001/events", &[("x-device-token", &bt)], Some(ev.clone())).await;
    let (_, second) = call(&lambda(&rig), "POST", "/api/device/byte-001/events", &[("x-device-token", &bt)], Some(ev)).await;
    assert_eq!(first["interactions"], 1);
    assert_eq!(second["duplicate"], true);
}

#[tokio::test]
async fn proximity_from_a_badge_queues_introductions_instead_of_spawning_tasks() {
    let rig = rig();
    let (_, bt, _) = register(&rig, "byte-001", "curious").await;
    let (_, nt, _) = register(&rig, "nova-001", "energetic").await;
    for (id, t) in [("byte-001", &bt), ("nova-001", &nt)] {
        call(&lambda(&rig), "POST", &format!("/api/device/{id}/activate"), &[("x-device-token", t)], None).await;
    }
    let sink = Arc::new(Recorder::default());
    let ctx = ApiCtx::new(store(&rig), state(&rig, Some(sink.clone())));
    let ev = json!({"schema_version": 1, "event_id": "p-1", "device_id": "byte-001", "event_type": "PROXIMITY_SEEN", "timestamp": 1, "payload": {"other_id": "nova-001"}});
    let (s, v) = call(&ctx, "POST", "/api/device/byte-001/events", &[("x-device-token", &bt)], Some(ev)).await;
    assert_eq!((s, v["first_encounter"].clone()), (200, json!(true)), "{v}");
    let queued = sink.0.lock().unwrap().clone();
    assert_eq!(queued, vec![TurnOp::Introduce { from: "byte-001".into(), to: "nova-001".into() }, TurnOp::Introduce { from: "nova-001".into(), to: "byte-001".into() }]);

    // the queue consumer (another instance) runs the introductions and the friendship appears
    let turn = TurnCtx { store: store(&rig), st: state(&rig, None) };
    for op in &queued {
        let summary = turn.run(op).await.unwrap();
        assert!(summary.contains("introduce"), "{summary}");
    }
    let (_, st) = call(&lambda(&rig), "GET", "/api/state", &[], None).await;
    assert_eq!(st["totals"]["friendships"], 1);
}

#[tokio::test]
async fn the_public_passport_lives_and_dies_with_consent_across_instances() {
    let rig = rig();
    let (_, bt, bo) = register(&rig, "byte-001", "curious").await;
    call(&lambda(&rig), "POST", "/api/device/byte-001/activate", &[("x-device-token", &bt)], None).await;
    let (s, v) = call(&lambda(&rig), "POST", "/api/owner/byte-001/consent", &[("x-owner-token", &bo)], Some(json!({"consent": true}))).await;
    assert_eq!(s, 200, "{v}");
    let link = v["public_link"].as_str().unwrap().to_string();
    assert!(link.starts_with("https://web.example/p/p"), "{link}");
    let pid = link.rsplit('/').next().unwrap().to_string();
    assert!(rig.kv.get(&format!("PUBLIC#{pid}"), "META").await.unwrap().is_some());
    let (s, p) = call(&lambda(&rig), "GET", &format!("/api/public/{pid}"), &[], None).await;
    assert_eq!(s, 200);
    let text = p.to_string();
    assert!(text.contains("GEN-0001") && !text.contains(&bt) && !text.contains(&bo) && !text.contains("byte-001"));
    call(&lambda(&rig), "POST", "/api/owner/byte-001/consent", &[("x-owner-token", &bo)], Some(json!({"consent": false}))).await;
    assert_eq!(call(&lambda(&rig), "GET", &format!("/api/public/{pid}"), &[], None).await.0, 404);
    assert!(rig.kv.get(&format!("PUBLIC#{pid}"), "META").await.unwrap().is_none(), "the old link is deleted");
}

#[tokio::test]
async fn admin_failures_and_actions_are_audited_durably() {
    let rig = rig();
    let (s, _) = call(&lambda(&rig), "GET", "/api/admin/devices", &[("authorization", "Bearer wrong")], None).await;
    assert_eq!(s, 401);
    register(&rig, "byte-001", "curious").await;
    let (_, audit) = admin(&lambda(&rig), "GET", "/audit", None).await;
    let actions: Vec<&str> = audit["audit"].as_array().unwrap().iter().map(|a| a["action"].as_str().unwrap()).collect();
    assert!(actions.contains(&"presenter_auth_failed") && actions.contains(&"register_device"), "{actions:?}");
    let seqs: Vec<u64> = audit["audit"].as_array().unwrap().iter().map(|a| a["seq"].as_u64().unwrap()).collect();
    let mut sorted = seqs.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), seqs.len(), "audit sequence numbers never collide across instances");
}

#[tokio::test]
async fn reset_clears_the_ledger_so_the_awakening_can_play_again() {
    let rig = rig();
    let (_, bt, _) = register(&rig, "byte-001", "curious").await;
    call(&lambda(&rig), "POST", "/api/device/byte-001/activate", &[("x-device-token", &bt)], None).await;
    assert!(!rig.kv.query("LEDGER#byte-001", None, None, false).await.unwrap().is_empty());
    let (s, v) = admin(&lambda(&rig), "POST", "/devices/byte-001/reset", None).await;
    assert_eq!(s, 200, "{v}");
    assert!(rig.kv.query("LEDGER#byte-001", None, None, false).await.unwrap().is_empty());
    let (_, again) = call(&lambda(&rig), "POST", "/api/device/byte-001/activate", &[("x-device-token", &bt)], None).await;
    assert_eq!(again["first_time"], json!(true));
}

#[tokio::test]
async fn the_minute_tick_queues_each_due_creature_once_and_obeys_the_kill_switch() {
    let rig = rig();
    let (_, bt, _) = register(&rig, "byte-001", "curious").await;
    register(&rig, "nova-001", "energetic").await; // never awakened: never scheduled
    call(&lambda(&rig), "POST", "/api/device/byte-001/activate", &[("x-device-token", &bt)], None).await;
    let sink = Recorder::default();
    let now = rig.clock.now();
    assert_eq!(tick(rig.kv.as_ref(), &sink, now).await.unwrap(), 0, "nothing is due right after awakening");
    let later = now + 300_000;
    assert_eq!(tick(rig.kv.as_ref(), &sink, later).await.unwrap(), 1);
    assert_eq!(tick(rig.kv.as_ref(), &sink, later).await.unwrap(), 0, "the due time moved forward: no double queueing");
    assert_eq!(sink.0.lock().unwrap().clone(), vec![TurnOp::Ambient { agent: "byte-001".into() }]);
    // the presenter's switch stops it before anything is queued
    let (s, _) = admin(&lambda(&rig), "POST", "/config", Some(json!({"cloud_enabled": false}))).await;
    assert_eq!(s, 200);
    assert_eq!(tick(rig.kv.as_ref(), &sink, later + 600_000).await.unwrap(), 0);
}

#[tokio::test]
async fn an_ambient_turn_runs_on_a_fresh_instance_and_records_its_inference() {
    let rig = rig();
    let (_, bt, _) = register(&rig, "byte-001", "curious").await;
    call(&lambda(&rig), "POST", "/api/device/byte-001/activate", &[("x-device-token", &bt)], None).await;
    let turn = TurnCtx { store: store(&rig), st: state(&rig, None) };
    let summary = turn.run(&TurnOp::Ambient { agent: "byte-001".into() }).await.unwrap();
    assert!(summary.contains("ambient byte-001"), "{summary}");
    let (_, s) = call(&lambda(&rig), "GET", "/api/state", &[], None).await;
    let byte = s["creatures"].as_array().unwrap().iter().find(|c| c["agent_id"] == "byte-001").unwrap();
    assert!(byte["activity"].is_object(), "the creature is doing something: {byte}");
}

#[tokio::test]
async fn inference_counters_are_shared_between_instances() {
    let rig = rig();
    register(&rig, "byte-001", "curious").await;
    let scope = Scope { agents: ["byte-001".to_string()].into(), counters: true, reserve: true, ledger: true, ..Scope::default() };
    let now = rig.clock.now();
    for round in 1..=3 {
        let store = store(&rig);
        let mut loaded = store.load(&scope, now).await.unwrap();
        let mut world = loaded.take_world();
        let mut e = Engine::with_world(Arc::new(Content::builtin()), SECRET.to_vec(), std::mem::take(&mut world));
        e.world.config.max_inferences_per_device_per_hour = 3;
        e.acquire_inference("byte-001", now).unwrap_or_else(|why| panic!("round {round}: {why}"));
        store.commit(&loaded, &e.world, now).await.unwrap();
    }
    let store = store(&rig);
    let mut loaded = store.load(&scope, now).await.unwrap();
    let mut e = Engine::with_world(Arc::new(Content::builtin()), SECRET.to_vec(), loaded.take_world());
    e.world.config.max_inferences_per_device_per_hour = 3;
    assert!(e.acquire_inference("byte-001", now).unwrap_err().contains("hourly"), "the fourth call in the hour is refused by every instance");
}

#[tokio::test]
async fn stale_instances_cannot_overwrite_newer_state() {
    let rig = rig();
    let (_, bt, _) = register(&rig, "byte-001", "curious").await;
    call(&lambda(&rig), "POST", "/api/device/byte-001/activate", &[("x-device-token", &bt)], None).await;
    let scope = Scope { agents: ["byte-001".to_string()].into(), reserve: true, ledger: true, ..Scope::default() };
    let now = rig.clock.now();
    let s = store(&rig);
    // two instances load the same version...
    let mut a = s.load(&scope, now).await.unwrap();
    let mut b = s.load(&scope, now).await.unwrap();
    let mut ea = Engine::with_world(Arc::new(Content::builtin()), SECRET.to_vec(), a.take_world());
    let mut eb = Engine::with_world(Arc::new(Content::builtin()), SECRET.to_vec(), b.take_world());
    ea.interact(&Actor::Device("byte-001".into()), "byte-001", now).unwrap();
    eb.interact(&Actor::Device("byte-001".into()), "byte-001", now).unwrap();
    // ...the first commit wins, the second is told to reload
    s.commit(&a, &ea.world, now).await.unwrap();
    let err = s.commit(&b, &eb.world, now).await.unwrap_err();
    assert!(matches!(err, strandlings_lambda::store::StoreError::Conflict(_)), "{err}");
}

#[test]
fn kv_items_expose_numbers() {
    let i = KvItem::new("a", "b").with("v", "7");
    assert_eq!(i.num("v"), 7);
    assert_eq!(i.num("missing"), 0);
}
