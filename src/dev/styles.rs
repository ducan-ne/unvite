//! The stylesheets of the dev server. Each is a module, which puts it in the page and takes its
//! updates.

use std::{borrow::Cow, sync::Arc};

use rolldown_common::{ModuleType, side_effects::HookSideEffects};
use rolldown_error::{BuildDiagnostic, CausedPlugin};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};
use serde_json::json;

use super::client::CLIENT;
use crate::css::{self, Sheet};

/// The code of a page after the app, with the plugin `stylex`. As a module of its own, it could end
/// up in a chunk that runs before the app.
pub const STYLEX: &str = include_str!("../../assets/dev/stylex.js");

#[derive(Debug)]
pub struct StylesPlugin {
    pub compiler: Arc<css::Compiler>,
    /// The URL of the client.
    pub client: String,
}

fn module(id: &str, sheet: &Sheet) -> String {
    let (id, css) = (json!(id), json!(sheet.css));
    // A change can give a CSS module other names, so the modules that import it take the update.
    let end =
        sheet.names.as_deref().map_or("import.meta.hot.accept();".into(), oj_css::css_modules_esm);
    format!(
        "import {{ updateStyle, removeStyle }} from \"{CLIENT}\";\n\
         updateStyle({id}, {css});\n\
         import.meta.hot.prune(() => removeStyle({id}));\n\
         {end}\n"
    )
}

impl Plugin for StylesPlugin {
    fn name(&self) -> Cow<'static, str> {
        "styles".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        // The page has the client before the app.
        Ok((args.specifier == CLIENT).then(|| HookResolveIdOutput {
            id: self.client.clone().into(),
            external: Some(true.into()),
            ..Default::default()
        }))
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if !css::is_stylesheet(args.id) {
            return Ok(None);
        }
        // Rolldown shows the message of its own type only.
        let sheet = self
            .compiler
            .compile(&ctx, args.id)
            .map_err(|e| BuildDiagnostic::plugin_error(CausedPlugin::new(self.name()), e))?;
        Ok(Some(HookLoadOutput {
            code: module(args.id, &sheet).into(),
            side_effects: Some(HookSideEffects::NoTreeshake),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }
}
