//! Runner: the second, single-player mission. A side-scroller in the spirit of Geometry Dash: the creature
//! runs through a moving scene and jumps over obstacles. Five screens of rising complexity.
//!
//! Division of labour (same rule as the quests):
//! * The **model** creates the scenery: a title, a one-line story, the look of each screen's backdrop, the
//!   ground and the obstacle style, from the owner's tastes and the creature's avatar. It picks only from fixed lists.
//! * The **engine** owns the mechanics. Obstacle layouts come from a deterministic generator, and every screen is
//!   checked with an exact solver before it is ever sent to a badge. The model can never make a level unwinnable.
//!
//! The physics is integer-only and mirrored by `firmware/core/fw_runner.c`. A golden trace produced here
//! (`firmware/tests/runner_golden.txt`) is replayed by the C tests, so both implementations stay in step.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Ms, Source};
use crate::util::{h64, sanitize_text};

pub const LEVELS: usize = 5;
pub const FPS: i32 = 25;
/// Screen x of the avatar's sprite (its left edge). The world scrolls; the avatar never moves horizontally.
pub const AVATAR_X: i32 = 24;
pub const HB_X0: i32 = 3;
pub const HB_W: i32 = 10;
pub const HB_H: i32 = 12;
/// Heights and speeds are in 1/8 pixel.
pub const JUMP_V0: i32 = 44;
pub const GRAVITY: i32 = 4;
pub const LEAD_IN_PX: i32 = 170;
pub const KIND_GAP: u8 = 3;

pub const BACKGROUNDS: [&str; 8] = ["stars", "clouds", "mountains", "city", "forest", "waves", "desert", "space"];
pub const GROUNDS: [&str; 5] = ["flat", "dots", "bricks", "waves", "grass"];
pub const SKINS: [&str; 5] = ["spikes", "cacti", "trees", "crystals", "blocks"];

/// Collision box of an obstacle kind: x offset, width, bottom and top above the ground, in pixels.
#[derive(Clone, Copy)]
pub struct Shape {
    pub dx: i32,
    pub w: i32,
    pub bottom: i32,
    pub top: i32,
}
/// 0 spike, 1 block, 2 tall spike, 3 gap, 4 twin spikes, 5 hanging block, 6 triple spikes, 7 tower.
pub const SHAPES: [Shape; 8] = [
    Shape { dx: 1, w: 6, bottom: 0, top: 7 },
    Shape { dx: 0, w: 12, bottom: 0, top: 12 },
    Shape { dx: 1, w: 6, bottom: 0, top: 15 },
    Shape { dx: 0, w: 24, bottom: 0, top: 0 },
    Shape { dx: 1, w: 18, bottom: 0, top: 7 },
    Shape { dx: 0, w: 12, bottom: 24, top: 32 },
    Shape { dx: 1, w: 32, bottom: 0, top: 7 },
    Shape { dx: 0, w: 12, bottom: 0, top: 20 },
];
/// Drawn width of each kind (the layout uses it; the collision box above is slightly smaller).
pub const VIS_W: [i32; 8] = [8, 12, 8, 24, 20, 12, 34, 12];

struct Params {
    speed8: i32,
    seconds: i32,
    kinds: &'static [u8],
    combo_pct: u32,
    gap_pct: i32,
    jitter: u32,
}
const PARAMS: [Params; LEVELS] = [
    Params { speed8: 20, seconds: 22, kinds: &[0, 1], combo_pct: 0, gap_pct: 115, jitter: 60 },
    Params { speed8: 24, seconds: 26, kinds: &[0, 1, 2, 4], combo_pct: 0, gap_pct: 100, jitter: 50 },
    Params { speed8: 28, seconds: 30, kinds: &[0, 1, 2, 3, 4], combo_pct: 30, gap_pct: 90, jitter: 40 },
    Params { speed8: 32, seconds: 34, kinds: &[0, 1, 2, 3, 4, 5, 6], combo_pct: 40, gap_pct: 80, jitter: 30 },
    Params { speed8: 36, seconds: 38, kinds: &[0, 1, 2, 3, 4, 5, 6, 7], combo_pct: 50, gap_pct: 70, jitter: 25 },
];

// ------------------------------------------------------------------ theme (what the model creates)

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ThemeLevel {
    pub name: String,
    pub background: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct RunnerTheme {
    pub title: String,
    pub story: String,
    pub skin: String,
    pub ground: String,
    pub levels: Vec<ThemeLevel>,
    /// What the owner said they like (free text, capped). Empty when the world came from the avatar alone.
    pub tastes: String,
    pub source: Source,
    pub created_at: Ms,
}

pub fn default_level_names(locale: &str) -> [&'static str; LEVELS] {
    match locale {
        "es" => ["Calentamiento", "Ritmo", "Zigzag", "Prisa", "Gran final"],
        "ja" => ["ウォームアップ", "リズム", "ジグザグ", "ダッシュ", "ラスト"],
        _ => ["Warm-up", "Rhythm", "Switchback", "Rush", "Final run"],
    }
}

impl RunnerTheme {
    /// Forces any theme (model output included) into the allowed vocabulary: whitelisted looks, capped text,
    /// exactly five screens.
    pub fn sanitized(mut self, locale: &str) -> Self {
        self.title = sanitize_text(&self.title, 24);
        if self.title.is_empty() {
            self.title = "Dash".into();
        }
        self.story = sanitize_text(&self.story, 70);
        self.tastes = sanitize_text(&self.tastes, 120);
        if !SKINS.contains(&self.skin.as_str()) {
            self.skin = SKINS[0].into();
        }
        if !GROUNDS.contains(&self.ground.as_str()) {
            self.ground = GROUNDS[0].into();
        }
        let names = default_level_names(locale);
        let mut levels = Vec::with_capacity(LEVELS);
        for i in 0..LEVELS {
            let raw = self.levels.get(i);
            let name = raw.map(|l| sanitize_text(&l.name, 16)).filter(|n| !n.is_empty()).unwrap_or_else(|| names[i].to_string());
            let background = raw.map(|l| l.background.clone()).filter(|b| BACKGROUNDS.contains(&b.as_str())).unwrap_or_else(|| BACKGROUNDS[(i * 3) % BACKGROUNDS.len()].to_string());
            levels.push(ThemeLevel { name, background });
        }
        self.levels = levels;
        self
    }
}

// ------------------------------------------------------------------ levels

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Obstacle {
    pub x: i32,
    pub kind: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Level {
    pub name: String,
    pub background: String,
    pub speed8: i32,
    pub length_px: i32,
    pub obstacles: Vec<Obstacle>,
}

impl Level {
    pub fn frames(&self) -> i32 {
        (self.length_px * 8 + self.speed8 - 1) / self.speed8
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u32) -> u32 {
        if n == 0 { 0 } else { (self.next() % n as u64) as u32 }
    }
}

/// One group of 1 to 3 obstacles starting at `x`. Returns the obstacles and the x where the group ends.
fn cluster(rng: &mut Rng, p: &Params, idx: usize, x: i32, simple: bool, retry: u32) -> (Vec<Obstacle>, i32) {
    // Later retries use calmer groups so that a solvable one is always found.
    let n = if simple || retry >= 4 {
        1
    } else if rng.below(100) < p.combo_pct {
        if idx == LEVELS - 1 && retry < 2 && rng.below(100) < 25 { 3 } else { 2 }
    } else {
        1
    };
    let mut out = vec![];
    let mut cx = x;
    for i in 0..n {
        let kind = if simple { 0 } else { p.kinds[rng.below(p.kinds.len() as u32) as usize] };
        out.push(Obstacle { x: cx, kind });
        cx += VIS_W[kind as usize];
        if i + 1 < n {
            cx += 4 + rng.below(7 + retry * 6) as i32;
        }
    }
    (out, cx)
}

/// Grows a screen group by group. Every group is accepted only if the screen so far is still finishable
/// (exact solver, with margin), so combinations that cannot be jumped never reach a player.
fn build(seed: u64, idx: usize, name: &str, background: &str, simple: bool) -> Level {
    let p = &PARAMS[idx];
    let length = p.speed8 * FPS * p.seconds / 8;
    let air_px = 23 * p.speed8 / 8;
    let mut rng = Rng(seed ^ ((idx as u64 + 1) * 0x1234_5679));
    let mut lv = Level { name: name.to_string(), background: background.to_string(), speed8: p.speed8, length_px: length, obstacles: vec![] };
    let mut x = LEAD_IN_PX;
    while x + 140 < length {
        let mut accepted = None;
        for retry in 0..8u32 {
            let (group, end) = cluster(&mut rng, p, idx, x, simple, retry);
            let mut probe = lv.clone();
            probe.obstacles.extend(group.iter().cloned());
            probe.length_px = end + 2 * air_px + 20;
            if solve(&probe, SOLVER_MARGIN).is_some() {
                accepted = Some((group, end));
                break;
            }
        }
        let Some((group, end)) = accepted else {
            x += air_px / 2; // nothing valid fits right here: leave the ground clear a little longer
            continue;
        };
        lv.obstacles.extend(group);
        x = end + air_px * p.gap_pct / 100 + rng.below(p.jitter) as i32 + if simple { 60 } else { 0 };
    }
    lv
}

/// Builds one screen and proves it can be finished (with a safety margin).
pub fn generate_level(seed: u64, idx: usize, name: &str, background: &str) -> Level {
    let idx = idx.min(LEVELS - 1);
    let lv = build(seed, idx, name, background, false);
    if solve(&lv, SOLVER_MARGIN).is_some() {
        return lv;
    }
    build(seed, idx, name, background, true) // last resort: single spikes, widely spaced
}

pub const SOLVER_MARGIN: i32 = 8;

pub fn seed_for(agent: &str, theme: &RunnerTheme) -> u64 {
    h64(&["runner", agent, &theme.title, &theme.skin, &theme.ground])
}

pub fn generate_all(agent: &str, theme: &RunnerTheme) -> Vec<Level> {
    let seed = seed_for(agent, theme);
    (0..LEVELS).map(|i| generate_level(seed, i, &theme.levels[i].name, &theme.levels[i].background)).collect()
}

// ------------------------------------------------------------------ physics (mirrored in fw_runner.c)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Running,
    Dead,
    Cleared,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sim {
    pub wx8: i32,
    pub h8: i32,
    pub vy8: i32,
    pub frame: i32,
}

impl Sim {
    pub fn on_ground(&self) -> bool {
        self.h8 == 0 && self.vy8 == 0
    }

    pub fn step(&mut self, jump: bool, lv: &Level, margin: i32) -> Outcome {
        if jump && self.on_ground() {
            self.vy8 = JUMP_V0;
        }
        if self.h8 > 0 || self.vy8 != 0 {
            self.h8 += self.vy8;
            self.vy8 -= GRAVITY;
            if self.h8 <= 0 {
                self.h8 = 0;
                self.vy8 = 0;
            }
        }
        self.wx8 += lv.speed8;
        self.frame += 1;
        if collides(self.h8, self.wx8, lv, margin) {
            Outcome::Dead
        } else if (self.wx8 >> 3) >= lv.length_px {
            Outcome::Cleared
        } else {
            Outcome::Running
        }
    }
}

pub fn collides(h8: i32, wx8: i32, lv: &Level, margin: i32) -> bool {
    let (hb_l, hb_r) = (AVATAR_X + HB_X0, AVATAR_X + HB_X0 + HB_W);
    let h = h8 >> 3;
    let scroll = wx8 >> 3;
    for o in &lv.obstacles {
        let sx = o.x - scroll;
        if sx > hb_r + 40 {
            break; // obstacles are sorted by x
        }
        let s = SHAPES[o.kind as usize];
        if o.kind == KIND_GAP {
            // falls when grounded with the whole hitbox over the hole (a larger hole under a safety margin)
            if h8 == 0 && sx + 2 - margin <= hb_l && sx + s.w - 2 + margin >= hb_r {
                return true;
            }
            continue;
        }
        let (ol, or) = (sx + s.dx, sx + s.dx + s.w);
        if ol < hb_r + margin && or > hb_l - margin && s.bottom < h + HB_H + margin && s.top > h - margin {
            return true;
        }
    }
    false
}

fn standing(f: i32, lv: &Level) -> Sim {
    Sim { wx8: f * lv.speed8, h8: 0, vy8: 0, frame: f }
}

/// Exact solver: returns the frames at which the jump button must be pressed to finish the screen, or `None`.
/// Dynamic programming over "standing on the ground at frame f". With `margin > 0` obstacles are inflated, so a
/// level that passes has timing slack for a human.
pub fn solve(lv: &Level, margin: i32) -> Option<Vec<i32>> {
    let total = lv.frames() as usize + 2;
    let mut reach: Vec<Option<(usize, bool)>> = vec![None; total + 40];
    reach[0] = Some((0, false));
    let mut success: Option<(usize, bool)> = None; // (last standing frame, last move was a jump)
    for f in 0..total {
        if reach[f].is_none() {
            continue;
        }
        // keep standing
        let mut s = standing(f as i32, lv);
        match s.step(false, lv, margin) {
            Outcome::Cleared => {
                success = Some((f, false));
                break;
            }
            Outcome::Running => {
                let nf = s.frame as usize;
                if nf < reach.len() && reach[nf].is_none() {
                    reach[nf] = Some((f, false));
                }
            }
            Outcome::Dead => {}
        }
        // jump now
        let mut s = standing(f as i32, lv);
        let mut first = true;
        loop {
            let out = s.step(first, lv, margin);
            first = false;
            match out {
                Outcome::Dead => break,
                Outcome::Cleared => {
                    success = Some((f, true));
                    break;
                }
                Outcome::Running => {
                    if s.on_ground() {
                        let nf = s.frame as usize;
                        if nf < reach.len() && reach[nf].is_none() {
                            reach[nf] = Some((f, true));
                        }
                        break;
                    }
                }
            }
        }
        if success.is_some() {
            break;
        }
    }
    let (last, jumped) = success?;
    let mut presses = vec![];
    if jumped {
        presses.push(last as i32);
    }
    let mut cur = last;
    while cur != 0 {
        let (parent, was_jump) = reach[cur]?;
        if was_jump {
            presses.push(parent as i32);
        }
        cur = parent;
    }
    presses.sort_unstable();
    Some(presses)
}

/// Plays a recorded input trace through the same physics (used by the golden test and the C parity test).
pub fn replay(lv: &Level, presses: &[i32], margin: i32) -> Outcome {
    let mut s = Sim::default();
    let mut idx = 0;
    loop {
        let jump = idx < presses.len() && presses[idx] == s.frame;
        if jump {
            idx += 1;
        }
        match s.step(jump, lv, margin) {
            Outcome::Running => {}
            o => return o,
        }
        if s.frame > lv.frames() + 400 {
            return Outcome::Running;
        }
    }
}

// ------------------------------------------------------------------ progress and the pack sent to a badge

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct RunnerState {
    pub theme: Option<RunnerTheme>,
    pub cleared: Vec<bool>,
    pub best_pct: Vec<u8>,
    pub plays: u32,
}

impl RunnerState {
    pub fn cleared_count(&self) -> usize {
        self.cleared.iter().filter(|c| **c).count()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LevelPack {
    pub name: String,
    pub bg: String,
    pub speed: i32,
    pub length: i32,
    /// `[x, kind]` pairs, sorted by x. Compact on purpose: the badge parses it with a small buffer.
    pub obs: Vec<(i32, u8)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunnerPack {
    pub title: String,
    pub story: String,
    pub skin: String,
    pub ground: String,
    pub source: Source,
    pub cleared: Vec<bool>,
    pub best_pct: Vec<u8>,
    pub levels: Vec<LevelPack>,
}

pub fn pack(agent: &str, state: &RunnerState) -> Option<RunnerPack> {
    let theme = state.theme.as_ref()?;
    let levels = generate_all(agent, theme)
        .into_iter()
        .map(|l| LevelPack { name: l.name, bg: l.background, speed: l.speed8, length: l.length_px, obs: l.obstacles.iter().map(|o| (o.x, o.kind)).collect() })
        .collect();
    let mut cleared = state.cleared.clone();
    cleared.resize(LEVELS, false);
    let mut best = state.best_pct.clone();
    best.resize(LEVELS, 0);
    Some(RunnerPack { title: theme.title.clone(), story: theme.story.clone(), skin: theme.skin.clone(), ground: theme.ground.clone(), source: theme.source, cleared, best_pct: best, levels })
}
