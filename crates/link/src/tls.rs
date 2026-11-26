//! The TLS configurations of the link: rustls with the `ring` provider, TLS 1.3 only, and
//! certificate verifiers that accept exactly the pinned certificates.
//!
//! There is no authority and no chain: a peer is the SHA-256 of its certificate (its pin). The
//! verifiers therefore check only that pin. Names, addresses, validity dates and chains in the
//! certificate are not looked at (the design says so), but the signature of the handshake IS
//! verified, with the provider's own algorithms, against the public key of the certificate
//! whose pin matched: a machine that presents a pinned certificate without holding its key
//! fails there.
//!
//! The provider is passed explicitly to every builder; no process-wide default is installed or
//! relied on.
//!
//! TLS 1.3 only: both ends are Motus, there is no legacy peer to speak to, and 1.2's older
//! handshake is more surface for no gain.
//!
//! Deviation: the original rebuilt its configuration per connection from a set of authority
//! certificates; here the verifier reads the peer files at each handshake, so one configuration
//! lives as long as the listener and a removed peer is refused on its next connection.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme,
};

use crate::identity::{self, Identity};
use crate::peers::{Entry, Peer, Store};

/// The only server name the client uses. The certificate's names are not checked, so this is a
/// fixed placeholder that the verifier ignores.
pub const SERVER_NAME: &str = "motus.link";

pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Equal strings in a time that does not depend on where they first differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// The stored peer whose pin is `pin`, read from the files now. An unreadable file has no pin.
pub fn peer_with_pin(store: &Store, pin: &str) -> Option<Peer> {
    store.list().into_iter().find_map(|entry| match entry {
        Entry::Readable(p) if same(&p.pin, pin) => Some(p),
        _ => None,
    })
}

/// Counters a listener keeps, for tests and for later status output. Nothing in them is secret.
#[derive(Debug, Default)]
pub struct Stats {
    /// Sockets closed by the address filter before a TLS byte was read.
    pub refused_by_filter: AtomicUsize,
    /// Sockets closed at once because the handshakes in progress were already at the cap.
    pub refused_by_cap: AtomicUsize,
    /// TLS handshakes begun.
    pub handshakes_begun: AtomicUsize,
    /// Client certificates the verifier was asked to judge.
    pub client_certificates_checked: AtomicUsize,
    /// Handshakes that failed or timed out.
    pub handshakes_failed: AtomicUsize,
}

/// Accepts a client whose certificate pin is stored in the peer files at the time of the
/// handshake.
pub struct PinStoreClientVerifier {
    store: Store,
    provider: Arc<CryptoProvider>,
    stats: Arc<Stats>,
}

impl fmt::Debug for PinStoreClientVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinStoreClientVerifier")
            .finish_non_exhaustive()
    }
}

impl ClientCertVerifier for PinStoreClientVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        // No authority, so no hints to send.
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.stats
            .client_certificates_checked
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match peer_with_pin(&self.store, &identity::pin(end_entity)) {
            Some(_) => Ok(ClientCertVerified::assertion()),
            None => Err(Error::General("the certificate is not a stored pin".into())),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Accepts exactly one server certificate: the one with the pin stored for the peer that is
/// being dialed.
pub struct PinnedServerVerifier {
    pin: String,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for PinnedServerVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinnedServerVerifier")
            .field("pin", &self.pin)
            .finish_non_exhaustive()
    }
}

impl ServerCertVerifier for PinnedServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if same(&identity::pin(end_entity), &self.pin) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(Error::General(
                "the server's certificate is not the pinned one".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn pinned_server_verifier(pin: &str) -> PinnedServerVerifier {
    PinnedServerVerifier {
        pin: pin.to_string(),
        provider: provider(),
    }
}

pub fn store_client_verifier(store: &Store, stats: Arc<Stats>) -> PinStoreClientVerifier {
    PinStoreClientVerifier {
        store: store.clone(),
        provider: provider(),
        stats,
    }
}

/// The key as rustls takes it. This copy is handed to rustls, which turns it into its own
/// signing key; it is not kept here or written anywhere.
fn key_of(identity: &Identity) -> PrivateKeyDer<'static> {
    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        identity.private_key_pkcs8().to_vec(),
    ))
}

/// The server's configuration: TLS 1.3, a client certificate required and judged by `verifier`,
/// this machine's certificate presented.
pub fn server_config(
    identity: &Identity,
    verifier: Arc<dyn ClientCertVerifier>,
) -> Result<ServerConfig, Error> {
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![CertificateDer::from(identity.certificate_der.clone())],
            key_of(identity),
        )?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(config)
}

/// The client's configuration: TLS 1.3, the server must be the pinned certificate, this
/// machine's certificate presented as the client certificate.
pub fn client_config(identity: &Identity, server_pin: &str) -> Result<ClientConfig, Error> {
    let mut config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(pinned_server_verifier(server_pin)))
        .with_client_auth_cert(
            vec![CertificateDer::from(identity.certificate_der.clone())],
            key_of(identity),
        )?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(config)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn debug_prints_no_certificate_or_key_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let identity = identity::load_or_create(&tmp.path().join("link"), "a").unwrap();
        let store = Store::new(&tmp.path().join("link"));
        let verifier = store_client_verifier(&store, Arc::default());
        let pinned = pinned_server_verifier(&identity.pin);
        let shown = format!(
            "{verifier:?} {pinned:?} {:?} {:?}",
            Stats::default(),
            identity
        );
        let cert_hex: String = identity
            .certificate_der
            .iter()
            .take(40)
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(!shown.contains(&cert_hex));
        let key = identity.private_key_pkcs8();
        let key_hex: String = key.iter().take(20).map(|b| format!("{b:02x}")).collect();
        assert!(!shown.contains(&key_hex) && !shown.contains(&format!("{:?}", &key[..8])));
    }

    #[test]
    fn the_configurations_are_built_with_an_explicit_provider() {
        let tmp = tempfile::tempdir().unwrap();
        let identity = identity::load_or_create(&tmp.path().join("link"), "a").unwrap();
        let store = Store::new(&tmp.path().join("link"));
        let server = server_config(
            &identity,
            Arc::new(store_client_verifier(&store, Arc::default())),
        )
        .unwrap();
        let client = client_config(&identity, &identity.pin).unwrap();
        assert_eq!(server.alpn_protocols, [b"h2".to_vec()]);
        assert_eq!(client.alpn_protocols, [b"h2".to_vec()]);
        // Building them installed no process-wide default.
        assert!(rustls::crypto::CryptoProvider::get_default().is_none());
    }
}
