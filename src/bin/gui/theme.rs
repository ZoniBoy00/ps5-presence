//! Colours, fonts and the few widgets egui does not have.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText,
    Role, Sense, Stroke, StrokeKind, TextStyle, WidgetInfo, pos2, vec2,
};

pub const BACKGROUND: Color32 = Color32::from_rgb(10, 14, 28);
/// Behind everything while there is no cover.
pub const GLOW: Color32 = Color32::from_rgb(28, 52, 118);
pub const TILE: Color32 = Color32::from_rgb(24, 33, 62);
pub const TEXT: Color32 = Color32::from_rgb(240, 243, 251);
pub const MUTED: Color32 = Color32::from_rgb(174, 184, 210);
pub const ACCENT: Color32 = Color32::from_rgb(36, 104, 242);
pub const GOOD: Color32 = Color32::from_rgb(84, 214, 140);
pub const BUSY: Color32 = Color32::from_rgb(246, 190, 84);
pub const BAD: Color32 = Color32::from_rgb(255, 128, 124);

const SEMIBOLD: &str = "semibold";

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = TILE;
        visuals.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20));
        visuals.menu_corner_radius = CornerRadius::same(10);
        visuals.extreme_bg_color = Color32::from_black_alpha(110);
        visuals.override_text_color = Some(TEXT);
        visuals.hyperlink_color = Color32::from_rgb(142, 184, 255);
        visuals.selection.bg_fill = ACCENT;
        visuals.selection.stroke = Stroke::new(1.5, Color32::from_rgb(142, 184, 255));
        let widgets = &mut visuals.widgets;
        for (widget, alpha) in [
            (&mut widgets.inactive, 22),
            (&mut widgets.hovered, 38),
            (&mut widgets.active, 52),
            (&mut widgets.open, 38),
        ] {
            widget.corner_radius = CornerRadius::same(8);
            widget.weak_bg_fill = Color32::from_white_alpha(alpha);
            widget.bg_fill = Color32::from_white_alpha(alpha);
            widget.bg_stroke = Stroke::NONE;
            widget.expansion = 0.0;
        }
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(14.0, 7.0);
        style.spacing.interact_size.y = 32.0;
        for (text, size) in [
            (TextStyle::Body, 14.0),
            (TextStyle::Button, 14.0),
            (TextStyle::Small, 12.5),
        ] {
            style.text_styles.insert(text, FontId::proportional(size));
        }
    });
}

/// Windows' own typeface where there is one, egui's elsewhere and as a fallback.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let system = std::env::var_os("SystemRoot")
        .map(|root| std::path::Path::new(&root).join("Fonts"))
        .filter(|_| cfg!(windows));
    let mut read = |name: &str, file: &str| {
        let bytes = system
            .as_ref()
            .and_then(|dir| std::fs::read(dir.join(file)).ok());
        bytes.map(|bytes| {
            let font = Arc::new(FontData::from_owned(bytes));
            fonts.font_data.insert(name.to_owned(), font);
            name.to_owned()
        })
    };
    let regular = read("regular", "segoeui.ttf");
    let bold = read(SEMIBOLD, "seguisb.ttf");
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, first) in [
        (FontFamily::Proportional, regular),
        (FontFamily::Name(SEMIBOLD.into()), bold),
    ] {
        let list = first.into_iter().chain(fallback.iter().cloned()).collect();
        fonts.families.insert(family, list);
    }
    fonts
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn heading(text: &str, size: f32) -> RichText {
    RichText::new(text).font(semibold(size))
}

pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(heading(text, 14.0).color(Color32::WHITE)).fill(ACCENT)
}

pub fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(MUTED).small()).wrap());
}

pub fn field(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    let label = ui.label(label);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .margin(Margin::symmetric(10, 8))
            .desired_width(f32::INFINITY),
    )
    .labelled_by(label.id);
}

/// A label with a switch at the right edge. The whole row can be clicked.
pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, ui.is_enabled(), *on, label));
    let painter = ui.painter();
    painter.text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        TextStyle::Body.resolve(ui.style()),
        TEXT,
    );
    let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
    let size = vec2(40.0, 22.0);
    let track =
        egui::Rect::from_center_size(pos2(rect.right() - size.x / 2.0, rect.center().y), size);
    let off = Color32::from_white_alpha(if response.hovered() { 60 } else { 44 });
    painter.rect_filled(track, 11, off.lerp_to_gamma(ACCENT, how_on));
    let x = egui::lerp(track.left() + 11.0..=track.right() - 11.0, how_on);
    painter.circle_filled(pos2(x, track.center().y), 8.0, Color32::WHITE);
    if response.has_focus() {
        let stroke = ui.visuals().selection.stroke;
        painter.rect_stroke(track.expand(3.0), 14, stroke, StrokeKind::Outside);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A label with a list of durations at the right edge.
pub fn duration(ui: &mut egui::Ui, label: &str, seconds: &mut u64, options: &[u64]) {
    ui.horizontal(|ui| {
        let label = ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(label.id)
                .selected_text(in_words(*seconds))
                .width(120.0)
                .show_ui(ui, |ui| {
                    for &option in options {
                        ui.selectable_value(seconds, option, in_words(option));
                    }
                })
                .response
                .labelled_by(label.id);
        });
    });
}

fn in_words(seconds: u64) -> String {
    match seconds {
        0 => "Never".into(),
        60 => "1 minute".into(),
        3600 => "1 hour".into(),
        s if s % 3600 == 0 => format!("{} hours", s / 3600),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}
