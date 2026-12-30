use crate::config::{ButtonAction, BottomButtonConfig, Config};
use crate::renderer::Renderer;
use crate::state::{HitTarget, LockState, ScreenMode};
use crate::wallpaper::RgbaImage;
use anyhow::{anyhow, Context, Result};
use memmap2::MmapMut;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs::{self, File};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_keyboard::{self, KeyState, WlKeyboard},
    wl_output::{self, WlOutput},
    wl_pointer::{self, ButtonState, WlPointer},
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
    wl_touch::{self, WlTouch},
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};
use xkbcommon::xkb;

struct ShmSlot {
    _file: File,
    mmap: MmapMut,
    pool: WlShmPool,
    buffer: WlBuffer,
    width: u32,
    height: u32,
    busy: bool,
}

impl ShmSlot {
    fn create(shm: &WlShm, width: u32, height: u32, qh: &QueueHandle<AppState>) -> Result<Self> {
        let size = (width as usize) * (height as usize) * 4;
        let file = create_shm_file(size)?;
        let mmap = unsafe { MmapMut::map_mut(&file)? };
        let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            (width * 4) as i32,
            Format::Argb8888,
            qh,
            BufferTag,
        );
        Ok(Self {
            _file: file,
            mmap,
            pool,
            buffer,
            width,
            height,
            busy: false,
        })
    }
}

impl Drop for ShmSlot {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

#[derive(Clone, Copy)]
struct BufferTag;

struct OutputInfo {
    wl_output: WlOutput,
    scale: i32,
    surface: Option<WlSurface>,
    lock_surface: Option<ExtSessionLockSurfaceV1>,
    width: u32,
    height: u32,
    configured: bool,
    frame_pending: bool,
    slots: [Option<ShmSlot>; 2],
    renderer: Option<Renderer>,
}

impl OutputInfo {
    fn destroy_lock_resources(&mut self) {
        self.slots = [None, None];
        if let Some(ls) = self.lock_surface.take() {
            ls.destroy();
        }
        if let Some(s) = self.surface.take() {
            s.destroy();
        }
        self.configured = false;
        self.frame_pending = false;
    }
}

struct ScreencopyCapture {
    frame: ZwlrScreencopyFrameV1,
    width: u32,
    height: u32,
    stride: u32,
    format: Option<Format>,
    file: Option<File>,
    mmap: Option<MmapMut>,
    pool: Option<WlShmPool>,
    buffer: Option<WlBuffer>,
    done: bool,
    failed: bool,
    image: Option<RgbaImage>,
}

impl Drop for ScreencopyCapture {
    fn drop(&mut self) {
        if let Some(b) = self.buffer.take() {
            b.destroy();
        }
        if let Some(p) = self.pool.take() {
            p.destroy();
        }
        self.frame.destroy();
    }
}

struct AppState {
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    seat: Option<WlSeat>,
    lock_manager: Option<ExtSessionLockManagerV1>,
    screencopy_manager: Option<ZwlrScreencopyManagerV1>,
    session_lock: Option<ExtSessionLockV1>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    touch: Option<WlTouch>,
    xkb_ctx: xkb::Context,
    xkb_keymap: Option<xkb::Keymap>,
    xkb_state: Option<xkb::State>,
    outputs: HashMap<u32, OutputInfo>,
    primary_output_id: Option<u32>,
    focused_output_id: Option<u32>,
    surface_to_output: HashMap<wayland_client::backend::ObjectId, u32>,
    locked: bool,
    finished: bool,
    lock_state: LockState,
    base_wallpaper: RgbaImage,
    screencopy: Option<ScreencopyCapture>,
    needs_redraw: bool,
    repeat_rate: i32,
    repeat_delay: i32,
    repeat_key: Option<(u32, Instant, bool)>,
    readiness_fd: Option<OwnedFd>,
}

impl AppState {
    fn new(config: Config, readiness_fd: Option<OwnedFd>) -> Self {
        let base_wallpaper = load_configured_or_default_wallpaper(&config, 1920, 1080);
        Self {
            compositor: None,
            shm: None,
            seat: None,
            lock_manager: None,
            screencopy_manager: None,
            session_lock: None,
            keyboard: None,
            pointer: None,
            touch: None,
            xkb_ctx: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            xkb_keymap: None,
            xkb_state: None,
            outputs: HashMap::new(),
            primary_output_id: None,
            focused_output_id: None,
            surface_to_output: HashMap::new(),
            locked: false,
            finished: false,
            lock_state: LockState::new(config),
            base_wallpaper,
            screencopy: None,
            needs_redraw: true,
            repeat_rate: 25,
            repeat_delay: 450,
            repeat_key: None,
            readiness_fd,
        }
    }

    fn signal_ready(&mut self) {
        if let Some(fd) = self.readiness_fd.take() {
            let b = [1u8];
            unsafe {
                let _ = libc::write(fd.as_raw_fd(), b.as_ptr() as *const libc::c_void, 1);
            }
        }
    }

    fn ensure_lock_surfaces(&mut self, qh: &QueueHandle<Self>) {
        let (Some(compositor), Some(session_lock)) = (self.compositor.clone(), self.session_lock.clone()) else {
            return;
        };
        let ids: Vec<u32> = self.outputs.keys().copied().collect();
        for id in ids {
            let Some(out) = self.outputs.get_mut(&id) else {
                continue;
            };
            if out.lock_surface.is_some() {
                continue;
            }
            let surface = compositor.create_surface(qh, ());
            let lock_surface = session_lock.get_lock_surface(&surface, &out.wl_output, qh, id);
            self.surface_to_output.insert(surface.id(), id);
            out.surface = Some(surface);
            out.lock_surface = Some(lock_surface);
        }
    }

    fn render_all(&mut self, qh: &QueueHandle<Self>) {
        let Some(shm) = self.shm.clone() else {
            return;
        };
        let primary_only = self.lock_state.config.appearance.primary_output_only;
        let active_id = self.focused_output_id.or(self.primary_output_id);
        let ids: Vec<u32> = self.outputs.keys().copied().collect();

        for id in ids {
            let show_keypad = !primary_only || active_id == Some(id);
            let Some(out) = self.outputs.get_mut(&id) else {
                continue;
            };
            if !out.configured || out.frame_pending || out.width == 0 || out.height == 0 {
                continue;
            }
            let (Some(surface), phys_w, phys_h, scale) = (
                out.surface.clone(),
                out.width.saturating_mul(out.scale.max(1) as u32),
                out.height.saturating_mul(out.scale.max(1) as u32),
                out.scale.max(1),
            ) else {
                continue;
            };

            if out.renderer.is_none() {
                match Renderer::new(phys_w, phys_h, &self.base_wallpaper, &self.lock_state.config) {
                    Ok(r) => out.renderer = Some(r),
                    Err(e) => {
                        eprintln!("niri-ios-lock: renderer init failed: {e}");
                        continue;
                    }
                }
            } else if let Some(r) = out.renderer.as_mut() {
                r.resize(phys_w, phys_h, &self.base_wallpaper, &self.lock_state.config);
            }

            let slot_idx = if out.slots[0].as_ref().map(|s| !s.busy).unwrap_or(true) {
                0
            } else if out.slots[1].as_ref().map(|s| !s.busy).unwrap_or(true) {
                1
            } else {
                continue;
            };

            let recreate = out.slots[slot_idx]
                .as_ref()
                .map(|s| s.width != phys_w || s.height != phys_h)
                .unwrap_or(true);
            if recreate {
                match ShmSlot::create(&shm, phys_w, phys_h, qh) {
                    Ok(slot) => out.slots[slot_idx] = Some(slot),
                    Err(e) => {
                        eprintln!("niri-ios-lock: shm buffer create failed: {e}");
                        continue;
                    }
                }
            }

            let (Some(renderer), Some(slot)) = (out.renderer.as_mut(), out.slots[slot_idx].as_mut()) else {
                continue;
            };
            renderer.render(&self.lock_state, show_keypad);
            renderer.write_argb8888(&mut slot.mmap);
            slot.busy = true;

            surface.set_buffer_scale(scale);
            surface.attach(Some(&slot.buffer), 0, 0);
            surface.damage_buffer(0, 0, phys_w as i32, phys_h as i32);
            surface.frame(qh, id);
            surface.commit();
            out.frame_pending = true;
        }
        self.needs_redraw = false;
    }

    fn handle_button_target(&mut self, target: HitTarget) {
        self.lock_state.pressed = Some((target, Instant::now()));
        self.needs_redraw = true;

        match target {
            HitTarget::Digit(d) => {
                if self.lock_state.push_digit(d) {
                    self.lock_state.submit();
                }
            }
            HitTarget::ClockPrompt => {
                self.lock_state.screen = ScreenMode::Pin;
            }
            HitTarget::BottomLeft => {
                let btn = self.lock_state.config.bottom_buttons.left.clone();
                self.execute_button(target, &btn);
            }
            HitTarget::BottomRight => {
                let btn = self.lock_state.config.bottom_buttons.right.clone();
                self.execute_button(target, &btn);
            }
            HitTarget::CornerLeft => {
                let btn = self.lock_state.config.corner_buttons.left.clone();
                self.execute_button(target, &btn);
            }
            HitTarget::CornerRight => {
                let btn = self.lock_state.config.corner_buttons.right.clone();
                self.execute_button(target, &btn);
            }
        }
    }

    fn execute_button(&mut self, target: HitTarget, btn: &BottomButtonConfig) {
        let needs_confirm = btn.confirm
            || matches!(btn.action, ButtonAction::PowerOff | ButtonAction::Reboot);
        if needs_confirm {
            let confirmed = matches!(
                self.lock_state.pending_confirm,
                Some((prev, since)) if prev == target && since.elapsed() < Duration::from_secs(3)
            );
            if !confirmed {
                self.lock_state.pending_confirm = Some((target, Instant::now()));
                self.lock_state
                    .set_toast(format!("Tap again to {}", btn.label.to_lowercase()));
                return;
            }
            self.lock_state.pending_confirm = None;
        }

        match btn.action {
            ButtonAction::None => {}
            ButtonAction::CancelOrDelete => {
                if self.lock_state.is_empty() {
                    self.lock_state.screen = ScreenMode::Clock;
                } else {
                    self.lock_state.backspace();
                }
            }
            ButtonAction::Delete => self.lock_state.backspace(),
            ButtonAction::Clear => self.lock_state.clear_input(),
            ButtonAction::ToggleClock => {
                self.lock_state.screen = match self.lock_state.screen {
                    ScreenMode::Pin => ScreenMode::Clock,
                    ScreenMode::Clock => ScreenMode::Pin,
                };
            }
            ButtonAction::Suspend => {
                self.lock_state.set_toast("Suspending…");
                spawn_detached("systemctl suspend");
            }
            ButtonAction::ScreenOff => {
                spawn_detached("niri msg action power-off-monitors");
            }
            ButtonAction::Hibernate => {
                self.lock_state.set_toast("Hibernating…");
                spawn_detached("systemctl hibernate");
            }
            ButtonAction::PowerOff => {
                self.lock_state.set_toast("Powering off…");
                spawn_detached("systemctl poweroff");
            }
            ButtonAction::Reboot => {
                self.lock_state.set_toast("Rebooting…");
                spawn_detached("systemctl reboot");
            }
            ButtonAction::Command => {
                if let Some(cmd) = &btn.command {
                    spawn_detached(cmd);
                }
            }
        }
    }

    fn process_key(&mut self, keycode: u32) {
        let Some(ref mut xkb_state) = self.xkb_state else {
            return;
        };
        let keysym = xkb_state.key_get_one_sym(keycode.into());
        self.lock_state.caps_lock =
            xkb_state.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED);

        let sym_raw = keysym.raw();
        if sym_raw == xkb::keysyms::KEY_BackSpace {
            self.lock_state.backspace();
            self.needs_redraw = true;
            return;
        }
        if sym_raw == xkb::keysyms::KEY_Escape {
            self.lock_state.handle_escape();
            self.needs_redraw = true;
            return;
        }
        if sym_raw == xkb::keysyms::KEY_Return || sym_raw == xkb::keysyms::KEY_KP_Enter {
            if self.lock_state.screen == ScreenMode::Clock {
                self.lock_state.screen = ScreenMode::Pin;
            } else {
                self.lock_state.submit();
            }
            self.needs_redraw = true;
            return;
        }
        if sym_raw == xkb::keysyms::KEY_Delete {
            self.lock_state.clear_input();
            self.needs_redraw = true;
            return;
        }

        let utf8 = xkb_state.key_get_utf8(keycode.into());
        if !utf8.is_empty() {
            for ch in utf8.chars() {
                if ch == ' ' && self.lock_state.screen == ScreenMode::Clock {
                    self.lock_state.screen = ScreenMode::Pin;
                    self.needs_redraw = true;
                    continue;
                }
                let submit = self.lock_state.push_char(ch);
                self.needs_redraw = true;
                if submit {
                    self.lock_state.submit();
                }
            }
        }
    }

    fn pointer_to_scaled(&self, x: f64, y: f64) -> (f64, f64) {
        let scale = self
            .focused_output_id
            .or(self.primary_output_id)
            .and_then(|id| self.outputs.get(&id))
            .map(|o| o.scale.max(1) as f64)
            .unwrap_or(1.0);
        (x * scale, y * scale)
    }

    fn current_hit(&self, sx: f64, sy: f64) -> Option<HitTarget> {
        let id = self.focused_output_id.or(self.primary_output_id)?;
        let out = self.outputs.get(&id)?;
        let renderer = out.renderer.as_ref()?;
        renderer
            .layout
            .hit_test(sx, sy, self.lock_state.screen == ScreenMode::Pin)
    }
}

pub fn run_lock(config: Config, daemonize: bool) -> Result<()> {
    // Fork BEFORE creating any Wayland connection or background threads when --daemonize is passed.
    let readiness_fd = if daemonize {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(anyhow!("pipe() failed"));
        }
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
            }
            return Err(anyhow!("fork() failed"));
        }
        if pid > 0 {
            // Parent waits until child receives `ext_session_lock_v1.locked` so suspend never races.
            unsafe { libc::close(fds[1]) };
            let mut byte = [0u8; 1];
            let n = unsafe {
                libc::read(fds[0], byte.as_mut_ptr() as *mut libc::c_void, 1)
            };
            unsafe { libc::close(fds[0]) };
            if n == 1 && byte[0] == 1 {
                return Ok(());
            }
            return Err(anyhow!("lock screen failed to acquire session lock"));
        }
        unsafe {
            libc::close(fds[0]);
            libc::setsid();
        }
        Some(unsafe { OwnedFd::from_raw_fd(fds[1]) })
    } else {
        None
    };

    let _pid_guard = PidGuard::acquire();

    let conn = Connection::connect_to_env()
        .context("failed to connect to Wayland display (is niri running?)")?;
    let display = conn.display();
    let mut event_queue = conn.new_event_queue();
    let qh = event_queue.handle();

    let mut state = AppState::new(config, readiness_fd);
    let _registry = display.get_registry(&qh, ());

    // Initial roundtrip discovers compositor, shm, seat, outputs, session lock manager, screencopy.
    event_queue.roundtrip(&mut state)?;
    event_queue.roundtrip(&mut state)?;

    let lock_manager = state
        .lock_manager
        .clone()
        .ok_or_else(|| anyhow!("compositor does not support ext-session-lock-v1"))?;
    if state.compositor.is_none() || state.shm.is_none() {
        return Err(anyhow!("missing required Wayland globals (wl_compositor/wl_shm)"));
    }

    // Optional live desktop capture via zwlr_screencopy_manager_v1 ONLY when no wallpaper is configured.
    if state.lock_state.config.appearance.wallpaper.is_none()
        && state.lock_state.config.appearance.screencopy
    {
        if let (Some(sc_mgr), Some(primary_id)) =
            (state.screencopy_manager.clone(), state.primary_output_id)
        {
            if let Some(out) = state.outputs.get(&primary_id) {
                let frame = sc_mgr.capture_output(0, &out.wl_output, &qh, ());
                state.screencopy = Some(ScreencopyCapture {
                    frame,
                    width: 0,
                    height: 0,
                    stride: 0,
                    format: None,
                    file: None,
                    mmap: None,
                    pool: None,
                    buffer: None,
                    done: false,
                    failed: false,
                    image: None,
                });
                let deadline = Instant::now() + Duration::from_millis(600);
                while Instant::now() < deadline {
                    event_queue.roundtrip(&mut state)?;
                    if let Some(cap) = &state.screencopy {
                        if cap.done || cap.failed {
                            break;
                        }
                    }
                }
                if let Some(mut cap) = state.screencopy.take() {
                    if let Some(img) = cap.image.take() {
                        state.base_wallpaper = img;
                    }
                }
            }
        }
    }

    // Acquire the secure compositor session lock!
    let session_lock = lock_manager.lock(&qh, ());
    state.session_lock = Some(session_lock);
    state.ensure_lock_surfaces(&qh);
    conn.flush()?;

    // Main poll-driven event loop.
    loop {
        if state.finished {
            return Err(anyhow!("session lock finished/rejected by compositor"));
        }

        // Dispatch pending buffered events.
        event_queue.dispatch_pending(&mut state)?;

        // Key repeat timer (e.g. holding BackSpace).
        if let Some((key, next_at, repeating)) = state.repeat_key {
            if Instant::now() >= next_at && state.repeat_rate > 0 {
                state.process_key(key);
                let interval = Duration::from_millis((1000 / state.repeat_rate.max(1)) as u64);
                state.repeat_key = Some((key, Instant::now() + interval, true));
                let _ = repeating;
            }
        }

        if state.lock_state.tick() {
            state.needs_redraw = true;
        }

        if state.lock_state.is_ready_to_exit() {
            if let Some(lock) = state.session_lock.take() {
                lock.unlock_and_destroy();
            }
            for out in state.outputs.values_mut() {
                out.destroy_lock_resources();
            }
            let _ = conn.flush();
            let _ = event_queue.roundtrip(&mut state);
            return Ok(());
        }

        if state.needs_redraw {
            state.render_all(&qh);
        }
        conn.flush()?;

        // Poll Wayland socket cleanly with adaptive framerate sleep.
        let timeout_ms = if state.lock_state.is_animating() || state.repeat_key.is_some() {
            16
        } else {
            400
        };

        if let Some(guard) = conn.prepare_read() {
            let mut pfd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
    }
}

fn load_configured_or_default_wallpaper(config: &Config, fallback_w: u32, fallback_h: u32) -> RgbaImage {
    if let Some(path) = &config.appearance.wallpaper {
        match RgbaImage::load_from_path(path) {
            Ok(img) => return img,
            Err(e) => eprintln!("niri-ios-lock: wallpaper load warning: {e}"),
        }
    }
    RgbaImage::generate_ios27_mesh(fallback_w, fallback_h)
}

fn create_shm_file(size: usize) -> Result<File> {
    let name = CString::new("niri-ios-lock-shm").unwrap();
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    let file = if fd >= 0 {
        unsafe { File::from_raw_fd(fd) }
    } else {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = dir.join(format!("niri-ios-lock-shm-{}", std::process::id()));
        let f = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)?;
        let _ = fs::remove_file(&path);
        f
    };
    file.set_len(size as u64)?;
    Ok(file)
}

fn spawn_detached(cmd: &str) {
    let _ = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn lock_pid_path() -> std::path::PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join("niri-ios-lock.pid")
}

struct PidGuard(std::path::PathBuf);

impl PidGuard {
    fn acquire() -> Self {
        let path = lock_pid_path();
        let _ = fs::write(&path, std::process::id().to_string());
        Self(path)
    }
}

impl Drop for PidGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

// --- Wayland Dispatch implementations ---

impl Dispatch<WlRegistry, ()> for AppState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(registry.bind::<WlCompositor, _, _>(name, version.min(5), qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind::<WlShm, _, _>(name, version.min(1), qh, ()));
                }
                "wl_seat" => {
                    state.seat = Some(registry.bind::<WlSeat, _, _>(name, version.min(7), qh, ()));
                }
                "ext_session_lock_manager_v1" => {
                    state.lock_manager =
                        Some(registry.bind::<ExtSessionLockManagerV1, _, _>(name, version.min(1), qh, ()));
                }
                "zwlr_screencopy_manager_v1" => {
                    state.screencopy_manager =
                        Some(registry.bind::<ZwlrScreencopyManagerV1, _, _>(name, version.min(3), qh, ()));
                }
                "wl_output" => {
                    let wl_output = registry.bind::<WlOutput, _, _>(name, version.min(3), qh, name);
                    if state.primary_output_id.is_none() {
                        state.primary_output_id = Some(name);
                    }
                    state.outputs.insert(
                        name,
                        OutputInfo {
                            wl_output,
                            scale: 1,
                            surface: None,
                            lock_surface: None,
                            width: 0,
                            height: 0,
                            configured: false,
                            frame_pending: false,
                            slots: [None, None],
                            renderer: None,
                        },
                    );
                    if state.session_lock.is_some() {
                        state.ensure_lock_surfaces(qh);
                    }
                }
                _ => {}
            }
        } else if let wl_registry::Event::GlobalRemove { name } = event {
            if let Some(mut out) = state.outputs.remove(&name) {
                if let Some(s) = &out.surface {
                    state.surface_to_output.remove(&s.id());
                }
                out.destroy_lock_resources();
                out.wl_output.release();
            }
            if state.primary_output_id == Some(name) {
                state.primary_output_id = state.outputs.keys().next().copied();
            }
            if state.focused_output_id == Some(name) {
                state.focused_output_id = None;
            }
        }
    }
}

impl Dispatch<WlCompositor, ()> for AppState {
    fn event(_: &mut Self, _: &WlCompositor, _: wayland_client::protocol::wl_compositor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSurface, ()> for AppState {
    fn event(_: &mut Self, _: &WlSurface, _: wayland_client::protocol::wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlShm, ()> for AppState {
    fn event(_: &mut Self, _: &WlShm, _: wayland_client::protocol::wl_shm::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlShmPool, ()> for AppState {
    fn event(_: &mut Self, _: &WlShmPool, _: wayland_client::protocol::wl_shm_pool::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlBuffer, BufferTag> for AppState {
    fn event(state: &mut Self, buffer: &WlBuffer, event: wayland_client::protocol::wl_buffer::Event, _: &BufferTag, _: &Connection, _: &QueueHandle<Self>) {
        if let wayland_client::protocol::wl_buffer::Event::Release = event {
            for out in state.outputs.values_mut() {
                for slot in out.slots.iter_mut().flatten() {
                    if &slot.buffer == buffer {
                        slot.busy = false;
                    }
                }
            }
        }
    }
}

impl Dispatch<WlBuffer, ()> for AppState {
    fn event(_: &mut Self, _: &WlBuffer, _: wayland_client::protocol::wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlOutput, u32> for AppState {
    fn event(state: &mut Self, _: &WlOutput, event: wl_output::Event, &id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Scale { factor } = event {
            if let Some(out) = state.outputs.get_mut(&id) {
                out.scale = factor.max(1);
                state.needs_redraw = true;
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for AppState {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event {
            if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Touch) && state.touch.is_none() {
                state.touch = Some(seat.get_touch(qh, ()));
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for AppState {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                let keymap = unsafe {
                    xkb::Keymap::new_from_fd(
                        &state.xkb_ctx,
                        fd,
                        size as usize,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    )
                };
                if let Ok(Some(km)) = keymap {
                    state.xkb_state = Some(xkb::State::new(&km));
                    state.xkb_keymap = Some(km);
                }
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(ref mut xs) = state.xkb_state {
                    xs.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                    state.lock_state.caps_lock =
                        xs.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED);
                    state.needs_redraw = true;
                }
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                state.repeat_rate = rate;
                state.repeat_delay = delay;
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(ks), .. } => {
                let keycode = key + 8;
                match ks {
                    KeyState::Pressed => {
                        state.process_key(keycode);
                        if state.repeat_rate > 0 {
                            let repeats = state
                                .xkb_keymap
                                .as_ref()
                                .map(|km| km.key_repeats(keycode.into()))
                                .unwrap_or(false);
                            if repeats {
                                state.repeat_key = Some((
                                    keycode,
                                    Instant::now() + Duration::from_millis(state.repeat_delay.max(150) as u64),
                                    false,
                                ));
                            }
                        }
                    }
                    KeyState::Released => {
                        if matches!(state.repeat_key, Some((k, _, _)) if k == keycode) {
                            state.repeat_key = None;
                        }
                    }
                    _ => {}
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                state.repeat_key = None;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for AppState {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { surface, surface_x, surface_y, .. } => {
                if let Some(&id) = state.surface_to_output.get(&surface.id()) {
                    state.focused_output_id = Some(id);
                }
                let (sx, sy) = state.pointer_to_scaled(surface_x, surface_y);
                state.lock_state.pointer_pos = (sx, sy);
                state.lock_state.hovered = state.current_hit(sx, sy);
                state.needs_redraw = true;
            }
            wl_pointer::Event::Leave { .. } => {
                state.lock_state.hovered = None;
                state.needs_redraw = true;
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                let (sx, sy) = state.pointer_to_scaled(surface_x, surface_y);
                state.lock_state.pointer_pos = (sx, sy);
                let hit = state.current_hit(sx, sy);
                if hit != state.lock_state.hovered {
                    state.lock_state.hovered = hit;
                    state.needs_redraw = true;
                }
            }
            wl_pointer::Event::Button { button: 272, state: WEnum::Value(ButtonState::Pressed), .. } => {
                let (sx, sy) = state.lock_state.pointer_pos;
                if let Some(target) = state.current_hit(sx, sy) {
                    state.handle_button_target(target);
                } else if state.lock_state.screen == ScreenMode::Clock {
                    state.lock_state.screen = ScreenMode::Pin;
                    state.needs_redraw = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for AppState {
    fn event(state: &mut Self, _: &WlTouch, event: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_touch::Event::Down { surface, x, y, .. } = event {
            if let Some(&id) = state.surface_to_output.get(&surface.id()) {
                state.focused_output_id = Some(id);
            }
            let (sx, sy) = state.pointer_to_scaled(x, y);
            if let Some(target) = state.current_hit(sx, sy) {
                state.handle_button_target(target);
            } else if state.lock_state.screen == ScreenMode::Clock {
                state.lock_state.screen = ScreenMode::Pin;
                state.needs_redraw = true;
            }
        }
    }
}

impl Dispatch<WlCallback, u32> for AppState {
    fn event(state: &mut Self, _: &WlCallback, event: wl_callback::Event, &id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_callback::Event::Done { .. } = event {
            if let Some(out) = state.outputs.get_mut(&id) {
                out.frame_pending = false;
            }
            if state.lock_state.is_animating() {
                state.needs_redraw = true;
            }
        }
    }
}

impl Dispatch<ExtSessionLockManagerV1, ()> for AppState {
    fn event(_: &mut Self, _: &ExtSessionLockManagerV1, _: wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ExtSessionLockV1, ()> for AppState {
    fn event(state: &mut Self, _: &ExtSessionLockV1, event: ext_session_lock_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_session_lock_v1::Event::Locked => {
                state.locked = true;
                state.signal_ready();
                state.needs_redraw = true;
            }
            ext_session_lock_v1::Event::Finished => {
                state.finished = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, u32> for AppState {
    fn event(state: &mut Self, surface: &ExtSessionLockSurfaceV1, event: ext_session_lock_surface_v1::Event, &id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let ext_session_lock_surface_v1::Event::Configure { serial, width, height } = event {
            surface.ack_configure(serial);
            if let Some(out) = state.outputs.get_mut(&id) {
                out.width = width;
                out.height = height;
                out.configured = true;
                state.needs_redraw = true;
            }
        }
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for AppState {
    fn event(_: &mut Self, _: &ZwlrScreencopyManagerV1, _: wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for AppState {
    fn event(state: &mut Self, frame: &ZwlrScreencopyFrameV1, event: zwlr_screencopy_frame_v1::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let Some(shm) = state.shm.clone() else {
            return;
        };
        let Some(cap) = state.screencopy.as_mut() else {
            return;
        };
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer { format: WEnum::Value(fmt), width, height, stride } => {
                cap.width = width;
                cap.height = height;
                cap.stride = stride;
                cap.format = Some(fmt);
                let size = (stride as usize) * (height as usize);
                if let Ok(file) = create_shm_file(size) {
                    if let Ok(mmap) = unsafe { MmapMut::map_mut(&file) } {
                        let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
                        let buf = pool.create_buffer(0, width as i32, height as i32, stride as i32, fmt, qh, ());
                        frame.copy(&buf);
                        cap.file = Some(file);
                        cap.mmap = Some(mmap);
                        cap.pool = Some(pool);
                        cap.buffer = Some(buf);
                    } else {
                        cap.failed = true;
                    }
                } else {
                    cap.failed = true;
                }
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                if let (Some(mmap), Some(fmt)) = (&cap.mmap, cap.format) {
                    let w = cap.width;
                    let h = cap.height;
                    let stride = cap.stride as usize;
                    let mut rgba = vec![255u8; (w as usize) * (h as usize) * 4];
                    for y in 0..h as usize {
                        for x in 0..w as usize {
                            let si = y * stride + x * 4;
                            let di = (y * w as usize + x) * 4;
                            if si + 3 >= mmap.len() {
                                continue;
                            }
                            match fmt {
                                Format::Xrgb8888 | Format::Argb8888 => {
                                    rgba[di] = mmap[si + 2];
                                    rgba[di + 1] = mmap[si + 1];
                                    rgba[di + 2] = mmap[si];
                                }
                                Format::Xbgr8888 | Format::Abgr8888 => {
                                    rgba[di] = mmap[si];
                                    rgba[di + 1] = mmap[si + 1];
                                    rgba[di + 2] = mmap[si + 2];
                                }
                                _ => {
                                    cap.failed = true;
                                    return;
                                }
                            }
                        }
                    }
                    cap.image = Some(RgbaImage::from_raw(w, h, rgba));
                    cap.done = true;
                } else {
                    cap.failed = true;
                }
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                cap.failed = true;
            }
            _ => {}
        }
    }
}
