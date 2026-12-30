use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub auth: AuthConfig,
    pub appearance: AppearanceConfig,
    pub bottom_buttons: BottomButtonsConfig,
    pub corner_buttons: CornerButtonsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auth: AuthConfig::default(),
            appearance: AppearanceConfig::default(),
            bottom_buttons: BottomButtonsConfig::default(),
            corner_buttons: CornerButtonsConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Authenticate against the system PAM stack (supports both numeric PINs and full passwords).
    Pam,
    /// Authenticate strictly against an Argon2id `pin_hash` configured in config.toml.
    Pin,
    /// Try `pin_hash` for numeric PINs matching `pin_length`, otherwise fall back to PAM.
    PinOrPam,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthConfig {
    pub mode: AuthMode,
    pub pam_service: String,
    pub pin_hash: Option<String>,
    pub pin_length: usize,
    pub auto_submit: bool,
    pub max_failed_attempts: u32,
    pub lockout_base_seconds: u64,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            mode: AuthMode::Pam,
            pam_service: "login".to_string(),
            pin_hash: None,
            pin_length: 6,
            auto_submit: true,
            max_failed_attempts: 5,
            lockout_base_seconds: 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlassStyle {
    Clear,
    Tinted,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartScreen {
    Pin,
    Clock,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    pub wallpaper: Option<PathBuf>,
    pub screencopy: bool,
    pub blur_radius: u32,
    pub clock_blur_radius: u32,
    pub wallpaper_dim: f32,
    pub glass_style: GlassStyle,
    /// Continuous iOS 27 Liquid Glass opacity slider (0.0 = crystal clear, 1.0 = dense tinted frost).
    pub glass_opacity: f32,
    /// Lens warp & rim dispersion strength (0.0 = flat blur, 1.0 = rich convex refraction).
    pub refraction_strength: f32,
    pub font_family: Option<String>,
    pub font_path: Option<PathBuf>,
    pub show_letters: bool,
    pub show_clock_on_pin: bool,
    pub clock_24h: bool,
    pub show_seconds: bool,
    pub start_screen: StartScreen,
    pub prompt_text: String,
    pub unlock_animation: bool,
    pub scale: f32,
    pub primary_output_only: bool,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            wallpaper: None,
            screencopy: true,
            blur_radius: 34,
            clock_blur_radius: 6,
            wallpaper_dim: 0.28,
            glass_style: GlassStyle::Clear,
            glass_opacity: 0.34,
            refraction_strength: 0.8,
            font_family: None,
            font_path: None,
            show_letters: true,
            show_clock_on_pin: true,
            clock_24h: false,
            show_seconds: false,
            start_screen: StartScreen::Pin,
            prompt_text: "Enter Passcode".to_string(),
            unlock_animation: true,
            scale: 1.0,
            primary_output_only: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    /// Classic iOS borderless text buttons under the keypad.
    Text,
    /// Translucent iOS 27 Liquid Glass pill buttons under the keypad.
    Pill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonAction {
    Suspend,
    ScreenOff,
    PowerOff,
    Reboot,
    Hibernate,
    /// Acts as Delete when digits are present, otherwise clears or switches to Clock view.
    CancelOrDelete,
    Delete,
    Clear,
    ToggleClock,
    Command,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BottomButtonConfig {
    pub enabled: bool,
    pub label: String,
    pub icon: String,
    pub action: ButtonAction,
    pub command: Option<String>,
    pub confirm: bool,
}

impl Default for BottomButtonConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            label: String::new(),
            icon: String::new(),
            action: ButtonAction::None,
            command: None,
            confirm: false,
        }
    }
}

/// Optional left/right buttons directly beneath the 3x4 PIN keypad.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BottomButtonsConfig {
    pub enabled: bool,
    pub style: ButtonStyle,
    pub left: BottomButtonConfig,
    pub right: BottomButtonConfig,
}

impl Default for BottomButtonsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            style: ButtonStyle::Text,
            left: BottomButtonConfig {
                enabled: true,
                label: "Power".to_string(),
                icon: "power".to_string(),
                action: ButtonAction::PowerOff,
                command: None,
                confirm: true,
            },
            right: BottomButtonConfig {
                enabled: true,
                label: "Cancel".to_string(),
                icon: "delete".to_string(),
                action: ButtonAction::CancelOrDelete,
                command: None,
                confirm: false,
            },
        }
    }
}

/// Optional circular Liquid Glass corner buttons (iOS Flashlight / Camera style).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CornerButtonsConfig {
    pub enabled: true_bool::TrueBool,
    pub left: BottomButtonConfig,
    pub right: BottomButtonConfig,
}

mod true_bool {
    pub type TrueBool = bool;
}

impl Default for CornerButtonsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            left: BottomButtonConfig {
                enabled: true,
                label: "Suspend".to_string(),
                icon: "moon".to_string(),
                action: ButtonAction::Suspend,
                command: None,
                confirm: false,
            },
            right: BottomButtonConfig {
                enabled: true,
                label: "Display Off".to_string(),
                icon: "screen_off".to_string(),
                action: ButtonAction::ScreenOff,
                command: None,
                confirm: false,
            },
        }
    }
}

impl Config {
    pub fn default_config_path() -> Option<PathBuf> {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            let p = PathBuf::from(xdg).join("niri-ios-lock").join("config.toml");
            return Some(p);
        }
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("niri-ios-lock")
                .join("config.toml")
        })
    }

    pub fn load(explicit_path: Option<&Path>) -> Result<Self> {
        let path = match explicit_path {
            Some(p) => Some(p.to_path_buf()),
            None => Self::default_config_path().filter(|p| p.exists()),
        };

        let mut cfg = if let Some(path) = path {
            let text = fs::read_to_string(&path)
                .with_context(|| format!("failed to read config file {}", path.display()))?;
            toml::from_str::<Config>(&text)
                .with_context(|| format!("failed to parse config file {}", path.display()))?
        } else {
            Config::default()
        };

        cfg.normalize();
        Ok(cfg)
    }

    pub fn normalize(&mut self) {
        self.auth.pin_length = self.auth.pin_length.min(12);
        self.appearance.wallpaper_dim = self.appearance.wallpaper_dim.clamp(0.0, 0.85);
        self.appearance.glass_opacity = self.appearance.glass_opacity.clamp(0.0, 1.0);
        self.appearance.refraction_strength = self.appearance.refraction_strength.clamp(0.0, 1.0);
        self.appearance.scale = self.appearance.scale.clamp(0.5, 2.5);
        self.appearance.blur_radius = self.appearance.blur_radius.min(96);
        self.appearance.clock_blur_radius = self.appearance.clock_blur_radius.min(48);
        if self.auth.pam_service.trim().is_empty() {
            self.auth.pam_service = "login".to_string();
        }
    }

    pub fn to_toml_string(&self) -> Result<String> {
        toml::to_string_pretty(self).context("failed to serialize default config")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_roundtrips_toml() {
        let cfg = Config::default();
        let serialized = cfg.to_toml_string().unwrap();
        let parsed: Config = toml::from_str(&serialized).unwrap();
        assert_eq!(parsed.auth.pin_length, 6);
        assert_eq!(parsed.appearance.glass_style, GlassStyle::Clear);
        assert!(parsed.bottom_buttons.enabled);
        assert!(parsed.corner_buttons.enabled);
    }

    #[test]
    fn normalize_clamps_ranges() {
        let mut cfg = Config::default();
        cfg.auth.pin_length = 99;
        cfg.appearance.glass_opacity = 4.2;
        cfg.appearance.wallpaper_dim = -1.0;
        cfg.appearance.scale = 10.0;
        cfg.auth.pam_service = "   ".into();
        cfg.normalize();
        assert_eq!(cfg.auth.pin_length, 12);
        assert_eq!(cfg.appearance.glass_opacity, 1.0);
        assert_eq!(cfg.appearance.wallpaper_dim, 0.0);
        assert_eq!(cfg.appearance.scale, 2.5);
        assert_eq!(cfg.auth.pam_service, "login");
    }
}
