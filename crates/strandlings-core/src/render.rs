//! Layered sprite composition (1-bit for the OLED, tinted for color surfaces), QR codes and the
//! shareable collectible card. Art comes from `assets/sprites.json`, the same file the simulator
//! and the firmware tools consume. No third-party logos are drawn anywhere.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::content::Content;
use crate::model::{Slot, Species, Strandling};
use crate::passport::PublicProfile;
use crate::util::h64;

const SPRITES_JSON: &str = include_str!("../../../assets/sprites.json");
pub const SPRITE: usize = 32;
pub const OLED_W: usize = 128;
pub const OLED_H: usize = 64;

#[derive(Deserialize)]
struct SpeciesAsset {
    anchors: BTreeMap<String, [i32; 2]>,
}

#[derive(Deserialize)]
struct Assets {
    frames: BTreeMap<String, [i32; 2]>,
    species: BTreeMap<String, SpeciesAsset>,
    sprites: BTreeMap<String, Vec<String>>,
}

fn assets() -> &'static Assets {
    static A: OnceLock<Assets> = OnceLock::new();
    A.get_or_init(|| serde_json::from_str(SPRITES_JSON).expect("assets/sprites.json is valid"))
}

pub fn sprite(id: &str) -> Option<&'static Vec<String>> {
    assets().sprites.get(id)
}

/// One drawable layer: sprite id, offset, and how a color renderer should tint it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub sprite: String,
    pub dx: i32,
    pub dy: i32,
    /// `body`, `face`, `fx` or an item id (tint comes from the catalog).
    pub tint: String,
}

/// Z-order: back, body, torso, neck, chest, face expression, ears, head, props/fx.
/// Every layer is shifted by the frame offset so accessories follow the body motion.
pub fn compose(content: &Content, species: Species, outfit: &BTreeMap<Slot, String>, frame: usize, expression: &str, prop: Option<&str>, fx: Option<&str>) -> Vec<Layer> {
    let a = assets();
    let sp = species.as_str();
    let fkey = if frame % 2 == 0 { "a" } else { "b" };
    let [fx_off, fy_off] = a.frames.get(fkey).copied().unwrap_or([0, 0]);
    let anchors = &a.species[sp].anchors;
    let mut layers = vec![];
    let item_layer = |slot: Slot, layers: &mut Vec<Layer>| {
        if let Some(id) = outfit.get(&slot) {
            if content.items.contains_key(id) {
                let [ax, ay] = anchors.get(slot.as_str()).copied().unwrap_or([0, 0]);
                layers.push(Layer { sprite: format!("item/{id}"), dx: fx_off + ax, dy: fy_off + ay, tint: id.clone() });
            }
        }
    };
    item_layer(Slot::Back, &mut layers);
    layers.push(Layer { sprite: format!("body/{sp}/{fkey}"), dx: fx_off, dy: fy_off, tint: "body".into() });
    for slot in [Slot::Torso, Slot::Neck, Slot::Chest] {
        item_layer(slot, &mut layers);
    }
    layers.push(Layer { sprite: format!("face/{sp}/{expression}"), dx: fx_off, dy: fy_off, tint: "face".into() });
    for slot in [Slot::Face, Slot::Ears] {
        item_layer(slot, &mut layers);
    }
    if let Some(p) = prop {
        let [ax, ay] = anchors.get("head").copied().unwrap_or([0, 0]);
        layers.push(Layer { sprite: format!("item/{p}"), dx: fx_off + ax, dy: fy_off + ay, tint: "body".into() });
    } else {
        item_layer(Slot::Head, &mut layers);
    }
    if let Some(f) = fx {
        layers.push(Layer { sprite: format!("fx/{f}"), dx: 24 + fx_off, dy: 2 + fy_off, tint: "fx".into() });
    }
    layers
}

/// SSD1306 page-format frame buffer (128x64 => 1024 bytes). '1' sets a pixel, '0' clears it,
/// '.' leaves what is below. Used for golden-frame tests shared with the firmware.
pub fn mono_frame(layers: &[Layer], x: i32, y: i32) -> Vec<u8> {
    let mut buf = vec![0u8; OLED_W * OLED_H / 8];
    for l in layers {
        let Some(rows) = sprite(&l.sprite) else { continue };
        for (j, row) in rows.iter().enumerate() {
            for (i, c) in row.bytes().enumerate() {
                let (px, py) = (x + l.dx + i as i32, y + l.dy + j as i32);
                if c == b'.' || px < 0 || py < 0 || px >= OLED_W as i32 || py >= OLED_H as i32 {
                    continue;
                }
                let idx = (py as usize / 8) * OLED_W + px as usize;
                let bit = 1u8 << (py as usize % 8);
                if c == b'1' { buf[idx] |= bit } else { buf[idx] &= !bit }
            }
        }
    }
    buf
}

// ---------------------------------------------------------------- raster canvas

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
    pub fn hex(s: &str) -> Rgb {
        let s = s.trim_start_matches('#');
        let v = u32::from_str_radix(s, 16).unwrap_or(0xffffff);
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    fn dim(self, pct: u32) -> Rgb {
        Rgb((self.0 as u32 * pct / 100) as u8, (self.1 as u32 * pct / 100) as u8, (self.2 as u32 * pct / 100) as u8)
    }
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize, bg: Rgb) -> Self {
        let mut px = vec![255u8; w * h * 4];
        for p in px.chunks_exact_mut(4) {
            p[0] = bg.0;
            p[1] = bg.1;
            p[2] = bg.2;
        }
        Self { w, h, px }
    }
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for j in y.max(0)..(y + h).min(self.h as i32) {
            for i in x.max(0)..(x + w).min(self.w as i32) {
                let o = (j as usize * self.w + i as usize) * 4;
                self.px[o..o + 3].copy_from_slice(&[c.0, c.1, c.2]);
            }
        }
    }
    pub fn into_png(self) -> Vec<u8> {
        let mut out = vec![];
        {
            let mut enc = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().expect("png header");
            wr.write_image_data(&self.px).expect("png data");
        }
        out
    }
    fn draw_layers(&mut self, content: &Content, layers: &[Layer], x: i32, y: i32, scale: i32, body: Rgb) {
        for l in layers {
            let Some(rows) = sprite(&l.sprite) else { continue };
            let tint = match l.tint.as_str() {
                "body" => body,
                "face" => Rgb(245, 245, 245),
                "fx" => Rgb(255, 214, 90),
                id => content.items.get(id).map(|d| Rgb::hex(&d.tint)).unwrap_or(Rgb(255, 255, 255)),
            };
            for (j, row) in rows.iter().enumerate() {
                for (i, c) in row.bytes().enumerate() {
                    let color = match c {
                        b'1' => tint,
                        b'0' => tint.dim(22),
                        _ => continue,
                    };
                    self.rect(x + (l.dx + i as i32) * scale, y + (l.dy + j as i32) * scale, scale, scale, color);
                }
            }
        }
    }
    fn text(&mut self, s: &str, x: i32, y: i32, scale: i32, c: Rgb) {
        let mut cx = x;
        for ch in s.chars() {
            for (j, row) in glyph(ch.to_ascii_uppercase()).iter().enumerate() {
                for (i, b) in row.bytes().enumerate() {
                    if b == b'1' {
                        self.rect(cx + i as i32 * scale, y + j as i32 * scale, scale, scale, c);
                    }
                }
            }
            cx += 6 * scale;
        }
    }
}

pub fn text_width(s: &str, scale: i32) -> i32 {
    (s.chars().count() as i32 * 6 - 1).max(0) * scale
}

fn fit_scale(s: &str, max_scale: i32, max_w: i32) -> i32 {
    (1..=max_scale).rev().find(|sc| text_width(s, *sc) <= max_w).unwrap_or(1)
}

/// Stable body color per creature so each Strandling looks distinct on color surfaces.
pub fn body_tint(species: Species, serial: &str) -> Rgb {
    const PALETTES: [[&str; 4]; 4] = [
        ["#5eea8a", "#3dd6c6", "#a3e635", "#34d399"],      // frog
        ["#c4b5fd", "#f9a8d4", "#fca5a5", "#93c5fd"],      // cat
        ["#e5e7eb", "#bfdbfe", "#ddd6fe", "#a5f3fc"],      // ghost
        ["#fdba74", "#fb923c", "#fcd34d", "#f87171"],      // fox
    ];
    let sp = match species {
        Species::Frog => 0,
        Species::Cat => 1,
        Species::Ghost => 2,
        Species::Fox => 3,
    };
    Rgb::hex(PALETTES[sp][(h64(&["tint", serial]) % 4) as usize])
}

pub fn render_creature_png(content: &Content, s: &Strandling, frame: usize, expression: &str, scale: usize) -> Vec<u8> {
    let layers = compose(content, s.species, &s.equipped, frame, expression, None, None);
    let mut c = Canvas::new(SPRITE * scale, SPRITE * scale, Rgb(11, 15, 20));
    c.draw_layers(content, &layers, 0, 0, scale as i32, body_tint(s.species, &s.serial_number));
    c.into_png()
}

// ---------------------------------------------------------------- QR

pub fn qr_matrix(data: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let w = code.width();
    Some((w, code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect()))
}

pub fn qr_svg(data: &str) -> Option<String> {
    let (w, m) = qr_matrix(data)?;
    let q = 4;
    let size = w + 2 * q;
    let mut s = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\"><rect width=\"{size}\" height=\"{size}\" fill=\"#fff\"/>");
    for y in 0..w {
        for x in 0..w {
            if m[y * w + x] {
                s.push_str(&format!("<rect x=\"{}\" y=\"{}\" width=\"1\" height=\"1\"/>", x + q, y + q));
            }
        }
    }
    s.push_str("</svg>");
    Some(s)
}

pub fn qr_png(data: &str, module_px: usize) -> Option<Vec<u8>> {
    let (w, m) = qr_matrix(data)?;
    let q = 4;
    let size = (w + 2 * q) * module_px;
    let mut c = Canvas::new(size, size, Rgb(255, 255, 255));
    for y in 0..w {
        for x in 0..w {
            if m[y * w + x] {
                c.rect(((x + q) * module_px) as i32, ((y + q) * module_px) as i32, module_px as i32, module_px as i32, Rgb(0, 0, 0));
            }
        }
    }
    Some(c.into_png())
}

// ---------------------------------------------------------------- collectible card

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardFormat {
    Square,
    Story,
}

impl CardFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "square" => Some(Self::Square),
            "story" => Some(Self::Story),
            _ => None,
        }
    }
    pub fn size(self) -> (usize, usize) {
        match self {
            Self::Square => (1080, 1080),
            Self::Story => (1080, 1920),
        }
    }
}

/// Renders the shareable card from the *public* profile only, so it can never leak private data.
pub fn render_card(content: &Content, p: &PublicProfile, format: CardFormat) -> Vec<u8> {
    let (w, h) = format.size();
    let outfit: BTreeMap<Slot, String> = p.outfit.iter().map(|i| (i.slot, i.item_id.clone())).collect();
    let accent = Rgb::hex("#7c5cff");
    let ink = Rgb(245, 247, 250);
    let muted = Rgb(150, 160, 175);
    let mut c = Canvas::new(w, h, Rgb(11, 15, 20));
    let m = 36;
    c.rect(m, m, w as i32 - 2 * m, 8, accent);
    c.rect(m, h as i32 - m - 8, w as i32 - 2 * m, 8, accent);
    c.rect(m, m, 8, h as i32 - 2 * m, accent);
    c.rect(w as i32 - m - 8, m, 8, h as i32 - 2 * m, accent);
    let inner = w as i32 - 2 * (m + 40);
    let cx = |s: &str, sc: i32| (w as i32 - text_width(s, sc)) / 2;

    let mut y = m + 40;
    let title = "STRANDLINGS";
    let sc = fit_scale(title, 9, inner);
    c.text(title, cx(title, sc), y, sc, ink);
    y += 7 * sc + 14;
    let edition = format!("GENESIS EDITION {}", p.edition.trim_start_matches("genesis-"));
    let sc = fit_scale(&edition, 5, inner);
    c.text(&edition, cx(&edition, sc), y, sc, accent);
    y += 7 * sc + 24;

    let (panel_h, spr) = match format {
        CardFormat::Square => (400, 12),
        CardFormat::Story => (700, 18),
    };
    let species = p.species;
    let layers = compose(content, species, &outfit, 0, if p.personality == "sarcastic" { "wink" } else { "happy" }, None, None);
    c.rect(m + 40, y, inner, panel_h, Rgb(20, 27, 36));
    let sx = (w as i32 - 32 * spr) / 2;
    let sy = y + (panel_h - 32 * spr) / 2;
    c.draw_layers(content, &layers, sx, sy, spr, body_tint(species, &p.serial_number));
    y += panel_h + 28;

    let name = p.name.to_uppercase();
    let sc = fit_scale(&name, 11, inner);
    c.text(&name, cx(&name, sc), y, sc, ink);
    y += 7 * sc + 16;
    let line = format!("{} {}", p.personality, species.as_str()).to_uppercase();
    let sc = fit_scale(&line, 5, inner);
    c.text(&line, cx(&line, sc), y, sc, muted);
    y += 7 * sc + 20;
    let sc = fit_scale(&p.serial_number, 8, inner);
    c.text(&p.serial_number, cx(&p.serial_number, sc), y, sc, accent);
    y += 7 * sc + 28;

    let dress: Vec<String> = p.outfit.iter().map(|i| i.name.to_uppercase()).collect();
    let max_dress = if format == CardFormat::Story { 6 } else { 3 };
    for d in dress.iter().take(max_dress) {
        let sc = fit_scale(d, 3, inner);
        c.text(d, cx(d, sc), y, sc, ink);
        y += 7 * sc + 8;
    }
    y += 12;
    let max_ach = if format == CardFormat::Story { 5 } else { 1 };
    for a in p.achievements.iter().rev().take(max_ach) {
        let t = format!("* {}", a.name.to_uppercase());
        let sc = fit_scale(&t, 3, inner);
        c.text(&t, cx(&t, sc), y, sc, Rgb::hex("#ffd23f"));
        y += 7 * sc + 8;
    }
    let footer = "STRANDLINGS | RE:INVENT 2026";
    let sc = fit_scale(footer, 3, inner);
    c.text(footer, cx(footer, sc), h as i32 - m - 8 - 18 - 7 * sc, sc, muted);
    c.into_png()
}

// ---------------------------------------------------------------- 5x7 pixel font

fn glyph(ch: char) -> [&'static str; 7] {
    match ch {
        'A' => ["01110", "10001", "10001", "11111", "10001", "10001", "10001"],
        'B' => ["11110", "10001", "10001", "11110", "10001", "10001", "11110"],
        'C' => ["01110", "10001", "10000", "10000", "10000", "10001", "01110"],
        'D' => ["11110", "10001", "10001", "10001", "10001", "10001", "11110"],
        'E' => ["11111", "10000", "10000", "11110", "10000", "10000", "11111"],
        'F' => ["11111", "10000", "10000", "11110", "10000", "10000", "10000"],
        'G' => ["01110", "10001", "10000", "10111", "10001", "10001", "01111"],
        'H' => ["10001", "10001", "10001", "11111", "10001", "10001", "10001"],
        'I' => ["01110", "00100", "00100", "00100", "00100", "00100", "01110"],
        'J' => ["00111", "00010", "00010", "00010", "00010", "10010", "01100"],
        'K' => ["10001", "10010", "10100", "11000", "10100", "10010", "10001"],
        'L' => ["10000", "10000", "10000", "10000", "10000", "10000", "11111"],
        'M' => ["10001", "11011", "10101", "10101", "10001", "10001", "10001"],
        'N' => ["10001", "11001", "10101", "10011", "10001", "10001", "10001"],
        'O' => ["01110", "10001", "10001", "10001", "10001", "10001", "01110"],
        'P' => ["11110", "10001", "10001", "11110", "10000", "10000", "10000"],
        'Q' => ["01110", "10001", "10001", "10001", "10101", "10010", "01101"],
        'R' => ["11110", "10001", "10001", "11110", "10100", "10010", "10001"],
        'S' => ["01111", "10000", "10000", "01110", "00001", "00001", "11110"],
        'T' => ["11111", "00100", "00100", "00100", "00100", "00100", "00100"],
        'U' => ["10001", "10001", "10001", "10001", "10001", "10001", "01110"],
        'V' => ["10001", "10001", "10001", "10001", "10001", "01010", "00100"],
        'W' => ["10001", "10001", "10001", "10101", "10101", "10101", "01010"],
        'X' => ["10001", "10001", "01010", "00100", "01010", "10001", "10001"],
        'Y' => ["10001", "10001", "01010", "00100", "00100", "00100", "00100"],
        'Z' => ["11111", "00001", "00010", "00100", "01000", "10000", "11111"],
        '0' => ["01110", "10001", "10011", "10101", "11001", "10001", "01110"],
        '1' => ["00100", "01100", "00100", "00100", "00100", "00100", "01110"],
        '2' => ["01110", "10001", "00001", "00010", "00100", "01000", "11111"],
        '3' => ["11110", "00001", "00001", "01110", "00001", "00001", "11110"],
        '4' => ["00010", "00110", "01010", "10010", "11111", "00010", "00010"],
        '5' => ["11111", "10000", "11110", "00001", "00001", "10001", "01110"],
        '6' => ["00110", "01000", "10000", "11110", "10001", "10001", "01110"],
        '7' => ["11111", "00001", "00010", "00100", "01000", "01000", "01000"],
        '8' => ["01110", "10001", "10001", "01110", "10001", "10001", "01110"],
        '9' => ["01110", "10001", "10001", "01111", "00001", "00010", "01100"],
        '-' => ["00000", "00000", "00000", "11111", "00000", "00000", "00000"],
        '.' => ["00000", "00000", "00000", "00000", "00000", "01100", "01100"],
        ':' => ["00000", "01100", "01100", "00000", "01100", "01100", "00000"],
        ',' => ["00000", "00000", "00000", "00000", "01100", "00100", "01000"],
        '!' => ["00100", "00100", "00100", "00100", "00100", "00000", "00100"],
        '\'' => ["00100", "00100", "01000", "00000", "00000", "00000", "00000"],
        '/' => ["00001", "00010", "00010", "00100", "01000", "01000", "10000"],
        '*' => ["00000", "10101", "01110", "11111", "01110", "10101", "00000"],
        '_' => ["00000", "00000", "00000", "00000", "00000", "00000", "11111"],
        '|' => ["00100", "00100", "00100", "00100", "00100", "00100", "00100"],
        '?' => ["01110", "10001", "00001", "00010", "00100", "00000", "00100"],
        '+' => ["00000", "00100", "00100", "11111", "00100", "00100", "00000"],
        _ => ["00000"; 7],
    }
}
