//! A dev server and a build for React and Solid apps, with Rolldown and native plugins only: no
//! Node.js, no JavaScript.

mod assets;
mod build;
mod config;
mod copies;
mod css;
mod dev;
mod env;
mod files;
mod glob;
mod html;
mod json;
mod lua;
mod manifest;
mod mdx;
mod options;
mod page;
mod plugins;
mod prerender;
mod preview;
mod react;
mod report;
mod resolve;
mod routes;
mod server;
mod sitemap;
mod solid;
mod spa;
mod start;
mod static_copy;
mod styles;
mod stylex;
mod svg;
mod target;
mod urls;
mod wasm;
mod web;
mod workers;

use std::{path::PathBuf, time::Instant};

use anyhow::{Context, Result};
use build::Project;
use clap::{Args, Parser, Subcommand};
use config::{Config, Host, Open, Server};
use target::Command;
use toml::Table;

/// Starts the dev server of an app, builds the app, or serves the build. Its options are in
/// unvite.toml.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Task>,
    #[command(flatten)]
    dev: DevArgs,
    /// Prints the JSON Schema of unvite.toml.
    #[arg(long, exclusive = true)]
    schema: bool,
}

#[derive(Subcommand)]
enum Task {
    /// Starts the dev server, as `unvite` alone does.
    #[command(alias = "serve")]
    Dev(DevArgs),
    /// Builds the app for production.
    Build(BuildArgs),
    /// Serves the build on this computer.
    Preview(PreviewArgs),
}

/// What each command takes.
#[derive(Args, Clone)]
pub struct AppArgs {
    /// The root of the app.
    #[arg(default_value = ".")]
    root: PathBuf,
    /// Reads .env.<mode> and sets import.meta.env.MODE. `development` for the dev server, else
    /// `production`.
    #[arg(short, long)]
    mode: Option<String>,
    /// A constant of the code, next to those of unvite.toml.
    #[arg(long = "define", value_name = "NAME=EXPRESSION", value_parser = parse_define)]
    defines: Vec<(String, String)>,
    /// `base` of unvite.toml.
    #[arg(long)]
    base: Option<String>,
}

#[derive(Args, Clone)]
struct DevArgs {
    #[command(flatten)]
    app: AppArgs,
    #[command(flatten)]
    server: ServerArgs,
}

#[derive(Args)]
struct BuildArgs {
    #[command(flatten)]
    app: AppArgs,
    #[arg(long)]
    sourcemap: bool,
    /// The folder of the build, from the root.
    #[arg(long = "outDir")]
    out_dir: Option<String>,
    /// Empties the folder of the build also if it is out of the root.
    #[arg(long = "emptyOutDir")]
    empty_out_dir: bool,
}

impl BuildArgs {
    /// `[build]` of unvite.toml.
    fn options(&self) -> Table {
        let mut build = Table::new();
        if self.sourcemap {
            build.insert("sourcemap".into(), true.into());
        }
        if let Some(folder) = &self.out_dir {
            build.insert("outDir".into(), folder.clone().into());
        }
        if self.empty_out_dir {
            build.insert("emptyOutDir".into(), true.into());
        }
        Table::from_iter([("build".into(), build.into())])
    }
}

#[derive(Args)]
struct PreviewArgs {
    /// The root of the app.
    #[arg(default_value = ".")]
    root: PathBuf,
    /// `base` of unvite.toml.
    #[arg(long)]
    base: Option<String>,
    /// The folder of the build, from the root.
    #[arg(long = "outDir")]
    out_dir: Option<String>,
    #[command(flatten)]
    server: ServerArgs,
}

impl PreviewArgs {
    fn options(&self) -> Table {
        let mut options = Table::new();
        if let Some(base) = &self.base {
            options.insert("base".into(), base.clone().into());
        }
        if let Some(folder) = &self.out_dir {
            let build = Table::from_iter([("outDir".into(), folder.clone().into())]);
            options.insert("build".into(), build.into());
        }
        options
    }
}

/// The flags that win over `[server]` or `[preview]`.
#[derive(Args, Clone)]
pub struct ServerArgs {
    /// The address to listen on. Without a value, all of them.
    #[arg(long, num_args = 0..=1, require_equals = false)]
    host: Option<Option<String>>,
    #[arg(long)]
    port: Option<u16>,
    /// Stops if the port is taken.
    #[arg(long = "strictPort")]
    strict_port: bool,
    /// Opens the browser, at this path if there is one.
    #[arg(long, num_args = 0..=1)]
    open: Option<Option<String>>,
    /// Lets pages of all other origins read what the server sends.
    #[arg(long)]
    cors: bool,
}

impl ServerArgs {
    pub fn apply(&self, server: &mut Server) {
        if let Some(host) = &self.host {
            server.host = Some(host.clone().map_or(Host::All(true), Host::Name));
        }
        if let Some(open) = &self.open {
            server.open = Some(open.clone().map_or(Open::Page(true), Open::Path));
        }
        server.port = self.port.or(server.port);
        if self.strict_port {
            server.strict_port = Some(true);
        }
        if self.cors {
            server.cors = Some(true);
        }
    }
}

fn parse_define(text: &str) -> Result<(String, String)> {
    let (name, expression) = text.split_once('=').context("expected NAME=EXPRESSION")?;
    Ok((name.to_string(), expression.to_string()))
}

#[tokio::main]
async fn main() -> Result<()> {
    let start = Instant::now();
    let cli = Cli::parse();
    stylex::set_panic_hook();
    if cli.schema {
        println!("{}", serde_json::to_string_pretty(&schemars::schema_for!(Config))?);
        return Ok(());
    }
    match cli.command {
        None => dev::run(cli.dev.app, cli.dev.server, start).await,
        Some(Task::Dev(args)) => dev::run(args.app, args.server, start).await,
        Some(Task::Build(args)) => build(&args, start).await,
        Some(Task::Preview(args)) => preview::run(&args.root, args.options(), &args.server).await,
    }
}

async fn build(args: &BuildArgs, start: Instant) -> Result<()> {
    let project = Project::load(&args.app, Command::Build, args.options())?;
    report::start(&project.mode);
    let files = if project.config.plugins.tanstack_start {
        start::build(&project).await?
    } else if let Some(options) = project.config.plugins.solid_start() {
        solid::build(&project, options).await?
    } else {
        spa::build(&project).await?
    };
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    for plugin in &project.lua {
        plugin.finish(&names)?;
    }
    report::finish(&project, &names, start.elapsed())
}
