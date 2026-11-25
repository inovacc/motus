//! Minimal console host for running the Motus engine from this repository.
//!
//! Run with `cargo run --example host`. The server uses the `MOTUS_HOME` setting or the user's
//! `%APPDATA%\motus` directory, and stops when Ctrl+C is pressed.

use std::sync::Arc;

// `motus::run` builds its own tokio runtime, so `main` must not be inside one; only the `--move`
// path needs a runtime here, and it builds it itself.
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|arg| arg == "--move") {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        runtime.block_on(move_to(args));
        return;
    }

    let lines: motus::Lines = Arc::new(|line| println!("{line}"));
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let outcome = match words.as_slice() {
        // stdout carries the MCP protocol here, so lines go to stderr.
        ["mcp", "stdio"] => {
            motus::mcp_stdio(Arc::new(|line| eprintln!("{line}")), motus::Stop::new())
        }
        ["mcp", "setup"] => motus::mcp_setup(lines),
        ["status"] => motus::status(lines),
        ["doctor"] => motus::doctor(lines),
        ["config"] => motus::show_config(lines),
        [] | ["serve"] => motus::run(lines, motus::Stop::new(), motus::RunOptions::default()),
        _ => {
            eprintln!(
                "usage: motus [serve | mcp stdio | mcp setup | status | doctor | config | --move <x> <y>]"
            );
            std::process::exit(2);
        }
    };
    match outcome {
        Ok(code) => std::process::exit(i32::from(code)),
        Err(error) => {
            eprintln!("Motus could not start: {error}");
            std::process::exit(1);
        }
    }
}

async fn move_to(args: Vec<String>) {
    if args.len() != 3 {
        eprintln!("usage: cargo run --example host -- --move <x> <y>");
        std::process::exit(2);
    }
    let (Ok(x), Ok(y)) = (args[1].parse::<i32>(), args[2].parse::<i32>()) else {
        eprintln!("move coordinates must be integers");
        std::process::exit(2);
    };
    let hand = match motus::Hand::start() {
        Ok(hand) => hand,
        Err(error) => {
            eprintln!("Motus could not start: {error}");
            std::process::exit(1);
        }
    };
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    let state = hand.state();
    if state.get("state").and_then(serde_json::Value::as_str) != Some("available") {
        eprintln!("Motus refused to move because the desktop is not available: {state}");
        std::process::exit(3);
    }
    let report = hand.move_to(x, y, None).await;
    println!("{report}");
}
