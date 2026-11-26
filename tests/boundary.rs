//! Properties of the repository that no unit test of a module can hold (design, goals G1 and
//! G9). They read the package graph and the tracked files, so they run from a git checkout
//! with `cargo` on hand.

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Packages the engine must never pull in: the network and TLS stack of the link, and the
/// program around the engine.
const FORBIDDEN: [&str; 8] = [
    "tonic", "prost", "rustls", "ring", "rcgen", "clap", "cli", "link",
];

/// Which of `forbidden` appear in a `cargo tree --prefix none` listing (`name vX.Y.Z ...`).
fn named(tree: &str, forbidden: &[&str]) -> Vec<String> {
    let mut found: Vec<String> = tree
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| forbidden.contains(name))
        .map(str::to_owned)
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Whether `text` holds `needle`, whatever the case.
fn holds(text: &str, needle: &str) -> bool {
    text.to_lowercase().contains(&needle.to_lowercase())
}

/// G1: a program that embeds only the engine compiles no gRPC, no TLS and no command line.
#[test]
fn the_engine_alone_pulls_no_network_stack_and_no_program() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(ROOT)
        .args([
            "tree",
            "-p",
            "motus",
            "--no-default-features",
            "-e",
            "normal",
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
    assert_eq!(named(&tree, &FORBIDDEN), Vec::<String>::new());
}

/// G9: one name appears in no tracked file, neither in a path nor in the text. The name is
/// put together here so that this file does not hold it.
#[test]
fn one_name_is_in_no_tracked_file() {
    let needle: String = ['k', 'e', 'e', 'l'].iter().collect();
    let out = Command::new("git")
        .current_dir(ROOT)
        .args(["ls-files", "-z"])
        .output()
        .expect("git ls-files could not be run");
    assert!(out.status.success(), "git ls-files failed");
    let listing = String::from_utf8_lossy(&out.stdout);
    let files: Vec<&str> = listing.split('\0').filter(|f| !f.is_empty()).collect();
    assert!(
        files.contains(&"Cargo.toml"),
        "the listing is not this repository's"
    );
    let mut hits = Vec::new();
    for file in files {
        if holds(file, &needle) {
            hits.push(format!("{file} (path)"));
        }
        // A file that is not text (an image) has no words to look at.
        if let Ok(text) = std::fs::read_to_string(Path::new(ROOT).join(file))
            && holds(&text, &needle)
        {
            hits.push(file.to_owned());
        }
    }
    assert_eq!(hits, Vec::<String>::new());
}

#[test]
fn the_tree_reader_names_what_is_forbidden() {
    let tree =
        "motus v0.1.0 (B:\\x)\nserde v1.0.0\ntonic v0.12.0\nring v0.17.0 (*)\nstring v1.0.0\n";
    assert_eq!(named(tree, &FORBIDDEN), ["ring", "tonic"]);
    assert_eq!(
        named("motus v0.1.0\nserde v1.0.0\n", &FORBIDDEN),
        Vec::<String>::new()
    );
}

#[test]
fn the_name_is_found_whatever_its_case() {
    assert!(holds("the Old-Name here", "old-name"));
    assert!(holds("docs/OLD-NAME.md", "old-name"));
    assert!(!holds("nothing of the kind", "old-name"));
}
