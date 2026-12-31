//! Files, and which page a path stands for.

use std::path::Path;

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use percent_encoding::percent_decode_str;
use tower::ServiceExt;
use tower_http::services::ServeDir;
use xxhash_rust::xxh3::xxh3_64;

use crate::config::AppType;

/// The browser asks each time whether its copy is current.
pub const NO_CACHE: HeaderValue = HeaderValue::from_static("no-cache");

/// The path of a request, without the slash at its start.
pub fn path_of(parts: &Parts) -> Option<String> {
    let path = percent_decode_str(parts.uri.path()).decode_utf8().ok()?;
    Some(path.trim_start_matches('/').to_string())
}

/// The file of `folder` for a request, if it has one.
pub async fn in_folder(folder: &Path, parts: &Parts) -> Option<Response> {
    if parts.method != Method::GET && parts.method != Method::HEAD {
        return None;
    }
    let request = Request::from_parts(parts.clone(), Body::empty());
    let files = ServeDir::new(folder).append_index_html_on_directories(false);
    let mut response = files.oneshot(request).await.into_response();
    if [StatusCode::NOT_FOUND, StatusCode::TEMPORARY_REDIRECT].contains(&response.status()) {
        return None;
    }
    response.headers_mut().insert(header::CACHE_CONTROL, NO_CACHE);
    Some(response)
}

/// A file of the computer. The caller knows that the page can have it.
pub async fn at_path(path: &Path, headers: &HeaderMap) -> Option<Response> {
    let content = tokio::fs::read(path).await.ok()?;
    Some(from_memory(&path.to_string_lossy(), &content, headers))
}

/// A file from the memory. `path` says its type.
pub fn from_memory(path: &str, content: &[u8], headers: &HeaderMap) -> Response {
    let etag = format!("W/\"{:016x}\"", xxh3_64(content));
    if headers.get(header::IF_NONE_MATCH).is_some_and(|known| known.as_bytes() == etag.as_bytes()) {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let mime = mime_guess::from_path(path).first_or_octet_stream().to_string();
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_str(&mime)),
        (header::ETAG, HeaderValue::from_str(&etag)),
        (header::CACHE_CONTROL, Ok(NO_CACHE)),
    ];
    let headers = headers.into_iter().filter_map(|(name, value)| Some((name, value.ok()?)));
    (HeaderMap::from_iter(headers), content.to_vec()).into_response()
}

/// The page that a browser gets for a path: the HTML file there, or index.html of a single-page
/// app, whose script knows what to show. `has` says whether there is such a file.
pub fn page_for(parts: &Parts, app_type: AppType, has: impl Fn(&str) -> bool) -> Option<String> {
    let header = |name: &str| parts.headers.get(name).and_then(|value| value.to_str().ok());
    let accept = header("accept").unwrap_or_default();
    let is_page = [Method::GET, Method::HEAD].contains(&parts.method)
        && (accept.is_empty() || accept.contains("text/html") || accept.contains("*/*"))
        && header("sec-fetch-dest") != Some("script")
        && parts.uri.path() != "/favicon.ico";
    if !is_page {
        return None;
    }
    let path = path_of(parts)?;
    let own = if path.ends_with(".html") {
        path
    } else if path.is_empty() || path.ends_with('/') {
        format!("{path}index.html")
    } else {
        format!("{path}.html")
    };
    let index = (app_type == AppType::Spa).then(|| "index.html".to_string());
    [Some(own), index].into_iter().flatten().find(|page| has(page))
}
