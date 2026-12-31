//! MDX: a page becomes a React component, with its frontmatter and its headings.

mod highlight;
mod page;

use std::{borrow::Cow, fs, sync::Arc};

use anyhow::Context;
pub use highlight::Highlighter;
use page::Page;
use rolldown_common::ModuleType;
use rolldown_error::{BuildDiagnostic, CausedPlugin};
use rolldown_plugin::{
    HookBuildEndArgs, HookLoadArgs, HookLoadOutput, HookLoadReturn, HookNoopReturn,
    HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage, Plugin, PluginContext,
    SharedLoadPluginContext, SharedTransformPluginContext,
};

const EXTENSION: &str = ".mdx";
type MakeModule = fn(&Page) -> String;

/// The modules of a page without its component. The bundler cannot split one module, so what a
/// search needs is not in the one that a list of pages needs.
const PARTS: [(&str, MakeModule); 2] = [("?meta", Page::meta), ("?sections", Page::search)];

#[derive(Debug)]
pub struct MdxPlugin {
    highlighter: Arc<Highlighter>,
}

impl MdxPlugin {
    pub fn new(highlighter: Arc<Highlighter>) -> Self {
        Self { highlighter }
    }
}

/// The file of a page and what makes the module of its part.
fn part_of(id: &str) -> Option<(&str, MakeModule)> {
    PARTS
        .into_iter()
        .find_map(|(query, make)| Some((id.strip_suffix(query)?, make)))
        .filter(|(file, _)| file.ends_with(EXTENSION))
}

impl Plugin for MdxPlugin {
    fn name(&self) -> Cow<'static, str> {
        "mdx".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Load | HookUsage::Transform | HookUsage::BuildEnd
    }

    async fn build_end(
        &self,
        _ctx: &PluginContext,
        _args: Option<&HookBuildEndArgs<'_>>,
    ) -> HookNoopReturn {
        self.highlighter.release();
        Ok(())
    }

    /// Rolldown looks for a file with the query in its name.
    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let Some((file, _)) = part_of(args.id) else {
            return Ok(None);
        };
        Ok(Some(HookLoadOutput { code: fs::read_to_string(file)?.into(), ..Default::default() }))
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let part = part_of(args.id);
        let file = part.map_or(args.id, |(file, _)| file);
        if !file.ends_with(EXTENSION) {
            return Ok(None);
        }
        let compile = || {
            let page = Page::parse(args.code)?;
            match part {
                Some((_, make)) => Ok(make(&page)),
                None => page.component(&self.highlighter),
            }
        };
        // Rolldown shows the message of its own type only.
        let code = compile().with_context(|| file.to_string()).map_err(|e| {
            BuildDiagnostic::plugin_error(CausedPlugin::new(self.name()), anyhow::anyhow!("{e:#}"))
        })?;
        Ok(Some(HookTransformOutput {
            code: Some(code),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }
}
