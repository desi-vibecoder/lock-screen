# niri-ios-lock

An **iOS 27 Liquid Glass** PIN lock screen written in Rust for **niri** (Wayland `ext-session-lock-v1`).

## Previews

| Clear Liquid Glass | Ultra Dark + Pill Buttons |
| :---: | :---: |
| ![Clear Liquid Glass preview](assets/preview-clear.png) | ![Ultra Dark Liquid Glass preview](assets/preview-dark.png) |

| Minimal (Bottom & Corner Buttons Off) | Clock View (`start_screen = "clock"`) |
| :---: | :---: |
| ![Minimal preview](assets/preview-minimal.png) | ![Clock view preview](assets/preview-clock.png) |

## Features

- **Authentic iOS 27 Liquid Glass rendering** (pure Rust `tiny-skia` + CPU optical pipeline):
  - Real convex **background refraction / lensing** inside every circular keypad and corner glass button
  - Subtle **chromatic prism dispersion** along the outer bevel rim
  - Directional **Fresnel specular rim lighting** (top-left primary + bottom-right cool caustic bounce + wet top sheen + soft drop shadow)
  - Continuous **`glass_opacity` slider** (`0.0` crystal clear → `1.0` dense frosted tint) with **`clear`**, **`tinted`**, and **`dark`** (Ultra Dark Liquid Glass) presets
  - Built-in procedural iOS 27 aurora mesh wallpaper fallback (plus PNG/JPEG/WebP wallpaper or live `zwlr_screencopy_manager_v1` capture)
- **Full Wayland session security**:
  - Uses **`ext-session-lock-v1`** (never layer-shell overlays), locking all monitors cleanly with HiDPI scaling and hotplug handling
  - Supports **PAM** (system login password, including alphanumeric dynamic capsule morphing) **or** a dedicated **Argon2id numeric PIN** (`niri-ios-lock hash-pin`) **or** `pin_or_pam`
  - **Zeroized** passcode buffers (`zeroize`) and exponential **lockout backoff** (5s, 10s, 20s, … capped at 300s)
  - Race-free **`--daemonize` (`-f`)** flag that waits for `ext_session_lock_v1.locked` confirmation before exiting (ideal for `swayidle before-sleep`)
- **Optional bottom buttons** (fully configurable & toggleable):
  - **Keypad bottom row** (`[bottom_buttons]`): left button (default `Power` with two-tap confirm; easily renamed to `Emergency` or `Suspend`) & right button (default `Cancel` → auto-switches to `Delete` when digits exist); supports `text` (classic iOS) or `pill` (Liquid Glass capsule) styling
  - **Corner glass circles** (`[corner_buttons]`): classic iOS Flashlight/Camera positions mapped to Linux actions (`suspend`, `screen_off`, `power_off`, `reboot`, `hibernate`, `toggle_clock`, or arbitrary `command`) with optional two-tap confirmation for destructive actions
  - Hide either set anytime with `--no-bottom-buttons`, `--no-corner-buttons`, or in `config.toml`
- **Inactivity & suspend integration**:
  - Ready-to-paste `swayidle` config (recommended for zero-flash *pre-sleep* locking)
  - Built-in `niri-ios-lock watch` daemon using `ext-idle-notify-v1` + `CLOCK_BOOTTIME` wake-from-suspend detection (zero external daemon required!)

## System Dependencies

Install Wayland, XKB, and PAM development headers before compiling:

- **Arch Linux**: `sudo pacman -S wayland libxkbcommon pam pkgconf`
- **Fedora**: `sudo dnf install wayland-devel libxkbcommon-devel pam-devel pkgconf-pkg-config`
- **Ubuntu / Debian**: `sudo apt install libwayland-dev libxkbcommon-dev libpam0g-dev pkg-config`

## Build & Install

```bash
chmod +x install.sh
./install.sh
```

## Setup on niri (Suspend + Inactivity)

### Option A — `swayidle` (Recommended: locks *before* suspend)

Add to `~/.config/niri/config.kdl` (see [`configs/niri-snippet.kdl`](configs/niri-snippet.kdl)):

```kdl
spawn-at-startup "swayidle" "-w" \
    "timeout" "300" "niri-ios-lock lock --daemonize" \
    "timeout" "360" "niri msg action power-off-monitors" \
    "resume" "niri msg action power-on-monitors" \
    "before-sleep" "niri-ios-lock lock --daemonize" \
    "lock" "niri-ios-lock lock --daemonize"

binds {
    Mod+Alt+L { spawn "niri-ios-lock" "lock"; }
}
```

### Option B — Built-in watcher (No `swayidle` needed)

Uses `ext-idle-notify-v1` for inactivity and detects suspend wake-up via `CLOCK_BOOTTIME - CLOCK_MONOTONIC` jump:

```kdl
spawn-at-startup "niri-ios-lock" "watch" "--idle-timeout" "300" "--screen-off-timeout" "360"
```

Or enable the systemd user unit in [`configs/niri-ios-lock-idle.service`](configs/niri-ios-lock-idle.service):

```bash
mkdir -p ~/.config/systemd/user
cp configs/niri-ios-lock-idle.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user add-wants niri.service niri-ios-lock-idle.service
```

## Optional Dedicated Numeric PIN

By default `auth.mode = "pam"` uses your Linux login password (`pam_service = "login"`). To unlock with a 4- or 6-digit numeric PIN:

```bash
niri-ios-lock hash-pin
```

Paste the generated `$argon2id$...` hash into `~/.config/niri-ios-lock/config.toml` (keep file mode `0600`):

```toml
[auth]
mode = "pin"        # or "pin_or_pam" to allow your system password as fallback
pin_length = 6
pin_hash = "$argon2id$..."
```

> **Note:** For strongest security, keep `auth.mode = "pam"` or use `"pin_or_pam"` with a non-trivial PIN; failed attempts trigger exponential lockout (`5s → 10s → 20s → … → 300s`).

## Preview Without Locking

```bash
niri-ios-lock preview --output preview.png --dots 3
niri-ios-lock preview --output preview-dark.png --glass-style dark --glass-opacity 0.55 --pill-buttons --press-digit 5
niri-ios-lock preview --output preview-clock.png --clock
niri-ios-lock preview --output preview-minimal.png --no-bottom-buttons --no-corner-buttons
```

## Controls

- **0–9 / Numpad**: Enter digits (auto-submits at `pin_length` if `auto_submit = true`)
- **Any printable key** (in `pam` / `pin_or_pam` mode): Smoothly expands into a Liquid Glass password pill
- **Backspace**: Delete last character
- **Delete**: Clear input
- **Escape**: Clear input (or return to Clock view if `start_screen = "clock"`)
- **Enter**: Submit immediately
- **Mouse / Touch**: Click keypad circles, optional bottom buttons, or corner glass quick-action circles
