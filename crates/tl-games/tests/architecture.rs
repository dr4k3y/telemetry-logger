//! Keeps the games independent of each other: checks the dependencies in
//! every crate's Cargo.toml.
//!
//! - shared crates never depend on a game crate,
//! - a game crate never depends on another game crate,
//! - apps reach games only through `tl-games` (`tl-dev`, the developer
//!   tool for ACR and LMU, is the one exception),
//! - apps never depend on another app; shared code goes into a crate.

use std::path::{Path, PathBuf};

/// Crates with game-specific code. Add new games here.
const GAME_CRATES: &[&str] = &["tl-acr", "tl-lmu"];
/// Crates every game builds on; they must stay game-neutral.
const SHARED_CRATES: &[&str] = &[
    "tl-win",
    "tl-format",
    "tl-capture",
    "tl-analysis",
    "tl-live",
    "tl-widgets",
];
/// Apps allowed to use game crates directly (developer tools for the games).
const GAME_TOOLS: &[&str] = &["tl-dev"];
/// Registry crates: they list or wrap the games, so they may use game crates
/// through `tl-games`.
const REGISTRY_CRATES: &[&str] = &["tl-games", "tl-settings"];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Crate names listed in the dependency sections of a manifest.
fn dependencies(manifest: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(manifest).unwrap();
    let mut deps = Vec::new();
    let mut in_deps = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_deps = line.contains("dependencies");
            continue;
        }
        if in_deps && let Some((name, _)) = line.split_once('=') {
            let name = name.trim().split('.').next().unwrap_or("").trim();
            if !name.is_empty() && !name.starts_with('#') {
                deps.push(name.to_string());
            }
        }
    }
    deps
}

fn manifests(dir: &str) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(workspace().join(dir))
        .unwrap()
        .flatten()
        .map(|e| e.path().join("Cargo.toml"))
        .filter(|p| p.is_file())
        .map(|p| {
            let name = p
                .parent()
                .and_then(Path::file_name)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, p)
        })
        .collect();
    out.sort();
    out
}

#[test]
fn games_stay_independent() {
    let crates = manifests("crates");
    for g in GAME_CRATES {
        assert!(crates.iter().any(|(n, _)| n == g), "{g} is not a crate");
    }
    for (name, manifest) in &crates {
        let deps = dependencies(manifest);
        let games: Vec<&String> = deps
            .iter()
            .filter(|d| GAME_CRATES.contains(&d.as_str()))
            .collect();
        if SHARED_CRATES.contains(&name.as_str()) {
            assert!(games.is_empty(), "shared crate {name} depends on {games:?}");
        } else if GAME_CRATES.contains(&name.as_str()) {
            assert!(games.is_empty(), "game crate {name} depends on {games:?}");
        } else {
            assert!(
                REGISTRY_CRATES.contains(&name.as_str()),
                "unexpected crate {name}: classify it here"
            );
        }
    }
    for (name, manifest) in &manifests("apps") {
        let deps = dependencies(manifest);
        let games: Vec<&String> = deps
            .iter()
            .filter(|d| GAME_CRATES.contains(&d.as_str()))
            .collect();
        assert!(
            games.is_empty() || GAME_TOOLS.contains(&name.as_str()),
            "app {name} depends on {games:?} directly; use tl-games"
        );
    }
}

#[test]
fn apps_do_not_depend_on_apps() {
    let apps = manifests("apps");
    for (name, manifest) in &apps {
        for dep in dependencies(manifest) {
            assert!(
                !apps.iter().any(|(app, _)| app == &dep),
                "app {name} depends on app {dep}; move the shared code into a crate"
            );
        }
    }
}
