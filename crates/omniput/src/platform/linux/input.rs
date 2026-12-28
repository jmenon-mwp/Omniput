//! Local keyboards, mice and touchpads through evdev:
//! devices are found again every 2 s and grabbed while input is remote, so
//! this computer sees nothing. Implements the core's `InputCapture`.
//!
//! Nothing here records or logs keys.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::os::fd::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use evdev::raw_stream::RawDevice;
use evdev::{AbsoluteAxisCode, KeyCode, RelativeAxisCode};
use omniput_core::event::{InputEvent, MouseButton};
use omniput_core::keymap::{self, Usage};
use omniput_core::platform::InputCapture;

use super::codes::*;
use super::touchpad::Touchpad;
use crate::say;

#[derive(Debug)]
pub struct InputError(String);
impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for InputError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Input,
    Touchpad,
}

struct Device {
    dev: RawDevice,
    pad: Option<Touchpad>,
}

#[derive(Default)]
pub struct Evdev {
    devices: BTreeMap<PathBuf, Device>,
    ignored: BTreeSet<PathBuf>,
    captured: bool,
}

/// Which devices to use, and as what.
pub fn classify(dev: &RawDevice) -> Option<Kind> {
    let keys = dev.supported_keys();
    let has_key = |k: u16| keys.is_some_and(|s| s.contains(KeyCode::new(k)));
    let has_abs = dev
        .supported_absolute_axes()
        .is_some_and(|a| a.contains(AbsoluteAxisCode(ABS_X)));
    let has_rel = dev
        .supported_relative_axes()
        .is_some_and(|r| r.contains(RelativeAxisCode(REL_X)));
    if has_key(BTN_TOOL_FINGER) && has_abs {
        Some(Kind::Touchpad)
    } else if has_key(KEY_A) || (has_rel && has_key(BTN_LEFT)) {
        Some(Kind::Input)
    } else {
        None
    }
}

/// Keyboards and mice connected over Bluetooth: `setup` would cut them off.
pub fn bluetooth_input_devices() -> Vec<String> {
    event_paths()
        .into_iter()
        .filter_map(|p| RawDevice::open(p).ok())
        .filter(|d| d.input_id().bus_type().0 == BUS_BLUETOOTH && classify(d).is_some())
        .map(|d| d.name().unwrap_or("unnamed device").to_string())
        .collect()
}

fn event_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir("/dev/input")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();
    paths.sort();
    paths
}

fn button(code: u16) -> Option<MouseButton> {
    match code {
        BTN_LEFT => Some(MouseButton::Left),
        BTN_RIGHT => Some(MouseButton::Right),
        BTN_MIDDLE => Some(MouseButton::Middle),
        _ => None,
    }
}

impl Evdev {
    /// Open devices that appeared, forget ones that went away. Returns a
    /// resync when a new device already has keys held.
    pub fn rescan(&mut self) -> Option<InputEvent> {
        let paths: BTreeSet<PathBuf> = event_paths().into_iter().collect();
        self.ignored.retain(|p| paths.contains(p));
        let mut held = false;
        for path in paths {
            if self.devices.contains_key(&path) || self.ignored.contains(&path) {
                continue;
            }
            let Ok(mut dev) = RawDevice::open(&path) else {
                continue; // not ready yet, or no permission: try again later
            };
            let Some(kind) = classify(&dev) else {
                self.ignored.insert(path);
                continue;
            };
            if self.captured && dev.grab().is_err() {
                continue;
            }
            held |= dev.get_key_state().is_ok_and(|k| k.iter().next().is_some());
            let pad = (kind == Kind::Touchpad).then(|| {
                let mut res = [0; 2];
                if let Ok(info) = dev.get_absinfo() {
                    for (axis, i) in info {
                        match axis.0 {
                            ABS_X => res[0] = i.resolution(),
                            ABS_Y => res[1] = i.resolution(),
                            _ => {}
                        }
                    }
                }
                Touchpad::new(res)
            });
            say!(
                "  using {} ({})",
                dev.name().unwrap_or("unnamed device"),
                if pad.is_some() { "touchpad" } else { "input" }
            );
            self.devices.insert(path, Device { dev, pad });
        }
        held.then(|| self.held())
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    pub fn fds(&self) -> Vec<(PathBuf, RawFd)> {
        self.devices
            .iter()
            .map(|(p, d)| (p.clone(), d.dev.as_raw_fd()))
            .collect()
    }

    /// Read what a device has. An unplugged device is dropped, and a resync
    /// follows so nothing stays held.
    pub fn read(&mut self, path: &PathBuf, out: &mut Vec<InputEvent>) {
        let Some(device) = self.devices.get_mut(path) else {
            return;
        };
        let fetched: std::io::Result<Vec<(u16, u16, i32, f64)>> =
            device.dev.fetch_events().map(|events| {
                events
                    .map(|e| {
                        let t = e
                            .timestamp()
                            .duration_since(UNIX_EPOCH)
                            .map_or(0.0, |d| d.as_secs_f64());
                        (e.event_type().0, e.code(), e.value(), t)
                    })
                    .collect()
            });
        let events = match fetched {
            Ok(events) => events,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
            Err(_) => {
                self.devices.remove(path);
                out.push(self.held());
                return;
            }
        };
        for (kind, code, value, time) in events {
            if kind == EV_SYN && code == SYN_DROPPED {
                out.push(self.held());
                continue;
            }
            let device = self.devices.get_mut(path).unwrap();
            if let Some(pad) = device.pad.as_mut() {
                pad.event(kind, code, value, time, out);
                // A touchpad's own keys (rare) still count as keys.
                if kind == EV_KEY
                    && value != 2
                    && let Some(usage) = keymap::from_evdev(code)
                {
                    out.push(InputEvent::Key {
                        usage,
                        down: value != 0,
                    });
                }
                continue;
            }
            match kind {
                EV_KEY if value != 2 => {
                    // value 2 is auto-repeat: the other computer repeats itself
                    if let Some(b) = button(code) {
                        out.push(InputEvent::Button {
                            button: b,
                            down: value != 0,
                        });
                    } else if let Some(usage) = keymap::from_evdev(code) {
                        out.push(InputEvent::Key {
                            usage,
                            down: value != 0,
                        });
                    }
                }
                EV_REL => match code {
                    REL_X => out.push(InputEvent::Motion { dx: value, dy: 0 }),
                    REL_Y => out.push(InputEvent::Motion { dx: 0, dy: value }),
                    REL_WHEEL => out.push(InputEvent::Wheel { notches: value }),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// What every device says is held right now.
    pub fn held(&self) -> InputEvent {
        let mut keys = BTreeSet::new();
        let mut buttons = Vec::new();
        for d in self.devices.values() {
            for k in d
                .dev
                .get_key_state()
                .into_iter()
                .flat_map(|s| s.iter().collect::<Vec<_>>())
            {
                if let Some(b) = button(k.code()) {
                    if !buttons.contains(&b) {
                        buttons.push(b);
                    }
                } else if let Some(u) = keymap::from_evdev(k.code()) {
                    keys.insert(u);
                }
            }
        }
        InputEvent::Resync {
            keys: keys.into_iter().collect::<Vec<Usage>>(),
            buttons,
        }
    }

    pub fn release(&mut self) {
        for d in self.devices.values_mut() {
            let _ = d.dev.ungrab();
        }
        self.captured = false;
    }
}

impl InputCapture for Evdev {
    type Error = InputError;

    fn set_captured(&mut self, captured: bool) -> Result<(), InputError> {
        if !captured {
            self.release();
            return Ok(());
        }
        for d in self.devices.values_mut() {
            if let Err(e) = d.dev.grab() {
                let name = d.dev.name().unwrap_or("a device").to_string();
                self.release();
                say!("Could not take over {name} ({e}); another program may be holding it.");
                return Err(InputError(format!("could not grab {name}")));
            }
        }
        self.captured = true;
        Ok(())
    }
}

impl Drop for Evdev {
    fn drop(&mut self) {
        self.release();
    }
}
