//! `[build]`.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use toml::Table;

use super::rolldown;

/// The browsers of `baseline-widely-available`, as in Vite.
const BASELINE: [&str; 5] = ["chrome111", "edge111", "firefox114", "safari16.4", "ios16.4"];

/// The options of a build. Those that are for the whole app go at the top of the file only.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Build {
    /// The oldest browsers that run the code, such as `chrome130` or `es2022`, or `false` to leave
    /// the code as it is. `baseline-widely-available` by default, and `false` for a Worker.
    pub target: Option<Target>,
    /// The folder of the build. `dist` by default.
    pub out_dir: Option<PathBuf>,
    /// The folder in `outDir` of the scripts, the stylesheets and the other files. `assets` by
    /// default.
    pub assets_dir: Option<String>,
    /// A file that is smaller, in bytes, goes into the code as a data URL. 4096 by default.
    pub assets_inline_limit: Option<usize>,
    /// Whether a lazy chunk loads its own stylesheet. `true` by default. With `false`, the app has
    /// one stylesheet.
    pub css_code_split: Option<bool>,
    /// As `target`, for the stylesheets. It is `target` by default.
    pub css_target: Option<Target>,
    /// It is `minify` by default.
    pub css_minify: Option<bool>,
    pub sourcemap: Option<Sourcemap>,
    /// `true` by default.
    pub minify: Option<Minify>,
    /// The options of Rolldown, with the names of its JavaScript library.
    #[schemars(with = "rolldown::Options")]
    pub rolldown_options: Table,
    /// Writes which files each module became: `true` for `.vite/manifest.json`, or the path of the
    /// file.
    pub manifest: Option<Manifest>,
    /// Whether a build empties `outDir`. By default it does if the folder is in the root.
    pub empty_out_dir: Option<bool>,
    /// Whether the build has the files of `publicDir`. `true` by default.
    pub copy_public_dir: Option<bool>,
    /// Whether a page loads the chunks that a script imports before the script asks for them.
    /// `true` by default.
    pub module_preload: Option<bool>,
    /// Whether the list of the files has their size with gzip. `true` by default.
    pub report_compressed_size: Option<bool>,
    /// A script that is larger, in kB, gets a warning. 500 by default.
    pub chunk_size_warning_limit: Option<u64>,
}

/// The options of `[build]` that an environment cannot have.
pub const APP_WIDE: [&str; 11] = [
    "outDir",
    "assetsInlineLimit",
    "cssCodeSplit",
    "cssTarget",
    "cssMinify",
    "manifest",
    "emptyOutDir",
    "copyPublicDir",
    "modulePreload",
    "reportCompressedSize",
    "chunkSizeWarningLimit",
];

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Target {
    Any(bool),
    One(String),
    All(Vec<String>),
}

impl Default for Target {
    fn default() -> Self {
        Self::One("baseline-widely-available".into())
    }
}

impl Target {
    pub fn names(&self) -> Vec<String> {
        let names = match self {
            Self::Any(true) => return Self::default().names(),
            Self::Any(false) => &["esnext".to_string()][..],
            Self::One(name) => std::slice::from_ref(name),
            Self::All(names) => names,
        };
        names
            .iter()
            .flat_map(|name| match name.as_str() {
                "baseline-widely-available" => BASELINE.map(String::from).to_vec(),
                name => vec![name.to_string()],
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Sourcemap {
    On(bool),
    Kind(SourcemapKind),
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SourcemapKind {
    /// In the script itself.
    Inline,
    /// A file that the script does not name.
    Hidden,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Minify {
    On(bool),
    Name(Minifier),
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Minifier {
    Oxc,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Manifest {
    On(bool),
    File(PathBuf),
}

impl Build {
    pub fn is_minified(&self) -> bool {
        !matches!(self.minify, Some(Minify::On(false)))
    }

    /// The path of the manifest in `outDir`.
    pub fn manifest(&self) -> Option<PathBuf> {
        match self.manifest.as_ref()? {
            Manifest::On(is_on) => is_on.then(|| ".vite/manifest.json".into()),
            Manifest::File(file) => Some(file.clone()),
        }
    }
}
