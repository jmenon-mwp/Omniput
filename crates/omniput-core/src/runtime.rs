//! Connects the [`Switcher`] to the platform: feeds it events and carries
//! out its commands through the platform traits.

use std::collections::VecDeque;

use crate::Target;
use crate::event::Event;
use crate::platform::{HidTransport, InputCapture, Tray, TrayState};
use crate::switcher::{Command, Switcher, Why};

pub struct Runtime<I, T, Y> {
    switcher: Switcher,
    capture: I,
    transport: T,
    tray: Y,
    names: Vec<String>,
    shown: Option<TrayState>,
}

impl<I: InputCapture, T: HidTransport, Y: Tray> Runtime<I, T, Y> {
    /// `names`: the paired computers in hotkey order.
    pub fn new(capture: I, transport: T, tray: Y, names: Vec<String>) -> Self {
        let mut rt = Runtime {
            switcher: Switcher::new(names.len() as u8),
            capture,
            transport,
            tray,
            names,
            shown: None,
        };
        rt.refresh_tray();
        rt
    }

    pub fn switcher(&self) -> &Switcher {
        &self.switcher
    }

    pub fn capture(&self) -> &I {
        &self.capture
    }

    pub fn capture_mut(&mut self) -> &mut I {
        &mut self.capture
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn tray(&self) -> &Y {
        &self.tray
    }

    pub fn tray_mut(&mut self) -> &mut Y {
        &mut self.tray
    }

    /// Names of the paired computers, in hotkey order.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// When to call `handle(Event::Tick, ..)` next, if anything is waiting.
    pub fn next_wake(&self) -> Option<u64> {
        self.switcher.next_wake()
    }

    pub fn handle(&mut self, event: Event, now: u64) {
        let mut queue = VecDeque::from([event]);
        while let Some(event) = queue.pop_front() {
            let commands = self.switcher.handle(event, now);
            self.run(commands, &mut queue);
        }
        self.refresh_tray();
    }

    /// The paired list changed: new names in hotkey order.
    pub fn set_computers(&mut self, names: Vec<String>, now: u64) {
        let commands = self.switcher.set_paired(names.len() as u8, now);
        let mut queue = VecDeque::new();
        self.run(commands, &mut queue);
        self.names = names;
        while let Some(event) = queue.pop_front() {
            let commands = self.switcher.handle(event, now);
            self.run(commands, &mut queue);
        }
        self.refresh_tray();
    }

    /// The computer on each side changed (slots in
    /// [`crate::layout::Side::index`] order).
    pub fn set_sides(&mut self, sides: [Option<u8>; 4]) {
        self.switcher.set_sides(sides);
    }

    /// Release everything on the target and give input back.
    pub fn shutdown(&mut self, now: u64) {
        let commands = self.switcher.shutdown(now);
        self.run(commands, &mut VecDeque::new());
    }

    fn run(&mut self, commands: Vec<Command>, queue: &mut VecDeque<Event>) {
        let mut dead = Vec::new();
        for command in commands {
            match command {
                Command::Capture(on) => {
                    if self.capture.set_captured(on).is_err() && on {
                        queue.push_back(Event::CaptureFailed);
                        return; // the rest is the switch that just failed
                    }
                }
                Command::Connect { slot } => {
                    if self.transport.connect(slot).is_err() {
                        queue.push_back(Event::ConnectFailed { slot });
                    }
                }
                Command::Send { slot, report } => {
                    if !dead.contains(&slot) && self.transport.send(slot, &report).is_err() {
                        dead.push(slot);
                        queue.push_back(Event::LinkDown { slot });
                    }
                }
                Command::Switched { to, why } => self.announce(to, why),
                Command::Unreachable { slot } => {
                    let title = format!("Could not reach {}", self.name(slot));
                    self.tray
                        .notify(&title, "Check that it is on and Bluetooth is enabled.");
                }
            }
        }
    }

    fn announce(&mut self, to: Target, why: Why) {
        let (title, body) = match (to, why) {
            (Target::Remote(slot), _) => (
                format!("Now on {}", self.name(slot)),
                "Press Ctrl+Alt+1 to come back.".to_string(),
            ),
            (Target::Here, Why::LinkLost { slot }) => (
                "Back on this computer".to_string(),
                format!("The connection to {} was lost.", self.name(slot)),
            ),
            (Target::Here, Why::CaptureFailed) => (
                "Staying on this computer".to_string(),
                "Could not take over the keyboard and mouse; another program may be \
                 holding them."
                    .to_string(),
            ),
            (Target::Here, Why::Forgotten) => (
                "Back on this computer".to_string(),
                "That computer was removed.".to_string(),
            ),
            (Target::Here, Why::Asked) => ("Back on this computer".to_string(), String::new()),
        };
        self.tray.notify(&title, &body);
    }

    fn name(&self, slot: u8) -> String {
        self.names
            .get(slot as usize - 1)
            .cloned()
            .unwrap_or_else(|| format!("computer {}", slot + 1))
    }

    fn refresh_tray(&mut self) {
        let state = TrayState {
            target: self.switcher.target(),
            computers: (1..=self.switcher.paired())
                .map(|slot| (self.name(slot), self.switcher.is_connected(slot)))
                .collect(),
        };
        if self.shown.as_ref() != Some(&state) {
            self.tray.show(&state);
            self.shown = Some(state);
        }
    }
}
