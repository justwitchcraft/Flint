//! User settings, stored outside the vault so notes folders stay clean.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::{fs, io};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Mode {
    Read,
    Edit,
    Split,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub vault: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub dark: bool,
    pub accent: [u8; 3],
    /// Opacity of the window background, from 0.3 to 1.
    pub opacity: f32,
    /// Ask the desktop to blur what shows through the window.
    pub blur: bool,
    pub font_size: f32,
    pub line_width: f32,
    pub mode: Mode,
    pub left: bool,
    pub right: bool,
    pub daily_folder: String,
    pub template_folder: String,
    pub open: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            vault: None,
            recent: Vec::new(),
            dark: true,
            accent: crate::theme::ACCENTS[0].1,
            opacity: 1.0,
            blur: true,
            font_size: 15.5,
            line_width: 740.0,
            mode: Mode::Read,
            left: true,
            right: true,
            daily_folder: "Daily".into(),
            template_folder: "Templates".into(),
            open: Vec::new(),
        }
    }
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
        Some(base.join("flint/config.json"))
    }

    /// Missing or unreadable settings fall back to defaults.
    pub fn load(path: &Path) -> Self {
        fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, serde_json::to_vec_pretty(self)?)
    }
}
