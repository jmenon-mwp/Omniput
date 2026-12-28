# Omniput design

Omniput turns one computer (the **main computer**) into a standard Bluetooth
keyboard and mouse for up to eight other computers (**targets**). Targets
need no software: they pair with it like any Bluetooth keyboard.

## Behavior

| Hotkey | Input goes to |
|---|---|
| Ctrl+Alt+1 | this computer |
| Ctrl+Alt+2 … 9 | paired computers, in pairing order |

Either Ctrl and either Alt count. The rules:

1. A hotkey only records the wanted target. The switch happens once every key
   and button is physically released, so no key sticks on either side.
2. Before leaving a target, Omniput sends it an all-released keyboard and
   mouse report.
3. If the new target can't be reached, input stays where it is and the
   tray says why.
4. If the active link drops, or Omniput exits or crashes, input returns to
   the main computer. The local grab or hooks die with the process, so the
   operating system gets input back.
5. Only paired computers are accepted, over encrypted links.
6. Key repeat is left to the target, which repeats keys itself. Mouse motion
   is batched to about 100 reports a second, clamped to −127…127 per report,
   and flushed before any key or button so that order is kept.
7. Pressing the hotkey for where input already is cancels a waiting switch.

The tray icon shows:

- the current target;
- the named computers and whether each is connected;
- a menu to switch, used only while input is here;
- notifications for switches and lost links.

## Architecture

```
          ┌──────────── omniput (one binary per OS) ────────────┐
 keyboard │  platform/<os>                 omniput-core         │  Bluetooth
 + mouse ─┼─► InputCapture ──Event──►  Switcher (no I/O)  ──┐    │
          │                                 │ Command        │    │
          │   Tray ◄── tray state ──────────┤                │    │
          │   HidTransport ◄── Send/Connect ┘                └────┼─► targets
          └──────────────────────────────────────────────────────┘
```

**`omniput-core`** has no OS code. It holds:

- `switcher`, a sans-I/O state machine: platform code feeds it events
  (input, link up or down, connect failed, tray request, tick) and carries
  out the commands it returns (capture on or off, connect, send report,
  switched, unreachable). `tests/switching.rs` checks every rule above with
  a fake input source, transport and tray.
- `hotkey`, `keymap` and `report`:
  - Platforms translate native key codes to USB HID usages (page 0x07)
    using tables kept here as plain data: Linux evdev codes and Windows
    set-1 scan codes.
  - One HID report descriptor serves every platform: report 1 is the
    keyboard (8 bytes, 5 LEDs), report 2 is the mouse (3 buttons, x, y,
    wheel).
- `config`: TOML with the ordered list of paired computers (name and
  Bluetooth id) and, on Linux, the adapter.
- `platform`: the three traits.
  - `InputCapture`: capture on or off.
  - `HidTransport`: connect, send.
  - `Tray`: show, notify.
- `runtime`: feeds events to the switcher, carries out its commands through
  the traits, and turns failures back into events. A failed send becomes
  "link down"; a failed capture becomes "capture failed".

The switcher tracks which keys and buttons are physically held from the
events themselves. When the platform loses events (evdev `SYN_DROPPED`), it
sends `Resync` with what the devices say is held, so no polling is needed
while a switch waits.

**`omniput`** is the program. `#[cfg(target_os)]` compiles exactly one of
`platform/linux`, `platform/win` or `platform/macos`.

## Linux

Code: `crates/omniput/src/platform/linux/`. Bluetooth Classic HID, which
every target supports.

- **Capture (`input.rs`, `touchpad.rs`):** evdev.
  - **Devices:** found again every 2 s. While input is remote they are
    grabbed, so this computer sees nothing.
  - **Dropped events:** `SYN_DROPPED` sends a `Resync` with what each device
    says is held.
  - **Touchpad:** move, two-finger scroll, tap, and click (two fingers for
    right). Fractions of a count are carried over rather than lost.
- **Transport (`l2cap.rs`, `hidp.rs`):** the L2CAP control and interrupt
  channels (PSM 17 and 19), opened through `libc`.
  - **Security:** level medium on every socket: paired and encrypted only.
    Unknown addresses are closed at once unless pairing is in progress.
  - **Connecting:** non-blocking, with a 6 s limit per channel, reported
    back as events, so calling a computer that's off never freezes input.
    Sends give up after 1 s.
- **BlueZ (`bluez.rs`):** D-Bus through `zbus` (pure Rust).
  - **Registration:** powers the adapter and registers the SDP record with
    `ProfileManager1`. While pairing, it is also the `DisplayYesNo` agent
    that asks in the terminal, and it sets the adapter class to
    keyboard/mouse.
  - **Its own thread:** BlueZ drops a registration when the D-Bus
    connection closes, so that connection lives on its own thread.
- **BlueZ's input plugin** holds PSM 17 and 19 for Bluetooth keyboards
  connecting *to* this computer. `setup` adds a systemd drop-in that starts
  `bluetoothd` with `--noplugin=input`; `undo` removes it. LE keyboards
  (the `hog` plugin) are not affected.
- **Service (`setup.rs`):** `install` creates an `omniput` system user
  and a sandboxed systemd unit. The rights and the reasons are in
  [SECURITY.md](SECURITY.md).
- **Tray (`control.rs`, `tray.rs`):** `omniput tray` runs as your user: a
  StatusNotifierItem (`ksni`) with notifications over
  `org.freedesktop.Notifications`. It talks to the service over
  `/run/omniput/control.sock`, which carries names, states and
  notification texts, never input.

## Windows

Code: `crates/omniput/src/platform/win/`. One `.exe` with no console of its
own; commands run from a terminal print there.

- **Transport (`ble.rs`):** Bluetooth LE HID over GATT through the WinRT
  `GattServiceProvider`. No driver and no admin rights.
  - **Service:** HID (0x1812): HID Information, the Report Map, Protocol
    Mode, HID Control Point, and Report characteristics, each with a Report
    Reference (keyboard input, keyboard LEDs output, mouse input). A
    battery service is started first.
  - **Protection:** every characteristic requires
    `GattProtectionLevel::EncryptionRequired`.
  - **Connections:** an LE peripheral can't call a computer. Paired
    computers connect when Omniput advertises, and one counts as connected
    while it is subscribed to the keyboard report. A hotkey for a computer
    that isn't connected waits 6 s for it; if it doesn't come, input stays.
  - **Reports:** each goes only to the active computer, with
    `NotifyValueForSubscribedClientAsync`. A failed delivery counts as a lost
    link.
  - **Identity:** computers are identified by the device id of their GATT
    session, which is their bonded identity.
- **Advertising:** always connectable, so paired computers can reconnect;
  discoverable only during a 5-minute pairing window. The first new
  computer that subscribes in that window gets the next hotkey, and the
  window closes. A computer that pairs with Windows outside the window gets
  no input.
- **Startup check:** the adapter, whether the radio is on, LE support and
  `IsPeripheralRoleSupported`. If any fails, Omniput says plainly that this
  adapter can't be a Bluetooth keyboard.
- **Capture (`hooks.rs`):** `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on their own
  thread.
  - While captured, every key and mouse event is swallowed, so the local PC
    sees nothing and the cursor stays put.
  - Motion comes from Raw Input (relative, real devices only), falling back
    to the hook's position if Raw Input is silent.
  - Keys map by scan code plus the extended flag; Num Lock and Pause, which
    share a scan code, map by virtual key.
  - Injected input (on-screen keyboards, remote tools) is never forwarded.
  - A desktop switch (lock screen, Ctrl+Alt+Del, UAC) returns input here,
    because the hooks see nothing on those desktops.
- **Tray (`tray.rs`):** Win32 `Shell_NotifyIcon`, drawing the logo in the
  state's color: blue is here, green is on another computer, gray is nobody
  connected, amber is pairing.
- **Startup:** `install` copies the program to
  `%LOCALAPPDATA%\Programs\Omniput` and adds an `HKCU\...\Run` entry. One
  copy runs per session (a `Local\Omniput` mutex). The running app reloads
  the config when `omniput forget` changes it.

## macOS

Not supported yet as a main computer; a Mac works as a target.

macOS refuses to let apps publish the standard HID service in its usual
short form. `spikes/macos-ble-hid` tests whether declaring it in full
128-bit form works, and whether real targets accept the result. Classic HID
isn't an option: macOS keeps the HID channels for its own Bluetooth stack.

## Libraries

All are licensed compatibly with MIT OR Apache-2.0.

| Crate | License | Use |
|---|---|---|
| clap | MIT OR Apache-2.0 | command line |
| serde, serde_json, toml | MIT OR Apache-2.0 | config, tray messages |
| thiserror | MIT OR Apache-2.0 | errors |
| evdev | Apache-2.0 OR MIT | Linux input |
| libc | MIT OR Apache-2.0 | Linux sockets |
| zbus | MIT | BlueZ and notifications over D-Bus |
| ksni | Unlicense | Linux tray |
| windows | MIT OR Apache-2.0 | WinRT and Win32 |
| embed-resource | MIT | Windows icon (build time) |
| objc2, objc2-foundation, objc2-core-bluetooth, dispatch2 | MIT, or Zlib OR Apache-2.0 OR MIT | macOS test program |

Every crate in the full dependency tree is under MIT, Apache-2.0, Zlib or
the Unlicense (`ksni`, `memchr`), plus the Unicode-3.0 data license for
`unicode-ident`, a build-time dependency. No code from other projects is
copied.
