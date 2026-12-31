use std::path::{Path, PathBuf};

use super::{Config, flatten, has_import_map, parse as parse_rolldown};

fn parse(source: &str) -> Result<Config, String> {
    let variable = |name: &str| match name {
        "ORIGIN" => Some("https://a.example".to_string()),
        "EMPTY" => Some(String::new()),
        _ => None,
    };
    Config::parse(Path::new("/repo/app"), source, toml::Table::new(), variable)
        .map_err(|e| format!("{e:#}"))
}

fn error(source: &str) -> String {
    parse(source).expect_err("the config is valid")
}

#[test]
fn variables() {
    let config = parse(
        r#"
        input = ["${EMPTY:-pages}/index.html"]
        [define]
        origin = '"${ORIGIN}"'
        port = "${PORT:-8787}"
        template = "`$${name}`"
        "#,
    )
    .unwrap();
    let client = config.environment("client");
    assert_eq!(client.input.0[0].path, PathBuf::from("/repo/app/pages/index.html"));
    assert_eq!(client.define.0["origin"], "\"https://a.example\"");
    assert_eq!(client.define.0["port"], "8787");
    assert_eq!(client.define.0["template"], "`${name}`");
    assert!(error("base = \"${MISSING}\"").contains("the variable MISSING is not set"));
    assert!(error("base = \"${a-b}\"").contains("a variable is ${NAME}"));
}

/// What people have in vite.config.ts.
#[test]
fn takes_the_options_of_vite() {
    let config = parse(
        r#"
        base = "/app"
        plugins = [
          "svgr",
          "css-injected-by-js",
          "basic-ssl",
          { use = "static-copy", targets = [{ src = "node_modules/a/*.wasm", dest = "wasm" }] },
        ]
        publicDir = false
        envPrefix = ["VITE_", "PUBLIC_"]
        appType = "mpa"
        assetsInclude = "**/*.gltf"
        define = { __DEV__ = false, __LIST__ = ["a"], __NAME__ = '"a"' }
        [resolve]
        alias = { "@" = "./src", react = "preact/compat", "~" = "/src" }
        dedupe = ["react"]
        [build]
        outDir = "../dist/app"
        assetsDir = "static"
        target = ["chrome111", "safari16"]
        sourcemap = "hidden"
        minify = "oxc"
        manifest = true
        rolldownOptions.input = { main = "index.html", embed = "src/embed.ts" }
        rolldownOptions.external = ["jquery"]
        rolldownOptions.output.entryFileNames = "[name].js"
        rolldownOptions.output.codeSplitting.groups = [{ name = "react", test = "react" }]
        [css]
        modules.localsConvention = "camelCaseOnly"
        preprocessorOptions.scss = { additionalData = "$a: 1;", loadPaths = ["styles"] }
        [worker]
        format = "es"
        rolldownOptions.output.chunkFileNames = "w/[name].js"
        [server]
        host = true
        hmr = { protocol = "wss", clientPort = 443 }
        https = { cert = "a.pem", key = "/b.pem" }
        "#,
    )
    .unwrap();
    assert_eq!(config.base.as_str(), "/app/");
    assert_eq!(config.out_dir(Path::new("/repo/app")), PathBuf::from("/repo/dist/app"));
    assert_eq!(config.resolve.alias["@"], "/repo/app/src");
    assert_eq!(config.resolve.alias["react"], "preact/compat");
    let client = config.environment("client");
    let define: Vec<_> = client.define.0.values().map(String::as_str).collect();
    assert_eq!(define, ["false", "[\"a\"]", "\"a\""]);
    assert_eq!(client.resolve.dedupe, ["react"]);
    let names: Vec<_> = client.input.0.iter().map(|file| file.name.as_deref()).collect();
    assert_eq!(names, [Some("embed"), Some("main")]);
    let options = flatten(&client.build.rolldown_options).unwrap();
    assert_eq!(options["entryFilenames"].as_str(), Some("[name].js"));
    assert!(parse_rolldown(options).is_ok());
    let scss = &config.css.preprocessor_options.scss;
    assert_eq!(scss.load_paths, [PathBuf::from("/repo/app/styles")]);
    let https = config.server.https.unwrap();
    assert_eq!([https.cert, https.key], ["/repo/app/a.pem", "/b.pem"].map(PathBuf::from));
}

/// The forms of the JavaScript library.
#[test]
fn experimental() {
    let options = |source: &str| {
        let config = parse(&format!("[build.rolldownOptions.experimental]\n{source}")).unwrap();
        let options = &config.environment("client").build.rolldown_options;
        let has_map = has_import_map(options);
        let options = parse_rolldown(flatten(options).unwrap()).unwrap();
        (options.experimental.unwrap(), has_map)
    };
    let (all, has_map) = options(
        r#"
        attachDebugInfo = "full"
        chunkImportMap = { fileName = "map.json", include = "index" }
        chunkModulesOrder = "module-id"
        chunkOptimization = { mergeCommonChunks = false }
        importAttributes = true
        importDefer = true
        lazyBarrel = false
        onDemandWrapping = true
        resolveNewUrlToAsset = false
        wasmSourcePhase = "default-import"
        "#,
    );
    assert!(has_map && all.is_attach_debug_info_full() && all.is_on_demand_wrapping_enabled());
    assert_eq!(all.chunk_import_map.unwrap().include.unwrap().len(), 1);
    let (on, has_map) = options("chunkImportMap = true");
    assert!(has_map && on.chunk_import_map.is_some());
    let (off, has_map) = options("chunkImportMap = false");
    assert!(!has_map && off.chunk_import_map.is_none());
}

#[test]
fn an_environment_goes_over_the_top_of_the_file() {
    let config = parse(
        r#"
        plugins = ["tanstack-start"]
        resolve.conditions = ["custom"]
        build.target = "es2022"
        build.rolldownOptions.external = ["a"]
        [define]
        a = "1"
        b = "1"
        [environments.ssr]
        build.rolldownOptions.transform.jsx = "preserve"
        build.rolldownOptions.external = ["b"]
        build.minify = false
        [environments.ssr.define]
        b = "2"
        "#,
    )
    .unwrap();
    let (ssr, client) = (config.environment("ssr"), config.environment("client"));
    assert_eq!(ssr.build.target.as_ref().unwrap().names(), ["es2022"]);
    let options = &ssr.build.rolldown_options;
    assert_eq!(options["transform"]["jsx"].as_str(), Some("preserve"));
    assert_eq!(options["external"].as_array().unwrap().len(), 1);
    assert_eq!(ssr.define.0.values().collect::<Vec<_>>(), ["1", "2"]);
    assert_eq!(client.define.0.values().collect::<Vec<_>>(), ["1", "1"]);
    assert_eq!([ssr.build.is_minified(), client.build.is_minified()], [false, true]);
    assert!(!client.build.rolldown_options.contains_key("transform"));
    // As in Vite, the conditions at the top are for the browser.
    assert!(ssr.resolve.conditions.is_none() && client.resolve.conditions.is_some());
}

#[test]
fn an_app_with_a_worker_can_do_without_a_page() {
    let config = parse("[environments.api]\nconsumer = \"server\"\ninput = \"api.ts\"").unwrap();
    // /repo/app has no index.html.
    assert!(config.pages(Path::new("/repo/app")).is_empty());
    assert!(config.scripts().next().unwrap().is_worker);
    assert_eq!(parse("").unwrap().pages(Path::new("/repo/app")).len(), 1);
}

#[test]
fn mistakes() {
    for (source, expected) in [
        ("outdir = \"dist\"", "unknown field `outdir`"),
        ("build.outdir = \"dist\"", "`build.outdir`: unknown field `outdir`"),
        ("build.outDir = \"..\"", "the app is in it"),
        ("base = \"app\"", "`base`: \"app\" is not a path such as /app/"),
        ("envPrefix = \"\"", "all the variables"),
        ("build.rollupOptions.input = \"a.html\"", "no `rollupOptions`: write `rolldownOptions`"),
        ("optimizeDeps = {}", "there is nothing to optimize"),
        ("css.postcss = {}", "`css.postcss`: no `postcss`"),
        ("build.lib.entry = \"a.ts\"", "no `lib`"),
        ("resolve.alias = []", "`resolve.alias`"),
        ("build.rolldownOptions.format = \"iife\"", "write `output.format`"),
        ("build.rolldownOptions.resolve.alias = {}", "write `resolve`"),
        ("build.rolldownOptions.output.dir = \"a\"", "write `build.outDir`"),
        ("build.rolldownOptions.output.format = \"iife\"", "`format`: unvite sets it"),
        (
            "build.rolldownOptions.transform.targets = \"es2022\"",
            "unknown transform option: targets",
        ),
        ("build.rolldownOptions.experimental.cache.dir = \"a\"", "the plugins of unvite cannot"),
        ("build.rolldownOptions.experimental.devMode = {}", "`devMode`: it is for the dev server"),
        ("build.rolldownOptions.experimental.chunkModulesOrder = \"a\"", "or \"module-id\""),
        (
            "build.rolldownOptions.experimental.chunkImportMap.baseUrl = \"/a/\"",
            "`chunkImportMap.baseUrl`: write `base`",
        ),
        ("input = \"a.html\"\nbuild.rolldownOptions.input = \"b.html\"", "are the same option"),
        ("html.service_worker = \"sw.js\"", "unknown field `service_worker`"),
        ("[environments.ssr]", "only an app that renders on a server"),
        ("[environments.worker]", "`input` has to be the script"),
        ("[environments.worker]\ninput = \"a.html\"", "the pages belong to `client`"),
        ("[environments.client]\nresolve.alias = {}", "`resolve.alias` is for the whole app"),
        ("[environments.a]\ninput = \"a.ts\"\nbuild.outDir = \"a\"", "for the whole app"),
        ("[environments.client]\nconsumer = \"server\"", "the pages are for a browser"),
        ("[environments.api]\nconsumer = \"server\"", "`input`"),
        (
            "input = \"a.html\"\n[environments.api]\nconsumer = \"server\"\ninput = \"api.ts\"",
            "would be public",
        ),
        ("[environments.client]\nmodule = 1", "`environments.client.module`: unknown field"),
        ("plugins = [\"tanstack-start\"]\ninput = \"a.html\"", "the server renders the page"),
        ("plugins = [\"tanstack-start\"]\nbase = \"/a/\"", "at the root of it"),
        ("plugins = [\"static-copy\"]", "static-copy"),
        ("plugins = [{ use = \"svgr\", a = 1 }]", "it has no options"),
        ("plugins = [\"solid\", \"svgr\"]", "\"svgr\" is for React"),
        ("plugins = [\"solid\", \"solid\"]", "it is in the list twice"),
        ("plugins = [{ use = \"solid\", ssr = true }]", "`start = true`"),
        ("plugins = [{ use = \"solid\", start = true }]", "`ssr = true`"),
        (
            "plugins = [{ use = \"solid\", ssr = true, start = { nodeServer = true } }]",
            "unknown field `nodeServer`",
        ),
        ("server.proxy.api = \"http://localhost\"", "it starts with neither"),
    ] {
        let message = error(source);
        assert!(message.contains(expected), "{source}: {message}");
    }
}

#[test]
fn prerender() {
    let start = "plugins = [\"tanstack-start\"]\n[prerender]\n";
    let with = |keys: &str| format!("{start}{keys}");
    let config =
        parse(&with("origin = \"${ORIGIN}\"\npages = [\"/\", \"/blog/*\"]")).unwrap().prerender;
    assert_eq!(config.unwrap().origin.as_str(), "https://a.example/");
    for (keys, expected) in [
        ("origin = \"https://a.example/app\"\npages = [\"/\"]", "a URL without a path"),
        ("origin = \"https://a.example\"\npages = [\"about\"]", "does not start with /"),
        ("origin = \"https://a.example\"\npages = [\"/blog/*\"]", "name a page that links"),
    ] {
        assert!(error(&with(keys)).contains(expected), "{}", error(&with(keys)));
    }
    let spa = "[prerender]\norigin = \"https://a.example\"\npages = [\"/\"]";
    assert!(error(spa).contains("only an app that renders"));
    let solid = "plugins = [{ use = \"solid\", ssr = true, start = true }]\n[prerender]\n\
                 origin = \"https://a.example\"\nshell = \"/\"";
    assert!(error(solid).contains("has a `shell`"));
}
