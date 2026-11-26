//! `motus build target list | clean | stats`: the managed target directories under the
//! governor's root. The choices (which directory is managed, which is selected, what may be
//! deleted) are `::build::cleanup`'s; this file says what is printed.

use std::path::PathBuf;

use ::build::{cleanup, disk, metrics, policy, sccache};
use time::OffsetDateTime;

use crate::build::{Context, say};
use crate::commands::{CleanArgs, TargetAction};

pub fn run(ctx: Context, action: TargetAction) -> Result<i32, motus::Error> {
    ctx.print_warnings();
    match action {
        TargetAction::List => list(&ctx),
        TargetAction::Stats => stats(&ctx),
        TargetAction::Clean(args) => clean(&ctx, &args),
    }
}

/// The directory of the workspace around the current folder: never selected for deletion.
fn active(ctx: &Context) -> Option<PathBuf> {
    ctx.project
        .as_ref()
        .map(|p| policy::managed_target_dir(&ctx.settings.root, &p.workspace_root))
}

fn days_ago(entry: &cleanup::Entry, now: OffsetDateTime) -> i64 {
    (now - entry.last_used).whole_days()
}

fn list(ctx: &Context) -> Result<i32, motus::Error> {
    let root = &ctx.settings.root;
    let active = active(ctx);
    let (entries, skipped) = cleanup::scan(root, active.as_deref())?;
    let now = OffsetDateTime::now_utc();
    println!("Managed target directories under {}", root.display());
    if entries.is_empty() {
        println!("  none");
    }
    for e in &entries {
        println!(
            "  {:<44} {:>10}  last used {} ({}d ago)  {}{}",
            e.name,
            disk::human(e.size),
            e.meta.last_used_at,
            days_ago(e, now),
            e.meta.workspace_root.display(),
            if e.active { "  (this workspace)" } else { "" }
        );
    }
    if !skipped.is_empty() {
        println!("\nNot managed (no valid Motus marker; never touched by `target clean`):");
        for s in &skipped {
            println!(
                "  {:<44} ({})",
                s.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                s.reason
            );
        }
    }
    Ok(0)
}

fn stats(ctx: &Context) -> Result<i32, motus::Error> {
    let s = &ctx.settings;
    let (entries, skipped) = cleanup::scan(&s.root, active(ctx).as_deref())?;
    let total: u64 = entries.iter().map(|e| e.size).sum();
    println!("Managed target directories: {}", entries.len());
    println!(
        "  total size: {}  ({})",
        disk::human(total),
        s.root.display()
    );
    println!("  not managed entries (left alone): {}", skipped.len());
    match disk::free_space(&s.root) {
        Some(free) => println!(
            "  free on the volume of the root: {}  (minimum {})",
            disk::human(free),
            disk::human(s.min_free_bytes())
        ),
        None => println!("  free on the volume of the root: unknown"),
    }

    println!("\nLast runs ({}):", s.runs_file.display());
    let runs = metrics::recent(&s.runs_file, 5)?;
    if runs.is_empty() {
        println!("  none recorded");
    }
    for r in &runs {
        println!(
            "  {}  cargo {} {}  exit {}  {} ms  jobs {}  sccache {}",
            r.started_at,
            r.command,
            r.args.join(" "),
            r.exit_code,
            r.duration_ms,
            r.jobs,
            if r.sccache { "yes" } else { "no" }
        );
    }

    println!("\nsccache: {}", if s.sccache { "wanted" } else { "off" });
    if s.sccache
        && let Some(bin) = sccache::locate(&s.sccache_binary, &ctx.avoid)
        && let Some(c) = sccache::show_stats(&bin)
            .ok()
            .and_then(|t| sccache::summarize(&t))
    {
        println!(
            "  requests={} hits={} misses={} hit rate={:.0}%",
            c.compile_requests,
            c.cache_hits,
            c.cache_misses,
            c.hit_rate_percent()
        );
    }
    Ok(0)
}

/// Paths a clean may never reach: the user's profile and Motus's data folder.
fn protected(ctx: &Context) -> Vec<PathBuf> {
    let mut paths = vec![ctx.dir.clone()];
    paths.extend(std::env::var_os("USERPROFILE").map(PathBuf::from));
    paths
}

fn clean(ctx: &Context, args: &CleanArgs) -> Result<i32, motus::Error> {
    let s = &ctx.settings;
    if let Some(gb) = args.max_total_gb
        && !(gb.is_finite() && gb >= 0.0)
    {
        return Err(format!("--max-total-gb {gb} is not a non-negative number").into());
    }
    // The selection: --all, else what was given, else the limits of build.toml.
    let rules = if args.all {
        cleanup::Rules {
            all: true,
            ..cleanup::Rules::default()
        }
    } else if args.older_than.is_none() && args.max_total_gb.is_none() {
        cleanup::Rules {
            max_age_days: Some(s.max_age_days),
            max_total_bytes: Some(s.max_total_bytes()),
            all: false,
        }
    } else {
        cleanup::Rules {
            max_age_days: args.older_than,
            max_total_bytes: args
                .max_total_gb
                .map(|gb| (gb * 1024.0 * 1024.0 * 1024.0) as u64),
            all: false,
        }
    };

    // Deviation restored to the source: nothing is deleted unless --delete is given.
    let dry_run = args.dry_run || !args.delete;

    // The root is checked before anything is read or listed, so a dry run shows the refusal too.
    let protected = protected(ctx);
    if let Err(why) = cleanup::check_root(&s.root, &protected) {
        say(format!("{why:#}"));
        return Ok(1);
    }

    let now = OffsetDateTime::now_utc();
    let active = active(ctx);
    let plan = cleanup::plan(&s.root, rules, active.as_deref(), now)?;

    println!(
        "motus build target clean ({})",
        if dry_run { "dry run" } else { "DELETING" }
    );
    println!("root: {}", plan.root.display());
    let mut limits = Vec::new();
    if rules.all {
        limits.push("all managed directories".to_string());
    }
    if let Some(d) = rules.max_age_days {
        limits.push(format!("older than {d} days"));
    }
    if let Some(b) = rules.max_total_bytes {
        limits.push(format!("max total {}", disk::human(b)));
    }
    println!("selection: {}\n", limits.join(", "));

    for (e, reason) in &plan.delete {
        println!(
            "  {}  {:<44} {:>10}  last used {:>4}d ago  {}  [{}]",
            if dry_run { "WOULD DELETE" } else { "DELETE" },
            e.name,
            disk::human(e.size),
            days_ago(e, now),
            reason,
            e.meta.workspace_root.display()
        );
    }
    for e in &plan.keep {
        println!(
            "  keep    {:<44} {:>10}  last used {:>4}d ago{}",
            e.name,
            disk::human(e.size),
            days_ago(e, now),
            if e.active { "  (this workspace)" } else { "" }
        );
    }
    for sk in &plan.skipped {
        println!(
            "  SKIPPED {:<44} ({}; not touched)",
            sk.path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            sk.reason
        );
    }
    println!(
        "\n{} {} of {} ({} managed directories selected)",
        if dry_run {
            "would recover"
        } else {
            "recovering"
        },
        disk::human(plan.recover_bytes),
        disk::human(plan.total_bytes),
        plan.delete.len()
    );

    if dry_run {
        println!("Nothing deleted (dry run).");
        return Ok(0);
    }
    let out = match cleanup::execute(&plan, &protected) {
        Ok(out) => out,
        Err(why) => {
            say(format!("{why:#}"));
            return Ok(1);
        }
    };
    println!(
        "Deleted {} of {} managed directories, {} recovered.",
        out.removed_dirs,
        plan.delete.len(),
        disk::human(out.removed_bytes)
    );
    if out.failures.is_empty() {
        return Ok(0);
    }
    println!("Not removed (a directory with a marker stays managed and is retried next time):");
    for (path, why) in &out.failures {
        println!("  {}: {why}", path.display());
    }
    Ok(1)
}
