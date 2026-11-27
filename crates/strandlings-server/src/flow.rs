//! Orchestration: sequences of brain turns and engine calls shared by the HTTP API, the
//! background scheduler and the headless demo. The engine remains the only writer of state.

use std::time::Duration;

use strandlings_agent::{Brain, TurnReport};
use strandlings_core::engine::{AwakenOutcome, GameError, QuestProgress};
use strandlings_core::model::*;
use strandlings_core::sched::{self, PlanSource};

use crate::state::AppState;

pub type FlowResult<T> = Result<T, GameError>;

/// Registers/activates: generates the greeting (Strands or offline) and runs the one-time awakening.
pub async fn awaken(st: &AppState, agent: &str, by: Actor) -> FlowResult<AwakenOutcome> {
    let first = st.game.lock().needs_awakening(agent)?;
    let greeting = if first { Some(st.brain().greeting(&st.game, agent, &st.config.locale).await) } else { None };
    let now = st.game.now();
    let mut e = st.game.lock();
    e.activate(&by, agent, greeting.as_ref().map(|g| (g.value.as_str(), g.source)), now)
}

/// Two creatures come close: discovery, then both introduce themselves (each decides independently).
pub async fn encounter(st: &AppState, a: &str, b: &str, by: Actor) -> FlowResult<bool> {
    let now = st.game.now();
    st.game.lock().proximity(&by, a, b, now)?;
    for (x, y) in [(a, b), (b, a)] {
        let already = st.game.lock().get(x)?.introduced_to.contains(y);
        if !already {
            st.brain().introduce(&st.game, x, y, &st.config.locale).await;
        }
    }
    Ok(st.game.lock().get(a)?.friends.iter().any(|f| f == b))
}

/// Quest orchestration: Strands writes the flavor, the template fixes the rules, both decide independently.
pub async fn start_quest(st: &AppState, template: &str, a: &str, b: &str, by: Actor) -> FlowResult<Quest> {
    let flavor = st.brain().quest_flavor(&st.game, a, b, template, &st.config.locale).await;
    let now = st.game.now();
    let quest = {
        let mut e = st.game.lock();
        let actor = if matches!(by, Actor::Presenter(_)) { by } else { Actor::Agent(a.to_string()) };
        e.propose_quest(&actor, template, a, b, flavor.value, now)?
    };
    for who in [a, b] {
        st.brain().quest_decision(&st.game, who, &quest.id).await;
    }
    Ok(st.game.lock().world.quests.get(&quest.id).cloned().unwrap_or(quest))
}

/// Creates (or replaces) the runner world of one creature from the owner's tastes and the creature's avatar.
/// The model only picks looks from fixed lists; the engine builds and proves the levels.
pub async fn make_runner_world(st: &AppState, agent: &str, tastes: &str, by: Actor) -> FlowResult<strandlings_core::runner::RunnerTheme> {
    let generated = st.brain().runner_theme(&st.game, agent, tastes, &st.config.locale).await;
    let now = st.game.now();
    st.game.lock().set_runner_theme(&by, agent, generated.value.clone(), now)?;
    Ok(generated.value)
}

/// Simulated badges solving their own half of the challenge (software badges, or a presenter demo).
pub async fn autoplay_quest(st: &AppState, quest_id: &str, step_delay_ms: u64) -> FlowResult<QuestProgress> {
    let q = st.game.lock().world.quests.get(quest_id).cloned().ok_or_else(|| GameError::NotFound(quest_id.into()))?;
    let tpl = st.game.lock().quest_template(&q.template_id)?.clone();
    let mut last = None;
    if tpl.mechanic == "sequence_relay" {
        for (i, sym) in q.sequence.iter().enumerate() {
            let who = &q.participants[i % 2];
            let now = st.game.now();
            last = Some(st.game.lock().submit_quest_step(&Actor::Device(who.clone()), quest_id, who, i as u32, Some(sym), None, now)?);
            pause(step_delay_ms).await;
        }
    } else {
        for k in 0..tpl.steps {
            let t = st.game.now() + k as i64 * 500;
            for (j, who) in q.participants.iter().enumerate() {
                let now = st.game.now();
                last = Some(st.game.lock().submit_quest_step(&Actor::Device(who.clone()), quest_id, who, k, None, Some(t + j as i64 * 80), now)?);
            }
            pause(step_delay_ms).await;
        }
    }
    last.ok_or_else(|| GameError::Invalid("quest has no steps".into()))
}

async fn pause(ms: u64) {
    if ms > 0 {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
}

/// One ambient decision. Cloud when allowed and within budget; otherwise the deterministic fallback.
pub async fn ambient(st: &AppState, agent: &str, force_cloud: bool) -> TurnReport {
    let cfg = st.game.lock().world.config.clone();
    let nearby = st.game.lock().get(agent).map(|s| !s.met.is_empty()).unwrap_or(false);
    let use_cloud = force_cloud || matches!(sched::plan_source(&cfg, false), PlanSource::Cloud);
    if use_cloud {
        st.brain().ambient_turn(&st.game, agent, nearby).await
    } else {
        st.offline.ambient_turn(&st.game, agent, nearby).await
    }
}

/// Background loop: keeps software badges alive and issues periodic cloud decisions.
pub async fn scheduler(st: std::sync::Arc<AppState>) {
    loop {
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let now = st.game.now();
        let (cfg, ids) = {
            let mut e = st.game.lock();
            e.tick(now);
            (e.world.config.clone(), e.world.strandlings.values().filter(|s| s.awakened_at.is_some()).map(|s| (s.agent_id.clone(), e.world.virtual_devices.contains(&s.agent_id))).collect::<Vec<_>>())
        };
        if !cfg.enabled {
            continue;
        }
        for (id, is_virtual) in ids {
            let (due_local, due_cloud) = {
                let mut m = st.next_due.lock().unwrap_or_else(|p| p.into_inner());
                let seed = strandlings_core::util::h64(&[&id, &now.to_string()]);
                let e = m.entry(id.clone()).or_insert((now + sched::local_delay_s(&cfg, seed) as i64 * 1000, now + cfg.cloud_decision_interval_s as i64 * 1000));
                (now >= e.0 && is_virtual, now >= e.1)
            };
            if due_cloud {
                let seed = strandlings_core::util::h64(&[&id, "cloud", &now.to_string()]);
                let jitter = 100 + (seed % (cfg.jitter_pct as u64 * 2 + 1)) as i64 - cfg.jitter_pct as i64;
                let next = now + cfg.cloud_decision_interval_s as i64 * 1000 * jitter / 100;
                if let Some(e) = st.next_due.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&id) {
                    e.1 = next;
                }
                if !cfg.quiet_mode {
                    ambient(&st, &id, false).await;
                }
            } else if due_local && !cfg.quiet_mode {
                // A software badge picks its own next activity locally, exactly like the firmware would.
                let seed = strandlings_core::util::h64(&[&id, "local", &now.to_string()]);
                let next = now + sched::local_delay_s(&cfg, seed) as i64 * 1000;
                if let Some(e) = st.next_due.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&id) {
                    e.0 = next;
                }
                let mut e = st.game.lock();
                if let Ok(s) = e.get(&id).cloned() {
                    let busy = s.activity.as_ref().is_some_and(|a| a.until > now);
                    if !busy {
                        let nearby = !s.met.is_empty();
                        let act = sched::pick_local_activity(&e.content, &s, nearby, seed);
                        let _ = e.record_local_activity(&Actor::Device(id.clone()), &id, &act, 20, now);
                    }
                }
            }
        }
        // Software badges "execute" hardware commands shortly after they are queued.
        let mut e = st.game.lock();
        let virtuals: Vec<String> = e.world.virtual_devices.iter().cloned().collect();
        for v in virtuals {
            let ready = e.world.outbox.get(&v).and_then(|q| q.iter().filter(|c| now - c.issued_at >= 300).map(|c| c.seq).max());
            if let Some(seq) = ready {
                let _ = e.ack_commands(&Actor::Device(v.clone()), &v, seq, now);
            }
        }
        drop(e);
    }
}
