//! Key codes: every platform translates its native codes to USB HID usages
//! (HID Usage Tables, Keyboard/Keypad page 0x07), using the tables here.
//! They are plain data, so they are tested on any OS.
//!
//! The key set is a standard 105-key keyboard. Keys outside it are not sent.

/// A USB HID keyboard usage. Modifiers are 0xE0 (left Ctrl) to 0xE7 (right GUI).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Usage(pub u8);

impl Usage {
    pub const A: Usage = Usage(0x04);
    /// Digit 1 is 0x1E, ..., 9 is 0x26, 0 is 0x27.
    pub const DIGIT_1: Usage = Usage(0x1E);
    pub const LEFT_CTRL: Usage = Usage(0xE0);
    pub const LEFT_SHIFT: Usage = Usage(0xE1);
    pub const LEFT_ALT: Usage = Usage(0xE2);
    pub const RIGHT_CTRL: Usage = Usage(0xE4);
    pub const RIGHT_ALT: Usage = Usage(0xE6);

    /// The digit key 1 to 9.
    pub fn digit(n: u8) -> Usage {
        assert!((1..=9).contains(&n));
        Usage(0x1E + n - 1)
    }

    /// For a modifier, its bit in the keyboard report's modifier byte.
    pub fn modifier_bit(self) -> Option<u8> {
        (0xE0..=0xE7)
            .contains(&self.0)
            .then(|| 1 << (self.0 - 0xE0))
    }
}

/// Linux evdev key code (`KEY_*` in linux/input-event-codes.h) to usage.
pub fn from_evdev(code: u16) -> Option<Usage> {
    EVDEV_MAP.get(code as usize).copied().flatten().map(Usage)
}

/// Windows set-1 scan code, as in `KBDLLHOOKSTRUCT::scanCode`, plus the
/// extended-key flag (`LLKHF_EXTENDED`, the E0 prefix) to usage.
///
/// From Microsoft's scan code table (learn.microsoft.com, "About keyboard
/// input"): Pause is 0x45 without the extended flag and Num Lock is 0x45
/// with it; Ctrl+Pause sends Break (E0 46) and Alt+Print Screen sends SysRq
/// (0x54), which map to Pause and Print Screen.
pub fn from_scancode(scan: u16, extended: bool) -> Option<Usage> {
    let map = if extended { &SCAN_EXT_MAP } else { &SCAN_MAP };
    map.get(scan as usize).copied().flatten().map(Usage)
}

/// (evdev code, usage).
const EVDEV: &[(u16, u8)] = &[
    (1, 0x29),   // ESC
    (2, 0x1E),   // 1
    (3, 0x1F),   // 2
    (4, 0x20),   // 3
    (5, 0x21),   // 4
    (6, 0x22),   // 5
    (7, 0x23),   // 6
    (8, 0x24),   // 7
    (9, 0x25),   // 8
    (10, 0x26),  // 9
    (11, 0x27),  // 0
    (12, 0x2D),  // MINUS
    (13, 0x2E),  // EQUAL
    (14, 0x2A),  // BACKSPACE
    (15, 0x2B),  // TAB
    (16, 0x14),  // Q
    (17, 0x1A),  // W
    (18, 0x08),  // E
    (19, 0x15),  // R
    (20, 0x17),  // T
    (21, 0x1C),  // Y
    (22, 0x18),  // U
    (23, 0x0C),  // I
    (24, 0x12),  // O
    (25, 0x13),  // P
    (26, 0x2F),  // LEFTBRACE
    (27, 0x30),  // RIGHTBRACE
    (28, 0x28),  // ENTER
    (29, 0xE0),  // LEFTCTRL
    (30, 0x04),  // A
    (31, 0x16),  // S
    (32, 0x07),  // D
    (33, 0x09),  // F
    (34, 0x0A),  // G
    (35, 0x0B),  // H
    (36, 0x0D),  // J
    (37, 0x0E),  // K
    (38, 0x0F),  // L
    (39, 0x33),  // SEMICOLON
    (40, 0x34),  // APOSTROPHE
    (41, 0x35),  // GRAVE
    (42, 0xE1),  // LEFTSHIFT
    (43, 0x31),  // BACKSLASH
    (44, 0x1D),  // Z
    (45, 0x1B),  // X
    (46, 0x06),  // C
    (47, 0x19),  // V
    (48, 0x05),  // B
    (49, 0x11),  // N
    (50, 0x10),  // M
    (51, 0x36),  // COMMA
    (52, 0x37),  // DOT
    (53, 0x38),  // SLASH
    (54, 0xE5),  // RIGHTSHIFT
    (55, 0x55),  // KPASTERISK
    (56, 0xE2),  // LEFTALT
    (57, 0x2C),  // SPACE
    (58, 0x39),  // CAPSLOCK
    (59, 0x3A),  // F1
    (60, 0x3B),  // F2
    (61, 0x3C),  // F3
    (62, 0x3D),  // F4
    (63, 0x3E),  // F5
    (64, 0x3F),  // F6
    (65, 0x40),  // F7
    (66, 0x41),  // F8
    (67, 0x42),  // F9
    (68, 0x43),  // F10
    (69, 0x53),  // NUMLOCK
    (70, 0x47),  // SCROLLLOCK
    (71, 0x5F),  // KP7
    (72, 0x60),  // KP8
    (73, 0x61),  // KP9
    (74, 0x56),  // KPMINUS
    (75, 0x5C),  // KP4
    (76, 0x5D),  // KP5
    (77, 0x5E),  // KP6
    (78, 0x57),  // KPPLUS
    (79, 0x59),  // KP1
    (80, 0x5A),  // KP2
    (81, 0x5B),  // KP3
    (82, 0x62),  // KP0
    (83, 0x63),  // KPDOT
    (86, 0x64),  // 102ND
    (87, 0x44),  // F11
    (88, 0x45),  // F12
    (96, 0x58),  // KPENTER
    (97, 0xE4),  // RIGHTCTRL
    (98, 0x54),  // KPSLASH
    (99, 0x46),  // SYSRQ
    (100, 0xE6), // RIGHTALT
    (102, 0x4A), // HOME
    (103, 0x52), // UP
    (104, 0x4B), // PAGEUP
    (105, 0x50), // LEFT
    (106, 0x4F), // RIGHT
    (107, 0x4D), // END
    (108, 0x51), // DOWN
    (109, 0x4E), // PAGEDOWN
    (110, 0x49), // INSERT
    (111, 0x4C), // DELETE
    (119, 0x48), // PAUSE
    (125, 0xE3), // LEFTMETA
    (126, 0xE7), // RIGHTMETA
    (127, 0x65), // COMPOSE
];

/// (scan code, extended, usage), from Microsoft's table, for the same keys.
const SCAN: &[(u16, bool, u8)] = &[
    (0x01, false, 0x29),
    (0x02, false, 0x1E),
    (0x03, false, 0x1F),
    (0x04, false, 0x20),
    (0x05, false, 0x21),
    (0x06, false, 0x22),
    (0x07, false, 0x23),
    (0x08, false, 0x24),
    (0x09, false, 0x25),
    (0x0A, false, 0x26),
    (0x0B, false, 0x27),
    (0x0C, false, 0x2D),
    (0x0D, false, 0x2E),
    (0x0E, false, 0x2A),
    (0x0F, false, 0x2B),
    (0x10, false, 0x14),
    (0x11, false, 0x1A),
    (0x12, false, 0x08),
    (0x13, false, 0x15),
    (0x14, false, 0x17),
    (0x15, false, 0x1C),
    (0x16, false, 0x18),
    (0x17, false, 0x0C),
    (0x18, false, 0x12),
    (0x19, false, 0x13),
    (0x1A, false, 0x2F),
    (0x1B, false, 0x30),
    (0x1C, false, 0x28),
    (0x1D, false, 0xE0),
    (0x1E, false, 0x04),
    (0x1F, false, 0x16),
    (0x20, false, 0x07),
    (0x21, false, 0x09),
    (0x22, false, 0x0A),
    (0x23, false, 0x0B),
    (0x24, false, 0x0D),
    (0x25, false, 0x0E),
    (0x26, false, 0x0F),
    (0x27, false, 0x33),
    (0x28, false, 0x34),
    (0x29, false, 0x35),
    (0x2A, false, 0xE1),
    (0x2B, false, 0x31),
    (0x2C, false, 0x1D),
    (0x2D, false, 0x1B),
    (0x2E, false, 0x06),
    (0x2F, false, 0x19),
    (0x30, false, 0x05),
    (0x31, false, 0x11),
    (0x32, false, 0x10),
    (0x33, false, 0x36),
    (0x34, false, 0x37),
    (0x35, false, 0x38),
    (0x36, false, 0xE5),
    (0x37, false, 0x55),
    (0x38, false, 0xE2),
    (0x39, false, 0x2C),
    (0x3A, false, 0x39),
    (0x3B, false, 0x3A),
    (0x3C, false, 0x3B),
    (0x3D, false, 0x3C),
    (0x3E, false, 0x3D),
    (0x3F, false, 0x3E),
    (0x40, false, 0x3F),
    (0x41, false, 0x40),
    (0x42, false, 0x41),
    (0x43, false, 0x42),
    (0x44, false, 0x43),
    (0x45, false, 0x48),
    (0x46, false, 0x47),
    (0x47, false, 0x5F),
    (0x48, false, 0x60),
    (0x49, false, 0x61),
    (0x4A, false, 0x56),
    (0x4B, false, 0x5C),
    (0x4C, false, 0x5D),
    (0x4D, false, 0x5E),
    (0x4E, false, 0x57),
    (0x4F, false, 0x59),
    (0x50, false, 0x5A),
    (0x51, false, 0x5B),
    (0x52, false, 0x62),
    (0x53, false, 0x63),
    (0x54, false, 0x46),
    (0x56, false, 0x64),
    (0x57, false, 0x44),
    (0x58, false, 0x45),
    (0x1C, true, 0x58),
    (0x1D, true, 0xE4),
    (0x35, true, 0x54),
    (0x37, true, 0x46),
    (0x38, true, 0xE6),
    (0x45, true, 0x53),
    (0x46, true, 0x48),
    (0x47, true, 0x4A),
    (0x48, true, 0x52),
    (0x49, true, 0x4B),
    (0x4B, true, 0x50),
    (0x4D, true, 0x4F),
    (0x4F, true, 0x4D),
    (0x50, true, 0x51),
    (0x51, true, 0x4E),
    (0x52, true, 0x49),
    (0x53, true, 0x4C),
    (0x5B, true, 0xE3),
    (0x5C, true, 0xE7),
    (0x5D, true, 0x65),
];

const fn build_evdev() -> [Option<u8>; 128] {
    let mut map = [None; 128];
    let mut i = 0;
    while i < EVDEV.len() {
        map[EVDEV[i].0 as usize] = Some(EVDEV[i].1);
        i += 1;
    }
    map
}

const fn build_scan(extended: bool) -> [Option<u8>; 128] {
    let mut map = [None; 128];
    let mut i = 0;
    while i < SCAN.len() {
        if SCAN[i].1 == extended {
            map[SCAN[i].0 as usize] = Some(SCAN[i].2);
        }
        i += 1;
    }
    map
}

static EVDEV_MAP: [Option<u8>; 128] = build_evdev();
static SCAN_MAP: [Option<u8>; 128] = build_scan(false);
static SCAN_EXT_MAP: [Option<u8>; 128] = build_scan(true);

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn evdev_examples() {
        assert_eq!(from_evdev(30), Some(Usage::A)); // KEY_A
        assert_eq!(from_evdev(2), Some(Usage::digit(1))); // KEY_1
        assert_eq!(from_evdev(29), Some(Usage::LEFT_CTRL)); // KEY_LEFTCTRL
        assert_eq!(from_evdev(100), Some(Usage::RIGHT_ALT)); // KEY_RIGHTALT
        assert_eq!(from_evdev(103), Some(Usage(0x52))); // KEY_UP
        assert_eq!(from_evdev(69), Some(Usage(0x53))); // KEY_NUMLOCK
        assert_eq!(from_evdev(119), Some(Usage(0x48))); // KEY_PAUSE
        assert_eq!(from_evdev(84), None); // unused code
        assert_eq!(from_evdev(9999), None);
    }

    #[test]
    fn scancode_examples() {
        assert_eq!(from_scancode(0x1E, false), Some(Usage::A));
        assert_eq!(from_scancode(0x1D, false), Some(Usage::LEFT_CTRL));
        assert_eq!(from_scancode(0x1D, true), Some(Usage::RIGHT_CTRL));
        assert_eq!(from_scancode(0x38, true), Some(Usage::RIGHT_ALT));
        assert_eq!(from_scancode(0x48, true), Some(Usage(0x52))); // Up arrow
        assert_eq!(from_scancode(0x48, false), Some(Usage(0x60))); // keypad 8
        assert_eq!(from_scancode(0x1C, true), Some(Usage(0x58))); // keypad Enter
        assert_eq!(from_scancode(0x45, false), Some(Usage(0x48))); // Pause
        assert_eq!(from_scancode(0x45, true), Some(Usage(0x53))); // Num Lock
        assert_eq!(from_scancode(0x46, true), Some(Usage(0x48))); // Ctrl+Pause
        assert_eq!(from_scancode(0x54, false), Some(Usage(0x46))); // Alt+PrtSc
        assert_eq!(from_scancode(0x37, true), Some(Usage(0x46))); // Print Screen
    }

    #[test]
    fn both_tables_cover_the_same_keys() {
        let ev: BTreeSet<u8> = EVDEV.iter().map(|e| e.1).collect();
        let sc: BTreeSet<u8> = SCAN.iter().map(|e| e.2).collect();
        assert_eq!(ev.len(), 105);
        assert_eq!(ev, sc);
    }

    #[test]
    fn evdev_codes_below_89_equal_scan_codes() {
        // Linux key codes 1..88 are set-1 scan codes. The only differences
        // are Num Lock vs Pause (0x45) and SysRq (0x54), both Windows quirks.
        for &(code, usage) in EVDEV.iter().filter(|e| e.0 <= 88 && e.0 != 0x45) {
            assert_eq!(
                from_scancode(code, false),
                Some(Usage(usage)),
                "code {code}"
            );
        }
    }

    #[test]
    fn modifier_bits() {
        assert_eq!(Usage::LEFT_CTRL.modifier_bit(), Some(0x01));
        assert_eq!(Usage::RIGHT_ALT.modifier_bit(), Some(0x40));
        assert_eq!(Usage::A.modifier_bit(), None);
    }
}
