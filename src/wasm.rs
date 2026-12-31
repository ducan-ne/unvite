//! The `.wasm` files that a Worker imports. The runtime compiles them, so the import stays and leads
//! to a file next to the code. With `?url` it is the URL of a file for the browser, as in a page.

use std::{borrow::Cow, path::Path, sync::Arc};

use rolldown_common::{EmittedAsset, ResolvedExternal};
use rolldown_plugin::{
    HookRenderChunkArgs, HookRenderChunkReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext,
};
use rolldown_plugin_utils::rewrite_emitted_asset_references;

use crate::files::Files;

/// Stands for the file in the code of a chunk, until its path from the chunk is known.
const PLACEHOLDER: &str = "__UNVITE_WASM__#";

/// Keeps the files next to the code of a Worker.
#[derive(Debug)]
pub struct WasmPlugin {
    pub files: Arc<Files>,
}

impl Plugin for WasmPlugin {
    fn name(&self) -> Cow<'static, str> {
        "wasm".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::RenderChunk
    }

    /// Emits the file, and keeps its import out of the build.
    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let (file, query) = args.specifier.split_once('?').unwrap_or((args.specifier, ""));
        if !file.ends_with(".wasm") {
            return Ok(None);
        }
        let resolved = ctx.resolve(file, args.importer, None).await??;
        if !query.is_empty() {
            let id = format!("{}?{query}", resolved.id.as_str());
            return Ok(Some(HookResolveIdOutput::from_id(id)));
        }
        let path = Path::new(resolved.id.as_str());
        let source = self.files.content(path)?;
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        let asset = EmittedAsset { name, source: source.into(), ..Default::default() };
        let reference = ctx.emit_file(asset, None, None)?;
        Ok(Some(HookResolveIdOutput {
            id: format!("{PLACEHOLDER}{reference}").into(),
            external: Some(ResolvedExternal::Bool(true)),
            ..Default::default()
        }))
    }

    /// Writes the paths of the files into a chunk.
    async fn render_chunk(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        Ok(rewrite_emitted_asset_references(ctx, args, PLACEHOLDER))
    }
}
