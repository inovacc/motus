//! Minimal console host for running the Motus engine from this repository.
//!
//! Run with `cargo run --example host`. The server uses the `MOTUS_HOME` setting or the user's
//! `%LOCALAPPDATA%\Motus` directory, and stops when Ctrl+C is pressed.

use std::sync::Arc;

#[tokio::main]
async fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|arg| arg == "--move") {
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
        return;
    }

    let lines: motus::Lines = Arc::new(|line| println!("{line}"));
    match motus::run(lines, motus::Stop::new(), motus::RunOptions::default()) {
        Ok(code) => std::process::exit(i32::from(code)),
        Err(error) => {
            eprintln!("Motus could not start: {error}");
            std::process::exit(1);
        }
    }
}
