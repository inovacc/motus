//! What Motus knows about the machines it trusts, with no network in it: this machine's identity
//! (one self-signed certificate, its key sealed with DPAPI), the grants a peer can hold, and the
//! peer files. The caller passes every folder; this package does not know `%APPDATA%`.
//!
//! Not a port: the original had a certificate authority and another grant set. Where a technique
//! comes from it and changes, the spot says `Deviation:`.
//!
//! This package has no network, TLS-stack or command-line dependency, and does not depend on the
//! engine, the program or the build governor (`tests/boundary.rs`).

#![forbid(unsafe_code)]

pub mod grants;
pub mod identity;
pub mod pairing;
pub mod peers;

mod files;
