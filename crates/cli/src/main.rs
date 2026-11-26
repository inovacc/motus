//! The `motus` program. It parses the command line ([`commands`]) and calls the library; the
//! engine, the server and the tray are the library's. Output lines go to stdout, except for
//! `mcp stdio`, where stdout carries the protocol and the lines go to stderr.

mod build;
mod commands;
mod doctor;
mod pair;
mod peer;
mod target;

use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use commands::{Cli, Command, Mcp};

fn main() -> ExitCode {
    let cli = Cli::parse();
    let out: motus::Lines = Arc::new(|line| println!("{line}"));
    let err: motus::Lines = Arc::new(|line| eprintln!("{line}"));
    let outcome = match cli.command {
        Command::Run { no_tray } => motus::run(
            out,
            motus::Stop::new(),
            motus::RunOptions {
                ctrl_c: true,
                tray: !no_tray,
            },
        ),
        Command::Status => motus::status(out),
        Command::Doctor => motus::doctor(out),
        Command::Config => motus::show_config(out),
        Command::Mcp(Mcp::Stdio) => motus::mcp_stdio(err, motus::Stop::new()),
        Command::Mcp(Mcp::Setup) => motus::mcp_setup(out),
        // Cargo's exit code goes out as the system gave it (a crash code is wider than a u8),
        // and the lines of `motus build` are Cargo's own plus a few on stderr.
        Command::Build(args) => match build::run(args) {
            Ok(code) => std::process::exit(code),
            Err(error) => Err(error),
        },
        Command::Pair(action) => pair::run(action),
        Command::Peer(action) => peer::run(action),
        Command::Commands => {
            print!("{}", commands::markdown());
            Ok(0)
        }
    };
    match outcome {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("motus: {error}");
            ExitCode::from(1)
        }
    }
}
