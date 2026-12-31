//! `new URL("./file.wasm", import.meta.url)` of a large file. Rolldown reads the other ones itself.

use std::{borrow::Cow, path::Path, sync::Arc};

use anyhow::{Result, anyhow};
use oj_compiler::meta_glob::{MetaUrlKind, scan_import_meta_urls};
use rolldown_common::ImportKind;
use rolldown_plugin::{
    HookTransformArgs, HookTransformOutput, HookTransformOutputMap, HookTransformReturn, HookUsage,
    Plugin, PluginContext, PluginContextResolveOptions, SharedTransformPluginContext,
};
use serde_json::json;
use string_wizard::{Hires, MagicString, SourceMapOptions};

use crate::files::{Files, Location};

#[derive(Debug)]
pub struct UrlsPlugin {
    pub files: Arc<Files>,
}

impl UrlsPlugin {
    async fn rewrite(
        &self,
        ctx: &PluginContext,
        code: &str,
        id: &str,
    ) -> Result<Option<HookTransformOutput>> {
        let mut edits = Vec::new();
        for site in scan_import_meta_urls(code, id).map_err(|e| anyhow!("{e}"))? {
            let MetaUrlKind::Asset { file, postfix } = &site.kind else {
                continue;
            };
            let options = PluginContextResolveOptions {
                import_kind: ImportKind::NewUrl,
                ..Default::default()
            };
            let Ok(resolved) = ctx.resolve(file, Some(id), Some(options)).await? else {
                continue;
            };
            let path = Path::new(resolved.id.as_str());
            if resolved.external.is_external() || !self.files.copies.takes(path) {
                continue;
            }
            if let Location::File { reference, .. } = self.files.add(ctx, path, Some(false))? {
                let end = if postfix.is_empty() {
                    String::new()
                } else {
                    format!(" + {}", json!(postfix))
                };
                let url = format!("new URL(import.meta.ROLLDOWN_FILE_URL_{reference}{end})");
                edits.push((site.start, site.end, url));
            }
        }
        if edits.is_empty() {
            return Ok(None);
        }
        let mut output = MagicString::new(code);
        for (start, end, url) in edits {
            output
                .update(u32::try_from(start)?, u32::try_from(end)?, url)
                .map_err(|e| anyhow!("{e}"))?;
        }
        let map =
            output.source_map(SourceMapOptions { hires: Hires::Boundary, ..Default::default() });
        Ok(Some(HookTransformOutput {
            code: Some(output.to_string()),
            map: HookTransformOutputMap::Sourcemap(Box::new(map)),
            ..Default::default()
        }))
    }
}

impl Plugin for UrlsPlugin {
    fn name(&self) -> Cow<'static, str> {
        "urls".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Transform
    }

    async fn transform(
        &self,
        ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        if !args.code.contains("import.meta.url") {
            return Ok(None);
        }
        self.rewrite(&ctx, args.code, args.id).await
    }
}
