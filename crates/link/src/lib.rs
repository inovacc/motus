//! What Motus knows about the machines it trusts, and the transport between them: this machine's
//! identity (one self-signed certificate, its key sealed with DPAPI), the grants a peer can hold,
//! the peer files, pairing, and the gRPC link (the protocol, its refusal codes, a TLS server and
//! client that trust exactly the pinned certificates). The caller passes every folder; this
//! package does not know `%APPDATA%`.
//!
//! Not a port: the original had a certificate authority and another grant set. Where a technique
//! comes from it and changes, the spot says `Deviation:`.
//!
//! This package has no command-line dependency and does not depend on the engine, the program or
//! the build governor; its TLS is rustls with the `ring` provider only (`tests/boundary.rs`).

#![forbid(unsafe_code)]

pub mod client;
pub mod code;
pub mod grants;
pub mod identity;
pub mod pairing;
pub mod peers;
pub mod server;

mod files;
mod tls;

/// The generated protocol, package `motus.link.v1`: messages, the `Link` service, its client and
/// its server. Generated code, so the lints that do not suit it are allowed here and nowhere else.
#[allow(
    clippy::all,
    clippy::pedantic,
    missing_docs,
    unreachable_pub,
    rust_2018_idioms,
    unused_qualifications
)]
pub mod proto {
    tonic::include_proto!("motus.link.v1");
}
