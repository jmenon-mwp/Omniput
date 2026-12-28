# macOS feasibility test

Question: can a Mac act as a Bluetooth LE keyboard and mouse (HID over GATT)
from a plain program, using only Apple's public CoreBluetooth interface?

Apple doesn't document this, and the short form of the HID service ID
(0x1812) is refused by macOS. This test declares every attribute in its full
128-bit form instead, which macOS is reported to accept. The test checks
that on your Mac, and then checks that a real computer accepts the result.

`omniput-macos-spike`:

1. checks Bluetooth and this program's Bluetooth permission;
2. publishes the device information, battery and HID services, with the same
   report map as the Linux and Windows versions;
3. advertises as "Omniput test", waits for another computer to pair and
   subscribe;
4. types the letter "a" each time you press Enter in its window, and moves
   the pointer right on `m` + Enter.

It sends only that fixed letter and fixed mouse moves. Everything except the
protocol mode (which computers may read before pairing) requires an
encrypted (paired) link.

## Build (on the Mac)

You need Apple's command line tools and Rust:

    xcode-select --install
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

Then, in the unpacked source folder:

    cargo build --release -p omniput-macos-spike

Output: `target/release/omniput-macos-spike`.

## Test

You need the **Mac** (runs the program) and a **target**: your Linux
machine or Windows PC. An iPhone or Android phone is a good second try.

1. On both, remove any existing Bluetooth pairing between the two.
2. In Terminal, run `./target/release/omniput-macos-spike`. macOS asks
   whether Terminal may use Bluetooth: allow it. If you said no before,
   allow Terminal in System Settings > Privacy & Security > Bluetooth and
   run it again.
3. Read the `[..]`/`[ok]` lines. If it stops, copy the whole window.
4. On the target, add a Bluetooth device and choose "Omniput test" (it may
   show the Mac's own name instead). Accept the pairing prompt on both.
   - Windows: Settings > Bluetooth & devices > Add device > Bluetooth.
   - Linux: the Bluetooth settings, or `bluetoothctl`, then `scan on`,
     `pair <address>`, `trust <address>`, `connect <address>`.
   - Android: Settings > Connected devices > Pair new device.
5. When the program prints that a computer subscribed to the keyboard
   report, open a text editor on the target and click in it. Press Enter in
   the program's window: an "a" should appear. Type `m` and Enter: the
   pointer should move right.
6. `q` and Enter quits. Remove the pairing on both afterwards.

## What to send back

- The program's whole output.
- On the target: what the device shows as (keyboard, mouse, input device or
  computer icon), and any error.
- Whether "a" appeared and whether the pointer moved.
- The macOS version (Apple menu > About This Mac) and the Mac model.
