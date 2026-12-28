//! The service side of the tray icon: a local socket that only the
//! installing user (and root) may use, checked by the kernel's peer
//! credentials. It carries names, states and the layout, never input.
//! Implements the core's `Tray`; in the foreground (no service) notes go to
//! the terminal.
//!
//! Lines in: `switch N`, `connect`, `edge SIDE` (the tray saw the mouse
//! pushed against that screen edge) and `layout {JSON}` (from the arrange
//! window; answered to that client only with `{"saved":true}` or
//! `{"error":"..."}`). Lines out: the state as JSON, and notes.

use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use omniput_core::Target;
use omniput_core::layout::{Half, Side};
use omniput_core::platform::{Tray, TrayState};
use serde_json::{Value, json};

use crate::say;

pub const SOCKET: &str = "/run/omniput/control.sock";

/// What the tray or the arrange window asked for.
pub enum Request {
    Switch(u8),
    Connect,
    Edge(Side),
    /// A new layout: (side, slot, half) for each placed computer. `from`
    /// is the client to answer.
    Layout {
        from: RawFd,
        places: Vec<(Side, u8, Half)>,
    },
}

/// The layout as the state line carries it: side name to [slot, half].
pub fn layout_value(places: &[(Side, u8, Half)]) -> Value {
    let mut map = serde_json::Map::new();
    for (side, slot, half) in places {
        map.insert(side.name().into(), json!([slot, half.name()]));
    }
    Value::Object(map)
}

/// Reads [`layout_value`]'s form back; None if anything is off.
pub fn parse_layout(value: &Value) -> Option<Vec<(Side, u8, Half)>> {
    let mut out = vec![];
    for (side, v) in value.as_object()? {
        let pair = v.as_array().filter(|a| a.len() == 2)?;
        let slot = u8::try_from(pair[0].as_u64()?).ok()?;
        out.push((Side::parse(side)?, slot, Half::parse(pair[1].as_str()?)?));
    }
    Some(out)
}

struct Client {
    stream: UnixStream,
    buf: Vec<u8>,
}

pub struct Panel {
    listener: Option<UnixListener>,
    clients: Vec<Client>,
    allowed_uid: u32,
    last: Option<String>,
    state: Option<TrayState>,
    layout: Value,
}

pub enum Watch {
    Listener,
    Client(RawFd),
}

impl Panel {
    /// No socket: notes go to the terminal only.
    pub fn foreground() -> Panel {
        Panel {
            listener: None,
            clients: vec![],
            allowed_uid: 0,
            last: None,
            state: None,
            layout: json!({}),
        }
    }

    pub fn service(uid: u32) -> io::Result<Panel> {
        let path = Path::new(SOCKET);
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        // Anyone may connect; only `uid` and root are answered (see accept).
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))?;
        listener.set_nonblocking(true)?;
        Ok(Panel {
            listener: Some(listener),
            clients: vec![],
            allowed_uid: uid,
            last: None,
            state: None,
            layout: json!({}),
        })
    }

    pub fn watches(&self) -> Vec<(RawFd, Watch)> {
        let mut out: Vec<(RawFd, Watch)> = self
            .listener
            .iter()
            .map(|l| (l.as_raw_fd(), Watch::Listener))
            .collect();
        for c in &self.clients {
            out.push((c.stream.as_raw_fd(), Watch::Client(c.stream.as_raw_fd())));
        }
        out
    }

    pub fn ready(&mut self, watch: Watch) -> Vec<Request> {
        match watch {
            Watch::Listener => {
                self.accept();
                vec![]
            }
            Watch::Client(fd) => self.read(fd),
        }
    }

    fn accept(&mut self) {
        let Some(listener) = &self.listener else {
            return;
        };
        while let Ok((stream, _)) = listener.accept() {
            match peer_uid(&stream) {
                Some(uid) if uid == self.allowed_uid || uid == 0 => {}
                _ => continue, // someone else: closed unanswered
            }
            if stream.set_nonblocking(true).is_err() {
                continue;
            }
            let mut client = Client {
                stream,
                buf: vec![],
            };
            if let Some(line) = &self.last
                && client.stream.write_all(line.as_bytes()).is_err()
            {
                continue;
            }
            self.clients.push(client);
        }
    }

    fn read(&mut self, fd: RawFd) -> Vec<Request> {
        let Some(i) = self.clients.iter().position(|c| c.stream.as_raw_fd() == fd) else {
            return vec![];
        };
        let mut chunk = [0u8; 1024];
        let n = match self.clients[i].stream.read(&mut chunk) {
            Ok(0) | Err(_) => {
                self.clients.remove(i);
                return vec![];
            }
            Ok(n) => n,
        };
        let client = &mut self.clients[i];
        client.buf.extend_from_slice(&chunk[..n]);
        if client.buf.len() > 4096 {
            self.clients.remove(i);
            return vec![];
        }
        let mut lines = vec![];
        while let Some(end) = client.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = client.buf.drain(..=end).collect();
            lines.push(String::from_utf8_lossy(&line).trim().to_string());
        }
        let mut out = vec![];
        for text in lines {
            if let Some(json) = text.strip_prefix("layout ") {
                match serde_json::from_str(json)
                    .ok()
                    .as_ref()
                    .and_then(parse_layout)
                {
                    Some(places) => out.push(Request::Layout { from: fd, places }),
                    None => self.reply(fd, &json!({ "error": "the layout could not be read" })),
                }
                continue;
            }
            let words: Vec<&str> = text.split_whitespace().collect();
            match words.as_slice() {
                ["connect"] => out.push(Request::Connect),
                ["switch", n] => {
                    if let Ok(n) = n.parse::<u8>() {
                        out.push(Request::Switch(n));
                    }
                }
                ["edge", side] => {
                    if let Some(side) = Side::parse(side) {
                        out.push(Request::Edge(side));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Answer one client (the arrange window).
    pub fn reply(&mut self, fd: RawFd, value: &Value) {
        let line = format!("{value}\n");
        self.clients.retain_mut(|c| {
            c.stream.as_raw_fd() != fd || c.stream.write_all(line.as_bytes()).is_ok()
        });
    }

    /// The layout changed: tell every client.
    pub fn set_layout(&mut self, places: &[(Side, u8, Half)]) {
        self.layout = layout_value(places);
        if let Some(state) = self.state.clone() {
            self.send_state(&state);
        }
    }

    fn send_state(&mut self, state: &TrayState) {
        let line = state_line(state, &self.layout);
        if self.last.as_ref() != Some(&line) {
            self.broadcast(&line);
            self.last = Some(line);
        }
    }

    fn broadcast(&mut self, line: &str) {
        self.clients
            .retain_mut(|c| c.stream.write_all(line.as_bytes()).is_ok());
    }
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = size_of::<libc::ucred>() as u32;
    let r = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (r == 0).then_some(cred.uid)
}

/// The state line the tray reads: target 0 is this computer.
pub fn state_line(state: &TrayState, layout: &Value) -> String {
    let target = match state.target {
        Target::Here => 0,
        Target::Remote(n) => n,
    };
    let mut line =
        json!({ "target": target, "computers": state.computers, "layout": layout }).to_string();
    line.push('\n');
    line
}

impl Tray for Panel {
    fn show(&mut self, state: &TrayState) {
        self.state = Some(state.clone());
        self.send_state(state);
    }

    fn notify(&mut self, title: &str, body: &str) {
        say!("{title}{}{body}", if body.is_empty() { "" } else { ". " });
        let mut line = json!({ "note": [title, body] }).to_string();
        line.push('\n');
        self.broadcast(&line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_lines() {
        let s = TrayState {
            target: Target::Remote(2),
            computers: vec![("Desk".into(), true), ("Laptop".into(), false)],
        };
        let layout = layout_value(&[(Side::Left, 2, Half::Bottom)]);
        assert_eq!(
            state_line(&s, &layout),
            "{\"computers\":[[\"Desk\",true],[\"Laptop\",false]],\"layout\":{\"left\":[2,\"bottom\"]},\"target\":2}\n"
        );
    }

    #[test]
    fn layouts_round_trip_and_bad_ones_are_refused() {
        let places = vec![(Side::Left, 1, Half::Top), (Side::Bottom, 2, Half::Right)];
        let mut back = parse_layout(&layout_value(&places)).unwrap();
        back.sort_by_key(|p| p.0.index());
        assert_eq!(back, places);
        for bad in [
            json!([]),
            json!({"middle": [1, "top"]}),
            json!({"left": [1, "sideways"]}),
            json!({"left": [300, "top"]}),
            json!({"left": [1]}),
        ] {
            assert!(parse_layout(&bad).is_none(), "{bad}");
        }
    }
}
