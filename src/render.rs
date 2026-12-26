//! Pictures, and what clicks on links ask for.

use crate::diagram::Diagrams;
use crate::math::Formulas;
use crate::vault::is_note;
use eframe::egui::{self, TextureHandle};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub use crate::md::Dest;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Open { dest: Dest, new_tab: bool },
}

/// Decoded images, kept as textures. `None` marks a file that could not be decoded.
#[derive(Default)]
pub struct Images {
    files: HashMap<PathBuf, Option<TextureHandle>>,
    pub formulas: Formulas,
    pub diagrams: Diagrams,
}

impl Images {
    pub fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        if let Some(t) = self.files.get(path) {
            return t.clone();
        }
        let load = || {
            let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
            let mut img = img.decode().ok()?;
            if img.width().max(img.height()) > 2048 {
                img = img.thumbnail(2048, 2048);
            }
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            Some(ctx.load_texture(path.to_string_lossy(), pixels, egui::TextureOptions::LINEAR))
        };
        let texture = load();
        self.files.insert(path.to_owned(), texture.clone());
        texture
    }

    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// Reads a picture again the next time it is shown.
    pub fn forget(&mut self, path: &Path) {
        self.files.remove(path);
    }
}

/// Compares headings loosely, since links often drop punctuation.
pub fn same_heading(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>()
    };
    norm(a) == norm(b)
}

pub fn is_image(target: &str) -> bool {
    let ext = target.rsplit('.').next().unwrap_or("").to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp"].contains(&ext.as_str())
}

/// True when a link target names an attachment rather than a note.
pub fn is_attachment(target: &str) -> bool {
    let path = Path::new(target);
    path.extension().is_some_and(|e| e.len() <= 5 && !e.to_string_lossy().contains(' '))
        && !is_note(path)
}
