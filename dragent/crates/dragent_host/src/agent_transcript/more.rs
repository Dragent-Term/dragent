//! Dispatch and home folders for the newer transcript readers.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::agent_sessions::AgentSession;

use super::{droid, grok, hermes, kimi, pi, Extent, Row};

const PROVIDERS: &[&str] = &["grok", "kimi", "droid", "hermes", "pi", "omp"];

pub(super) fn home(record: &AgentSession) -> Option<PathBuf> {
    let provider = record.provider.as_str();
    if !PROVIDERS.contains(&provider) {
        return None;
    }
    if let Some(binding) = &record.account {
        if let crate::agent_accounts::Selection::Profile(id) = binding.selection {
            let dir = crate::agent_accounts::root().join(id.to_string());
            return Some(match provider {
                "grok" => dir.join(".grok"),
                "hermes" => hermes::profile_home(&dir),
                "droid" => dir.join(".factory"),
                "kimi" => dir.join(".kimi"),
                "pi" | "omp" => dir.join("agent"),
                _ => dir,
            });
        }
    }
    match provider {
        "grok" => std::env::var_os("GROK_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| super::home().map(|home| home.join(".grok"))),
        "hermes" => hermes::home(),
        "droid" => droid::home(),
        "kimi" => std::env::var_os("KIMI_SHARE_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("KIMI_CODE_HOME")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| {
                std::env::var_os("KIMI_HOME")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| {
                super::home().map(|home| {
                    let kimi = home.join(".kimi");
                    if kimi.is_dir() || !home.join(".kimi-code").is_dir() {
                        kimi
                    } else {
                        home.join(".kimi-code")
                    }
                })
            }),
        "pi" => std::env::var_os("PI_CODING_AGENT_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| super::home().map(|home| home.join(".pi").join("agent"))),
        "omp" => std::env::var_os("OMP_CODING_AGENT_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("PI_CODING_AGENT_DIR")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| super::home().map(|home| home.join(".omp").join("agent"))),
        _ => None,
    }
}

pub(super) fn locate(base: &Path, id: &str, provider: &str) -> Option<PathBuf> {
    match provider {
        "kimi" => kimi::locate(base, id),
        "droid" => droid::locate(base, id),
        "grok" => grok::locate(base, id),
        "hermes" => hermes::locate(base, id),
        "pi" => pi::locate(base, id, false),
        "omp" => pi::locate(base, id, true),
        _ => None,
    }
}

pub(super) fn read(
    path: &Path,
    provider: &str,
    session: Option<&str>,
    extent: Extent,
) -> io::Result<Vec<Row>> {
    match provider {
        "kimi" => Ok(kimi::parse(&super::lines_of(path, extent)?)),
        "droid" => Ok(droid::parse(&super::lines_of(path, extent)?)),
        "grok" => grok::read(path, extent),
        "hermes" => hermes::read(path, session, extent),
        "pi" => Ok(pi::parse_pi(&super::lines_of(path, extent)?)),
        "omp" => Ok(pi::parse_omp(&super::lines_of(path, extent)?)),
        _ => Ok(Vec::new()),
    }
}

/// A line's `timestamp`: RFC 3339 text, or Unix seconds or milliseconds.
pub(super) fn timestamp_any(value: &Value) -> Option<i64> {
    let stamp = value.get("timestamp")?;
    if let Some(text) = stamp.as_str() {
        return super::rfc3339_millis(text);
    }
    let number = stamp.as_f64()?;
    Some(if number.abs() < 100_000_000_000.0 {
        (number * 1000.0).round() as i64
    } else {
        number.round() as i64
    })
}
