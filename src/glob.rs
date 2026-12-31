//! `import.meta.glob`, and `import()` of a path with variables, expanded by oj's ports of Vite's
//! plugins.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{Result, anyhow, bail};
use oj_compiler::{
    glob::{
        DYNAMIC_IMPORT_HELPER_ID, DYNAMIC_IMPORT_HELPER_JS,
        expand_dynamic_import_vars_vite_source_aliased, subpath_imports_glob,
    },
    meta_glob::transform_glob,
};
use oxc_resolver::{
    ResolveOptions, Resolver, TsconfigDiscovery, TsconfigOptions, TsconfigReferences,
};
use rolldown_common::{ModuleType, TsConfig};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage,
    Plugin, PluginContext, SharedLoadPluginContext, SharedTransformPluginContext,
};

use crate::resolve::Aliases;

#[derive(Debug)]
pub struct GlobPlugin {
    root: PathBuf,
    aliases: Aliases,
    /// Knows the `paths` of the tsconfig that each file belongs to.
    resolver: Resolver,
}

impl GlobPlugin {
    pub fn new(root: &Path, aliases: Aliases, tsconfig: TsConfig) -> Self {
        let tsconfig = match tsconfig.with_base(root) {
            TsConfig::Auto(is_on) => is_on.then_some(TsconfigDiscovery::AutoStrict),
            TsConfig::Manual(config_file) => Some(TsconfigDiscovery::Manual(TsconfigOptions {
                config_file,
                references: TsconfigReferences::Auto,
            })),
        };
        let resolver = Resolver::new(ResolveOptions { tsconfig, ..Default::default() });
        Self { root: root.to_path_buf(), aliases, resolver }
    }

    /// The code, and the folders that its patterns look in.
    fn expand(&self, code: &str, id: &str) -> Result<(String, Vec<PathBuf>)> {
        let file = Path::new(id.split('?').next().unwrap_or(id));
        let tsconfig = self.resolver.find_tsconfig(file)?;
        let folder = file.parent().unwrap_or(&self.root);
        let unknown = Mutex::new(None);
        let alias = |pattern: &str| {
            if let Some(path) = self.aliases.get(pattern).filter(|path| path.starts_with('/')) {
                return Some(path);
            }
            let paths = tsconfig
                .as_ref()
                .map(|tsconfig| tsconfig.resolve_path_alias_or_base_url(pattern))
                .unwrap_or_default();
            let path = paths
                .iter()
                .find(|path| fixed_part(path).is_dir())
                .or(paths.first())
                .map(|path| path.display().to_string())
                .or_else(|| subpath_imports_glob(folder, pattern));
            if path.is_none()
                && let Ok(mut unknown) = unknown.lock()
            {
                *unknown = Some(pattern.to_string());
            }
            path
        };
        let code = expand_dynamic_import_vars_vite_source_aliased(code, Path::new(id), &alias);
        // It asks about each import with a variable, and leaves those alone that are no path.
        if let Ok(mut unknown) = unknown.lock() {
            *unknown = None;
        }
        let mut calls = Vec::new();
        let code = transform_glob(&code, Path::new(id), &self.root, &alias, &mut calls)
            .map_err(|e| anyhow!("{e}"))?;
        if let Some(pattern) = unknown.into_inner()? {
            bail!(
                "import.meta.glob: \"{pattern}\" starts with none of ./, ../, / and **, and no \
                 `paths` of a tsconfig.json have it"
            );
        }
        let patterns = calls.iter().flat_map(|call| &call.patterns);
        let folders = patterns
            .filter(|pattern| !pattern.starts_with('!'))
            .map(|pattern| fixed_part(Path::new(pattern)))
            .collect();
        Ok((code, folders))
    }
}

/// The folder that `pattern` looks in.
fn fixed_part(pattern: &Path) -> PathBuf {
    pattern
        .components()
        .take_while(|part| !part.as_os_str().to_string_lossy().contains(['*', '?', '[', '{', '(']))
        .collect()
}

impl Plugin for GlobPlugin {
    fn name(&self) -> Cow<'static, str> {
        "glob".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::Transform
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok((args.specifier == DYNAMIC_IMPORT_HELPER_ID)
            .then(|| HookResolveIdOutput::from_id(DYNAMIC_IMPORT_HELPER_ID)))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        Ok((args.id == DYNAMIC_IMPORT_HELPER_ID).then(|| HookLoadOutput {
            code: DYNAMIC_IMPORT_HELPER_JS.into(),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }

    async fn transform(
        &self,
        ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let has_variable = || args.code.contains("import(") && args.code.contains("${");
        if args.id.contains("/node_modules/")
            || !(args.code.contains("import.meta.glob") || has_variable())
        {
            return Ok(None);
        }
        let (code, folders) =
            self.expand(args.code, args.id).map_err(|e| anyhow!("{}: {e}", args.id))?;
        if code == args.code.as_str() {
            return Ok(None);
        }
        // A new file in one of them can match, so the dev server reads this one again.
        for folder in folders {
            ctx.add_watch_file(&folder.display().to_string());
        }
        Ok(Some(HookTransformOutput { code: Some(code), ..Default::default() }))
    }
}
