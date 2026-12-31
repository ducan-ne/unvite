//! Files that are imported as something else than code: as a URL, as text, as a component, or as a
//! module of WebAssembly. A query says which, as in Vite.

use std::{borrow::Cow, fs, path::Path, sync::Arc};

use anyhow::{Context, Result, bail};
use rolldown_common::{ModuleType, side_effects::HookSideEffects};
use rolldown_error::{BuildDiagnostic, CausedPlugin};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};
use serde_json::json;

use crate::{
    css,
    files::{Files, emit, extension},
    svg,
};

/// Loads a file of WebAssembly from its URL.
const WASM_HELPER: &str = "\0unvite/wasm.js";
const WASM_HELPER_CODE: &str = include_str!("../assets/wasm.js");

/// What an import asks for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Query {
    /// The URL of the file.
    url: bool,
    /// The text of the file.
    raw: bool,
    /// Whether the file goes into the code, if the import says so.
    inline: Option<bool>,
    /// A function that starts a module of WebAssembly.
    init: bool,
    /// A component of an SVG file.
    react: bool,
    /// The same for Solid.
    solid: bool,
}

impl Query {
    /// The path of the file before the query, and the query, if it is one of these.
    fn split(id: &str) -> Option<(&str, Self)> {
        let (file, text) = id.split_once('?')?;
        let mut query = Self::default();
        for part in text.split('&') {
            match part.trim_end_matches('=') {
                "url" => query.url = true,
                "raw" => query.raw = true,
                "inline" => query.inline = Some(true),
                "no-inline" => query.inline = Some(false),
                "init" => query.init = true,
                "react" => query.react = true,
                "component-solid" => query.solid = true,
                _ => return None,
            }
        }
        Some((file, query))
    }

    fn is_component(self) -> bool {
        self.react || self.solid
    }
}

/// Whether a module is a file as a string: its URL or its text.
pub fn is_value(id: &str) -> bool {
    Query::split(id).is_some_and(|(_, query)| !query.is_component() && !query.init)
}

pub fn is_solid_svg(id: &str) -> bool {
    Query::split(id).is_some_and(|(_, query)| query.solid)
}

/// A module with one export.
fn module(expression: &str) -> HookLoadOutput {
    HookLoadOutput {
        code: format!("export default {expression}").into(),
        side_effects: Some(HookSideEffects::False),
        module_type: Some(ModuleType::Js),
        ..Default::default()
    }
}

#[derive(Debug)]
pub struct AssetsPlugin {
    pub files: Arc<Files>,
    pub compiler: Arc<css::Compiler>,
    /// Whether an SVG file can be a component.
    pub has_svgr: bool,
    /// The same for Solid.
    pub has_solid_svg: bool,
}

impl AssetsPlugin {
    fn load_file(&self, ctx: &SharedLoadPluginContext, id: &str) -> Result<Option<HookLoadOutput>> {
        let (file, query) = match Query::split(id) {
            Some(found) => found,
            None if self.files.is_asset(id) => (id, Query::default()),
            None => return Ok(None),
        };
        ctx.add_watch_file(file);
        let read = || fs::read_to_string(file).with_context(|| format!("cannot read {file}"));
        if query.raw {
            return Ok(Some(module(&json!(read()?).to_string())));
        }
        if query.is_component() {
            let (has_plugin, name) = match query.solid {
                true => (self.has_solid_svg, "solid-svg"),
                false => (self.has_svgr, "svgr"),
            };
            if !has_plugin {
                bail!("{id}: add \"{name}\" to the plugins");
            }
            return Ok(Some(HookLoadOutput {
                code: svg::component(&read()?, query.solid)
                    .with_context(|| file.to_string())?
                    .into(),
                side_effects: Some(HookSideEffects::False),
                module_type: Some(ModuleType::Jsx),
                ..Default::default()
            }));
        }
        if css::is_stylesheet(file) {
            let css = &self.compiler.compile(ctx, file)?.css;
            if query.inline == Some(true) && !query.url {
                return Ok(Some(module(&json!(css).to_string())));
            }
            let name = Path::new(file).with_extension("css");
            let name = name.file_name().context("a stylesheet has no name")?.to_string_lossy();
            let location = emit(ctx, name.into_owned(), css.as_bytes().into(), None)?;
            return Ok(Some(module(&self.files.expression(&location))));
        }
        let location = self.files.add(ctx, Path::new(file), query.inline)?;
        let url = self.files.expression(&location);
        if query.init {
            if extension(file) != "wasm" {
                bail!("{id}: ?init is for a file of WebAssembly");
            }
            let mut output = module(&format!("(imports) => load({url}, imports)"));
            output.code =
                format!("import load from {};\n{}", json!(WASM_HELPER), output.code).into();
            return Ok(Some(output));
        }
        Ok(Some(module(&url)))
    }
}

impl Plugin for AssetsPlugin {
    fn name(&self) -> Cow<'static, str> {
        "assets".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        if args.specifier == WASM_HELPER {
            return Ok(Some(HookResolveIdOutput::from_id(WASM_HELPER)));
        }
        let Some((file, _)) = Query::split(args.specifier) else {
            return Ok(None);
        };
        let resolved = ctx.resolve(file, args.importer, None).await??;
        let id = format!("{}{}", resolved.id.as_str(), &args.specifier[file.len()..]);
        Ok(Some(HookResolveIdOutput::from_id(id)))
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if args.id == WASM_HELPER {
            return Ok(Some(HookLoadOutput {
                code: WASM_HELPER_CODE.into(),
                module_type: Some(ModuleType::Js),
                ..Default::default()
            }));
        }
        // Rolldown shows the message of its own type only.
        self.load_file(&ctx, args.id)
            .map_err(|e| BuildDiagnostic::plugin_error(CausedPlugin::new(self.name()), e).into())
    }
}
