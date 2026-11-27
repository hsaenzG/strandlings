use std::sync::Arc;

use strandlings_core::runner::*;
use strandlings_core::{Actor, Content, Engine, GameError, Source};

fn theme(skin: &str, bg: &str) -> RunnerTheme {
    RunnerTheme {
        title: "Neon Pond".into(),
        story: "A frog dashes through a glowing pond.".into(),
        skin: skin.into(),
        ground: "waves".into(),
        levels: (0..LEVELS).map(|i| ThemeLevel { name: format!("Lv {}", i + 1), background: bg.into() }).collect(),
        tastes: "frogs and synth music".into(),
        source: Source::Offline,
        created_at: 1,
    }
    .sanitized("en")
}

#[test]
fn every_generated_screen_is_solvable_with_a_safety_margin_for_many_worlds() {
    for n in 0..60 {
        let t = theme("spikes", "stars");
        let levels = generate_all(&format!("agent-{n}"), &t);
        assert_eq!(levels.len(), LEVELS);
        for (i, lv) in levels.iter().enumerate() {
            let presses = solve(lv, SOLVER_MARGIN).unwrap_or_else(|| panic!("agent-{n} level {} not solvable", i + 1));
            assert_eq!(replay(lv, &presses, SOLVER_MARGIN), Outcome::Cleared, "replaying the solver's own trace must clear it");
            assert_eq!(replay(lv, &presses, 0), Outcome::Cleared, "and it also clears with the real (smaller) hitboxes");
        }
    }
}

#[test]
fn doing_nothing_fails_every_screen_so_the_game_needs_skill() {
    let levels = generate_all("agent-1", &theme("spikes", "stars"));
    for lv in &levels {
        assert_eq!(replay(lv, &[], 0), Outcome::Dead);
    }
}

#[test]
fn difficulty_rises_screen_by_screen() {
    let levels = generate_all("agent-7", &theme("spikes", "stars"));
    for w in levels.windows(2) {
        assert!(w[1].speed8 > w[0].speed8, "faster");
        assert!(w[1].length_px > w[0].length_px, "longer");
    }
    let kinds = |lv: &Level| -> std::collections::BTreeSet<u8> { lv.obstacles.iter().map(|o| o.kind).collect() };
    assert!(kinds(&levels[0]).iter().all(|k| [0, 1].contains(k)));
    assert!(kinds(&levels[4]).len() > kinds(&levels[0]).len());
    assert!(levels[4].obstacles.len() > levels[0].obstacles.len(), "more obstacles on the last screen");
    let density = |lv: &Level| lv.obstacles.len() as f64 * 1000.0 / lv.length_px as f64;
    assert!(density(&levels[4]) > density(&levels[0]), "denser");
}

#[test]
fn generation_is_deterministic_and_depends_on_the_world_and_the_creature() {
    let t = theme("cacti", "desert");
    assert_eq!(generate_all("a-1", &t), generate_all("a-1", &t));
    assert_ne!(generate_all("a-1", &t)[2].obstacles, generate_all("a-2", &t)[2].obstacles);
    let mut t2 = t.clone();
    t2.title = "Other".into();
    assert_ne!(generate_all("a-1", &t)[2].obstacles, generate_all("a-1", &t2)[2].obstacles);
}

#[test]
fn model_output_is_forced_into_the_allowed_vocabulary() {
    let wild = RunnerTheme {
        title: "  ".repeat(3),
        story: "x".repeat(300),
        skin: "lava-rocket".into(),
        ground: "<script>".into(),
        levels: vec![ThemeLevel { name: "n".repeat(99), background: "volcano".into() }],
        tastes: "t".repeat(500),
        source: Source::Strands,
        created_at: 5,
    }
    .sanitized("es");
    assert_eq!(wild.title, "Dash");
    assert_eq!(wild.story.chars().count(), 70);
    assert!(SKINS.contains(&wild.skin.as_str()) && GROUNDS.contains(&wild.ground.as_str()));
    assert_eq!(wild.levels.len(), LEVELS);
    assert_eq!(wild.levels[0].name.chars().count(), 16);
    assert!(wild.levels.iter().all(|l| BACKGROUNDS.contains(&l.background.as_str())));
    assert_eq!(wild.levels[1].name, "Ritmo", "missing screens get localized default names");
    assert_eq!(wild.tastes.chars().count(), 120);
}

#[test]
fn the_pack_for_a_badge_is_compact() {
    let mut st = RunnerState::default();
    assert!(pack("a-1", &st).is_none());
    st.theme = Some(theme("trees", "forest"));
    let p = pack("a-1", &st).unwrap();
    assert_eq!(p.levels.len(), LEVELS);
    assert_eq!(p.cleared, vec![false; LEVELS]);
    let json = serde_json::to_string(&p).unwrap();
    assert!(json.len() < 5500, "pack is {} bytes; the badge buffer is small", json.len());
}

fn engine() -> Engine {
    let mut e = Engine::new(Arc::new(Content::builtin()), b"test-secret".to_vec());
    e.world.demo_mode = true;
    e
}

#[test]
fn progress_unlocks_screens_in_order_and_awards_achievements() {
    let mut e = engine();
    let a = "byte-001".to_string();
    e.register_device(&Actor::Presenter("p".into()), &a, None, "curious", None, None, "d".into(), "o".into(), 1).unwrap();
    e.activate(&Actor::Device(a.clone()), &a, None, 2).unwrap();
    let dev = Actor::Device(a.clone());
    assert!(matches!(e.runner_result(&dev, &a, 0, true, 100, 3), Err(GameError::Conflict(_))), "needs a world first");
    e.set_runner_theme(&Actor::Agent(a.clone()), &a, theme("spikes", "stars"), 3).unwrap();
    assert!(matches!(e.runner_result(&dev, &a, 1, true, 100, 4), Err(GameError::Denied(_))), "screen 2 is locked");
    e.runner_result(&dev, &a, 0, false, 40, 5).unwrap();
    assert_eq!(e.get(&a).unwrap().runner.best_pct[0], 40);
    assert!(!e.get(&a).unwrap().has_achievement("first-dash"));
    e.runner_result(&dev, &a, 0, true, 100, 6).unwrap();
    assert!(e.get(&a).unwrap().has_achievement("first-dash"));
    for lv in 1..LEVELS {
        e.runner_result(&dev, &a, lv, true, 100, 10 + lv as i64).unwrap();
    }
    assert!(e.get(&a).unwrap().has_achievement("runner-master"));
    assert!(matches!(e.runner_result(&dev, &a, 5, true, 100, 30), Err(GameError::Invalid(_))));
    assert!(matches!(e.runner_result(&Actor::Device("nobody".into()), &a, 0, true, 100, 31), Err(GameError::Unauthorized(_))));
}

/// Writes the golden trace the C firmware tests replay. `UPDATE_GOLDEN=1 cargo test -p strandlings-core --test runner`.
#[test]
fn golden_trace_for_the_c_firmware() {
    let t = theme("spikes", "stars");
    let levels = generate_all("golden", &t);
    let mut out = String::new();
    for lv in &levels {
        let presses = solve(lv, SOLVER_MARGIN).unwrap();
        out += &format!("level {} {} {}\n", lv.speed8, lv.length_px, lv.obstacles.len());
        out += &format!("obs {}\n", lv.obstacles.iter().map(|o| format!("{},{}", o.x, o.kind)).collect::<Vec<_>>().join(" "));
        out += &format!("presses {}\n", presses.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(" "));
        out += &format!("frames {}\n", lv.frames());
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../firmware/tests/runner_golden.txt");
    if std::env::var("UPDATE_GOLDEN").is_ok() || !std::path::Path::new(path).exists() {
        std::fs::write(path, &out).unwrap();
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), out, "golden trace changed: rerun with UPDATE_GOLDEN=1 and the C tests");
}
