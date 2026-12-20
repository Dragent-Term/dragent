//! A GitHub token, cached in process.
//!
//! The token is never stored by Dragent: `gh` owns the sign-in. We only read it
//! from the environment or once from `gh auth token`, then remember it briefly.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

struct Cached {
    token: Zeroizing<String>,
    at: Instant,
}

/// Short enough that a rotated or revoked token is picked up again.
const TTL: Duration = Duration::from_secs(300);

static CACHE: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();

/// The keychain item the Integrations page saves GitHub credentials in.
const GITHUB_ACCOUNT: &str = "integration/github";

/// A GitHub token saved from Settings, and the host it belongs to.
pub fn stored() -> Option<(String, String)> {
    let raw = crate::secrets::get(&dragent_paths::keychain_service(), GITHUB_ACCOUNT)
        .ok()
        .flatten()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let credentials = &value["credentials"];
    let token = credentials["token"].as_str()?.trim();
    if token.is_empty() {
        return None;
    }
    let host = credentials["url"]
        .as_str()
        .unwrap_or("https://github.com")
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("github.com")
        .to_string();
    Some((host, token.to_string()))
}

pub fn token(host: &str) -> Result<Zeroizing<String>, String> {
    for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            return Ok(Zeroizing::new(value.to_string_lossy().into_owned()));
        }
    }

    if let Some((stored_host, value)) = stored() {
        if stored_host.eq_ignore_ascii_case(host) {
            return Ok(Zeroizing::new(value));
        }
    }

    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache
        .lock()
        .map_err(|_| "The GitHub token cache is unavailable".to_string())?;
    if let Some(entry) = cache.get(host) {
        if entry.at.elapsed() < TTL {
            return Ok(entry.token.clone());
        }
    }

    let output = crate::host_tools::command("gh")
        .args(["auth", "token", "--hostname", host])
        .output()
        .map_err(|error| {
            format!("Install the GitHub CLI (gh) or set GH_TOKEN to use GitHub: {error}")
        })?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(if detail.trim().is_empty() {
            format!("No GitHub token for {host}. Run gh auth login or set GH_TOKEN.")
        } else {
            format!("No GitHub token for {host}: {}", detail.trim())
        });
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() {
        return Err(format!(
            "No GitHub token for {host}. Run gh auth login or set GH_TOKEN."
        ));
    }
    let token = Zeroizing::new(value);
    cache.insert(
        host.to_string(),
        Cached {
            token: token.clone(),
            at: Instant::now(),
        },
    );
    Ok(token)
}
