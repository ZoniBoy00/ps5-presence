//! Ties the console, the title lookup and Discord together.
//!
//! Each of the three may block, so each has a thread. A fourth owns all state
//! and is the only one that decides anything.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    activity::{self, Game},
    clock,
    config::{Config, valid_app_id},
    discord::{self, Desired, Presence, PresenceError},
    log::{Level, LogLine},
    lookup::{GameInfo, Lookup, LookupError},
    ps5::{self, Loss, Message},
};

const LOG_LINES: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Ps5Status {
    #[default]
    NotConfigured,
    Connecting,
    /// Connected, but the console has not sent anything yet.
    Waiting,
    Online,
    /// Just lost, or never reached. Turns into `Off` or `Silent` in time.
    Offline(Loss),
    /// The console is on, but its RPC server is not.
    NoServer,
    /// Nothing has answered for a while.
    Off,
    /// The console accepts connections but has said nothing for a while.
    Silent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DiscordStatus {
    #[default]
    NotConfigured,
    Paused,
    Connecting,
    Connected(String),
    Failed(PresenceError),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub ps5: Ps5Status,
    pub discord: DiscordStatus,
    pub game: Option<Game>,
    /// The home screen has been up for so long that it is no longer shared.
    pub home_expired: bool,
    pub log: VecDeque<LogLine>,
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub ps5: ps5::Timing,
    pub discord: discord::Timing,
    /// How long a game stays up while the console can't name the title.
    pub unnamed: Duration,
    pub lookup_retry: Duration,
    pub tick: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            ps5: ps5::Timing::default(),
            discord: discord::Timing::default(),
            unnamed: Duration::from_secs(5 * 60),
            lookup_retry: Duration::from_secs(30),
            tick: Duration::from_secs(1),
        }
    }
}

enum Input {
    Configure(Box<Config>),
    Ps5(ps5::Event),
    Discord(discord::Event),
    Found(String, Result<GameInfo, LookupError>),
    Log(Level, String),
    Quit,
}

pub struct Engine {
    input: Sender<Input>,
    shared: Arc<Mutex<Arc<Snapshot>>>,
}

/// Adds lines to the engine's log from elsewhere.
#[derive(Clone)]
pub struct Logger(Sender<Input>);

impl Logger {
    pub fn log(&self, level: Level, text: impl Into<String>) {
        let _ = self.0.send(Input::Log(level, text.into()));
    }
}

/// What the engine tells the user interface.
pub enum Notice<'a> {
    Changed,
    Log(&'a LogLine),
}

impl Engine {
    pub fn start(
        config: Config,
        timing: Timing,
        mut lookup: impl Lookup,
        presence: impl Presence,
        notify: impl Fn(Notice) + Send + 'static,
    ) -> Self {
        let (input, inputs) = mpsc::channel();
        let (targets, target_updates) = mpsc::channel();
        let (desired, desired_updates) = mpsc::channel();
        let (questions, asked) = mpsc::channel::<String>();
        let shared = Arc::new(Mutex::new(Arc::default()));

        let tx = input.clone();
        thread::spawn(move || {
            ps5::run(target_updates, timing.ps5, |event| {
                let _ = tx.send(Input::Ps5(event));
            });
        });
        let tx = input.clone();
        thread::spawn(move || {
            discord::run(desired_updates, timing.discord, presence, |event| {
                let _ = tx.send(Input::Discord(event));
            });
        });
        let tx = input.clone();
        thread::spawn(move || {
            for id in asked {
                let result = lookup.lookup(&id);
                let _ = tx.send(Input::Found(id, result));
            }
        });

        let core = Core {
            config: Config::default(),
            timing,
            state: Snapshot::default(),
            last_message: Instant::now(),
            last_named: Instant::now(),
            changed: Instant::now(),
            retry: None,
            retry_delay: timing.lookup_retry,
            target: None,
            sent: None,
            shown: None,
            unnamed: false,
            targets,
            desired,
            questions,
            shared: shared.clone(),
            notify: Box::new(notify),
        };
        thread::spawn(move || core.run(config, inputs));
        Self { input, shared }
    }

    pub fn configure(&self, config: Config) {
        let _ = self.input.send(Input::Configure(Box::new(config)));
    }

    pub fn logger(&self) -> Logger {
        Logger(self.input.clone())
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.shared).clone()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Quit);
    }
}

fn lock(shared: &Mutex<Arc<Snapshot>>) -> MutexGuard<'_, Arc<Snapshot>> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Core {
    config: Config,
    timing: Timing,
    state: Snapshot,
    last_message: Instant,
    /// The last message that said what is running.
    last_named: Instant,
    /// When the current game or the home screen came up.
    changed: Instant,
    /// When to look the current title up again after a temporary failure.
    retry: Option<Instant>,
    retry_delay: Duration,
    target: ps5::Target,
    sent: Option<Desired>,
    /// The title Discord last confirmed.
    shown: Option<String>,
    /// The console's last message did not say what is running.
    unnamed: bool,
    targets: Sender<ps5::Target>,
    desired: Sender<Desired>,
    questions: Sender<String>,
    shared: Arc<Mutex<Arc<Snapshot>>>,
    notify: Box<dyn Fn(Notice) + Send>,
}

impl Core {
    fn run(mut self, config: Config, inputs: Receiver<Input>) {
        self.log(
            Level::Info,
            format!(
                "Version {} started on {} ({})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        );
        // Not a change the user made just now.
        self.config = Config {
            ps5_host: String::new(),
            ..config.clone()
        };
        self.configure(config);
        self.publish();
        loop {
            match inputs.recv_timeout(self.timing.tick) {
                Ok(Input::Configure(config)) => self.configure(*config),
                Ok(Input::Ps5(event)) => self.on_ps5(event),
                Ok(Input::Discord(event)) => self.on_discord(event),
                Ok(Input::Found(id, result)) => self.on_found(&id, result),
                Ok(Input::Log(level, text)) => self.log(level, text),
                Ok(Input::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => self.on_tick(),
            }
            self.publish();
        }
    }

    fn publish(&mut self) {
        let app_id = (self.config.share && valid_app_id(&self.config.discord_app_id))
            .then(|| self.config.discord_app_id.trim().to_owned());
        let home = self.state.game.as_ref().is_some_and(|g| g.id.is_none());
        let limit = Duration::from_secs(self.config.home_after);
        let expired = home && !limit.is_zero() && self.changed.elapsed() >= limit;
        if expired && !self.state.home_expired && self.config.show_idle {
            let text = "Nothing started for {}, so the home screen is no longer shown";
            self.log(Level::Info, text.replace("{}", &clock::span(limit)));
        }
        self.state.home_expired = expired;
        let shown = self.state.game.as_ref();
        let desired = Desired {
            app_id,
            activity: activity::build(shown.filter(|_| !self.state.home_expired), &self.config),
        };
        // The worker may be busy connecting, so don't wait for it to confirm.
        let known_app = self.sent.as_ref().and_then(|sent| sent.app_id.as_ref());
        if desired.app_id.is_none() {
            self.shown = None;
            self.state.discord = if self.config.share {
                DiscordStatus::NotConfigured
            } else {
                DiscordStatus::Paused
            };
        } else if known_app != desired.app_id.as_ref() {
            self.state.discord = DiscordStatus::Connecting;
        }
        if self.sent.as_ref() != Some(&desired) {
            let _ = self.desired.send(desired.clone());
            self.sent = Some(desired);
        }
        let mut shared = lock(&self.shared);
        if **shared == self.state {
            return;
        }
        *shared = Arc::new(self.state.clone());
        drop(shared);
        (self.notify)(Notice::Changed);
    }

    fn log(&mut self, level: Level, text: impl Into<String>) {
        let line = LogLine {
            at: SystemTime::now(),
            level,
            text: text.into(),
        };
        (self.notify)(Notice::Log(&line));
        if self.state.log.len() == LOG_LINES {
            self.state.log.pop_front();
        }
        self.state.log.push_back(line);
    }

    fn configure(&mut self, config: Config) {
        let target = ps5::target(&config.ps5_host, config.ps5_port);
        let renamed = config.games != self.config.games;
        let old = std::mem::replace(&mut self.config, config);
        if old.share != self.config.share {
            let state = if self.config.share { "on" } else { "off" };
            self.log(Level::Info, format!("Sharing on Discord turned {state}"));
        }
        let changes = changes(&old, &self.config);
        if !changes.is_empty() {
            let text = format!("Settings changed: {}", changes.join(", "));
            self.log(Level::Info, text);
        }
        if target != self.target {
            if let Some((host, port)) = &target {
                let text = format!("Looking for the PS5 at {host}, port {port}");
                self.log(Level::Info, text);
            }
            self.state.game = None;
            self.last_message = Instant::now();
            self.state.ps5 = if target.is_some() {
                Ps5Status::Connecting
            } else {
                Ps5Status::NotConfigured
            };
            let _ = self.targets.send(target.clone());
            self.target = target;
        }
        if renamed {
            self.identify();
        }
    }

    fn on_ps5(&mut self, event: ps5::Event) {
        if self.target.is_none() {
            return;
        }
        match event {
            // Keeps the last state readable between attempts.
            ps5::Event::Connecting => {
                if self.state.ps5 == Ps5Status::Online {
                    self.state.ps5 = Ps5Status::Connecting;
                }
            }
            // A console in rest mode may accept connections all night.
            ps5::Event::Connected if self.state.ps5 == Ps5Status::Silent => {}
            ps5::Event::Connected => {
                self.state.ps5 = Ps5Status::Waiting;
                self.log(Level::Info, "Connected to the PS5");
            }
            ps5::Event::Disconnected(loss) => {
                let status = match loss {
                    Loss::Refused => Ps5Status::NoServer,
                    Loss::Unreachable(_) if self.is_away() => Ps5Status::Off,
                    Loss::Dropped(_) if self.is_away() => Ps5Status::Silent,
                    _ => Ps5Status::Offline(loss.clone()),
                };
                if self.state.ps5 != status {
                    // `lose` has its own words for these.
                    if !matches!(status, Ps5Status::Off | Ps5Status::Silent) {
                        self.log(Level::Warning, loss.to_string());
                    }
                    self.lose(status);
                }
            }
            ps5::Event::Message(message) => {
                if self.state.ps5 == Ps5Status::Silent {
                    self.log(Level::Info, "The PS5 is back");
                }
                self.state.ps5 = Ps5Status::Online;
                self.last_message = Instant::now();
                match message {
                    Message::Idle => self.play(None),
                    Message::Title(id) => self.play(Some(id)),
                    Message::Unknown if self.unnamed => {}
                    Message::Unknown => {
                        self.unnamed = true;
                        self.log(Level::Detail, "The PS5 can't name the title right now");
                    }
                }
            }
        }
    }

    fn lose(&mut self, status: Ps5Status) {
        if self.state.ps5 == status {
            return;
        }
        match status {
            Ps5Status::Off => self.log(Level::Info, "The PS5 is off or out of reach"),
            Ps5Status::Silent => self.log(
                Level::Info,
                "The PS5 has gone quiet. It may be in rest mode",
            ),
            _ => {}
        }
        self.state.ps5 = status;
    }

    fn is_away(&self) -> bool {
        self.last_message.elapsed() >= Duration::from_secs(self.config.off_after)
    }

    fn play(&mut self, id: Option<String>) {
        self.last_named = Instant::now();
        self.unnamed = false;
        if self.state.game.as_ref().is_some_and(|game| game.id == id) {
            return;
        }
        self.log_end(Instant::now());
        let text = match &id {
            Some(id) => format!("Now running {id}"),
            None => "On the home screen".into(),
        };
        self.log(Level::Info, text);
        self.changed = Instant::now();
        self.state.game = Some(Game {
            id,
            since: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            info: None,
        });
        self.identify();
    }

    fn log_end(&mut self, at: Instant) {
        if let Some(game) = self.state.game.as_ref().filter(|game| game.id.is_some()) {
            let time = clock::span(at.saturating_duration_since(self.changed));
            let text = format!("{} ended after {time}", game.title());
            self.log(Level::Info, text);
        }
    }

    fn identify(&mut self) {
        self.retry = None;
        self.retry_delay = self.timing.lookup_retry;
        let Some(game) = &mut self.state.game else {
            return;
        };
        let Some(id) = game.id.clone() else { return };
        game.info = self.config.games.get(&id).cloned();
        match &game.info {
            Some(info) => {
                let text = format!("{id} is {}, as you named it", info.name);
                self.log(Level::Info, text);
            }
            None => self.ask(id),
        }
    }

    fn ask(&mut self, id: String) {
        self.log(Level::Detail, format!("Looking up {id}"));
        let _ = self.questions.send(id);
    }

    fn on_found(&mut self, id: &str, result: Result<GameInfo, LookupError>) {
        let current = self
            .state
            .game
            .as_mut()
            .filter(|game| game.id.as_deref() == Some(id) && game.info.is_none());
        let Some(game) = current else { return };
        match result {
            Ok(info) => {
                let text = format!("{id} is {}", info.name);
                let has_cover = info.image.is_some();
                game.info = Some(info);
                self.log(Level::Info, text);
                if !has_cover {
                    self.log(Level::Detail, format!("No cover found for {id}"));
                }
            }
            Err(LookupError::NotFound) => {
                self.log(Level::Warning, format!("No name found for {id}"));
            }
            Err(LookupError::Temporary(error)) => {
                let wait = clock::span(self.retry_delay);
                let text = format!("Looking up {id} failed, trying again in {wait}: {error}");
                self.log(Level::Warning, text);
                self.retry = Some(Instant::now() + self.retry_delay);
                self.retry_delay = (self.retry_delay * 2).min(self.timing.lookup_retry * 20);
            }
        }
    }

    fn on_discord(&mut self, event: discord::Event) {
        if self.sent.as_ref().is_none_or(|sent| sent.app_id.is_none()) {
            return;
        }
        let (status, shown) = match event {
            discord::Event::Connected { user, shown } => (DiscordStatus::Connected(user), shown),
            discord::Event::Failed(error) => (DiscordStatus::Failed(error), None),
        };
        if status != self.state.discord {
            match &status {
                DiscordStatus::Connected(user) => {
                    self.log(Level::Info, format!("Connected to Discord as {user}"));
                }
                DiscordStatus::Failed(error @ PresenceError::Unavailable(_)) => {
                    self.log(Level::Warning, error.to_string());
                }
                DiscordStatus::Failed(error) => self.log(Level::Error, error.to_string()),
                _ => {}
            }
        }
        let connected = matches!(status, DiscordStatus::Connected(_));
        self.state.discord = status;
        if shown != self.shown {
            if connected {
                let text = match &shown {
                    Some(title) => format!("Discord shows {title}"),
                    None => "Discord shows nothing".into(),
                };
                self.log(Level::Detail, text);
            }
            self.shown = shown;
        }
    }

    fn on_tick(&mut self) {
        if self.retry.is_some_and(|at| at <= Instant::now()) {
            self.retry = None;
            if let Some(id) = self.state.game.as_ref().and_then(|game| game.id.clone()) {
                self.ask(id);
            }
        }
        let away = self.is_away();
        if away {
            match &self.state.ps5 {
                Ps5Status::Offline(Loss::Unreachable(_)) => self.lose(Ps5Status::Off),
                Ps5Status::Offline(Loss::Dropped(_)) | Ps5Status::Online => {
                    self.lose(Ps5Status::Silent);
                }
                _ => {}
            }
        }
        if self.state.game.is_none() {
            return;
        }
        if away {
            // The silence since then was not spent playing.
            self.log_end(self.last_message);
            self.state.game = None;
            self.log(
                Level::Info,
                "The PS5 stopped answering, so nothing is shown on Discord",
            );
        } else if self.last_named.elapsed() >= self.timing.unnamed {
            self.log_end(self.last_named);
            self.state.game = None;
            self.log(
                Level::Warning,
                "The PS5 can't tell what is running, so nothing is shown on Discord",
            );
        }
    }
}

/// Everything but the address and sharing, which have lines of their own.
fn changes(old: &Config, new: &Config) -> Vec<&'static str> {
    [
        (
            old.discord_app_id != new.discord_app_id,
            "Discord application ID",
        ),
        (old.show_button != new.show_button, "View game button"),
        (old.show_idle != new.show_idle, "showing the home screen"),
        (
            old.off_after != new.off_after,
            "time until a quiet PS5 is cleared",
        ),
        (
            old.home_after != new.home_after,
            "time until the home screen is hidden",
        ),
        (
            old.close_to_tray != new.close_to_tray,
            "running in the background",
        ),
        (
            old.check_updates != new.check_updates,
            "looking for updates",
        ),
        (old.games != new.games, "names and covers"),
    ]
    .into_iter()
    .filter_map(|(changed, name)| changed.then_some(name))
    .collect()
}
