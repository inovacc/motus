//! The Cargo governor of Motus: reads the policy, chooses a target directory under one root and
//! marks it as managed, runs the real Cargo with the job count capped, and appends one record per
//! run. It prints nothing and parses no command line: the caller (`motus build`) passes the
//! paths, the environment and the arguments, so every function here can be tested alone.
//!
//! Ported from the build governor the monorepo already had, module by module; where this port
//! differs from the original, the spot says `Deviation:`.
//!
//! This package has no network dependency, and the engine (`motus`) does not depend on it
//! (`tests/boundary.rs`).

#![forbid(unsafe_code)]

pub mod cargo;
pub mod cleanup;
pub mod config;
pub mod disk;
pub mod doctor;
pub mod managed;
pub mod metrics;
pub mod policy;
pub mod proc;
pub mod project;
pub mod sccache;
pub mod suite;

pub use policy::effective_jobs;
