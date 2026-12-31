//! No code of the server in the browser, and none of the browser in the server. It checks what is
//! in the build: an import that nothing uses is not in it.

use std::{
    borrow::Cow,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{Result, anyhow, bail};
use rolldown_common::Output;
use rolldown_plugin::{
    HookGenerateBundleArgs, HookNoopReturn, HookResolveIdArgs, HookResolveIdReturn, HookUsage,
    Plugin, PluginContext,
};

use crate::target::Side;

const START_SERVER: &str = "/@tanstack/start-server-core/";

#[derive(Debug)]
pub struct ProtectionPlugin {
    root: PathBuf,
    side: Side,
    /// The files that import the marker of the other side.
    marked: Mutex<HashSet<String>>,
}

impl ProtectionPlugin {
    pub fn new(root: &Path, side: Side) -> Self {
        Self { root: root.to_path_buf(), side, marked: Mutex::default() }
    }

    fn is_denied(&self, id: &str) -> Result<bool> {
        let file = id.split('?').next().unwrap_or(id);
        if self.marked.lock().map_err(|_| anyhow!("poisoned"))?.contains(file) {
            return Ok(true);
        }
        let name = file.rsplit('/').next().unwrap_or(file);
        Ok(match self.side {
            Side::Client if file.contains("/node_modules/") => file.contains(START_SERVER),
            Side::Client | Side::Script | Side::Worker => name.contains(".server."),
            Side::Server => name.contains(".client.") && !file.contains("/node_modules/"),
        })
    }

    /// The path of a module for a message.
    fn display<'a>(&self, id: &'a str) -> &'a str {
        Path::new(id).strip_prefix(&self.root).ok().and_then(|path| path.to_str()).unwrap_or(id)
    }

    /// The first importers from `id` up to a file of the app.
    fn importers(&self, ctx: &PluginContext, id: &str) -> Vec<String> {
        let mut chain = vec![id.to_string()];
        while let Some(info) = chain.last().and_then(|id| ctx.get_module_info(id)) {
            let next = info.importers.iter().chain(info.dynamic_importers.iter()).next();
            let Some(next) = next.map(|id| id.as_str()).filter(|id| !chain.iter().any(|c| c == id))
            else {
                break;
            };
            let is_app = !next.contains("/node_modules/") && !next.starts_with('\0');
            chain.push(next.to_string());
            if is_app {
                break;
            }
        }
        chain
    }
}

impl Plugin for ProtectionPlugin {
    fn name(&self) -> Cow<'static, str> {
        "import-protection".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::GenerateBundle
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let marker = match self.side {
            Side::Client | Side::Script | Side::Worker => "/server-only",
            Side::Server => "/client-only",
        };
        let is_marker = args.specifier.strip_suffix(marker).is_some_and(|package| {
            package.starts_with("@tanstack/") && package.ends_with("-start")
        });
        if is_marker && let Some(importer) = args.importer {
            let file = importer.split('?').next().unwrap_or(importer).to_string();
            self.marked.lock().map_err(|_| anyhow!("poisoned"))?.insert(file);
        }
        Ok(None)
    }

    async fn generate_bundle(
        &self,
        ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let (this, other) = match self.side {
            Side::Client | Side::Script | Side::Worker => ("client", "server"),
            Side::Server => ("server", "client"),
        };
        for output in args.bundle.iter() {
            let Output::Chunk(chunk) = output else { continue };
            for (id, module) in chunk.modules.keys.iter().zip(&chunk.modules.values) {
                if module.rendered_byte_length() == 0 || !self.is_denied(id.as_str())? {
                    continue;
                }
                let chain = self.importers(ctx, id.as_str());
                let importers: Vec<_> = chain.iter().skip(1).map(|id| self.display(id)).collect();
                bail!(
                    "{} is for the {other} only and it is in the {this}, imported by {}",
                    self.display(id.as_str()),
                    importers.join(", by ")
                );
            }
        }
        Ok(())
    }
}
