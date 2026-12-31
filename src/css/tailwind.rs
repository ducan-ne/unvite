//! Tailwind CSS 4.3.5, by the `tailwind` crate (a Rust port).

use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, mpsc},
    thread,
};

use anyhow::{Context, Result, anyhow};
use regex::{Captures, Regex};
use tailwind::{
    CompileOptions, Compiler, Root,
    cli::{optimize_css::optimize, resolve::load_stylesheet},
    compile,
    scanner::{PublicSourceEntry, Scanner},
};

use super::{FILE_URL, is_relative};
use crate::target::Command;

/// Whether a stylesheet imports Tailwind CSS, or another stylesheet that can.
pub fn can_use_tailwind(css: &str) -> bool {
    ["@import", "@reference", "@tailwind"].iter().any(|rule| css.contains(rule))
}

pub fn imports_tailwind(css: &str) -> bool {
    css.lines().any(|line| line.trim_start().starts_with("@import") && line.contains("tailwindcss"))
}

/// A stylesheet that another one imports ends up in the folder of that one, so a path in `url()`
/// has to say which file it is.
fn with_absolute_urls(css: &str, folder: &Path) -> String {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?s)/\*.*?\*/|@import\s+url\([^)]*\)|url\(\s*(?:"([^"]*)"|'([^']*)'|([^\s"')]+))\s*\)"#,
        )
        .expect("a valid pattern")
    });
    URL.replace_all(css, |found: &Captures<'_>| {
        match found.iter().skip(1).flatten().next().map(|url| url.as_str()) {
            Some(url) if is_relative(url) => {
                format!("url(\"{FILE_URL}{}\")", folder.join(url).display())
            }
            _ => found[0].to_string(),
        }
    })
    .into_owned()
}

/// A stylesheet with Tailwind CSS, ready to build again when only the class names change.
struct Sheet {
    file: PathBuf,
    compiler: Compiler,
    scanner: Scanner,
    /// The text of the stylesheet and of each one that it imports.
    sources: Vec<(PathBuf, String)>,
}

/// The CSS of a stylesheet, and the files that it depends on.
pub struct Output {
    pub css: String,
    pub files: Vec<PathBuf>,
}

impl Sheet {
    /// The stylesheet names the folders with class names: `source(…)` and `@source`. Without
    /// `source(…)`, that is the whole app, as in Vite.
    fn compile(root: &Path, file: &Path, css: String) -> Result<Self> {
        let base = file.parent().context("the stylesheet has no folder")?.display().to_string();
        let imports = RefCell::new(Vec::new());
        let loader = |id: &str, base: &str| {
            let mut path = None;
            let mut sheet =
                load_stylesheet(id, base, None, &mut |file| path = Some(file.to_path_buf()))?;
            if let Some(path) = path {
                imports.borrow_mut().push((path, sheet.content.clone()));
            }
            sheet.content = with_absolute_urls(&sheet.content, Path::new(&sheet.base));
            Ok(sheet)
        };
        let options = CompileOptions { base, load_stylesheet: Some(&loader), ..Default::default() };
        let compiler = compile(&css, options).map_err(|e| anyhow!("{e}"))?;

        let all =
            |base: String, pattern: String| PublicSourceEntry { base, pattern, negated: false };
        let automatic = match &compiler.root {
            Root::Default => Some(all(root.display().to_string(), "**/*".into())),
            Root::None => None,
            Root::Pattern { base, pattern } => Some(all(base.clone(), pattern.clone())),
        };
        let own = compiler.sources.iter().map(|source| PublicSourceEntry {
            base: source.base.clone(),
            pattern: source.pattern.clone(),
            negated: source.negated,
        });
        let scanner = Scanner::new(automatic.into_iter().chain(own).collect());
        let mut sources = imports.into_inner();
        sources.push((file.to_path_buf(), css));
        Ok(Self { file: file.to_path_buf(), compiler, scanner, sources })
    }

    fn is_current(&self, css: &str) -> bool {
        self.sources.iter().all(|(file, text)| {
            if *file == self.file {
                text == css
            } else {
                fs::read_to_string(file).is_ok_and(|now| now == *text)
            }
        })
    }

    /// Reads the files that changed since the last time.
    fn output(&mut self, minify: bool) -> Result<Output> {
        let candidates = self.scanner.scan();
        let css = self.compiler.try_build(&candidates).map_err(|e| anyhow!("{e}"))?;
        let name = self.file.display().to_string();
        let css = optimize(&css, &name, minify, None).map_err(|e| anyhow!("{e}"))?.code;
        let scanned = self.scanner.get_files().into_iter().map(PathBuf::from);
        let files = self.sources.iter().map(|(file, _)| file.clone()).chain(scanned).collect();
        Ok(Output { css, files })
    }
}

pub struct Job {
    file: PathBuf,
    css: String,
    minify: bool,
    result: mpsc::Sender<Result<Output>>,
}

/// Builds the stylesheets with Tailwind CSS.
#[derive(Debug)]
pub enum Tailwind {
    /// Each one time, for a build.
    Once { root: PathBuf },
    /// Again and again, for the dev server. A thread of its own keeps the compilers, because one
    /// cannot go to another thread.
    Kept(mpsc::Sender<Job>),
}

impl Tailwind {
    pub fn new(root: &Path, command: Command) -> Self {
        let root = root.to_path_buf();
        if command == Command::Build {
            return Self::Once { root };
        }
        let (jobs, queue) = mpsc::channel::<Job>();
        thread::spawn(move || {
            let mut sheets: HashMap<PathBuf, Sheet> = HashMap::new();
            for Job { file, css, minify, result } in queue {
                let build = || {
                    let mut sheet = match sheets.remove(&file) {
                        Some(sheet) if sheet.is_current(&css) => sheet,
                        _ => Sheet::compile(&root, &file, css)?,
                    };
                    let output = sheet.output(minify)?;
                    sheets.insert(file, sheet);
                    Ok(output)
                };
                // The hook that asked is gone when the server restarts.
                let _ = result.send(build());
            }
        });
        Self::Kept(jobs)
    }

    pub fn build(&self, file: &Path, css: String, minify: bool) -> Result<Output> {
        let jobs = match self {
            Self::Once { root } => return Sheet::compile(root, file, css)?.output(minify),
            Self::Kept(jobs) => jobs,
        };
        let (result, answer) = mpsc::channel();
        jobs.send(Job { file: file.to_path_buf(), css, minify, result })
            .map_err(|_| anyhow!("the thread of Tailwind CSS stopped"))?;
        answer.recv().context("the thread of Tailwind CSS stopped")?
    }
}
