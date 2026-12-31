//! `proxy`: the paths that another server answers, such as an API.

use std::sync::Arc;

use anyhow::{Context, Result};
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, Version, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::{TokioExecutor, TokioIo},
};
use owo_colors::OwoColorize;
use regex::Regex;
use rustls::crypto::ring;
use tokio::io::copy_bidirectional;
use url::Url;

use super::terminal;
use crate::config::Server;

/// The protocol of the WebSocket for updates, which is never for another server.
pub const UPDATES: &str = "vite-hmr";

enum Paths {
    Under(String),
    Like(Regex),
}

struct Rule {
    paths: Paths,
    target: Url,
    change_origin: bool,
    websockets: bool,
    rewrite: Option<(Regex, String)>,
}

pub struct Proxies {
    /// The longest key comes first: `/api/v2` wins over `/api`.
    rules: Vec<Rule>,
    client: Client<HttpsConnector<HttpConnector>, Body>,
}

fn is_websocket(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

/// The protocol that a browser asks for in a WebSocket.
pub fn protocol(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::SEC_WEBSOCKET_PROTOCOL)?.to_str().ok()
}

impl Proxies {
    pub fn new(server: &Server) -> Result<Self> {
        let mut own: Vec<_> = server.proxy.iter().flatten().collect();
        own.sort_by_key(|(paths, _)| std::cmp::Reverse(paths.len()));
        let rules = own.into_iter().map(|(paths, proxy)| {
            let options = proxy.options();
            let rewrite = match options.rewrite {
                Some((from, to)) => Some((Regex::new(&from)?, to)),
                None => None,
            };
            Ok(Rule {
                paths: match paths.strip_prefix('^') {
                    Some(_) => Paths::Like(Regex::new(paths)?),
                    None => Paths::Under(paths.clone()),
                },
                websockets: options.ws || options.target.starts_with("ws"),
                target: Url::parse(&options.target)?,
                change_origin: options.change_origin,
                rewrite,
            })
        });
        #[expect(
            deprecated,
            reason = "it has no post-quantum keys, which a dev server can do without"
        )]
        let provider = ring::default_provider();
        let connector = HttpsConnectorBuilder::new()
            .with_provider_and_webpki_roots(provider)?
            .https_or_http()
            .enable_http1()
            .build();
        Ok(Self {
            rules: rules.collect::<Result<_>>()?,
            client: Client::builder(TokioExecutor::new()).build(connector),
        })
    }

    fn rule(&self, path: &str, is_websocket: bool) -> Option<&Rule> {
        self.rules.iter().find(|rule| {
            let matches = match &rule.paths {
                Paths::Under(start) => path.starts_with(start),
                Paths::Like(pattern) => pattern.is_match(path),
            };
            matches && (rule.websockets || !is_websocket)
        })
    }

    async fn forward(&self, rule: &Rule, mut request: Request, path: &str) -> Result<Response> {
        let path = match &rule.rewrite {
            Some((from, to)) => from.replace(path, to),
            None => path.into(),
        };
        let scheme =
            if ["https", "wss"].contains(&rule.target.scheme()) { "https" } else { "http" };
        let authority = rule.target.authority();
        let folder = rule.target.path().trim_end_matches('/');
        let origin = format!("{scheme}://{authority}");
        *request.uri_mut() = format!("{origin}{folder}{path}").parse::<Uri>()?;
        *request.version_mut() = Version::HTTP_11;
        if rule.change_origin {
            request.headers_mut().insert(header::HOST, HeaderValue::from_str(authority)?);
        }
        let browser = is_websocket(request.headers()).then(|| hyper::upgrade::on(&mut request));
        if browser.is_none() {
            request.headers_mut().remove(header::CONNECTION);
        }
        let mut response = self
            .client
            .request(request)
            .await
            .with_context(|| format!("no answer from {origin}"))?;
        if let Some(browser) = browser
            && response.status() == StatusCode::SWITCHING_PROTOCOLS
        {
            let server = hyper::upgrade::on(&mut response);
            tokio::spawn(async move {
                if let (Ok(browser), Ok(server)) = (browser.await, server.await) {
                    // It ends when one of them goes away.
                    let _ =
                        copy_bidirectional(&mut TokioIo::new(browser), &mut TokioIo::new(server))
                            .await;
                }
            });
        }
        Ok(response.map(Body::new))
    }
}

pub async fn answer(State(proxies): State<Arc<Proxies>>, request: Request, next: Next) -> Response {
    let path = request.uri().path_and_query().map_or("/", |path| path.as_str()).to_string();
    let headers = request.headers();
    let rule = if protocol(headers) == Some(UPDATES) {
        None
    } else {
        proxies.rule(&path, is_websocket(headers))
    };
    let Some(rule) = rule else {
        return next.run(request).await;
    };
    proxies.forward(rule, request, &path).await.unwrap_or_else(|e| {
        terminal::error(&format!("{}\n{e:#}", format!("http proxy error: {path}").red()));
        StatusCode::BAD_GATEWAY.into_response()
    })
}
