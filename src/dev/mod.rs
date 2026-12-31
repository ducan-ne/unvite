//! `unvite`: the dev server. It works as Vite's `experimental.bundledDev`: Rolldown bundles the
//! app in memory, and the page gets the modules that a change touches.

mod app;
mod client;
mod engine;
mod options;
mod payloads;
mod refresh;
mod routes;
mod styles;
mod watch;

use std::{
    path::PathBuf,
    process,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use anyhow::{Context, Result};
use app::App;
use axum::{Router, extract::Request};
use owo_colors::OwoColorize;
use toml::Table;
use tower::ServiceExt;
use watch::{Change, Watcher};

use crate::{
    AppArgs, ServerArgs,
    build::Project,
    config::{self, Open, Server},
    env,
    target::Command,
    web::{self, Address, Listening, terminal},
};

const PORT: u16 = 5173;
const KEYS: &[(&str, &str)] = &[
    ("r", "restart the server"),
    ("u", "show server url"),
    ("o", "open in browser"),
    ("c", "clear console"),
    ("q", "quit"),
];

fn random_token() -> String {
    let mut bytes = [0; 18];
    getrandom::fill(&mut bytes).expect("the system has random numbers");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The server between two restarts.
struct DevServer {
    args: AppArgs,
    flags: ServerArgs,
    token: String,
    server: Server,
    app: Arc<App>,
    /// What answers now. A restart changes it, and the port stays open.
    router: Arc<Mutex<Router>>,
    listening: Listening,
    watcher: Watcher,
}

/// The files that the server reads once, when it starts.
fn settings(project: &Project) -> Vec<PathBuf> {
    let own = [config::FILE.to_string(), "tsr.config.json".into()];
    let lua = project.config.plugins.lua.iter().map(|file| file.path.clone());
    let own = own.into_iter().chain(lua).map(|file| project.root.join(file));
    let env = project
        .env
        .folder
        .iter()
        .flat_map(|folder| env::files(&project.mode).map(|file| folder.join(file)));
    own.chain(env).collect()
}

fn load(args: &AppArgs, flags: &ServerArgs) -> Result<(Arc<Project>, Server)> {
    let project = Project::load(args, Command::Dev, Table::new())?;
    let mut server = project.config.server.clone();
    flags.apply(&mut server);
    if project.config.plugins.basic_ssl && server.https.is_none() {
        server.https = Some(web::own_certificate(&project.root)?);
    }
    let others: Vec<_> = project.config.scripts().map(|script| script.name).collect();
    if !others.is_empty() {
        let others = others.join(", ");
        terminal::warn(&format!("the dev server has the pages only. `unvite build` has: {others}"));
    }
    Ok((project, server))
}

fn serve(listening: &mut Listening, router: &Arc<Mutex<Router>>) {
    let router = Arc::clone(router);
    listening.serve(&Router::new().fallback(move |request: Request| {
        let app = router.lock().unwrap_or_else(PoisonError::into_inner).clone();
        app.oneshot(request)
    }));
}

impl DevServer {
    async fn start(args: AppArgs, flags: ServerArgs) -> Result<Self> {
        let (project, server) = load(&args, &flags)?;
        let settings = settings(&project);
        let base = project.config.base.path();
        let mut listening = Listening::start(Address::new(&server, PORT), base).await?;
        let token = random_token();
        let app = App::start(project, &server, listening.port, &token)?;
        let router = Arc::new(Mutex::new(app.router(&server)?));
        serve(&mut listening, &router);
        let watcher = app.watcher(settings)?;
        Ok(Self { args, flags, token, server, app, router, listening, watcher })
    }

    /// Reads the settings again. If they are not valid, the server stays as it is.
    async fn restart(&mut self) {
        match self.replace().await {
            Ok(()) => terminal::info("server restarted."),
            Err(e) => terminal::error(&format!("{} {e:#}", "cannot restart:".red())),
        }
    }

    async fn replace(&mut self) -> Result<()> {
        let (project, server) = load(&self.args, &self.flags)?;
        let settings = settings(&project);
        let (address, base) = (Address::new(&server, PORT), project.config.base.path());
        let has_new_url =
            self.listening.address.as_ref() != Some(&address) || self.listening.base != base;
        if self.listening.address.as_ref() == Some(&address) {
            self.listening.base = base;
        } else {
            // The new address can have the same port.
            self.listening.stop().await;
            self.listening = Listening::start(address, base).await?;
            serve(&mut self.listening, &self.router);
        }
        let app = App::start(project, &server, self.listening.port, &self.token)?;
        let router = app.router(&server)?;
        *self.router.lock().unwrap_or_else(PoisonError::into_inner) = router;
        self.watcher = app.watcher(settings)?;
        let old = std::mem::replace(&mut self.app, app);
        old.engine.close().await;
        self.server = server;
        if has_new_url {
            println!();
            terminal::urls(&self.listening, &self.server);
        }
        Ok(())
    }

    async fn changed(&mut self, change: Change) {
        let root = self.args.root.canonicalize().unwrap_or_default();
        let (files, is_setting) = match change {
            Change::Settings(files) => (files, true),
            Change::Pages(files) => (files, false),
            Change::Routes => {
                if let Err(e) = routes::update_tree(&root) {
                    terminal::error(&format!("{e:#}"));
                }
                return;
            }
        };
        let names: Vec<_> = files
            .iter()
            .map(|file| file.strip_prefix(&root).unwrap_or(file).display().to_string())
            .collect();
        let names = names.join(", ");
        if is_setting || !self.app.has_same_entries() {
            terminal::info(&format!("{names} changed, restarting server...").green().to_string());
            self.restart().await;
        } else {
            terminal::info(&format!("{} {}", "page reload".green(), names.dimmed()));
            self.app.engine.reload_all();
        }
    }
}

pub async fn run(args: AppArgs, flags: ServerArgs, start: Instant) -> Result<()> {
    let mut server = DevServer::start(args, flags).await.context("the dev server cannot start")?;
    terminal::ready(start);
    terminal::urls(&server.listening, &server.server);
    if !matches!(server.server.open, None | Some(Open::Page(false))) {
        terminal::open(&server.listening, &server.server);
    }
    let mut keys = terminal::Keys::new(KEYS);
    loop {
        tokio::select! {
            change = server.watcher.next() => server.changed(change).await,
            key = keys.next() => match key.as_str() {
                "r" => server.restart().await,
                "u" => {
                    println!();
                    terminal::urls(&server.listening, &server.server);
                }
                "o" => terminal::open(&server.listening, &server.server),
                "c" => terminal::clear(),
                // The thread that reads the keys would keep the program alive.
                _ => process::exit(0),
            }
        }
    }
}
