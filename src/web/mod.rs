//! What the dev server and the preview share.

mod base;
pub mod files;
mod guard;
mod listen;
mod proxy;
pub mod terminal;
mod tls;

use std::sync::Arc;

use anyhow::Result;
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue},
    middleware::{self, Next},
    response::Response,
};
pub use guard::Hosts;
pub use listen::{Address, Listening};
use proxy::Proxies;
pub use proxy::{UPDATES, protocol};
pub use tls::own_certificate;
use tower::util::option_layer;

use crate::config::Server;

/// Puts what `[server]` or `[preview]` says around an app: the hosts, CORS, the proxy and the
/// headers. `section` is its name in unvite.toml. The app is at `base`, and does not know it.
pub fn guard(app: Router, server: &Server, section: &'static str, base: String) -> Result<Router> {
    let hosts = Arc::new(Hosts::new(server, section));
    let mut headers = HeaderMap::new();
    for (name, value) in server.headers.iter().flatten() {
        headers.insert(HeaderName::try_from(name)?, HeaderValue::try_from(value)?);
    }
    // The last layer sees a request first.
    Ok(app
        .layer(middleware::from_fn_with_state(Arc::from(base), base::strip))
        .layer(middleware::from_fn_with_state(Arc::new(Proxies::new(server)?), proxy::answer))
        .layer(option_layer(guard::cors(server)))
        .layer(middleware::from_fn_with_state(hosts, guard::check_host))
        .layer(middleware::from_fn_with_state(headers, add_headers)))
}

async fn add_headers(State(headers): State<HeaderMap>, request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().extend(headers);
    response
}
