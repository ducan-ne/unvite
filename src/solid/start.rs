//! An app with Solid that renders on a Worker, with the files of `start` and `ssr` of
//! `@solidjs/vite-plugin`. The client is built first, because the server names its files.

use std::{
    borrow::Cow,
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};
use serde_json::{Value, json};

use crate::{
    build::{Build, Project},
    config::{CLIENT, SSR},
    manifest,
    plugins::SolidStart,
    prerender,
    server::{self, entry},
    spa::copy_static,
    target::Side,
};

/// The modules of this plugin start with it.
const PREFIX: &str = "unvite:solid/";
const HANDLER: &str = "unvite:solid/handler";
const ENTRIES: &[&str] = &["tsx", "jsx", "ts", "js", "mjs"];

/// Where a module of the plugin is from.
#[derive(Debug)]
enum Source {
    /// A file of the app.
    File(PathBuf),
    Code(Cow<'static, str>),
}

/// The files of the app that the entries need.
struct Files {
    /// None if the app has entries of its own.
    app: Option<PathBuf>,
    document: Option<PathBuf>,
    /// The entries of the server and of the client.
    entries: Option<[PathBuf; 2]>,
}

fn find(root: &Path, name: &str, extensions: &[&str]) -> Option<PathBuf> {
    let files = extensions.iter().map(|extension| root.join(format!("src/{name}.{extension}")));
    files.into_iter().find(|file| file.is_file())
}

impl Files {
    fn find(root: &Path, options: &SolidStart) -> Result<Self> {
        let entries = match ["entry-server", "entry-client"].map(|name| find(root, name, ENTRIES)) {
            [Some(server), Some(client)] => Some([server, client]),
            [None, None] => None,
            _ => bail!("src/entry-server and src/entry-client go together: add the other one"),
        };
        if entries.is_some() {
            for (name, option) in [
                ("app", &options.app),
                ("document", &options.document),
                ("clientSetup", &options.client_setup),
                ("serverRenderSetup", &options.server_render_setup),
            ] {
                ensure!(option.is_none(), "`start.{name}`: the app has entries of its own");
            }
            return Ok(Self { app: None, document: None, entries });
        }
        let app = options
            .app
            .clone()
            .or_else(|| find(root, "App", &["tsx", "jsx", "ts", "js"]))
            .or_else(|| find(root, "app", &["tsx", "jsx", "ts", "js"]))
            .context("the app has no src/App.tsx")?;
        let document = options.document.clone().or_else(|| find(root, "Document", &["tsx", "jsx"]));
        Ok(Self { app: Some(app), document, entries })
    }
}

/// The modules that both the app and the code of unvite need, by the name after [`PREFIX`].
#[derive(Debug)]
struct StartPlugin {
    root: PathBuf,
    modules: Vec<(&'static str, Source)>,
}

impl StartPlugin {
    fn new(root: &Path, options: &SolidStart, files: &Files) -> Self {
        let or = |file: &Option<PathBuf>, code: &'static str| {
            file.clone().map_or(Source::Code(code.into()), Source::File)
        };
        let boundary = if options.production_error_boundary {
            include_str!("../../assets/solid/error-boundary.tsx")
        } else {
            "export default (props) => props.children;"
        };
        let mut modules = vec![
            ("root.tsx", Source::Code(include_str!("../../assets/solid/root.tsx").into())),
            ("error-boundary.tsx", Source::Code(boundary.into())),
            ("document.tsx", or(&files.document, include_str!("../../assets/solid/document.tsx"))),
            ("client-setup.js", or(&options.client_setup, "")),
        ];
        modules.extend(files.app.clone().map(|app| ("app.js", Source::File(app))));
        Self { root: root.to_path_buf(), modules }
    }

    fn client(mut self) -> Self {
        let code = include_str!("../../assets/solid/entry-client.tsx");
        self.modules.push(("entry-client.tsx", Source::Code(code.into())));
        self
    }

    fn server(
        mut self,
        options: &SolidStart,
        files: &Files,
        manifest: String,
        functions: &BTreeSet<PathBuf>,
    ) -> Self {
        let or = |file: &Option<PathBuf>, code: &'static str| {
            file.clone().map_or(Source::Code(code.into()), Source::File)
        };
        let client_source = files.entries.as_ref().map(|[_, client]| self.path(client));
        let handler = include_str!("../../assets/solid/handler.js")
            .replace("__CLIENT_SOURCE__", &json!(client_source).to_string())
            .replace("__RENDER_MODE__", &json!(options.render_mode).to_string())
            .replace("__PRERENDERER__", &json!(prerender::USER_AGENT).to_string());
        let calls = if functions.is_empty() {
            "export default () => {};".to_string()
        } else {
            include_str!("../../assets/solid/server-functions.js")
                .replace("__SECRET__", &json!(secret()).to_string())
        };
        let functions: String =
            functions.iter().map(|file| format!("import {};\n", json!(file))).collect();
        self.modules.extend([
            (
                "entry-server.tsx",
                or(
                    &files.entries.as_ref().map(|[server, _]| server.clone()),
                    include_str!("../../assets/solid/entry-server.tsx"),
                ),
            ),
            ("handler.js", Source::Code(handler.into())),
            ("manifest.js", Source::Code(manifest.into())),
            ("middleware.js", or(&options.middleware, "export default [];")),
            (
                "server-render-setup.js",
                or(&options.server_render_setup, "export default () => {};"),
            ),
            ("server-functions.js", Source::Code(calls.into())),
            ("server-function-modules.js", Source::Code(functions.into())),
        ]);
        self
    }

    /// The path that a page has for a file: `/src/entry-client.tsx`.
    fn path(&self, file: &Path) -> String {
        format!("/{}", manifest::relative(&self.root, &file.display().to_string()))
    }

    /// The id of a module. It is a path in the root, where its imports find the packages.
    fn id(&self, file: &str) -> PathBuf {
        self.root.join(format!("{PREFIX}{file}"))
    }
}

impl Plugin for StartPlugin {
    fn name(&self) -> Cow<'static, str> {
        "solid-start".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let Some(name) = args.specifier.strip_prefix(PREFIX) else { return Ok(None) };
        let found = self
            .modules
            .iter()
            .find(|(file, _)| file.rsplit_once('.').is_some_and(|(stem, _)| stem == name));
        Ok(found.map(|(file, source)| {
            let id = match source {
                Source::File(path) => path.clone(),
                Source::Code(_) => self.id(file),
            };
            HookResolveIdOutput::from_id(id.display().to_string())
        }))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        Ok(self.modules.iter().find_map(|(file, source)| match source {
            Source::Code(code) if self.id(file) == Path::new(args.id) => {
                Some(HookLoadOutput { code: code.as_ref().into(), ..Default::default() })
            }
            _ => None,
        }))
    }
}

/// A new key for each build.
fn secret() -> String {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system has random numbers");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The manifest that Solid finds the files of a component in: that of Vite, and which entry starts
/// the page.
fn manifest_module(client: &Build, root: &Path, entry: &str) -> Result<String> {
    let mut manifest: Value = serde_json::from_str(&manifest::render(client, root)?)?;
    let chunks = manifest.as_object_mut().context("the manifest is not an object")?;
    ensure!(chunks.contains_key(entry), "the client has no chunk of {entry}");
    for (key, chunk) in chunks.iter_mut() {
        // Those of the lazy components are entries for Rolldown.
        chunk["isEntry"] = (key == entry).into();
    }
    chunks.insert("_base".into(), "/".into());
    chunks.insert("_entry".into(), entry.into());
    Ok(format!("export default {manifest};"))
}

/// Builds the app and returns its files.
pub async fn build(project: &Arc<Project>, options: &SolidStart) -> Result<Vec<String>> {
    let Project { root, out_dir, .. } = &**project;
    for plugin in &project.lua {
        plugin.refuse("html", "the app has no index.html")?;
    }
    let files = Files::find(root, options)?;
    let (client_dir, server_dir) = (out_dir.join("client"), out_dir.join("server"));

    let plugin = StartPlugin::new(root, options, &files).client();
    let (import, file) = match &files.entries {
        Some([_, client]) => (client.clone(), client.clone()),
        None => (format!("{PREFIX}entry-client").into(), plugin.id("entry-client.tsx")),
    };
    let key = manifest::relative(root, &file.display().to_string());
    let target = entry(Side::Client, CLIENT, &import, &client_dir);
    let client =
        project.build(target, vec![StartPlugin::new_shared(plugin)]).await.context("the client")?;
    let mut client_files: Vec<_> = client.files().map(String::from).collect();
    client_files.extend(copy_static(project, &client_dir)?);

    let manifest = manifest_module(&client, root, &key)?;
    // Its files are on the disk, and the server needs the memory.
    drop(client);
    let functions = project.server_modules.lock().map_err(|_| anyhow!("poisoned"))?.clone();
    let plugin =
        StartPlugin::new(root, options, &files).server(options, &files, manifest, &functions);
    let target = entry(Side::Server, SSR, Path::new(HANDLER), &server_dir);
    let server =
        project.build(target, vec![StartPlugin::new_shared(plugin)]).await.context("the server")?;
    server::finish(project, client_files, &server).await
}
