//! Large files that a build copies from disk to disk. Rolldown holds the content of each file until
//! it writes it, so it gets a short text for a large one, and the file itself comes after.

use std::{
    collections::HashMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use anyhow::{Context, Result};
use xxhash_rust::xxh3::Xxh3;

/// A smaller file stays in memory.
const LARGE: u64 = 32 * 1024;
/// Starts the text for a file.
const MARK: &str = "\0unvite copy ";

/// The text for a large file. It depends on the content only, as the name in the build does.
fn text_for(path: &Path) -> io::Result<Vec<u8>> {
    let mut hash = Xxh3::new();
    let size = io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{MARK}{:032x} {size}", hash.digest128()).into_bytes())
}

#[derive(Debug)]
pub struct Copies {
    /// Not for the dev server, which has all in memory.
    is_on: bool,
    /// The files, by the text that stands for each.
    files: Mutex<HashMap<Vec<u8>, PathBuf>>,
}

impl Copies {
    pub fn new(is_on: bool) -> Self {
        Self { is_on, files: Mutex::default() }
    }

    /// Whether the build copies this file.
    pub fn takes(&self, path: &Path) -> bool {
        self.is_on && path.metadata().is_ok_and(|file| file.is_file() && file.len() >= LARGE)
    }

    /// Gives the text that stands for a file.
    pub fn add(&self, path: &Path) -> io::Result<Vec<u8>> {
        let text = text_for(path)?;
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.entry(text.clone()).or_insert_with(|| path.to_path_buf());
        Ok(text)
    }

    /// The file that `content` stands for.
    fn file(&self, content: &[u8]) -> Option<PathBuf> {
        if !content.starts_with(MARK.as_bytes()) {
            return None;
        }
        self.files.lock().unwrap_or_else(PoisonError::into_inner).get(content).cloned()
    }

    /// Puts the file in the place of its text. Other content stays as Rolldown wrote it.
    pub fn finish(&self, content: &[u8], path: &Path) -> Result<()> {
        let Some(file) = self.file(content) else {
            return Ok(());
        };
        if path.exists() {
            fs::remove_file(path)?;
        }
        // The content only: a file of a package can be one that nobody may write.
        let mut target = File::create(path)?;
        io::copy(&mut File::open(&file)?, &mut target)
            .with_context(|| format!("cannot copy {}", file.display()))?;
        Ok(())
    }

    pub fn write(&self, content: &[u8], path: &Path) -> Result<()> {
        if self.file(content).is_some() {
            return self.finish(content, path);
        }
        Ok(fs::write(path, content)?)
    }

    /// Whether the file at `path` has this content already.
    pub fn is_same(&self, content: &[u8], path: &Path) -> Result<bool> {
        Ok(match self.file(content) {
            Some(_) => text_for(path)? == content,
            None => fs::read(path)? == content,
        })
    }
}
