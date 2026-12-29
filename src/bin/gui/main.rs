//! The desktop app: a window over the engine, and a tray icon where available.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cover;
mod theme;
#[cfg_attr(not(any(windows, target_os = "macos")), path = "no_tray.rs")]
mod tray;

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use clap::Parser;
use eframe::egui::{
    self, Align, Align2, Color32, Layout, Margin, RichText, Role, Sense, Shape, Stroke,
    ViewportCommand, WidgetInfo, pos2, vec2,
};
use ps5_presence::{
    activity::Game,
    clock,
    config::{self, Config, InstanceLock, valid_app_id},
    discord::{Ipc, PresenceError},
    engine::{DiscordStatus, Engine, Notice, Ps5Status, Snapshot, Timing},
    log::{self, Level, LogFile},
    lookup::{GameInfo, OnlineLookup, Platform, STORE_KIND},
    update::{self, GitHub, UpdateStatus, Updater},
};
use semver::Version;

use cover::Cover;
use theme::{BAD, BUSY, GOOD, MUTED, TEXT, duration, field, heading, note, primary, switch};

const NAME: &str = "PS5 Presence";
/// Drawn with less detail, for the title bar, the taskbar and the tray.
const ICON: &[u8] = include_bytes!("../../../assets/icon_small.png");

const MARGIN: i8 = 24;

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
        .with_inner_size([440.0, 640.0])
        .with_min_inner_size([380.0, 460.0]);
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
            theme::apply(&cc.egui_ctx);
            Ok(match blocked {
                Some(message) => Box::new(Blocked(message)),
                None => Box::new(App::new(&cc.egui_ctx, path, args.minimized)),
            })
        }),
    )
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
    ShowUpdate,
    Quit,
}

struct App {
    path: PathBuf,
    engine: Engine,
    updater: Updater,
    /// The update the user does not want to hear about until the next start.
    postponed: Option<Version>,
    show_details: bool,
    config: Config,
    /// Edited in the settings tab until saved.
    draft: Config,
    /// What went wrong last.
    message: Option<String>,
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
            Err(error) => (Config::default(), Some(error)),
        };
        let repaint = ctx.clone();
        let file = LogFile::new(log::path(&path));
        let engine = Engine::start(
            config.clone(),
            Timing::default(),
            OnlineLookup::new(config::cache_path()),
            Ipc::default(),
            move |notice| {
                if let Notice::Log(line) = notice {
                    let _ = file.write(line);
                }
                repaint.request_repaint();
            },
        );
        let (repaint, logger) = (ctx.clone(), engine.logger());
        let updater = Updater::start(
            update::current(),
            config.check_updates,
            update::Timing::default(),
            config::update_path(),
            GitHub::default(),
            move |notice| {
                if let update::Notice::Log(level, text) = notice {
                    logger.log(level, text);
                }
                repaint.request_repaint();
            },
        );
        let (sender, requests) = mpsc::channel();
        let tray = tray::Tray::new(ctx, sender);
        let autostart = autostart();
        let ready = config.is_complete();
        Self {
            path,
            engine,
            updater,
            postponed: None,
            show_details: false,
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
        self.message = config.save(&self.path).err();
        self.engine.configure(config.clone());
        self.updater.set_automatic(config.check_updates);
        self.config = config;
    }

    fn is_editing(&self, state: &Snapshot) -> bool {
        let id = state.game.as_ref().and_then(|game| game.id.as_ref());
        id.is_some() && id == self.rename.as_ref().map(|(id, _)| id)
    }

    /// Tells about a new version, above whatever is running.
    fn offer(&mut self, ui: &mut egui::Ui, update: &UpdateStatus) {
        let Some(version) = update.available() else {
            return;
        };
        if self.postponed.as_ref() == Some(version) {
            return;
        }
        egui::Frame::new()
            .fill(Color32::from_white_alpha(18))
            .corner_radius(10)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(heading(&format!("{version} is available"), 15.0));
                ui.horizontal(|ui| {
                    if ui.add(primary("Download")).clicked() {
                        open(ui, update::download_url(version));
                    }
                    if ui.button("What's new").clicked() {
                        open(ui, update::changes_url(version));
                    }
                    if ui.button("Later").clicked() {
                        self.postponed = Some(version.clone());
                    }
                });
            });
        ui.add_space(8.0);
    }

    fn now(&mut self, ui: &mut egui::Ui, state: &Snapshot, update: &UpdateStatus) {
        self.offer(ui, update);
        let size = if self.is_editing(state) {
            96.0
        } else {
            (ui.available_height() - 190.0).clamp(96.0, 224.0)
        };
        if let Some(game) = &state.game {
            self.game(ui, game, state.home_expired, size);
            return;
        }
        self.cover.show(ui, size);
        ui.add_space(12.0);
        let (title, text) = self.absence(state);
        ui.add(egui::Label::new(heading(title, 26.0)).wrap());
        ui.add(egui::Label::new(RichText::new(text).color(MUTED)).wrap());
        if !self.config.is_complete() {
            ui.add_space(4.0);
            if ui.add(primary("Open settings")).clicked() {
                self.tab = Tab::Settings;
            }
        }
    }

    /// Why there is no game, and what to do about it.
    fn absence(&self, state: &Snapshot) -> (&'static str, String) {
        if !self.config.is_complete() {
            let text = "Add the console's address and a Discord application ID to begin.";
            return ("Connect your PS5", text.into());
        }
        match &state.ps5 {
            Ps5Status::Off => (
                "The PS5 is off",
                "Nothing is shown on Discord. Sharing continues by itself when the console is \
                 back. If it is on now, check its address in Settings."
                    .into(),
            ),
            Ps5Status::Silent => (
                "The PS5 is quiet",
                "Nothing is shown on Discord. The console may be in rest mode. If you are using \
                 it, close other clients: etaHEN serves one at a time."
                    .into(),
            ),
            Ps5Status::NoServer => (
                "The RPC server is off",
                "The PS5 is on. Start PS5 Presence Server on it, or turn on the Discord RPC server in \
                 etaHEN or nexHEN."
                    .into(),
            ),
            Ps5Status::Offline(loss) => ("Looking for the PS5", format!("{loss}. Trying again.")),
            Ps5Status::Waiting => (
                "Waiting for the PS5",
                "Connected. The first message can take 20 seconds.".into(),
            ),
            Ps5Status::Online => (
                "Nothing to show",
                "The PS5 can't tell what is running right now.".into(),
            ),
            Ps5Status::Connecting | Ps5Status::NotConfigured => {
                ("Looking for the PS5", "This takes a few seconds.".into())
            }
        }
    }

    fn game(&mut self, ui: &mut egui::Ui, game: &Game, expired: bool, size: f32) {
        self.cover.show(ui, size);
        ui.add_space(12.0);
        ui.add(egui::Label::new(heading(game.title(), 26.0)).wrap());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.label(RichText::new(game.subtitle()).color(MUTED));
            ui.label(elapsed(game.since));
        });
        if game.id.is_none() && (expired || !self.config.show_idle) {
            note(
                ui,
                if expired && self.config.show_idle {
                    "Not shown on Discord any more, as nothing has been started for a while."
                } else {
                    "The home screen is not shown on Discord."
                },
            );
        }
        let Some(id) = &game.id else { return };

        ui.add_space(4.0);
        match &mut self.rename {
            Some((editing, info)) if editing == id => {
                field(ui, "Name", &mut info.name, "");
                let mut image = info.image.clone().unwrap_or_default();
                field(ui, "Cover address", &mut image, "https://…");
                info.image = Some(image.trim().to_owned()).filter(|url| !url.is_empty());
                kind_picker(ui, id, &mut info.kind);
                ui.add_space(4.0);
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
                ui.horizontal(|ui| {
                    if ui.button("Change details").clicked() {
                        let info = game.info.clone().unwrap_or_default();
                        self.rename = Some((id.clone(), info));
                    }
                    if let Some(url) = game.info.as_ref().and_then(|info| info.url.as_ref())
                        && ui.button("View game").clicked()
                    {
                        open(ui, url);
                    }
                });
            }
        }
    }

    /// The way from the console to Discord, below every state of the game.
    fn connection(&mut self, ui: &mut egui::Ui, state: &Snapshot) {
        let (discord, discord_text, hint) = discord_status(&state.discord);
        let flowing = state.ps5 == Ps5Status::Online
            && matches!(state.discord, DiscordStatus::Connected(_))
            && state
                .game
                .as_ref()
                .is_some_and(|game| game.id.is_some() || self.config.show_idle)
            && !state.home_expired;
        link(
            ui,
            ("PS5", ps5_status(&state.ps5)),
            ("Discord", (discord, &discord_text)),
            flowing,
        );
        if let Some(hint) = hint {
            note(ui, hint);
        }
        let mut share = self.config.share;
        if switch(ui, &mut share, "Share on Discord").changed() {
            let mut config = self.config.clone();
            config.share = share;
            self.draft.share = share;
            self.apply(config);
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, update: &UpdateStatus) {
        ui.label(heading("Connection", 17.0));
        field(ui, "PS5 address", &mut self.draft.ps5_host, "192.168.1.50");
        note(
            ui,
            "First start PS5 Presence Server on the console, or turn on the Discord RPC server in \
             etaHEN or nexHEN.",
        );
        ui.hyperlink_to(
            "Get PS5 Presence Server",
            "https://github.com/ZoniBoy00/ps5-presence-server",
        );
        ui.add_space(8.0);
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
        note(
            ui,
            "Friends see the application's name, so call it PlayStation 5.",
        );
        ui.hyperlink_to(
            "Create an application and copy its ID",
            "https://discord.com/developers/applications",
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let label = ui.label("Port");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::DragValue::new(&mut self.draft.ps5_port).range(1..=65535))
                    .labelled_by(label.id);
            });
        });

        ui.add_space(16.0);
        ui.label(heading("On Discord", 17.0));
        let draft = &mut self.draft;
        switch(ui, &mut draft.show_button, "Add a View game button");
        duration(
            ui,
            "Clear when the PS5 goes quiet for",
            &mut draft.off_after,
            &[30, 60, 120, 300, 600],
        );
        switch(ui, &mut draft.show_idle, "Show the home screen too");
        if draft.show_idle {
            duration(
                ui,
                "Hide the home screen after",
                &mut draft.home_after,
                &[300, 900, 1800, 3600, 0],
            );
            note(ui, "In rest mode, some consoles look like the home screen.");
        }

        self.this_computer(ui);

        ui.add_space(16.0);
        ui.label(heading("Version", 17.0));
        ui.add(egui::Label::new(update.text(SystemTime::now())).wrap());
        ui.horizontal(|ui| {
            if let Some(version) = update.available()
                && ui.add(primary("Download")).clicked()
            {
                open(ui, update::download_url(version));
            }
            let check = egui::Button::new("Check now");
            if ui.add_enabled(!update.checking, check).clicked() {
                self.updater.check();
            }
        });
        switch(ui, &mut self.draft.check_updates, "Look for updates");
        note(
            ui,
            "Asks GitHub once a day. Nothing is downloaded or installed by itself.",
        );
    }

    fn this_computer(&mut self, ui: &mut egui::Ui) {
        if self.tray.is_none() && self.autostart.is_none() {
            return;
        }
        ui.add_space(16.0);
        ui.label(heading("This computer", 17.0));
        if self.tray.is_some() {
            switch(
                ui,
                &mut self.draft.close_to_tray,
                "Keep running when the window closes",
            );
        }
        if let Some(autostart) = &self.autostart
            && switch(ui, &mut self.autostart_on, "Start when I sign in").changed()
        {
            let result = if self.autostart_on {
                autostart.enable()
            } else {
                autostart.disable()
            };
            if let Err(e) = result {
                self.autostart_on = !self.autostart_on;
                self.message = Some(format!("Can't change autostart: {e}"));
            }
        }
    }

    fn log_bar(&mut self, ui: &mut egui::Ui, state: &Snapshot) {
        switch(ui, &mut self.show_details, "Show details");
        ui.horizontal(|ui| {
            if ui.button("Copy all").clicked() {
                let lines = state.log.iter().map(|line| format!("{line}\n"));
                ui.ctx().copy_text(lines.collect());
            }
            if ui.button("Show the file").clicked()
                && let Err(e) = reveal(&log::path(&self.path))
            {
                self.message = Some(format!("Can't show the log file: {e}"));
            }
        });
    }

    fn save_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.add(primary("Save settings")).clicked() {
                self.draft.ps5_host = self.draft.ps5_host.trim().to_owned();
                self.draft.discord_app_id = self.draft.discord_app_id.trim().to_owned();
                self.apply(self.draft.clone());
                if self.config.is_complete() && self.message.is_none() {
                    self.tab = Tab::Now;
                }
            }
            if ui.button("Discard changes").clicked() {
                self.draft = self.config.clone();
            }
        });
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 22.0;
            for (tab, label) in [
                (Tab::Now, "Now playing"),
                (Tab::Settings, "Settings"),
                (Tab::Log, "Log"),
            ] {
                let selected = self.tab == tab;
                let color = if selected { TEXT } else { MUTED };
                let galley = ui.painter().layout_no_wrap(
                    label.to_owned(),
                    theme::semibold(15.0),
                    Color32::PLACEHOLDER,
                );
                let (rect, response) =
                    ui.allocate_exact_size(vec2(galley.size().x, 34.0), Sense::click());
                response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
                let lit = selected || response.hovered() || response.has_focus();
                let color = if lit { TEXT } else { color };
                let position = Align2::LEFT_CENTER.align_size_within_rect(galley.size(), rect);
                ui.painter().galley(position.min, galley, color);
                if selected {
                    // Slides over from the tab that was open before.
                    let slide = |name, x| {
                        let id = egui::Id::unique(("tab", name));
                        ui.ctx().animate_value_with_time(id, x, 0.16)
                    };
                    let (left, right) = (slide("left", rect.left()), slide("right", rect.right()));
                    let y = rect.bottom() - 2.0;
                    let line = egui::Rect::from_min_max(pos2(left, y), pos2(right, y + 3.0));
                    ui.painter().rect_filled(line, 2, TEXT);
                }
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.tab = tab;
                    self.message = None;
                }
            }
        });
    }
}

impl eframe::App for App {
    // Unlike `ui`, this also runs while the window is hidden.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        for request in self.requests.try_iter() {
            match request {
                Request::Show | Request::ShowUpdate => {
                    if matches!(request, Request::ShowUpdate) {
                        self.tab = Tab::Now;
                        self.postponed = None;
                    }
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
            tray.offer(self.updater.status().available());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if std::mem::take(&mut self.hide_on_start) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
        }
        let state = self.engine.snapshot();
        let update = self.updater.status();
        self.cover.update(state.game.as_ref().map(Game::image));
        let dimmed =
            ui.ctx()
                .animate_bool_with_time(egui::Id::unique("dimmed"), self.tab != Tab::Now, 0.2);
        self.cover.paint_backdrop(ui, 1.0 - 0.7 * dimmed);

        let margin = |top, bottom| {
            egui::Frame::new().inner_margin(Margin {
                left: MARGIN,
                right: MARGIN,
                top,
                bottom,
            })
        };
        egui::Panel::top("tabs")
            .frame(margin(12, 8))
            .show_separator_line(false)
            .show(ui, |ui| self.tabs(ui));
        let changed = self.tab == Tab::Settings && self.draft != self.config;
        // The form needs the room more than the connection does.
        let connection = self.tab == Tab::Now && !self.is_editing(&state);
        if connection || changed || self.tab == Tab::Log || self.message.is_some() {
            egui::Panel::bottom("bottom")
                .frame(margin(12, 16))
                .show_separator_line(false)
                .show(ui, |ui| {
                    if let Some(error) = &self.message {
                        ui.add(egui::Label::new(RichText::new(error).color(BAD)).wrap());
                    }
                    match self.tab {
                        Tab::Now if connection => self.connection(ui, &state),
                        Tab::Settings if changed => self.save_bar(ui),
                        Tab::Log => self.log_bar(ui, &state),
                        _ => {}
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .stick_to_bottom(self.tab == Tab::Log)
                    .id_salt(self.tab as u8)
                    .show(ui, |ui| {
                        // Inside the scroll area, so its bar stays at the edge.
                        margin(12, 8).show(ui, |ui| match self.tab {
                            Tab::Now => self.now(ui, &state, &update),
                            Tab::Settings => self.settings(ui, &update),
                            Tab::Log => log(ui, &state, self.show_details),
                        });
                    });
            });
        // The elapsed time is the only thing that moves.
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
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

/// Draws both ends and the line between them, which is only solid while
/// something is being shown.
fn link(
    ui: &mut egui::Ui,
    (from, (from_color, from_text)): (&str, (Color32, &str)),
    (to, (to_color, to_text)): (&str, (Color32, &str)),
    flowing: bool,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    response.widget_info(|| {
        let text = format!("{from}: {from_text}. {to}: {to_text}.");
        WidgetInfo::labeled(Role::Label, true, text)
    });
    let painter = ui.painter();
    let (y, low) = (rect.top() + 11.0, rect.bottom());
    let (left, right) = (rect.left() + 5.0, rect.right() - 5.0);
    let (name, small) = (
        theme::semibold(15.0),
        egui::TextStyle::Small.resolve(ui.style()),
    );
    painter.circle_filled(pos2(left, y), 5.0, from_color);
    painter.circle_filled(pos2(right, y), 5.0, to_color);
    let a = painter.text(
        pos2(left + 13.0, y),
        Align2::LEFT_CENTER,
        from,
        name.clone(),
        TEXT,
    );
    let b = painter.text(pos2(right - 13.0, y), Align2::RIGHT_CENTER, to, name, TEXT);
    let line = [pos2(a.right() + 12.0, y), pos2(b.left() - 12.0, y)];
    if flowing {
        painter.line_segment(line, Stroke::new(2.0, GOOD));
    } else {
        let stroke = Stroke::new(2.0, Color32::from_white_alpha(60));
        painter.extend(Shape::dashed_line(&line, stroke, 3.0, 6.0));
    }
    painter.text(
        pos2(rect.left(), low),
        Align2::LEFT_BOTTOM,
        from_text,
        small.clone(),
        MUTED,
    );
    painter.text(
        pos2(rect.right(), low),
        Align2::RIGHT_BOTTOM,
        to_text,
        small,
        MUTED,
    );
}

fn ps5_status(status: &Ps5Status) -> (Color32, &'static str) {
    match status {
        Ps5Status::NotConfigured => (MUTED, "No address"),
        Ps5Status::Connecting => (BUSY, "Connecting…"),
        Ps5Status::Waiting => (BUSY, "Waiting for data…"),
        Ps5Status::Online => (GOOD, "Connected"),
        Ps5Status::Offline(_) => (BUSY, "Trying again…"),
        Ps5Status::NoServer => (BAD, "RPC server off"),
        Ps5Status::Off => (MUTED, "Off"),
        Ps5Status::Silent => (MUTED, "No data"),
    }
}

fn discord_status(status: &DiscordStatus) -> (Color32, String, Option<&'static str>) {
    match status {
        DiscordStatus::NotConfigured => (MUTED, "No application ID".into(), None),
        DiscordStatus::Paused => (MUTED, "Sharing is off".into(), None),
        DiscordStatus::Connecting => (BUSY, "Connecting…".into(), None),
        DiscordStatus::Connected(user) => (GOOD, user.chars().take(24).collect(), None),
        DiscordStatus::Failed(PresenceError::Unavailable(_)) => (
            BAD,
            "Not available".into(),
            Some("Open the Discord desktop app on this computer. It connects by itself."),
        ),
        DiscordStatus::Failed(PresenceError::BadAppId(_)) => (
            BAD,
            "Unknown application ID".into(),
            Some("Copy the application ID from the Discord developer portal into Settings."),
        ),
        DiscordStatus::Failed(PresenceError::Rejected(_)) => (
            BAD,
            "Refused this game".into(),
            Some("Discord's reason is in the log. Changing the cover may help."),
        ),
    }
}

fn log(ui: &mut egui::Ui, state: &Snapshot, details: bool) {
    let now = SystemTime::now();
    let mut date = None;
    for line in &state.log {
        if line.level == Level::Detail && !details {
            continue;
        }
        // Only worth saying when it was not today.
        let day = clock::date(line.at);
        if date != Some(day) && (date.is_some() || day != clock::date(now)) {
            let day = match clock::day(line.at, now).as_str() {
                "today" => "Today".into(),
                "yesterday" => "Yesterday".into(),
                other => other.trim_start_matches("on ").to_owned(),
            };
            ui.label(heading(&day, 14.0));
        }
        date = Some(day);
        let color = match line.level {
            Level::Detail => MUTED,
            Level::Info => TEXT,
            Level::Warning => BUSY,
            Level::Error => BAD,
        };
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(62.0, 18.0), |ui| {
                ui.set_min_width(62.0);
                ui.label(RichText::new(clock::time(line.at)).color(MUTED));
            });
            ui.add(egui::Label::new(RichText::new(&line.text).color(color)).wrap());
        });
    }
}

fn open(ui: &egui::Ui, url: impl ToString) {
    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
}

/// Opens the folder, with the file selected where the system can do that.
fn reveal(file: &Path) -> std::io::Result<()> {
    let mut command;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command = std::process::Command::new("explorer");
        // Explorer has quoting rules of its own.
        command.raw_arg(format!("/select,\"{}\"", file.display()));
    }
    #[cfg(target_os = "macos")]
    {
        command = std::process::Command::new("open");
        command.arg("-R").arg(file);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        command = std::process::Command::new("xdg-open");
        command.arg(file.parent().unwrap_or(file));
    }
    command.spawn().map(drop)
}

fn elapsed(since: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(since, |d| d.as_secs());
    let seconds = now.saturating_sub(since);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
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
