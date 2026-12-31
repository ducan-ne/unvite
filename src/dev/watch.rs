//! Watches the files that are not modules of the app: its settings, its pages and its routes.

use std::{collections::HashMap, fs, path::PathBuf, time::Duration};

use anyhow::Result;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};
use tokio::{
    sync::mpsc::{self, UnboundedReceiver},
    time::sleep,
};

/// An editor can write a file in several steps.
const PAUSE: Duration = Duration::from_millis(50);

/// The files of a route tree are small, and the page waits for it.
const ROUTES_PAUSE: Duration = Duration::from_millis(10);

pub enum Change {
    /// At least one of the files is a setting.
    Settings(Vec<PathBuf>),
    Pages(Vec<PathBuf>),
    Routes,
}

pub struct Watcher {
    settings: Vec<PathBuf>,
    /// What each file had the last time.
    contents: HashMap<PathBuf, Option<Vec<u8>>>,
    /// Whether each event is in the folder of the routes.
    events: UnboundedReceiver<bool>,
    /// Stops when this drops.
    _watcher: RecommendedWatcher,
}

impl Watcher {
    /// `settings` and `pages` do not have to exist. `routes` is a folder.
    pub fn new(
        settings: Vec<PathBuf>,
        pages: Vec<PathBuf>,
        routes: Option<PathBuf>,
    ) -> Result<Self> {
        let (sender, events) = mpsc::unbounded_channel();
        let contents: HashMap<_, _> =
            settings.iter().chain(&pages).map(|file| (file.clone(), fs::read(file).ok())).collect();
        let known: Vec<_> = contents.keys().cloned().collect();
        let in_routes = routes.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let Ok(event) = event else { return };
            if event.kind.is_access() {
                return;
            }
            for path in event.paths {
                let is_route = in_routes.as_ref().is_some_and(|folder| path.starts_with(folder));
                if is_route || known.contains(&path) {
                    let _ = sender.send(is_route);
                }
            }
        })?;
        let mut folders: Vec<_> = contents.keys().filter_map(|file| file.parent()).collect();
        folders.sort();
        folders.dedup();
        for folder in folders.into_iter().filter(|folder| folder.is_dir()) {
            watcher.watch(folder, RecursiveMode::NonRecursive)?;
        }
        if let Some(folder) = routes.filter(|folder| folder.is_dir()) {
            watcher.watch(&folder, RecursiveMode::Recursive)?;
        }
        Ok(Self { settings, contents, events, _watcher: watcher })
    }

    /// The next change of what a file has.
    pub async fn next(&mut self) -> Change {
        loop {
            match self.events.recv().await {
                Some(true) => {
                    sleep(ROUTES_PAUSE).await;
                    // What follows them may be about another file.
                    while let Ok(true) = self.events.try_recv() {}
                    return Change::Routes;
                }
                Some(false) => {}
                None => std::future::pending().await,
            }
            sleep(PAUSE).await;
            let mut files = Vec::new();
            for (file, content) in &mut self.contents {
                let now = fs::read(file).ok();
                if now != *content {
                    *content = now;
                    files.push(file.clone());
                }
            }
            if !files.is_empty() {
                let is_setting = files.iter().any(|file| self.settings.contains(file));
                return if is_setting { Change::Settings(files) } else { Change::Pages(files) };
            }
        }
    }
}
