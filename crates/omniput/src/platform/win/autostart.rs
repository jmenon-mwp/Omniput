//! Start at login, per user, without admin: a copy of the program in
//! %LOCALAPPDATA%\Programs\Omniput and an entry in the user's Run key.

use std::path::PathBuf;

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
};
use windows::core::w;

use super::env_dir;
use crate::say;

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: windows::core::PCWSTR = w!("Omniput");

fn installed_exe() -> PathBuf {
    env_dir("LOCALAPPDATA")
        .join("Programs")
        .join("Omniput")
        .join("omniput.exe")
}

pub fn install() -> Result<(), String> {
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = installed_exe();
    let dir = target.parent().unwrap_or(&target).to_path_buf();
    if source != target {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::copy(&source, &target).map_err(|e| {
            format!(
                "could not copy to {}: {e}\nIf Omniput is running, quit it from its tray icon first.",
                target.display()
            )
        })?;
    }
    let command: Vec<u16> = format!("\"{}\"", target.display())
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let bytes =
        unsafe { std::slice::from_raw_parts(command.as_ptr() as *const u8, command.len() * 2) };
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            REG_SZ.0,
            Some(bytes.as_ptr() as *const _),
            bytes.len() as u32,
        )
    }
    .ok()
    .map_err(|e| format!("could not add the login entry: {e}"))?;
    std::process::Command::new(&target)
        .spawn()
        .map_err(|e| format!("installed, but could not start it: {e}"))?;
    say!(
        "Installed in {} and running; it starts by itself when you sign in.\n\
         Look for the Omniput icon in the notification area (it may be under the ^ arrow).",
        dir.display()
    );
    Ok(())
}

pub fn uninstall() -> Result<(), String> {
    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) };
    let target = installed_exe();
    match std::fs::remove_file(&target) {
        Ok(()) => {
            if let Some(dir) = target.parent() {
                let _ = std::fs::remove_dir(dir);
            }
            say!(
                "Removed. Your pairings are kept in {}.",
                super::config_path().display()
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            say!("Removed the login entry. Your pairings are kept.");
        }
        Err(_) => say!(
            "Removed the login entry. Omniput is still running: quit it from its tray icon, \
             then run uninstall again to delete {}.",
            target.display()
        ),
    }
    Ok(())
}
