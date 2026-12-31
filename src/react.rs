//! The React Compiler (oxc's Rust port), on Rolldown's own AST: no second parse or print.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use anyhow::bail;
use oxc::semantic::SemanticBuilder;
use oxc_react_compiler::{
    CompileResult, FunctionCompilationOutcomeKind, PluginOptions, compile_with_outcomes,
};
use rolldown_plugin::{
    HookTransformAstArgs, HookTransformAstReturn, HookUsage, Plugin, PluginContext,
};

use crate::plugins::ReactCompiler;

#[derive(Debug, Default)]
pub struct Report(AtomicUsize);

impl Report {
    pub fn memoized(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug)]
pub struct ReactCompilerPlugin {
    /// None: all the files of the app.
    include: Option<Vec<PathBuf>>,
    exclude: Vec<PathBuf>,
    report: Arc<Report>,
}

impl ReactCompilerPlugin {
    pub fn new(config: &ReactCompiler, report: Arc<Report>) -> Self {
        Self { include: config.include.clone(), exclude: config.exclude.clone(), report }
    }

    fn compiles(&self, id: &str) -> bool {
        let file = id.split('?').next().unwrap_or(id);
        let within =
            |folders: &[PathBuf]| folders.iter().any(|folder| Path::new(file).starts_with(folder));
        (file.ends_with(".tsx") || file.ends_with(".jsx"))
            && !file.contains("/node_modules/")
            && self.include.as_deref().is_none_or(within)
            && !within(&self.exclude)
    }
}

impl Plugin for ReactCompilerPlugin {
    fn name(&self) -> Cow<'static, str> {
        "react-compiler".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::TransformAst
    }

    async fn transform_ast(
        &self,
        _ctx: &PluginContext,
        mut args: HookTransformAstArgs<'_>,
    ) -> HookTransformAstReturn {
        if !self.compiles(args.id) {
            return Ok(args.ast);
        }
        let mut outcomes = Vec::new();
        // SAFETY: The compiler builds its nodes with the allocator of the program.
        let result = unsafe { args.ast.program_cell_mut() }.with_mut(|fields| {
            let result = {
                let semantic =
                    SemanticBuilder::new().with_build_nodes(true).build(fields.program).semantic;
                compile_with_outcomes(
                    fields.program,
                    &semantic,
                    fields.allocator,
                    PluginOptions::default(),
                    &mut outcomes,
                )
            };
            match result {
                CompileResult::Success { output, .. } => {
                    if let Some(output) = output {
                        output.transform(fields.program);
                    }
                    Ok(())
                }
                CompileResult::Fatal { diagnostics } => Err(format!("{diagnostics:?}")),
            }
        });
        if let Err(error) = result {
            bail!("the React Compiler failed on {}: {error}", args.id);
        }
        let memoized =
            outcomes.iter().filter(|o| o.kind == FunctionCompilationOutcomeKind::Compiled).count();
        self.report.0.fetch_add(memoized, Ordering::Relaxed);
        Ok(args.ast)
    }
}
