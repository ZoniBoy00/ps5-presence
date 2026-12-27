//! The game's cover and the backdrop made from it, fetched in the background.

use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use eframe::egui::{self, Color32, Mesh, Rect, TextureHandle, pos2, vec2};
use ps5_presence::{activity::FALLBACK_IMAGE, lookup};

use crate::theme;

/// The app's icon with an offline dot, shown while there is no game.
const AWAY: &[u8] = include_bytes!("../../../assets/icon_away.png");

struct Art<T> {
    cover: T,
    /// Small and blurred, so that stretching it costs nothing.
    backdrop: T,
}

type Loaded = (String, Art<egui::ColorImage>);

pub struct Cover {
    ctx: egui::Context,
    url: String,
    art: Option<Art<TextureHandle>>,
    away: Option<TextureHandle>,
    sender: Sender<Loaded>,
    loaded: Receiver<Loaded>,
}

impl Cover {
    pub fn new(ctx: &egui::Context) -> Self {
        let (sender, loaded) = mpsc::channel();
        let away = image::load_from_memory(AWAY)
            .ok()
            .map(|away| ctx.load_texture("away", to_egui(&away), Default::default()));
        Self {
            ctx: ctx.clone(),
            url: String::new(),
            art: None,
            away,
            sender,
            loaded,
        }
    }

    /// Follows the current game; `None` goes back to the plain backdrop.
    pub fn update(&mut self, url: Option<&str>) {
        let url = url.unwrap_or_default();
        if self.url != url {
            url.clone_into(&mut self.url);
            self.art = None;
            if !url.is_empty() {
                let (url, sender, ctx) = (url.to_owned(), self.sender.clone(), self.ctx.clone());
                thread::spawn(move || {
                    if let Some(art) = fetch(&url) {
                        let _ = sender.send((url, art));
                        ctx.request_repaint();
                    }
                });
            }
        }
        for (url, art) in self.loaded.try_iter() {
            if url == self.url {
                let load = |name, image| self.ctx.load_texture(name, image, Default::default());
                self.art = Some(Art {
                    cover: load("cover", art.cover),
                    backdrop: load("backdrop", art.backdrop),
                });
            }
        }
    }

    /// Rises once, when the picture arrives.
    fn opacity(&self) -> f32 {
        let id = egui::Id::unique(("cover", &self.url));
        self.ctx
            .animate_bool_with_time(id, self.art.is_some(), 0.45)
    }

    /// Fills the window with the cover's colours, fading out downwards.
    pub fn paint_backdrop(&self, ui: &egui::Ui, strength: f32) {
        let window = ui.max_rect();
        let painter = ui.painter();
        painter.rect_filled(window, 0, theme::BACKGROUND);
        let area = window.with_max_y(window.top() + window.height() * 0.82);
        // The picture for titles without a cover is white and has no colours.
        let art = self.art.as_ref().filter(|_| self.url != FALLBACK_IMAGE);
        let opacity = if art.is_some() { self.opacity() } else { 0.0 };
        gradient(
            painter,
            area,
            theme::GLOW.gamma_multiply(strength * (1.0 - opacity)),
            Color32::TRANSPARENT,
        );
        if let Some(art) = art {
            // Crops the square cover instead of squeezing it.
            let shape = area.size() / area.size().max_elem() / 2.0;
            let uv = Rect::from_center_size(pos2(0.5, 0.5), shape * 2.0);
            let tint = Color32::WHITE.gamma_multiply(strength * opacity);
            painter.image(art.backdrop.id(), area, uv, tint);
            let shade = |alpha| theme::BACKGROUND.gamma_multiply(alpha);
            let middle = area.top() + area.height() * 0.45;
            gradient(painter, area.with_max_y(middle), shade(0.1), shade(0.35));
            gradient(painter, area.with_min_y(middle), shade(0.35), shade(1.0));
        }
    }

    pub fn show(&self, ui: &mut egui::Ui, size: f32) {
        let size = vec2(size, size);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter();
        let radius = 12;
        painter.add(
            egui::Shadow {
                offset: [0, 10],
                blur: 32,
                spread: 0,
                color: Color32::from_black_alpha(110),
            }
            .as_shape(rect, radius),
        );
        painter.rect_filled(rect, radius, theme::TILE);
        if let Some(art) = &self.art {
            egui::Image::new((art.cover.id(), size))
                .corner_radius(radius)
                .tint(Color32::WHITE.gamma_multiply(self.opacity()))
                .paint_at(ui, rect);
        } else if let Some(away) = self.away.as_ref().filter(|_| self.url.is_empty()) {
            egui::Image::new((away.id(), size))
                .corner_radius(radius)
                .paint_at(ui, rect);
        }
    }
}

fn gradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

fn to_egui(image: &image::DynamicImage) -> egui::ColorImage {
    let image = image.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, &image)
}

/// Blurs the cover and evens out its brightness: white text has to stay readable
/// on a bright one, and a dark one should still give some colour.
fn backdrop(cover: &image::DynamicImage) -> egui::ColorImage {
    let mut image = cover.thumbnail_exact(64, 64).blur(6.0).to_rgb8();
    let light = |p: &image::Rgb<u8>| {
        0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
    };
    let brightest = image.pixels().map(light).fold(1.0, f32::max);
    let gain = (105.0 / brightest).min(1.6);
    for pixel in image.pixels_mut() {
        let grey = light(pixel);
        for channel in &mut pixel.0 {
            // Blurring mixes the colours to grey, so this brings them back.
            let vivid = grey + (f32::from(*channel) - grey) * 1.8;
            *channel = (vivid * gain).clamp(0.0, 255.0) as u8;
        }
    }
    to_egui(&image.into())
}

fn fetch(url: &str) -> Option<Art<egui::ColorImage>> {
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
    let cover = reader.decode().ok()?.thumbnail(512, 512);
    Some(Art {
        backdrop: backdrop(&cover),
        cover: to_egui(&cover),
    })
}
