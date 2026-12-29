//! What has happened, for the user interfaces and a file.

use std::{
    fmt, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::clock;

/// A full file is kept once more under another name, so twice this at most.
const MAX_FILE: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Only of interest when looking for the cause of something.
    Detail,
    Info,
    /// Passes by itself, or may.
    Warning,
    /// Needs the user.
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub at: SystemTime,
    pub level: Level,
    pub text: String,
}

/// As in the file: `2026-12-29 14:05:09 INFO    Connected to the PS5`
impl fmt::Display for LogLine {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let level = match self.level {
            Level::Detail => "DETAIL",
            Level::Info => "INFO",
            Level::Warning => "WARNING",
            Level::Error => "ERROR",
        };
        // Some texts come from outside and could otherwise fake a line.
        let text = self.text.replace(['\r', '\n'], " ");
        write!(f, "{} {level:<7} {text}", clock::stamp(self.at))
    }
}

/// Next to the settings, so that every settings file has a log of its own.
pub fn path(config: &Path) -> PathBuf {
    config.with_extension("log")
}

pub struct LogFile {
    path: PathBuf,
    max: u64,
}

impl LogFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            max: MAX_FILE,
        }
    }

    /// Opened for every line: lines are rare, and the file can be deleted at any time.
    pub fn write(&self, line: &LogLine) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::metadata(&self.path).is_ok_and(|file| file.len() >= self.max) {
            fs::rename(&self.path, self.path.with_extension("old.log"))?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        file.write_all(format!("{line}\n").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> LogLine {
        LogLine {
            at: SystemTime::now(),
            level: Level::Info,
            text: text.into(),
        }
    }

    #[test]
    fn keeps_one_line_per_event() {
        let text = line("bad\r\nname").to_string();
        assert!(text.ends_with(" INFO    bad  name"), "{text}");
    }

    #[test]
    fn a_full_file_makes_room() {
        let dir = std::env::temp_dir().join(format!("ps5-presence-log-{}", std::process::id()));
        let file = LogFile {
            path: dir.join("config.log"),
            max: 100,
        };
        for number in 0..10 {
            file.write(&line(&format!("event {number}"))).unwrap();
        }
        let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap();
        let (new, old) = (read("config.log"), read("config.old.log"));
        fs::remove_dir_all(&dir).unwrap();
        assert!(new.ends_with("event 9\n"), "{new}");
        assert!(new.len() < 200 && old.len() < 200);
        assert!(old.contains("event") && !old.contains("event 9"));
    }
}
