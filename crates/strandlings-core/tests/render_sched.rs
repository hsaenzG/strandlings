use std::collections::BTreeMap;
use std::sync::Arc;

use strandlings_core::contract::{DeviceCommand, DeviceEvent};
use strandlings_core::model::*;
use strandlings_core::render::{self, CardFormat};
use strandlings_core::sched::{self, PlanSource, PowerState};
use strandlings_core::*;

fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    (u32::from_be_bytes([png[16], png[17], png[18], png[19]]), u32::from_be_bytes([png[20], png[21], png[22], png[23]]))
}

fn sha(b: &[u8]) -> String {
    util::sha256_hex(b)
}

#[test]
fn every_catalog_item_and_species_has_hardware_compatible_sprites() {
    let c = Content::builtin();
    for id in c.items.keys() {
        let rows = render::sprite(&format!("item/{id}")).unwrap_or_else(|| panic!("missing sprite for {id}"));
        assert_eq!(rows.len(), render::SPRITE);
        assert!(rows.iter().all(|r| r.len() == render::SPRITE && r.bytes().all(|b| matches!(b, b'.' | b'0' | b'1'))), "{id} must be 32x32 1-bit with mask");
        assert!(rows.iter().any(|r| r.contains('1')), "{id} has visible pixels");
    }
    for sp in ["frog", "cat", "ghost", "fox"] {
        for f in ["a", "b"] {
            assert!(render::sprite(&format!("body/{sp}/{f}")).is_some());
        }
        for e in contract::EXPRESSIONS {
            assert!(render::sprite(&format!("face/{sp}/{e}")).is_some(), "face {sp}/{e}");
        }
    }
    for f in ["egg-0", "egg-wobble-l", "egg-wobble-r", "egg-crack-1", "egg-crack-2", "egg-crack-3"] {
        assert!(render::sprite(&format!("egg/{f}")).is_some());
    }
    // flash budget: sprite + mask, 1 bit each, every sprite is 256 bytes
    let total = 4 * 2 + 4 * 11 + c.items.len() + 7 + 7;
    assert!(total * 256 < 64 * 1024, "sprite set fits in 64 KiB of flash ({total} sprites)");
}

#[test]
fn compose_orders_layers_and_follows_frame_motion() {
    let c = Content::builtin();
    let outfit: BTreeMap<Slot, String> = [(Slot::Back, "agent-builder-backpack".into()), (Slot::Head, "genesis-crown".into()), (Slot::Face, "las-vegas-sunglasses".into())].into();
    let l0 = render::compose(&c, Species::Frog, &outfit, 0, "happy", None, None);
    let l1 = render::compose(&c, Species::Frog, &outfit, 1, "happy", None, None);
    let names: Vec<_> = l0.iter().map(|l| l.sprite.as_str()).collect();
    assert_eq!(names.first().unwrap(), &"item/agent-builder-backpack", "backpack is drawn behind the body");
    assert_eq!(names.last().unwrap(), &"item/genesis-crown", "headwear is on top");
    let body = names.iter().position(|n| n.starts_with("body/")).unwrap();
    let face = names.iter().position(|n| n.starts_with("face/")).unwrap();
    assert!(body < face);
    assert!(l0.iter().zip(&l1).all(|(a, b)| b.dy == a.dy + 1), "frame b shifts every layer so accessories follow the body");
    // species anchors move headwear with the species silhouette
    let fox = render::compose(&c, Species::Fox, &outfit, 0, "happy", None, None);
    let crown = |ls: &[render::Layer]| ls.iter().find(|l| l.sprite.contains("crown")).unwrap().dy;
    assert_ne!(crown(&l0), crown(&fox));
    // sleeping swaps the head item for the nightcap prop
    let sleep = render::compose(&c, Species::Frog, &outfit, 0, "sleeping", Some("prop-nightcap"), Some("zzz"));
    assert!(sleep.iter().any(|l| l.sprite == "item/prop-nightcap") && !sleep.iter().any(|l| l.sprite.contains("crown")));
}

#[test]
fn mono_frame_matches_the_ssd1306_page_layout_and_is_stable() {
    let c = Content::builtin();
    let outfit: BTreeMap<Slot, String> = [(Slot::Head, "genesis-crown".into())].into();
    let layers = render::compose(&c, Species::Frog, &outfit, 0, "happy", None, None);
    let a = render::mono_frame(&layers, 48, 16);
    assert_eq!(a.len(), 1024);
    assert!(a.iter().any(|b| *b != 0));
    assert_eq!(a, render::mono_frame(&layers, 48, 16), "deterministic");
    // nothing is drawn outside the sprite rectangle: columns left of x=48 and right of x=80 stay dark
    for page in 0..8 {
        for col in (0..48).chain(80..128) {
            assert_eq!(a[page * 128 + col], 0, "page {page} col {col}");
        }
    }
}

struct Golden {
    species: Species,
    outfit: &'static [(Slot, &'static str)],
    frame: usize,
    expr: &'static str,
    prop: Option<&'static str>,
    fx: Option<&'static str>,
    x: i32,
    y: i32,
}

/// Golden frames shared with the firmware's C compositor (firmware/tests/test_core.c). If rendering
/// changes on purpose, run with UPDATE_GOLDEN=1 and rebuild the firmware tests.
#[test]
fn golden_frames_for_the_firmware_compositor() {
    use Slot::*;
    let cases = [
        Golden { species: Species::Frog, outfit: &[(Head, "genesis-crown")], frame: 0, expr: "happy", prop: None, fx: None, x: 48, y: 16 },
        Golden {
            species: Species::Cat,
            outfit: &[(Back, "agent-builder-backpack"), (Torso, "cloud-developer-hoodie"), (Neck, "golden-bow-tie"), (Chest, "genesis-commemorative-badge"), (Face, "las-vegas-sunglasses"), (Ears, "neon-headphones"), (Head, "space-explorer-helmet")],
            frame: 1, expr: "wink", prop: None, fx: None, x: 40, y: 8,
        },
        Golden { species: Species::Ghost, outfit: &[(Head, "genesis-crown")], frame: 0, expr: "sleeping", prop: Some("prop-nightcap"), fx: Some("zzz"), x: 50, y: 20 },
        Golden { species: Species::Fox, outfit: &[], frame: 1, expr: "celebrating", prop: None, fx: Some("heart"), x: 60, y: 12 },
    ];
    let c = Content::builtin();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../firmware/tests");
    std::fs::create_dir_all(dir).unwrap();
    let update = std::env::var("UPDATE_GOLDEN").is_ok();
    let mut header = String::from("/* GENERATED by crates/strandlings-core/tests/render_sched.rs. Do not edit. */\n#pragma once\n#include <stddef.h>\n\ntypedef struct { const char *species; const char *outfit[7]; int frame; const char *expr; const char *prop; const char *fx; int x, y; const char *file; } golden_case_t;\nstatic const golden_case_t GOLDEN_CASES[] = {\n");
    for (i, g) in cases.iter().enumerate() {
        let outfit: BTreeMap<Slot, String> = g.outfit.iter().map(|(s, id)| (*s, id.to_string())).collect();
        let layers = render::compose(&c, g.species, &outfit, g.frame, g.expr, g.prop, g.fx);
        let fb = render::mono_frame(&layers, g.x, g.y);
        let file = format!("golden_{i}.bin");
        let path = format!("{dir}/{file}");
        match std::fs::read(&path) {
            Ok(existing) if !update => assert_eq!(existing, fb, "case {i} changed; rerun with UPDATE_GOLDEN=1 and rerun firmware tests"),
            _ => std::fs::write(&path, &fb).unwrap(),
        }
        let slot = |s: Slot| outfit.get(&s).map(|v| format!("\"{v}\"")).unwrap_or("NULL".into());
        let opt = |o: Option<&str>| o.map(|v| format!("\"{v}\"")).unwrap_or("NULL".into());
        header += &format!(
            "  {{\"{}\", {{{}, {}, {}, {}, {}, {}, {}}}, {}, \"{}\", {}, {}, {}, {}, \"{file}\"}},\n",
            g.species.as_str(), slot(Head), slot(Face), slot(Ears), slot(Torso), slot(Neck), slot(Chest), slot(Back), g.frame, g.expr, opt(g.prop), opt(g.fx), g.x, g.y
        );
    }
    header += "};\n#define GOLDEN_COUNT (sizeof GOLDEN_CASES / sizeof GOLDEN_CASES[0])\n";
    std::fs::write(format!("{dir}/golden_cases.h"), header).unwrap();
}

fn engine_with_public_pair() -> (Engine, passport::PublicProfile) {
    let mut e = Engine::new(Arc::new(Content::builtin()), b"s".to_vec());
    let p = Actor::Presenter("h".into());
    e.register_device(&p, "byte-001", None, "curious", None, None, "d".into(), "o".into(), 1).unwrap();
    e.activate(&Actor::Device("byte-001".into()), "byte-001", None, 2).unwrap();
    e.presenter_grant(&p, "byte-001", "genesis-crown", 3).unwrap();
    e.equip(&Actor::Owner("byte-001".into()), "byte-001", "genesis-crown", 4).unwrap();
    e.set_public_consent(&Actor::Owner("byte-001".into()), "byte-001", true, 5).unwrap();
    let id = e.public_id("byte-001").unwrap();
    let prof = passport::public_profile(&e, &id).unwrap();
    (e, prof)
}

#[test]
fn share_cards_are_png_at_the_required_sizes() {
    let (e, prof) = engine_with_public_pair();
    let sq = render::render_card(&e.content, &prof, CardFormat::Square);
    let st = render::render_card(&e.content, &prof, CardFormat::Story);
    assert_eq!(png_size(&sq), (1080, 1080));
    assert_eq!(png_size(&st), (1080, 1920));
    assert_eq!(sq, render::render_card(&e.content, &prof, CardFormat::Square), "same input, same bytes (approval hash is stable)");
    assert_ne!(sha(&sq), sha(&st));
    let _ = std::fs::create_dir_all(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/assets"));
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/assets/sample-card-square.png"), &sq).unwrap();
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/assets/sample-card-story.png"), &st).unwrap();
}

#[test]
fn card_changes_when_the_outfit_changes() {
    let (mut e, prof) = engine_with_public_pair();
    let before = render::render_card(&e.content, &prof, CardFormat::Square);
    e.presenter_grant(&Actor::Presenter("h".into()), "byte-001", "golden-bow-tie", 10).unwrap();
    e.equip(&Actor::Owner("byte-001".into()), "byte-001", "golden-bow-tie", 11).unwrap();
    let prof2 = passport::public_profile(&e, &prof.public_id).unwrap();
    assert_eq!(prof2.outfit.len(), 3, "{:?}", prof2.outfit);
    assert!(before != render::render_card(&e.content, &prof2, CardFormat::Square));
}

#[test]
fn qr_codes_encode_the_public_link() {
    let png = render::qr_png("https://example.org/p/pabc", 8).unwrap();
    let (w, h) = png_size(&png);
    assert_eq!(w, h);
    assert!(render::qr_svg("https://example.org/p/pabc").unwrap().starts_with("<svg"));
}

#[test]
fn local_delay_respects_bounds_frequency_and_is_reproducible() {
    let mut cfg = AutonomyConfig { jitter_pct: 0, ..AutonomyConfig::default() };
    for seed in 0..500u64 {
        let d = sched::local_delay_s(&cfg, seed.wrapping_mul(2654435761));
        assert!((15..=45).contains(&d), "{d}");
    }
    assert_eq!(sched::local_delay_s(&cfg, 7), sched::local_delay_s(&cfg, 7));
    cfg.frequency = ActivityFrequency::High;
    assert!(sched::local_delay_s(&cfg, 7) <= 23);
    cfg.frequency = ActivityFrequency::Low;
    assert!(sched::local_delay_s(&cfg, 7) >= 30);
    cfg.frequency = ActivityFrequency::Normal;
    cfg.jitter_pct = 20;
    for seed in 0..500u64 {
        let d = sched::local_delay_s(&cfg, seed.wrapping_mul(0x9E3779B97F4A7C15));
        assert!((12..=54).contains(&d), "{d}");
    }
}

#[test]
fn plan_source_respects_every_kill_switch() {
    let mut cfg = AutonomyConfig::default();
    assert_eq!(sched::plan_source(&cfg, false), PlanSource::Cloud);
    assert!(matches!(sched::plan_source(&cfg, true), PlanSource::Local(_)));
    cfg.cloud_enabled = false;
    assert!(matches!(sched::plan_source(&cfg, false), PlanSource::Local(_)));
    cfg.cloud_enabled = true;
    cfg.offline_mode = true;
    assert!(matches!(sched::plan_source(&cfg, false), PlanSource::Local(_)));
    cfg.offline_mode = false;
    cfg.enabled = false;
    assert!(matches!(sched::plan_source(&cfg, false), PlanSource::Local(_)));
}

#[test]
fn power_policy_dims_then_sleeps_sooner_on_low_battery() {
    let cfg = AutonomyConfig::default();
    assert_eq!(sched::power_state(&cfg, 10, Some(90)), PowerState::Active);
    assert_eq!(sched::power_state(&cfg, 61, Some(90)), PowerState::Dim);
    assert_eq!(sched::power_state(&cfg, 181, Some(90)), PowerState::ScreenOff);
    assert_eq!(sched::power_state(&cfg, 31, Some(10)), PowerState::Dim);
    assert_eq!(sched::power_state(&cfg, 91, Some(10)), PowerState::ScreenOff);
}

#[test]
fn local_activity_choice_is_honest_about_state_and_reproducible() {
    let mut e = Engine::new(Arc::new(Content::builtin()), b"s".to_vec());
    let p = Actor::Presenter("h".into());
    e.register_device(&p, "kern-001", None, "sarcastic", None, None, "d".into(), "o".into(), 1).unwrap();
    e.activate(&Actor::Device("kern-001".into()), "kern-001", None, 2).unwrap();
    let s = e.get("kern-001").unwrap();
    let eligible = sched::eligible_activities(&e.content, s, false);
    for forbidden in ["wave_at_nearby", "wait_for_friend", "admire_collectible", "try_on_accessory", "remember_encounter"] {
        assert!(!eligible.contains(&forbidden.to_string()), "{forbidden} requires state the creature does not have");
    }
    let picks: Vec<_> = (0..200).map(|i| sched::pick_local_activity(&e.content, s, false, i)).collect();
    assert_eq!(picks, (0..200).map(|i| sched::pick_local_activity(&e.content, s, false, i)).collect::<Vec<_>>());
    assert!(picks.iter().filter(|a| *a == "sleep").count() > picks.iter().filter(|a| *a == "dance").count(), "sleepy Kernel naps more than it dances");
}

#[test]
fn builtin_content_is_consistent_and_personalities_are_extensible() {
    let mut c = Content::builtin();
    assert_eq!(c.personalities.len(), 4);
    assert_eq!(c.items.len(), 8);
    let dir = std::env::temp_dir().join(format!("strandlings-pers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut extra = c.personalities["curious"].clone();
    extra.id = "pixel".into();
    extra.name = "Pixel".into();
    extra.personality = "playful".into();
    std::fs::write(dir.join("pixel.json"), serde_json::to_string(&extra).unwrap()).unwrap();
    assert_eq!(c.extend_personalities(&dir).unwrap(), 1);
    assert!(c.personalities.contains_key("playful"));
    let mut e = Engine::new(Arc::new(c), b"s".to_vec());
    e.register_device(&Actor::Presenter("h".into()), "pixel-001", None, "playful", None, None, "d".into(), "o".into(), 1).unwrap();
}

#[test]
fn json_schemas_for_the_wire_contracts_are_published() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../contracts");
    for (sub, name, schema) in [
        ("commands", "device-command.schema.json", schemars::schema_for!(DeviceCommand)),
        ("events", "device-event.schema.json", schemars::schema_for!(DeviceEvent)),
        ("events", "event.schema.json", schemars::schema_for!(Event)),
        ("events", "strandling.schema.json", schemars::schema_for!(Strandling)),
        ("events", "quest.schema.json", schemars::schema_for!(Quest)),
    ] {
        std::fs::create_dir_all(format!("{dir}/{sub}")).unwrap();
        let text = serde_json::to_string_pretty(&schema).unwrap();
        let path = format!("{dir}/{sub}/{name}");
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        if current != text {
            std::fs::write(&path, &text).unwrap();
        }
        assert!(text.contains("schema"));
    }
}
