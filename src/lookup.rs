//! Turns a title ID into a name, cover and link.

use std::{collections::BTreeMap, fs, path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{USER_AGENT, config::write_atomic};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Ps4,
    Ps5,
    System,
    Homebrew,
}

impl Platform {
    pub fn of(id: &str) -> Self {
        match id.get(..4) {
            Some("CUSA") => Self::Ps4,
            Some("PPSA") => Self::Ps5,
            Some("NPXS") => Self::System,
            _ => Self::Homebrew,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ps4 => "PS4 game",
            Self::Ps5 => "PS5 game",
            Self::System => "System app",
            Self::Homebrew => "Homebrew",
        }
    }

    fn site(self) -> Option<&'static str> {
        match self {
            Self::Ps4 => Some("https://orbispatches.com"),
            Self::Ps5 => Some("https://prosperopatches.com"),
            Self::System | Self::Homebrew => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupError {
    /// Asking again will not help.
    NotFound,
    Temporary(String),
}

pub trait Lookup: Send + 'static {
    fn lookup(&mut self, id: &str) -> Result<GameInfo, LookupError>;
}

/// Looks titles up online and remembers every hit on disk.
pub struct OnlineLookup {
    agent: ureq::Agent,
    cache_path: Option<PathBuf>,
    cache: BTreeMap<String, GameInfo>,
}

// Only the fields in use: `latestPatch.size` is a string on one site and a
// number on the other.
#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    success: bool,
    metadata: Option<Metadata>,
}

#[derive(Deserialize)]
struct Metadata {
    name: Option<String>,
    icon: Option<String>,
}

impl OnlineLookup {
    pub fn new(cache_path: Option<PathBuf>) -> Self {
        let cache = cache_path
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            agent: agent(),
            cache_path,
            cache,
        }
    }

    fn remember(&mut self, id: &str, info: &GameInfo) {
        self.cache.insert(id.to_owned(), info.clone());
        if let Some(path) = &self.cache_path
            && let Ok(json) = serde_json::to_vec_pretty(&self.cache)
        {
            // Losing the cache only costs another request.
            let _ = write_atomic(path, &json);
        }
    }
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

fn parse(id: &str, site: &str, response: Response) -> Result<GameInfo, LookupError> {
    let metadata = response
        .metadata
        .filter(|_| response.success)
        .ok_or(LookupError::NotFound)?;
    let name = metadata
        .name
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .ok_or(LookupError::NotFound)?;
    Ok(GameInfo {
        name,
        image: metadata.icon.filter(|url| url.starts_with("https://")),
        url: Some(format!("{site}/{id}")),
    })
}

impl Lookup for OnlineLookup {
    fn lookup(&mut self, id: &str) -> Result<GameInfo, LookupError> {
        if let Some(info) = self.cache.get(id) {
            return Ok(info.clone());
        }
        let site = Platform::of(id).site().ok_or(LookupError::NotFound)?;
        let temporary = |e: ureq::Error| LookupError::Temporary(e.to_string());
        let response = self
            .agent
            .get(format!("{site}/api/lookup"))
            .query("titleid", id)
            .call()
            .map_err(temporary)?
            .body_mut()
            .read_json::<Response>()
            .map_err(temporary)?;
        let info = parse(id, site, response)?;
        self.remember(id, &info);
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_json(json: &str) -> Result<GameInfo, LookupError> {
        parse(
            "PPSA01284",
            "https://prosperopatches.com",
            serde_json::from_str(json).unwrap(),
        )
    }

    #[test]
    fn reads_both_shapes_of_patch_size() {
        for size in ["72548352", "\"72548352\""] {
            let info = parse_json(&format!(
                r#"{{"success":true,"metadata":{{"name":"Returnal","icon":"https://x/i.webp","latestPatch":{{"size":{size}}}}}}}"#
            ))
            .unwrap();
            assert_eq!(info.name, "Returnal");
            assert_eq!(
                info.url.as_deref(),
                Some("https://prosperopatches.com/PPSA01284")
            );
        }
    }

    #[test]
    fn a_missing_title_is_final() {
        let json = r#"{"success":false,"code":2,"message":"Title could not be found"}"#;
        assert_eq!(parse_json(json), Err(LookupError::NotFound));
    }

    #[test]
    #[ignore = "needs the network"]
    fn live_lookup() {
        let mut lookup = OnlineLookup::new(None);
        assert_eq!(lookup.lookup("PPSA01284").unwrap().name, "Returnal");
        assert!(
            lookup
                .lookup("CUSA01589")
                .unwrap()
                .name
                .contains("DARK SOULS")
        );
        assert_eq!(lookup.lookup("CUSA99999"), Err(LookupError::NotFound));
    }
}
