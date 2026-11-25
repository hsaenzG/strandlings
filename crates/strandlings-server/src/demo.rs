//! The reproducible 15-step live demonstration, run against software badges. The same steps map
//! one-to-one to physical badges (docs/presentation/genesis-demo.md): only the transport differs.

use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use strandlings_core::model::*;
use strandlings_core::render::{self, CardFormat};
use strandlings_core::util::sha256_hex;
use strandlings_core::{fashion, passport};

use crate::flow;
use crate::state::{AppState, hash_token, new_token};

pub const A: &str = "byte-001";
pub const B: &str = "null-001";

#[derive(Serialize, Clone)]
pub struct StepReport {
    pub n: u32,
    pub title: String,
    pub narration: String,
    pub source: String,
    pub detail: Value,
}

#[derive(Serialize)]
pub struct DemoReport {
    pub ok: bool,
    pub steps: Vec<StepReport>,
    pub checks: Vec<(String, bool)>,
    pub outputs: Vec<String>,
}

struct Ctx<'a> {
    st: &'a AppState,
    pace: u64,
    steps: Vec<StepReport>,
    checks: Vec<(String, bool)>,
}

impl Ctx<'_> {
    async fn step(&mut self, title: &str, narration: String, source: &str, detail: Value) {
        let n = self.steps.len() as u32 + 1;
        let now = self.st.game.now();
        self.st.game.lock().record_event(now, "demo_step", None, Source::Presenter, json!({"n": n, "title": title, "narration": narration, "source": source}));
        tracing::info!(n, title, "demo step");
        self.steps.push(StepReport { n, title: title.into(), narration, source: source.into(), detail });
        if self.pace > 0 {
            tokio::time::sleep(Duration::from_millis(self.pace)).await;
        }
    }
    fn check(&mut self, name: &str, ok: bool) {
        self.checks.push((name.to_string(), ok));
    }
}

fn label(s: Source) -> &'static str {
    match s {
        Source::Strands => "strands (live inference)",
        Source::Rules => "rules",
        Source::Offline => "offline fallback",
        Source::Device => "device (local firmware)",
        Source::Presenter => "presenter",
    }
}

pub async fn run(st: &AppState, presenter: Actor, pace_ms: u64) -> DemoReport {
    let mut c = Ctx { st, pace: pace_ms, steps: vec![], checks: vec![] };
    let mut outputs = vec![];
    let g = &st.game;
    let now = || g.now();

    // ---- 1. activate two Genesis badges
    {
        let mut e = g.lock();
        let _ = e.set_demo_mode(&presenter, true, now());
        for (id, personality) in [(A, "curious"), (B, "shy")] {
            if e.world.strandlings.contains_key(id) {
                let _ = e.reset_device(&presenter, id, now());
            } else {
                let _ = e.register_device(&presenter, id, None, personality, None, None, hash_token(&new_token()), hash_token(&new_token()), now());
                e.world.virtual_devices.insert(id.to_string());
            }
        }
    }
    c.step("Activate two Genesis badges", "Two badges are registered with unique Genesis serial numbers.".into(), "rules", {
        let e = g.lock();
        json!({"serials": [e.get(A).map(|s| s.serial_number.clone()).unwrap_or_default(), e.get(B).map(|s| s.serial_number.clone()).unwrap_or_default()]})
    })
    .await;

    // ---- 2. awakening
    let mut greetings = vec![];
    for id in [A, B] {
        match flow::awaken(st, id, presenter.clone()).await {
            Ok(o) => greetings.push((id, o)),
            Err(e) => tracing::error!("awaken {id}: {e}"),
        }
    }
    c.check("both creatures awakened exactly once", greetings.iter().all(|(_, o)| o.first_time) && greetings.len() == 2);
    c.step("Awakening animations", "Egg, wobble, crack, emergence, first expression, greeting, serial, accessory reveal play on both badges.".into(), "rules", json!({"sequence": ["egg", "movement", "cracking", "emergence", "expression", "greeting", "serial", "accessory"]})).await;

    // ---- 3. personalities
    let intro: Vec<Value> = greetings.iter().map(|(id, o)| json!({"agent": id, "greeting": o.greeting, "source": label(o.greeting_source)})).collect();
    let src = greetings.first().map(|(_, o)| label(o.greeting_source)).unwrap_or("rules");
    c.check("greetings are non-empty", greetings.iter().all(|(_, o)| !o.greeting.is_empty()));
    c.check("a second activation never repeats the awakening", {
        let again = flow::awaken(st, A, presenter.clone()).await;
        again.map(|o| !o.first_time).unwrap_or(false)
    });
    c.step("Different personalities", "Byte (curious frog) and Null (shy ghost) greet the world in their own voices.".into(), src, json!(intro)).await;

    // ---- 4. different accessories
    {
        let mut e = g.lock();
        let human_a = Actor::Device(A.into());
        let human_b = Actor::Device(B.into());
        let _ = e.interact(&human_a, A, now());
        let _ = e.interact(&human_b, B, now());
        let _ = e.presenter_grant(&presenter, B, "neon-headphones", now());
        let _ = e.equip(&Actor::Owner(A.into()), A, "agent-builder-backpack", now());
        let _ = e.equip(&Actor::Owner(B.into()), B, "neon-headphones", now());
    }
    c.check("different accessories equipped", {
        let e = g.lock();
        e.get(A).map(|s| s.equipped.values().collect::<Vec<_>>()) != e.get(B).map(|s| s.equipped.values().collect::<Vec<_>>())
    });
    c.step("Equip different accessories", "Byte wears the Agent Builder Backpack; Null wears Neon Headphones. Humans set the outfit, so the agents cannot override it for ten minutes.".into(), "rules", json!({})).await;

    // ---- 5. ambient activities
    let mut ambient = vec![];
    for id in [A, B] {
        let r = flow::ambient(st, id, false).await;
        ambient.push(json!({"agent": id, "source": label(r.source), "summary": r.summary, "fallback_reason": r.fallback_reason}));
    }
    c.check("both creatures have an activity", {
        let e = g.lock();
        e.get(A).map(|s| s.activity.is_some()).unwrap_or(false) && e.get(B).map(|s| s.activity.is_some()).unwrap_or(false)
    });
    c.step("Autonomous ambient activities", "With nobody touching the badges, each creature picks what to do. Strands chooses the high-level activity; the firmware animates it locally.".into(), "strands or offline fallback (labelled per creature)", json!(ambient)).await;

    // ---- 6. bring them together
    let first = g.lock().proximity(&presenter, A, B, now()).unwrap_or(false);
    c.check("discovery is recorded once", first);
    c.step("Bring the badges together", "Proximity discovered. (On hardware: BLE/LoRa beacon, then confirmation by the backend. Proximity is discovery, never authentication.)".into(), "rules", json!({})).await;

    // ---- 7. introductions
    for (x, y) in [(A, B), (B, A)] {
        let already = g.lock().get(x).map(|s| s.introduced_to.contains(y)).unwrap_or(true);
        if !already {
            st.brain().introduce(&st.game, x, y, &st.config.locale).await;
        }
    }
    {
        let mut e = g.lock();
        for (from, to) in [(A, B), (B, A)] {
            if let (Ok(f), Ok(t)) = (e.get(from).cloned(), e.get(to).cloned()) {
                if let Some(item) = t.equipped.values().next() {
                    let text = fashion::compliment_text(&e.content, &f, item, &st.config.locale);
                    let _ = e.compliment(&Actor::Agent(from.into()), from, to, item, &text, Source::Offline, now());
                }
            }
        }
    }
    let friends = g.lock().get(A).map(|s| s.friends.contains(&B.to_string())).unwrap_or(false);
    c.check("friendship established", friends);
    c.step("Agents introduce themselves", "Each creature introduces itself; when both have, a friendship is recorded and they compliment each other's outfit.".into(), "strands or offline fallback", json!({"friends": friends})).await;

    // ---- 8. The First Encounter
    let quest = flow::start_quest(st, "first-encounter", A, B, presenter.clone()).await;
    let (qid, qsource, decisions) = match &quest {
        Ok(q) => (Some(q.id.clone()), label(q.flavor.source), json!({"title": q.flavor.title, "description": q.flavor.description, "decisions": q.decisions, "reasons": q.decision_reasons})),
        Err(e) => (None, "rules", json!({"error": e.to_string()})),
    };
    c.check("both creatures accepted independently", quest.as_ref().map(|q| q.state == QuestState::Active).unwrap_or(false));
    c.step("The First Encounter begins", "A deterministic template defines the rules; Strands wrote the story. Each creature decided on its own whether to join.".into(), qsource, decisions).await;

    // ---- 9. collaborative challenge
    let mut celebration = None;
    if let Some(id) = &qid {
        match flow::autoplay_quest(st, id, c.pace / 4).await {
            Ok(p) => celebration = p.celebration,
            Err(e) => tracing::error!("autoplay: {e}"),
        }
    }
    c.check("quest completed", celebration.is_some());
    c.step("Complete the collaborative challenge", "Each badge shows only its own half of a 4-step sequence; they must relay it in order.".into(), "rules", json!({"quest_id": qid})).await;

    // ---- 10. unlocks
    let unlocked: Vec<String> = {
        let e = g.lock();
        e.get(A).map(|s| s.inventory.iter().filter(|i| i.source.contains("quest") || i.source.contains("achievement")).map(|i| i.item_id.clone()).collect()).unwrap_or_default()
    };
    c.check("Genesis collectibles unlocked for both", {
        let e = g.lock();
        [A, B].iter().all(|id| e.get(id).map(|s| s.owns("genesis-commemorative-badge") && s.owns("space-explorer-helmet")).unwrap_or(false))
    });
    c.step("Unlock exclusive Genesis accessories", "Only the game engine grants rewards, through an idempotent ledger. Replays grant nothing twice.".into(), "rules", json!({"byte_unlocked": unlocked})).await;

    // ---- 11. equip unlocked items
    {
        let mut e = g.lock();
        let _ = e.equip(&Actor::Owner(A.into()), A, "space-explorer-helmet", now());
        let _ = e.equip(&Actor::Owner(B.into()), B, "genesis-commemorative-badge", now());
    }
    c.step("Equip the newly unlocked items", "Byte puts on the Space Explorer Helmet; Null pins the Genesis Commemorative Badge.".into(), "human override", json!({})).await;

    // ---- 12. synchronized celebration
    let (starts, same_start) = {
        let e = g.lock();
        let starts: Vec<Ms> = [A, B]
            .iter()
            .filter_map(|id| e.world.outbox.get(*id).and_then(|q| q.iter().find_map(|cmd| cmd.actions.iter().find_map(|a| if let strandlings_core::contract::Action::Celebrate { start_at, .. } = a { Some(*start_at) } else { None }))))
            .collect();
        let same = starts.len() == 2 && starts[0] == starts[1];
        (starts, same)
    };
    c.check("celebration starts at the same instant on both badges", same_start);
    c.step("Synchronized celebration", "Both badges receive the same absolute start time and dance together while the dashboard celebrates.".into(), "rules", json!({"start_at": starts})).await;

    // ---- 13. dashboard
    let totals = g.lock().totals();
    c.check("dashboard totals reflect one friendship and one quest", totals.friendships == 1 && totals.quests_completed == 1 && totals.activated == 2);
    c.step("Friendship on the dashboard", format!("{} activated, {} friendship, {} quest completed.", totals.activated, totals.friendships, totals.quests_completed), "rules", json!(totals)).await;

    // ---- 14. share card
    let mut link = None;
    {
        let mut e = g.lock();
        for id in [A, B] {
            let _ = e.set_public_consent(&Actor::Owner(id.into()), id, true, now());
        }
        if let Some(m) = e.get(A).ok().and_then(|s| s.memories.first().map(|m| m.id.clone())) {
            let _ = e.set_memory_public(&Actor::Owner(A.into()), A, &m, true);
        }
        if let Ok(pid) = e.public_id(A) {
            if let Some(p) = passport::public_profile(&e, &pid) {
                let dir = st.config.data_dir.join("demo");
                let _ = std::fs::create_dir_all(&dir);
                for (name, f) in [("square", CardFormat::Square), ("story", CardFormat::Story)] {
                    let bytes = render::render_card(&e.content, &p, f);
                    let path = dir.join(format!("byte-card-{name}.png"));
                    if std::fs::write(&path, &bytes).is_ok() {
                        outputs.push(path.display().to_string());
                    }
                    // The owner previewed and approved exactly these bytes.
                    let _ = e.approve_card(&Actor::Owner(A.into()), A, name, &sha256_hex(&bytes), now());
                }
                if let Some(png) = render::qr_png(&format!("{}/p/{pid}", st.config.base_url.trim_end_matches('/')), 8) {
                    let path = dir.join("byte-passport-qr.png");
                    if std::fs::write(&path, png).is_ok() {
                        outputs.push(path.display().to_string());
                    }
                }
                let json = serde_json::to_string(&p).unwrap_or_default();
                c.checks.push(("public profile leaks no credentials or private ids".into(), !json.contains("token") && !json.contains(A) && !json.contains("hash")));
                link = Some(format!("{}/p/{pid}", st.config.base_url.trim_end_matches('/')));
            }
        }
    }
    c.check("card files written", outputs.len() >= 3);
    c.step("Generate a shareable collectible card", "The owner previews the 1080x1080 and 1080x1920 PNG cards and approves them. Nothing is posted automatically.".into(), "rules", json!({"public_link": link, "files": outputs.clone()})).await;

    // ---- 15. architecture reveal
    let reveal = {
        let e = g.lock();
        let mut by_kind: std::collections::BTreeMap<String, u32> = Default::default();
        let mut tools: std::collections::BTreeMap<String, u32> = Default::default();
        let mut by_source: std::collections::BTreeMap<String, u32> = Default::default();
        for ev in &e.world.events {
            *by_kind.entry(ev.kind.clone()).or_default() += 1;
            if ev.kind == "tool_invoked" {
                if let Some(t) = ev.data.get("tool").and_then(Value::as_str) {
                    *tools.entry(t.into()).or_default() += 1;
                }
            }
            if matches!(ev.kind.as_str(), "awakened" | "activity_started" | "introduced" | "quest_decision") {
                *by_source.entry(format!("{:?}", ev.source)).or_default() += 1;
            }
        }
        let (mut tin, mut tout, mut turns) = (0u64, 0u64, 0u64);
        for ev in e.world.events.iter().filter(|ev| ev.kind == "model_turn") {
            turns += 1;
            tin += ev.data.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
            tout += ev.data.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
        }
        json!({"model_usage": {"turns": turns, "input_tokens": tin, "output_tokens": tout}, "events_by_kind": by_kind, "tool_calls": tools, "decision_sources": by_source, "audit_entries": e.world.audit.len()})
    };
    c.check("audit log recorded the presenter actions", g.lock().world.audit.iter().any(|a| a.action == "reset_device" || a.action == "register_device"));
    c.step("Reveal the architecture", "Badge -> API -> deterministic engine -> Strands Harness agent -> Amazon Bedrock. Decisions by Strands vs rules are labelled per event.".into(), "rules", reveal).await;

    let ok = c.checks.iter().all(|(_, ok)| *ok);
    DemoReport { ok, steps: c.steps, checks: c.checks, outputs }
}
