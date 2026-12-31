//! `[server]` and `[preview]`: the options of Vite, with the same names and defaults.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use schemars::JsonSchema;
use serde::Deserialize;
use url::Url;

/// The dev server. `[preview]` takes from it what it does not have, but for `port` and `open`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Server {
    /// The address to listen on, or `true` for all of them. `localhost` by default.
    pub host: Option<Host>,
    /// 5173 for the dev server and 4173 for the preview. If it is taken, the next free one.
    pub port: Option<u16>,
    /// Stops if the port is taken.
    pub strict_port: Option<bool>,
    /// The files of a certificate. The plugin `basic-ssl` makes one.
    pub https: Option<Https>,
    /// Opens the browser: `true`, or the path of a page.
    pub open: Option<Open>,
    /// Paths that another server answers. A key is the start of a path, or a regular expression if
    /// it starts with `^`. The value is a URL, or a table with options.
    pub proxy: Option<BTreeMap<String, Proxy>>,
    /// Whether pages of any origin can read what the server sends. By default those of localhost
    /// can.
    pub cors: Option<bool>,
    /// The names of the server besides localhost and IP addresses, or `true` for any. One that
    /// starts with a dot stands for its subdomains too.
    pub allowed_hosts: Option<AllowedHosts>,
    /// Headers of each response.
    pub headers: Option<BTreeMap<String, String>>,
    /// `false` turns off hot updates. `{ overlay = false }` keeps errors out of the page.
    pub hmr: Option<Hmr>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Host {
    All(bool),
    Name(String),
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Open {
    Page(bool),
    Path(String),
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AllowedHosts {
    All(bool),
    Names(Vec<String>),
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Hmr {
    On(bool),
    Options(HmrOptions),
}

/// Where the page finds the server, if that is not where the page is from.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct HmrOptions {
    /// Whether errors show over the page. `true` by default.
    pub overlay: Option<bool>,
    /// `ws` or `wss`.
    pub protocol: Option<String>,
    pub host: Option<String>,
    /// The port that the page asks, such as that of a proxy.
    pub client_port: Option<u16>,
}

/// The files of a certificate, in the form PEM.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Https {
    pub cert: PathBuf,
    pub key: PathBuf,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Proxy {
    Target(String),
    Options(ProxyOptions),
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProxyOptions {
    pub target: String,
    /// Sends the host of the target instead of the one that the browser asked for.
    #[serde(default)]
    pub change_origin: bool,
    /// Passes WebSockets on too.
    #[serde(default)]
    pub ws: bool,
    /// Changes the path: a regular expression, and what replaces its first match.
    pub rewrite: Option<(String, String)>,
}

impl Proxy {
    pub fn options(&self) -> ProxyOptions {
        match self {
            Self::Target(target) => ProxyOptions {
                target: target.clone(),
                // As in Vite, where a URL alone has it.
                change_origin: true,
                ws: false,
                rewrite: None,
            },
            Self::Options(options) => options.clone(),
        }
    }
}

impl Server {
    /// Makes the paths of the certificate absolute.
    pub fn resolve_paths(&mut self, root: &Path) {
        if let Some(Https { cert, key }) = &mut self.https {
            *cert = super::absolute(root, &cert);
            *key = super::absolute(root, &key);
        }
    }

    pub fn check(&self) -> Result<()> {
        for (path, proxy) in self.proxy.iter().flatten() {
            let check = || {
                let ProxyOptions { target, rewrite, .. } = proxy.options();
                let url = Url::parse(&target).with_context(|| format!("`target`: {target}"))?;
                ensure!(
                    ["http", "https", "ws", "wss"].contains(&url.scheme()) && url.has_host(),
                    "`target` is a URL such as http://localhost:3000"
                );
                if let Some((from, _)) = rewrite {
                    Regex::new(&from).context("`rewrite`")?;
                }
                if path.starts_with('^') {
                    Regex::new(path)?;
                } else if !path.starts_with('/') {
                    bail!("it starts with neither / nor ^");
                }
                Ok(())
            };
            check().with_context(|| format!("proxy {path:?}"))?;
        }
        Ok(())
    }

    /// This, with what it does not have from `server`.
    pub fn or(self, server: &Self) -> Self {
        let server = server.clone();
        Self {
            host: self.host.or(server.host),
            port: self.port,
            strict_port: self.strict_port.or(server.strict_port),
            https: self.https.or(server.https),
            open: self.open,
            proxy: self.proxy.or(server.proxy),
            cors: self.cors.or(server.cors),
            allowed_hosts: self.allowed_hosts.or(server.allowed_hosts),
            headers: self.headers.or(server.headers),
            hmr: None,
        }
    }
}
