//! HID reports, identical over Bluetooth Classic and LE.
//!
//! Report 1: keyboard, 8 bytes: modifiers, reserved, six keys; five LEDs out.
//! Report 2: mouse, 4 bytes: three buttons, x, y, wheel (each -127..127).

/// The HID report descriptor: a boot-style keyboard (report 1) and a
/// three-button mouse with a wheel (report 2).
pub const REPORT_MAP: &[u8] = &[
    // keyboard, report 1
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, //
    0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, //
    0x81, 0x02, //
    0x95, 0x01, 0x75, 0x08, //
    0x81, 0x01, //
    0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x95, 0x05, //
    0x75, 0x01, //
    0x91, 0x02, //
    0x95, 0x01, 0x75, 0x03, //
    0x91, 0x01, //
    0x05, 0x07, 0x19, 0x00, 0x29, 0xFF, //
    0x15, 0x00, 0x26, 0xFF, 0x00, //
    0x95, 0x06, 0x75, 0x08, //
    0x81, 0x00, //
    0xC0, //
    // mouse, report 2
    0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x02, //
    0x09, 0x01, 0xA1, 0x00, //
    0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, //
    0x81, 0x02, //
    0x95, 0x01, 0x75, 0x05, //
    0x81, 0x01, //
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, //
    0x15, 0x81, 0x25, 0x7F, //
    0x75, 0x08, 0x95, 0x03, //
    0x81, 0x06, //
    0xC0, 0xC0,
];

pub const KEYBOARD_REPORT_ID: u8 = 1;
pub const MOUSE_REPORT_ID: u8 = 2;

/// A report ready to send, without report ID or framing. Over Classic the
/// transport sends `0xA1, id, body...`; over LE the body goes on the report's
/// characteristic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    /// Modifiers, reserved, six key usages.
    Keyboard([u8; 8]),
    /// Buttons (bit 0 left, 1 right, 2 middle), x, y, wheel as i8.
    Mouse([u8; 4]),
}

impl Report {
    pub fn id(&self) -> u8 {
        match self {
            Report::Keyboard(_) => KEYBOARD_REPORT_ID,
            Report::Mouse(_) => MOUSE_REPORT_ID,
        }
    }

    pub fn body(&self) -> &[u8] {
        match self {
            Report::Keyboard(b) => b,
            Report::Mouse(b) => b,
        }
    }

    /// Keys in press order; only the six most recent fit.
    pub fn keyboard(mods: u8, keys: &[u8]) -> Report {
        let mut body = [0u8; 8];
        body[0] = mods;
        let six = &keys[keys.len().saturating_sub(6)..];
        body[2..2 + six.len()].copy_from_slice(six);
        Report::Keyboard(body)
    }

    pub fn mouse(buttons: u8, dx: i8, dy: i8, wheel: i8) -> Report {
        Report::Mouse([buttons, dx as u8, dy as u8, wheel as u8])
    }

    pub const KEYBOARD_RELEASED: Report = Report::Keyboard([0; 8]);
    pub const MOUSE_RELEASED: Report = Report::Mouse([0; 4]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The descriptor every target has been tested with; change it only on
    /// purpose.
    #[test]
    fn report_map_is_unchanged() {
        let hex = concat!(
            "05010906a1018501",
            "050719e029e71500250175019508",
            "8102",
            "95017508",
            "8101",
            "0508190129059505",
            "7501",
            "9102",
            "95017503",
            "9101",
            "0507190029ff",
            "150026ff00",
            "95067508",
            "8100",
            "c0",
            "05010902a1018502",
            "0901a100",
            "0509190129031500250195037501",
            "8102",
            "95017505",
            "8101",
            "0501093009310938",
            "1581257f",
            "75089503",
            "8106",
            "c0c0",
        );
        let ours: String = REPORT_MAP.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(ours, hex);
    }

    #[test]
    fn keyboard_keeps_last_six_keys() {
        let r = Report::keyboard(0x02, &[4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(r, Report::Keyboard([0x02, 0, 5, 6, 7, 8, 9, 10]));
        assert_eq!(Report::keyboard(0, &[4]).body(), &[0, 0, 4, 0, 0, 0, 0, 0]);
        assert_eq!(r.id(), 1);
    }

    #[test]
    fn mouse_is_twos_complement() {
        let r = Report::mouse(1, -1, 127, -127);
        assert_eq!(r.body(), &[1, 0xFF, 0x7F, 0x81]);
        assert_eq!(r.id(), 2);
    }
}
