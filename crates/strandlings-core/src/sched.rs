//! Autonomy scheduling that needs no model: delays with jitter, the deterministic activity
//! choice used offline and between cloud decisions, and the decision-source policy.
//! The firmware ships the same logic (firmware/core) so a badge stays alive with no network.

use crate::content::Content;
use crate::model::{ActivityFrequency, AutonomyConfig, Strandling};
use crate::util::h64;

/// Seconds until the next local activity change: uniform in [min, max], scaled by the frequency
/// setting, then jittered by ±jitter_pct. `seed` makes it reproducible in tests.
pub fn local_delay_s(cfg: &AutonomyConfig, seed: u64) -> u32 {
    let span = cfg.local_activity_max_s.saturating_sub(cfg.local_activity_min_s) as u64 + 1;
    let base = cfg.local_activity_min_s as u64 + (seed % span);
    let scaled = match cfg.frequency {
        ActivityFrequency::Low => base * 2,
        ActivityFrequency::Normal => base,
        ActivityFrequency::High => base / 2,
    };
    let j = cfg.jitter_pct as i64;
    let delta = ((seed >> 17) % (2 * j as u64 + 1)) as i64 - j; // -j..=+j percent
    ((scaled as i64) * (100 + delta) / 100).max(3) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanSource {
    /// Ask Strands for a high-level decision.
    Cloud,
    /// Use deterministic rules (no inference): reason explains why.
    Local(&'static str),
}

/// Decides whether the next decision may use the model. Pure: caps are enforced by
/// `Engine::acquire_inference`; this only reads the presenter switches and the power state.
pub fn plan_source(cfg: &AutonomyConfig, low_power: bool) -> PlanSource {
    if !cfg.enabled {
        return PlanSource::Local("autonomy disabled");
    }
    if cfg.offline_mode {
        return PlanSource::Local("offline demo mode");
    }
    if !cfg.cloud_enabled {
        return PlanSource::Local("cloud calls disabled by presenter");
    }
    if low_power {
        return PlanSource::Local("low power");
    }
    PlanSource::Cloud
}

/// Activities this creature can do right now. Stays honest about state: no admiring a collectible
/// it does not own, no waving when nobody is near, no waiting for a friend it does not have.
pub fn eligible_activities(content: &Content, s: &Strandling, nearby: bool) -> Vec<String> {
    content
        .activities
        .values()
        .filter(|a| a.cloud_selectable)
        .filter(|a| match a.id.as_str() {
            "wave_at_nearby" => nearby,
            "wait_for_friend" => !s.friends.is_empty(),
            "admire_collectible" => s.inventory.iter().any(|i| content.items.get(&i.item_id).is_some_and(|d| d.tags.iter().any(|t| t == "collectible" || t == "genesis"))),
            "remember_encounter" => s.memories.iter().any(|m| m.with.is_some()),
            "try_on_accessory" => s.inventory.len() >= 2,
            _ => true,
        })
        .map(|a| a.id.clone())
        .collect()
}

/// Weighted deterministic pick from the personality's activity weights.
pub fn pick_local_activity(content: &Content, s: &Strandling, nearby: bool, seed: u64) -> String {
    let eligible = eligible_activities(content, s, nearby);
    let Some(profile) = content.profile(&s.personality) else { return "idle".into() };
    let weighted: Vec<(&String, u32)> = eligible.iter().map(|id| (id, profile.activity_weights.get(id).copied().unwrap_or(1).max(1))).collect();
    let total: u32 = weighted.iter().map(|(_, w)| *w).sum();
    if total == 0 {
        return "idle".into();
    }
    let mut roll = (h64(&["activity", &s.serial_number, &seed.to_string()]) % total as u64) as u32;
    for (id, w) in weighted {
        if roll < w {
            return id.clone();
        }
        roll -= w;
    }
    "idle".into()
}

/// Local power policy: what the screen should do after `idle_s` seconds without input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerState {
    Active,
    Dim,
    ScreenOff,
}

pub fn power_state(cfg: &AutonomyConfig, idle_s: u32, battery_pct: Option<u8>) -> PowerState {
    let low = battery_pct.is_some_and(|b| b <= cfg.power.low_battery_pct);
    let (dim, off) = if low { (cfg.power.dim_after_s / 2, cfg.power.sleep_after_s / 2) } else { (cfg.power.dim_after_s, cfg.power.sleep_after_s) };
    if idle_s >= off {
        PowerState::ScreenOff
    } else if idle_s >= dim {
        PowerState::Dim
    } else {
        PowerState::Active
    }
}
