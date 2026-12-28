//! The main loop: one thread polls the input devices, the Bluetooth
//! channels and the tray socket, and feeds the core runtime.

use std::collections::BTreeSet;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use omniput_core::config::Config;
use omniput_core::event::Event;
use omniput_core::layout::{Half, Layout, Place, Side};
use omniput_core::platform::Tray;
use omniput_core::runtime::Runtime;

use super::control::{self, Panel, Request};
use super::input::Evdev;
use super::l2cap::{self, L2cap};
use super::setup::active;
use super::{CONFIG, bluez, load_config, now};
use crate::say;

const RESCAN_MS: u64 = 2000;

pub enum Mode {
    /// `sudo omniput run` or `pair`: in this terminal.
    Foreground { pairing: bool },
    /// Started by systemd; the tray of user `uid` may connect.
    Service { uid: u32 },
}

type Rt = Runtime<Evdev, L2cap, Panel>;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

enum Tag {
    Device(PathBuf),
    Link(l2cap::Watch),
    Panel(control::Watch),
}

pub fn run(mode: Mode) -> Result<(), String> {
    let pairing = matches!(mode, Mode::Foreground { pairing: true });
    if matches!(mode, Mode::Foreground { .. }) && active("omniput") {
        return Err("already running in the background. To stop it first:\n  \
                    sudo systemctl stop omniput\nand afterwards:  sudo systemctl start omniput"
            .into());
    }
    let mut config = load_config()?;
    if !pairing && config.computers.is_empty() {
        return Err("not paired yet. Run: sudo omniput pair".into());
    }
    if pairing && config.computers.len() >= omniput_core::MAX_TARGETS as usize {
        return Err("all hotkeys are taken. Remove a computer with: sudo omniput forget N".into());
    }

    let started = bluez::start(config.adapter.clone(), pairing)?;
    let link = L2cap::open(&started.address, addresses(&config), pairing).map_err(|e| {
        let mut message = format!("cannot open the Bluetooth keyboard channels ({e}).\nRun: sudo omniput setup");
        if e.raw_os_error() == Some(libc::EACCES) {
            message.push_str("\nIf it is set up: the service lacks CAP_NET_BIND_SERVICE; reinstall with --as-root.");
        }
        message
    })?;
    let mut input = Evdev::default();
    input.rescan();
    if input.is_empty() {
        return Err(
            "no keyboard or mouse could be opened (is this user in the input group?).".into(),
        );
    }
    let panel = match mode {
        Mode::Service { uid } => Panel::service(uid).map_err(|e| format!("tray socket: {e}"))?,
        Mode::Foreground { .. } => Panel::foreground(),
    };
    let mut rt: Rt = Runtime::new(input, link, panel, config.names());
    apply_layout(&mut rt, &config);

    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
    }

    let mut first_calls = BTreeSet::new();
    if pairing {
        say!(
            "Visible as \"{}\" for 5 minutes.\n\
             On Windows: Settings > Bluetooth & devices > Add device > Bluetooth,\n\
             then choose \"{}\" and compare the codes.",
            started.alias,
            started.alias
        );
    } else {
        rt.transport_mut().connect_all();
        first_calls = (1..=config.computers.len() as u8).collect();
    }
    say!(
        "Omniput {} on {}. Ctrl+Alt+2, 3...: other computers   Ctrl+Alt+1: back here   Ctrl+C: quit",
        env!("CARGO_PKG_VERSION"),
        super::NAME
    );

    let mut next_scan = now() + RESCAN_MS;
    let mut stamp = modified();
    while !STOP.load(Ordering::SeqCst) {
        // What to wait for.
        let mut fds: Vec<libc::pollfd> = vec![];
        let mut tags: Vec<Tag> = vec![];
        for (path, fd) in rt.capture().fds() {
            push(&mut fds, &mut tags, fd, libc::POLLIN, Tag::Device(path));
        }
        for (fd, events, w) in rt.transport().watches() {
            push(&mut fds, &mut tags, fd, events, Tag::Link(w));
        }
        for (fd, w) in rt.tray().watches() {
            push(&mut fds, &mut tags, fd, libc::POLLIN, Tag::Panel(w));
        }
        let mut deadline = next_scan;
        for d in [rt.next_wake(), rt.transport().next_deadline()]
            .into_iter()
            .flatten()
        {
            deadline = deadline.min(d);
        }
        let wait = deadline.saturating_sub(now()).min(i32::MAX as u64) as i32;
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait) };
        if n < 0 {
            continue; // interrupted by a signal: STOP decides
        }

        for (pfd, tag) in fds.iter().zip(tags) {
            if pfd.revents == 0 {
                continue;
            }
            match tag {
                Tag::Device(path) => {
                    let mut events = vec![];
                    rt.capture_mut().read(&path, &mut events);
                    for e in events {
                        rt.handle(Event::Input(e), now());
                    }
                }
                Tag::Link(w) => rt.transport_mut().ready(w, pfd.revents),
                Tag::Panel(w) => {
                    for request in rt.tray_mut().ready(w) {
                        match request {
                            Request::Switch(slot) => rt.handle(Event::TrayRequest { slot }, now()),
                            Request::Connect => rt.transport_mut().connect_all(),
                            Request::Edge(side) => rt.handle(Event::Edge { side }, now()),
                            Request::Layout { from, places } => {
                                let answer = match save_layout(&mut config, &places) {
                                    Ok(()) => {
                                        apply_layout(&mut rt, &config);
                                        say!("The layout of the computers changed.");
                                        serde_json::json!({ "saved": true })
                                    }
                                    Err(e) => serde_json::json!({ "error": e }),
                                };
                                rt.tray_mut().reply(from, &answer);
                            }
                        }
                    }
                }
            }
            // Bluetooth news after each source, so order is kept.
            drain(&mut rt, &mut config, &mut first_calls)?;
        }

        let t = now();
        rt.transport_mut().expire(t);
        drain(&mut rt, &mut config, &mut first_calls)?;
        if rt.next_wake().is_some_and(|w| w <= t) {
            rt.handle(Event::Tick, t);
        }
        if t >= next_scan {
            next_scan = t + RESCAN_MS;
            if let Some(resync) = rt.capture_mut().rescan() {
                rt.handle(Event::Input(resync), t);
            }
            let s = modified();
            if s != stamp {
                stamp = s;
                reload(&mut rt, &mut config);
            }
        }
    }

    rt.shutdown(now());
    rt.capture_mut().release();
    rt.transport_mut().close_all();
    Ok(())
}

fn push(fds: &mut Vec<libc::pollfd>, tags: &mut Vec<Tag>, fd: RawFd, events: i16, tag: Tag) {
    fds.push(libc::pollfd {
        fd,
        events,
        revents: 0,
    });
    tags.push(tag);
}

fn addresses(config: &Config) -> Vec<String> {
    config.computers.iter().map(|c| c.id.clone()).collect()
}

fn modified() -> Option<std::time::SystemTime> {
    std::fs::metadata(CONFIG).and_then(|m| m.modified()).ok()
}

/// Pass the Bluetooth news to the core; add a newly paired computer.
fn drain(rt: &mut Rt, config: &mut Config, first_calls: &mut BTreeSet<u8>) -> Result<(), String> {
    loop {
        let events = std::mem::take(&mut rt.transport_mut().events);
        let fresh = std::mem::take(&mut rt.transport_mut().new_computers);
        if events.is_empty() && fresh.is_empty() {
            return Ok(());
        }
        for e in events {
            match e {
                Event::LinkUp { slot } => {
                    first_calls.remove(&slot);
                    if !rt.switcher().is_connected(slot) {
                        say!(
                            "Connected to {} (Ctrl+Alt+{}).",
                            name(config, slot),
                            slot + 1
                        );
                    }
                }
                Event::LinkDown { slot } if rt.switcher().is_connected(slot) => {
                    say!("Lost the connection to {}.", name(config, slot));
                }
                Event::ConnectFailed { slot } if first_calls.remove(&slot) => {
                    say!(
                        "{} is not reachable yet; Ctrl+Alt+{} will try again.",
                        name(config, slot),
                        slot + 1
                    );
                }
                _ => {}
            }
            rt.handle(e, now());
        }
        for address in fresh {
            let name = bluez::device_names()
                .remove(&address)
                .unwrap_or_else(|| "Computer".into());
            let slot = config.add(&name, &address).map_err(|e| e.to_string())?;
            config.save(Path::new(CONFIG)).map_err(|e| e.to_string())?;
            rt.transport_mut().set_addresses(addresses(config));
            rt.set_computers(config.names(), now());
            apply_layout(rt, config);
            rt.handle(Event::LinkUp { slot }, now());
            say!("Connected to {name}. Ctrl+Alt+{} switches to it.", slot + 1);
            rt.tray_mut().notify(
                &format!("Paired with {name}"),
                &format!(
                    "Ctrl+Alt+{} switches to it; Ctrl+Alt+1 comes back.",
                    slot + 1
                ),
            );
        }
    }
}

/// The layout as (side, slot, half) for each placed, still paired computer.
fn places(config: &Config) -> Vec<(Side, u8, Half)> {
    Side::ALL
        .into_iter()
        .filter_map(|side| {
            let place = config.layout.get(side)?;
            Some((side, config.slot_of(&place.id)?, place.half))
        })
        .collect()
}

/// Tell the core and the tray where the computers sit.
fn apply_layout(rt: &mut Rt, config: &Config) {
    rt.set_sides(config.side_slots());
    rt.tray_mut().set_layout(&places(config));
}

/// A layout from the arrange window: check it and keep it.
fn save_layout(config: &mut Config, places: &[(Side, u8, Half)]) -> Result<(), String> {
    let mut layout = Layout::default();
    for &(side, slot, half) in places {
        let computer = (slot as usize)
            .checked_sub(1)
            .and_then(|i| config.computers.get(i))
            .ok_or("that computer is no longer paired; reopen the window")?;
        if layout.get(side).is_some() {
            return Err(format!("two computers on the {} side", side.name()));
        }
        layout.set(
            side,
            Some(Place {
                id: computer.id.clone(),
                half,
            }),
        );
    }
    layout.validate()?;
    let mut new = config.clone();
    new.layout = layout;
    new.save(Path::new(CONFIG)).map_err(|e| e.to_string())?;
    *config = new;
    Ok(())
}

fn name(config: &Config, slot: u8) -> String {
    config
        .computers
        .get(slot as usize - 1)
        .map_or_else(|| format!("computer {}", slot + 1), |c| c.name.clone())
}

/// `omniput forget` changed the file: follow it.
fn reload(rt: &mut Rt, config: &mut Config) {
    match Config::load(Path::new(CONFIG)) {
        Ok(new) if new != *config => {
            *config = new;
            rt.transport_mut().set_addresses(addresses(config));
            rt.set_computers(config.names(), now());
            apply_layout(rt, config);
            for slot in 1..=config.computers.len() as u8 {
                if rt
                    .transport()
                    .is_connected(&config.computers[slot as usize - 1].id)
                {
                    rt.handle(Event::LinkUp { slot }, now());
                }
            }
            say!(
                "The list of paired computers changed; now {}.",
                config.computers.len()
            );
        }
        Ok(_) => {}
        Err(e) => say!("Ignoring the changed config file: {e}"),
    }
}
