//! The plugins of the app: Lua files. docs/plugins.md describes the API.

mod api;
mod code;
mod transform;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use mlua::{Function, Lua, LuaSerdeExt, Table, Value, serde::SerializeOptions};
use regex::Regex;
use rolldown_plugin::__inner::SharedPluginable;

use crate::{files::Files, plugins::LuaFile, sitemap::Entry};

const HOOKS: [&str; 6] = ["name", "setup", "transform", "html", "sitemap", "finish"];
const TRANSFORM_KEYS: [&str; 3] = ["filter", "contains", "run"];

/// A plugin. Files are transformed in parallel, so each thread that needs one gets a Lua state of
/// its own.
pub struct LuaPlugin {
    /// The path in unvite.toml, for messages.
    path: String,
    source: String,
    options: toml::Table,
    project: Project,
    filter: Option<Filter>,
    /// What `setup` returned: `ctx.data` of the other hooks.
    data: OnceLock<serde_json::Value>,
    states: Mutex<Vec<State>>,
}

#[derive(Clone)]
struct Project {
    root: PathBuf,
    out_dir: PathBuf,
    mode: String,
}

/// Which files `transform` gets. Rust checks it, so another file does not start Lua.
struct Filter {
    path: Regex,
    contains: Option<String>,
}

struct State {
    lua: Lua,
    hooks: Table,
    /// What every hook finds in its `ctx`.
    base: Table,
}

pub fn load(
    root: &Path,
    out_dir: &Path,
    mode: &str,
    files: &[LuaFile],
) -> Result<Vec<Arc<LuaPlugin>>> {
    let project =
        Project { root: root.to_path_buf(), out_dir: out_dir.to_path_buf(), mode: mode.into() };
    files
        .iter()
        .map(|file| {
            let path = root.join(&file.path);
            let mut plugin = LuaPlugin {
                path: file.path.clone(),
                source: fs::read_to_string(&path)
                    .with_context(|| format!("cannot read {}", path.display()))?,
                options: file.options.clone(),
                project: project.clone(),
                filter: None,
                data: OnceLock::new(),
                states: Mutex::default(),
            };
            let state = plugin.new_state()?;
            plugin.filter = plugin.filter_of(&state)?;
            plugin.give_back(state)?;
            Ok(Arc::new(plugin))
        })
        .collect()
}

fn check_keys(table: &Table, known: &[&str]) -> Result<()> {
    for pair in table.pairs::<Value, Value>() {
        let key = pair.map_err(message)?.0.to_string().map_err(message)?;
        if !known.contains(&key.as_str()) {
            bail!("unknown key \"{key}\", expected one of {}", known.join(", "));
        }
    }
    Ok(())
}

/// A Lua error without its stack.
fn message(error: mlua::Error) -> anyhow::Error {
    let text = error.to_string();
    anyhow!("{}", text.split("\nstack traceback:").next().unwrap_or(&text))
}

impl LuaPlugin {
    fn new_state(&self) -> Result<State> {
        self.start().with_context(|| format!("plugin {}", self.path))
    }

    fn start(&self) -> Result<State> {
        let lua = Lua::new();
        api::install(&lua).map_err(message)?;
        let value: Value =
            lua.load(&self.source).set_name(format!("@{}", self.path)).eval().map_err(message)?;
        let value = match value {
            Value::Function(function) => {
                let options = lua.to_value(&self.options).map_err(message)?;
                function.call(options).map_err(message)?
            }
            value => value,
        };
        let Value::Table(hooks) = value else {
            bail!("expected a table with hooks, not {}", value.type_name());
        };
        check_keys(&hooks, &HOOKS)?;
        api::lock_globals(&lua).map_err(message)?;
        let base = api::base(&lua, &self.path, &self.project).map_err(message)?;
        if let Some(data) = self.data.get() {
            base.set("data", api::from_json(&lua, data).map_err(message)?).map_err(message)?;
        }
        Ok(State { lua, hooks, base })
    }

    fn filter_of(&self, state: &State) -> Result<Option<Filter>> {
        let read = || -> Result<Option<Filter>> {
            let Some(transform) = state.hooks.get::<Option<Table>>("transform").map_err(message)?
            else {
                return Ok(None);
            };
            check_keys(&transform, &TRANSFORM_KEYS)?;
            transform.get::<Function>("run").map_err(message)?;
            let path: String = transform.get("filter").map_err(message)?;
            let contains = transform.get("contains").map_err(message)?;
            Ok(Some(Filter { path: Regex::new(&path)?, contains }))
        };
        read().with_context(|| format!("plugin {}: transform", self.path))
    }

    fn give_back(&self, state: State) -> Result<()> {
        self.states.lock().map_err(|_| anyhow!("poisoned"))?.push(state);
        Ok(())
    }

    /// Runs `call` with a state that no other thread uses, and a `ctx` for what the hook adds.
    fn with_state<T>(
        &self,
        hook: &str,
        call: impl FnOnce(&State, Table) -> mlua::Result<T>,
    ) -> Result<T> {
        let free = self.states.lock().map_err(|_| anyhow!("poisoned"))?.pop();
        let state = match free {
            Some(state) => state,
            None => self.new_state()?,
        };
        let result = api::context(&state.lua, &state.base)
            .and_then(|ctx| call(&state, ctx))
            .map_err(message)
            .with_context(|| format!("plugin {}: {hook}", self.path));
        self.give_back(state)?;
        result
    }

    /// Runs `setup` and returns the constants that it defines.
    pub fn setup(&self) -> Result<BTreeMap<String, String>> {
        let defines = Arc::new(Mutex::new(BTreeMap::new()));
        let data = self.with_state("setup", |state, ctx| {
            let Some(setup) = state.hooks.get::<Option<Function>>("setup")? else {
                return Ok(serde_json::Value::Null);
            };
            ctx.set("define", api::define(&state.lua, Arc::clone(&defines))?)?;
            ctx.set("write", api::write(&state.lua, self.project.root.clone())?)?;
            let data = api::to_json(&state.lua, setup.call(ctx)?)?;
            state.base.set("data", api::from_json(&state.lua, &data)?)?;
            Ok(data)
        })?;
        self.data.set(data).map_err(|_| anyhow!("setup ran twice"))?;
        let defines = std::mem::take(&mut *defines.lock().map_err(|_| anyhow!("poisoned"))?);
        Ok(defines)
    }

    pub fn transform(plugin: &Arc<Self>, files: &Arc<Files>) -> Option<SharedPluginable> {
        plugin.filter.as_ref()?;
        let transform = transform::Transform(Arc::clone(plugin), Arc::clone(files));
        Some(rolldown_plugin::Plugin::new_shared(transform))
    }

    /// An error if the plugin has `hook`, which would never run.
    pub fn refuse(&self, hook: &str, reason: &str) -> Result<()> {
        let has_hook = self.with_state(hook, |state, _| {
            Ok(state.hooks.get::<Option<Function>>(hook)?.is_some())
        })?;
        ensure!(!has_hook, "plugin {}: it has `{hook}`, and {reason}", self.path);
        Ok(())
    }

    /// The page after `html`. `name` is its file.
    pub fn html(&self, page: String, name: &str) -> Result<String> {
        self.with_state("html", |state, ctx| {
            let Some(html) = state.hooks.get::<Option<Function>>("html")? else {
                return Ok(page);
            };
            Ok(html.call::<Option<String>>((ctx, page.as_str(), name))?.unwrap_or(page))
        })
    }

    /// The pages of the sitemap after `sitemap`, which edits the list or returns another one.
    pub fn sitemap(&self, pages: Vec<Entry>) -> Result<Vec<Entry>> {
        self.with_state("sitemap", |state, ctx| {
            let Some(sitemap) = state.hooks.get::<Option<Function>>("sitemap")? else {
                return Ok(pages);
            };
            let without_null = SerializeOptions::new().serialize_none_to_null(false);
            let list = state.lua.to_value_with(&pages, without_null)?;
            let returned: Option<Table> = sitemap.call((ctx, &list))?;
            state.lua.from_value(returned.map_or(list, Value::Table))
        })
    }

    /// Runs `finish` with the files of the build.
    pub fn finish(&self, files: &[&str]) -> Result<()> {
        self.with_state("finish", |state, ctx| {
            let Some(finish) = state.hooks.get::<Option<Function>>("finish")? else {
                return Ok(());
            };
            ctx.set("write", api::write(&state.lua, self.project.root.clone())?)?;
            finish.call((ctx, files))
        })
    }
}
