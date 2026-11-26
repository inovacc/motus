//! The `motus` program. It parses the command line ([`commands`]) and calls the library; the
//! engine, the server and the tray are the library's. Output lines go to stdout, except for
//! `mcp stdio`, where stdout carries the protocol and the lines go to stderr.

mod commands;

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
