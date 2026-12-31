//! The factories of Start (`createServerOnlyFn`, `createMiddleware`, …) that a module imports from
//! another module of the app.

use std::{collections::HashSet, fs};

use anyhow::Result;
use oj_compiler::env_fns::{
    ReExport, declares_start_instance, foreign_factory_imports, instance_imports, reexport_of,
};
use rolldown_common::ResolvedExternal;
use rolldown_plugin::SharedTransformPluginContext;

/// An import: its specifier and the name in that module.
type Import = (String, String);

/// Whether a module declares what an import asks for.
enum Declares {
    Yes,
    No,
    /// Another module does.
    Via(ReExport),
    /// It does if one of these imports is a factory of Start.
    If(Vec<Import>),
}

async fn resolve_file(
    ctx: &SharedTransformPluginContext,
    specifier: &str,
    importer: &str,
) -> Result<Option<String>> {
    let resolved = ctx.inner.resolve(specifier, Some(importer), None).await?;
    Ok(resolved.ok().and_then(|resolved| {
        let id = resolved.id.as_str();
        (!id.starts_with('\0') && matches!(resolved.external, ResolvedExternal::Bool(false)))
            .then(|| id.split('?').next().unwrap_or(id).to_string())
    }))
}

/// Those of `imports` that a module `declares`, directly or by the modules it exports again.
async fn declared(
    ctx: &SharedTransformPluginContext,
    imports: Vec<Import>,
    importer: &str,
    declares: impl Fn(&str, &str, &str) -> Declares,
) -> Result<Vec<Import>> {
    let mut found = Vec::new();
    for import in imports {
        let mut queue = vec![(import.0.clone(), import.1.clone(), importer.to_string())];
        let mut seen = HashSet::new();
        while let Some(step) = queue.pop() {
            if !seen.insert(step.clone()) {
                continue;
            }
            let (specifier, name, from) = step;
            let Some(path) = resolve_file(ctx, &specifier, &from).await? else { continue };
            let Ok(code) = fs::read_to_string(&path) else { continue };
            let is_found = match declares(&code, &path, &name) {
                Declares::Yes => true,
                Declares::If(factories) => {
                    !Box::pin(declared(ctx, factories, &path, is_factory)).await?.is_empty()
                }
                Declares::Via(ReExport::From { source, name }) => {
                    queue.push((source, name, path));
                    false
                }
                Declares::Via(ReExport::Stars(sources)) => {
                    queue
                        .extend(sources.into_iter().map(|from| (from, name.clone(), path.clone())));
                    false
                }
                Declares::Via(ReExport::TanStack) | Declares::No => false,
            };
            if is_found {
                found.push(import);
                break;
            }
        }
    }
    Ok(found)
}

fn is_factory(code: &str, path: &str, name: &str) -> Declares {
    match reexport_of(code, path, name) {
        Some(ReExport::TanStack) => Declares::Yes,
        Some(via) => Declares::Via(via),
        None => Declares::No,
    }
}

fn is_start_instance(code: &str, path: &str, name: &str) -> Declares {
    if declares_start_instance(code, path, name, &[]) {
        return Declares::Yes;
    }
    let mut factories = foreign_factory_imports(code, path);
    factories.retain(|(_, name)| name == "createStart");
    if !factories.is_empty() && declares_start_instance(code, path, name, &factories) {
        return Declares::If(factories);
    }
    match reexport_of(code, path, name) {
        Some(ReExport::TanStack) | None => Declares::No,
        Some(via) => Declares::Via(via),
    }
}

/// The imports of a factory from a module of the app that exports it again.
pub async fn reexported(
    ctx: &SharedTransformPluginContext,
    code: &str,
    file: &str,
    importer: &str,
) -> Result<Vec<Import>> {
    declared(ctx, foreign_factory_imports(code, file), importer, is_factory).await
}

/// The imports of the app's `createStart()`, whose `createMiddleware` is a factory too.
pub async fn start_instances(
    ctx: &SharedTransformPluginContext,
    code: &str,
    file: &str,
    importer: &str,
) -> Result<Vec<Import>> {
    declared(ctx, instance_imports(code, file), importer, is_start_instance).await
}
