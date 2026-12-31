//! Who can read what the server sends: the source of an app is not for the other pages that the
//! browser has open.

use std::{net::IpAddr, sync::Arc};

use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, uri::Authority},
    middleware::Next,
    response::{IntoResponse, Response},
};
use tower_http::cors::{AllowHeaders, AllowOrigin, Any, CorsLayer};
use url::Url;

use crate::config::{AllowedHosts, FILE, Host, Server};

/// The names that the server answers to. Without them, a page could point its own domain at this
/// computer.
pub struct Hosts {
    /// Any name if there is no list.
    names: Option<Vec<String>>,
    section: &'static str,
}

impl Hosts {
    pub fn new(server: &Server, section: &'static str) -> Self {
        let own = match &server.host {
            Some(Host::Name(name)) => Some(name.clone()),
            _ => None,
        };
        let names = match &server.allowed_hosts {
            Some(AllowedHosts::All(true)) => None,
            Some(AllowedHosts::Names(names)) => Some(names.iter().cloned().chain(own).collect()),
            _ => Some(own.into_iter().collect()),
        };
        Self { names, section }
    }

    /// The name that a request asks for, if it cannot have it.
    pub fn refused(&self, headers: &HeaderMap) -> Option<String> {
        let names = self.names.as_ref()?;
        let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or("");
        let name = host.parse::<Authority>().map_or(String::new(), |it| it.host().to_lowercase());
        let is_allowed = name == "localhost"
            || name.ends_with(".localhost")
            || name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
            || names.iter().any(|allowed| match allowed.strip_prefix('.') {
                Some(domain) => name == domain || name.ends_with(allowed.as_str()),
                None => name == *allowed,
            });
        (!is_allowed).then_some(name)
    }
}

pub async fn check_host(State(hosts): State<Arc<Hosts>>, request: Request, next: Next) -> Response {
    let Some(name) = hosts.refused(request.headers()) else {
        return next.run(request).await;
    };
    let text = format!(
        "Blocked request. This host ({name:?}) is not allowed.\nTo allow this host, add {name:?} \
         to `{}.allowedHosts` in {FILE}.",
        hosts.section
    );
    (StatusCode::FORBIDDEN, text).into_response()
}

/// By default, pages of this computer can read what the server sends.
pub fn cors(server: &Server) -> Option<CorsLayer> {
    let origins = match server.cors {
        Some(true) => AllowOrigin::from(Any),
        Some(false) => return None,
        None => AllowOrigin::predicate(|origin, _| is_local(origin)),
    };
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::PUT,
            Method::PATCH,
            Method::POST,
            Method::DELETE,
        ])
        .allow_headers(AllowHeaders::mirror_request());
    Some(cors)
}

fn is_local(origin: &HeaderValue) -> bool {
    let Some(url) = origin.to_str().ok().and_then(|origin| Url::parse(origin).ok()) else {
        return false;
    };
    ["http", "https"].contains(&url.scheme())
        && url.host_str().is_some_and(|host| {
            ["localhost", "127.0.0.1", "[::1]"].contains(&host) || host.ends_with(".localhost")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refuses(allowed: AllowedHosts, host: &'static str) -> bool {
        let server = Server { allowed_hosts: Some(allowed), ..Default::default() };
        let headers = HeaderMap::from_iter([(header::HOST, HeaderValue::from_static(host))]);
        Hosts::new(&server, "server").refused(&headers).is_some()
    }

    #[test]
    fn hosts() {
        let names = || AllowedHosts::Names(vec!["one.example".into(), ".all.example".into()]);
        for host in [
            "localhost:5173",
            "app.localhost",
            "127.0.0.1:5173",
            "192.168.1.4",
            "[::1]:5173",
            "ONE.example",
            "all.example",
            "a.b.all.example:80",
        ] {
            assert!(!refuses(names(), host), "{host}");
        }
        for host in ["", "example.com", "two.one.example", "notall.example", "localhost.example"] {
            assert!(refuses(names(), host), "{host}");
        }
        assert!(!refuses(AllowedHosts::All(true), "example.com"));
        assert!(refuses(AllowedHosts::All(false), "example.com"));
    }

    #[test]
    fn origins() {
        for origin in ["http://localhost:3000", "https://a.localhost", "http://[::1]:80"] {
            assert!(is_local(&HeaderValue::from_static(origin)), "{origin}");
        }
        for origin in ["null", "https://example.com", "http://localhost.example", "file://"] {
            assert!(!is_local(&HeaderValue::from_static(origin)), "{origin}");
        }
    }
}
