use crate::config::{ButtonAction, ButtonStyle, Config, GlassStyle};
use crate::font::FontPack;
use crate::state::{AuthPhase, HitTarget, LockState};
use crate::wallpaper::{PreparedBackground, RgbaImage};
use chrono::Local;
use std::path::Path;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Stroke, Transform,
};

const KEYPAD_LETTERS: [&str; 10] = [
    "", "", "ABC", "DEF", "GHI", "JKL", "MNO", "PQRS", "TUV", "WXYZ",
];

#[derive(Debug, Clone, Copy)]
pub struct CircleHit {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
    pub target: HitTarget,
}

#[derive(Debug, Clone, Copy)]
pub struct RectHit {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub target: HitTarget,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub date_cy: f32,
    pub time_cy: f32,
    pub lock_cy: f32,
    pub prompt_cy: f32,
    pub dots_cy: f32,
    pub keypad_center_x: f32,
    pub keypad_buttons: Vec<CircleHit>,
    pub bottom_left: Option<RectHit>,
    pub bottom_right: Option<RectHit>,
    pub corner_left: Option<CircleHit>,
    pub corner_right: Option<CircleHit>,
    pub clock_view_date_cy: f32,
    pub clock_view_time_cy: f32,
    pub clock_prompt_rect: RectHit,
}

impl Layout {
    pub fn compute(width: u32, height: u32, cfg: &Config) -> Self {
        let wf = width as f32;
        let hf = height as f32;
        let base_ref = (hf / 1080.0).min(wf / 760.0).clamp(0.45, 2.4);
        let s = base_ref * cfg.appearance.scale;
        let cx = wf * 0.5;

        let show_clock = cfg.appearance.show_clock_on_pin;

        let btn_radius = 42.0 * s;
        let col_step = 114.0 * s;
        let row_step = 102.0 * s;

        // Calculate total vertical block height so layout stays optically balanced on any monitor.
        let keypad_h = row_step * 3.0 + btn_radius * 2.0;
        let header_h = if show_clock { 270.0 * s } else { 155.0 * s };
        let bottom_row_h = if cfg.bottom_buttons.enabled
            && (cfg.bottom_buttons.left.enabled || cfg.bottom_buttons.right.enabled)
        {
            28.0 * s
        } else {
            0.0
        };
        let total_h = header_h + keypad_h + bottom_row_h;
        let top_y = ((hf - total_h) * 0.46).max(36.0 * s);

        let (date_cy, time_cy, lock_cy, prompt_cy, dots_cy, row0_cy) = if show_clock {
            let date_cy = top_y + 18.0 * s;
            let time_cy = date_cy + 58.0 * s;
            let lock_cy = time_cy + 74.0 * s;
            let prompt_cy = lock_cy + 40.0 * s;
            let dots_cy = prompt_cy + 36.0 * s;
            let row0_cy = dots_cy + 86.0 * s;
            (date_cy, time_cy, lock_cy, prompt_cy, dots_cy, row0_cy)
        } else {
            let lock_cy = top_y + 28.0 * s;
            let prompt_cy = lock_cy + 44.0 * s;
            let dots_cy = prompt_cy + 38.0 * s;
            let row0_cy = dots_cy + 92.0 * s;
            (0.0, 0.0, lock_cy, prompt_cy, dots_cy, row0_cy)
        };

        let mut keypad_buttons = Vec::with_capacity(10);
        let grid: [(u8, i32, i32); 10] = [
            (1, -1, 0),
            (2, 0, 0),
            (3, 1, 0),
            (4, -1, 1),
            (5, 0, 1),
            (6, 1, 1),
            (7, -1, 2),
            (8, 0, 2),
            (9, 1, 2),
            (0, 0, 3),
        ];
        for (digit, col, row) in grid {
            keypad_buttons.push(CircleHit {
                cx: cx + col as f32 * col_step,
                cy: row0_cy + row as f32 * row_step,
                r: btn_radius,
                target: HitTarget::Digit(digit),
            });
        }

        // Optional bottom buttons flanking the '0' key (classic iOS passcode bottom row).
        let bottom_cy = row0_cy + 3.0 * row_step;
        let pill_w = 114.0 * s;
        let pill_h = 40.0 * s;
        let bottom_left = if cfg.bottom_buttons.enabled && cfg.bottom_buttons.left.enabled {
            let bcx = cx - col_step;
            Some(RectHit {
                x: bcx - pill_w * 0.5,
                y: bottom_cy - pill_h * 0.5,
                w: pill_w,
                h: pill_h,
                target: HitTarget::BottomLeft,
            })
        } else {
            None
        };
        let bottom_right = if cfg.bottom_buttons.enabled && cfg.bottom_buttons.right.enabled {
            let bcx = cx + col_step;
            Some(RectHit {
                x: bcx - pill_w * 0.5,
                y: bottom_cy - pill_h * 0.5,
                w: pill_w,
                h: pill_h,
                target: HitTarget::BottomRight,
            })
        } else {
            None
        };

        // Optional circular Liquid Glass corner buttons (iOS Flashlight / Camera positions).
        let corner_r = 28.0 * s;
        let pad_x = (58.0 * s).max(corner_r + 22.0 * s);
        let pad_y = (54.0 * s).max(corner_r + 20.0 * s);
        let corner_left = if cfg.corner_buttons.enabled && cfg.corner_buttons.left.enabled {
            Some(CircleHit {
                cx: pad_x,
                cy: hf - pad_y,
                r: corner_r,
                target: HitTarget::CornerLeft,
            })
        } else {
            None
        };
        let corner_right = if cfg.corner_buttons.enabled && cfg.corner_buttons.right.enabled {
            Some(CircleHit {
                cx: wf - pad_x,
                cy: hf - pad_y,
                r: corner_r,
                target: HitTarget::CornerRight,
            })
        } else {
            None
        };

        let clock_view_date_cy = hf * 0.19;
        let clock_view_time_cy = clock_view_date_cy + 112.0 * s;
        let cpw = 276.0 * s;
        let cph = 44.0 * s;
        let clock_prompt_rect = RectHit {
            x: cx - cpw * 0.5,
            y: hf - 82.0 * s - cph * 0.5,
            w: cpw,
            h: cph,
            target: HitTarget::ClockPrompt,
        };

        Self {
            width,
            height,
            scale: s,
            date_cy,
            time_cy,
            lock_cy,
            prompt_cy,
            dots_cy,
            keypad_center_x: cx,
            keypad_buttons,
            bottom_left,
            bottom_right,
            corner_left,
            corner_right,
            clock_view_date_cy,
            clock_view_time_cy,
            clock_prompt_rect,
        }
    }

    pub fn hit_test(&self, x: f64, y: f64, screen_is_pin: bool) -> Option<HitTarget> {
        let px = x as f32;
        let py = y as f32;

        if let Some(c) = self.corner_left {
            if dist_sq(px, py, c.cx, c.cy) <= c.r * c.r {
                return Some(c.target);
            }
        }
        if let Some(c) = self.corner_right {
            if dist_sq(px, py, c.cx, c.cy) <= c.r * c.r {
                return Some(c.target);
            }
        }

        if !screen_is_pin {
            return Some(HitTarget::ClockPrompt);
        }

        for b in &self.keypad_buttons {
            if dist_sq(px, py, b.cx, b.cy) <= b.r * b.r {
                return Some(b.target);
            }
        }
        if let Some(r) = self.bottom_left {
            if px >= r.x && px <= r.x + r.w && py >= r.y && py <= r.y + r.h {
                return Some(r.target);
            }
        }
        if let Some(r) = self.bottom_right {
            if px >= r.x && px <= r.x + r.w && py >= r.y && py <= r.y + r.h {
                return Some(r.target);
            }
        }
        None
    }
}

struct GlassSprite {
    /// Top-left draw position inside the output framebuffer.
    x0: i32,
    y0: i32,
    w: u32,
    h: u32,
    /// Pre-baked refracted Liquid Glass button + soft shadow (straight RGBA8).
    pixels: Vec<u8>,
}

pub struct Renderer {
    pub fonts: FontPack,
    bg: PreparedBackground,
    pub layout: Layout,
    keypad_sprites: Vec<GlassSprite>,
    corner_left_sprite: Option<GlassSprite>,
    corner_right_sprite: Option<GlassSprite>,
    frame_buf: Vec<u8>,
}

impl Renderer {
    pub fn new(
        width: u32,
        height: u32,
        source_bg: &RgbaImage,
        cfg: &Config,
    ) -> anyhow::Result<Self> {
        let fonts = FontPack::load(
            cfg.appearance.font_family.as_deref(),
            cfg.appearance.font_path.as_deref(),
        )?;
        let bg = PreparedBackground::build(
            source_bg,
            width,
            height,
            cfg.appearance.blur_radius,
            cfg.appearance.clock_blur_radius,
            cfg.appearance.wallpaper_dim,
        );
        let layout = Layout::compute(width, height, cfg);
        let (keypad_sprites, corner_left_sprite, corner_right_sprite) =
            bake_all_glass_sprites(&bg.glass_src, &layout, cfg);
        let frame_buf = vec![0u8; (width as usize) * (height as usize) * 4];
        Ok(Self {
            fonts,
            bg,
            layout,
            keypad_sprites,
            corner_left_sprite,
            corner_right_sprite,
            frame_buf,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32, source_bg: &RgbaImage, cfg: &Config) {
        if self.layout.width == width && self.layout.height == height {
            return;
        }
        self.bg = PreparedBackground::build(
            source_bg,
            width,
            height,
            cfg.appearance.blur_radius,
            cfg.appearance.clock_blur_radius,
            cfg.appearance.wallpaper_dim,
        );
        self.layout = Layout::compute(width, height, cfg);
        let (kp, cl, cr) = bake_all_glass_sprites(&self.bg.glass_src, &self.layout, cfg);
        self.keypad_sprites = kp;
        self.corner_left_sprite = cl;
        self.corner_right_sprite = cr;
        self.frame_buf = vec![0u8; (width as usize) * (height as usize) * 4];
    }

    pub fn render(&mut self, state: &LockState, show_keypad: bool) -> &[u8] {
        let w = self.layout.width;
        let h = self.layout.height;
        let s = self.layout.scale;
        let cfg = &state.config;
        let blend = if show_keypad { state.screen_blend } else { 0.0 };
        let unlock_t = state.unlock_progress();
        let fade_global = state.fade_in * (1.0 - unlock_t * unlock_t);

        // 1. Background crossfade between Clock view (lightly blurred) and PIN view (frosted + dimmed).
        blend_backgrounds(&mut self.frame_buf, &self.bg.clock_bg.data, &self.bg.pin_bg.data, blend);

        let now = Local::now();
        let time_str = format_time(&now, cfg.appearance.clock_24h, cfg.appearance.show_seconds);
        let date_str = now.format("%A, %B %-d").to_string();

        // 2. Clock-only Lock Screen view (when blend < 0.999).
        if blend < 0.999 {
            let a = (1.0 - blend) * fade_global;
            self.draw_clock_only_view(&date_str, &time_str, a);
        }

        // 3. PIN Passcode Lock Screen view (when blend > 0.001).
        if blend > 0.001 && show_keypad {
            let a = blend * fade_global;
            self.draw_pin_view(state, &date_str, &time_str, a, unlock_t);
        }

        // 4. Optional bottom corner circular Liquid Glass quick-action buttons.
        if cfg.corner_buttons.enabled {
            if let (Some(hit), Some(sprite)) = (self.layout.corner_left, &self.corner_left_sprite) {
                let active = state.hovered == Some(HitTarget::CornerLeft);
                let pressed = matches!(state.pressed, Some((HitTarget::CornerLeft, _)));
                let confirming = matches!(state.pending_confirm, Some((HitTarget::CornerLeft, _)));
                blit_sprite(&mut self.frame_buf, w, h, sprite, fade_global);
                self.draw_circle_interaction(hit.cx, hit.cy, hit.r, active, pressed, confirming, fade_global);
                let icon_name = if confirming {
                    "power"
                } else {
                    cfg.corner_buttons.left.icon.as_str()
                };
                draw_vector_icon(
                    &mut self.frame_buf,
                    w,
                    h,
                    icon_name,
                    hit.cx,
                    hit.cy,
                    11.5 * s,
                    [255, 255, 255, (242.0 * fade_global) as u8],
                    2.0 * s,
                );
            }
            if let (Some(hit), Some(sprite)) = (self.layout.corner_right, &self.corner_right_sprite) {
                let active = state.hovered == Some(HitTarget::CornerRight);
                let pressed = matches!(state.pressed, Some((HitTarget::CornerRight, _)));
                let confirming = matches!(state.pending_confirm, Some((HitTarget::CornerRight, _)));
                blit_sprite(&mut self.frame_buf, w, h, sprite, fade_global);
                self.draw_circle_interaction(hit.cx, hit.cy, hit.r, active, pressed, confirming, fade_global);
                let icon_name = if confirming {
                    "power"
                } else {
                    cfg.corner_buttons.right.icon.as_str()
                };
                draw_vector_icon(
                    &mut self.frame_buf,
                    w,
                    h,
                    icon_name,
                    hit.cx,
                    hit.cy,
                    11.5 * s,
                    [255, 255, 255, (242.0 * fade_global) as u8],
                    2.0 * s,
                );
            }
        }

        // 5. Floating toast feedback pill (e.g. "Tap again to power off" or command output hint).
        if let Some((msg, _)) = &state.toast {
            let tw = (self.fonts.measure_width(2, msg, 14.0 * s, 0.2) + 38.0 * s).max(160.0 * s);
            let th = 36.0 * s;
            let tx = w as f32 * 0.5 - tw * 0.5;
            let ty = h as f32 - 74.0 * s;
            self.draw_glass_pill(tx, ty, tw, th, 0.42, fade_global);
            self.fonts.draw_text_centered(
                &mut self.frame_buf,
                w,
                h,
                2,
                msg,
                w as f32 * 0.5,
                ty + th * 0.5,
                14.0 * s,
                0.2,
                [255, 255, 255, (240.0 * fade_global) as u8],
            );
        }

        &self.frame_buf
    }

    fn draw_clock_only_view(&mut self, date_str: &str, time_str: &str, alpha: f32) {
        let w = self.layout.width;
        let h = self.layout.height;
        let s = self.layout.scale;
        let cx = w as f32 * 0.5;

        // Date above big glass clock.
        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            2,
            date_str,
            cx,
            self.layout.clock_view_date_cy + 2.0 * s,
            26.0 * s,
            0.4,
            [0, 0, 0, (70.0 * alpha) as u8],
        );
        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            2,
            date_str,
            cx,
            self.layout.clock_view_date_cy,
            26.0 * s,
            0.4,
            [255, 255, 255, (238.0 * alpha) as u8],
        );

        // Huge iOS 27 translucent glass clock with soft depth shadow & specular top edge.
        let clock_px = 148.0 * s;
        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            1,
            time_str,
            cx,
            self.layout.clock_view_time_cy + 6.0 * s,
            clock_px,
            -2.0 * s,
            [8, 16, 40, (68.0 * alpha) as u8],
        );
        self.fonts.draw_text_centered_gradient(
            &mut self.frame_buf,
            w,
            h,
            1,
            time_str,
            cx,
            self.layout.clock_view_time_cy,
            clock_px,
            -2.0 * s,
            [255, 255, 255, (242.0 * alpha) as u8],
            [218, 234, 255, (152.0 * alpha) as u8],
        );

        // Subtle unlock pill hint at bottom center.
        let r = self.layout.clock_prompt_rect;
        self.draw_glass_pill(r.x, r.y, r.w, r.h, 0.28, alpha);
        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            2,
            "Click or press any key to unlock",
            r.x + r.w * 0.5,
            r.y + r.h * 0.5,
            14.5 * s,
            0.2,
            [255, 255, 255, (232.0 * alpha) as u8],
        );
    }

    fn draw_pin_view(
        &mut self,
        state: &LockState,
        date_str: &str,
        time_str: &str,
        alpha: f32,
        unlock_t: f32,
    ) {
        let w = self.layout.width;
        let h = self.layout.height;
        let s = self.layout.scale;
        let cx = self.layout.keypad_center_x;
        let cfg = &state.config;

        // Compact iOS 27 date & translucent glass clock above padlock.
        if cfg.appearance.show_clock_on_pin {
            self.fonts.draw_text_centered(
                &mut self.frame_buf,
                w,
                h,
                2,
                date_str,
                cx,
                self.layout.date_cy + 1.5 * s,
                17.5 * s,
                0.35,
                [0, 0, 0, (68.0 * alpha) as u8],
            );
            self.fonts.draw_text_centered(
                &mut self.frame_buf,
                w,
                h,
                2,
                date_str,
                cx,
                self.layout.date_cy,
                17.5 * s,
                0.35,
                [255, 255, 255, (224.0 * alpha) as u8],
            );

            self.fonts.draw_text_centered(
                &mut self.frame_buf,
                w,
                h,
                1,
                time_str,
                cx,
                self.layout.time_cy + 3.0 * s,
                68.0 * s,
                -1.0 * s,
                [8, 14, 34, (62.0 * alpha) as u8],
            );
            self.fonts.draw_text_centered_gradient(
                &mut self.frame_buf,
                w,
                h,
                1,
                time_str,
                cx,
                self.layout.time_cy,
                68.0 * s,
                -1.0 * s,
                [255, 255, 255, (246.0 * alpha) as u8],
                [215, 234, 255, (186.0 * alpha) as u8],
            );
        }

        // Animated padlock icon (shackle opens on unlock, trembles slightly on wrong PIN).
        let shake_px = state.shake_offset_norm() * 18.0 * s;
        draw_padlock(
            &mut self.frame_buf,
            w,
            h,
            cx + shake_px * 0.3,
            self.layout.lock_cy,
            s,
            unlock_t,
            alpha,
        );

        // Prompt label ("Enter Passcode", "Incorrect Passcode", "Verifying…", "Try again in Xs").
        let prompt = state.prompt_message();
        let prompt_color = match state.phase {
            AuthPhase::Failed { .. } | AuthPhase::LockedOut { .. } => [255, 196, 196, (250.0 * alpha) as u8],
            AuthPhase::Unlocked { .. } => [196, 255, 218, (250.0 * alpha) as u8],
            _ => [255, 255, 255, (242.0 * alpha) as u8],
        };
        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            2,
            &prompt,
            cx,
            self.layout.prompt_cy + 1.5 * s,
            19.5 * s,
            0.35,
            [0, 0, 0, (70.0 * alpha) as u8],
        );
        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            2,
            &prompt,
            cx,
            self.layout.prompt_cy,
            19.5 * s,
            0.35,
            prompt_color,
        );

        // PIN dots or dynamic alphanumeric Liquid Glass password capsule.
        self.draw_passcode_indicator(state, cx + shake_px, self.layout.dots_cy, s, alpha);

        // 3x4 Liquid Glass circular keypad.
        for idx in 0..self.layout.keypad_buttons.len() {
            let hit = self.layout.keypad_buttons[idx];
            let HitTarget::Digit(digit) = hit.target else {
                continue;
            };
            let pulse = state.digit_pulse[digit as usize];
            let hover = state.hovered == Some(hit.target);

            blit_sprite(&mut self.frame_buf, w, h, &self.keypad_sprites[idx], alpha);

            // Dynamic liquid hover lift and bright press ripple flash.
            if hover || pulse > 0.002 {
                self.draw_keypad_interaction(hit.cx, hit.cy, hit.r, hover, pulse, alpha);
            }

            let show_sub = cfg.appearance.show_letters && !KEYPAD_LETTERS[digit as usize].is_empty();
            let digit_cy = if show_sub { hit.cy - 6.5 * s } else { hit.cy };
            let text_alpha = ((248.0 - pulse * 8.0) * alpha).clamp(0.0, 255.0) as u8;

            // Subtle depth shadow behind numeral for glass legibility.
            let num_str = digit.to_string();
            self.fonts.draw_text_centered(
                &mut self.frame_buf,
                w,
                h,
                1,
                &num_str,
                hit.cx,
                digit_cy + 1.5 * s,
                34.0 * s,
                0.0,
                [4, 8, 22, (88.0 * alpha) as u8],
            );
            self.fonts.draw_text_centered(
                &mut self.frame_buf,
                w,
                h,
                1,
                &num_str,
                hit.cx,
                digit_cy,
                34.0 * s,
                0.0,
                [255, 255, 255, text_alpha],
            );

            if show_sub {
                self.fonts.draw_text_centered(
                    &mut self.frame_buf,
                    w,
                    h,
                    3,
                    KEYPAD_LETTERS[digit as usize],
                    hit.cx,
                    hit.cy + 17.5 * s,
                    9.8 * s,
                    1.6 * s,
                    [255, 255, 255, (212.0 * alpha) as u8],
                );
            }
        }

        // Optional bottom buttons flanking the '0' key.
        if cfg.bottom_buttons.enabled {
            if let Some(rect) = self.layout.bottom_left {
                let confirming = matches!(state.pending_confirm, Some((HitTarget::BottomLeft, _)));
                let label = if confirming {
                    "Confirm?"
                } else {
                    cfg.bottom_buttons.left.label.as_str()
                };
                self.draw_bottom_button(
                    rect,
                    label,
                    cfg.bottom_buttons.style,
                    state.hovered == Some(HitTarget::BottomLeft),
                    matches!(state.pressed, Some((HitTarget::BottomLeft, _))),
                    confirming,
                    alpha,
                );
            }
            if let Some(rect) = self.layout.bottom_right {
                let confirming = matches!(state.pending_confirm, Some((HitTarget::BottomRight, _)));
                let label = if confirming {
                    "Confirm?"
                } else {
                    state.right_bottom_label()
                };
                self.draw_bottom_button(
                    rect,
                    label,
                    cfg.bottom_buttons.style,
                    state.hovered == Some(HitTarget::BottomRight),
                    matches!(state.pressed, Some((HitTarget::BottomRight, _))),
                    confirming,
                    alpha,
                );
            }
        }
    }

    fn draw_passcode_indicator(
        &mut self,
        state: &LockState,
        cx: f32,
        cy: f32,
        s: f32,
        alpha: f32,
    ) {
        let w = self.layout.width;
        let h = self.layout.height;
        let count = state.input_len();

        if state.alphanumeric || (state.config.auth.pin_length == 0 && count > 0) {
            let shown = count.min(18);
            let dot_step = 13.5 * s;
            let pill_w = (shown as f32 * dot_step + 40.0 * s).clamp(180.0 * s, 320.0 * s);
            let pill_h = 34.0 * s;
            self.draw_glass_pill(cx - pill_w * 0.5, cy - pill_h * 0.5, pill_w, pill_h, 0.30, alpha);
            let row_w = (shown.saturating_sub(1)) as f32 * dot_step;
            let start_x = cx - row_w * 0.5;
            for i in 0..shown {
                let dx = start_x + i as f32 * dot_step;
                draw_circle_filled(&mut self.frame_buf, w, h, dx, cy, 4.2 * s, [255, 255, 255, (242.0 * alpha) as u8]);
            }
            return;
        }

        let total_dots = if state.config.auth.pin_length > 0 {
            state.config.auth.pin_length.min(12)
        } else {
            6
        };
        let spacing = if total_dots <= 6 { 26.0 * s } else { 20.0 * s };
        let base_r = if total_dots <= 6 { 6.8 * s } else { 5.8 * s };
        let row_w = (total_dots.saturating_sub(1)) as f32 * spacing;
        let start_x = cx - row_w * 0.5;
        let verifying = matches!(state.phase, AuthPhase::Verifying);
        let t_now = state.last_tick.elapsed().as_secs_f32()
            + std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f32())
                .unwrap_or(0.0);

        for i in 0..total_dots {
            let dx = start_x + i as f32 * spacing;
            let filled = i < count;
            let pop = if i < state.dot_pop.len() { state.dot_pop[i] } else { 0.0 };
            let verify_pulse = if verifying {
                0.78 + 0.22 * (t_now * 7.0 - i as f32 * 0.55).sin()
            } else {
                1.0
            };
            let r = base_r * (1.0 + pop * 0.30) * if verifying { verify_pulse } else { 1.0 };

            if filled {
                // Soft glow under filled dot.
                draw_circle_filled(
                    &mut self.frame_buf,
                    w,
                    h,
                    dx,
                    cy,
                    r + 2.5 * s,
                    [255, 255, 255, (38.0 * alpha) as u8],
                );
                draw_circle_filled(
                    &mut self.frame_buf,
                    w,
                    h,
                    dx,
                    cy,
                    r,
                    [255, 255, 255, (248.0 * alpha * verify_pulse) as u8],
                );
            } else {
                draw_circle_stroke(
                    &mut self.frame_buf,
                    w,
                    h,
                    dx,
                    cy,
                    base_r,
                    1.65 * s,
                    [255, 255, 255, (210.0 * alpha) as u8],
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_bottom_button(
        &mut self,
        rect: RectHit,
        label: &str,
        style: ButtonStyle,
        hover: bool,
        pressed: bool,
        confirming: bool,
        alpha: f32,
    ) {
        let w = self.layout.width;
        let h = self.layout.height;
        let s = self.layout.scale;
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;

        match style {
            ButtonStyle::Pill => {
                let extra = if pressed {
                    0.26
                } else if hover {
                    0.12
                } else {
                    0.0
                };
                self.draw_glass_pill(rect.x, rect.y, rect.w, rect.h, 0.24 + extra, alpha);
            }
            ButtonStyle::Text => {
                if hover || pressed {
                    let bg_a = if pressed { 0.20 } else { 0.09 };
                    self.draw_glass_pill(rect.x, rect.y, rect.w, rect.h, bg_a, alpha * 0.9);
                }
            }
        }

        let color = if confirming {
            [255, 192, 168, (250.0 * alpha) as u8]
        } else {
            let a = if pressed { 255.0 } else { 236.0 };
            [255, 255, 255, (a * alpha) as u8]
        };

        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            2,
            label,
            cx,
            cy + 1.2 * s,
            15.5 * s,
            0.25,
            [0, 0, 0, (56.0 * alpha) as u8],
        );
        self.fonts.draw_text_centered(
            &mut self.frame_buf,
            w,
            h,
            2,
            label,
            cx,
            cy,
            15.5 * s,
            0.25,
            color,
        );
    }

    fn draw_glass_pill(&mut self, x: f32, y: f32, w_box: f32, h_box: f32, tint: f32, alpha: f32) {
        let mut pix = match PixmapMut::from_bytes(&mut self.frame_buf, self.layout.width, self.layout.height) {
            Some(p) => p,
            None => return,
        };
        let r = h_box * 0.5;
        let path = rounded_rect_path(x, y, w_box, h_box, r);

        // Translucent pill body.
        let mut fill = Paint::default();
        fill.anti_alias = true;
        fill.set_color(
            Color::from_rgba(1.0, 1.0, 1.0, (tint * 0.45 * alpha).clamp(0.0, 1.0))
                .unwrap_or(Color::TRANSPARENT),
        );
        if let Some(ref p) = path {
            pix.fill_path(p, &fill, FillRule::Winding, Transform::identity(), None);
        }

        // Crisp liquid glass rim border.
        let mut stroke_paint = Paint::default();
        stroke_paint.anti_alias = true;
        stroke_paint.set_color(
            Color::from_rgba(1.0, 1.0, 1.0, (0.34 * alpha).clamp(0.0, 1.0))
                .unwrap_or(Color::TRANSPARENT),
        );
        let stroke = Stroke {
            width: 1.2 * self.layout.scale,
            ..Stroke::default()
        };
        if let Some(ref p) = path {
            pix.stroke_path(p, &stroke_paint, &stroke, Transform::identity(), None);
        }
    }

    fn draw_keypad_interaction(&mut self, cx: f32, cy: f32, r: f32, hover: bool, pulse: f32, alpha: f32) {
        let fill_a = ((if hover { 0.09 } else { 0.0 }) + pulse * 0.46) * alpha;
        draw_circle_filled(
            &mut self.frame_buf,
            self.layout.width,
            self.layout.height,
            cx,
            cy,
            r,
            [255, 255, 255, (fill_a * 255.0).clamp(0.0, 255.0) as u8],
        );
        if pulse > 0.01 {
            draw_circle_stroke(
                &mut self.frame_buf,
                self.layout.width,
                self.layout.height,
                cx,
                cy,
                r - 0.8 * self.layout.scale,
                1.6 * self.layout.scale,
                [255, 255, 255, (pulse * 0.72 * alpha * 255.0).clamp(0.0, 255.0) as u8],
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_circle_interaction(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        hover: bool,
        pressed: bool,
        confirming: bool,
        alpha: f32,
    ) {
        if confirming {
            draw_circle_filled(
                &mut self.frame_buf,
                self.layout.width,
                self.layout.height,
                cx,
                cy,
                r,
                [255, 92, 92, (0.42 * alpha * 255.0) as u8],
            );
        } else if hover || pressed {
            let a = if pressed { 0.42 } else { 0.14 };
            draw_circle_filled(
                &mut self.frame_buf,
                self.layout.width,
                self.layout.height,
                cx,
                cy,
                r,
                [255, 255, 255, (a * alpha * 255.0) as u8],
            );
        }
    }

    /// Converts internal RGBA8 framebuffer into Wayland little-endian ARGB8888 (`[B, G, R, A]`).
    pub fn write_argb8888(&self, dst: &mut [u8]) {
        for (src, out) in self.frame_buf.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            out[0] = src[2];
            out[1] = src[1];
            out[2] = src[0];
            out[3] = 255;
        }
    }

    pub fn save_png(&self, path: &Path) -> anyhow::Result<()> {
        let img = image::RgbaImage::from_raw(self.layout.width, self.layout.height, self.frame_buf.clone())
            .ok_or_else(|| anyhow::anyhow!("invalid frame buffer size"))?;
        img.save(path)?;
        Ok(())
    }
}

fn format_time(now: &chrono::DateTime<Local>, use_24h: bool, show_seconds: bool) -> String {
    match (use_24h, show_seconds) {
        (true, true) => now.format("%H:%M:%S").to_string(),
        (true, false) => now.format("%H:%M").to_string(),
        (false, true) => now.format("%-I:%M:%S").to_string(),
        (false, false) => now.format("%-I:%M").to_string(),
    }
}

fn blend_backgrounds(dst: &mut [u8], clock_bg: &[u8], pin_bg: &[u8], blend: f32) {
    if blend >= 0.999 {
        dst.copy_from_slice(pin_bg);
        return;
    }
    if blend <= 0.001 {
        dst.copy_from_slice(clock_bg);
        return;
    }
    let inv = 1.0 - blend;
    for ((d, c), p) in dst
        .chunks_exact_mut(4)
        .zip(clock_bg.chunks_exact(4))
        .zip(pin_bg.chunks_exact(4))
    {
        d[0] = (c[0] as f32 * inv + p[0] as f32 * blend) as u8;
        d[1] = (c[1] as f32 * inv + p[1] as f32 * blend) as u8;
        d[2] = (c[2] as f32 * inv + p[2] as f32 * blend) as u8;
        d[3] = 255;
    }
}

fn bake_all_glass_sprites(
    glass_src: &RgbaImage,
    layout: &Layout,
    cfg: &Config,
) -> (Vec<GlassSprite>, Option<GlassSprite>, Option<GlassSprite>) {
    let kp = layout
        .keypad_buttons
        .iter()
        .map(|b| bake_glass_circle(glass_src, b.cx, b.cy, b.r, layout.scale, cfg))
        .collect();
    let cl = layout
        .corner_left
        .map(|b| bake_glass_circle(glass_src, b.cx, b.cy, b.r, layout.scale, cfg));
    let cr = layout
        .corner_right
        .map(|b| bake_glass_circle(glass_src, b.cx, b.cy, b.r, layout.scale, cfg));
    (kp, cl, cr)
}

/// Pre-renders a realistic iOS 27 Liquid Glass circular button with:
/// - Convex lens refraction of the underlying blurred wallpaper
/// - Subtle chromatic dispersion near the rim bevel
/// - Continuous `glass_opacity` slider (Clear / Tinted / Ultra Dark presets)
/// - Specular Fresnel rim highlight (top-left primary + bottom-right caustic)
/// - Delicate wet inner top sheen and soft drop shadow
fn bake_glass_circle(
    glass_src: &RgbaImage,
    cx: f32,
    cy: f32,
    r: f32,
    scale: f32,
    cfg: &Config,
) -> GlassSprite {
    let margin = (14.0 * scale).ceil() as i32;
    let x0 = (cx - r).floor() as i32 - margin;
    let y0 = (cy - r).floor() as i32 - margin;
    let x1 = (cx + r).ceil() as i32 + margin;
    let y1 = (cy + r).ceil() as i32 + margin;
    let w = (x1 - x0).max(1) as u32;
    let h = (y1 - y0).max(1) as u32;
    let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];

    let op = cfg.appearance.glass_opacity;
    let refr = cfg.appearance.refraction_strength;
    let center_px = glass_src.sample_bilinear(cx, cy);
    let local_luma = (0.2126 * center_px[0] as f32
        + 0.7152 * center_px[1] as f32
        + 0.0722 * center_px[2] as f32)
        / 255.0;
    // Adaptive Liquid Glass: deepen bright areas subtly so white digits pop while preserving transparency.
    let adaptive_dark = ((local_luma - 0.34).max(0.0) * 0.44).clamp(0.0, 0.24);
    let (tint_r, tint_g, tint_b, tint_a) = match cfg.appearance.glass_style {
        GlassStyle::Clear => (255.0, 255.0, 255.0, 0.03 + op * 0.14),
        GlassStyle::Tinted => (240.0, 246.0, 255.0, 0.10 + op * 0.32),
        GlassStyle::Dark => (14.0, 18.0, 28.0, 0.30 + op * 0.46),
    };
    let shadow_dy = 4.5 * scale;
    let shadow_blur = (10.0 * scale).max(1.0);

    for py in 0..h {
        let wy = y0 as f32 + py as f32 + 0.5;
        let dy = wy - cy;
        for px in 0..w {
            let wx = x0 as f32 + px as f32 + 0.5;
            let dx = wx - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let nd = d / r.max(1.0);
            let idx = ((py * w + px) * 4) as usize;

            // Soft ambient drop shadow behind the glass disk.
            let sd = (dx * dx + (dy - shadow_dy) * (dy - shadow_dy)).sqrt();
            let shadow_edge = (sd - r * 0.96).max(0.0);
            let shadow_a = if sd <= r * 0.96 {
                0.20
            } else {
                0.20 * (-(shadow_edge * shadow_edge) / (shadow_blur * shadow_blur)).exp()
            };

            // Anti-aliased coverage for the glass circle edge (~1.2px AA).
            let cov = (r + 0.65 - d).clamp(0.0, 1.3) / 1.3;
            if cov <= 0.001 {
                pixels[idx] = 4;
                pixels[idx + 1] = 6;
                pixels[idx + 2] = 16;
                pixels[idx + 3] = (shadow_a * 255.0).clamp(0.0, 255.0) as u8;
                continue;
            }

            let nx = if d > 0.001 { dx / d } else { 0.0 };
            let ny = if d > 0.001 { dy / d } else { 0.0 };
            let u = dx / r.max(1.0);
            let v = dy / r.max(1.0);

            // Convex liquid refraction mapping: subtle magnification in core, curved bend near bevel.
            let radial_warp = if nd < 1.0 {
                let core_zoom = 1.0 - 0.09 * refr * (1.0 - nd * nd);
                let rim_bend = 1.0 + 0.34 * refr * nd.powf(3.6);
                core_zoom * rim_bend
            } else {
                1.0
            };
            let base_sx = cx + dx * radial_warp;
            let base_sy = cy + dy * radial_warp;

            // Subtle chromatic prism dispersion near outer bevel (signature Liquid Glass edge).
            let disp = if nd > 0.68 {
                let t = ((nd - 0.68) / 0.32).clamp(0.0, 1.0);
                t * t * 2.6 * refr * scale
            } else {
                0.0
            };
            let sr = glass_src.sample_bilinear(base_sx + nx * disp, base_sy + ny * disp)[0] as f32;
            let sg = glass_src.sample_bilinear(base_sx, base_sy)[1] as f32;
            let sb = glass_src.sample_bilinear(base_sx - nx * disp, base_sy - ny * disp)[2] as f32;

            // Adaptive darkening on bright wallpaper areas for crisp iOS 27 white glyph legibility.
            let ad_mul = if cfg.appearance.glass_style == GlassStyle::Dark {
                1.0
            } else {
                1.0 - adaptive_dark
            };
            let inv_t = 1.0 - tint_a;
            let mut cr = sr * ad_mul * inv_t + tint_r * tint_a;
            let mut cg = sg * ad_mul * inv_t + tint_g * tint_a;
            let mut cb = sb * ad_mul * inv_t + tint_b * tint_a;

            // Subtle wet top convex sheen sweeping inside upper arc.
            let sheen_y = v + 0.52;
            let sheen = (-((u * u * 1.4) + (sheen_y * sheen_y * 4.8))).exp() * (1.0 - nd * 0.65).max(0.0);
            let sheen_a = sheen * match cfg.appearance.glass_style {
                GlassStyle::Dark => 0.14,
                _ => 0.22 - op * 0.08,
            };
            cr = cr * (1.0 - sheen_a) + 255.0 * sheen_a;
            cg = cg * (1.0 - sheen_a) + 255.0 * sheen_a;
            cb = cb * (1.0 - sheen_a) + 255.0 * sheen_a;

            // Directional Fresnel specular rim highlight (top-left bright, bottom-right cool caustic).
            let rim_band = (-((nd - 0.962) / 0.045).powf(2.0)).exp();
            let top_left_dot = (-nx * 0.64 - ny * 0.77).max(0.0);
            let bot_right_dot = (nx * 0.64 + ny * 0.77).max(0.0);
            let spec_primary = rim_band * (0.20 + 0.72 * top_left_dot.powf(1.8));
            let spec_caustic = rim_band * (0.38 * bot_right_dot.powf(2.4));

            // Razor-thin hairline crisp perimeter ring.
            let outer_line = (-((nd - 0.985) / 0.018).powf(2.0)).exp() * 0.34;
            let rim_a = (spec_primary + outer_line).clamp(0.0, 0.92);

            cr = cr * (1.0 - rim_a) + 255.0 * rim_a;
            cg = cg * (1.0 - rim_a) + 255.0 * rim_a;
            cb = cb * (1.0 - rim_a) + 255.0 * rim_a;

            // Add delicate icy-cyan bounce on lower-right caustic edge.
            let ca = spec_caustic.clamp(0.0, 0.55);
            cr = cr * (1.0 - ca) + 210.0 * ca;
            cg = cg * (1.0 - ca) + 236.0 * ca;
            cb = cb * (1.0 - ca) + 255.0 * ca;

            // Subtle inner dark rim depth underneath upper edge to sell glass thickness.
            let inner_shadow = (-((nd - 0.92) / 0.06).powf(2.0)).exp() * bot_right_dot * 0.14;
            cr *= 1.0 - inner_shadow;
            cg *= 1.0 - inner_shadow;
            cb *= 1.0 - inner_shadow;

            // Compose glass edge cleanly over shadow alpha.
            let out_a = cov + shadow_a * (1.0 - cov);
            if out_a > 0.001 {
                let mix = cov / out_a;
                pixels[idx] = (cr * mix + 4.0 * (1.0 - mix)).clamp(0.0, 255.0) as u8;
                pixels[idx + 1] = (cg * mix + 6.0 * (1.0 - mix)).clamp(0.0, 255.0) as u8;
                pixels[idx + 2] = (cb * mix + 16.0 * (1.0 - mix)).clamp(0.0, 255.0) as u8;
                pixels[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
            }
        }
    }

    GlassSprite {
        x0,
        y0,
        w,
        h,
        pixels,
    }
}

fn blit_sprite(dst: &mut [u8], dst_w: u32, dst_h: u32, sprite: &GlassSprite, alpha_mul: f32) {
    let dw = dst_w as i32;
    let dh = dst_h as i32;
    for sy in 0..sprite.h as i32 {
        let dy = sprite.y0 + sy;
        if dy < 0 || dy >= dh {
            continue;
        }
        for sx in 0..sprite.w as i32 {
            let dx = sprite.x0 + sx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let si = ((sy as u32 * sprite.w + sx as u32) * 4) as usize;
            let sa = (sprite.pixels[si + 3] as f32 / 255.0) * alpha_mul;
            if sa <= 0.002 {
                continue;
            }
            let di = ((dy as u32 * dst_w + dx as u32) * 4) as usize;
            let inv = 1.0 - sa;
            dst[di] = (sprite.pixels[si] as f32 * sa + dst[di] as f32 * inv).clamp(0.0, 255.0) as u8;
            dst[di + 1] =
                (sprite.pixels[si + 1] as f32 * sa + dst[di + 1] as f32 * inv).clamp(0.0, 255.0) as u8;
            dst[di + 2] =
                (sprite.pixels[si + 2] as f32 * sa + dst[di + 2] as f32 * inv).clamp(0.0, 255.0) as u8;
            dst[di + 3] = 255;
        }
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
    let k = 0.5522848 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn draw_circle_filled(buf: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, r: f32, color: [u8; 4]) {
    let x0 = (cx - r - 1.5).floor().max(0.0) as u32;
    let y0 = (cy - r - 1.5).floor().max(0.0) as u32;
    let x1 = (cx + r + 1.5).ceil().min(w as f32) as u32;
    let y1 = (cy + r + 1.5).ceil().min(h as f32) as u32;
    let base_a = color[3] as f32 / 255.0;

    for y in y0..y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let cov = (r + 0.6 - d).clamp(0.0, 1.2) / 1.2;
            let sa = cov * base_a;
            if sa <= 0.002 {
                continue;
            }
            let idx = ((y * w + x) * 4) as usize;
            let inv = 1.0 - sa;
            buf[idx] = (color[0] as f32 * sa + buf[idx] as f32 * inv) as u8;
            buf[idx + 1] = (color[1] as f32 * sa + buf[idx + 1] as f32 * inv) as u8;
            buf[idx + 2] = (color[2] as f32 * sa + buf[idx + 2] as f32 * inv) as u8;
            buf[idx + 3] = 255;
        }
    }
}

fn draw_circle_stroke(
    buf: &mut [u8],
    w: u32,
    h: u32,
    cx: f32,
    cy: f32,
    r: f32,
    thickness: f32,
    color: [u8; 4],
) {
    let half = thickness * 0.5;
    let x0 = (cx - r - half - 1.5).floor().max(0.0) as u32;
    let y0 = (cy - r - half - 1.5).floor().max(0.0) as u32;
    let x1 = (cx + r + half + 1.5).ceil().min(w as f32) as u32;
    let y1 = (cy + r + half + 1.5).ceil().min(h as f32) as u32;
    let base_a = color[3] as f32 / 255.0;

    for y in y0..y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let dist = ((dx * dx + dy * dy).sqrt() - r).abs();
            let cov = (half + 0.65 - dist).clamp(0.0, 1.3) / 1.3;
            let sa = cov * base_a;
            if sa <= 0.002 {
                continue;
            }
            let idx = ((y * w + x) * 4) as usize;
            let inv = 1.0 - sa;
            buf[idx] = (color[0] as f32 * sa + buf[idx] as f32 * inv) as u8;
            buf[idx + 1] = (color[1] as f32 * sa + buf[idx + 1] as f32 * inv) as u8;
            buf[idx + 2] = (color[2] as f32 * sa + buf[idx + 2] as f32 * inv) as u8;
            buf[idx + 3] = 255;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_padlock(buf: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, s: f32, unlock_t: f32, alpha: f32) {
    let Some(mut pix) = PixmapMut::from_bytes(buf, w, h) else {
        return;
    };
    let bw = 18.0 * s;
    let bh = 14.0 * s;
    let by = cy - bh * 0.25;
    let bx = cx - bw * 0.5;

    let mut body_paint = Paint::default();
    body_paint.anti_alias = true;
    body_paint.set_color(
        Color::from_rgba(1.0, 1.0, 1.0, (0.94 * alpha).clamp(0.0, 1.0))
            .unwrap_or(Color::TRANSPARENT),
    );

    if let Some(body) = rounded_rect_path(bx, by, bw, bh, 3.8 * s) {
        pix.fill_path(&body, &body_paint, FillRule::Winding, Transform::identity(), None);
    }

    // Smooth shackle lifting upward when unlocking.
    let lift = unlock_t * 5.0 * s;
    let sr = 5.4 * s;
    let shackle_base_y = by + 1.0 * s - lift;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - sr, shackle_base_y);
    pb.line_to(cx - sr, shackle_base_y - 4.2 * s);
    pb.cubic_to(
        cx - sr,
        shackle_base_y - 10.6 * s,
        cx + sr,
        shackle_base_y - 10.6 * s,
        cx + sr,
        shackle_base_y - 4.2 * s,
    );
    if unlock_t < 0.05 {
        pb.line_to(cx + sr, shackle_base_y);
    } else {
        pb.line_to(cx + sr, shackle_base_y - 1.5 * s);
    }

    if let Some(shackle) = pb.finish() {
        let stroke = Stroke {
            width: 2.35 * s,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pix.stroke_path(&shackle, &body_paint, &stroke, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_vector_icon(
    buf: &mut [u8],
    w: u32,
    h: u32,
    icon: &str,
    cx: f32,
    cy: f32,
    sz: f32,
    color: [u8; 4],
    stroke_w: f32,
) {
    let Some(mut pix) = PixmapMut::from_bytes(buf, w, h) else {
        return;
    };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.set_color(
        Color::from_rgba(
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
            color[3] as f32 / 255.0,
        )
        .unwrap_or(Color::TRANSPARENT),
    );
    let stroke = Stroke {
        width: stroke_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    match icon {
        "moon" | "sleep" | "suspend" => {
            // Crescent moon arc silhouette.
            let mut pb = PathBuilder::new();
            let steps = 28;
            for i in 0..=steps {
                let ang = -0.35 + (i as f32 / steps as f32) * (std::f32::consts::PI * 1.48);
                let x = cx + ang.cos() * sz * 0.92;
                let y = cy + ang.sin() * sz * 0.92;
                if i == 0 {
                    pb.move_to(x, y);
                } else {
                    pb.line_to(x, y);
                }
            }
            for i in (0..=steps).rev() {
                let t = i as f32 / steps as f32;
                let ang = -0.1 + t * (std::f32::consts::PI * 1.18);
                let x = cx + sz * 0.36 + ang.cos() * sz * 0.72;
                let y = cy - sz * 0.24 + ang.sin() * sz * 0.72;
                pb.line_to(x, y);
            }
            pb.close();
            if let Some(p) = pb.finish() {
                pix.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        "power" => {
            let mut pb = PathBuilder::new();
            let steps = 28;
            for i in 0..=steps {
                let ang = -1.05 + (i as f32 / steps as f32) * (std::f32::consts::TAU - 1.04);
                let x = cx + (ang + std::f32::consts::FRAC_PI_2).cos() * sz * 0.85;
                let y = cy + (ang + std::f32::consts::FRAC_PI_2).sin() * sz * 0.85;
                if i == 0 {
                    pb.move_to(x, y);
                } else {
                    pb.line_to(x, y);
                }
            }
            if let Some(p) = pb.finish() {
                pix.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
            let mut stem = PathBuilder::new();
            stem.move_to(cx, cy - sz * 0.98);
            stem.line_to(cx, cy - sz * 0.12);
            if let Some(p) = stem.finish() {
                pix.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        "screen_off" | "display_off" => {
            let rw = sz * 1.75;
            let rh = sz * 1.18;
            if let Some(rect) = rounded_rect_path(cx - rw * 0.5, cy - rh * 0.58, rw, rh, sz * 0.22) {
                pix.stroke_path(&rect, &paint, &stroke, Transform::identity(), None);
            }
            let mut base = PathBuilder::new();
            base.move_to(cx - sz * 0.48, cy + sz * 0.86);
            base.line_to(cx + sz * 0.48, cy + sz * 0.86);
            // Diagonal slash across display.
            base.move_to(cx - sz * 0.72, cy + sz * 0.55);
            base.line_to(cx + sz * 0.72, cy - sz * 0.68);
            if let Some(p) = base.finish() {
                pix.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        "flashlight" => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - sz * 0.42, cy - sz * 0.88);
            pb.line_to(cx + sz * 0.42, cy - sz * 0.88);
            pb.line_to(cx + sz * 0.30, cy - sz * 0.32);
            pb.line_to(cx + sz * 0.26, cy + sz * 0.88);
            pb.line_to(cx - sz * 0.26, cy + sz * 0.88);
            pb.line_to(cx - sz * 0.30, cy - sz * 0.32);
            pb.close();
            if let Some(p) = pb.finish() {
                pix.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
            let mut btn = PathBuilder::new();
            btn.move_to(cx, cy - sz * 0.05);
            btn.line_to(cx, cy + sz * 0.35);
            if let Some(p) = btn.finish() {
                pix.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        "camera" => {
            if let Some(body) = rounded_rect_path(cx - sz * 0.92, cy - sz * 0.56, sz * 1.84, sz * 1.24, sz * 0.28) {
                pix.stroke_path(&body, &paint, &stroke, Transform::identity(), None);
            }
            let mut lens = PathBuilder::new();
            let steps = 24;
            for i in 0..=steps {
                let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
                let x = cx + ang.cos() * sz * 0.36;
                let y = cy + sz * 0.06 + ang.sin() * sz * 0.36;
                if i == 0 {
                    lens.move_to(x, y);
                } else {
                    lens.line_to(x, y);
                }
            }
            lens.close();
            if let Some(p) = lens.finish() {
                pix.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        _ => {
            // Default minimal lock glyph fallback.
            if let Some(body) = rounded_rect_path(cx - sz * 0.62, cy - sz * 0.22, sz * 1.24, sz * 0.96, sz * 0.22) {
                pix.fill_path(&body, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

#[inline]
fn dist_sq(x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x1 - x2;
    let dy = y1 - y2;
    dx * dx + dy * dy
}

#[allow(dead_code)]
pub fn button_action_needs_confirm(action: ButtonAction, configured_confirm: bool) -> bool {
    configured_confirm || matches!(action, ButtonAction::PowerOff | ButtonAction::Reboot)
}
