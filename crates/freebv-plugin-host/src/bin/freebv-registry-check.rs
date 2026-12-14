//! Checks a plugin registry: `freebv-registry-check <index.json> <dir>
//! [--official]`, where `<dir>` holds every listed package, named
//! `<sha256>.fbvp` (the registry's CI downloads them). Every entry must
//! parse, and every version must match its package: hash, signature by
//! the entry's key, id, version, kind, API, permissions, and it must load.
//! `--official` also needs public source for every plugin.
//!
//! Prints a Markdown summary (plugins and what they may do) for reviewers.
//! Exits non-zero on any problem.

use std::path::Path;
use std::process::ExitCode;

use freebv_plugin_host::registry::{check_package, Index};
use freebv_plugin_host::Permission;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let official = args.iter().any(|a| a == "--official");
    let paths: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let [index, dir] = paths[..] else {
        eprintln!("usage: freebv-registry-check <index.json> <packages dir> [--official]");
        return ExitCode::from(2);
    };
    match run(Path::new(index), Path::new(dir), official) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problems) => {
            for p in problems {
                eprintln!("error: {p}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run(index: &Path, dir: &Path, official: bool) -> Result<(), Vec<String>> {
    let text =
        std::fs::read_to_string(index).map_err(|e| vec![format!("{}: {e}", index.display())])?;
    let (idx, dropped) = Index::parse(&text).map_err(|e| vec![e])?;
    let mut problems: Vec<String> = dropped;
    println!("## {}\n", idx.name);
    if idx.plugins.is_empty() {
        println!("No plugins listed yet.");
    }
    for e in &idx.plugins {
        if official && e.source.is_none() {
            problems.push(format!("{}: the official list needs public source", e.id));
        }
        println!(
            "### {} (`{}`, {}) by {}\n",
            e.name,
            e.id,
            e.kind.as_str(),
            e.publisher
        );
        if let Some(s) = &e.source {
            println!("Source: {s}\n");
        }
        for v in &e.versions {
            let file = dir.join(format!("{}.fbvp", v.sha256.to_ascii_lowercase()));
            let status = match std::fs::read(&file) {
                Ok(bytes) => match check_package(e, v, &bytes) {
                    Ok(()) => "checked".to_owned(),
                    Err(m) => {
                        problems.push(format!("{} {}: {m}", e.id, v.version));
                        format!("FAILED: {m}")
                    }
                },
                Err(_) if v.revoked.is_some() => "revoked, not downloaded".to_owned(),
                Err(err) => {
                    problems.push(format!("{} {}: {}: {err}", e.id, v.version, file.display()));
                    "missing".to_owned()
                }
            };
            let revoked = v
                .revoked
                .as_deref()
                .map(|r| format!(" (revoked: {r})"))
                .unwrap_or_default();
            println!("- **{}**{revoked}: {status}", v.version);
            for p in &v.permissions {
                let words = Permission::parse(p).map_or_else(|| p.clone(), |x| x.describe());
                println!("  - `{p}`: {words}");
            }
        }
        println!();
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}
