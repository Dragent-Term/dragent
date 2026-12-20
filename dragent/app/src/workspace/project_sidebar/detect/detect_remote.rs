//! Remote half of environment detection: manifest presence and tool
//! versions read from the project's own machine instead of this Mac.
//!
//! Background callers only (the sidebar's project-info pass): every read
//! here is an SSH round trip, so nothing in this module may run on the UI
//! thread. Presence comes from one directory listing; versions come from
//! the machine's own tool probe (the same `ProbeTools` report the machine
//! page uses), never from this Mac's PATH.

use super::{RuntimeInfo, RuntimeKind};
use dragent_host::development::{DevelopmentRequest, DevelopmentResponse, ToolStatus};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Entry names in remote `dir` (files and folders), empty when the machine
/// can't be asked.
fn remote_names(dir: &Path) -> HashSet<String> {
    crate::remote_fs::list(dir)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.path.rsplit('/').next())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Tool versions on the machine behind `dir`, by executable name. Empty
/// when the machine is unreachable or its runtime predates `ProbeTools`.
fn remote_versions(dir: &Path) -> HashMap<String, String> {
    let Some(remote) = crate::remote_fs::resolve(dir) else {
        return HashMap::new();
    };
    let Ok(client) = crate::remote_fs::client(&remote.machine_id) else {
        return HashMap::new();
    };
    let names = [
        "node", "bun", "deno", "rustc", "go", "java", "kotlin", "python3", "python", "ruby",
        "php", "swift",
    ];
    let queries = names
        .iter()
        .map(|name| crate::settings::tool_catalog::query(name))
        .collect();
    match client.development(DevelopmentRequest::ProbeTools { tools: queries }) {
        Ok(DevelopmentResponse::ToolsReport(report)) => report
            .tools
            .into_iter()
            .filter(|tool| tool.status != ToolStatus::Missing)
            .filter_map(|tool| tool.version.map(|version| (tool.name, version)))
            .collect(),
        _ => HashMap::new(),
    }
}

fn push(runtimes: &mut Vec<RuntimeInfo>, kind: RuntimeKind, version: Option<String>) {
    runtimes.push(RuntimeInfo {
        kind,
        version: version.unwrap_or_default(),
    });
}

/// Detect runtimes in a remote directory: kinds from the machine's own
/// listing, versions from the machine's own tool probe.
pub(super) fn detect_runtimes_remote(dir: &Path) -> Vec<RuntimeInfo> {
    let names = remote_names(dir);
    let has = |name: &str| names.contains(name);
    let versions = remote_versions(dir);
    let version = |name: &str| versions.get(name).cloned();
    let mut runtimes = Vec::new();

    if has("package.json") || has("node_modules") {
        if has("bun.lockb") || has("bunfig.toml") {
            push(&mut runtimes, RuntimeKind::Bun, version("bun"));
        } else if has("deno.json") || has("deno.jsonc") {
            push(&mut runtimes, RuntimeKind::Deno, version("deno"));
        } else {
            // A pinned version file wins, like local detection.
            let pinned = [".node-version", ".nvmrc"].iter().find_map(|file| {
                crate::remote_fs::read_to_string(&dir.join(file))
                    .map(|text| text.trim().trim_start_matches('v').to_string())
                    .filter(|text| !text.is_empty())
            });
            let node = pinned
                .or_else(|| version("node").map(|text| text.trim_start_matches('v').to_string()));
            push(&mut runtimes, RuntimeKind::Node, node);
        }
    }

    if has("Cargo.toml") {
        let parsed = version("rustc").map(|text| {
            text.split_whitespace()
                .nth(1)
                .unwrap_or(&text)
                .to_string()
        });
        push(&mut runtimes, RuntimeKind::Rust, parsed);
    }

    if has("go.mod") {
        let parsed = version("go").map(|text| {
            text.split_whitespace()
                .find(|part| part.starts_with("go1") || part.starts_with("go2"))
                .map(|part| part.trim_start_matches("go").to_string())
                .unwrap_or(text)
        });
        push(&mut runtimes, RuntimeKind::Go, parsed);
    }

    if has("pom.xml") || has("build.gradle") || has("build.gradle.kts") {
        let is_kotlin = has("build.gradle.kts")
            || names.iter().any(|name| name.ends_with(".kt"));
        if is_kotlin {
            let parsed = version("kotlin")
                .and_then(|text| super::extract_first_semver(&text).or(Some(text)));
            push(&mut runtimes, RuntimeKind::Kotlin, parsed);
        }
        let parsed = version("java").map(|text| {
            text.split('"')
                .nth(1)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| super::extract_first_semver(&text).unwrap_or(text))
        });
        push(&mut runtimes, RuntimeKind::Java, parsed);
    }

    if has("pyproject.toml") || has("requirements.txt") || has("setup.py") || has("Pipfile") {
        let parsed = version("python3")
            .or_else(|| version("python"))
            .map(|text| {
                text.split_whitespace()
                    .nth(1)
                    .unwrap_or(&text)
                    .to_string()
            });
        push(&mut runtimes, RuntimeKind::Python, parsed);
    }

    if has("Gemfile") {
        let parsed = version("ruby").map(|text| {
            text.split_whitespace()
                .nth(1)
                .unwrap_or(&text)
                .to_string()
        });
        push(&mut runtimes, RuntimeKind::Ruby, parsed);
    }

    if has("composer.json") {
        let parsed = version("php").map(|text| {
            text.split_whitespace()
                .nth(1)
                .unwrap_or(&text)
                .to_string()
        });
        push(&mut runtimes, RuntimeKind::Php, parsed);
    }

    if has("Package.swift") {
        let parsed = version("swift")
            .and_then(|text| super::extract_first_semver(&text).or(Some(text)));
        push(&mut runtimes, RuntimeKind::Swift, parsed);
    }

    runtimes
}

/// Whether a remote repository looks like a monorepo, mirroring the local
/// checks against the machine's own listing.
pub(super) fn is_monorepo_remote(git_root: &Path) -> bool {
    for dir in &["packages", "apps", "services", "libs"] {
        if let Ok(entries) = crate::remote_fs::list(&git_root.join(dir)) {
            if entries.iter().filter(|entry| entry.directory).count() > 1 {
                return true;
            }
        }
    }
    ["pnpm-workspace.yaml", "rush.json", "nx.json", "lerna.json"]
        .iter()
        .any(|file| crate::remote_fs::exists(&git_root.join(file)))
}
