//! `motus build doctor`: prints the checks of `::build::doctor`, one line each, and exits 1 when
//! one failed.

use ::build::doctor::{self, Status};

use crate::build::Context;

pub fn run(ctx: Context) -> Result<i32, motus::Error> {
    let report = doctor::run(&ctx.settings, &ctx.cwd, &ctx.avoid);
    for check in &report.checks {
        let mark = match check.status {
            Status::Ok => "ok  ",
            Status::Warn => "warn",
            Status::Fail => "FAIL",
        };
        println!("[{mark}] {:<11} {}", check.name, check.detail);
    }
    Ok(if report.ok() { 0 } else { 1 })
}
