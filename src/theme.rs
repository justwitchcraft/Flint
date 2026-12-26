//! Flint's look: quiet neutrals tinted by one accent the user picks, and the Inter typeface.

use crate::math::Pen;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextFormat,
    epaint::text::{
        GlyphBitmap, GlyphRasterizer, GlyphRasterizerRequest, RasterizedGlyph, VariationCoords,
    },
    vec2,
};
use egui_phosphor::regular as icon;
use std::sync::LazyLock;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Opacity of the window background, from 0 to 1.
    pub opacity: f32,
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
    pub amber: Color32,
    pub green: Color32,
    pub red: Color32,
    pub blue: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Accent colors offered in the settings. The first one is the default.
pub const ACCENTS: [(&str, [u8; 3]); 6] = [
    ("Violet", [0xb0, 0x88, 0xf9]),
    ("Ember", [0xf0, 0x8a, 0x4b]),
    ("Rose", [0xee, 0x7c, 0xa4]),
    ("Sky", [0x6c, 0xb4, 0xee]),
    ("Moss", [0x86, 0xc0, 0x7a]),
    ("Gold", [0xdd, 0xb2, 0x4e]),
];

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |c: Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b() + 0.05
    };
    let (a, b) = (luminance(a), luminance(b));
    a.max(b) / a.min(b)
}

impl Palette {
    pub fn new(dark: bool, accent: [u8; 3], opacity: f32) -> Self {
        let raw = Color32::from_rgb(accent[0], accent[1], accent[2]);
        let grey = |v: u8| mix(Color32::from_gray(v), raw, if dark { 0.045 } else { 0.03 });
        let page = grey(if dark { 0x1b } else { 0xfc });
        // Any color can be picked, so shift it until text in that color is readable.
        let toward = if dark { Color32::WHITE } else { Color32::BLACK };
        let accent = (0..=20)
            .map(|i| mix(raw, toward, i as f32 * 0.05))
            .find(|c| contrast(*c, page) >= 4.5)
            .unwrap_or(toward);
        let shared = Self {
            dark,
            opacity: opacity.clamp(0.0, 1.0),
            base: grey(0x13),
            page,
            inset: grey(0x26),
            hover: grey(0x2c),
            line: grey(0x34),
            text: grey(0xe4),
            muted: grey(0x9c),
            faint: grey(0x6a),
            accent,
            accent_soft: mix(page, accent, if dark { 0.24 } else { 0.18 }),
            mark: rgb(0x5a4a1e),
            amber: rgb(0xe3a857),
            green: rgb(0x8fbf7f),
            red: rgb(0xe5736b),
            blue: rgb(0x7fb0d0),
        };
        if dark {
            return shared;
        }
        Self {
            base: grey(0xec),
            inset: grey(0xf0),
            hover: grey(0xe2),
            line: grey(0xd8),
            text: grey(0x24),
            muted: grey(0x68),
            faint: grey(0x9c),
            mark: rgb(0xfbe9a6),
            amber: rgb(0x9a6411),
            green: rgb(0x4d8340),
            red: rgb(0xbb3f38),
            blue: rgb(0x31708f),
            ..shared
        }
    }

    /// Window background, letting the desktop show through.
    pub fn base_fill(&self) -> Color32 {
        self.base.gamma_multiply(self.opacity)
    }

    /// Page background. It is painted over the window background, so it needs less paint.
    pub fn page_fill(&self) -> Color32 {
        self.page.gamma_multiply(self.opacity * self.opacity)
    }

    pub fn callout(&self, kind: &str) -> Color32 {
        match kind {
            "tip" | "hint" | "success" | "check" | "done" => self.green,
            "danger" | "error" | "bug" | "failure" | "fail" | "missing" => self.red,
            "warning" | "caution" | "attention" | "important" | "question" | "help" | "faq" => {
                self.amber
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

/// Signs of tasks that the fonts lack, and the icons that are drawn for them.
const SIGNS: [(char, &str); 16] = [
    ('\u{1f4c5}', icon::CALENDAR_BLANK),
    ('\u{1f4c6}', icon::CALENDAR_BLANK),
    ('\u{1f5d3}', icon::CALENDAR_BLANK),
    ('\u{23f3}', icon::HOURGLASS_MEDIUM),
    ('\u{231b}', icon::HOURGLASS_MEDIUM),
    ('\u{1f6eb}', icon::FLAG),
    ('\u{2795}', icon::PLUS),
    ('\u{2705}', icon::CHECK),
    ('\u{274c}', icon::X),
    ('\u{274e}', icon::X),
    ('\u{1f53a}', icon::CARET_DOUBLE_UP),
    ('\u{23eb}', icon::CARET_DOUBLE_UP),
    ('\u{1f53c}', icon::CARET_UP),
    ('\u{1f53d}', icon::CARET_DOWN),
    ('\u{23ec}', icon::CARET_DOUBLE_DOWN),
    ('\u{1f501}', icon::ARROWS_CLOCKWISE),
];

/// Draws a sign that no font has.
fn sign(r: &GlyphRasterizerRequest) -> Option<RasterizedGlyph> {
    static ICONS: LazyLock<Option<ttf_parser::Face<'static>>> = LazyLock::new(|| {
        ttf_parser::Face::parse(egui_phosphor::Variant::Regular.font_bytes(), 0).ok()
    });
    let c = r.cluster.chars().next()?;
    let icon = SIGNS.iter().find(|s| s.0 == c)?.1.chars().next()?;
    let face = ICONS.as_ref()?;
    let glyph = face.glyph_index(icon)?;
    let scale = r.font_size_px / f32::from(face.units_per_em());
    // Icons reach down to the lower end of the letters.
    let (up, side) = (r.font_size_px * 0.87, r.font_size_px.ceil() as u32 + 2);
    let mut pen = Pen {
        path: PathBuilder::new(),
        x: 1.0 + r.subpixel_offset_px,
        y: 1.0 + r.font_size_px + f32::from(face.descender()) * scale,
        scale: vec2(scale, scale),
    };
    face.outline_glyph(glyph, &mut pen)?;
    let mut map = Pixmap::new(side, side)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    let path = pen.path.finish()?;
    map.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    let pixels = map.pixels().iter().map(|p| Color32::from_white_alpha(p.alpha())).collect();
    let image = egui::ColorImage::new([side as usize; 2], pixels);
    let offset_px = vec2(-1.0, -1.0 - up);
    let bitmap = GlyphBitmap { image, offset_px, is_color: false };
    let advance = f32::from(face.glyph_hor_advance(glyph)?) * scale;
    Some(RasterizedGlyph { bitmap, advance_px: advance })
}

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");

/// The font of the text, for what is not drawn by the user interface.
pub fn inter() -> &'static ttf_parser::Face<'static> {
    static FACE: LazyLock<ttf_parser::Face<'static>> =
        LazyLock::new(|| ttf_parser::Face::parse(INTER, 0).expect("the font is part of the app"));
    &FACE
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let inter = FontData::from_static(INTER);
    let italic = FontData::from_static(include_bytes!("../assets/fonts/Inter-Italic.ttf"));
    fonts.font_data.insert("inter".into(), inter.into());
    fonts.font_data.insert("inter-italic".into(), italic.into());
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    // Inter has its own glyphs at the icon code points, so icons need a family of their own.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    if let Some(f) = fonts.font_data.get_mut("phosphor") {
        // Icons sit a little too low beside text.
        std::sync::Arc::make_mut(f).tweak.y_offset_factor -= 0.085;
    }
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["phosphor".into()]);
    let mut family = fonts.families[&FontFamily::Proportional].clone();
    family.insert(0, "inter-italic".into());
    fonts.families.insert(FontFamily::Name("italic".into()), family);
    ctx.set_fonts(fonts);
    ctx.add_glyph_rasterizer(GlyphRasterizer::new("flint signs", sign));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_accent_stays_readable() {
        let extremes = [[0, 0, 0], [255, 255, 255], [0, 0, 255], [255, 255, 0]];
        for accent in ACCENTS.iter().map(|a| a.1).chain(extremes) {
            for dark in [true, false] {
                let p = Palette::new(dark, accent, 1.0);
                assert!(contrast(p.accent, p.page) >= 4.5, "{accent:?}, dark: {dark}");
                assert!(contrast(p.text, p.page) >= 7.0, "{accent:?}, dark: {dark}");
            }
        }
    }
}
