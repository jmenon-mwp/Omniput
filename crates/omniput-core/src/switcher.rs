//! The switching state machine. The rules:
//!
//! - A hotkey only records the wanted target; the switch happens once every
//!   key and button is released, so nothing sticks on either side.
//! - Before leaving a computer, an all-released keyboard and mouse report is
//!   sent to it.
//! - Switching to a computer that can't be reached leaves input where it is.
//! - If the active link drops, input returns here.
//! - Pushing the mouse against a screen edge switches to the computer placed
//!   on that side (only while input is here and nothing is held), and puts
//!   that computer's pointer at the edge it came in from.
//!
//! It takes [`Event`]s and returns [`Command`]s; it does no I/O, so it can be
//! tested without hardware. Times are milliseconds on a monotonic clock.

use std::collections::BTreeSet;

use crate::event::{Event, InputEvent};
use crate::hotkey;
use crate::keymap::Usage;
use crate::layout::Side;
use crate::report::Report;
use crate::{MAX_TARGETS, Target};

/// Mouse motion goes out at most once per this many milliseconds (about 100
/// reports a second), unless a key or button forces it.
pub const MOUSE_INTERVAL_MS: u64 = 10;

/// After an edge switch, the other computer's pointer is pushed this far
/// (in mouse counts) towards the side it came in from, so it appears at
/// that edge. Its height there is wherever it was: the other computer's
/// pointer position can't be known.
pub const ENTRY_COUNTS: i32 = 3000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Take over (true) or give back (false) the local keyboard and mouse.
    /// If taking over fails, the runtime skips the rest of this batch and
    /// sends [`Event::CaptureFailed`].
    Capture(bool),
    /// Start connecting; the answer comes as `LinkUp` or `ConnectFailed`.
    Connect {
        slot: u8,
    },
    Send {
        slot: u8,
        report: Report,
    },
    /// Input moved.
    Switched {
        to: Target,
        why: Why,
    },
    /// A switch was given up: the computer can't be reached.
    Unreachable {
        slot: u8,
    },
}

/// Why input moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Hotkey or tray.
    Asked,
    /// The link to this computer dropped.
    LinkLost { slot: u8 },
    /// The local keyboard and mouse couldn't be taken over.
    CaptureFailed,
    /// The computer was removed from the paired list.
    Forgotten,
}

/// What the target computer has been told is pressed.
#[derive(Default)]
struct Remote {
    mods: u8,
    keys: Vec<u8>, // in press order
    buttons: u8,
    dx: i32,
    dy: i32,
    wheel: i32,
}

pub struct Switcher {
    connected: Vec<bool>, // index slot - 1
    target: Target,
    want: Option<Target>,
    connecting: Option<u8>,
    keys_down: BTreeSet<Usage>, // physically held, whatever the target
    buttons_down: u8,
    remote: Remote,
    now: u64,
    busy_until: u64,
    /// The computer on each side (slots, [`Side::index`] order).
    sides: [Option<u8>; 4],
    /// The pending switch came from an edge: (slot, side).
    entry: Option<(u8, Side)>,
    out: Vec<Command>,
}

impl Switcher {
    /// Starts with input here and `paired` computers, none connected.
    pub fn new(paired: u8) -> Self {
        Switcher {
            connected: vec![false; paired.min(MAX_TARGETS) as usize],
            target: Target::Here,
            want: None,
            connecting: None,
            keys_down: BTreeSet::new(),
            buttons_down: 0,
            remote: Remote::default(),
            now: 0,
            busy_until: 0,
            sides: [None; 4],
            entry: None,
            out: Vec::new(),
        }
    }

    pub fn target(&self) -> Target {
        self.target
    }

    /// A switch waiting for keys to be released or a connection.
    pub fn pending(&self) -> Option<Target> {
        self.want
    }

    pub fn paired(&self) -> u8 {
        self.connected.len() as u8
    }

    pub fn is_connected(&self, slot: u8) -> bool {
        self.slot_index(slot).is_some_and(|i| self.connected[i])
    }

    /// When to send [`Event::Tick`] next, if anything is waiting.
    pub fn next_wake(&self) -> Option<u64> {
        self.motion_pending().then_some(self.busy_until)
    }

    /// The paired list changed (pairing added one, or one was forgotten).
    /// Slots keep their order; a removed active target sends input here.
    pub fn set_paired(&mut self, paired: u8, now: u64) -> Vec<Command> {
        self.now = now;
        let paired = paired.min(MAX_TARGETS);
        self.connected.resize(paired as usize, false);
        if matches!(self.want, Some(Target::Remote(s)) if s > paired) {
            self.want = None;
            self.connecting = None;
        }
        if matches!(self.target, Target::Remote(s) if s > paired) {
            self.go_here(Why::Forgotten);
        }
        self.take()
    }

    /// The computer on each side, as slots in [`Side::index`] order.
    pub fn set_sides(&mut self, sides: [Option<u8>; 4]) {
        self.sides = sides;
    }

    pub fn sides(&self) -> [Option<u8>; 4] {
        self.sides
    }

    /// Before exiting: release everything on the target and give input back.
    pub fn shutdown(&mut self, now: u64) -> Vec<Command> {
        self.now = now;
        self.want = None;
        if let Target::Remote(_) = self.target {
            self.release_all();
            self.out.push(Command::Capture(false));
            self.target = Target::Here;
        }
        self.take()
    }

    pub fn handle(&mut self, event: Event, now: u64) -> Vec<Command> {
        self.now = now;
        match event {
            Event::Input(input) => self.input(input),
            Event::LinkUp { slot } => {
                if let Some(i) = self.slot_index(slot) {
                    self.connected[i] = true;
                }
                if self.connecting == Some(slot) {
                    self.connecting = None;
                }
            }
            Event::LinkDown { slot } => {
                if let Some(i) = self.slot_index(slot) {
                    self.connected[i] = false;
                }
                if self.target == Target::Remote(slot) {
                    self.want = None;
                    self.connecting = None;
                    self.go_here(Why::LinkLost { slot });
                } else {
                    self.connect_failed(slot);
                }
            }
            Event::ConnectFailed { slot } => self.connect_failed(slot),
            Event::TrayRequest { slot } => {
                if self.target == Target::Here && self.slot_index(slot).is_some() {
                    self.entry = None;
                    self.want = Some(Target::Remote(slot));
                }
            }
            Event::Edge { side } => {
                let idle = self.keys_down.is_empty() && self.buttons_down == 0;
                if let Some(slot) = self.sides[side.index()]
                    && self.target == Target::Here
                    && self.want.is_none()
                    && idle
                    && self.slot_index(slot).is_some()
                {
                    self.want = Some(Target::Remote(slot));
                    self.entry = Some((slot, side));
                }
            }
            Event::CaptureFailed => {
                if self.target != Target::Here {
                    self.target = Target::Here;
                    self.remote = Remote::default();
                    self.out.push(Command::Capture(false));
                    self.out.push(Command::Switched {
                        to: Target::Here,
                        why: Why::CaptureFailed,
                    });
                }
            }
            Event::ReturnHere => {
                self.want = None;
                self.entry = None;
                self.connecting = None;
                if self.target != Target::Here {
                    self.release_all();
                    self.go_here(Why::Asked);
                }
            }
            Event::Tick => {}
        }
        self.try_switch();
        if self.forwarding() && self.motion_pending() && self.now >= self.busy_until {
            self.flush_motion();
        }
        self.take()
    }

    fn input(&mut self, input: InputEvent) {
        match input {
            InputEvent::Key { usage, down } => {
                if down {
                    self.keys_down.insert(usage);
                    let mods = self.held_mods();
                    if let Some(t) = hotkey::detect(usage, mods, self.paired()) {
                        self.hotkey(t);
                        return;
                    }
                } else {
                    self.keys_down.remove(&usage);
                }
                if self.forwarding() {
                    self.send_key(usage, down);
                }
            }
            InputEvent::Button { button, down } => {
                set_bit(&mut self.buttons_down, button.bit(), down);
                if self.forwarding() {
                    self.flush_motion();
                    set_bit(&mut self.remote.buttons, button.bit(), down);
                    self.send_mouse(0, 0, 0);
                }
            }
            InputEvent::Motion { dx, dy } => {
                if self.forwarding() {
                    self.remote.dx = self.remote.dx.saturating_add(dx);
                    self.remote.dy = self.remote.dy.saturating_add(dy);
                }
            }
            InputEvent::Wheel { notches } => {
                if self.forwarding() {
                    self.remote.wheel = self.remote.wheel.saturating_add(notches);
                }
            }
            InputEvent::Resync { keys, buttons } => {
                self.keys_down = keys.into_iter().collect();
                self.buttons_down = buttons.iter().fold(0, |b, x| b | x.bit());
                if let Target::Remote(_) = self.target {
                    self.release_all();
                }
            }
        }
    }

    fn hotkey(&mut self, t: Target) {
        self.entry = None;
        if t == self.target {
            // Back to where input already is: cancel any pending switch.
            self.want = None;
            self.connecting = None;
            return;
        }
        if matches!(self.target, Target::Remote(_)) && self.want.is_none() {
            self.release_all();
        }
        self.want = Some(t);
        if !matches!(t, Target::Remote(s) if self.connecting == Some(s)) {
            self.connecting = None;
        }
    }

    fn try_switch(&mut self) {
        let Some(want) = self.want else { return };
        if !self.keys_down.is_empty() || self.buttons_down != 0 {
            return;
        }
        match want {
            Target::Here => {
                self.want = None;
                self.go_here(Why::Asked);
            }
            Target::Remote(slot) => {
                if !self.is_connected(slot) {
                    if self.connecting != Some(slot) {
                        self.connecting = Some(slot);
                        self.out.push(Command::Connect { slot });
                    }
                    return;
                }
                self.want = None;
                self.connecting = None;
                if self.target == Target::Here {
                    self.out.push(Command::Capture(true));
                }
                self.remote = Remote::default();
                self.target = want;
                self.out.push(Command::Switched {
                    to: want,
                    why: Why::Asked,
                });
                if let Some((s, side)) = self.entry.take()
                    && s == slot
                {
                    // It came in from `side`, so it appears at the far edge.
                    let (dx, dy) = match side {
                        Side::Left => (ENTRY_COUNTS, 0),
                        Side::Right => (-ENTRY_COUNTS, 0),
                        Side::Top => (0, ENTRY_COUNTS),
                        Side::Bottom => (0, -ENTRY_COUNTS),
                    };
                    self.remote.dx = dx;
                    self.remote.dy = dy;
                }
            }
        }
    }

    fn connect_failed(&mut self, slot: u8) {
        if self.connecting == Some(slot) {
            self.connecting = None;
            if self.want == Some(Target::Remote(slot)) {
                self.want = None;
                self.entry = None;
                self.out.push(Command::Unreachable { slot });
            }
        }
    }

    fn go_here(&mut self, why: Why) {
        if self.target == Target::Here {
            return;
        }
        if why == Why::Forgotten {
            self.release_all(); // a hotkey already released at the key press
        }
        self.remote = Remote::default();
        self.target = Target::Here;
        self.out.push(Command::Capture(false));
        self.out.push(Command::Switched {
            to: Target::Here,
            why,
        });
    }

    /// Input goes to the target only when it is remote and no switch waits.
    fn forwarding(&self) -> bool {
        matches!(self.target, Target::Remote(_)) && self.want.is_none()
    }

    fn held_mods(&self) -> u8 {
        self.keys_down
            .iter()
            .filter_map(|k| k.modifier_bit())
            .fold(0, |a, b| a | b)
    }

    fn send_key(&mut self, usage: Usage, down: bool) {
        self.flush_motion(); // keep motion and key order
        if let Some(bit) = usage.modifier_bit() {
            set_bit(&mut self.remote.mods, bit, down);
        } else {
            self.remote.keys.retain(|&k| k != usage.0);
            if down {
                self.remote.keys.push(usage.0);
            }
        }
        let report = Report::keyboard(self.remote.mods, &self.remote.keys);
        self.send(report);
    }

    fn motion_pending(&self) -> bool {
        self.remote.dx != 0 || self.remote.dy != 0 || self.remote.wheel != 0
    }

    fn flush_motion(&mut self) {
        while self.motion_pending() {
            let (dx, dy, wh) = (
                clamp(self.remote.dx),
                clamp(self.remote.dy),
                clamp(self.remote.wheel),
            );
            self.remote.dx -= dx as i32;
            self.remote.dy -= dy as i32;
            self.remote.wheel -= wh as i32;
            self.send_mouse(dx, dy, wh);
        }
    }

    fn send_mouse(&mut self, dx: i8, dy: i8, wheel: i8) {
        let report = Report::mouse(self.remote.buttons, dx, dy, wheel);
        self.send(report);
    }

    fn send(&mut self, report: Report) {
        if let Target::Remote(slot) = self.target {
            self.out.push(Command::Send { slot, report });
            self.busy_until = self.now + MOUSE_INTERVAL_MS;
        }
    }

    /// Tell the current target that nothing is pressed.
    fn release_all(&mut self) {
        self.remote = Remote::default();
        self.send(Report::KEYBOARD_RELEASED);
        self.send(Report::MOUSE_RELEASED);
    }

    fn slot_index(&self, slot: u8) -> Option<usize> {
        let i = (slot as usize).checked_sub(1)?;
        (i < self.connected.len()).then_some(i)
    }

    fn take(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.out)
    }
}

fn clamp(v: i32) -> i8 {
    v.clamp(-127, 127) as i8
}

fn set_bit(byte: &mut u8, bit: u8, on: bool) {
    if on {
        *byte |= bit;
    } else {
        *byte &= !bit;
    }
}
