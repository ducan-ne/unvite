//! `base`: the app is not at the root of its server.

use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};

/// Takes the base from the path of a request. The answers are those of Vite.
pub async fn strip(State(base): State<Arc<str>>, mut request: Request, next: Next) -> Response {
    let uri = request.uri();
    let (path, query) = (uri.path().to_string(), uri.query().map(|query| format!("?{query}")));
    let query = query.unwrap_or_default();
    if let Some(rest) = path.strip_prefix(&*base) {
        if let Ok(uri) = format!("/{rest}{query}").parse() {
            *request.uri_mut() = uri;
        }
        return next.run(request).await;
    }
    if ["/", "/index.html"].contains(&path.as_str()) {
        let location = format!("{base}{query}");
        return (StatusCode::FOUND, [(header::LOCATION, location)]).into_response();
    }
    let page = match format!("{path}/") == *base {
        true => base.to_string(),
        false => format!("{base}{}{query}", path.trim_start_matches('/')),
    };
    let text = format!(
        "The server is configured with a public base URL of {base} - did you mean to visit"
    );
    let accept = request.headers().get(header::ACCEPT).and_then(|accept| accept.to_str().ok());
    if accept.is_some_and(|accept| accept.contains("text/html")) {
        let page = page.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
        let html = format!("{text} <a href=\"{page}\">{page}</a> instead?");
        return (StatusCode::NOT_FOUND, Html(html)).into_response();
    }
    (StatusCode::NOT_FOUND, format!("{text} {page} instead?")).into_response()
}
