//! Settings and the ordered list of paired computers. Never holds input.
//!
//! Stored as TOML: on Linux in /var/lib/omniput/config.toml (written by the
//! root service), on Windows in %APPDATA%\Omniput\config.toml.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::MAX_TARGETS;
use crate::layout::{Layout, Zones};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Linux only: adapter to use, such as "hci0". Default: the first one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
    /// Paired computers in hotkey order: the first is Ctrl+Alt+2.
    #[serde(default, rename = "computer")]
    pub computers: Vec<Computer>,
    /// Which computers sit left, right, above and below this one, for
    /// switching at the screen edges. Empty: edges never switch.
    #[serde(default, skip_serializing_if = "Layout::is_empty")]
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Computer {
    /// What the tray shows.
    pub name: String,
    /// Bluetooth identity: a Classic address on Linux; on Windows the
    /// bonded LE device's id (an identity address, not a rotating one).
    pub id: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read or write {path}: {source}")]
    Io { path: String, source: io::Error },
    #[error("{path} is not valid: {message}")]
    Invalid { path: String, message: String },
    #[error("all hotkeys are taken; remove a computer first")]
    Full,
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("config always serializes")
    }

    /// A missing file is an empty config (nothing paired yet).
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text).map_err(|message| ConfigError::Invalid {
                path: path.display().to_string(),
                message,
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
            Err(source) => Err(ConfigError::Io {
                path: path.display().to_string(),
                source,
            }),
        }
    }

    /// Writes a temporary file next to it, then renames, so a crash never
    /// leaves half a file.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let io_err = |source| ConfigError::Io {
            path: path.display().to_string(),
            source,
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(io_err)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_toml()).map_err(io_err)?;
        std::fs::rename(&tmp, path).map_err(io_err)
    }

    /// Adds a newly paired computer at the end and returns its slot (1 is
    /// Ctrl+Alt+2). A computer already in the list keeps its slot and
    /// gets the new name.
    pub fn add(&mut self, name: &str, id: &str) -> Result<u8, ConfigError> {
        if let Some(i) = self.computers.iter().position(|c| c.id == id) {
            self.computers[i].name = name.to_string();
            return Ok(i as u8 + 1);
        }
        if self.computers.len() >= MAX_TARGETS as usize {
            return Err(ConfigError::Full);
        }
        self.computers.push(Computer {
            name: name.to_string(),
            id: id.to_string(),
        });
        Ok(self.computers.len() as u8)
    }

    /// Removes the computer on Ctrl+Alt+`hotkey`; the ones after it move up.
    /// It leaves the layout too.
    pub fn forget(&mut self, hotkey: u8) -> Option<Computer> {
        let i = (hotkey as usize).checked_sub(2)?;
        let gone = (i < self.computers.len()).then(|| self.computers.remove(i))?;
        self.layout.remove(&gone.id);
        Some(gone)
    }

    /// The slot (1 is Ctrl+Alt+2) of the computer on each side, in
    /// [`crate::layout::Side::index`] order.
    pub fn side_slots(&self) -> [Option<u8>; 4] {
        crate::layout::Side::ALL.map(|s| self.layout.get(s).and_then(|p| self.slot_of(&p.id)))
    }

    /// The switching half of each edge that has a paired computer.
    pub fn zones(&self) -> Zones {
        self.layout.zones(|id| self.slot_of(id).is_some())
    }

    pub fn slot_of(&self, id: &str) -> Option<u8> {
        self.computers
            .iter()
            .position(|c| c.id == id)
            .map(|i| i as u8 + 1)
    }

    pub fn names(&self) -> Vec<String> {
        self.computers.iter().map(|c| c.name.clone()).collect()
    }

    fn validate(&self) -> Result<(), String> {
        if self.computers.len() > MAX_TARGETS as usize {
            return Err(format!("more than {MAX_TARGETS} computers"));
        }
        for (i, c) in self.computers.iter().enumerate() {
            if self.computers[..i].iter().any(|d| d.id == c.id) {
                return Err(format!("{} is listed twice", c.id));
            }
        }
        self.layout.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Config {
        let mut c = Config::default();
        c.add("Desk PC", "AA:AA:AA:AA:AA:01").unwrap();
        c.add("Laptop", "AA:AA:AA:AA:AA:02").unwrap();
        c
    }

    #[test]
    fn round_trip() {
        let c = two();
        let text = c.to_toml();
        assert!(text.contains("[[computer]]"));
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn add_keeps_order_and_slots() {
        let mut c = two();
        assert_eq!(c.add("Renamed", "AA:AA:AA:AA:AA:01").unwrap(), 1);
        assert_eq!(c.names(), ["Renamed", "Laptop"]);
        assert_eq!(c.slot_of("AA:AA:AA:AA:AA:02"), Some(2));
    }

    #[test]
    fn at_most_eight() {
        let mut c = Config::default();
        for i in 0..8 {
            assert_eq!(c.add("pc", &format!("id{i}")).unwrap(), i + 1);
        }
        assert!(matches!(c.add("pc", "id9"), Err(ConfigError::Full)));
    }

    #[test]
    fn forget_moves_later_ones_up() {
        let mut c = two();
        assert_eq!(c.forget(1), None);
        assert_eq!(c.forget(4), None);
        assert_eq!(c.forget(2).unwrap().name, "Desk PC");
        assert_eq!(c.slot_of("AA:AA:AA:AA:AA:02"), Some(1));
    }

    #[test]
    fn layout_round_trip_and_forget() {
        use crate::layout::{Half, Place, Side};
        let mut c = two();
        c.layout.set(
            Side::Right,
            Some(Place {
                id: "AA:AA:AA:AA:AA:02".into(),
                half: Half::Bottom,
            }),
        );
        let text = c.to_toml();
        assert!(text.contains("[layout.right]"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
        assert_eq!(c.side_slots(), [None, Some(2), None, None]);
        assert_eq!(c.zones().0, [None, Some(Half::Bottom), None, None]);
        c.forget(3);
        assert!(c.layout.is_empty());
        // A file without a layout still reads.
        assert!(Config::parse("[[computer]]\nname = \"a\"\nid = \"x\"\n").is_ok());
        let bad = "[layout.left]\nid = \"x\"\nhalf = \"left\"\n";
        assert!(Config::parse(bad).unwrap_err().contains("no left half"));
    }

    #[test]
    fn rejects_bad_files() {
        assert!(Config::parse("computer = 3").is_err());
        assert!(Config::parse("color = \"red\"").is_err());
        let dup =
            "[[computer]]\nname = \"a\"\nid = \"x\"\n[[computer]]\nname = \"b\"\nid = \"x\"\n";
        assert!(Config::parse(dup).unwrap_err().contains("twice"));
    }

    #[test]
    fn load_and_save() {
        let dir = std::env::temp_dir().join(format!("omniput-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        let c = two();
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
        std::fs::write(&path, "not toml [").unwrap();
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Invalid { .. })
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
