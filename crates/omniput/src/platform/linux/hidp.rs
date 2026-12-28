//! Bluetooth Classic HID protocol (HIDP) details: the
//! SDP record that describes the keyboard and mouse, and the answers to the
//! other computer's requests on the control channel.

use omniput_core::report::{REPORT_MAP, Report};

pub const HID_UUID: &str = "00001124-0000-1000-8000-00805f9b34fb";
pub const PSM_CONTROL: u16 = 17;
pub const PSM_INTERRUPT: u16 = 19;

/// A report as sent on the interrupt channel: DATA | Input, report ID, body.
pub fn frame(report: &Report) -> Vec<u8> {
    let mut out = vec![0xA1, report.id()];
    out.extend_from_slice(report.body());
    out
}

/// What to do with a message from the control channel.
#[derive(Debug, PartialEq, Eq)]
pub enum Control {
    Reply(Vec<u8>),
    Ignore,
    /// VIRTUAL_CABLE_UNPLUG: the other computer removed this device.
    Unplugged,
}

/// The answer to one request on the control channel.
pub fn control(data: &[u8]) -> Control {
    let Some(&first) = data.first() else {
        return Control::Ignore;
    };
    let (kind, param) = (first >> 4, first & 0x0F);
    match kind {
        1 if param == 5 => Control::Unplugged, // HID_CONTROL: virtual cable unplug
        1 => Control::Ignore,                  // other HID_CONTROL: no reply
        4 => {
            // GET_REPORT: nothing is pressed
            Control::Reply(match data.get(1) {
                Some(1) => [&[0xA1, 0x01][..], &[0; 8]].concat(),
                Some(2) => [&[0xA1, 0x02][..], &[0; 4]].concat(),
                _ => vec![0x02], // invalid report ID
            })
        }
        6 => Control::Reply(vec![0xA0, 0x01]), // GET_PROTOCOL: report protocol
        5 | 7 | 9 => Control::Reply(vec![0x00]), // SET_REPORT / SET_PROTOCOL / SET_IDLE
        10 => Control::Ignore,                 // DATA (keyboard lights)
        _ => Control::Reply(vec![0x03]),       // unsupported request
    }
}

/// The SDP record that describes the keyboard and mouse to BlueZ and to
/// the computers that look it up.
pub fn sdp_record() -> String {
    let map: String = REPORT_MAP.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" ?>
<record>
<attribute id="0x0001"><sequence><uuid value="0x1124"/></sequence></attribute>
<attribute id="0x0004"><sequence>
 <sequence><uuid value="0x0100"/><uint16 value="0x0011"/></sequence>
 <sequence><uuid value="0x0011"/></sequence></sequence></attribute>
<attribute id="0x0005"><sequence><uuid value="0x1002"/></sequence></attribute>
<attribute id="0x0006"><sequence><uint16 value="0x656e"/>
 <uint16 value="0x006a"/><uint16 value="0x0100"/></sequence></attribute>
<attribute id="0x0009"><sequence><sequence><uuid value="0x1124"/>
 <uint16 value="0x0100"/></sequence></sequence></attribute>
<attribute id="0x000d"><sequence><sequence>
 <sequence><uuid value="0x0100"/><uint16 value="0x0013"/></sequence>
 <sequence><uuid value="0x0011"/></sequence></sequence></sequence></attribute>
<attribute id="0x0100"><text value="Omniput keyboard and mouse"/></attribute>
<attribute id="0x0101"><text value="Shared keyboard and mouse"/></attribute>
<attribute id="0x0102"><text value="Omniput"/></attribute>
<attribute id="0x0200"><uint16 value="0x0100"/></attribute>
<attribute id="0x0201"><uint16 value="0x0111"/></attribute>
<attribute id="0x0202"><uint8 value="0xc0"/></attribute>
<attribute id="0x0203"><uint8 value="0x00"/></attribute>
<attribute id="0x0204"><boolean value="true"/></attribute>
<attribute id="0x0205"><boolean value="true"/></attribute>
<attribute id="0x0206"><sequence><sequence><uint8 value="0x22"/>
 <text encoding="hex" value="{map}"/></sequence></sequence></attribute>
<attribute id="0x0207"><sequence><sequence><uint16 value="0x0409"/>
 <uint16 value="0x0100"/></sequence></sequence></attribute>
<attribute id="0x020b"><uint16 value="0x0100"/></attribute>
<attribute id="0x020c"><uint16 value="0x0c80"/></attribute>
<attribute id="0x020d"><boolean value="true"/></attribute>
<attribute id="0x020e"><boolean value="false"/></attribute>
</record>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_reports() {
        assert_eq!(
            frame(&Report::keyboard(2, &[4])),
            [0xA1, 1, 2, 0, 4, 0, 0, 0, 0, 0]
        );
        assert_eq!(frame(&Report::mouse(1, -1, 0, 0)), [0xA1, 2, 1, 0xFF, 0, 0]);
    }

    #[test]
    fn control_replies() {
        assert_eq!(control(&[0x15]), Control::Unplugged);
        assert_eq!(control(&[0x13]), Control::Ignore);
        assert_eq!(
            control(&[0x41, 1]),
            Control::Reply([&[0xA1, 1][..], &[0; 8]].concat())
        );
        assert_eq!(
            control(&[0x41, 2]),
            Control::Reply([&[0xA1, 2][..], &[0; 4]].concat())
        );
        assert_eq!(control(&[0x41, 7]), Control::Reply(vec![0x02]));
        assert_eq!(control(&[0x60]), Control::Reply(vec![0xA0, 0x01]));
        for request in [0x52, 0x71, 0x90] {
            assert_eq!(control(&[request]), Control::Reply(vec![0x00]));
        }
        assert_eq!(control(&[0xA2, 0x01]), Control::Ignore);
        assert_eq!(control(&[0x30]), Control::Reply(vec![0x03]));
        assert_eq!(control(&[]), Control::Ignore);
    }

    #[test]
    fn sdp_record_describes_a_keyboard_and_mouse() {
        let record = sdp_record();
        let map: String = REPORT_MAP.iter().map(|b| format!("{b:02x}")).collect();
        // HID service class, control (0x11) and interrupt (0x13) channels.
        assert!(record.contains(r#"<attribute id="0x0001"><sequence><uuid value="0x1124"/>"#));
        assert!(record.contains(r#"<uint16 value="0x0011"/>"#));
        assert!(record.contains(r#"<uint16 value="0x0013"/>"#));
        // The report map, whole, as the HID descriptor.
        assert!(record.contains(&format!(r#"<text encoding="hex" value="{map}"/>"#)));
        assert!(record.contains("Omniput keyboard and mouse"));
        assert_eq!(
            record.matches("<attribute ").count(),
            record.matches("</attribute>").count()
        );
    }
}
