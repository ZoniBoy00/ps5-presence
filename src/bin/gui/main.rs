//! The desktop app: a window over the engine, and a tray icon where available.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cover;
#[cfg_attr(not(any(windows, target_os = "macos")), path = "no_tray.rs")]
mod tray;

use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use clap::Parser;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, ViewportCommand, vec2};
use ps5_presence::{
    activity::Game,
    config::{self, Config, InstanceLock, valid_app_id},
    discord::{Ipc, PresenceError},
    engine::{DiscordStatus, Engine, Ps5Status, Snapshot, Timing},
    lookup::{GameInfo, OnlineLookup, Platform, STORE_KIND},
};

use cover::Cover;

const NAME: &str = "PS5 Presence";
const ICON: &[u8] = include_bytes!("../../../assets/icon.png");

const BACKGROUND: Color32 = Color32::from_rgb(17, 19, 26);
const SURFACE: Color32 = Color32::from_rgb(28, 31, 41);
const FIELD: Color32 = Color32::from_rgb(11, 12, 17);
const TEXT: Color32 = Color32::from_rgb(232, 235, 242);
const MUTED: Color32 = Color32::from_rgb(156, 163, 180);
const ACCENT: Color32 = Color32::from_rgb(46, 111, 242);
const GOOD: Color32 = Color32::from_rgb(74, 201, 126);
const BUSY: Color32 = Color32::from_rgb(240, 180, 72);
const BAD: Color32 = Color32::from_rgb(244, 104, 104);

/// Show the game running on your PS5 as Discord Rich Presence.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Start without showing the window
    #[arg(long)]
    minimized: bool,
    /// Settings file
    #[arg(long)]
    config: Option<PathBuf>,
}

fn main() -> eframe::Result {
    let args = Args::parse();
    let path = args.config.unwrap_or_else(config::default_path);
    let lock = InstanceLock::acquire(&path);
    let blocked = match &lock {
        Ok(Some(_)) => None,
        Ok(None) if args.minimized => return Ok(()),
        Ok(None) => Some(format!("{NAME} is already running.")),
        Err(e) => Some(format!("Can't write to the settings folder: {e}")),
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([440.0, 560.0])
        .with_min_inner_size([380.0, 420.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON) {
        viewport = viewport.with_icon(icon);
    }
    if blocked.is_some() {
        viewport = viewport
            .with_inner_size([360.0, 140.0])
            .with_min_inner_size([360.0, 140.0]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        NAME,
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            Ok(match blocked {
                Some(message) => Box::new(Blocked(message)),
                None => Box::new(App::new(&cc.egui_ctx, path, args.minimized)),
            })
        }),
    )
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = SURFACE;
        visuals.extreme_bg_color = FIELD;
        visuals.override_text_color = Some(TEXT);
        visuals.hyperlink_color = Color32::from_rgb(122, 168, 255);
        visuals.selection.bg_fill = ACCENT;
        visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        for widget in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = CornerRadius::same(6);
        }
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(44, 48, 62);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(44, 48, 62);
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        for font in style.text_styles.values_mut() {
            font.size *= 1.1;
        }
        if let Some(small) = style.text_styles.get_mut(&egui::TextStyle::Small) {
            small.size = 12.0;
        }
    });
}

/// Shown instead of the app when it can't run.
struct Blocked(String);

impl eframe::App for Blocked {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(24.0);
                ui.label(&self.0);
                ui.add_space(8.0);
                if ui.button("Close").clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            });
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Now,
    Settings,
    Log,
}

/// Requests from the tray, which has no access to the app itself.
#[derive(Clone, Copy)]
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
enum Request {
    Show,
    Quit,
}

struct App {
    path: PathBuf,
    engine: Engine,
    config: Config,
    /// Edited in the settings tab until saved.
    draft: Config,
    message: Option<Result<String, String>>,
    tab: Tab,
    autostart: Option<auto_launch::AutoLaunch>,
    autostart_on: bool,
    rename: Option<(String, GameInfo)>,
    cover: Cover,
    requests: Receiver<Request>,
    tray: Option<tray::Tray>,
    hide_on_start: bool,
    quitting: bool,
}

impl App {
    fn new(ctx: &egui::Context, path: PathBuf, minimized: bool) -> Self {
        let (config, message) = match Config::load(&path) {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some(Err(error))),
        };
        let repaint = ctx.clone();
        let engine = Engine::start(
            config.clone(),
            Timing::default(),
            OnlineLookup::new(config::cache_path()),
            Ipc::default(),
            move |_| repaint.request_repaint(),
        );
        let (sender, requests) = mpsc::channel();
        let tray = tray::Tray::new(ctx, sender);
        let autostart = autostart();
        let ready = config.is_complete();
        Self {
            path,
            engine,
            draft: config.clone(),
            config,
            message,
            tab: if ready { Tab::Now } else { Tab::Settings },
            autostart_on: autostart
                .as_ref()
                .is_some_and(|a| a.is_enabled().unwrap_or(false)),
            autostart,
            rename: None,
            cover: Cover::new(ctx),
            requests,
            hide_on_start: minimized && ready && tray.is_some(),
            tray,
            quitting: false,
        }
    }

    fn apply(&mut self, config: Config) {
        self.message = Some(match config.save(&self.path) {
            Ok(()) => Ok("Saved".into()),
            Err(error) => Err(error),
        });
        self.engine.configure(config.clone());
        self.config = config;
    }

    fn now(&mut self, ui: &mut egui::Ui, state: &Snapshot) {
        card(ui, |ui| {
            let (color, text, hint) = ps5_status(&state.ps5);
            status(ui, "PS5", color, &text, hint);
            ui.add_space(2.0);
            let (color, text, hint) = discord_status(&state.discord);
            status(ui, "Discord", color, &text, hint);
        });

        card(ui, |ui| match &state.game {
            Some(game) => self.game(ui, game),
            None => {
                ui.label(RichText::new("Nothing to show yet").strong().size(17.0));
                ui.label(
                    RichText::new(if self.config.is_complete() {
                        "The current game appears here once the PS5 answers."
                    } else {
                        "Add your PS5's address and a Discord application ID in Settings."
                    })
                    .color(MUTED),
                );
            }
        });

        ui.horizontal(|ui| {
            let label = if self.config.share {
                "Pause sharing"
            } else {
                "Resume sharing"
            };
            if ui.button(label).clicked() {
                let mut config = self.config.clone();
                config.share = !config.share;
                self.draft.share = config.share;
                self.apply(config);
                self.message = self.message.take().filter(Result::is_err);
            }
            let hidden = state.game.as_ref().is_some_and(|game| game.id.is_none());
            if hidden && self.config.share && !self.config.show_idle {
                ui.label(RichText::new("The home screen is not shared").color(MUTED));
            }
        });
    }

    fn game(&mut self, ui: &mut egui::Ui, game: &Game) {
        ui.horizontal_top(|ui| {
            self.cover.show(ui, game.image());
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(game.title()).strong().size(18.0)).wrap());
                ui.label(RichText::new(game.subtitle()).color(MUTED));
                ui.label(RichText::new(elapsed(game.since)).color(GOOD));
                if let Some(url) = game.info.as_ref().and_then(|info| info.url.as_ref()) {
                    ui.hyperlink_to("View game", url);
                }
            });
        });
        let Some(id) = &game.id else { return };

        match &mut self.rename {
            Some((editing, info)) if editing == id => {
                ui.separator();
                field(ui, "Name", &mut info.name, "");
                let mut image = info.image.clone().unwrap_or_default();
                field(ui, "Cover address", &mut image, "https://…");
                info.image = Some(image.trim().to_owned()).filter(|url| !url.is_empty());
                kind_picker(ui, id, &mut info.kind);
                let valid = !info.name.trim().is_empty()
                    && info
                        .image
                        .as_ref()
                        .is_none_or(|url| url.starts_with("https://"));
                let (mut save, mut reset, mut cancel) = (false, false, false);
                ui.horizontal(|ui| {
                    save = ui.add_enabled(valid, primary("Save")).clicked();
                    reset = self.config.games.contains_key(id)
                        && ui.button("Use the original").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
                if save || reset {
                    let mut config = self.config.clone();
                    if save {
                        info.name = info.name.trim().to_owned();
                        config.games.insert(id.clone(), info.clone());
                    } else {
                        config.games.remove(id);
                    }
                    self.draft.games.clone_from(&config.games);
                    self.apply(config);
                }
                if save || reset || cancel {
                    self.rename = None;
                }
            }
            _ => {
                if ui.button("Change details").clicked() {
                    let info = game.info.clone().unwrap_or_default();
                    self.rename = Some((id.clone(), info));
                }
            }
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            field(ui, "PS5 address", &mut self.draft.ps5_host, "192.168.1.50");
            ui.label(
                RichText::new("Turn on the Discord RPC server in etaHEN or nexHEN first.")
                    .color(MUTED)
                    .small(),
            );
            ui.horizontal(|ui| {
                let label = ui.label("Port");
                ui.add(egui::DragValue::new(&mut self.draft.ps5_port).range(1..=65535))
                    .labelled_by(label.id);
            });
            ui.add_space(4.0);
            field(
                ui,
                "Discord application ID",
                &mut self.draft.discord_app_id,
                "17 to 20 digits",
            );
            let id = &self.draft.discord_app_id;
            if !id.trim().is_empty() && !valid_app_id(id) {
                ui.label(RichText::new("An application ID is 17 to 20 digits.").color(BAD));
            }
            ui.hyperlink_to(
                "Create an application and copy its ID",
                "https://discord.com/developers/applications",
            );
            ui.label(
                RichText::new("Friends see the application's name, so call it PlayStation 5.")
                    .color(MUTED)
                    .small(),
            );
        });
        card(ui, |ui| {
            let draft = &mut self.draft;
            ui.checkbox(&mut draft.show_button, "Add a View game button");
            ui.checkbox(&mut draft.show_idle, "Share the home screen too");
            if self.tray.is_some() {
                ui.checkbox(
                    &mut draft.close_to_tray,
                    "Keep running when the window closes",
                );
            }
            if let Some(autostart) = &self.autostart
                && ui
                    .checkbox(&mut self.autostart_on, "Start when I sign in")
                    .changed()
            {
                let result = if self.autostart_on {
                    autostart.enable()
                } else {
                    autostart.disable()
                };
                if let Err(e) = result {
                    self.autostart_on = !self.autostart_on;
                    self.message = Some(Err(format!("Can't change autostart: {e}")));
                }
            }
        });
        let changed = self.draft != self.config;
        if ui.add_enabled(changed, primary("Save settings")).clicked() {
            self.draft.ps5_host = self.draft.ps5_host.trim().to_owned();
            self.draft.discord_app_id = self.draft.discord_app_id.trim().to_owned();
            self.apply(self.draft.clone());
            if self.config.is_complete() && matches!(self.message, Some(Ok(_))) {
                self.message = None;
                self.tab = Tab::Now;
            }
        }
    }
}

impl eframe::App for App {
    // Unlike `ui`, this also runs while the window is hidden.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        for request in self.requests.try_iter() {
            match request {
                Request::Show => {
                    self.hide_on_start = false;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Request::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
        let closing = ctx.input(|input| input.viewport().close_requested());
        if closing && !self.quitting && self.tray.is_some() && self.config.close_to_tray {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        if let Some(tray) = &mut self.tray {
            tray.describe(self.engine.snapshot().game.as_ref());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if std::mem::take(&mut self.hide_on_start) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
        }
        let state = self.engine.snapshot();
        let frame = egui::Frame::new().fill(BACKGROUND).inner_margin(16);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (Tab::Now, "Now playing"),
                    (Tab::Settings, "Settings"),
                    (Tab::Log, "Log"),
                ] {
                    ui.selectable_value(&mut self.tab, tab, label);
                }
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .stick_to_bottom(self.tab == Tab::Log)
                .id_salt(self.tab as u8)
                .show(ui, |ui| {
                    match self.tab {
                        Tab::Now => self.now(ui, &state),
                        Tab::Settings => self.settings(ui),
                        Tab::Log => log(ui, &state),
                    }
                    match &self.message {
                        Some(Ok(text)) => ui.label(RichText::new(text).color(GOOD)),
                        Some(Err(text)) => ui.label(RichText::new(text).color(BAD)),
                        None => return,
                    };
                });
        });
        // The elapsed time and the log's ages are the only things that move.
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
}

fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(10)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        });
}

fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACCENT)
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    let label = ui.label(label);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .margin(Margin::symmetric(8, 6))
            .desired_width(f32::INFINITY),
    )
    .labelled_by(label.id);
}

/// `None` leaves the kind to the title ID.
fn kind_picker(ui: &mut egui::Ui, id: &str, kind: &mut Option<String>) {
    let default = Platform::of(id).label();
    ui.horizontal(|ui| {
        let label = ui.label("Type");
        egui::ComboBox::from_id_salt("kind")
            .selected_text(kind.as_deref().unwrap_or(default))
            .show_ui(ui, |ui| {
                ui.selectable_value(kind, None, default);
                for option in [Platform::Homebrew.label(), STORE_KIND] {
                    if option != default {
                        ui.selectable_value(kind, Some(option.to_owned()), option);
                    }
                }
            })
            .response
            .labelled_by(label.id);
    });
}

fn status(ui: &mut egui::Ui, name: &str, color: Color32, text: &str, hint: Option<&str>) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 20.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 5.0, color);
        ui.allocate_ui_with_layout(
            vec2(64.0, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(64.0);
                ui.label(RichText::new(name).strong());
            },
        );
        ui.add(egui::Label::new(text).wrap());
    });
    if let Some(hint) = hint {
        ui.label(RichText::new(hint).color(MUTED).small());
    }
}

fn ps5_status(status: &Ps5Status) -> (Color32, String, Option<&'static str>) {
    match status {
        Ps5Status::NotConfigured => (MUTED, "No address set".into(), None),
        Ps5Status::Connecting => (BUSY, "Connecting…".into(), None),
        Ps5Status::Waiting => (
            BUSY,
            "Connected, waiting for data…".into(),
            Some(
                "This can take 20 seconds. If it stays, close other clients: etaHEN serves one at a time.",
            ),
        ),
        Ps5Status::Online => (GOOD, "Connected".into(), None),
        Ps5Status::Offline(error) => (BAD, error.clone(), Some("Trying again every few seconds.")),
    }
}

fn discord_status(status: &DiscordStatus) -> (Color32, String, Option<&'static str>) {
    match status {
        DiscordStatus::NotConfigured => (MUTED, "No application ID set".into(), None),
        DiscordStatus::Paused => (MUTED, "Sharing is paused".into(), None),
        DiscordStatus::Connecting => (BUSY, "Connecting…".into(), None),
        DiscordStatus::Connected(user) => (GOOD, format!("Connected as {user}"), None),
        DiscordStatus::Failed(PresenceError::Unavailable(error)) => (
            BAD,
            error.clone(),
            Some("The desktop app has to run on this computer. Trying again every few seconds."),
        ),
        DiscordStatus::Failed(PresenceError::BadAppId(_)) => (
            BAD,
            "Unknown application ID".into(),
            Some("Copy the application ID from the Discord developer portal into Settings."),
        ),
        DiscordStatus::Failed(PresenceError::Rejected(error)) => {
            (BAD, format!("Refused: {error}"), None)
        }
    }
}

fn log(ui: &mut egui::Ui, state: &Snapshot) {
    if state.log.is_empty() {
        ui.label(RichText::new("Nothing has happened yet.").color(MUTED));
    }
    for line in &state.log {
        let age = line.at.elapsed().unwrap_or_default().as_secs();
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(76.0, 18.0), |ui| {
                ui.set_min_width(76.0);
                ui.label(RichText::new(ago(age)).color(MUTED));
            });
            ui.add(egui::Label::new(&line.text).wrap());
        });
    }
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s ago"),
        60..3600 => format!("{} min ago", seconds / 60),
        _ => format!("{} h ago", seconds / 3600),
    }
}

fn elapsed(since: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(since, |d| d.as_secs());
    let seconds = now.saturating_sub(since);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02} elapsed")
    } else {
        format!("{minutes:02}:{seconds:02} elapsed")
    }
}

fn autostart() -> Option<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    auto_launch::AutoLaunchBuilder::new()
        .set_app_name(NAME)
        .set_app_path(exe.to_str()?)
        .set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser)
        .set_args(&["--minimized"])
        .build()
        .ok()
}
