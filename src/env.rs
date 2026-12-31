//! The build-time constants: `import.meta.env.*`, `process.env.NODE_ENV` and the ones of the app.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context, Result};
use rolldown_utils::indexmap::FxIndexMap;
use serde_json::{Map, Value, json};

use crate::target::{Command, Side};

/// The names of the files with variables. Later files win.
pub fn files(mode: &str) -> [String; 4] {
    [".env".into(), ".env.local".into(), format!(".env.{mode}"), format!(".env.{mode}.local")]
}

/// Where the variables of the code are from.
#[derive(Debug)]
pub struct Env {
    /// The folder with the files.
    pub folder: Option<PathBuf>,
    /// The start of the names that the code can read.
    pub prefixes: Vec<String>,
    pub mode: String,
    pub base: String,
    pub command: Command,
}

impl Env {
    /// `import.meta.env`.
    pub fn read(&self, side: Side) -> Result<Map<String, Value>> {
        let mut env = Map::from_iter([
            ("BASE_URL".to_string(), json!(self.base)),
            ("MODE".to_string(), json!(self.mode)),
            ("DEV".to_string(), json!(self.command == Command::Dev)),
            ("PROD".to_string(), json!(self.command == Command::Build)),
            ("SSR".to_string(), json!(side == Side::Server)),
        ]);
        let is_public = |name: &str| self.prefixes.iter().any(|prefix| name.starts_with(prefix));
        for file in files(&self.mode) {
            let Some(path) = self.folder.as_ref().map(|folder| folder.join(&file)) else { break };
            if !path.exists() {
                continue;
            }
            for entry in dotenvy::from_path_iter(&path)? {
                let (key, value) = entry.with_context(|| format!("{file} is not valid"))?;
                if is_public(&key) {
                    env.insert(key, json!(value));
                }
            }
        }
        // The environment wins over all the files, as in Vite.
        env.extend(
            std::env::vars()
                .filter(|(key, _)| is_public(key))
                .map(|(key, value)| (key, json!(value))),
        );
        Ok(env)
    }

    /// The constants of the code.
    pub fn defines(
        &self,
        side: Side,
        own: &BTreeMap<String, String>,
    ) -> Result<FxIndexMap<String, String>> {
        let env = self.read(side)?;
        let mut defines = FxIndexMap::default();
        for (key, value) in &env {
            defines.insert(format!("import.meta.env.{key}"), value.to_string());
        }
        defines.insert("import.meta.env".into(), Value::Object(env).to_string());
        // A worker starts again with its page.
        if self.command == Command::Build || side == Side::Worker {
            defines.insert("import.meta.hot".into(), "undefined".into());
        }
        let node_env = match self.command {
            Command::Dev => "\"development\"",
            Command::Build => "\"production\"",
        };
        defines.insert("process.env.NODE_ENV".into(), node_env.into());
        defines.extend(own.iter().map(|(key, value)| (key.clone(), value.clone())));
        Ok(defines)
    }
}

/// The constants of the runtime of TanStack Start.
pub fn start_defines() -> impl Iterator<Item = (String, String)> {
    [
        ("TSS_SERVER_FN_BASE", "\"/_serverFn/\""),
        ("TSS_ROUTER_BASEPATH", "\"\""),
        ("TSS_DEV_SERVER", "\"false\""),
        ("TSS_DEV_SSR_STYLES_ENABLED", "\"false\""),
        ("TSS_DEV_SSR_STYLES_BASEPATH", "\"/\""),
        ("TSS_INLINE_CSS_ENABLED", "\"false\""),
        ("TSS_DISABLE_CSRF_MIDDLEWARE_WARNING", "\"false\""),
    ]
    .into_iter()
    .flat_map(|(name, value)| {
        ["process.env", "import.meta.env"]
            .map(|object| (format!("{object}.{name}"), value.to_string()))
    })
}
