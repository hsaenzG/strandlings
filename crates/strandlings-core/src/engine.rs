//! The deterministic game engine. It is the only code that mutates creature state, grants items,
//! unlocks achievements or completes quests. Agents (and humans, and presenters) *request*;
//! the engine authorizes, validates and applies. All time comes from the `now` argument.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::contract::{Action, DeviceCommand, validate_command};
use crate::content::{Content, QuestTemplate};
use crate::fashion;
use crate::model::*;
use crate::util::{format_serial, h64, parse_serial, sanitize_text, valid_agent_id, valid_name};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GameError {
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("denied: {0}")]
    Denied(String),
}

impl GameError {
    pub fn code(&self) -> &'static str {
        match self {
            GameError::Unauthorized(_) => "unauthorized",
            GameError::NotFound(_) => "not_found",
            GameError::Invalid(_) => "invalid",
            GameError::Conflict(_) => "conflict",
            GameError::Denied(_) => "denied",
        }
    }
}

pub type Res<T> = Result<T, GameError>;

const MAX_MEMORIES: usize = 200;
const MAX_EVENTS: usize = 5000;
const COMMAND_TTL_MS: i64 = 120_000;
/// Lead time so both badges can start a celebration at the same instant.
pub const CELEBRATION_LEAD_MS: i64 = 1500;
const SEQUENCE_SYMBOLS: [&str; 4] = ["back", "left", "middle", "right"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct World {
    pub strandlings: BTreeMap<String, Strandling>,
    pub serials: BTreeMap<String, String>,
    pub quests: BTreeMap<String, Quest>,
    pub exchanges: BTreeMap<String, Exchange>,
    pub celebrations: Vec<Celebration>,
    /// Idempotency ledger for every reward / grant. A key present here is never granted again.
    pub ledger: BTreeSet<String>,
    pub events: VecDeque<Event>,
    pub audit: Vec<AuditEntry>,
    pub config: AutonomyConfig,
    pub demo_mode: bool,
    pub outbox: BTreeMap<String, Vec<DeviceCommand>>,
    pub cmd_seq: BTreeMap<String, u64>,
    pub seq: u64,
    pub audit_seq: u64,
    pub inference_device: BTreeMap<String, VecDeque<Ms>>,
    pub inference_global: VecDeque<Ms>,
    pub compliments: BTreeSet<String>,
    /// Creatures backed by a software badge that the server acknowledges commands for.
    #[serde(default)]
    pub virtual_devices: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AwakenOutcome {
    pub first_time: bool,
    pub serial_number: String,
    pub greeting: String,
    pub greeting_source: Source,
    pub starter_item: Option<String>,
    pub expression: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RewardOutcome {
    Granted { items: Vec<String> },
    AlreadyGranted,
    Denied { reason: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct QuestProgress {
    pub quest_id: String,
    pub state: QuestState,
    pub next_step: u32,
    pub steps: u32,
    pub accepted_step: bool,
    pub celebration: Option<Celebration>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Totals {
    pub activated: usize,
    pub registered: usize,
    pub friendships: usize,
    pub quests_completed: usize,
    pub collectibles_unlocked: usize,
    pub achievements_unlocked: usize,
}

pub struct Engine {
    pub world: World,
    pub content: Arc<Content>,
    /// HMAC key for public profile ids. Loaded from the environment, never serialized.
    pub public_secret: Vec<u8>,
}

impl Engine {
    pub fn new(content: Arc<Content>, public_secret: Vec<u8>) -> Self {
        Self { world: World::default(), content, public_secret }
    }

    pub fn with_world(content: Arc<Content>, public_secret: Vec<u8>, world: World) -> Self {
        Self { world, content, public_secret }
    }

    // ------------------------------------------------------------ plumbing

    fn emit(&mut self, now: Ms, kind: &str, agent: Option<&str>, other: Option<&str>, source: Source, data: Value) -> u64 {
        self.world.seq += 1;
        let seq = self.world.seq;
        self.world.events.push_back(Event {
            seq,
            ts: now,
            kind: kind.to_string(),
            agent_id: agent.map(String::from),
            other: other.map(String::from),
            source,
            data,
        });
        while self.world.events.len() > MAX_EVENTS {
            self.world.events.pop_front();
        }
        tracing::info!(target: "strandlings::event", kind, agent = agent.unwrap_or(""), other = other.unwrap_or(""), seq, "event");
        seq
    }

    pub fn audit(&mut self, now: Ms, actor: &Actor, action: &str, target: Option<&str>, ok: bool, detail: &str) {
        self.world.audit_seq += 1;
        let seq = self.world.audit_seq;
        self.world.audit.push(AuditEntry {
            seq,
            ts: now,
            actor: actor.label(),
            action: action.to_string(),
            target: target.map(String::from),
            ok,
            detail: sanitize_text(detail, 200),
        });
        tracing::info!(target: "strandlings::audit", actor = %actor.label(), action, ok, "audit");
    }

    fn require_presenter(&mut self, now: Ms, actor: &Actor, action: &str, target: Option<&str>) -> Res<()> {
        if matches!(actor, Actor::Presenter(_)) {
            Ok(())
        } else {
            self.audit(now, actor, action, target, false, "presenter role required");
            Err(GameError::Unauthorized(format!("{action} requires a presenter")))
        }
    }

    pub fn get(&self, agent: &str) -> Res<&Strandling> {
        self.world.strandlings.get(agent).ok_or_else(|| GameError::NotFound(format!("strandling {agent}")))
    }

    fn get_mut(&mut self, agent: &str) -> Res<&mut Strandling> {
        self.world.strandlings.get_mut(agent).ok_or_else(|| GameError::NotFound(format!("strandling {agent}")))
    }

    fn awakened(&self, agent: &str) -> Res<&Strandling> {
        let s = self.get(agent)?;
        if s.awakened_at.is_none() {
            return Err(GameError::Denied(format!("{agent} has not awakened yet")));
        }
        Ok(s)
    }

    fn authorize_self(&self, actor: &Actor, agent: &str, allow_presenter: bool) -> Res<()> {
        if actor.is_self(agent) || (allow_presenter && matches!(actor, Actor::Presenter(_))) || matches!(actor, Actor::System) {
            Ok(())
        } else {
            Err(GameError::Unauthorized(format!("{} may not act for {agent}", actor.label())))
        }
    }

    pub fn queue_command(&mut self, now: Ms, agent: &str, correlation: &str, actions: Vec<Action>, ttl_ms: i64) -> Res<DeviceCommand> {
        self.get(agent)?;
        let seq = self.world.cmd_seq.get(agent).copied().unwrap_or(0) + 1;
        let cmd = DeviceCommand {
            schema_version: SCHEMA_VERSION,
            command_id: format!("{agent}-{seq}"),
            correlation_id: correlation.to_string(),
            device_id: agent.to_string(),
            seq,
            issued_at: now,
            expires_at: now + ttl_ms,
            actions,
        };
        validate_command(&cmd, &self.content).map_err(|e| GameError::Invalid(e.to_string()))?;
        self.world.cmd_seq.insert(agent.to_string(), seq);
        let kinds: Vec<String> = cmd.actions.iter().map(|a| action_name(a)).collect();
        self.world.outbox.entry(agent.to_string()).or_default().push(cmd.clone());
        self.emit(now, "command_queued", Some(agent), None, Source::Rules, json!({"seq": seq, "actions": kinds, "correlation_id": correlation}));
        Ok(cmd)
    }

    /// Commands the device has not acknowledged yet and that have not expired.
    pub fn pending_commands(&self, agent: &str, now: Ms) -> Vec<DeviceCommand> {
        self.world.outbox.get(agent).map(|v| v.iter().filter(|c| c.expires_at > now).cloned().collect()).unwrap_or_default()
    }

    /// The device confirms it executed every command up to `up_to_seq`.
    pub fn ack_commands(&mut self, actor: &Actor, agent: &str, up_to_seq: u64, now: Ms) -> Res<usize> {
        if !matches!(actor, Actor::Device(d) if d == agent) {
            return Err(GameError::Unauthorized("only the device can acknowledge its commands".into()));
        }
        let acked: Vec<DeviceCommand> = match self.world.outbox.get_mut(agent) {
            Some(v) => {
                let (done, rest): (Vec<_>, Vec<_>) = v.drain(..).partition(|c| c.seq <= up_to_seq);
                *v = rest;
                done
            }
            None => vec![],
        };
        for c in &acked {
            let kinds: Vec<String> = c.actions.iter().map(action_name).collect();
            self.emit(now, "command_acked", Some(agent), None, Source::Device, json!({"seq": c.seq, "actions": kinds, "latency_ms": now - c.issued_at}));
        }
        Ok(acked.len())
    }

    fn add_memory(&mut self, agent: &str, now: Ms, kind: MemoryKind, text: &str, with: Option<&str>, key: Option<&str>) -> Option<String> {
        let s = self.world.strandlings.get_mut(agent)?;
        if let Some(k) = key {
            if s.memories.iter().any(|m| m.key.as_deref() == Some(k)) {
                return None;
            }
        }
        s.next_memory += 1;
        let id = format!("m-{}", s.next_memory);
        s.memories.push(Memory { id: id.clone(), ts: now, kind, text: sanitize_text(text, 280), with: with.map(String::from), public: false, key: key.map(String::from) });
        if s.memories.len() > MAX_MEMORIES {
            // Keep the first (awakening) memory and drop the oldest of the rest.
            s.memories.remove(1);
        }
        self.emit(now, "memory_added", Some(agent), with, Source::Rules, json!({"id": id, "kind": kind}));
        Some(id)
    }

    /// Grants an item once per ledger key. Returns true only when something new was granted.
    fn grant_item(&mut self, agent: &str, item_id: &str, source: &str, ledger_key: &str, now: Ms) -> Res<bool> {
        if !self.content.items.contains_key(item_id) {
            return Err(GameError::Invalid(format!("unknown item {item_id}")));
        }
        if self.world.ledger.contains(ledger_key) {
            return Ok(false);
        }
        let s = self.get_mut(agent)?;
        if s.owns(item_id) {
            self.world.ledger.insert(ledger_key.to_string());
            return Ok(false);
        }
        s.inventory.push(InventoryItem { item_id: item_id.to_string(), acquired_at: now, source: source.to_string() });
        self.world.ledger.insert(ledger_key.to_string());
        let name = self.content.items[item_id].name.clone();
        self.emit(now, "item_granted", Some(agent), None, Source::Rules, json!({"item_id": item_id, "name": name, "source": source}));
        Ok(true)
    }

    // ------------------------------------------------------------ registration & awakening

    /// Presenter registers a Genesis device. The serial is unique and either assigned
    /// (lowest free number) or supplied and validated.
    #[allow(clippy::too_many_arguments)]
    pub fn register_device(
        &mut self,
        actor: &Actor,
        agent_id: &str,
        name: Option<&str>,
        personality: &str,
        species: Option<Species>,
        serial: Option<&str>,
        device_token_hash: String,
        owner_token_hash: String,
        now: Ms,
    ) -> Res<Strandling> {
        self.require_presenter(now, actor, "register_device", Some(agent_id))?;
        let result = self.register_inner(agent_id, name, personality, species, serial, device_token_hash, owner_token_hash, now);
        match &result {
            Ok(s) => self.audit(now, actor, "register_device", Some(agent_id), true, &s.serial_number),
            Err(e) => self.audit(now, actor, "register_device", Some(agent_id), false, &e.to_string()),
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn register_inner(
        &mut self,
        agent_id: &str,
        name: Option<&str>,
        personality: &str,
        species: Option<Species>,
        serial: Option<&str>,
        device_token_hash: String,
        owner_token_hash: String,
        now: Ms,
    ) -> Res<Strandling> {
        if !valid_agent_id(agent_id) {
            return Err(GameError::Invalid("agent_id must be 3-24 chars of [a-z0-9-]".into()));
        }
        if self.world.strandlings.contains_key(agent_id) {
            return Err(GameError::Conflict(format!("agent_id {agent_id} already registered")));
        }
        let profile = self.content.profile(personality).ok_or_else(|| GameError::Invalid(format!("unknown personality {personality}")))?.clone();
        let name = name.map(str::to_string).unwrap_or_else(|| profile.name.clone());
        if !valid_name(&name) {
            return Err(GameError::Invalid("name must be 1-16 chars of A-Z a-z 0-9 space _ -".into()));
        }
        let serial = match serial {
            Some(s) => {
                let n = parse_serial(s).ok_or_else(|| GameError::Invalid(format!("serial {s} must look like GEN-0001 (1..9999)")))?;
                let canonical = format_serial(n);
                if self.world.serials.contains_key(&canonical) {
                    return Err(GameError::Conflict(format!("serial {canonical} is already assigned")));
                }
                canonical
            }
            None => {
                let n = (1..=9999u32).find(|n| !self.world.serials.contains_key(&format_serial(*n))).ok_or_else(|| GameError::Denied("no serial numbers left".into()))?;
                format_serial(n)
            }
        };
        let s = Strandling {
            agent_id: agent_id.to_string(),
            name,
            edition: EDITION.to_string(),
            serial_number: serial.clone(),
            event: EVENT_NAME.to_string(),
            species: species.unwrap_or(profile.species),
            personality: profile.personality.clone(),
            created_at: now,
            awakened_at: None,
            device_token_hash,
            owner_token_hash,
            achievements: vec![],
            memories: vec![],
            inventory: vec![],
            equipped: BTreeMap::new(),
            equipped_ever: BTreeSet::new(),
            outfit_lock_until: None,
            favorite_item: None,
            met: BTreeSet::new(),
            introduced_to: BTreeSet::new(),
            friends: vec![],
            friendship_timeline: vec![],
            stats: Stats::default(),
            activity: None,
            public: PublicSettings::default(),
            approved_cards: BTreeMap::new(),
            next_memory: 0,
            runner: Default::default(),
        };
        self.world.serials.insert(serial.clone(), agent_id.to_string());
        self.world.strandlings.insert(agent_id.to_string(), s.clone());
        self.emit(now, "device_registered", Some(agent_id), None, Source::Presenter, json!({"serial": serial, "personality": s.personality}));
        Ok(s)
    }

    /// True until the first awakening completes. The server asks this before spending an inference.
    pub fn needs_awakening(&self, agent: &str) -> Res<bool> {
        Ok(self.get(agent)?.awakened_at.is_none())
    }

    pub fn offline_greeting(&self, agent: &str, locale: &str) -> Res<String> {
        let s = self.get(agent)?;
        let p = self.content.profile(&s.personality).ok_or_else(|| GameError::Invalid("unknown personality".into()))?;
        let text = p.greetings.get(locale).or_else(|| p.greetings.get("en")).cloned().unwrap_or_default();
        // The template greets as its default creature ("I'm Byte"); this creature may have been given another name.
        Ok(if p.name != s.name { text.replace(&p.name, &s.name) } else { text })
    }

    /// First activation. The caller supplies the greeting (from Strands or the offline fallback).
    /// Calling it again is a no-op that reports `first_time: false`, so the sequence never repeats.
    pub fn activate(&mut self, actor: &Actor, agent: &str, greeting: Option<(&str, Source)>, now: Ms) -> Res<AwakenOutcome> {
        if !matches!(actor, Actor::Device(d) if d == agent) && !matches!(actor, Actor::Presenter(_)) {
            return Err(GameError::Unauthorized("only the badge or a presenter can activate".into()));
        }
        if matches!(actor, Actor::Presenter(_)) {
            self.audit(now, actor, "activate_awakening", Some(agent), true, "");
        }
        let s = self.get(agent)?.clone();
        let profile = self.content.profile(&s.personality).ok_or_else(|| GameError::Invalid("unknown personality".into()))?.clone();
        let expression = first_expression(&s.personality).to_string();
        if s.awakened_at.is_some() {
            return Ok(AwakenOutcome {
                first_time: false,
                serial_number: s.serial_number.clone(),
                greeting: String::new(),
                greeting_source: Source::Rules,
                starter_item: s.equipped.values().next().cloned(),
                expression,
            });
        }
        let (text, src) = match greeting {
            Some((t, src)) if !sanitize_text(t, 84).is_empty() => (sanitize_text(t, 84), src),
            _ => (profile.greetings["en"].clone(), Source::Offline),
        };
        self.get_mut(agent)?.awakened_at = Some(now);
        let starter = self.content.starter_pool[(h64(&["starter", &s.serial_number]) % self.content.starter_pool.len() as u64) as usize].clone();
        self.grant_item(agent, &starter, "starter", &format!("{agent}:starter"), now)?;
        self.equip_unchecked(agent, &starter, now);
        let memory_text = format!("I hatched as {} ({}). My first words: \"{}\"", s.name, s.serial_number, text);
        self.add_memory(agent, now, MemoryKind::Awakening, &memory_text, None, Some("awakening"));
        self.emit(now, "awakened", Some(agent), None, src, json!({"serial": s.serial_number, "greeting": text, "starter_item": starter}));
        self.queue_command(
            now,
            agent,
            &format!("awaken-{agent}"),
            vec![Action::PlayAwakening { greeting: text.clone(), serial: s.serial_number.clone(), starter_item: Some(starter.clone()), species: s.species.as_str().into(), expression: expression.clone() }],
            COMMAND_TTL_MS,
        )?;
        self.after_change(agent, now);
        Ok(AwakenOutcome { first_time: true, serial_number: s.serial_number, greeting: text, greeting_source: src, starter_item: Some(starter), expression })
    }

    /// First button press (or any later one). Counts as the "first interaction".
    pub fn interact(&mut self, actor: &Actor, agent: &str, now: Ms) -> Res<u32> {
        if !actor.is_human_for(agent) {
            return Err(GameError::Unauthorized("interactions come from the owner or the badge".into()));
        }
        self.awakened(agent)?;
        let n = {
            let s = self.get_mut(agent)?;
            s.stats.interactions += 1;
            s.stats.interactions
        };
        self.emit(now, "interaction", Some(agent), None, Source::Device, json!({"count": n}));
        self.after_change(agent, now);
        Ok(n)
    }

    /// Demo-only: wipes one creature back to its pre-awakening state, keeping its identity and serial.
    pub fn reset_device(&mut self, actor: &Actor, agent: &str, now: Ms) -> Res<()> {
        self.require_presenter(now, actor, "reset_device", Some(agent))?;
        if !self.world.demo_mode {
            self.audit(now, actor, "reset_device", Some(agent), false, "demo mode disabled");
            return Err(GameError::Denied("resets require demo mode".into()));
        }
        self.get(agent)?;
        {
            let s = self.get_mut(agent)?;
            s.awakened_at = None;
            s.achievements.clear();
            s.memories.clear();
            s.inventory.clear();
            s.equipped.clear();
            s.equipped_ever.clear();
            s.outfit_lock_until = None;
            s.favorite_item = None;
            s.met.clear();
            s.introduced_to.clear();
            s.friends.clear();
            s.friendship_timeline.clear();
            s.stats = Stats::default();
            s.activity = None;
            s.public = PublicSettings { consent: false, rotation: s.public.rotation + 1, consented_at: None };
            s.approved_cards.clear();
            s.next_memory = 0;
            s.runner = Default::default();
        }
        let prefix = format!("{agent}:");
        let removed_quests: Vec<String> = self.world.quests.values().filter(|q| q.participants.iter().any(|p| p == agent)).map(|q| q.id.clone()).collect();
        self.world.ledger.retain(|k| !k.starts_with(&prefix) && !removed_quests.iter().any(|q| k == &format!("quest-complete:{q}")));
        self.world.outbox.remove(agent);
        self.world.quests.retain(|_, q| !q.participants.iter().any(|p| p == agent));
        self.world.exchanges.retain(|_, e| e.from != agent && e.to != agent);
        self.world.celebrations.retain(|c| !c.participants.iter().any(|p| p == agent));
        self.world.compliments.retain(|k| !k.contains(agent));
        for (id, s) in self.world.strandlings.iter_mut() {
            if id == agent {
                continue;
            }
            s.met.remove(agent);
            s.introduced_to.remove(agent);
            s.friends.retain(|f| f != agent);
            s.friendship_timeline.retain(|t| t.with.as_deref() != Some(agent));
        }
        self.audit(now, actor, "reset_device", Some(agent), true, "");
        self.emit(now, "device_reset", Some(agent), None, Source::Presenter, json!({}));
        Ok(())
    }

    // ------------------------------------------------------------ runner mission

    /// Stores the world the model (or the offline rules) created for this creature. The owner, the creature itself
    /// and the presenter may do it; progress is kept when the world is replaced.
    pub fn set_runner_theme(&mut self, actor: &Actor, agent: &str, theme: crate::runner::RunnerTheme, now: Ms) -> Res<()> {
        self.authorize_self(actor, agent, true)?;
        if !actor.is_human_for(agent) && !matches!(actor, Actor::Presenter(_) | Actor::System | Actor::Agent(_)) {
            return Err(GameError::Unauthorized("only the badge, its owner or a presenter may create a world".into()));
        }
        self.awakened(agent)?;
        let (title, source) = (theme.title.clone(), theme.source);
        self.get_mut(agent)?.runner.theme = Some(theme);
        self.emit(now, "runner_world_created", Some(agent), None, source, json!({"title": title}));
        Ok(())
    }

    pub fn runner_pack(&self, agent: &str) -> Res<Option<crate::runner::RunnerPack>> {
        Ok(crate::runner::pack(agent, &self.get(agent)?.runner))
    }

    /// A finished (or abandoned) run reported by the badge. The server only records it; the level layouts and the
    /// reward rules stay on the server, so a badge cannot grant itself anything beyond "I finished level N".
    pub fn runner_result(&mut self, actor: &Actor, agent: &str, level: usize, cleared: bool, progress_pct: u8, now: Ms) -> Res<()> {
        self.authorize_self(actor, agent, false)?;
        self.awakened(agent)?;
        if level >= crate::runner::LEVELS {
            return Err(GameError::Invalid(format!("level must be 0..{}", crate::runner::LEVELS - 1)));
        }
        let s = self.get_mut(agent)?;
        if s.runner.theme.is_none() {
            return Err(GameError::Conflict("no runner world yet".into()));
        }
        s.runner.cleared.resize(crate::runner::LEVELS, false);
        s.runner.best_pct.resize(crate::runner::LEVELS, 0);
        // The next screen is only reachable after the previous one is cleared.
        if level > 0 && !s.runner.cleared[level - 1] {
            return Err(GameError::Denied("clear the previous screen first".into()));
        }
        s.runner.plays += 1;
        let pct = if cleared { 100 } else { progress_pct.min(99) };
        s.runner.best_pct[level] = s.runner.best_pct[level].max(pct);
        let first_clear = cleared && !s.runner.cleared[level];
        if cleared {
            s.runner.cleared[level] = true;
        }
        let all = s.runner.cleared_count() == crate::runner::LEVELS;
        self.emit(now, if cleared { "runner_level_cleared" } else { "runner_attempt" }, Some(agent), None, Source::Device, json!({"level": level + 1, "progress_pct": pct}));
        if first_clear {
            self.add_memory(agent, now, MemoryKind::Quest, &format!("Cleared runner screen {} of {}.", level + 1, crate::runner::LEVELS), None, Some(&format!("runner:{level}")));
            if all {
                self.add_memory(agent, now, MemoryKind::Quest, "Finished the whole runner course.", None, Some("runner:all"));
            }
        }
        self.after_change(agent, now);
        Ok(())
    }

    // ------------------------------------------------------------ achievements & rewards

    fn condition_met(&self, s: &Strandling, cond: &str) -> bool {
        if cond == "awakened" {
            return s.awakened_at.is_some();
        }
        if let Some(t) = cond.strip_prefix("quest:") {
            return s.stats.completed_templates.get(t).copied().unwrap_or(0) > 0;
        }
        if let Some((key, n)) = cond.split_once(">=") {
            let n: usize = n.parse().unwrap_or(usize::MAX);
            let v = match key {
                "interactions" => s.stats.interactions as usize,
                "friends" => s.friends.len(),
                "equipped_distinct" => s.equipped_ever.len(),
                "quests_completed" => s.stats.quests_completed as usize,
                "sync_dances" => s.stats.sync_dances as usize,
                "met" => s.met.len(),
                "runner_cleared" => s.runner.cleared_count(),
                _ => return false,
            };
            return v >= n;
        }
        false
    }

    /// Evaluates achievements and settles rewards until nothing changes. Deterministic and idempotent.
    fn after_change(&mut self, agent: &str, now: Ms) {
        for _ in 0..6 {
            let mut changed = false;
            let Some(s) = self.world.strandlings.get(agent).cloned() else { return };
            let defs = self.content.achievements.clone();
            for def in defs {
                if !s.has_achievement(&def.id) && self.condition_met(&s, &def.condition) {
                    if let Some(me) = self.world.strandlings.get_mut(agent) {
                        me.achievements.push(AchievementRecord { id: def.id.clone(), unlocked_at: now });
                    }
                    self.emit(now, "achievement_unlocked", Some(agent), None, Source::Rules, json!({"id": def.id, "name": def.name}));
                    self.add_memory(agent, now, MemoryKind::Achievement, &format!("Unlocked the achievement {}.", def.name), None, Some(&format!("ach:{}", def.id)));
                    changed = true;
                }
            }
            if let RewardOutcome::Granted { .. } = self.settle_rewards(agent, now) {
                changed = true;
            }
            if !changed {
                break;
            }
        }
        // The favorite follows taste, so it can change as the inventory grows.
        let fav = self.world.strandlings.get(agent).and_then(|s| fashion::favorite(&self.content, s));
        if let Some(me) = self.world.strandlings.get_mut(agent) {
            me.favorite_item = fav;
        }
    }

    fn reward_eligible(&self, s: &Strandling, req: &crate::content::Requires) -> bool {
        req.achievement.as_ref().is_none_or(|a| s.has_achievement(a)) && req.quest_completed.as_ref().is_none_or(|q| s.stats.completed_templates.get(q).copied().unwrap_or(0) > 0)
    }

    /// Grants every reward the creature is eligible for and has not received.
    fn settle_rewards(&mut self, agent: &str, now: Ms) -> RewardOutcome {
        let Some(s) = self.world.strandlings.get(agent).cloned() else { return RewardOutcome::Denied { reason: "unknown creature".into() } };
        let mut granted = vec![];
        let mut any_eligible = false;
        for r in self.content.rewards.clone() {
            if !self.reward_eligible(&s, &r.requires) {
                continue;
            }
            any_eligible = true;
            for item in &r.items {
                if let Ok(true) = self.grant_item(agent, item, &r.id, &format!("{agent}:{}:{item}", r.id), now) {
                    granted.push(item.clone());
                }
            }
        }
        if !granted.is_empty() {
            RewardOutcome::Granted { items: granted }
        } else if any_eligible {
            RewardOutcome::AlreadyGranted
        } else {
            RewardOutcome::Denied { reason: "no reward conditions are met".into() }
        }
    }

    /// The agent's request path. It cannot grant anything itself: the engine re-derives eligibility
    /// from persisted state and grants through the idempotent ledger.
    pub fn request_reward(&mut self, actor: &Actor, agent: &str, reward_id: &str, now: Ms) -> Res<RewardOutcome> {
        self.authorize_self(actor, agent, false)?;
        self.awakened(agent)?;
        let def = self.content.rewards.iter().find(|r| r.id == reward_id).cloned().ok_or_else(|| GameError::Invalid(format!("unknown reward {reward_id}")))?;
        let s = self.get(agent)?.clone();
        let outcome = if !self.reward_eligible(&s, &def.requires) {
            RewardOutcome::Denied { reason: format!("conditions for {reward_id} are not met") }
        } else {
            let mut granted = vec![];
            for item in &def.items {
                if self.grant_item(agent, item, &def.id, &format!("{agent}:{}:{item}", def.id), now)? {
                    granted.push(item.clone());
                }
            }
            if granted.is_empty() { RewardOutcome::AlreadyGranted } else { RewardOutcome::Granted { items: granted } }
        };
        self.emit(now, "reward_requested", Some(agent), None, Source::Strands, json!({"reward_id": reward_id, "outcome": outcome}));
        if matches!(outcome, RewardOutcome::Granted { .. }) {
            self.after_change(agent, now);
        }
        Ok(outcome)
    }

    /// Presenter grant of an approved event collectible (idempotent per creature + item).
    pub fn presenter_grant(&mut self, actor: &Actor, agent: &str, item_id: &str, now: Ms) -> Res<bool> {
        self.require_presenter(now, actor, "grant_item", Some(agent))?;
        let allowed = self.content.items.get(item_id).map(|i| i.presenter_grantable);
        let r = match allowed {
            None => Err(GameError::Invalid(format!("unknown item {item_id}"))),
            Some(false) => Err(GameError::Denied(format!("{item_id} cannot be granted by presenters"))),
            Some(true) => self.awakened(agent).map(|_| ()).and_then(|_| self.grant_item(agent, item_id, "presenter", &format!("{agent}:presenter:{item_id}"), now)),
        };
        match &r {
            Ok(new) => {
                self.audit(now, actor, "grant_item", Some(agent), true, &format!("{item_id} new={new}"));
                self.after_change(agent, now);
            }
            Err(e) => self.audit(now, actor, "grant_item", Some(agent), false, &e.to_string()),
        }
        r
    }

    // ------------------------------------------------------------ outfits

    fn equip_unchecked(&mut self, agent: &str, item_id: &str, now: Ms) {
        let Some(def) = self.content.items.get(item_id).cloned() else { return };
        if let Some(s) = self.world.strandlings.get_mut(agent) {
            s.equipped.insert(def.slot, item_id.to_string());
            s.equipped_ever.insert(item_id.to_string());
        }
        let _ = self.queue_command(now, agent, &format!("equip-{agent}-{now}"), vec![Action::EquipItem { slot: def.slot, item_id: Some(item_id.to_string()) }], COMMAND_TTL_MS);
    }

    pub fn equip(&mut self, actor: &Actor, agent: &str, item_id: &str, now: Ms) -> Res<()> {
        self.authorize_self(actor, agent, true)?;
        self.awakened(agent)?;
        let def = self.content.items.get(item_id).cloned().ok_or_else(|| GameError::Invalid(format!("unknown item {item_id}")))?;
        let s = self.get(agent)?;
        if !s.owns(item_id) {
            return Err(GameError::Denied(format!("{agent} does not own {item_id}")));
        }
        let human = actor.is_human_for(agent);
        if !human && s.outfit_lock_until.is_some_and(|t| t > now) {
            return Err(GameError::Denied("outfit is locked by a human override".into()));
        }
        if human {
            let lock = now + self.world.config.outfit_lock_s as i64 * 1000;
            self.get_mut(agent)?.outfit_lock_until = Some(lock);
        }
        self.equip_unchecked(agent, item_id, now);
        let src = if human { Source::Device } else { Source::Strands };
        self.emit(now, "item_equipped", Some(agent), None, src, json!({"item_id": item_id, "slot": def.slot, "by": actor.label()}));
        self.after_change(agent, now);
        Ok(())
    }

    pub fn unequip(&mut self, actor: &Actor, agent: &str, slot: Slot, now: Ms) -> Res<()> {
        self.authorize_self(actor, agent, true)?;
        let human = actor.is_human_for(agent);
        let s = self.get(agent)?;
        if !human && s.outfit_lock_until.is_some_and(|t| t > now) {
            return Err(GameError::Denied("outfit is locked by a human override".into()));
        }
        if human {
            let lock = now + self.world.config.outfit_lock_s as i64 * 1000;
            self.get_mut(agent)?.outfit_lock_until = Some(lock);
        }
        if self.get_mut(agent)?.equipped.remove(&slot).is_some() {
            self.queue_command(now, agent, &format!("unequip-{agent}-{now}"), vec![Action::EquipItem { slot, item_id: None }], COMMAND_TTL_MS)?;
            self.emit(now, "item_unequipped", Some(agent), None, Source::Device, json!({"slot": slot}));
        }
        Ok(())
    }

    /// Humans can release the lock early (the agent may then style itself again).
    pub fn clear_outfit_lock(&mut self, actor: &Actor, agent: &str) -> Res<()> {
        if !actor.is_human_for(agent) {
            return Err(GameError::Unauthorized("only humans control the outfit lock".into()));
        }
        self.get_mut(agent)?.outfit_lock_until = None;
        Ok(())
    }

    pub fn suggest_outfit(&self, agent: &str, occasion: Option<&str>) -> Res<BTreeMap<Slot, String>> {
        Ok(fashion::best_outfit(&self.content, self.awakened(agent)?, occasion))
    }

    /// The agent applies an outfit it chose. Every piece is validated like a manual equip.
    pub fn apply_outfit(&mut self, actor: &Actor, agent: &str, outfit: &BTreeMap<Slot, String>, now: Ms) -> Res<usize> {
        let mut n = 0;
        for (slot, item) in outfit {
            let def = self.content.items.get(item).ok_or_else(|| GameError::Invalid(format!("unknown item {item}")))?;
            if def.slot != *slot {
                return Err(GameError::Invalid(format!("{item} does not fit slot {}", slot.as_str())));
            }
            if self.get(agent)?.equipped.get(slot) == Some(item) {
                continue;
            }
            self.equip(actor, agent, item, now)?;
            n += 1;
        }
        Ok(n)
    }

    // ------------------------------------------------------------ social

    /// Two awakened creatures are near each other (BLE/LoRa beacon on hardware, a presenter in the simulator).
    /// Proximity is only discovery, never authentication.
    pub fn proximity(&mut self, actor: &Actor, a: &str, b: &str, now: Ms) -> Res<bool> {
        let allowed = matches!(actor, Actor::Presenter(_)) || matches!(actor, Actor::Device(d) if d == a || d == b);
        if !allowed {
            return Err(GameError::Unauthorized("proximity is reported by a badge or a presenter".into()));
        }
        if matches!(actor, Actor::Presenter(_)) {
            self.audit(now, actor, "simulate_proximity", Some(a), true, b);
        }
        if a == b {
            return Err(GameError::Invalid("a creature cannot meet itself".into()));
        }
        self.awakened(a)?;
        self.awakened(b)?;
        let first = !self.get(a)?.met.contains(b);
        if first {
            self.get_mut(a)?.met.insert(b.to_string());
            self.get_mut(b)?.met.insert(a.to_string());
            self.emit(now, "discovered", Some(a), Some(b), Source::Device, json!({}));
            let (na, nb) = (self.get(a)?.name.clone(), self.get(b)?.name.clone());
            self.add_memory(a, now, MemoryKind::Encounter, &format!("I noticed {nb} nearby for the first time."), Some(b), Some(&format!("met:{b}")));
            self.add_memory(b, now, MemoryKind::Encounter, &format!("I noticed {na} nearby for the first time."), Some(a), Some(&format!("met:{a}")));
            self.after_change(a, now);
            self.after_change(b, now);
        }
        Ok(first)
    }

    /// `from` introduces itself to `to`. When both have introduced themselves, they become friends.
    pub fn introduce(&mut self, actor: &Actor, from: &str, to: &str, message: &str, source: Source, now: Ms) -> Res<bool> {
        self.authorize_self(actor, from, true)?;
        self.awakened(from)?;
        self.awakened(to)?;
        if !self.get(from)?.met.contains(to) {
            return Err(GameError::Denied("creatures must discover each other first".into()));
        }
        let message = sanitize_text(message, 120);
        self.get_mut(from)?.introduced_to.insert(to.to_string());
        self.emit(now, "introduced", Some(from), Some(to), source, json!({"message": message}));
        let mutual = self.get(to)?.introduced_to.contains(from);
        if mutual && !self.get(from)?.friends.iter().any(|f| f == to) {
            let (nf, nt) = (self.get(from)?.name.clone(), self.get(to)?.name.clone());
            for (x, y, ny) in [(from, to, nt.clone()), (to, from, nf.clone())] {
                let s = self.get_mut(x)?;
                s.friends.push(y.to_string());
                s.friendship_timeline.push(TimelineEntry { ts: now, kind: "friendship".into(), with: Some(y.to_string()), text: format!("Became friends with {ny}.") });
            }
            self.emit(now, "friendship_established", Some(from), Some(to), Source::Rules, json!({"names": [nf, nt]}));
            self.add_memory(from, now, MemoryKind::Encounter, &format!("{nt} and I introduced ourselves and became friends."), Some(to), Some(&format!("friend:{to}")));
            self.add_memory(to, now, MemoryKind::Encounter, &format!("{nf} and I introduced ourselves and became friends."), Some(from), Some(&format!("friend:{from}")));
            self.after_change(from, now);
            self.after_change(to, now);
            return Ok(true);
        }
        Ok(false)
    }

    /// Idempotent encounter memory written by the agent (`key` makes retries safe).
    pub fn remember_encounter(&mut self, actor: &Actor, agent: &str, other: &str, text: &str, key: &str, now: Ms) -> Res<Option<String>> {
        self.authorize_self(actor, agent, false)?;
        self.awakened(agent)?;
        if !self.get(agent)?.met.contains(other) {
            return Err(GameError::Denied("cannot remember someone you have not met".into()));
        }
        Ok(self.add_memory(agent, now, MemoryKind::Encounter, text, Some(other), Some(&format!("enc:{other}:{}", sanitize_text(key, 40)))))
    }

    pub fn compliment(&mut self, actor: &Actor, from: &str, to: &str, item_id: &str, text: &str, source: Source, now: Ms) -> Res<bool> {
        self.authorize_self(actor, from, false)?;
        if !self.get(from)?.met.contains(to) {
            return Err(GameError::Denied("compliments need an encounter".into()));
        }
        if self.get(to)?.equipped.values().all(|i| i != item_id) {
            return Err(GameError::Invalid(format!("{to} is not wearing {item_id}")));
        }
        let key = format!("{from}:{to}:{item_id}");
        if !self.world.compliments.insert(key) {
            return Ok(false); // already complimented that piece
        }
        let text = sanitize_text(text, 84);
        self.emit(now, "compliment", Some(from), Some(to), source, json!({"item_id": item_id, "text": text}));
        self.queue_command(now, to, &format!("compliment-{from}-{now}"), vec![Action::DisplayMessage { text, duration_ms: 4000 }], 30_000)?;
        Ok(true)
    }

    /// The agent celebrates an achievement it actually holds: a short display reaction on its own badge, once per achievement.
    pub fn celebrate_achievement(&mut self, actor: &Actor, agent: &str, achievement_id: &str, text: &str, now: Ms) -> Res<bool> {
        self.authorize_self(actor, agent, false)?;
        if !self.get(agent)?.has_achievement(achievement_id) {
            return Err(GameError::Denied(format!("{agent} has not unlocked {achievement_id}")));
        }
        if !self.world.ledger.insert(format!("{agent}:celebrate:{achievement_id}")) {
            return Ok(false);
        }
        let text = sanitize_text(text, 84);
        self.queue_command(
            now,
            agent,
            &format!("ach-{achievement_id}"),
            vec![Action::DisplayExpression { expression: "celebrating".into() }, Action::DisplayMessage { text: text.clone(), duration_ms: 4000 }, Action::PlaySound { tone: "success".into() }],
            30_000,
        )?;
        self.emit(now, "achievement_celebrated", Some(agent), None, Source::Strands, json!({"id": achievement_id, "text": text}));
        Ok(true)
    }

    pub fn recommend_matching(&mut self, actor: &Actor, from: &str, to: &str, now: Ms) -> Res<Vec<String>> {
        self.authorize_self(actor, from, false)?;
        if !self.get(from)?.friends.iter().any(|f| f == to) {
            return Err(GameError::Denied("recommendations are for friends".into()));
        }
        let rec = fashion::matching_for_friend(&self.content, self.get(from)?, self.get(to)?);
        self.emit(now, "outfit_recommended", Some(from), Some(to), Source::Strands, json!({"items": rec, "theme": fashion::theme(&self.content, self.get(from)?)}));
        Ok(rec)
    }

    // ------------------------------------------------------------ exchanges (human-approved)

    pub fn propose_exchange(&mut self, actor: &Actor, from: &str, give: &str, to: &str, want: &str, now: Ms) -> Res<String> {
        self.authorize_self(actor, from, false)?;
        if !self.get(from)?.friends.iter().any(|f| f == to) {
            return Err(GameError::Denied("exchanges are between friends".into()));
        }
        for (who, item) in [(from, give), (to, want)] {
            let def = self.content.items.get(item).ok_or_else(|| GameError::Invalid(format!("unknown item {item}")))?;
            if !def.tradeable {
                return Err(GameError::Denied(format!("{item} is bound to its owner")));
            }
            if !self.get(who)?.owns(item) {
                return Err(GameError::Denied(format!("{who} does not own {item}")));
            }
        }
        let id = format!("x-{}", self.world.seq + 1);
        self.world.exchanges.insert(id.clone(), Exchange { id: id.clone(), from: from.into(), to: to.into(), give_item: give.into(), want_item: want.into(), state: ExchangeState::Proposed, approvals: BTreeSet::new(), created_at: now });
        self.emit(now, "exchange_proposed", Some(from), Some(to), Source::Strands, json!({"id": id, "give": give, "want": want}));
        Ok(id)
    }

    /// Only a human (owner or badge button) can approve. Agents and presenters cannot.
    pub fn approve_exchange(&mut self, actor: &Actor, id: &str, now: Ms) -> Res<ExchangeState> {
        let who = match actor {
            Actor::Owner(a) | Actor::Device(a) => a.clone(),
            _ => return Err(GameError::Unauthorized("only the human owners approve item transfers".into())),
        };
        let ex = self.world.exchanges.get(id).cloned().ok_or_else(|| GameError::NotFound(format!("exchange {id}")))?;
        if ex.state != ExchangeState::Proposed {
            return Err(GameError::Conflict("exchange is closed".into()));
        }
        if who != ex.from && who != ex.to {
            return Err(GameError::Unauthorized("not a party to this exchange".into()));
        }
        let done = {
            let e = self.world.exchanges.get_mut(id).ok_or_else(|| GameError::NotFound(id.into()))?;
            e.approvals.insert(who.clone());
            e.approvals.len() == 2
        };
        if !done {
            return Ok(ExchangeState::Proposed);
        }
        let key = format!("exchange:{id}");
        if !self.world.ledger.insert(key) {
            return Ok(ExchangeState::Completed);
        }
        if !self.get(&ex.from)?.owns(&ex.give_item) || !self.get(&ex.to)?.owns(&ex.want_item) {
            return Err(GameError::Conflict("ownership changed; exchange cancelled".into()));
        }
        for (src, dst, item) in [(&ex.from, &ex.to, &ex.give_item), (&ex.to, &ex.from, &ex.want_item)] {
            let slot = self.content.items[item].slot;
            let s = self.get_mut(src)?;
            s.inventory.retain(|i| &i.item_id != item);
            if s.equipped.get(&slot) == Some(item) {
                s.equipped.remove(&slot);
            }
            self.get_mut(dst)?.inventory.push(InventoryItem { item_id: item.clone(), acquired_at: now, source: format!("exchange:{id}") });
        }
        if let Some(e) = self.world.exchanges.get_mut(id) {
            e.state = ExchangeState::Completed;
        }
        self.emit(now, "exchange_completed", Some(&ex.from), Some(&ex.to), Source::Rules, json!({"id": id}));
        self.after_change(&ex.from, now);
        self.after_change(&ex.to, now);
        Ok(ExchangeState::Completed)
    }

    pub fn reject_exchange(&mut self, actor: &Actor, id: &str, now: Ms) -> Res<()> {
        let who = match actor {
            Actor::Owner(a) | Actor::Device(a) => a.clone(),
            _ => return Err(GameError::Unauthorized("only owners reject exchanges".into())),
        };
        let e = self.world.exchanges.get_mut(id).ok_or_else(|| GameError::NotFound(format!("exchange {id}")))?;
        if who != e.from && who != e.to {
            return Err(GameError::Unauthorized("not a party to this exchange".into()));
        }
        e.state = ExchangeState::Rejected;
        self.emit(now, "exchange_rejected", Some(&who), None, Source::Device, json!({"id": id}));
        Ok(())
    }

    // ------------------------------------------------------------ quests

    fn pair_key(a: &str, b: &str) -> (String, String) {
        if a < b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) }
    }

    pub fn quest_template(&self, id: &str) -> Res<&QuestTemplate> {
        self.content.quests.get(id).ok_or_else(|| GameError::Invalid(format!("unknown quest template {id}")))
    }

    /// An agent (or presenter) proposes a collaborative quest from a deterministic template.
    /// `flavor` is the creative text (Strands or fallback); it is validated and truncated here.
    pub fn propose_quest(&mut self, actor: &Actor, template_id: &str, initiator: &str, partner: &str, flavor: QuestFlavor, now: Ms) -> Res<Quest> {
        if matches!(actor, Actor::Presenter(_)) {
            self.audit(now, actor, "trigger_quest", Some(initiator), true, &format!("{template_id} with {partner}"));
        } else {
            self.authorize_self(actor, initiator, false)?;
        }
        let tpl = self.quest_template(template_id)?.clone();
        if initiator == partner {
            return Err(GameError::Invalid("a quest needs two different creatures".into()));
        }
        self.awakened(initiator)?;
        self.awakened(partner)?;
        if !self.get(initiator)?.friends.iter().any(|f| f == partner) {
            return Err(GameError::Denied("quests are for friends: introduce first".into()));
        }
        let (pa, pb) = Self::pair_key(initiator, partner);
        let same_pair = |q: &&Quest| q.participants.contains(&pa) && q.participants.contains(&pb);
        if tpl.once_per_pair && self.world.quests.values().filter(same_pair).any(|q| q.template_id == template_id && matches!(q.state, QuestState::Completed | QuestState::Active | QuestState::Proposed)) {
            return Err(GameError::Conflict(format!("{template_id} can only happen once per pair")));
        }
        for who in [initiator, partner] {
            if self.world.quests.values().any(|q| q.participants.iter().any(|p| p == who) && matches!(q.state, QuestState::Active | QuestState::Proposed) && q.expires_at > now) {
                return Err(GameError::Conflict(format!("{who} is already in a quest")));
            }
        }
        let n = self.world.quests.values().filter(same_pair).filter(|q| q.template_id == template_id).count() + 1;
        let id = format!("q-{template_id}-{pa}-{pb}-{n}");
        let sequence: Vec<String> = (0..tpl.steps).map(|i| SEQUENCE_SYMBOLS[(h64(&["seq", &id, &i.to_string()]) % 4) as usize].to_string()).collect();
        let flavor = QuestFlavor {
            title: sanitize_text(&flavor.title, 40),
            description: sanitize_text(&flavor.description, 160),
            celebration: sanitize_text(&flavor.celebration, 84),
            source: flavor.source,
        };
        let q = Quest {
            id: id.clone(),
            template_id: template_id.to_string(),
            genesis: tpl.genesis_only,
            initiator: initiator.to_string(),
            participants: vec![initiator.to_string(), partner.to_string()],
            state: QuestState::Proposed,
            decisions: [(initiator.to_string(), Decision::Pending), (partner.to_string(), Decision::Pending)].into_iter().collect(),
            decision_reasons: BTreeMap::new(),
            flavor,
            sequence,
            next_step: 0,
            steps: tpl.steps,
            beats: BTreeMap::new(),
            submissions: vec![],
            created_at: now,
            expires_at: now + tpl.ttl_s as i64 * 1000,
            completed_at: None,
            auto_players: vec![],
        };
        self.world.quests.insert(id.clone(), q.clone());
        self.emit(now, "quest_proposed", Some(initiator), Some(partner), q.flavor.source, json!({"quest_id": id, "template": template_id, "title": q.flavor.title}));
        Ok(q)
    }

    /// Deterministic fallback decision, used by the offline brain. A live agent decides for itself.
    pub fn default_decision(&self, quest_id: &str, agent: &str) -> Res<(bool, String)> {
        let q = self.world.quests.get(quest_id).ok_or_else(|| GameError::NotFound(quest_id.into()))?;
        let s = self.get(agent)?;
        let tpl = self.quest_template(&q.template_id)?;
        let base = self.content.profile(&s.personality).map(|p| p.quest_accept_base).unwrap_or(50);
        let friend_bonus = if q.participants.iter().any(|p| s.friends.contains(p)) { 15 } else { 0 };
        let threshold = (base + tpl.accept_bonus + friend_bonus).min(100);
        let roll = (h64(&["accept", quest_id, agent]) % 100) as u32;
        let accept = roll < threshold;
        Ok((accept, if accept { "I want to try this together.".into() } else { "Not right now.".into() }))
    }

    /// Each participant decides independently. The quest starts only when everyone accepted.
    pub fn decide_quest(&mut self, actor: &Actor, quest_id: &str, agent: &str, accept: bool, reason: &str, source: Source, now: Ms) -> Res<QuestState> {
        self.authorize_self(actor, agent, false)?;
        let q = self.world.quests.get(quest_id).cloned().ok_or_else(|| GameError::NotFound(format!("quest {quest_id}")))?;
        if q.state != QuestState::Proposed {
            return Err(GameError::Conflict(format!("quest is {:?}", q.state)));
        }
        if q.expires_at <= now {
            self.expire(quest_id, now);
            return Err(GameError::Conflict("quest expired".into()));
        }
        if !q.participants.iter().any(|p| p == agent) {
            return Err(GameError::Unauthorized("not a participant".into()));
        }
        if q.decisions.get(agent) != Some(&Decision::Pending) {
            return Err(GameError::Conflict("already decided".into()));
        }
        let state = {
            let qm = self.world.quests.get_mut(quest_id).ok_or_else(|| GameError::NotFound(quest_id.into()))?;
            qm.decisions.insert(agent.to_string(), if accept { Decision::Accepted } else { Decision::Declined });
            qm.decision_reasons.insert(agent.to_string(), sanitize_text(reason, 100));
            if !accept {
                qm.state = QuestState::Declined;
            } else if qm.decisions.values().all(|d| *d == Decision::Accepted) {
                qm.state = QuestState::Active;
            }
            qm.state
        };
        let other = q.participants.iter().find(|p| *p != agent).cloned();
        self.emit(now, "quest_decision", Some(agent), other.as_deref(), source, json!({"quest_id": quest_id, "accept": accept, "reason": sanitize_text(reason, 100)}));
        if state == QuestState::Active {
            self.emit(now, "quest_started", Some(&q.initiator), None, Source::Rules, json!({"quest_id": quest_id}));
        }
        Ok(state)
    }

    /// What a participant sees on its own badge for a sequence relay: only its own steps.
    pub fn clue(&self, quest_id: &str, agent: &str) -> Res<Vec<(u32, String)>> {
        let q = self.world.quests.get(quest_id).ok_or_else(|| GameError::NotFound(quest_id.into()))?;
        let idx = q.participants.iter().position(|p| p == agent).ok_or_else(|| GameError::Unauthorized("not a participant".into()))?;
        Ok(q.sequence.iter().enumerate().filter(|(i, _)| i % 2 == idx).map(|(i, s)| (i as u32, s.clone())).collect())
    }

    /// Mark participants that answer for themselves, so one physical badge can play with a software partner.
    pub fn set_auto_players(&mut self, quest_id: &str, who: &[String]) -> Res<()> {
        let q = self.world.quests.get_mut(quest_id).ok_or_else(|| GameError::NotFound(format!("quest {quest_id}")))?;
        for w in who {
            if !q.participants.contains(w) {
                return Err(GameError::Invalid(format!("{w} is not in quest {quest_id}")));
            }
            if !q.auto_players.contains(w) {
                q.auto_players.push(w.clone());
            }
        }
        Ok(())
    }

    /// Sequence relay: while the next step belongs to an automatic player, play it. Returns how many steps were played.
    pub fn auto_play_relay(&mut self, quest_id: &str, now: Ms) -> u32 {
        let mut played = 0;
        while played < 64 {
            let Some(q) = self.world.quests.get(quest_id).cloned() else { break };
            if q.state != QuestState::Active || q.auto_players.is_empty() {
                break;
            }
            if !self.quest_template(&q.template_id).map(|t| t.mechanic == "sequence_relay").unwrap_or(false) {
                break;
            }
            let step = q.next_step as usize;
            let Some(sym) = q.sequence.get(step).cloned() else { break };
            let who = q.participants[step % 2].clone();
            if !q.auto_players.contains(&who) {
                break;
            }
            if self.submit_quest_step(&Actor::Device(who.clone()), quest_id, &who, step as u32, Some(&sym), None, now).is_err() {
                break;
            }
            played += 1;
        }
        played
    }

    /// Beat sync: automatic players tap 60 ms after a human tap on the same step. Returns how many taps were added.
    pub fn auto_play_beat(&mut self, quest_id: &str, step: u32, tap_ms: Ms, now: Ms) -> u32 {
        let Some(q) = self.world.quests.get(quest_id).cloned() else { return 0 };
        if q.state != QuestState::Active || !self.quest_template(&q.template_id).map(|t| t.mechanic == "beat_sync").unwrap_or(false) {
            return 0;
        }
        let mut n = 0;
        for who in q.auto_players.iter() {
            if self.submit_quest_step(&Actor::Device(who.clone()), quest_id, who, step, None, Some(tap_ms + 60), now).is_ok() {
                n += 1;
            }
        }
        n
    }

    /// Challenge input. `symbol` for sequence relays, `tap_ms` for beat sync. Completion is decided here only.
    pub fn submit_quest_step(&mut self, actor: &Actor, quest_id: &str, agent: &str, step: u32, symbol: Option<&str>, tap_ms: Option<Ms>, now: Ms) -> Res<QuestProgress> {
        self.authorize_self(actor, agent, false)?;
        let q = self.world.quests.get(quest_id).cloned().ok_or_else(|| GameError::NotFound(format!("quest {quest_id}")))?;
        if q.state != QuestState::Active {
            return Err(GameError::Conflict(format!("quest is {:?}", q.state)));
        }
        if q.expires_at <= now {
            self.expire(quest_id, now);
            return Err(GameError::Conflict("quest expired".into()));
        }
        let idx = q.participants.iter().position(|p| p == agent).ok_or_else(|| GameError::Unauthorized("not a participant".into()))?;
        let tpl = self.quest_template(&q.template_id)?.clone();
        let mut accepted = false;
        let done;
        {
            let qm = self.world.quests.get_mut(quest_id).ok_or_else(|| GameError::NotFound(quest_id.into()))?;
            match tpl.mechanic.as_str() {
                "sequence_relay" => {
                    let sym = symbol.ok_or_else(|| GameError::Invalid("symbol required".into()))?;
                    let my_turn = step == qm.next_step && (step as usize) % 2 == idx;
                    let ok = my_turn && qm.sequence.get(step as usize).map(String::as_str) == Some(sym);
                    qm.submissions.push(Submission { agent_id: agent.to_string(), step, symbol: Some(sym.to_string()), tap_ms: None, ts: now, ok });
                    if ok {
                        qm.next_step += 1;
                        accepted = true;
                    } else if my_turn {
                        qm.next_step = 0; // wrong symbol on your own turn restarts the relay
                    }
                    done = qm.next_step >= qm.steps;
                }
                "beat_sync" => {
                    let t = tap_ms.ok_or_else(|| GameError::Invalid("tap_ms required".into()))?;
                    qm.beats.entry(agent.to_string()).or_default().push(t);
                    qm.submissions.push(Submission { agent_id: agent.to_string(), step, symbol: None, tap_ms: Some(t), ts: now, ok: true });
                    accepted = true;
                    let tol = tpl.tolerance_ms.unwrap_or(300);
                    let (a, b) = (qm.beats.get(&qm.participants[0]).cloned().unwrap_or_default(), qm.beats.get(&qm.participants[1]).cloned().unwrap_or_default());
                    let mut matched = 0usize;
                    for k in 0..a.len().min(b.len()) {
                        if (a[k] - b[k]).abs() <= tol { matched += 1 } else { break }
                    }
                    if a.len().min(b.len()) > matched {
                        // A mistimed pair: drop everything from that beat so both can retry it.
                        for v in qm.beats.values_mut() { v.truncate(matched); }
                    }
                    qm.next_step = matched as u32;
                    done = matched as u32 >= qm.steps;
                }
                other => return Err(GameError::Invalid(format!("unknown mechanic {other}"))),
            }
        }
        self.emit(now, "quest_progress", Some(agent), None, Source::Device, json!({"quest_id": quest_id, "step": step, "accepted": accepted}));
        let mut celebration = None;
        if done {
            celebration = Some(self.complete_quest(quest_id, &tpl, now)?);
        }
        let q = self.world.quests.get(quest_id).cloned().ok_or_else(|| GameError::NotFound(quest_id.into()))?;
        Ok(QuestProgress { quest_id: quest_id.to_string(), state: q.state, next_step: q.next_step, steps: q.steps, accepted_step: accepted, celebration })
    }

    fn complete_quest(&mut self, quest_id: &str, tpl: &QuestTemplate, now: Ms) -> Res<Celebration> {
        let key = format!("quest-complete:{quest_id}");
        if !self.world.ledger.insert(key) {
            return Err(GameError::Conflict("quest already completed".into()));
        }
        let (parts, flavor) = {
            let q = self.world.quests.get_mut(quest_id).ok_or_else(|| GameError::NotFound(quest_id.into()))?;
            q.state = QuestState::Completed;
            q.completed_at = Some(now);
            (q.participants.clone(), q.flavor.clone())
        };
        let names: Vec<String> = parts.iter().map(|p| self.world.strandlings.get(p).map(|s| s.name.clone()).unwrap_or_default()).collect();
        for (i, p) in parts.iter().enumerate() {
            let other = &parts[1 - i];
            {
                let s = self.get_mut(p)?;
                s.stats.quests_completed += 1;
                *s.stats.completed_templates.entry(tpl.id.clone()).or_default() += 1;
                if tpl.sync_dance {
                    s.stats.sync_dances += 1;
                }
            }
            let text = if tpl.genesis_only {
                format!("The First Encounter: {} and I solved \"{}\" together. {}", names[1 - i], flavor.title, flavor.celebration)
            } else {
                format!("{} and I completed \"{}\".", names[1 - i], flavor.title)
            };
            self.add_memory(p, now, MemoryKind::Quest, &text, Some(other), Some(&format!("quest:{quest_id}")));
        }
        let id = format!("cel-{quest_id}");
        let cel = Celebration {
            id: id.clone(),
            quest_id: quest_id.to_string(),
            participants: parts.clone(),
            start_at: now + CELEBRATION_LEAD_MS,
            duration_ms: 12_000,
            animation: if tpl.genesis_only { "genesis-dance".into() } else { "dance".into() },
            message: flavor.celebration.clone(),
        };
        self.world.celebrations.push(cel.clone());
        self.emit(now, "quest_completed", Some(&parts[0]), Some(&parts[1]), Source::Rules, json!({"quest_id": quest_id, "template": tpl.id, "title": flavor.title}));
        self.emit(now, "celebration", Some(&parts[0]), Some(&parts[1]), Source::Rules, json!({"id": id, "start_at": cel.start_at, "animation": cel.animation, "message": cel.message}));
        for p in &parts {
            // Same correlation id and the same absolute start time on both badges = synchronized animation.
            self.queue_command(now, p, &id, vec![Action::Celebrate { animation: cel.animation.clone(), start_at: cel.start_at, duration_ms: cel.duration_ms, message: cel.message.clone() }, Action::PlaySound { tone: "celebrate".into() }], 30_000)?;
            self.set_activity_inner(p, "celebrate", 12, "quest completed", None, Source::Rules, now);
        }
        for p in &parts {
            self.after_change(p, now);
        }
        Ok(cel)
    }

    fn expire(&mut self, quest_id: &str, now: Ms) {
        if let Some(q) = self.world.quests.get_mut(quest_id) {
            if matches!(q.state, QuestState::Proposed | QuestState::Active) {
                q.state = QuestState::Expired;
                self.emit(now, "quest_expired", None, None, Source::Rules, json!({"quest_id": quest_id}));
            }
        }
    }

    /// Expires overdue quests and exchanges. Call from a timer.
    pub fn tick(&mut self, now: Ms) {
        let overdue: Vec<String> = self.world.quests.values().filter(|q| matches!(q.state, QuestState::Proposed | QuestState::Active) && q.expires_at <= now).map(|q| q.id.clone()).collect();
        for id in overdue {
            self.expire(&id, now);
        }
    }

    // ------------------------------------------------------------ activities & autonomy

    fn set_activity_inner(&mut self, agent: &str, activity: &str, duration_s: u32, reason: &str, speech: Option<String>, source: Source, now: Ms) {
        let until = now + duration_s as i64 * 1000;
        if let Some(s) = self.world.strandlings.get_mut(agent) {
            s.activity = Some(CurrentActivity { activity: activity.to_string(), since: now, until, source, reason: sanitize_text(reason, 120), speech: speech.clone() });
        }
        let prop = self.content.activities.get(activity).and_then(|a| a.prop.clone());
        let _ = self.queue_command(now, agent, &format!("act-{agent}-{now}"), vec![Action::StartActivity { activity: activity.to_string(), duration_s, start_at: now, prop }], COMMAND_TTL_MS);
        self.emit(now, "activity_started", Some(agent), None, source, json!({"activity": activity, "duration_s": duration_s, "reason": sanitize_text(reason, 120), "speech": speech}));
    }

    /// A high-level activity chosen by Strands (or the deterministic fallback). Firmware animates it locally.
    pub fn start_activity(&mut self, actor: &Actor, agent: &str, activity: &str, duration_s: Option<u32>, reason: &str, speech: Option<&str>, source: Source, now: Ms) -> Res<()> {
        self.authorize_self(actor, agent, true)?;
        self.awakened(agent)?;
        let def = self.content.activities.get(activity).cloned().ok_or_else(|| GameError::Invalid(format!("unknown activity {activity}")))?;
        if !def.cloud_selectable && matches!(actor, Actor::Agent(_)) {
            return Err(GameError::Denied(format!("{activity} is started by the engine, not by the agent")));
        }
        if let Some(cur) = &self.get(agent)?.activity {
            let busy = cur.until > now && self.content.activities.get(&cur.activity).is_some_and(|d| !d.interruptible);
            if busy && !matches!(actor, Actor::Presenter(_)) {
                return Err(GameError::Denied("current activity cannot be interrupted".into()));
            }
        }
        if self.world.config.quiet_mode && matches!(activity, "dance") {
            return Err(GameError::Denied("quiet mode is on".into()));
        }
        let d = duration_s.unwrap_or(def.min_s).clamp(def.min_s, def.max_s);
        let sp = speech.map(|s| sanitize_text(s, 84)).filter(|s| !s.is_empty());
        self.set_activity_inner(agent, activity, d, reason, sp, source, now);
        Ok(())
    }

    /// The firmware chose an activity locally (its own scheduler). Recorded for the dashboard; no command is queued.
    pub fn record_local_activity(&mut self, actor: &Actor, agent: &str, activity: &str, duration_s: u32, now: Ms) -> Res<()> {
        if !matches!(actor, Actor::Device(d) if d == agent) && !matches!(actor, Actor::System) {
            return Err(GameError::Unauthorized("only the badge reports local activity".into()));
        }
        self.awakened(agent)?;
        let def = self.content.activities.get(activity).cloned().ok_or_else(|| GameError::Invalid(format!("unknown activity {activity}")))?;
        let secs = duration_s.clamp(def.min_s, def.max_s);
        let until = now + secs as i64 * 1000;
        if let Some(s) = self.world.strandlings.get_mut(agent) {
            s.activity = Some(CurrentActivity { activity: activity.to_string(), since: now, until, source: Source::Device, reason: "local firmware schedule".into(), speech: None });
        }
        self.emit(now, "activity_started", Some(agent), None, Source::Device, json!({"activity": activity, "duration_s": secs, "reason": "local firmware schedule", "speech": null}));
        Ok(())
    }

    /// Reserves one model inference for `agent`, enforcing per-device and global caps and the
    /// presenter kill switches. Returns why a call is denied so the caller can fall back to rules.
    pub fn acquire_inference(&mut self, agent: &str, now: Ms) -> Result<(), String> {
        let cfg = self.world.config.clone();
        if !cfg.cloud_enabled {
            return Err("cloud inference disabled by presenter".into());
        }
        if cfg.offline_mode {
            return Err("offline demo mode".into());
        }
        let hour = 3_600_000;
        let dq = self.world.inference_device.entry(agent.to_string()).or_default();
        while dq.front().is_some_and(|t| now - *t >= hour) {
            dq.pop_front();
        }
        if dq.len() as u32 >= cfg.max_inferences_per_device_per_hour {
            return Err("per-device hourly inference cap reached".into());
        }
        let g = &mut self.world.inference_global;
        while g.front().is_some_and(|t| now - *t >= 60_000) {
            g.pop_front();
        }
        if g.len() as u32 >= cfg.max_inferences_global_per_minute {
            return Err("global per-minute inference cap reached".into());
        }
        g.push_back(now);
        self.world.inference_device.entry(agent.to_string()).or_default().push_back(now);
        Ok(())
    }

    pub fn record_tool_call(&mut self, agent: &str, tool: &str, ok: bool, latency_ms: u64, summary: &str, now: Ms) {
        self.emit(now, "tool_invoked", Some(agent), None, Source::Strands, json!({"tool": tool, "ok": ok, "latency_ms": latency_ms, "summary": sanitize_text(summary, 160)}));
    }

    pub fn record_event(&mut self, now: Ms, kind: &str, agent: Option<&str>, source: Source, data: Value) {
        self.emit(now, kind, agent, None, source, data);
    }

    // ------------------------------------------------------------ presenter configuration

    pub fn set_config(&mut self, actor: &Actor, f: impl FnOnce(&mut AutonomyConfig), now: Ms) -> Res<AutonomyConfig> {
        self.require_presenter(now, actor, "configure_autonomy", None)?;
        f(&mut self.world.config);
        let c = &mut self.world.config;
        c.local_activity_min_s = c.local_activity_min_s.clamp(5, 600);
        c.local_activity_max_s = c.local_activity_max_s.clamp(c.local_activity_min_s, 1200);
        c.cloud_decision_interval_s = c.cloud_decision_interval_s.clamp(30, 3600);
        c.jitter_pct = c.jitter_pct.min(50);
        let c = c.clone();
        self.audit(now, actor, "configure_autonomy", None, true, &serde_json::to_string(&c).unwrap_or_default());
        self.emit(now, "config_changed", None, None, Source::Presenter, json!(c));
        let ids: Vec<String> = self.world.strandlings.keys().cloned().collect();
        for id in ids {
            let _ = self.queue_command(now, &id, "policy", vec![Action::SetPolicy { cloud_enabled: c.cloud_enabled, offline_mode: c.offline_mode, quiet_mode: c.quiet_mode, local_min_s: c.local_activity_min_s, local_max_s: c.local_activity_max_s }], COMMAND_TTL_MS);
        }
        Ok(c)
    }

    pub fn set_demo_mode(&mut self, actor: &Actor, on: bool, now: Ms) -> Res<()> {
        self.require_presenter(now, actor, "set_demo_mode", None)?;
        self.world.demo_mode = on;
        self.audit(now, actor, "set_demo_mode", None, true, &on.to_string());
        Ok(())
    }

    // ------------------------------------------------------------ public profile consent

    pub fn set_public_consent(&mut self, actor: &Actor, agent: &str, consent: bool, now: Ms) -> Res<()> {
        if !matches!(actor, Actor::Owner(a) if a == agent) {
            return Err(GameError::Unauthorized("only the owner can change public consent".into()));
        }
        let s = self.get_mut(agent)?;
        if consent {
            s.public.consent = true;
            s.public.consented_at = Some(now);
        } else {
            s.public.consent = false;
            s.public.rotation += 1; // old links and QR codes stop resolving
            s.approved_cards.clear();
        }
        self.emit(now, "consent_changed", Some(agent), None, Source::Device, json!({"consent": consent}));
        Ok(())
    }

    pub fn set_memory_public(&mut self, actor: &Actor, agent: &str, memory_id: &str, public: bool) -> Res<()> {
        if !matches!(actor, Actor::Owner(a) if a == agent) {
            return Err(GameError::Unauthorized("only the owner selects public memories".into()));
        }
        let s = self.get_mut(agent)?;
        let m = s.memories.iter_mut().find(|m| m.id == memory_id).ok_or_else(|| GameError::NotFound(memory_id.into()))?;
        m.public = public;
        Ok(())
    }

    pub fn approve_card(&mut self, actor: &Actor, agent: &str, format: &str, png_sha256: &str, now: Ms) -> Res<()> {
        if !matches!(actor, Actor::Owner(a) if a == agent) {
            return Err(GameError::Unauthorized("only the owner approves a card".into()));
        }
        if !matches!(format, "square" | "story") {
            return Err(GameError::Invalid("format must be square or story".into()));
        }
        self.get_mut(agent)?.approved_cards.insert(format.to_string(), png_sha256.to_string());
        self.emit(now, "card_approved", Some(agent), None, Source::Device, json!({"format": format}));
        Ok(())
    }

    pub fn totals(&self) -> Totals {
        let w = &self.world;
        Totals {
            activated: w.strandlings.values().filter(|s| s.awakened_at.is_some()).count(),
            registered: w.strandlings.len(),
            friendships: w.strandlings.values().map(|s| s.friends.len()).sum::<usize>() / 2,
            quests_completed: w.quests.values().filter(|q| q.state == QuestState::Completed).count(),
            collectibles_unlocked: w.strandlings.values().map(|s| s.inventory.iter().filter(|i| i.source != "starter").count()).sum(),
            achievements_unlocked: w.strandlings.values().map(|s| s.achievements.len()).sum(),
        }
    }

    pub fn public_id(&self, agent: &str) -> Res<String> {
        let s = self.get(agent)?;
        Ok(crate::passport::public_id(&self.public_secret, &s.agent_id, s.public.rotation))
    }
}

pub fn first_expression(personality: &str) -> &'static str {
    match personality {
        "curious" => "curious",
        "sarcastic" => "wink",
        "shy" => "thinking",
        "energetic" => "excited",
        _ => "happy",
    }
}

fn action_name(a: &Action) -> String {
    serde_json::to_value(a).ok().and_then(|v| v.get("type").and_then(|t| t.as_str().map(String::from))).unwrap_or_default()
}
