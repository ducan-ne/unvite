//! `[css]`.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;

/// The options of stylesheets.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Css {
    /// The stylesheets with the name `*.module.css`, or `false` for no such stylesheets.
    pub modules: Option<Modules>,
    pub preprocessor_options: Preprocessors,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Modules {
    On(bool),
    Options(ModulesOptions),
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ModulesOptions {
    /// Whether the names of a stylesheet are its own. `local` by default.
    pub scope_behaviour: Option<Scope>,
    /// Regular expressions for the files whose names stay as they are.
    pub global_module_paths: Vec<String>,
    /// Exports the names of `:global(…)` too.
    pub export_globals: bool,
    /// The form of a name, such as `[name]__[local]___[hash:base64:5]`.
    pub generate_scoped_name: Option<String>,
    /// Goes into the hash of each name.
    pub hash_prefix: Option<String>,
    /// The form of a name in the code: `camelCase` adds one to it, and `camelCaseOnly` replaces it.
    pub locals_convention: Option<Convention>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Global,
    Local,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Convention {
    CamelCase,
    CamelCaseOnly,
    Dashes,
    DashesOnly,
}

impl Convention {
    pub fn name(self) -> &'static str {
        match self {
            Self::CamelCase => "camelCase",
            Self::CamelCaseOnly => "camelCaseOnly",
            Self::Dashes => "dashes",
            Self::DashesOnly => "dashesOnly",
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Preprocessors {
    pub scss: Sass,
    pub sass: Sass,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Sass {
    /// Code for the start of each stylesheet.
    pub additional_data: Option<String>,
    /// Folders for `@use` to look in.
    pub load_paths: Vec<PathBuf>,
}
