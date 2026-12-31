//! TanStack Router: the route tree, and a lazy chunk for the component of each route. Both are
//! oj's ports of `@tanstack/router-generator` and `@tanstack/router-plugin`.

use std::{
    borrow::Cow,
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Result, anyhow};
use oj_compiler::route_split::{
    self, Module, decode_split_ident, is_shared_id, split_module, split_query_of,
};
use oxc::{
    allocator::Allocator,
    ast::ast::{Argument, CallExpression, Expression, ObjectPropertyKind},
    ast_visit::{Visit, walk},
    parser::Parser,
    span::SourceType,
};
use rolldown_common::ModuleType;
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage,
    Plugin, PluginContext, SharedLoadPluginContext, SharedTransformPluginContext,
};

use crate::target::Side;

pub struct RouteTree {
    /// The folder of the routes.
    folder: PathBuf,
    /// The file of the tree.
    pub file: PathBuf,
    pub output: oj_route_tree::Output,
}

fn config(root: &Path) -> Result<oj_route_tree::Config> {
    Ok(oj_route_tree::Config::load(&Default::default(), &root.display().to_string())?)
}

impl RouteTree {
    /// Generates the route tree, and writes it only when it changes. tsr.config.json has the
    /// options. `footer` goes to the end of the file.
    pub fn generate(root: &Path, footer: Vec<String>) -> Result<Self> {
        let mut config = config(root)?;
        config.route_tree_file_footer.extend(footer);
        let root = root.display().to_string();
        let output = oj_route_tree::generate(&root, &config).map_err(|e| anyhow!("{e}"))?;
        let files = output
            .route_files
            .iter()
            .map(|(path, code)| (path, code))
            .chain([(&config.generated_route_tree, &output.route_tree)]);
        for (path, code) in files {
            if fs::read_to_string(path).ok().as_ref() != Some(code) {
                fs::write(path, code)?;
            }
        }
        let (folder, file): (PathBuf, PathBuf) =
            (config.routes_directory.into(), config.generated_route_tree.into());
        Ok(Self { folder, file, output })
    }
}

impl RouteTree {
    /// The files of the routes that only the browser renders: `ssr` is `false` in them, or in a
    /// route around them.
    fn browser_only(&self) -> Result<HashSet<PathBuf>> {
        let manifest = self.output.manifest();
        let mut found = HashSet::new();
        let mut queue = vec![("__root__".to_string(), false)];
        while let Some((name, is_in_one)) = queue.pop() {
            let route = &manifest["routes"][&name];
            let mut is_one = is_in_one;
            if let Some(path) = route["filePath"].as_str() {
                let path = PathBuf::from(path);
                is_one = is_one || (path.is_file() && has_no_ssr(&fs::read_to_string(&path)?));
                if is_one && name != "__root__" {
                    found.insert(path);
                }
            }
            let children = route["children"].as_array().into_iter().flatten();
            queue.extend(children.filter_map(|child| Some((child.as_str()?.into(), is_one))));
        }
        Ok(found)
    }
}

/// Whether the options of the route in `code` have `ssr: false`.
fn has_no_ssr(code: &str) -> bool {
    struct Finder(bool);
    impl<'a> Visit<'a> for Finder {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            // createFileRoute("/path")({ … })
            let is_route = matches!(&call.callee, Expression::CallExpression(route)
                if route.callee.get_identifier_reference().is_some_and(|it| it.name == "createFileRoute"));
            if is_route && let Some(Argument::ObjectExpression(options)) = call.arguments.first() {
                self.0 |= options.properties.iter().any(|property| {
                    matches!(property, ObjectPropertyKind::ObjectProperty(property)
                        if property.key.is_specific_static_name("ssr")
                            && matches!(&property.value, Expression::BooleanLiteral(it) if !it.value))
                });
            }
            walk::walk_call_expression(self, call);
        }
    }
    if !code.contains("ssr") {
        return false;
    }
    let allocator = Allocator::default();
    let program = Parser::new(&allocator, code, SourceType::tsx()).parse().program;
    let mut finder = Finder(false);
    finder.visit_program(&program);
    finder.0
}

/// The code of a module that is a part of `id`'s file.
pub fn load_part(id: &str) -> Result<HookLoadOutput> {
    let file = id.split('?').next().unwrap_or(id);
    let is_typescript = [".ts", ".mts", ".cts"].iter().any(|end| file.ends_with(end));
    Ok(HookLoadOutput {
        code: fs::read_to_string(file)?.into(),
        module_type: Some(if is_typescript { ModuleType::Ts } else { ModuleType::Tsx }),
        ..Default::default()
    })
}

fn is_split(id: &str) -> bool {
    split_query_of(id).is_some() || is_shared_id(id)
}

#[derive(Debug)]
pub struct RoutesPlugin {
    side: route_split::Side,
    routes: PathBuf,
    is_dev: bool,
    /// The files with components that this side never renders.
    not_rendered: HashSet<PathBuf>,
}

impl RoutesPlugin {
    pub fn new(side: Side, tree: &RouteTree) -> Result<Self> {
        let (side, not_rendered) = match side {
            Side::Client | Side::Script | Side::Worker => {
                (route_split::Side::Client, HashSet::new())
            }
            Side::Server => (route_split::Side::Server, tree.browser_only()?),
        };
        Ok(Self { side, routes: tree.folder.clone(), is_dev: false, not_rendered })
    }

    /// The plugin of the dev server, which updates the tree itself.
    pub fn dev(root: &Path) -> Result<Self> {
        Ok(Self {
            side: route_split::Side::Client,
            routes: folder(root)?,
            is_dev: true,
            not_rendered: HashSet::new(),
        })
    }
}

/// The folder of the routes.
pub fn folder(root: &Path) -> Result<PathBuf> {
    Ok(config(root)?.routes_directory.into())
}

/// The file of the route tree.
pub fn tree_file(root: &Path) -> Result<PathBuf> {
    Ok(config(root)?.generated_route_tree.into())
}

impl Plugin for RoutesPlugin {
    fn name(&self) -> Cow<'static, str> {
        "routes".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::Transform
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        if !is_split(args.specifier) {
            return Ok(None);
        }
        let importer = args.importer.unwrap_or_default();
        let dir = Path::new(importer).parent().unwrap_or(&self.routes);
        // `join` keeps an absolute specifier as it is.
        let id = dir.join(args.specifier.trim_start_matches("./"));
        Ok(Some(HookResolveIdOutput::from_id(id.display().to_string())))
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if !is_split(args.id) {
            return Ok(None);
        }
        let mut part = load_part(args.id)?;
        let file = args.id.split('?').next().unwrap_or(args.id);
        // The id of a part is not a file that the dev server would watch.
        ctx.add_watch_file(file);
        if split_query_of(args.id).is_some() && self.not_rendered.contains(Path::new(file)) {
            let names = split_query_of(args.id).map(decode_split_ident).unwrap_or_default();
            let exports: Vec<_> = names
                .iter()
                .map(|name| format!("export const {} = undefined", name.key()))
                .collect();
            part.code = exports.join("\n").into();
        }
        Ok(Some(part))
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        if !Path::new(args.id).starts_with(&self.routes) {
            return Ok(None);
        }
        let module = Module { side: self.side, dev: self.is_dev, is_route: true, groupings: None };
        let code =
            split_module(args.code, args.id, module).map_err(|e| anyhow!("{}: {e}", args.id))?;
        Ok(code.map(|code| HookTransformOutput { code: Some(code), ..Default::default() }))
    }
}
