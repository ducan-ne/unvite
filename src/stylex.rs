//! StyleX, by the crates of `@stylexswc/rs-compiler`: a plugin that compiles the calls in each file,
//! and the one stylesheet with the rules of all of them.

use std::{
    borrow::Cow,
    collections::BTreeMap,
    panic::{self, AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    process,
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Result, anyhow};
use regex::Regex;
use rolldown_common::ModuleType;
use rolldown_plugin::{
    __inner::SharedPluginable, HookTransformArgs, HookTransformOutput, HookTransformOutputMap,
    HookTransformReturn, HookUsage, Plugin, SharedTransformPluginContext,
};
use rolldown_sourcemap::sourcemap_from_json;
use serde_json::Value;
use stylex_js::value::JsValue;
use stylex_macros::stylex_error::{
    SuppressPanicStderr, format_panic_message, is_panic_stderr_suppressed,
};
use stylex_structures::{
    plugin_pass::PluginPass,
    stylex_options::{ModuleResolution, StyleXOptionsParams},
};
use stylex_stylesheet::process::{ProcessStylexRulesConfig, Rule, RuleStyle, process_stylex_rules};
use stylex_transform::StyleXTransform;
use stylex_types::enums::data_structures::injectable_style::InjectableStyleBaseKind;
use stylex_utils::{collections::Aliases, swc::syntax_for_file};
use swc_compiler_base::{PrintArgs, SourceMapsConfig, print};
use swc_core::{
    common::{
        FileName, GLOBALS, Globals, Mark, SourceMap,
        comments::{Comments, SingleThreadedComments},
    },
    ecma::{
        ast::EsVersion,
        transforms::{
            base::{fixer::fixer, hygiene::hygiene, resolver},
            typescript::{Config, typescript},
        },
        visit::visit_mut_pass,
    },
};
use swc_ecma_parser::{Parser, StringInput, lexer::Lexer};

use crate::{assets, solid::SCRIPTS, target::Command};

const PACKAGE: &str = "@stylexjs/stylex";

/// The compiler reports an error by a panic. Any other one ends the program.
pub fn set_panic_hook() {
    let show = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if !is_panic_stderr_suppressed() {
            show(info);
            process::abort();
        }
    }));
}

/// The rules of the files of a build, by file.
#[derive(Debug, Default)]
pub struct Rules {
    files: Mutex<BTreeMap<String, Vec<Rule>>>,
    /// Whether a file changed them since the last [`Rules::changed_css`].
    has_changed: AtomicBool,
}

impl Rules {
    /// The stylesheet with all of them. Their order is a part of what they mean.
    pub fn css(&self) -> Result<String> {
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let rules: Vec<_> = files.values().flatten().cloned().collect();
        process_stylex_rules(&rules, &ProcessStylexRulesConfig::default())
            .map_err(|e| anyhow!("StyleX: {e}"))
    }

    /// The stylesheet if it is not that of the last time.
    pub fn changed_css(&self) -> Option<Result<String>> {
        self.has_changed.swap(false, Ordering::Relaxed).then(|| self.css())
    }

    fn set(&self, id: &str, rules: Vec<Rule>) {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let old = if rules.is_empty() {
            files.remove(id)
        } else {
            files.insert(id.to_string(), rules.clone())
        };
        if old.unwrap_or_default() != rules {
            self.has_changed.store(true, Ordering::Relaxed);
        }
    }
}

/// The code of a file, its sourcemap in JSON, and its rules.
struct Compiled {
    code: String,
    map: Option<String>,
    rules: Vec<Rule>,
}

#[derive(Debug)]
pub struct StylexPlugin {
    root: PathBuf,
    is_dev: bool,
    rules: Arc<Rules>,
}

/// The plugin of a build, and the rules that it finds.
pub fn plugin(root: &Path, command: Command) -> (SharedPluginable, Arc<Rules>) {
    let rules = Arc::new(Rules::default());
    let plugin = StylexPlugin {
        root: root.to_path_buf(),
        is_dev: command == Command::Dev,
        rules: Arc::clone(&rules),
    };
    (StylexPlugin::new_shared(plugin), rules)
}

fn handles(id: &str, file: &str, code: &str) -> bool {
    let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension);
    SCRIPTS.contains(&extension)
        && code.contains(PACKAGE)
        && !assets::is_value(id)
        && !file.contains("/node_modules/@stylexjs/")
}

/// The files with variables that the code imports by another name than a relative path.
fn themes(code: &str) -> impl Iterator<Item = &str> {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\bfrom\s*["']([^."'][^"']*\.stylex(?:\.\w+)?)["']"#).expect("a valid pattern")
    });
    IMPORT.captures_iter(code).filter_map(|found| Some(found.get(1)?.as_str()))
}

/// The value of a constant, which the compiler gives in JSON.
fn constant(json: &str) -> JsValue {
    match serde_json::from_str(json) {
        Ok(Value::String(text)) => text.into(),
        Ok(Value::Number(number)) => number.as_f64().map_or(JsValue::Null, JsValue::from),
        Ok(Value::Bool(is_on)) => is_on.into(),
        Ok(Value::Null) => JsValue::Null,
        // No stylesheet can have an object.
        _ => json.into(),
    }
}

fn style_of(style: &InjectableStyleBaseKind) -> RuleStyle {
    let rtl = |text: &Option<String>| text.clone().map_or(JsValue::Null, JsValue::from);
    match style {
        InjectableStyleBaseKind::Regular(style) => {
            RuleStyle { ltr: style.ltr.clone().into(), rtl: rtl(&style.rtl), ..Default::default() }
        }
        InjectableStyleBaseKind::Const(style) => RuleStyle {
            ltr: style.ltr.clone().into(),
            rtl: rtl(&style.rtl),
            const_key: style.const_key.clone().into(),
            const_val: constant(&style.const_value),
        },
    }
}

impl StylexPlugin {
    fn compile(&self, file: &str, code: &str, aliases: Aliases, has_map: bool) -> Result<Compiled> {
        let _quiet = SuppressPanicStderr::new();
        catch_unwind(AssertUnwindSafe(|| self.run(file, code, aliases, has_map)))
            .unwrap_or_else(|error| Err(anyhow!(format_panic_message(&error))))
    }

    /// As `transform` of `@stylexswc/rs-compiler`. The JSX stays.
    fn run(&self, file: &str, code: &str, aliases: Aliases, has_map: bool) -> Result<Compiled> {
        let path = Path::new(file);
        let sources: Arc<SourceMap> = Arc::default();
        let filename = FileName::Real(path.into());
        let source = sources.new_source_file(filename.clone().into(), code.to_string());
        let comments = SingleThreadedComments::default();
        let lexer = Lexer::new(
            syntax_for_file(path),
            EsVersion::latest(),
            StringInput::from(&*source),
            Some(&comments as &dyn Comments),
        );
        let program = Parser::new_from(lexer)
            .parse_program()
            .map_err(|e| anyhow!("{file}: {}", e.kind().msg()))?;
        let mut options = StyleXOptionsParams {
            dev: Some(self.is_dev),
            aliases: Some(aliases),
            unstable_module_resolution: Some(ModuleResolution::common_js(Some(
                self.root.display().to_string(),
            ))),
            ..Default::default()
        };
        GLOBALS.set(&Globals::default(), || {
            let (unresolved, top_level) = (Mark::new(), Mark::new());
            let mut stylex =
                StyleXTransform::new(&comments, PluginPass { cwd: None, filename }, &mut options);
            stylex.state.set_input_source_file(Arc::clone(&source));
            let types = Config {
                // Only in TypeScript can an import that no value uses be a type.
                verbatim_module_syntax: !file.ends_with("ts") && !file.ends_with("tsx"),
                ..Default::default()
            };
            let program = program
                .apply(resolver(unresolved, top_level, true))
                .apply(typescript(types, unresolved, top_level))
                .apply(&mut visit_mut_pass(&mut stylex))
                .apply(hygiene())
                .apply(&mut fixer(None));
            let found = stylex.state.metadata().values().flatten();
            let rules = found
                .map(|rule| {
                    let style = style_of(rule.get_style());
                    Rule::new(rule.get_class_name().into(), style, *rule.get_priority())
                })
                .collect();
            drop(stylex);
            let arguments = PrintArgs {
                source_map: SourceMapsConfig::Bool(has_map),
                inline_sources_content: true,
                emit_source_map_columns: true,
                comments: Some(&comments),
                ..Default::default()
            };
            let output = print(sources, &program, arguments)?;
            Ok(Compiled { code: output.code, map: output.map, rules })
        })
    }
}

impl Plugin for StylexPlugin {
    fn name(&self) -> Cow<'static, str> {
        "stylex".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Transform
    }

    async fn transform(
        &self,
        ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let file = args.id.split('?').next().unwrap_or(args.id);
        let handles = handles(args.id, file, args.code);
        if !handles {
            // The file could have had some before a change.
            self.rules.set(args.id, Vec::new());
            return Ok(None);
        }
        // The name of a variable has the path of its file in it, so the compiler looks for the file.
        let mut aliases = Aliases::default();
        for theme in themes(args.code) {
            if let Ok(resolved) = ctx.resolve(theme, Some(args.id), None).await? {
                aliases.insert(theme.to_string(), vec![resolved.id.to_string()]);
            }
        }
        let has_map = ctx.options().sourcemap.is_some();
        let Compiled { code, map, rules } = self.compile(file, args.code, aliases, has_map)?;
        self.rules.set(args.id, rules);
        let map = map.as_deref().and_then(sourcemap_from_json);
        Ok(Some(HookTransformOutput {
            code: Some(code),
            map: map.map_or(HookTransformOutputMap::Null, Into::into),
            // The types are gone. In a file of TypeScript, Rolldown would drop the import of the
            // variables, which the code has no use for now.
            module_type: Some(if file.ends_with('x') { ModuleType::Jsx } else { ModuleType::Js }),
            ..Default::default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(code: &str) -> Result<Compiled> {
        let plugin = StylexPlugin { root: "/app".into(), is_dev: false, rules: Arc::default() };
        plugin.compile("/app/src/a.tsx", code, Aliases::default(), true)
    }

    #[test]
    fn the_calls_become_names_and_rules() {
        let code = "import * as stylex from '@stylexjs/stylex';
            type Props = { a: string };
            const styles = stylex.create({ a: { color: 'red', ':hover': { color: 'blue' } } });
            export const A = (props: Props) => <b {...stylex.props(styles.a)}>{props.a}</b>;";
        let compiled = compile(code).unwrap();
        assert!(compiled.code.contains("<b className=\"") || compiled.code.contains("<b {..."));
        assert!(!compiled.code.contains("stylex.create") && !compiled.code.contains("Props"));
        assert!(compiled.map.is_some());
        let rules = Rules::default();
        rules.set("a", compiled.rules.clone());
        assert!(rules.changed_css().is_some());
        rules.set("a", compiled.rules);
        assert!(rules.changed_css().is_none());
        let css = rules.css().unwrap();
        assert!(
            css.contains("{color:red}") && css.contains(":hover") && css.contains("{color:blue}")
        );
    }

    #[test]
    fn an_error_names_the_file() {
        let code = "import * as stylex from '@stylexjs/stylex'; stylex.create({ a: {} });";
        let error = compile(code).err().unwrap().to_string();
        assert!(error.contains("[StyleX]") && error.contains("/app/src/a.tsx"), "{error}");
        let error = compile("import '@stylexjs/stylex'; const").err().unwrap().to_string();
        assert!(error.starts_with("/app/src/a.tsx: "), "{error}");
    }

    #[test]
    fn imports_of_variables() {
        let code = "import { a } from '@/a.stylex'\nimport { b } from \"pkg/b.stylex.js\"
            import { c } from './c.stylex'\nimport d from 'd'";
        assert_eq!(themes(code).collect::<Vec<_>>(), ["@/a.stylex", "pkg/b.stylex.js"]);
    }
}
