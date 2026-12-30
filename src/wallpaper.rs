use anyhow::{Context, Result};
use std::path::Path;

#[derive(Clone)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// Straight (un-premultiplied) RGBA8 bytes, row-major.
    pub data: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0u8; (width as usize) * (height as usize) * 4],
        }
    }

    pub fn from_raw(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data,
        }
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        let img = image::open(path)
            .with_context(|| format!("failed to load wallpaper {}", path.display()))?
            .to_rgba8();
        Ok(Self {
            width: img.width(),
            height: img.height(),
            data: img.into_raw(),
        })
    }

    /// Generates a rich procedural iOS 27 Liquid Glass aurora mesh wallpaper
    /// designed to showcase real convex refraction and chromatic glass rims.
    pub fn generate_ios27_mesh(width: u32, height: u32) -> Self {
        let mut data = vec![0u8; (width as usize) * (height as usize) * 4];
        let wf = width.max(1) as f32;
        let hf = height.max(1) as f32;

        // Luminous drifting color blobs inspired by iOS 26/27 spatial liquid wallpapers.
        let blobs: [(f32, f32, f32, f32, f32, f32, f32); 7] = [
            // (cx, cy, rx, ry, r, g, b)
            (0.18, 0.22, 0.44, 0.46, 26.0, 96.0, 255.0),   // Electric sapphire
            (0.76, 0.16, 0.42, 0.42, 128.0, 74.0, 255.0),  // Iridescent violet
            (0.48, 0.48, 0.48, 0.36, 0.0, 198.0, 238.0),   // Luminous cyan aqua
            (0.84, 0.64, 0.44, 0.42, 244.0, 76.0, 168.0),  // Soft liquid magenta
            (0.18, 0.78, 0.46, 0.40, 20.0, 148.0, 212.0),  // Deep ocean teal
            (0.55, 0.86, 0.50, 0.38, 66.0, 56.0, 198.0),   // Velvet indigo
            (0.36, 0.32, 0.26, 0.22, 120.0, 224.0, 255.0), // Specular ice core
        ];

        for y in 0..height {
            let ny = y as f32 / hf;
            // Smooth deep zenith-to-indigo base gradient.
            let base_r = 8.0 + 14.0 * ny;
            let base_g = 12.0 + 18.0 * (1.0 - (ny - 0.42).abs()).max(0.0);
            let base_b = 34.0 + 38.0 * (1.0 - ny * 0.45);

            // Flowing liquid silk ribbon waves crossing behind the keypad area.
            let ribbon1_y = 0.46 + 0.10 * ((ny * 1.4) + 0.2).sin();
            let ribbon2_y = 0.62 - 0.08 * (ny * 2.1).cos();

            for x in 0..width {
                let nx = x as f32 / wf;
                let mut r = base_r;
                let mut g = base_g;
                let mut b = base_b;

                for &(cx, cy, rx, ry, br, bg, bb) in &blobs {
                    let dx = (nx - cx) / rx;
                    let dy = (ny - cy) / ry;
                    let d2 = dx * dx + dy * dy;
                    let w = (-d2 * 1.55).exp();
                    r += br * w * 0.56;
                    g += bg * w * 0.56;
                    b += bb * w * 0.56;
                }

                // First diagonal liquid caustic ribbon (cool cyan/white).
                let wave1 = ribbon1_y + 0.14 * (nx * 4.2 - 0.8).sin() + 0.05 * (nx * 8.5).cos();
                let dist1 = (ny - wave1).abs();
                let band1 = (-dist1 * dist1 * 72.0).exp();
                r += 70.0 * band1 * 0.45;
                g += 205.0 * band1 * 0.52;
                b += 255.0 * band1 * 0.60;

                // Second diagonal ribbon (violet/rose shimmer).
                let wave2 = ribbon2_y + 0.12 * (nx * 3.4 + 1.5).cos() - 0.05 * (nx * 7.2).sin();
                let dist2 = (ny - wave2).abs();
                let band2 = (-dist2 * dist2 * 56.0).exp();
                r += 215.0 * band2 * 0.36;
                g += 92.0 * band2 * 0.25;
                b += 245.0 * band2 * 0.46;

                // Subtle fine edge highlight fold for glass refraction contrast.
                let fold = 0.52 + 0.18 * (nx * 2.8 - ny * 1.9).sin();
                let fold_dist = (ny - fold).abs();
                let crest = (-fold_dist * fold_dist * 420.0).exp();
                r += 165.0 * crest * 0.28;
                g += 220.0 * crest * 0.32;
                b += 255.0 * crest * 0.38;

                // Soft vignette to anchor edges & corner buttons.
                let vx = nx - 0.5;
                let vy = ny - 0.5;
                let vig = (1.0 - (vx * vx + vy * vy) * 0.85).clamp(0.48, 1.0);

                // Subtle film grain dithering to prevent gradient banding.
                let hash = ((x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263))
                    .wrapping_mul(1274126177)
                    >> 24) as f32
                    / 255.0
                    - 0.5;

                // Filmic tone-map clamp to avoid blown highlights.
                let tr = tone_map(r * vig / 255.0) * 255.0 + hash * 1.6;
                let tg = tone_map(g * vig / 255.0) * 255.0 + hash * 1.6;
                let tb = tone_map(b * vig / 255.0) * 255.0 + hash * 1.6;

                let idx = ((y * width + x) * 4) as usize;
                data[idx] = tr.clamp(0.0, 255.0) as u8;
                data[idx + 1] = tg.clamp(0.0, 255.0) as u8;
                data[idx + 2] = tb.clamp(0.0, 255.0) as u8;
                data[idx + 3] = 255;
            }
        }

        Self { width, height, data }
    }

    /// Resizes using center-crop ("cover") bilinear sampling.
    pub fn resize_cover(&self, target_w: u32, target_h: u32) -> Self {
        if self.width == target_w && self.height == target_h {
            return self.clone();
        }
        let mut out = Self::new(target_w, target_h);
        let src_aspect = self.width as f32 / self.height.max(1) as f32;
        let dst_aspect = target_w as f32 / target_h.max(1) as f32;

        let (crop_w, crop_h, off_x, off_y) = if src_aspect > dst_aspect {
            let cw = self.height as f32 * dst_aspect;
            (cw, self.height as f32, (self.width as f32 - cw) * 0.5, 0.0)
        } else {
            let ch = self.width as f32 / dst_aspect;
            (self.width as f32, ch, 0.0, (self.height as f32 - ch) * 0.5)
        };

        for y in 0..target_h {
            let sy = off_y + (y as f32 + 0.5) / target_h as f32 * crop_h - 0.5;
            for x in 0..target_w {
                let sx = off_x + (x as f32 + 0.5) / target_w as f32 * crop_w - 0.5;
                let px = self.sample_bilinear(sx, sy);
                let idx = ((y * target_w + x) * 4) as usize;
                out.data[idx] = px[0];
                out.data[idx + 1] = px[1];
                out.data[idx + 2] = px[2];
                out.data[idx + 3] = 255;
            }
        }
        out
    }

    #[inline]
    pub fn sample_bilinear(&self, x: f32, y: f32) -> [u8; 4] {
        let w = self.width.max(1) as i32;
        let h = self.height.max(1) as i32;
        let fx = x.clamp(0.0, (w - 1) as f32);
        let fy = y.clamp(0.0, (h - 1) as f32);
        let x0 = fx.floor() as i32;
        let y0 = fy.floor() as i32;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let i00 = ((y0 * w + x0) * 4) as usize;
        let i10 = ((y0 * w + x1) * 4) as usize;
        let i01 = ((y1 * w + x0) * 4) as usize;
        let i11 = ((y1 * w + x1) * 4) as usize;

        let mut out = [255u8; 4];
        for c in 0..3 {
            let v00 = self.data[i00 + c] as f32;
            let v10 = self.data[i10 + c] as f32;
            let v01 = self.data[i01 + c] as f32;
            let v11 = self.data[i11 + c] as f32;
            let top = v00 + (v10 - v00) * tx;
            let bot = v01 + (v11 - v01) * tx;
            out[c] = (top + (bot - top) * ty).clamp(0.0, 255.0) as u8;
        }
        out
    }

    /// Downsampled fast 3-pass separable box blur approximating a true Gaussian blur.
    pub fn blurred(&self, radius: u32) -> Self {
        if radius == 0 || self.width < 4 || self.height < 4 {
            return self.clone();
        }
        let scale = if radius >= 18 {
            4
        } else if radius >= 8 {
            2
        } else {
            1
        };
        let dw = (self.width / scale).max(2);
        let dh = (self.height / scale).max(2);
        let mut small = self.resize_cover(dw, dh);
        let r = ((radius as f32) / scale as f32).round().max(1.0) as usize;
        let mut tmp = vec![0u8; small.data.len()];

        for _ in 0..3 {
            box_blur_h(&small.data, &mut tmp, dw as usize, dh as usize, r);
            box_blur_v(&tmp, &mut small.data, dw as usize, dh as usize, r);
        }

        if scale == 1 {
            small
        } else {
            small.resize_cover(self.width, self.height)
        }
    }

    /// Applies mild Apple-style vibrancy saturation lift and subtle darkening scrim.
    pub fn apply_scrim_and_vibrancy(&self, dim: f32, saturation: f32) -> Self {
        let mut out = self.clone();
        let dim_mul = (1.0 - dim).clamp(0.15, 1.0);
        for px in out.data.chunks_exact_mut(4) {
            let r = px[0] as f32;
            let g = px[1] as f32;
            let b = px[2] as f32;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let sr = luma + (r - luma) * saturation;
            let sg = luma + (g - luma) * saturation;
            let sb = luma + (b - luma) * saturation;
            px[0] = (sr * dim_mul).clamp(0.0, 255.0) as u8;
            px[1] = (sg * dim_mul).clamp(0.0, 255.0) as u8;
            px[2] = (sb * dim_mul).clamp(0.0, 255.0) as u8;
            px[3] = 255;
        }
        out
    }
}

#[inline]
fn tone_map(x: f32) -> f32 {
    let c = x.max(0.0);
    // Soft ACES-like shoulder rolloff so overlapping aurora ribbons stay silky.
    (c / (1.0 + c * 0.42)).clamp(0.0, 1.0)
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let denom = (r * 2 + 1) as f32;
    for y in 0..h {
        let row = y * w * 4;
        let mut sr = 0u32;
        let mut sg = 0u32;
        let mut sb = 0u32;

        // Seed window with clamped left edge.
        for dx in -(r as isize)..=(r as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            let i = row + sx * 4;
            sr += src[i] as u32;
            sg += src[i + 1] as u32;
            sb += src[i + 2] as u32;
        }

        for x in 0..w {
            let oi = row + x * 4;
            dst[oi] = (sr as f32 / denom) as u8;
            dst[oi + 1] = (sg as f32 / denom) as u8;
            dst[oi + 2] = (sb as f32 / denom) as u8;
            dst[oi + 3] = 255;

            let rem_x = (x as isize - r as isize).max(0) as usize;
            let add_x = (x + r + 1).min(w - 1);
            let ri = row + rem_x * 4;
            let ai = row + add_x * 4;
            sr = sr + src[ai] as u32 - src[ri] as u32;
            sg = sg + src[ai + 1] as u32 - src[ri + 1] as u32;
            sb = sb + src[ai + 2] as u32 - src[ri + 2] as u32;
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let denom = (r * 2 + 1) as f32;
    for x in 0..w {
        let mut sr = 0u32;
        let mut sg = 0u32;
        let mut sb = 0u32;

        for dy in -(r as isize)..=(r as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            let i = (sy * w + x) * 4;
            sr += src[i] as u32;
            sg += src[i + 1] as u32;
            sb += src[i + 2] as u32;
        }

        for y in 0..h {
            let oi = (y * w + x) * 4;
            dst[oi] = (sr as f32 / denom) as u8;
            dst[oi + 1] = (sg as f32 / denom) as u8;
            dst[oi + 2] = (sb as f32 / denom) as u8;
            dst[oi + 3] = 255;

            let rem_y = (y as isize - r as isize).max(0) as usize;
            let add_y = (y + r + 1).min(h - 1);
            let ri = (rem_y * w + x) * 4;
            let ai = (add_y * w + x) * 4;
            sr = sr + src[ai] as u32 - src[ri] as u32;
            sg = sg + src[ai + 1] as u32 - src[ri + 1] as u32;
            sb = sb + src[ai + 2] as u32 - src[ri + 2] as u32;
        }
    }
}

pub struct PreparedBackground {
    /// Gently blurred rich background for Clock view & glass refraction source.
    pub clock_bg: RgbaImage,
    /// Moderately blurred vibrant image sampled *through* Liquid Glass buttons.
    pub glass_src: RgbaImage,
    /// Full frosted & subtly dimmed background for the PIN passcode screen.
    pub pin_bg: RgbaImage,
}

impl PreparedBackground {
    pub fn build(
        source: &RgbaImage,
        target_w: u32,
        target_h: u32,
        pin_blur: u32,
        clock_blur: u32,
        dim: f32,
    ) -> Self {
        let base = source.resize_cover(target_w, target_h);
        let clock_bg = base
            .blurred(clock_blur)
            .apply_scrim_and_vibrancy(dim * 0.45, 1.12);
        // Refraction source keeps more detail and saturation so glass buttons visibly bend light.
        let glass_src = base
            .blurred((pin_blur / 3).max(4))
            .apply_scrim_and_vibrancy(dim * 0.55, 1.32);
        let pin_bg = base
            .blurred(pin_blur)
            .apply_scrim_and_vibrancy(dim, 1.24);
        Self {
            clock_bg,
            glass_src,
            pin_bg,
        }
    }
}
