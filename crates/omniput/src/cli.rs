//! The command line, shared by every platform.

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    version,
    about = "Share this computer's keyboard and mouse over Bluetooth.\n\
Ctrl+Alt+1: this computer. Ctrl+Alt+2 to 9: paired computers, in pairing order."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Share the keyboard and mouse (the default).
    Run,
    /// Start sharing, ready to pair with another computer for 5 minutes.
    Pair,
    /// Show the paired computers and their hotkeys.
    List,
    /// Remove the computer on Ctrl+Alt+N (2 to 9).
    Forget {
        #[arg(value_parser = clap::value_parser!(u8).range(2..=(1 + omniput_core::MAX_TARGETS as i64)))]
        n: u8,
    },
    /// Place the paired computers left, right, above or below this one, to
    /// switch by pushing the mouse against that screen edge.
    #[cfg(any(target_os = "linux", windows))]
    Arrange,
    /// Check that Bluetooth here can act as a keyboard and mouse.
    Check,
    /// Linux: free the Bluetooth keyboard channels from BlueZ (once, root).
    #[cfg(target_os = "linux")]
    Setup {
        /// Go ahead even if Bluetooth keyboards or mice are connected.
        #[arg(long)]
        force: bool,
    },
    /// Linux: put the Bluetooth service back as it was.
    #[cfg(target_os = "linux")]
    Undo,
    /// Start at login (Windows) or boot (Linux), with the tray icon.
    Install {
        /// Linux: run the service as root instead
        /// of as its own user with only input and Bluetooth access.
        #[cfg(target_os = "linux")]
        #[arg(long)]
        as_root: bool,
    },
    /// Remove what install added. Pairings are kept.
    Uninstall,
    /// Linux: the background service, started by systemd.
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    Service { uid: u32 },
    /// Linux: the tray icon, run as your normal user.
    #[cfg(target_os = "linux")]
    Tray,
}
