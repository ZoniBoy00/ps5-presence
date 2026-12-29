//! Keeps one activity alive in the local Discord client.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};

use discord_rich_presence::{DiscordIpc, DiscordIpcClient};
use serde_json::{Value, json};

const HANDSHAKE: u8 = 0;
const FRAME: u8 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresenceError {
    /// Discord is not running, or went away.
    Unavailable(String),
    /// Discord refused the application ID.
    BadAppId(String),
    /// Discord refused this activity; the connection is fine.
    Rejected(String),
}

impl std::fmt::Display for PresenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Unavailable(error) => write!(f, "Discord: {error}"),
            Self::BadAppId(error) => write!(f, "Discord refused the application ID: {error}"),
            Self::Rejected(error) => write!(f, "Discord refused the activity: {error}"),
        }
    }
}

pub trait Presence: Send + 'static {
    /// Returns the name of the signed-in user.
    fn connect(&mut self, app_id: &str) -> Result<String, PresenceError>;
    fn set(&mut self, activity: Option<&Value>) -> Result<(), PresenceError>;
    fn disconnect(&mut self);
}

#[derive(Default)]
pub struct Ipc {
    client: Option<DiscordIpcClient>,
    nonce: u64,
}

fn lost(error: impl std::fmt::Display) -> PresenceError {
    PresenceError::Unavailable(error.to_string())
}

impl Presence for Ipc {
    // The crate's own `connect` ignores a refused handshake, so this speaks the
    // protocol itself and uses the crate to find and open the socket.
    fn connect(&mut self, app_id: &str) -> Result<String, PresenceError> {
        self.disconnect();
        let mut client = DiscordIpcClient::new(app_id);
        client
            .connect_ipc()
            .map_err(|_| PresenceError::Unavailable("Discord is not running".into()))?;
        client
            .send(json!({ "v": 1, "client_id": app_id }), HANDSHAKE)
            .map_err(lost)?;
        let (opcode, reply) = client.recv().map_err(lost)?;
        if opcode == CLOSE {
            return Err(refusal(&reply));
        }
        if reply["evt"] != "READY" {
            return Err(lost("Unexpected handshake reply"));
        }
        self.client = Some(client);
        let user = &reply["data"]["user"];
        let name = user["global_name"].as_str().or(user["username"].as_str());
        Ok(name.unwrap_or("Discord").to_owned())
    }

    fn set(&mut self, activity: Option<&Value>) -> Result<(), PresenceError> {
        let client = self.client.as_mut().ok_or_else(|| lost("Not connected"))?;
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        let command = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": nonce,
        });
        client.send(command, FRAME).map_err(lost)?;
        loop {
            let (opcode, reply) = client.recv().map_err(lost)?;
            match opcode {
                CLOSE => return Err(lost("Discord closed the connection")),
                PING => client.send(reply, PONG).map_err(lost)?,
                _ if reply["nonce"] == nonce.as_str() => {
                    return if reply["evt"] == "ERROR" {
                        let message = reply["data"]["message"].as_str();
                        Err(PresenceError::Rejected(
                            message.unwrap_or("Unknown error").to_owned(),
                        ))
                    } else {
                        Ok(())
                    };
                }
                _ => {}
            }
        }
    }

    fn disconnect(&mut self) {
        if let Some(mut client) = self.client.take() {
            let _ = client.close();
        }
    }
}

/// Close code 4000 is "Invalid Client ID"; anything else may pass by itself.
fn refusal(reply: &Value) -> PresenceError {
    let message = reply["message"].as_str().unwrap_or("Connection refused");
    if reply["code"] == 4000 {
        PresenceError::BadAppId(message.to_owned())
    } else {
        lost(message)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Desired {
    /// `None` disconnects from Discord.
    pub app_id: Option<String>,
    pub activity: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Discord took the activity.
    Connected {
        user: String,
        /// The title on show, if any.
        shown: Option<String>,
    },
    Failed(PresenceError),
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How often an unchanged activity is sent again, which is what reveals
    /// that Discord has been restarted.
    pub refresh: Duration,
    pub retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            refresh: Duration::from_secs(15),
            retry: Duration::from_secs(5),
        }
    }
}

/// Runs until `updates` is closed. Only the latest update matters.
pub fn run(
    updates: Receiver<Desired>,
    timing: Timing,
    mut presence: impl Presence,
    mut emit: impl FnMut(Event),
) {
    let mut desired = Desired::default();
    // The application ID in use and the user's name.
    let mut connected: Option<(String, String)> = None;
    let mut refused: Option<(String, PresenceError)> = None;
    let mut wait = None;
    loop {
        let update = match wait {
            None => updates.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(wait) => updates.recv_timeout(wait),
        };
        match update {
            Ok(next) => desired = updates.try_iter().last().unwrap_or(next),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        if connected.as_ref().map(|(id, _)| id) != desired.app_id.as_ref() && connected.is_some() {
            presence.disconnect();
            connected = None;
        }
        let Some(app_id) = desired.app_id.clone() else {
            refused = None;
            wait = None;
            continue;
        };
        if let Some((id, error)) = &refused
            && *id == app_id
        {
            wait = None;
            emit(Event::Failed(error.clone()));
            continue;
        }
        refused = None;

        let mut result = Ok(());
        if connected.is_none() {
            result = presence.connect(&app_id).map(|user| {
                connected = Some((app_id.clone(), user));
            });
        }
        let result = result.and_then(|()| presence.set(desired.activity.as_ref()));

        wait = Some(timing.refresh);
        if let Err(error) = result {
            match &error {
                PresenceError::Unavailable(_) => {
                    presence.disconnect();
                    connected = None;
                    wait = Some(timing.retry);
                }
                PresenceError::BadAppId(_) => {
                    refused = Some((app_id, error.clone()));
                    wait = None;
                }
                PresenceError::Rejected(_) => {}
            }
            emit(Event::Failed(error));
        } else if let Some((_, user)) = &connected {
            // Every time, so that an earlier failure never outlives its cause.
            let title = desired
                .activity
                .as_ref()
                .and_then(|a| a["details"].as_str());
            emit(Event::Connected {
                user: user.clone(),
                shown: title.map(str::to_owned),
            });
        }
    }
    presence.disconnect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a running Discord client"]
    fn live_bad_app_id_is_refused() {
        let result = Ipc::default().connect("100000000000000001");
        assert!(
            matches!(result, Err(PresenceError::BadAppId(_))),
            "{result:?}"
        );
    }
}
