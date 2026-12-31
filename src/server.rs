//! The files of an app that renders on a Worker: `client` for the browser and `server`.

use std::{fs, path::Path, sync::Arc};

use anyhow::{Context, Result};
use rolldown::InputItem;
use rolldown_common::Output;

use crate::{
    build::{Build, Project, write},
    files::Files,
    prerender,
    target::{Side, Target},
};

pub fn entry<'a>(side: Side, environment: &'a str, file: &Path, out_dir: &'a Path) -> Target<'a> {
    let input = InputItem { name: Some("index".into()), import: file.display().to_string() };
    Target { side, environment, input: vec![input], out_dir }
}

/// Writes the server, and gives the client the files that only the server names.
fn write_server(
    files_of_app: &Files,
    outputs: &[Output],
    client: &Path,
    server: &Path,
) -> Result<Vec<String>> {
    if server.exists() {
        fs::remove_dir_all(server)?;
    }
    let mut files = Vec::new();
    for output in outputs {
        let name = output.filename();
        // A module of WebAssembly is code of the Worker too.
        let is_code = matches!(output, Output::Chunk(_))
            || [".map", ".wasm"].iter().any(|end| name.ends_with(end));
        let (folder, side) = if is_code { (server, "server") } else { (client, "client") };
        if !is_code && folder.join(name).exists() {
            continue;
        }
        write(files_of_app, output, folder)?;
        files.push(format!("{side}/{name}"));
    }
    Ok(files)
}

/// Writes all that comes after the two builds. `client` has the files of the client. Returns the files of the app.
pub async fn finish(
    project: &Arc<Project>,
    client: Vec<String>,
    server: &Build,
) -> Result<Vec<String>> {
    let (client_dir, server_dir) = (project.out_dir.join("client"), project.out_dir.join("server"));
    let mut files: Vec<_> = client.iter().map(|file| format!("client/{file}")).collect();
    files.extend(project.build_scripts(&client_dir).await?);
    files.extend(write_server(&project.files, &server.outputs, &client_dir, &server_dir)?);
    if let Some(config) = &project.config.prerender {
        let pages =
            prerender::run(project, config, &client_dir, &server_dir).context("[prerender]")?;
        files.extend(pages.iter().map(|file| format!("client/{file}")));
    }
    Ok(files)
}
