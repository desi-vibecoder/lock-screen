use crate::auth::{self, AuthOutcome};
use crate::config::{AuthMode, ButtonAction, Config, StartScreen};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenMode {
    Clock,
    Pin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Digit(u8),
    BottomLeft,
    BottomRight,
    CornerLeft,
    CornerRight,
    ClockPrompt,
}

#[derive(Debug, Clone)]
pub enum AuthPhase {
    Idle,
    Verifying,
    Failed { message: String, since: Instant },
    LockedOut { until: Instant },
    Unlocked { since: Instant },
}

pub struct LockState {
    pub config: Config,
    pub screen: ScreenMode,
    /// Smooth transition progress: 0.0 = Clock, 1.0 = Pin.
    pub screen_blend: f32,
    input: Zeroizing<String>,
    pub alphanumeric: bool,
    pub caps_lock: bool,
    pub phase: AuthPhase,
    pub failed_attempts: u32,
    pub digit_pulse: [f32; 10],
    pub dot_pop: [f32; 16],
    pub hovered: Option<HitTarget>,
    pub pressed: Option<(HitTarget, Instant)>,
    pub pending_confirm: Option<(HitTarget, Instant)>,
    pub shake_start: Option<Instant>,
    pub toast: Option<(String, Instant)>,
    pub pointer_pos: (f64, f64),
    pub active_rx: Option<Receiver<AuthOutcome>>,
    pub last_tick: Instant,
    pub fade_in: f32,
}

impl LockState {
    pub fn new(config: Config) -> Self {
        let screen = match config.appearance.start_screen {
            StartScreen::Pin => ScreenMode::Pin,
            StartScreen::Clock => ScreenMode::Clock,
        };
        let screen_blend = if screen == ScreenMode::Pin { 1.0 } else { 0.0 };
        let now = Instant::now();
        Self {
            config,
            screen,
            screen_blend,
            input: Zeroizing::new(String::new()),
            alphanumeric: false,
            caps_lock: false,
            phase: AuthPhase::Idle,
            failed_attempts: 0,
            digit_pulse: [0.0; 10],
            dot_pop: [0.0; 16],
            hovered: None,
            pressed: None,
            pending_confirm: None,
            shake_start: None,
            toast: None,
            pointer_pos: (0.0, 0.0),
            active_rx: None,
            last_tick: now,
            fade_in: 0.0,
        }
    }

    pub fn input_len(&self) -> usize {
        self.input.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.input.is_empty()
    }

    pub fn is_locked_out(&self) -> bool {
        matches!(self.phase, AuthPhase::LockedOut { until } if Instant::now() < until)
    }

    pub fn lockout_remaining_secs(&self) -> Option<u64> {
        if let AuthPhase::LockedOut { until } = self.phase {
            let now = Instant::now();
            if now < until {
                let rem = (until - now).as_secs_f64().ceil() as u64;
                return Some(rem.max(1));
            }
        }
        None
    }

    pub fn can_accept_input(&self) -> bool {
        !matches!(self.phase, AuthPhase::Verifying | AuthPhase::Unlocked { .. })
            && !self.is_locked_out()
    }

    /// Returns true if auth submission should happen immediately (auto-submit).
    pub fn push_digit(&mut self, digit: u8) -> bool {
        if digit > 9 {
            return false;
        }
        self.screen = ScreenMode::Pin;
        if !self.can_accept_input() {
            return false;
        }
        self.pending_confirm = None;
        self.clear_error_if_idle_input();

        let max_len = if self.alphanumeric || self.config.auth.pin_length == 0 {
            64
        } else {
            self.config.auth.pin_length
        };
        if self.input_len() >= max_len {
            return false;
        }
        let idx = self.input_len();
        self.input.push((b'0' + digit) as char);
        self.digit_pulse[digit as usize] = 1.0;
        if idx < self.dot_pop.len() {
            self.dot_pop[idx] = 1.0;
        }

        self.should_auto_submit()
    }

    pub fn push_char(&mut self, ch: char) -> bool {
        if ch.is_ascii_digit() {
            return self.push_digit(ch as u8 - b'0');
        }
        if self.config.auth.mode == AuthMode::Pin || ch.is_control() {
            return false;
        }
        self.screen = ScreenMode::Pin;
        if !self.can_accept_input() {
            return false;
        }
        self.pending_confirm = None;
        self.clear_error_if_idle_input();
        if self.input_len() >= 128 {
            return false;
        }
        self.alphanumeric = true;
        self.input.push(ch);
        false
    }

    pub fn backspace(&mut self) {
        if !self.can_accept_input() {
            return;
        }
        self.input.pop();
        if self.input.is_empty() {
            self.alphanumeric = false;
        }
    }

    pub fn clear_input(&mut self) {
        self.input.clear();
        self.alphanumeric = false;
        self.pending_confirm = None;
    }

    pub fn handle_escape(&mut self) {
        if !self.input.is_empty() {
            self.clear_input();
        } else if self.screen == ScreenMode::Pin && self.config.appearance.start_screen == StartScreen::Clock {
            self.screen = ScreenMode::Clock;
        }
    }

    fn should_auto_submit(&self) -> bool {
        !self.alphanumeric
            && self.config.auth.auto_submit
            && self.config.auth.pin_length > 0
            && self.input_len() == self.config.auth.pin_length
    }

    fn clear_error_if_idle_input(&mut self) {
        if matches!(self.phase, AuthPhase::Failed { .. }) {
            self.phase = AuthPhase::Idle;
        }
    }

    pub fn submit(&mut self) -> bool {
        if !self.can_accept_input() || self.input.is_empty() {
            return false;
        }
        self.screen = ScreenMode::Pin;
        let secret = Zeroizing::new(self.input.as_str().to_string());
        let rx = auth::spawn_verify(self.config.auth.clone(), secret);
        self.active_rx = Some(rx);
        self.phase = AuthPhase::Verifying;
        true
    }

    /// Directly sets auth outcome (also used by tests and preview mode).
    pub fn apply_auth_outcome(&mut self, outcome: AuthOutcome) {
        let now = Instant::now();
        match outcome {
            AuthOutcome::Success => {
                self.failed_attempts = 0;
                self.phase = AuthPhase::Unlocked { since: now };
            }
            AuthOutcome::Failure(message) => {
                self.failed_attempts = self.failed_attempts.saturating_add(1);
                self.input.clear();
                self.alphanumeric = false;
                self.shake_start = Some(now);
                if let Some(secs) = auth::lockout_duration_secs(
                    self.failed_attempts,
                    self.config.auth.max_failed_attempts,
                    self.config.auth.lockout_base_seconds,
                ) {
                    self.phase = AuthPhase::LockedOut {
                        until: now + Duration::from_secs(secs),
                    };
                } else {
                    self.phase = AuthPhase::Failed { message, since: now };
                }
            }
        }
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    pub fn right_bottom_label(&self) -> &str {
        match self.config.bottom_buttons.right.action {
            ButtonAction::CancelOrDelete => {
                if self.is_empty() {
                    &self.config.bottom_buttons.right.label
                } else {
                    "Delete"
                }
            }
            _ => &self.config.bottom_buttons.right.label,
        }
    }

    pub fn prompt_message(&self) -> String {
        if let Some(secs) = self.lockout_remaining_secs() {
            return format!("Try again in {secs}s");
        }
        match &self.phase {
            AuthPhase::Verifying => "Verifying…".to_string(),
            AuthPhase::Unlocked { .. } => "Unlocked".to_string(),
            AuthPhase::Failed { message, .. } => message.clone(),
            AuthPhase::Idle | AuthPhase::LockedOut { .. } => {
                if self.caps_lock && self.alphanumeric {
                    "Caps Lock is On".to_string()
                } else {
                    self.config.appearance.prompt_text.clone()
                }
            }
        }
    }

    pub fn shake_offset_norm(&self) -> f32 {
        let Some(start) = self.shake_start else {
            return 0.0;
        };
        let t = start.elapsed().as_secs_f32();
        let duration = 0.52;
        if t >= duration {
            return 0.0;
        }
        let decay = (1.0 - t / duration).powf(2.0);
        (t * 48.0).sin() * decay
    }

    pub fn unlock_progress(&self) -> f32 {
        let AuthPhase::Unlocked { since } = self.phase else {
            return 0.0;
        };
        if !self.config.appearance.unlock_animation {
            return 1.0;
        }
        (since.elapsed().as_secs_f32() / 0.34).clamp(0.0, 1.0)
    }

    pub fn is_ready_to_exit(&self) -> bool {
        matches!(self.phase, AuthPhase::Unlocked { .. }) && self.unlock_progress() >= 1.0
    }

    /// Advances animations and polls async auth result. Returns `true` if a redraw is needed.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().clamp(0.0, 0.1);
        self.last_tick = now;

        let mut dirty = false;

        // Poll async authentication worker.
        if let Some(rx) = &self.active_rx {
            if let Ok(outcome) = rx.try_recv() {
                self.active_rx = None;
                self.apply_auth_outcome(outcome);
                dirty = true;
            } else {
                // Keep subtle pulse alive while verifying.
                dirty = true;
            }
        }

        // Expire lockout cleanly.
        if let AuthPhase::LockedOut { until } = self.phase {
            if now >= until {
                self.phase = AuthPhase::Idle;
            }
            dirty = true;
        }

        // Fade back error message after 2.6 seconds.
        if let AuthPhase::Failed { since, .. } = self.phase {
            if now.duration_since(since) > Duration::from_millis(2600) {
                self.phase = AuthPhase::Idle;
                dirty = true;
            }
        }

        // Fade-in animation on startup.
        if self.fade_in < 1.0 {
            self.fade_in = (self.fade_in + dt * 5.0).min(1.0);
            dirty = true;
        }

        // Screen mode transition (Clock <-> Pin).
        let target_blend = if self.screen == ScreenMode::Pin { 1.0 } else { 0.0 };
        if (self.screen_blend - target_blend).abs() > 0.002 {
            let speed = dt * 8.5;
            if self.screen_blend < target_blend {
                self.screen_blend = (self.screen_blend + speed).min(target_blend);
            } else {
                self.screen_blend = (self.screen_blend - speed).max(target_blend);
            }
            dirty = true;
        }

        // Digit button liquid flash decay.
        for p in &mut self.digit_pulse {
            if *p > 0.001 {
                *p = (*p - dt * 4.4).max(0.0);
                dirty = true;
            }
        }

        // PIN dot pop bounce decay.
        for pop in &mut self.dot_pop {
            if *pop > 0.001 {
                *pop = (*pop - dt * 6.0).max(0.0);
                dirty = true;
            }
        }

        // Clear finished shake timer.
        if let Some(start) = self.shake_start {
            if start.elapsed().as_secs_f32() < 0.54 {
                dirty = true;
            } else {
                self.shake_start = None;
                dirty = true;
            }
        }

        // Clear pressed target visual.
        if let Some((_, since)) = self.pressed {
            if since.elapsed() > Duration::from_millis(220) {
                self.pressed = None;
            }
            dirty = true;
        }

        // Expire two-step destructive confirmation.
        if let Some((_, since)) = self.pending_confirm {
            if since.elapsed() > Duration::from_secs(3) {
                self.pending_confirm = None;
                dirty = true;
            }
        }

        // Expire toast message.
        if let Some((_, since)) = &self.toast {
            if since.elapsed() > Duration::from_millis(2400) {
                self.toast = None;
                dirty = true;
            } else {
                dirty = true;
            }
        }

        // Unlock animation progression.
        if matches!(self.phase, AuthPhase::Unlocked { .. }) {
            dirty = true;
        }

        dirty
    }

    pub fn is_animating(&self) -> bool {
        self.fade_in < 1.0
            || self.active_rx.is_some()
            || self.shake_start.is_some()
            || self.pressed.is_some()
            || self.toast.is_some()
            || matches!(self.phase, AuthPhase::Unlocked { .. } | AuthPhase::LockedOut { .. })
            || self.digit_pulse.iter().any(|&p| p > 0.001)
            || self.dot_pop.iter().any(|&p| p > 0.001)
            || (self.screen_blend - if self.screen == ScreenMode::Pin { 1.0 } else { 0.0 }).abs() > 0.002
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digit_entry_auto_submits_at_pin_length() {
        let mut cfg = Config::default();
        cfg.auth.pin_length = 4;
        cfg.auth.auto_submit = true;
        let mut st = LockState::new(cfg);
        assert!(!st.push_digit(1));
        assert!(!st.push_digit(2));
        assert!(!st.push_digit(3));
        assert!(st.push_digit(4));
        assert_eq!(st.input_len(), 4);
    }

    #[test]
    fn right_button_switches_cancel_to_delete() {
        let cfg = Config::default();
        let mut st = LockState::new(cfg);
        assert_eq!(st.right_bottom_label(), "Cancel");
        st.push_digit(7);
        assert_eq!(st.right_bottom_label(), "Delete");
        st.backspace();
        assert_eq!(st.right_bottom_label(), "Cancel");
    }

    #[test]
    fn alphanumeric_allowed_in_pam_mode_only() {
        let mut cfg = Config::default();
        cfg.auth.mode = AuthMode::Pam;
        let mut st = LockState::new(cfg);
        st.push_char('a');
        assert!(st.alphanumeric);
        assert_eq!(st.input_len(), 1);

        let mut pin_cfg = Config::default();
        pin_cfg.auth.mode = AuthMode::Pin;
        let mut pin_st = LockState::new(pin_cfg);
        pin_st.push_char('a');
        assert!(!pin_st.alphanumeric);
        assert_eq!(pin_st.input_len(), 0);
    }

    #[test]
    fn repeated_failures_trigger_lockout() {
        let mut cfg = Config::default();
        cfg.auth.max_failed_attempts = 2;
        cfg.auth.lockout_base_seconds = 5;
        let mut st = LockState::new(cfg);
        st.apply_auth_outcome(AuthOutcome::Failure("Incorrect Passcode".into()));
        assert!(!st.is_locked_out());
        st.apply_auth_outcome(AuthOutcome::Failure("Incorrect Passcode".into()));
        assert!(st.is_locked_out());
        assert!(st.prompt_message().contains("Try again"));
    }
}
