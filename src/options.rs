//! The options of Rolldown for a build of the app.

use anyhow::{Context, Result, bail, ensure};
use rolldown::{BundlerOptions, CodeSplittingMode, OutputFormat, SourceMapType};
use toml::{Table, Value, toml};

use crate::{
    build::Project,
    config::{
        Base, Build, CLIENT, Environment, Sourcemap, SourcemapKind, WorkerFormat, flatten, merge,
        parse, retain_for_dev,
    },
    solid::CONDITION,
    target::{Command, Side, Target},
};

/// What `build.rolldownOptions` can change.
fn defaults(side: Side, command: Command, config: &Environment, is_solid: bool) -> Table {
    let Environment { build, resolve, .. } = config;
    let mut options = toml! {
        platform = "browser"
        format = "esm"
        legalComments = "none"
        topLevelVar = true
        tsconfig = true
        preserveEntrySignatures = "strict"
        experimental.lazyBarrel = true
        resolve.extensions = [".mjs", ".js", ".mts", ".ts", ".jsx", ".tsx", ".json"]
    };
    let folder = build.assets_dir.as_deref().unwrap_or("assets");
    let file = |name: &str| match folder {
        "" => Value::from(name),
        folder => Value::from(format!("{folder}/{name}")),
    };
    options.insert("chunkFilenames".into(), file("[name].[hash].js"));
    options.insert("assetFilenames".into(), file("[name].[hash][extname]"));
    let is_minified = command == Command::Build && build.is_minified();
    options.insert("minify".into(), is_minified.into());
    if is_minified {
        merge(&mut options, toml! { comments = false });
    }
    let entry = match side {
        Side::Client | Side::Worker => file("[name].[hash].js"),
        // The runtime reads the exports of the entry.
        Side::Server => "index.js".into(),
        Side::Script => "[name].js".into(),
    };
    options.insert("entryFilenames".into(), entry);
    if side == Side::Client {
        options.insert("preserveEntrySignatures".into(), "false".into());
    }
    if side != Side::Server {
        merge(&mut options, toml! { experimental.resolveNewUrlToAsset = true });
    }

    let mode = if command == Command::Dev { "development" } else { "production" };
    let conditions = match (&resolve.conditions, side) {
        (Some(own), _) => own.clone(),
        (None, Side::Server) => {
            ["workerd", "worker", "module", "browser", mode].map(String::from).into()
        }
        (None, _) => ["module", "browser", mode].map(String::from).into(),
    };
    let conditions = conditions.into_iter().map(|name| match name.as_str() {
        "development|production" => mode.to_string(),
        _ => name,
    });
    let conditions = is_solid.then(|| CONDITION.to_string()).into_iter().chain(conditions);
    let mut own =
        Table::from_iter([("conditionNames".into(), conditions.collect::<Vec<_>>().into())]);
    if let Some(fields) = &resolve.main_fields {
        own.insert("mainFields".into(), fields.clone().into());
    }
    if let Some(extensions) = &resolve.extensions {
        own.insert("extensions".into(), extensions.clone().into());
    }
    if resolve.preserve_symlinks {
        own.insert("symlinks".into(), false.into());
    }
    merge(&mut options, Table::from_iter([("resolve".into(), own.into())]));

    let target = match (&build.target, side) {
        // The browser of the dev server is a current one.
        _ if command == Command::Dev => None,
        (None, Side::Server) => None,
        (target, _) => Some(target.clone().unwrap_or_default().names()),
    };
    let mut transform = Table::new();
    if let Some(target) = target {
        transform.insert("target".into(), target.join(",").into());
    }
    // The compiler of Solid leaves no JSX.
    if !is_solid {
        let mut jsx = Table::new();
        // Without it, `jsx: "react-jsxdev"` in a tsconfig takes the JSX of development, which React
        // does not have in production.
        jsx.insert("runtime".into(), "automatic".into());
        if command == Command::Dev {
            jsx.insert("development".into(), true.into());
        }
        transform.insert("jsx".into(), jsx.into());
    }
    merge(&mut options, Table::from_iter([("transform".into(), transform.into())]));
    options
}

fn sourcemap(build: &Build) -> Option<SourceMapType> {
    match build.sourcemap? {
        Sourcemap::On(is_on) => is_on.then_some(SourceMapType::File),
        Sourcemap::Kind(SourcemapKind::Inline) => Some(SourceMapType::Inline),
        Sourcemap::Kind(SourcemapKind::Hidden) => Some(SourceMapType::Hidden),
    }
}

impl Project {
    pub fn options(&self, target: Target<'_>) -> Result<BundlerOptions> {
        let Target { side, environment, input, out_dir } = target;
        let config = self.config.environment(environment);
        let mut options = defaults(side, self.command, config, self.config.plugins.solid.is_some());
        if let Some(file) = &self.config.tsconfig {
            options.insert("tsconfig".into(), file.display().to_string().into());
        }
        let own = if side == Side::Worker {
            if self.config.worker.format == WorkerFormat::Iife {
                options.insert("format".into(), "iife".into());
                options.insert("codeSplitting".into(), false.into());
            }
            &self.config.worker.rolldown_options
        } else {
            &config.build.rolldown_options
        };
        let mut own = flatten(own)?;
        if self.command == Command::Dev {
            retain_for_dev(&mut own);
        }
        // The comments that say why a chunk exists are legal ones.
        let is_full = |own: &Table| {
            let info = own.get("experimental").and_then(|own| own.get("attachDebugInfo"));
            info.and_then(Value::as_str) == Some("full")
        };
        if is_full(&own) {
            options.insert("legalComments".into(), "inline".into());
            options.insert("comments".into(), true.into());
        }
        merge(&mut options, own);
        let mut own = parse(options).with_context(|| format!("[environments.{environment}]"))?;
        let experimental = own.experimental.get_or_insert_default();
        if side == Side::Client {
            if let Some(map) = &mut experimental.chunk_import_map {
                let has_server = self.config.plugins.has_server();
                ensure!(
                    !has_server,
                    "`chunkImportMap`: only an app with an index.html can have it"
                );
                let Base::Url(base) = &self.files.base else {
                    bail!("`chunkImportMap`: `base` has to be a path or a URL");
                };
                map.base_url = Some(base.clone());
            }
        } else {
            // A Worker and a script have no page for the map.
            experimental.chunk_import_map = None;
        }
        let has_import_map = experimental.chunk_import_map.is_some();
        let mut sourcemap = own.sourcemap.or(sourcemap(&config.build));
        if self.command == Command::Dev {
            sourcemap = Some(SourceMapType::File);
        }
        let single_page = self.single_page.as_deref().filter(|_| side == Side::Client);
        if let Some(page) = single_page {
            ensure!(
                !matches!(sourcemap, Some(SourceMapType::File)),
                "`sourcemap`: with \"singlefile\" it is \"inline\" or \"hidden\""
            );
            ensure!(!has_import_map, "`chunkImportMap`: with \"singlefile\" there are no chunks");
            // The code finds the other files from where the page is.
            own.entry_filenames = Some(format!("{page}.js").into());
        }
        // The other formats are for one script.
        let is_module = matches!(own.format, None | Some(OutputFormat::Esm));
        let is_one_file = own.code_splitting.is_none() && (side == Side::Script || !is_module);
        if single_page.is_some() || is_one_file {
            own.code_splitting = Some(CodeSplittingMode::Bool(false));
        }
        Ok(BundlerOptions {
            input: Some(input),
            cwd: Some(self.root.clone()),
            dir: Some(out_dir.display().to_string()),
            // The script of an environment goes next to the pages.
            clean_dir: Some(side != Side::Script && self.empties_out_dir),
            sourcemap,
            define: Some(self.env.defines(side, &config.define.0)?),
            ..own
        })
    }

    /// The input of a worker is a part of the client.
    pub fn worker<'a>(&'a self, file: &str) -> Target<'a> {
        let name = std::path::Path::new(file).file_stem();
        let input = rolldown::InputItem {
            name: name.map(|name| name.to_string_lossy().into_owned()),
            import: file.to_string(),
        };
        Target {
            side: Side::Worker,
            environment: CLIENT,
            input: vec![input],
            out_dir: &self.out_dir,
        }
    }
}
