//! Fonts for the text and the code in notes: bundled ones, and those installed on the computer.

use eframe::egui::{Context, FontData};
use fontique::{
    Collection, CollectionOptions, FamilyInfo, FontInfo, FontStyle, FontWeight, FontWidth,
    SourceCache, SourceCacheOptions,
};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, Once, OnceLock, PoisonError};

/// The fonts that are used without a choice.
pub const TEXT: &str = "Inter";
pub const CODE: &str = "Hack";
/// The font with serifs that comes with Flint.
pub const SERIF: &str = "Lora";
pub const LORA: &[u8] = include_bytes!("../assets/fonts/Lora.ttf");
pub const LORA_ITALIC: &[u8] = include_bytes!("../assets/fonts/Lora-Italic.ttf");

/// The different looks of a font. Some can also be made bold without another file.
pub struct Faces {
    pub plain: FontData,
    pub bold: FontData,
    /// Some fonts have none and are slanted instead.
    pub italic: Option<(FontData, FontData)>,
}

/// A font that can be chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub name: String,
    /// All of its letters are equally wide.
    pub mono: bool,
}

struct System {
    fonts: Collection,
    files: SourceCache,
}

static SYSTEM: LazyLock<Mutex<System>> = LazyLock::new(|| {
    let options = CollectionOptions { shared: false, system_fonts: true };
    let files = SourceCache::new(SourceCacheOptions::default());
    Mutex::new(System { fonts: Collection::new(options), files })
});

impl System {
    fn load(&mut self, font: &FontInfo) -> Option<FontData> {
        let (bytes, _) = font.load(Some(&mut self.files))?.into_raw_parts();
        Some(FontData::from_blob(bytes, font.index()))
    }

    fn face(&mut self, family: &FamilyInfo, style: FontStyle, weight: f32) -> Option<FontInfo> {
        let weight = FontWeight::new(weight);
        family.match_font(FontWidth::NORMAL, style, weight, false).cloned()
    }

    fn family(&mut self, name: &str) -> Option<Family> {
        let family = self.fonts.family_by_name(name)?;
        let plain = self.face(&family, FontStyle::Normal, 400.0)?;
        let data = self.load(&plain)?;
        let face = ttf_parser::Face::parse(data.bytes(), data.index).ok()?;
        // Symbols and other writings can be found, but notes cannot be written with only them.
        let wide = |c| face.glyph_hor_advance(face.glyph_index(c)?);
        let (narrow, wide) = (wide('i')?, wide('W')?);
        Some(Family { name: name.to_owned(), mono: narrow == wide })
    }
}

/// All installed fonts that have letters, by name. Looking for them may take a moment.
fn find() -> Vec<Family> {
    let mut system = SYSTEM.lock().unwrap_or_else(PoisonError::into_inner);
    let names: Vec<String> = system.fonts.family_names().map(str::to_owned).collect();
    // Some fonts have several names, of which the plain one says it best.
    let mut known: HashMap<_, String> = HashMap::new();
    for name in names {
        let Some(id) = system.fonts.family_id(&name) else { continue };
        let plain = system.fonts.family_name(id) == Some(name.as_str());
        if plain || !known.contains_key(&id) {
            known.insert(id, name);
        }
    }
    let mut all: Vec<Family> =
        known.into_values().filter_map(|name| system.family(&name)).collect();
    // Only the ones that are in use have to stay in memory.
    system.files.prune(0, false);
    all.retain(|f| ![SERIF, TEXT, CODE].contains(&f.name.as_str()));
    all.sort_by_key(|f| f.name.to_lowercase());
    all.dedup();
    all
}

/// The installed fonts, once they were found. The window is drawn again when that happens.
pub fn installed(ctx: &Context) -> Option<&'static [Family]> {
    static FOUND: OnceLock<Vec<Family>> = OnceLock::new();
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = FOUND.set(find());
            ctx.request_repaint();
        });
    });
    FOUND.get().map(Vec::as_slice)
}

/// The files of a font, or `None` for the one that is used without a choice.
pub fn faces(name: &str) -> Option<Faces> {
    if name.is_empty() {
        return None;
    }
    if name == SERIF {
        let (plain, italic) = (FontData::from_static(LORA), FontData::from_static(LORA_ITALIC));
        let italic = Some((italic.clone(), italic));
        return Some(Faces { bold: plain.clone(), plain, italic });
    }
    let mut system = SYSTEM.lock().unwrap_or_else(PoisonError::into_inner);
    let family = system.fonts.family_by_name(name)?;
    let mut face = |style, weight| {
        let font = system.face(&family, style, weight)?;
        let slanted = font.style() != FontStyle::Normal;
        (slanted == (style != FontStyle::Normal)).then(|| system.load(&font)).flatten()
    };
    let plain = face(FontStyle::Normal, 400.0).or_else(|| face(FontStyle::Italic, 400.0))?;
    let bold = face(FontStyle::Normal, 700.0).unwrap_or_else(|| plain.clone());
    let italic = face(FontStyle::Italic, 400.0);
    let both = face(FontStyle::Italic, 700.0);
    let italic = italic.map(|i| (i.clone(), both.unwrap_or(i)));
    Some(Faces { plain, bold, italic })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_font_is_complete() {
        let faces = faces(SERIF).unwrap();
        let (italic, _) = faces.italic.unwrap();
        for data in [&faces.plain, &italic] {
            let face = ttf_parser::Face::parse(data.bytes(), 0).unwrap();
            assert!(face.is_variable());
            let missing = "aZżółćęśąźń0–„”…".chars().find(|c| face.glyph_index(*c).is_none());
            assert_eq!(missing, None);
        }
    }

    #[test]
    fn installed_fonts_can_be_used() {
        assert!(faces("").is_none() && faces("No such font").is_none());
        // Whatever this computer has.
        let all = find();
        for f in &all {
            let faces = faces(&f.name).unwrap_or_else(|| panic!("{}", f.name));
            assert!(!faces.plain.bytes().is_empty());
        }
        let mut names: Vec<_> = all.iter().map(|f| &f.name).collect();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before);
    }
}
