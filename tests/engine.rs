//! Runs the whole engine against a fake console and a fake Discord.

use std::{
    io::Write,
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use ps5_presence::{
    config::Config,
    discord::{self, Presence, PresenceError},
    engine::{DiscordStatus, Engine, Ps5Status, Timing},
    log::Level,
    lookup::{GameInfo, Lookup, LookupError},
    ps5,
};
use serde_json::Value;

const MS: fn(u64) -> Duration = Duration::from_millis;

fn timing() -> Timing {
    Timing {
        ps5: ps5::Timing {
            // Windows takes two seconds to report a closed port.
            connect: MS(4000),
            poll: MS(20),
            silence: MS(400),
            retry: MS(50),
        },
        discord: discord::Timing {
            refresh: MS(100),
            retry: MS(50),
        },
        unnamed: MS(600),
        lookup_retry: MS(100),
        tick: MS(20),
    }
}

#[derive(Default)]
struct DiscordState {
    down: bool,
    connects: usize,
    activity: Option<Value>,
}

#[derive(Clone, Default)]
struct FakeDiscord(Arc<Mutex<DiscordState>>);

impl FakeDiscord {
    fn details(&self) -> Option<String> {
        let state = self.0.lock().unwrap();
        Some(state.activity.as_ref()?["details"].as_str()?.to_owned())
    }

    fn since(&self) -> Option<u64> {
        self.0.lock().unwrap().activity.as_ref()?["timestamps"]["start"].as_u64()
    }
}

impl Presence for FakeDiscord {
    fn connect(&mut self, app_id: &str) -> Result<String, PresenceError> {
        let mut state = self.0.lock().unwrap();
        if state.down {
            return Err(PresenceError::Unavailable("down".into()));
        }
        if app_id.starts_with('9') {
            return Err(PresenceError::BadAppId("Invalid Client ID".into()));
        }
        state.connects += 1;
        Ok("tester".into())
    }

    fn set(&mut self, activity: Option<&Value>) -> Result<(), PresenceError> {
        let mut state = self.0.lock().unwrap();
        if state.down {
            state.activity = None;
            return Err(PresenceError::Unavailable("down".into()));
        }
        if activity.is_some_and(|activity| activity["details"] == "REJECT01") {
            return Err(PresenceError::Rejected("bad image".into()));
        }
        state.activity = activity.cloned();
        Ok(())
    }

    fn disconnect(&mut self) {
        self.0.lock().unwrap().activity = None;
    }
}

/// Knows one game, and fails the first request.
#[derive(Default)]
struct FakeLookup {
    asked: usize,
}

impl Lookup for FakeLookup {
    fn lookup(&mut self, id: &str) -> Result<GameInfo, LookupError> {
        self.asked += 1;
        match id {
            _ if self.asked == 1 => Err(LookupError::Temporary("flaky".into())),
            "PPSA01284" => Ok(GameInfo {
                name: "Returnal".into(),
                ..GameInfo::default()
            }),
            _ => Err(LookupError::NotFound),
        }
    }
}

struct Rig {
    console: TcpListener,
    discord: FakeDiscord,
    engine: Engine,
    config: Config,
}

fn rig() -> Rig {
    let console = TcpListener::bind("127.0.0.1:0").unwrap();
    let discord = FakeDiscord::default();
    let config = Config {
        ps5_host: "127.0.0.1".into(),
        ps5_port: console.local_addr().unwrap().port(),
        discord_app_id: "123456789012345678".into(),
        off_after: 2,
        ..Config::default()
    };
    let engine = Engine::start(
        config.clone(),
        timing(),
        FakeLookup::default(),
        discord.clone(),
        |_| {},
    );
    Rig {
        console,
        discord,
        engine,
        config,
    }
}

impl Rig {
    fn accept(&self) -> TcpStream {
        self.console.accept().unwrap().0
    }
}

fn send(stream: &mut TcpStream, text: &str) {
    stream.write_all(text.as_bytes()).unwrap();
}

#[track_caller]
fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        thread::sleep(MS(5));
    }
}

#[test]
fn shows_the_id_at_once_and_the_name_after_a_retry() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "PPSA0");
    thread::sleep(MS(40));
    send(&mut ps5, "1284\n");
    eventually("title ID", || {
        rig.discord.details().as_deref() == Some("PPSA01284")
    });
    eventually("name", || {
        rig.discord.details().as_deref() == Some("Returnal")
    });
    assert_eq!(rig.engine.snapshot().ps5, Ps5Status::Online);
}

#[test]
fn follows_idle_and_ignores_a_failed_title_id() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "No game running.\n");
    eventually("idle", || {
        rig.discord.details().as_deref() == Some("Home screen")
    });
    send(&mut ps5, "HOME00001\nFailed to get title ID.\n");
    eventually("homebrew", || {
        rig.discord.details().as_deref() == Some("HOME00001")
    });
    thread::sleep(MS(150));
    assert_eq!(rig.discord.details().as_deref(), Some("HOME00001"));
}

#[test]
fn silence_reconnects_and_the_same_game_keeps_its_time() {
    let rig = rig();
    let mut first = rig.accept();
    // Timestamps have whole seconds, so play for longer than one.
    for _ in 0..11 {
        send(&mut first, "HOME00001\n");
        thread::sleep(MS(100));
    }
    let since = rig.discord.since();
    assert!(since.is_some());
    // The first socket is still open: only the silence can cause this.
    let mut second = rig.accept();
    send(&mut second, "HOME00001\n");
    eventually("online", || rig.engine.snapshot().ps5 == Ps5Status::Online);
    thread::sleep(MS(100));
    assert_eq!(rig.discord.since(), since);
}

#[test]
fn a_console_that_stays_away_clears_the_presence() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "HOME00001\n");
    eventually("game", || rig.discord.details().is_some());
    drop(ps5);
    drop(rig.console);
    eventually("cleared", || rig.discord.details().is_none());
    // Nothing listens any more, but this computer itself does answer.
    eventually("no server", || {
        rig.engine.snapshot().ps5 == Ps5Status::NoServer
    });
}

#[test]
fn a_silent_console_clears_the_presence_and_can_come_back() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "HOME00001\n");
    eventually("game", || rig.discord.details().is_some());
    let since = rig.discord.since();
    // Accepts connections and says nothing, like a console in rest mode.
    eventually("cleared", || rig.discord.details().is_none());
    eventually("silent", || rig.engine.snapshot().ps5 == Ps5Status::Silent);
    let logged = |text: &str| {
        let log = &rig.engine.snapshot().log;
        log.iter().any(|line| line.text.starts_with(text))
    };
    // Comes from another thread, and the last of its lines.
    eventually("confirmed", || logged("Discord shows nothing"));
    assert!(logged("HOME00001 ended after 0 s"), "counts the silence");
    let lines = rig.engine.snapshot().log.len();
    thread::sleep(MS(1000));
    assert_eq!(rig.engine.snapshot().ps5, Ps5Status::Silent);
    assert_eq!(rig.engine.snapshot().log.len(), lines, "repeats itself");

    // Skips the connections that were given up.
    rig.console.set_nonblocking(true).unwrap();
    eventually("back", || {
        while let Ok((mut stream, _)) = rig.console.accept() {
            let _ = stream.write_all(b"HOME00001\n");
            ps5 = stream;
        }
        rig.discord.details().as_deref() == Some("HOME00001")
    });
    assert_eq!(rig.engine.snapshot().ps5, Ps5Status::Online);
    assert!(rig.discord.since() > since, "a new session, a new time");
}

#[test]
fn a_long_stay_on_the_home_screen_is_not_shared() {
    let rig = rig();
    let mut config = rig.config.clone();
    config.home_after = 1;
    rig.engine.configure(config);
    let mut ps5 = rig.accept();
    send(&mut ps5, "No game running.\n");
    eventually("home", || rig.discord.details().is_some());
    for _ in 0..14 {
        send(&mut ps5, "No game running.\n");
        thread::sleep(MS(100));
    }
    assert!(rig.discord.details().is_none());
    assert!(rig.engine.snapshot().home_expired);
    assert_eq!(rig.engine.snapshot().ps5, Ps5Status::Online);
    send(&mut ps5, "HOME00001\n");
    eventually("game", || {
        rig.discord.details().as_deref() == Some("HOME00001")
    });
}

#[test]
fn a_title_the_console_cannot_name_any_more_is_dropped() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "HOME00001\n");
    eventually("game", || rig.discord.details().is_some());
    for _ in 0..9 {
        send(&mut ps5, "Failed to get title ID.\n");
        thread::sleep(MS(100));
    }
    assert!(rig.discord.details().is_none());
    assert_eq!(rig.engine.snapshot().ps5, Ps5Status::Online);
}

#[test]
fn a_restarted_discord_gets_the_game_back() {
    let rig = rig();
    let mut ps5 = rig.accept();
    // Keeps the console alive for the whole test.
    thread::spawn(move || {
        while ps5.write_all(b"HOME00001\n").is_ok() {
            thread::sleep(MS(100));
        }
    });
    eventually("game", || rig.discord.details().is_some());
    rig.discord.0.lock().unwrap().down = true;
    eventually("noticed", || {
        matches!(rig.engine.snapshot().discord, DiscordStatus::Failed(_))
    });
    rig.discord.0.lock().unwrap().down = false;
    eventually("restored", || {
        rig.discord.details().as_deref() == Some("HOME00001")
    });
    assert_eq!(rig.discord.0.lock().unwrap().connects, 2);
}

#[test]
fn a_refused_activity_is_forgotten_with_the_next_game() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "REJECT01\n");
    eventually("refused", || {
        matches!(
            rig.engine.snapshot().discord,
            DiscordStatus::Failed(PresenceError::Rejected(_))
        )
    });
    send(&mut ps5, "HOME00001\n");
    eventually("fine again", || {
        rig.engine.snapshot().discord == DiscordStatus::Connected("tester".into())
    });
}

#[test]
fn settings_apply_while_running() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "HOME00001\n");
    eventually("game", || rig.discord.details().is_some());

    let mut config = rig.config.clone();
    config.games.insert(
        "HOME00001".into(),
        GameInfo {
            name: "My app".into(),
            ..GameInfo::default()
        },
    );
    rig.engine.configure(config.clone());
    eventually("custom name", || {
        rig.discord.details().as_deref() == Some("My app")
    });

    let lookups = || {
        let log = &rig.engine.snapshot().log;
        let is_lookup = |text: &str| text.starts_with("Looking up") || text.contains("No name");
        log.iter().filter(|line| is_lookup(&line.text)).count()
    };
    let before = lookups();
    assert!(before > 0);
    config.share = false;
    rig.engine.configure(config.clone());
    eventually("paused", || {
        rig.engine.snapshot().discord == DiscordStatus::Paused && rig.discord.details().is_none()
    });

    thread::sleep(MS(100));
    assert_eq!(lookups(), before, "looked up again");

    config.share = true;
    config.discord_app_id = "999999999999999999".into();
    rig.engine.configure(config.clone());
    eventually("bad ID", || {
        matches!(
            rig.engine.snapshot().discord,
            DiscordStatus::Failed(PresenceError::BadAppId(_))
        )
    });

    config.discord_app_id = rig.config.discord_app_id.clone();
    rig.engine.configure(config);
    eventually("back", || {
        rig.discord.details().as_deref() == Some("My app")
    });
}

#[test]
fn the_log_tells_what_happened_once() {
    let rig = rig();
    let mut ps5 = rig.accept();
    send(&mut ps5, "HOME00001\n");
    eventually("game", || rig.discord.details().is_some());
    // Longer than Discord's refresh, which must not add lines.
    for line in ["Failed to get title ID.\n"; 3] {
        send(&mut ps5, line);
        thread::sleep(MS(100));
    }
    send(&mut ps5, "No game running.\n");
    let count = |text: &str| {
        let log = &rig.engine.snapshot().log;
        log.iter()
            .filter(|line| line.text.starts_with(text))
            .count()
    };
    eventually("home screen", || count("Discord shows Home screen") == 1);
    for text in [
        "Connected to the PS5",
        "Connected to Discord as tester",
        "Now running HOME00001",
        "Discord shows HOME00001",
        "The PS5 can't name the title right now",
        "HOME00001 ended after",
        "On the home screen",
    ] {
        assert_eq!(count(text), 1, "{text}");
    }

    let mut config = rig.config.clone();
    config.share = false;
    config.show_button = false;
    rig.engine.configure(config);
    eventually("settings", || {
        count("Sharing on Discord turned off") == 1
            && count("Settings changed: View game button") == 1
    });
    rig.engine.logger().log(Level::Info, "From elsewhere");
    eventually("other sources", || count("From elsewhere") == 1);
}
