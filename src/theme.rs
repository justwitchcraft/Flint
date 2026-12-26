//! Flint's look: quiet neutrals tinted by one accent the user picks, and the Inter typeface.

use crate::fonts;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextFormat,
    epaint::text::{LayoutJob, VariationCoords},
};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub tone: Tone,
    pub prose: Prose,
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

/// What white, grey and black look like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tone {
    /// With a hint of the accent color.
    #[default]
    Neutral,
    Warm,
    Cool,
    /// Really black or white.
    Pure,
}

/// What the text of notes looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prose {
    /// Tells fonts apart.
    pub font: u64,
    /// The font has no italic letters of its own.
    pub slant: bool,
    /// Height of a line, relative to the size of the text.
    pub spacing: f32,
}

impl Default for Prose {
    fn default() -> Self {
        Self { font: 0, slant: false, spacing: SPACING }
    }
}

/// The usual height of a line.
pub const SPACING: f32 = 1.55;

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

/// How well a text in one color can be read on the other. From 4.5 on it is fine.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |c: Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b() + 0.05
    };
    let (a, b) = (luminance(a), luminance(b));
    a.max(b) / a.min(b)
}

/// A color by how light, how strong and of which hue it looks to people.
/// See <https://bottosson.github.io/posts/oklab/>.
fn oklch(light: f32, strong: f32, hue: f32) -> Color32 {
    let (b, a) = hue.to_radians().sin_cos();
    let (a, b) = (a * strong, b * strong);
    let l = (light + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (light - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (light - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s;
    let b = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    egui::Rgba::from_rgb(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)).into()
}

/// The hue of a color in degrees, in the same circle as in `oklch`.
fn hue(c: Color32) -> f32 {
    let c = egui::Rgba::from(c);
    let (r, g, b) = (c.r(), c.g(), c.b());
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_038 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    b.atan2(a).to_degrees().rem_euclid(360.0)
}

impl Palette {
    pub fn new(dark: bool, accent: [u8; 3], opacity: f32, tone: Tone) -> Self {
        let raw = Color32::from_rgb(accent[0], accent[1], accent[2]);
        let (tint, amount) = match tone {
            Tone::Neutral => (raw, if dark { 0.045 } else { 0.03 }),
            Tone::Warm => (rgb(0xd08a40), if dark { 0.055 } else { 0.085 }),
            Tone::Cool => (rgb(0x4682dc), if dark { 0.065 } else { 0.05 }),
            Tone::Pure => (raw, 0.0),
        };
        let grey = |v: u8| mix(Color32::from_gray(v), tint, amount);
        let pure = tone == Tone::Pure;
        let page = grey(match (dark, pure) {
            (true, false) => 0x1b,
            (true, true) => 0x00,
            (false, false) => 0xfc,
            (false, true) => 0xff,
        });
        // Any color can be picked, so shift it until text in that color is readable.
        let toward = if dark { Color32::WHITE } else { Color32::BLACK };
        let accent = (0..=20)
            .map(|i| mix(raw, toward, i as f32 * 0.05))
            .find(|c| contrast(*c, page) >= 4.5)
            .unwrap_or(toward);
        let shared = Self {
            dark,
            tone,
            prose: Prose::default(),
            opacity: opacity.clamp(0.0, 1.0),
            base: grey(if pure { 0x00 } else { 0x13 }),
            page,
            inset: grey(if pure { 0x18 } else { 0x26 }),
            hover: grey(if pure { 0x20 } else { 0x2c }),
            line: grey(if pure { 0x2a } else { 0x34 }),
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
            base: grey(if pure { 0xf3 } else { 0xec }),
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

    /// Colors for groups, which are easy to tell apart and none of them louder than the others.
    /// The one of the accent is left out, because that stands for what is open.
    pub fn group(&self, i: usize) -> Color32 {
        const HUES: [f32; 10] =
            [250.0, 150.0, 65.0, 350.0, 195.0, 105.0, 25.0, 310.0, 225.0, 280.0];
        let accent = hue(self.accent);
        let apart = |h: &&f32| ((*h - accent + 540.0) % 360.0 - 180.0).abs() > 24.0;
        let hues: Vec<f32> = HUES.iter().filter(apart).copied().collect();
        let (light, strong) = if self.dark { (0.74, 0.095) } else { (0.6, 0.115) };
        oklch(light, strong, hues[i % hues.len()])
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

/// Text in a note, in the font that was chosen for it.
pub fn prose(p: &Palette, size: f32, weight: f32, italic: bool, color: Color32) -> TextFormat {
    static FAMILIES: LazyLock<[FontFamily; 4]> = LazyLock::new(|| {
        ["prose", "prose-bold", "prose-italic", "prose-both"].map(|n| FontFamily::Name(n.into()))
    });
    // Fonts without weights in between only have two of them.
    let bold = weight >= 575.0;
    let slant = italic && p.prose.slant;
    let family = usize::from(bold) + if italic && !slant { 2 } else { 0 };
    let mut f = text(size, weight, false, color);
    f.font_id.family = FAMILIES[family].clone();
    f.italics = slant;
    f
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

/// Adds a text to a job. A mark after a sign can ask for a picture of it, such as a red heart, but
/// the first font that has the sign would draw it like a letter.
pub fn append(job: &mut LayoutJob, text: &str, gap: f32, format: TextFormat) {
    const PICTURE: char = '\u{fe0f}';
    if !text.contains(PICTURE) {
        return job.append(text, gap, format);
    }
    let mut picture = format.clone();
    picture.font_id.family = FontFamily::Name("emoji".into());
    let (mut from, mut gap) = (0, gap);
    let mut add = |range: std::ops::Range<usize>, format: &TextFormat| {
        if !range.is_empty() {
            job.append(&text[range], std::mem::take(&mut gap), format.clone());
        }
    };
    for (at, sign) in text.grapheme_indices(true).filter(|g| g.1.contains(PICTURE)) {
        add(from..at, &format);
        from = at + sign.len();
        add(at..from, &picture);
    }
    add(from..text.len(), &format);
}

pub const INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");
pub const INTER_ITALIC: &[u8] = include_bytes!("../assets/fonts/Inter-Italic.ttf");
pub const EMOJI: &[u8] = include_bytes!("../assets/fonts/Twemoji.ttf");

/// The font for code, which is the one that comes with egui.
pub fn mono_font() -> &'static [u8] {
    static FONT: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let fonts = FontDefinitions::default();
        let name = fonts.families.get(&FontFamily::Monospace).and_then(|f| f.first());
        name.and_then(|n| fonts.font_data.get(n)).map_or(INTER.to_vec(), |f| f.bytes().to_vec())
    });
    &FONT
}

/// The font of the text, for what is not drawn by the user interface.
pub fn inter() -> &'static ttf_parser::Face<'static> {
    static FACE: LazyLock<ttf_parser::Face<'static>> =
        LazyLock::new(|| ttf_parser::Face::parse(INTER, 0).expect("the font is part of the app"));
    &FACE
}

/// Makes the fonts known, among them the ones for text and code in notes. Those are the usual ones
/// if their names are empty or nobody knows them. Returns true if the text has no italic letters.
pub fn install_fonts(ctx: &egui::Context, text: &str, code: &str) -> bool {
    let mut fonts = FontDefinitions::default();
    let inter = FontData::from_static(INTER);
    let italic = FontData::from_static(INTER_ITALIC);
    fonts.font_data.insert("inter".into(), inter.into());
    fonts.font_data.insert("inter-italic".into(), italic.into());
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    // Inter has its own glyphs at the icon code points, so icons need a family of their own.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    if let Some(f) = fonts.font_data.get_mut("phosphor") {
        // Icons sit a little too low beside text.
        std::sync::Arc::make_mut(f).tweak.y_offset_factor -= 0.085;
    }
    // Emoji can take the place of icons in lists.
    let icons = vec!["phosphor".into(), "emoji".into()];
    fonts.families.insert(FontFamily::Name("icons".into()), icons);
    // Many systems have no emoji of their own, and signs of tasks are emoji, too.
    let emoji = FontData::from_static(EMOJI);
    fonts.font_data.insert("emoji".into(), emoji.into());
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        // The first font has the letters and digits.
        fonts.families.entry(family).or_default().insert(1, "emoji".into());
    }
    let pictures = vec!["emoji".into(), "inter".into()];
    fonts.families.insert(FontFamily::Name("emoji".into()), pictures);
    let usual = fonts.families[&FontFamily::Proportional].clone();
    let mut add = |family: &str, first: String| {
        let all = std::iter::once(first).chain(usual.iter().cloned()).collect();
        fonts.families.insert(FontFamily::Name(family.into()), all);
    };
    add("italic", "inter-italic".into());
    add("serif", "serif".into());
    let chosen = fonts::faces(text);
    let slant = chosen.as_ref().is_some_and(|f| f.italic.is_none());
    let mut data = vec![("serif", FontData::from_static(fonts::LORA))];
    let mut own = |name: &'static str, file: FontData| {
        data.push((name, file));
        name.to_owned()
    };
    let (mut plain, mut bold) = ("inter".to_owned(), "inter".to_owned());
    let (mut italic, mut both) = ("inter-italic".to_owned(), "inter-italic".to_owned());
    if let Some(f) = chosen {
        (plain, bold) = (own("text", f.plain), own("text-bold", f.bold));
        if let Some((i, b)) = f.italic {
            (italic, both) = (own("text-italic", i), own("text-both", b));
        }
    }
    add("prose", plain);
    add("prose-bold", bold);
    add("prose-italic", italic);
    add("prose-both", both);
    if let Some(f) = fonts::faces(code) {
        data.push(("code", f.plain));
        let family = fonts.families.entry(FontFamily::Monospace).or_default();
        family.insert(0, "code".into());
    }
    fonts.font_data.extend(data.into_iter().map(|(name, file)| (name.to_owned(), file.into())));
    ctx.set_fonts(fonts);
    slant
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
    fn marked_signs_become_pictures() {
        let parts = |text: &str| {
            let mut job = LayoutJob::default();
            append(
                &mut job,
                text,
                5.0,
                TextFormat::simple(FontId::proportional(16.0), Color32::RED),
            );
            assert_eq!(job.text, text);
            assert!(job.sections.iter().skip(1).all(|s| s.leading_space == 0.0));
            let part = |s: &egui::text::LayoutSection| {
                let picture = s.format.font_id.family == FontFamily::Name("emoji".into());
                (text[s.byte_range.start.0..s.byte_range.end.0].to_owned(), picture)
            };
            job.sections.iter().map(part).collect::<Vec<_>>()
        };
        let part = |text: &str, picture| (text.to_owned(), picture);
        assert_eq!(parts("a \u{2764} b"), [part("a \u{2764} b", false)]);
        assert_eq!(
            parts("a \u{2764}\u{fe0f} b"),
            [part("a ", false), part("\u{2764}\u{fe0f}", true), part(" b", false)]
        );
        assert_eq!(parts("1\u{fe0f}\u{20e3}"), [part("1\u{fe0f}\u{20e3}", true)]);
        assert_eq!(parts(""), [part("", false)]);
    }

    #[test]
    fn every_accent_stays_readable() {
        let extremes = [[0, 0, 0], [255, 255, 255], [0, 0, 255], [255, 255, 0]];
        for accent in ACCENTS.iter().map(|a| a.1).chain(extremes) {
            for dark in [true, false] {
                for tone in [Tone::Neutral, Tone::Warm, Tone::Cool, Tone::Pure] {
                    let p = Palette::new(dark, accent, 1.0, tone);
                    let about = format!("{accent:?}, dark: {dark}, {tone:?}");
                    assert!(contrast(p.accent, p.page) >= 4.5, "{about}");
                    assert!(contrast(p.text, p.page) >= 7.0, "{about}");
                    assert!(contrast(p.muted, p.page) >= 4.5, "{about}");
                }
            }
        }
    }
}
