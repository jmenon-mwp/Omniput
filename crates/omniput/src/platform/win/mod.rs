//! Windows: low-level keyboard and mouse hooks; HID over GATT through WinRT
//! `GattServiceProvider`; a notification-area icon. Runs as the normal user:
//! nothing here needs admin rights.

mod app;
mod arrange;
mod autostart;
mod ble;
mod hooks;
mod tray;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::Sender;
use std::time::Instant;

use omniput_core::config::Config;
use omniput_core::event::Event;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Threading::SetEvent;

use crate::cli::Command;
use crate::say;

pub const NAME: &str = "Windows";

pub fn attach_console() {
    // Started from a terminal: print there. From Explorer or at login there is
    // none, and output only goes to the log file.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

pub fn run(command: Command) -> Result<(), String> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(|e| format!("starting COM: {e}"))?;
    match command {
        Command::Run => app::run(false),
        Command::Pair => app::run(true),
        Command::List => list(),
        Command::Arrange => arrange::run(),
        Command::Forget { n } => forget(n),
        Command::Check => {
            ble::check_adapter().map(|_| say!("This PC can act as a Bluetooth keyboard and mouse."))
        }
        Command::Install { .. } => autostart::install(),
        Command::Uninstall => autostart::uninstall(),
    }
}

/// %APPDATA%\Omniput\config.toml: the paired computers.
pub fn config_path() -> PathBuf {
    env_dir("APPDATA").join("Omniput").join("config.toml")
}

/// %LOCALAPPDATA%\Omniput: the log file.
pub fn local_dir() -> PathBuf {
    env_dir("LOCALAPPDATA").join("Omniput")
}

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn load_config() -> Result<Config, String> {
    Config::load(&config_path()).map_err(|e| e.to_string())
}

fn list() -> Result<(), String> {
    let config = load_config()?;
    say!("Ctrl+Alt+1  this computer");
    for (i, c) in config.computers.iter().enumerate() {
        say!("Ctrl+Alt+{}  {}", i + 2, c.name);
    }
    if config.computers.is_empty() {
        say!("No computers paired yet. Run: omniput pair");
    }
    Ok(())
}

fn forget(hotkey: u8) -> Result<(), String> {
    let mut config = load_config()?;
    let gone = config
        .forget(hotkey)
        .ok_or("No computer has that number. See: omniput list")?;
    config.save(&config_path()).map_err(|e| e.to_string())?;
    ble::unpair(&gone.id);
    say!(
        "Removed {}. Computers after it moved up one number.\n\
         On {} too, remove this PC from its Bluetooth devices.",
        gone.name,
        gone.name
    );
    Ok(())
}

/// Everything the main loop hears about, from any thread.
pub enum AppEvent {
    Core(Event),
    /// A computer subscribed to the keyboard report (connected and paired).
    Subscribed {
        id: String,
    },
    Unsubscribed {
        id: String,
    },
    /// A report could not be delivered.
    SendFailed {
        id: String,
    },
    Advertising(String),
    TrayClicked,
    TaskbarRestarted,
    Quit,
}

/// A Win32 event handle that any thread may set.
#[derive(Clone, Copy)]
struct WakeHandle(HANDLE);
unsafe impl Send for WakeHandle {}
unsafe impl Sync for WakeHandle {}

/// Sends an event to the main loop and wakes it.
#[derive(Clone)]
pub struct Waker {
    tx: Sender<AppEvent>,
    wake: WakeHandle,
}

impl Waker {
    pub fn send(&self, event: AppEvent) {
        if self.tx.send(event).is_ok() {
            unsafe {
                let _ = SetEvent(self.wake.0);
            }
        }
    }
}

/// Milliseconds since start, on a monotonic clock.
pub fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// A short, safe-to-share form of an error.
fn describe(e: &windows::core::Error) -> String {
    format!("{} (code {:#010x})", e.message(), e.code().0)
}
