//! The game's cover, fetched in the background.

use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use eframe::egui::{self, TextureHandle, vec2};
use ps5_presence::lookup;

use crate::FIELD;

pub struct Cover {
    ctx: egui::Context,
    url: String,
    texture: Option<TextureHandle>,
    sender: Sender<(String, egui::ColorImage)>,
    loaded: Receiver<(String, egui::ColorImage)>,
}

impl Cover {
    const SIZE: f32 = 104.0;

    pub fn new(ctx: &egui::Context) -> Self {
        let (sender, loaded) = mpsc::channel();
        Self {
            ctx: ctx.clone(),
            url: String::new(),
            texture: None,
            sender,
            loaded,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, url: &str) {
        if self.url != url {
            url.clone_into(&mut self.url);
            self.texture = None;
            let (url, sender, ctx) = (url.to_owned(), self.sender.clone(), self.ctx.clone());
            thread::spawn(move || {
                if let Some(image) = fetch(&url) {
                    let _ = sender.send((url, image));
                    ctx.request_repaint();
                }
            });
        }
        for (url, image) in self.loaded.try_iter() {
            if url == self.url {
                self.texture = Some(self.ctx.load_texture("cover", image, Default::default()));
            }
        }
        let size = vec2(Self::SIZE, Self::SIZE);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        match &self.texture {
            Some(texture) => egui::Image::new((texture.id(), size))
                .corner_radius(8)
                .paint_at(ui, rect),
            None => {
                ui.painter().rect_filled(rect, 8, FIELD);
            }
        }
    }
}

fn fetch(url: &str) -> Option<egui::ColorImage> {
    let bytes = lookup::agent()
        .get(url)
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_vec()
        .ok()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(256, 256).into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &image))
}
