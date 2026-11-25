//! Game content loaded from `content/*.json` (embedded at build time). Personalities can be
//! extended by dropping more JSON profiles into a directory; no orchestration code changes.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{Slot, Species};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemDef {
    pub id: String,
    pub name: String,
    pub slot: Slot,
    pub rarity: String,
    pub tags: Vec<String>,
    pub tradeable: bool,
    pub source: String,
    pub presenter_grantable: bool,
    pub tint: String,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Requires {
    pub achievement: Option<String>,
    pub quest_completed: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RewardDef {
    pub id: String,
    pub items: Vec<String>,
    pub requires: Requires,
}

#[derive(Clone, Debug, Deserialize)]
struct ItemsFile {
    items: Vec<ItemDef>,
    starter_pool: Vec<String>,
    rewards: Vec<RewardDef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AchievementDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub condition: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QuestTemplate {
    pub id: String,
    pub genesis_only: bool,
    pub once_per_pair: bool,
    pub mechanic: String,
    pub steps: u32,
    #[serde(default)]
    pub tolerance_ms: Option<i64>,
    pub ttl_s: u32,
    pub accept_bonus: u32,
    pub sync_dance: bool,
    pub title: String,
    pub summary: String,
    pub rewards: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActivityDef {
    pub id: String,
    pub expression: String,
    pub fx: Option<String>,
    pub min_s: u32,
    pub max_s: u32,
    pub interruptible: bool,
    pub cloud_selectable: bool,
    pub item_hint: Option<String>,
    pub prop: Option<String>,
    pub motion: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub personality: String,
    pub species: Species,
    pub summary: String,
    pub system_prompt: String,
    pub fashion_tags: BTreeMap<String, u32>,
    pub activity_weights: BTreeMap<String, u32>,
    pub quest_accept_base: u32,
    pub greetings: BTreeMap<String, String>,
    pub compliments: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct Content {
    pub items: BTreeMap<String, ItemDef>,
    pub starter_pool: Vec<String>,
    pub rewards: Vec<RewardDef>,
    pub achievements: Vec<AchievementDef>,
    pub quests: BTreeMap<String, QuestTemplate>,
    pub activities: BTreeMap<String, ActivityDef>,
    /// Keyed by personality trait ("curious").
    pub personalities: BTreeMap<String, Profile>,
}

impl Content {
    /// Content shipped in the binary.
    pub fn builtin() -> Self {
        let items: ItemsFile = serde_json::from_str(include_str!("../../../content/items.json")).expect("items.json is valid");
        let achievements: Vec<AchievementDef> =
            serde_json::from_str(include_str!("../../../content/achievements.json")).expect("achievements.json is valid");
        let quests: Vec<QuestTemplate> = serde_json::from_str(include_str!("../../../content/quests.json")).expect("quests.json is valid");
        let activities: Vec<ActivityDef> =
            serde_json::from_str(include_str!("../../../content/activities.json")).expect("activities.json is valid");
        let profiles: Vec<Profile> =
            serde_json::from_str(include_str!("../../../content/personalities.json")).expect("personalities.json is valid");
        let content = Self {
            items: items.items.into_iter().map(|i| (i.id.clone(), i)).collect(),
            starter_pool: items.starter_pool,
            rewards: items.rewards,
            achievements,
            quests: quests.into_iter().map(|q| (q.id.clone(), q)).collect(),
            activities: activities.into_iter().map(|a| (a.id.clone(), a)).collect(),
            personalities: profiles.into_iter().map(|p| (p.personality.clone(), p)).collect(),
        };
        content.validate().expect("builtin content is consistent");
        content
    }

    /// Adds every `*.json` personality profile found in `dir` (one profile or an array per file).
    pub fn extend_personalities(&mut self, dir: &Path) -> Result<usize, String> {
        let mut added = 0;
        let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let profiles: Vec<Profile> = match serde_json::from_str::<Vec<Profile>>(&text) {
                Ok(v) => v,
                Err(_) => vec![serde_json::from_str::<Profile>(&text).map_err(|e| format!("{}: {e}", path.display()))?],
            };
            for p in profiles {
                self.personalities.insert(p.personality.clone(), p);
                added += 1;
            }
        }
        self.validate()?;
        Ok(added)
    }

    /// Cross-reference check so a typo in content fails at startup, not mid-demo.
    pub fn validate(&self) -> Result<(), String> {
        for r in &self.rewards {
            for i in &r.items {
                if !self.items.contains_key(i) {
                    return Err(format!("reward {} references unknown item {i}", r.id));
                }
            }
        }
        for i in &self.starter_pool {
            if !self.items.contains_key(i) {
                return Err(format!("starter pool references unknown item {i}"));
            }
        }
        for a in self.activities.values() {
            if let Some(h) = &a.item_hint {
                if !self.items.contains_key(h) {
                    return Err(format!("activity {} hints unknown item {h}", a.id));
                }
            }
        }
        for q in self.quests.values() {
            if let Some(r) = &q.rewards {
                if !self.rewards.iter().any(|x| &x.id == r) {
                    return Err(format!("quest {} references unknown reward {r}", q.id));
                }
            }
        }
        for p in self.personalities.values() {
            for k in p.activity_weights.keys() {
                if !self.activities.contains_key(k) {
                    return Err(format!("profile {} weights unknown activity {k}", p.id));
                }
            }
            if !p.greetings.contains_key("en") {
                return Err(format!("profile {} needs an English greeting", p.id));
            }
        }
        Ok(())
    }

    pub fn profile(&self, personality: &str) -> Option<&Profile> {
        self.personalities.get(personality)
    }
}
