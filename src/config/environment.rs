//! `[environments]`: what differs in one build of the app.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use toml::{Table, Value};

use super::{Build, CLIENT, build::APP_WIDE, merge};

/// The options of one build, over those at the top of the file. `client` has the pages and `ssr`
/// the Worker of an app that renders on a server. Each other name is a script or a Worker of its own.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Environment {
    /// The HTML files or the scripts of the client, or the script of another environment. With
    /// TanStack Start, `client` can have scripts that the server puts in its pages: files, or
    /// patterns such as `src/pages/**/*.ts`.
    pub input: Input,
    /// Who runs the script: `client`, a browser, or `server`, a Cloudflare Worker, which gets a
    /// folder of its own. `client` by default.
    pub consumer: Consumer,
    pub define: Define,
    pub resolve: Resolve,
    pub build: Build,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Consumer {
    #[default]
    Client,
    Server,
}

/// A file, a list of files, or a table with a name for each file.
#[derive(Debug, Default, Clone, PartialEq, Eq, JsonSchema)]
#[schemars(with = "Files")]
pub struct Input(pub Vec<InputFile>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputFile {
    /// The name of its chunk.
    pub name: Option<String>,
    pub path: PathBuf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum Files {
    One(PathBuf),
    Many(Vec<PathBuf>),
    Named(BTreeMap<String, PathBuf>),
}

impl<'de> Deserialize<'de> for Input {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let file = |path| InputFile { name: None, path };
        Ok(Self(match Files::deserialize(deserializer)? {
            Files::One(path) => vec![file(path)],
            Files::Many(paths) => paths.into_iter().map(file).collect(),
            Files::Named(files) => {
                files.into_iter().map(|(name, path)| InputFile { name: Some(name), path }).collect()
            }
        }))
    }
}

impl InputFile {
    pub fn is_page(&self) -> bool {
        self.path.extension().is_some_and(|extension| extension == "html")
    }
}

/// Constants of the code. A string is a JavaScript expression, and all else is its value.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
#[serde(try_from = "BTreeMap<String, Value>")]
#[schemars(with = "BTreeMap<String, serde_json::Value>")]
pub struct Define(pub BTreeMap<String, String>);

impl TryFrom<BTreeMap<String, Value>> for Define {
    type Error = serde_json::Error;

    fn try_from(values: BTreeMap<String, Value>) -> Result<Self, serde_json::Error> {
        let expression = |value| match value {
            Value::String(expression) => Ok(expression),
            value => serde_json::to_string(&value),
        };
        let values = values.into_iter().map(|(name, value)| Ok((name, expression(value)?)));
        Ok(Self(values.collect::<Result<_, serde_json::Error>>()?))
    }
}

/// How an import finds its file.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Resolve {
    /// Import specifiers and what stands in for each: a path that starts with `./`, `../` or `/`,
    /// from the root, or the name of a package. A folder also stands for what is under it. A key
    /// that ends with `/*` gives one file to all the specifiers under it.
    pub alias: BTreeMap<String, String>,
    /// Packages that the app has one copy of: the one that the root finds.
    pub dedupe: Vec<String>,
    /// The conditions of `exports` in a package.json. `development|production` stands for the one
    /// of the build.
    pub conditions: Option<Vec<String>>,
    /// The fields of a package.json that name its entry.
    pub main_fields: Option<Vec<String>>,
    /// What an import can leave out at its end.
    pub extensions: Option<Vec<String>>,
    /// Takes the path of a symlink for the file, and not where it leads.
    pub preserve_symlinks: bool,
}

/// Vite also reads the input from the options of Rolldown.
fn take_input(table: &mut Table) -> Result<()> {
    let input = table
        .get_mut("build")
        .and_then(|build| build.get_mut("rolldownOptions"))
        .and_then(|options| options.as_table_mut()?.remove("input"));
    if let Some(input) = input {
        let is_new = table.insert("input".into(), input).is_none();
        ensure!(is_new, "`input` and `build.rolldownOptions.input` are the same option");
    }
    Ok(())
}

fn remove(table: &mut Table, section: &str, keys: &[&str]) {
    if let Some(section) = table.get_mut(section).and_then(Value::as_table_mut) {
        section.retain(|key, _| !keys.contains(&key));
    }
}

/// Gives each environment what the top of the file has for all of them. `client` and those of
/// `needed` are always there.
pub fn complete(file: &mut Table, needed: &[&str]) -> Result<()> {
    take_input(file)?;
    let part = |keys: &[&str]| {
        let own = file.iter().filter(|(key, _)| keys.contains(&key.as_str()));
        own.map(|(key, value)| (key.clone(), value.clone())).collect::<Table>()
    };
    let mut client = part(&["input", "define", "resolve", "build"]);
    remove(&mut client, "resolve", &["alias"]);
    remove(&mut client, "build", &APP_WIDE);
    let mut other = client.clone();
    other.remove("input");
    // As in Vite, these are for the browser.
    remove(&mut other, "resolve", &["conditions", "mainFields"]);

    let environments = file.entry("environments").or_insert_with(|| Table::new().into());
    let Some(environments) = environments.as_table_mut() else {
        return Ok(());
    };
    for name in needed.iter().chain(&[CLIENT]) {
        environments.entry(*name).or_insert_with(|| Table::new().into());
    }
    for (name, own) in environments.iter_mut() {
        let Some(own) = own.as_table_mut() else { continue };
        take_input(own)?;
        for (section, keys) in [("resolve", &["alias"][..]), ("build", &APP_WIDE)] {
            for key in keys {
                let has = own.get(section).is_some_and(|section| section.get(key).is_some());
                ensure!(
                    !has,
                    "[environments.{name}]: `{section}.{key}` is for the whole app: move it to the \
                     top of the file"
                );
            }
        }
        let shared = if name == CLIENT { &client } else { &other };
        let mut all = shared.clone();
        merge(&mut all, std::mem::take(own));
        *own = all;
    }
    Ok(())
}

impl Resolve {
    /// Makes the paths of the aliases absolute.
    pub fn resolve_paths(&mut self, root: &Path) {
        for value in self.alias.values_mut() {
            let from_root = root.join(value.trim_start_matches('/'));
            let is_path = value.starts_with("./")
                || value.starts_with("../")
                || (value.starts_with('/') && from_root.exists());
            if is_path {
                *value = super::absolute(root, value.trim_start_matches('/')).display().to_string();
            }
        }
    }
}
