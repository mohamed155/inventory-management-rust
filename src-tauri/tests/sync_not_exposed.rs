//! Release builds record changes but offer no way to exchange them (spec 011, FR-080). These are checks
//! of the sources, so they hold whatever features the test run itself has on.
//!
//! Spec 012 makes listing and resolving conflicts part of release builds, while receiving and exchanging
//! stay out (FR-070, research R13). So the names are in two lists: exchange calls are forbidden in every
//! file that has a command, and resolving is allowed only in `src/conflicts/`, the one module written
//! for it.

use std::fs;
use std::path::{Path, PathBuf};

/// The calls that send, receive or merge changes (contracts/ipc-and-internal.md). No command file may
/// use them.
const EXCHANGE: [&str; 5] = [
    "missing_for",
    "receive(",
    "receive_as",
    "receive_and_notify",
    "Summary",
];

/// What resolves a conflict. Only the command files of `src/conflicts/` may use it.
const RESOLVING: [&str; 4] = ["resolve(", "sync::conflicts", "sync::resolve", "Resolution"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn files_under(directory: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_dir() {
            files_under(&path, found)?;
        } else {
            found.push(path);
        }
    }
    Ok(())
}

/// The names of [`EXCHANGE`] and, unless `may_resolve`, of [`RESOLVING`] that `text` uses.
fn forbidden(text: &str, may_resolve: bool) -> Vec<&'static str> {
    let resolving: &[&str] = if may_resolve { &[] } else { &RESOLVING };
    EXCHANGE
        .iter()
        .chain(resolving)
        .copied()
        .filter(|name| {
            text.match_indices(name).any(|(at, _)| {
                // `conflicts/` defines `ConflictSummary`, another type than the exchange's `Summary`.
                !(may_resolve
                    && *name == "Summary"
                    && text[..at].strip_suffix("Conflict").is_some_and(|before| {
                        !before.ends_with(|last: char| last.is_alphanumeric() || last == '_')
                    }))
            })
        })
        .collect()
}

#[test]
fn exchange_is_forbidden_everywhere_and_resolving_outside_conflicts() {
    for name in EXCHANGE {
        let text = format!("let sent = {name};");
        assert_eq!(forbidden(&text, false), [name]);
        assert_eq!(forbidden(&text, true), [name]);
    }
    for name in RESOLVING {
        let text = format!("let settled = {name};");
        assert_eq!(forbidden(&text, false), [name]);
        assert!(forbidden(&text, true).is_empty(), "{name}");
    }
    // The one other type name that ends in `Summary`, and only where it is defined.
    let summary = "-> Result<ConflictSummary, AppError>";
    assert!(forbidden(summary, true).is_empty());
    assert_eq!(forbidden(summary, false), ["Summary"]);
    for other in [
        "receive::Summary",
        "OtherSummary",
        "MyConflictSummary",
        "Summary",
    ] {
        assert_eq!(forbidden(other, true), ["Summary"], "{other}");
    }
}

/// Every file of the module, commands or not.
#[test]
fn nothing_in_conflicts_exchanges_changes() -> Result<(), String> {
    let mut sources = Vec::new();
    files_under(&root().join("src-tauri/src/conflicts"), &mut sources)?;
    assert!(sources.len() >= 3, "the module was not found");
    for path in sources {
        let found = forbidden(&read(&path)?, true);
        assert!(found.is_empty(), "{} uses {found:?}", path.display());
    }
    Ok(())
}

#[test]
fn no_command_reaches_merging() -> Result<(), String> {
    let mut sources = Vec::new();
    files_under(&root().join("src-tauri/src"), &mut sources)?;
    let mut command_files = 0;
    for path in sources {
        let text = read(&path)?;
        if !text.contains("#[tauri::command]") {
            continue;
        }
        command_files += 1;
        assert!(
            !path.starts_with(root().join("src-tauri/src/sync")),
            "a command is defined in the sync module: {}",
            path.display()
        );
        let may_resolve = path.starts_with(root().join("src-tauri/src/conflicts"));
        let found = forbidden(&text, may_resolve);
        assert!(found.is_empty(), "{} uses {found:?}", path.display());
    }
    assert!(command_files > 5, "the commands were not found");

    // Nothing from the sync module is registered as a command.
    let lib = read(&root().join("src-tauri/src/lib.rs"))?;
    let commands = lib
        .split_once("collect_commands![")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list)
        .ok_or("collect_commands! was not found")?;
    assert!(commands.contains("users::commands::sign_in"));
    assert!(!commands.contains("sync::"), "a sync command is registered");
    Ok(())
}

#[test]
fn no_feature_that_a_release_builds_with_enables_sync_testing() -> Result<(), String> {
    let manifest = read(&root().join("src-tauri/Cargo.toml"))?;
    let features = manifest
        .split_once("[features]")
        .map(|(_, rest)| rest.split("\n[").next().unwrap_or(rest))
        .ok_or("[features] was not found")?;
    let lines: Vec<&str> = features
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    assert!(lines.iter().any(|line| line.trim() == "default = []"));
    assert!(lines.iter().any(|line| line.trim() == "sync-testing = []"));
    let naming = lines
        .iter()
        .filter(|line| line.contains("sync-testing"))
        .count();
    assert_eq!(naming, 1, "another feature enables sync-testing");
    // A dependency on this crate, such as a dev-dependency, could turn it on as well.
    assert_eq!(manifest.matches("features = [\"sync-testing\"]").count(), 1);
    Ok(())
}

#[test]
fn no_build_enables_sync_testing() -> Result<(), String> {
    let mut configuration = vec![root().join("package.json")];
    files_under(&root().join(".github/workflows"), &mut configuration)?;
    for entry in fs::read_dir(root().join("src-tauri")).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        if name.is_some_and(|name| name.starts_with("tauri") && name.ends_with(".json")) {
            configuration.push(path);
        }
    }
    for path in configuration {
        let text = read(&path)?;
        assert!(
            !text.contains("sync-testing"),
            "{} names sync-testing",
            path.display()
        );
        // The gates test with every feature on; nothing that builds the app may.
        for line in text.lines().filter(|line| line.contains("--all-features")) {
            assert!(
                line.contains("cargo test") || line.contains("cargo clippy"),
                "{} builds with every feature: {line}",
                path.display()
            );
        }
    }
    Ok(())
}
