//! The `plugins` of unvite.toml. A name turns a built-in plugin on, `"./file.lua"` adds one of the
//! app, and `{ use = "…", … }` gives options.

use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use toml::Table;

const TANSTACK_ROUTER: &str = "tanstack-router";
const TANSTACK_START: &str = "tanstack-start";
const TAILWINDCSS: &str = "tailwindcss";
const REACT_COMPILER: &str = "react-compiler";
const MDX: &str = "mdx";
const SVGR: &str = "svgr";
const CSS_INJECTED_BY_JS: &str = "css-injected-by-js";
const SINGLEFILE: &str = "singlefile";
const STATIC_COPY: &str = "static-copy";
const BASIC_SSL: &str = "basic-ssl";
const SOLID: &str = "solid";
const SOLID_SVG: &str = "solid-svg";
const STYLEX: &str = "stylex";
/// Those that a name alone turns on.
const NAMES: [&str; 12] = [
    TANSTACK_ROUTER,
    TANSTACK_START,
    TAILWINDCSS,
    REACT_COMPILER,
    MDX,
    SVGR,
    CSS_INJECTED_BY_JS,
    SINGLEFILE,
    BASIC_SSL,
    SOLID,
    SOLID_SVG,
    STYLEX,
];
/// Those that write or change code of React.
const OF_REACT: [&str; 5] = [TANSTACK_ROUTER, TANSTACK_START, REACT_COMPILER, MDX, SVGR];

#[derive(Debug, Default, Deserialize)]
#[serde(try_from = "Vec<Entry>")]
pub struct Plugins {
    pub tanstack_router: bool,
    /// Renders the app on a server too. It has all of `tanstack_router`.
    pub tanstack_start: bool,
    pub tailwindcss: bool,
    pub react_compiler: Option<ReactCompiler>,
    pub mdx: Option<Mdx>,
    /// `import Logo from "./logo.svg?react"` gives a component.
    pub svgr: bool,
    /// The scripts put the stylesheets in the page.
    pub css_injected_by_js: bool,
    /// A build puts the script, the stylesheet and the files of the page into it.
    pub singlefile: bool,
    pub static_copy: Vec<CopyTarget>,
    /// Makes a certificate for the servers.
    pub basic_ssl: bool,
    /// The components are those of Solid 2, and not of React.
    pub solid: Option<Solid>,
    /// `import Logo from "./logo.svg?component-solid"` gives a component.
    pub solid_svg: bool,
    pub stylex: bool,
    pub lua: Vec<LuaFile>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReactCompiler {
    /// The folders that the compiler runs on. All of the app by default.
    pub include: Option<Vec<PathBuf>>,
    #[serde(default)]
    pub exclude: Vec<PathBuf>,
}

/// The names are those of `@solidjs/vite-plugin`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Solid {
    /// Renders the app on a server, a Cloudflare Worker. It needs `start`.
    pub ssr: bool,
    /// Makes the entries of the app from `src/App.tsx`. `true`, or its options.
    #[serde(deserialize_with = "solid_start")]
    #[schemars(with = "OnOrOptions")]
    pub start: Option<SolidStart>,
    /// The folders with components of React, such as those of a package in the same app.
    pub exclude: Vec<PathBuf>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct SolidStart {
    /// The component of the app. `src/App.tsx` by default.
    pub app: Option<PathBuf>,
    /// The component of the page around the app, with `<html>` and `<HydrationScript />`.
    /// `src/Document.tsx` by default, or one of unvite.
    pub document: Option<PathBuf>,
    /// Exports `(event, next) => Response` as default, or an array of them. Each request goes
    /// through it.
    pub middleware: Option<PathBuf>,
    /// Exports `(event, App) => Component | void` as default. It runs before the server renders a
    /// page, and can give another component for it.
    pub server_render_setup: Option<PathBuf>,
    /// Runs in the browser before the app.
    pub client_setup: Option<PathBuf>,
    pub render_mode: RenderMode,
    /// Shows a page with status 500 for an error of a component. `true` by default.
    pub production_error_boundary: bool,
}

impl Default for SolidStart {
    fn default() -> Self {
        Self {
            app: None,
            document: None,
            middleware: None,
            server_render_setup: None,
            client_setup: None,
            render_mode: RenderMode::default(),
            production_error_boundary: true,
        }
    }
}

impl SolidStart {
    /// The options that name a file.
    pub fn files(&mut self) -> [&mut Option<PathBuf>; 5] {
        [
            &mut self.app,
            &mut self.document,
            &mut self.middleware,
            &mut self.server_render_setup,
            &mut self.client_setup,
        ]
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RenderMode {
    /// The page comes in parts, and what is not ready comes last.
    #[default]
    Stream,
    /// The page comes when all of it is ready.
    Async,
}

#[derive(JsonSchema)]
#[schemars(untagged)]
#[expect(dead_code, reason = "it is for the schema")]
enum OnOrOptions {
    On(bool),
    Options(SolidStart),
}

fn solid_start<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<SolidStart>, D::Error> {
    // An untagged enum would not say which option is wrong.
    match toml::Value::deserialize(deserializer)? {
        toml::Value::Boolean(is_on) => Ok(is_on.then(SolidStart::default)),
        options => options.try_into().map(Some).map_err(D::Error::custom),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Mdx {
    /// The theme of the code blocks, or a light and a dark one.
    #[schemars(length(min = 1, max = 2))]
    pub themes: Vec<String>,
}

impl Default for Mdx {
    fn default() -> Self {
        Self { themes: vec!["github-light-default".into(), "github-dark-default".into()] }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StaticCopy {
    #[schemars(length(min = 1))]
    pub targets: Vec<CopyTarget>,
}

/// Files that the build has as they are.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyTarget {
    /// A file, a folder, or a pattern such as `node_modules/pdfjs-dist/cmaps/*`, from the root.
    pub src: String,
    /// The folder in `outDir` that gets it.
    pub dest: String,
    /// The name of the file or the folder there.
    pub rename: Option<String>,
}

/// A plugin of the app.
#[derive(Debug)]
pub struct LuaFile {
    pub path: String,
    pub options: Table,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Name(String),
    Options {
        #[serde(rename = "use")]
        name: String,
        #[serde(flatten)]
        options: Table,
    },
}

impl TryFrom<Vec<Entry>> for Plugins {
    type Error = String;

    fn try_from(entries: Vec<Entry>) -> Result<Self, String> {
        let mut plugins = Self::default();
        let mut names = Vec::new();
        for entry in entries {
            let (name, options) = match entry {
                Entry::Name(name) => (name, Table::new()),
                Entry::Options { name, options } => (name, options),
            };
            plugins.add(&name, options).map_err(|e| format!("plugin \"{name}\": {e:#}"))?;
            names.push(name);
        }
        if plugins.tanstack_router && plugins.tanstack_start {
            return Err(format!("\"{TANSTACK_START}\" includes \"{TANSTACK_ROUTER}\": remove it"));
        }
        if plugins.solid.is_some()
            && let Some(name) = names.iter().find(|name| OF_REACT.contains(&name.as_str()))
        {
            return Err(format!("\"{name}\" is for React, and the app has \"{SOLID}\""));
        }
        if plugins.solid_svg && plugins.solid.is_none() {
            return Err(format!("\"{SOLID_SVG}\" needs \"{SOLID}\""));
        }
        Ok(plugins)
    }
}

const NO_OPTIONS: &str = "it has no options";

impl Plugins {
    /// The options of an app with Solid that renders on a server.
    pub fn solid_start(&self) -> Option<&SolidStart> {
        self.solid.as_ref()?.start.as_ref()
    }

    /// Whether the app renders on a server.
    pub fn has_server(&self) -> bool {
        self.tanstack_start || self.solid_start().is_some()
    }

    fn add(&mut self, name: &str, options: Table) -> Result<()> {
        let mut is_new = true;
        let mut turn_on = |plugin: &mut bool, where_options_are: &str| {
            ensure!(options.is_empty(), "{where_options_are}");
            is_new = !std::mem::replace(plugin, true);
            Ok(())
        };
        match name {
            TANSTACK_ROUTER => {
                turn_on(&mut self.tanstack_router, "its options are in tsr.config.json")?;
            }
            TANSTACK_START => {
                turn_on(&mut self.tanstack_start, "its options are in tsr.config.json")?;
            }
            TAILWINDCSS => {
                let place = "its options are in the stylesheet, such as @source";
                turn_on(&mut self.tailwindcss, place)?;
            }
            SVGR => turn_on(&mut self.svgr, NO_OPTIONS)?,
            CSS_INJECTED_BY_JS => turn_on(&mut self.css_injected_by_js, NO_OPTIONS)?,
            SINGLEFILE => turn_on(&mut self.singlefile, NO_OPTIONS)?,
            SOLID_SVG => turn_on(&mut self.solid_svg, NO_OPTIONS)?,
            STYLEX => turn_on(&mut self.stylex, NO_OPTIONS)?,
            BASIC_SSL => turn_on(&mut self.basic_ssl, NO_OPTIONS)?,
            STATIC_COPY => {
                let options: StaticCopy =
                    options.try_into().context("its options are not valid")?;
                ensure!(!options.targets.is_empty(), "`targets` has no files");
                is_new = self.static_copy.is_empty();
                self.static_copy = options.targets;
            }
            REACT_COMPILER => {
                let options = options.try_into().context("its options are not valid")?;
                is_new = self.react_compiler.replace(options).is_none();
            }
            SOLID => {
                let options: Solid = options.try_into().context("its options are not valid")?;
                ensure!(
                    options.ssr || options.start.is_none(),
                    "`start` needs `ssr = true`. An app that only runs in the browser has an \
                     index.html, and none of both"
                );
                ensure!(!options.ssr || options.start.is_some(), "`ssr` needs `start = true`");
                is_new = self.solid.replace(options).is_none();
            }
            MDX => {
                let options: Mdx = options.try_into().context("its options are not valid")?;
                let count = options.themes.len();
                ensure!(
                    (1..=2).contains(&count),
                    "`themes` has one theme, or a light and a dark one"
                );
                is_new = self.mdx.replace(options).is_none();
            }
            _ if name.starts_with("./") && name.ends_with(".lua") => {
                self.lua.push(LuaFile { path: name.to_string(), options });
            }
            _ => bail!("it is not one of {}, {STATIC_COPY} or a \"./file.lua\"", NAMES.join(", ")),
        }
        ensure!(is_new, "it is in the list twice");
        Ok(())
    }
}

impl JsonSchema for Plugins {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Plugins".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let with_options = |name: &str, mut options: Schema| {
            if let Some(properties) =
                options.get_mut("properties").and_then(|properties| properties.as_object_mut())
            {
                properties.insert("use".into(), serde_json::json!({ "const": name }));
            }
            let mut required = vec![serde_json::json!("use")];
            let own = options.get("required").and_then(|names| names.as_array());
            required.extend(own.into_iter().flatten().cloned());
            options.insert("required".into(), required.into());
            options
        };
        let react_compiler = with_options(REACT_COMPILER, ReactCompiler::json_schema(generator));
        let solid = with_options(SOLID, Solid::json_schema(generator));
        let mdx = with_options(MDX, Mdx::json_schema(generator));
        let static_copy = with_options(STATIC_COPY, StaticCopy::json_schema(generator));
        let file = json_schema!({ "type": "string", "pattern": r"^\./.*\.lua$" });
        json_schema!({
            "type": "array",
            "items": {
                "anyOf": [
                    { "enum": NAMES },
                    file,
                    react_compiler,
                    solid,
                    mdx,
                    static_copy,
                    { "type": "object", "properties": { "use": file }, "required": ["use"] },
                ],
            },
        })
    }
}
