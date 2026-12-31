//! Rolldown's dev engine and the pages that are connected to it, as in Vite's `bundledDev.ts`: it
//! keeps the files in memory, tells the pages what changed and gives them the new code.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

use anyhow::{Result, anyhow};
use axum::extract::ws::{Message, WebSocket};
use owo_colors::OwoColorize;
use rolldown_common::{HmrPatch, HmrPullResponse, HmrUpdate, Output};
use rolldown_dev::{
    BundleOutput, BundlerConfig, DevEngine, DevOptions, DevWatchOptions, ErrorStage,
    HmrUpdatesHandled,
};
use rolldown_error::{BatchedBuildDiagnostic, BuildResult};
use serde_json::{Value, json};
use tokio::sync::mpsc::{self, UnboundedSender};

use crate::{build::report, stylex, web::terminal};

/// The most text that a line of the terminal has about files.
const MAX_NAMES: usize = 500;

/// A page that is connected.
struct Client {
    messages: UnboundedSender<Value>,
    /// Whether it shows that the app is not built yet.
    is_waiting: bool,
    /// Whether it asked for a reload that waits for the output.
    needs_reload: bool,
}

#[derive(Default)]
struct State {
    /// The files of the app by path. An incremental build gives only those that changed.
    files: HashMap<String, Output>,
    /// Counts the updates up to the output, and up to the last one that the pages know.
    output_generation: Option<u32>,
    update_generation: Option<u32>,
    /// What the pages show over the app.
    error: Option<Value>,
    last_build_failed: bool,
    starting: bool,
    /// Whether each page reloads after the next build that succeeds.
    needs_reload: bool,
    clients: HashMap<usize, Client>,
    next_client: usize,
}

pub struct Engine {
    dev: OnceLock<DevEngine>,
    state: Mutex<State>,
    root: PathBuf,
    /// Whether the pages get the changes.
    has_updates: bool,
    stylex: Option<Arc<stylex::Rules>>,
}

fn reload() -> Value {
    json!({ "type": "full-reload", "path": "*" })
}

fn describe(errors: &BatchedBuildDiagnostic) -> String {
    let errors = errors.iter().map(|error| error.to_diagnostic().convert_to_string(true));
    errors.collect::<Vec<_>>().join("\n")
}

/// What the overlay of the client shows.
fn overlay(errors: &BatchedBuildDiagnostic) -> Value {
    let all: Vec<_> = errors.iter().map(|error| error.to_diagnostic()).collect();
    let text: Vec<_> = all.iter().map(|error| error.convert_to_string(false)).collect();
    let location = all.iter().find_map(|error| Some((error, error.get_primary_location()?)));
    let (frame, location) = match location {
        Some((error, (file, line, column, _))) => (
            error.frame(line, column),
            Some(json!({ "file": file, "line": line, "column": column })),
        ),
        None => (None, None),
    };
    let first = errors.iter().next();
    json!({
        "message": text.join("\n"),
        "stack": "",
        "id": location.as_ref().map(|it| it["file"].clone())
            .or_else(|| first.and_then(|error| error.id()).map(Value::from)),
        "frame": frame,
        "plugin": first.and_then(|error| error.plugin()),
        "loc": location,
    })
}

impl State {
    fn send(&self, message: &Value) {
        for client in self.clients.values() {
            // It closes when the page is gone.
            let _ = client.messages.send(message.clone());
        }
    }

    /// Where a page is that has the output and all the updates.
    fn message(&self) -> Value {
        let output = self.output_generation;
        let mut message = json!({
            "type": "bundled-dev-state",
            "gen": self.update_generation.max(output).map_or(-1, i64::from),
        });
        if let Some(output) = output {
            message["outputGen"] = json!(output);
        }
        if let Some(error) = &self.error {
            message["err"] = error.clone();
        }
        message
    }

    fn store(&mut self, outputs: Vec<Output>) {
        for output in outputs {
            self.files.insert(output.filename().to_string(), output);
        }
    }

    fn fail(&mut self, errors: &BatchedBuildDiagnostic) {
        self.error = Some(overlay(errors));
        self.send(&self.message());
        terminal::error(&format!("{}\n{}", "✘ Build error:".red(), describe(errors)));
    }

    /// Reloads the pages that asked for it.
    fn reload_clients(&mut self) {
        if self.last_build_failed {
            return;
        }
        let mut has_any = false;
        for client in self.clients.values_mut().filter(|client| client.needs_reload) {
            client.needs_reload = false;
            has_any = true;
            let _ = client.messages.send(reload());
        }
        if has_any {
            terminal::info(&"page reload".green().to_string());
        }
    }
}

impl Engine {
    /// Starts the first build.
    pub fn start(
        config: BundlerConfig,
        root: &Path,
        has_updates: bool,
        stylex: Option<Arc<stylex::Rules>>,
    ) -> Result<Arc<Self>> {
        let engine = Arc::new(Self {
            dev: OnceLock::new(),
            state: Mutex::new(State { starting: true, ..State::default() }),
            root: root.to_path_buf(),
            has_updates,
            stylex,
        });
        let (outputs, updates, assets) =
            (Arc::downgrade(&engine), Arc::downgrade(&engine), Arc::downgrade(&engine));
        let options = DevOptions {
            on_output: Some(Arc::new(move |result| {
                if let Some(engine) = outputs.upgrade() {
                    engine.built(result);
                }
            })),
            on_hmr_updates: Some(Arc::new(move |result| -> HmrUpdatesHandled {
                if let Some(engine) = updates.upgrade() {
                    engine.changed(result);
                }
                Box::pin(std::future::ready(()))
            })),
            on_additional_assets: Some(Arc::new(move |output| {
                if let Some(engine) = assets.upgrade() {
                    engine.state().store(output.assets);
                }
            })),
            watch: Some(DevWatchOptions { skip_write: true, ..Default::default() }),
            ..Default::default()
        };
        let dev = DevEngine::new(config, options).map_err(|e| report(e.iter()))?;
        engine.dev.set(dev).map_err(|_| anyhow!("the engine started twice"))?;
        let running = Arc::clone(&engine);
        tokio::spawn(async move {
            // `on_output` has the errors of the build.
            let _ = running.dev().run().await;
            running.state().starting = false;
        });
        Ok(engine)
    }

    fn dev(&self) -> &DevEngine {
        self.dev.get().expect("`start` sets it")
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn file(&self, path: &str) -> Option<Output> {
        self.state().files.get(path).cloned()
    }

    pub fn output_generation(&self) -> Option<u32> {
        self.state().output_generation
    }

    pub fn reload_all(&self) {
        self.state().send(&reload());
    }

    /// Stops the engine and lets go of the pages. Each loads again when it finds the next server.
    pub async fn close(&self) {
        self.state().clients.clear();
        let _ = self.dev().close().await;
    }

    /// Sends the stylesheet of StyleX if it changed. It has to come before the code that needs it.
    fn send_styles(&self, state: &State) {
        match self.stylex.as_ref().filter(|_| self.has_updates).and_then(|own| own.changed_css()) {
            Some(Ok(css)) => {
                state.send(&json!({ "type": "custom", "event": "unvite:stylex", "data": css }));
            }
            Some(Err(e)) => terminal::error(&format!("{e:#}")),
            None => {}
        }
    }

    fn built(self: &Arc<Self>, result: BuildResult<BundleOutput>) {
        let mut state = self.state();
        state.last_build_failed = result.is_err();
        self.send_styles(&state);
        match result {
            Err(errors) => state.fail(&errors),
            Ok(output) => {
                state.error = None;
                state.output_generation = output.hmr_generation;
                state.store(output.assets);
                for client in state.clients.values_mut().filter(|client| client.is_waiting) {
                    client.is_waiting = false;
                    let mut reload = reload();
                    reload["ifFallback"] = json!(true);
                    let _ = client.messages.send(reload);
                }
                if std::mem::take(&mut state.needs_reload) {
                    state.clients.values_mut().for_each(|client| client.needs_reload = false);
                    state.send(&reload());
                    terminal::info(&"page reload".green().to_string());
                } else {
                    // A build that fixes an error can come without an update.
                    state.send(&state.message());
                    state.reload_clients();
                }
            }
        }
    }

    fn changed(self: &Arc<Self>, result: BuildResult<(HmrUpdate, Vec<String>)>) {
        let mut state = self.state();
        state.starting = false;
        let (update, files) = match result {
            Ok(result) => result,
            Err(errors) => return state.fail(&errors),
        };
        self.send_styles(&state);
        if files.is_empty() || !self.has_updates {
            return;
        }
        let names = |files: &[String]| {
            let mut text = String::new();
            for (index, file) in files.iter().enumerate() {
                let name = self.short_name(file);
                if !text.is_empty() && text.len() + name.len() > MAX_NAMES {
                    text.push_str(&format!(" and {} more", files.len() - index));
                    break;
                }
                let comma = if text.is_empty() { "" } else { ", " };
                text.push_str(&format!("{comma}{name}"));
            }
            text.dimmed().to_string()
        };
        match update {
            HmrUpdate::Noop => return,
            HmrUpdate::FullReload { reason } => {
                // The pages wait for the build, so that they do not show an old error.
                state.needs_reload = true;
                let reason = if reason.is_empty() { reason } else { format!(" ({reason})") };
                terminal::info(&format!(
                    "{} {}{}",
                    "trigger page reload".green(),
                    names(&files),
                    reason.dimmed()
                ));
            }
            HmrUpdate::Changed { changed_ids, stale_ids, generation } => {
                state.error = None;
                state.update_generation = Some(generation);
                state.send(&json!({
                    "type": "bundled-dev-update",
                    "changedIds": changed_ids,
                    "staleIds": stale_ids,
                    "gen": generation,
                }));
                terminal::info(&format!("{} {}", "hmr update".green(), names(&changed_ids)));
            }
        }
        // An edit asked for a reload and did not build. This one fixes it.
        if state.clients.values().any(|client| client.needs_reload) {
            self.reload_when_built();
        }
    }

    fn short_name(&self, file: &str) -> String {
        match Path::new(file).strip_prefix(&self.root) {
            Ok(file) => file.display().to_string(),
            Err(_) => file.to_string(),
        }
    }

    fn reload_when_built(self: &Arc<Self>) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            if engine.dev().ensure_latest_bundle_output().await.is_ok() {
                engine.state().reload_clients();
            }
        });
    }

    /// Waits until the output has all the changes. Returns whether a page can load it: if not, the
    /// page waits for the next build.
    pub async fn prepare(&self) -> bool {
        {
            let state = self.state();
            if state.files.is_empty() {
                return false;
            }
            // The first output is ready while Rolldown is still registering file watchers.
            // Asking the coordinator for its state here blocks the page until that finishes.
            if state.starting && !state.last_build_failed {
                return true;
            }
        }
        let Ok(now) = self.dev().get_bundle_state().await else {
            return false;
        };
        if now.last_build_errored && now.last_error_stage == Some(ErrorStage::Hmr) {
            // A new build can do without the update that failed.
            self.state().needs_reload = true;
            return self.dev().trigger_full_build().is_err();
        }
        if now.has_stale_output && !now.last_build_errored {
            // If it fails, the page loads the last output and shows the error.
            let _ = self.dev().ensure_latest_bundle_output().await;
        }
        true
    }

    /// The code that a page asks for: of an update, or of a lazy import. None if it does not build,
    /// and an error with the reason if the page has to load again.
    pub async fn patch(&self, question: &str) -> Result<Option<HmrPatch>, String> {
        let answer = self.dev().render_patch(question).await;
        self.send_styles(&self.state());
        match answer {
            Ok(HmrPullResponse::Payload(patch)) => Ok(Some(patch)),
            Ok(HmrPullResponse::Reload { reason }) => Err(reason),
            Err(errors) => {
                terminal::error(&format!("{}\n{}", "✘ Build error:".red(), describe(&errors)));
                Ok(None)
            }
        }
    }

    /// Talks to a page until one of them goes away.
    pub async fn connect(self: Arc<Self>, mut socket: WebSocket) {
        let (messages, mut queue) = mpsc::unbounded_channel();
        let _ = messages.send(json!({ "type": "connected" }));
        let id = {
            let mut state = self.state();
            state.next_client += 1;
            let id = state.next_client;
            state.clients.insert(id, Client { messages, is_waiting: false, needs_reload: false });
            id
        };
        loop {
            tokio::select! {
                message = queue.recv() => {
                    let Some(message) = message else { break };
                    if socket.send(Message::text(message.to_string())).await.is_err() {
                        break;
                    }
                }
                message = socket.recv() => match message {
                    Some(Ok(Message::Text(text))) => self.receive(id, &text),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
        }
        self.state().clients.remove(&id);
    }

    fn receive(self: &Arc<Self>, id: usize, text: &str) {
        let Ok(message) = serde_json::from_str::<Value>(text) else { return };
        let mut state = self.state();
        match message["event"].as_str() {
            Some("vite:client-connected") => {
                let is_ready = !state.files.is_empty() && !state.last_build_failed;
                let answer = state.message();
                let Some(client) = state.clients.get_mut(&id) else { return };
                let _ = client.messages.send(answer);
                if message["data"]["fallback"] == json!(true) {
                    if is_ready {
                        // The build ended while the page loaded.
                        let _ = client.messages.send(reload());
                    } else {
                        client.is_waiting = true;
                    }
                }
            }
            Some("vite:bundled-dev:reload-needed") => {
                let reason = message["data"]["reason"].as_str().unwrap_or_default();
                terminal::info(&format!(
                    "{} {}",
                    "bundling for page reload".green(),
                    reason.dimmed()
                ));
                if let Some(client) = state.clients.get_mut(&id) {
                    client.needs_reload = true;
                }
                self.reload_when_built();
            }
            _ => {}
        }
    }
}
