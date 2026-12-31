//! The files of a build that Rolldown does not make: those of `publicDir`, and the service worker.

use std::{fs, path::Path};

use anyhow::{Context, Result};
use xxhash_rust::xxh3::xxh3_64;

/// Writes the service worker, with the hash of `pages`.
pub fn write_service_worker(root: &Path, out_dir: &Path, file: &Path, pages: &str) -> Result<()> {
    let revision = format!("{:016x}", xxh3_64(pages.as_bytes()));
    fs::write(out_dir.join("sw.js"), read(root, file)?.replace("__REVISION__", &revision))?;
    Ok(())
}

pub fn read(root: &Path, file: &Path) -> Result<String> {
    let path = root.join(file);
    fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))
}

/// Copies all that is in a folder.
pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
