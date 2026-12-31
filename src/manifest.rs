//! `build.manifest`: which files each module of the app became, in the form of Vite, for a server
//! that writes the pages itself.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
};

use aho_corasick::AhoCorasick;
use anyhow::Result;
use arcstr::ArcStr;
use rolldown_common::{Output, OutputChunk};
use serde::Serialize;
use sugar_path::SugarPath;

use crate::{build::Build, page::page_of};

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    src: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    is_entry: bool,
    #[serde(skip_serializing_if = "is_false")]
    is_dynamic_entry: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    imports: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    dynamic_imports: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    css: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    assets: Vec<String>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde gives a reference")]
fn is_false(value: &bool) -> bool {
    !value
}

pub fn relative(root: &Path, id: &str) -> String {
    Path::new(id).relative(root).display().to_string()
}

/// The path of the module that a chunk starts with, from the root.
fn source(chunk: &OutputChunk, root: &Path) -> Option<String> {
    let id = chunk.facade_module_id.as_ref()?.as_str();
    Some(relative(root, page_of(id).unwrap_or(id)))
}

fn key(chunk: &OutputChunk, root: &Path) -> String {
    source(chunk, root).unwrap_or_else(|| {
        let name = chunk.filename.rsplit('/').next().unwrap_or(&chunk.filename);
        format!("_{name}")
    })
}

/// The manifest in JSON.
pub fn render(build: &Build, root: &Path) -> Result<String> {
    let chunks: HashMap<&ArcStr, &OutputChunk> = build
        .outputs
        .iter()
        .filter_map(|output| match output {
            Output::Chunk(chunk) => Some((&chunk.filename, &**chunk)),
            Output::Asset(_) => None,
        })
        .collect();
    let keys = |files: &[ArcStr]| -> Vec<String> {
        files.iter().filter_map(|file| chunks.get(file)).map(|chunk| key(chunk, root)).collect()
    };
    let assets: Vec<_> = build
        .outputs
        .iter()
        .filter_map(|output| match output {
            Output::Asset(asset) if !asset.filename.ends_with(".map") => Some(asset),
            _ => None,
        })
        .collect();

    // One pass over the code finds them all: an app can have thousands of files.
    let names: Vec<_> = assets
        .iter()
        .map(|asset| asset.filename.as_str())
        .filter(|name| !name.ends_with(".css"))
        .collect();
    let finder = AhoCorasick::new(&names)?;

    let mut manifest = BTreeMap::new();
    for asset in &assets {
        for name in &asset.original_file_names {
            let name = name.to_string();
            let entry = Entry {
                file: asset.filename.to_string(),
                src: Some(name.clone()),
                ..Default::default()
            };
            manifest.insert(name, entry);
        }
    }
    for chunk in chunks.values() {
        let named: BTreeSet<_> =
            finder.find_overlapping_iter(&*chunk.code).map(|found| found.pattern()).collect();
        let entry = Entry {
            file: chunk.filename.to_string(),
            name: Some(chunk.name.to_string()),
            src: source(chunk, root).filter(|_| chunk.is_entry || chunk.is_dynamic_entry),
            is_entry: chunk.is_entry,
            is_dynamic_entry: chunk.is_dynamic_entry,
            imports: keys(&chunk.imports),
            dynamic_imports: keys(&chunk.dynamic_imports),
            css: build
                .styles
                .of(&chunk.preliminary_filename)
                .iter()
                .map(ToString::to_string)
                .collect(),
            assets: named.into_iter().map(|index| names[index].to_string()).collect(),
        };
        manifest.insert(key(chunk, root), entry);
    }
    if let Some(file) = build.styles.whole() {
        let src = Some("style.css".to_string());
        manifest.insert(
            "style.css".into(),
            Entry { file: file.to_string(), src, ..Default::default() },
        );
    }
    Ok(serde_json::to_string_pretty(&manifest)?)
}
