# Security

Omniput sees every key you type, so it is built to do as little as possible
with them and to need as few rights as possible.

## Reporting a vulnerability

Please report it privately through GitHub:
**Security > Report a vulnerability** on this repository. Don't open a
public issue for it.

Include what you found, how to reproduce it, and the Omniput version and
operating system. You'll get a reply within 14 days. Fixes go into a new
release, and the advisory is published once the release is out.

Only the latest release gets security fixes.

## What Omniput promises

- **Keystrokes go only to the active target.** They are never logged,
  stored or sent anywhere else. Log messages name events ("switched to
  Laptop"), never keys.
- **No network access, no telemetry, no update checks.** On Linux the
  service may only open Bluetooth and local (Unix) sockets.
- **Paired, encrypted links only.**
  - Linux: every Bluetooth socket requires security level "medium" (paired
    and encrypted), and connections from computers not in the config are
    closed at once, except during the 5-minute pairing window you open.
  - Windows: every Bluetooth characteristic requires an encrypted link, and
    input goes only to the computer chosen by the hotkey.
- **Pairing needs you.** New computers are accepted only during a 5-minute
  pairing window that you open. On Linux, `pair` also asks you to confirm
  the code in the terminal; on Windows, Windows handles the pairing itself.
- **Input returns when Omniput stops.** The keyboard grab (Linux) or hooks
  (Windows) end with the process, even if it crashes.

## Permissions, and why

| OS | Runs as | Why |
|---|---|---|
| Linux | `sudo` for `setup`, `undo`, `pair`, `run`, `forget`, `install`, `uninstall` | changes `bluetooth.service` and systemd units; registers the pairing agent; in the foreground, the same access as the service |
| Linux | the service, as the `omniput` system user in group `input` | reads and grabs `/dev/input/event*` |
| Linux | the service, with `CAP_NET_BIND_SERVICE` only | binds the Bluetooth keyboard channels (L2CAP PSM 17 and 19, below 0x1001) |
| Linux | `install --as-root` (optional) | for systems whose policy refuses the above; the service then runs as root |
| Linux | the tray, as you | shows state; on X11, watches pointer motion and position (never keys) to switch at screen edges |
| Linux, Windows | the layout window (`omniput arrange`), as you | edits the layout; never sees input |
| Windows | you (no admin) | low-level keyboard and mouse hooks and WinRT Bluetooth need no admin rights |

The Linux service is also sandboxed by systemd: `NoNewPrivileges`,
`ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, kernel and control
group protection, `RestrictNamespaces`, `MemoryDenyWriteExecute`,
`RestrictAddressFamilies=AF_UNIX AF_BLUETOOTH` and more (see
`crates/omniput/src/platform/linux/setup.rs`).

The program the service runs must be changeable only by root: the package's
`/usr/bin/omniput` is used as it is, and any other copy is first copied to
`/usr/local/lib/omniput`.

The tray talks to the service over `/run/omniput/control.sock`. Anyone may
connect, but the service answers only the user who installed it and root,
checked by the kernel (`SO_PEERCRED`). The socket carries computer names,
connection states, the layout and notification texts, never input. From the
tray it takes `switch`, `connect`, `edge` (the pointer was pushed against a
screen edge) and a new layout from the layout window, which the service
checks before saving.

Screen edges: while input is on the main computer, the Linux tray (X11)
and the Windows program read the pointer's motion and position and the
monitor positions, to notice a push against an edge. Neither looks at keys
for this, and nothing about the pointer is stored or logged.

## What is stored

| OS | File | Holds |
|---|---|---|
| Linux | `/var/lib/omniput/config.toml` | paired computers: name, Bluetooth address, hotkey order; the layout |
| Linux | the system journal (`journalctl -u omniput`) | events and computer names |
| Windows | `%APPDATA%\Omniput\config.toml` | paired computers: name, Windows device id; the layout |
| Windows | `%LOCALAPPDATA%\Omniput\omniput.log` (at most about 1 MB) | events and computer names |

## Known limits

- Bluetooth pairing is only as strong as the method the two computers
  agree on. Pair in a place you trust and compare the codes when asked.
- Anyone who can run commands as root (Linux) or as you (Windows) on the
  main computer can read your input anyway; Omniput doesn't protect against
  that.
- Release builds aren't code-signed yet. Check the SHA-256 sums published
  with each release.
