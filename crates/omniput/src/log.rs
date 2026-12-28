//! Status messages: to the console (if any) and, on Windows, to a log file.
//! On Linux the service's output goes to the system journal. Never input:
//! messages name events ("switched to Laptop"), never keys.

use std::fs::File;
use std::io::Write;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static FILE: Mutex<Option<File>> = Mutex::new(None);

/// Log to `path` as well, starting it afresh once it passes 1 MB.
#[cfg(windows)]
pub fn to_file(path: &std::path::Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let big = std::fs::metadata(path).is_ok_and(|m| m.len() > 1_000_000);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(!big)
        .write(true)
        .truncate(big)
        .open(path);
    if let Ok(f) = file {
        *FILE.lock().unwrap() = Some(f);
    }
}

pub fn line(text: &str) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stamp = format!(
        "{:02}:{:02}:{:02}",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    );
    let _ = writeln!(std::io::stdout(), "{text}");
    if let Some(f) = FILE.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{stamp} UTC  {text}");
    }
}

#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => { $crate::log::line(&format!($($arg)*)) };
}
