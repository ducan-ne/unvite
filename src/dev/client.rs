//! The code in the page that is not of the app: Vite's client, which applies the updates and shows
//! the errors, the runtime of Rolldown and React Refresh. assets/dev/package.json has their
//! versions.

use serde_json::json;

use crate::config::{FILE, Hmr, HmrOptions, Server};

/// The client, by the path that apps know from Vite. In the page, the base of the app comes before
/// this path and the next one.
pub const CLIENT: &str = "/@vite/client";
pub const RUNTIME: &str = "/@rolldown/runtime";
pub const RUNTIME_CODE: &str = include_str!("../../assets/dev/rolldown-runtime.mjs");
/// React Refresh, which is a module of the app.
pub const REFRESH: &str = "/@react-refresh";
pub const REFRESH_CODE: &str = include_str!("../../assets/dev/react-refresh.js");
const CODE: &str = include_str!("../../assets/dev/vite-client.mjs");
/// How often the client looks for a server that went away, in milliseconds.
const PING_INTERVAL: u32 = 30_000;

/// The URL of the client.
pub fn url(base: &str) -> String {
    format!("{base}{}", &CLIENT[1..])
}

/// The client for a server. `token` lets it open the WebSocket.
pub fn code(server: &Server, port: u16, base: &str, token: &str) -> String {
    let options = match &server.hmr {
        Some(Hmr::Options(options)) => options.clone(),
        _ => HmrOptions::default(),
    };
    let address = format!("localhost:{port}{base}");
    let values = [
        ("__BASE__", json!(base)),
        ("__HMR_BASE__", json!(base)),
        ("__HMR_CONFIG_NAME__", json!(FILE)),
        ("__HMR_DIRECT_TARGET__", json!(address)),
        ("__HMR_ENABLE_OVERLAY__", json!(options.overlay.unwrap_or(true))),
        // Without a value, they are those of the page.
        ("__HMR_HOSTNAME__", json!(options.host)),
        ("__HMR_PORT__", json!(options.client_port)),
        ("__HMR_PROTOCOL__", json!(options.protocol)),
        ("__HMR_PARTIAL_ACCEPT__", json!(false)),
        ("__HMR_TIMEOUT__", json!(PING_INTERVAL)),
        ("__SERVER_FORWARD_CONSOLE__", json!({ "enabled": false })),
        ("__SERVER_HOST__", json!(address)),
        ("__WS_TOKEN__", json!(token)),
    ];
    let code = CODE
        .replace("import \"@vite/env\";\n", "")
        .replace("\"rolldown/experimental/runtime\"", &format!("\"{base}{}\"", &RUNTIME[1..]));
    values.iter().fold(code, |code, (name, value)| code.replace(name, &value.to_string()))
}
