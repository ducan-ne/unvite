//! An app that only runs in the browser: its HTML files load it, or another program loads its
//! scripts.

use std::{fs, path::Path, sync::Arc};

use anyhow::{Context, Result};
use rolldown::InputItem;
use rolldown_plugin::Plugin;

use crate::{
    build::Project,
    config::{CLIENT, InputFile, has_import_map},
    html, manifest,
    page::{Page, PagesPlugin},
    routes::{RouteTree, RoutesPlugin},
    static_copy,
    target::{Command, Side, Target},
};

/// The pages of the app.
pub fn pages(project: &Project) -> Result<Vec<Page>> {
    let env = project.env.read(Side::Client)?;
    let mut files = project.config.pages(&project.root);
    let index = project.root.join("index.html");
    // The build of such an app is a script for another page. This one is to work on it.
    if files.is_empty() && project.command == Command::Dev && index.exists() {
        files.push(InputFile { name: None, path: index });
    }
    files.iter().map(|file| Page::read(&project.files, file, &env)).collect()
}

/// Copies the files that stay as they are.
pub fn copy_static(project: &Project, out_dir: &Path) -> Result<Vec<String>> {
    if let Some(folder) = &project.files.public
        && project.config.build.copy_public_dir.unwrap_or(true)
        && folder.is_dir()
    {
        html::copy_dir(folder, out_dir)?;
    }
    static_copy::copy(&project.root, &project.config.plugins.static_copy, out_dir)
}

/// Builds the app and returns its files.
pub async fn build(project: &Arc<Project>) -> Result<Vec<String>> {
    let Project { root, out_dir, config, .. } = &**project;
    let pages = Arc::new(pages(project)?);
    let mut input: Vec<_> = pages.iter().map(Page::input).collect();
    input.extend(config.client_scripts().map(|file| {
        InputItem {
            name: file
                .name
                .clone()
                .or_else(|| file.path.file_stem().map(|name| name.to_string_lossy().into_owned())),
            import: file.path.display().to_string(),
        }
    }));
    if input.is_empty() {
        return project.build_scripts(out_dir).await;
    }
    let mut plugins = Vec::new();
    if config.plugins.tanstack_router {
        let tree = RouteTree::generate(root, Vec::new())?;
        plugins.push(RoutesPlugin::new_shared(RoutesPlugin::new(Side::Client, &tree)?));
    }
    let files = Some(Arc::clone(&project.files));
    let has_map = has_import_map(&config.environment(CLIENT).build.rolldown_options);
    let plugin = PagesPlugin::new(Arc::clone(&pages), files, has_map, "", "");
    plugins.push(PagesPlugin::new_shared(plugin));
    let target = Target { side: Side::Client, environment: CLIENT, input, out_dir };
    let build = project.build(target, plugins).await?;
    let mut files: Vec<_> =
        build.outputs.iter().map(|output| output.filename().to_string()).collect();

    files.extend(copy_static(project, out_dir)?);
    let own_head = config.html.head.as_ref().map(|file| html::read(root, file)).transpose()?;
    let preloads_modules = config.build.module_preload.unwrap_or(true);
    let mut all = String::new();
    for page in pages.iter() {
        if !page.has_code() {
            let empty = page.entry(&build.outputs)?.filename.to_string();
            fs::remove_file(out_dir.join(&empty))?;
            files.retain(|file| *file != empty);
        }
        let own_head = own_head.as_deref();
        let mut html = if project.single_page.is_some() {
            let mut gone = Vec::new();
            let html = page.render_whole(&build, own_head, &mut gone)?;
            for file in &gone {
                let path = out_dir.join(file);
                fs::remove_file(&path)?;
                // A folder with other files in it stays.
                let folders = path.ancestors().skip(1).take_while(|folder| *folder != out_dir);
                let _ = folders.map(fs::remove_dir).take_while(Result::is_ok).count();
            }
            files.retain(|file| !gone.contains(file));
            html
        } else {
            page.render(&build, &project.files, preloads_modules, own_head)?
        };
        for plugin in &project.lua {
            html = plugin.html(html, &page.name)?;
        }
        let path = out_dir.join(&page.name);
        fs::create_dir_all(path.parent().context("a page has no folder")?)?;
        fs::write(path, &html)?;
        all.push_str(&html);
        files.push(page.name.clone());
    }
    if let Some(file) = &config.html.service_worker {
        html::write_service_worker(root, out_dir, file, &all)?;
    }
    if let Some(file) = config.build.manifest() {
        let path = out_dir.join(&file);
        fs::create_dir_all(path.parent().context("the manifest has no folder")?)?;
        fs::write(path, manifest::render(&build, root)?)?;
        files.push(file.display().to_string());
    }
    files.extend(project.build_scripts(out_dir).await?);
    Ok(files)
}
