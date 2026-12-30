use crate::wayland::lock_pid_path;
use anyhow::{anyhow, Context, Result};
use std::fs;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use wayland_client::protocol::{
    wl_registry::{self, WlRegistry},
    wl_seat::WlSeat,
};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

struct IdleState {
    seat: Option<WlSeat>,
    notifier: Option<ExtIdleNotifierV1>,
    lock_notification: Option<ExtIdleNotificationV1>,
    screen_off_notification: Option<ExtIdleNotificationV1>,
    config_path: Option<PathBuf>,
    screen_off_cmd: String,
    lock_pending: bool,
    screen_off_pending: bool,
    is_idled: bool,
}

pub fn run_watch(
    idle_timeout_secs: u64,
    screen_off_timeout_secs: Option<u64>,
    lock_after_suspend: bool,
    config_path: Option<PathBuf>,
) -> Result<()> {
    let conn = Connection::connect_to_env()
        .context("failed to connect to Wayland display (is niri running?)")?;
    let display = conn.display();
    let mut event_queue = conn.new_event_queue();
    let qh = event_queue.handle();

    let mut state = IdleState {
        seat: None,
        notifier: None,
        lock_notification: None,
        screen_off_notification: None,
        config_path,
        screen_off_cmd: "niri msg action power-off-monitors".to_string(),
        lock_pending: false,
        screen_off_pending: false,
        is_idled: false,
    };

    let _registry = display.get_registry(&qh, ());
    event_queue.roundtrip(&mut state)?;
    event_queue.roundtrip(&mut state)?;

    let (Some(seat), Some(notifier)) = (state.seat.clone(), state.notifier.clone()) else {
        return Err(anyhow!(
            "compositor does not expose wl_seat and ext_idle_notifier_v1"
        ));
    };

    let timeout_ms = idle_timeout_secs.saturating_mul(1000).min(u32::MAX as u64) as u32;
    state.lock_notification = Some(notifier.get_idle_notification(timeout_ms, &seat, &qh, 1));
    if let Some(off_secs) = screen_off_timeout_secs {
        let off_ms = off_secs.saturating_mul(1000).min(u32::MAX as u64) as u32;
        state.screen_off_notification =
            Some(notifier.get_idle_notification(off_ms, &seat, &qh, 2));
    }
    conn.flush()?;

    let mut last_sleep_delta = clock_boottime_minus_monotonic_ms();

    eprintln!(
        "niri-ios-lock watch: idle timeout={}s, screen_off={:?}s, suspend_detect={}",
        idle_timeout_secs, screen_off_timeout_secs, lock_after_suspend
    );

    loop {
        event_queue.dispatch_pending(&mut state)?;

        // Detect wake-from-suspend via CLOCK_BOOTTIME vs CLOCK_MONOTONIC jump.
        if lock_after_suspend {
            if let Some(delta) = clock_boottime_minus_monotonic_ms() {
                if let Some(prev) = last_sleep_delta {
                    if delta.saturating_sub(prev) >= 2_500 {
                        eprintln!("niri-ios-lock watch: resume from suspend detected, locking...");
                        spawn_lock_if_not_running(state.config_path.as_deref());
                    }
                }
                last_sleep_delta = Some(delta);
            }
        }

        if state.lock_pending {
            state.lock_pending = false;
            spawn_lock_if_not_running(state.config_path.as_deref());
        }
        if state.screen_off_pending {
            state.screen_off_pending = false;
            let _ = Command::new("sh")
                .arg("-c")
                .arg(&state.screen_off_cmd)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }

        conn.flush()?;

        if let Some(guard) = conn.prepare_read() {
            let mut pfd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, 1000) };
            if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
    }
}

fn spawn_lock_if_not_running(config_path: Option<&std::path::Path>) {
    if is_lock_running() {
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => PathBuf::from("niri-ios-lock"),
    };
    let mut cmd = Command::new(exe);
    cmd.arg("lock");
    if let Some(cfg) = config_path {
        cmd.arg("--config").arg(cfg);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    if let Err(e) = cmd.spawn() {
        eprintln!("niri-ios-lock watch: failed to spawn lock screen: {e}");
    }
}

fn is_lock_running() -> bool {
    let path = lock_pid_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return false;
    };
    let Ok(pid) = text.trim().parse::<i32>() else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    unsafe { libc::kill(pid, 0) == 0 }
}

fn clock_boottime_minus_monotonic_ms() -> Option<i64> {
    let boot = read_clock_ms(libc::CLOCK_BOOTTIME)?;
    let mono = read_clock_ms(libc::CLOCK_MONOTONIC)?;
    Some(boot - mono)
}

fn read_clock_ms(clock_id: libc::clockid_t) -> Option<i64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let rc = unsafe { libc::clock_gettime(clock_id, &mut ts) };
    if rc != 0 {
        return None;
    }
    Some(ts.tv_sec.saturating_mul(1000) + ts.tv_nsec / 1_000_000)
}

impl Dispatch<WlRegistry, ()> for IdleState {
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
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind::<WlSeat, _, _>(name, version.min(7), qh, ()));
                }
                "ext_idle_notifier_v1" if state.notifier.is_none() => {
                    state.notifier = Some(registry.bind::<ExtIdleNotifierV1, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    ));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for IdleState {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for IdleState {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, u32> for IdleState {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        &tag: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => {
                if tag == 1 {
                    state.is_idled = true;
                    state.lock_pending = true;
                } else if tag == 2 {
                    state.screen_off_pending = true;
                }
            }
            ext_idle_notification_v1::Event::Resumed => {
                if tag == 1 {
                    state.is_idled = false;
                }
            }
            _ => {}
        }
    }
}
