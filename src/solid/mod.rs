//! Solid 2: its own compiler, which is in Rust. Each step is a plugin of its own, so that Rolldown
//! puts their sourcemaps together.

mod start;

use std::{
    borrow::Cow,
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Result, anyhow};
use rolldown_common::{EmittedChunk, ModuleInfo, NormalModule, PreserveEntrySignatures};
use rolldown_plugin::{
    __inner::SharedPluginable, HookNoopReturn, HookTransformArgs, HookTransformOutput,
    HookTransformOutputMap, HookTransformReturn, HookUsage, Plugin, PluginContext,
    SharedTransformPluginContext,
};
use rolldown_sourcemap::sourcemap_from_json;
use solidjs_compiler::{
    CompileOptions, Generate, LAZY_PLACEHOLDER_PREFIX, SourceNames, TransformDirectivesOptions,
    TransformLazyOptions, TransformRefreshOptions, TransformSourceNamesOptions, compile,
    transform_directives, transform_lazy, transform_refresh, transform_source_names,
};
pub use start::build;

use crate::{
    assets, manifest,
    target::{Command, Side},
};

/// The packages that an app has one copy of: two of them do not see each other's signals.
pub const PACKAGES: [&str; 3] = ["solid-js", "@solidjs/web", "@solidjs/signals"];
/// The condition of a package that has its components as JSX.
pub const CONDITION: &str = "solid";
const REFRESH: &str = "solid-js/refresh";
const DIRECTIVE: &str = "use server";
pub const SCRIPTS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// The files with functions of the server that the client calls.
pub type ServerModules = Arc<Mutex<BTreeSet<PathBuf>>>;

/// What the compiler does with a file, in this order.
#[derive(Debug, Clone)]
enum Step {
    /// `createSignal(0)` gets the name of its variable, for the messages of Solid.
    Names,
    /// The client gets a request in place of each function with "use server".
    ServerFunctions(ServerModules),
    /// `lazy(() => import("./page"))` gets the path of the file, by which the server finds its
    /// chunk in the manifest.
    Lazy,
    /// A change of a component replaces it in the page.
    Refresh,
    Jsx,
}

#[derive(Debug)]
struct SolidPlugin {
    step: Step,
    root: PathBuf,
    side: Side,
    is_dev: bool,
    /// Whether the browser takes over what a server has rendered.
    hydrates: bool,
    /// The folders with components of React.
    exclude: Vec<PathBuf>,
}

/// The plugins of a build. An app that renders on a server gives `modules`.
pub fn plugins(
    root: &Path,
    exclude: &[PathBuf],
    side: Side,
    command: Command,
    modules: Option<ServerModules>,
) -> Vec<SharedPluginable> {
    let is_dev = command == Command::Dev;
    let hydrates = modules.is_some();
    // The id of a module has no symlinks.
    let exclude: Vec<_> =
        exclude.iter().map(|it| it.canonicalize().unwrap_or_else(|_| it.clone())).collect();
    let steps = [
        is_dev.then_some(Step::Names),
        modules.map(Step::ServerFunctions),
        hydrates.then_some(Step::Lazy),
        (is_dev && side == Side::Client).then_some(Step::Refresh),
        Some(Step::Jsx),
    ];
    let plugin = |step| {
        SolidPlugin::new_shared(SolidPlugin {
            step,
            root: root.to_path_buf(),
            side,
            is_dev,
            hydrates,
            exclude: exclude.clone(),
        })
    };
    steps.into_iter().flatten().map(plugin).collect()
}

/// The code of a step and its sourcemap in JSON.
type Output = (String, Option<String>);

impl SolidPlugin {
    fn handles(&self, file: &str, code: &str) -> bool {
        if self.exclude.iter().any(|folder| Path::new(file).starts_with(folder)) {
            return false;
        }
        let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension);
        let is_own = !file.contains("/node_modules/");
        let has_jsx = ["tsx", "jsx"].contains(&extension);
        match self.step {
            Step::Jsx => has_jsx,
            Step::Refresh => has_jsx && is_own,
            _ if !SCRIPTS.contains(&extension) => false,
            Step::Names => is_own,
            Step::ServerFunctions(_) => is_own && code.contains(DIRECTIVE),
            Step::Lazy => ["lazy", "clientOnly"].iter().any(|name| code.contains(name)),
        }
    }

    /// The step on a file, or none if it has nothing to change.
    fn run(&self, id: &str, file: &str, code: &str, has_map: bool) -> Result<Option<Output>> {
        let filename = Some(file.to_string());
        let root = Some(self.root.display().to_string());
        let source_map = Some(has_map);
        let input = code.to_string();
        let output = match &self.step {
            Step::Names => {
                let options = TransformSourceNamesOptions {
                    filename,
                    root,
                    source_map,
                    ..Default::default()
                };
                transform_source_names(input, Some(options)).map(|out| (out.code, out.map))
            }
            Step::ServerFunctions(modules) => {
                let mode = if self.side == Side::Server { "server" } else { "client" };
                let options = TransformDirectivesOptions {
                    filename,
                    root,
                    source_map,
                    mode: Some(mode.into()),
                    ..Default::default()
                };
                let output = transform_directives(input, Some(options));
                if let Ok(output) = &output {
                    if !output.valid {
                        return Ok(None);
                    }
                    if self.side == Side::Client {
                        modules.lock().map_err(|_| anyhow!("poisoned"))?.insert(file.into());
                    }
                }
                output.map(|out| (out.code, out.map))
            }
            Step::Lazy => {
                let options = TransformLazyOptions { filename, source_map };
                transform_lazy(input, Some(options)).map(|out| (out.code, out.map))
            }
            Step::Refresh => {
                let options = TransformRefreshOptions {
                    filename,
                    source_map,
                    bundler: Some("vite".into()),
                    import_source: Some(REFRESH.into()),
                    ..Default::default()
                };
                transform_refresh(input, Some(options)).map(|out| (out.code, out.map))
            }
            Step::Jsx => {
                let is_server = self.side == Side::Server;
                let options = CompileOptions {
                    filename,
                    root,
                    generate: if is_server { Generate::Ssr } else { Generate::Dom },
                    hydratable: self.hydrates,
                    dev: self.is_dev,
                    lower_show: !self.is_dev,
                    // The lines are those of the step before, so there are no locations.
                    source_names: SourceNames {
                        components: self.is_dev,
                        bindings: self.is_dev,
                        locations: false,
                    },
                    source_map: has_map,
                    ..Default::default()
                };
                compile(code, &options).map(|mut out| {
                    // `lazy` over `import.meta.glob` finds the path of its file here.
                    if is_server && self.hydrates {
                        let key = serde_json::json!(manifest::relative(&self.root, id));
                        out.code.push_str(&format!("\nexport const $$moduleUrl = {key};\n"));
                    }
                    (out.code, out.source_map)
                })
            }
        };
        let output = output.map_err(|error| anyhow!("{file}: {error}"))?;
        Ok((output.0 != code).then_some(output))
    }

    /// Puts the paths of the files in place of what each `lazy` imports.
    async fn resolve_lazy(&self, ctx: &PluginContext, id: &str, code: String) -> Result<String> {
        let start = format!("\"{LAZY_PLACEHOLDER_PREFIX}");
        let mut parts = code.split(&start);
        let mut output = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let (specifier, rest) =
                part.split_once('"').ok_or_else(|| anyhow!("{id}: a lazy import has no end"))?;
            let resolved = ctx.resolve(specifier, Some(id), None).await??;
            let key = manifest::relative(&self.root, &resolved.id);
            output.push_str(&serde_json::json!(key).to_string());
            output.push_str(rest);
        }
        Ok(output)
    }
}

impl Plugin for SolidPlugin {
    fn name(&self) -> Cow<'static, str> {
        match self.step {
            Step::Names => "solid-names",
            Step::ServerFunctions(_) => "solid-server-functions",
            Step::Lazy => "solid-lazy",
            Step::Refresh => "solid-refresh",
            Step::Jsx => "solid",
        }
        .into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        if matches!(self.step, Step::Lazy) && self.side == Side::Client {
            return HookUsage::Transform | HookUsage::ModuleParsed;
        }
        HookUsage::Transform
    }

    async fn transform(
        &self,
        ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let file = args.id.split('?').next().unwrap_or(args.id);
        // The component of an SVG file is JSX.
        let is_svg = assets::is_solid_svg(args.id);
        let file = &*if is_svg { Cow::Owned(format!("{file}.jsx")) } else { Cow::Borrowed(file) };
        if !self.handles(file, args.code) {
            return Ok(None);
        }
        let has_map = ctx.options().sourcemap.is_some();
        let Some((mut code, map)) = self.run(args.id, file, args.code, has_map)? else {
            return Ok(None);
        };
        if matches!(self.step, Step::Lazy) {
            code = self.resolve_lazy(&ctx, args.id, code).await?;
        }
        let map = map.as_deref().and_then(sourcemap_from_json);
        Ok(Some(HookTransformOutput {
            code: Some(code),
            map: map.map_or(HookTransformOutputMap::Null, Into::into),
            ..Default::default()
        }))
    }

    /// Each lazy file gets a chunk, also if another one has its code: the server names it, and the
    /// browser reads its exports.
    async fn module_parsed(
        &self,
        ctx: &PluginContext,
        module: Arc<ModuleInfo>,
        _: &NormalModule,
    ) -> HookNoopReturn {
        for id in module.dynamically_imported_ids.iter() {
            let file = id.split('?').next().unwrap_or(id);
            let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension);
            if !Path::new(file).is_absolute()
                || file.contains("/node_modules/")
                || !SCRIPTS.contains(&extension)
            {
                continue;
            }
            ctx.emit_chunk(EmittedChunk {
                name: None,
                file_name: None,
                id: id.to_string(),
                importer: None,
                preserve_entry_signatures: Some(PreserveEntrySignatures::ExportsOnly),
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(step: Step, side: Side, code: &str) -> Option<String> {
        let plugin = SolidPlugin {
            step,
            root: "/app".into(),
            side,
            is_dev: false,
            hydrates: true,
            exclude: vec!["/app/react".into()],
        };
        assert!(!plugin.handles("/app/react/a.tsx", code));
        let file = "/app/src/a.tsx";
        assert!(plugin.handles(file, code), "{code}");
        plugin.run(file, file, code, false).unwrap().map(|(code, _)| code)
    }

    #[test]
    fn each_side_has_its_jsx() {
        let code = "export default () => <p>{name()}</p>";
        let client = run(Step::Jsx, Side::Client, code).unwrap();
        assert!(client.contains("template") && !client.contains("$$moduleUrl"), "{client}");
        let server = run(Step::Jsx, Side::Server, code).unwrap();
        assert!(server.contains("ssr") && server.contains("$$moduleUrl = \"src/a.tsx\""));
    }

    #[test]
    fn server_functions() {
        let modules = ServerModules::default();
        let step = || Step::ServerFunctions(Arc::clone(&modules));
        let code = "export async function load() { \"use server\"; return secret }";
        assert!(run(step(), Side::Server, code).unwrap().contains("return secret"));
        assert!(modules.lock().unwrap().is_empty());
        assert!(!run(step(), Side::Client, code).unwrap().contains("secret"));
        assert!(modules.lock().unwrap().contains(Path::new("/app/src/a.tsx")));
        // A text is not a directive.
        assert_eq!(run(step(), Side::Client, "export const text = \"use server\""), None);
    }

    #[test]
    fn an_error_names_the_file() {
        let plugin = SolidPlugin {
            step: Step::Jsx,
            root: "/app".into(),
            side: Side::Client,
            is_dev: false,
            hydrates: false,
            exclude: Vec::new(),
        };
        let error = plugin.run("/app/a.tsx", "/app/a.tsx", "<p>", false).unwrap_err();
        assert!(error.to_string().starts_with("/app/a.tsx: "), "{error}");
    }
}
