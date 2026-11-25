//! Deterministic fashion preferences. Strands may decide *which* of these to act on, but the
//! scores, matching and validation below are plain rules, so tests and replays are stable.

use std::collections::BTreeMap;

use crate::content::Content;
use crate::model::{Slot, Strandling};
use crate::util::h64;

/// 0..=100. Personality tag weights dominate; a stable per-creature jitter makes tastes unique.
pub fn affinity(content: &Content, s: &Strandling, item_id: &str) -> u32 {
    let (Some(item), Some(profile)) = (content.items.get(item_id), content.profile(&s.personality)) else {
        return 0;
    };
    let tag_score: u32 = item.tags.iter().map(|t| profile.fashion_tags.get(t).copied().unwrap_or(0) * 11).sum();
    let jitter = (h64(&["affinity", &s.serial_number, item_id]) % 25) as u32;
    (tag_score + jitter).min(100)
}

fn occasion_tags(occasion: &str) -> &'static [&'static str] {
    match occasion {
        "stage" => &["genesis", "gold", "creative"],
        "adventure" => &["adventure", "space", "dev"],
        "party" => &["neon", "music", "vegas"],
        "formal" => &["formal", "gold"],
        _ => &[],
    }
}

/// Best owned item per slot for an occasion.
pub fn best_outfit(content: &Content, s: &Strandling, occasion: Option<&str>) -> BTreeMap<Slot, String> {
    let bonus = occasion.map(occasion_tags).unwrap_or(&[]);
    let mut out: BTreeMap<Slot, (u32, String)> = BTreeMap::new();
    for inv in &s.inventory {
        let Some(def) = content.items.get(&inv.item_id) else { continue };
        let mut score = affinity(content, s, &inv.item_id);
        score += def.tags.iter().filter(|t| bonus.contains(&t.as_str())).count() as u32 * 20;
        let better = out.get(&def.slot).is_none_or(|(best, id)| score > *best || (score == *best && inv.item_id < *id));
        if better {
            out.insert(def.slot, (score, inv.item_id.clone()));
        }
    }
    out.into_iter().map(|(k, (_, id))| (k, id)).collect()
}

/// Highest-affinity owned item (ties broken by id so the answer is stable).
pub fn favorite(content: &Content, s: &Strandling) -> Option<String> {
    s.inventory
        .iter()
        .map(|i| (affinity(content, s, &i.item_id), i.item_id.clone()))
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
        .map(|(_, id)| id)
}

/// The most common tag among equipped items (ignores the generic "genesis"/"collectible" tags).
pub fn theme(content: &Content, s: &Strandling) -> Option<String> {
    let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
    for id in s.equipped.values() {
        if let Some(def) = content.items.get(id) {
            for t in &def.tags {
                if t != "genesis" && t != "collectible" {
                    *counts.entry(t.as_str()).or_default() += 1;
                }
            }
        }
    }
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0))).map(|(t, _)| t.to_string())
}

/// Items the friend owns that share the recommender's theme.
pub fn matching_for_friend(content: &Content, me: &Strandling, friend: &Strandling) -> Vec<String> {
    let Some(theme) = theme(content, me) else { return vec![] };
    let mut out: Vec<String> = friend
        .inventory
        .iter()
        .filter(|i| content.items.get(&i.item_id).is_some_and(|d| d.tags.contains(&theme)))
        .map(|i| i.item_id.clone())
        .collect();
    out.sort();
    out
}

pub fn compliment_text(content: &Content, observer: &Strandling, item_id: &str, locale: &str) -> String {
    let item_name = content.items.get(item_id).map(|i| i.name.as_str()).unwrap_or(item_id);
    let template = content
        .profile(&observer.personality)
        .and_then(|p| p.compliments.get(locale).or_else(|| p.compliments.get("en")))
        .cloned()
        .unwrap_or_else(|| "Nice {item}!".to_string());
    template.replace("{item}", item_name)
}
