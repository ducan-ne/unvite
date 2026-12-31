//! The app, and one build of it with Rolldown: of a SPA, or of a side of an app that also renders
//! on a server.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

use anyhow::{Context, Result, anyhow, ensure};
use futures::future::{BoxFuture, try_join_all};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use rolldown::{Bundler, BundlerConfig, InputItem};
use rolldown_common::{Output, TsConfig};
use rolldown_error::{BuildDiagnostic, EventKind};
use rolldown_plugin::{__inner::SharedPluginable, Plugin};
use rolldown_plugin_esm_external_require::EsmExternalRequirePlugin;
use rolldown_utils::{js_regex::HybridRegex, pattern_filter::StringOrRegex};
use sugar_path::SugarPath;
use toml::Table;

use crate::{
    AppArgs,
    assets::AssetsPlugin,
    config::{Base, Config, Script},
    copies::Copies,
    css,
    env::{self, Env},
    files::Files,
    glob::GlobPlugin,
    json::JsonPlugin,
    lua::{self, LuaPlugin},
    mdx::{Highlighter, MdxPlugin},
    react::{ReactCompilerPlugin, Report},
    resolve::{Aliases, RUNTIME_MODULES, ResolvePlugin},
    solid,
    styles::{ChunkStyles, Delivery, StylesPlugin},
    stylex,
    target::{Command, Side, Target},
    urls::UrlsPlugin,
    wasm::WasmPlugin,
    workers::{Bundle, WorkersPlugin},
};

/// The app, and what its builds share.
pub struct Project {
    pub root: PathBuf,
    pub out_dir: PathBuf,
    /// Whether a build empties `out_dir`.
    pub empties_out_dir: bool,
    pub command: Command,
    pub mode: String,
    pub config: Config,
    pub env: Env,
    pub files: Arc<Files>,
    /// The path of the page that gets all of the build, with the plugin `singlefile`.
    pub single_page: Option<String>,
    pub lua: Vec<Arc<LuaPlugin>>,
    pub compiler: Arc<css::Compiler>,
    pub compiled: Arc<Report>,
    /// Colors the code in the pages of the plugin `mdx`.
    highlighter: Option<Arc<Highlighter>>,
    /// The files with functions of the server that the client of an app with Solid calls.
    pub server_modules: solid::ServerModules,
    warnings: Mutex<BTreeMap<String, usize>>,
}

/// The files of one build.
pub struct Build {
    pub outputs: Vec<Output>,
    pub styles: Arc<ChunkStyles>,
    /// The file with the import map of the chunks.
    pub import_map: Option<String>,
}

impl Build {
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.outputs.iter().map(Output::filename)
    }
}

/// The errors of a build, with the code that each is about.
pub fn report<'a>(errors: impl IntoIterator<Item = &'a BuildDiagnostic>) -> anyhow::Error {
    let errors: Vec<_> = errors.into_iter().map(|e| e.to_diagnostic().to_string()).collect();
    anyhow!("the build failed\n{}", errors.join("\n"))
}

pub fn write(files: &Files, output: &Output, folder: &Path) -> Result<()> {
    let path = folder.join(output.filename());
    fs::create_dir_all(path.parent().context("a file has no folder")?)?;
    files.copies.write(output.content_as_bytes(), &path)
}

/// Writes a Worker over the one before it. `wrangler dev` loads the folder again when a file in it
/// changes, so the entry comes last and an equal file stays as it is.
fn replace(files: &Files, outputs: &[Output], folder: &Path) -> Result<()> {
    let is_entry = |output: &Output| matches!(output, Output::Chunk(chunk) if chunk.is_entry);
    let mut old = files_in(folder)?;
    let (entries, others): (Vec<_>, Vec<_>) = outputs.iter().partition(|output| is_entry(output));
    for output in others.into_iter().chain(entries) {
        let path = folder.join(output.filename());
        if !old.remove(&path) || !files.copies.is_same(output.content_as_bytes(), &path)? {
            write(files, output, folder)?;
        }
    }
    for path in old {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn files_in(folder: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    if folder.is_dir() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                files.extend(files_in(&path)?);
            } else {
                files.insert(path);
            }
        }
    }
    Ok(files)
}

impl Project {
    /// Reads unvite.toml, and runs the `setup` of the Lua plugins.
    /// `flags` has the options of the command line.
    pub fn load(args: &AppArgs, command: Command, mut flags: Table) -> Result<Arc<Self>> {
        let root = args.root.canonicalize().context("the root does not exist")?;
        let default_mode = match command {
            Command::Dev => "development",
            Command::Build => "production",
        };
        let mode = args.mode.clone().unwrap_or(default_mode.into());
        if let Some(base) = &args.base {
            flags.insert("base".into(), base.clone().into());
        }
        let mut config = Config::load(&root, flags)?;
        let out_dir = config.out_dir(&root);
        let empties_out_dir = config.build.empty_out_dir.unwrap_or(out_dir.starts_with(&root));
        let base = match command {
            // The server has the files of a CDN too.
            Command::Dev => Base::Url(config.base.path()),
            Command::Build => config.base.clone(),
        };
        // The dev server gives the page its files.
        let single_page = (config.plugins.singlefile && command == Command::Build)
            .then(|| config.pages(&root)[0].path.relative(&root).display().to_string());
        let copies = Copies::new(command == Command::Build);
        let files = Arc::new(Files::new(&root, &config, base, single_page.as_deref(), copies));

        let lua = lua::load(&root, &out_dir, &mode, &config.plugins.lua)?;
        let mut defines = BTreeMap::new();
        if config.plugins.tanstack_start {
            defines.extend(env::start_defines());
        }
        if config.plugins.solid.is_some() {
            // Its runtime asks for it. They are experimental, and unvite has none.
            defines.insert("__SOLID_SERVER_COMPONENTS__".into(), "false".into());
        }
        for plugin in &lua {
            if config.prerender.is_none() {
                plugin.refuse("sitemap", "unvite.toml has no [prerender]")?;
            }
            defines.extend(plugin.setup()?);
        }
        for environment in config.environments.values_mut() {
            let define = &mut environment.define.0;
            let own = std::mem::replace(define, defines.clone());
            define.extend(own);
            define.extend(args.defines.iter().cloned());
        }
        Ok(Arc::new(Self {
            env: Env {
                folder: config.env_dir.path(&root, ""),
                prefixes: config.env_prefix.0.clone(),
                mode: mode.clone(),
                base: files.base.as_str().to_string(),
                command,
            },
            compiler: Arc::new(css::Compiler::new(&root, command, &config, Arc::clone(&files))),
            highlighter: config
                .plugins
                .mdx
                .as_ref()
                .map(|mdx| Arc::new(Highlighter::new(&mdx.themes))),
            root,
            out_dir,
            empties_out_dir,
            command,
            mode,
            config,
            files,
            single_page,
            lua,
            compiled: Arc::default(),
            server_modules: Arc::default(),
            warnings: Mutex::default(),
        }))
    }

    /// The plugins of a build, `own` among them.
    fn plugins(
        self: &Arc<Self>,
        side: Side,
        environment: &str,
        own: Vec<SharedPluginable>,
        tsconfig: TsConfig,
        emits_urls: bool,
    ) -> Result<Vec<SharedPluginable>> {
        let (root, config, files) = (&self.root, &self.config, &self.files);
        let aliases = Aliases::new(&config.resolve);
        // The plugins of the app see the code before a built-in one changes it.
        let mut plugins: Vec<_> =
            self.lua.iter().filter_map(|lua| LuaPlugin::transform(lua, files)).collect();
        if let Some(highlighter) = &self.highlighter {
            plugins.push(MdxPlugin::new_shared(MdxPlugin::new(Arc::clone(highlighter))));
        }
        let mut dedupe = config.environment(environment).resolve.dedupe.clone();
        if config.plugins.solid.is_some() {
            let has = |name: &&str| {
                root.ancestors().any(|folder| folder.join("node_modules").join(name).exists())
            };
            dedupe.extend(solid::PACKAGES.into_iter().filter(has).map(String::from));
        }
        plugins.push(ResolvePlugin::new_shared(ResolvePlugin::new(
            root,
            side,
            aliases.clone(),
            dedupe,
        )));
        if side == Side::Server {
            plugins.push(EsmExternalRequirePlugin::new_shared(EsmExternalRequirePlugin {
                external: vec![StringOrRegex::Regex(HybridRegex::new(RUNTIME_MODULES)?)],
                skip_duplicate_check: true,
            }));
            plugins.push(WasmPlugin::new_shared(WasmPlugin { files: Arc::clone(files) }));
        }
        let builder: Arc<dyn Bundle> = Arc::clone(self) as Arc<dyn Bundle>;
        let builder: Weak<dyn Bundle> = Arc::downgrade(&builder);
        plugins.push(WorkersPlugin::new_shared(WorkersPlugin {
            builder,
            files: Arc::clone(files),
            format: config.worker.format,
        }));
        if emits_urls {
            plugins.push(UrlsPlugin::new_shared(UrlsPlugin { files: Arc::clone(files) }));
        }
        plugins.push(AssetsPlugin::new_shared(AssetsPlugin {
            files: Arc::clone(files),
            compiler: Arc::clone(&self.compiler),
            has_svgr: config.plugins.svgr,
            has_solid_svg: config.plugins.solid_svg,
        }));
        plugins.extend(own);
        if let Some(solid) = &config.plugins.solid {
            // A web worker and a script render nothing that a server did.
            let is_app = matches!(side, Side::Client | Side::Server);
            let has_server = is_app && config.plugins.solid_start().is_some();
            let modules = has_server.then(|| Arc::clone(&self.server_modules));
            plugins.extend(solid::plugins(root, &solid.exclude, side, self.command, modules));
        }
        plugins.push(JsonPlugin::new_shared(JsonPlugin));
        plugins.push(GlobPlugin::new_shared(GlobPlugin::new(root, aliases, tsconfig)));
        // The server renders a component once: there is nothing to memoize.
        if side != Side::Server
            && let Some(compiler) = &config.plugins.react_compiler
        {
            plugins.push(ReactCompilerPlugin::new_shared(ReactCompilerPlugin::new(
                compiler,
                Arc::clone(&self.compiled),
            )));
        }
        Ok(plugins)
    }

    /// The options and the plugins of a build. One of `own` gives the page its stylesheets.
    pub fn bundler(
        self: &Arc<Self>,
        target: Target<'_>,
        own: Vec<SharedPluginable>,
    ) -> Result<BundlerConfig> {
        let environment = target.environment;
        let side = target.side;
        let options = self.options(target)?;
        let tsconfig = options.tsconfig.clone().unwrap_or_default();
        let emits_urls = self.command == Command::Build
            && options
                .experimental
                .as_ref()
                .is_some_and(|options| options.resolve_new_url_to_asset == Some(true));
        let plugins = self.plugins(side, environment, own, tsconfig, emits_urls)?;
        Ok(BundlerConfig::new(options, plugins))
    }

    /// Runs a build and writes its files to the folder of the target, but the caller writes those
    /// of the server and of a web worker.
    pub async fn build(
        self: &Arc<Self>,
        target: Target<'_>,
        mut own: Vec<SharedPluginable>,
    ) -> Result<Build> {
        let (side, config) = (target.side, &self.config);
        let styles = Arc::default();
        let mut rules = None;
        if config.plugins.stylex {
            let (plugin, found) = stylex::plugin(&self.root, self.command);
            // It reads the code of the app, with its JSX.
            own.insert(0, plugin);
            rules = Some(found);
        }
        own.push(StylesPlugin::new_shared(StylesPlugin {
            side,
            delivery: match config.build.css_code_split {
                _ if config.plugins.css_injected_by_js => Delivery::Script,
                Some(false) => Delivery::OneFile,
                _ => Delivery::Files,
            },
            preloads_modules: config.build.module_preload.unwrap_or(true),
            base: self.files.base.clone(),
            compiler: Arc::clone(&self.compiler),
            styles: Arc::clone(&styles),
            sheets: Mutex::default(),
            stylex: rules,
        }));
        let out_dir = target.out_dir;
        let BundlerConfig { options, plugins } = self.bundler(target, own)?;
        let import_map = options
            .experimental
            .as_ref()
            .and_then(|options| options.chunk_import_map.as_ref())
            .map(|map| map.file_name.clone().unwrap_or("importmap.json".into()));
        let mut bundler = Bundler::with_plugins(options, plugins).map_err(|e| report(e.iter()))?;
        let output = match side {
            Side::Client | Side::Script => bundler.write().await,
            Side::Server | Side::Worker => bundler.generate().await,
        }
        .map_err(|e| report(e.iter()))?;
        bundler.close().await.map_err(|e| report(e.iter()))?;
        // Rolldown leaves these to the runtime, which finds none of them.
        let missing: Vec<_> = output
            .warnings
            .iter()
            .filter(|warning| matches!(warning.kind(), EventKind::UnresolvedImport))
            .collect();
        ensure!(missing.is_empty(), report(missing));
        ensure!(!output.assets.is_empty(), "the build has no files");
        if matches!(side, Side::Client | Side::Script) {
            output.assets.par_iter().try_for_each(|output| {
                self.files
                    .copies
                    .finish(output.content_as_bytes(), &out_dir.join(output.filename()))
            })?;
        }
        let mut warnings = self.warnings.lock().map_err(|_| anyhow!("poisoned"))?;
        for warning in &output.warnings {
            *warnings.entry(warning.kind().to_string()).or_default() += 1;
        }
        Ok(Build { outputs: output.assets, styles, import_map })
    }

    /// Builds the environments with a script of their own, after the pages are in `pages_dir`: a
    /// script goes next to them, and a Worker to a folder in `outDir`. Returns the files.
    pub async fn build_scripts(self: &Arc<Self>, pages_dir: &Path) -> Result<Vec<String>> {
        let builds = self.config.scripts().map(async |script| {
            let name = script.name;
            self.build_script(script, pages_dir)
                .await
                .with_context(|| format!("[environments.{name}]"))
        });
        Ok(try_join_all(builds).await?.concat())
    }

    async fn build_script(
        self: &Arc<Self>,
        script: Script<'_>,
        pages_dir: &Path,
    ) -> Result<Vec<String>> {
        let (side, out_dir) = if script.is_worker {
            (Side::Server, self.out_dir.join(script.name))
        } else {
            (Side::Script, pages_dir.to_path_buf())
        };
        let input = InputItem {
            name: Some(script.name.to_string()),
            import: script.file.display().to_string(),
        };
        let target =
            Target { side, environment: script.name, input: vec![input], out_dir: &out_dir };
        let build = self.build(target, Vec::new()).await?;
        if script.is_worker {
            replace(&self.files, &build.outputs, &out_dir)?;
        }
        let folder = out_dir.strip_prefix(&self.out_dir)?;
        let files = build.outputs.iter().map(|output| folder.join(output.filename()));
        Ok(files.map(|file| file.display().to_string()).collect())
    }

    /// How many warnings of each kind the builds gave.
    pub fn warnings(&self) -> Result<BTreeMap<String, usize>> {
        Ok(self.warnings.lock().map_err(|_| anyhow!("poisoned"))?.clone())
    }
}

impl Bundle for Project {
    fn bundle(self: Arc<Self>, file: String) -> BoxFuture<'static, Result<Vec<Output>>> {
        Box::pin(async move { Ok(self.build(self.worker(&file), Vec::new()).await?.outputs) })
    }
}
