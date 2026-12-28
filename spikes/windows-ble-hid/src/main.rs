//! Feasibility test: can a Windows PC act as a Bluetooth LE
//! keyboard and mouse (HID over GATT) from a plain, unpackaged .exe, without
//! admin rights? It checks the adapter, publishes the HID service, waits for
//! another computer to pair and subscribe, then types the letter "a" each
//! time Enter is pressed (and moves the pointer on "m").
//!
//! It sends only the fixed letter "a" and fixed mouse moves. It reads
//! nothing from this PC's keyboard except lines typed into its own console.

#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    let code = match win::run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("\nSTOPPED: {e}");
            1
        }
    };
    win::wait_for_enter("\nPress Enter to close.");
    std::process::exit(code);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This test program runs on Windows only.");
    std::process::exit(2);
}
