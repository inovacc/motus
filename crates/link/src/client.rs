//! The client side of the link: dial a paired peer by name and get a `Link` client whose
//! connection has been checked from both ends.
//!
//! The server must be the one certificate whose pin is stored for THAT peer name (not any stored
//! pin), so peer A cannot answer as peer B. The certificate's names are not checked: the client
//! always asks for the fixed server name `motus.link`, which the verifier ignores.
//!
//! Where to dial: the stored `host` first (every address it resolves to), then the stored
//! `last_address`. The address that worked is written back as `last_address`, only when it
//! changed.
//!
//! How `untrusted` is detected. A TLS handshake failure on this side (the server's certificate is
//! not the pinned one) ends `connect` with `untrusted`. In TLS 1.3 the SERVER's rejection of OUR
//! certificate arrives after this side's handshake already completed, so `connect` goes on to
//! wait for the first bytes of the HTTP/2 connection: a server that accepted us sends its
//! settings frame at once, and one that rejected us sends a TLS alert instead. An alert (or a
//! close or a reset) at that point is `untrusted`: this side has finished its handshake and
//! verified the server's pin, so it is the right machine and the address filter did not act (that
//! one drops a socket before any TLS byte, which is `unreachable`), and the only thing left that
//! ends the connection is the refusal of our certificate. (During OUR handshake, a close or a
//! reset is `unreachable`.) A server silent after the handshake is `unreachable`. The settings frame is replayed to the HTTP/2 layer, so
//! nothing is lost. No first-call error mapping is needed for this case.
//!
//! Deviation: the original dialed addresses from a node list over an authority-signed TLS; here
//! the address comes from the peer file.

use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tonic::transport::{Channel, Endpoint};

use crate::code::{Code, LinkError};
use crate::identity::Identity;
use crate::peers::{Entry, Store};
use crate::proto::link_client::LinkClient;
use crate::server::MAX_MESSAGE_BYTES;
use crate::tls;

/// What an addresses resolver is: a host name and a port in, addresses out.
pub type Resolver = Arc<dyn Fn(&str, u16) -> Vec<SocketAddr> + Send + Sync>;

/// The system's resolver (DNS, hosts file, and what Windows adds). An address literal resolves
/// to itself.
pub fn system_resolver() -> Resolver {
    Arc::new(|host, port| {
        (host, port)
            .to_socket_addrs()
            .map(|addrs| addrs.collect())
            .unwrap_or_default()
    })
}

/// How long each step of a connection may take.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// For the TCP connection to one address.
    pub connect: Duration,
    /// For the TLS handshake and for the first bytes of the server after it.
    pub handshake: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            connect: Duration::from_secs(5),
            handshake: Duration::from_secs(10),
        }
    }
}

/// How to reach a peer.
#[derive(Clone)]
pub struct Options {
    /// The link port of the peer.
    pub port: u16,
    pub timeouts: Timeouts,
    pub resolver: Resolver,
}

impl Options {
    pub fn new(port: u16) -> Options {
        Options {
            port,
            timeouts: Timeouts::default(),
            resolver: system_resolver(),
        }
    }
}

/// The TLS stream with the bytes that were read ahead put back in front.
struct Replay {
    prefix: Vec<u8>,
    at: usize,
    inner: TlsStream<TcpStream>,
}

impl AsyncRead for Replay {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.at < self.prefix.len() {
            let n = buf.remaining().min(self.prefix.len() - self.at);
            let from = self.at;
            buf.put_slice(&self.prefix[from..from + n]);
            self.at += n;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Replay {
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

/// The addresses to try, in order: what the host name resolves to, then the last address that
/// worked (an IP, or IP and port; the port is the link port when there is none).
fn candidates(
    mut addrs: Vec<SocketAddr>,
    last_address: Option<&str>,
    port: u16,
) -> Vec<SocketAddr> {
    if let Some(last) = last_address {
        let parsed = last.parse::<SocketAddr>().ok().or_else(|| {
            last.parse::<IpAddr>()
                .ok()
                .map(|ip| SocketAddr::new(ip, port))
        });
        if let Some(addr) = parsed
            && !addrs.contains(&addr)
        {
            addrs.push(addr);
        }
    }
    addrs
}

/// An error DURING our own TLS handshake. A closed or reset connection there is silence
/// (`unreachable`: the peer does not answer us, as when an address filter drops the socket before
/// a TLS byte); anything else the TLS layer objected to (the server's certificate is not the
/// pinned one) is `untrusted`. After the handshake is complete the same events mean something
/// else, and `connect` does not use this function for them (see the module documentation).
fn classify(error: &io::Error) -> Code {
    match error.kind() {
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => Code::Unreachable,
        _ => Code::Untrusted,
    }
}

/// Connects to the peer called `peer_name` in `store`. A peer that is unknown, unreadable or
/// suspended is refused before anything is dialed (`untrusted`, `peer_suspended`). The errors are
/// `unreachable` (no address answered, or the handshake got no answer), `untrusted` (a handshake
/// that either side refused) and nothing else.
pub async fn connect(
    store: &Store,
    identity: &Identity,
    peer_name: &str,
    options: &Options,
) -> Result<LinkClient<Channel>, LinkError> {
    let peer = match store.read(peer_name) {
        Entry::Readable(peer) => peer,
        Entry::Unreadable { .. } => {
            return Err(LinkError::new(Code::Untrusted, "no such peer"));
        }
    };
    if peer.suspended {
        return Err(LinkError::new(
            Code::PeerSuspended,
            "this peer is suspended here; resume it first",
        ));
    }
    let config = tls::client_config(identity, &peer.pin)
        .map_err(|e| LinkError::new(Code::Untrusted, format!("the TLS configuration: {e}")))?;
    let connector = TlsConnector::from(Arc::new(config));
    let server_name = ServerName::try_from(tls::SERVER_NAME)
        .map_err(|_| LinkError::new(Code::Untrusted, "the server name"))?;

    let host = peer.host.clone();
    let resolver = options.resolver.clone();
    let port = options.port;
    let resolved = {
        let host = host.clone();
        // A resolver may block (DNS), so it does not run on the runtime's threads, and it is
        // under the connect timeout: one that does not return is as good as one that found
        // nothing, and the last address is still tried. (The blocked thread ends when the
        // resolver does; it is not waited for.)
        let task = tokio::task::spawn_blocking(move || resolver(&host, port));
        tokio::time::timeout(options.timeouts.connect, task)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    };
    let addrs = candidates(resolved, peer.last_address.as_deref(), port);

    let mut reached = None;
    for addr in addrs {
        if let Ok(Ok(tcp)) =
            tokio::time::timeout(options.timeouts.connect, TcpStream::connect(addr)).await
        {
            reached = Some((addr, tcp));
            break;
        }
    }
    let Some((addr, tcp)) = reached else {
        return Err(LinkError::new(
            Code::Unreachable,
            format!("nothing answered at {host} or at its last address"),
        ));
    };

    let mut tls = match tokio::time::timeout(
        options.timeouts.handshake,
        connector.connect(server_name, tcp),
    )
    .await
    {
        Ok(Ok(tls)) => tls,
        Ok(Err(e)) => return Err(LinkError::new(classify(&e), "the TLS handshake failed")),
        Err(_) => {
            return Err(LinkError::new(
                Code::Unreachable,
                "the TLS handshake was not answered in time",
            ));
        }
    };

    // TLS 1.3: the server's verdict on our certificate comes after our handshake is over. A server
    // that took us sends its HTTP/2 settings at once; one that did not sends an alert.
    let mut first = vec![0u8; 1024];
    let read = match tokio::time::timeout(options.timeouts.handshake, tls.read(&mut first)).await {
        // Our handshake is complete and the server's pin was verified: this is the right machine,
        // and the address filter (which drops a socket before any TLS byte) did not act. A close,
        // a reset or an alert before it says anything can only be its answer to OUR certificate,
        // sent in TLS 1.3 after our side finished (when the alert is lost to a reset, the reset
        // is all that arrives). So all three are `untrusted`. Only silence (the timeout below)
        // stays `unreachable`.
        Ok(Ok(0)) => {
            return Err(LinkError::new(
                Code::Untrusted,
                "the server closed the connection without accepting this machine's certificate",
            ));
        }
        Ok(Ok(n)) => n,
        Ok(Err(_)) => {
            return Err(LinkError::new(
                Code::Untrusted,
                "the server did not accept this machine's certificate",
            ));
        }
        Err(_) => {
            return Err(LinkError::new(
                Code::Unreachable,
                "the server said nothing after the handshake",
            ));
        }
    };
    first.truncate(read);

    // The address that worked is remembered, when it is a new one.
    let worked = addr.ip().to_string();
    if peer.last_address.as_deref() != Some(worked.as_str()) {
        let _ = store.update(peer_name, |p| p.last_address = Some(worked));
    }

    let slot = Arc::new(Mutex::new(Some(Replay {
        prefix: first,
        at: 0,
        inner: tls,
    })));
    let connector = tower::service_fn(move |_uri: tonic::codegen::http::Uri| {
        let taken = slot.lock().ok().and_then(|mut s| s.take());
        async move {
            taken
                .map(TokioIo::new)
                .ok_or_else(|| io::Error::other("the connection was used once and is gone"))
        }
    });
    let channel = Endpoint::from_static("http://motus.link")
        .connect_with_connector(connector)
        .await
        .map_err(|_| LinkError::new(Code::Unreachable, "the HTTP/2 connection failed"))?;
    Ok(LinkClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES))
}
