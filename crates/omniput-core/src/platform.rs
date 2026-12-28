//! The three things each OS provides. Implementations live in the
//! `omniput` binary under `platform/<os>`; tests use fakes.
//!
//! Platform code turns what happens (input, links coming and going) into
//! [`crate::event::Event`]s for [`crate::runtime::Runtime::handle`].

use crate::Target;
use crate::report::Report;

/// The local keyboard and mouse.
pub trait InputCapture {
    type Error: std::error::Error;

    /// `true`: input goes only to Omniput and the local computer sees
    /// nothing (evdev grab; on Windows the hooks swallow events and the
    /// cursor stays put). `false`: input works locally again.
    fn set_captured(&mut self, captured: bool) -> Result<(), Self::Error>;
}

/// The Bluetooth keyboard and mouse the other computers see.
pub trait HidTransport {
    type Error: std::error::Error;

    /// Start connecting to paired computer `slot`. The result arrives later
    /// as `Event::LinkUp` or `Event::ConnectFailed`; an error here counts as
    /// `ConnectFailed`.
    fn connect(&mut self, slot: u8) -> Result<(), Self::Error>;

    /// Send one report to `slot`. An error means the link is gone.
    fn send(&mut self, slot: u8, report: &Report) -> Result<(), Self::Error>;
}

/// What the tray icon shows. Holds names and states, never input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayState {
    pub target: Target,
    /// Paired computers in hotkey order: (name, connected).
    pub computers: Vec<(String, bool)>,
}

pub trait Tray {
    fn show(&mut self, state: &TrayState);
    fn notify(&mut self, title: &str, body: &str);
}
