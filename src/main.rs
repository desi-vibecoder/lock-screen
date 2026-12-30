mod auth;
mod config;
mod font;
mod idle;
mod renderer;
mod state;
mod wallpaper;
mod wayland;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use config::{ButtonStyle, Config, GlassStyle, StartScreen};
use renderer::Renderer;
use state::{LockState, ScreenMode};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use wallpaper::RgbaImage;
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    name = "niri-ios-lock",
    version,
    about = "iOS 27 Liquid Glass PIN lock screen for niri (ext-session-lock-v1)"
)]
struct Cli {
    /// Path to TOML config file (defaults to ~/.config/niri-ios-lock/config.toml).
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,

    /// Fork to background after acquiring ext-session-lock-v1 (for swayidle before-sleep).
    #[arg(short = 'f', long = "daemonize", global = true)]
    daemonize: bool,

    /// Hide bottom buttons below the PIN keypad (Emergency / Cancel-Delete).
    #[arg(long, global = true)]
    no_bottom_buttons: bool,

    /// Hide bottom-corner circular Liquid Glass quick-action buttons.
    #[arg(long, global = true)]
    no_corner_buttons: bool,

    /// Override Liquid Glass opacity (0.0 = crystal clear, 1.0 = tinted frost).
    #[arg(long, global = true)]
    glass_opacity: Option<f32>,

    /// Override wallpaper image path (PNG/JPEG/WebP).
    #[arg(short = 'i', long, global = true)]
    wallpaper: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Lock the current niri session immediately (default action).
    Lock,

    /// Watch compositor inactivity (ext-idle-notify-v1) and resume-from-suspend to spawn the lock screen.
    Watch {
        /// Seconds of inactivity before locking (default: 300).
        #[arg(long, default_value_t = 300)]
        idle_timeout: u64,

        /// Optional seconds of inactivity before powering off monitors via niri.
        #[arg(long)]
        screen_off_timeout: Option<u64>,

        /// Also detect wake-from-suspend via CLOCK_BOOTTIME jump and spawn lock automatically.
        #[arg(long, default_value_t = true)]
        lock_after_suspend: bool,
    },

    /// Render a static PNG preview of the lock screen without locking the session.
    Preview {
        #[arg(short, long, default_value = "preview.png")]
        output: PathBuf,

        #[arg(long, default_value_t = 1920)]
        width: u32,

        #[arg(long, default_value_t = 1080)]
        height: u32,

        /// Render the Clock-only lock screen view instead of the PIN screen.
        #[arg(long)]
        clock: bool,

        /// Number of filled passcode dots to show in preview (0..=12).
        #[arg(long, default_value_t = 3)]
        dots: usize,

        /// Simulate wrong passcode state in preview.
        #[arg(long)]
        wrong: bool,

        /// Simulate highlighted/pressed digit key (0..=9).
        #[arg(long)]
        press_digit: Option<u8>,

        /// Override glass style preset.
        #[arg(long, value_enum)]
        glass_style: Option<CliGlassStyle>,

        /// Use translucent Liquid Glass pill style for bottom keypad buttons.
        #[arg(long)]
        pill_buttons: bool,
    },

    /// Interactively hash a PIN with Argon2id for use in config.toml (`auth.pin_hash`).
    HashPin,

    /// Print the default configuration TOML.
    PrintConfig,
}

#[derive(Copy, Clone, ValueEnum)]
enum CliGlassStyle {
    Clear,
    Tinted,
    Dark,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut cfg = Config::load(cli.config.as_deref())?;
    apply_cli_overrides(&mut cfg, &cli);

    match cli.command.unwrap_or(Commands::Lock) {
        Commands::Lock => wayland::run_lock(cfg, cli.daemonize),
        Commands::Watch {
            idle_timeout,
            screen_off_timeout,
            lock_after_suspend,
        } => idle::run_watch(idle_timeout, screen_off_timeout, lock_after_suspend, cli.config),
        Commands::Preview {
            output,
            width,
            height,
            clock,
            dots,
            wrong,
            press_digit,
            glass_style,
            pill_buttons,
        } => {
            if let Some(style) = glass_style {
                cfg.appearance.glass_style = match style {
                    CliGlassStyle::Clear => GlassStyle::Clear,
                    CliGlassStyle::Tinted => GlassStyle::Tinted,
                    CliGlassStyle::Dark => GlassStyle::Dark,
                };
            }
            if pill_buttons {
                cfg.bottom_buttons.style = ButtonStyle::Pill;
            }
            if clock {
                cfg.appearance.start_screen = StartScreen::Clock;
            }
            cfg.normalize();

            let bg = match &cfg.appearance.wallpaper {
                Some(p) => RgbaImage::load_from_path(p)?,
                None => RgbaImage::generate_ios27_mesh(width, height),
            };
            let mut st = LockState::new(cfg.clone());
            st.fade_in = 1.0;
            st.screen = if clock { ScreenMode::Clock } else { ScreenMode::Pin };
            st.screen_blend = if clock { 0.0 } else { 1.0 };

            if !clock {
                let sample_count = dots.min(cfg.auth.pin_length.max(dots));
                for i in 0..sample_count {
                    st.push_digit((i as u8 + 1) % 10);
                }
                if let Some(d) = press_digit.filter(|&d| d <= 9) {
                    st.digit_pulse[d as usize] = 0.85;
                } else {
                    st.digit_pulse = [0.0; 10];
                }
                st.dot_pop = [0.0; 16];
                if wrong {
                    st.apply_auth_outcome(auth::AuthOutcome::Failure("Incorrect Passcode".into()));
                }
            }

            let mut renderer = Renderer::new(width, height, &bg, &cfg)?;
            renderer.render(&st, true);
            renderer.save_png(&output)?;
            println!("Saved preview to {}", output.display());
            Ok(())
        }
        Commands::HashPin => run_hash_pin(),
        Commands::PrintConfig => {
            print!("{}", Config::default().to_toml_string()?);
            Ok(())
        }
    }
}

fn apply_cli_overrides(cfg: &mut Config, cli: &Cli) {
    if cli.no_bottom_buttons {
        cfg.bottom_buttons.enabled = false;
    }
    if cli.no_corner_buttons {
        cfg.corner_buttons.enabled = false;
    }
    if let Some(op) = cli.glass_opacity {
        cfg.appearance.glass_opacity = op;
    }
    if let Some(ref wp) = cli.wallpaper {
        cfg.appearance.wallpaper = Some(wp.clone());
    }
    cfg.normalize();
}

fn run_hash_pin() -> Result<()> {
    let stdin = io::stdin();
    let is_tty = unsafe { libc::isatty(libc::STDIN_FILENO) == 1 };
    let pin = if is_tty {
        eprint!("Enter PIN to hash: ");
        io::stderr().flush().ok();
        let val = read_password_no_echo()?;
        eprintln!();
        val
    } else {
        let mut line = Zeroizing::new(String::new());
        stdin.lock().read_line(&mut line).context("failed to read PIN from stdin")?;
        Zeroizing::new(line.trim_end_matches(&['\r', '\n'][..]).to_string())
    };
    let hash = auth::hash_pin(&pin)?;
    println!("{hash}");
    Ok(())
}

fn read_password_no_echo() -> Result<Zeroizing<String>> {
    let mut old_tio = std::mem::MaybeUninit::<libc::termios>::uninit();
    if unsafe { libc::tcgetattr(libc::STDIN_FILENO, old_tio.as_mut_ptr()) } != 0 {
        anyhow::bail!("tcgetattr failed");
    }
    let old_tio = unsafe { old_tio.assume_init() };
    let mut new_tio = old_tio;
    new_tio.c_lflag &= !libc::ECHO;
    if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &new_tio) } != 0 {
        anyhow::bail!("tcsetattr failed");
    }
    let mut buf = Zeroizing::new(String::new());
    let read_res = io::stdin().read_line(&mut buf);
    unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &old_tio) };
    read_res?;
    Ok(Zeroizing::new(buf.trim_end_matches(&['\r', '\n'][..]).to_string()))
}
