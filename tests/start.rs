//! Builds examples/start. Its packages come from `bun install` in it.

use std::{fs, path::Path, process::Command};

#[test]
fn prerenders_pages() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/start");
    assert!(app.join("node_modules").exists(), "run: bun install --cwd examples/start");
    let status = Command::new(env!("CARGO_BIN_EXE_unvite"))
        .arg("build")
        .arg(&app)
        .status()
        .expect("unvite does not start");
    assert!(status.success());

    let client = app.join("dist/client");
    let read = |file: &str| fs::read_to_string(client.join(file)).expect(file);
    let about = read("about.html");
    assert!(about.contains(r#"<p class="chart">Chart</p>"#), "a lazy part is not in: {about}");
    let page = read("copy.html");
    let script = page
        .split('"')
        .find(|part| part.starts_with("/assets/copy."))
        .unwrap_or_else(|| panic!("the script is not in: {page}"));
    let script = read(script.trim_start_matches('/'));
    assert!(script.contains("window.__preload="), "its lazy part cannot load: {script}");
    assert!(!script.contains("react"), "{script}");

    let note = read("notes/first.html");
    assert!(note.contains(r#"href="https://start.example/notes/first""#), "{note}");
    assert!(note.contains("<h1>The first note</h1>"), "{note}");
    assert!(client.join("notes/draft.html").exists());
    assert!(!client.join("index.html").exists(), "the Worker renders the home page");

    let install = read("docs/guide/install.html");
    for expected in ["<title>Install</title>", "<h2 id=\"on-a-mac\">", "<aside>", "class=\"line\""]
    {
        assert!(install.contains(expected), "the page has no {expected}: {install}");
    }

    // The page of the app that only the browser renders, without the app.
    let shell = read("_shell.html");
    assert!(shell.contains("About</a>") && !shell.contains("of the browser"), "{shell}");
    assert!(!read("sw.js").contains("__REVISION__"));
    let code = |folder: &str| -> String {
        let files = fs::read_dir(app.join("dist").join(folder).join("assets")).expect(folder);
        files
            .map(|file| file.expect("a file").path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "js"))
            .map(|path| fs::read_to_string(path).expect("a script"))
            .collect()
    };
    for text in ["The app of the browser", "The settings of the browser"] {
        assert!(code("client").contains(text), "the browser has no page with: {text}");
        assert!(!code("server").contains(text), "the Worker has the code of: {text}");
    }

    let sitemap = read("sitemap.xml");
    let urls: Vec<_> = sitemap.lines().filter(|line| line.contains("<loc>")).collect();
    assert_eq!(
        urls,
        [
            "  <url><loc>https://start.example/about</loc></url>",
            "  <url><loc>https://start.example/docs</loc></url>",
            "  <url><loc>https://start.example/docs/guide/install</loc></url>",
            "  <url><loc>https://start.example/notes/first</loc><lastmod>2026-12-01</lastmod></url>",
            "  <url><loc>https://start.example/</loc></url>",
        ]
    );
}
