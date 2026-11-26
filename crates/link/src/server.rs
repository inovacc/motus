//! The server side of the link: a TLS listener that accepts exactly the stored pins, and tonic
//! served over it. No service logic is here: the caller passes an implementation of the generated
//! `Link` service, and each of its handlers can ask [`caller`] who is calling.
//!
//! What happens to a connection, in order:
//! 1. the address filter judges the source address, before any byte is read; a refused socket is
//!    closed;
//! 2. at most `max_handshakes` are in progress at once; over that the socket is closed at once;
//!    a task of its own runs the TLS handshake under a timeout, so a slow or silent client cannot
//!    stall the listener, and a failed handshake drops that connection only;
//! 3. the client certificate is accepted only if its pin is stored in the peer files at that
//!    moment (they are read at each handshake, so a peer removed from the store is refused on its
//!    next connection with no restart, and one added is accepted);
//! 4. the peer's name and pin, as resolved from the store at the handshake, travel with the
//!    connection to the handlers.
//!
//! Deviation: the original served its agent over tonic's own TLS with a fixed set of authority
//! certificates; here the TLS is built in `tls.rs` and tonic is only given the accepted streams.

use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Request;
use tonic::transport::server::Connected;

use crate::identity::{self, Identity};
use crate::pairing;
use crate::peers::Store;
use crate::proto::link_server::{Link, LinkServer};
use crate::tls;
pub use crate::tls::Stats;

/// The largest message either side accepts or sends: 32 MiB. A screenshot is raw bytes in
/// `ToolCallReply.png` (at most 3 MiB by the design), and bundles are streamed in chunks, so no
/// single message needs more; the limit is there so that nothing a peer sends can ask for more.
/// (tonic's own default is 4 MiB for decoding, which would refuse a large frame.)
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;

/// How long a TLS handshake may take, from the accepted socket to its end.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How many TLS handshakes may be in progress at once. A socket that arrives over the cap is
/// closed at once, not queued: what is not yet authenticated must not be able to use up the
/// machine. Established connections hold no permit.
pub const MAX_HANDSHAKES: usize = 64;

/// Who is calling, as resolved from the peer files at the TLS handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    /// The name of the stored peer whose pin the certificate has.
    pub name: String,
    /// The pin (lower-case hex SHA-256) of the certificate it presented.
    pub pin: String,
}

/// The caller of a request, or `None` when the request did not come through [`serve`].
pub fn caller<T>(request: &Request<T>) -> Option<&Caller> {
    request.extensions().get::<Caller>()
}

/// How a listener behaves.
pub struct Options {
    /// How long a handshake may take.
    pub handshake_timeout: Duration,
    /// How many handshakes may be in progress at once ([`MAX_HANDSHAKES`] in production); a socket
    /// over the cap is closed at once and counted in `Stats::refused_by_cap`.
    pub max_handshakes: usize,
    /// Judges a source address before any byte is read from it; `false` closes the socket.
    pub admit: Arc<dyn Fn(IpAddr) -> bool + Send + Sync>,
    /// Counters of what the listener did.
    pub stats: Arc<Stats>,
}

impl Options {
    /// The production options: a ten-second handshake, private and link-local sources only
    /// ([`pairing::lan_only`]).
    pub fn production() -> Options {
        Options {
            handshake_timeout: HANDSHAKE_TIMEOUT,
            max_handshakes: MAX_HANDSHAKES,
            admit: Arc::new(pairing::lan_only),
            stats: Arc::default(),
        }
    }
}

/// An accepted connection: the TLS stream and who is on the other end.
pub struct Accepted {
    inner: TlsStream<TcpStream>,
    caller: Caller,
}

impl std::fmt::Debug for Accepted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Accepted")
            .field("caller", &self.caller)
            .finish_non_exhaustive()
    }
}

impl Connected for Accepted {
    type ConnectInfo = Caller;

    fn connect_info(&self) -> Caller {
        self.caller.clone()
    }
}

impl AsyncRead for Accepted {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Accepted {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Why the server could not start or ended with an error.
#[derive(Debug)]
pub enum ServeError {
    /// The TLS configuration could not be built.
    Tls(String),
    /// The listener could not be used.
    Io(String),
    /// tonic's server failed.
    Server(String),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::Tls(e) => write!(f, "the TLS configuration: {e}"),
            ServeError::Io(e) => write!(f, "the listener: {e}"),
            ServeError::Server(e) => write!(f, "the server: {e}"),
        }
    }
}

impl std::error::Error for ServeError {}

/// The accepted connections of `listener`, as a stream, and the task that makes them. The accept
/// loop ends when the stream is dropped. Must be called inside a tokio runtime.
pub fn incoming(
    listener: std::net::TcpListener,
    store: &Store,
    identity: &Identity,
    options: Options,
) -> Result<ReceiverStream<io::Result<Accepted>>, ServeError> {
    listener
        .set_nonblocking(true)
        .map_err(|e| ServeError::Io(e.to_string()))?;
    let listener =
        tokio::net::TcpListener::from_std(listener).map_err(|e| ServeError::Io(e.to_string()))?;
    let verifier = Arc::new(tls::store_client_verifier(store, options.stats.clone()));
    let config =
        tls::server_config(identity, verifier).map_err(|e| ServeError::Tls(e.to_string()))?;
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let (tx, rx) = mpsc::channel(16);
    let store = store.clone();
    let permits = Arc::new(tokio::sync::Semaphore::new(options.max_handshakes));
    tokio::spawn(async move {
        loop {
            let (tcp, from) = tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok(pair) => pair,
                    // A failed accept (a connection reset before it was taken) is not the end.
                    Err(_) => continue,
                },
                () = tx.closed() => break,
            };
            // Before a single TLS byte is read: the address filter.
            if !(options.admit)(from.ip()) {
                options
                    .stats
                    .refused_by_filter
                    .fetch_add(1, Ordering::SeqCst);
                drop(tcp);
                continue;
            }
            // The cap on handshakes in progress: over it the socket is closed at once, not queued.
            let Ok(permit) = permits.clone().try_acquire_owned() else {
                options.stats.refused_by_cap.fetch_add(1, Ordering::SeqCst);
                drop(tcp);
                continue;
            };
            let (acceptor, store, tx, stats, limit) = (
                acceptor.clone(),
                store.clone(),
                tx.clone(),
                options.stats.clone(),
                options.handshake_timeout,
            );
            // A task of its own, so that a client that is slow or silent holds up nobody.
            tokio::spawn(async move {
                let accepted = handshake(tcp, &acceptor, &store, &stats, limit).await;
                // The permit is for the handshake only: an established connection holds none.
                drop(permit);
                if let Some(accepted) = accepted {
                    let _ = tx.send(Ok(accepted)).await;
                }
            });
        }
    });
    Ok(ReceiverStream::new(rx))
}

async fn handshake(
    tcp: TcpStream,
    acceptor: &TlsAcceptor,
    store: &Store,
    stats: &Stats,
    limit: Duration,
) -> Option<Accepted> {
    stats.handshakes_begun.fetch_add(1, Ordering::SeqCst);
    let failed = || {
        stats.handshakes_failed.fetch_add(1, Ordering::SeqCst);
    };
    let Ok(Ok(tls)) = tokio::time::timeout(limit, acceptor.accept(tcp)).await else {
        failed();
        return None;
    };
    // Who it is, resolved again from the store: the verifier has judged the certificate, and
    // this gives the name. A peer that vanished in between has no name and is dropped.
    let pin = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|certs| certs.first())
        .map(|cert| identity::pin(cert));
    let peer = pin
        .as_deref()
        .and_then(|pin| tls::peer_with_pin(store, pin));
    match (pin, peer) {
        (Some(pin), Some(peer)) => Some(Accepted {
            inner: tls,
            caller: Caller {
                name: peer.name,
                pin,
            },
        }),
        _ => {
            failed();
            None
        }
    }
}

/// Serves `implementation` of the `Link` service on `listener` until `shutdown` completes. Each
/// message is limited to [`MAX_MESSAGE_BYTES`] both ways.
pub async fn serve<T: Link>(
    listener: std::net::TcpListener,
    implementation: T,
    store: &Store,
    identity: &Identity,
    options: Options,
    shutdown: impl Future<Output = ()>,
) -> Result<(), ServeError> {
    let incoming = incoming(listener, store, identity, options)?;
    let service = LinkServer::new(implementation)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES);
    tonic::transport::Server::builder()
        .add_service(service)
        .serve_with_incoming_shutdown(incoming, shutdown)
        .await
        .map_err(|e| ServeError::Server(e.to_string()))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::peers::Peer;
    use rustls::client::ResolvesClientCert;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
    use rustls::sign::CertifiedKey;
    use tokio::io::AsyncReadExt;
    use tokio_stream::StreamExt;

    #[derive(Debug)]
    struct Presents(Arc<CertifiedKey>);

    impl ResolvesClientCert for Presents {
        fn resolve(&self, _: &[&[u8]], _: &[rustls::SignatureScheme]) -> Option<Arc<CertifiedKey>> {
            Some(self.0.clone())
        }

        fn has_certs(&self) -> bool {
            true
        }
    }

    fn identity_in(dir: &std::path::Path, name: &str) -> Identity {
        identity::load_or_create(&dir.join("link"), name).unwrap()
    }

    /// A client that presents `cert_of`'s certificate and signs the handshake with `key_of`'s key.
    /// Returns what the client's first read after its handshake gave (`Err` is an alert from the
    /// server), and whether the server's stream produced a connection.
    async fn handshake_with(
        server_pin_of: &Identity,
        cert_of: &Identity,
        key_of: &Identity,
        server_store: &Store,
        server_identity: &Identity,
    ) -> (Option<Result<usize, std::io::Error>>, bool, Arc<Stats>) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let options = Options {
            admit: Arc::new(|_| true),
            ..Options::production()
        };
        let stats = options.stats.clone();
        let mut incoming = incoming(listener, server_store, server_identity, options).unwrap();

        let provider = tls::provider();
        let signing = provider
            .key_provider
            .load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                key_of.private_key_pkcs8().to_vec(),
            )))
            .unwrap();
        let certified = CertifiedKey::new(
            vec![CertificateDer::from(cert_of.certificate_der.clone())],
            signing,
        );
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(tls::pinned_server_verifier(
                &server_pin_of.pin,
            )))
            .with_client_cert_resolver(Arc::new(Presents(Arc::new(certified))));
        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut stream = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from(tls::SERVER_NAME).unwrap(), tcp)
            .await
            .expect("the client's own handshake");
        let mut buf = [0u8; 64];
        // `None`: the server stayed silent (there is no HTTP/2 here), which is what a server that
        // accepted the client does; `Some(Err)` is an alert.
        let first = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut buf))
            .await
            .ok();
        let produced = tokio::time::timeout(Duration::from_millis(300), incoming.next())
            .await
            .is_ok_and(|item| item.is_some());
        (first, produced, stats)
    }

    /// The certificate is a stored pin, but the handshake is signed with another key: the
    /// provider's signature check refuses it. (With the right key the same path accepts: the
    /// control that shows the refusal is the signature's.)
    #[tokio::test]
    async fn a_pinned_certificate_signed_with_another_key_is_refused_by_the_signature_check() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs: Vec<_> = ["server", "client", "forger"]
            .iter()
            .map(|n| {
                let d = tmp.path().join(n);
                std::fs::create_dir_all(&d).unwrap();
                d
            })
            .collect();
        let server = identity_in(&dirs[0], "server");
        let client = identity_in(&dirs[1], "client");
        let forger = identity_in(&dirs[2], "forger");
        let store = Store::new(&dirs[0].join("link"));
        store
            .put(&Peer {
                name: "client".into(),
                pin: client.pin.clone(),
                host: "127.0.0.1".into(),
                last_address: None,
                grants: vec![],
                suspended: false,
            })
            .unwrap();

        // Control: the client's own key. Its certificate is a pin and the signature is its own.
        let (first, produced, stats) =
            handshake_with(&server, &client, &client, &store, &server).await;
        assert!(produced, "the genuine client was not accepted");
        assert!(
            first.is_none(),
            "an alert reached the genuine client: {first:?}"
        );
        assert_eq!(stats.client_certificates_checked.load(Ordering::SeqCst), 1);

        // The forger signs with its own key under the client's certificate.
        let (first, produced, stats) =
            handshake_with(&server, &client, &forger, &store, &server).await;
        assert!(!produced, "a forged handshake produced a connection");
        assert!(
            matches!(first, Some(Err(_))),
            "no alert reached the client: {first:?}"
        );
        // The certificate passed the pin check; it is the signature that failed.
        assert_eq!(stats.client_certificates_checked.load(Ordering::SeqCst), 1);
        assert_eq!(stats.handshakes_failed.load(Ordering::SeqCst), 1);
    }
}
