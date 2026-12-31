//! `resolve` of unvite.toml, and the modules of Node.js: the server has them, the browser gets an
//! empty module for each.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, PluginContextResolveOptions,
    SharedLoadPluginContext,
};

use crate::{config::Resolve, target::Side};

/// The modules that a Worker finds in its runtime.
pub const RUNTIME_MODULES: &str = "^(node|cloudflare):";

const NODE: &str = "node:";
const BUILTIN: &str = "\0node-builtin";
const BUILTINS: &[&str] = &[
    "assert",
    "buffer",
    "child_process",
    "crypto",
    "events",
    "fs",
    "http",
    "https",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "querystring",
    "stream",
    "string_decoder",
    "tls",
    "tty",
    "url",
    "util",
    "vm",
    "worker_threads",
    "zlib",
];

/// What stands in for import specifiers.
#[derive(Debug, Clone)]
pub struct Aliases(
    /// The longest come first.
    Vec<(String, String)>,
);

impl Aliases {
    pub fn new(resolve: &Resolve) -> Self {
        let mut aliases: Vec<_> = resolve.alias.clone().into_iter().collect();
        aliases.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        Self(aliases)
    }

    pub fn get(&self, specifier: &str) -> Option<String> {
        self.0.iter().find_map(|(from, to)| {
            if from == specifier {
                return Some(to.clone());
            }
            if let Some(folder) = from.strip_suffix('*') {
                return specifier.starts_with(folder).then(|| to.clone());
            }
            let rest = specifier.strip_prefix(from.as_str())?;
            // Nothing is under a file.
            let is_under = from.ends_with('/') || rest.starts_with('/');
            (is_under && !Path::new(to).is_file()).then(|| format!("{to}{rest}"))
        })
    }
}

#[derive(Debug)]
pub struct ResolvePlugin {
    root: PathBuf,
    side: Side,
    aliases: Aliases,
    /// The packages that the app has one copy of.
    dedupe: Vec<String>,
}

impl ResolvePlugin {
    pub fn new(root: &Path, side: Side, aliases: Aliases, dedupe: Vec<String>) -> Self {
        Self { root: root.to_path_buf(), side, aliases, dedupe }
    }

    /// Whether the root says which copy of a package an import gets.
    fn is_deduped(&self, specifier: &str) -> bool {
        self.dedupe.iter().any(|name| {
            specifier
                .strip_prefix(name.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }

    fn is_builtin(&self, specifier: &str) -> bool {
        if let Some(name) = specifier.strip_prefix(NODE) {
            return !name.is_empty();
        }
        let name = specifier.split('/').next().unwrap_or(specifier);
        BUILTINS.contains(&name)
            && !self.root.ancestors().any(|dir| dir.join("node_modules").join(name).exists())
    }
}

impl Plugin for ResolvePlugin {
    fn name(&self) -> Cow<'static, str> {
        "resolve".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let options = PluginContextResolveOptions { import_kind: args.kind, ..Default::default() };
        if let Some(target) = self.aliases.get(args.specifier) {
            if Path::new(&target).is_file() {
                return Ok(Some(HookResolveIdOutput::from_id(target)));
            }
            // It can lack its extension, or be a package.
            let resolved = ctx.resolve(&target, args.importer, Some(options)).await??;
            return Ok(Some(HookResolveIdOutput::from_resolved_id(resolved)));
        }
        if self.is_deduped(args.specifier) {
            let root = self.root.join("package.json").display().to_string();
            let resolved = ctx.resolve(args.specifier, Some(&root), Some(options)).await??;
            return Ok(Some(HookResolveIdOutput::from_resolved_id(resolved)));
        }
        if !self.is_builtin(args.specifier) {
            return Ok(None);
        }
        if self.side != Side::Server {
            return Ok(Some(HookResolveIdOutput::from_id(BUILTIN)));
        }
        if args.specifier.starts_with(NODE) {
            return Ok(None);
        }
        // A Worker knows the built-ins by their full name only.
        let resolved = ctx
            .resolve(&format!("{NODE}{}", args.specifier), args.importer, Some(options))
            .await??;
        Ok(Some(HookResolveIdOutput::from_resolved_id(resolved)))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        Ok((args.id == BUILTIN)
            .then(|| HookLoadOutput { code: "module.exports = {}".into(), ..Default::default() }))
    }
}
