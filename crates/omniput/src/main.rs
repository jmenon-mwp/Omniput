//! Omniput: makes this computer a Bluetooth keyboard and mouse for other
//! computers. One executable per OS; the platform is chosen at compile time.

// On Windows the app lives in the tray, so it has no console window of its
// own; commands run from a terminal attach to that terminal instead.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(target_os = "linux", windows))]
mod arrange;
mod cli;
mod log;
mod platform;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    platform::attach_console();
    let cli = cli::Cli::parse();
    match platform::run(cli.command.unwrap_or(cli::Command::Run)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            say!("Omniput: {message}");
            ExitCode::FAILURE
        }
    }
}
