//! Colours, text sizes and the small building blocks every screen shares.
use crate::i18n::t_dyn;
use eframe::egui::{self, Color32, FontId, Margin, RichText, Rounding, Stroke, TextStyle};

#[derive(Clone, Copy)]
pub struct Palette {
    pub paper: Color32,
    pub surface: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub line: Color32,
    pub side: Color32,
    pub side_ink: Color32,
    pub side_muted: Color32,
    pub side_hover: Color32,
    /// Fill of the main button, and the text colour on top of it.
    pub accent: Color32,
    pub accent_ink: Color32,
    pub accent_soft: Color32,
    pub good: Color32,
    pub bad: Color32,
    pub code: Color32,
    pub focus: Color32,
}

impl Palette {
    /// The Ofloz palette: monochrome, with tiles a shade off the background.
    pub fn of(dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        // The sidebar is always dark, like the site's navigation bar.
        let (side, side_ink, side_muted, side_hover) = (rgb(0x16, 0x16, 0x17), rgb(0xc4, 0xc4, 0xc9), rgb(0x86, 0x86, 0x8b), rgb(0x2c, 0x2c, 0x2e));
        if dark {
            Self {
                paper: rgb(0x00, 0x00, 0x00),
                surface: rgb(0x16, 0x16, 0x17),
                ink: rgb(0xf5, 0xf5, 0xf7),
                muted: rgb(0xa1, 0xa1, 0xa6),
                faint: rgb(0x86, 0x86, 0x8b),
                line: rgb(0x2c, 0x2c, 0x2e),
                side, side_ink, side_muted, side_hover,
                accent: rgb(0xf5, 0xf5, 0xf7),
                accent_ink: rgb(0x1d, 0x1d, 0x1f),
                accent_soft: rgb(0x2c, 0x2c, 0x2e),
                good: rgb(0x30, 0xa4, 0x6c),
                bad: rgb(0xff, 0x6b, 0x61),
                code: rgb(0x24, 0x24, 0x26),
                focus: rgb(0x29, 0x97, 0xff),
            }
        } else {
            Self {
                paper: rgb(0xff, 0xff, 0xff),
                surface: rgb(0xf5, 0xf5, 0xf7),
                ink: rgb(0x1d, 0x1d, 0x1f),
                muted: rgb(0x6e, 0x6e, 0x73),
                faint: rgb(0x86, 0x86, 0x8b),
                line: rgb(0xd2, 0xd2, 0xd7),
                side, side_ink, side_muted, side_hover,
                accent: rgb(0x1d, 0x1d, 0x1f),
                accent_ink: rgb(0xff, 0xff, 0xff),
                accent_soft: rgb(0xe8, 0xe8, 0xed),
                good: rgb(0x24, 0x8a, 0x58),
                bad: rgb(0xd7, 0x00, 0x15),
                code: rgb(0xe8, 0xe8, 0xed),
                focus: rgb(0x00, 0x71, 0xe3),
            }
        }
    }
}

/// Use the operating system's own interface fonts (San Francisco on macOS,
/// Segoe UI on Windows), as the Ofloz site does; egui's built-in fonts remain
/// as the fallback.
pub fn install_fonts(ctx: &egui::Context) {
    let sans: &[&str] = &["/System/Library/Fonts/SFNS.ttf", "C:\\Windows\\Fonts\\segoeui.ttf", "/usr/share/fonts/truetype/inter/Inter-Regular.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"];
    let mono: &[&str] = &["/System/Library/Fonts/SFNSMono.ttf", "C:\\Windows\\Fonts\\consola.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"];
    let mut fonts = egui::FontDefinitions::default();
    for (name, family, candidates) in [("system-sans", egui::FontFamily::Proportional, sans), ("system-mono", egui::FontFamily::Monospace, mono)] {
        if let Some(bytes) = candidates.iter().find_map(|path| std::fs::read(path).ok()) {
            fonts.font_data.insert(name.to_owned(), egui::FontData::from_owned(bytes));
            fonts.families.entry(family).or_default().insert(0, name.to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

/// Decode a PNG carried inside the app into a texture.
pub fn texture(ctx: &egui::Context, name: &str, png: &[u8]) -> egui::TextureHandle {
    let image = image::load_from_memory(png).expect("built-in image is valid").to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()), egui::TextureOptions::LINEAR)
}

/// Apply the palette to egui's own widgets (buttons, text boxes, …).
pub fn apply(ctx: &egui::Context, p: &Palette, dark: bool) {
    let mut visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    visuals.panel_fill = p.paper;
    visuals.window_fill = p.surface;
    visuals.extreme_bg_color = p.paper; // text boxes
    let _ = dark;
    visuals.faint_bg_color = p.code;
    visuals.code_bg_color = p.code;
    visuals.hyperlink_color = p.accent;
    visuals.selection.bg_fill = p.focus.gamma_multiply(0.45);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.focus);
    visuals.window_stroke = Stroke::new(1.0_f32, p.line);
    visuals.window_rounding = Rounding::same(18.0);

    let w = &mut visuals.widgets;
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.ink);
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.rounding = Rounding::same(14.0); // pill-shaped buttons
        state.fg_stroke = Stroke::new(1.0_f32, p.ink);
    }
    w.inactive.bg_fill = p.code;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT; // ghost buttons: outline only
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.hovered.bg_fill = p.code;
    w.hovered.weak_bg_fill = p.code;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, p.muted);
    w.active.bg_fill = p.code;
    w.active.weak_bg_fill = p.code;
    w.active.bg_stroke = Stroke::new(1.0_f32, p.ink);
    w.open.weak_bg_fill = p.code;
    w.open.bg_stroke = Stroke::new(1.0_f32, p.muted);
    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.text_styles.insert(TextStyle::Body, FontId::proportional(15.0));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(14.5));
        style.text_styles.insert(TextStyle::Heading, FontId::proportional(26.0));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(14.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.scroll.bar_width = 8.0;
    });
}

/// A bordered panel that groups related content.
pub fn card<R>(ui: &mut egui::Ui, p: &Palette, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let out = egui::Frame::none()
        .fill(p.surface)
        .rounding(18.0)
        .inner_margin(Margin::symmetric(22.0, 20.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    ui.add_space(6.0);
    out
}

/// A small coloured label, e.g. "Installed".
pub fn tag(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::none().fill(bg).rounding(99.0).inner_margin(Margin::symmetric(8.0, 2.0)).show(ui, |ui| {
        ui.label(RichText::new(t_dyn(text)).monospace().size(11.5).color(fg));
    });
}

/// A mono label in brackets, as on the Ofloz site: "[ this pc ]".
pub fn eyebrow(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(format!("[ {} ]", t_dyn(text))).monospace().size(12.5).color(p.muted));
}

pub fn title(ui: &mut egui::Ui, p: &Palette, heading: &str, subtitle: &str) {
    ui.label(RichText::new(t_dyn(heading)).size(34.0).color(p.ink));
    ui.add_space(2.0);
    ui.label(RichText::new(t_dyn(subtitle)).size(17.0).color(p.muted));
    ui.add_space(16.0);
}

pub fn h2(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(t_dyn(text)).size(20.0).color(p.ink));
}

pub fn muted(ui: &mut egui::Ui, p: &Palette, text: impl Into<String>) {
    ui.label(RichText::new(t_dyn(&text.into())).color(p.muted));
}

pub fn small(ui: &mut egui::Ui, p: &Palette, text: impl Into<String>) {
    ui.label(RichText::new(t_dyn(&text.into())).size(13.0).color(p.muted));
}

pub fn field_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(t_dyn(text).to_lowercase()).monospace().size(12.0).color(p.faint));
}

/// The one button per screen that carries the main action.
pub fn primary(ui: &mut egui::Ui, p: &Palette, text: &str, enabled: bool) -> egui::Response {
    let button = egui::Button::new(RichText::new(t_dyn(text)).color(p.accent_ink)).fill(p.accent).stroke(Stroke::NONE).rounding(99.0);
    ui.add_enabled(enabled, button)
}

pub fn danger(ui: &mut egui::Ui, p: &Palette, text: &str) -> egui::Response {
    ui.button(RichText::new(t_dyn(text)).color(p.bad))
}

/// A value with a button that copies it.
pub fn copy_row(ui: &mut egui::Ui, p: &Palette, value: &str) -> bool {
    let mut copied = false;
    ui.horizontal(|ui| {
        // Long values (links, folder paths) are shortened so the Copy button stays in view.
        let room = (ui.available_width() - 90.0).max(120.0);
        egui::Frame::none().fill(p.code).rounding(10.0).inner_margin(Margin::symmetric(12.0, 6.0)).show(ui, |ui| {
            ui.set_max_width(room);
            ui.add(egui::Label::new(RichText::new(value).monospace().color(p.ink)).truncate()).on_hover_text(value);
        });
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(value.to_string());
            copied = true;
        }
    });
    copied
}

/// Lay content out in a centred column of comfortable reading width.
pub fn page(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
    // Set by the `--scroll` launch option.
    if let Some(offset) = ui.ctx().data(|d| d.get_temp::<f32>(egui::Id::new("start_scrolled"))) {
        area = area.vertical_scroll_offset(offset);
    }
    area.show(ui, |ui| {
        let side = ((ui.available_width() - 860.0) / 2.0).max(0.0) + 28.0;
        egui::Frame::none().inner_margin(Margin { left: side, right: side, top: 30.0, bottom: 48.0 }).show(ui, add);
    });
}

/// What a model can do, as a row of labels; hovering one explains it.
pub fn skills(ui: &mut egui::Ui, p: &Palette, skills: &[crate::skills::Skill]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for skill in skills {
            egui::Frame::none()
                .stroke(Stroke::new(1.0_f32, p.line))
                .rounding(99.0)
                .inner_margin(Margin::symmetric(9.0, 2.0))
                .show(ui, |ui| ui.label(RichText::new(t_dyn(skill.label())).size(12.5).color(p.ink)))
                .response
                .on_hover_text(t_dyn(skill.explanation()));
        }
    });
}
