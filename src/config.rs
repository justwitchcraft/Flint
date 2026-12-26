//! User settings, stored outside the vault so notes folders stay clean.

use crate::common::mix;
use crate::edit::Look;
use crate::theme::{Palette, Prose, SPACING, Tone};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub vault: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    /// Dark or light, as the desktop prefers.
    pub follow: bool,
    pub dark: bool,
    pub accent: [u8; 3],
    pub tone: Tone,
    /// Opacity of the window background, from 0.3 to 1.
    pub opacity: f32,
    /// Ask the desktop to blur what shows through the window.
    pub blur: bool,
    /// Pages of PDF files are dark as well while the theme is.
    pub dark_pages: bool,
    /// How large everything is, with 1 as the usual size.
    pub zoom: f32,
    /// The fonts for the text and the code in notes. Empty ones are those that Flint always has.
    pub text_font: String,
    pub code_font: String,
    pub font_size: f32,
    /// Height of a line, relative to the size of the text.
    pub spacing: f32,
    pub line_width: f32,
    /// How notes are shown in new tabs.
    pub look: Look,
    /// Shows buttons above text that was selected with the mouse.
    pub format_bar: bool,
    /// Shows what a link leads to when the pointer rests on it.
    pub previews: bool,
    /// Points out misspelled words.
    pub spelling: bool,
    /// The dictionaries for that, by their codes. `None` uses one for every language there is.
    pub dictionaries: Option<Vec<String>>,
    /// Keeps older versions of notes, outside of the vault.
    pub history: bool,
    /// Folders that are offered to other devices while they are open.
    pub served: Vec<PathBuf>,
    pub left: bool,
    pub right: bool,
    /// Widths of the panels at the left and right.
    pub panels: [f32; 2],
    /// Size of the window when it was used last, without the zoom, and whether it was maximized.
    pub window: [f32; 2],
    pub maximized: bool,
    /// Shows a calendar in the left panel.
    pub calendar: bool,
    /// Shows what the open note is connected with in the right panel.
    pub map: bool,
    /// Whether weeks begin on Sunday. Without this it depends on the country.
    pub sunday: Option<bool>,
    /// Lists tasks under their notes instead of by date.
    pub tasks_by_note: bool,
    /// Writes the day into tasks that are done. `None` does what the Tasks plugin would do.
    pub dated_tasks: Option<bool>,
    /// The note that new tasks go to. If this is empty, it is the one for today.
    pub inbox: String,
    /// Shortcuts that were changed, by the name of the command. An empty text means none.
    pub keys: BTreeMap<String, String>,
    /// Emoji that were inserted lately, the last one first.
    pub emoji: Vec<String>,
    /// Folders in the vault. Empty ones follow Obsidian or a default.
    pub daily_notes: String,
    pub templates: String,
    pub attachments: String,
    /// Written by older versions and only read to take them over.
    #[serde(skip_serializing)]
    pub open: Vec<PathBuf>,
    #[serde(skip_serializing)]
    pub daily_folder: String,
    #[serde(skip_serializing)]
    pub template_folder: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            vault: None,
            recent: Vec::new(),
            follow: true,
            dark: true,
            accent: crate::theme::ACCENTS[0].1,
            tone: Tone::default(),
            opacity: 1.0,
            blur: true,
            dark_pages: false,
            zoom: 1.0,
            text_font: String::new(),
            code_font: String::new(),
            font_size: 15.5,
            spacing: SPACING,
            line_width: 740.0,
            look: Look::Live,
            format_bar: true,
            previews: true,
            spelling: true,
            dictionaries: None,
            history: true,
            served: Vec::new(),
            left: true,
            right: true,
            panels: [250.0, 240.0],
            window: [1200.0, 780.0],
            maximized: false,
            calendar: false,
            map: true,
            sunday: None,
            tasks_by_note: false,
            dated_tasks: None,
            inbox: String::new(),
            keys: BTreeMap::new(),
            emoji: Vec::new(),
            daily_notes: String::new(),
            templates: String::new(),
            attachments: String::new(),
            open: Vec::new(),
            daily_folder: String::new(),
            template_folder: String::new(),
        }
    }
}

impl Config {
    /// Settings that are missing or cannot be read keep their defaults.
    pub fn load(path: &Path) -> Self {
        let mut config = Self::default();
        let saved = fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let saved: Map<String, Value> = saved.unwrap_or_default();
        // Older versions had no choice but dark or light, and that was made by hand.
        config.follow = !saved.contains_key("dark");
        let Ok(Value::Object(mut all)) = serde_json::to_value(&config) else { return config };
        for (key, value) in saved {
            let old = all.insert(key.clone(), value);
            match serde_json::from_value(Value::Object(all.clone())) {
                Ok(c) => config = c,
                Err(_) => {
                    all.remove(&key);
                    all.extend(old.map(|v| (key, v)));
                }
            }
        }
        // Older versions always wrote these, so only keep what differs from their defaults.
        for (old, new, default) in [
            (&mut config.daily_folder, &mut config.daily_notes, "Daily"),
            (&mut config.template_folder, &mut config.templates, "Templates"),
        ] {
            let old = std::mem::take(old);
            if new.is_empty() && old != default {
                *new = old;
            }
        }
        config
    }

    /// Tells the chosen fonts apart from others.
    pub fn fonts(&self) -> u64 {
        mix((&self.text_font, &self.code_font))
    }

    /// All colors, and how text looks. `slant` is what installing the fonts returned.
    pub fn palette(&self, slant: bool) -> Palette {
        let spacing = self.spacing.clamp(1.2, 2.4);
        let prose = Prose { font: self.fonts(), slant, spacing };
        Palette { prose, ..Palette::new(self.dark, self.accent, self.opacity, self.tone) }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        crate::vault::write_atomic(path, &serde_json::to_string_pretty(self)?)
    }
}

/// Where Flint keeps its own files. Where a path is missing, nothing is kept.
#[derive(Clone, Default)]
pub struct Paths {
    pub config: Option<PathBuf>,
    /// Things worth keeping between runs, such as open tabs.
    pub state: Option<PathBuf>,
    /// Folders where dictionaries can be. The first one belongs to Flint.
    pub dictionaries: Vec<PathBuf>,
}

impl Paths {
    /// Where things about a folder are kept that do not belong into it.
    pub fn about(&self, root: &Path) -> Option<PathBuf> {
        let bytes = root.as_os_str().as_encoded_bytes();
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        Some(self.state.as_ref()?.join(format!("{name}-{hash:016x}")))
    }

    pub fn system() -> Self {
        let place =
            |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let base = |name: &str, windows: &str, mac: &str, other: &str| {
            let home = || {
                if cfg!(windows) {
                    return place(windows);
                }
                Some(place("HOME")?.join(if cfg!(target_os = "macos") { mac } else { other }))
            };
            place(name).or_else(home)
        };
        const MAC: &str = "Library/Application Support";
        let config = base("XDG_CONFIG_HOME", "APPDATA", MAC, ".config").map(|p| p.join("flint"));
        let state = base("XDG_STATE_HOME", "LOCALAPPDATA", MAC, ".local/state");
        Self {
            dictionaries: crate::spell::folders(config.as_ref().map(|c| c.join("dictionaries"))),
            config: config.map(|c| c.join("config.json")),
            // What was open lies beside the settings on a Mac, but not among them.
            state: state
                .map(|p| p.join(if cfg!(target_os = "macos") { "flint/state" } else { "flint" })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bad_setting_does_not_reset_the_others() {
        let path = std::env::temp_dir().join(format!("flint-config-{}.json", std::process::id()));
        let old = r#"{"dark": false, "mode": "Split", "font_size": "big", "open": ["A.md"],
            "opacity": 0.5, "look": "Upside down",
            "daily_folder": "Daily", "template_folder": "Forms"}"#;
        fs::write(&path, old).unwrap();
        let c = Config::load(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!((c.dark, c.opacity, c.font_size), (false, 0.5, 15.5));
        assert_eq!((c.look, c.open), (Look::Live, vec![PathBuf::from("A.md")]));
        assert_eq!((c.daily_notes, c.templates), (String::new(), "Forms".into()));
        assert!(!c.follow);
        let new = Config::load(Path::new("/nowhere"));
        assert_eq!((new.opacity, new.follow), (1.0, true));
    }
}
