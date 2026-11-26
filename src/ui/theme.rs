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
    /// The town-hall palette: a warm light paper, white cards, a pale sage
    /// sidebar and one green for the main actions. There is a single light
    /// appearance — friendlier for the people at the counter than a dark one.
    pub fn of(_dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        Self {
            paper: rgb(0xf6, 0xf4, 0xef),
            surface: rgb(0xff, 0xff, 0xff),
            ink: rgb(0x1e, 0x2b, 0x26),
            muted: rgb(0x56, 0x63, 0x5d),
            faint: rgb(0x6b, 0x77, 0x71),
            line: rgb(0xdd, 0xe3, 0xde),
            side: rgb(0xee, 0xf3, 0xef),
            side_ink: rgb(0x33, 0x42, 0x3b),
            side_muted: rgb(0x56, 0x63, 0x5d),
            side_hover: rgb(0xdc, 0xe8, 0xdf),
            accent: rgb(0x2d, 0x6a, 0x4f),
            accent_ink: rgb(0xff, 0xff, 0xff),
            accent_soft: rgb(0xdc, 0xeb, 0xe2),
            good: rgb(0x2d, 0x8a, 0x5b),
            bad: rgb(0xb3, 0x26, 0x1e),
            code: rgb(0xee, 0xf1, 0xee),
            focus: rgb(0x37, 0x65, 0xa8),
        }
    }
}

/// The family used for titles and emphasis: the bold cut of the body font.
pub fn bold_family() -> egui::FontFamily {
    egui::FontFamily::Name("bold".into())
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

/// Atkinson Hyperlegible, drawn for readers with low vision (1, l and I
/// never look alike), is built into the app so every PC shows the same
/// letters; the system fonts and egui's own remain as fallbacks.
pub fn install_fonts(ctx: &egui::Context) {
    let sans: &[&str] = &["/System/Library/Fonts/SFNS.ttf", "C:\\Windows\\Fonts\\segoeui.ttf", "/usr/share/fonts/truetype/inter/Inter-Regular.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"];
    let mono: &[&str] = &["/System/Library/Fonts/SFNSMono.ttf", "C:\\Windows\\Fonts\\consola.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"];
    let mut fonts = egui::FontDefinitions::default();
    let fallback: Vec<String> = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    // System fonts first behind the built-in one, for characters it lacks.
    for (name, family, candidates) in [("system-sans", egui::FontFamily::Proportional, sans), ("system-mono", egui::FontFamily::Monospace, mono)] {
        if let Some(bytes) = candidates.iter().find_map(|path| std::fs::read(path).ok()) {
            fonts.font_data.insert(name.to_owned(), egui::FontData::from_owned(bytes));
            fonts.families.entry(family).or_default().insert(0, name.to_owned());
        }
    }
    fonts.font_data.insert("atkinson".to_owned(), egui::FontData::from_static(include_bytes!("../../assets/fonts/AtkinsonHyperlegible-Regular.ttf")));
    fonts.font_data.insert("atkinson-bold".to_owned(), egui::FontData::from_static(include_bytes!("../../assets/fonts/AtkinsonHyperlegible-Bold.ttf")));
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "atkinson".to_owned());
    let mut bold = vec!["atkinson-bold".to_owned()];
    bold.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or(fallback));
    fonts.families.insert(bold_family(), bold);
    ctx.set_fonts(fonts);
}

/// Decode a PNG carried inside the app into a texture.
pub fn texture(ctx: &egui::Context, name: &str, png: &[u8]) -> egui::TextureHandle {
    let image = image::load_from_memory(png).expect("built-in image is valid").to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()), egui::TextureOptions::LINEAR)
}

/// Apply the palette to egui's own widgets (buttons, text boxes, …).
pub fn apply(ctx: &egui::Context, p: &Palette, _dark: bool) {
    ctx.set_theme(egui::ThemePreference::Light);
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = p.paper;
    visuals.window_fill = p.surface;
    visuals.extreme_bg_color = p.paper; // text boxes
    visuals.faint_bg_color = p.code;
    visuals.code_bg_color = p.code;
    visuals.hyperlink_color = p.accent;
    visuals.selection.bg_fill = p.focus.gamma_multiply(0.45);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.focus);
    visuals.window_stroke = Stroke::new(1.0_f32, p.line);
    visuals.window_rounding = Rounding::same(18.0);
    visuals.window_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 28.0, spread: 0.0, color: Color32::from_black_alpha(28) };
    visuals.popup_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 4.0), blur: 14.0, spread: 0.0, color: Color32::from_black_alpha(22) };

    let w = &mut visuals.widgets;
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.ink);
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.rounding = Rounding::same(10.0);
        state.fg_stroke = Stroke::new(1.0_f32, p.ink);
    }
    w.inactive.bg_fill = p.surface;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT; // ghost buttons: outline only
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.hovered.bg_fill = p.code;
    w.hovered.weak_bg_fill = p.code;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    w.active.bg_fill = p.code;
    w.active.weak_bg_fill = p.code;
    w.active.bg_stroke = Stroke::new(1.0_f32, p.ink);
    w.open.weak_bg_fill = p.code;
    w.open.bg_stroke = Stroke::new(1.0_f32, p.muted);
    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.text_styles.insert(TextStyle::Body, FontId::proportional(16.0));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(15.0));
        style.text_styles.insert(TextStyle::Heading, bold(26.0));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(13.0));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(14.0, 8.0);
        style.spacing.interact_size.y = 34.0;
        style.spacing.scroll.bar_width = 8.0;
    });
}

/// A bordered panel that groups related content.
pub fn card<R>(ui: &mut egui::Ui, p: &Palette, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let out = egui::Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.line))
        .rounding(18.0)
        .inner_margin(Margin::symmetric(22.0, 20.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Left-aligned, never justified: justified text stretches the letters apart.
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), add).inner
        })
        .inner;
    ui.add_space(6.0);
    out
}

/// A small coloured label, e.g. "Installed".
pub fn tag(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::none().fill(bg).rounding(99.0).inner_margin(Margin::symmetric(8.0, 2.0)).show(ui, |ui| {
        ui.label(RichText::new(t_dyn(text)).size(12.5).color(fg));
    });
}

/// A small label above a title, in the town hall's green.
pub fn eyebrow(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let text = t_dyn(text);
    let mut chars = text.chars();
    let text = chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
    ui.label(RichText::new(text).font(bold(13.5)).color(p.accent));
}

pub fn title(ui: &mut egui::Ui, p: &Palette, heading: &str, subtitle: &str) {
    ui.label(RichText::new(t_dyn(heading)).font(bold(32.0)).color(p.ink));
    ui.add_space(2.0);
    ui.label(RichText::new(t_dyn(subtitle)).size(17.0).color(p.muted));
    ui.add_space(16.0);
}

pub fn h2(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(t_dyn(text)).font(bold(20.0)).color(p.ink));
}

pub fn muted(ui: &mut egui::Ui, p: &Palette, text: impl Into<String>) {
    ui.label(RichText::new(t_dyn(&text.into())).color(p.muted));
}

pub fn small(ui: &mut egui::Ui, p: &Palette, text: impl Into<String>) {
    ui.label(RichText::new(t_dyn(&text.into())).size(13.0).color(p.muted));
}

pub fn field_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(6.0);
    let text = t_dyn(text);
    let mut chars = text.chars();
    let text = chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
    ui.label(RichText::new(text).font(bold(13.5)).color(p.muted));
}

/// The one button per screen that carries the main action.
pub fn primary(ui: &mut egui::Ui, p: &Palette, text: &str, enabled: bool) -> egui::Response {
    let button = egui::Button::new(RichText::new(t_dyn(text)).font(bold(15.0)).color(p.accent_ink)).fill(p.accent).stroke(Stroke::NONE).rounding(10.0);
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
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        for skill in skills {
            egui::Frame::none()
                .fill(p.accent_soft.gamma_multiply(0.7))
                .rounding(8.0)
                .inner_margin(Margin::symmetric(10.0, 4.0))
                .show(ui, |ui| ui.label(RichText::new(t_dyn(skill.label())).size(13.0).color(Color32::from_rgb(0x1d, 0x46, 0x33))))
                .response
                .on_hover_text(t_dyn(skill.explanation()));
        }
    });
}
