//! Compiles the link protocol with protox (a protobuf compiler in Rust: no `protoc` is needed)
//! and tonic's code generation, client and server.
//!
//! Deviation: the original compiled its own proto with `tonic-build`; tonic 0.14 moved code
//! generation to `tonic-prost-build`, which is used here.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proto = "proto/motus/link/v1/link.proto";
    println!("cargo:rerun-if-changed={proto}");
    let fds = protox::compile([proto], ["proto"])?;
    tonic_prost_build::configure()
        .build_server(true)
        .build_client(true)
        .compile_fds(fds)?;
    Ok(())
}
