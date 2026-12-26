//! Which server a folder is connected to.

use super::key::Key;
use super::shelf::there;
use super::wire::address;
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// As it was typed.
    pub address: String,
    pub key: Key,
}

fn file(state: &Path) -> PathBuf {
    state.join("sync/link.json")
}

impl Link {
    /// Checks what somebody typed.
    pub fn new(place: &str, key: &str) -> Result<Self, String> {
        address(place)?;
        Ok(Self { address: place.trim().to_owned(), key: Key::read(key)? })
    }

    /// `state` is where Flint keeps things about the folder that do not belong into it.
    pub fn load(state: &Path) -> Option<Self> {
        let saved: Value = serde_json::from_slice(&fs::read(file(state)).ok()?).ok()?;
        Self::new(saved["address"].as_str()?, saved["key"].as_str()?).ok()
    }

    pub fn save(&self, state: &Path) -> io::Result<()> {
        let link = json!({ "address": self.address, "key": self.key.to_string() });
        write_secret(&file(state), &format!("{link:#}\n"))
    }

    /// Forgets the server and everything that was known about it. The notes stay, and so does the
    /// lock of whoever may still be busy with the folder.
    pub fn forget(state: &Path) -> io::Result<()> {
        let dir = state.join("sync");
        for name in ["link.json", "base.log", "seen.json"] {
            there(fs::remove_file(dir.join(name)))?;
        }
        there(fs::remove_dir_all(dir.join("texts"))).map(drop)
    }
}

/// Writes something that only this user may read.
pub fn write_secret(path: &Path, text: &str) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&new)?.write_all(text.as_bytes())?;
    fs::rename(&new, path)
}

#[cfg(test)]
mod tests {
    use super::super::run::claim;
    use super::super::shelf::tests::Place;
    use super::*;

    #[test]
    fn a_link_is_remembered_and_only_for_its_owner() {
        let d = Place::new("link");
        let state = d.state();
        assert_eq!(Link::load(&state), None);
        let key = Key::random().unwrap();
        let link = Link::new(" home:7000 ", &key.to_string().to_lowercase()).unwrap();
        assert_eq!((link.address.as_str(), &link.key), ("home:7000", &key));
        link.save(&state).unwrap();
        link.save(&state).unwrap();
        assert_eq!(Link::load(&state), Some(link));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(file(&state)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _lock = claim(&state).unwrap().unwrap();
        Link::forget(&state).unwrap();
        Link::forget(&state).unwrap();
        assert_eq!(Link::load(&state), None);
        assert!(claim(&state).unwrap().is_none());
        assert!(Link::new("", &key.to_string()).is_err() && Link::new("home", "abc").is_err());
    }
}
