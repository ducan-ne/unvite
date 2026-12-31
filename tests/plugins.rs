//! A small app for each plugin, with stubs in place of the npm packages.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const PAGE: &str =
    r#"<html><head></head><script type="module" src="/src/main.tsx"></script></html>"#;

/// The stubs of React and TanStack Router: enough to resolve what the compilers import.
const PACKAGES: &[(&str, &str)] = &[
    ("react/index.js", "export const useState = (value) => [value]"),
    ("react/jsx-runtime.js", "export const jsx = (type, props) => ({ type, props }), jsxs = jsx, Fragment = ''"),
    ("react/compiler-runtime.js", "export const c = (size) => Array(size).fill('memo-cache')"),
    (
        "@tanstack/react-router/index.js",
        "const route = () => ({ update: () => ({}), _addFileChildren: () => ({}), _addFileTypes: () => ({}) })
        export const createRootRoute = route
        export const createFileRoute = () => route
        export const lazyRouteComponent = (load) => load",
    ),
];

/// The stubs of TanStack Start: what the default entries and the runtime import.
const START_PACKAGES: &[(&str, &str)] = &[
    (
        "@tanstack/react-start/index.js",
        "const chain = { handler: (run) => run, middleware: () => chain, server: (run) => run, client: () => chain }
        export const createServerFn = () => chain
        export const createMiddleware = () => chain
        export const createServerOnlyFn = (run) => run
        export const createStart = () => ({ createMiddleware })",
    ),
    ("@tanstack/react-start/client-rpc.js", "export const createClientRpc = (id) => () => fetch('/_serverFn/' + id)"),
    (
        "@tanstack/react-start/ssr-rpc.js",
        "import { getServerFnById } from '#tanstack-start-server-fn-resolver'
        export const createSsrRpc = (id) => async () => (await getServerFnById(id, { origin: 'server' }))()",
    ),
    ("@tanstack/react-start/server-rpc.js", "export const createServerRpc = (meta, run) => Object.assign(run, meta)"),
    ("@tanstack/react-start/server-only.js", ""),
    ("@tanstack/react-start/client-only.js", ""),
    (
        "@tanstack/react-start/dist/plugin/default-entry/client.tsx",
        "import { getRouter } from '#tanstack-router-entry'
        import { startInstance } from '#tanstack-start-entry'
        document.title = [getRouter(), startInstance]",
    ),
    (
        "@tanstack/react-start/dist/plugin/default-entry/server.ts",
        "import { getRouter } from '#tanstack-router-entry'
        import { startInstance } from '#tanstack-start-entry'
        import { getServerFnById } from '#tanstack-start-server-fn-resolver'
        export default {
          async fetch() {
            const { tsrStartManifest } = await import('tanstack-start-manifest:v')
            return [getRouter(), startInstance, tsrStartManifest(), getServerFnById]
          },
        }",
    ),
    (
        "@tanstack/react-start/dist/plugin/default-entry/start.ts",
        "export const startInstance = undefined",
    ),
    (
        "@tanstack/react-start/package.json",
        r#"{ "name": "@tanstack/react-start", "main": "index.js", "sideEffects": false }"#,
    ),
];

struct Workspace(PathBuf);

struct Built {
    dist: PathBuf,
    success: bool,
    stdout: String,
    stderr: String,
}

impl Workspace {
    /// A new folder with the packages at its root, as a package manager hoists them.
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        if root.exists() {
            fs::remove_dir_all(&root).expect("the old workspace stays");
        }
        let workspace = Self(root);
        for (file, code) in PACKAGES {
            workspace.write(&format!("node_modules/{file}"), code);
        }
        workspace.write("app/index.html", PAGE);
        workspace.write("app/tsconfig.json", r#"{ "compilerOptions": { "jsx": "react-jsx" } }"#);
        workspace
    }

    /// An app that renders on a server: a route with a server function.
    fn with_start(name: &str) -> Self {
        let workspace = Self::new(name);
        for (file, code) in START_PACKAGES {
            workspace.write(&format!("node_modules/{file}"), code);
        }
        fs::remove_file(workspace.0.join("app/index.html")).expect("no index.html");
        workspace
            .write(
                "app/src/router.tsx",
                "import { routeTree } from './routeTree.gen'
                export const getRouter = () => routeTree",
            )
            .write(
                "app/src/routes/__root.tsx",
                "import { createRootRoute } from '@tanstack/react-router'
                import styles from '../styles.css?url'
                export const Route = createRootRoute({ head: () => styles })",
            )
            .write("app/src/styles.css", ".page { color: rgb(1 1 1) }")
            .write(
                "app/src/routes/index.tsx",
                "import { createFileRoute } from '@tanstack/react-router'
                import { load } from '../load'
                import '../home.css'
                export const Route = createFileRoute('/')({ loader: () => load(), component: Home })
                function Home() { return <p>the home page</p> }",
            )
            .write("app/src/home.css", ".home { color: rgb(2 2 2) }")
            .write(
                "app/src/load.ts",
                "import { createServerFn } from '@tanstack/react-start'
                import { secret } from './db.server'
                export const load = createServerFn().handler(() => secret)",
            )
            .write("app/src/db.server.ts", "export const secret = 'the secret'");
        workspace
    }

    fn write(&self, file: &str, text: &str) -> &Self {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().expect("a folder")).expect("no folder");
        fs::write(path, text).expect("no file");
        self
    }

    fn build(&self, config: &str) -> Built {
        self.write("app/unvite.toml", config);
        let output = Command::new(env!("CARGO_BIN_EXE_unvite"))
            .args(["build".as_ref(), self.0.join("app").as_os_str(), "--sourcemap".as_ref()])
            .output()
            .expect("unvite does not start");
        Built {
            dist: self.0.join("app/dist"),
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

impl Built {
    /// The build of one side of an app that renders on a server.
    fn side(&self, side: &str) -> Self {
        Self {
            dist: self.dist.join(side),
            success: self.success,
            stdout: self.stdout.clone(),
            stderr: self.stderr.clone(),
        }
    }

    fn files(&self, extension: &str) -> Vec<String> {
        assert!(self.success, "{}", self.stderr);
        let mut files: Vec<PathBuf> = fs::read_dir(self.dist.join("assets"))
            .expect("the build has no assets")
            .map(|entry| entry.expect("an asset").path())
            .filter(|path| path.extension().is_some_and(|found| found == extension))
            .collect();
        files.sort();
        files.iter().map(|path| fs::read_to_string(path).expect("a text asset")).collect()
    }

    fn code(&self, extension: &str) -> String {
        self.files(extension).concat()
    }

    /// The code of the server, with its entry.
    fn server_code(&self) -> String {
        let server = self.side("server");
        let code = server.code("js");
        code + &fs::read_to_string(server.dist.join("index.js")).expect("no server")
    }

    fn assert_error(&self, expected: &str) {
        assert!(!self.success, "the build works");
        assert!(self.stderr.contains(expected), "expected {expected:?} in:\n{}", self.stderr);
    }
}

#[test]
fn names_that_are_not_plugins_are_errors() {
    let workspace = Workspace::new("names");
    workspace.write("app/src/main.tsx", "");
    for (plugins, expected) in [
        (r#"["tailwind"]"#, r#"plugin "tailwind": it is not one of tanstack-router, "#),
        (r#"["tailwindcss", "tailwindcss"]"#, "it is in the list twice"),
        (r#"[{ use = "tailwindcss", source = "src" }]"#, "its options are in the stylesheet"),
        (r#"[{ use = "react-compiler", includes = [] }]"#, "unknown field `includes`"),
        (
            r#"["tanstack-router", "tanstack-start"]"#,
            r#""tanstack-start" includes "tanstack-router""#,
        ),
        (r#"["./plugins/missing.lua"]"#, "plugins/missing.lua"),
    ] {
        workspace.build(&format!("plugins = {plugins}")).assert_error(expected);
    }
}

#[test]
fn react_compiler() {
    let workspace = Workspace::new("react-compiler");
    let component = "export const Name = ({ a }) => <b>{[a, 'NAME']}</b>";
    workspace
        .write("package/box.tsx", &component.replace("Name", "Box"))
        .write("app/src/old/list.jsx", &component.replace("Name", "List"))
        .write(
            "app/src/main.tsx",
            "import { Box } from '../../package/box'
            import { List } from './old/list'
            console.log(<Box a={1} />, <List a={1} />)",
        );
    let assert_memoized = |plugins: &str, count: usize| {
        let built = workspace.build(&format!("plugins = {plugins}"));
        assert!(built.success, "{}", built.stderr);
        let expected = format!(" {count} functions memoized");
        assert!(built.stdout.contains(&expected), "{plugins}: {}", built.stdout);
    };
    assert!(!workspace.build("plugins = []").stdout.contains("memoized"));
    assert_memoized(r#"["react-compiler"]"#, 2);
    assert_memoized(r#"[{ use = "react-compiler", exclude = ["src"] }]"#, 1);
    assert_memoized(r#"[{ use = "react-compiler", include = ["src"] }]"#, 1);
    assert_memoized(r#"[{ use = "react-compiler", include = ["src"], exclude = ["src/old"] }]"#, 0);
}

#[test]
fn tailwindcss() {
    let workspace = Workspace::new("tailwindcss");
    workspace
        .write("package/box.tsx", "export const box = 'pt-[11px]'")
        .write("app/other/page.tsx", "export const other = 'pt-[33px]'")
        .write("app/src/main.tsx", "import './main.css'\nconsole.log('pt-[22px]')");
    let sizes = |css: &str| {
        workspace.write("app/src/main.css", css);
        let css = workspace.build(r#"plugins = ["tailwindcss"]"#).code("css");
        ["11px", "22px", "33px"].map(|size| css.contains(size))
    };
    let import = |source: &str| format!("@import 'tailwindcss/utilities.css' {source};");
    assert_eq!(sizes(&import("")), [false, true, true]);
    assert_eq!(sizes(&import("source('.')")), [false, true, false]);
    assert_eq!(
        sizes(&format!("{} @source '../../package';", import("source(none)"))),
        [true, false, false]
    );
    workspace.build("").assert_error(r#"add "tailwindcss" to the plugins"#);

    // A file of a stylesheet in another folder.
    workspace.write("package/icon.txt", "an icon").write(
        "package/icon.css",
        "/* url(old.txt) */ .icon { background: url(icon.txt), url('/public.png'), url(#id) }",
    );
    workspace.write("app/src/main.css", "@import '../../package/icon.css';");
    let css = workspace.build(r#"plugins = ["tailwindcss"]"#).code("css");
    assert!(css.contains("data:text/plain;base64,") && css.contains("/public.png"), "{css}");
    let built = workspace.build(
        r#"plugins = ["tailwindcss"]
        build.assetsInlineLimit = 0"#,
    );
    assert!(built.code("css").contains("/assets/icon."), "{}", built.code("css"));
    assert_eq!(built.code("txt"), "an icon");

    // Through another stylesheet.
    workspace.write("package/theme.css", &format!("{} @plugin 'typography';", import("")));
    workspace.write("app/src/main.css", "@import '../../package/theme.css';");
    workspace.build(r#"plugins = ["tailwindcss"]"#).assert_error("`@plugin` needs JavaScript");
}

#[test]
fn tanstack_router() {
    let workspace = Workspace::new("tanstack-router");
    workspace
        .write(
            "app/src/routes/__root.tsx",
            "import { createRootRoute } from '@tanstack/react-router'
            export const Route = createRootRoute()",
        )
        .write(
            "app/src/routes/about.tsx",
            "import { createFileRoute } from '@tanstack/react-router'
            export const Route = createFileRoute('/about')({ component: () => <b>about-page</b> })",
        )
        .write(
            "app/src/main.tsx",
            "import { routeTree } from './routeTree.gen'\nconsole.log(routeTree)",
        );
    workspace.build("").assert_error("routeTree.gen");
    let files = workspace.build(r#"plugins = ["tanstack-router"]"#).files("js");
    let page: Vec<_> = files.iter().filter(|code| code.contains("about-page")).collect();
    assert_eq!(page.len(), 1);
    assert!(!page[0].contains("_addFileChildren"), "the page is not in a chunk of its own");
}

/// A lazy chunk that imports from the entry moves the code of the entry to a chunk of its own.
const START: &str = r#"plugins = ["tanstack-start"]"#;

#[test]
fn tanstack_start() {
    let workspace = Workspace::with_start("start");
    workspace
        .write("app/public/robots.txt", "robots")
        .write(
            "app/src/routes/api.count.ts",
            "import { createFileRoute } from '@tanstack/react-router'
            import { count } from '../count'
            export const Route = createFileRoute('/api/count')({ server: { handlers: { GET: () => count() } } })",
        )
        .write(
            "app/src/count.ts",
            "import { createServerFn } from '@tanstack/react-start'
            export const count = createServerFn().handler(() => 'the count')",
        );
    let built = workspace.build(START);
    let (client, server) = (built.side("client"), built.side("server"));

    let browser = client.code("js");
    assert!(browser.contains("the home page"));
    assert!(browser.contains("window.__preload="));
    for text in ["the secret", "the count", "api/count"] {
        assert!(!browser.contains(text), "{text} is in the browser");
    }
    assert!(client.dist.join("robots.txt").exists());

    let code = built.server_code();
    assert!(code.contains("as default}"), "{code}");
    for text in ["the secret", "the count", "the home page"] {
        assert!(code.contains(text), "{text} is not on the server");
    }
    // Both sides name the same stylesheet, and only the client has it.
    let styles = client.files("css");
    assert_eq!(styles.len(), 2, "{styles:?}");
    assert!(server.files("css").is_empty());
    for file in fs::read_dir(client.dist.join("assets")).expect("no assets") {
        let name = file.expect("an asset").file_name().to_string_lossy().into_owned();
        let is_named =
            name.ends_with(".css") || (name.starts_with("index.") && name.ends_with(".js"));
        assert!(!is_named || code.contains(&format!("/assets/{name}")), "{name}");
    }
    // The browser can only ask for the function that it calls.
    let resolver = server.files("js").into_iter().find(|code| code.contains("load_createServerFn"));
    assert!(!resolver.expect("no resolver").contains("count_createServerFn"));

    let tree = fs::read_to_string(workspace.0.join("app/src/routeTree.gen.ts")).expect("no tree");
    assert!(tree.contains("import type { getRouter } from './router.tsx'"), "{tree}");
}

#[test]
fn tanstack_start_runtime_modules() {
    let workspace = Workspace::with_start("start-runtime");
    workspace
        .write(
            "node_modules/old/index.js",
            "const { Readable } = require('stream'); module.exports = () => Readable",
        )
        .write(
            "app/src/load.ts",
            "import { createServerFn } from '@tanstack/react-start'
            import { env } from 'cloudflare:workers'
            import { readFile } from 'fs/promises'
            import old from 'old'
            export const load = createServerFn().handler(() => [env, readFile, old()])",
        );
    let server = workspace.build(START).server_code();
    for module in ["cloudflare:workers", "node:fs/promises", "node:stream"] {
        assert!(server.contains(&format!("from\"{module}\"")), "{module} in {server}");
    }
    assert!(!server.contains("require("), "{server}");
}

#[test]
fn tanstack_start_middleware() {
    let workspace = Workspace::with_start("start-middleware");
    workspace
        .write(
            "app/src/start.ts",
            "import { createStart } from '@tanstack/react-start'
            export const startInstance = createStart()",
        )
        .write("app/src/factories.ts", "export { createServerOnlyFn } from '@tanstack/react-start'")
        .write(
            "app/src/load.ts",
            "import { startInstance } from './start'
            import { createServerOnlyFn } from './factories'
            export const guard = startInstance.createMiddleware().server(() => 'the middleware')
            const only = createServerOnlyFn(() => 'the server only')
            export const load = () => [guard, only]",
        );
    let built = workspace.build(START);
    let client = built.side("client").code("js");
    assert!(!client.contains("the middleware") && !client.contains("the server only"), "{client}");
    let server = built.server_code();
    assert!(server.contains("the middleware") && server.contains("the server only"), "{server}");
    let tree = fs::read_to_string(workspace.0.join("app/src/routeTree.gen.ts")).expect("no tree");
    assert!(tree.contains("config: Awaited<ReturnType<typeof startInstance.getOptions>>"));
}

#[test]
fn tanstack_start_keeps_the_sides_apart() {
    for (name, file, code, expected) in [
        (
            "file",
            "load.ts",
            "import { secret } from './db.server'; export const load = () => secret",
            "src/db.server.ts is for the server only and it is in the client, imported by src/load.ts",
        ),
        (
            "marker",
            "load.ts",
            "import '@tanstack/react-start/server-only'; export const load = () => 'marked'",
            "src/load.ts is for the server only and it is in the client",
        ),
        (
            "client",
            "load.ts",
            "import { size } from './size.client'; export const load = () => size",
            "src/size.client.ts is for the client only and it is in the server",
        ),
    ] {
        let workspace = Workspace::with_start(&format!("start-{name}"));
        workspace
            .write(&format!("app/src/{file}"), code)
            .write("app/src/size.client.ts", "export const size = window.innerWidth");
        workspace.build(START).assert_error(expected);
    }
}

#[test]
fn stylesheets_of_a_shared_entry() {
    let workspace = Workspace::new("shared-entry");
    workspace
        .write("app/src/first.css", ".first { color: red }")
        .write("app/src/main.css", ".main { color: blue }")
        .write("app/src/lazy.css", ".lazy { color: green }")
        .write("app/src/lazy.ts", "import './lazy.css'\nimport { name } from './main'\nconsole.log(name)")
        .write(
            "app/src/main.tsx",
            "import './first.css'\nimport './main.css'\nexport const name = 'main'\nvoid import('./lazy')",
        );
    let built = workspace.build("");
    let sheets = built.files("css");
    assert_eq!(sheets.len(), 2, "{sheets:?}");
    let html = fs::read_to_string(built.dist.join("index.html")).expect("index.html");
    let linked: Vec<_> = html
        .split("rel=\"stylesheet\" crossorigin href=\"/")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap_or_default())
        .collect();
    assert_eq!(linked.len(), 1, "{html}");
    let css = fs::read_to_string(built.dist.join(linked[0])).expect("the stylesheet");
    assert!(css.starts_with(".first") && css.contains(".main"), "{css}");
}

#[test]
fn lua_hooks() {
    let workspace = Workspace::new("lua");
    workspace
        .write("app/names.yaml", "b: 2\na: [one, two]")
        .write("app/src/hello.yaml", "hello: { from: yaml }")
        .write("app/src/unchanged.ts", "export const unchanged = 'OLD'")
        .write(
            "app/src/main.tsx",
            "// first line
            import hello from './hello.yaml'
            import { unchanged } from './unchanged'
            import raw from './hello.yaml?raw'
            declare const NAMES: string[]
            console.log(hello, raw, NAMES, unchanged, 'OLD', t('greet.now'), t('bye'), FILE)",
        )
        .write(
            "app/plugins/yaml.lua",
            r#"return {
                transform = {
                    filter = [[\.yaml$]],
                    run = function(ctx, code)
                        code:replace(code.text, "export default " .. json.encode(yaml.decode(code.text)))
                    end,
                },
            }"#,
        )
        .write(
            "app/plugins/all.lua",
            r#"return function(options)
                return {
                    setup = function(ctx)
                        local names = yaml.decode(ctx.read("names.yaml"))
                        ctx.define("NAMES", names.a)
                        assert(names.b + 1 == 3 and json.decode("[1.5]")[1] == 1.5)
                        assert(ctx.run("cat names.yaml | head -1") == "b: 2")
                        assert(ctx.run({ "echo", "$HOME a" }) == "$HOME a")
                        return { names = names, word = options.word }
                    end,
                    transform = {
                        filter = [[\.tsx$]],
                        contains = "OLD",
                        run = function(ctx, code, id)
                            assert(path.basename(id) == "main.tsx" and ctx.data.names.b == 2)
                            assert(code:replace("OLD", ctx.data.word) == 1)
                            code:replace(re([[t\('(\w+)(\.\w+)?'\)]]), function(match)
                                if match[2] then return "'" .. match[1] .. match[2]:upper() .. "'" end
                                return "'" .. match[1] .. "-alone'"
                            end)
                            code:prepend("const FILE = '" .. ctx.emit("note.txt", "a note") .. "';")
                            code:append("\nconsole.log('last')")
                        end,
                    },
                    html = function(ctx, html)
                        return (html:gsub("</head>", "<meta name=\"mode\" content=\"" .. ctx.mode .. "\"></head>"))
                    end,
                    finish = function(ctx, files)
                        table.sort(files)
                        ctx.write(path.join(ctx.out_dir, "files.json"), json.encode({ files = files, data = ctx.data }))
                    end,
                }
            end"#,
        );
    let built = workspace
        .build(r#"plugins = ["./plugins/yaml.lua", { use = "./plugins/all.lua", word = "NEW" }]"#);
    let js = built.code("js");
    for expected in [
        "from:`yaml`",
        "`hello: { from: yaml }`",
        "[`one`,`two`]",
        "`NEW`",
        "`OLD`",
        "`greet.NOW`",
        "`bye-alone`",
        "`/assets/note.",
        "`last`",
    ] {
        assert!(js.contains(expected), "the code has no {expected}: {js}");
    }
    assert!(built.code("map").contains("// first line"), "the sourcemap has another source");
    assert_eq!(built.code("txt"), "a note");
    let read = |file: &str| fs::read_to_string(built.dist.join(file)).expect("a file");
    assert!(read("index.html").contains(r#"<meta name="mode" content="production">"#));
    let files = read("files.json");
    assert!(files.starts_with(r#"{"data":{"names":{"a":["one","two"],"b":2},"word":"NEW"}"#));
    assert!(files.contains("\"index.html\"") && files.contains("assets/index."), "{files}");
}

#[test]
fn mdx() {
    let workspace = Workspace::new("mdx");
    workspace
        .write(
            "app/docs/start.mdx",
            "---\ntitle: Get started\norder: 1\n---\n\nimport { Card } from '../src/card'\n\n\
             Before **all**.\n\n## Cài đặt & chạy\n\n<Card title=\"One\">In the card</Card>\n\n\
             ```ts title=\"a.ts\"\nconst a = '<b>'\n```\n\n## Cài đặt & chạy\n\n\
             ```mermaid\ngraph LR\n```\n\n| A | B |\n|---|---|\n| one | `two` |\n",
        )
        .write("app/docs/other.mdx", "# Other\n\nThe body of the other page. It's \"$49\", not $9.")
        .write("app/src/card.tsx", "export const Card = (props) => <div>{props.title}</div>")
        .write(
            "app/src/main.tsx",
            "import Start, { frontmatter, toc } from '../docs/start.mdx'
            const pages = import.meta.glob('../docs/*.mdx', { query: '?meta', eager: true })
            console.log(<Start />, frontmatter, toc, pages, () => import('./search'))",
        )
        .write(
            "app/src/search.ts",
            "export const texts = import.meta.glob('../docs/*.mdx', {
                query: '?sections', import: 'default', eager: true,
            })",
        );
    let built = workspace.build(r#"plugins = ["mdx"]"#);
    let chunks = built.files("js");
    let text =
        chunks.iter().find(|code| code.contains("The body of the other page.")).expect("text");
    assert!(!text.contains("title:`Get started`"), "a list of pages loads their text: {text}");
    let js = built.code("js");
    for expected in [
        "title:`Get started`",
        "id:`cài-đặt--chạy`",
        "id:`cài-đặt--chạy-1`",
        "\"data-language\":`ts`",
        "\"data-meta\":`title=\"a.ts\"`",
        "<span class=\"line\">",
        "light-dark(",
        "children:`graph LR",
        "In the card const a = '<b>'",
        "graph LR A B one two",
        "The body of the other page. It’s “$49”, not $9.",
    ] {
        assert!(js.contains(expected), "the code has no {expected}: {js}");
    }
    assert!(!js.contains("(`h1`") && !js.contains("h1:`h1`"), "?meta has the component: {js}");
    let single = workspace.build(r#"plugins = [{ use = "mdx", themes = ["nord"] }]"#).code("js");
    assert!(!single.contains("light-dark("), "{single}");

    workspace
        .build(r#"plugins = [{ use = "mdx", themes = ["nope"] }]"#)
        .assert_error("start.mdx: theme 'nope' not found");
    workspace.write("app/docs/other.mdx", "# Other\n\nText <Card>");
    workspace.build(r#"plugins = ["mdx"]"#).assert_error("other.mdx: 3:");
    workspace.write("app/docs/other.mdx", "---\ntitle: [\n---\n");
    workspace.build(r#"plugins = ["mdx"]"#).assert_error("other.mdx: the frontmatter: ");
}

/// The chunks import each other by names that stay, so a change of one leaves the others as they are.
#[test]
fn chunk_import_map() {
    let workspace = Workspace::new("chunk-import-map");
    let value = |text: &str| format!("export const value = '{}'", text.repeat(12_000));
    workspace
        .write(
            "app/src/main.tsx",
            "import('./a').then(console.log); import('./b').then(console.log)",
        )
        .write("app/src/a.ts", "import { value } from './shared'; export const a = 'the a' + value")
        .write("app/src/b.ts", "import { value } from './shared'; export const b = 'the b' + value")
        .write("app/src/shared.ts", &value("x"));
    let config = "build.rolldownOptions.experimental.chunkImportMap = true";
    let page = |built: &Built| {
        assert!(built.success, "{}", built.stderr);
        fs::read_to_string(built.dist.join("index.html")).expect("no page")
    };
    let first = workspace.build(config);
    let html = page(&first);
    let (before, map) = html.split_once("<script type=\"importmap\">").expect("no import map");
    assert!(!before.contains("<script") && !before.contains("modulepreload"), "{html}");
    let map = map.split("</script>").next().unwrap_or_default().to_string();
    let (_, shared) = map.split_once("\"/assets/shared.").expect("the map has no shared chunk");
    let name = format!("shared.{}", shared.split('"').next().unwrap_or_default());
    assert!(!first.dist.join("assets").join(&name).exists(), "{name} is a file");
    assert!(html.contains("window.__imports?.["), "{html}");
    let of_a = |built: &Built| built.files("js").into_iter().find(|code| code.contains("the a"));
    let old = of_a(&first).expect("no chunk of a");
    assert!(old.contains(&name), "{old}");

    workspace.write("app/src/shared.ts", &value("y"));
    let second = workspace.build(config);
    assert_eq!(of_a(&second), Some(old));
    assert!(!page(&second).contains(&map), "the map leads to the old file");

    workspace.build(&format!("base = \"./\"\n{config}")).assert_error("a path or a URL");
}

#[test]
fn small_output() {
    let workspace = Workspace::new("small-output");
    let page = |name: &str| {
        format!(
            "import {{ Shared }} from './shared'
            export const {name} = () => <><Shared /><p>{name}</p></>"
        )
    };
    workspace
        .write(
            "app/src/main.tsx",
            "import('./one').then(console.log); import('./two').then(console.log)",
        )
        .write("app/src/one.tsx", &page("One"))
        .write("app/src/two.tsx", &page("Two"))
        .write(
            "app/src/shared.tsx",
            "/*! a license */ const now = Date.now(); export const Shared = () => <b>{now}</b>",
        );
    let code = workspace.build("").code("js");
    assert!(!code.contains("__PURE__") && !code.contains("a license"), "{code}");
    // Modules in one scope, not each in a function.
    let code = workspace.build("build.minify = false").code("js");
    assert!(code.contains("__PURE__") && !code.contains("__esm"), "{code}");
}

#[test]
fn json() {
    let workspace = Workspace::new("json");
    workspace
        .write("app/src/main.tsx", "import { word } from './some.json'; console.log(word); import('./all.json').then(console.log)")
        .write("app/src/some.json", r#"{ "word": "used", "other": "not used" }"#)
        .write("app/src/all.json", r#"{ "name": "a name", "0a-b": "no name" }"#);
    let code = workspace.build("").code("js");
    assert!(code.contains("used") && !code.contains("not used"), "{code}");
    assert!(code.contains("as name") && !code.contains("as\"0a-b\""), "{code}");
    assert!(code.contains("\"0a-b\":"), "{code}");
}

#[test]
fn experimental() {
    let workspace = Workspace::new("experimental");
    workspace
        .write("app/src/main.tsx", "import('./lazy').then((lazy) => console.log(lazy.text))")
        .write("app/src/lazy.ts", "export const text = 'the lazy text'");
    let built = workspace.build(
        "[build.rolldownOptions]
        experimental = { attachDebugInfo = \"full\", onDemandWrapping = true }
        output.strictExecutionOrder = true",
    );
    let code = built.code("js");
    assert!(code.contains("Dynamic Entry: ") && code.contains("the lazy text"), "{code}");

    let start = Workspace::with_start("experimental-start");
    start
        .build(
            "plugins = [\"tanstack-start\"]
            build.rolldownOptions.experimental.chunkImportMap = true",
        )
        .assert_error("only an app with an index.html");
}

#[test]
fn lua_errors() {
    let workspace = Workspace::new("lua-errors");
    workspace.write("app/src/main.tsx", "console.log('one two')");
    let transform = |body: &str| {
        format!(
            "return {{ transform = {{ filter = 'main', run = function(ctx, code)\n{body}\nend }} }}"
        )
    };
    for (plugin, expected) in [
        ("return { transfrom = {} }".to_string(), "unknown key \"transfrom\""),
        ("return { sitemap = function() end }".to_string(), "unvite.toml has no [prerender]"),
        ("return 1".to_string(), "expected a table with hooks, not integer"),
        (transform("error('no')"), "plugins/own.lua:2: no"),
        (transform("ctx.run('exit 3')"), "sh -c exit 3: exit status: 3"),
        (transform("ctx.run({ 'no-such-program' })"), "no-such-program: "),
        (transform("count = 1"), "a hook cannot set the global count"),
        (
            transform("code:replace('one two', '') code:replace('two', '')"),
            "two edits change the same text: two",
        ),
    ] {
        workspace.write("app/plugins/own.lua", &plugin);
        let built = workspace.build(r#"plugins = ["./plugins/own.lua"]"#);
        built.assert_error(expected);
        built.assert_error("plugin ./plugins/own.lua");
    }
}

/// The command answers with what unvite gives it, and leaves a file when it is asked to stop.
#[test]
fn prerenders_with_the_server_of_the_app() {
    let workspace = Workspace::with_start("prerender-server");
    workspace.write(
        "app/serve.mjs",
        "import { existsSync, writeFileSync } from 'node:fs'
        import { createServer } from 'node:http'
        const { PORT, TSS_PRERENDERING } = process.env
        const built = existsSync('dist/server/index.js')
        createServer((request, response) => {
          response.setHeader('content-type', 'text/html')
          response.end([request.headers.host, request.url, TSS_PRERENDERING, built].join(' '))
        }).listen(Number(PORT), '127.0.0.1')
        process.on('SIGTERM', () => { writeFileSync('stopped', ''); process.exit() })",
    );
    let config = |server: &str| {
        format!(
            "plugins = [\"tanstack-start\"]\n[prerender]\norigin = \"https://app.example\"\n\
             pages = [\"/about\"]\nserver = \"{server}\""
        )
    };
    let built = workspace.build(&config("node serve.mjs"));
    assert!(built.success, "{}", built.stderr);
    let page = fs::read_to_string(built.dist.join("client/about.html")).expect("no page");
    assert_eq!(page, "app.example /about true true");
    assert!(workspace.0.join("app/stopped").exists(), "the server still runs");

    workspace
        .build(&config("exit 3"))
        .assert_error("the server of the build stopped: exit status: 3");
}

/// Each file has the `paths` of the tsconfig next to it, also in `import.meta.glob`.
#[test]
fn paths_of_tsconfig() {
    const PATHS: &str = r#"{ "compilerOptions": { "paths": { "@/*": ["./none/*", "./src/*"] } } }"#;
    let workspace = Workspace::new("tsconfig-paths");
    workspace
        .write("app/tsconfig.json", PATHS)
        .write("ui/tsconfig.json", PATHS)
        .write("app/src/name.ts", "export const name = 'name of the app'")
        .write("ui/src/name.ts", "export const name = 'name of the package'")
        .write("app/src/pages/one.ts", "export default 'page of the app'")
        .write("ui/src/pages/one.ts", "export default 'page of the package'")
        .write(
            "ui/src/index.ts",
            "import { name } from '@/name'
            export const ui = [name, import.meta.glob('@/pages/*.ts', { eager: true })]",
        )
        .write(
            "app/src/main.tsx",
            "import { name } from '@/name'
            import { ui } from '../../ui/src/index'
            console.log(name, ui, import.meta.glob('@/pages/*.ts', { eager: true }))",
        );
    let js = workspace.build("").code("js");
    for expected in
        ["name of the app", "name of the package", "page of the app", "page of the package"]
    {
        assert!(js.contains(expected), "{expected} is not in {js}");
    }
    let js = workspace.build(r#"tsconfig = "tsconfig.json""#).code("js");
    assert!(!js.contains("of the package"), "one tsconfig is not for all files: {js}");

    workspace.write("app/src/main.tsx", "console.log(import.meta.glob('~/pages/*.ts'))");
    workspace.build("").assert_error(r#"main.tsx: import.meta.glob: "~/pages/*.ts" starts with"#);
}

#[test]
fn an_import_that_leads_nowhere() {
    let workspace = Workspace::new("missing-import");
    workspace.write("app/src/main.tsx", "import nothing from 'no-such-package'\nnothing()");
    let built = workspace.build("");
    built.assert_error("no-such-package");
    built.assert_error("main.tsx:1:21");

    // One that the page brings by itself, such as with an import map.
    let js = workspace.build(r#"build.rolldownOptions.external = ["no-such-package"]"#).code("js");
    assert!(js.contains("no-such-package"), "{js}");
    workspace.write(
        "app/src/main.tsx",
        "try { require('no-such-package') } catch { console.log('it is optional') }",
    );
    assert!(workspace.build("").success);
}

#[test]
fn schema_is_current() {
    let output =
        Command::new(env!("CARGO_BIN_EXE_unvite")).arg("--schema").output().expect("no unvite");
    let current = include_str!("../unvite.schema.json");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        current,
        "run: unvite --schema > unvite.schema.json"
    );
}

/// The stubs of Solid: what its compiler and the entries import.
const SOLID_PACKAGES: &[(&str, &str)] = &[
    (
        "solid-js/index.js",
        "export const lazy = (load, options, path) => ({ load, path }), Errored = 'errored'",
    ),
    (
        "@solidjs/web/package.json",
        r#"{ "name": "@solidjs/web", "exports": { ".": "./index.js", "./*": "./index.js" } }"#,
    ),
    (
        "@solidjs/web/index.js",
        "const stub = (...all) => [globalThis.stub, ...all]
        export {
          stub as template, stub as insert, stub as createComponent, stub as delegateEvents, stub as ssr,
          stub as escape, stub as getNextElement, stub as getNextMarker, stub as runHydrationEvents,
          stub as ssrHydrationKey, stub as render, stub as hydrate, stub as HydrationScript,
          stub as httpStatus, stub as isServer, stub as renderToStream, stub as getRequestEvent,
          stub as createRequestEvent, stub as createSSRResponse, stub as commitEventResponse,
          stub as isResponseEnvelope, stub as reportRequestFailure, stub as provideRequestEvent,
          stub as configureServerFunctionsServer, stub as handleServerFunctionRequest,
          stub as registerServerReference, stub as createServerReference, stub as memo, stub as effect,
          stub as ssrAttribute, stub as ssrElement, stub as scope, stub as addEvent,
          stub as getNextMatch, stub as claimElement,
        }",
    ),
];

impl Workspace {
    fn with_solid(name: &str) -> Self {
        let workspace = Self::new(name);
        for (file, code) in SOLID_PACKAGES {
            workspace.write(&format!("node_modules/{file}"), code);
        }
        workspace.write("app/tsconfig.json", r#"{ "compilerOptions": { "jsx": "preserve" } }"#);
        workspace
    }
}

#[test]
fn solid() {
    let workspace = Workspace::with_solid("solid");
    workspace
        .write(
            "app/src/main.tsx",
            "import { render } from '@solidjs/web'
            import { Kit } from 'kit'
            render(() => <p>the page <Kit /></p>, document.body)",
        )
        .write(
            "node_modules/kit/package.json",
            r#"{ "name": "kit", "exports": { "solid": "./kit.jsx", "default": "./none.js" } }"#,
        )
        .write("node_modules/kit/kit.jsx", "export const Kit = () => <b>the kit</b>")
        // The app has one copy of Solid.
        .write("node_modules/kit/node_modules/@solidjs/web/index.js", "export const none = 1");
    let built = workspace.build("plugins = [\"solid\"]");
    let code = built.code("js");
    assert!(code.contains("<p>the page ") && code.contains("<b>the kit"), "{code}");
    assert!(!built.stdout.contains("(!)"), "{}", built.stdout);
}

#[test]
fn solid_on_a_server() {
    let workspace = Workspace::with_solid("solid-start");
    let config = "plugins = [{ use = \"solid\", ssr = true, start = true }]";
    workspace.build(config).assert_error("the app has no src/App.tsx");
    workspace
        .write(
            "app/src/App.tsx",
            "import { lazy } from 'solid-js'
            import { label } from './part'
            import { load } from './load'
            const Part = lazy(() => import('./part'))
            export default () => <p onClick={load}>{label}<Part /></p>",
        )
        .write(
            "app/src/part.tsx",
            "export const label = 'a label'\nexport default () => <b>part</b>",
        )
        .write("app/src/load.ts", "\"use server\"\nexport const load = async () => 'the secret'");
    let built = workspace.build(config);
    let client = built.side("client").code("js");
    let server = fs::read_to_string(built.dist.join("server/index.js")).expect("no server");
    assert!(!client.contains("the secret") && server.contains("the secret"), "{client}");
    // The lazy file has a chunk that the server can name, though the entry has its code too.
    assert!(client.contains("src/part.tsx"), "{client}");
    let (_, chunk) = server.split_once("\"src/part.tsx\":").expect("a key of the manifest");
    let (chunk, _) = chunk.split_once('}').expect("the end of the chunk");
    assert!(chunk.contains("assets/part."), "{chunk}");

    workspace.write("app/src/entry-client.tsx", "");
    workspace.build(config).assert_error("go together");
}
