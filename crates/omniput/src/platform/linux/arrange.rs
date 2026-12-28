//! The arrange window's link to the service: it reads the computers and the
//! layout from the tray socket and sends a new layout back. The service
//! checks it and writes the config file (which only root may write).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use omniput_core::layout::Side;
use serde_json::Value;

use super::control::{self, SOCKET};
use super::edges;
use crate::arrange::{Computer, Model, Sides, Store};

pub fn run() -> Result<(), String> {
    let stream = UnixStream::connect(SOCKET)
        .map_err(|_| "the Omniput service is not running (sudo systemctl start omniput).")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    crate::arrange::run(Box::new(SocketStore { stream, reader }))
}

struct SocketStore {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

impl SocketStore {
    /// The next line that has `key`, skipping the others (state, notes).
    fn next_with(&mut self, keys: &[&str]) -> Result<Value, String> {
        let mut line = String::new();
        loop {
            line.clear();
            match self.reader.read_line(&mut line) {
                Ok(0) => return Err("the Omniput service closed the connection.".into()),
                Ok(_) => {}
                Err(_) => return Err("the Omniput service did not answer.".into()),
            }
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && keys.iter().any(|k| v.get(k).is_some())
            {
                return Ok(v);
            }
        }
    }
}

impl Store for SocketStore {
    fn load(&mut self) -> Result<Model, String> {
        let state = self.next_with(&["computers"])?;
        let computers = state["computers"]
            .as_array()
            .ok_or("unexpected answer from the service")?
            .iter()
            .map(|c| Computer {
                name: c[0].as_str().unwrap_or("?").to_string(),
                connected: c[1].as_bool(),
            })
            .collect::<Vec<_>>();
        let mut sides: Sides = [None; 4];
        for (side, slot, half) in control::parse_layout(&state["layout"]).unwrap_or_default() {
            if (1..=computers.len()).contains(&(slot as usize)) {
                sides[side.index()] = Some((slot as usize - 1, half));
            }
        }
        Ok(Model { computers, sides })
    }

    fn save(&mut self, sides: &Sides) -> Result<(), String> {
        let places: Vec<_> = Side::ALL
            .into_iter()
            .filter_map(|s| sides[s.index()].map(|(c, h)| (s, c as u8 + 1, h)))
            .collect();
        let line = format!("layout {}\n", control::layout_value(&places));
        self.stream
            .write_all(line.as_bytes())
            .map_err(|_| "the Omniput service is not running.".to_string())?;
        let answer = self.next_with(&["saved", "error"])?;
        match answer.get("error").and_then(Value::as_str) {
            Some(e) => Err(format!("Not saved: {e}.")),
            None => Ok(()),
        }
    }

    fn note(&self) -> Option<String> {
        edges::unsupported().map(str::to_string)
    }
}
