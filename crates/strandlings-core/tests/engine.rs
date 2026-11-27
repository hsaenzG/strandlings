use std::sync::Arc;

use strandlings_core::engine::{self, GameError, RewardOutcome};
use strandlings_core::model::*;
use strandlings_core::*;

fn presenter() -> Actor {
    Actor::Presenter("hazel".into())
}

fn engine() -> Engine {
    let mut e = Engine::new(Arc::new(Content::builtin()), b"test-secret".to_vec());
    e.world.demo_mode = true;
    e
}

fn reg(e: &mut Engine, id: &str, personality: &str, serial: Option<&str>) -> Result<Strandling, GameError> {
    e.register_device(&presenter(), id, None, personality, None, serial, format!("dev-{id}"), format!("own-{id}"), 1_000)
}

fn awake(e: &mut Engine, id: &str, now: Ms) {
    e.activate(&Actor::Device(id.into()), id, None, now).unwrap();
}

fn flavor() -> QuestFlavor {
    QuestFlavor { title: "The First Encounter".into(), description: "Two new friends.".into(), celebration: "We did it!".into(), source: Source::Offline }
}

/// Two awakened creatures that have met and become friends.
fn friends(e: &mut Engine) -> (String, String) {
    reg(e, "byte-001", "curious", None).unwrap();
    reg(e, "nova-001", "energetic", None).unwrap();
    awake(e, "byte-001", 2_000);
    awake(e, "nova-001", 2_100);
    assert!(e.proximity(&presenter(), "byte-001", "nova-001", 3_000).unwrap());
    e.introduce(&Actor::Agent("byte-001".into()), "byte-001", "nova-001", "Hi, I'm Byte", Source::Offline, 3_100).unwrap();
    assert!(e.introduce(&Actor::Agent("nova-001".into()), "nova-001", "byte-001", "Hi, I'm Nova", Source::Offline, 3_200).unwrap());
    ("byte-001".into(), "nova-001".into())
}

fn accept_both(e: &mut Engine, qid: &str, a: &str, b: &str) {
    e.decide_quest(&Actor::Agent(a.into()), qid, a, true, "", Source::Offline, 10_100).unwrap();
    e.decide_quest(&Actor::Agent(b.into()), qid, b, true, "", Source::Offline, 10_100).unwrap();
}

fn solve(e: &mut Engine, qid: &str, a: &str, b: &str, now: Ms) -> engine::QuestProgress {
    let q = e.world.quests[qid].clone();
    let mut last = None;
    for (i, sym) in q.sequence.iter().enumerate() {
        let who = if i % 2 == 0 { a } else { b };
        last = Some(e.submit_quest_step(&Actor::Device(who.into()), qid, who, i as u32, Some(sym), None, now + i as i64).unwrap());
    }
    last.unwrap()
}

#[test]
fn serial_numbers_are_unique_and_validated() {
    let mut e = engine();
    assert_eq!(reg(&mut e, "byte-001", "curious", None).unwrap().serial_number, "GEN-0001");
    assert_eq!(reg(&mut e, "kern-001", "sarcastic", None).unwrap().serial_number, "GEN-0002");
    assert!(matches!(reg(&mut e, "null-001", "shy", Some("GEN-0001")), Err(GameError::Conflict(_))));
    for bad in ["GEN-0000", "GEN-10000", "gen-0003", "GEN-3", "GEN-00a3", "XYZ-0003", ""] {
        assert!(matches!(reg(&mut e, "null-001", "shy", Some(bad)), Err(GameError::Invalid(_))), "{bad}");
    }
    assert_eq!(reg(&mut e, "null-001", "shy", Some("GEN-0042")).unwrap().serial_number, "GEN-0042");
    assert_eq!(reg(&mut e, "nova-001", "energetic", None).unwrap().serial_number, "GEN-0003");
    assert!(matches!(reg(&mut e, "byte-001", "curious", None), Err(GameError::Conflict(_))));
    let mut seen = std::collections::BTreeSet::new();
    for s in e.world.strandlings.values() {
        assert!(seen.insert(s.serial_number.clone()));
    }
}

#[test]
fn many_registrations_never_collide() {
    let mut e = engine();
    for i in 0..200 {
        reg(&mut e, &format!("dev-{i:04}"), "curious", None).unwrap();
    }
    let serials: std::collections::BTreeSet<_> = e.world.strandlings.values().map(|s| s.serial_number.clone()).collect();
    assert_eq!(serials.len(), 200);
    assert_eq!(e.world.serials.len(), 200);
}

#[test]
fn registration_requires_presenter_and_is_audited() {
    let mut e = engine();
    let r = e.register_device(&Actor::Agent("x".into()), "byte-001", None, "curious", None, None, "h".into(), "o".into(), 1);
    assert!(matches!(r, Err(GameError::Unauthorized(_))));
    assert!(e.world.audit.last().is_some_and(|a| !a.ok && a.action == "register_device"));
    reg(&mut e, "byte-001", "curious", None).unwrap();
    assert!(e.world.audit.last().is_some_and(|a| a.ok && a.actor == "presenter:hazel"));
}

#[test]
fn awakening_happens_once_and_persists_first_memory() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    assert!(e.needs_awakening("byte-001").unwrap());
    let first = e.activate(&Actor::Device("byte-001".into()), "byte-001", Some(("Hello world!", Source::Strands)), 5_000).unwrap();
    assert!(first.first_time);
    assert_eq!(first.greeting, "Hello world!");
    assert_eq!(first.greeting_source, Source::Strands);
    let s = e.get("byte-001").unwrap();
    assert_eq!(s.memories[0].kind, MemoryKind::Awakening);
    assert!(s.memories[0].text.contains("GEN-0001"));
    assert!(s.has_achievement("first-awakening"));
    assert_eq!(s.equipped.len(), 1, "starter accessory is equipped");
    let again = e.activate(&Actor::Device("byte-001".into()), "byte-001", Some(("Different", Source::Strands)), 9_000).unwrap();
    assert!(!again.first_time);
    assert_eq!(e.get("byte-001").unwrap().memories.len(), 2, "awakening memory + achievement memory only");
    let n = e.world.outbox["byte-001"].iter().flat_map(|c| &c.actions).filter(|a| matches!(a, contract::Action::PlayAwakening { .. })).count();
    assert_eq!(n, 1);
}

#[test]
fn awakening_without_a_greeting_uses_the_offline_fallback() {
    let mut e = engine();
    reg(&mut e, "kern-001", "sarcastic", None).unwrap();
    let o = e.activate(&Actor::Device("kern-001".into()), "kern-001", None, 1).unwrap();
    assert_eq!(o.greeting_source, Source::Offline);
    assert!(o.greeting.contains("Kernel"));
}

#[test]
fn only_the_matching_device_or_a_presenter_can_activate() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    assert!(e.activate(&Actor::Device("other".into()), "byte-001", None, 1).is_err());
    assert!(e.activate(&Actor::Agent("byte-001".into()), "byte-001", None, 1).is_err());
    assert!(e.activate(&presenter(), "byte-001", None, 1).is_ok());
}

#[test]
fn reset_requires_presenter_and_demo_mode_then_allows_awakening_again() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    awake(&mut e, "byte-001", 10);
    assert!(e.reset_device(&Actor::Owner("byte-001".into()), "byte-001", 20).is_err());
    e.world.demo_mode = false;
    assert!(matches!(e.reset_device(&presenter(), "byte-001", 20), Err(GameError::Denied(_))));
    e.world.demo_mode = true;
    e.reset_device(&presenter(), "byte-001", 30).unwrap();
    let s = e.get("byte-001").unwrap();
    assert!(s.awakened_at.is_none() && s.memories.is_empty() && s.inventory.is_empty());
    assert_eq!(s.serial_number, "GEN-0001", "identity survives a reset");
    assert!(e.activate(&Actor::Device("byte-001".into()), "byte-001", None, 40).unwrap().first_time);
}

#[test]
fn reset_clears_friendships_on_the_other_side_and_allows_the_quest_again() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    solve(&mut e, &q.id, &a, &b, 11_000);
    e.reset_device(&presenter(), &a, 20_000).unwrap();
    e.reset_device(&presenter(), &b, 20_001).unwrap();
    assert!(e.get(&b).unwrap().friends.is_empty() && e.get(&b).unwrap().met.is_empty());
    assert_eq!(e.totals().quests_completed, 0);
    assert!(e.world.ledger.iter().all(|k| !k.contains(&a) && !k.contains(&b)));
}

#[test]
fn achievements_unlock_from_deterministic_conditions() {
    let mut e = engine();
    let (a, _b) = friends(&mut e);
    let s = e.get(&a).unwrap();
    assert!(s.has_achievement("first-awakening") && s.has_achievement("first-friend"));
    assert!(!s.has_achievement("hello-world"));
    e.interact(&Actor::Device(a.clone()), &a, 4_000).unwrap();
    assert!(e.get(&a).unwrap().has_achievement("hello-world"));
    assert!(e.get(&a).unwrap().owns("agent-builder-backpack") && e.get(&a).unwrap().owns("golden-bow-tie"));
    let n = e.get(&a).unwrap().achievements.len();
    e.interact(&Actor::Device(a.clone()), &a, 4_100).unwrap();
    assert_eq!(e.get(&a).unwrap().achievements.len(), n);
}

#[test]
fn fashionista_needs_three_distinct_accessories() {
    let mut e = engine();
    let (a, _) = friends(&mut e);
    e.interact(&Actor::Device(a.clone()), &a, 4_000).unwrap();
    assert!(!e.get(&a).unwrap().has_achievement("agent-fashionista"));
    e.equip(&Actor::Owner(a.clone()), &a, "agent-builder-backpack", 4_100).unwrap();
    assert!(!e.get(&a).unwrap().has_achievement("agent-fashionista"));
    e.equip(&Actor::Owner(a.clone()), &a, "golden-bow-tie", 4_200).unwrap();
    assert!(e.get(&a).unwrap().has_achievement("agent-fashionista"));
}

#[test]
fn agent_cannot_override_a_human_outfit_choice() {
    let mut e = engine();
    let (a, _) = friends(&mut e);
    e.interact(&Actor::Device(a.clone()), &a, 4_000).unwrap();
    e.equip(&Actor::Owner(a.clone()), &a, "agent-builder-backpack", 5_000).unwrap();
    let r = e.equip(&Actor::Agent(a.clone()), &a, "golden-bow-tie", 5_100);
    assert!(matches!(r, Err(GameError::Denied(_))));
    let later = 5_000 + e.world.config.outfit_lock_s as i64 * 1000 + 1;
    e.equip(&Actor::Agent(a.clone()), &a, "golden-bow-tie", later).unwrap();
    e.equip(&Actor::Owner(a.clone()), &a, "agent-builder-backpack", later + 1).unwrap();
    assert!(e.unequip(&Actor::Agent(a.clone()), &a, Slot::Neck, later + 2).is_err(), "locked again");
    e.clear_outfit_lock(&Actor::Owner(a.clone()), &a).unwrap();
    e.unequip(&Actor::Agent(a.clone()), &a, Slot::Neck, later + 3).unwrap();
}

#[test]
fn equip_validates_ownership_and_actor() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    assert!(matches!(e.equip(&Actor::Owner(a.clone()), &a, "genesis-crown", 4_000), Err(GameError::Denied(_))));
    assert!(matches!(e.equip(&Actor::Owner(a.clone()), &a, "nope", 4_000), Err(GameError::Invalid(_))));
    assert!(matches!(e.equip(&Actor::Agent(b.clone()), &a, "golden-bow-tie", 4_000), Err(GameError::Unauthorized(_))));
}

#[test]
fn quest_requires_friendship_and_independent_acceptance() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    reg(&mut e, "nova-001", "energetic", None).unwrap();
    awake(&mut e, "byte-001", 1);
    awake(&mut e, "nova-001", 1);
    let r = e.propose_quest(&Actor::Agent("byte-001".into()), "first-encounter", "byte-001", "nova-001", flavor(), 10);
    assert!(matches!(r, Err(GameError::Denied(_))));

    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    assert!(e.decide_quest(&Actor::Agent(b.clone()), &q.id, &a, true, "", Source::Strands, 10_100).is_err());
    assert_eq!(e.decide_quest(&Actor::Agent(a.clone()), &q.id, &a, true, "yes", Source::Strands, 10_100).unwrap(), QuestState::Proposed);
    assert!(matches!(e.decide_quest(&Actor::Agent(a.clone()), &q.id, &a, true, "again", Source::Strands, 10_150), Err(GameError::Conflict(_))));
    assert_eq!(e.decide_quest(&Actor::Agent(b.clone()), &q.id, &b, true, "yes", Source::Strands, 10_200).unwrap(), QuestState::Active);
}

#[test]
fn declining_ends_the_quest_and_allows_a_retry_for_repeatable_templates() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "cloud-relay", &a, &b, flavor(), 10_000).unwrap();
    assert_eq!(e.decide_quest(&Actor::Agent(b.clone()), &q.id, &b, false, "busy", Source::Strands, 10_100).unwrap(), QuestState::Declined);
    assert!(e.propose_quest(&Actor::Agent(a.clone()), "cloud-relay", &a, &b, flavor(), 10_200).is_ok());
}

#[test]
fn the_four_builtin_personalities_accept_the_genesis_quest_for_reproducible_demos() {
    // The default decision is deterministic. This pins the demo pairs so a content change that
    // makes the live demo decline is caught by CI instead of on stage.
    for (pa, pb) in [("curious", "energetic"), ("curious", "shy"), ("sarcastic", "shy"), ("energetic", "sarcastic")] {
        let mut e = engine();
        reg(&mut e, "aaa-001", pa, None).unwrap();
        reg(&mut e, "bbb-001", pb, None).unwrap();
        awake(&mut e, "aaa-001", 1);
        awake(&mut e, "bbb-001", 1);
        e.proximity(&presenter(), "aaa-001", "bbb-001", 2).unwrap();
        e.introduce(&Actor::Agent("aaa-001".into()), "aaa-001", "bbb-001", "hi", Source::Offline, 3).unwrap();
        e.introduce(&Actor::Agent("bbb-001".into()), "bbb-001", "aaa-001", "hi", Source::Offline, 4).unwrap();
        let q = e.propose_quest(&Actor::Agent("aaa-001".into()), "first-encounter", "aaa-001", "bbb-001", flavor(), 5).unwrap();
        for who in ["aaa-001", "bbb-001"] {
            let (accept, _) = e.default_decision(&q.id, who).unwrap();
            assert!(accept, "{pa}/{pb}: {who} declined");
        }
    }
}

#[test]
fn genesis_quest_completes_grants_rewards_and_synchronizes_celebration() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    let (ca, cb) = (e.clue(&q.id, &a).unwrap(), e.clue(&q.id, &b).unwrap());
    assert_eq!(ca.len() + cb.len(), 4);
    assert!(ca.iter().all(|(i, _)| i % 2 == 0) && cb.iter().all(|(i, _)| i % 2 == 1));
    let done = solve(&mut e, &q.id, &a, &b, 11_000);
    assert_eq!(done.state, QuestState::Completed);
    let cel = done.celebration.unwrap();
    for id in [&a, &b] {
        let s = e.get(id).unwrap();
        assert!(s.owns("genesis-commemorative-badge") && s.owns("space-explorer-helmet") && s.owns("genesis-crown"));
        for ach in ["better-together", "genesis-builder", "dance-party"] {
            assert!(s.has_achievement(ach), "{id} missing {ach}");
        }
        assert!(s.memories.iter().any(|m| m.text.contains("The First Encounter")), "unique encounter memory");
        let c = e.world.outbox[id.as_str()].iter().find(|c| c.correlation_id == cel.id).unwrap();
        match &c.actions[0] {
            contract::Action::Celebrate { start_at, .. } => assert_eq!(*start_at, cel.start_at),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(e.totals().quests_completed, 1);
    assert!(matches!(e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 20_000), Err(GameError::Conflict(_))));
}

#[test]
fn rewards_are_idempotent_under_replay_and_agent_requests() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    solve(&mut e, &q.id, &a, &b, 11_000);
    let before = e.get(&a).unwrap().inventory.len();
    assert!(e.submit_quest_step(&Actor::Device(a.clone()), &q.id, &a, 0, Some("left"), None, 12_000).is_err());
    for _ in 0..3 {
        let r = e.request_reward(&Actor::Agent(a.clone()), &a, "reward:quest:first-encounter", 12_000).unwrap();
        assert_eq!(r, RewardOutcome::AlreadyGranted);
    }
    assert_eq!(e.get(&a).unwrap().inventory.len(), before);
    let unique: std::collections::BTreeSet<_> = e.get(&a).unwrap().inventory.iter().map(|i| &i.item_id).collect();
    assert_eq!(unique.len(), before, "no duplicate items");
}

#[test]
fn agent_reward_requests_are_denied_when_conditions_are_unmet() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    awake(&mut e, "byte-001", 1);
    let r = e.request_reward(&Actor::Agent("byte-001".into()), "byte-001", "reward:quest:first-encounter", 5).unwrap();
    assert!(matches!(r, RewardOutcome::Denied { .. }));
    assert!(!e.get("byte-001").unwrap().owns("genesis-commemorative-badge"));
    assert!(e.request_reward(&Actor::Agent("byte-001".into()), "byte-001", "reward:made-up", 5).is_err());
    reg(&mut e, "nova-001", "energetic", None).unwrap();
    assert!(e.request_reward(&Actor::Agent("nova-001".into()), "byte-001", "reward:achievement:hello-world", 5).is_err());
}

#[test]
fn wrong_symbols_restart_the_relay_and_out_of_turn_steps_are_ignored() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    let seq = e.world.quests[&q.id].sequence.clone();
    let ok = e.submit_quest_step(&Actor::Device(a.clone()), &q.id, &a, 0, Some(&seq[0]), None, 11_000).unwrap();
    assert!(ok.accepted_step && ok.next_step == 1);
    let oot = e.submit_quest_step(&Actor::Device(a.clone()), &q.id, &a, 1, Some(&seq[1]), None, 11_010).unwrap();
    assert!(!oot.accepted_step && oot.next_step == 1);
    let wrong = ["back", "left", "middle", "right"].into_iter().find(|s| *s != seq[1]).unwrap();
    let bad = e.submit_quest_step(&Actor::Device(b.clone()), &q.id, &b, 1, Some(wrong), None, 11_020).unwrap();
    assert!(!bad.accepted_step && bad.next_step == 0);
}

#[test]
fn quests_expire() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "cloud-relay", &a, &b, flavor(), 10_000).unwrap();
    e.tick(10_000 + 301_000);
    assert_eq!(e.world.quests[&q.id].state, QuestState::Expired);
    assert!(e.decide_quest(&Actor::Agent(a.clone()), &q.id, &a, true, "", Source::Offline, 400_000).is_err());
}

#[test]
fn beat_sync_requires_taps_within_tolerance() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "beat-match", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    let tap = |e: &mut Engine, who: &str, t: i64| e.submit_quest_step(&Actor::Device(who.into()), &q.id, who, 0, None, Some(t), 11_000).unwrap();
    tap(&mut e, &a, 1_000);
    let miss = tap(&mut e, &b, 5_000);
    assert_eq!(miss.next_step, 0);
    let mut last = None;
    for k in 0..4 {
        tap(&mut e, &a, 10_000 + k * 500);
        last = Some(tap(&mut e, &b, 10_100 + k * 500));
    }
    assert_eq!(last.unwrap().state, QuestState::Completed);
    assert!(e.get(&a).unwrap().has_achievement("dance-party"));
    assert!(!e.get(&a).unwrap().has_achievement("genesis-builder"));
}

#[test]
fn social_butterfly_after_five_distinct_encounters() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    awake(&mut e, "byte-001", 1);
    for i in 0..5 {
        let id = format!("pal-{i:03}");
        reg(&mut e, &id, "shy", None).unwrap();
        awake(&mut e, &id, 2);
        assert!(!e.get("byte-001").unwrap().has_achievement("social-butterfly"), "after {i}");
        e.proximity(&presenter(), "byte-001", &id, 3).unwrap();
    }
    assert!(e.get("byte-001").unwrap().has_achievement("social-butterfly"));
    assert!(!e.proximity(&presenter(), "byte-001", "pal-000", 9).unwrap());
}

#[test]
fn cloud_explorer_after_three_quests() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    for n in 0..3 {
        let t0 = 1_000_000 * (n + 1);
        let q = e.propose_quest(&Actor::Agent(a.clone()), "cloud-relay", &a, &b, flavor(), t0).unwrap();
        e.decide_quest(&Actor::Agent(a.clone()), &q.id, &a, true, "", Source::Offline, t0).unwrap();
        e.decide_quest(&Actor::Agent(b.clone()), &q.id, &b, true, "", Source::Offline, t0).unwrap();
        solve(&mut e, &q.id, &a, &b, t0 + 1);
        assert_eq!(e.get(&a).unwrap().has_achievement("cloud-explorer"), n == 2);
    }
}

#[test]
fn presenter_grants_are_authorized_idempotent_and_audited() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    awake(&mut e, "byte-001", 1);
    assert!(e.presenter_grant(&Actor::Owner("byte-001".into()), "byte-001", "genesis-crown", 5).is_err());
    assert!(e.presenter_grant(&presenter(), "byte-001", "genesis-crown", 5).unwrap());
    assert!(!e.presenter_grant(&presenter(), "byte-001", "genesis-crown", 6).unwrap());
    assert!(e.world.audit.iter().filter(|a| a.action == "grant_item").count() >= 3);
    assert!(e.presenter_grant(&presenter(), "byte-001", "does-not-exist", 7).is_err());
}

#[test]
fn exchanges_need_both_human_approvals_and_respect_bound_items() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    e.interact(&Actor::Device(a.clone()), &a, 4_000).unwrap();
    e.interact(&Actor::Device(b.clone()), &b, 4_000).unwrap();
    e.presenter_grant(&presenter(), &a, "genesis-crown", 4_500).unwrap();
    assert!(matches!(e.propose_exchange(&Actor::Agent(a.clone()), &a, "genesis-crown", &b, "golden-bow-tie", 5_000), Err(GameError::Denied(_))));
    let id = e.propose_exchange(&Actor::Agent(a.clone()), &a, "agent-builder-backpack", &b, "golden-bow-tie", 5_000).unwrap();
    assert!(e.approve_exchange(&Actor::Agent(a.clone()), &id, 5_100).is_err(), "agents cannot approve");
    assert!(e.approve_exchange(&presenter(), &id, 5_100).is_err(), "presenters cannot approve");
    assert_eq!(e.approve_exchange(&Actor::Owner(a.clone()), &id, 5_200).unwrap(), ExchangeState::Proposed);
    assert!(e.get(&a).unwrap().owns("agent-builder-backpack"), "nothing moves after one approval");
    assert_eq!(e.approve_exchange(&Actor::Owner(b.clone()), &id, 5_300).unwrap(), ExchangeState::Completed);
    assert!(e.get(&b).unwrap().owns("agent-builder-backpack") && !e.get(&a).unwrap().owns("agent-builder-backpack"));
    assert!(e.approve_exchange(&Actor::Owner(b.clone()), &id, 5_400).is_err());
}

#[test]
fn inference_budget_and_presenter_kill_switch() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    e.world.config.max_inferences_per_device_per_hour = 3;
    for i in 0..3 {
        e.acquire_inference("byte-001", 1_000 + i).unwrap();
    }
    assert!(e.acquire_inference("byte-001", 2_000).unwrap_err().contains("hourly"));
    assert!(e.acquire_inference("byte-001", 3_600_000 + 1_000).is_ok(), "window slides");
    e.set_config(&presenter(), |c| c.cloud_enabled = false, 10).unwrap();
    assert!(e.acquire_inference("byte-001", 9_000_000).unwrap_err().contains("disabled"));
    e.set_config(&presenter(), |c| { c.cloud_enabled = true; c.offline_mode = true; }, 11).unwrap();
    assert!(e.acquire_inference("byte-001", 9_000_000).unwrap_err().contains("offline"));
    assert!(e.set_config(&Actor::Agent("byte-001".into()), |c| c.cloud_enabled = true, 12).is_err());
    e.set_config(&presenter(), |c| { c.offline_mode = false; c.max_inferences_global_per_minute = 1; }, 13).unwrap();
    e.acquire_inference("byte-001", 20_000_000).unwrap();
    assert!(e.acquire_inference("byte-001", 20_000_001).unwrap_err().contains("global"));
}

#[test]
fn config_is_clamped_and_pushed_to_devices() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    let c = e.set_config(&presenter(), |c| { c.local_activity_min_s = 1; c.local_activity_max_s = 99_999; c.jitter_pct = 200; }, 5).unwrap();
    assert_eq!((c.local_activity_min_s, c.local_activity_max_s, c.jitter_pct), (5, 1200, 50));
    assert!(e.world.outbox["byte-001"].iter().any(|c| matches!(c.actions[0], contract::Action::SetPolicy { .. })));
}

#[test]
fn activities_are_validated_and_agents_cannot_start_engine_only_ones() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    awake(&mut e, "byte-001", 1);
    let me = Actor::Agent("byte-001".into());
    e.start_activity(&me, "byte-001", "explore", Some(9999), "feel like it", Some("Let's go!"), Source::Strands, 100).unwrap();
    let cur = e.get("byte-001").unwrap().activity.clone().unwrap();
    assert_eq!(cur.activity, "explore");
    assert_eq!(cur.until - cur.since, 45_000, "duration clamped to the activity maximum");
    assert!(e.start_activity(&me, "byte-001", "celebrate", None, "", None, Source::Strands, 200).is_err());
    assert!(e.start_activity(&me, "byte-001", "moonwalk", None, "", None, Source::Strands, 200).is_err());
}

#[test]
fn celebration_cannot_be_interrupted_by_the_agent() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    solve(&mut e, &q.id, &a, &b, 11_000);
    let r = e.start_activity(&Actor::Agent(a.clone()), &a, "walk", None, "", None, Source::Strands, 12_000);
    assert!(matches!(r, Err(GameError::Denied(_))));
}

#[test]
fn public_profile_needs_consent_hides_private_data_and_revocation_rotates_the_id() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let id1 = e.public_id(&a).unwrap();
    assert!(passport::public_profile(&e, &id1).is_none(), "no consent, no profile");
    e.set_public_consent(&Actor::Owner(a.clone()), &a, true, 7_000).unwrap();
    assert!(e.set_public_consent(&presenter(), &a, true, 7_000).is_err(), "only the owner consents");
    let mem = e.get(&a).unwrap().memories[0].id.clone();
    let p = passport::public_profile(&e, &id1).unwrap();
    assert!(p.memories.is_empty(), "memories are private until selected");
    e.set_memory_public(&Actor::Owner(a.clone()), &a, &mem, true).unwrap();
    let p = passport::public_profile(&e, &id1).unwrap();
    assert_eq!(p.memories.len(), 1);
    assert_eq!(p.friends[0].name, "A fellow Strandling");
    assert!(p.timeline.iter().all(|t| !t.text.contains("Nova")));
    let json = serde_json::to_string(&p).unwrap();
    for secret in ["dev-byte-001", "own-byte-001", "token", "byte-001", "agent_id", "admin"] {
        assert!(!json.contains(secret), "public profile leaked {secret}");
    }
    e.set_public_consent(&Actor::Owner(b.clone()), &b, true, 7_100).unwrap();
    assert_eq!(passport::public_profile(&e, &id1).unwrap().friends[0].name, "Nova");
    e.set_public_consent(&Actor::Owner(a.clone()), &a, false, 8_000).unwrap();
    assert!(passport::public_profile(&e, &id1).is_none(), "old link stops working");
    assert_ne!(e.public_id(&a).unwrap(), id1);
}

#[test]
fn owner_passport_and_dashboard_never_expose_token_hashes() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    let v = passport::owner_passport(&e, "byte-001").unwrap().to_string();
    assert!(!v.contains("dev-byte-001") && !v.contains("own-byte-001") && !v.contains("token_hash"));
    let dash = passport::dashboard_view(&e, 1).to_string();
    assert!(!dash.contains("dev-byte-001") && !dash.contains("event_memories") && !dash.contains("token_hash"));
}

#[test]
fn fashion_is_deterministic_and_reflects_personality() {
    let mut e = engine();
    let (a, _b) = friends(&mut e);
    e.presenter_grant(&presenter(), &a, "space-explorer-helmet", 5_000).unwrap();
    e.presenter_grant(&presenter(), &a, "genesis-crown", 5_000).unwrap();
    let s = e.get(&a).unwrap();
    let c = &e.content;
    let o1 = fashion::best_outfit(c, s, Some("adventure"));
    assert_eq!(o1, fashion::best_outfit(c, s, Some("adventure")));
    assert_eq!(o1[&Slot::Head], "space-explorer-helmet", "curious Byte prefers adventure headwear for an adventure");
    assert!(fashion::affinity(c, s, "space-explorer-helmet") > fashion::affinity(c, s, "golden-bow-tie"));
    assert!(fashion::favorite(c, s).is_some());
}

#[test]
fn compliments_and_recommendations_require_relationships() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let worn = e.get(&b).unwrap().equipped.values().next().unwrap().clone();
    assert!(e.compliment(&Actor::Agent(a.clone()), &a, &b, &worn, "Nice!", Source::Strands, 6_000).unwrap());
    assert!(!e.compliment(&Actor::Agent(a.clone()), &a, &b, &worn, "Nice!", Source::Strands, 6_001).unwrap());
    assert!(e.compliment(&Actor::Agent(a.clone()), &a, &b, "genesis-crown", "x", Source::Strands, 6_002).is_err());
    assert!(e.recommend_matching(&Actor::Agent(a.clone()), &a, &b, 6_100).is_ok());
    reg(&mut e, "kern-001", "sarcastic", None).unwrap();
    awake(&mut e, "kern-001", 6_000);
    assert!(e.recommend_matching(&Actor::Agent(a.clone()), &a, "kern-001", 6_200).is_err());
}

#[test]
fn remember_encounter_is_idempotent() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let me = Actor::Agent(a.clone());
    assert!(e.remember_encounter(&me, &a, &b, "We waved.", "wave-1", 9_000).unwrap().is_some());
    assert!(e.remember_encounter(&me, &a, &b, "We waved.", "wave-1", 9_001).unwrap().is_none());
    reg(&mut e, "kern-001", "sarcastic", None).unwrap();
    assert!(e.remember_encounter(&me, &a, "kern-001", "x", "k", 9_002).is_err());
}

#[test]
fn device_commands_are_validated_and_expire() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    use contract::Action::*;
    let bad = [
        DisplayExpression { expression: "evil".into() },
        DisplayMessage { text: "x".repeat(200), duration_ms: 1000 },
        DisplayMessage { text: "ok".into(), duration_ms: 10_000_000 },
        EquipItem { slot: Slot::Head, item_id: Some("golden-bow-tie".into()) },
        StartActivity { activity: "fly".into(), duration_s: 5, start_at: 0, prop: None },
        PlaySound { tone: "scream".into() },
        SetLed { r: 1, g: 1, b: 1, pattern: "strobe".into() },
    ];
    for a in bad {
        assert!(e.queue_command(1, "byte-001", "c", vec![a.clone()], 1000).is_err(), "{a:?}");
    }
    e.queue_command(1_000, "byte-001", "c", vec![DisplayExpression { expression: "happy".into() }], 1_000).unwrap();
    assert_eq!(e.pending_commands("byte-001", 1_500).len(), 1);
    assert!(e.pending_commands("byte-001", 2_500).is_empty(), "expired commands are not delivered");
    assert!(e.ack_commands(&Actor::Agent("byte-001".into()), "byte-001", 1, 1_600).is_err());
    assert_eq!(e.ack_commands(&Actor::Device("byte-001".into()), "byte-001", 1, 1_600).unwrap(), 1);
}

#[test]
fn text_is_sanitized_everywhere_it_enters_the_system() {
    let mut e = engine();
    reg(&mut e, "byte-001", "curious", None).unwrap();
    let o = e.activate(&Actor::Device("byte-001".into()), "byte-001", Some(("Hi\u{0007}\n\n   there!", Source::Strands)), 1).unwrap();
    assert_eq!(o.greeting, "Hi there!");
    let mut e2 = engine();
    reg(&mut e2, "byte-001", "curious", None).unwrap();
    let long = "x".repeat(500);
    let o2 = e2.activate(&Actor::Device("byte-001".into()), "byte-001", Some((long.as_str(), Source::Strands)), 1).unwrap();
    assert_eq!(o2.greeting.chars().count(), 84);
}

#[test]
fn names_and_ids_are_validated() {
    let mut e = engine();
    for bad in ["", "Bad<Name>", "ぼく", &"x".repeat(17), " lead"] {
        let r = e.register_device(&presenter(), "byte-001", Some(bad), "curious", None, None, "h".into(), "o".into(), 1);
        assert!(matches!(r, Err(GameError::Invalid(_))), "{bad}");
    }
    for bad in ["A", "ab", "UPPER-case", "has space", "x/y"] {
        assert!(matches!(reg(&mut e, bad, "curious", None), Err(GameError::Invalid(_))), "{bad}");
    }
    assert!(matches!(reg(&mut e, "byte-001", "unknown-trait", None), Err(GameError::Invalid(_))));
}

#[test]
fn state_roundtrips_through_json() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    let json = serde_json::to_string(&e.world).unwrap();
    let w2: engine::World = serde_json::from_str(&json).unwrap();
    assert_eq!(w2.strandlings.len(), 2);
    assert_eq!(w2.strandlings["byte-001"].device_token_hash, "dev-byte-001", "auth survives a restart");
    assert_eq!(w2.quests.len(), 1);
}

#[test]
fn a_software_partner_answers_its_own_turns_so_one_badge_can_finish_a_relay() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    assert!(e.set_auto_players(&q.id, &["nobody".to_string()]).is_err(), "must be a participant");
    e.set_auto_players(&q.id, &[b.clone()]).unwrap();
    // The human holds the even steps (0, 2). After each of its answers the partner plays the odd step.
    let mine = e.clue(&q.id, &a).unwrap();
    assert_eq!(mine.len(), 2);
    for (step, sym) in mine {
        e.submit_quest_step(&Actor::Device(a.clone()), &q.id, &a, step, Some(&sym), None, 11_000 + step as i64).unwrap();
        e.auto_play_relay(&q.id, 11_000 + step as i64);
    }
    let done = &e.world.quests[&q.id];
    assert_eq!(done.state, QuestState::Completed);
    assert!(e.get(&a).unwrap().owns("genesis-commemorative-badge"));
}

#[test]
fn a_software_partner_that_holds_step_zero_plays_it_as_soon_as_the_quest_is_active() {
    let mut e = engine();
    let (a, b) = friends(&mut e);
    let q = e.propose_quest(&Actor::Agent(a.clone()), "first-encounter", &a, &b, flavor(), 10_000).unwrap();
    accept_both(&mut e, &q.id, &a, &b);
    e.set_auto_players(&q.id, &[a.clone()]).unwrap(); // participants[0] owns steps 0 and 2
    assert_eq!(e.auto_play_relay(&q.id, 11_000), 1, "plays step 0, then waits for the human on step 1");
    assert_eq!(e.world.quests[&q.id].next_step, 1);
    assert_eq!(e.auto_play_relay(&q.id, 11_001), 0, "nothing to do while the human's turn is pending");
}
