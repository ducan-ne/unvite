//! The stylesheets of a build: a CSS file for each chunk, or its CSS in the script, and the preload
//! of what a lazy chunk needs.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use anyhow::{Result, anyhow, bail};
use arcstr::ArcStr;
use rolldown_common::{ModuleType, RollupRenderedChunk, side_effects::HookSideEffects};
use rolldown_error::{BuildDiagnostic, CausedPlugin};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookRenderChunkArgs, HookRenderChunkOutput,
    HookRenderChunkReturn, HookTransformOutputMap, HookUsage, Plugin, PluginContext,
    SharedLoadPluginContext,
};
use rolldown_utils::indexmap::FxIndexMap;
use serde_json::json;
use string_wizard::{Hires, MagicString, SourceMapOptions};

use crate::{
    config::Base,
    css,
    files::{Location, emit},
    stylex,
    target::Side,
};

/// Defines `__preload`, which loads what a lazy chunk needs, then the chunk. If a file is gone,
/// the page gets the event `vite:preloadError`, as from Vite.
const PRELOAD: &str = include_str!("../assets/preload.js");

/// The CSS file of each chunk, by the file name of the chunk before it has a hash.
#[derive(Debug, Default)]
pub struct ChunkStyles(Mutex<HashMap<ArcStr, Option<ArcStr>>>);

impl ChunkStyles {
    pub fn of(&self, chunk: &str) -> Option<ArcStr> {
        self.0.lock().ok()?.get(chunk)?.clone()
    }

    /// The one CSS file of an app with `cssCodeSplit = false`.
    pub fn whole(&self) -> Option<ArcStr> {
        self.of("")
    }
}

/// How the page of a build gets its stylesheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Each chunk has a CSS file.
    Files,
    /// The app has one CSS file.
    OneFile,
    /// Each chunk has its CSS in the script.
    Script,
}

#[derive(Debug)]
pub struct StylesPlugin {
    pub side: Side,
    pub delivery: Delivery,
    /// Whether a page asks for the chunks that a lazy one imports.
    pub preloads_modules: bool,
    pub base: Base,
    pub compiler: Arc<css::Compiler>,
    pub styles: Arc<ChunkStyles>,
    /// The CSS of the modules, by id.
    pub sheets: Mutex<HashMap<String, Arc<css::Sheet>>>,
    /// The rules of StyleX. The entries have them, after the other CSS.
    pub stylex: Option<Arc<stylex::Rules>>,
}

const IMPORTS: &str = "window.__imports = \
     JSON.parse(document.querySelector('script[type=importmap]')?.textContent ?? '{}').imports;\n";

/// The code of `__preload`, as a line of its own.
pub fn preload(base: &Base, has_import_map: bool) -> String {
    let start = match base {
        Base::Url(url) => format!("{} + file", json!(url)),
        // The script gives the whole URL.
        Base::Relative => "file".into(),
    };
    if !has_import_map {
        return PRELOAD.replace("__URL__", &start);
    }
    // A `<link>` does not go through the import map.
    let url = format!("(window.__imports?.[{start}] ?? {start})");
    format!("{IMPORTS}{}", PRELOAD.replace("__URL__", &url))
}

/// A script that puts CSS in the page.
fn injected(css: &str) -> String {
    let css = json!(css);
    format!(
        "(()=>{{if(typeof document===\"undefined\")return;\
         const e=document.createElement(\"style\");\
         e.appendChild(document.createTextNode({css}));document.head.appendChild(e)}})();\n"
    )
}

impl StylesPlugin {
    /// The code of the module of a stylesheet: the names of a CSS module.
    fn load_sheet(&self, ctx: &SharedLoadPluginContext, id: &str) -> Result<String> {
        // The client loads the stylesheets of the modules that the server renders with.
        if self.side == Side::Server && !oj_css::is_css_module(id) {
            return Ok(String::new());
        }
        if matches!(self.side, Side::Script | Side::Worker) && self.delivery != Delivery::Script {
            bail!("no page loads {id} for this script: import it with ?url or ?inline");
        }
        let sheet = self.compiler.compile(ctx, id)?;
        let code = sheet.names.as_deref().map(oj_css::css_modules_esm).unwrap_or_default();
        self.sheets.lock().map_err(|_| anyhow!("poisoned"))?.insert(id.into(), sheet);
        Ok(code)
    }

    /// The CSS of some modules, in the order they run.
    fn css_of_modules<'a>(&self, ids: impl Iterator<Item = &'a str>) -> Result<String> {
        let sheets = self.sheets.lock().map_err(|_| anyhow!("poisoned"))?;
        let css: String = ids.filter_map(|id| sheets.get(id)).map(|sheet| &*sheet.css).collect();
        // The imports of other servers come first in a file.
        if css.contains("@import") { Ok(oj_css::hoist_at_rules(&css)) } else { Ok(css) }
    }

    /// The CSS of StyleX, if `chunk` is one that a page starts with.
    fn stylex(
        &self,
        ctx: &PluginContext,
        chunk: &RollupRenderedChunk,
        chunks: &FxIndexMap<ArcStr, Arc<RollupRenderedChunk>>,
    ) -> Result<String> {
        // A lazy component of Solid is an entry too.
        let is_lazy = || chunks.values().any(|it| it.dynamic_imports.contains(&chunk.filename));
        match &self.stylex {
            Some(rules) if chunk.is_entry && !is_lazy() => {
                self.compiler.print_generated(ctx, &rules.css()?)
            }
            _ => Ok(String::new()),
        }
    }

    /// The CSS file of a chunk.
    fn css_of(
        &self,
        ctx: &PluginContext,
        chunk: &RollupRenderedChunk,
        chunks: &FxIndexMap<ArcStr, Arc<RollupRenderedChunk>>,
    ) -> Result<Option<ArcStr>> {
        let mut files = self.styles.0.lock().map_err(|_| anyhow!("poisoned"))?;
        // One file is that of the first page: the HTML loads it.
        let is_one = self.delivery == Delivery::OneFile;
        let key = if is_one { ArcStr::new() } else { chunk.filename.clone() };
        let file = match files.get(&key) {
            Some(file) => file.clone(),
            None => {
                let (name, css) = if is_one {
                    let mut all: Vec<_> = chunks.values().collect();
                    all.sort_by_key(|chunk| (!chunk.is_entry, chunk.filename.clone()));
                    let first = all[0];
                    let imports = |file: &ArcStr| chunks.get(file).map(|chunk| &chunk.imports[..]);
                    let mut seen = HashSet::new();
                    let ordered = all
                        .iter()
                        .flat_map(|chunk| with_imports(&chunk.filename, &imports))
                        .filter(|file| seen.insert(*file))
                        .flat_map(|file| chunks[file].module_ids.iter().map(|id| id.as_str()));
                    let all = self.css_of_modules(ordered)?;
                    ("style", all + &self.stylex(ctx, first, chunks)?)
                } else {
                    let ids = chunk.module_ids.iter().map(|id| id.as_str());
                    (&*chunk.name, self.css_of_modules(ids)? + &self.stylex(ctx, chunk, chunks)?)
                };
                let file = match css.is_empty() {
                    true => None,
                    false => match emit(ctx, format!("{name}.css"), css.into_bytes(), None)? {
                        Location::File { name, .. } => Some(name),
                        Location::Code(_) => None,
                    },
                };
                files.insert(key, file.clone());
                file
            }
        };
        if is_one {
            // The entries have it, and no other chunk asks for it.
            let own = file.clone().filter(|_| chunk.is_entry);
            files.insert(chunk.filename.clone(), own.clone());
            return Ok(own);
        }
        Ok(file)
    }
}

/// The chunks that load with `file`, in the order they run: `file` is the last one. `imports` has
/// nothing for a module out of the build.
pub fn with_imports<'a>(
    file: &'a ArcStr,
    imports: &impl Fn(&ArcStr) -> Option<&'a [ArcStr]>,
) -> Vec<&'a ArcStr> {
    fn visit<'a>(
        file: &'a ArcStr,
        imports: &impl Fn(&ArcStr) -> Option<&'a [ArcStr]>,
        seen: &mut HashSet<&'a ArcStr>,
        found: &mut Vec<&'a ArcStr>,
    ) {
        if let Some(own) = imports(file)
            && seen.insert(file)
        {
            for import in own {
                visit(import, imports, seen, found);
            }
            found.push(file);
        }
    }
    let mut found = Vec::new();
    visit(file, imports, &mut HashSet::new(), &mut found);
    found
}

impl StylesPlugin {
    /// `import("./page.js")` becomes `__preload([files], () => import("./page.js"))`. The names
    /// still have hash placeholders here, so the hash of a chunk covers the files it preloads.
    fn add_preloads(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
        output: &mut MagicString<'_>,
    ) -> Result<()> {
        let imports = |file: &ArcStr| args.chunks.get(file).map(|chunk| &chunk.imports[..]);
        // What each page has from the start. A lazy component of Solid is an entry too.
        let lazy: HashSet<_> =
            args.chunks.values().flat_map(|chunk| &chunk.dynamic_imports).collect();
        let loaded = args
            .chunks
            .values()
            .filter(|chunk| chunk.is_entry && !lazy.contains(&chunk.filename))
            .map(|chunk| HashSet::from_iter(with_imports(&chunk.filename, &imports)))
            .reduce(|all, page: HashSet<_>| &all & &page)
            .unwrap_or_default();

        let code = args.code.as_str();
        for file in &args.chunk.dynamic_imports {
            let mut files = Vec::new();
            for needed in with_imports(file, &imports) {
                if loaded.contains(needed) {
                    continue;
                }
                if self.delivery != Delivery::Script
                    && let Some(css) = self.css_of(ctx, &args.chunks[needed], &args.chunks)?
                {
                    files.push(css);
                }
                if self.preloads_modules {
                    files.push(needed.clone());
                }
            }
            // The page has it, or it is not in the build.
            if files.is_empty() {
                continue;
            }
            // The import alone loads a chunk that needs nothing else.
            if files.as_slice() == std::slice::from_ref(file) {
                files.clear();
            }
            let files: Vec<_> = files
                .iter()
                .map(|file| match self.base {
                    Base::Url(_) => json!(file.as_str()).to_string(),
                    Base::Relative => {
                        let url = json!(self.base.url(file, &args.chunk.filename));
                        format!("new URL({url},import.meta.url).href")
                    }
                })
                .collect();
            let files = files.join(",");
            let name = Base::Relative.url(file, &args.chunk.filename);
            let import = format!("import(\"{name}\")");
            let mut found = false;
            for (start, _) in code.match_indices(&import) {
                found = true;
                let end = start + import.len();
                output
                    .prepend_right(u32::try_from(start)?, format!("__preload([{files}],()=>"))
                    .map_err(anyhow::Error::msg)?;
                output.append_left(u32::try_from(end)?, ")").map_err(anyhow::Error::msg)?;
            }
            if !found {
                return Err(anyhow!("{} does not import {name} as expected", args.chunk.filename));
            }
        }
        Ok(())
    }
}

impl Plugin for StylesPlugin {
    fn name(&self) -> Cow<'static, str> {
        "styles".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        match self.side {
            Side::Client | Side::Worker => HookUsage::Load | HookUsage::RenderChunk,
            Side::Script if self.delivery == Delivery::Script => {
                HookUsage::Load | HookUsage::RenderChunk
            }
            Side::Server | Side::Script => HookUsage::Load,
        }
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if !css::is_stylesheet(args.id) {
            return Ok(None);
        }
        // Rolldown shows the message of its own type only.
        let code = self
            .load_sheet(&ctx, args.id)
            .map_err(|e| BuildDiagnostic::plugin_error(CausedPlugin::new(self.name()), e))?;
        Ok(Some(HookLoadOutput {
            code: code.into(),
            side_effects: Some(HookSideEffects::NoTreeshake),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }

    async fn render_chunk(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        let code = args.code.as_str();
        let mut output = MagicString::new(code);
        if self.delivery == Delivery::Script {
            let css = self.css_of_modules(args.chunk.module_ids.iter().map(|id| id.as_str()))?
                + &self.stylex(ctx, &args.chunk, &args.chunks)?;
            if !css.is_empty() {
                output.prepend(injected(&css));
            }
        } else if self.side == Side::Client {
            self.css_of(ctx, &args.chunk, &args.chunks)?;
        }
        if self.side == Side::Client {
            self.add_preloads(ctx, args, &mut output)?;
        }
        if !output.has_changed() {
            return Ok(None);
        }
        let map = HookTransformOutputMap::from_if_enabled(args.options.sourcemap.is_some(), || {
            output.source_map(SourceMapOptions { hires: Hires::Boundary, ..Default::default() })
        });
        Ok(Some(HookRenderChunkOutput { code: output.to_string(), map }))
    }
}
