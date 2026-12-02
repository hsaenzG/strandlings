//! HTTP API: public passport, device endpoints (device token), owner endpoints (owner token),
//! presenter endpoints (bearer token, audited) and the live dashboard stream.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use strandlings_core::contract::{DeviceEvent, DeviceEventType};
use strandlings_core::engine::GameError;
use strandlings_core::model::*;
use strandlings_core::render::{self, CardFormat};
use strandlings_core::util::sha256_hex;
use strandlings_core::{passport, util};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::services::ServeDir;

use crate::demo;
use crate::flow;
use crate::state::{AppState, ct_eq, hash_token, new_token};

type St = State<Arc<AppState>>;
type ApiResult<T = Json<Value>> = Result<T, ApiError>;

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<GameError> for ApiError {
    fn from(e: GameError) -> Self {
        let code = match e {
            GameError::Unauthorized(_) => StatusCode::FORBIDDEN,
            GameError::NotFound(_) => StatusCode::NOT_FOUND,
            GameError::Invalid(_) => StatusCode::BAD_REQUEST,
            GameError::Conflict(_) => StatusCode::CONFLICT,
            GameError::Denied(_) => StatusCode::FORBIDDEN,
        };
        ApiError(code, e.to_string())
    }
}

fn err(code: StatusCode, m: &str) -> ApiError {
    ApiError(code, m.to_string())
}

// ---------------------------------------------------------------- authn

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")
}

/// Authenticates a presenter. Failures are audited and throttled (10 per minute).
fn presenter(st: &AppState, h: &HeaderMap) -> Result<Actor, ApiError> {
    let now = st.game.now();
    {
        let mut f = st.failed_auth.lock().unwrap_or_else(|p| p.into_inner());
        while f.front().is_some_and(|t| now - *t > 60_000) {
            f.pop_front();
        }
        if f.len() >= 10 {
            return Err(err(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts, wait a minute"));
        }
    }
    let ok = bearer(h).is_some_and(|t| ct_eq(&hash_token(t), &st.presenter_hash));
    let name = h.get("x-presenter-name").and_then(|v| v.to_str().ok()).map(|s| util::sanitize_text(s, 24)).filter(|s| !s.is_empty()).unwrap_or_else(|| "presenter".into());
    if !ok {
        st.failed_auth.lock().unwrap_or_else(|p| p.into_inner()).push_back(now);
        st.game.lock().audit(now, &Actor::System, "presenter_auth_failed", None, false, "invalid or missing bearer token");
        return Err(err(StatusCode::UNAUTHORIZED, "presenter authentication required"));
    }
    Ok(Actor::Presenter(name))
}

fn token_ok(st: &AppState, id: &str, h: &HeaderMap, header_name: &str, owner: bool) -> bool {
    let Some(t) = h.get(header_name).and_then(|v| v.to_str().ok()) else { return false };
    let e = st.game.lock();
    let Ok(s) = e.get(id) else { return false };
    ct_eq(&hash_token(t), if owner { &s.owner_token_hash } else { &s.device_token_hash })
}

fn device(st: &AppState, id: &str, h: &HeaderMap) -> Result<Actor, ApiError> {
    if token_ok(st, id, h, "x-device-token", false) { Ok(Actor::Device(id.into())) } else { Err(err(StatusCode::UNAUTHORIZED, "invalid device token")) }
}

fn owner(st: &AppState, id: &str, h: &HeaderMap) -> Result<Actor, ApiError> {
    if token_ok(st, id, h, "x-owner-token", true) { Ok(Actor::Owner(id.into())) } else { Err(err(StatusCode::UNAUTHORIZED, "invalid owner token")) }
}

// ---------------------------------------------------------------- router

pub fn router(st: Arc<AppState>) -> Router {
    let web = ServeDir::new(&st.config.web_dir);
    let assets = ServeDir::new(&st.config.assets_dir);
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        // public, read-only and free of private data
        .route("/api/state", get(state_view))
        .route("/api/catalog", get(catalog))
        .route("/api/stream", get(stream))
        .route("/api/public/{pid}", get(public_profile))
        .route("/api/public/{pid}/card/{format}", get(public_card))
        .route("/api/public/{pid}/qr.png", get(public_qr_png))
        .route("/api/public/{pid}/qr.svg", get(public_qr_svg))
        .route("/p/{pid}", get(passport_page))
        // device
        .route("/api/device/{id}/activate", post(device_activate))
        .route("/api/device/{id}/state", get(device_state))
        .route("/api/device/{id}/commands", get(device_commands))
        .route("/api/device/{id}/ack", post(device_ack))
        .route("/api/device/{id}/events", post(device_event))
        .route("/api/device/{id}/equip", post(device_equip))
        .route("/api/device/{id}/unequip", post(device_unequip))
        .route("/api/device/{id}/runner/open", post(device_runner_open))
        .route("/api/device/{id}/runner/result", post(device_runner_result))
        .route("/api/device/{id}/quest/{qid}/clue", get(device_clue))
        .route("/api/device/{id}/quest/{qid}/submit", post(device_submit))
        .route("/api/device/{id}/quest/{qid}/decide", post(device_decide))
        // owner
        .route("/api/owner/{id}/passport", get(owner_passport))
        .route("/api/owner/{id}/equip", post(owner_equip))
        .route("/api/owner/{id}/unequip", post(owner_unequip))
        .route("/api/owner/{id}/runner", post(owner_runner))
        .route("/api/owner/{id}/consent", post(owner_consent))
        .route("/api/owner/{id}/memory/{mid}/public", post(owner_memory_public))
        .route("/api/owner/{id}/card/{format}", get(owner_card_preview))
        .route("/api/owner/{id}/card/{format}/approve", post(owner_card_approve))
        .route("/api/owner/{id}/exchange/{xid}/{decision}", post(owner_exchange))
        // presenter
        .route("/api/admin/devices", post(admin_register).get(admin_list))
        .route("/api/admin/devices/{id}/activate", post(admin_activate))
        .route("/api/admin/devices/{id}/reset", post(admin_reset))
        .route("/api/admin/devices/{id}/grant", post(admin_grant))
        .route("/api/admin/devices/{id}/ambient", post(admin_ambient))
        .route("/api/admin/devices/{id}/activity", post(admin_activity))
        .route("/api/admin/devices/{id}/runner", post(admin_runner))
        .route("/api/admin/proximity", post(admin_proximity))
        .route("/api/admin/quests/trigger", post(admin_quest))
        .route("/api/admin/quests/{qid}/autoplay", post(admin_autoplay))
        .route("/api/admin/config", post(admin_config).get(admin_get_config))
        .route("/api/admin/demo-mode", post(admin_demo_mode))
        .route("/api/admin/demo/run", post(admin_demo_run))
        .route("/api/admin/audit", get(admin_audit))
        .nest_service("/assets", assets)
        .fallback_service(web)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(security_headers))
        .with_state(st)
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.insert(
        "content-security-policy",
        HeaderValue::from_static("default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'"),
    );
    res
}

// ---------------------------------------------------------------- public

async fn state_view(State(st): St) -> Json<Value> {
    let now = st.game.now();
    let e = st.game.lock();
    let mut v = passport::dashboard_view(&e, now);
    let recent: Vec<&Event> = e.world.events.iter().rev().take(120).collect::<Vec<_>>().into_iter().rev().collect();
    v["events"] = serde_json::to_value(recent).unwrap_or_default();
    v["last_seq"] = e.world.seq.into();
    v["celebrations"] = serde_json::to_value(e.world.celebrations.iter().rev().take(5).collect::<Vec<_>>()).unwrap_or_default();
    v["brain"] = st.primary_brain.name().into();
    let pending: usize = e.world.outbox.values().map(Vec::len).sum();
    v["pending_commands"] = pending.into();
    Json(v)
}

async fn catalog(State(st): St) -> Json<Value> {
    let e = st.game.lock();
    Json(json!({
        "edition": EDITION,
        "items": e.content.items.values().collect::<Vec<_>>(),
        "achievements": e.content.achievements,
        "activities": e.content.activities.values().collect::<Vec<_>>(),
        "quests": e.content.quests.values().collect::<Vec<_>>(),
        "personalities": e.content.personalities.values().map(|p| json!({"id": p.id, "name": p.name, "personality": p.personality, "species": p.species, "summary": p.summary, "activity_weights": p.activity_weights})).collect::<Vec<_>>(),
    }))
}

async fn stream(State(st): St) -> Sse<impl tokio_stream::Stream<Item = Result<SseEvent, Infallible>>> {
    // On AWS the dashboard subscribes to AppSync Events instead (no long-lived connection in Lambda).
    let rx = st.tx.subscribe();
    let s = BroadcastStream::new(rx).filter_map(|r| r.ok()).map(|ev| Ok(SseEvent::default().event("event").json_data(&ev).unwrap_or_default()));
    Sse::new(s).keep_alive(KeepAlive::default())
}

fn public_of(st: &AppState, pid: &str) -> Result<passport::PublicProfile, ApiError> {
    let e = st.game.lock();
    passport::public_profile(&e, pid).ok_or_else(|| err(StatusCode::NOT_FOUND, "no public profile here"))
}

async fn public_profile(State(st): St, Path(pid): Path<String>) -> ApiResult {
    let p = public_of(&st, &pid)?;
    Ok(Json(serde_json::to_value(p).unwrap_or_default()))
}

fn png(bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-store")], Body::from(bytes)).into_response()
}

/// Only the exact card the owner previewed and approved is ever served publicly.
async fn public_card(State(st): St, Path((pid, format)): Path<(String, String)>) -> ApiResult<Response> {
    let fmt = format.trim_end_matches(".png");
    let cf = CardFormat::parse(fmt).ok_or_else(|| err(StatusCode::BAD_REQUEST, "format must be square or story"))?;
    let p = public_of(&st, &pid)?;
    let e = st.game.lock();
    let approved = e.world.strandlings.values().find(|s| s.public.consent && passport::public_id(&e.public_secret, &s.agent_id, s.public.rotation) == pid).and_then(|s| s.approved_cards.get(fmt).cloned());
    let bytes = render::render_card(&e.content, &p, cf);
    match approved {
        Some(h) if h == sha256_hex(&bytes) => Ok(png(bytes)),
        Some(_) => Err(err(StatusCode::CONFLICT, "the card changed since it was approved; the owner must approve it again")),
        None => Err(err(StatusCode::NOT_FOUND, "no approved card")),
    }
}

fn link_for(st: &AppState, pid: &str) -> String {
    format!("{}/p/{pid}", st.config.base_url.trim_end_matches('/'))
}

async fn public_qr_png(State(st): St, Path(pid): Path<String>) -> ApiResult<Response> {
    public_of(&st, &pid)?;
    let b = render::qr_png(&link_for(&st, &pid), 10).ok_or_else(|| err(StatusCode::INTERNAL_SERVER_ERROR, "qr failed"))?;
    Ok(png(b))
}

async fn public_qr_svg(State(st): St, Path(pid): Path<String>) -> ApiResult<Response> {
    public_of(&st, &pid)?;
    let s = render::qr_svg(&link_for(&st, &pid)).ok_or_else(|| err(StatusCode::INTERNAL_SERVER_ERROR, "qr failed"))?;
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], s).into_response())
}

async fn passport_page(State(st): St, Path(pid): Path<String>) -> ApiResult<Response> {
    public_of(&st, &pid)?; // 404 for unknown or revoked ids
    let html = std::fs::read_to_string(st.config.web_dir.join("passport.html")).map_err(|_| err(StatusCode::NOT_FOUND, "passport page missing"))?;
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response())
}

// ---------------------------------------------------------------- device

async fn device_activate(State(st): St, Path(id): Path<String>, h: HeaderMap) -> ApiResult {
    let actor = device(&st, &id, &h)?;
    let o = flow::awaken(&st, &id, actor).await?;
    Ok(Json(serde_json::to_value(o).unwrap_or_default()))
}

/// Everything a badge needs to render itself and play quests: outfit, inventory and quest clues for this creature only.
async fn device_state(State(st): St, Path(id): Path<String>, h: HeaderMap) -> ApiResult {
    device(&st, &id, &h)?;
    let now = st.game.now();
    let e = st.game.lock();
    let s = e.get(&id)?;
    let quests: Vec<Value> = e
        .world
        .quests
        .values()
        .filter(|q| q.participants.contains(&id) && matches!(q.state, QuestState::Proposed | QuestState::Active) && q.expires_at > now)
        .map(|q| json!({"quest_id": q.id, "state": q.state, "template": q.template_id, "title": q.flavor.title, "description": q.flavor.description, "my_decision": q.decisions.get(&id), "next_step": q.next_step, "steps": q.steps, "clue": e.clue(&q.id, &id).unwrap_or_default(), "partner": q.participants.iter().find(|p| **p != id)}))
        .collect();
    let friends: Vec<Value> = s.friends.iter().filter_map(|f| e.world.strandlings.get(f)).map(|f| json!({"agent_id": f.agent_id, "name": f.name})).collect();
    Ok(Json(json!({
        "server_time": now, "agent_id": id, "name": s.name, "serial_number": s.serial_number, "species": s.species, "personality": s.personality,
        "tint": strandlings_core::render::body_tint(s.species, &s.serial_number).to_hex(),
        "awakened": s.awakened_at.is_some(), "equipped": s.equipped, "inventory": s.inventory.iter().map(|i| &i.item_id).collect::<Vec<_>>(),
        "friends": friends, "activity": s.activity, "quests": quests, "outfit_locked": s.outfit_lock_until.is_some_and(|t| t > now),
    })))
}

#[derive(Deserialize)]
struct After {
    after: Option<u64>,
}

async fn device_commands(State(st): St, Path(id): Path<String>, Query(q): Query<After>, h: HeaderMap) -> ApiResult {
    device(&st, &id, &h)?;
    let now = st.game.now();
    let after = q.after.unwrap_or(0);
    let e = st.game.lock();
    let cmds: Vec<_> = e.pending_commands(&id, now).into_iter().filter(|c| c.seq > after).collect();
    let cfg = &e.world.config;
    Ok(Json(json!({"server_time": now, "commands": cmds, "policy": {"cloud_enabled": cfg.cloud_enabled, "offline_mode": cfg.offline_mode, "quiet_mode": cfg.quiet_mode, "local_min_s": cfg.local_activity_min_s, "local_max_s": cfg.local_activity_max_s, "power": cfg.power}})))
}

#[derive(Deserialize)]
struct Ack {
    seq: u64,
}

async fn device_ack(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(a): Json<Ack>) -> ApiResult {
    let actor = device(&st, &id, &h)?;
    let now = st.game.now();
    let n = st.game.lock().ack_commands(&actor, &id, a.seq, now)?;
    Ok(Json(json!({"acked": n})))
}

/// Device -> backend envelope. Duplicate `event_id`s are ignored (devices retry after reconnecting).
async fn device_event(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(ev): Json<DeviceEvent>) -> ApiResult {
    let actor = device(&st, &id, &h)?;
    if ev.device_id != id || ev.schema_version != SCHEMA_VERSION {
        return Err(err(StatusCode::BAD_REQUEST, "device_id or schema_version mismatch"));
    }
    if ev.event_id.is_empty() || ev.event_id.len() > 64 {
        return Err(err(StatusCode::BAD_REQUEST, "event_id must be 1-64 chars"));
    }
    if !st.dedup.first_seen(&id, &ev.event_id).await {
        return Ok(Json(json!({"duplicate": true})));
    }
    let now = st.game.now();
    let out = match ev.event_type {
        DeviceEventType::ButtonPressed => {
            let n = st.game.lock().interact(&actor, &id, now)?;
            json!({"interactions": n})
        }
        DeviceEventType::ProximitySeen => {
            let other = ev.payload.get("other_id").and_then(Value::as_str).ok_or_else(|| err(StatusCode::BAD_REQUEST, "payload.other_id required"))?.to_string();
            let first = st.game.lock().proximity(&actor, &id, &other, now)?;
            if first {
                let (a, b) = (id.clone(), other);
                if let Some(sink) = &st.turns {
                    // Lambda: the introductions run as queued agent turns, never in a frozen background task.
                    for (x, y) in [(a.clone(), b.clone()), (b, a)] {
                        if let Err(e) = sink.enqueue(crate::state::TurnOp::Introduce { from: x, to: y }).await {
                            tracing::error!("enqueue introduce failed: {e}");
                        }
                    }
                } else {
                    let st2 = st.clone();
                    tokio::spawn(async move {
                        for (x, y) in [(a.clone(), b.clone()), (b, a)] {
                            st2.brain().introduce(&st2.game, &x, &y, &st2.config.locale).await;
                        }
                    });
                }
            }
            json!({"first_encounter": first})
        }
        DeviceEventType::ActivityStarted | DeviceEventType::ActivityFinished => {
            let activity = ev.payload.get("activity").and_then(Value::as_str).unwrap_or("idle").to_string();
            let secs = ev.payload.get("duration_s").and_then(Value::as_u64).unwrap_or(20) as u32;
            st.game.lock().record_local_activity(&actor, &id, &activity, secs, now)?;
            json!({"recorded": true})
        }
        DeviceEventType::Heartbeat => {
            let battery = ev.payload.get("battery_pct").and_then(Value::as_u64).unwrap_or(100);
            st.game.lock().record_event(now, "heartbeat", Some(&id), Source::Device, json!({"battery_pct": battery.min(100)}));
            json!({"ok": true})
        }
        DeviceEventType::CommandAck => {
            let seq = ev.payload.get("seq").and_then(Value::as_u64).unwrap_or(0);
            let n = st.game.lock().ack_commands(&actor, &id, seq, now)?;
            json!({"acked": n})
        }
    };
    Ok(Json(out))
}

#[derive(Deserialize)]
struct ItemReq {
    item_id: String,
}

async fn device_equip(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(r): Json<ItemReq>) -> ApiResult {
    let actor = device(&st, &id, &h)?;
    let now = st.game.now();
    st.game.lock().equip(&actor, &id, &r.item_id, now)?;
    Ok(Json(json!({"equipped": r.item_id})))
}

async fn device_clue(State(st): St, Path((id, qid)): Path<(String, String)>, h: HeaderMap) -> ApiResult {
    device(&st, &id, &h)?;
    let e = st.game.lock();
    let clue = e.clue(&qid, &id)?;
    let q = e.world.quests.get(&qid).ok_or_else(|| err(StatusCode::NOT_FOUND, "quest"))?;
    Ok(Json(json!({"quest_id": qid, "state": q.state, "template": q.template_id, "title": q.flavor.title, "description": q.flavor.description, "clue": clue, "next_step": q.next_step, "steps": q.steps, "expires_at": q.expires_at})))
}

#[derive(Deserialize)]
struct Submit {
    step: u32,
    symbol: Option<String>,
    tap_ms: Option<i64>,
}

async fn device_submit(State(st): St, Path((id, qid)): Path<(String, String)>, h: HeaderMap, Json(s): Json<Submit>) -> ApiResult {
    let actor = device(&st, &id, &h)?;
    let now = st.game.now();
    let mut e = st.game.lock();
    let p = e.submit_quest_step(&actor, &qid, &id, s.step, s.symbol.as_deref(), s.tap_ms, now)?;
    // A software partner answers in its turn (relay) or taps with the player (beat sync).
    match s.tap_ms {
        Some(t) => {
            e.auto_play_beat(&qid, s.step, t, now);
        }
        None => {
            e.auto_play_relay(&qid, now);
        }
    }
    Ok(Json(serde_json::to_value(p).unwrap_or_default()))
}

#[derive(Deserialize)]
struct Decide {
    accept: bool,
    reason: Option<String>,
}

/// A human pressing the accept / decline button on the badge (the agent can also decide on its own).
async fn device_decide(State(st): St, Path((id, qid)): Path<(String, String)>, h: HeaderMap, Json(d): Json<Decide>) -> ApiResult {
    device(&st, &id, &h)?;
    let now = st.game.now();
    // The decision is the creature's: it is recorded under the creature's own agent identity.
    let mut e = st.game.lock();
    let s = e.decide_quest(&Actor::Agent(id.clone()), &qid, &id, d.accept, d.reason.as_deref().unwrap_or("button"), Source::Device, now)?;
    e.auto_play_relay(&qid, now); // the quest may just have become active with a software partner holding step 0
    Ok(Json(json!({"state": s})))
}

// ---------------------------------------------------------------- owner

async fn owner_passport(State(st): St, Path(id): Path<String>, h: HeaderMap) -> ApiResult {
    owner(&st, &id, &h)?;
    let e = st.game.lock();
    let mut v = passport::owner_passport(&e, &id)?;
    let pid = e.public_id(&id)?;
    v["public_link"] = link_for(&st, &pid).into();
    Ok(Json(v))
}

async fn owner_equip(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(r): Json<ItemReq>) -> ApiResult {
    let actor = owner(&st, &id, &h)?;
    let now = st.game.now();
    st.game.lock().equip(&actor, &id, &r.item_id, now)?;
    Ok(Json(json!({"equipped": r.item_id})))
}

#[derive(Deserialize)]
struct SlotReq {
    slot: Slot,
}

async fn owner_unequip(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(r): Json<SlotReq>) -> ApiResult {
    let actor = owner(&st, &id, &h)?;
    let now = st.game.now();
    st.game.lock().unequip(&actor, &id, r.slot, now)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Consent {
    consent: bool,
}

async fn owner_consent(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(c): Json<Consent>) -> ApiResult {
    let actor = owner(&st, &id, &h)?;
    let now = st.game.now();
    let mut e = st.game.lock();
    e.set_public_consent(&actor, &id, c.consent, now)?;
    let link = if c.consent { Some(link_for(&st, &e.public_id(&id)?)) } else { None };
    Ok(Json(json!({"consent": c.consent, "public_link": link})))
}

#[derive(Deserialize)]
struct PublicFlag {
    public: bool,
}

async fn owner_memory_public(State(st): St, Path((id, mid)): Path<(String, String)>, h: HeaderMap, Json(f): Json<PublicFlag>) -> ApiResult {
    let actor = owner(&st, &id, &h)?;
    st.game.lock().set_memory_public(&actor, &id, &mid, f.public)?;
    Ok(Json(json!({"ok": true})))
}

/// Private preview of the card. The owner sees exactly what would be shared; nothing is published.
fn render_owner_card(st: &AppState, id: &str, format: &str) -> Result<(Vec<u8>, String), ApiError> {
    let cf = CardFormat::parse(format.trim_end_matches(".png")).ok_or_else(|| err(StatusCode::BAD_REQUEST, "format must be square or story"))?;
    let e = st.game.lock();
    let s = e.get(id)?;
    if !s.public.consent {
        return Err(err(StatusCode::FORBIDDEN, "enable the public passport (consent) before creating a card"));
    }
    let pid = e.public_id(id)?;
    let p = passport::public_profile(&e, &pid).ok_or_else(|| err(StatusCode::NOT_FOUND, "profile"))?;
    let bytes = render::render_card(&e.content, &p, cf);
    let h = sha256_hex(&bytes);
    Ok((bytes, h))
}

async fn owner_card_preview(State(st): St, Path((id, format)): Path<(String, String)>, h: HeaderMap) -> ApiResult<Response> {
    owner(&st, &id, &h)?;
    let (bytes, hash) = render_owner_card(&st, &id, &format)?;
    let mut r = png(bytes);
    r.headers_mut().insert("x-card-sha256", HeaderValue::from_str(&hash).unwrap_or(HeaderValue::from_static("")));
    Ok(r)
}

#[derive(Deserialize)]
struct Approve {
    sha256: String,
}

/// Approval binds to the hash of the previewed PNG, so the owner approves exactly what they saw.
async fn owner_card_approve(State(st): St, Path((id, format)): Path<(String, String)>, h: HeaderMap, Json(a): Json<Approve>) -> ApiResult {
    let actor = owner(&st, &id, &h)?;
    let (_, hash) = render_owner_card(&st, &id, &format)?;
    if !ct_eq(&hash, &a.sha256) {
        return Err(err(StatusCode::CONFLICT, "the card changed since the preview; preview again"));
    }
    let now = st.game.now();
    let mut e = st.game.lock();
    e.approve_card(&actor, &id, format.trim_end_matches(".png"), &hash, now)?;
    let pid = e.public_id(&id)?;
    Ok(Json(json!({"approved": true, "share_url": format!("{}/api/public/{pid}/card/{}.png", st.config.base_url.trim_end_matches('/'), format.trim_end_matches(".png")), "published_automatically": false})))
}

async fn owner_exchange(State(st): St, Path((id, xid, decision)): Path<(String, String, String)>, h: HeaderMap) -> ApiResult {
    let actor = owner(&st, &id, &h)?;
    let now = st.game.now();
    let mut e = st.game.lock();
    match decision.as_str() {
        "approve" => Ok(Json(json!({"state": e.approve_exchange(&actor, &xid, now)?}))),
        "reject" => {
            e.reject_exchange(&actor, &xid, now)?;
            Ok(Json(json!({"state": "rejected"})))
        }
        _ => Err(err(StatusCode::BAD_REQUEST, "decision must be approve or reject")),
    }
}

// ---------------------------------------------------------------- presenter

#[derive(Deserialize)]
struct Register {
    agent_id: String,
    name: Option<String>,
    personality: String,
    species: Option<Species>,
    serial: Option<String>,
    /// A software badge: the server acknowledges its commands and drives its local schedule.
    #[serde(rename = "virtual")]
    virtual_badge: Option<bool>,
}

async fn admin_register(State(st): St, h: HeaderMap, Json(r): Json<Register>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let (dev, own) = (new_token(), new_token());
    let now = st.game.now();
    let mut e = st.game.lock();
    let s = e.register_device(&actor, &r.agent_id, r.name.as_deref(), &r.personality, r.species, r.serial.as_deref(), hash_token(&dev), hash_token(&own), now)?;
    if r.virtual_badge.unwrap_or(false) {
        e.world.virtual_devices.insert(s.agent_id.clone());
    }
    let pid = e.public_id(&s.agent_id)?;
    // Tokens are shown exactly once. Only their hashes are stored.
    Ok(Json(json!({
        "agent_id": s.agent_id, "serial_number": s.serial_number, "name": s.name, "species": s.species, "personality": s.personality,
        "device_token": dev, "owner_token": own, "public_id_if_consented": pid,
        "note": "store the tokens now; they cannot be shown again"
    })))
}

async fn admin_list(State(st): St, h: HeaderMap) -> ApiResult {
    presenter(&st, &h)?;
    let e = st.game.lock();
    let v: Vec<Value> = e
        .world
        .strandlings
        .values()
        .map(|s| json!({"agent_id": s.agent_id, "name": s.name, "serial_number": s.serial_number, "personality": s.personality, "species": s.species, "created_at": s.created_at, "awakened": s.awakened_at.is_some(), "virtual": e.world.virtual_devices.contains(&s.agent_id)}))
        .collect();
    Ok(Json(json!({"devices": v})))
}

async fn admin_activate(State(st): St, Path(id): Path<String>, h: HeaderMap) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let o = flow::awaken(&st, &id, actor).await?;
    Ok(Json(serde_json::to_value(o).unwrap_or_default()))
}

async fn admin_reset(State(st): St, Path(id): Path<String>, h: HeaderMap) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let now = st.game.now();
    st.game.lock().reset_device(&actor, &id, now)?;
    st.next_due.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
    Ok(Json(json!({"reset": id})))
}

async fn admin_grant(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(r): Json<ItemReq>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let now = st.game.now();
    let new = st.game.lock().presenter_grant(&actor, &id, &r.item_id, now)?;
    Ok(Json(json!({"granted": new})))
}

async fn admin_ambient(State(st): St, Path(id): Path<String>, h: HeaderMap) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let now = st.game.now();
    st.game.lock().audit(now, &actor, "force_ambient_decision", Some(&id), true, "");
    let r = flow::ambient(&st, &id, false).await;
    Ok(Json(json!({"source": r.source, "summary": r.summary, "fallback_reason": r.fallback_reason})))
}

#[derive(Deserialize)]
struct ActivityReq {
    activity: String,
    duration_s: Option<u32>,
}

/// The presenter tells one creature what to do (dance, wave, sleep...). Same path as a model decision:
/// the engine validates the activity, queues the command for the badge and emits `activity_started`
/// labelled `presenter`. Audited, and a presenter may interrupt an activity the agent could not.
async fn admin_activity(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(r): Json<ActivityReq>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let now = st.game.now();
    let res = st.game.lock().start_activity(&actor, &id, &r.activity, r.duration_s, "presenter request", None, Source::Presenter, now);
    let detail = match &res {
        Ok(()) => r.activity.clone(),
        Err(e) => format!("{}: {e}", r.activity),
    };
    st.game.lock().audit(now, &actor, "start_activity", Some(&id), res.is_ok(), &detail);
    res?;
    Ok(Json(json!({"agent_id": id, "activity": r.activity, "source": "presenter"})))
}

#[derive(Deserialize)]
struct Pair {
    a: String,
    b: String,
    template: Option<String>,
    autoplay: Option<bool>,
    /// Participants that play their own half automatically (a software partner for one physical badge).
    auto: Option<Vec<String>>,
}

async fn admin_proximity(State(st): St, h: HeaderMap, Json(p): Json<Pair>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let friends = flow::encounter(&st, &p.a, &p.b, actor).await?;
    Ok(Json(json!({"friends": friends})))
}

async fn admin_quest(State(st): St, h: HeaderMap, Json(p): Json<Pair>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let q = flow::start_quest(&st, p.template.as_deref().unwrap_or("first-encounter"), &p.a, &p.b, actor).await?;
    if let Some(auto) = &p.auto {
        let now = st.game.now();
        let mut e = st.game.lock();
        e.set_auto_players(&q.id, auto)?;
        e.auto_play_relay(&q.id, now);
    }
    let mut done = None;
    if q.state == QuestState::Active && p.autoplay.unwrap_or(false) {
        done = Some(flow::autoplay_quest(&st, &q.id, 500).await?);
    }
    let q = st.game.lock().world.quests.get(&q.id).cloned().unwrap_or(q);
    Ok(Json(json!({"quest": q, "autoplay": done})))
}

async fn admin_autoplay(State(st): St, Path(qid): Path<String>, h: HeaderMap) -> ApiResult {
    presenter(&st, &h)?;
    let p = flow::autoplay_quest(&st, &qid, 500).await?;
    Ok(Json(serde_json::to_value(p).unwrap_or_default()))
}

#[derive(Deserialize)]
struct ConfigPatch {
    enabled: Option<bool>,
    cloud_enabled: Option<bool>,
    offline_mode: Option<bool>,
    quiet_mode: Option<bool>,
    frequency: Option<ActivityFrequency>,
    local_activity_min_s: Option<u32>,
    local_activity_max_s: Option<u32>,
    cloud_decision_interval_s: Option<u32>,
    max_inferences_per_device_per_hour: Option<u32>,
    max_inferences_global_per_minute: Option<u32>,
    outfit_lock_s: Option<u32>,
}

async fn admin_config(State(st): St, h: HeaderMap, Json(p): Json<ConfigPatch>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let now = st.game.now();
    let c = st.game.lock().set_config(
        &actor,
        |c| {
            macro_rules! set { ($($f:ident),*) => { $( if let Some(v) = p.$f { c.$f = v; } )* } }
            set!(enabled, cloud_enabled, offline_mode, quiet_mode, frequency, local_activity_min_s, local_activity_max_s, cloud_decision_interval_s, max_inferences_per_device_per_hour, max_inferences_global_per_minute, outfit_lock_s);
        },
        now,
    )?;
    Ok(Json(serde_json::to_value(c).unwrap_or_default()))
}

async fn admin_get_config(State(st): St, h: HeaderMap) -> ApiResult {
    presenter(&st, &h)?;
    Ok(Json(serde_json::to_value(st.game.lock().world.config.clone()).unwrap_or_default()))
}

#[derive(Deserialize)]
struct OnOff {
    on: bool,
}

async fn admin_demo_mode(State(st): St, h: HeaderMap, Json(o): Json<OnOff>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let now = st.game.now();
    st.game.lock().set_demo_mode(&actor, o.on, now)?;
    Ok(Json(json!({"demo_mode": o.on})))
}

async fn admin_demo_run(State(st): St, h: HeaderMap) -> ApiResult {
    let actor = presenter(&st, &h)?;
    if st.cloud {
        return Err(err(StatusCode::NOT_IMPLEMENTED, "the in-process demo runs on the single-host server; against AWS use tools/remote-demo.py"));
    }
    let now = st.game.now();
    st.game.lock().audit(now, &actor, "run_demo_scenario", None, true, "");
    let st2 = st.clone();
    tokio::spawn(async move {
        let report = demo::run(&st2, actor, st2.config.pace_ms).await;
        tracing::info!(ok = report.ok, "demo scenario finished");
    });
    Ok(Json(json!({"started": true})))
}

async fn admin_audit(State(st): St, h: HeaderMap) -> ApiResult {
    presenter(&st, &h)?;
    let e = st.game.lock();
    Ok(Json(json!({"audit": e.world.audit.iter().rev().take(200).collect::<Vec<_>>()})))
}

#[allow(dead_code)]
fn _unused(_: BTreeMap<u8, u8>) {}

// ---------------------------------------------------------------- runner mission (single player)

#[derive(Deserialize, Default)]
struct RunnerTastes {
    tastes: Option<String>,
}

/// The badge asks for its runner world. The first time, the model creates it from the creature (and, if the
/// owner has set them, their tastes). Later calls return the same world and the player's progress.
async fn device_runner_open(State(st): St, Path(id): Path<String>, h: HeaderMap) -> ApiResult {
    device(&st, &id, &h)?;
    let existing = st.game.lock().runner_pack(&id)?;
    let (pack, created) = match existing {
        Some(p) => (p, false),
        None => {
            flow::make_runner_world(&st, &id, "", Actor::Agent(id.clone())).await?;
            (st.game.lock().runner_pack(&id)?.ok_or_else(|| err(StatusCode::INTERNAL_SERVER_ERROR, "world not stored"))?, true)
        }
    };
    Ok(Json(json!({"created": created, "pack": pack})))
}

#[derive(Deserialize)]
struct RunnerResult {
    level: usize,
    cleared: bool,
    progress: Option<u8>,
}

async fn device_runner_result(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(r): Json<RunnerResult>) -> ApiResult {
    let actor = device(&st, &id, &h)?;
    let now = st.game.now();
    let mut e = st.game.lock();
    e.runner_result(&actor, &id, r.level, r.cleared, r.progress.unwrap_or(0), now)?;
    let s = e.get(&id)?;
    Ok(Json(json!({"cleared": s.runner.cleared, "best_pct": s.runner.best_pct, "achievements": s.achievements.iter().map(|a| &a.id).collect::<Vec<_>>()})))
}

async fn owner_runner(State(st): St, Path(id): Path<String>, h: HeaderMap, body: Option<Json<RunnerTastes>>) -> ApiResult {
    let actor = owner(&st, &id, &h)?;
    let tastes = body.and_then(|b| b.0.tastes).unwrap_or_default();
    let theme = flow::make_runner_world(&st, &id, &tastes, actor).await?;
    Ok(Json(json!({"title": theme.title, "story": theme.story, "source": theme.source, "skin": theme.skin, "ground": theme.ground, "levels": theme.levels})))
}

async fn admin_runner(State(st): St, Path(id): Path<String>, h: HeaderMap, body: Option<Json<RunnerTastes>>) -> ApiResult {
    let actor = presenter(&st, &h)?;
    let now = st.game.now();
    st.game.lock().audit(now, &actor, "create_runner_world", Some(&id), true, "");
    let tastes = body.and_then(|b| b.0.tastes).unwrap_or_default();
    let theme = flow::make_runner_world(&st, &id, &tastes, actor).await?;
    Ok(Json(json!({"title": theme.title, "story": theme.story, "source": theme.source, "skin": theme.skin, "ground": theme.ground, "levels": theme.levels})))
}

async fn device_unequip(State(st): St, Path(id): Path<String>, h: HeaderMap, Json(r): Json<SlotReq>) -> ApiResult {
    let actor = device(&st, &id, &h)?;
    let now = st.game.now();
    st.game.lock().unequip(&actor, &id, r.slot, now)?;
    Ok(Json(json!({"unequipped": r.slot})))
}

