//! Finds out whether a newer version has been released. Installs nothing.

use std::{
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{clock, config::write_atomic, log::Level, lookup};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Leaves out drafts and pre-releases.
const LATEST: &str = "https://api.github.com/repos/ZoniBoy00/ps5-presence/releases/latest";

/// The version of this program.
pub fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo checks the version")
}

// Made from the version alone, so no answer can lead to another site.
pub fn download_url(version: &Version) -> String {
    format!("{REPOSITORY}/releases/tag/v{version}")
}

pub fn changes_url(version: &Version) -> String {
    format!("{REPOSITORY}/blob/v{version}/CHANGELOG.md")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    Unreachable(String),
    /// Too many requests from this address in an hour.
    Limited,
    Unexpected(String),
}

impl CheckError {
    fn summary(&self) -> &'static str {
        match self {
            Self::Unreachable(_) => "Can't reach GitHub.",
            Self::Limited => "GitHub takes no more requests from this network for now.",
            Self::Unexpected(_) => "GitHub's answer was not understood.",
        }
    }
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.summary())?;
        match self {
            Self::Unreachable(detail) | Self::Unexpected(detail) => write!(f, " ({detail})"),
            Self::Limited => Ok(()),
        }
    }
}

pub trait Releases: Send + 'static {
    fn latest(&mut self) -> Result<Version, CheckError>;
}

pub struct GitHub {
    agent: ureq::Agent,
    url: String,
}

impl Default for GitHub {
    fn default() -> Self {
        Self {
            agent: lookup::agent(),
            url: LATEST.into(),
        }
    }
}

impl Releases for GitHub {
    fn latest(&mut self) -> Result<Version, CheckError> {
        let request = self.agent.get(&self.url);
        match request
            .header("Accept", "application/vnd.github+json")
            .call()
        {
            Ok(mut response) => match response.body_mut().read_to_string() {
                Ok(text) => parse(&text),
                Err(e) => Err(CheckError::Unreachable(e.to_string())),
            },
            Err(ureq::Error::StatusCode(403 | 429)) => Err(CheckError::Limited),
            Err(ureq::Error::StatusCode(code)) => {
                Err(CheckError::Unexpected(format!("status {code}")))
            }
            Err(e) => Err(CheckError::Unreachable(e.to_string())),
        }
    }
}

fn parse(text: &str) -> Result<Version, CheckError> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
    }
    let unexpected = |e: String| CheckError::Unexpected(e);
    let release: Release = serde_json::from_str(text).map_err(|e| unexpected(e.to_string()))?;
    let tag = &release.tag_name;
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .map_err(|e| unexpected(e.to_string()))?;
    if release.draft || release.prerelease || !version.pre.is_empty() {
        return Err(unexpected(format!("{version} is not a finished release")));
    }
    Ok(version)
}

/// The last answer, kept so that a restart neither asks again nor forgets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Known {
    /// Unix seconds.
    checked_at: u64,
    latest: Version,
}

impl Known {
    fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    fn at(&self) -> SystemTime {
        UNIX_EPOCH
            .checked_add(Duration::from_secs(self.checked_at))
            .unwrap_or(UNIX_EPOCH)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStatus {
    pub current: Version,
    pub checking: bool,
    /// Only after a check the user asked for.
    pub error: Option<CheckError>,
    known: Option<Known>,
}

impl UpdateStatus {
    fn new(current: Version, path: Option<&Path>) -> Self {
        // An answer from before this version was installed is out of date.
        let known = path
            .and_then(Known::load)
            .filter(|known| known.latest.cmp_precedence(&current) != Ordering::Less);
        Self {
            current,
            checking: false,
            error: None,
            known,
        }
    }

    /// The latest release, if it is newer than this program.
    pub fn available(&self) -> Option<&Version> {
        let latest = &self.known.as_ref()?.latest;
        (latest.cmp_precedence(&self.current) == Ordering::Greater).then_some(latest)
    }

    pub fn text(&self, now: SystemTime) -> String {
        let current = &self.current;
        if self.checking {
            return "Looking for updates…".into();
        }
        if let Some(error) = &self.error {
            let mut text = error.summary().to_owned();
            if let Some(known) = &self.known {
                text += &format!(" Last checked {}.", clock::when(known.at(), now));
            }
            return text;
        }
        let Some(known) = &self.known else {
            return format!("You have {current}.");
        };
        let latest = &known.latest;
        match latest.cmp_precedence(current) {
            Ordering::Greater => format!("{latest} is available. You have {current}."),
            Ordering::Less => format!("{current} is newer than the latest release, {latest}."),
            Ordering::Equal => format!(
                "{current} is the latest version. Checked {}.",
                clock::when(known.at(), now)
            ),
        }
    }

    fn finish(&mut self, result: Result<Version, CheckError>, asked: bool, path: Option<&Path>) {
        self.checking = false;
        match result {
            Ok(latest) => {
                let checked_at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let known = Known { checked_at, latest };
                if let Some(path) = path
                    && let Ok(json) = serde_json::to_vec_pretty(&known)
                {
                    // Losing it only costs another request.
                    let _ = write_atomic(path, &json);
                }
                self.known = Some(known);
                self.error = None;
            }
            // What was found before is still true.
            Err(error) => self.error = asked.then_some(error),
        }
    }
}

/// Asks once and waits for the answer.
pub fn check_once(
    current: Version,
    path: Option<&Path>,
    releases: &mut impl Releases,
) -> UpdateStatus {
    let mut status = UpdateStatus::new(current, path);
    status.finish(releases.latest(), true, path);
    status
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// From the start to the first check.
    pub first: Duration,
    pub every: Duration,
    /// After a failure.
    pub retry: Duration,
    /// The longest sleep. The time to check is a time of day, so that a computer
    /// that was asleep doesn't fall behind.
    pub tick: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(30),
            every: Duration::from_secs(24 * 3600),
            retry: Duration::from_secs(3600),
            tick: Duration::from_secs(60),
        }
    }
}

pub enum Notice {
    Changed,
    Log(Level, String),
}

enum Input {
    Check,
    Automatic(bool),
}

/// Checks in a thread of its own, which ends when this is dropped.
pub struct Updater {
    input: Sender<Input>,
    shared: Arc<Mutex<UpdateStatus>>,
}

impl Updater {
    pub fn start(
        current: Version,
        automatic: bool,
        timing: Timing,
        path: Option<PathBuf>,
        releases: impl Releases,
        notify: impl Fn(Notice) + Send + 'static,
    ) -> Self {
        let status = UpdateStatus::new(current, path.as_deref());
        let shared = Arc::new(Mutex::new(status));
        let (input, inputs) = mpsc::channel();
        let worker = Worker {
            timing,
            path,
            releases,
            notify,
            shared: shared.clone(),
            due: None,
            announced: None,
            failing: false,
        };
        thread::spawn(move || worker.run(automatic, inputs));
        Self { input, shared }
    }

    pub fn status(&self) -> UpdateStatus {
        lock(&self.shared).clone()
    }

    /// What the user's button does.
    pub fn check(&self) {
        let mut status = lock(&self.shared);
        if !status.checking {
            status.checking = true;
            let _ = self.input.send(Input::Check);
        }
    }

    pub fn set_automatic(&self, on: bool) {
        let _ = self.input.send(Input::Automatic(on));
    }
}

fn lock(shared: &Mutex<UpdateStatus>) -> MutexGuard<'_, UpdateStatus> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Worker<R, N> {
    timing: Timing,
    path: Option<PathBuf>,
    releases: R,
    notify: N,
    shared: Arc<Mutex<UpdateStatus>>,
    /// `None` while checking by itself is off.
    due: Option<SystemTime>,
    announced: Option<Version>,
    failing: bool,
}

impl<R: Releases, N: Fn(Notice)> Worker<R, N> {
    fn run(mut self, automatic: bool, inputs: Receiver<Input>) {
        self.announce();
        let mut automatic = automatic;
        self.schedule(automatic);
        loop {
            let now = SystemTime::now();
            // A clock that was set back must not put the check off for years.
            let limit = self.timing.every.max(self.timing.first);
            if self.due.is_some_and(|due| due > now + limit) {
                self.due = Some(now);
            }
            let wait = self.due.map_or(self.timing.tick, |due| {
                due.duration_since(now)
                    .unwrap_or_default()
                    .min(self.timing.tick)
            });
            let asked = match inputs.recv_timeout(wait) {
                Ok(Input::Check) => true,
                Ok(Input::Automatic(on)) => {
                    if on != automatic {
                        automatic = on;
                        self.schedule(on);
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    if self.due.is_none_or(|due| due > SystemTime::now()) {
                        continue;
                    }
                    false
                }
            };
            let failed = self.check(asked);
            let next = if failed {
                self.timing.retry
            } else {
                self.timing.every
            };
            self.due = automatic.then(|| SystemTime::now() + next);
        }
    }

    fn schedule(&mut self, automatic: bool) {
        let now = SystemTime::now();
        let checked = lock(&self.shared).known.as_ref().map(Known::at);
        self.due = automatic.then(|| {
            let soon = now + self.timing.first;
            checked
                .filter(|&at| at <= now)
                .map_or(soon, |at| soon.max(at + self.timing.every))
        });
    }

    /// Returns whether it failed.
    fn check(&mut self, asked: bool) -> bool {
        lock(&self.shared).checking = true;
        (self.notify)(Notice::Changed);
        let result = self.releases.latest();
        let error = result.as_ref().err().map(CheckError::to_string);
        lock(&self.shared).finish(result, asked, self.path.as_deref());
        let failed = error.is_some();
        match error {
            // Without a network this would come every hour.
            Some(error) if asked || !self.failing => {
                let text = format!("Looking for updates failed. {error}");
                (self.notify)(Notice::Log(Level::Detail, text));
            }
            Some(_) => {}
            None => {
                let text = lock(&self.shared).text(SystemTime::now());
                (self.notify)(Notice::Log(Level::Detail, text));
                self.announce();
            }
        }
        self.failing = failed;
        (self.notify)(Notice::Changed);
        failed
    }

    /// Mentions every new version once.
    fn announce(&mut self) {
        let available = lock(&self.shared).available().cloned();
        if let Some(version) = available
            && self.announced.as_ref() != Some(&version)
        {
            let text = format!("{version} is available: {}", download_url(&version));
            (self.notify)(Notice::Log(Level::Info, text));
            self.announced = Some(version);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::Instant,
    };

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn known(latest: &str, ago: u64) -> Option<Known> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        Some(Known {
            checked_at: now.as_secs() - ago,
            latest: version(latest),
        })
    }

    fn status(current: &str, known: Option<Known>) -> UpdateStatus {
        UpdateStatus {
            current: version(current),
            checking: false,
            error: None,
            known,
        }
    }

    #[test]
    fn has_a_text_for_every_state() {
        let day = 24 * 3600;
        let now = SystemTime::now();
        let text = |status: &UpdateStatus| status.text(now);

        assert_eq!(text(&status("0.3.0", None)), "You have 0.3.0.");
        let latest = text(&status("0.3.0", known("0.3.0", 0)));
        assert!(latest.starts_with("0.3.0 is the latest version. Checked today at "));
        assert_eq!(
            text(&status("0.3.0", known("0.3.1", 0))),
            "0.3.1 is available. You have 0.3.0."
        );
        assert_eq!(
            text(&status("0.4.0", known("0.3.1", 0))),
            "0.4.0 is newer than the latest release, 0.3.1."
        );

        let mut failed = status("0.3.0", None);
        failed.error = Some(CheckError::Unreachable("dns".into()));
        assert_eq!(text(&failed), "Can't reach GitHub.");
        failed.known = known("0.3.0", 10 * day);
        assert!(text(&failed).starts_with("Can't reach GitHub. Last checked on "));
        failed.error = Some(CheckError::Limited);
        assert!(text(&failed).starts_with("GitHub takes no more requests"));
        failed.checking = true;
        assert_eq!(text(&failed), "Looking for updates…");
    }

    #[test]
    fn compares_versions_as_versions() {
        let available = |current, latest| status(current, known(latest, 0)).available().is_some();
        assert!(available("0.9.0", "0.10.0"));
        assert!(!available("0.10.0", "0.9.0"));
        assert!(!available("0.3.0", "0.3.0"));
        assert!(!available("0.3.0+local", "0.3.0"));
        assert!(available("0.3.0-beta.1", "0.3.0"));
    }

    #[test]
    fn reads_only_finished_releases() {
        assert_eq!(parse(r#"{"tag_name":"v0.10.0"}"#), Ok(version("0.10.0")));
        for text in [
            "<html>",
            "{}",
            r#"{"tag_name":"nightly"}"#,
            r#"{"tag_name":"v0.4.0-beta.1"}"#,
            r#"{"tag_name":"v0.4.0","prerelease":true}"#,
            r#"{"tag_name":"v0.4.0","draft":true}"#,
        ] {
            let result = parse(text);
            assert!(matches!(result, Err(CheckError::Unexpected(_))), "{text}");
        }
    }

    /// Answers one request.
    fn server(status: &str, body: &str) -> GitHub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let length = body.len();
        let answer = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n{body}");
        thread::spawn(move || {
            let mut client = listener.accept().unwrap().0;
            let _ = client.read(&mut [0; 4096]);
            let _ = client.write_all(answer.as_bytes());
        });
        GitHub {
            url,
            ..GitHub::default()
        }
    }

    #[test]
    fn tells_failures_apart() {
        let mut github = server("200 OK", r#"{"tag_name":"v0.3.1"}"#);
        assert_eq!(github.latest(), Ok(version("0.3.1")));
        for code in ["403 Forbidden", "429 Too Many Requests"] {
            assert_eq!(server(code, "").latest(), Err(CheckError::Limited));
        }
        let error = server("500 Internal Server Error", "").latest();
        assert_eq!(error, Err(CheckError::Unexpected("status 500".into())));

        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let mut nobody = GitHub {
            url,
            ..GitHub::default()
        };
        assert!(matches!(nobody.latest(), Err(CheckError::Unreachable(_))));
    }

    #[test]
    #[ignore = "asks GitHub"]
    fn live_an_old_version_finds_the_latest_release() {
        let status = check_once(version("0.1.0"), None, &mut GitHub::default());
        assert!(status.available().is_some(), "{status:?}");
    }

    #[derive(Clone)]
    struct Fake(Arc<Mutex<(usize, Result<Version, CheckError>)>>);

    impl Fake {
        fn new(latest: &str) -> Self {
            Self(Arc::new(Mutex::new((0, Ok(version(latest))))))
        }

        fn asked(&self) -> usize {
            self.0.lock().unwrap().0
        }

        fn answer(&self, result: Result<Version, CheckError>) {
            self.0.lock().unwrap().1 = result;
        }
    }

    impl Releases for Fake {
        fn latest(&mut self) -> Result<Version, CheckError> {
            let mut state = self.0.lock().unwrap();
            state.0 += 1;
            state.1.clone()
        }
    }

    const MS: fn(u64) -> Duration = Duration::from_millis;

    type Log = Arc<Mutex<Vec<String>>>;

    fn start(automatic: bool, path: Option<PathBuf>, fake: &Fake) -> (Updater, Log) {
        let timing = Timing {
            first: MS(20),
            every: Duration::from_secs(3600),
            retry: MS(50),
            tick: MS(20),
        };
        let log = Log::default();
        let lines = log.clone();
        let notify = move |notice| {
            if let Notice::Log(_, text) = notice {
                lines.lock().unwrap().push(text);
            }
        };
        let current = version("0.3.0");
        let updater = Updater::start(current, automatic, timing, path, fake.clone(), notify);
        (updater, log)
    }

    #[track_caller]
    fn eventually(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "never happened");
            thread::sleep(MS(5));
        }
    }

    #[test]
    fn asks_only_when_told_to_while_off() {
        let fake = Fake::new("0.3.1");
        let (updater, _) = start(false, None, &fake);
        thread::sleep(MS(200));
        assert_eq!(fake.asked(), 0);
        updater.check();
        eventually(|| updater.status().available().is_some());
        thread::sleep(MS(200));
        assert_eq!(fake.asked(), 1);
        updater.set_automatic(true);
        updater.set_automatic(false);
        thread::sleep(MS(200));
        assert_eq!(fake.asked(), 1);
    }

    #[test]
    fn a_failure_is_only_told_to_those_who_asked() {
        let fake = Fake::new("0.3.1");
        fake.answer(Err(CheckError::Limited));
        let (updater, log) = start(true, None, &fake);
        eventually(|| fake.asked() >= 3);
        assert_eq!(updater.status().error, None);
        assert_eq!(log.lock().unwrap().len(), 1, "repeats itself");
        // A retry may be under way, and then the button does nothing.
        eventually(|| {
            updater.check();
            updater.status().error == Some(CheckError::Limited)
        });
        fake.answer(Ok(version("0.3.1")));
        eventually(|| updater.status().available().is_some());
        assert_eq!(updater.status().error, None);
    }

    #[test]
    fn a_restart_remembers_the_answer() {
        let name = format!("ps5-presence-update-{}.json", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_file(&path);
        let fake = Fake::new("0.3.1");
        let (first, log) = start(true, Some(path.clone()), &fake);
        eventually(|| log.lock().unwrap().len() == 2);
        drop(first);

        let (second, log) = start(true, Some(path.clone()), &fake);
        assert_eq!(second.status().available(), Some(&version("0.3.1")));
        eventually(|| log.lock().unwrap().len() == 1);
        thread::sleep(MS(200));
        assert_eq!(fake.asked(), 1, "asked again");
        assert!(log.lock().unwrap()[0].starts_with("0.3.1 is available: https://github.com/"));
        drop(second);

        // As after installing 0.3.0 by hand, with an answer from the version before.
        fs::write(&path, serde_json::to_vec(&known("0.2.1", 60)).unwrap()).unwrap();
        assert_eq!(
            UpdateStatus::new(version("0.3.0"), Some(&path)).text(SystemTime::now()),
            "You have 0.3.0."
        );
        let (third, _) = start(true, Some(path.clone()), &fake);
        // Set only after the file has been written.
        eventually(|| third.status().available().is_some());
        assert_eq!(fake.asked(), 2);
        drop(third);

        // A date in the future says nothing about when to ask.
        let mut future = known("0.3.0", 0).unwrap();
        future.checked_at += 1_000_000;
        fs::write(&path, serde_json::to_vec(&future).unwrap()).unwrap();
        let (_fourth, _) = start(true, Some(path.clone()), &fake);
        eventually(|| fake.asked() == 3);
        eventually(|| Known::load(&path).is_some_and(|known| known.latest == version("0.3.1")));
        fs::remove_file(&path).unwrap();
    }
}
