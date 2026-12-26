//! Turns drawings in SVG into pictures, with the same fonts as the rest of Flint.

use crate::theme;
use eframe::egui::epaint::text::{FallbackRequest, FontData as Found, FontProvider as _};
use eframe::egui::{Color32, ColorImage, FontFamily, Vec2, vec2};
use egui_system_font_provider::SystemFontProvider;
use regex::Regex;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{
    self, FontData, FontFamily as Family, FontKey, FontResolver, FontStyle, ImageHrefResolver,
    Resolvers,
};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

/// The largest picture in pixels, in each direction and altogether.
const LARGEST: f32 = 8000.0;
const PIXELS: f32 = 30e6;

const PLAIN: FontKey = FontKey(0);
const ITALIC: FontKey = FontKey(1);
const MONO: FontKey = FontKey(2);
const EMOJI: FontKey = FontKey(3);

/// Fonts of the system that were needed for a letter, after the ones above.
#[derive(Default)]
struct Others {
    found: Vec<Found>,
    letters: HashMap<char, Option<FontKey>>,
}

struct Fonts {
    system: SystemFontProvider,
    others: Mutex<Others>,
}

static FONTS: LazyLock<Fonts> =
    LazyLock::new(|| Fonts { system: SystemFontProvider::new(), others: Mutex::default() });

impl Fonts {
    fn bundled(key: FontKey) -> Option<&'static [u8]> {
        match key {
            PLAIN => Some(theme::INTER),
            ITALIC => Some(theme::INTER_ITALIC),
            MONO => Some(theme::mono_font()),
            EMOJI => Some(theme::EMOJI),
            _ => None,
        }
    }

    /// Looks for an installed font that has a letter.
    fn other(&self, c: char) -> Option<FontKey> {
        let mut others = self.others.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = others.letters.get(&c) {
            return *known;
        }
        let family = FontFamily::Proportional;
        let ask = FallbackRequest { cluster: &c.to_string(), family: &family };
        let key = self.system.font_for(&ask).map(|font| {
            others.found.push(font.data);
            FontKey(EMOJI.0 + others.found.len() as u64)
        });
        others.letters.insert(c, key);
        key
    }
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fonts")
    }
}

impl FontResolver for Fonts {
    fn select_font(&self, font: &usvg::Font) -> Option<FontKey> {
        let mono = |f: &Family| match f {
            Family::Monospace => true,
            Family::Named(name) => name.to_lowercase().contains("mono"),
            _ => false,
        };
        Some(match font.style() {
            _ if font.families().first().is_some_and(mono) => MONO,
            FontStyle::Normal => PLAIN,
            _ => ITALIC,
        })
    }

    fn select_fallback(&self, c: char, _: &usvg::Font, used: &[FontKey]) -> Option<FontKey> {
        let has = |key: &FontKey| {
            let face = Self::bundled(*key).and_then(|f| ttf_parser::Face::parse(f, 0).ok());
            face.is_some_and(|f| f.glyph_index(c).is_some())
        };
        let near = [EMOJI, PLAIN].into_iter().find(|k| !used.contains(k) && has(k));
        near.or_else(|| self.other(c)).filter(|k| !used.contains(k))
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        if let Some(font) = Self::bundled(key) {
            return Some(FontData::new(font, 0));
        }
        let others = self.others.lock().unwrap_or_else(PoisonError::into_inner);
        let font = others.found.get((key.0 - EMOJI.0) as usize - 1)?;
        Some(FontData { data: font.font.clone(), index: font.index })
    }
}

/// A drawing that can be painted in any size.
pub struct Drawing {
    tree: usvg::Tree,
    /// What is drawn on, without the empty edges.
    corner: Vec2,
    pub size: Vec2,
}

impl Drawing {
    /// Reads a drawing. With `trim`, empty space around it is left out.
    pub fn new(svg: &str, trim: bool) -> Result<Self, String> {
        let options = usvg::Options { font_family: "Inter".to_owned(), ..Default::default() };
        // Pictures inside of the drawing are fine, but it must not open any files.
        let resolve_data = ImageHrefResolver::default_data_resolver();
        let image_href =
            ImageHrefResolver { resolve_data, resolve_string: Box::new(|_, _, _| None) };
        let resolvers = Resolvers { font: &*FONTS, image_href };
        let tree = usvg::Tree::from_str(svg, &options, &resolvers).map_err(|e| e.to_string())?;
        let (mut corner, mut size) = (Vec2::ZERO, vec2(tree.size().width(), tree.size().height()));
        if trim {
            let used = tree.root().abs_layer_bounding_box().ok_or("There is nothing in it")?;
            let (from, to) = (vec2(used.left(), used.top()), vec2(used.right(), used.bottom()));
            // Half a point keeps the edges of lines smooth.
            corner = (from - vec2(0.5, 0.5)).max(Vec2::ZERO);
            size = (to + vec2(0.5, 0.5)).min(size) - corner;
        }
        if !(size.x >= 1.0 && size.y >= 1.0) {
            return Err("There is nothing in it".to_owned());
        }
        Ok(Self { tree, corner, size })
    }

    /// The nearest scale at which this is not too large for a picture.
    pub fn scale(&self, wanted: f32) -> f32 {
        let longest = self.size.max_elem();
        wanted.min(LARGEST / longest).min((PIXELS / (self.size.x * self.size.y)).sqrt())
    }

    /// The drawing for a web page, where it looks the same with any fonts. What it refers to gets
    /// names that begin with `name`, because all drawings on a page share theirs.
    pub fn written(&self, name: &str) -> String {
        let options = usvg::WriteOptions {
            id_prefix: Some(name.to_owned()),
            coordinates_precision: 3,
            transforms_precision: 5,
            indent: usvg::Indent::None,
            ..Default::default()
        };
        let svg = self.tree.to_string(&options);
        let inner = svg.find("<svg").and_then(|at| Some(at + svg[at..].find('>')? + 1));
        let (x, y, w, h) = (self.corner.x, self.corner.y, self.size.x, self.size.y);
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
             viewBox=\"{x} {y} {w} {h}\">{}",
            &svg[inner.unwrap_or(svg.len())..]
        )
    }

    pub fn paint(&self, scale: f32) -> Option<ColorImage> {
        let (w, h) = ((self.size.x * scale).ceil(), (self.size.y * scale).ceil());
        let mut map = Pixmap::new((w as u32).max(1), (h as u32).max(1))?;
        let place = Transform::from_translate(-self.corner.x, -self.corner.y);
        resvg::render(&self.tree, place.post_scale(scale, scale), &mut map.as_mut());
        let pixel = |p: &resvg::tiny_skia::PremultipliedColorU8| {
            Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha())
        };
        let size = [map.width() as usize, map.height() as usize];
        Some(ColorImage::new(size, map.pixels().iter().map(pixel).collect()))
    }
}

/// The size that a drawing says it has. Only its first tag is needed for this.
pub fn size(svg: &str) -> Option<Vec2> {
    static COMMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("(?s)<!--.*?-->").expect("a valid pattern"));
    let svg = COMMENT.replace_all(svg, "");
    let tag = &svg[svg.find("<svg")?..];
    let tag = &tag[..tag.find('>')?];
    let value = |name: &str| {
        let at = tag.match_indices(name).find(|(i, _)| {
            let after = tag[i + name.len()..].trim_start();
            tag[..*i].ends_with(char::is_whitespace) && after.starts_with('=')
        });
        let rest = tag[at?.0 + name.len()..].trim_start().strip_prefix('=')?.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest[1..].split(quote).next()
    };
    let length = |name: &str| {
        let text = value(name)?.trim();
        let unit = text.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        let number: f32 = text[..text.len() - unit.len()].parse().ok()?;
        let points = match unit {
            "" | "px" => 1.0,
            "pt" => 4.0 / 3.0,
            "pc" => 16.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            _ => return None,
        };
        Some(number * points)
    };
    let view: Vec<f32> = value("viewBox")
        .map(|v| v.split([' ', ',']).filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_default();
    let view = (view.len() == 4).then(|| vec2(view[2], view[3]));
    let size = match (length("width"), length("height"), view) {
        (Some(w), Some(h), _) => vec2(w, h),
        (Some(w), None, Some(v)) => vec2(w, w * v.y / v.x),
        (None, Some(h), Some(v)) => vec2(h * v.x / v.y, h),
        (None, None, Some(v)) => v,
        _ => return None,
    };
    Some(size).filter(|s| s.is_finite() && s.min_elem() >= 1.0)
}

/// A color as it is written in SVG: by name, as numbers or as `#f80`.
pub fn color(text: &str) -> Option<Color32> {
    if let Ok(c) = Color32::from_hex(text) {
        return Some(c);
    }
    let fits = |c: char| c.is_ascii_alphanumeric() || "(),.% -".contains(c);
    if text == "none" || !text.chars().all(fits) {
        return None;
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">
        <rect width="9" height="9" fill="{text}"/></svg>"#
    );
    let picture = Drawing::new(&svg, false).ok()?.paint(1.0)?;
    Some(picture[(4, 4)]).filter(|c| c.a() == 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_are_painted_without_their_edges() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60">
            <rect x="20" y="10" width="40" height="30" fill="#ff0000"/></svg>"##;
        let all = Drawing::new(svg, false).unwrap();
        assert_eq!(all.size, vec2(100.0, 60.0));
        let trimmed = Drawing::new(svg, true).unwrap();
        assert_eq!(trimmed.size, vec2(41.0, 31.0));
        let picture = trimmed.paint(2.0).unwrap();
        assert_eq!(picture.resolution(), [82, 62]);
        assert_eq!(picture[(40, 30)], Color32::from_rgb(255, 0, 0));
        assert_eq!(picture[(0, 0)], Color32::TRANSPARENT);
        assert!(Drawing::new("<svg", false).is_err());
        assert!(Drawing::new(r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#, true).is_err());
    }

    #[test]
    fn drawings_cannot_open_files() {
        let path = std::env::temp_dir().join(format!("flint-svg-{}.svg", std::process::id()));
        let red = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">
            <rect width="8" height="8" fill="#ff0000"/></svg>"##;
        std::fs::write(&path, red).unwrap();
        let middle = |link: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">
                <image href="{link}" width="8" height="8"/></svg>"#
            );
            Drawing::new(&svg, false).unwrap().paint(1.0).unwrap()[(4, 4)]
        };
        let inside: String = red.bytes().map(|b| format!("%{b:02x}")).collect();
        let shown = middle(&format!("data:image/svg+xml,{inside}"));
        let opened = middle(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert_eq!((shown, opened), (Color32::RED, Color32::TRANSPARENT));
    }

    #[test]
    fn the_first_tag_tells_the_size() {
        let same = |tag: &str, w: f32, h: f32| {
            let svg =
                format!("<!-- <svg width='1'> --><svg xmlns='http://www.w3.org/2000/svg' {tag}>");
            let quick = size(&svg).unwrap();
            assert!((quick - vec2(w, h)).length() < 0.01, "{tag}: {quick}");
            let whole = Drawing::new(&(svg + "<rect width='1' height='1'/></svg>"), false).unwrap();
            assert!((whole.size - quick).length() < 0.01, "{tag}: {}", whole.size);
        };
        same("width='30' height=\"20px\"", 30.0, 20.0);
        same("viewBox='0 0 40 10'", 40.0, 10.0);
        same("viewBox='0,0,40,10' width='20'", 20.0, 5.0);
        same("viewBox='0 0 40 10' height='20' stroke-width='3'", 80.0, 20.0);
        same("width='1in' height='2.54cm'", 96.0, 96.0);
        same("width = '72pt' height='6pc' viewBox='0 0 1 1'", 96.0, 96.0);
        assert_eq!(size("<svg width='50%'>"), None);
        assert_eq!(size("text"), None);
    }

    #[test]
    fn colors_are_understood() {
        let rgb = |r, g, b| Some(Color32::from_rgb(r, g, b));
        assert_eq!(color("#f80"), rgb(255, 136, 0));
        assert_eq!(color("#ff8800"), rgb(255, 136, 0));
        assert_eq!(color("orange"), rgb(255, 165, 0));
        assert_eq!(color("rgb(1, 2, 3)"), rgb(1, 2, 3));
        assert_eq!((color("none"), color("\"/><path")), (None, None));
    }

    #[test]
    fn letters_come_from_the_bundled_fonts() {
        let wide = |text: &str, more: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="900" height="60">
                <text x="10" y="40" font-size="20" font-family="Inter" {more}>{text}</text></svg>"#
            );
            Drawing::new(&svg, true).unwrap().size.x
        };
        let plain = wide("Zażółć gęślą", "");
        assert!(plain > 80.0);
        assert!(wide("Zażółć gęślą", r#"font-weight="700""#) > plain);
        // The emoji is in color and not from Inter.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="60">
            <text x="10" y="40" font-size="30">🎉</text></svg>"#;
        let picture = Drawing::new(svg, true).unwrap().paint(1.0).unwrap();
        let colorful = |c: &Color32| c.r().abs_diff(c.b()) > 80;
        assert!(picture.pixels().iter().any(colorful));
    }
}
