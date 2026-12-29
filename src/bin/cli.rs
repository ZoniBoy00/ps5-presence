//! Runs without a window, for servers and scripts.

use std::{path::PathBuf, process::ExitCode, sync::mpsc, time::SystemTime};

use clap::Parser;
use ps5_presence::{
    clock,
    config::{self, Config, InstanceLock, valid_app_id},
    discord::Ipc,
    engine::{Engine, Notice, Timing},
    log::{self, Level, LogFile},
    lookup::OnlineLookup,
    update::{self, GitHub, Updater},
};

/// The exit code of `--check-update` when there is one.
const UPDATE_AVAILABLE: u8 = 10;

/// Show the game running on your PS5 as Discord Rich Presence.
///
/// Settings come from the same file as the desktop app; options override them
/// for this run only.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Address of the PS5
    #[arg(long, env = "PS5_HOST")]
    ps5: Option<String>,
    /// Port of the console's Discord RPC server
    #[arg(long, env = "PS5_PORT")]
    port: Option<u16>,
    /// Discord application ID
    #[arg(long, env = "DISCORD_APP_ID")]
    app_id: Option<String>,
    /// Settings file
    #[arg(long, env = "PS5_PRESENCE_CONFIG")]
    config: Option<PathBuf>,
    /// Store the resulting settings and exit
    #[arg(long)]
    save: bool,
    /// Look for a newer version and exit: 0 is up to date, 10 is an update,
    /// 1 is a failed check
    #[arg(long)]
    check_update: bool,
    /// Print details too, such as lookups. The log file always has them
    #[arg(long, short)]
    verbose: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    // Needs no settings and may run next to the desktop app.
    if args.check_update {
        return check_update();
    }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn check_update() -> ExitCode {
    let path = config::update_path();
    let status = update::check_once(update::current(), path.as_deref(), &mut GitHub::default());
    if let Some(error) = &status.error {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    println!("{}", status.text(SystemTime::now()));
    if let Some(version) = status.available() {
        println!("{}", update::download_url(version));
        return ExitCode::from(UPDATE_AVAILABLE);
    }
    ExitCode::SUCCESS
}

fn run(args: Args) -> Result<(), String> {
    let path = args.config.unwrap_or_else(config::default_path);
    let mut config = Config::load(&path)?;
    if let Some(host) = args.ps5 {
        config.ps5_host = host;
    }
    if let Some(port) = args.port {
        config.ps5_port = port;
    }
    if let Some(app_id) = args.app_id {
        config.discord_app_id = app_id;
    }
    if config.ps5_host.trim().is_empty() {
        return Err("no PS5 address, pass --ps5 <address>".into());
    }
    if !valid_app_id(&config.discord_app_id) {
        return Err("no valid Discord application ID, pass --app-id <17 to 20 digits>".into());
    }
    if args.save {
        config.save(&path)?;
        println!("Saved {}", path.display());
        return Ok(());
    }

    let _lock = InstanceLock::acquire(&path)
        .map_err(|e| format!("can't create the lock file: {e}"))?
        .ok_or("already running")?;
    let check_updates = config.check_updates;
    let log_path = log::path(&path);
    println!("The log is also written to {}", log_path.display());
    let file = LogFile::new(log_path);
    // Nothing is ever sent: the engine drops the sender only if it dies.
    let (alive, ended) = mpsc::channel::<()>();
    let engine = Engine::start(
        config,
        Timing::default(),
        OnlineLookup::new(config::cache_path()),
        Ipc::default(),
        move |notice| {
            let _ = &alive;
            if let Notice::Log(line) = notice {
                let _ = file.write(line);
                if args.verbose || line.level != Level::Detail {
                    println!("{} {}", clock::time(line.at), line.text);
                }
            }
        },
    );
    let logger = engine.logger();
    let _updater = Updater::start(
        update::current(),
        check_updates,
        update::Timing::default(),
        config::update_path(),
        GitHub::default(),
        move |notice| {
            if let update::Notice::Log(level, text) = notice {
                logger.log(level, text);
            }
        },
    );
    let _ = ended.recv();
    Err("the engine stopped unexpectedly".into())
}
