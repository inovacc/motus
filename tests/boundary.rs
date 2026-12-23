//! Properties of the repository that no unit test of a module can hold (design, goals G1 and
//! G9). They read the package graph and the tracked files, so they run from a git checkout
//! with `cargo` on hand.

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Package families the engine must never pull in, the network and TLS stack of the link: a
/// name counts when it is the family's or starts with it and a `-` or `_` (`tonic-build`,
/// `prost_types`, `rustls-pki-types`).
///
/// Besides gRPC and rustls: the other TLS stacks (`openssl`, `s2n`, `native-tls`, `schannel`,
/// `tokio-rustls`, `quinn`) and the HTTP stack that carries them (`hyper`, `h2`).
const FAMILIES: [&str; 9] = [
    "tonic", "prost", "rustls", "rcgen", "clap", "openssl", "s2n", "hyper", "quinn",
];

/// Packages the engine must never pull in, by their exact name: `ring`, the TLS packages that are
/// no family's prefix, and the program, the link and the build governor of this workspace.
const EXACT: [&str; 8] = [
    "ring",
    "cli",
    "link",
    "build",
    "native-tls",
    "schannel",
    "h2",
    "tokio-rustls",
];

fn forbidden(name: &str) -> bool {
    EXACT.contains(&name)
        || FAMILIES.iter().any(|family| {
            name.strip_prefix(family)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_']))
        })
}

/// The forbidden packages in a `cargo tree --prefix none` listing (`name vX.Y.Z ...`).
fn named(tree: &str) -> Vec<String> {
    let mut found: Vec<String> = tree
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| forbidden(name))
        .map(str::to_owned)
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Whether `bytes` hold `needle`, whatever the case. Bytes, not text: a file that is not
/// valid UTF-8 is searched all the same.
fn holds(bytes: &[u8], needle: &str) -> bool {
    let needle = needle.to_lowercase().into_bytes();
    bytes
        .to_ascii_lowercase()
        .windows(needle.len())
        .any(|window| window == needle)
}

fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// G1: a program that embeds only the engine compiles no gRPC, no TLS and no command line,
/// neither as a dependency nor as a build dependency.
#[test]
fn the_engine_alone_pulls_no_grpc_no_tls_and_no_program() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(ROOT)
        .args([
            "tree",
            "-p",
            "motus",
            "--no-default-features",
            "-e",
            "normal,build",
            "--prefix",
            "none",
        ])
        .output()
        .expect("cargo tree could not be run");
    assert!(
        out.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8_lossy(&out.stdout);
    assert!(
        tree.lines().any(|l| l.starts_with("motus ")),
        "the listing does not name the engine:\n{tree}"
    );
    assert_eq!(named(&tree), Vec::<String>::new());
}

/// The `capture` feature adds the PNG encoder and nothing of the server: a program that embeds
/// the engine and captures the screen still compiles no MCP SDK, no HTTP stack, no gRPC, no TLS
/// and no command line.
#[test]
fn the_engine_with_capture_pulls_the_encoder_but_no_mcp_sdk_and_nothing_forbidden() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(ROOT)
        .args([
            "tree",
            "-p",
            "motus",
            "--no-default-features",
            "--features",
            "capture",
            "-e",
            "normal,build",
            "--prefix",
            "none",
        ])
        .output()
        .expect("cargo tree could not be run");
    assert!(
        out.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8_lossy(&out.stdout);
    assert!(
        tree.lines().any(|l| l.starts_with("motus ")),
        "the listing does not name the engine:\n{tree}"
    );
    // The positive half: the feature did add the encoder, so this is the listing it means to read.
    assert!(
        tree.lines().any(|l| l.starts_with("png ")),
        "the capture feature does not reach the PNG encoder:\n{tree}"
    );
    let mut found = named(&tree);
    for sdk in [
        "rmcp",
        "rmcp-macros",
        "base64",
        "bytes",
        "http",
        "http-body-util",
    ] {
        if tree
            .lines()
            .any(|l| l.split_whitespace().next() == Some(sdk))
        {
            found.push(sdk.to_owned());
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

/// The governor has no network, no TLS, no command line, and does not depend on the engine or
/// the program: its tests compile without tonic (design, "Packages"). `build` is the root of
/// this listing, so its own line is the one that is left out.
#[test]
fn the_governor_pulls_no_network_no_command_line_and_no_engine() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(ROOT)
        .args([
            "tree",
            "-p",
            "build",
            "-e",
            "normal,build",
            "--prefix",
            "none",
        ])
        .output()
        .expect("cargo tree could not be run");
    assert!(
        out.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8_lossy(&out.stdout);
    let mut lines = tree.lines();
    assert!(
        lines.next().is_some_and(|l| l.starts_with("build ")),
        "the listing does not start at the governor:\n{tree}"
    );
    let below: Vec<&str> = lines.collect();
    assert!(
        below.iter().any(|l| l.starts_with("win32 ")),
        "the governor does not reach win32 (free disk space):\n{tree}"
    );
    let mut found = named(&below.join("\n"));
    // `motus` is no family name, and `tokio` is no TLS or gRPC name: both are checked on their
    // own, because the governor has no network package at all (its tests compile without tonic).
    for own in [
        "motus ", "tokio ", "tonic ", "prost ", "hyper ", "h2 ", "rustls ",
    ] {
        if below.iter().any(|l| l.starts_with(own)) {
            found.push(own.trim().into());
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

/// The link package holds the transport (the design puts it there): it pulls tonic, prost,
/// rustls, tokio, hyper, h2 and `ring`, and does NOT pull a command line, any other package of
/// this workspace, the `aws-lc` provider (which needs cmake and nasm), or another TLS stack
/// (`openssl`, `native-tls`, `schannel`, `s2n`, `boring`, `quinn`, `wolfssl`, `mbedtls`).
///
/// The forbidden part is a LIST OF KNOWN TLS STACKS, not a proof that no other crypto or TLS code
/// is in the tree: a stack under a name this list does not hold would pass. What is asserted
/// positively is that exactly one crypto provider is there: `ring` present, `aws-lc-rs` and
/// `aws-lc-sys` absent.
#[test]
fn the_link_holds_the_transport_but_no_command_line_no_other_workspace_package_and_no_other_tls() {
    const FAMILIES: [&str; 8] = [
        "clap", "aws-lc", "openssl", "s2n", "boring", "quinn", "wolfssl", "mbedtls",
    ];
    const EXACT: [&str; 5] = ["motus", "cli", "build", "native-tls", "schannel"];
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(ROOT)
        .args([
            "tree",
            "-p",
            "link",
            "-e",
            "normal,build",
            "--prefix",
            "none",
        ])
        .output()
        .expect("cargo tree could not be run");
    assert!(
        out.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8_lossy(&out.stdout);
    let mut lines = tree.lines();
    assert!(
        lines.next().is_some_and(|l| l.starts_with("link ")),
        "the listing does not start at the link:\n{tree}"
    );
    let below: Vec<&str> = lines.collect();
    // The positive half: the listing is the one this test means to read.
    for needed in [
        "win32 ", "rcgen ", "ring ", "rustls ", "tonic ", "prost ", "tokio ", "hyper ", "h2 ",
    ] {
        assert!(
            below.iter().any(|l| l.starts_with(needed)),
            "the link does not reach {needed}(the listing is not what this test reads):\n{tree}"
        );
    }
    // Exactly one crypto provider: `ring` is there, neither package of the aws-lc provider is.
    let names: Vec<&str> = below
        .iter()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert!(
        names.contains(&"ring"),
        "the one provider, ring, is not in the tree"
    );
    for other in ["aws-lc-rs", "aws-lc-sys"] {
        assert!(!names.contains(&other), "a second crypto provider: {other}");
    }
    let mut found: Vec<String> = below
        .iter()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| {
            EXACT.contains(name)
                || FAMILIES.iter().any(|family| {
                    name.strip_prefix(family)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_']))
                })
        })
        .map(str::to_owned)
        .collect();
    found.sort();
    found.dedup();
    assert_eq!(found, Vec::<String>::new());
}

/// G9: one name appears in no tracked file, neither in a path nor in its bytes. The name is
/// put together here so that this file does not hold it.
///
/// Not seen: the name broken across two lines, or encoded (UTF-16, base64, compressed).
#[test]
fn one_name_is_in_no_tracked_file() {
    let needle: String = ['k', 'e', 'e', 'l'].iter().collect();
    let top = Command::new("git")
        .current_dir(ROOT)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .expect("git rev-parse could not be run");
    assert!(top.status.success(), "not a git checkout");
    let top = String::from_utf8_lossy(&top.stdout).trim().to_owned();
    assert!(
        same_folder(Path::new(&top), Path::new(ROOT)),
        "git answers for {top}, not for this repository ({ROOT})"
    );
    let out = Command::new("git")
        .current_dir(ROOT)
        .args(["ls-files", "-z"])
        .output()
        .expect("git ls-files could not be run");
    assert!(out.status.success(), "git ls-files failed");
    let listing = String::from_utf8_lossy(&out.stdout);
    let files: Vec<&str> = listing.split('\0').filter(|f| !f.is_empty()).collect();
    assert!(files.contains(&"Cargo.toml"), "the listing is empty");
    let mut hits = Vec::new();
    for file in files {
        if holds(file.as_bytes(), &needle) {
            hits.push(format!("{file} (path)"));
        }
        // A tracked file deleted in the working tree has nothing to read.
        if let Ok(bytes) = std::fs::read(Path::new(ROOT).join(file))
            && holds(&bytes, &needle)
        {
            hits.push(file.to_owned());
        }
    }
    assert_eq!(hits, Vec::<String>::new());
}

#[test]
fn the_tree_reader_names_what_is_forbidden() {
    let tree = "motus v0.1.0 (path)\nserde v1.0.0\ntonic v0.12.0\nring v0.17.0 (*)\n\
                string v1.0.0\ntonic-build v0.12.0\nprost_types v0.13.0\nrustls-pki-types v1.0.0\n";
    assert_eq!(
        named(tree),
        [
            "prost_types",
            "ring",
            "rustls-pki-types",
            "tonic",
            "tonic-build"
        ]
    );
    // The other TLS stacks and the HTTP stack are named too, with their sub-packages.
    assert_eq!(
        named(
            "x v1\nnative-tls v0.2\nopenssl v0.10\nopenssl-sys v0.9\nschannel v0.1\ns2n-tls v0.3\n\
             hyper v1\nhyper-util v0.1\nh2 v0.4\ntokio-rustls v0.26\nquinn v0.11\nquinn-proto v0.11\n"
        ),
        [
            "h2",
            "hyper",
            "hyper-util",
            "native-tls",
            "openssl",
            "openssl-sys",
            "quinn",
            "quinn-proto",
            "s2n-tls",
            "schannel",
            "tokio-rustls"
        ]
    );
    // A name that only begins like one of them is another package.
    assert_eq!(
        named(
            "motus v0.1.0\nserde v1.0.0\nclapper v1.0.0\nringbuf v0.4.0\nlinked-hash-map v0.5.0\n"
        ),
        Vec::<String>::new()
    );
}

#[test]
fn the_name_is_found_whatever_its_case_and_in_bytes_that_are_not_text() {
    assert!(holds(b"the Old-Name here", "old-name"));
    assert!(holds(b"docs/OLD-NAME.md", "old-name"));
    assert!(!holds(b"nothing of the kind", "old-name"));
    assert!(holds(b"\xff\xfe\x00Old-Name\xff", "old-name"));
    assert!(!holds(b"old", "old-name"));
}

#[test]
fn a_folder_is_itself_and_not_its_parent() {
    let root = Path::new(ROOT);
    assert!(same_folder(root, &root.join("src").join("..")));
    assert!(!same_folder(root, &root.join("src")));
    assert!(!same_folder(root, &root.join("no-such-folder")));
}

/// The most candidates one version has (operator, 2026-12-23: 0.3.6 had reached 58).
const CANDIDATES_MOST: u32 = 10;

/// Whether a version is a finished one, or a candidate from `-rc.1` to the last allowed.
fn within_candidates(version: &str) -> bool {
    match version.split_once('-') {
        None => true,
        Some((_, candidate)) => candidate
            .strip_prefix("rc.")
            .and_then(|number| number.parse::<u32>().ok())
            .is_some_and(|number| (1..=CANDIDATES_MOST).contains(&number)),
    }
}

#[test]
fn a_version_has_at_most_ten_candidates() {
    for (version, within) in [
        ("0.4.0", true),
        ("0.4.0-rc.1", true),
        ("0.4.0-rc.10", true),
        ("0.4.0-rc.11", false),
        ("0.3.6-rc.58", false),
        ("0.4.0-rc.0", false),
        ("0.4.0-rc.", false),
        ("0.4.0-", false),
    ] {
        assert_eq!(within_candidates(version), within, "{version}");
    }
    let now = env!("CARGO_PKG_VERSION");
    assert!(
        within_candidates(now),
        "{now}: raise the number and start again at -rc.1 (CHANGELOG.md, how versions are counted)"
    );
}
