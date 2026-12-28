//! One-time setup and the background service. The service runs as its own
//! user, with only the rights it needs, unless installed with --as-root.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command as Cmd;

use super::input::bluetooth_input_devices;
use super::{CONFIG, load_config};
use crate::say;

const DROPIN_DIR: &str = "/etc/systemd/system/bluetooth.service.d";
const DROPIN: &str = "/etc/systemd/system/bluetooth.service.d/omniput.conf";
const LIB: &str = "/usr/local/lib/omniput";
const UNIT: &str = "/etc/systemd/system/omniput.service";
const LAUNCHERS: [&str; 2] = [
    "/etc/xdg/autostart/omniput-tray.desktop",
    "/usr/local/share/applications/omniput-tray.desktop",
];
const USER: &str = "omniput";
const ICON: &str = "/usr/local/share/icons/hicolor/scalable/apps/omniput.svg";
const ICON_SVG: &str = include_str!("../../../../../assets/logo/omniput-icon.svg");

fn systemctl(args: &[&str]) -> Result<(), String> {
    let ok = Cmd::new("systemctl")
        .args(args)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err(format!("systemctl {} failed", args.join(" ")))
    }
}

pub fn active(unit: &str) -> bool {
    Cmd::new("systemctl")
        .args(["is-active", "--quiet", unit])
        .status()
        .is_ok_and(|s| s.success())
}

/// Some drop-in already starts bluetoothd without its input plugin (ours,
/// or another tool's).
fn input_plugin_off() -> Option<String> {
    let dir = std::fs::read_dir(DROPIN_DIR).ok()?;
    dir.flatten()
        .filter(|e| {
            std::fs::read_to_string(e.path()).is_ok_and(|t| {
                t.lines()
                    .filter(|l| l.starts_with("ExecStart=") && l.contains("--noplugin="))
                    .any(|l| {
                        l.split("--noplugin=")
                            .nth(1)
                            .is_some_and(|p| p.split([',', ' ']).any(|x| x == "input"))
                    })
            })
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .next()
}

/// BlueZ's own input plugin holds the channels a keyboard needs.
pub fn setup(force: bool) -> Result<(), String> {
    if Path::new(DROPIN).exists() {
        say!("Already set up.");
        return Ok(());
    }
    let wireless = bluetooth_input_devices();
    if !wireless.is_empty() && !force {
        return Err(format!(
            "this would probably disconnect your Bluetooth {}.\n\
             Use a USB keyboard and mouse, or add --force to go ahead.",
            wireless.join(", ")
        ));
    }
    let shown = Cmd::new("systemctl")
        .args(["show", "-p", "ExecStart", "--value", "bluetooth.service"])
        .output()
        .map_err(|e| e.to_string())?;
    let shown = String::from_utf8_lossy(&shown.stdout);
    let command = shown
        .split("argv[]=")
        .nth(1)
        .and_then(|s| s.split(" ;").next())
        .ok_or("could not find how this system starts its Bluetooth service.")?
        .to_string();
    let has_input = command
        .split("--noplugin=")
        .nth(1)
        .is_some_and(|p| p.split([',', ' ']).any(|x| x == "input"));
    let command = if has_input {
        command
    } else if command.contains("--noplugin=") {
        command.replacen("--noplugin=", "--noplugin=input,", 1)
    } else {
        format!("{command} --noplugin=input")
    };
    std::fs::create_dir_all(DROPIN_DIR).map_err(|e| e.to_string())?;
    std::fs::write(
        DROPIN,
        format!("[Service]\nExecStart=\nExecStart={command}\n"),
    )
    .map_err(|e| e.to_string())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["restart", "bluetooth"])?;
    say!("Done. Next: sudo omniput pair");
    Ok(())
}

pub fn undo() -> Result<(), String> {
    if Path::new(DROPIN).exists() {
        std::fs::remove_file(DROPIN).map_err(|e| e.to_string())?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["restart", "bluetooth"])?;
    }
    match input_plugin_off() {
        Some(other) => say!(
            "Removed Omniput's change. Another one still turns BlueZ's input plugin off: {DROPIN_DIR}/{other}"
        ),
        None => say!("Bluetooth service is back to normal."),
    }
    Ok(())
}

/// Whether only root can change `path`: it and every folder above it are
/// owned by root and writable by no one else.
fn root_only(path: &Path) -> bool {
    path.ancestors()
        .all(|p| std::fs::metadata(p).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0))
}

/// The program the service runs. Nobody but root may be able to change it,
/// since it reads every key typed: an installed package's copy is used as
/// it is; anything else is copied to a root-owned folder first.
fn service_binary() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if root_only(&exe) {
        return Ok(exe);
    }
    let target = Path::new(LIB).join("omniput");
    std::fs::create_dir_all(LIB).map_err(|e| e.to_string())?;
    std::fs::set_permissions(LIB, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    // Copy beside it, then rename over it: the running service and tray
    // keep the old file open, and writing into it would fail ("text file
    // busy"). A rename swaps it in at once.
    let fresh = Path::new(LIB).join("omniput.new");
    std::fs::copy(&exe, &fresh).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&fresh, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

pub fn install(as_root: bool) -> Result<(), String> {
    let uid = std::env::var("SUDO_UID").ok().filter(|u| u != "0");
    let Some(uid) = uid else {
        return Err("run this with sudo from your normal account.".into());
    };
    if input_plugin_off().is_none() {
        return Err("Bluetooth isn't set up yet. Run: sudo omniput setup".into());
    }
    if load_config()?.computers.is_empty() {
        return Err("not paired yet. Run: sudo omniput pair".into());
    }
    let target = service_binary()?;
    let service_user = if as_root {
        String::new()
    } else {
        let exists = Cmd::new("getent")
            .args(["passwd", USER])
            .output()
            .is_ok_and(|o| o.status.success());
        if !exists {
            let made = Cmd::new("useradd")
                .args(["--system", "--no-create-home", "--home-dir", "/nonexistent"])
                .args(["--shell", "/usr/sbin/nologin", "--user-group", USER])
                .status()
                .is_ok_and(|s| s.success());
            if !made {
                return Err(format!(
                    "could not create the {USER} user (useradd failed)."
                ));
            }
        }
        format!(
            "User={USER}\nGroup={USER}\n\
             # read and grab keyboards and mice\nSupplementaryGroups=input\n\
             # open the Bluetooth keyboard channels (L2CAP PSM 17 and 19)\n\
             AmbientCapabilities=CAP_NET_BIND_SERVICE\nCapabilityBoundingSet=CAP_NET_BIND_SERVICE\n"
        )
    };
    let unit = format!(
        "[Unit]\n\
         Description=Omniput: share this keyboard and mouse over Bluetooth\n\
         Requires=bluetooth.service\nAfter=bluetooth.service\nPartOf=bluetooth.service\n\
         StartLimitIntervalSec=0\n\n\
         [Service]\n\
         ExecStart={target} service {uid}\n\
         {service_user}\
         NoNewPrivileges=yes\nStateDirectory=omniput\nRuntimeDirectory=omniput\nUMask=0077\n\
         ProtectSystem=strict\nProtectHome=yes\nPrivateTmp=yes\n\
         ProtectKernelTunables=yes\nProtectKernelModules=yes\nProtectKernelLogs=yes\n\
         ProtectControlGroups=yes\nProtectHostname=yes\n\
         RestrictNamespaces=yes\nRestrictRealtime=yes\nRestrictSUIDSGID=yes\n\
         LockPersonality=yes\nMemoryDenyWriteExecute=yes\nSystemCallArchitectures=native\n\
         RestrictAddressFamilies=AF_UNIX AF_BLUETOOTH\n\
         Restart=on-failure\nRestartSec=5\n\n\
         [Install]\nWantedBy=multi-user.target\n",
        target = target.display()
    );
    std::fs::write(UNIT, unit).map_err(|e| e.to_string())?;
    if let Some(dir) = Path::new(ICON).parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(ICON, ICON_SVG).map_err(|e| e.to_string())?;
    let _ = Cmd::new("gtk-update-icon-cache")
        .args(["--quiet", "/usr/local/share/icons/hicolor"])
        .status();
    for path in LAUNCHERS {
        if let Some(dir) = Path::new(path).parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(
            path,
            format!(
                "[Desktop Entry]\nType=Application\nName=Omniput\n\
                 Comment=Keyboard and mouse switch\nExec={} tray\nIcon=omniput\nCategories=Utility;\n",
                target.display()
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "omniput"])?;
    systemctl(&["restart", "omniput"])?;
    say!(
        "Installed and running{}. Open \"Omniput\" from your applications menu to show the icon now;\n\
         it appears by itself from your next login. Status: systemctl status omniput",
        if as_root {
            " as root"
        } else {
            " as the omniput user"
        }
    );
    Ok(())
}

pub fn uninstall() -> Result<(), String> {
    if Path::new(UNIT).exists() {
        let _ = systemctl(&["disable", "--now", "omniput"]);
        std::fs::remove_file(UNIT).map_err(|e| e.to_string())?;
        systemctl(&["daemon-reload"])?;
    }
    for path in LAUNCHERS {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir_all(LIB);
    let _ = std::fs::remove_file(ICON);
    let _ = Cmd::new("userdel").arg(USER).status();
    say!("Removed the service and tray icon. The pairings are kept in {CONFIG}.");
    Ok(())
}

pub fn check() -> Result<(), String> {
    let yes = |b: bool| if b { "yes" } else { "NO" };
    let adapter = Path::new("/sys/class/bluetooth")
        .read_dir()
        .is_ok_and(|mut d| d.next().is_some());
    say!("Bluetooth adapter present:              {}", yes(adapter));
    say!(
        "BlueZ input plugin off (setup done):    {}",
        yes(input_plugin_off().is_some())
    );
    say!(
        "Omniput service running:               {}",
        yes(active("omniput"))
    );
    Ok(())
}
