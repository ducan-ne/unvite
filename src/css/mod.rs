//! The stylesheets of the app, as Vite makes them: Sass, Tailwind CSS, `@import`, CSS Modules, the
//! files that they name, Lightning CSS.

mod tailwind;

use std::{
    borrow::Cow,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use anyhow::{Context, Result, anyhow, bail};
use lightningcss::{
    dependencies::{Dependency, DependencyOptions},
    printer::PrinterOptions,
    stylesheet::{MinifyOptions, ParserOptions, StyleSheet},
    targets::Targets,
};
use oj_css::{
    CssModulesOptions, CssResolveConfig, SassOptions, browser_targets, compile_sass_collecting,
    inline_imports_preprocessing, is_css_module, is_sass, scope_css_module_opts,
};
use rolldown_plugin::{PluginContext, SharedLoadPluginContext};
use tailwind::Tailwind;

use crate::{
    config::{Config, Modules, Scope},
    files::Files,
    target::Command,
};

/// In a stylesheet, the start of an absolute path.
const FILE_URL: &str = "file://";

/// Whether a URL of a stylesheet is a file next to it, and not in public/ or on another server.
fn is_relative(url: &str) -> bool {
    !url.contains(':') && !url.starts_with(['#', '/'])
}

pub fn is_stylesheet(id: &str) -> bool {
    id.ends_with(".css") || is_sass(id) && !id.contains('?')
}

/// A stylesheet that is compiled.
#[derive(Debug)]
pub struct Sheet {
    pub css: String,
    /// The names of a CSS module, and what each became.
    pub names: Option<Vec<(String, String)>>,
}

#[derive(Debug, Default)]
struct Sass {
    additional_data: Option<String>,
    load_paths: Vec<PathBuf>,
}

/// Compiles the stylesheets. The builds of an app share it.
#[derive(Debug)]
pub struct Compiler {
    files: Arc<Files>,
    /// None if the app does not have the plugin.
    tailwind: Option<Tailwind>,
    resolve: CssResolveConfig,
    scss: Sass,
    sass: Sass,
    has_modules: bool,
    exports_globals: bool,
    minify: bool,
    targets: Targets,
    /// What a build compiled, by path. The dev server has none, as the files change.
    compiled: Option<Mutex<HashMap<String, Arc<Sheet>>>>,
}

impl Compiler {
    pub fn new(root: &Path, command: Command, config: &Config, files: Arc<Files>) -> Self {
        let is_build = command == Command::Build;
        let build = &config.build;
        let target = build.css_target.as_ref().or(build.target.as_ref()).cloned();
        let mut modules = CssModulesOptions::default();
        let mut exports_globals = false;
        if let Some(Modules::Options(own)) = &config.css.modules {
            exports_globals = own.export_globals;
            modules = CssModulesOptions {
                locals_convention: own.locals_convention.map(|it| it.name().to_string()),
                generate_scoped_name: own.generate_scoped_name.clone(),
                global_scope: own.scope_behaviour == Some(Scope::Global),
                global_module_paths: own.global_module_paths.clone(),
                hash_prefix: own.hash_prefix.clone(),
                context: None,
            };
        }
        let resolve = CssResolveConfig {
            root: root.to_path_buf(),
            public_dir: files.public.clone().unwrap_or_default(),
            alias: config.resolve.alias.clone().into_iter().collect(),
            dedupe: config.resolve.dedupe.clone(),
            production: is_build,
            modules,
            ..Default::default()
        };
        let sass = |own: &crate::config::Sass| Sass {
            additional_data: own.additional_data.clone(),
            load_paths: own.load_paths.clone(),
        };
        Self {
            files,
            tailwind: config.plugins.tailwindcss.then(|| Tailwind::new(root, command)),
            resolve,
            scss: sass(&config.css.preprocessor_options.scss),
            sass: sass(&config.css.preprocessor_options.sass),
            has_modules: !matches!(config.css.modules, Some(Modules::On(false))),
            exports_globals,
            minify: is_build && build.css_minify.unwrap_or(build.is_minified()),
            targets: browser_targets(&target.unwrap_or_default().names()),
            compiled: is_build.then(Mutex::default),
        }
    }

    pub fn compile(&self, ctx: &SharedLoadPluginContext, id: &str) -> Result<Arc<Sheet>> {
        let Some(compiled) = &self.compiled else {
            return Ok(self.build(ctx, id)?.into());
        };
        let known = || compiled.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sheet) = known().get(id) {
            return Ok(Arc::clone(sheet));
        }
        let sheet: Arc<Sheet> = self.build(ctx, id)?.into();
        known().insert(id.to_string(), Arc::clone(&sheet));
        Ok(sheet)
    }

    fn build(&self, ctx: &SharedLoadPluginContext, id: &str) -> Result<Sheet> {
        let failed = |e: String| anyhow!("{id}: {e}");
        let mut files = Vec::new();
        let mut css = self.read(id, &mut files)?;
        for file in files {
            ctx.add_watch_file(&file.display().to_string());
        }
        let mut names = None;
        if self.has_modules && is_css_module(id) {
            let resolve = self.resolve.as_ref();
            let scoped = scope_css_module_opts(id, &css, &css, &resolve, self.exports_globals)
                .map_err(failed)?;
            (css, names) = (scoped.css, scoped.exports);
        }
        Ok(Sheet { css: self.print(ctx, id, &css)?, names })
    }

    /// CSS that is not from a file, as a build has it.
    pub fn print_generated(&self, ctx: &PluginContext, css: &str) -> Result<String> {
        let id = self.resolve.root.join("stylex.css");
        self.print(ctx, &id.display().to_string(), css)
    }

    /// The text of a stylesheet with all that it imports. `files` gets what it is made of.
    fn read(&self, id: &str, files: &mut Vec<PathBuf>) -> Result<String> {
        let failed = |e: String| anyhow!("{id}: {e}");
        let path = Path::new(id);
        let mut css = fs::read_to_string(path)?;
        let resolve = self.resolve.as_ref();
        let sass = if id.ends_with(".sass") { &self.sass } else { &self.scss };
        if is_sass(id) {
            let options = SassOptions {
                load_dir: path.parent(),
                additional_data: sass.additional_data.as_deref(),
                load_paths: &sass.load_paths,
                resolve,
            };
            css = compile_sass_collecting(&css, &options, files).map_err(failed)?;
        }
        match &self.tailwind {
            Some(tailwind) if tailwind::can_use_tailwind(&css) => {
                let output = tailwind
                    .build(path, css, self.minify)
                    .with_context(|| format!("Tailwind CSS cannot build {id}"))?;
                files.extend(output.files);
                return Ok(output.css);
            }
            None if tailwind::imports_tailwind(&css) => {
                bail!("{id} imports Tailwind CSS: add \"tailwindcss\" to the plugins")
            }
            _ => {}
        }
        inline_imports_preprocessing(
            &css,
            path,
            &resolve,
            sass.additional_data.as_deref(),
            &sass.load_paths,
            files,
        )
        .map(Cow::into_owned)
        .map_err(failed)
    }

    /// Emits the files that a stylesheet names, and minifies it for a build.
    fn print(&self, ctx: &PluginContext, id: &str, css: &str) -> Result<String> {
        let failed = |e: String| anyhow!("{id}: {e}");
        let mut sheet =
            StyleSheet::parse(css, ParserOptions::default()).map_err(|e| failed(e.to_string()))?;
        if self.minify {
            sheet
                .minify(MinifyOptions { targets: self.targets, ..Default::default() })
                .map_err(|e| failed(e.to_string()))?;
        }
        let printed = sheet.to_css(PrinterOptions {
            minify: self.minify,
            targets: if self.minify { self.targets } else { Targets::default() },
            analyze_dependencies: Some(DependencyOptions { remove_imports: false }),
            ..Default::default()
        })?;
        let mut css = printed.code;
        for dependency in printed.dependencies.unwrap_or_default() {
            let (placeholder, target) = match dependency {
                Dependency::Url(url) => (url.placeholder, self.url(ctx, id, &url.url)?),
                Dependency::Import(import) if import.url.contains("//") => {
                    (import.placeholder, import.url)
                }
                Dependency::Import(import) => bail!("{id}: there is no {} to import", import.url),
            };
            css = css.replace(&placeholder, &target);
        }
        Ok(css)
    }

    /// What `url()` has in the build.
    fn url(&self, ctx: &PluginContext, id: &str, url: &str) -> Result<String> {
        let name = url.split(['?', '#']).next().unwrap_or_default();
        let from_root = || self.resolve.root.join(name.trim_start_matches('/'));
        let file = if let Some(path) = name.strip_prefix(FILE_URL) {
            PathBuf::from(path)
        } else if url.starts_with("//") || url.starts_with('#') {
            return Ok(url.into());
        } else if self.files.is_public(url) && url.starts_with('/') {
            return Ok(self.files.public_in_css(url));
        } else if let Some(path) = self.resolve.as_ref().alias_path(name) {
            path
        } else if is_relative(url) {
            let folder = Path::new(id).parent().context("a stylesheet has no folder")?;
            folder.join(name)
        } else if url.starts_with('/') && from_root().is_file() {
            from_root()
        } else {
            return Ok(url.into());
        };
        // The part of an SVG file that it names has to stay in the URL.
        let part = url.find('#').map_or("", |start| &url[start..]);
        let inline = (!part.is_empty()).then_some(false);
        let location = self.files.add(ctx, &file, inline)?;
        Ok(format!("{}{part}", self.files.in_css(&location)))
    }
}
