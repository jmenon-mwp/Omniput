//! Linux: evdev capture and grab; Bluetooth Classic HID over L2CAP PSM 17/19
//! with an SDP record registered through BlueZ. A background service, plus a
//! tray icon that runs as the normal user.

mod app;
mod arrange;
mod bluez;
mod codes;
mod control;
mod edges;
mod hidp;
mod input;
mod l2cap;
mod setup;
mod touchpad;
mod tray;

use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use omniput_core::config::Config;

use crate::cli::Command;
use crate::say;

pub const NAME: &str = "Linux";

pub const CONFIG: &str = "/var/lib/omniput/config.toml";

pub fn attach_console() {}

pub fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Tray => tray::run(),
        Command::Arrange => arrange::run(),
        Command::List => list(),
        Command::Check => setup::check(),
        Command::Service { uid } => app::run(app::Mode::Service { uid }),
        other => {
            if unsafe { libc::geteuid() } != 0 {
                return Err("run this with sudo.".into());
            }
            match other {
                Command::Run => app::run(app::Mode::Foreground { pairing: false }),
                Command::Pair => app::run(app::Mode::Foreground { pairing: true }),
                Command::Forget { n } => forget(n),
                Command::Setup { force } => setup::setup(force),
                Command::Undo => setup::undo(),
                Command::Install { as_root } => setup::install(as_root),
                Command::Uninstall => setup::uninstall(),
                Command::Tray
                | Command::Arrange
                | Command::List
                | Command::Check
                | Command::Service { .. } => {
                    unreachable!()
                }
            }
        }
    }
}

/// Milliseconds since start, on a monotonic clock.
pub fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// The paired computers (none if the file doesn't exist yet).
pub fn load_config() -> Result<Config, String> {
    Config::load(Path::new(CONFIG)).map_err(|e| e.to_string())
}

fn list() -> Result<(), String> {
    let config = load_config()?;
    say!("Ctrl+Alt+1  this computer");
    for (i, c) in config.computers.iter().enumerate() {
        say!("Ctrl+Alt+{}  {}  {}", i + 2, c.name, c.id);
    }
    if config.computers.is_empty() {
        say!("No computers paired yet. Run: sudo omniput pair");
    }
    Ok(())
}

fn forget(hotkey: u8) -> Result<(), String> {
    let mut config = load_config()?;
    let gone = config
        .forget(hotkey)
        .ok_or("No computer has that number. See: omniput list")?;
    config.save(Path::new(CONFIG)).map_err(|e| e.to_string())?;
    bluez::remove_device(&gone.id, config.adapter.as_deref());
    say!(
        "Removed {}. Remove this machine on that computer too.\n\
         Any computers after it have moved up one number.",
        gone.name
    );
    Ok(())
}
