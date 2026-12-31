//! React Refresh: a change of a component keeps the state of the page. Rolldown marks the
//! components, and the code here makes each file with one take its own updates.

use std::borrow::Cow;

use oxc::{
    allocator::Allocator,
    ast::ast::{
        Argument, Declaration, ExportDefaultDeclarationKind, Expression, Program, Statement,
        VariableDeclaration,
    },
    parser::Parser,
    span::SourceType,
};
use rolldown_common::{ModuleType, side_effects::HookSideEffects};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookTransformArgs, HookTransformOutput, HookTransformOutputMap,
    HookTransformReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
    SharedTransformPluginContext,
};
use serde_json::json;

use super::client::{REFRESH, REFRESH_CODE};

/// Runs before the app: React has to find the hook when it starts.
const PREAMBLE: &str = "/@react-refresh/preamble";
/// The code of a page before all else.
pub const FIRST: &str = "import \"/@react-refresh/preamble\";\n";

#[derive(Debug)]
pub struct RefreshPlugin;

fn is_component(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_uppercase())
}

/// Whether a value can be a component: a function, or one that a function such as `memo` wraps.
fn makes_component(value: &Expression<'_>) -> bool {
    match value {
        Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_)
        | Expression::ClassExpression(_)
        | Expression::TaggedTemplateExpression(_) => true,
        Expression::CallExpression(call) => call.arguments.iter().any(|argument| match argument {
            Argument::Identifier(name) => is_component(&name.name),
            argument => argument.as_expression().is_some_and(makes_component),
        }),
        _ => false,
    }
}

/// Whether a component is at the top of the file.
fn has_component(program: &Program<'_>) -> bool {
    let in_variable = |variable: &VariableDeclaration<'_>| {
        variable.declarations.iter().any(|variable| {
            variable.id.get_identifier_name().is_some_and(|name| is_component(&name))
                && variable.init.as_ref().is_some_and(makes_component)
        })
    };
    let in_declaration = |declaration: &Declaration<'_>| match declaration {
        Declaration::FunctionDeclaration(function) => {
            function.name().is_some_and(|name| is_component(&name))
        }
        Declaration::ClassDeclaration(class) => class.heritage.is_some(),
        Declaration::VariableDeclaration(variable) => in_variable(variable),
        _ => false,
    };
    program.body.iter().any(|statement| match statement {
        Statement::ExportDeclaration(export) => in_declaration(&export.declaration),
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                function.name().is_some_and(|name| is_component(&name))
            }
            ExportDefaultDeclarationKind::ClassDeclaration(class) => class.heritage.is_some(),
            value => value.as_expression().is_some_and(|value| {
                matches!(value, Expression::CallExpression(_)) && makes_component(value)
            }),
        },
        statement => statement.as_declaration().is_some_and(in_declaration),
    })
}

/// The end of a file with components. It is that of `@vitejs/plugin-react`.
fn footer(id: &str) -> String {
    let id = json!(id);
    format!(
        r#"
import * as RefreshRuntime from "{REFRESH}";
import * as __unvite_exports from {id};
if (import.meta.hot && !(typeof WorkerGlobalScope !== "undefined" && self instanceof WorkerGlobalScope)) {{
  const currentExports = __unvite_exports;
  queueMicrotask(() => {{
    RefreshRuntime.registerExportsForReactRefresh({id}, currentExports);
    import.meta.hot.accept((nextExports) => {{
      if (!nextExports) return;
      const invalidateMessage = RefreshRuntime.validateRefreshBoundaryAndEnqueueUpdate({id}, currentExports, nextExports);
      if (invalidateMessage) import.meta.hot.invalidate(invalidateMessage);
    }});
  }});
}}
function $RefreshReg$(type, id) {{ return RefreshRuntime.register(type, {id} + " " + id); }}
function $RefreshSig$() {{ return RefreshRuntime.createSignatureFunctionForTransform(); }}
"#
    )
}

impl Plugin for RefreshPlugin {
    fn name(&self) -> Cow<'static, str> {
        "react-refresh".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::Transform
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok([REFRESH, PREAMBLE]
            .contains(&args.specifier)
            .then(|| HookResolveIdOutput::from_id(args.specifier)))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let code = match args.id {
            REFRESH => REFRESH_CODE.to_string(),
            PREAMBLE => format!(
                "import {{ injectIntoGlobalHook }} from \"{REFRESH}\";\n\
                 injectIntoGlobalHook(window);\n\
                 window.$RefreshReg$ = () => {{}};\n\
                 window.$RefreshSig$ = () => (type) => type;\n"
            ),
            _ => return Ok(None),
        };
        Ok(Some(HookLoadOutput {
            code: code.into(),
            module_type: Some(ModuleType::Js),
            side_effects: Some(HookSideEffects::NoTreeshake),
            ..Default::default()
        }))
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let file = args.id.split('?').next().unwrap_or(args.id);
        if !file.ends_with(".tsx") && !file.ends_with(".jsx") || file.contains("/node_modules/") {
            return Ok(None);
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, args.code, SourceType::tsx()).parse();
        // Rolldown reports the errors of the code.
        if !has_component(&parsed.program) {
            return Ok(None);
        }
        Ok(Some(HookTransformOutput {
            code: Some(format!("{}{}", args.code, footer(args.id))),
            // The lines of the file stay where they are.
            map: HookTransformOutputMap::Null,
            ..Default::default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finds(code: &str) -> bool {
        let allocator = Allocator::default();
        has_component(&Parser::new(&allocator, code, SourceType::tsx()).parse().program)
    }

    #[test]
    fn components() {
        for code in [
            "function App() {}",
            "export function App() {}",
            "export default function App() {}",
            "export const App = () => <p />",
            "const App = memo(function () {})",
            "const App = memo(forwardRef((props, ref) => null))",
            "const App = observer(Inner)",
            "export default memo(() => null)",
            "class App extends React.Component {}",
            "const Button = styled.button`color: red`",
        ] {
            assert!(finds(code), "{code}");
        }
        for code in [
            "export const useName = () => 1",
            "export const COLORS = ['red']",
            "export const Context = createContext(null)",
            "export default () => <p />",
            "const make = () => { const App = () => null }",
            "class Store {}",
        ] {
            assert!(!finds(code), "{code}");
        }
    }
}
