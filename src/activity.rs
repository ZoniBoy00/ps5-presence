//! Builds the activity object of Discord's `SET_ACTIVITY` command.

use serde_json::{Value, json};

use crate::{
    config::Config,
    lookup::{GameInfo, Platform},
};

/// Shown when a title has no cover. Discord fetches it, so it must stay public.
pub const FALLBACK_IMAGE: &str =
    "https://raw.githubusercontent.com/ZoniBoy00/ps5-presence/main/assets/fallback_ps5.webp";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// `None` on the home screen.
    pub id: Option<String>,
    /// Unix seconds.
    pub since: u64,
    pub info: Option<GameInfo>,
}

impl Game {
    pub fn title(&self) -> &str {
        match (&self.info, &self.id) {
            (Some(info), _) => &info.name,
            (None, Some(id)) => id,
            (None, None) => "Home screen",
        }
    }

    pub fn subtitle(&self) -> &str {
        let kind = self.info.as_ref().and_then(|info| info.kind.as_deref());
        match (kind, &self.id) {
            (Some(kind), _) => kind,
            (None, Some(id)) => Platform::of(id).label(),
            (None, None) => "Not in a game",
        }
    }

    pub fn image(&self) -> &str {
        self.info
            .as_ref()
            .and_then(|info| info.image.as_deref())
            .unwrap_or(FALLBACK_IMAGE)
    }
}

/// `None` clears the presence.
pub fn build(game: Option<&Game>, config: &Config) -> Option<Value> {
    let game = game.filter(|game| game.id.is_some() || config.show_idle)?;
    let title = fit(game.title());
    let mut activity = json!({
        "type": 0,
        // Makes the member list say the game's name, not the application's.
        "status_display_type": 2,
        "details": title,
        "state": game.subtitle(),
        "timestamps": { "start": game.since },
        "assets": { "large_image": game.image(), "large_text": title },
    });
    if config.show_button
        && let Some(url) = game.info.as_ref().and_then(|info| info.url.as_deref())
    {
        activity["buttons"] = json!([{ "label": "View game", "url": url }]);
    }
    Some(activity)
}

/// Discord takes 2 to 128 characters.
fn fit(text: &str) -> String {
    let mut fitted: String = text.chars().take(128).collect();
    while fitted.chars().count() < 2 {
        fitted.push('\u{2800}');
    }
    fitted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(id: Option<&str>, url: Option<&str>) -> Game {
        Game {
            id: id.map(Into::into),
            since: 1_700_000_000,
            info: id.map(|_| GameInfo {
                name: "Returnal".into(),
                image: None,
                url: url.map(Into::into),
                kind: None,
            }),
        }
    }

    #[test]
    fn the_button_needs_both_a_link_and_the_setting() {
        let on = Config::default();
        let off = Config {
            show_button: false,
            ..Config::default()
        };
        let linked = game(Some("PPSA01284"), Some("https://x"));
        assert!(build(Some(&linked), &on).unwrap().get("buttons").is_some());
        assert!(build(Some(&linked), &off).unwrap().get("buttons").is_none());
        let bare = game(Some("PPSA01284"), None);
        assert!(build(Some(&bare), &on).unwrap().get("buttons").is_none());
    }

    #[test]
    fn idle_can_be_hidden() {
        let hidden = Config {
            show_idle: false,
            ..Config::default()
        };
        assert!(build(Some(&game(None, None)), &Config::default()).is_some());
        assert!(build(Some(&game(None, None)), &hidden).is_none());
        assert!(build(None, &Config::default()).is_none());
    }

    #[test]
    fn names_fit_discords_limits() {
        assert_eq!(fit(&"ä".repeat(200)).chars().count(), 128);
        assert_eq!(fit("X").chars().count(), 2);
    }
}
