//! HTTPS, with the certificate of `server.https` or one that the plugin `basic-ssl` makes.

use std::{
    fs, io,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use axum::serve::Listener;
use jiff::{ToSpan, Zoned};
use rcgen::{CertificateParams, KeyPair, date_time_ymd};
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc::{self, Receiver},
    task::JoinSet,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

use crate::config::Https;

/// Where a certificate stays, from the root, so that the browser asks about it one time.
const FOLDER: &str = "node_modules/.unvite";
/// How long it is good for.
const DAYS: i16 = 30;

pub fn acceptor(https: &Https) -> Result<TlsAcceptor> {
    let read = |file: &Path| format!("cannot read the certificate {}", file.display());
    let certificates = CertificateDer::pem_file_iter(&https.cert)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .with_context(|| read(&https.cert))?;
    let key = PrivateKeyDer::from_pem_file(&https.key).with_context(|| read(&https.key))?;
    #[expect(deprecated, reason = "it has no post-quantum keys, which a dev server can do without")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certificates, key)?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// Makes a certificate for this computer, if the last one is old.
pub fn own_certificate(root: &Path) -> Result<Https> {
    let folder = root.join(FOLDER);
    let https = Https { cert: folder.join("cert.pem"), key: folder.join("key.pem") };
    let limit = Duration::from_hours(24 * (DAYS.unsigned_abs() as u64 - 1));
    let age = fs::metadata(&https.cert)
        .and_then(|file| file.modified())
        .map(|time| SystemTime::now().duration_since(time).unwrap_or_default());
    if https.key.exists() && age.is_ok_and(|age| age < limit) {
        return Ok(https);
    }
    let names = ["localhost", "*.localhost", "127.0.0.1", "::1"].map(String::from);
    let mut params = CertificateParams::new(names)?;
    let day = |days: i16| -> Result<_> {
        let day = Zoned::now().checked_add(days.days())?.date();
        Ok(date_time_ymd(day.year().into(), day.month().try_into()?, day.day().try_into()?))
    };
    (params.not_before, params.not_after) = (day(-1)?, day(DAYS)?);
    let key = KeyPair::generate()?;
    let certificate = params.self_signed(&key)?;
    fs::create_dir_all(&folder)?;
    fs::write(&https.cert, certificate.pem())?;
    fs::write(&https.key, key.serialize_pem())?;
    Ok(https)
}

/// Gives the connections that are ready to talk. One that is slow does not stop the others.
pub struct TlsListener {
    connections: Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    address: SocketAddr,
    /// Stops when this drops.
    _task: JoinSet<()>,
}

impl TlsListener {
    pub fn new(listener: TcpListener, acceptor: TlsAcceptor) -> io::Result<Self> {
        let address = listener.local_addr()?;
        let (sender, connections) = mpsc::channel(64);
        let mut task = JoinSet::new();
        task.spawn(async move {
            let mut listener = listener;
            loop {
                let (stream, address) = Listener::accept(&mut listener).await;
                drop(stream.set_nodelay(true));
                let (sender, acceptor) = (sender.clone(), acceptor.clone());
                tokio::spawn(async move {
                    // A browser that does not know the certificate yet closes the connection.
                    if let Ok(stream) = acceptor.accept(stream).await {
                        drop(sender.send((stream, address)).await);
                    }
                });
            }
        });
        Ok(Self { connections, address, _task: task })
    }
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.connections.recv().await {
            Some(connection) => connection,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.address)
    }
}
