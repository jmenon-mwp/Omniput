<img src="assets/logo/omniput-logo.svg" alt="Omniput" height="72">

# Omniput

Share one computer's keyboard and mouse with other computers over Bluetooth.

The computer running Omniput (the **main computer**) acts as a standard
Bluetooth keyboard and mouse. The other computers (**targets**) pair with it
like any Bluetooth keyboard and need no software.

| Hotkey | Input goes to |
|---|---|
| Ctrl+Alt+1 | this computer |
| Ctrl+Alt+2 … 9 | paired computers, in the order they were paired |

- The switch happens once you release every key, so nothing sticks.
- Before input moves, the old target gets "all keys released".
- If a target can't be reached, input stays where it is.
- If the link drops or Omniput stops, input comes back to the main computer.
- Only paired computers are accepted, over encrypted connections.
- A tray icon shows where input is going, which computers are connected,
  and notifications.
- Optionally, place up to four computers around this one (left, right,
  above, below) and switch by pushing the pointer against that screen edge.

## What works where

| | Main computer (runs Omniput) | Target (needs nothing) |
|---|---|---|
| Windows 10 / 11 | yes: Bluetooth LE, no admin rights | yes |
| Linux (BlueZ, systemd) | yes: Bluetooth Classic, as a system service | yes |
| macOS | not yet ([why](DESIGN.md#macos)) | yes |
| Android, iPhone, iPad | no | yes, as with any Bluetooth keyboard |

On Windows, the Bluetooth adapter must support the LE peripheral role.
Most built-in adapters from the last several years do; `omniput check`
tells you.

## Install

Download the file for your system from the
[latest release](https://github.com/jmenon-mwp/Omniput/releases/latest).

### Windows

1. Save `omniput-<version>-windows-x86_64.exe` and rename it to
   `omniput.exe`. The build isn't code-signed, so SmartScreen may warn:
   choose **More info > Run anyway**.
2. In PowerShell, in that folder:

       .\omniput.exe check      # can this PC act as a Bluetooth keyboard?
       .\omniput.exe pair       # pairing is open for 5 minutes

3. On the other computer, add a Bluetooth device and choose this PC's name.
   Accept the prompts on both computers.
4. To start Omniput at every sign-in: `.\omniput.exe install`. It copies
   itself to `%LOCALAPPDATA%\Programs\Omniput`; no admin rights needed.

### Linux

Install the package (Debian/Ubuntu: `.deb`; Fedora/openSUSE: `.rpm`):

    sudo apt install ./omniput_<version>-1_amd64.deb
    # or: sudo dnf install ./omniput-<version>-1.x86_64.rpm

Then:

    sudo omniput setup       # once: frees the Bluetooth keyboard channels
    sudo omniput pair        # pairing is open for 5 minutes
    sudo omniput install     # run as a service, with a tray icon

`setup` turns off BlueZ's input plugin, which Bluetooth keyboards and mice
connected *to* this computer use. If you have any, `setup` warns you first;
use wired or USB-receiver ones instead. `sudo omniput undo` reverses it.

After `install`, open **Omniput** from your applications menu to show the
tray icon; it starts by itself from your next login.

### Adding more computers

Each new computer gets the next hotkey.

- Windows: **Pair a new computer** in the tray menu, or `omniput pair`.
- Linux: pairing runs in the terminal, so stop the service while it does:

      sudo systemctl stop omniput
      sudo omniput pair
      sudo systemctl start omniput

### Switching at screen edges

Choose **Computer layout...** in the tray menu (or run `omniput arrange`)
and drag each computer to the side of this screen where it sits: left,
right, top or bottom, so up to five computers with this one in the middle.

- Pushing the pointer against that edge switches to the computer there.
  Its pointer appears at the matching edge of its screen.
- Only half of each edge switches: by default the bottom half of the left
  and right edges and the right half of the top and bottom edges. Click
  the other half of an edge in the layout window to use it instead. The
  other half and the corners stay free for your desktop's own gestures.
- With several monitors, only outer edges count, so you can still move
  between your own screens.
- Edges don't switch while a key or mouse button is held (dragging a
  window to the edge does nothing).
- Coming back is always **Ctrl+Alt+1**: the other computers see an ordinary
  Bluetooth mouse, so Omniput can't tell where their pointer is.

Edge switching works on Windows and in X11 sessions on Linux. Wayland
doesn't let programs read the pointer's position, so there only the
hotkeys switch.

## Commands

| Command | Does |
|---|---|
| `omniput` or `omniput run` | share the keyboard and mouse |
| `omniput pair` | the same, with pairing open for 5 minutes |
| `omniput list` | the paired computers and their hotkeys |
| `omniput forget N` | remove the computer on Ctrl+Alt+N |
| `omniput arrange` | place computers around this one, for switching at screen edges |
| `omniput check` | check that Bluetooth here can act as a keyboard |
| `omniput install` / `uninstall` | start automatically, or stop doing so; pairings are kept |
| `omniput setup` / `undo` | Linux only: change BlueZ for Omniput, or put it back |

## Limits

- Windows: while a window running as administrator has focus, or on the
  Ctrl+Alt+Del and sign-in screens, Windows doesn't let a normal program see
  the keyboard, so input stays on the main computer there.
- Linux: Bluetooth keyboards and mice can't connect to the main computer
  while Omniput is set up.
- Linux on Wayland: screen edges don't switch (see above).

## Privacy and security

Keystrokes go only to the computer you're typing on. Omniput never logs,
stores or sends them anywhere else, and it has no network access and no
telemetry. Every permission it needs is listed, with the reason, in
[SECURITY.md](SECURITY.md).

## Building from source

Needs Rust 1.92 or later.

    cargo build --release        # target/release/omniput
    cargo test

See [CONTRIBUTING.md](CONTRIBUTING.md) for cross-building, packaging and
testing on real hardware, and [DESIGN.md](DESIGN.md) for how it works.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution you submit for
inclusion in this project, as defined in the Apache-2.0 license, is dual
licensed as above, without any additional terms or conditions.
