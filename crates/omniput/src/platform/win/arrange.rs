//! The arrange window's store on Windows: the config file itself, which
//! belongs to this user. The running app reads it again within a couple of
//! seconds of a change.

use omniput_core::config::Config;
use omniput_core::layout::{Layout, Place, Side};

use super::config_path;
use crate::arrange::{Computer, Model, Sides, Store};

pub fn run() -> Result<(), String> {
    crate::arrange::run(Box::new(FileStore { ids: vec![] }))
}

struct FileStore {
    /// The paired computers when the window opened, in order.
    ids: Vec<String>,
}

impl Store for FileStore {
    fn load(&mut self) -> Result<Model, String> {
        let config = Config::load(&config_path()).map_err(|e| e.to_string())?;
        if config.computers.is_empty() {
            return Err("no computers are paired yet.".into());
        }
        self.ids = config.computers.iter().map(|c| c.id.clone()).collect();
        let mut sides: Sides = [None; 4];
        for side in Side::ALL {
            if let Some(p) = config.layout.get(side)
                && let Some(i) = self.ids.iter().position(|id| *id == p.id)
            {
                sides[side.index()] = Some((i, p.half));
            }
        }
        let computers = config
            .computers
            .iter()
            .map(|c| Computer {
                name: c.name.clone(),
                connected: None,
            })
            .collect();
        Ok(Model { computers, sides })
    }

    fn save(&mut self, sides: &Sides) -> Result<(), String> {
        let path = config_path();
        let mut config = Config::load(&path).map_err(|e| e.to_string())?;
        let now: Vec<&String> = config.computers.iter().map(|c| &c.id).collect();
        if now.len() != self.ids.len() || now.iter().zip(&self.ids).any(|(a, b)| *a != b) {
            return Err(
                "Not saved: the paired computers changed. Close and reopen this window.".into(),
            );
        }
        let mut layout = Layout::default();
        for side in Side::ALL {
            if let Some((i, half)) = sides[side.index()] {
                layout.set(
                    side,
                    Some(Place {
                        id: self.ids[i].clone(),
                        half,
                    }),
                );
            }
        }
        layout.validate()?;
        config.layout = layout;
        config.save(&path).map_err(|e| e.to_string())
    }
}
