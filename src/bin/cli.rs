//! Runs without a window, for servers and scripts.

use std::{path::PathBuf, process::ExitCode, sync::mpsc};

use clap::Parser;
use ps5_presence::{
    config::{self, Config, InstanceLock, valid_app_id},
    discord::Ipc,
    engine::{Engine, Notice, Timing},
    lookup::OnlineLookup,
};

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
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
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
    println!("Following {}:{}", config.ps5_host, config.ps5_port);
    // Nothing is ever sent: the engine drops the sender only if it dies.
    let (alive, ended) = mpsc::channel::<()>();
    let _engine = Engine::start(
        config,
        Timing::default(),
        OnlineLookup::new(config::cache_path()),
        Ipc::default(),
        move |notice| {
            let _ = &alive;
            if let Notice::Log(line) = notice {
                println!("{}", line.text);
            }
        },
    );
    let _ = ended.recv();
    Err("the engine stopped unexpectedly".into())
}
