//! The files of the client that each route needs, for the page that the server renders.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use arcstr::ArcStr;
use oj_compiler::route_split::split_query_of;
use rolldown_common::{Output, OutputChunk};
use serde_json::{Map, Value, json};

use super::compiler::relative_to;
use crate::{build::Build, styles::with_imports};

const ROOT: &str = "__root__";

struct Client<'a> {
    build: &'a Build,
    entry: &'a Path,
    chunks: HashMap<&'a ArcStr, &'a OutputChunk>,
    /// The chunks with the parts of each route, by the file of the route.
    parts: HashMap<&'a str, Vec<&'a ArcStr>>,
}

/// The files that a page has already.
#[derive(Clone, Default)]
struct Loaded(HashSet<String>);

impl Loaded {
    fn add(&mut self, files: Vec<String>) -> Vec<String> {
        files.into_iter().filter(|file| self.0.insert(file.clone())).collect()
    }
}

impl<'a> Client<'a> {
    fn new(build: &'a Build, entry: &'a Path) -> Self {
        let chunks = build.outputs.iter().filter_map(|output| match output {
            Output::Chunk(chunk) => Some((&chunk.filename, &**chunk)),
            Output::Asset(_) => None,
        });
        Self { build, entry, chunks: chunks.collect(), parts: HashMap::new() }
    }

    fn entry(&self, file: &Path) -> Result<&OutputChunk> {
        let is_it = |chunk: &OutputChunk| {
            let id = chunk.facade_module_id.as_ref();
            chunk.is_entry && id.is_some_and(|id| Path::new(id.as_str()) == file)
        };
        let mut chunks = self.chunks.values().copied();
        chunks.find(|chunk| is_it(chunk)).with_context(|| format!("no chunk of {}", file.display()))
    }

    /// The scripts and the stylesheets that load with `chunks`.
    fn files_of(&self, chunks: &[&ArcStr]) -> (Vec<String>, Vec<String>) {
        let imports = |file: &ArcStr| self.chunks.get(file).map(|chunk| &chunk.imports[..]);
        let (mut scripts, mut styles) = (Vec::new(), Vec::new());
        for chunk in chunks {
            let files = with_imports(&self.chunks[*chunk].filename, &imports);
            styles.extend(
                files
                    .iter()
                    .filter_map(|file| {
                        self.build.styles.of(&self.chunks[*file].preliminary_filename)
                    })
                    .map(|css| format!("/{css}")),
            );
            scripts.extend(files.iter().rev().map(|file| format!("/{file}")));
        }
        (scripts, styles)
    }

    /// Adds `route` and the routes in it. One that needs nothing more than its parents is left
    /// out.
    fn add(
        &self,
        name: &str,
        routes: &Value,
        mut loaded: Loaded,
        found: &mut Map<String, Value>,
    ) -> Result<()> {
        let route = routes.get(name).with_context(|| format!("there is no route {name}"))?;
        let mut files = Map::new();
        let file = route["filePath"].as_str().unwrap_or_default();
        let mut chunks = self.parts.get(file).cloned().unwrap_or_default();
        if name == ROOT {
            let entry = self.entry(self.entry)?;
            let src = format!("/{}", entry.filename);
            files.insert(
                "scripts".into(),
                json!([{ "attrs": { "type": "module", "async": true, "src": src } }]),
            );
            chunks.insert(0, &entry.filename);
        }
        let (scripts, styles) = self.files_of(&chunks);
        for (kind, list) in [("preloads", scripts), ("css", styles)] {
            let list = loaded.add(list);
            if !list.is_empty() {
                files.insert(kind.into(), list.into());
            }
        }
        if !files.is_empty() {
            found.insert(name.into(), files.into());
        }
        for child in route["children"].as_array().into_iter().flatten() {
            let child = child.as_str().context("a route has no path")?;
            self.add(child, routes, loaded.clone(), found)?;
        }
        Ok(())
    }
}

/// The module `unvite:scripts`: the URL of each script by its path from the root, before those of
/// the chunks that it imports.
pub fn scripts(build: &Build, root: &Path, files: &[PathBuf]) -> Result<String> {
    let client = Client::new(build, root);
    let mut found = Map::new();
    for file in files {
        let (scripts, _) = client.files_of(&[&client.entry(file)?.filename]);
        found.insert(relative_to(root, file), scripts.into());
    }
    Ok(format!("export default {}", Value::from(found)))
}

/// The module that Start's server reads. `routes` is the manifest of the route tree.
pub fn render(build: &Build, routes: &Value, entry: &Path) -> Result<String> {
    let mut client = Client::new(build, entry);
    for output in &build.outputs {
        let Output::Chunk(chunk) = output else { continue };
        for id in chunk.module_ids.iter().map(|id| id.as_str()) {
            if split_query_of(id).is_some() {
                let file = id.split('?').next().unwrap_or(id);
                let parts = client.parts.entry(file).or_default();
                if !parts.contains(&&chunk.filename) {
                    parts.push(&chunk.filename);
                }
            }
        }
    }
    let mut found = Map::new();
    client.add(ROOT, &routes["routes"], Loaded::default(), &mut found)?;
    Ok(format!("export const tsrStartManifest = () => ({})", json!({ "routes": found })))
}
