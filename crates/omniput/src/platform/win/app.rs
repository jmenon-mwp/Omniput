//! The tray app: one main loop that owns the core runtime and pumps window
//! messages. Hooks and Bluetooth callbacks run elsewhere and send it events.

use std::sync::mpsc;

use omniput_core::config::Config;
use omniput_core::event::Event;
use omniput_core::platform::Tray;
use omniput_core::runtime::Runtime;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    TranslateMessage, WM_QUIT,
};
use windows::core::w;

use super::ble::{self, Ble};
use super::hooks::{self, Hooks};
use super::tray::{Choice, WinTray};
use super::{AppEvent, WakeHandle, Waker, config_path, local_dir, now};
use crate::say;

/// How long "Pair a new computer" stays open.
const PAIRING_MS: u64 = 5 * 60 * 1000;
/// How often to look for changes to the config file (omniput forget).
const RELOAD_MS: u64 = 2000;

type Rt = Runtime<Hooks, Ble, WinTray>;

static QUIT: std::sync::OnceLock<Waker> = std::sync::OnceLock::new();

pub fn run(pair: bool) -> Result<(), String> {
    // One copy per user session.
    let _instance =
        unsafe { CreateMutexW(None, true, w!("Local\\Omniput")) }.map_err(|e| e.to_string())?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err("Omniput is already running (see its icon in the notification area).".into());
    }
    crate::log::to_file(&local_dir().join("omniput.log"));
    say!(
        "Omniput {} on {} starting.",
        env!("CARGO_PKG_VERSION"),
        super::NAME
    );

    let wake = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    let waker = Waker {
        tx,
        wake: WakeHandle(wake),
    };
    let _ = QUIT.set(waker.clone());
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true);
    }

    let mut config = Config::load(&config_path()).map_err(|e| e.to_string())?;
    ble::check_adapter()?;
    let mut ble = Ble::start(waker.clone())?;
    ble.set_ids(ids(&config));
    let hooks = hooks::start(waker.clone())?;
    let tray = WinTray::new(waker.clone())?;
    let mut rt: Rt = Runtime::new(hooks, ble, tray, config.names());
    apply_layout(&mut rt, &config);

    let mut app = App {
        pairing_until: None,
        told_unknown: Vec::new(),
        config_stamp: stamp(),
    };
    if pair || config.computers.is_empty() {
        app.open_pairing(&mut rt)?;
    } else {
        rt.transport_mut().advertise(false)?;
    }
    say!(
        "Running. Ctrl+Alt+2 to {}: paired computers; Ctrl+Alt+1: back here. \
         Quit from the tray icon.",
        config.computers.len().max(1) + 1
    );
    for (i, c) in config.computers.iter().enumerate() {
        say!("  Ctrl+Alt+{}  {}", i + 2, c.name);
    }

    let mut next_reload = now() + RELOAD_MS;
    'outer: loop {
        // Window messages: the tray icon and menu.
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                break 'outer;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(event) = rx.try_recv() {
            if !app.handle(event, &mut rt, &mut config)? {
                break 'outer;
            }
        }
        let t = now();
        for slot in rt.transport_mut().timed_out(t) {
            rt.handle(Event::ConnectFailed { slot }, t);
        }
        if rt.next_wake().is_some_and(|w| w <= t) {
            rt.handle(Event::Tick, t);
        }
        if app.pairing_until.is_some_and(|end| end <= t) {
            app.close_pairing(&mut rt, "Pairing closed; no new computer was added.")?;
        }
        if t >= next_reload {
            next_reload = t + RELOAD_MS;
            app.reload(&mut rt, &mut config);
        }

        let mut deadline = next_reload;
        for d in [
            rt.next_wake(),
            rt.transport().next_deadline(),
            app.pairing_until,
        ]
        .into_iter()
        .flatten()
        {
            deadline = deadline.min(d);
        }
        let wait = deadline.saturating_sub(now()).min(u32::MAX as u64) as u32;
        unsafe {
            MsgWaitForMultipleObjects(Some(&[wake]), false, wait, QS_ALLINPUT);
        }
    }

    say!("Quitting.");
    rt.shutdown(now());
    rt.transport_mut().stop();
    rt.tray().remove();
    unsafe {
        let _ = CloseHandle(wake);
    }
    Ok(())
}

struct App {
    pairing_until: Option<u64>,
    told_unknown: Vec<String>,
    config_stamp: Option<std::time::SystemTime>,
}

impl App {
    /// Returns false to quit.
    fn handle(
        &mut self,
        event: AppEvent,
        rt: &mut Rt,
        config: &mut Config,
    ) -> Result<bool, String> {
        let t = now();
        match event {
            AppEvent::Core(e) => rt.handle(e, t),
            AppEvent::Subscribed { id } => self.subscribed(id, rt, config)?,
            AppEvent::Unsubscribed { id } => {
                if let Some(slot) = rt.transport().slot(&id) {
                    say!("{} disconnected.", config.computers[slot as usize - 1].name);
                    rt.handle(Event::LinkDown { slot }, t);
                }
            }
            AppEvent::SendFailed { id } => {
                if let Some(slot) = rt.transport().slot(&id)
                    && rt.switcher().is_connected(slot)
                {
                    say!(
                        "Could not deliver input to {}.",
                        config.computers[slot as usize - 1].name
                    );
                    rt.handle(Event::LinkDown { slot }, t);
                }
            }
            AppEvent::Advertising(status) => say!("Bluetooth advertising: {status}."),
            AppEvent::TrayClicked => match rt.tray().menu() {
                Some(Choice::Switch(slot)) => rt.handle(Event::TrayRequest { slot }, now()),
                Some(Choice::Arrange) => open_arrange(),
                Some(Choice::Pair) => self.open_pairing(rt)?,
                Some(Choice::StopPairing) => self.close_pairing(rt, "Pairing stopped.")?,
                Some(Choice::Quit) => return Ok(false),
                None => {}
            },
            AppEvent::TaskbarRestarted => {
                rt.tray().re_add();
                let pairing = self.pairing_until.is_some();
                rt.tray_mut().set_pairing(pairing);
            }
            AppEvent::Quit => return Ok(false),
        }
        Ok(true)
    }

    fn subscribed(&mut self, id: String, rt: &mut Rt, config: &mut Config) -> Result<(), String> {
        let t = now();
        rt.transport_mut().connected(&id);
        if let Some(slot) = rt.transport().slot(&id) {
            if !rt.switcher().is_connected(slot) {
                say!(
                    "{} connected (Ctrl+Alt+{}).",
                    config.computers[slot as usize - 1].name,
                    slot + 1
                );
            }
            rt.handle(Event::LinkUp { slot }, t);
            return Ok(());
        }
        if self.pairing_until.is_none() {
            // Paired with Windows, but not added to Omniput: it gets nothing.
            if !self.told_unknown.contains(&id) {
                self.told_unknown.push(id);
                say!(
                    "A computer that isn't paired with Omniput connected; it gets no input. \
                     To add it, choose Pair a new computer in the tray menu."
                );
            }
            return Ok(());
        }
        let name = ble::name_of(&id);
        let slot = config.add(&name, &id).map_err(|e| e.to_string())?;
        config.save(&config_path()).map_err(|e| e.to_string())?;
        self.config_stamp = stamp();
        rt.transport_mut().set_ids(ids(config));
        rt.set_computers(config.names(), t);
        apply_layout(rt, config);
        rt.handle(Event::LinkUp { slot }, t);
        say!("Paired with {name}: Ctrl+Alt+{} switches to it.", slot + 1);
        self.pairing_until = None;
        rt.transport_mut().advertise(false)?;
        rt.tray_mut().set_pairing(false);
        rt.tray_mut().notify(
            &format!("Paired with {name}"),
            &format!(
                "Ctrl+Alt+{} switches to it; Ctrl+Alt+1 comes back.",
                slot + 1
            ),
        );
        Ok(())
    }

    fn open_pairing(&mut self, rt: &mut Rt) -> Result<(), String> {
        self.pairing_until = Some(now() + PAIRING_MS);
        rt.transport_mut().advertise(true)?;
        rt.tray_mut().set_pairing(true);
        say!(
            "Ready to pair for 5 minutes. On the other computer: Bluetooth settings > Add device, \
             then choose this PC's name and accept the prompts on both computers."
        );
        rt.tray_mut().notify(
            "Ready to pair for 5 minutes",
            "On the other computer, add a Bluetooth device and choose this PC.",
        );
        Ok(())
    }

    fn close_pairing(&mut self, rt: &mut Rt, why: &str) -> Result<(), String> {
        self.pairing_until = None;
        rt.transport_mut().advertise(false)?;
        rt.tray_mut().set_pairing(false);
        say!("{why}");
        Ok(())
    }

    /// `omniput forget` or the arrange window changed the file: follow it.
    fn reload(&mut self, rt: &mut Rt, config: &mut Config) {
        let s = stamp();
        if s == self.config_stamp {
            return;
        }
        self.config_stamp = s;
        match Config::load(&config_path()) {
            Ok(new) if new != *config => {
                let computers_changed = new.computers != config.computers;
                *config = new;
                rt.transport_mut().set_ids(ids(config));
                rt.set_computers(config.names(), now());
                apply_layout(rt, config);
                for id in rt.transport().subscribed() {
                    if let Some(slot) = rt.transport().slot(&id) {
                        rt.handle(Event::LinkUp { slot }, now());
                    }
                }
                if computers_changed {
                    say!(
                        "The list of paired computers changed; now {}.",
                        config.computers.len()
                    );
                } else {
                    say!("The layout of the computers changed.");
                }
            }
            Ok(_) => {}
            Err(e) => say!("Ignoring the changed config file: {e}"),
        }
    }
}

/// Tell the core and the hooks where the computers sit.
fn apply_layout(rt: &mut Rt, config: &Config) {
    rt.set_sides(config.side_slots());
    rt.capture().set_zones(config.zones());
}

/// The arrange window, as its own process (same program, same user).
fn open_arrange() {
    match std::env::current_exe() {
        Ok(me) => {
            if let Err(e) = std::process::Command::new(me).arg("arrange").spawn() {
                say!("Could not open the arrange window: {e}");
            }
        }
        Err(e) => say!("Could not open the arrange window: {e}"),
    }
}

fn ids(config: &Config) -> Vec<String> {
    config.computers.iter().map(|c| c.id.clone()).collect()
}

fn stamp() -> Option<std::time::SystemTime> {
    std::fs::metadata(config_path())
        .and_then(|m| m.modified())
        .ok()
}

unsafe extern "system" fn ctrl_handler(_kind: u32) -> windows::core::BOOL {
    if let Some(w) = QUIT.get() {
        w.send(AppEvent::Quit);
    }
    true.into()
}
