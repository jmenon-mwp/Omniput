//! Basic touchpad: move, two-finger scroll, tap and click, turning raw
//! evdev touchpad events into the core's mouse events.

use omniput_core::event::{InputEvent, MouseButton};

use super::codes::*;

const COUNTS_PER_MM: f64 = 14.0;
const MM_PER_NOTCH: f64 = 6.0;
const TAP_SECONDS: f64 = 0.2;
const TAP_MM: f64 = 1.5;

pub struct Touchpad {
    res: [f64; 2], // units per mm
    pos: [Option<i32>; 2],
    last: [Option<i32>; 2],
    fingers: u8,
    max_fingers: u8,
    touching: bool,
    clicked: bool,
    moved: f64,
    start: f64,
    click: MouseButton,
    // fractions not yet sent
    dx: f64,
    dy: f64,
    wheel: f64,
}

impl Touchpad {
    /// `res`: the X and Y resolutions the device reports (0 = unknown).
    pub fn new(res: [i32; 2]) -> Touchpad {
        let r = |v: i32| if v > 0 { v as f64 } else { 40.0 };
        Touchpad {
            res: [r(res[0]), r(res[1])],
            pos: [None; 2],
            last: [None; 2],
            fingers: 0,
            max_fingers: 0,
            touching: false,
            clicked: false,
            moved: 0.0,
            start: 0.0,
            click: MouseButton::Left,
            dx: 0.0,
            dy: 0.0,
            wheel: 0.0,
        }
    }

    /// One evdev event (`time` in seconds); pushes what it means to `out`.
    pub fn event(
        &mut self,
        kind: u16,
        code: u16,
        value: i32,
        time: f64,
        out: &mut Vec<InputEvent>,
    ) {
        let button =
            |out: &mut Vec<InputEvent>, button, down| out.push(InputEvent::Button { button, down });
        match (kind, code) {
            (EV_ABS, ABS_X) => self.pos[0] = Some(value),
            (EV_ABS, ABS_Y) => self.pos[1] = Some(value),
            (EV_KEY, BTN_TOOL_FINGER | BTN_TOOL_DOUBLETAP | BTN_TOOL_TRIPLETAP) => {
                if value != 0 {
                    self.fingers = match code {
                        BTN_TOOL_FINGER => 1,
                        BTN_TOOL_DOUBLETAP => 2,
                        _ => 3,
                    };
                    self.max_fingers = self.max_fingers.max(self.fingers);
                }
                self.last = [None; 2]; // finger count changed: no jump
            }
            (EV_KEY, BTN_TOUCH) => {
                self.touching = value != 0;
                self.last = [None; 2];
                if value != 0 {
                    self.start = time;
                    self.moved = 0.0;
                    self.clicked = false;
                    self.max_fingers = self.fingers;
                } else if !self.clicked && self.moved < TAP_MM && time - self.start < TAP_SECONDS {
                    let b = if self.max_fingers == 2 {
                        MouseButton::Right
                    } else {
                        MouseButton::Left
                    };
                    button(out, b, true);
                    button(out, b, false);
                }
            }
            (EV_KEY, BTN_LEFT) => {
                self.clicked = true;
                if value != 0 {
                    self.click = if self.fingers == 2 {
                        MouseButton::Right
                    } else {
                        MouseButton::Left
                    };
                }
                button(out, self.click, value != 0);
            }
            (EV_KEY, BTN_RIGHT) => {
                self.clicked = true;
                button(out, MouseButton::Right, value != 0);
            }
            (EV_KEY, BTN_MIDDLE) => {
                self.clicked = true;
                button(out, MouseButton::Middle, value != 0);
            }
            (EV_SYN, SYN_REPORT) if self.touching => self.frame(out),
            _ => {}
        }
    }

    fn frame(&mut self, out: &mut Vec<InputEvent>) {
        let mut mm = [0.0; 2];
        for i in 0..2 {
            if let Some(p) = self.pos[i] {
                if let Some(l) = self.last[i] {
                    mm[i] = (p - l) as f64 / self.res[i];
                }
                self.last[i] = Some(p);
            }
        }
        self.moved += mm[0].abs() + mm[1].abs();
        match self.fingers {
            1 => {
                self.dx += mm[0] * COUNTS_PER_MM;
                self.dy += mm[1] * COUNTS_PER_MM;
                let (dx, dy) = (self.dx.trunc(), self.dy.trunc());
                self.dx -= dx;
                self.dy -= dy;
                if dx != 0.0 || dy != 0.0 {
                    out.push(InputEvent::Motion {
                        dx: dx as i32,
                        dy: dy as i32,
                    });
                }
            }
            2 => {
                self.wheel += mm[1] / MM_PER_NOTCH;
                let notches = self.wheel.trunc();
                self.wheel -= notches;
                if notches != 0.0 {
                    out.push(InputEvent::Wheel {
                        notches: notches as i32,
                    });
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Pad {
        pad: Touchpad,
        out: Vec<InputEvent>,
        t: f64,
    }

    impl Pad {
        fn new() -> Pad {
            Pad {
                pad: Touchpad::new([10, 10]),
                out: vec![],
                t: 100.0,
            }
        }
        fn ev(&mut self, kind: u16, code: u16, value: i32) {
            self.pad.event(kind, code, value, self.t, &mut self.out);
        }
        fn touch(&mut self, fingers: u16, x: i32, y: i32) {
            self.ev(EV_KEY, fingers, 1);
            self.ev(EV_KEY, BTN_TOUCH, 1);
            self.at(x, y);
        }
        fn at(&mut self, x: i32, y: i32) {
            self.ev(EV_ABS, ABS_X, x);
            self.ev(EV_ABS, ABS_Y, y);
            self.ev(EV_SYN, SYN_REPORT, 0);
        }
        fn lift(&mut self, fingers: u16) {
            self.ev(EV_KEY, BTN_TOUCH, 0);
            self.ev(EV_KEY, fingers, 0);
        }
        fn take(&mut self) -> Vec<InputEvent> {
            std::mem::take(&mut self.out)
        }
    }

    fn click(button: MouseButton) -> Vec<InputEvent> {
        vec![
            InputEvent::Button { button, down: true },
            InputEvent::Button {
                button,
                down: false,
            },
        ]
    }

    #[test]
    fn one_finger_moves_without_a_jump_at_touch_down() {
        let mut p = Pad::new();
        p.touch(BTN_TOOL_FINGER, 500, 500);
        assert!(p.take().is_empty(), "the first position is not a move");
        p.at(510, 495); // 1 mm right, 0.5 mm up at 10 units/mm
        assert_eq!(p.take(), [InputEvent::Motion { dx: 14, dy: -7 }]);
    }

    #[test]
    fn small_moves_add_up() {
        let mut p = Pad::new();
        p.touch(BTN_TOOL_FINGER, 0, 0);
        p.at(0, 0);
        for x in 1..=5 {
            p.at(x, 0); // 0.1 mm = 1.4 counts each
        }
        let total: i32 = p
            .take()
            .iter()
            .map(|e| match e {
                InputEvent::Motion { dx, .. } => *dx,
                _ => 0,
            })
            .sum();
        assert_eq!(total, 7);
    }

    #[test]
    fn two_fingers_scroll() {
        let mut p = Pad::new();
        p.touch(BTN_TOOL_DOUBLETAP, 0, 0);
        p.at(0, 130); // 13 mm = 2 notches and a bit
        assert_eq!(p.take(), [InputEvent::Wheel { notches: 2 }]);
    }

    #[test]
    fn quick_tap_clicks() {
        let mut p = Pad::new();
        p.touch(BTN_TOOL_FINGER, 0, 0);
        p.t += 0.1;
        p.lift(BTN_TOOL_FINGER);
        assert_eq!(p.take(), click(MouseButton::Left));
    }

    #[test]
    fn two_finger_tap_is_a_right_click() {
        let mut p = Pad::new();
        p.touch(BTN_TOOL_DOUBLETAP, 0, 0);
        p.t += 0.1;
        p.lift(BTN_TOOL_DOUBLETAP);
        assert_eq!(p.take(), click(MouseButton::Right));
    }

    #[test]
    fn slow_or_moving_touches_are_not_taps() {
        let mut p = Pad::new();
        p.touch(BTN_TOOL_FINGER, 0, 0);
        p.t += 0.5;
        p.lift(BTN_TOOL_FINGER);
        assert!(p.take().is_empty());
        p.touch(BTN_TOOL_FINGER, 0, 0);
        p.at(30, 0);
        p.take();
        p.lift(BTN_TOOL_FINGER);
        assert!(p.take().is_empty());
    }

    #[test]
    fn physical_click_with_two_fingers_is_right() {
        let mut p = Pad::new();
        p.touch(BTN_TOOL_DOUBLETAP, 0, 0);
        p.ev(EV_KEY, BTN_LEFT, 1);
        p.ev(EV_KEY, BTN_LEFT, 0);
        p.lift(BTN_TOOL_DOUBLETAP);
        assert_eq!(p.take(), click(MouseButton::Right), "and no extra tap");
    }
}
