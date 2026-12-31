//! The plugin `static-copy`: files of other folders, such as those of a package, for the build and
//! the dev server.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use fast_glob::glob_match;
use sugar_path::SugarPath;

use crate::{build::files_in, config::is_pattern, plugins::CopyTarget};

/// The files of the targets, and the path of each in the build.
pub fn files(root: &Path, targets: &[CopyTarget]) -> Result<Vec<(PathBuf, String)>> {
    let mut found = Vec::new();
    for target in targets {
        let source = root.join(&target.src).normalize().into_owned();
        let pattern = source.display().to_string();
        // What is under this folder keeps its path. A pattern gives files only.
        let fixed: PathBuf = source
            .components()
            .take_while(|part| !is_pattern(&part.as_os_str().to_string_lossy()))
            .collect();
        let start = found.len();
        if fixed == source {
            let name = source.file_name().context("`src` names no file")?.to_string_lossy();
            let name = Path::new(&target.dest).join(target.rename.as_deref().unwrap_or(&name));
            if source.is_file() {
                found.push((source.clone(), name));
            } else {
                for file in files_in(&source)? {
                    let inner = name.join(file.strip_prefix(&source)?);
                    found.push((file, inner));
                }
            }
        } else {
            for file in files_in(&fixed)? {
                if glob_match(&pattern, file.to_string_lossy().as_ref()) {
                    let name = file.file_name().context("a file has no name")?;
                    let name = Path::new(&target.dest).join(name);
                    found.push((file, name));
                }
            }
        }
        ensure!(found.len() > start, "static-copy: there is no file {}", target.src);
    }
    let path = |name: PathBuf| name.normalize().display().to_string();
    Ok(found.into_iter().map(|(file, name)| (file, path(name))).collect())
}

/// Copies them to a build and returns their paths.
pub fn copy(root: &Path, targets: &[CopyTarget], out_dir: &Path) -> Result<Vec<String>> {
    let files = files(root, targets)?;
    for (file, name) in &files {
        let path = out_dir.join(name);
        fs::create_dir_all(path.parent().context("a file has no folder")?)?;
        fs::copy(file, path)?;
    }
    Ok(files.into_iter().map(|(_, name)| name).collect())
}
