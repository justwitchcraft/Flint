//! Flint's look: warm stone neutrals with a single ember accent, and the Inter typeface.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextFormat, epaint::text::VariationCoords,
};

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Window background, visible around the page.
    pub base: Color32,
    /// The page notes are written on.
    pub page: Color32,
    /// Inset surfaces: code, inputs, tables.
    pub inset: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub mark: Color32,
    pub green: Color32,
    pub red: Color32,
    pub blue: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                base: rgb(0x161412),
                page: rgb(0x1e1b19),
                inset: rgb(0x282420),
                hover: rgb(0x2e2925),
                line: rgb(0x35302b),
                text: rgb(0xe6dfd7),
                muted: rgb(0xa1978c),
                faint: rgb(0x6d645b),
                accent: rgb(0xf08a4b),
                accent_soft: rgb(0x46301f),
                mark: rgb(0x5a4a1e),
                green: rgb(0x8fbf7f),
                red: rgb(0xe5736b),
                blue: rgb(0x7fb0d0),
            }
        } else {
            Self {
                dark,
                base: rgb(0xeeeae4),
                page: rgb(0xfcfaf7),
                inset: rgb(0xf1ede7),
                hover: rgb(0xe5dfd7),
                line: rgb(0xdcd5cb),
                text: rgb(0x2b2622),
                muted: rgb(0x71675d),
                faint: rgb(0xa69c90),
                accent: rgb(0xc2551a),
                accent_soft: rgb(0xf8dfcd),
                mark: rgb(0xfbe9a6),
                green: rgb(0x4d8340),
                red: rgb(0xbb3f38),
                blue: rgb(0x31708f),
            }
        }
    }

    pub fn callout(&self, kind: &str) -> Color32 {
        match kind {
            "tip" | "hint" | "success" | "check" | "done" => self.green,
            "danger" | "error" | "bug" | "failure" | "fail" | "missing" => self.red,
            "warning" | "caution" | "attention" | "important" | "question" | "help" | "faq" => {
                self.accent
            }
            "quote" | "cite" | "example" => self.muted,
            _ => self.blue,
        }
    }
}

/// Text style with a real variable-font weight instead of a faked bold.
pub fn text(size: f32, weight: f32, italic: bool, color: Color32) -> TextFormat {
    let family = if italic { FontFamily::Name("italic".into()) } else { FontFamily::Proportional };
    TextFormat {
        font_id: FontId::new(size, family),
        color,
        coords: VariationCoords::new([(b"wght", weight)]),
        line_height: Some((size * 1.55).round()),
        ..Default::default()
    }
}

pub fn mono(size: f32, color: Color32) -> TextFormat {
    TextFormat {
        font_id: FontId::monospace(size),
        color,
        line_height: Some((size * 1.55).round()),
        ..Default::default()
    }
}

pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let inter = FontData::from_static(include_bytes!("../assets/fonts/Inter.ttf"));
    let italic = FontData::from_static(include_bytes!("../assets/fonts/Inter-Italic.ttf"));
    fonts.font_data.insert("inter".into(), inter.into());
    fonts.font_data.insert("inter-italic".into(), italic.into());
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    // Inter has its own glyphs at the icon code points, so icons need a family of their own.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["phosphor".into()]);
    let mut family = fonts.families[&FontFamily::Proportional].clone();
    family.insert(0, "inter-italic".into());
    fonts.families.insert(FontFamily::Name("italic".into()), family);
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context, p: &Palette) {
    let p = *p;
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        *v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = p.base;
        v.window_fill = p.page;
        v.window_stroke = Stroke::new(1.0, p.line);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(8);
        let alpha = if p.dark { 110 } else { 40 };
        let shadow =
            Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(alpha) };
        v.window_shadow = shadow;
        v.popup_shadow = shadow;
        v.extreme_bg_color = p.inset;
        v.faint_bg_color = p.inset;
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.accent_soft;
        v.selection.stroke = Stroke::new(1.0, p.accent);
        v.text_cursor.stroke = Stroke::new(2.0, p.accent);
        v.slider_trailing_fill = true;
        let w = &mut v.widgets;
        for (state, fill, fg) in [
            (&mut w.noninteractive, p.page, p.text),
            (&mut w.inactive, p.inset, p.muted),
            (&mut w.hovered, p.hover, p.text),
            (&mut w.active, p.accent_soft, p.text),
            (&mut w.open, p.hover, p.text),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.0, fg);
            state.corner_radius = CornerRadius::same(6);
            state.expansion = 0.0;
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        s.spacing.item_spacing = egui::vec2(8.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.window_margin = Margin::same(18);
        s.spacing.icon_width = 16.0;
        s.interaction.selectable_labels = false;
    });
}
