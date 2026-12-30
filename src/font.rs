use fontdb::{Database, Family, Query, Source, Style, Weight};
use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

pub struct FontPack {
    pub light: Font,
    pub regular: Font,
    pub medium: Font,
    pub bold: Font,
    cache: HashMap<(u8, char, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl FontPack {
    pub fn load(custom_family: Option<&str>, custom_path: Option<&Path>) -> anyhow::Result<Self> {
        if let Some(path) = custom_path {
            let bytes = fs::read(path)?;
            let f = Font::from_bytes(bytes.as_slice(), FontSettings::default())
                .map_err(|e| anyhow::anyhow!("failed to parse font {}: {e}", path.display()))?;
            return Ok(Self {
                light: f.clone(),
                regular: f.clone(),
                medium: f.clone(),
                bold: f,
                cache: HashMap::new(),
            });
        }

        let mut db = Database::new();
        db.load_system_fonts();

        let preferred: Vec<&str> = match custom_family {
            Some(f) if !f.trim().is_empty() => vec![
                f,
                "SF Pro Display",
                "SF Pro Text",
                "Inter",
                "Helvetica Neue",
                "Noto Sans",
                "Liberation Sans",
                "DejaVu Sans",
                "FreeSans",
            ],
            _ => vec![
                "SF Pro Display",
                "SF Pro Text",
                "Inter",
                "Helvetica Neue",
                "Noto Sans",
                "Liberation Sans",
                "DejaVu Sans",
                "FreeSans",
            ],
        };

        let regular = load_best(&db, &preferred, Weight::NORMAL)
            .ok_or_else(|| anyhow::anyhow!("no suitable sans-serif system font found"))?;
        let light = load_best(&db, &preferred, Weight::LIGHT).unwrap_or_else(|| regular.clone());
        let medium = load_best(&db, &preferred, Weight::MEDIUM)
            .or_else(|| load_best(&db, &preferred, Weight::SEMIBOLD))
            .unwrap_or_else(|| regular.clone());
        let bold = load_best(&db, &preferred, Weight::BOLD)
            .or_else(|| load_best(&db, &preferred, Weight::SEMIBOLD))
            .unwrap_or_else(|| medium.clone());

        Ok(Self {
            light,
            regular,
            medium,
            bold,
            cache: HashMap::new(),
        })
    }

    pub fn font_by_slot(&self, slot: u8) -> &Font {
        match slot {
            0 => &self.light,
            1 => &self.regular,
            2 => &self.medium,
            _ => &self.bold,
        }
    }

    pub fn measure_width(&self, slot: u8, text: &str, px: f32, tracking: f32) -> f32 {
        let font = self.font_by_slot(slot);
        let chars: Vec<char> = text.chars().collect();
        let mut width = 0.0f32;
        for (i, &ch) in chars.iter().enumerate() {
            let m = font.metrics(ch, px);
            width += m.advance_width;
            if i + 1 < chars.len() {
                width += tracking;
            }
        }
        width
    }

    pub fn rasterize(&mut self, slot: u8, ch: char, px: f32) -> &(fontdue::Metrics, Vec<u8>) {
        let key_px = (px * 2.0).round() as u32;
        let key = (slot, ch, key_px);
        if !self.cache.contains_key(&key) {
            let font = match slot {
                0 => &self.light,
                1 => &self.regular,
                2 => &self.medium,
                _ => &self.bold,
            };
            let res = font.rasterize(ch, px);
            self.cache.insert(key, res);
        }
        self.cache.get(&key).expect("just inserted")
    }

    /// Draws anti-aliased text centered horizontally around `cx`, vertically centered at `cy`
    /// using the font's cap-height-approximated optical center.
    pub fn draw_text_centered(
        &mut self,
        buf: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        slot: u8,
        text: &str,
        cx: f32,
        cy: f32,
        px: f32,
        tracking: f32,
        color: [u8; 4],
    ) {
        let total_w = self.measure_width(slot, text, px, tracking);
        let cap_h = {
            let m = self.font_by_slot(slot).metrics('H', px);
            if m.height > 0 {
                m.height as f32
            } else {
                px * 0.72
            }
        };
        let baseline_y = cy + cap_h * 0.5;
        let start_x = cx - total_w * 0.5;
        self.draw_text_baseline(buf, buf_w, buf_h, slot, text, start_x, baseline_y, px, tracking, color);
    }

    /// Draws text centered with a vertical gradient (signature iOS 27 glass clock look).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_centered_gradient(
        &mut self,
        buf: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        slot: u8,
        text: &str,
        cx: f32,
        cy: f32,
        px: f32,
        tracking: f32,
        top_color: [u8; 4],
        bot_color: [u8; 4],
    ) {
        let total_w = self.measure_width(slot, text, px, tracking);
        let cap_h = {
            let m = self.font_by_slot(slot).metrics('8', px);
            if m.height > 0 {
                m.height as f32
            } else {
                px * 0.72
            }
        };
        let top_y = cy - cap_h * 0.5;
        let baseline_y = cy + cap_h * 0.5;
        let mut pen_x = cx - total_w * 0.5;

        let chars: Vec<char> = text.chars().collect();
        for (idx, &ch) in chars.iter().enumerate() {
            let (metrics, bitmap) = self.rasterize(slot, ch, px);
            let gx = (pen_x + metrics.xmin as f32).round() as i32;
            let gy = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;

            for row in 0..metrics.height {
                let dy = gy + row as i32;
                if dy < 0 || dy >= buf_h as i32 {
                    continue;
                }
                let t = ((dy as f32 - top_y) / cap_h.max(1.0)).clamp(0.0, 1.0);
                let cr = lerp(top_color[0] as f32, bot_color[0] as f32, t);
                let cg = lerp(top_color[1] as f32, bot_color[1] as f32, t);
                let cb = lerp(top_color[2] as f32, bot_color[2] as f32, t);
                let ca = lerp(top_color[3] as f32, bot_color[3] as f32, t) / 255.0;

                for col in 0..metrics.width {
                    let dx = gx + col as i32;
                    if dx < 0 || dx >= buf_w as i32 {
                        continue;
                    }
                    let cov = bitmap[row * metrics.width + col] as f32 / 255.0;
                    let a = cov * ca;
                    if a <= 0.002 {
                        continue;
                    }
                    blend_pixel(buf, ((dy as u32 * buf_w + dx as u32) * 4) as usize, cr, cg, cb, a);
                }
            }

            pen_x += metrics.advance_width;
            if idx + 1 < chars.len() {
                pen_x += tracking;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_baseline(
        &mut self,
        buf: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        slot: u8,
        text: &str,
        mut pen_x: f32,
        baseline_y: f32,
        px: f32,
        tracking: f32,
        color: [u8; 4],
    ) {
        let ca = color[3] as f32 / 255.0;
        let chars: Vec<char> = text.chars().collect();
        for (idx, &ch) in chars.iter().enumerate() {
            let (metrics, bitmap) = self.rasterize(slot, ch, px);
            let gx = (pen_x + metrics.xmin as f32).round() as i32;
            let gy = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;

            for row in 0..metrics.height {
                let dy = gy + row as i32;
                if dy < 0 || dy >= buf_h as i32 {
                    continue;
                }
                for col in 0..metrics.width {
                    let dx = gx + col as i32;
                    if dx < 0 || dx >= buf_w as i32 {
                        continue;
                    }
                    let cov = bitmap[row * metrics.width + col] as f32 / 255.0;
                    let a = cov * ca;
                    if a <= 0.002 {
                        continue;
                    }
                    blend_pixel(
                        buf,
                        ((dy as u32 * buf_w + dx as u32) * 4) as usize,
                        color[0] as f32,
                        color[1] as f32,
                        color[2] as f32,
                        a,
                    );
                }
            }

            pen_x += metrics.advance_width;
            if idx + 1 < chars.len() {
                pen_x += tracking;
            }
        }
    }
}

fn load_best(db: &Database, preferred: &[&str], weight: Weight) -> Option<Font> {
    for &fam in preferred {
        let query = Query {
            families: &[Family::Name(fam)],
            weight,
            style: Style::Normal,
            ..Query::default()
        };
        if let Some(id) = db.query(&query) {
            if let Some(font) = load_face(db, id) {
                return Some(font);
            }
        }
    }
    let fallback = Query {
        families: &[Family::SansSerif],
        weight,
        style: Style::Normal,
        ..Query::default()
    };
    db.query(&fallback).and_then(|id| load_face(db, id))
}

fn load_face(db: &Database, id: fontdb::ID) -> Option<Font> {
    let face = db.face(id)?;
    let idx = face.index;
    let bytes = match &face.source {
        Source::Binary(data) => data.as_ref().as_ref().to_vec(),
        Source::File(path) => fs::read(path).ok()?,
        Source::SharedFile(path, _) => fs::read(path).ok()?,
    };
    Font::from_bytes(
        bytes.as_slice(),
        FontSettings {
            collection_index: idx,
            scale: 96.0,
            ..FontSettings::default()
        },
    )
    .ok()
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn blend_pixel(buf: &mut [u8], idx: usize, sr: f32, sg: f32, sb: f32, sa: f32) {
    let inv = 1.0 - sa;
    buf[idx] = (sr * sa + buf[idx] as f32 * inv).clamp(0.0, 255.0) as u8;
    buf[idx + 1] = (sg * sa + buf[idx + 1] as f32 * inv).clamp(0.0, 255.0) as u8;
    buf[idx + 2] = (sb * sa + buf[idx + 2] as f32 * inv).clamp(0.0, 255.0) as u8;
    buf[idx + 3] = 255;
}
