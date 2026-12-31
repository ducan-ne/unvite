//! The addresses of a server.

use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use axum::{Router, serve::ListenerExt};
use tokio::{
    net::{TcpListener, TcpStream, lookup_host},
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

use super::tls::{self, TlsListener};
use crate::config::{Host, Https, Server};

/// What `[server]` or `[preview]` says about them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    host: Option<Host>,
    port: u16,
    is_strict: bool,
    https: Option<Https>,
}

impl Address {
    pub fn new(server: &Server, default_port: u16) -> Self {
        Self {
            host: server.host.clone(),
            port: server.port.unwrap_or(default_port),
            is_strict: server.strict_port.unwrap_or(false),
            https: server.https.clone(),
        }
    }
}

/// A server that listens.
pub struct Listening {
    /// None after it stopped.
    pub address: Option<Address>,
    pub port: u16,
    /// The path of the app.
    pub base: String,
    /// The names of this computer for itself.
    local: Vec<String>,
    /// The names for other computers, each with its interface.
    network: Vec<(String, String)>,
    tls: Option<TlsAcceptor>,
    listeners: Vec<TcpListener>,
    /// Stops when this drops.
    tasks: JoinSet<()>,
}

/// Whether another program answers at the port. The system lets a server listen on 127.0.0.1 while
/// another one has the port on all the addresses.
async fn is_taken(port: u16) -> bool {
    let connect = |ip: IpAddr| async move {
        let connection = TcpStream::connect(SocketAddr::new(ip, port));
        matches!(timeout(Duration::from_millis(200), connection).await, Ok(Ok(_)))
    };
    connect(Ipv4Addr::LOCALHOST.into()).await || connect(Ipv6Addr::LOCALHOST.into()).await
}

/// Listens on all of `ips`, or on none if one has the port taken.
async fn bind(ips: &[IpAddr], port: u16) -> Result<Option<Vec<TcpListener>>> {
    if is_taken(port).await {
        return Ok(None);
    }
    let mut listeners = Vec::new();
    for ip in ips {
        match TcpListener::bind(SocketAddr::new(*ip, port)).await {
            Ok(listener) => listeners.push(listener),
            Err(e) if e.kind() == ErrorKind::AddrInUse => return Ok(None),
            // A computer without IPv6 has the other address.
            Err(e) if e.kind() == ErrorKind::AddrNotAvailable && ips.len() > 1 => {}
            Err(e) => return Err(e).with_context(|| format!("cannot listen on {ip}:{port}")),
        }
    }
    Ok(Some(listeners))
}

impl Listening {
    /// Takes the port, or the next free one.
    pub async fn start(address: Address, base: String) -> Result<Self> {
        let tls = address.https.as_ref().map(tls::acceptor).transpose()?;
        let localhost = [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()];
        let ips: Vec<IpAddr> = match &address.host {
            None | Some(Host::All(false)) => localhost.to_vec(),
            Some(Host::Name(name)) if name == "localhost" => localhost.to_vec(),
            Some(Host::All(true)) => {
                vec![Ipv4Addr::UNSPECIFIED.into(), Ipv6Addr::UNSPECIFIED.into()]
            }
            Some(Host::Name(name)) => {
                let found = lookup_host((name.as_str(), 0)).await;
                let found = found.with_context(|| format!("`host`: {name} has no address"))?;
                found.map(|address| address.ip()).take(1).collect()
            }
        };
        let mut port = address.port;
        let listeners = loop {
            if let Some(listeners) = bind(&ips, port).await? {
                break listeners;
            }
            if address.is_strict {
                bail!("Port {port} is already in use");
            }
            println!("Port {port} is in use, trying another one...");
            port = port.checked_add(1).context("no port is free")?;
        };
        let mut local = vec!["localhost".to_string()];
        let mut network = Vec::new();
        match ips[0] {
            ip if ip.is_unspecified() => {
                network = if_addrs::get_if_addrs()?
                    .into_iter()
                    .filter(|interface| interface.ip().is_ipv4() && !interface.is_loopback())
                    .map(|interface| (interface.ip().to_string(), interface.name))
                    .collect();
            }
            ip if ip.is_loopback() => {}
            ip => {
                local.clear();
                let name = match &address.host {
                    Some(Host::Name(name)) => name.clone(),
                    _ => ip.to_string(),
                };
                network.push((name, String::new()));
            }
        }
        let (address, tasks) = (Some(address), JoinSet::new());
        Ok(Self { address, port, base, local, network, tls, listeners, tasks })
    }

    pub fn serve(&mut self, app: &Router) {
        for listener in self.listeners.drain(..) {
            let app = app.clone();
            if let Some(tls) = self.tls.clone() {
                self.tasks.spawn(async move {
                    if let Ok(listener) = TlsListener::new(listener, tls) {
                        drop(axum::serve(listener, app).await);
                    }
                });
            } else {
                let listener = listener.tap_io(|connection| drop(connection.set_nodelay(true)));
                self.tasks.spawn(async move { drop(axum::serve(listener, app).await) });
            }
        }
    }

    /// Lets go of the port.
    pub async fn stop(&mut self) {
        self.tasks.shutdown().await;
        self.address = None;
    }

    fn url_of(&self, host: &str) -> String {
        let scheme = if self.tls.is_some() { "https" } else { "http" };
        format!("{scheme}://{host}:{}{}", self.port, self.base)
    }

    /// The URLs for this computer.
    pub fn local(&self) -> Vec<String> {
        self.local.iter().map(|host| self.url_of(host)).collect()
    }

    /// The URLs for other computers, each with the name of its interface.
    pub fn network(&self) -> Vec<(String, &str)> {
        self.network.iter().map(|(host, name)| (self.url_of(host), name.as_str())).collect()
    }

    pub fn url(&self) -> String {
        let host = self.local.first().or(self.network.first().map(|(host, _)| host));
        self.url_of(host.map_or("localhost", String::as_str))
    }
}
