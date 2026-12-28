//! Switching at a screen edge, in the tray (it runs in the user's desktop
//! session, which the root service can't see). On X11 it listens for raw
//! pointer motion (XInput 2) and reads where the pointer is and where the
//! monitors are (RandR). When [`EdgeWatch`] sees a push against a switching
//! edge, it tells the service `edge SIDE`; the service decides.
//!
//! It reads pointer motion and position only, never keys, and keeps none
//! of it. Wayland gives no program the global pointer position, so edges
//! don't switch there; the hotkeys still do.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use omniput_core::layout::{EdgeWatch, Rect, Zones};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::ConnectionExt as _;

/// What the edge thread shares with the tray.
#[derive(Default)]
pub struct Shared {
    /// Which edges switch, from the service's layout.
    pub zones: Mutex<Zones>,
    /// Input is here and the service is connected: only then do edges count.
    pub here: AtomicBool,
}

/// How often to read the monitors again (they may be rearranged).
const MONITORS_MS: u128 = 2000;
/// XIAllMasterDevices.
const ALL_MASTER: u16 = 1;

/// Why edges can't switch in this session, if they can't.
pub fn unsupported() -> Option<&'static str> {
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") {
        return Some("Edges don't switch in a Wayland session; use the hotkeys.");
    }
    if std::env::var_os("DISPLAY").is_none() {
        return Some("Edges need an X11 desktop session.");
    }
    None
}

/// Starts watching on a thread of its own. Edges stay off if X11 or its
/// extensions are missing; the reason goes to the terminal.
pub fn spawn(shared: Arc<Shared>, writer: Arc<Mutex<Option<UnixStream>>>) {
    if let Some(why) = unsupported() {
        eprintln!("Omniput tray: {why}");
        return;
    }
    let _ = std::thread::Builder::new()
        .name("omniput-edges".into())
        .spawn(move || {
            if let Err(e) = watch(&shared, &writer) {
                eprintln!("Omniput tray: switching at screen edges is off ({e}).");
            }
        });
}

fn watch(shared: &Shared, writer: &Mutex<Option<UnixStream>>) -> Result<(), String> {
    let (conn, screen) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let root = conn.setup().roots[screen].root;
    let version = conn
        .xinput_xi_query_version(2, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|_| "no XInput 2".to_string())?;
    if version.major_version < 2 {
        return Err("no XInput 2".into());
    }
    conn.randr_query_version(1, 5)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|_| "no RandR".to_string())?;
    conn.xinput_xi_select_events(
        root,
        &[xinput::EventMask {
            deviceid: ALL_MASTER,
            mask: vec![xinput::XIEventMask::RAW_MOTION],
        }],
    )
    .map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;

    let start = Instant::now();
    let mut edges = EdgeWatch::default();
    let mut monitors: Vec<Rect> = vec![];
    let mut read_at: Option<u128> = None;
    loop {
        let event = conn.wait_for_event().map_err(|e| e.to_string())?;
        let Event::XinputRawMotion(raw) = event else {
            continue;
        };
        let zones = *shared.zones.lock().unwrap();
        if zones.is_empty() || !shared.here.load(Ordering::Relaxed) {
            continue;
        }
        if edges.zones() != zones {
            edges.set_zones(zones);
        }
        let (dx, dy) = motion(&raw);
        if dx == 0 && dy == 0 {
            continue;
        }
        let now = start.elapsed().as_millis();
        if read_at.is_none_or(|t| now - t > MONITORS_MS) {
            monitors = read_monitors(&conn, root).unwrap_or_default();
            read_at = Some(now);
        }
        let Ok(Ok(p)) = conn.query_pointer(root).map(|c| c.reply()) else {
            continue;
        };
        let (x, y) = (p.root_x as i32, p.root_y as i32);
        let Some(&monitor) = monitors.iter().find(|m| m.contains(x, y)) else {
            continue;
        };
        let beyond = |bx, by| monitors.iter().any(|m| m.contains(bx, by));
        if let Some(side) = edges.motion((x, y), monitor, beyond, (dx, dy), now as u64)
            && let Some(stream) = writer.lock().unwrap().as_mut()
        {
            let _ = stream.write_all(format!("edge {}\n", side.name()).as_bytes());
        }
    }
}

/// The mouse's own motion (valuators 0 and 1, before acceleration).
fn motion(raw: &xinput::RawMotionEvent) -> (i32, i32) {
    let mut values = raw.axisvalues_raw.iter();
    let mut out = (0.0f64, 0.0f64);
    for axis in 0..2u32 {
        let word = raw.valuator_mask.first().copied().unwrap_or(0);
        if word & (1 << axis) == 0 {
            continue;
        }
        let Some(v) = values.next() else { break };
        let value = v.integral as f64 + v.frac as f64 / 4_294_967_296.0;
        if axis == 0 {
            out.0 = value;
        } else {
            out.1 = value;
        }
    }
    (out.0.round() as i32, out.1.round() as i32)
}

fn read_monitors(conn: &impl Connection, root: u32) -> Option<Vec<Rect>> {
    let reply = conn.randr_get_monitors(root, true).ok()?.reply().ok()?;
    Some(
        reply
            .monitors
            .iter()
            .map(|m| Rect {
                left: m.x as i32,
                top: m.y as i32,
                right: m.x as i32 + m.width as i32,
                bottom: m.y as i32 + m.height as i32,
            })
            .collect(),
    )
}
