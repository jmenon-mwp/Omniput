//! OS-independent core of Omniput.
//!
//! Nothing in this crate touches the operating system. Platform code feeds
//! [`event::Event`]s into the [`switcher::Switcher`] and carries out the
//! [`switcher::Command`]s it returns, through the traits in [`platform`].
//! That keeps the switching rules testable with fake input and a fake
//! transport.

pub mod config;
pub mod event;
pub mod hotkey;
pub mod keymap;
pub mod layout;
pub mod platform;
pub mod report;
pub mod runtime;
pub mod switcher;

/// Where input goes. `Here` is this computer (Ctrl+Alt+1); `Remote(n)` is
/// the n-th paired computer, from 1 (Ctrl+Alt+2 is `Remote(1)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Here,
    Remote(u8),
}

/// At most eight paired computers: Ctrl+Alt+2 to Ctrl+Alt+9.
pub const MAX_TARGETS: u8 = 8;
