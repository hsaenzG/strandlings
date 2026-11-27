//! Shared data contracts: the domain model persisted by the backend and mirrored by firmware,
//! simulator and dashboard. Everything here is plain data (serde + JSON Schema).

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Milliseconds since the Unix epoch. The engine never reads a clock; callers pass `now`.
pub type Ms = i64;

pub const EDITION: &str = "genesis-2026";
pub const EVENT_NAME: &str = "AWS re:Invent 2026";
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Head,
    Face,
    Ears,
    Torso,
    Neck,
    Chest,
    Back,
}

impl Slot {
    pub const ALL: [Slot; 7] = [Slot::Head, Slot::Face, Slot::Ears, Slot::Torso, Slot::Neck, Slot::Chest, Slot::Back];
    pub fn as_str(self) -> &'static str {
        match self {
            Slot::Head => "head",
            Slot::Face => "face",
            Slot::Ears => "ears",
            Slot::Torso => "torso",
            Slot::Neck => "neck",
            Slot::Chest => "chest",
            Slot::Back => "back",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Species {
    Frog,
    Cat,
    Ghost,
    Fox,
}

impl Species {
    pub fn as_str(self) -> &'static str {
        match self {
            Species::Frog => "frog",
            Species::Cat => "cat",
            Species::Ghost => "ghost",
            Species::Fox => "fox",
        }
    }
}

/// Who produced a piece of content or a decision. The dashboard labels execution source with this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A live Strands agent (model inference) produced it.
    Strands,
    /// Deterministic game rules produced it.
    Rules,
    /// Predefined offline fallback content.
    Offline,
    /// The device firmware decided locally.
    Device,
    /// A presenter action.
    Presenter,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Actor {
    /// Authenticated presenter (event staff).
    Presenter(String),
    /// Authenticated badge firmware, bound to one device.
    Device(String),
    /// Authenticated human owner of one creature.
    Owner(String),
    /// The Strands agent embodying one creature. Can only act for itself.
    Agent(String),
    /// Internal engine/system action.
    System,
}

impl Actor {
    pub fn label(&self) -> String {
        match self {
            Actor::Presenter(p) => format!("presenter:{p}"),
            Actor::Device(d) => format!("device:{d}"),
            Actor::Owner(o) => format!("owner:{o}"),
            Actor::Agent(a) => format!("agent:{a}"),
            Actor::System => "system".into(),
        }
    }
    pub fn is_human_for(&self, agent: &str) -> bool {
        matches!(self, Actor::Owner(a) | Actor::Device(a) if a == agent) || matches!(self, Actor::Presenter(_))
    }
    pub fn is_self(&self, agent: &str) -> bool {
        matches!(self, Actor::Owner(a) | Actor::Device(a) | Actor::Agent(a) if a == agent)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Awakening,
    Encounter,
    Quest,
    Achievement,
    Fashion,
    Note,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Memory {
    pub id: String,
    pub ts: Ms,
    pub kind: MemoryKind,
    pub text: String,
    pub with: Option<String>,
    /// Private by default. The owner may select memories for the public passport.
    pub public: bool,
    /// Idempotency key (for encounter memories) so a replay never duplicates a memory.
    pub key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct InventoryItem {
    pub item_id: String,
    pub acquired_at: Ms,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct AchievementRecord {
    pub id: String,
    pub unlocked_at: Ms,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct TimelineEntry {
    pub ts: Ms,
    pub kind: String,
    pub with: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Stats {
    pub interactions: u32,
    pub quests_completed: u32,
    pub sync_dances: u32,
    pub completed_templates: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CurrentActivity {
    pub activity: String,
    pub since: Ms,
    pub until: Ms,
    pub source: Source,
    pub reason: String,
    pub speech: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct PublicSettings {
    pub consent: bool,
    /// Incremented on every revocation, which changes the public id (old links stop working).
    pub rotation: u32,
    pub consented_at: Option<Ms>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Strandling {
    pub agent_id: String,
    pub name: String,
    pub edition: String,
    pub serial_number: String,
    pub event: String,
    pub species: Species,
    /// Personality trait key, e.g. "curious". Resolved through the personality registry.
    pub personality: String,
    pub created_at: Ms,
    pub awakened_at: Option<Ms>,
    /// SHA-256 of the device token. Raw tokens are never stored; hashes are stripped from every API view.
    pub device_token_hash: String,
    /// SHA-256 of the owner token. Raw tokens are never stored; hashes are stripped from every API view.
    pub owner_token_hash: String,
    pub achievements: Vec<AchievementRecord>,
    #[serde(rename = "event_memories")]
    pub memories: Vec<Memory>,
    pub inventory: Vec<InventoryItem>,
    pub equipped: BTreeMap<Slot, String>,
    pub equipped_ever: BTreeSet<String>,
    /// Humans own the outfit: while now < this value the agent cannot change the outfit.
    pub outfit_lock_until: Option<Ms>,
    pub favorite_item: Option<String>,
    pub met: BTreeSet<String>,
    /// Agents this creature has introduced itself to.
    pub introduced_to: BTreeSet<String>,
    pub friends: Vec<String>,
    pub friendship_timeline: Vec<TimelineEntry>,
    pub stats: Stats,
    pub activity: Option<CurrentActivity>,
    pub public: PublicSettings,
    /// format -> SHA-256 of the PNG the owner approved for sharing.
    pub approved_cards: BTreeMap<String, String>,
    pub next_memory: u32,
    /// The runner mission (single player): the model-made world and the player's progress.
    #[serde(default)]
    pub runner: crate::runner::RunnerState,
}

impl Strandling {
    pub fn owns(&self, item: &str) -> bool {
        self.inventory.iter().any(|i| i.item_id == item)
    }
    pub fn has_achievement(&self, id: &str) -> bool {
        self.achievements.iter().any(|a| a.id == id)
    }
}

// ---------------------------------------------------------------- quests

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuestState {
    Proposed,
    Active,
    Completed,
    Declined,
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Pending,
    Accepted,
    Declined,
}

/// Creative text for a quest. Generated by Strands (or the offline fallback), validated and capped by the engine.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct QuestFlavor {
    pub title: String,
    pub description: String,
    pub celebration: String,
    pub source: Source,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Submission {
    pub agent_id: String,
    pub step: u32,
    pub symbol: Option<String>,
    pub tap_ms: Option<Ms>,
    pub ts: Ms,
    pub ok: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Quest {
    pub id: String,
    pub template_id: String,
    pub genesis: bool,
    pub initiator: String,
    pub participants: Vec<String>,
    pub state: QuestState,
    pub decisions: BTreeMap<String, Decision>,
    pub decision_reasons: BTreeMap<String, String>,
    pub flavor: QuestFlavor,
    /// Deterministic symbol sequence for `sequence_relay` (derived from the quest id, never random).
    pub sequence: Vec<String>,
    pub next_step: u32,
    pub steps: u32,
    pub beats: BTreeMap<String, Vec<Ms>>,
    pub submissions: Vec<Submission>,
    pub created_at: Ms,
    pub expires_at: Ms,
    pub completed_at: Option<Ms>,
    /// Participants that play their own half automatically (software partners for a lone physical badge). Set by the presenter.
    #[serde(default)]
    pub auto_players: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Celebration {
    pub id: String,
    pub quest_id: String,
    pub participants: Vec<String>,
    pub start_at: Ms,
    pub duration_ms: u32,
    pub animation: String,
    pub message: String,
}

// ---------------------------------------------------------------- exchanges

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExchangeState {
    Proposed,
    Completed,
    Rejected,
    Expired,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Exchange {
    pub id: String,
    pub from: String,
    pub to: String,
    pub give_item: String,
    pub want_item: String,
    pub state: ExchangeState,
    /// Humans keep control: both owners must approve before anything moves.
    pub approvals: BTreeSet<String>,
    pub created_at: Ms,
}

// ---------------------------------------------------------------- events / audit / policy

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    pub seq: u64,
    pub ts: Ms,
    pub kind: String,
    pub agent_id: Option<String>,
    pub other: Option<String>,
    pub source: Source,
    pub data: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct AuditEntry {
    pub seq: u64,
    pub ts: Ms,
    pub actor: String,
    pub action: String,
    pub target: Option<String>,
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivityFrequency {
    Low,
    Normal,
    High,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct PowerPolicy {
    pub dim_after_s: u32,
    pub sleep_after_s: u32,
    pub low_battery_pct: u8,
    /// Multiplier on the device polling interval while in low power.
    pub low_power_poll_multiplier: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct AutonomyConfig {
    pub enabled: bool,
    /// When false the engine never asks for a model decision (rules + firmware only).
    pub cloud_enabled: bool,
    pub offline_mode: bool,
    pub quiet_mode: bool,
    pub frequency: ActivityFrequency,
    pub local_activity_min_s: u32,
    pub local_activity_max_s: u32,
    pub cloud_decision_interval_s: u32,
    pub max_inferences_per_device_per_hour: u32,
    pub max_inferences_global_per_minute: u32,
    pub jitter_pct: u8,
    pub outfit_lock_s: u32,
    pub power: PowerPolicy,
}

impl Default for AutonomyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cloud_enabled: true,
            offline_mode: false,
            quiet_mode: false,
            frequency: ActivityFrequency::Normal,
            local_activity_min_s: 15,
            local_activity_max_s: 45,
            cloud_decision_interval_s: 240,
            max_inferences_per_device_per_hour: 12,
            max_inferences_global_per_minute: 20,
            jitter_pct: 20,
            outfit_lock_s: 600,
            power: PowerPolicy { dim_after_s: 60, sleep_after_s: 180, low_battery_pct: 20, low_power_poll_multiplier: 4 },
        }
    }
}
