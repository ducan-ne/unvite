//! `build.rolldownOptions`: the options of Rolldown, with the names of its JavaScript library.

use std::borrow::Cow;

use anyhow::{Context, Result, anyhow, ensure};
use rolldown::BundlerOptions;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde_json::json;
use toml::{Table, Value};

/// The options that unvite sets, and what to write instead.
const OWN: &[(&str, &str)] = &[
    ("cwd", "it is the root of the app"),
    ("define", "write `define`"),
    ("input", "write `input`"),
    ("plugins", "write `plugins`"),
    ("resolve", "write `resolve`"),
    ("tsconfig", "write `tsconfig`"),
];
/// The same for those of `output`.
const OWN_OUTPUT: &[(&str, &str)] = &[
    ("cleanDir", "write `build.emptyOutDir`"),
    ("dir", "write `build.outDir`"),
    ("file", "write `build.outDir`"),
];
/// The same for those of `experimental`.
const OWN_EXPERIMENTAL: &[(&str, &str)] = &[
    ("cache", "the plugins of unvite cannot use it"),
    ("devMode", "it is for the dev server, which sets it"),
    ("incrementalBuild", "a build of unvite runs one time"),
    ("viteMode", "it is for Vite"),
];
/// The options that are in `output`. The Rust library has all of them in one place.
const OUTPUT: &[&str] = &[
    "assetFilenames",
    "banner",
    "chunkFilenames",
    "codeSplitting",
    "comments",
    "dynamicImportInCjs",
    "entryFilenames",
    "esModule",
    "exports",
    "extend",
    "externalLiveBindings",
    "footer",
    "format",
    "generatedCode",
    "globals",
    "hashCharacters",
    "intro",
    "keepNames",
    "legalComments",
    "minify",
    "minifyInternalExports",
    "name",
    "outro",
    "paths",
    "polyfillRequire",
    "postBanner",
    "postFooter",
    "preserveModules",
    "preserveModulesRoot",
    "sanitizeFilename",
    "sourcemap",
    "sourcemapBaseUrl",
    "sourcemapDebugIds",
    "sourcemapExcludeSources",
    "sourcemapFilenames",
    "sourcemapIgnoreList",
    "sourcemapPathTransform",
    "strict",
    "strictExecutionOrder",
    "topLevelVar",
    "virtualDirname",
];

/// Puts `own` over `options`. A table keeps what `own` does not have, all else is replaced.
pub fn merge(options: &mut Table, own: Table) {
    for (key, value) in own {
        match (options.get_mut(&key), value) {
            (Some(Value::Table(old)), Value::Table(new)) => merge(old, new),
            (_, value) => {
                options.insert(key, value);
            }
        }
    }
}

/// Whether the chunks import each other by names that an import map leads to their files.
pub fn has_import_map(options: &Table) -> bool {
    let map = options.get("experimental").and_then(|options| options.get("chunkImportMap"));
    map.is_some_and(|map| map.as_bool() != Some(false))
}

/// `experimental` has other forms in the JavaScript library.
fn translate_experimental(options: &mut Table) -> Result<()> {
    if let Some(order) = options.get_mut("chunkModulesOrder") {
        *order = match order.as_str() {
            Some("exec-order") => "execOrder".into(),
            Some("module-id") => "moduleId".into(),
            _ => return Err(anyhow!("`chunkModulesOrder` is \"exec-order\" or \"module-id\"")),
        };
    }
    match options.get_mut("chunkImportMap") {
        Some(Value::Boolean(false)) => {
            options.remove("chunkImportMap");
        }
        Some(map @ Value::Boolean(true)) => *map = Table::new().into(),
        Some(Value::Table(map)) => {
            ensure!(!map.contains_key("baseUrl"), "`chunkImportMap.baseUrl`: write `base`");
            if let Some(include @ Value::String(_)) = map.get_mut("include") {
                *include = vec![include.clone()].into();
            }
        }
        _ => {}
    }
    Ok(())
}

/// The options in the form of the Rust library.
pub fn flatten(options: &Table) -> Result<Table> {
    let refuse = |options: &Table, own: &[(&str, &str)]| {
        for (key, instead) in own {
            ensure!(!options.contains_key(*key), "`{key}`: {instead}");
        }
        Ok(())
    };
    refuse(options, OWN)?;
    let mut flat = options.clone();
    let output = match flat.remove("output") {
        Some(Value::Table(output)) => output,
        Some(_) => return Err(anyhow!("`output` is a table: a build has one output")),
        None => Table::new(),
    };
    refuse(&output, OWN_OUTPUT)?;
    for key in flat.keys() {
        let name = key.replace("FileNames", "Filenames");
        ensure!(!OUTPUT.contains(&&*name), "`{key}`: write `output.{key}`");
    }
    for (key, value) in output {
        let name = key.replace("FileNames", "Filenames");
        ensure!(OUTPUT.contains(&&*name), "`output` has no option `{key}`");
        flat.insert(name, value);
    }
    if let Some(Value::Table(experimental)) = flat.get_mut("experimental") {
        refuse(experimental, OWN_EXPERIMENTAL).context("`experimental`")?;
        translate_experimental(experimental)?;
    }
    Ok(flat)
}

/// Takes out of the flat options what is about the files of a build. The dev server writes none, and
/// its page has no other script with the modules that are `external`.
pub fn retain_for_dev(options: &mut Table) {
    options.retain(|name, _| name != "external" && !OUTPUT.contains(&name));
    if let Some(Value::Table(experimental)) = options.get_mut("experimental") {
        experimental.retain(|name, _| !["chunkImportMap", "onDemandWrapping"].contains(&name));
    }
}

pub fn parse(options: Table) -> Result<BundlerOptions> {
    options.try_into().map_err(|error: toml::de::Error| {
        // The list of the known names has all of Rolldown and nothing of unvite.
        let message = error.message().split(", expected one of").next().unwrap_or_default();
        anyhow!("{message}. `unvite --schema` has all the options")
    })
}

/// The schema of what `flatten` accepts.
pub struct Options;

impl JsonSchema for Options {
    fn schema_name() -> Cow<'static, str> {
        "RolldownOptions".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = BundlerOptions::json_schema(generator);
        // The generator has the type now.
        let experimental = generator.definitions_mut().get_mut("ExperimentalOptions");
        if let Some(options) =
            experimental.and_then(|schema| schema.pointer_mut("/properties")?.as_object_mut())
        {
            for (key, _) in OWN_EXPERIMENTAL {
                options.remove(*key);
            }
            options.insert(
                "chunkModulesOrder".into(),
                json!({ "type": "string", "enum": ["exec-order", "module-id"] }),
            );
            let include = json!({
                "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }]
            });
            let map = json!({
                "type": "object",
                "properties": { "fileName": { "type": "string" }, "include": include },
                "additionalProperties": false,
            });
            options
                .insert("chunkImportMap".into(), json!({ "anyOf": [{ "type": "boolean" }, map] }));
        }
        let Some(options) = schema.get_mut("properties").and_then(|value| value.as_object_mut())
        else {
            return schema;
        };
        for (key, _) in OWN.iter().chain(OWN_OUTPUT) {
            options.remove(*key);
        }
        let mut output = serde_json::Map::new();
        for name in OUTPUT {
            if let Some(option) = options.remove(*name) {
                output.insert(name.replace("Filenames", "FileNames"), option);
            }
        }
        options.insert(
            "output".into(),
            json!({ "type": "object", "properties": output, "additionalProperties": false }),
        );
        schema
    }
}
