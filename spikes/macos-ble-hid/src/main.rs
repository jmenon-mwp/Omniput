//! Feasibility test: can a Mac act as a Bluetooth LE keyboard
//! and mouse (HID over GATT) from a plain command-line program? It checks
//! Bluetooth, publishes the HID service, waits for another computer to pair
//! and subscribe, then types the letter "a" each time Enter is pressed (and
//! moves the pointer on "m").
//!
//! It sends only the fixed letter "a" and fixed mouse moves. It reads
//! nothing from this Mac's keyboard except lines typed into its own window.

#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
fn main() {
    mac::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This test program runs on macOS only.");
    std::process::exit(2);
}
