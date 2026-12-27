//! Turns a title ID into a name, cover and link.

use std::{collections::BTreeMap, fs, path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{USER_AGENT, config::write_atomic};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Set for homebrew, whose title ID says nothing about what it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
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
            // Real games are far from the 90000s, where most homebrew sits.
            Some("PPSA") if id.as_bytes().get(4) == Some(&b'9') => Self::Homebrew,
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

/// Knows many more titles than the patch sites, but has no covers.
const SERIAL_STATION: &str = "https://api.serialstation.com/v1/title-ids";

/// The homebrew that ProsperoStore lists, other stores included.
const HOMEBREW: &str = "https://prosperostore.net/api/v1";

/// Homebrew missing from that list, mostly for the PS4.
const KNOWN_HOMEBREW: [(&str, &str, &str); 7] = [
    ("APOL00004", "Apollo Save Tool", "Homebrew"),
    ("FAKE00666", "JB Store", STORE_KIND),
    ("ITEM00001", "Itemzflow", "Homebrew"),
    ("LAPY20009", "PS4-Xplorer 2.0", "Homebrew"),
    ("NPXS39041", "Homebrew Store", STORE_KIND),
    ("PPSA01453", "BlackBox", STORE_KIND),
    ("PPSA99058", "Overdrive", STORE_KIND),
];
pub const STORE_KIND: &str = "Homebrew store";

/// Covers for the homebrew above, tied to a commit so that they stay put.
const HOMEBREW_COVERS: [(&str, &str); 1] = [(
    "PPSA99058",
    "https://raw.githubusercontent.com/MyLuxy/overdrive/130f45ce2405637bc7d6fbdef8ccad38dcdcbbd6/app/sce_sys/icon0.png",
)];

/// The PlayStation Store by title ID. A title is only found in its own region.
const STORE: &str = "https://store.playstation.com/store/api/chihiro/00_09_000/titlecontainer";
const STORE_REGIONS: [&str; 3] = ["US/en", "GB/en", "JP/ja"];

/// Covers and links for games none of the sources has in every region.
const KNOWN_GAMES: [(&str, &str, &str); 1] = [(
    "Grand Theft Auto VI",
    "https://image.api.playstation.com/vulcan/ap/rnd/202606/1818/9f51f0ccdb65bd29c36a0907a738c2902a712f03e2fd6470.png?w=512",
    "https://store.playstation.com/concept/10000730",
)];

/// Looks titles up online and remembers every complete hit on disk.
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
struct HomebrewApp {
    name: String,
    category: Option<String>,
}

#[derive(Deserialize)]
struct SerialStationTitle {
    name: String,
}

#[derive(Deserialize)]
struct StoreProduct {
    id: String,
    name: String,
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

    /// `None` means the server does not know the title.
    fn get<T: DeserializeOwned>(&self, url: &str) -> Result<Option<T>, LookupError> {
        let temporary = |e: ureq::Error| LookupError::Temporary(e.to_string());
        match self.agent.get(url).call() {
            Ok(mut response) => response.body_mut().read_json().map(Some).map_err(temporary),
            Err(ureq::Error::StatusCode(404)) => Ok(None),
            Err(e) => Err(temporary(e)),
        }
    }

    fn ask(&self, id: &str) -> Result<GameInfo, LookupError> {
        if let Some(info) = known_homebrew(id) {
            return Ok(info);
        }
        let platform = Platform::of(id);
        if platform == Platform::System {
            return Err(LookupError::NotFound);
        }
        if let Some(site) = platform.site() {
            let response = self.get(&format!("{site}/api/lookup?titleid={id}"))?;
            if let Some(info) = response.and_then(|response| parse(id, site, response)) {
                return Ok(info);
            }
        }
        // Homebrew borrows the IDs of real games. A game on the patch site is
        // well known enough to win; one that only the sources below know is not.
        if platform != Platform::Ps4 {
            match self.get(&format!("{HOMEBREW}/apps/{id}.json")) {
                Ok(Some(app)) => return Ok(homebrew(id, app)),
                Err(error) if platform == Platform::Homebrew => return Err(error),
                // Games have more sources, so they can do without this one.
                Ok(None) | Err(_) => {}
            }
        }
        if platform == Platform::Homebrew {
            return Err(LookupError::NotFound);
        }
        let title = self.get::<SerialStationTitle>(&format!("{SERIAL_STATION}/{id}"));
        if let Ok(Some(title)) = &title
            && let Some(info) = known_game(&title.name)
        {
            return Ok(info);
        }
        let product = self.ask_store(id);
        match (title, product) {
            // The store's name may be that of an edition, or Japanese.
            (Ok(Some(title)), Ok(Some(product))) => Ok(GameInfo {
                name: title.name,
                ..product
            }),
            (Ok(Some(title)), _) => Ok(GameInfo {
                name: title.name,
                ..GameInfo::default()
            }),
            (_, Ok(Some(product))) => Ok(product),
            (Err(error), _) | (_, Err(error)) => Err(error),
            (Ok(None), Ok(None)) => Err(LookupError::NotFound),
        }
    }

    fn ask_store(&self, id: &str) -> Result<Option<GameInfo>, LookupError> {
        for region in STORE_REGIONS {
            let url = format!("{STORE}/{region}/999/{id}_00");
            if let Some(product) = self.get::<StoreProduct>(&url)? {
                return Ok(Some(GameInfo {
                    name: product.name,
                    image: Some(format!("{url}/image?w=512&h=512")),
                    url: Some(format!(
                        "https://store.playstation.com/product/{}",
                        product.id
                    )),
                    kind: None,
                }));
            }
        }
        Ok(None)
    }

    fn remember(&mut self, id: &str, info: &GameInfo) {
        self.cache.insert(id.to_owned(), info.clone());
        // Without a cover it is worth asking again next time.
        if info.image.is_some()
            && let Some(path) = &self.cache_path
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

fn known_homebrew(id: &str) -> Option<GameInfo> {
    let (_, name, kind) = KNOWN_HOMEBREW
        .into_iter()
        .find(|(known, ..)| *known == id)?;
    let cover = HOMEBREW_COVERS.into_iter().find(|(known, _)| *known == id);
    Some(GameInfo {
        name: name.into(),
        image: cover.map(|(_, url)| url.into()),
        kind: Some(kind.into()),
        ..GameInfo::default()
    })
}

fn homebrew(id: &str, app: HomebrewApp) -> GameInfo {
    let is_store = app.category.as_deref() == Some("store");
    GameInfo {
        name: app.name,
        image: Some(format!("{HOMEBREW}/icons/{id}-256.png")),
        url: None,
        kind: Some(if is_store { STORE_KIND } else { "Homebrew" }.into()),
    }
}

fn known_game(name: &str) -> Option<GameInfo> {
    let (name, image, url) = KNOWN_GAMES.into_iter().find(|(known, ..)| *known == name)?;
    Some(GameInfo {
        name: name.into(),
        image: Some(image.into()),
        url: Some(url.into()),
        kind: None,
    })
}

fn parse(id: &str, site: &str, response: Response) -> Option<GameInfo> {
    let metadata = response.metadata.filter(|_| response.success)?;
    let name = metadata.name?.trim().to_owned();
    (!name.is_empty()).then(|| GameInfo {
        name,
        image: metadata.icon.filter(|url| url.starts_with("https://")),
        url: Some(format!("{site}/{id}")),
        kind: None,
    })
}

impl Lookup for OnlineLookup {
    fn lookup(&mut self, id: &str) -> Result<GameInfo, LookupError> {
        if let Some(info) = self.cache.get(id) {
            return Ok(info.clone());
        }
        let info = self.ask(id)?;
        self.remember(id, &info);
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_json(json: &str) -> Option<GameInfo> {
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
    fn homebrew_is_not_called_a_game() {
        assert_eq!(Platform::of("PPSA99123").label(), "Homebrew");
        assert_eq!(Platform::of("ABCD00001").label(), "Homebrew");
        assert_eq!(Platform::of("PPSA38500").label(), "PS5 game");
        assert_eq!(Platform::of("CUSA98765").label(), "PS4 game");
    }

    #[test]
    fn overdrive_is_a_store_with_a_cover() {
        let info = known_homebrew("PPSA99058").unwrap();
        assert_eq!(info.name, "Overdrive");
        assert_eq!(info.kind.as_deref(), Some(STORE_KIND));
        assert!(info.image.is_some());
    }

    #[test]
    fn a_missing_title_has_no_info() {
        let json = r#"{"success":false,"code":2,"message":"Title could not be found"}"#;
        assert_eq!(parse_json(json), None);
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
        // Every regional GTA VI, of which the patch site knows only one.
        for id in ["PPSA01547", "PPSA29660", "PPSA38500"] {
            let info = lookup.lookup(id).unwrap();
            assert_eq!(info.name, "Grand Theft Auto VI", "{id}");
            assert!(info.image.is_some() && info.url.is_some(), "{id}");
        }
        // Not on the patch site; the cover comes from the store.
        let info = lookup.lookup("PPSA22886").unwrap();
        assert_eq!(info.name, "Glyphs of Gitzan");
        assert!(info.image.is_some());
        // Officially the ID of an obscure game.
        let info = lookup.lookup("PPSA11453").unwrap();
        assert_eq!(info.name, "BlackBox");
        assert_eq!(info.kind.as_deref(), Some(STORE_KIND));
        // Homebrew uses this one too, but the game is far more likely.
        assert!(lookup.lookup("PPSA27360").unwrap().name.contains("FC 26"));
        assert_eq!(lookup.lookup("NPXS39041").unwrap().name, "Homebrew Store");
        // Named by SerialStation only.
        assert_eq!(lookup.lookup("CUSA16845").unwrap().name, "Sunless Skies");
        assert_eq!(lookup.lookup("CUSA99999"), Err(LookupError::NotFound));
    }
}
