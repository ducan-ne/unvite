//! The HTML files of an app, as Vite reads them: the module scripts and the stylesheets of a page
//! go into the build, and so do the files that it names.

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, OnceLock},
};

use anyhow::{Context, Result, anyhow};
use arcstr::ArcStr;
use lol_html::{RewriteStrSettings, element, html_content::Element, rewrite_str, text};
use percent_encoding::percent_decode_str;
use regex::{Captures, Regex};
use rolldown::InputItem;
use rolldown_common::{ModuleType, Output, RollupRenderedChunk, side_effects::HookSideEffects};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookRenderChunkArgs, HookRenderChunkOutput,
    HookRenderChunkReturn, HookResolveIdArgs, HookResolveIdOutput, HookResolveIdReturn,
    HookTransformOutputMap, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};
use serde_json::{Map, Value, json};
use string_wizard::{Hires, MagicString, SourceMapOptions};
use sugar_path::SugarPath;

use crate::{
    build::Build,
    config::InputFile,
    css,
    files::{Files, Location},
    html,
    styles::{preload, with_imports},
};

/// Follows the path of a page in the id of the module that imports what the page loads.
const PAGE: &str = "?page";
/// The same for a script in the page itself. The number of the script follows.
const SCRIPT: &str = "?script=";
/// Stands for the URL of a file in the HTML. The number of the file and `__` follow.
const FILE: &str = "__UNVITE_FILE_";

/// The attributes that name a file, by element.
const FILE_ATTRIBUTES: &[(&str, &[&str])] = &[
    ("audio", &["src"]),
    ("embed", &["src"]),
    ("image", &["href", "xlink:href"]),
    ("img", &["src"]),
    ("input", &["src"]),
    ("link", &["href"]),
    ("meta", &["content"]),
    ("object", &["data"]),
    ("source", &["src"]),
    ("track", &["src"]),
    ("use", &["href", "xlink:href"]),
    ("video", &["src", "poster"]),
];
/// Those that have a list of files.
const LIST_ATTRIBUTES: &[(&str, &str)] =
    &[("img", "srcset"), ("link", "imagesrcset"), ("source", "srcset")];
/// What the name or the property of a `<meta>` with a file is.
const FILE_META: &[&str] = &[
    "msapplication-config",
    "msapplication-square150x150logo",
    "msapplication-square310x310logo",
    "msapplication-square70x70logo",
    "msapplication-tileimage",
    "msapplication-wide310x150logo",
    "og:audio",
    "og:audio:secure_url",
    "og:image",
    "og:image:secure_url",
    "og:image:url",
    "og:video",
    "og:video:secure_url",
    "twitter:image",
];
/// The links to files that a browser wants as files.
const FILE_LINKS: &[&str] = &["icon", "apple-touch-icon", "apple-touch-startup-image", "manifest"];

/// What the parser of HTML looks for in a script.
static END_OF_SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<(/script|!--)").expect("a valid pattern"));

/// What a page loads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Import {
    /// A script or a stylesheet: its path, or what an import can name.
    File(String),
    Code(String),
}

/// A file that a page names.
#[derive(Debug)]
pub struct PageFile {
    pub path: PathBuf,
    /// Whether it goes into the page. By default its size says it.
    inline: Option<bool>,
}

#[derive(Debug)]
pub struct Page {
    /// The path of the file from the root, here and in the output.
    pub name: String,
    /// The name of its chunk.
    pub chunk: String,
    path: PathBuf,
    /// The page without what it loads.
    html: String,
    imports: Vec<Import>,
    /// Whether all its scripts are async.
    is_async: bool,
    pub files: Vec<PageFile>,
    /// The URLs of the files in the build.
    urls: OnceLock<Vec<String>>,
}

/// `%VITE_NAME%` becomes the variable, as in Vite.
fn with_variables(html: &str, env: &Map<String, Value>) -> String {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"%(\w+)%").expect("a valid pattern"));
    NAME.replace_all(html, |found: &Captures<'_>| match env.get(&found[1]) {
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => found[0].to_string(),
    })
    .into_owned()
}

/// Whether a URL is that of another server, of a part of the page or of no file.
fn is_external(url: &str) -> bool {
    static SCHEME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([a-zA-Z][a-zA-Z\d+.-]*:|//|#|$)").expect("a valid pattern")
    });
    SCHEME.is_match(url)
}

/// Reads the elements of a page.
struct Reader<'a> {
    files: &'a Files,
    page: Page,
    is_in_script: bool,
}

impl Reader<'_> {
    fn path_of(&self, url: &str) -> PathBuf {
        let url = percent_decode_str(url).decode_utf8_lossy();
        let path = match url.strip_prefix('/') {
            Some(path) => self.files.root.join(path),
            None => self.page.path.with_file_name(&*url),
        };
        path.normalize().into_owned()
    }

    /// The URL of a public file or a mark for one of the app. None leaves it as it is.
    fn url(&mut self, url: &str, inline: Option<bool>) -> Option<String> {
        if is_external(url) {
            return None;
        }
        if url.starts_with('/') && self.files.is_public(url) {
            return Some(self.files.base.url(&url[1..], &self.page.name));
        }
        let end = url.find(['?', '#']).unwrap_or(url.len());
        let path = self.path_of(&url[..end]);
        if !path.is_file() {
            return None;
        }
        self.page.files.push(PageFile { path, inline });
        Some(format!("{FILE}{}__{}", self.page.files.len() - 1, &url[end..]))
    }

    fn import(&mut self, url: &str) {
        let path = self.path_of(url);
        let is_path = url.starts_with(['/', '.']) || path.is_file();
        let import = if is_path { path.display().to_string() } else { url.to_string() };
        self.page.imports.push(Import::File(import));
    }

    fn script(&mut self, script: &mut Element<'_, '_>) -> Result<()> {
        let is_module = script.get_attribute("type").is_some_and(|kind| kind == "module");
        self.is_in_script = false;
        match script.get_attribute("src") {
            Some(url) if url.starts_with('/') && self.files.is_public(&url) => {
                script.set_attribute("src", &self.files.base.url(&url[1..], &self.page.name))?;
                return Ok(());
            }
            Some(url) if is_module && !is_external(&url) => self.import(&url),
            None if is_module => {
                self.is_in_script = true;
                self.page.imports.push(Import::Code(String::new()));
            }
            _ => return Ok(()),
        }
        self.page.is_async &= script.has_attribute("async");
        script.remove();
        Ok(())
    }

    fn element(&mut self, element: &mut Element<'_, '_>) -> Result<()> {
        if element.has_attribute("vite-ignore") {
            element.remove_attribute("vite-ignore");
            return Ok(());
        }
        let tag = element.tag_name();
        if tag == "script" {
            return self.script(element);
        }
        let has = |name: &str, known: &[&str]| {
            element
                .get_attribute(name)
                .is_some_and(|value| known.contains(&value.trim().to_lowercase().as_str()))
        };
        if tag == "meta" && !has("name", FILE_META) && !has("property", FILE_META) {
            return Ok(());
        }
        let inline = (tag == "link" && has("rel", FILE_LINKS)).then_some(false);
        if tag == "link"
            && let Some(url) = element.get_attribute("href")
            && css::is_stylesheet(&url)
            && !is_external(&url)
            && !(url.starts_with('/') && self.files.is_public(&url))
            && !element.has_attribute("media")
            && !element.has_attribute("disabled")
        {
            self.import(&url);
            element.remove();
            return Ok(());
        }
        let own = FILE_ATTRIBUTES.iter().filter(|(name, _)| *name == tag);
        for name in own.flat_map(|(_, names)| *names) {
            if let Some(url) = element.get_attribute(name)
                && let Some(url) = self.url(&url, inline)
            {
                element.set_attribute(name, &url)?;
            }
        }
        for (_, name) in LIST_ATTRIBUTES.iter().filter(|(name, _)| *name == tag) {
            let Some(list) = element.get_attribute(name).filter(|list| !list.contains("data:"))
            else {
                continue;
            };
            let list: Vec<_> = list
                .split(',')
                .map(|part| {
                    let (url, size) = part.trim().split_once(' ').unwrap_or((part.trim(), ""));
                    let url = self.url(url, inline).unwrap_or(url.into());
                    format!("{url} {size}").trim().to_string()
                })
                .collect();
            element.set_attribute(name, &list.join(", "))?;
        }
        Ok(())
    }
}

impl Page {
    /// `env` has the variables that the page can name.
    pub fn read(files: &Files, file: &InputFile, env: &Map<String, Value>) -> Result<Self> {
        let path = &file.path;
        let name = path
            .strip_prefix(&files.root)
            .with_context(|| format!("{} is not in the root of the app", path.display()))?
            .display()
            .to_string();
        let html = with_variables(&html::read(&files.root, path)?, env);
        let page = Self {
            path: path.clone(),
            chunk: file
                .name
                .clone()
                .unwrap_or_else(|| name.trim_end_matches(".html").replace('/', "-")),
            html: String::new(),
            imports: Vec::new(),
            is_async: true,
            files: Vec::new(),
            urls: OnceLock::new(),
            name,
        };
        let reader = RefCell::new(Reader { files, page, is_in_script: false });
        let settings = RewriteStrSettings::new()
            .append_element_content_handler(element!("*", |element| {
                Ok(reader.borrow_mut().element(element)?)
            }))
            .append_element_content_handler(text!("script", |text| {
                let mut reader = reader.borrow_mut();
                if reader.is_in_script
                    && let Some(Import::Code(code)) = reader.page.imports.last_mut()
                {
                    code.push_str(text.as_str());
                }
                Ok(())
            }));
        let output = rewrite_str(&html, settings);
        let mut page = reader.into_inner().page;
        page.html = output.map_err(|e| anyhow!("{}: {e}", page.name))?;
        page.imports
            .retain(|import| !matches!(import, Import::Code(code) if code.trim().is_empty()));
        Ok(page)
    }

    /// The id of the module that imports what the page loads.
    fn module_id(&self) -> String {
        format!("{}{PAGE}", self.path.display())
    }

    pub fn input(&self) -> InputItem {
        InputItem { name: Some(self.chunk.clone()), import: self.module_id() }
    }

    pub fn has_code(&self) -> bool {
        !self.imports.is_empty()
    }

    pub fn loads_same(&self, other: &Self) -> bool {
        self.imports == other.imports
    }

    /// The modules of the page, by id: the first of them is that of the page.
    fn modules(&self) -> Vec<(String, String)> {
        let mut own = String::new();
        let mut modules = Vec::new();
        for (index, import) in self.imports.iter().enumerate() {
            let id = match import {
                Import::File(path) => path.clone(),
                Import::Code(code) => {
                    let id = format!("{}{SCRIPT}{index}", self.path.display());
                    modules.push((id.clone(), code.clone()));
                    id
                }
            };
            own.push_str(&format!("import {};\n", json!(id)));
        }
        modules.insert(0, (self.module_id(), own));
        modules
    }

    /// The page with the URLs of its files.
    pub fn with_files(&mut self, url: impl Fn(&Path) -> String) {
        let urls: Vec<_> = self.files.iter().map(|file| url(&file.path)).collect();
        self.urls = OnceLock::from(urls);
    }

    /// The page with `first` at the start of `<head>` and `last` at its end.
    pub fn with_head(&self, first: &str, last: &str) -> String {
        static HEAD: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)<head(\s[^>]*)?>").expect("a valid pattern"));
        let mut html = self.html.clone();
        for (index, url) in self.urls.get().into_iter().flatten().enumerate() {
            html = html.replace(&format!("{FILE}{index}__"), url);
        }
        // The parser of a browser puts a script before `<body>` in the head.
        let has_head = HEAD.is_match(&html) && html.contains("</head>");
        if !has_head {
            let start = html.find("<body").unwrap_or(0);
            html.insert_str(start, &format!("<head>{first}\n  {last}  </head>\n"));
            return html;
        }
        let html = HEAD.replace(&html, |found: &Captures<'_>| format!("{}{first}", &found[0]));
        html.replacen("</head>", &format!("  {last}  </head>"), 1)
    }

    /// The page with the files of the build. `own_head` goes to the end of `<head>`.
    pub fn render(
        &self,
        build: &Build,
        files: &Files,
        preloads_modules: bool,
        own_head: Option<&str>,
    ) -> Result<String> {
        if !self.has_code() {
            return Ok(self.with_head("", own_head.unwrap_or_default()));
        }
        let chunks: HashMap<_, _> = build.outputs.iter().filter_map(chunk_of).collect();
        let entry = self.entry(&build.outputs)?;
        let imports = |file: &ArcStr| chunks.get(file).map(|chunk| &chunk.imports[..]);
        let loaded = with_imports(&entry.filename, &imports);
        let url = |file: &str| files.base.url(file, &self.name);

        let map = build.import_map.as_ref().and_then(|file| {
            build.outputs.iter().find(|output| output.filename() == file.as_str())
        });
        // The browser needs it before the first module.
        let mut head = map.map_or_else(String::new, |map| {
            let map = String::from_utf8_lossy(map.content_as_bytes()).replace('<', "\\u003c");
            format!("<script type=\"importmap\">{map}</script>\n    ")
        });
        head.push_str(&format!(
            "<script>{}</script>\n    <script type=\"module\"{} crossorigin src=\"{}\"></script>\n",
            preload(&files.base, map.is_some()).trim(),
            if self.is_async { " async" } else { "" },
            url(&entry.filename)
        ));
        let others = loaded.iter().filter(|file| **file != &entry.filename);
        for file in others.filter(|_| preloads_modules) {
            head.push_str(&format!(
                "    <link rel=\"modulepreload\" crossorigin href=\"{}\">\n",
                url(file)
            ));
        }
        for file in &loaded {
            if let Some(css) = build.styles.of(&chunks[file].preliminary_filename) {
                let css = url(&css);
                head.push_str(&format!(
                    "    <link rel=\"stylesheet\" crossorigin href=\"{css}\">\n"
                ));
            }
        }
        head.push_str(own_head.unwrap_or_default());
        Ok(self.with_head("", &head))
    }

    /// The page with the script and the stylesheet of the build in it. `gone` gets their files.
    pub fn render_whole(
        &self,
        build: &Build,
        own_head: Option<&str>,
        gone: &mut Vec<String>,
    ) -> Result<String> {
        let own_head = own_head.unwrap_or_default();
        if !self.has_code() {
            return Ok(self.with_head("", own_head));
        }
        let entry = self.entry(&build.outputs)?;
        gone.push(entry.filename.to_string());
        // What would end the element early can only be in a string or a pattern.
        let code = END_OF_SCRIPT.replace_all(&entry.code, "\\x3C$1");
        let is_async = if self.is_async { " async" } else { "" };
        let mut head = format!("<script type=\"module\"{is_async}>{code}</script>\n");
        if let Some(name) = build.styles.of(&entry.preliminary_filename) {
            let file = build.outputs.iter().find(|output| output.filename() == name.as_str());
            let css = file.context("the build has no stylesheet")?.content_as_bytes();
            let css = String::from_utf8_lossy(css).replace("</", "<\\/");
            head.push_str(&format!("    <style>{css}</style>\n"));
            gone.push(name.to_string());
        }
        head.push_str(own_head);
        Ok(self.with_head("", &head))
    }

    /// The chunk of the page.
    pub fn entry<'a>(&self, outputs: &'a [Output]) -> Result<&'a rolldown_common::OutputChunk> {
        let id = self.module_id();
        outputs
            .iter()
            .filter_map(chunk_of)
            .map(|(_, chunk)| chunk)
            .find(|chunk| {
                let own = chunk.facade_module_id.as_ref();
                chunk.is_entry && own.is_some_and(|own| own.as_str() == id)
            })
            .with_context(|| format!("the build has no entry for {}", self.name))
    }
}

fn chunk_of(output: &Output) -> Option<(&ArcStr, &rolldown_common::OutputChunk)> {
    match output {
        Output::Chunk(chunk) => Some((&chunk.filename, chunk)),
        Output::Asset(_) => None,
    }
}

/// The path of the page whose module `id` is.
pub fn page_of(id: &str) -> Option<&str> {
    id.strip_suffix(PAGE)
}

/// The modules of the pages.
#[derive(Debug)]
pub struct PagesPlugin {
    pages: Arc<Vec<Page>>,
    modules: HashMap<String, String>,
    /// Takes the files that the pages name. The dev server has them already.
    files: Option<Arc<Files>>,
    has_import_map: bool,
}

impl PagesPlugin {
    /// `first` is code that each page runs before all else, and `last` after it.
    pub fn new(
        pages: Arc<Vec<Page>>,
        files: Option<Arc<Files>>,
        has_import_map: bool,
        first: &str,
        last: &str,
    ) -> Self {
        let mut modules = HashMap::new();
        for page in pages.iter() {
            let mut own = page.modules();
            own[0].1.insert_str(0, first);
            own[0].1.push_str(last);
            modules.extend(own);
        }
        Self { pages, modules, files, has_import_map }
    }

    fn add_files(&self, ctx: &PluginContext, id: &str) -> Result<()> {
        let page = self.pages.iter().find(|page| page.module_id() == id);
        let (Some(page), Some(files)) = (page, &self.files) else {
            return Ok(());
        };
        let urls = page.files.iter().map(|file| -> Result<String> {
            Ok(match files.add(ctx, &file.path, file.inline)? {
                Location::Code(url) => url,
                Location::File { name, .. } => files.base.url(&name, &page.name),
            })
        });
        let _ = page.urls.set(urls.collect::<Result<_>>()?);
        Ok(())
    }
}

impl Plugin for PagesPlugin {
    fn name(&self) -> Cow<'static, str> {
        "pages".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::RenderChunk
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok(self
            .modules
            .contains_key(args.specifier)
            .then(|| HookResolveIdOutput::from_id(args.specifier)))
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let Some(code) = self.modules.get(args.id) else {
            return Ok(None);
        };
        self.add_files(&ctx, args.id)?;
        Ok(Some(HookLoadOutput {
            code: code.into(),
            module_type: Some(ModuleType::Js),
            side_effects: Some(HookSideEffects::NoTreeshake),
            ..Default::default()
        }))
    }

    /// The page of another program loads a script that is an entry too, so `__preload` is in it.
    async fn render_chunk(
        &self,
        _ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        let is_of_page = |chunk: &RollupRenderedChunk| {
            chunk.facade_module_id.as_ref().is_some_and(|id| page_of(id).is_some())
        };
        let has_lazy = || args.chunks.values().any(|chunk| !chunk.dynamic_imports.is_empty());
        let Some(files) = self
            .files
            .as_ref()
            .filter(|_| args.chunk.is_entry && !is_of_page(&args.chunk) && has_lazy())
        else {
            return Ok(None);
        };
        let mut output = MagicString::new(args.code.as_str());
        output.prepend(preload(&files.base, self.has_import_map));
        let map = HookTransformOutputMap::from_if_enabled(args.options.sourcemap.is_some(), || {
            output.source_map(SourceMapOptions { hires: Hires::Boundary, ..Default::default() })
        });
        Ok(Some(HookRenderChunkOutput { code: output.to_string(), map }))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{config::Config, copies::Copies};

    #[test]
    fn pages() {
        let root = std::env::temp_dir().join("unvite-test-pages");
        fs::create_dir_all(root.join("public")).unwrap();
        fs::create_dir_all(root.join("deep")).unwrap();
        for file in ["public/icon.svg", "public/old.js", "deep/a b.png", "main.ts", "page.css"] {
            fs::write(root.join(file), "x").unwrap();
        }
        let html = r##"<!doctype html>
<html><head><title>%VITE_NAME% %OTHER%</title>
<link rel="icon" href="/icon.svg"><link rel="stylesheet" href="../page.css">
<link rel="stylesheet" href="https://fonts.example/a.css">
<meta property="og:image" content="./a%20b.png"><meta name="description" content="./a%20b.png">
<script src="/old.js"></script><script vite-ignore src="/main.ts"></script>
<script type="module" src="/main.ts"></script>
<script type="module">import "./other"; if (1 < 2) "&amp;"</script>
</head><body><img src="a%20b.png?x#y" srcset="./a%20b.png 1x, /none.png 2x">
<a href="/main.ts">text</a><svg><use href="#part"/></svg></body></html>"##;
        fs::write(root.join("deep/index.html"), html).unwrap();
        let config = Config::default();
        let files = Files::new(
            &root,
            &config,
            "/app/".to_string().try_into().unwrap(),
            None,
            Copies::new(true),
        );
        let env = Map::from_iter([("VITE_NAME".to_string(), json!("title"))]);
        let input = InputFile { name: None, path: root.join("deep/index.html") };
        let mut page = Page::read(&files, &input, &env).unwrap();
        assert_eq!(
            page.imports,
            [
                Import::File(root.join("page.css").display().to_string()),
                Import::File(root.join("main.ts").display().to_string()),
                Import::Code(r#"import "./other"; if (1 < 2) "&amp;""#.into()),
            ]
        );
        assert_eq!((page.files.len(), page.is_async, &*page.chunk), (3, false, "deep-index"));
        page.with_files(|file| format!("/{}", file.file_name().unwrap().display()));
        let html = page.with_head("FIRST", "LAST");
        for part in [
            "<head>FIRST<title>title %OTHER%</title>",
            r#"href="/app/icon.svg""#,
            r#"<link rel="stylesheet" href="https://fonts.example/a.css">"#,
            r#"<meta property="og:image" content="/a b.png"><meta name="description" content="./a%20b.png">"#,
            r#"<script src="/app/old.js"></script><script src="/main.ts"></script>"#,
            "LAST  </head>",
            r#"<img src="/a b.png?x#y" srcset="/a b.png 1x, /none.png 2x">"#,
            r##"<a href="/main.ts">text</a><svg><use href="#part"/></svg>"##,
        ] {
            assert!(html.contains(part), "{part}\n{html}");
        }
        assert!(!html.contains("./other") && !html.contains("page.css"), "{html}");
        fs::remove_dir_all(root).unwrap();
    }
}
