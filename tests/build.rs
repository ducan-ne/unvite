//! Builds tests/app and reads what comes out.

use std::{fs, path::Path, process::Command};

const APP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app");

fn code_of(dist: &Path, extension: &str) -> String {
    fs::read_dir(dist.join("assets"))
        .expect("the build has no assets")
        .map(|entry| entry.expect("an asset").path())
        .filter(|path| path.extension().is_some_and(|found| found == extension))
        .map(|path| fs::read_to_string(path).expect("a text asset"))
        .collect()
}

#[test]
fn builds_an_app() {
    let status = Command::new(env!("CARGO_BIN_EXE_unvite"))
        .args(["build", APP, "--mode", "staging", "--sourcemap"])
        .status()
        .expect("unvite does not start");
    assert!(status.success());

    let dist = Path::new(APP).join("dist");
    let js = code_of(&dist, "js");
    for expected in ["small-stub", "from-env-file", "staging", "./pages/home.ts", "lazy-chunk"] {
        assert!(js.contains(expected), "the code has no {expected}");
    }
    assert!(!js.contains("hidden-feature"), "a constant that is false keeps its code");
    assert!(js.contains("__preload("), "the lazy chunk loads without its stylesheet");
    assert!(!code_of(&dist, "map").is_empty());

    let css = code_of(&dist, "css");
    assert!(css.contains("red") && css.contains("#0f0"), "a stylesheet is missing: {css}");

    let html = fs::read_to_string(dist.join("index.html")).expect("index.html");
    assert!(!html.contains("/src/main.ts"));
    for expected in ["src=\"/assets/index.", "href=\"/assets/index.", "own-head"] {
        assert!(html.contains(expected), "index.html has no {expected}");
    }
    let worker = fs::read_to_string(dist.join("sw.js")).expect("sw.js");
    assert!(!worker.contains("__REVISION__"));
    assert!(dist.join("robots.txt").exists());
}

/// An extension: two pages, a service worker and a content script.
#[test]
fn builds_the_environments() {
    let app = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/extension");
    let status = Command::new(env!("CARGO_BIN_EXE_unvite"))
        .args(["build", app])
        .env("TEST_ORIGIN", "https://a.example")
        .status()
        .expect("unvite does not start");
    assert!(status.success());

    let dist = Path::new(app).join("dist");
    let read = |file: &str| fs::read_to_string(dist.join(file)).expect(file);
    let entry_of = |page: &str| {
        let html = read(page);
        let entry =
            html.split("crossorigin src=\"/").nth(1).and_then(|rest| rest.split('"').next());
        read(entry.expect("the page has no entry"))
    };

    let (onboarding, settings) = (read("onboarding.html"), read("pages/settings.html"));
    assert!(onboarding.contains("<title>onboarding.html: onboarding"), "{onboarding}");
    assert!(settings.contains("<title>pages/settings.html: settings"), "{settings}");
    assert!(settings.contains("rel=\"stylesheet\"") && !onboarding.contains("rel=\"stylesheet\""));
    assert!(entry_of("pages/settings.html").contains("the settings page"));
    let onboarding = entry_of("onboarding.html");
    assert!(onboarding.contains("the onboarding page"));
    // Settings has the stylesheet from the start, onboarding does not.
    let preload = onboarding.split("__preload([").nth(1).expect("onboarding preloads nothing");
    assert!(preload.split(']').next().is_some_and(|files| files.contains(".css")), "{onboarding}");

    let background = read("background.js");
    for expected in ["the background", "loaded later", "https://a.example"] {
        assert!(background.contains(expected), "background.js has no {expected}: {background}");
    }
    assert!(!background.contains("the panel") && !background.contains("import("), "{background}");
    let status = read("status.js");
    assert!(status.starts_with("var extension=") && !status.contains("export"), "{status}");
    assert!(read("manifest.json").contains(r#""matches":["https://a.example/*"]"#));
}

/// Two Workers without a page, one with a module of WebAssembly.
#[test]
fn builds_workers() {
    let app = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/worker");
    let status = Command::new(env!("CARGO_BIN_EXE_unvite"))
        .args(["build", app])
        .status()
        .expect("unvite does not start");
    assert!(status.success());

    let dist = Path::new(app).join("dist");
    let read = |file: &str| fs::read_to_string(dist.join(file)).expect(file);
    let api = read("api/index.js");
    for expected in ["\"node:crypto\"", "import(`./assets/lazy.", "shared"] {
        assert!(api.contains(expected), "the API has no {expected}: {api}");
    }
    let render = read("render/index.js");
    for expected in
        ["\"./chunks/shapes.js\"", "Renderer", "`render ", "`data:application/wasm;base64,"]
    {
        assert!(render.contains(expected), "the renderer has no {expected}: {render}");
    }
    let wasm = render.split("from\"./assets/").find_map(|rest| rest.split_once(".wasm\""));
    let (name, _) = wasm.expect("the import of the module is gone");
    let module = fs::read(dist.join(format!("render/assets/{name}.wasm"))).expect("the module");
    assert!(module.starts_with(b"\0asm"));
}
