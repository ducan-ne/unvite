//! TanStack Start: the app renders on a Worker, and the browser takes over. The client is built
//! first, because the server names its files.
//!
//! The parts are those of `@tanstack/start-plugin-core`; the compiler and the route tree are oj's
//! ports of them.

mod compiler;
mod factories;
mod manifest;
mod protection;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use compiler::StartPlugin;
use fast_glob::glob_match;
use protection::ProtectionPlugin;
use rolldown::InputItem;
use rolldown_plugin::Plugin;

use crate::{
    build::{Project, files_in},
    config::{CLIENT, InputFile, SSR, is_pattern},
    routes::{RouteTree, RoutesPlugin},
    server::{self, entry},
    spa::copy_static,
    target::{Side, Target},
};

const PACKAGE: &str = "node_modules/@tanstack/react-start";
const DEFAULT_ENTRIES: &str = "dist/plugin/default-entry";
const SCRIPTS: [&str; 6] = ["ts", "tsx", "mts", "js", "jsx", "mjs"];

/// The files of the app that Start's packages import.
#[derive(Debug)]
struct Entries {
    router: PathBuf,
    start: PathBuf,
    client: PathBuf,
    server: PathBuf,
    /// Whether the app has a `start` file.
    has_start: bool,
    /// The scripts that the server puts in its pages.
    scripts: Vec<PathBuf>,
}

impl Entries {
    fn find(root: &Path, scripts: &[InputFile]) -> Result<Self> {
        let own = |name: &str| {
            SCRIPTS
                .iter()
                .map(|extension| root.join("src").join(format!("{name}.{extension}")))
                .find(|file| file.is_file())
        };
        let package = root
            .ancestors()
            .find_map(|folder| folder.join(PACKAGE).canonicalize().ok())
            .context("the app does not have @tanstack/react-start")?;
        let or_default =
            |name: &str, file: &str| own(name).unwrap_or(package.join(DEFAULT_ENTRIES).join(file));
        Ok(Self {
            router: own("router").context("the app has no src/router.tsx, with getRouter")?,
            start: or_default("start", "start.ts"),
            client: or_default("client", "client.tsx"),
            server: or_default("server", "server.ts"),
            has_start: own("start").is_some(),
            scripts: scripts_of(scripts).context("[environments.client] input")?,
        })
    }

    /// The types of the router for the packages of Start.
    fn types(&self) -> String {
        let import = |name: &str, file: &Path| {
            let file = file.file_name().unwrap_or_default().display();
            format!("import type {{ {name} }} from './{file}'")
        };
        let router = import("getRouter", &self.router);
        let (start, config) = if self.has_start {
            (
                import("startInstance", &self.start),
                "    config: Awaited<ReturnType<typeof startInstance.getOptions>>\n",
            )
        } else {
            ("import type { createStart } from '@tanstack/react-start'".into(), "")
        };
        format!(
            "{router}\n{start}\ndeclare module '@tanstack/react-start' {{\n  interface Register {{\n    \
             ssr: true\n    router: Awaited<ReturnType<typeof getRouter>>\n{config}  }}\n}}"
        )
    }
}

/// The files of a list of paths and patterns.
fn scripts_of(input: &[InputFile]) -> Result<Vec<PathBuf>> {
    let mut scripts = BTreeSet::new();
    for InputFile { path, .. } in input {
        let pattern = path.display().to_string();
        let fixed: PathBuf = path
            .components()
            .take_while(|part| !is_pattern(&part.as_os_str().to_string_lossy()))
            .collect();
        let found = match fixed == *path {
            true if path.is_file() => BTreeSet::from([fixed]),
            true => BTreeSet::new(),
            false => files_in(&fixed)?
                .into_iter()
                .filter(|file| glob_match(&pattern, file.to_string_lossy().as_ref()))
                .collect(),
        };
        ensure!(!found.is_empty(), "there is no file {pattern}");
        scripts.extend(found);
    }
    Ok(scripts.into_iter().collect())
}

fn client_entry<'a>(entries: &Entries, out_dir: &'a Path) -> Target<'a> {
    let mut target = entry(Side::Client, CLIENT, &entries.client, out_dir);
    target.input.extend(entries.scripts.iter().map(|file| InputItem {
        name: file.file_stem().map(|name| name.to_string_lossy().into_owned()),
        import: file.display().to_string(),
    }));
    target
}

/// Builds the app and returns its files.
pub async fn build(project: &Arc<Project>) -> Result<Vec<String>> {
    let Project { root, out_dir, config, .. } = &**project;
    for plugin in &project.lua {
        plugin.refuse("html", "the app has no index.html")?;
    }
    let entries = Arc::new(Entries::find(root, &config.environment(CLIENT).input.0)?);
    let tree = RouteTree::generate(root, vec![entries.types()])?;
    let (client_dir, server_dir) = (out_dir.join("client"), out_dir.join("server"));

    let start = StartPlugin::client(root, &entries, &tree)?;
    let fns = start.fns();
    let plugins = vec![
        ProtectionPlugin::new_shared(ProtectionPlugin::new(root, Side::Client)),
        StartPlugin::new_shared(start),
        RoutesPlugin::new_shared(RoutesPlugin::new(Side::Client, &tree)?),
    ];
    let client =
        project.build(client_entry(&entries, &client_dir), plugins).await.context("the client")?;
    let mut client_files: Vec<_> = client.files().map(String::from).collect();
    client_files.extend(copy_static(project, &client_dir)?);

    let manifest = manifest::render(&client, &tree.output.manifest(), &entries.client)?;
    let scripts = manifest::scripts(&client, root, &entries.scripts)?;
    // Its files are on the disk, and the server needs the memory.
    drop(client);
    let fns = std::mem::take(&mut *fns.lock().map_err(|_| anyhow::anyhow!("poisoned"))?);
    let plugins = vec![
        ProtectionPlugin::new_shared(ProtectionPlugin::new(root, Side::Server)),
        StartPlugin::new_shared(StartPlugin::server(root, &entries, fns, manifest, scripts)),
        RoutesPlugin::new_shared(RoutesPlugin::new(Side::Server, &tree)?),
    ];
    let server = project
        .build(entry(Side::Server, SSR, &entries.server, &server_dir), plugins)
        .await
        .context("the server")?;

    server::finish(project, client_files, &server).await
}

/// The functions of the server that the client calls: the file and the export of each, by id.
type ServerFns = BTreeMap<String, ServerFn>;

#[derive(Debug)]
struct ServerFn {
    file: String,
    export: String,
}
