//! The `transform` hook as a Rolldown plugin.

use std::{borrow::Cow, path::Path, sync::Arc};

use mlua::{Error, Function, LuaString, Result, Table};
use rolldown_common::ModuleType;
use rolldown_plugin::{
    HookTransformArgs, HookTransformOutput, HookTransformOutputMap, HookTransformReturn, HookUsage,
    Plugin, SharedTransformPluginContext,
};
use string_wizard::{Hires, MagicString, SourceMapOptions};

use super::{LuaPlugin, api, code::Code};
use crate::{
    assets,
    files::{self, Files, Location},
};

/// The plugin, and where its files go.
pub struct Transform(pub Arc<LuaPlugin>, pub Arc<Files>);

impl std::fmt::Debug for Transform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.path)
    }
}

impl Transform {
    fn matches(&self, path: &str, code: &str) -> bool {
        self.0.filter.as_ref().is_some_and(|filter| {
            !path.starts_with('\0')
                && filter.path.is_match(path)
                && filter.contains.as_ref().is_none_or(|text| code.contains(text))
        })
    }
}

fn output(mut code: Code) -> Result<Option<HookTransformOutput>> {
    code.sorted_edits()?;
    let wizard = || -> std::result::Result<Option<HookTransformOutput>, String> {
        let mut output = MagicString::new(&code.source);
        for edit in &code.edits {
            let position = |at: usize| u32::try_from(at).map_err(|e| e.to_string());
            output.update(position(edit.start)?, position(edit.end)?, edit.text.as_str())?;
        }
        if !code.start.is_empty() {
            output.prepend(code.start.as_str());
        }
        if !code.end.is_empty() {
            output.append(code.end.as_str());
        }
        if !output.has_changed() {
            return Ok(None);
        }
        let map =
            output.source_map(SourceMapOptions { hires: Hires::Boundary, ..Default::default() });
        Ok(Some(HookTransformOutput {
            code: Some(output.to_string()),
            map: HookTransformOutputMap::Sourcemap(Box::new(map)),
            ..Default::default()
        }))
    };
    wizard().map_err(Error::runtime)
}

impl Plugin for Transform {
    fn name(&self) -> Cow<'static, str> {
        self.0.path.clone().into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Transform
    }

    async fn transform(
        &self,
        rolldown: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let path = args.id.split('?').next().unwrap_or(args.id);
        if assets::is_value(args.id) || !self.matches(path, args.code) {
            return Ok(None);
        }
        self.0.with_state(&format!("transform of {path}"), |state, ctx| {
            // The dev server runs the hook again when a file that it reads changes.
            let watcher = Arc::clone(&rolldown);
            let seen = move |file: &Path| watcher.add_watch_file(&file.display().to_string());
            ctx.set("read", api::read(&state.lua, self.0.project.root.clone(), seen)?)?;
            let base = self.1.base.clone();
            ctx.set(
                "emit",
                state.lua.create_function(move |_, (name, text): (String, LuaString)| {
                    let location =
                        files::emit(&rolldown.inner, name, text.as_bytes().to_vec(), None);
                    Ok(match location.map_err(|e| Error::runtime(e.to_string()))? {
                        Location::Code(url) => url,
                        Location::File { name, .. } => base.url(&name, ""),
                    })
                })?,
            )?;
            let run: Function = state.hooks.get::<Table>("transform")?.get("run")?;
            let code = state.lua.create_userdata(Code::new(args.code.to_string()))?;
            run.call::<()>((ctx, &code, path))?;
            let mut output = output(code.take::<Code>()?)?;
            // A file that Rolldown does not know, such as YAML, is JavaScript now.
            if let (Some(output), ModuleType::Custom(_)) = (&mut output, args.module_type) {
                output.module_type = Some(ModuleType::Js);
            }
            Ok(output)
        })
    }
}
