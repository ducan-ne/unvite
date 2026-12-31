//! The two sides of the code: the browser gets a request in place of each server function and no
//! code of the server, the server gets no code of the browser.

use std::{
    borrow::Cow,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Result, anyhow};
use arcstr::ArcStr;
use oj_compiler::{
    client_only_jsx::prune_client_only_jsx,
    env_fns::{Env, rewrite_env_fns_with},
    server_fns::{
        FsModules, find_server_fns_for, handler_id, may_declare, rewrite_client,
        rewrite_server_provider, rewrite_ssr_caller,
    },
};
use rolldown_common::{ModuleType, RollupRenderedChunk};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookRenderChunkArgs, HookRenderChunkOutput,
    HookRenderChunkReturn, HookResolveIdArgs, HookResolveIdOutput, HookResolveIdReturn,
    HookTransformArgs, HookTransformOutput, HookTransformOutputMap, HookTransformReturn, HookUsage,
    Plugin, PluginContext, SharedLoadPluginContext, SharedTransformPluginContext,
};

use string_wizard::{Hires, MagicString, SourceMapOptions};

use super::{Entries, SCRIPTS, ServerFn, ServerFns, factories};
use crate::{
    config::Base,
    routes::{RouteTree, load_part},
    styles::{preload, with_imports},
};

/// The module with the code of the server functions of a file. The file itself calls them.
const PROVIDER_QUERY: &str = "?tss-serverfn-split";

/// The modules of this plugin start with it.
const PREFIX: &str = "unvite:";
const PRELOAD_MODULE: &str = "unvite:preload";
const SERVER_FNS: &str = "unvite:server-fns";
const SERVER_ONLY_FNS: &str = "unvite:server-only-fns";
const MANIFEST: &str = "unvite:manifest";
/// The scripts of the pages. The app imports it.
const PAGE_SCRIPTS: &str = "unvite:scripts";

#[derive(Debug)]
enum Target {
    Client {
        tree_file: PathBuf,
        /// The route tree without the routes that only the server has.
        tree: String,
        /// The server functions that the build finds.
        fns: Arc<Mutex<ServerFns>>,
    },
    Server {
        fns: ServerFns,
        /// The files of the client for each route.
        manifest: String,
        /// Their URLs.
        scripts: String,
    },
}

#[derive(Debug)]
pub struct StartPlugin {
    root: PathBuf,
    entries: Arc<Entries>,
    target: Target,
}

/// The path of `file` from `root`, as the id of a server function has it.
pub fn relative_to(root: &Path, file: &Path) -> String {
    let shared = root.components().zip(file.components()).take_while(|(a, b)| a == b).count();
    let up = root.components().skip(shared).map(|_| Component::ParentDir);
    let path: PathBuf = up.chain(file.components().skip(shared)).collect();
    path.display().to_string()
}

fn load_fn(function: &ServerFn) -> Result<String> {
    let module = serde_json::to_string(&format!("{}{PROVIDER_QUERY}", function.file))?;
    Ok(format!("[{}, () => import({module})]", serde_json::to_string(&function.export)?))
}

impl StartPlugin {
    pub fn client(root: &Path, entries: &Arc<Entries>, tree: &RouteTree) -> Result<Self> {
        let target = Target::Client {
            tree_file: tree.file.clone(),
            tree: tree.output.client_tree().map_err(|e| anyhow!("{e}"))?,
            fns: Arc::default(),
        };
        Ok(Self { root: root.to_path_buf(), entries: Arc::clone(entries), target })
    }

    pub fn server(
        root: &Path,
        entries: &Arc<Entries>,
        fns: ServerFns,
        manifest: String,
        scripts: String,
    ) -> Self {
        let target = Target::Server { fns, manifest, scripts };
        Self { root: root.to_path_buf(), entries: Arc::clone(entries), target }
    }

    /// The server functions that the client calls. They are complete after its build.
    pub fn fns(&self) -> Arc<Mutex<ServerFns>> {
        match &self.target {
            Target::Client { fns, .. } => Arc::clone(fns),
            Target::Server { .. } => Arc::default(),
        }
    }

    fn virtual_module(&self, name: &str) -> Result<Option<String>> {
        Ok(match (name, &self.target) {
            (PRELOAD_MODULE, _) => Some(preload(&Base::default(), false)),
            (MANIFEST, Target::Server { manifest, .. }) => Some(manifest.clone()),
            (PAGE_SCRIPTS, Target::Server { scripts, .. }) => Some(scripts.clone()),
            (SERVER_ONLY_FNS, _) => Some("export const serverOnly = new Map()".to_string()),
            (SERVER_FNS, Target::Server { fns, .. }) => {
                let mut list = String::new();
                for (id, function) in fns {
                    list.push_str(&format!("\"{id}\": {},\n", load_fn(function)?));
                }
                let module = include_str!("../../assets/server-fns.js");
                Some(module.replace("fns = {}", &format!("fns = {{{list}}}")))
            }
            _ => None,
        })
    }

    async fn compile(
        &self,
        ctx: &SharedTransformPluginContext,
        source: &str,
        id: &str,
    ) -> Result<Option<String>> {
        let file = id.split('?').next().unwrap_or(id);
        let env = match self.target {
            Target::Client { .. } => Env::Client,
            Target::Server { .. } => Env::Server,
        };
        let mut code = match env {
            Env::Server => prune_client_only_jsx(source, file),
            Env::Client => None,
        };

        let input = code.as_deref().unwrap_or(source);
        let factories = factories::reexported(ctx, input, file, id).await?;
        let instances = factories::start_instances(ctx, input, file, id).await?;
        code = rewrite_env_fns_with(input, file, env, &factories, &instances)
            .map_err(|e| anyhow!("{id}: {e}"))?
            .or(code);

        let input = code.as_deref().unwrap_or(source);
        if id.contains("/node_modules/") || !may_declare(input) {
            return Ok(code);
        }
        let relative = relative_to(&self.root, Path::new(file));
        let modules = FsModules::new(&self.root);
        let found = || {
            find_server_fns_for(input, &relative, &modules, env).into_iter().map(|function| {
                let id = handler_id(&relative, &function.handler);
                (id, ServerFn { file: file.to_string(), export: function.handler })
            })
        };
        let output =
            match &self.target {
                Target::Client { fns, .. } => {
                    fns.lock().map_err(|_| anyhow!("poisoned"))?.extend(found());
                    rewrite_client(input, &relative, &modules)
                }
                Target::Server { .. } if id.ends_with(PROVIDER_QUERY) => {
                    rewrite_server_provider(input, &relative, &modules)
                }
                Target::Server { fns, .. } => {
                    // The client has no call of these, so a request for one must fail.
                    let mut own = String::new();
                    for (id, function) in found().filter(|(id, _)| !fns.contains_key(id)) {
                        own.push_str(&format!(
                            "\n__serverOnly.set(\"{id}\", {});",
                            load_fn(&function)?
                        ));
                    }
                    let import = format!(
                        "\nimport {{ serverOnly as __serverOnly }} from \"{SERVER_ONLY_FNS}\";"
                    );
                    rewrite_ssr_caller(input, &relative, &modules).map(|output| {
                        output.map(|code| {
                            if own.is_empty() { code } else { format!("{code}{import}{own}") }
                        })
                    })
                }
            };
        Ok(output.map_err(|e| anyhow!("{id}: {e}"))?.or(code))
    }
}

impl Plugin for StartPlugin {
    fn name(&self) -> Cow<'static, str> {
        "tanstack-start".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::Transform | HookUsage::RenderChunk
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let file = |file: &Path| file.display().to_string();
        let module = |name: &str| format!("\0{name}");
        let is_server = matches!(self.target, Target::Server { .. });
        let id = match args.specifier {
            "#tanstack-router-entry" => file(&self.entries.router),
            "#tanstack-start-entry" => file(&self.entries.start),
            "#tanstack-start-server-fn-resolver" if is_server => module(SERVER_FNS),
            "tanstack-start-manifest:v" if is_server => module(MANIFEST),
            name if name.starts_with(PREFIX) => module(name),
            name if name.ends_with(PROVIDER_QUERY) => name.to_string(),
            _ => return Ok(None),
        };
        Ok(Some(HookResolveIdOutput::from_id(id)))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if args.id.ends_with(PROVIDER_QUERY) {
            return Ok(Some(load_part(args.id)?));
        }
        let code = match (&self.target, args.id.strip_prefix('\0')) {
            (_, Some(name)) => self.virtual_module(name)?,
            (Target::Client { tree_file, tree, .. }, None) if Path::new(args.id) == tree_file => {
                Some(tree.clone())
            }
            _ => None,
        };
        Ok(code.map(|code| HookLoadOutput {
            code: code.into(),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }

    async fn transform(
        &self,
        ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let file = args.id.split('?').next().unwrap_or(args.id);
        let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension);
        if args.id.starts_with('\0') || !(SCRIPTS.contains(&extension)) {
            return Ok(None);
        }
        let mut code = self.compile(&ctx, args.code, args.id).await?;
        if matches!(self.target, Target::Client { .. }) && Path::new(args.id) == self.entries.client
        {
            let entry = code.as_deref().unwrap_or(args.code);
            code = Some(format!("import \"{PRELOAD_MODULE}\"; {entry}"));
        }
        Ok(code.map(|code| HookTransformOutput { code: Some(code), ..Default::default() }))
    }

    /// A script of a page runs without the entry of the app, so a chunk of it that loads another
    /// one brings `__preload`.
    async fn render_chunk(
        &self,
        _ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        let is_script = |chunk: &RollupRenderedChunk| {
            let id = chunk.facade_module_id.as_ref();
            chunk.is_entry
                && id.is_some_and(|id| {
                    self.entries.scripts.iter().any(|file| file == Path::new(id.as_str()))
                })
        };
        let imports = |file: &ArcStr| args.chunks.get(file).map(|chunk| &chunk.imports[..]);
        if args.chunk.dynamic_imports.is_empty()
            || !args.chunks.values().filter(|chunk| is_script(chunk)).any(|script| {
                with_imports(&script.filename, &imports).contains(&&args.chunk.filename)
            })
        {
            return Ok(None);
        }
        let mut output = MagicString::new(args.code.as_str());
        output.prepend(preload(&Base::default(), false));
        let map = HookTransformOutputMap::from_if_enabled(args.options.sourcemap.is_some(), || {
            output.source_map(SourceMapOptions { hires: Hires::Boundary, ..Default::default() })
        });
        Ok(Some(HookRenderChunkOutput { code: output.to_string(), map }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_from_the_root() {
        let relative = |file: &str| relative_to(Path::new("/repo/apps/web"), Path::new(file));
        assert_eq!(relative("/repo/apps/web/src/a.ts"), "src/a.ts");
        assert_eq!(relative("/repo/packages/ui/a.ts"), "../../packages/ui/a.ts");
    }
}
