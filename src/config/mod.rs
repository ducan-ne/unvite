//! unvite.toml, at the root of the app. All of it is optional. The options have the names, the
//! places and the defaults of Vite.

mod base;
mod build;
mod css;
mod environment;
mod rolldown;
mod server;
mod variables;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, ensure};
pub use base::Base;
pub use build::{Build, Sourcemap, SourcemapKind};
pub use css::{Css, Modules, Sass, Scope};
pub use environment::{Consumer, Define, Environment, Input, InputFile, Resolve};
pub use rolldown::{flatten, has_import_map, merge, parse, retain_for_dev};
use schemars::JsonSchema;
use serde::Deserialize;
pub use server::{AllowedHosts, Hmr, HmrOptions, Host, Https, Open, Server};
use sugar_path::SugarPath;
use toml::{Table, Value};
use url::Url;

use crate::plugins::{Plugins, SolidStart};

pub const FILE: &str = "unvite.toml";
/// The environment of the pages, which each app has.
pub const CLIENT: &str = "client";
/// The environment of the Worker, which an app that renders on a server has.
pub const SSR: &str = "ssr";

/// The options of Vite that unvite does without, and what to do instead.
const WITHOUT: &[(&str, &str)] = &[
    ("cacheDir", "unvite keeps no cache"),
    ("esbuild", "write `build.rolldownOptions.transform`"),
    ("fs", "the server reads no files for the pages, but for those of the app"),
    ("lib", "write `input` and `build.rolldownOptions`, with `external` and `output`"),
    ("lightningcss", "`build.cssTarget` and `css.modules` have its options"),
    ("middlewareMode", "unvite is a program and not a library"),
    ("mode", "it is a flag: `--mode`"),
    ("optimizeDeps", "the dev server bundles the app, so there is nothing to optimize"),
    ("oxc", "write `build.rolldownOptions.transform`"),
    ("postcss", "unvite runs no JavaScript. Lightning CSS adds the prefixes"),
    ("rollupOptions", "write `rolldownOptions`"),
    ("root", "it is an argument: `unvite <root>`"),
    ("ssr", "write `environments.ssr`"),
    ("transformer", "it is Lightning CSS"),
    ("warmup", "the dev server bundles the app when it starts"),
];

/// The options of an app.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Config {
    /// The built-in plugins of the app and its own ones, which are Lua files.
    pub plugins: Plugins,
    pub base: Base,
    /// The HTML files of the app, or scripts. `index.html` by default.
    pub input: Input,
    /// Constants of the code. A string is a JavaScript expression, and all else is its value.
    pub define: Define,
    pub resolve: Resolve,
    pub build: Build,
    pub css: Css,
    pub worker: WebWorker,
    /// Takes one tsconfig.json for all files. By default each file has the nearest one that lists
    /// it.
    pub tsconfig: Option<PathBuf>,
    /// The folder with files that stay as they are, or `false` for none. `public` by default.
    pub public_dir: Folder,
    /// The folder with the `.env` files, or `false` for none. The root by default.
    pub env_dir: Folder,
    /// The start of the variables that the code can read. `VITE_` by default.
    pub env_prefix: Prefixes,
    pub app_type: AppType,
    /// Patterns for more files that an import gets the URL of, such as `**/*.gltf`.
    #[serde(deserialize_with = "one_or_many")]
    #[schemars(with = "OneOrMany")]
    pub assets_include: Vec<String>,
    pub html: Html,
    pub server: Server,
    /// The server of the build. It takes from `[server]` what it does not have, but for `port` and
    /// `open`.
    pub preview: Server,
    /// Pages of an app that renders on a server, which the build writes as files, and a sitemap of
    /// them.
    pub prerender: Option<Prerender>,
    /// What differs in one build of the app. Here each has the options at the top of the file too.
    pub environments: BTreeMap<String, Environment>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AppType {
    /// A path without a file gets `index.html`, whose script knows what to show.
    #[default]
    Spa,
    /// A path without a file is not found.
    Mpa,
}

/// `[worker]`: the web workers.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct WebWorker {
    pub format: WorkerFormat,
    /// As `build.rolldownOptions`, for the workers.
    #[schemars(with = "rolldown::Options")]
    pub rolldown_options: Table,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WorkerFormat {
    /// One script, for any worker.
    #[default]
    Iife,
    /// A module, which can have lazy chunks.
    Es,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Folder {
    #[default]
    Default,
    Has(bool),
    Path(PathBuf),
}

impl Folder {
    pub fn path(&self, root: &Path, default: &str) -> Option<PathBuf> {
        match self {
            Self::Has(false) => None,
            Self::Path(path) if path.as_os_str().is_empty() => None,
            Self::Path(path) => Some(absolute(root, path)),
            Self::Default | Self::Has(true) => Some(absolute(root, default)),
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(text) => vec![text],
        OneOrMany::Many(texts) => texts,
    })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(try_from = "OneOrMany")]
#[schemars(with = "OneOrMany")]
pub struct Prefixes(pub Vec<String>);

impl Default for Prefixes {
    fn default() -> Self {
        Self(vec!["VITE_".into()])
    }
}

impl TryFrom<OneOrMany> for Prefixes {
    type Error = &'static str;

    fn try_from(prefixes: OneOrMany) -> Result<Self, &'static str> {
        let prefixes = match prefixes {
            OneOrMany::One(prefix) => vec![prefix],
            OneOrMany::Many(prefixes) => prefixes,
        };
        if prefixes.iter().any(String::is_empty) {
            return Err("an empty prefix would put all the variables of the computer in the code");
        }
        Ok(Self(prefixes))
    }
}

/// A path from the root. It can lead out of it, as in a monorepo.
pub fn absolute(root: &Path, path: impl AsRef<Path>) -> PathBuf {
    root.join(path).normalize().into_owned()
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Html {
    /// A file with HTML for the end of `<head>`.
    pub head: Option<PathBuf>,
    /// A service worker, written to /sw.js. `__REVISION__` in it becomes the hash of the pages, or
    /// of the shell of an app with TanStack Start.
    pub service_worker: Option<PathBuf>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prerender {
    /// Where the app runs, such as `https://example.com`: the pages and the sitemap have it in
    /// their URLs.
    pub origin: Url,
    /// Paths such as `/about`. One with a `*` stands for each page of that form that another page
    /// here links to: `/blog/*`, or `/docs/**` for all the folders.
    #[serde(default)]
    pub pages: Vec<String>,
    /// The path of a page that only the browser renders. The build writes the root route of it
    /// without the page, which is the same for all of them, to `_shell.html`.
    pub shell: Option<String>,
    /// A command that serves the build on `http://127.0.0.1:$PORT`, for an app without wrangler.
    /// `wrangler dev` by default.
    pub server: Option<String>,
}

impl Prerender {
    fn check(&self) -> Result<()> {
        ensure!(
            self.origin.has_host() && self.origin.path() == "/" && self.origin.query().is_none(),
            "`origin` is a URL without a path, such as https://example.com"
        );
        for page in self.pages.iter().chain(&self.shell) {
            ensure!(page.starts_with('/'), "`pages`: {page} does not start with /");
        }
        ensure!(self.shell.is_some() || !self.pages.is_empty(), "name `pages`, or a `shell`");
        ensure!(
            self.pages.is_empty() || self.pages.iter().any(|page| !is_pattern(page)),
            "`pages`: name a page that links to the others, such as \"/\""
        );
        Ok(())
    }
}

/// Reads a config. An error says which option it is about.
fn read(table: Table) -> Result<Config> {
    serde_path_to_error::deserialize(Value::Table(table)).map_err(|error| {
        let path = error.path().to_string();
        let message = error.inner().message().to_string();
        let without = WITHOUT
            .iter()
            .find(|(name, _)| message.starts_with(&format!("unknown field `{name}`")));
        let message = without.map_or(message, |(name, instead)| format!("no `{name}`: {instead}"));
        if path == "." { anyhow!("{message}") } else { anyhow!("`{path}`: {message}") }
    })
}

impl Config {
    /// `flags` has the options of the command line, which win over the file.
    pub fn load(root: &Path, flags: Table) -> Result<Self> {
        let path = root.join(FILE);
        let source = if path.exists() { fs::read_to_string(&path)? } else { String::new() };
        Self::parse(root, &source, flags, |name| std::env::var(name).ok())
            .with_context(|| format!("{} is not valid", path.display()))
    }

    fn parse(
        root: &Path,
        source: &str,
        flags: Table,
        variable: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let mut table: Table = toml::from_str(source)?;
        variables::expand(&mut table, &variable)?;
        merge(&mut table, flags);
        // The names of the environments tell which plugins the app has.
        let plugins = table.get("plugins").cloned().map(Value::try_into::<Plugins>);
        let has_server = plugins.transpose()?.is_some_and(|plugins| plugins.has_server());
        let has_ssr = table.get("environments").is_some_and(|all| all.get(SSR).is_some());
        ensure!(
            has_server || !has_ssr,
            "[environments.{SSR}]: only an app that renders on a server has it"
        );
        environment::complete(&mut table, if has_server { &[SSR] } else { &[] })?;
        let mut config = read(table)?;
        config.resolve_paths(root);
        config.check(root)?;
        Ok(config)
    }

    fn resolve_paths(&mut self, root: &Path) {
        let resolve = |path: &mut PathBuf| *path = absolute(root, &path);
        self.build.out_dir.iter_mut().for_each(resolve);
        self.tsconfig.iter_mut().for_each(resolve);
        self.resolve.resolve_paths(root);
        if let Some(compiler) = &mut self.plugins.react_compiler {
            compiler.include.iter_mut().flatten().for_each(resolve);
            compiler.exclude.iter_mut().for_each(resolve);
        }
        if let Some(solid) = &mut self.plugins.solid {
            solid.exclude.iter_mut().for_each(resolve);
            solid.start.iter_mut().flat_map(SolidStart::files).flatten().for_each(resolve);
        }
        self.server.resolve_paths(root);
        self.preview.resolve_paths(root);
        let Css { preprocessor_options: preprocessors, .. } = &mut self.css;
        for sass in [&mut preprocessors.scss, &mut preprocessors.sass] {
            sass.load_paths.iter_mut().for_each(resolve);
        }
        for environment in self.environments.values_mut() {
            environment.input.0.iter_mut().for_each(|file| resolve(&mut file.path));
        }
    }

    fn check(&self, root: &Path) -> Result<()> {
        ensure!(
            self.build.out_dir.as_ref().is_none_or(|folder| !root.starts_with(folder)),
            "`build.outDir`: a build empties it, and the app is in it"
        );
        for (name, environment) in &self.environments {
            self.check_environment(root, name, environment)
                .with_context(|| format!("[environments.{name}]"))?;
        }
        flatten(&self.worker.rolldown_options)
            .and_then(parse)
            .context("`worker.rolldownOptions`")?;
        self.server.check().context("[server]")?;
        self.preview.check().context("[preview]")?;
        ensure!(self.preview.hmr.is_none(), "[preview]: only [server] has `hmr`");
        let has_server = self.plugins.has_server();
        if let Some(prerender) = &self.prerender {
            ensure!(has_server, "[prerender]: only an app that renders on a server has it");
            ensure!(
                self.plugins.tanstack_start || prerender.shell.is_none(),
                "[prerender]: only an app with \"tanstack-start\" has a `shell`"
            );
            prerender.check().context("[prerender]")?;
        }
        if self.plugins.singlefile {
            self.check_single_file(root).context("plugin \"singlefile\"")?;
        }
        if has_server {
            ensure!(
                self.base == Base::default(),
                "`base`: an app that renders on a server is at the root of it"
            );
            ensure!(self.html.head.is_none(), "`html.head`: the server renders the page");
            let has_shell = self.prerender.as_ref().is_some_and(|own| own.shell.is_some());
            ensure!(
                self.html.service_worker.is_none() || has_shell,
                "`html.serviceWorker`: it keeps a page, so [prerender] needs a `shell`"
            );
        }
        Ok(())
    }

    fn check_environment(&self, root: &Path, name: &str, own: &Environment) -> Result<()> {
        let options = flatten(&own.build.rolldown_options).context("`build.rolldownOptions`")?;
        let is_known = [CLIENT, SSR].contains(&name);
        let is_worker = own.consumer == Consumer::Server;
        if is_known || is_worker {
            for key in ["format", "preserveEntrySignatures"] {
                // The scripts of a client without pages are for another page, which knows them.
                let is_free = name == CLIENT && self.pages(root).is_empty();
                ensure!(is_free || !options.contains_key(key), "`{key}`: unvite sets it");
            }
        }
        parse(options).context("`build.rolldownOptions`")?;
        let input = &own.input.0;
        let has_server = self.plugins.has_server();
        match name {
            CLIENT => {
                ensure!(!is_worker, "`consumer`: the pages are for a browser");
                ensure!(
                    !has_server || !input.iter().any(InputFile::is_page),
                    "`input`: the server renders the page"
                );
                ensure!(
                    input.is_empty() || self.plugins.solid_start().is_none(),
                    "`input`: unvite knows the entry of an app with Solid"
                );
            }
            SSR => ensure!(input.is_empty(), "`input`: unvite knows the entry of the server"),
            _ => {
                let [script] = input.as_slice() else {
                    anyhow::bail!("`input` has to be the script that it builds");
                };
                ensure!(!script.is_page(), "`input`: the pages belong to `{CLIENT}`");
            }
        }
        ensure!(
            is_known || !is_worker || has_server || self.pages(root).is_empty(),
            "`consumer`: the code of the Worker would be public next to the pages, so build it \
             from a folder of its own"
        );
        Ok(())
    }

    /// The options of an environment that the app has.
    pub fn environment(&self, name: &str) -> &Environment {
        &self.environments[name]
    }

    /// The folder of the build.
    pub fn out_dir(&self, root: &Path) -> PathBuf {
        self.build.out_dir.clone().unwrap_or_else(|| root.join("dist"))
    }

    /// The HTML files of an app that only runs in the browser. One that has scripts or a Worker
    /// can do without.
    pub fn pages(&self, root: &Path) -> Vec<InputFile> {
        let named = &self.environment(CLIENT).input.0;
        let index = InputFile { name: None, path: root.join("index.html") };
        if named.is_empty() && (self.scripts().next().is_none() || index.path.exists()) {
            return vec![index];
        }
        named.iter().filter(|file| file.is_page()).cloned().collect()
    }

    fn check_single_file(&self, root: &Path) -> Result<()> {
        ensure!(!self.plugins.has_server(), "a server renders the page");
        ensure!(
            self.pages(root).len() == 1 && self.client_scripts().next().is_none(),
            "the app has to have one page, and no other `input`"
        );
        ensure!(self.build.manifest().is_none(), "`build.manifest` would name files that are gone");
        Ok(())
    }

    /// The scripts of the client that no page of the app loads.
    pub fn client_scripts(&self) -> impl Iterator<Item = &InputFile> {
        self.environment(CLIENT).input.0.iter().filter(|file| !file.is_page())
    }

    /// The environments with a script of their own.
    pub fn scripts(&self) -> impl Iterator<Item = Script<'_>> {
        self.environments
            .iter()
            .filter(|(name, _)| ![CLIENT, SSR].contains(&name.as_str()))
            .filter_map(|(name, own)| {
                let file = &own.input.0.first()?.path;
                Some(Script { name, file, is_worker: own.consumer == Consumer::Server })
            })
    }
}

/// An environment that no page loads.
pub struct Script<'a> {
    pub name: &'a str,
    pub file: &'a Path,
    pub is_worker: bool,
}

/// Whether a path stands for others.
pub fn is_pattern(path: &str) -> bool {
    path.contains(['*', '?', '[', '{'])
}

#[cfg(test)]
mod tests;
