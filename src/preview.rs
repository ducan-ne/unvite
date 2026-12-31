//! `unvite preview`: serves the build on this computer.

use std::{path::Path, process, sync::Arc};

use anyhow::{Context, Result, ensure};
use axum::{Router, extract::Request, http::StatusCode, response::IntoResponse};
use toml::Table;

use crate::{
    ServerArgs,
    config::{Config, Open},
    web::{self, Address, Listening, files, terminal},
};

const PORT: u16 = 4173;
const KEYS: &[(&str, &str)] = &[("o", "open in browser"), ("q", "quit")];

pub async fn run(root: &Path, options: Table, args: &ServerArgs) -> Result<()> {
    let root = root.canonicalize().context("the root does not exist")?;
    let config = Config::load(&root, options)?;
    ensure!(
        !config.plugins.has_server(),
        "the build of an app that renders on a server has a Worker: serve it with `wrangler dev`"
    );
    let (folder, app_type, base) = (config.out_dir(&root), config.app_type, config.base.path());
    ensure!(
        folder.is_dir(),
        "The directory {} does not exist. Did you build your project?",
        folder.display()
    );
    let mut server = config.preview.or(&config.server);
    args.apply(&mut server);
    if config.plugins.basic_ssl && server.https.is_none() {
        server.https = Some(web::own_certificate(&root)?);
    }

    let folder: Arc<Path> = folder.into();
    let app = Router::new().fallback(move |request: Request| {
        let folder = Arc::clone(&folder);
        async move {
            let (mut parts, _) = request.into_parts();
            if let Some(response) = files::in_folder(&folder, &parts).await {
                return response;
            }
            if let Some(page) =
                files::page_for(&parts, app_type, |page| folder.join(page).is_file())
                && let Ok(uri) = format!("/{page}").parse()
            {
                parts.uri = uri;
                if let Some(response) = files::in_folder(&folder, &parts).await {
                    return response;
                }
            }
            StatusCode::NOT_FOUND.into_response()
        }
    });
    let mut listening = Listening::start(Address::new(&server, PORT), base.clone()).await?;
    listening.serve(&web::guard(app, &server, "preview", base)?);
    terminal::urls(&listening, &server);
    if !matches!(server.open, None | Some(Open::Page(false))) {
        terminal::open(&listening, &server);
    }
    let mut keys = terminal::Keys::new(KEYS);
    loop {
        match keys.next().await.as_str() {
            "o" => terminal::open(&listening, &server),
            // The thread that reads the keys would keep the program alive.
            _ => process::exit(0),
        }
    }
}
