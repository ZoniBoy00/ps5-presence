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
    config::{Config, valid_app_id},
    discord::{self, Desired, Presence, PresenceError},
    lookup::{GameInfo, Lookup, LookupError},
    ps5::{self, Message},
};

const LOG_LINES: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Ps5Status {
    #[default]
    NotConfigured,
    Connecting,
    /// Connected, but the console has not sent anything yet.
    Waiting,
    Online,
    Offline(String),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub at: SystemTime,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub ps5: Ps5Status,
    pub discord: DiscordStatus,
    pub game: Option<Game>,
    pub log: VecDeque<LogLine>,
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub ps5: ps5::Timing,
    pub discord: discord::Timing,
    /// How long a game stays up after the last sign of life. A console coming
    /// back within this time keeps its elapsed time.
    pub grace: Duration,
    pub lookup_retry: Duration,
    pub tick: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            ps5: ps5::Timing::default(),
            discord: discord::Timing::default(),
            grace: Duration::from_secs(60),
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
    Quit,
}

pub struct Engine {
    input: Sender<Input>,
    shared: Arc<Mutex<Arc<Snapshot>>>,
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
            retry: None,
            retry_delay: timing.lookup_retry,
            target: None,
            sent: None,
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
    /// When to look the current title up again after a temporary failure.
    retry: Option<Instant>,
    retry_delay: Duration,
    target: ps5::Target,
    sent: Option<Desired>,
    targets: Sender<ps5::Target>,
    desired: Sender<Desired>,
    questions: Sender<String>,
    shared: Arc<Mutex<Arc<Snapshot>>>,
    notify: Box<dyn Fn(Notice) + Send>,
}

impl Core {
    fn run(mut self, config: Config, inputs: Receiver<Input>) {
        self.configure(config);
        self.publish();
        loop {
            match inputs.recv_timeout(self.timing.tick) {
                Ok(Input::Configure(config)) => self.configure(*config),
                Ok(Input::Ps5(event)) => self.on_ps5(event),
                Ok(Input::Discord(event)) => self.on_discord(event),
                Ok(Input::Found(id, result)) => self.on_found(&id, result),
                Ok(Input::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => self.on_tick(),
            }
            self.publish();
        }
    }

    fn publish(&mut self) {
        let app_id = (self.config.share && valid_app_id(&self.config.discord_app_id))
            .then(|| self.config.discord_app_id.trim().to_owned());
        let desired = Desired {
            app_id,
            activity: activity::build(self.state.game.as_ref(), &self.config),
        };
        // The worker may be busy connecting, so don't wait for it to confirm.
        let known_app = self.sent.as_ref().and_then(|sent| sent.app_id.as_ref());
        if desired.app_id.is_none() {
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

    fn log(&mut self, text: impl Into<String>) {
        let line = LogLine {
            at: SystemTime::now(),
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
        self.config = config;
        if target != self.target {
            self.state.game = None;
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
            // Keeps the last error readable between attempts.
            ps5::Event::Connecting => {
                if !matches!(self.state.ps5, Ps5Status::Offline(_)) {
                    self.state.ps5 = Ps5Status::Connecting;
                }
            }
            ps5::Event::Connected => {
                self.state.ps5 = Ps5Status::Waiting;
                self.log("Connected to the PS5");
            }
            ps5::Event::Disconnected(error) => {
                let status = Ps5Status::Offline(error.clone());
                if self.state.ps5 != status {
                    self.log(error);
                    self.state.ps5 = status;
                }
            }
            ps5::Event::Message(message) => {
                self.state.ps5 = Ps5Status::Online;
                self.last_message = Instant::now();
                match message {
                    Message::Idle => self.play(None),
                    Message::Title(id) => self.play(Some(id)),
                    Message::Unknown => {}
                }
            }
        }
    }

    fn play(&mut self, id: Option<String>) {
        if self.state.game.as_ref().is_some_and(|game| game.id == id) {
            return;
        }
        self.log(match &id {
            Some(id) => format!("Now running {id}"),
            None => "No game running".into(),
        });
        self.state.game = Some(Game {
            id,
            since: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            info: None,
        });
        self.identify();
    }

    fn identify(&mut self) {
        self.retry = None;
        self.retry_delay = self.timing.lookup_retry;
        let Some(game) = &mut self.state.game else {
            return;
        };
        let Some(id) = &game.id else { return };
        game.info = self.config.games.get(id).cloned();
        if game.info.is_none() {
            let _ = self.questions.send(id.clone());
        }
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
                game.info = Some(info);
                self.log(text);
            }
            Err(LookupError::NotFound) => self.log(format!("No name found for {id}")),
            Err(LookupError::Temporary(error)) => {
                self.log(format!("Looking up {id} failed: {error}"));
                self.retry = Some(Instant::now() + self.retry_delay);
                self.retry_delay = (self.retry_delay * 2).min(self.timing.lookup_retry * 20);
            }
        }
    }

    fn on_discord(&mut self, event: discord::Event) {
        if self.sent.as_ref().is_none_or(|sent| sent.app_id.is_none()) {
            return;
        }
        let status = match event {
            discord::Event::Connected(user) => DiscordStatus::Connected(user),
            discord::Event::Failed(error) => DiscordStatus::Failed(error),
        };
        if status == self.state.discord {
            return;
        }
        match &status {
            DiscordStatus::Connected(user) => self.log(format!("Connected to Discord as {user}")),
            DiscordStatus::Failed(error) => self.log(error.to_string()),
            _ => {}
        }
        self.state.discord = status;
    }

    fn on_tick(&mut self) {
        if self.retry.is_some_and(|at| at <= Instant::now()) {
            self.retry = None;
            if let Some(id) = self.state.game.as_ref().and_then(|game| game.id.clone()) {
                let _ = self.questions.send(id);
            }
        }
        if self.state.game.is_some() && self.last_message.elapsed() > self.timing.grace {
            self.state.game = None;
            self.log("The PS5 is gone, presence cleared");
        }
    }
}
