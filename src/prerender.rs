//! Writes the pages of an app as files, so that no request for them starts the Worker. The app
//! renders them itself: `wrangler dev`, or a command of the app, runs the Worker of the build.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::{Ipv4Addr, TcpListener},
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::LazyLock,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use fast_glob::glob_match;
use percent_encoding::percent_decode_str;
use regex::Regex;
use ureq::{
    Agent,
    http::header::{CONTENT_TYPE, HOST},
};
use url::Url;

use crate::{
    build::Project,
    config::{Prerender, is_pattern},
    html,
    sitemap::{self, Entry},
};

const WRANGLER: &str = "node_modules/wrangler/bin/wrangler.js";
const SITEMAP: &str = "sitemap.xml";
/// The name that Start gives it.
const SHELL: &str = "_shell.html";
/// With it, Start renders the root route only.
const SHELL_HEADER: &str = "X-TSS_SHELL";
/// React sends a page to a bot when all of it is ready, not in parts. The handler for Solid knows
/// this name.
pub const USER_AGENT: &str = "unvite prerender bot";
const TIMEOUT: Duration = Duration::from_secs(60);
const PARALLEL_REQUESTS: usize = 8;

static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<a\b[^>]*?\shref=["']([^"']+)["']"#).expect("a valid pattern"));

/// The Worker of the build on this computer.
struct Server {
    process: Child,
    address: String,
    host: String,
    agent: Agent,
}

struct Page {
    body: Vec<u8>,
    is_html: bool,
}

impl Server {
    fn start(root: &Path, client: &Path, server: &Path, config: &Prerender) -> Result<Self> {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port().to_string();
        let mut command = match &config.server {
            Some(line) => {
                let mut shell = Command::new("sh");
                shell.args(["-c", line]).env("PORT", &port).env("TSS_PRERENDERING", "true");
                shell
            }
            None => Self::wrangler(root, client, server, &config.origin, &port)?,
        };
        let process = command
            .current_dir(root)
            .stdin(Stdio::null())
            .spawn()
            .with_context(|| format!("cannot start {}", command.get_program().display()))?;
        let agent = Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_global(Some(TIMEOUT))
            .user_agent(USER_AGENT)
            .build()
            .new_agent();
        let host = config.origin.authority().to_string();
        let mut server = Self { process, address: format!("127.0.0.1:{port}"), host, agent };
        server.wait()?;
        Ok(server)
    }

    fn wrangler(
        root: &Path,
        client: &Path,
        server: &Path,
        origin: &Url,
        port: &str,
    ) -> Result<Command> {
        let wrangler = root
            .ancestors()
            .map(|folder| folder.join(WRANGLER))
            .find(|file| file.is_file())
            .context(
                "the app does not have wrangler to run its Worker, and [prerender] has no `server`",
            )?;
        let mut command = Command::new("node");
        command
            .arg(wrangler)
            .arg("dev")
            .arg(server.join("index.js"))
            .arg("--assets")
            .arg(client)
            .args(["--ip", "127.0.0.1", "--port", port, "--inspector-port", "0"])
            .args(["--host", origin.authority(), "--upstream-protocol", origin.scheme()])
            .args(["--var", "TSS_PRERENDERING:true", "--log-level", "error"])
            .arg("--show-interactive-dev-session=false");
        Ok(command)
    }

    fn wait(&mut self) -> Result<()> {
        let start = Instant::now();
        while std::net::TcpStream::connect(&self.address).is_err() {
            if let Some(status) = self.process.try_wait()? {
                bail!("the server of the build stopped: {status}");
            }
            ensure!(start.elapsed() < TIMEOUT, "the server of the build does not start");
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn get(&self, path: &str) -> Result<Page> {
        self.ask(path, false)
    }

    fn ask(&self, path: &str, is_shell: bool) -> Result<Page> {
        let address = format!("http://{}{path}", self.address);
        let mut request = self.agent.get(address).header(HOST, &self.host);
        if is_shell {
            request = request.header(SHELL_HEADER, "true");
        }
        let mut response = request.call()?;
        let status = response.status();
        ensure!(status == 200, "the Worker answers {status}");
        let is_html = response
            .headers()
            .get(CONTENT_TYPE)
            .is_some_and(|kind| kind.as_bytes().starts_with(b"text/html"));
        Ok(Page { body: response.body_mut().read_to_vec()?, is_html })
    }

    fn get_all(&self, paths: &[String]) -> Result<Vec<Page>> {
        thread::scope(|scope| {
            let requests: Vec<_> =
                paths.iter().map(|path| scope.spawn(move || self.get(path))).collect();
            requests
                .into_iter()
                .zip(paths)
                .map(|(request, path)| {
                    request.join().map_err(|_| anyhow!("a request failed"))?.context(path.clone())
                })
                .collect()
        })
    }
}

impl Drop for Server {
    /// Lets the server stop its own processes, which would outlive it otherwise.
    fn drop(&mut self) {
        let asked = cfg!(unix)
            && Command::new("kill")
                .arg(self.process.id().to_string())
                .status()
                .is_ok_and(|status| status.success());
        if !asked {
            self.process.kill().ok();
        }
        self.process.wait().ok();
    }
}

/// The paths of the app that a page links to.
fn links<'a>(html: &'a str, page: &'a Url) -> impl Iterator<Item = String> + 'a {
    LINK.captures_iter(html)
        .filter_map(|link| page.join(&link[1].replace("&amp;", "&")).ok())
        .filter(|link| link.origin() == page.origin())
        .map(|link| link.path().to_string())
}

/// The file that Cloudflare serves for `path` without a redirect.
fn file_of(path: &str, is_html: bool) -> Result<PathBuf> {
    let path = percent_decode_str(path).decode_utf8()?;
    let mut file = path.trim_start_matches('/').to_string();
    if is_html {
        if file.is_empty() || file.ends_with('/') {
            file.push_str("index.html");
        } else if !file.ends_with(".html") {
            file.push_str(".html");
        }
    }
    let file = PathBuf::from(file);
    let is_inside = file.components().all(|part| matches!(part, Component::Normal(_)));
    ensure!(is_inside && file.file_name().is_some(), "{path} is not the name of a file");
    Ok(file)
}

fn render(server: &Server, config: &Prerender) -> Result<BTreeMap<String, Page>> {
    let (patterns, mut next): (BTreeSet<_>, BTreeSet<_>) =
        config.pages.iter().cloned().partition(|page| is_pattern(page));
    let mut pages = BTreeMap::new();
    while !next.is_empty() {
        let mut found = BTreeSet::new();
        for paths in next.into_iter().collect::<Vec<_>>().chunks(PARALLEL_REQUESTS) {
            for (path, page) in paths.iter().zip(server.get_all(paths)?) {
                if page.is_html {
                    let html = String::from_utf8_lossy(&page.body);
                    found.extend(links(&html, &config.origin.join(path)?));
                }
                pages.insert(path.clone(), page);
            }
        }
        found.retain(|path| {
            !pages.contains_key(path) && patterns.iter().any(|pattern| glob_match(pattern, path))
        });
        next = found;
    }
    for pattern in &patterns {
        if !pages.keys().any(|path| glob_match(pattern, path)) {
            eprintln!("warning: prerender: no page links to {pattern}");
        }
    }
    Ok(pages)
}

/// Adds the pages and the sitemap to `client`. Returns the names of the files.
pub fn run(
    project: &Project,
    config: &Prerender,
    client: &Path,
    server: &Path,
) -> Result<Vec<String>> {
    let server = Server::start(&project.root, client, server, config)?;
    let shell = config.shell.as_ref().map(|path| server.ask(path, true).context("the shell"));
    let shell = shell.transpose()?;
    let pages = render(&server, config)?;
    drop(server);
    // The server has stopped: wrangler starts the Worker again for each new file.
    let mut files = Vec::new();
    let mut write = |file: &Path, content: &[u8]| -> Result<()> {
        let target = client.join(file);
        ensure!(!target.exists(), "public/ has {} already", file.display());
        fs::create_dir_all(target.parent().context("a page has no folder")?)?;
        fs::write(target, content)?;
        files.push(file.display().to_string());
        Ok(())
    };
    for (path, page) in &pages {
        write(&file_of(path, page.is_html)?, &page.body)?;
    }
    if let Some(shell) = &shell {
        ensure!(shell.is_html, "the shell is not HTML");
        write(Path::new(SHELL), &shell.body)?;
        if let Some(file) = &project.config.html.service_worker {
            let html = String::from_utf8_lossy(&shell.body);
            html::write_service_worker(&project.root, client, file, &html)?;
        }
    }
    // The app can have a sitemap of its own.
    if pages.is_empty() || client.join(SITEMAP).exists() {
        for plugin in &project.lua {
            plugin.refuse("sitemap", "the build makes no sitemap.xml")?;
        }
        return Ok(files);
    }
    let mut entries = pages
        .iter()
        .filter(|(_, page)| page.is_html)
        .filter_map(|(path, page)| {
            Entry::new(path, String::from_utf8_lossy(&page.body).into_owned())
        })
        .collect();
    for plugin in &project.lua {
        entries = plugin.sitemap(entries)?;
    }
    write(Path::new(SITEMAP), sitemap::render(&config.origin, &entries)?.as_bytes())?;
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        let file = |path, is_html| file_of(path, is_html).map(|file| file.display().to_string());
        for (path, expected) in [
            ("/", "index.html"),
            ("/about", "about.html"),
            ("/docs/", "docs/index.html"),
            ("/blog/v1.2", "blog/v1.2.html"),
            ("/blog/%E6%97%A5", "blog/日.html"),
        ] {
            assert_eq!(file(path, true).unwrap(), expected);
        }
        assert_eq!(file("/rss.xml", false).unwrap(), "rss.xml");
        assert!(file("/a%2F..%2F..%2Fb", true).is_err());
        assert!(file("/", false).is_err());
    }

    #[test]
    fn reads_a_page() {
        let page = Url::parse("https://a.example/blog/one").unwrap();
        let html = r##"<a class="x" href="/blog/two?a=1&amp;b=2#c">2</a><a data-href="/no">
            <a href='three'>3</a><a href="https://b.example/four"><a href="mailto:a@a.example">
            <link href="/style.css">"##;
        assert_eq!(links(html, &page).collect::<Vec<_>>(), ["/blog/two", "/blog/three"]);
    }
}
