//! `omniput tray`: the tray icon, run as the normal user, never root. It
//! shows what the service tells it and asks it to switch; it never sees
//! keys. On X11 it also watches the pointer for pushes against a switching
//! screen edge (see `edges`), and opens the arrange window.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ksni::MenuItem;
use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;
use serde::Deserialize;
use zbus::Connection;

use omniput_core::layout::{Half, Side, Zones};

use super::control::SOCKET;
use super::edges;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct State {
    target: u8,
    computers: Vec<(String, bool)>,
    /// Side name to (slot, half).
    #[serde(default)]
    layout: BTreeMap<String, (u8, String)>,
}

impl State {
    fn zones(&self) -> Zones {
        let mut zones = Zones::default();
        for (side, (_, half)) in &self.layout {
            if let (Some(side), Some(half)) = (Side::parse(side), Half::parse(half)) {
                zones.0[side.index()] = Some(half);
            }
        }
        zones
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Line {
    Note { note: (String, String) },
    State(State),
}

struct Icon {
    state: Option<State>, // None: the service isn't running
    writer: Arc<Mutex<Option<UnixStream>>>,
}

impl Icon {
    fn send(&self, words: &str) {
        if let Some(s) = self.writer.lock().unwrap().as_mut() {
            let _ = s.write_all(format!("{words}\n").as_bytes());
        }
    }

    fn look(&self) -> (&'static str, String) {
        match &self.state {
            None => ("dialog-warning-symbolic", "Service is not running".into()),
            Some(s) if s.target > 0 => (
                "go-next-symbolic",
                format!(
                    "Keyboard and mouse: {}",
                    s.computers
                        .get(s.target as usize - 1)
                        .map_or("?", |c| c.0.as_str())
                ),
            ),
            Some(s) if s.computers.iter().any(|c| c.1) => (
                "omniput", // the app icon, installed by `omniput install`
                "Keyboard and mouse: this computer".into(),
            ),
            Some(_) => (
                "bluetooth-disabled-symbolic",
                "No other computer connected".into(),
            ),
        }
    }
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "omniput".into()
    }

    fn title(&self) -> String {
        "Keyboard and mouse switch".into()
    }

    fn icon_name(&self) -> String {
        self.look().0.into()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.look().1,
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let item = |label: String, enabled: bool| -> StandardItem<Self> {
            StandardItem {
                label,
                enabled,
                ..Default::default()
            }
        };
        let mut menu: Vec<MenuItem<Self>> =
            vec![item(self.look().1, false).into(), MenuItem::Separator];
        let state = self.state.clone().unwrap_or_default();
        for (i, (name, connected)) in state.computers.iter().enumerate() {
            let slot = i + 1;
            let mut label = format!("Switch to {name}  (Ctrl+Alt+{})", slot + 1);
            if !connected {
                label.push_str("  - not connected");
            }
            menu.push(
                StandardItem {
                    activate: Box::new(move |this: &mut Self, _| {
                        this.send(&format!("switch {slot}"))
                    }),
                    ..item(label, state.target == 0)
                }
                .into(),
            );
        }
        menu.push(item("To come back, press Ctrl+Alt+1".into(), false).into());
        menu.push(MenuItem::Separator);
        menu.push(
            StandardItem {
                activate: Box::new(|_, _| open_arrange()),
                ..item(
                    "Computer layout...".into(),
                    self.state.is_some() && !state.computers.is_empty(),
                )
            }
            .into(),
        );
        let all_up = state.computers.iter().all(|c| c.1);
        menu.push(
            StandardItem {
                activate: Box::new(|this: &mut Self, _| this.send("connect")),
                ..item("Reconnect".into(), self.state.is_some() && !all_up)
            }
            .into(),
        );
        menu.push(MenuItem::Separator);
        menu.push(
            StandardItem {
                activate: Box::new(|_, _| std::process::exit(0)),
                ..item("Hide this icon".into(), true)
            }
            .into(),
        );
        menu
    }
}

/// Notification bodies may be read as markup, and computer names come from
/// the other computers: show them as plain text.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The arrange window, as its own process (same program, run as this user).
fn open_arrange() {
    if let Ok(me) = std::env::current_exe() {
        let _ = std::process::Command::new(me).arg("arrange").spawn();
    }
}

fn notify(session: &Option<Connection>, title: &str, body: &str) {
    let Some(conn) = session else { return };
    let body = plain(body);
    let hints: std::collections::HashMap<&str, zbus::Variant<'_>> = Default::default();
    let _ = zbus::block_on(conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "Omniput",
            0u32,
            "omniput",
            title,
            body.as_str(),
            Vec::<&str>::new(),
            hints,
            3000i32,
        ),
    ));
}

pub fn run() -> Result<(), String> {
    if unsafe { libc::geteuid() } == 0 {
        return Err("run the tray as your normal user, without sudo.".into());
    }
    let uid = unsafe { libc::getuid() };
    let name =
        SocketAddr::from_abstract_name(format!("omniput-tray-{uid}")).map_err(|e| e.to_string())?;
    let _only_one = UnixListener::bind_addr(&name)
        .map_err(|_| "the tray icon is already running.".to_string())?;

    let writer = Arc::new(Mutex::new(None));
    let handle = Icon {
        state: None,
        writer: writer.clone(),
    }
    .spawn()
    .map_err(|e| format!("could not show the tray icon: {e}"))?;
    let session = zbus::block_on(Connection::session()).ok();
    let shared = Arc::new(edges::Shared::default());
    edges::spawn(shared.clone(), writer.clone());

    loop {
        if let Ok(stream) = UnixStream::connect(SOCKET) {
            *writer.lock().unwrap() = stream.try_clone().ok();
            let mut before: Option<State> = None;
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                match serde_json::from_str::<Line>(&line) {
                    Ok(Line::Note { note }) => notify(&session, &note.0, &note.1),
                    Ok(Line::State(s)) => {
                        *shared.zones.lock().unwrap() = s.zones();
                        shared.here.store(s.target == 0, Ordering::Relaxed);
                        handle.update(|icon| icon.state = Some(s.clone()));
                        before = Some(s);
                    }
                    Err(_) => {}
                }
            }
            *writer.lock().unwrap() = None;
            shared.here.store(false, Ordering::Relaxed);
            handle.update(|icon| icon.state = None);
            if before.is_some_and(|b| b.target > 0) {
                notify(
                    &session,
                    "Back on this computer",
                    "The Omniput service stopped.",
                );
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}
