//! Builds examples/solid and examples/solid-start. Their packages come from `bun install` in each.

use std::{fs, path::Path, process::Command};

/// Builds an example and returns its output: the text of a file, and the scripts of a folder.
struct Built(std::path::PathBuf);

impl Built {
    fn new(example: &str) -> Self {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example);
        assert!(app.join("node_modules").exists(), "run: bun install --cwd examples/{example}");
        let output = Command::new(env!("CARGO_BIN_EXE_unvite"))
            .args(["build".as_ref(), app.as_os_str(), "--sourcemap".as_ref()])
            .output()
            .expect("unvite does not start");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(!text.contains("(!)"), "the build has warnings: {text}");
        Self(app.join("dist"))
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).expect(file)
    }

    fn assets(&self, folder: &str, extension: &str) -> String {
        let files = fs::read_dir(self.0.join(folder)).expect(folder);
        files
            .map(|file| file.expect("a file").path())
            .filter(|path| path.extension().is_some_and(|found| found == extension))
            .map(|path| fs::read_to_string(path).expect("a text"))
            .collect()
    }
}

#[test]
fn in_the_browser() {
    let app = Built::new("solid");
    let code = app.assets("assets", "js");
    assert!(code.contains("<button>Count: ") && code.contains("There are many."), "{code}");
    assert!(app.assets("assets", "css").contains(".chart"));
    // The maps lead to the code of the app, through each step of the compiler.
    let maps = app.assets("assets", "map");
    assert!(maps.contains("onClick={() => setCount((count) => count + 1)}"), "{maps}");
}

#[test]
fn on_a_worker() {
    let app = Built::new("solid-start");
    let page = app.read("client/about.html");
    for expected in ["<h1>About</h1>", "class=\"chart\">Chart</p>", "window._$HY", "</html>"] {
        assert!(page.contains(expected), "the page has no {expected}: {page}");
    }
    // The page loads its script, and what its lazy component needs.
    for name in ["index.", "Chart."] {
        for extension in [".js", ".css"] {
            let has = page.split('"').any(|part| {
                part.strip_prefix("/assets/")
                    .is_some_and(|file| file.starts_with(name) && file.ends_with(extension))
            });
            assert!(has, "the page does not name {name}{extension}: {page}");
        }
    }
    let client = app.assets("client/assets", "js");
    assert!(client.contains("greet-") && !client.contains(", from the server"), "{client}");
    let server = app.read("server/index.js") + &app.assets("server/assets", "js");
    assert!(server.contains(", from the server") && server.contains("/_server"));
    assert!(app.read("client/sitemap.xml").contains("https://solid.example/about"));
}
