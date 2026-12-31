//! Web workers, as in Vite: `new Worker(new URL("./worker.ts", import.meta.url))`, and an import
//! with `?worker` or `?sharedworker`. Each worker is a build of its own.

use std::{
    borrow::Cow,
    fmt,
    path::Path,
    sync::{Arc, Weak},
};

use anyhow::{Context, Result, anyhow};
use futures::future::BoxFuture;
use oj_compiler::meta_glob::{
    MetaUrlKind, MetaUrlTarget, apply_import_meta_urls, has_scheme, scan_import_meta_urls,
};
use rolldown_common::{ModuleType, Output, side_effects::HookSideEffects};
use rolldown_error::{BuildDiagnostic, CausedPlugin};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage,
    Plugin, PluginContext, SharedLoadPluginContext, SharedTransformPluginContext,
};
use serde_json::json;

use crate::{
    config::WorkerFormat,
    files::{Files, emit_as},
};

/// Builds a worker.
pub trait Bundle: Send + Sync {
    fn bundle(self: Arc<Self>, file: String) -> BoxFuture<'static, Result<Vec<Output>>>;
}

/// What an import asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Query {
    is_shared: bool,
    /// The URL of the script, and not a class that starts it.
    is_url: bool,
    /// The script goes into the code.
    is_inline: bool,
}

impl Query {
    /// The path of the file before the query, and the query, if it is one for a worker.
    fn split(id: &str) -> Option<(&str, Self)> {
        let (file, text) = id.split_once('?')?;
        let has = |name: &str| text.split('&').any(|part| part.trim_end_matches('=') == name);
        let is_shared = has("sharedworker");
        (is_shared || has("worker")).then(|| {
            (file, Self { is_shared, is_url: has("url"), is_inline: has("inline") && !is_shared })
        })
    }
}

pub struct WorkersPlugin {
    pub builder: Weak<dyn Bundle>,
    pub files: Arc<Files>,
    pub format: WorkerFormat,
}

impl fmt::Debug for WorkersPlugin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("WorkersPlugin").finish_non_exhaustive()
    }
}

/// The module of a worker that is in the code.
fn inline_module(code: &str, options: &str) -> String {
    let code = json!(code);
    format!(
        r#"const code = {code};
const blob = typeof self !== "undefined" && self.Blob && new Blob([code], {{ type: "text/javascript;charset=utf-8" }});
export default function WorkerWrapper(options) {{
  let url;
  try {{
    url = blob && URL.createObjectURL(blob);
    if (!url) throw "";
    const worker = new Worker(url, {options});
    worker.addEventListener("error", () => URL.revokeObjectURL(url));
    return worker;
  }} catch {{
    return new Worker("data:text/javascript;charset=utf-8," + encodeURIComponent(code), {options});
  }}
}}"#
    )
}

impl WorkersPlugin {
    async fn load_worker(&self, ctx: &PluginContext, id: &str) -> Result<Option<String>> {
        let Some((file, query)) = Query::split(id) else {
            return Ok(None);
        };
        let builder = self.builder.upgrade().context("the app is gone")?;
        let outputs = builder.bundle(file.to_string()).await.with_context(|| id.to_string())?;
        ctx.add_watch_file(file);
        let mut entry = None;
        for output in outputs {
            let name = output.filename().to_string();
            let chunk = match output {
                Output::Chunk(chunk) => Arc::unwrap_or_clone(chunk),
                Output::Asset(asset) => {
                    emit_as(ctx, &name, Arc::unwrap_or_clone(asset).source)?;
                    continue;
                }
            };
            for module in chunk.module_ids.iter().map(|id| id.as_str()) {
                let module = module.split('?').next().unwrap_or(module);
                if Path::new(module).is_file() {
                    ctx.add_watch_file(module);
                }
            }
            if chunk.is_entry && query.is_inline && !query.is_url {
                entry = Some((None, chunk.code));
                continue;
            }
            let location = emit_as(ctx, &name, chunk.code.into())?;
            if chunk.is_entry {
                entry = Some((Some(location), String::new()));
            }
        }
        let (location, code) = entry.context("the worker has no script")?;
        let kind = if self.format == WorkerFormat::Es { "type: \"module\", " } else { "" };
        let options = format!("{{ {kind}name: options?.name }}");
        Ok(Some(match location {
            None => inline_module(&code, &options),
            Some(location) if query.is_url => {
                format!("export default {}", self.files.expression(&location))
            }
            Some(location) => {
                let class = if query.is_shared { "SharedWorker" } else { "Worker" };
                let url = self.files.expression(&location);
                format!(
                    "export default function WorkerWrapper(options) {{\n  \
                     return new {class}({url}, {options});\n}}"
                )
            }
        }))
    }

    async fn rewrite(&self, ctx: &PluginContext, code: &str, id: &str) -> Result<Option<String>> {
        let sites = scan_import_meta_urls(code, id).map_err(|e| anyhow!("{e}"))?;
        let mut targets = Vec::new();
        for site in &sites {
            targets.push(match &site.kind {
                MetaUrlKind::Worker { file, .. } if !has_scheme(file) => {
                    match ctx.resolve(file, Some(id), None).await? {
                        Ok(resolved) => MetaUrlTarget::File(resolved.id.as_str().into()),
                        Err(_) => MetaUrlTarget::Unresolved,
                    }
                }
                // Rolldown knows the other files.
                _ => MetaUrlTarget::Unresolved,
            });
        }
        let is_file = |target: &MetaUrlTarget| *target != MetaUrlTarget::Unresolved;
        // `new URL(`./${name}.png`, import.meta.url)` becomes an `import.meta.glob`.
        let has_variable = |kind: &MetaUrlKind| matches!(kind, MetaUrlKind::Template { .. });
        if !targets.iter().any(is_file) && !sites.iter().any(|site| has_variable(&site.kind)) {
            return Ok(None);
        }
        Ok(Some(apply_import_meta_urls(code, &sites, &targets)))
    }
}

impl Plugin for WorkersPlugin {
    fn name(&self) -> Cow<'static, str> {
        "workers".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::Transform
    }

    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let Some((file, _)) = Query::split(args.specifier) else {
            return Ok(None);
        };
        let resolved = ctx.resolve(file, args.importer, None).await??;
        let id = format!("{}{}", resolved.id.as_str(), &args.specifier[file.len()..]);
        Ok(Some(HookResolveIdOutput::from_id(id)))
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        // Rolldown shows the message of its own type only.
        let code = self
            .load_worker(&ctx, args.id)
            .await
            .map_err(|e| BuildDiagnostic::plugin_error(CausedPlugin::new(self.name()), e))?;
        Ok(code.map(|code| HookLoadOutput {
            code: code.into(),
            side_effects: Some(HookSideEffects::False),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }

    async fn transform(
        &self,
        ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        if !args.code.contains("import.meta.url") {
            return Ok(None);
        }
        let code = self.rewrite(&ctx, args.code, args.id).await?;
        Ok(code.map(|code| HookTransformOutput { code: Some(code), ..Default::default() }))
    }
}
