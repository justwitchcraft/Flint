//! User settings, stored outside the vault so notes folders stay clean.

use crate::edit::Look;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::{fs, io};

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
    /// How notes are shown in new tabs.
    pub look: Look,
    /// Shows buttons above text that was selected with the mouse.
    pub format_bar: bool,
    pub left: bool,
    pub right: bool,
    pub daily_folder: String,
    pub template_folder: String,
    /// Open notes, as written by versions that did not keep sessions yet.
    #[serde(skip_serializing)]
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
            look: Look::Live,
            format_bar: true,
            left: true,
            right: true,
            daily_folder: "Daily".into(),
            template_folder: "Templates".into(),
            open: Vec::new(),
        }
    }
}

impl Config {
    /// Settings that are missing or cannot be read keep their defaults.
    pub fn load(path: &Path) -> Self {
        let mut config = Self::default();
        let saved = fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let saved: Map<String, Value> = saved.unwrap_or_default();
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
        config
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
}

impl Paths {
    pub fn system() -> Self {
        let base = |name: &str, home: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(home)))
        };
        Self {
            config: base("XDG_CONFIG_HOME", ".config").map(|p| p.join("flint/config.json")),
            state: base("XDG_STATE_HOME", ".local/state").map(|p| p.join("flint")),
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
            "opacity": 0.5, "look": "Upside down"}"#;
        fs::write(&path, old).unwrap();
        let c = Config::load(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!((c.dark, c.opacity, c.font_size), (false, 0.5, 15.5));
        assert_eq!((c.look, c.open), (Look::Live, vec![PathBuf::from("A.md")]));
        assert_eq!(Config::load(Path::new("/nowhere")).opacity, 1.0);
    }
}
