//! The switching rules, end to end through the runtime, with a fake
//! keyboard and mouse, a fake Bluetooth transport and a fake tray.

use std::collections::BTreeSet;
use std::fmt;

use omniput_core::Target;
use omniput_core::event::{Event, InputEvent, MouseButton};
use omniput_core::keymap::Usage;
use omniput_core::platform::{HidTransport, InputCapture, Tray, TrayState};
use omniput_core::report::Report;
use omniput_core::runtime::Runtime;

#[derive(Debug)]
struct Fail;
impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("fake failure")
    }
}
impl std::error::Error for Fail {}

#[derive(Default)]
struct FakeInput {
    captured: bool,
    refuse: bool,
}
impl InputCapture for FakeInput {
    type Error = Fail;
    fn set_captured(&mut self, on: bool) -> Result<(), Fail> {
        if on && self.refuse {
            return Err(Fail);
        }
        self.captured = on;
        Ok(())
    }
}

#[derive(Default)]
struct FakeLink {
    sent: Vec<(u8, Report)>,
    connects: Vec<u8>,
    broken: BTreeSet<u8>,
}
impl HidTransport for FakeLink {
    type Error = Fail;
    fn connect(&mut self, slot: u8) -> Result<(), Fail> {
        self.connects.push(slot);
        Ok(())
    }
    fn send(&mut self, slot: u8, report: &Report) -> Result<(), Fail> {
        if self.broken.contains(&slot) {
            return Err(Fail);
        }
        self.sent.push((slot, report.clone()));
        Ok(())
    }
}

#[derive(Default)]
struct FakeTray {
    shown: Vec<TrayState>,
    notes: Vec<(String, String)>,
}
impl Tray for FakeTray {
    fn show(&mut self, state: &TrayState) {
        self.shown.push(state.clone());
    }
    fn notify(&mut self, title: &str, body: &str) {
        self.notes.push((title.into(), body.into()));
    }
}

const CTRL: Usage = Usage::LEFT_CTRL;
const ALT: Usage = Usage::LEFT_ALT;
const SHIFT: Usage = Usage::LEFT_SHIFT;
const A: Usage = Usage::A;

/// A test harness: a runtime with named computers and a clock.
struct T {
    rt: Runtime<FakeInput, FakeLink, FakeTray>,
    now: u64,
}

impl T {
    fn new(names: &[&str]) -> T {
        let names = names.iter().map(|s| s.to_string()).collect();
        T {
            rt: Runtime::new(
                FakeInput::default(),
                FakeLink::default(),
                FakeTray::default(),
                names,
            ),
            now: 1000,
        }
    }

    /// Paired computers, all connected.
    fn connected(n: u8) -> T {
        let names: Vec<String> = (1..=n).map(|i| format!("PC{i}")).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let mut t = T::new(&refs);
        for slot in 1..=n {
            t.ev(Event::LinkUp { slot });
        }
        t
    }

    fn ev(&mut self, e: Event) {
        self.rt.handle(e, self.now);
    }
    fn key(&mut self, usage: Usage, down: bool) {
        self.ev(Event::Input(InputEvent::Key { usage, down }));
    }
    fn tap(&mut self, usage: Usage) {
        self.key(usage, true);
        self.key(usage, false);
    }
    /// Press Ctrl+Alt+digit, then release digit, Ctrl, Alt in that order.
    fn hotkey(&mut self, digit: u8) {
        self.key(CTRL, true);
        self.key(ALT, true);
        self.key(Usage::digit(digit), true);
        self.key(Usage::digit(digit), false);
        self.key(CTRL, false);
        self.key(ALT, false);
    }
    fn motion(&mut self, dx: i32, dy: i32) {
        self.ev(Event::Input(InputEvent::Motion { dx, dy }));
    }
    fn button(&mut self, button: MouseButton, down: bool) {
        self.ev(Event::Input(InputEvent::Button { button, down }));
    }
    fn later(&mut self, ms: u64) {
        self.now += ms;
        self.ev(Event::Tick);
    }

    fn target(&self) -> Target {
        self.rt.switcher().target()
    }
    fn captured(&self) -> bool {
        self.rt.capture().captured
    }
    /// Reports sent since the last call.
    fn sent(&mut self) -> Vec<(u8, Report)> {
        std::mem::take(&mut self.rt.transport_mut().sent)
    }
    fn notes(&self) -> Vec<String> {
        self.rt
            .tray()
            .notes
            .iter()
            .map(|(t, _)| t.clone())
            .collect()
    }
}

fn kb(mods: u8, keys: &[u8]) -> Report {
    Report::keyboard(mods, keys)
}
fn released(slot: u8) -> Vec<(u8, Report)> {
    vec![
        (slot, Report::KEYBOARD_RELEASED),
        (slot, Report::MOUSE_RELEASED),
    ]
}

// ---- switching waits for every key to be released ----

#[test]
fn switch_happens_only_after_all_keys_are_released() {
    let mut t = T::connected(1);
    t.key(CTRL, true);
    t.key(ALT, true);
    t.key(Usage::digit(2), true);
    assert_eq!(t.target(), Target::Here);
    assert_eq!(t.rt.switcher().pending(), Some(Target::Remote(1)));
    t.key(Usage::digit(2), false);
    t.key(CTRL, false);
    assert_eq!(t.target(), Target::Here, "Alt is still down");
    assert!(!t.captured());
    t.key(ALT, false);
    assert_eq!(t.target(), Target::Remote(1));
    assert!(t.captured());
    assert_eq!(t.notes(), ["Now on PC1"]);
    assert!(
        t.sent().is_empty(),
        "nothing reaches the target during the switch"
    );
}

#[test]
fn a_held_mouse_button_also_delays_the_switch() {
    let mut t = T::connected(1);
    t.button(MouseButton::Left, true);
    t.hotkey(2);
    assert_eq!(t.target(), Target::Here);
    t.button(MouseButton::Left, false);
    assert_eq!(t.target(), Target::Remote(1));
}

#[test]
fn right_hand_ctrl_and_alt_work_too() {
    let mut t = T::connected(1);
    t.key(Usage::RIGHT_CTRL, true);
    t.key(Usage::RIGHT_ALT, true);
    t.tap(Usage::digit(2));
    t.key(Usage::RIGHT_CTRL, false);
    t.key(Usage::RIGHT_ALT, false);
    assert_eq!(t.target(), Target::Remote(1));
}

// ---- what reaches the target ----

#[test]
fn keys_go_to_the_target_only_while_remote() {
    let mut t = T::connected(1);
    t.tap(A);
    assert!(t.sent().is_empty(), "input stays local");
    t.hotkey(2);
    t.key(SHIFT, true);
    t.tap(A);
    t.key(SHIFT, false);
    assert_eq!(
        t.sent(),
        [
            (1, kb(0x02, &[])),
            (1, kb(0x02, &[0x04])),
            (1, kb(0x02, &[])),
            (1, kb(0x00, &[])),
        ]
    );
}

#[test]
fn only_the_six_latest_keys_are_reported() {
    let mut t = T::connected(1);
    t.hotkey(2);
    for u in 0x04..=0x0A {
        t.key(Usage(u), true);
    }
    let last = t.sent().pop().unwrap().1;
    assert_eq!(last, kb(0, &[0x05, 0x06, 0x07, 0x08, 0x09, 0x0A]));
}

#[test]
fn hotkey_releases_everything_on_the_old_target_at_once() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.sent();
    t.key(CTRL, true);
    t.key(ALT, true);
    t.sent(); // Ctrl and Alt went to the target
    t.key(Usage::digit(1), true);
    assert_eq!(t.sent(), released(1), "released before any key comes up");
    t.key(Usage::digit(1), false);
    t.key(CTRL, false);
    t.key(ALT, false);
    assert!(
        t.sent().is_empty(),
        "key-ups are not forwarded after the hotkey"
    );
    assert_eq!(t.target(), Target::Here);
    assert!(!t.captured());
    assert_eq!(t.notes(), ["Now on PC1", "Back on this computer"]);
}

#[test]
fn keys_pressed_while_a_switch_waits_are_not_forwarded() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.key(CTRL, true);
    t.key(ALT, true);
    t.key(Usage::digit(1), true);
    t.sent();
    t.tap(A);
    t.motion(5, 5);
    t.later(50);
    assert!(t.sent().is_empty());
}

#[test]
fn moving_between_two_remote_computers() {
    let mut t = T::connected(2);
    t.hotkey(2);
    t.sent();
    t.key(CTRL, true);
    t.key(ALT, true);
    t.sent();
    t.key(Usage::digit(3), true);
    t.sent();
    t.key(Usage::digit(3), false);
    t.key(CTRL, false);
    t.key(ALT, false);
    assert_eq!(t.target(), Target::Remote(2));
    assert!(t.captured(), "stays captured between remote computers");
    t.tap(A);
    assert!(t.sent().iter().all(|(slot, _)| *slot == 2));
}

#[test]
fn hotkey_for_the_current_target_cancels_a_waiting_switch() {
    let mut t = T::connected(2);
    t.key(CTRL, true);
    t.key(ALT, true);
    t.tap(Usage::digit(3));
    t.tap(Usage::digit(1));
    t.key(CTRL, false);
    t.key(ALT, false);
    assert_eq!(t.target(), Target::Here);
    assert_eq!(t.rt.switcher().pending(), None);
}

#[test]
fn digits_beyond_the_paired_computers_are_ordinary_keys() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.key(CTRL, true);
    t.key(ALT, true);
    t.sent();
    t.key(Usage::digit(5), true);
    assert_eq!(t.sent(), [(1, kb(0x05, &[0x22]))]);
    assert_eq!(t.target(), Target::Remote(1));
}

// ---- unreachable computers and lost links ----

#[test]
fn unreachable_computer_leaves_input_where_it_is() {
    let mut t = T::new(&["Laptop"]);
    t.hotkey(2);
    assert_eq!(t.rt.transport().connects, [1]);
    assert_eq!(t.target(), Target::Here);
    t.ev(Event::ConnectFailed { slot: 1 });
    assert_eq!(t.target(), Target::Here);
    assert!(!t.captured());
    assert_eq!(t.notes(), ["Could not reach Laptop"]);
}

#[test]
fn unreachable_while_remote_stays_on_the_current_computer() {
    let mut t = T::new(&["A", "B"]);
    t.ev(Event::LinkUp { slot: 1 });
    t.hotkey(2);
    t.hotkey(3);
    t.ev(Event::ConnectFailed { slot: 2 });
    assert_eq!(t.target(), Target::Remote(1));
    t.sent();
    t.tap(A);
    assert_eq!(t.sent().len(), 2, "typing goes to A again");
}

#[test]
fn connects_first_then_switches() {
    let mut t = T::new(&["Laptop"]);
    t.hotkey(2);
    assert_eq!(t.target(), Target::Here);
    t.ev(Event::LinkUp { slot: 1 });
    assert_eq!(t.target(), Target::Remote(1));
    assert_eq!(t.rt.transport().connects, [1], "connected only once");
}

#[test]
fn keys_held_when_the_link_comes_up_still_delay_the_switch() {
    let mut t = T::new(&["Laptop"]);
    t.hotkey(2);
    t.key(A, true);
    t.ev(Event::LinkUp { slot: 1 });
    assert_eq!(t.target(), Target::Here);
    t.key(A, false);
    assert_eq!(t.target(), Target::Remote(1));
}

#[test]
fn lost_link_returns_input_here() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.ev(Event::LinkDown { slot: 1 });
    assert_eq!(t.target(), Target::Here);
    assert!(!t.captured());
    let (title, body) = t.rt.tray().notes.last().unwrap().clone();
    assert_eq!(title, "Back on this computer");
    assert_eq!(body, "The connection to PC1 was lost.");
}

#[test]
fn failed_send_counts_as_a_lost_link() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.rt.transport_mut().broken.insert(1);
    t.tap(A);
    assert_eq!(t.target(), Target::Here);
    assert!(!t.captured());
    assert!(!t.rt.switcher().is_connected(1));
}

#[test]
fn losing_another_computer_does_not_move_input() {
    let mut t = T::connected(2);
    t.hotkey(2);
    t.ev(Event::LinkDown { slot: 2 });
    assert_eq!(t.target(), Target::Remote(1));
}

#[test]
fn capture_failure_stays_here() {
    let mut rt = Runtime::new(
        FakeInput {
            refuse: true,
            ..Default::default()
        },
        FakeLink::default(),
        FakeTray::default(),
        vec!["PC1".into()],
    );
    rt.handle(Event::LinkUp { slot: 1 }, 0);
    for (u, d) in [(CTRL, true), (ALT, true), (Usage::digit(2), true)] {
        rt.handle(Event::Input(InputEvent::Key { usage: u, down: d }), 0);
    }
    for u in [Usage::digit(2), CTRL, ALT] {
        rt.handle(
            Event::Input(InputEvent::Key {
                usage: u,
                down: false,
            }),
            0,
        );
    }
    assert_eq!(rt.switcher().target(), Target::Here);
    let titles: Vec<_> = rt.tray().notes.iter().map(|n| n.0.as_str()).collect();
    assert_eq!(titles, ["Staying on this computer"], "no 'Now on' first");
    assert!(!rt.capture().captured);
}

// ---- mouse ----

#[test]
fn motion_is_batched_and_clamped() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.sent();
    t.later(20);
    t.motion(300, 0);
    assert_eq!(
        t.sent(),
        [
            (1, Report::mouse(0, 127, 0, 0)),
            (1, Report::mouse(0, 127, 0, 0)),
            (1, Report::mouse(0, 46, 0, 0)),
        ],
        "sent at once, in pieces of at most 127"
    );
    t.motion(200, -5);
    assert!(t.sent().is_empty(), "within 10 ms of the last report");
    t.later(10);
    assert_eq!(
        t.sent(),
        [
            (1, Report::mouse(0, 127, -5, 0)),
            (1, Report::mouse(0, 73, 0, 0)),
        ]
    );
}

#[test]
fn motion_is_paced_about_100_times_a_second() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.later(20);
    t.motion(3, 0);
    assert_eq!(t.sent().len(), 1);
    t.motion(4, 0);
    t.motion(5, 0);
    assert!(t.sent().is_empty(), "within 10 ms: held back");
    let wake = t.rt.next_wake().expect("a tick is wanted");
    assert_eq!(wake, t.now + 10);
    t.later(10);
    assert_eq!(t.sent(), [(1, Report::mouse(0, 9, 0, 0))]);
    assert_eq!(t.rt.next_wake(), None);
}

#[test]
fn motion_is_flushed_before_keys_and_buttons() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.key(A, true); // starts the 10 ms pacing window
    t.sent();
    t.motion(7, 0);
    t.button(MouseButton::Right, true);
    t.key(A, false);
    assert_eq!(
        t.sent(),
        [
            (1, Report::mouse(0, 7, 0, 0)),
            (1, Report::mouse(2, 0, 0, 0)),
            (1, kb(0, &[])),
        ]
    );
}

#[test]
fn wheel_is_sent() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.later(20);
    t.ev(Event::Input(InputEvent::Wheel { notches: -2 }));
    assert_eq!(t.sent(), [(1, Report::mouse(0, 0, 0, -2))]);
}

#[test]
fn motion_while_local_is_not_queued() {
    let mut t = T::connected(1);
    t.motion(50, 50);
    t.hotkey(2);
    t.later(20);
    assert!(t.sent().is_empty());
}

// ---- resync, tray, shutdown, pairing changes ----

#[test]
fn lost_events_release_everything_on_the_target() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.key(A, true);
    t.sent();
    t.ev(Event::Input(InputEvent::Resync {
        keys: vec![],
        buttons: vec![],
    }));
    t.sent();
    assert_eq!(t.target(), Target::Remote(1));
}

#[test]
fn resync_restores_what_is_held() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.ev(Event::Input(InputEvent::Resync {
        keys: vec![A],
        buttons: vec![],
    }));
    t.key(CTRL, true);
    t.key(ALT, true);
    t.tap(Usage::digit(1));
    t.key(CTRL, false);
    t.key(ALT, false);
    assert_eq!(t.target(), Target::Remote(1), "A is still held");
    t.key(A, false);
    assert_eq!(t.target(), Target::Here);
}

#[test]
fn tray_can_switch_only_from_here() {
    let mut t = T::connected(2);
    t.ev(Event::TrayRequest { slot: 1 });
    assert_eq!(t.target(), Target::Remote(1));
    t.ev(Event::TrayRequest { slot: 2 });
    assert_eq!(t.target(), Target::Remote(1));
    t.hotkey(1);
    t.ev(Event::TrayRequest { slot: 9 });
    assert_eq!(t.target(), Target::Here);
}

#[test]
fn tray_shows_target_and_connections() {
    let mut t = T::new(&["Desk", "Laptop"]);
    t.ev(Event::LinkUp { slot: 2 });
    t.ev(Event::TrayRequest { slot: 2 });
    let last = t.rt.tray().shown.last().unwrap().clone();
    assert_eq!(last.target, Target::Remote(2));
    assert_eq!(
        last.computers,
        [("Desk".to_string(), false), ("Laptop".to_string(), true)]
    );
    let count = t.rt.tray().shown.len();
    t.later(5);
    assert_eq!(
        t.rt.tray().shown.len(),
        count,
        "unchanged state is not re-shown"
    );
}

#[test]
fn shutdown_releases_keys_and_gives_input_back() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.key(A, true);
    t.sent();
    t.rt.shutdown(t.now);
    t.sent();
    assert!(!t.captured());
}

#[test]
fn forgetting_the_active_computer_returns_input_here() {
    let mut t = T::connected(2);
    t.hotkey(3);
    t.rt.set_computers(vec!["PC1".into()], t.now);
    assert_eq!(t.target(), Target::Here);
    assert!(!t.captured());
    assert_eq!(t.rt.tray().shown.last().unwrap().computers.len(), 1);
}

#[test]
fn a_newly_paired_computer_gets_the_next_hotkey() {
    let mut t = T::connected(1);
    t.rt.set_computers(vec!["PC1".into(), "New".into()], t.now);
    t.ev(Event::LinkUp { slot: 2 });
    t.hotkey(3);
    assert_eq!(t.target(), Target::Remote(2));
    assert_eq!(t.notes(), ["Now on New"]);
}

#[test]
fn return_here_releases_and_comes_back_even_with_keys_held() {
    let mut t = T::connected(1);
    t.hotkey(2);
    t.key(CTRL, true);
    t.key(ALT, true);
    t.sent();
    t.ev(Event::ReturnHere);
    t.sent();
    assert_eq!(t.target(), Target::Here);
    assert!(!t.captured());
    t.ev(Event::Input(InputEvent::Resync {
        keys: vec![],
        buttons: vec![],
    }));
    t.hotkey(2);
    assert_eq!(t.target(), Target::Remote(1), "nothing stuck afterwards");
}

#[test]
fn return_here_cancels_a_waiting_switch() {
    let mut t = T::new(&["Laptop"]);
    t.hotkey(2);
    t.ev(Event::ReturnHere);
    t.ev(Event::LinkUp { slot: 1 });
    assert_eq!(t.target(), Target::Here);
}

// ---- switching at a screen edge ----

use omniput_core::layout::Side;
use omniput_core::switcher::MOUSE_INTERVAL_MS;

/// PC1 on the left, PC2 on the bottom; all connected.
fn arranged() -> T {
    let mut t = T::connected(3);
    t.rt.set_sides([Some(1), None, None, Some(2)]);
    t
}

/// The mouse motion sent since the last call, added up per computer.
fn moved(t: &mut T) -> Vec<(u8, i32, i32)> {
    let mut out: Vec<(u8, i32, i32)> = vec![];
    for (slot, r) in t.sent() {
        if r.id() == 2 {
            let b = r.body();
            let (dx, dy) = (b[1] as i8 as i32, b[2] as i8 as i32);
            match out.iter_mut().find(|o| o.0 == slot) {
                Some(o) => {
                    o.1 += dx;
                    o.2 += dy;
                }
                None => out.push((slot, dx, dy)),
            }
        }
    }
    out
}

#[test]
fn an_edge_push_switches_to_the_computer_on_that_side() {
    let mut t = arranged();
    t.ev(Event::Edge { side: Side::Left });
    assert_eq!(t.target(), Target::Remote(1));
    assert!(t.captured());
    assert_eq!(t.notes(), ["Now on PC1"]);
    // Its pointer is pushed to its right edge, where it came in.
    assert_eq!(moved(&mut t), [(1, 3000, 0)]);
    t.hotkey(1);
    assert_eq!(t.target(), Target::Here);
    t.sent();
    t.ev(Event::Edge { side: Side::Bottom });
    assert_eq!(t.target(), Target::Remote(2));
    t.later(MOUSE_INTERVAL_MS); // reports were just sent: motion waits its turn
    assert_eq!(moved(&mut t), [(2, 0, -3000)]);
}

#[test]
fn edges_do_nothing_away_from_here_or_without_a_computer() {
    let mut t = arranged();
    t.ev(Event::Edge { side: Side::Right });
    t.ev(Event::Edge { side: Side::Top });
    assert_eq!(t.target(), Target::Here);
    t.hotkey(4); // PC3, not placed
    assert_eq!(t.target(), Target::Remote(3));
    t.ev(Event::Edge { side: Side::Left });
    assert_eq!(t.target(), Target::Remote(3), "edges only switch from here");
}

#[test]
fn an_edge_push_while_something_is_held_is_ignored() {
    let mut t = arranged();
    t.button(MouseButton::Left, true); // dragging a window to the edge
    t.ev(Event::Edge { side: Side::Left });
    t.button(MouseButton::Left, false);
    assert_eq!(t.target(), Target::Here, "no switch waits for the release");
    t.key(SHIFT, true);
    t.ev(Event::Edge { side: Side::Left });
    t.key(SHIFT, false);
    assert_eq!(t.target(), Target::Here);
}

#[test]
fn an_edge_switch_to_an_unreachable_computer_stays_here() {
    let mut t = arranged();
    t.ev(Event::LinkDown { slot: 1 });
    t.ev(Event::Edge { side: Side::Left });
    assert_eq!(t.rt.transport().connects, [1]);
    t.ev(Event::ConnectFailed { slot: 1 });
    assert_eq!(t.target(), Target::Here);
    assert_eq!(t.notes(), ["Could not reach PC1"]);
    // A later tray switch to it is not treated as an edge switch.
    t.ev(Event::LinkUp { slot: 1 });
    t.ev(Event::TrayRequest { slot: 1 });
    assert_eq!(t.target(), Target::Remote(1));
    assert_eq!(moved(&mut t), []);
}

#[test]
fn an_edge_switch_waits_for_the_connection() {
    let mut t = arranged();
    t.ev(Event::LinkDown { slot: 2 });
    t.ev(Event::Edge { side: Side::Bottom });
    assert_eq!(t.target(), Target::Here);
    t.ev(Event::LinkUp { slot: 2 });
    assert_eq!(t.target(), Target::Remote(2));
    t.later(MOUSE_INTERVAL_MS); // reports were just sent: motion waits its turn
    assert_eq!(moved(&mut t), [(2, 0, -3000)]);
}
