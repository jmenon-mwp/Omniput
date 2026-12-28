# Windows feasibility test

Question: can a Windows PC act as a Bluetooth LE keyboard and mouse (HID over
GATT) from a plain `.exe`, with no admin rights, no driver and no installer?

`omniput-windows-spike.exe`:

1. checks the Bluetooth adapter (LE, peripheral role, radio on);
2. publishes the HID service (0x1812) with the same report map as the Linux
   version, plus a battery service;
3. advertises, waits for another computer to pair and subscribe;
4. types the letter "a" each time you press Enter in its window, and moves
   the pointer right on `m` + Enter.

It sends only that fixed letter and fixed mouse moves. Every characteristic
requires an encrypted (paired) link.

## Build (on Linux)

    cargo zigbuild --release --target x86_64-pc-windows-gnu -p omniput-windows-spike

Output: `target/x86_64-pc-windows-gnu/release/omniput-windows-spike.exe`.

## Test

You need the **main PC** (a Windows 10/11 PC, runs the program)
and a **target** (another Windows PC; an Android phone is a good second try).

1. On both, open Settings > Bluetooth & devices > Devices and remove any
   existing pairing between the two.
2. On the main PC, copy the `.exe` somewhere (for example Downloads), open
   PowerShell there and run `.\omniput-windows-spike.exe`. If SmartScreen
   warns about an unknown app, choose More info > Run anyway (the test build
   isn't signed). Don't run it as administrator.
3. Read the `[..]`/`[ok]` lines. If it stops, copy the whole window.
4. On the target: Settings > Bluetooth & devices > Add device > Bluetooth.
   The main PC appears under its own name (Settings > System > About on the
   main PC shows it). Choose it and accept the pairing prompt on both
   computers. On an Android phone: Settings > Connected devices > Pair new
   device.
5. When the program prints that a computer subscribed, open Notepad on the
   target and click in it. Press Enter in the program's window: an "a"
   should appear. Type `m` and Enter: the pointer should move right.
6. `q` and Enter quits. Remove the pairing on both computers afterwards.

## What to send back

- The program's whole output.
- On the target: what the device shows as in Bluetooth settings (keyboard,
  mouse, input device or computer icon), and any error it shows.
- Whether "a" appeared and whether the pointer moved.
- Windows version on both (Win+R, `winver`) and, if you know it, the main
  PC's Bluetooth adapter model (Device Manager > Bluetooth).
