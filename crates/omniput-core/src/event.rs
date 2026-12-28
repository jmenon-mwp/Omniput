//! Input as the core sees it, after platform code has translated it.

use crate::keymap::Usage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl MouseButton {
    /// Its bit in the mouse report.
    pub fn bit(self) -> u8 {
        match self {
            MouseButton::Left => 1,
            MouseButton::Right => 2,
            MouseButton::Middle => 4,
        }
    }
}

/// One physical input event. Keys are already USB HID usages, so the core
/// never sees an OS key code. Key repeats are dropped by the platform: the
/// target computer repeats keys itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Key {
        usage: Usage,
        down: bool,
    },
    Button {
        button: MouseButton,
        down: bool,
    },
    /// Relative motion in mouse counts.
    Motion {
        dx: i32,
        dy: i32,
    },
    /// Vertical wheel, in notches (positive = away from the user).
    Wheel {
        notches: i32,
    },
    /// The platform lost events (for example evdev SYN_DROPPED) and read
    /// what is physically held now. The target gets an all-released report.
    Resync {
        keys: Vec<Usage>,
        buttons: Vec<MouseButton>,
    },
}

/// Everything that can happen to the switcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Input(InputEvent),
    /// A connection to paired computer `slot` came up.
    LinkUp {
        slot: u8,
    },
    /// A connection went down, or the computer removed this device.
    LinkDown {
        slot: u8,
    },
    /// A [`crate::switcher::Command::Connect`] failed: the computer is off,
    /// out of range or refused.
    ConnectFailed {
        slot: u8,
    },
    /// The tray asked to switch (only allowed while input is here).
    TrayRequest {
        slot: u8,
    },
    /// The mouse was pushed against the switching part of a screen edge
    /// (see [`crate::layout::EdgeWatch`]). Switches to the computer on that
    /// side, only while input is here and nothing is held.
    Edge {
        side: crate::layout::Side,
    },
    /// Taking over the local keyboard and mouse failed (another program
    /// holds them); input stays here.
    CaptureFailed,
    /// Input must come back here now, whatever is held: the screen locked,
    /// or Windows switched to the secure desktop (Ctrl+Alt+Del, UAC), where
    /// the platform can't see the keyboard. Follow it with a `Resync`.
    ReturnHere,
    /// Time passed; lets the switcher send batched mouse motion. See
    /// [`crate::switcher::Switcher::next_wake`].
    Tick,
}
