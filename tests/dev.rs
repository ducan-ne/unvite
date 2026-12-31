//! The dev server and the preview, over HTTP and the WebSocket of the updates.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use tungstenite::{Message, WebSocket, client::IntoClientRequest, stream::MaybeTlsStream};

const PATIENCE: Duration = Duration::from_secs(20);
const PAGE: &str = r#"<html><head><title>%VITE_NAME%</title></head><body><script type="module" src="/src/main.tsx"></script></body></html>"#;

struct App(PathBuf);

impl App {
    /// A new app with stubs of React.
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dev-{name}"));
        if root.exists() {
            fs::remove_dir_all(&root).expect("the old app stays");
        }
        let app = Self(root);
        app.write("index.html", PAGE);
        app.write("tsconfig.json", r#"{ "compilerOptions": { "jsx": "react-jsx" } }"#);
        app.write("node_modules/react/jsx-dev-runtime.js", "export const jsxDEV = (type) => type");
        app.write("src/main.tsx", "import { App } from './app'\nconsole.log(<App />, __NAME__)");
        app.write("src/app.tsx", "import './app.css'\nexport const App = () => <b>first text</b>");
        app.write("src/app.css", ".first { color: red }");
        app.write("unvite.toml", "define.__NAME__ = '\"old name\"'");
        app.write(".env", "VITE_NAME=title");
        app
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().expect("a folder")).expect("no folder");
        fs::write(path, text).expect("no file");
    }

    fn command(&self, command: &str) -> Command {
        let mut process = Command::new(env!("CARGO_BIN_EXE_unvite"));
        process.arg(command).arg(&self.0).stdin(Stdio::null());
        process
    }

    /// Starts a server on the first free port from `port`.
    fn serve(&self, command: &str, port: u16) -> Server {
        let mut process = self
            .command(command)
            .args(["--port", &port.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .expect("unvite does not start");
        let output = BufReader::new(process.stdout.take().expect("its output"));
        let mut lines = output.lines().map_while(Result::ok);
        let url = lines
            .find_map(|line| Some(line.split_once("//")?.1.split_once('/')?.0.to_string()))
            .expect("unvite says no URL");
        // A full pipe would stop the server.
        thread::spawn(move || lines.for_each(drop));
        Server { process, host: url }
    }
}

struct Server {
    process: Child,
    host: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Server {
    /// The status, the headers and the body for a path.
    fn ask(&self, path: &str, headers: &[(&str, &str)]) -> (u16, String, String) {
        let agent = ureq::Agent::config_builder().http_status_as_error(false).build();
        let mut request = ureq::Agent::from(agent).get(format!("http://{}{path}", self.host));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut response = request.call().expect("no answer");
        let headers = format!("{:?}", response.headers());
        let body = response.body_mut().read_to_string().expect("a text");
        (response.status().as_u16(), headers, body)
    }

    fn get(&self, path: &str) -> String {
        self.ask(path, &[]).2
    }

    /// Loads the page until its code has `text`. A page load waits for the code of the last change.
    fn wait_for(&self, text: &str) -> String {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            let page = self.get("/");
            let code = self.get("/assets/index.js");
            if page.contains("/assets/index.js") && code.contains(text) {
                return page;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("the page does not get: {text}");
    }

    fn connect(&self, token: &str, origin: &str) -> tungstenite::Result<Page> {
        let mut request = format!("ws://{}/?token={token}", self.host).into_client_request()?;
        let headers = request.headers_mut();
        headers.insert("sec-websocket-protocol", "vite-hmr".parse().expect("a header"));
        headers.insert("origin", origin.parse().expect("a header"));
        let (mut socket, _) = tungstenite::connect(request)?;
        if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
            stream.set_read_timeout(Some(PATIENCE)).expect("a timeout");
        }
        Ok(Page(socket))
    }

    fn token(&self) -> String {
        let client = self.get("/@vite/client");
        let (_, rest) = client.split_once("const wsToken = \"").expect("the client has no token");
        rest.split('"').next().expect("a token").to_string()
    }
}

struct Page(WebSocket<MaybeTlsStream<TcpStream>>);

impl Page {
    /// The next message that `is_it` takes, or none if the server closes the connection.
    fn next(&mut self, is_it: impl Fn(&Value) -> bool) -> Option<Value> {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            match self.0.read() {
                Ok(Message::Text(text)) => {
                    let message: Value = serde_json::from_str(&text).expect("a message in JSON");
                    if is_it(&message) {
                        return Some(message);
                    }
                }
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
        panic!("the message does not come");
    }

    fn updates(&mut self) -> String {
        let update = self.next(|message| message["type"] == "bundled-dev-update");
        update.expect("the server is gone")["changedIds"].to_string()
    }
}

#[test]
fn serves_an_app_and_its_updates() {
    let app = App::new("updates");
    app.write("public/robots.txt", "a public file");
    let server = app.serve("dev", 5410);

    let page = server.wait_for("first text");
    for expected in ["<title>title</title>", "/@vite/client", "vite-bundled-dev-generation"] {
        assert!(page.contains(expected), "the page has no {expected}: {page}");
    }
    assert!(!page.contains("/src/main.tsx"), "{page}");
    assert_eq!(server.get("/a/page/of/the/app"), page, "the script knows the other pages");
    assert_eq!(server.get("/robots.txt"), "a public file");
    let code = server.get("/assets/index.js");
    for expected in ["old name", "color: red", "registerExportsForReactRefresh(\"/"] {
        assert!(code.contains(expected), "the code has no {expected}");
    }
    assert!(server.get("/assets/index.js.map").contains("first text"));

    let origin = format!("http://{}", server.host);
    let mut page = server.connect(&server.token(), &origin).expect("no WebSocket");
    assert!(page.next(|message| message["type"] == "connected").is_some());

    app.write("src/app.tsx", "import './app.css'\nexport const App = () => <b>second text</b>");
    assert_eq!(page.updates(), r#"["src/app.tsx"]"#);
    // A new page after the update must get the edited bundle on its first request.
    assert!(server.get("/").contains("/assets/index.js"));
    assert!(server.get("/assets/index.js").contains("second text"));
    app.write("src/app.css", ".first { color: green }");
    assert_eq!(page.updates(), r#"["src/app.css"]"#);
    server.wait_for("second text");

    app.write("src/app.tsx", "export const App = () => <b>");
    let failed = page.next(|message| message["err"].is_object()).expect("the server is gone");
    assert_eq!(failed["err"]["loc"]["line"], 1, "{failed}");
    assert!(failed["err"]["id"].as_str().is_some_and(|file| file.ends_with("app.tsx")), "{failed}");
    app.write("src/app.tsx", "export const App = () => <b>third text</b>");
    assert!(page.updates().contains("src/app.tsx"));
    server.wait_for("third text");

    app.write("index.html", &PAGE.replace("</body>", "<p>more</p></body>"));
    assert!(page.next(|message| message["type"] == "full-reload").is_some());
    assert!(server.get("/").contains("<p>more</p>"));

    // An option that is not valid leaves the server as it is.
    app.write("unvite.toml", "definition = 1");
    thread::sleep(Duration::from_millis(500));
    assert!(server.get("/assets/index.js").contains("old name"));
    app.write("unvite.toml", "define.__NAME__ = '\"new name\"'");
    assert!(page.next(|_| false).is_none(), "the page does not know that the server restarts");
    server.wait_for("new name");
}

/// The build of such an app is a script for another page.
#[test]
fn serves_the_page_of_an_app_that_builds_a_script() {
    let app = App::new("script");
    app.write(
        "unvite.toml",
        "define.__NAME__ = '1'
        [build.rolldownOptions]
        input = 'src/main.tsx'
        external = ['react/jsx-dev-runtime']
        output = { format = 'cjs', entryFileNames = 'own.js' }",
    );
    let server = app.serve("dev", 5415);
    server.wait_for("first text");
    let code = server.get("/assets/index.js");
    assert!(code.contains("jsxDEV = (type) => type"), "the page has no React: {code}");
}

#[test]
fn keeps_other_pages_out() {
    let app = App::new("guard");
    app.write(
        "unvite.toml",
        "server.allowedHosts = ['.allowed.example']\nserver.headers.x-own = 'yes'",
    );
    let server = app.serve("dev", 5420);
    server.wait_for("first text");

    let (status, _, text) = server.ask("/", &[("host", "other.example")]);
    assert_eq!(status, 403);
    assert!(text.contains("server.allowedHosts") && text.contains("unvite.toml"), "{text}");
    assert_eq!(server.ask("/", &[("host", "app.allowed.example")]).0, 200);

    let headers = |origin: &str| server.ask("/assets/index.js", &[("origin", origin)]).1;
    let local = headers("http://localhost:3000");
    assert!(local.contains("access-control-allow-origin") && local.contains("x-own"), "{local}");
    let other = headers("https://other.example");
    assert!(!other.contains("access-control-allow-origin"), "{other}");

    assert!(server.connect("a-guess", "https://other.example").is_err());
    assert!(server.connect(&server.token(), "https://other.example").is_ok());
}

/// Answers each request with what it got.
fn echo_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("no port");
    let port = listener.local_addr().expect("an address").port();
    thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            let mut request = [0; 4096];
            let size = stream.read(&mut request).unwrap_or(0);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n{}",
                String::from_utf8_lossy(&request[..size])
            );
        }
    });
    port
}

#[test]
fn passes_requests_on() {
    let app = App::new("proxy");
    let port = echo_server();
    app.write(
        "unvite.toml",
        &format!(
            "[server.proxy]
            '/api' = 'http://127.0.0.1:{port}/base'
            '/api/v2' = {{ target = 'http://127.0.0.1:{port}', rewrite = ['^/api', ''] }}
            '^/item/\\d+$' = 'http://127.0.0.1:{port}'
            '/gone' = 'http://127.0.0.1:1'"
        ),
    );
    let server = app.serve("dev", 5430);
    let api = server.get("/api/a?b=c");
    assert!(api.starts_with("GET /base/api/a?b=c "), "{api}");
    assert!(api.contains(&format!("host: 127.0.0.1:{port}")), "{api}");
    let second = server.get("/api/v2/a");
    assert!(second.starts_with("GET /v2/a "), "{second}");
    assert!(second.contains(&format!("host: {}", server.host)), "{second}");
    assert!(server.get("/item/12").starts_with("GET /item/12 "));
    assert!(server.get("/item/a").contains("<html"));
    assert_eq!(server.ask("/gone", &[]).0, 502);
}

#[test]
fn takes_the_next_port() {
    let app = App::new("port");
    let first = app.serve("dev", 5440);
    let second = app.serve("dev", 5440);
    assert_ne!(first.host, second.host);
    let port = first.host.rsplit(':').next().expect("a port");
    let strict = app.command("dev").args(["--strictPort", "--port", port]).output();
    let strict = strict.expect("unvite does not start");
    assert!(!strict.status.success());
    let error = String::from_utf8_lossy(&strict.stderr);
    assert!(error.contains(&format!("Port {port} is already in use")), "{error}");
}

#[test]
fn serves_the_build() {
    let app = App::new("preview");
    app.write("node_modules/react/jsx-runtime.js", "export const jsx = (type) => type");
    app.write("server.toml", "");
    let missing = app.command("preview").output().expect("unvite does not start");
    assert!(String::from_utf8_lossy(&missing.stderr).contains("Did you build your project?"));

    let built = app.command("build").output().expect("unvite does not start");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let output = String::from_utf8_lossy(&built.stdout);
    for expected in ["building for production...", "dist/index.html", "gzip: ", "✓ built in "] {
        assert!(output.contains(expected), "the output has no {expected}: {output}");
    }

    let server = app.serve("preview", 5450);
    let page = server.get("/");
    assert!(page.contains("src=\"/assets/index."), "{page}");
    assert_eq!(server.get("/a/page"), page);
    assert_eq!(server.ask("/a.js", &[("sec-fetch-dest", "script")]).0, 404);
}

/// What an app with more options of Vite has on the dev server.
#[test]
fn serves_an_app_at_a_base() {
    let app = App::new("base");
    app.write(
        "unvite.toml",
        "base = '/app/'
        define.__NAME__ = '1'
        appType = 'mpa'
        input = ['index.html', 'other/index.html']
        plugins = [{ use = 'static-copy', targets = [{ src = 'node_modules/react/*', dest = 'lib' }] }]
        worker.format = 'es'
        server.hmr = { overlay = false, clientPort = 443, protocol = 'wss' }",
    );
    app.write(
        "index.html",
        r#"<html><head><link rel="icon" href="./src/icon.svg"></head><body>
        <script type="module">import "./src/main"; console.log("an inline script")</script></body></html>"#,
    );
    app.write("other/index.html", "<html><head></head><body>the other page</body></html>");
    app.write("src/icon.svg", "<svg/>");
    app.write("secret.txt", "a secret");
    app.write("public/robots.txt", "a public file");
    app.write("src/worker.ts", "postMessage('a message of the worker')");
    app.write("src/app.module.css", ".title { color: red }");
    app.write("src/big.png", &"big".repeat(2000));
    app.write(
        "src/main.tsx",
        "import styles from './app.module.css'
        import picture from './big.png'
        import Worker from './worker?worker'
        console.log(styles.title, picture, new Worker(), import.meta.env.BASE_URL)",
    );
    let server = app.serve("dev", 5460);
    let start = Instant::now();
    while !server.get("/app/").contains("assets/index.js") && start.elapsed() < PATIENCE {
        thread::sleep(Duration::from_millis(50));
    }

    let page = server.get("/app/");
    for expected in
        ["src=\"/app/@vite/client\"", "src=\"/app/assets/index.js\"", "href=\"/app/src/icon.svg\""]
    {
        assert!(page.contains(expected), "the page has no {expected}: {page}");
    }
    let code = server.get("/app/assets/index.js");
    for expected in ["an inline script", "_title_", "updateStyle(", "\"/app/\"", "/app/assets/big-"]
    {
        assert!(code.contains(expected), "the code has no {expected}: {code}");
    }
    assert!(!code.contains("\"/@vite/client\""), "{code}");
    let (_, worker) = code.split_once("/app/assets/worker").expect("the worker has no URL");
    let worker = worker.split('"').next().expect("its name");
    assert!(server.get(&format!("/app/assets/worker{worker}")).contains("a message of the worker"));
    let client = server.get("/app/@vite/client");
    for expected in ["\"/app/@rolldown/runtime\"", "\"wss\"", "443"] {
        assert!(client.contains(expected), "the client has no {expected}");
    }

    assert_eq!(server.get("/app/src/icon.svg"), "<svg/>");
    assert_eq!(server.get("/app/robots.txt"), "a public file");
    assert!(server.get("/app/lib/jsx-dev-runtime.js").contains("jsxDEV"));
    assert!(server.get("/app/other/").contains("the other page"));
    for path in ["/app/secret.txt", "/app/@fs/etc/hosts", "/app/a/page", "/robots.txt"] {
        assert_eq!(server.ask(path, &[]).0, 404, "{path}");
    }
    let (_, _, hint) = server.ask("/other/", &[("accept", "text/html")]);
    assert!(hint.contains("did you mean to visit <a href=\"/app/other/\">"), "{hint}");
    assert_eq!(server.get("/"), page, "the root leads to the app");

    // A change of a CSS module goes to the modules that import it.
    let origin = format!("http://{}", server.host);
    let (_, rest) = client.split_once("const wsToken = \"").expect("the client has no token");
    let token = rest.split('"').next().expect("a token");
    let mut page = server.connect(token, &origin).expect("no WebSocket");
    assert!(page.next(|message| message["type"] == "connected").is_some());
    app.write("src/app.module.css", ".title { color: green }");
    assert!(page.updates().contains("src/app.module.css"));
}

#[test]
fn serves_with_a_certificate() {
    let app = App::new("https");
    app.write("unvite.toml", "plugins = ['basic-ssl']\ndefine.__NAME__ = '1'");
    let server = app.serve("dev", 5470);
    let ask = || {
        Command::new("curl")
            .args(["--silent", "--cacert"])
            .arg(app.0.join("node_modules/.unvite/cert.pem"))
            .arg(format!("https://{}/@vite/client", server.host))
            .output()
            .expect("no curl")
    };
    let answer = ask();
    assert!(String::from_utf8_lossy(&answer.stdout).contains("WebSocket"), "{answer:?}");
}

#[test]
fn refuses_what_needs_a_server() {
    let app = App::new("start");
    for plugin in ["'tanstack-start'", "{ use = 'solid', ssr = true, start = true }"] {
        app.write("unvite.toml", &format!("plugins = [{plugin}]"));
        let output = app.command("dev").output().expect("unvite does not start");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && error.contains("has no dev server"), "{error}");
    }
}

/// The runtime in the page and the crate that writes the updates are one version.
#[test]
fn has_the_runtime_of_its_rolldown() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |file: &str| fs::read_to_string(root.join(file)).expect(file);
    let packages: Value = serde_json::from_str(&read("assets/dev/package.json")).expect("JSON");
    let version = packages["devDependencies"]["rolldown"].as_str().expect("a version");
    for name in ["rolldown", "rolldown_dev"] {
        let line = format!("{name} = \"={version}\"");
        assert!(read("Cargo.toml").contains(&line), "Cargo.toml has no {line}");
    }
}

#[test]
fn solid() {
    let app = App::new("solid");
    app.write("unvite.toml", "plugins = [\"solid\"]\ndefine.__NAME__ = '\"a name\"'");
    app.write("tsconfig.json", r#"{ "compilerOptions": { "jsx": "preserve" } }"#);
    app.write("node_modules/@solidjs/web/index.js", "export const template = (html) => () => html\nexport const createComponent = (run) => run()");
    app.write("node_modules/solid-js/refresh.js", "export const $$registry = () => 1, $$component = (all, name, run) => run, $$refresh = () => 'solid refresh'");
    let server = app.serve("dev", 5480);
    server.wait_for("<b>first text");
    let code = server.get("/assets/index.js");
    assert!(code.contains("solid refresh") && !code.contains("@react-refresh"), "{code}");
    app.write("src/app.tsx", "import './app.css'\nexport const App = () => <b>second text</b>");
    server.wait_for("<b>second text");
}

#[test]
fn stylex_follows_the_files() {
    let app = App::new("stylex");
    app.write("unvite.toml", "plugins = ['stylex']\ndefine.__NAME__ = '1'");
    app.write("node_modules/@stylexjs/stylex/index.js", "export const props = (...all) => all");
    let styles = |color: &str| {
        format!(
            "import * as stylex from '@stylexjs/stylex'
            const styles = stylex.create({{ app: {{ color: '{color}' }} }})
            export const App = () => <b {{...stylex.props(styles.app)}}>{color} text</b>"
        )
    };
    app.write("src/app.tsx", &styles("red"));
    let server = app.serve("dev", 5490);
    let page = server.wait_for("red text");
    assert!(page.contains("<style data-stylex>") && page.contains("{color:red}"), "{page}");
    let mut client = server.connect(&server.token(), &format!("http://{}", server.host)).unwrap();

    app.write("src/app.tsx", &styles("blue"));
    server.wait_for("blue text");
    let message = client.next(|message| message["event"] == "unvite:stylex").unwrap();
    let css = message["data"].as_str().expect("a stylesheet");
    assert!(css.contains("{color:blue}") && !css.contains("{color:red}"), "{css}");

    // The server stays when a style is wrong.
    app.write(
        "src/app.tsx",
        "import * as stylex from '@stylexjs/stylex'\nstylex.create({ a: {} })",
    );
    thread::sleep(Duration::from_millis(500));
    app.write("src/app.tsx", &styles("green"));
    assert!(server.wait_for("green text").contains("{color:green}"));
}
