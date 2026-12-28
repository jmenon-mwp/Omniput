//! Where the other computers sit around this one, and switching by pushing
//! the mouse against a screen edge.
//!
//! This computer is in the middle; one paired computer may sit on each side
//! (left, right, top, bottom), so five in all. Pushing the pointer against
//! an outer edge of this computer's screens switches to the computer on that
//! side. Only half of each edge does it (by default the bottom half of the
//! left and right edges and the right half of the top and bottom edges), so
//! the other half and the corners stay free for the desktop's own gestures
//! and hot corners. Coming back is always Ctrl+Alt+1: the other computers
//! see a plain Bluetooth mouse, so Omniput never knows where their pointer is.
//!
//! [`EdgeWatch`] is the detector. It does no I/O: the platform tells it
//! where the pointer is, which monitor that is on, whether another monitor
//! lies beyond an edge, and how far the mouse itself moved.

use serde::{Deserialize, Serialize};

/// A side of this computer's screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];

    pub fn index(self) -> usize {
        match self {
            Side::Left => 0,
            Side::Right => 1,
            Side::Top => 2,
            Side::Bottom => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }

    pub fn parse(word: &str) -> Option<Side> {
        Side::ALL.into_iter().find(|s| s.name() == word)
    }

    /// The half of its edge that switches unless the user chose otherwise.
    pub fn default_half(self) -> Half {
        match self {
            Side::Left | Side::Right => Half::Bottom,
            Side::Top | Side::Bottom => Half::Right,
        }
    }

    /// The halves an edge can use: top or bottom for a side edge, left or
    /// right for the top and bottom edges.
    pub fn halves(self) -> [Half; 2] {
        match self {
            Side::Left | Side::Right => [Half::Top, Half::Bottom],
            Side::Top | Side::Bottom => [Half::Left, Half::Right],
        }
    }
}

/// Which half of an edge switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Half {
    Top,
    Bottom,
    Left,
    Right,
}

impl Half {
    pub fn name(self) -> &'static str {
        match self {
            Half::Top => "top",
            Half::Bottom => "bottom",
            Half::Left => "left",
            Half::Right => "right",
        }
    }

    pub fn parse(word: &str) -> Option<Half> {
        [Half::Top, Half::Bottom, Half::Left, Half::Right]
            .into_iter()
            .find(|h| h.name() == word)
    }
}

/// A computer placed on a side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// The computer's Bluetooth identity, as in the paired list, so the
    /// layout survives the list being reordered.
    pub id: String,
    /// The half of the edge that switches to it.
    pub half: Half,
}

/// The computers around this one. Stored in the config file as
/// `[layout.left]`, `[layout.right]` and so on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Place>,
}

impl Layout {
    pub fn is_empty(&self) -> bool {
        Side::ALL.iter().all(|&s| self.get(s).is_none())
    }

    pub fn get(&self, side: Side) -> Option<&Place> {
        match side {
            Side::Left => self.left.as_ref(),
            Side::Right => self.right.as_ref(),
            Side::Top => self.top.as_ref(),
            Side::Bottom => self.bottom.as_ref(),
        }
    }

    pub fn set(&mut self, side: Side, place: Option<Place>) {
        let slot = match side {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
            Side::Top => &mut self.top,
            Side::Bottom => &mut self.bottom,
        };
        *slot = place;
    }

    /// Where a computer sits, if anywhere.
    pub fn side_of(&self, id: &str) -> Option<Side> {
        Side::ALL
            .into_iter()
            .find(|&s| self.get(s).is_some_and(|p| p.id == id))
    }

    /// Takes a computer off the layout (it was forgotten).
    pub fn remove(&mut self, id: &str) {
        if let Some(side) = self.side_of(id) {
            self.set(side, None);
        }
    }

    /// Each side's half, for the sides that have a computer that is still
    /// paired (`paired` tells which ids are).
    pub fn zones(&self, paired: impl Fn(&str) -> bool) -> Zones {
        let mut zones = Zones::default();
        for side in Side::ALL {
            if let Some(p) = self.get(side).filter(|p| paired(&p.id)) {
                zones.0[side.index()] = Some(p.half);
            }
        }
        zones
    }

    /// Checks a layout read from a file or sent by the arrange window.
    pub fn validate(&self) -> Result<(), String> {
        for side in Side::ALL {
            let Some(p) = self.get(side) else { continue };
            if !side.halves().contains(&p.half) {
                return Err(format!(
                    "the {} edge has no {} half",
                    side.name(),
                    p.half.name()
                ));
            }
            if self.side_of(&p.id) != Some(side) {
                return Err(format!("{} is placed on more than one side", p.id));
            }
        }
        Ok(())
    }
}

/// For each side (in [`Side::index`] order), the half of the edge that
/// switches, or `None` when nothing sits there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Zones(pub [Option<Half>; 4]);

impl Zones {
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }
}

/// A monitor, in desktop pixels. `right` and `bottom` are one past the last
/// pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// The point just past an edge, to ask whether another monitor is there.
pub fn beyond(side: Side, x: i32, y: i32) -> (i32, i32) {
    match side {
        Side::Left => (x - 1, y),
        Side::Right => (x + 1, y),
        Side::Top => (x, y - 1),
        Side::Bottom => (x, y + 1),
    }
}

/// How far (in mouse counts) the mouse must keep pushing against an edge
/// before it switches, so brushing past an edge does nothing.
pub const PUSH_COUNTS: i32 = 40;
/// A push must be this recent to add up.
pub const PUSH_WINDOW_MS: u64 = 400;
/// The pixels at each end of an edge that never switch: the corners.
pub const CORNER_PX: i32 = 12;

/// Notices a push against a switching edge.
///
/// After it fires, the pointer must leave the edge before it fires again,
/// so coming back with Ctrl+Alt+1 never bounces straight out.
#[derive(Debug)]
pub struct EdgeWatch {
    zones: Zones,
    push: i32,
    pushing: Option<Side>,
    last_push: u64,
    armed: bool,
}

impl Default for EdgeWatch {
    fn default() -> Self {
        EdgeWatch {
            zones: Zones::default(),
            push: 0,
            pushing: None,
            last_push: 0,
            armed: true,
        }
    }
}

impl EdgeWatch {
    pub fn new(zones: Zones) -> Self {
        EdgeWatch {
            zones,
            ..Default::default()
        }
    }

    pub fn zones(&self) -> Zones {
        self.zones
    }

    pub fn set_zones(&mut self, zones: Zones) {
        self.zones = zones;
        self.push = 0;
        self.pushing = None;
    }

    /// The mouse moved by (`dx`, `dy`) counts and the pointer is now at
    /// (`x`, `y`) on `monitor`. `monitor_beyond(x, y)` says whether any
    /// monitor holds that point. Returns the side to switch to, once.
    pub fn motion(
        &mut self,
        (x, y): (i32, i32),
        monitor: Rect,
        monitor_beyond: impl Fn(i32, i32) -> bool,
        (dx, dy): (i32, i32),
        now: u64,
    ) -> Option<Side> {
        let touching = [
            (Side::Left, x <= monitor.left, -dx),
            (Side::Right, x >= monitor.right - 1, dx),
            (Side::Top, y <= monitor.top, -dy),
            (Side::Bottom, y >= monitor.bottom - 1, dy),
        ];
        if !touching.iter().any(|t| t.1) {
            self.armed = true;
            self.push = 0;
            self.pushing = None;
            return None;
        }
        // At an edge (or a corner, touching two): the one being pushed.
        let (side, _, outward) = touching
            .into_iter()
            .filter(|t| t.1 && t.2 > 0)
            .max_by_key(|t| t.2)?;
        let (bx, by) = beyond(side, x, y);
        if !self.armed || !self.in_zone(side, x, y, monitor) || monitor_beyond(bx, by) {
            self.push = 0;
            self.pushing = None;
            return None;
        }
        if self.pushing != Some(side) || now.saturating_sub(self.last_push) > PUSH_WINDOW_MS {
            self.push = 0;
        }
        self.pushing = Some(side);
        self.last_push = now;
        self.push += outward;
        if self.push < PUSH_COUNTS {
            return None;
        }
        self.push = 0;
        self.pushing = None;
        self.armed = false;
        Some(side)
    }

    /// Whether (`x`, `y`) on the `side` edge of `monitor` is in that edge's
    /// switching half, away from the corners.
    fn in_zone(&self, side: Side, x: i32, y: i32, m: Rect) -> bool {
        let Some(half) = self.zones.0[side.index()] else {
            return false;
        };
        let (pos, start, end) = match side {
            Side::Left | Side::Right => (y, m.top, m.bottom),
            Side::Top | Side::Bottom => (x, m.left, m.right),
        };
        if pos < start + CORNER_PX || pos >= end - CORNER_PX {
            return false;
        }
        let middle = start + (end - start) / 2;
        match half {
            Half::Top | Half::Left => pos < middle,
            Half::Bottom | Half::Right => pos >= middle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    fn alone(_: i32, _: i32) -> bool {
        false
    }

    fn all_default() -> EdgeWatch {
        let mut z = Zones::default();
        for s in Side::ALL {
            z.0[s.index()] = Some(s.default_half());
        }
        EdgeWatch::new(z)
    }

    /// Pushes left at (0, y) `times` times by 10 counts.
    fn push_left(w: &mut EdgeWatch, y: i32, times: u32, t0: u64) -> Option<Side> {
        let mut out = None;
        for i in 0..times {
            out = out.or(w.motion((0, y), SCREEN, alone, (-10, 0), t0 + i as u64 * 10));
        }
        out
    }

    #[test]
    fn a_steady_push_on_the_bottom_half_switches_once() {
        let mut w = all_default();
        assert_eq!(push_left(&mut w, 900, 3, 0), None); // 30 counts: not yet
        assert_eq!(push_left(&mut w, 900, 1, 30), Some(Side::Left));
        // Still pushing: nothing more until the pointer leaves the edge.
        assert_eq!(push_left(&mut w, 900, 20, 100), None);
        assert_eq!(w.motion((50, 900), SCREEN, alone, (50, 0), 400), None);
        assert_eq!(push_left(&mut w, 900, 4, 500), Some(Side::Left));
    }

    #[test]
    fn the_other_half_and_the_corners_never_switch() {
        let mut w = all_default();
        assert_eq!(push_left(&mut w, 300, 50, 0), None); // top half of the left edge
        assert_eq!(push_left(&mut w, 1075, 50, 1000), None); // bottom-left corner
        // Top edge: only its right half.
        let up = |w: &mut EdgeWatch, x| {
            (0..10).find_map(|i| w.motion((x, 0), SCREEN, alone, (0, -10), 2000 + i * 10))
        };
        assert_eq!(up(&mut w, 400), None);
        assert_eq!(up(&mut w, 1500), Some(Side::Top));
    }

    #[test]
    fn a_chosen_half_replaces_the_default() {
        let mut z = Zones::default();
        z.0[Side::Left.index()] = Some(Half::Top);
        let mut w = EdgeWatch::new(z);
        assert_eq!(push_left(&mut w, 900, 10, 0), None);
        assert_eq!(push_left(&mut w, 300, 10, 1000), Some(Side::Left));
    }

    #[test]
    fn sides_without_a_computer_do_nothing() {
        let mut z = Zones::default();
        z.0[Side::Right.index()] = Some(Half::Bottom);
        let mut w = EdgeWatch::new(z);
        assert_eq!(push_left(&mut w, 900, 20, 0), None);
    }

    #[test]
    fn slow_brushes_do_not_add_up() {
        let mut w = all_default();
        for i in 0..20 {
            // 10 counts each, but half a second apart.
            assert_eq!(w.motion((0, 900), SCREEN, alone, (-10, 0), i * 500), None);
        }
    }

    #[test]
    fn moving_along_the_edge_is_not_a_push() {
        let mut w = all_default();
        for i in 0..20 {
            assert_eq!(w.motion((0, 900), SCREEN, alone, (0, 10), i * 10), None);
        }
    }

    #[test]
    fn an_edge_with_another_monitor_beyond_is_not_outer() {
        // A second monitor to the left, level with this one's bottom half.
        let left_monitor = Rect {
            left: -1280,
            top: 540,
            right: 0,
            bottom: 1564,
        };
        let others = |x, y| left_monitor.contains(x, y);
        let mut w = all_default();
        let fired = (0..10).find_map(|i| w.motion((0, 900), SCREEN, others, (-10, 0), i * 10));
        assert_eq!(fired, None);
        // On the left monitor itself, its own left edge is outer.
        let fired = (0..10)
            .find_map(|i| w.motion((-1280, 1300), left_monitor, others, (-10, 0), 1000 + i * 10));
        assert_eq!(fired, Some(Side::Left));
    }

    #[test]
    fn layout_checks_halves_and_duplicates() {
        let place = |id: &str, half| {
            Some(Place {
                id: id.into(),
                half,
            })
        };
        let mut l = Layout::default();
        l.set(Side::Left, place("a", Half::Bottom));
        l.set(Side::Top, place("b", Half::Right));
        assert!(l.validate().is_ok());
        assert_eq!(l.side_of("b"), Some(Side::Top));
        l.set(Side::Right, place("c", Half::Left));
        assert!(l.validate().unwrap_err().contains("no left half"));
        l.set(Side::Right, place("a", Half::Top));
        assert!(l.validate().unwrap_err().contains("more than one side"));
        l.set(Side::Right, None);
        let z = l.zones(|id| id == "a");
        assert_eq!(z.0, [Some(Half::Bottom), None, None, None]);
        l.remove("a");
        assert_eq!(l.get(Side::Left), None);
    }
}
