//! Reads the running title from PS5 Presence Server, etaHEN or nexHEN and mirrors it
//! to Discord. The library holds everything except the user interfaces.

pub mod activity;
pub mod clock;
pub mod config;
pub mod discord;
pub mod engine;
pub mod log;
pub mod lookup;
pub mod ps5;
pub mod update;

pub const USER_AGENT: &str = concat!("ps5-presence/", env!("CARGO_PKG_VERSION"));
