//! What an app of Vite finds here too: the options of its config, and what its imports can ask for.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::{Value, json};

/// The page of most apps here.
const PAGE: &str =
    r#"<html><head></head><body><script type="module" src="/src/main.ts"></script></body></html>"#;

struct App(PathBuf);

struct Dist(PathBuf);

impl App {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("vite-{name}"));
        if root.exists() {
            fs::remove_dir_all(&root).expect("the old app stays");
        }
        let app = Self(root);
        app.write("index.html", PAGE);
        files.iter().for_each(|(file, text)| app.write(file, text));
        app
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().expect("a folder")).expect("no folder");
        fs::write(path, text).expect("no file");
    }

    fn run(&self, config: &str) -> std::process::Output {
        self.write("unvite.toml", config);
        Command::new(env!("CARGO_BIN_EXE_unvite"))
            .arg("build")
            .arg(&self.0)
            .output()
            .expect("unvite does not start")
    }

    fn build(&self, config: &str) -> Dist {
        let output = self.run(config);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        Dist(self.0.join("dist"))
    }

    fn error(&self, config: &str) -> String {
        let output = self.run(config);
        assert!(!output.status.success(), "the build works");
        String::from_utf8_lossy(&output.stderr).into_owned()
    }
}

impl Dist {
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
    }

    /// The names in a folder that start and end like this.
    fn names(&self, folder: &str, start: &str, end: &str) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.0.join(folder))
            .into_iter()
            .flatten()
            .map(|entry| entry.expect("a file").file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(start) && name.ends_with(end))
            .collect();
        names.sort();
        names
    }

    /// The text of all of them.
    fn code(&self, folder: &str, start: &str, end: &str) -> String {
        let names = self.names(folder, start, end);
        assert!(!names.is_empty(), "no {folder}/{start}*{end}");
        names.iter().map(|name| self.read(&format!("{folder}/{name}"))).collect()
    }
}

#[track_caller]
fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part} in:\n{text}");
    }
}

#[track_caller]
fn has_not(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(!text.contains(part), "{part} is in:\n{text}");
    }
}

const BASE_APP: &[(&str, &str)] = &[
    (
        "index.html",
        r#"<html><head><link rel="icon" href="/icon.svg"><link rel="stylesheet" href="./src/page.css">
        </head><body><img src="./src/big.png" srcset="/src/big.png 2x"><img src="/missing.png">
        <script type="module">import "./src/inline"</script>
        <script type="module" src="/src/main.ts"></script></body></html>"#,
    ),
    ("public/icon.svg", "<svg/>"),
    ("src/big.png", "a big picture"),
    ("src/page.css", ".page { background: url(./big.png), url(/icon.svg) }"),
    ("src/inline.ts", "console.log('the inline script')"),
    (
        "src/main.ts",
        "import url from './big.png'
        console.log(url, import.meta.env.BASE_URL)
        import('./lazy').then((lazy) => console.log(lazy))",
    ),
    ("src/lazy.ts", "import './lazy.css'\nexport const lazy = 'the lazy part'"),
    ("src/lazy.css", ".lazy { color: red }"),
];

#[test]
fn base_as_a_path() {
    let dist = App::new("base-path", BASE_APP)
        .build("base = \"/app/\"\nbuild.assetsInlineLimit = 0\nbuild.assetsDir = \"static\"");
    let html = dist.read("index.html");
    has(
        &html,
        &[
            "crossorigin src=\"/app/static/index.",
            "rel=\"stylesheet\" crossorigin href=\"/app/static/index.",
            "href=\"/app/icon.svg\"",
            "<img src=\"/app/static/big.",
            "srcset=\"/app/static/big.",
            "src=\"/missing.png\"",
            "href = \"/app/\" + file",
        ],
    );
    has_not(&html, &["src/inline", "src/main.ts", "page.css"]);
    let js = dist.code("static", "index", ".js");
    has(&js, &["the inline script", "/app/static/big.", "`/app/`", "__preload([`static/lazy."]);
    let css = dist.code("static", "index", ".css");
    has(&css, &["url(\"/app/static/big.", "url(\"/app/icon.svg\")"]);
}

#[test]
fn base_of_any_folder() {
    let dist =
        App::new("base-relative", BASE_APP).build("base = \"./\"\nbuild.assetsInlineLimit = 0");
    let html = dist.read("index.html");
    has(&html, &["src=\"./assets/index.", "href=\"./icon.svg\"", "<img src=\"./assets/big."]);
    let js = dist.code("assets", "index", ".js");
    has(&js, &["import.meta.url", "`big.", "__preload([new URL("]);
    has_not(&js, &["/assets/", "ROLLDOWN_FILE_URL"]);
    has(&dist.code("assets", "index", ".css"), &["url(\"./big.", "url(\"../icon.svg\")"]);
}

#[test]
fn what_an_import_can_ask_for() {
    let app = App::new(
        "queries",
        &[
            (
                "src/main.ts",
                "import small from './small.svg'
                import file from './small.svg?no-inline'
                import text from './note.txt?raw'
                import css from './style.css?inline'
                import sheet from './style.css?url'
                import model from './model.gltf'
                import init from './add.wasm?init'
                import wasm from './add.wasm?url'
                console.log(small, file, text, css, sheet, model, wasm)
                init({}).then(console.log)
                const load = (page: string) => import(`./pages/${page}.ts`)
                load('one')
                const picture = (name: string) => new URL(`./pictures/${name}.png`, import.meta.url)
                console.log(picture('a'))",
            ),
            ("src/small.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            ("src/note.txt", "the text of a note"),
            ("src/style.css", ".inline { color: #ff0000 }"),
            ("src/model.gltf", "a model"),
            ("src/add.wasm", "\0asm"),
            ("src/pages/one.ts", "export default 'page one'"),
            ("src/pages/two.ts", "export default 'page two'"),
            ("src/pictures/a.png", "picture a"),
        ],
    );
    let dist = app.build("assetsInclude = ['**/*.gltf']");
    let js = dist.code("assets", "index", ".js");
    has(
        &js,
        &[
            "data:image/svg+xml,%3csvg%20xmlns='http://www.w3.org/2000/svg'/%3e",
            "/assets/small.",
            "the text of a note",
            ".inline{color:red}",
            "/assets/style.",
            "data:model/gltf+json;base64,",
            "WebAssembly.instantiate",
            "./pages/two.ts",
        ],
    );
    has(&dist.code("assets", "style", ".css"), &[".inline{color:red}"]);
    has(&dist.code("assets", "two", ".js"), &["page two"]);
}

#[test]
fn css_modules_and_sass() {
    let app = App::new(
        "css",
        &[
            (
                "src/main.ts",
                "import styles, { title } from './card.module.scss'
                import './theme.scss'
                console.log(styles.title, title, styles['big-card'], styles.bigCard)",
            ),
            (
                "src/card.module.scss",
                "@use './colors' as *;
                .title { color: $main; &:hover { color: $extra } }
                .big-card { composes: title; padding: 1px }",
            ),
            ("src/_colors.scss", "$main: rgb(1 2 3);"),
            ("src/theme.scss", "body { color: $extra }"),
        ],
    );
    let config = "[css.preprocessorOptions.scss]\nadditionalData = '$extra: rgb(4 5 6);'\n\
                  [css.modules]\nlocalsConvention = 'camelCase'\n\
                  generateScopedName = '[name]__[local]'";
    let dist = app.build(config);
    let css = dist.code("assets", "index", ".css");
    has(
        &css,
        &["card-module__title{color:#010203}", ":hover{color:#040506}", "body{color:#040506}"],
    );
    has(
        &dist.code("assets", "index", ".js"),
        &["card-module__title", "card-module__big-card card"],
    );

    let css = app.build("css.preprocessorOptions.scss.additionalData = '$extra: red;'");
    has(&css.code("assets", "index", ".css"), &["._title_"]);
}

#[test]
fn web_workers() {
    let app = App::new(
        "workers",
        &[
            (
                "src/main.ts",
                "import Named from './named.ts?worker'
                import Inline from './inline.ts?worker&inline'
                import url from './named.ts?worker&url'
                new Worker(new URL('./sum.ts', import.meta.url), { type: 'module' })
                console.log(new Named(), new Inline(), url)",
            ),
            ("src/sum.ts", "import { sum } from './shared'\npostMessage(sum(1, 2) + 'sum worker')"),
            ("src/named.ts", "import('./shared').then((it) => postMessage([it, 'named worker']))"),
            ("src/inline.ts", "postMessage('inline worker')"),
            ("src/shared.ts", "export const sum = (a: number, b: number) => a + b"),
        ],
    );
    let dist = app.build("");
    let js = dist.code("assets", "index", ".js");
    has(&js, &["/assets/sum.", "/assets/named.", "inline worker", "new Worker("]);
    has_not(&js, &["sum worker", "named worker", "?worker"]);
    has(&dist.code("assets", "sum", ".js"), &["sum worker"]);
    // A classic worker is one file.
    let named = dist.code("assets", "named", ".js");
    has(&named, &["named worker"]);
    has_not(&named, &["import("]);
    assert_eq!(dist.names("assets", "named", ".js").len(), 1);

    let dist = app.build("worker.format = 'es'\nbase = './'");
    has(&dist.code("assets", "named", ".js"), &["import(`./shared."]);
    has(&dist.code("assets", "index", ".js"), &["type:`module`", "import.meta.url"]);
}

/// A build copies a large file from disk to disk, also one of a worker.
#[test]
fn large_files() {
    let bytes = |letter: &str| letter.repeat(100_000);
    let (font, photo, model, clip) = (bytes("f"), bytes("p"), bytes("m"), bytes("c"));
    let app = App::new(
        "large-files",
        &[
            (
                "src/main.ts",
                "import './page.css'
                import photo from './photo.png'
                import copy from './copy.png'
                const model: URL = new URL('./model.glb#part', import.meta.url)
                const note = new URL('./note.txt', import.meta.url)
                new Worker(new URL('./worker.ts', import.meta.url))
                console.log(photo, copy, model, note)",
            ),
            ("src/page.css", "@font-face { font-family: a; src: url(./font.woff2) }"),
            ("src/worker.ts", "postMessage(new URL('./clip.mp4', import.meta.url).href)"),
            ("src/font.woff2", &font),
            ("src/photo.png", &photo),
            ("src/copy.png", &photo),
            ("src/model.glb", &model),
            ("src/clip.mp4", &clip),
            ("src/note.txt", "a note"),
        ],
    );
    for config in ["", "base = './'", "worker.format = 'es'\nbase = 'https://cdn.example/a/'"] {
        let dist = app.build(config);
        let files = [("font", ".woff2", &font), ("model", ".glb", &model), ("clip", ".mp4", &clip)];
        for (name, extension, content) in files {
            assert_eq!(&dist.code("assets", name, extension), content);
        }
        // Equal files are one.
        let names =
            [dist.names("assets", "photo", ".png"), dist.names("assets", "copy", ".png")].concat();
        assert_eq!(names.len(), 1, "{names:?}");
        assert_eq!(dist.read(&format!("assets/{}", names[0])), photo);
        let js = dist.code("assets", "index", ".js");
        has(&js, &["model.", "#part", "note.", "import.meta.url"]);
        has_not(&js, &["ROLLDOWN_FILE_URL", "unvite copy"]);
        has(&dist.code("assets", "worker", ".js"), &["clip."]);
    }
}

#[test]
fn manifest_for_a_server() {
    let app = App::new(
        "manifest",
        &[
            ("src/main.ts", BASE_APP[5].1),
            ("src/big.png", "a big picture"),
            ("src/lazy.ts", BASE_APP[6].1),
            ("src/lazy.css", BASE_APP[7].1),
        ],
    );
    let dist = app.build(
        "build.manifest = true\nbuild.assetsInlineLimit = 0\n\
         build.rolldownOptions.input = 'src/main.ts'",
    );
    let manifest: Value = serde_json::from_str(&dist.read(".vite/manifest.json")).expect("JSON");
    let entry = &manifest["src/main.ts"];
    assert_eq!(entry["isEntry"], json!(true), "{manifest:#}");
    assert_eq!(entry["src"], json!("src/main.ts"));
    assert_eq!(entry["dynamicImports"], json!(["src/lazy.ts"]));
    assert_eq!(entry["assets"], json!([manifest["src/big.png"]["file"]]));
    let lazy = &manifest["src/lazy.ts"];
    assert_eq!(lazy["isDynamicEntry"], json!(true));
    has(lazy["css"][0].as_str().expect("its stylesheet"), &["assets/lazy.", ".css"]);
    // No page of the app brings `__preload`.
    let js = dist.read(entry["file"].as_str().expect("its file"));
    has(&js, &["window.__preload=", "vite:preloadError"]);
    assert!(!dist.0.join("index.html").exists());

    let dist = app.build("build.manifest = 'files.json'");
    has(&dist.read("files.json"), &["\"index.html\": {"]);
}

#[test]
fn stylesheets_in_one_file_or_in_the_script() {
    let app = App::new(
        "delivery",
        &[
            ("src/main.ts", "import './main.css'\nimport('./lazy')"),
            ("src/main.css", ".main { color: blue }"),
            ("src/lazy.ts", BASE_APP[6].1),
            ("src/lazy.css", BASE_APP[7].1),
        ],
    );
    let dist = app.build("build.cssCodeSplit = false");
    let css = dist.names("assets", "", ".css");
    assert_eq!(css.len(), 1, "{css:?}");
    has(&dist.code("assets", "style", ".css"), &[".main{color:#00f}.lazy{color:red}"]);
    has(&dist.read("index.html"), &["href=\"/assets/style."]);
    has_not(&dist.code("assets", "index", ".js"), &[".css"]);

    let dist = app.build("plugins = ['css-injected-by-js']");
    assert!(dist.names("assets", "", ".css").is_empty());
    has(&dist.code("assets", "index", ".js"), &[".main{color:#00f}", "createElement(`style`)"]);
    has(&dist.code("assets", "lazy", ".js"), &[".lazy{color:red}"]);
    has_not(&dist.read("index.html"), &["rel=\"stylesheet\""]);
}

#[test]
fn a_page_with_all_its_files() {
    let app = App::new(
        "singlefile",
        &[
            (
                "src/main.ts",
                "import './main.css'
                import big from './big.png'
                console.log(big, '</script><!--')
                import('./lazy')",
            ),
            ("src/main.css", ".main { background: url(./big.png); content: '</style>' }"),
            ("src/lazy.ts", "import './lazy.css'\nconsole.log('a lazy part')"),
            ("src/lazy.css", ".lazy { color: red }"),
            ("src/big.png", &"x".repeat(9000)),
        ],
    );
    let dist = app.build("plugins = ['singlefile']");
    assert_eq!(dist.names("", "", ""), ["index.html"]);
    let html = dist.read("index.html");
    has(
        &html,
        &["<script type=\"module\">", "a lazy part", ".lazy{color:red}", "/script>\\x3C!--"],
    );
    assert_eq!(html.matches("data:image/png;base64,").count(), 2);
    assert_eq!((html.matches("</script>").count(), html.matches("</style>").count()), (1, 1));

    let error = app.error("plugins = ['singlefile']\nbuild.sourcemap = true");
    has(&error, &["it is \"inline\" or \"hidden\""]);
    app.write("other.html", PAGE);
    let error = app.error("plugins = ['singlefile']\ninput = ['index.html', 'other.html']");
    has(&error, &["the app has to have one page"]);
}

#[test]
fn a_library_in_one_file() {
    let app = App::new(
        "iife",
        &[
            ("src/embed.ts", "import $ from 'jquery'\nimport('./part').then(($part) => $($part))"),
            ("src/part.ts", "export const part = 'a part'"),
        ],
    );
    let config = "publicDir = false
        [build]
        outDir = 'out'
        minify = false
        [build.rolldownOptions]
        input = { widget = 'src/embed.ts' }
        external = ['jquery']
        output = { format = 'iife', name = 'Widget', entryFileNames = '[name].js', \
        globals = { jquery = 'jQuery' } }";
    app.build(config);
    let js = Dist(app.0.join("out")).read("widget.js");
    has(&js, &["(function(", "(jQuery)", "a part"]);
    has_not(&js, &["import("]);
}

#[test]
fn plugins_for_files() {
    let app = App::new(
        "files",
        &[
            (
                "src/main.ts",
                "import Logo from './logo.svg?react'\nconsole.log(Logo, import.meta.env.PUBLIC_NAME)",
            ),
            ("src/logo.svg", "<svg><path stroke-width=\"2\"/></svg>"),
            ("tsconfig.json", r#"{ "compilerOptions": { "jsx": "react-jsx" } }"#),
            (
                "node_modules/react/jsx-runtime.js",
                "export const jsx = (type, props) => [type, props]",
            ),
            ("node_modules/viewer/maps/a.bin", "map a"),
            ("node_modules/viewer/maps/b.bin", "map b"),
            ("node_modules/viewer/LICENSE", "a license"),
            ("static/robots.txt", "robots"),
            ("env/.env", "PUBLIC_NAME=a-public-name\nVITE_NAME=other"),
        ],
    );
    has(&app.error(""), &["add \"svgr\" to the plugins"]);
    let dist = app.build(
        "publicDir = 'static'
        envDir = 'env'
        envPrefix = 'PUBLIC_'
        plugins = ['svgr', { use = 'static-copy', targets = [
          { src = 'node_modules/viewer/maps/*', dest = 'maps' },
          { src = 'node_modules/viewer', dest = '.', rename = 'all' },
        ] }]",
    );
    has(&dist.code("assets", "index", ".js"), &["strokeWidth:`2`", "a-public-name"]);
    let files = ["robots.txt", "maps/a.bin", "all/maps/b.bin", "all/LICENSE"];
    assert_eq!(files.map(|file| dist.read(file)), ["robots", "map a", "map b", "a license"]);
}

#[test]
fn a_folder_out_of_the_root_keeps_its_files() {
    let app = App::new("out-dir/app", &[("src/main.ts", "console.log(1)")]);
    let out = app.0.with_file_name("out");
    fs::create_dir_all(&out).expect("no folder");
    fs::write(out.join("old.txt"), "old").expect("no file");
    let output = app.run("build.outDir = '../out'");
    has(&String::from_utf8_lossy(&output.stdout), &["will not be emptied", "../out/index.html"]);
    assert!(out.join("old.txt").exists());
    let output = Command::new(env!("CARGO_BIN_EXE_unvite"))
        .arg("build")
        .arg(&app.0)
        .args(["--outDir", "../out", "--emptyOutDir", "--base", "/other/", "--sourcemap"])
        .output()
        .expect("unvite does not start");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let dist = Dist(out.clone());
    has(&dist.read("index.html"), &["src=\"/other/assets/index."]);
    assert_eq!(dist.names("assets", "index", ".js.map").len(), 1);
    assert!(!out.join("old.txt").exists() && out.join("index.html").exists());
}

/// An app with variables that come through an alias, and a lazy part with styles.
const STYLEX_APP: [(&str, &str); 7] = [
    ("node_modules/@stylexjs/stylex/index.js", "export const props = (...all) => all"),
    ("tsconfig.json", r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#),
    (
        "src/main.ts",
        "import './main.css'
        import * as stylex from '@stylexjs/stylex'
        import { colors } from '@/tokens.stylex'
        const styles = stylex.create({ main: { color: colors.text, margin: 0 } })
        console.log(stylex.props(styles.main))
        import('./lazy')",
    ),
    ("src/main.css", "p { color: red }"),
    (
        "src/tokens.stylex.ts",
        "import * as stylex from '@stylexjs/stylex'
        export const colors = stylex.defineVars({ text: 'rebeccapurple' })",
    ),
    (
        "src/lazy.ts",
        "import * as stylex from '@stylexjs/stylex'
        const styles = stylex.create({ lazy: { zIndex: 77 } })
        console.log(stylex.props(styles.lazy))",
    ),
    ("src/bad.ts", "import * as stylex from '@stylexjs/stylex'\nstylex.create({ a: {} })"),
];

/// The name of the variable, which the rule for the color has to use too.
#[track_caller]
fn has_rules(css: &str) {
    let (_, rest) = css.split_once("color:var(").expect("no color");
    let name = rest.split(')').next().expect("a name");
    has(css, &[&format!("{name}:rebeccapurple"), "margin:0", "z-index:77"]);
}

#[test]
fn stylex() {
    let app = App::new("stylex", &STYLEX_APP);
    let dist = app.build("plugins = ['stylex']");
    let css = dist.code("assets", "index", ".css");
    has_rules(&css);
    // The rules win over the other CSS.
    assert!(css.starts_with("p{color:red}"), "{css}");
    assert_eq!(dist.names("assets", "", ".css").len(), 1);
    has_not(&dist.code("assets", "", ".js"), &["defineVars", ".create("]);

    has_rules(
        &app.build("plugins = ['stylex']\nbuild.cssCodeSplit = false")
            .code("assets", "style", ".css"),
    );
    let dist = app.build("plugins = ['stylex', 'css-injected-by-js']");
    has_rules(&dist.code("assets", "index", ".js"));
    has_rules(&app.build("plugins = ['stylex', 'singlefile']").read("index.html"));

    app.write("src/main.ts", "import './bad'");
    let error = app.error("plugins = ['stylex']");
    has(&error, &["must be bound to a bare variable", "src/bad.ts"]);
}

#[test]
fn svg_files_as_components_of_solid() {
    let app = App::new(
        "solid-svg",
        &[
            (
                "node_modules/@solidjs/web/index.js",
                "export const template = (html) => () => html\nexport const spread = () => {}
                export const mergeProps = () => {}\nexport const createComponent = () => {}",
            ),
            (
                "src/main.ts",
                "import Logo from './logo.svg?component-solid'
                import './react/widget'
                console.log(Logo, import.meta.glob('./*.svg', { eager: true, query: '?component-solid' }))",
            ),
            ("src/react/widget.tsx", "console.log(<i>widget</i>)"),
            ("src/react/tsconfig.json", r#"{ "compilerOptions": { "jsx": "react-jsx" } }"#),
            ("node_modules/react/jsx-runtime.js", "export const jsx = (...all) => ['react', ...all]"),
            ("src/logo.svg", "<svg class=\"logo\"><path stroke-width=\"2\"/></svg>"),
        ],
    );
    has(&app.error("plugins = ['solid']"), &["add \"solid-svg\" to the plugins"]);
    has(&app.error("plugins = ['solid-svg']"), &["needs \"solid\""]);
    let dist = app.build("plugins = [{ use = 'solid', exclude = ['src/react'] }, 'solid-svg']");
    let js = dist.code("assets", "index", ".js");
    has(&js, &["stroke-width=", "./logo.svg", "(`i`,{children:`widget`})"]);
}
