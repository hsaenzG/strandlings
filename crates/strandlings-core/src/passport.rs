//! Digital passport: the owner's private view and the consent-gated public profile.
//! The public types contain no credentials, no agent ids, no private memories.

use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::Sha256;

use crate::engine::{Engine, GameError, Res};
use crate::model::*;
use crate::util::hex;

/// Unguessable public id: HMAC(secret, agent|rotation). Revocation bumps `rotation`.
pub fn public_id(secret: &[u8], agent: &str, rotation: u32) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(format!("pub:{agent}:{rotation}").as_bytes());
    format!("p{}", &hex(&mac.finalize().into_bytes())[..20])
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicItem {
    pub item_id: String,
    pub name: String,
    pub slot: Slot,
    pub rarity: String,
    pub genesis: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicAchievement {
    pub id: String,
    pub name: String,
    pub unlocked_at: Ms,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicQuest {
    pub title: String,
    pub completed_at: Ms,
    pub with: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicFriend {
    /// The friend's name only when the friend also consented; otherwise a generic label.
    pub name: String,
    pub serial_number: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicMemory {
    pub ts: Ms,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicTimeline {
    pub ts: Ms,
    pub kind: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicProfile {
    pub public_id: String,
    pub name: String,
    pub edition: String,
    pub event: String,
    pub serial_number: String,
    pub species: Species,
    pub personality: String,
    pub tint: String,
    pub activated_at: Option<Ms>,
    pub outfit: Vec<PublicItem>,
    pub collectibles: Vec<PublicItem>,
    pub achievements: Vec<PublicAchievement>,
    pub quests: Vec<PublicQuest>,
    pub friends: Vec<PublicFriend>,
    pub memories: Vec<PublicMemory>,
    pub timeline: Vec<PublicTimeline>,
}

fn item_view(e: &Engine, id: &str) -> Option<PublicItem> {
    let d = e.content.items.get(id)?;
    Some(PublicItem { item_id: d.id.clone(), name: d.name.clone(), slot: d.slot, rarity: d.rarity.clone(), genesis: d.tags.iter().any(|t| t == "genesis") })
}

/// Builds the public profile, or `None` when the owner has not consented / the id is stale.
pub fn public_profile(e: &Engine, public: &str) -> Option<PublicProfile> {
    let s = e.world.strandlings.values().find(|s| s.public.consent && crate::passport::public_id(&e.public_secret, &s.agent_id, s.public.rotation) == public)?;
    let name_of = |id: &str| e.world.strandlings.get(id);
    let friends = s
        .friends
        .iter()
        .filter_map(|f| name_of(f))
        .map(|f| if f.public.consent { PublicFriend { name: f.name.clone(), serial_number: Some(f.serial_number.clone()) } } else { PublicFriend { name: "A fellow Strandling".into(), serial_number: None } })
        .collect();
    let quests = e
        .world
        .quests
        .values()
        .filter(|q| q.state == QuestState::Completed && q.participants.contains(&s.agent_id))
        .map(|q| {
            let other = q.participants.iter().find(|p| **p != s.agent_id).and_then(|p| name_of(p));
            let with = match other {
                Some(o) if o.public.consent => o.name.clone(),
                _ => "a fellow Strandling".into(),
            };
            PublicQuest { title: q.flavor.title.clone(), completed_at: q.completed_at.unwrap_or_default(), with }
        })
        .collect();
    // Timeline entries are rewritten so a non-consenting friend is never named.
    let timeline = s
        .friendship_timeline
        .iter()
        .map(|t| {
            let consenting = t.with.as_deref().and_then(name_of).is_some_and(|o| o.public.consent);
            let text = if consenting || t.with.is_none() { t.text.clone() } else { "Became friends with a fellow Strandling.".to_string() };
            PublicTimeline { ts: t.ts, kind: t.kind.clone(), text }
        })
        .collect();
    Some(PublicProfile {
        public_id: public.to_string(),
        name: s.name.clone(),
        edition: s.edition.clone(),
        event: s.event.clone(),
        serial_number: s.serial_number.clone(),
        species: s.species,
        personality: s.personality.clone(),
        tint: crate::render::body_tint(s.species, &s.serial_number).to_hex(),
        activated_at: s.awakened_at,
        outfit: s.equipped.values().filter_map(|id| item_view(e, id)).collect(),
        collectibles: s.inventory.iter().filter_map(|i| item_view(e, &i.item_id)).filter(|i| i.genesis).collect(),
        achievements: s
            .achievements
            .iter()
            .map(|a| PublicAchievement { id: a.id.clone(), name: e.content.achievements.iter().find(|d| d.id == a.id).map(|d| d.name.clone()).unwrap_or_default(), unlocked_at: a.unlocked_at })
            .collect(),
        quests,
        friends,
        // Only memories the owner explicitly selected, and only text that does not name a non-consenting friend.
        memories: s.memories.iter().filter(|m| m.public && m.with.as_deref().is_none_or(|w| name_of(w).is_some_and(|o| o.public.consent))).map(|m| PublicMemory { ts: m.ts, text: m.text.clone() }).collect(),
        timeline,
    })
}

/// The owner's private passport (still without credentials: the token hashes are `skip_serializing`).
pub fn owner_passport(e: &Engine, agent: &str) -> Res<serde_json::Value> {
    let s = e.get(agent).map_err(|_| GameError::NotFound(agent.into()))?;
    let mut v = serde_json::to_value(s).map_err(|e| GameError::Invalid(e.to_string()))?;
    if let Some(o) = v.as_object_mut() {
        o.remove("device_token_hash");
        o.remove("owner_token_hash");
        o.insert("public_id".into(), e.public_id(agent)?.into());
        o.insert("tint".into(), crate::render::body_tint(s.species, &s.serial_number).to_hex().into());
        o.insert("public_consent".into(), s.public.consent.into());
    }
    Ok(v)
}

/// Dashboard-safe projection used by the live event view: no private memories, no tokens.
pub fn dashboard_view(e: &Engine, now: Ms) -> serde_json::Value {
    let creatures: Vec<_> = e
        .world
        .strandlings
        .values()
        .map(|s| {
            serde_json::json!({
                "agent_id": s.agent_id, "name": s.name, "serial_number": s.serial_number, "species": s.species,
                "personality": s.personality, "awakened": s.awakened_at.is_some(), "awakened_at": s.awakened_at,
                "equipped": s.equipped, "friends": s.friends, "activity": s.activity,
                "achievements": s.achievements.len(), "inventory": s.inventory.len(),
                "tint": crate::render::body_tint(s.species, &s.serial_number).to_hex(), "favorite_item": s.favorite_item, "outfit_locked": s.outfit_lock_until.is_some_and(|t| t > now),
            })
        })
        .collect();
    let quests: Vec<_> = e.world.quests.values().map(|q| serde_json::json!({"id": q.id, "title": q.flavor.title, "state": q.state, "participants": q.participants, "progress": q.next_step, "steps": q.steps, "genesis": q.genesis, "flavor_source": q.flavor.source})).collect();
    serde_json::json!({"now": now, "totals": e.totals(), "creatures": creatures, "quests": quests, "config": e.world.config, "demo_mode": e.world.demo_mode})
}
