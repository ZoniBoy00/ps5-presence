use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::lookup::GameInfo;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub ps5_host: String,
    pub ps5_port: u16,
    pub discord_app_id: String,
    /// Off keeps following the console without telling Discord.
    pub share: bool,
    pub show_button: bool,
    pub show_idle: bool,
    pub close_to_tray: bool,
    /// Off asks GitHub only when the user does.
    pub check_updates: bool,
    /// Seconds without a word from the console until the presence is cleared.
    pub off_after: u64,
    /// Seconds on the home screen until it is no longer shared; 0 is never.
    /// In rest mode a console can keep saying that no game is running.
    pub home_after: u64,
    /// Names and covers set by the user, by title ID.
    pub games: BTreeMap<String, GameInfo>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ps5_host: String::new(),
            ps5_port: 8000,
            discord_app_id: String::new(),
            share: true,
            show_button: true,
            show_idle: true,
            close_to_tray: true,
            check_updates: true,
            off_after: 60,
            home_after: 15 * 60,
            games: BTreeMap::new(),
        }
    }
}

impl Config {
    pub fn is_complete(&self) -> bool {
        !self.ps5_host.trim().is_empty() && valid_app_id(&self.discord_app_id)
    }

    /// A missing file gives the defaults, a broken one an error.
    pub fn load(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| format!("{} is not valid: {e}", path.display()))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Can't read {}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(path, text.as_bytes())
            .map_err(|e| format!("Can't save {}: {e}", path.display()))
    }
}

/// Discord application IDs are snowflakes: 17 to 20 digits.
pub fn valid_app_id(id: &str) -> bool {
    let id = id.trim();
    (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "ps5-presence")
}

pub fn default_path() -> PathBuf {
    dirs().map_or_else(
        || PathBuf::from("ps5-presence.toml"),
        |d| d.config_dir().join("config.toml"),
    )
}

pub fn cache_path() -> Option<PathBuf> {
    dirs().map(|d| d.cache_dir().join("games.json"))
}

pub fn update_path() -> Option<PathBuf> {
    dirs().map(|d| d.cache_dir().join("update-check.json"))
}

/// Replaces `path` in one step, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path)
}

/// Held for as long as this process may talk to the console: etaHEN only serves
/// one client at a time, and two would overwrite each other in Discord.
pub struct InstanceLock(#[allow(dead_code)] fs::File);

impl InstanceLock {
    /// `None` means another instance is running.
    pub fn acquire(config_path: &Path) -> io::Result<Option<Self>> {
        if let Some(parent) = config_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = fs::File::create(config_path.with_extension("lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_round_trip_and_partial_files() {
        let mut config = Config {
            ps5_host: "192.168.1.50".into(),
            ..Config::default()
        };
        config.games.insert(
            "ITEM00001".into(),
            GameInfo {
                name: "Itemzflow".into(),
                ..GameInfo::default()
            },
        );
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);

        let partial: Config = toml::from_str("ps5_host = \"ps5.lan\"").unwrap();
        assert_eq!(partial.ps5_port, 8000);
        assert!(partial.share);
        assert!(partial.check_updates);
        assert_eq!((partial.off_after, partial.home_after), (60, 900));
    }

    #[test]
    fn checks_application_ids() {
        assert!(valid_app_id(" 123456789012345678 "));
        assert!(!valid_app_id("12345"));
        assert!(!valid_app_id("12345678901234567x"));
    }
}
