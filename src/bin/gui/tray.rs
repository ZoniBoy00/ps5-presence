//! The tray icon and its menu.

use std::sync::{Arc, mpsc::Sender};

use tray_icon::{
    Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use eframe::egui;
use ps5_presence::activity::Game;

use crate::{ICON, NAME, Request};

pub struct Tray {
    icon: TrayIcon,
    tooltip: String,
}

impl Tray {
    pub fn new(ctx: &egui::Context, sender: Sender<Request>) -> Option<Self> {
        let image = image::load_from_memory(ICON)
            .ok()?
            .thumbnail(32, 32)
            .into_rgba8();
        let (width, height) = image.dimensions();
        let show = MenuItem::new("Open", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::with_items(&[&show, &quit]).ok()?;
        let icon = TrayIconBuilder::new()
            .with_icon(Icon::from_rgba(image.into_raw(), width, height).ok()?)
            .with_tooltip(NAME)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .ok()?;

        let request = Arc::new({
            let ctx = ctx.clone();
            move |request| {
                let _ = sender.send(request);
                ctx.request_repaint();
            }
        });
        let (show, menu_request) = (show.id().clone(), request.clone());
        let quit = quit.id().clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if event.id == show {
                menu_request(Request::Show);
            } else if event.id == quit {
                menu_request(Request::Quit);
            }
        })));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                ..
            } = event
            {
                request(Request::Show);
            }
        }));
        Some(Self {
            icon,
            tooltip: NAME.into(),
        })
    }

    pub fn describe(&mut self, game: Option<&Game>) {
        // Windows cuts tooltips off at 127 characters.
        let tooltip: String = game
            .map_or_else(|| NAME.into(), |game| format!("{NAME}: {}", game.title()))
            .chars()
            .take(120)
            .collect();
        if tooltip != self.tooltip {
            let _ = self.icon.set_tooltip(Some(&tooltip));
            self.tooltip = tooltip;
        }
    }
}
