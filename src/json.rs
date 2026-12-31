//! A JSON file as a module, made as Vite makes it. Rolldown can do it too, but only for a whole build:
//! in an update of the dev server its module has no exports. It also exports each key that is not a
//! name, which makes a large file larger.

use std::borrow::Cow;

use rolldown_common::ModuleType;
use rolldown_plugin::{
    HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage, Plugin,
    SharedTransformPluginContext,
};
use rolldown_plugin_utils::{data_to_esm, strip_bom};

#[derive(Debug)]
pub struct JsonPlugin;

impl Plugin for JsonPlugin {
    fn name(&self) -> Cow<'static, str> {
        // Rolldown takes "json" for `@rollup/plugin-json`, and warns.
        "json-module".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Transform
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        if *args.module_type != ModuleType::Json {
            return Ok(None);
        }
        let value = serde_json::from_str(strip_bom(args.code))?;
        Ok(Some(HookTransformOutput {
            code: Some(data_to_esm(&value, true)),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }
}
