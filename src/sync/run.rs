//! Nothing is lost if two programs sync the same folder, but they would do everything twice.

use std::fs::{self, File};
use std::io;
use std::path::Path;

/// Makes sure that only one Flint at a time takes care of a folder.
pub fn claim(state: &Path) -> io::Result<Option<File>> {
    fs::create_dir_all(state.join("sync"))?;
    let file = File::options().create(true).append(true).open(state.join("sync/lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}
