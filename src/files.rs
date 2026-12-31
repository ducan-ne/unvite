//! The files that a build writes next to the code, and their URLs.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use arcstr::ArcStr;
use fast_glob::glob_match;
use oj_compiler::assets::{asset_mime, is_asset_ext};
use rolldown_common::{EmittedAsset, StrOrBytes};
use rolldown_plugin::PluginContext;
use serde_json::json;
use sugar_path::SugarPath;

use crate::{
    config::{Base, Config},
    copies::Copies,
    svg,
};

/// A smaller file goes into the code as a data URL by default, as in Vite.
const INLINE_LIMIT: usize = 4096;

/// Where the code finds a file.
pub enum Location {
    /// In itself: a data URL.
    Code(String),
    File {
        reference: ArcStr,
        name: ArcStr,
    },
}

/// What unvite.toml says about files.
#[derive(Debug)]
pub struct Files {
    pub root: PathBuf,
    pub base: Base,
    /// The folder with files that stay as they are.
    pub public: Option<PathBuf>,
    pub copies: Copies,
    inline_limit: usize,
    /// Patterns for files of other types.
    include: Vec<String>,
    /// Where the stylesheets are, for a path from one of them.
    css_file: String,
}

pub fn extension(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, extension)| extension)
}

/// Adds a file to the build. `name` gets a hash. `original` is the file of the app that it is.
pub fn emit(
    ctx: &PluginContext,
    name: String,
    bytes: Vec<u8>,
    original: Option<String>,
) -> Result<Location> {
    let asset = EmittedAsset {
        name: Some(name),
        source: bytes.into(),
        original_file_name: original,
        ..Default::default()
    };
    let reference = ctx.emit_file(asset, None, None)?;
    let name = ctx.get_file_name(&reference)?;
    Ok(Location::File { reference, name })
}

/// Adds a file to the build that has its last name already.
pub fn emit_as(ctx: &PluginContext, name: &str, content: StrOrBytes) -> Result<Location> {
    let asset =
        EmittedAsset { file_name: Some(name.into()), source: content, ..Default::default() };
    let reference = ctx.emit_file(asset, None, None)?;
    Ok(Location::File { reference, name: name.into() })
}

impl Files {
    /// `page` is the one that gets all the files of the build.
    pub fn new(
        root: &Path,
        config: &Config,
        base: Base,
        page: Option<&str>,
        copies: Copies,
    ) -> Self {
        let folder = config.build.assets_dir.as_deref().unwrap_or("assets");
        Self {
            root: root.to_path_buf(),
            base,
            copies,
            public: config.public_dir.path(root, "public"),
            css_file: page.map_or_else(|| format!("{folder}/style.css"), String::from),
            // Nothing is too large for the page that has all.
            inline_limit: match page {
                Some(_) => usize::MAX,
                None => config.build.assets_inline_limit.unwrap_or(INLINE_LIMIT),
            },
            include: config.assets_include.clone(),
        }
    }

    /// Whether an import of a file gives its URL.
    pub fn is_asset(&self, path: &str) -> bool {
        is_asset_ext(extension(path)) || extension(path) == "wasm" || {
            let inner = Path::new(path).strip_prefix(&self.root).unwrap_or(Path::new(path));
            self.include.iter().any(|pattern| glob_match(pattern, inner.to_string_lossy().as_ref()))
        }
    }

    /// What Rolldown gets as the content of a file that stays a file.
    pub fn content(&self, path: &Path) -> Result<Vec<u8>> {
        let content = if self.copies.takes(path) { self.copies.add(path) } else { fs::read(path) };
        content.with_context(|| format!("cannot read {}", path.display()))
    }

    /// Adds a file of the app. `inline` says whether it goes into the code, else its size does.
    pub fn add(&self, ctx: &PluginContext, path: &Path, inline: Option<bool>) -> Result<Location> {
        let read = || format!("cannot read {}", path.display());
        let is_small =
            || Ok::<_, std::io::Error>(path.metadata()?.len() < self.inline_limit as u64);
        if inline.map_or_else(is_small, Ok).with_context(read)? {
            let bytes = fs::read(path).with_context(read)?;
            let mime = asset_mime(extension(&path.to_string_lossy()));
            if let Some(url) = std::str::from_utf8(&bytes)
                .ok()
                .filter(|_| mime == "image/svg+xml")
                .and_then(svg::data_url)
            {
                return Ok(Location::Code(url));
            }
            let data = rolldown_utils::base64::to_standard_base64(&bytes);
            return Ok(Location::Code(format!("data:{mime};base64,{data}")));
        }
        let name = path.file_name().context("a file has no name")?.to_string_lossy().into_owned();
        let bytes = self.content(path)?;
        emit(ctx, name, bytes, Some(path.relative(&self.root).display().to_string()))
    }

    /// The URL as an expression of JavaScript.
    pub fn expression(&self, location: &Location) -> String {
        match (location, &self.base) {
            (Location::Code(url), _) => json!(url).to_string(),
            (Location::File { reference, .. }, Base::Relative) => {
                format!("import.meta.ROLLDOWN_FILE_URL_{reference}")
            }
            (Location::File { name, .. }, Base::Url(_)) => {
                json!(self.base.url(name, "")).to_string()
            }
        }
    }

    /// The URL in a stylesheet.
    pub fn in_css(&self, location: &Location) -> String {
        match location {
            Location::Code(url) => url.clone(),
            Location::File { name, .. } => self.base.url(name, &self.css_file),
        }
    }

    /// The file in public/ that a path such as `/logo.svg` names.
    pub fn is_public(&self, path: &str) -> bool {
        let inner = path.trim_start_matches('/').split(['?', '#']).next().unwrap_or_default();
        self.public.as_ref().is_some_and(|folder| folder.join(inner).is_file())
    }

    /// The path of a public file in a stylesheet.
    pub fn public_in_css(&self, path: &str) -> String {
        self.base.url(path.trim_start_matches('/'), &self.css_file)
    }
}
