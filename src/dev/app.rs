//! The app on the dev server: what answers each request.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::to_bytes,
    extract::{FromRequestParts, Request, State, WebSocketUpgrade},
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
};
use rolldown_plugin::Plugin;
use serde_json::json;

use super::{
    client,
    engine::Engine,
    options,
    payloads::{Maps, Questions},
    refresh::{FIRST, RefreshPlugin},
    routes::update_tree,
    styles::{self, StylesPlugin},
    watch::Watcher,
};
use crate::{
    build::Project,
    config::{self, Hmr, Server},
    html,
    page::{Page, PagesPlugin},
    routes::{self, RoutesPlugin},
    spa, static_copy, stylex,
    target::{Command, Side, Target},
    web::{self, Hosts, files, terminal},
};

/// The paths that the client asks, which the runtime of Rolldown and the client know.
const PATCH: &str = "/__rolldown_hmr_patch.js";
const QUESTION: &str = "/__rolldown_hmr_have";
const QUESTION_TYPE: &str = "application/x-rolldown-hmr-have";
const MAP: &str = "/__rolldown_payload_map_";
const MAX_QUESTION: usize = 1024 * 1024;
const NO_STORE: HeaderValue = HeaderValue::from_static("no-store");
/// A page for the time until the app is built.
const WAITING: &str = include_str!("../../assets/dev/waiting.html");

pub struct App {
    project: Arc<Project>,
    /// The path of the app on the server.
    base: String,
    pages: Arc<Vec<Page>>,
    /// The files of the plugin `static-copy`, by path.
    copied: HashMap<String, PathBuf>,
    pub engine: Arc<Engine>,
    hosts: Hosts,
    client: String,
    /// Opens the WebSocket. The other pages of the browser cannot read it.
    token: String,
    questions: Mutex<Questions>,
    maps: Mutex<Maps>,
    /// What the stylesheet of StyleX has.
    stylex: Option<Arc<stylex::Rules>>,
}

fn javascript(code: String, cache: HeaderValue) -> Response {
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("text/javascript")),
            (header::CACHE_CONTROL, cache),
        ],
        code,
    )
        .into_response()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    pub fn start(
        project: Arc<Project>,
        server: &Server,
        port: u16,
        token: &str,
    ) -> Result<Arc<Self>> {
        let root = &project.root;
        ensure!(
            !project.config.plugins.has_server(),
            "an app that renders on a server has no dev server: unvite runs no JavaScript. Use \
             `unvite build` and `wrangler dev`"
        );
        let pages = Arc::new(spa::pages(&project)?);
        ensure!(!pages.is_empty(), "the app has no page: add an index.html, or use `unvite build`");
        let input = pages.iter().map(Page::input).collect();
        let base = project.config.base.path();
        let copied = static_copy::files(root, &project.config.plugins.static_copy)?;
        let mut plugins = Vec::new();
        if project.config.plugins.tanstack_router {
            update_tree(root)?;
            plugins.push(RoutesPlugin::new_shared(RoutesPlugin::dev(root)?));
        }
        let is_react = project.config.plugins.solid.is_none();
        let first = if is_react { FIRST } else { "" };
        let last = if project.config.plugins.stylex { styles::STYLEX } else { "" };
        plugins.push(PagesPlugin::new_shared(PagesPlugin::new(
            Arc::clone(&pages),
            None,
            false,
            first,
            last,
        )));
        if is_react {
            // It reads the code that the plugins before it wrote.
            plugins.push(RefreshPlugin::new_shared(RefreshPlugin));
        }
        let compiler = Arc::clone(&project.compiler);
        plugins
            .push(StylesPlugin::new_shared(StylesPlugin { compiler, client: client::url(&base) }));
        let target = Target {
            side: Side::Client,
            environment: config::CLIENT,
            input,
            out_dir: &project.out_dir,
        };
        let mut rules = None;
        if project.config.plugins.stylex {
            let (plugin, found) = stylex::plugin(root, Command::Dev);
            plugins.insert(0, plugin);
            rules = Some(found);
        }
        let mut bundler = project.bundler(target, plugins)?;
        options::apply(&mut bundler.options);
        let has_updates = !matches!(server.hmr, Some(Hmr::On(false)));
        let engine = Engine::start(bundler, root, has_updates, rules.clone())?;
        Ok(Arc::new(Self {
            engine,
            pages,
            hosts: Hosts::new(server, "server"),
            client: client::code(server, port, &base, token),
            base,
            copied: copied.into_iter().map(|(file, name)| (name, file)).collect(),
            token: token.to_string(),
            questions: Mutex::default(),
            maps: Mutex::default(),
            stylex: rules,
            project,
        }))
    }

    pub fn router(self: &Arc<Self>, server: &Server) -> Result<Router> {
        let app = Router::new().fallback(answer).with_state(Arc::clone(self));
        let app = web::guard(app, server, "server", self.base.clone())?;
        Ok(app.layer(middleware::from_fn_with_state(Arc::clone(self), connect)))
    }

    /// Watches the files that are not modules: `settings` and what the pages are made of.
    pub fn watcher(&self, settings: Vec<PathBuf>) -> Result<Watcher> {
        let Project { root, config, .. } = &*self.project;
        let pages = self.pages.iter().map(|page| root.join(&page.name));
        let pages = pages.chain(config.html.head.iter().map(|file| root.join(file))).collect();
        let routes = config.plugins.tanstack_router.then(|| routes::folder(root)).transpose()?;
        Watcher::new(settings, pages, routes)
    }

    /// Whether the pages still have the entries that the engine builds.
    pub fn has_same_entries(&self) -> bool {
        spa::pages(&self.project).is_ok_and(|now| {
            now.iter().zip(self.pages.iter()).all(|(now, old)| now.loads_same(old))
        })
    }

    /// The URL of a file that a page names.
    fn url_of(&self, file: &Path) -> String {
        match file.strip_prefix(&self.project.root) {
            Ok(file) => format!("{}{}", self.base, file.display()),
            Err(_) => format!("{}@fs{}", self.base, file.display()),
        }
    }

    /// The file of the app at a path, if a page names it.
    fn named_file(&self, path: &str) -> Option<PathBuf> {
        let file = match path.strip_prefix("@fs") {
            Some(file) => PathBuf::from(file),
            None => self.project.root.join(path),
        };
        // The page is read again: it can have changed.
        let is_named = |page: &Page| page.files.iter().any(|named| named.path == file);
        (file.is_file() && spa::pages(&self.project).ok()?.iter().any(is_named)).then_some(file)
    }

    async fn page(&self, name: &str) -> Result<String> {
        let root = &self.project.root;
        if !self.engine.prepare().await {
            return Ok(WAITING.replace("__CLIENT__", &client::url(&self.base)));
        }
        let pages = spa::pages(&self.project)?;
        let page = pages.into_iter().find(|page| page.name == name);
        let mut page = page.with_context(|| format!("there is no page {name}"))?;
        page.with_files(|file| self.url_of(file));
        let generation = self.engine.output_generation().map(|generation| {
            format!("\n    <meta name=\"vite-bundled-dev-generation\" content=\"{generation}\">")
        });
        let first = format!(
            "{}\n    <script type=\"module\" src=\"{}\"></script>",
            generation.unwrap_or_default(),
            client::url(&self.base)
        );
        let own = self.project.config.html.head.as_ref();
        let own = own.map(|file| html::read(root, file)).transpose()?.unwrap_or_default();
        let styles = match &self.stylex {
            Some(rules) => {
                format!("<style data-stylex>{}</style>\n    ", rules.css()?.replace("</", "<\\/"))
            }
            None => String::new(),
        };
        let last = format!(
            "{styles}<script type=\"module\" src=\"{}assets/{}.js\"></script>\n{own}",
            self.base, page.chunk
        );
        let mut html = page.with_head(&first, &last);
        for plugin in &self.project.lua {
            html = plugin.html(html, name)?;
        }
        Ok(html)
    }

    async fn patch(&self, query: &str) -> Response {
        let reload = |reason: &str| {
            let reason = json!(reason);
            javascript(
                format!("__rolldown_runtime__.reloadNeeded({reason});\nexport {{}}"),
                NO_STORE,
            )
        };
        let question = lock(&self.questions).resolve(query);
        let Some(question) = question else {
            return reload("the server does not know the token");
        };
        match self.engine.patch(&question).await {
            Ok(Some(patch)) => {
                // With a module in it, a page of another origin cannot read the code by a script.
                let mut code = format!("{}\n; export {{}}", patch.code);
                if let Some(map) = patch.sourcemap {
                    let id = lock(&self.maps).add(map);
                    code.push_str(&format!(
                        "\n//# sourceMappingURL={}{}{id}.map",
                        self.base,
                        &MAP[1..]
                    ));
                }
                javascript(code, NO_STORE)
            }
            // The import alone fails, and can try again.
            Ok(None) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            Err(reason) => reload(&reason),
        }
    }

    async fn question(&self, request: Request) -> Response {
        let kind = request.headers().get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok());
        // A page of another origin cannot send this type without asking first.
        if kind.and_then(|kind| kind.split(';').next()).map(str::trim) != Some(QUESTION_TYPE) {
            return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
        }
        let Ok(body) = to_bytes(request.into_body(), MAX_QUESTION).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let Ok(question) = String::from_utf8(body.into()) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        match lock(&self.questions).add(question) {
            Some(token) => ([(header::CACHE_CONTROL, NO_STORE)], token).into_response(),
            None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    }

    /// A file of the server or of the app.
    async fn file(&self, parts: &Parts) -> Option<Response> {
        match parts.uri.path() {
            client::CLIENT => return Some(javascript(self.client.clone(), files::NO_CACHE)),
            client::RUNTIME => {
                return Some(javascript(client::RUNTIME_CODE.into(), files::NO_CACHE));
            }
            path => {
                if let Some(id) = path.strip_prefix(MAP).and_then(|id| id.strip_suffix(".map")) {
                    let map = lock(&self.maps).get(id.parse().ok()?)?;
                    let kind = HeaderValue::from_static("application/json");
                    return Some(([(header::CONTENT_TYPE, kind)], map).into_response());
                }
            }
        }
        if let Some(folder) = &self.project.files.public
            && let Some(file) = files::in_folder(folder, parts).await
        {
            return Some(file);
        }
        let path = files::path_of(parts)?;
        if let Some(output) = self.engine.file(&path) {
            return Some(files::from_memory(&path, output.content_as_bytes(), &parts.headers));
        }
        let file = self.copied.get(&path).cloned().or_else(|| self.named_file(&path))?;
        files::at_path(&file, &parts.headers).await
    }
}

async fn answer(State(app): State<Arc<App>>, request: Request) -> Response {
    if request.uri().path() == PATCH {
        return app.patch(request.uri().query().unwrap_or_default()).await;
    }
    if request.uri().path() == QUESTION && request.method() == Method::POST {
        return app.question(request).await;
    }
    let (parts, _) = request.into_parts();
    if let Some(file) = app.file(&parts).await {
        return file;
    }
    let has = |name: &str| app.pages.iter().any(|page| page.name == name);
    let page = files::page_for(&parts, app.project.config.app_type, has);
    let Some(page) = page else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match app.page(&page).await {
        Ok(html) => ([(header::CACHE_CONTROL, files::NO_CACHE)], Html(html)).into_response(),
        Err(e) => {
            terminal::error(&format!("{e:#}"));
            (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response()
        }
    }
}

/// Opens the WebSocket of a page, before the proxy sees it.
async fn connect(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let protocol = web::protocol(request.headers()).map(str::to_string);
    let (mut parts, body) = request.into_parts();
    match protocol.as_deref() {
        // A page asks whether the server is back. It cannot know the new token.
        Some("vite-ping") => match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(socket) => socket.protocols(["vite-ping"]).on_upgrade(async |mut socket| {
                let _ = socket.send(axum::extract::ws::Message::Close(None)).await;
            }),
            Err(e) => e.into_response(),
        },
        Some(web::UPDATES) => {
            let has_token = parts.uri.query().is_some_and(|query| {
                query.split('&').any(|part| part.strip_prefix("token=") == Some(app.token.as_str()))
            });
            // A program that is not a browser sends no origin.
            let is_page = parts.headers.contains_key(header::ORIGIN);
            if app.hosts.refused(&parts.headers).is_some() || (is_page && !has_token) {
                return StatusCode::BAD_REQUEST.into_response();
            }
            match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
                Ok(socket) => {
                    let engine = Arc::clone(&app.engine);
                    socket.protocols([web::UPDATES]).on_upgrade(|socket| engine.connect(socket))
                }
                Err(e) => e.into_response(),
            }
        }
        _ => next.run(Request::from_parts(parts, body)).await,
    }
}
