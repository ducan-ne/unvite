//! What `unvite build` says, as Vite does: the files of the build with their sizes.

use std::{
    fs,
    io::{self, BufReader},
    path::Path,
    time::Duration,
};

use anstream::println;
use anyhow::Result;
use flate2::{Compression, bufread::GzEncoder};
use owo_colors::{OwoColorize, Style};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use sugar_path::SugarPath;

use crate::build::Project;

const COMPRESSIBLE: [&str; 9] =
    [".js", ".css", ".html", ".json", ".svg", ".txt", ".xml", ".xhtml", ".wasm"];
/// A script that is larger, in kB, is worth a warning by default.
const LARGE: u64 = 500;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Asset,
    Style,
    Script,
}

struct File<'a> {
    name: &'a str,
    kind: Kind,
    size: u64,
    gzip: Option<u64>,
    map: Option<u64>,
}

impl<'a> File<'a> {
    /// None for a file that is not in the folder of the build any more.
    fn new(project: &Project, name: &'a str) -> Option<Self> {
        let has_gzip = project.config.build.report_compressed_size.unwrap_or(true);
        let path = project.out_dir.join(name);
        let size = path.metadata().ok()?.len();
        let kind = match name.rsplit_once('.') {
            Some((_, "js")) => Kind::Script,
            Some((_, "css")) => Kind::Style,
            _ => Kind::Asset,
        };
        let is_compressible = has_gzip && COMPRESSIBLE.iter().any(|end| name.ends_with(end));
        let map = fs::metadata(format!("{}.map", path.display())).ok();
        Some(Self {
            name,
            kind,
            size,
            gzip: is_compressible.then(|| gzip_size(&path)).flatten(),
            map: map.map(|map| map.len()),
        })
    }
}

fn gzip_size(path: &Path) -> Option<u64> {
    let mut encoder =
        GzEncoder::new(BufReader::new(fs::File::open(path).ok()?), Compression::default());
    io::copy(&mut encoder, &mut io::sink()).ok()
}

fn kilobytes(size: u64) -> String {
    let digits = (size / 1000).to_string();
    let mut whole = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            whole.push(',');
        }
        whole.push(digit);
    }
    format!("{whole}.{:02} kB", size % 1000 / 10)
}

pub fn start(mode: &str) {
    let name = format!("unvite v{}", env!("CARGO_PKG_VERSION"));
    println!("{} {}", name.cyan(), format!("building for {mode}...").green());
}

pub fn finish(project: &Project, names: &[&str], time: Duration) -> Result<()> {
    let mut files: Vec<File<'_>> = names
        .par_iter()
        .filter(|name| !name.ends_with(".map"))
        .filter_map(|name| File::new(project, name))
        .collect();
    files.sort_by_key(|file| (file.kind, file.size));

    let limit = project.config.build.chunk_size_warning_limit.unwrap_or(LARGE);
    let is_large = |file: &File<'_>| file.kind == Kind::Script && file.size > limit * 1000;

    let folder = format!("{}/", project.out_dir.relative(&project.root).display());
    let width = files.iter().map(|file| file.name.len()).max().unwrap_or(0) + 2;
    let widest = |size: fn(&File<'_>) -> Option<u64>| {
        files.iter().filter_map(size).max().map_or(0, |size| kilobytes(size).len())
    };
    let size_width = widest(|file| Some(file.size));
    let (gzip_width, map_width) = (widest(|file| file.gzip), widest(|file| file.map));
    for file in &files {
        let color = match file.kind {
            Kind::Asset => Style::new().green(),
            Kind::Style => Style::new().magenta(),
            Kind::Script => Style::new().cyan(),
        };
        let weight =
            if is_large(file) { Style::new().yellow() } else { Style::new().dimmed() }.bold();
        let name = format!("{:width$}", file.name);
        let size = format!("{:>size_width$}", kilobytes(file.size));
        let part = |label: &str, size: Option<u64>, width: usize| {
            size.map(|size| format!(" │ {label}: {:>width$}", kilobytes(size))).unwrap_or_default()
        };
        println!(
            "{}{}{}{}{}",
            folder.dimmed(),
            name.style(color),
            size.style(weight),
            part("gzip", file.gzip, gzip_width).dimmed(),
            part("map", file.map, map_width).dimmed()
        );
    }
    if files.iter().any(is_large) {
        let text = format!(
            "\n(!) Some chunks are larger than {limit} kB after minification. Load a part of the \
             app with import(), or give it a chunk with \
             build.rolldownOptions.output.codeSplitting. build.chunkSizeWarningLimit sets the limit."
        );
        println!("{}", text.yellow().bold());
    }
    if project.config.plugins.react_compiler.is_some() {
        let count = project.compiled.memoized();
        println!("{} {count} functions memoized by the React Compiler", "✓".green());
    }
    if !project.empties_out_dir && !project.out_dir.starts_with(&project.root) {
        let text = "(!) outDir is not inside project root and will not be emptied.\n\
                    Use build.emptyOutDir to override.";
        println!("{}", text.yellow());
    }
    for (kind, count) in project.warnings()? {
        println!("{}", format!("(!) {kind}: {count}").yellow());
    }
    let time = match time.as_millis() {
        time @ 0..1000 => format!("{time}ms"),
        _ => format!("{:.2}s", time.as_secs_f64()),
    };
    println!("{}", format!("✓ built in {time}").green());
    Ok(())
}
