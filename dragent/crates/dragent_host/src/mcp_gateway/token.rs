//! The OAuth token store the in-app MCP client already uses:
//! `mcp-tokens/<server>.json` (0600) under the platform support folder, with a
//! best-effort OS credential-store copy. The gateway reads the same tokens and
//! refreshes them with the stored refresh token; it never starts a browser.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// Serializes refreshes so two proxied calls don't rotate one refresh token
/// twice (servers commonly invalidate the old one).
static REFRESHING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn safe_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn token_path(dir: &Path, server: &str) -> PathBuf {
    dir.join(format!("{}.json", safe_name(server)))
}

pub fn access_token(stored: &Value) -> Option<String> {
    for field in ["access_token", "accessToken", "token", "id_token"] {
        if let Some(token) = stored[field].as_str().filter(|token| !token.is_empty()) {
            return Some(token.to_string());
        }
    }
    None
}

pub fn load(dir: &Path, server: &str) -> Option<Value> {
    if let Ok(text) = std::fs::read_to_string(token_path(dir, server)) {
        if let Ok(value) = serde_json::from_str(&text) {
            return Some(value);
        }
    }
    keychain_load(server)
}

pub fn save(dir: &Path, server: &str, value: &Value, mirror_keychain: bool) -> Result<(), String> {
    use std::io::Write;
    let path = token_path(dir, server);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|error| error.to_string())?;
    file.write_all(text.as_bytes())
        .map_err(|error| error.to_string())?;
    drop(file);
    std::fs::rename(&temporary, &path).map_err(|error| error.to_string())?;
    if mirror_keychain {
        keychain_save(server, &text);
    }
    Ok(())
}

/// A usable access token for `server`: the stored one, refreshed first if it
/// is about to expire.
pub fn valid_access_token(dir: &Path, server: &str, mirror_keychain: bool) -> Option<String> {
    let stored = load(dir, server)?;
    let stored = refresh_if_needed(dir, server, stored, mirror_keychain);
    access_token(&stored)
}

/// Refresh after the server rejected the token, whatever its recorded expiry.
pub fn refresh_now(dir: &Path, server: &str, mirror_keychain: bool) -> Option<Value> {
    let _turn = REFRESHING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Another thread may have refreshed while this one waited.
    let stored = load(dir, server)?;
    refresh(dir, server, &stored, mirror_keychain)
}

fn refresh_if_needed(dir: &Path, server: &str, stored: Value, mirror_keychain: bool) -> Value {
    fn fresh(stored: &Value) -> bool {
        stored["_mcp_expires_at"]
            .as_u64()
            .is_none_or(|expires_at| now_secs().saturating_add(60) < expires_at)
    }
    if fresh(&stored) {
        return stored;
    }
    let _turn = REFRESHING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stored = load(dir, server).unwrap_or(stored);
    if fresh(&stored) {
        return stored;
    }
    refresh(dir, server, &stored, mirror_keychain).unwrap_or(stored)
}

fn refresh(dir: &Path, server: &str, stored: &Value, mirror_keychain: bool) -> Option<Value> {
    let refresh_token = stored["refresh_token"]
        .as_str()
        .filter(|token| !token.is_empty())?
        .to_string();
    let token_endpoint = stored["_mcp_token_endpoint"].as_str()?.to_string();
    let body = format!(
        "grant_type=refresh_token&refresh_token={}",
        form_encode(&refresh_token)
    );
    let response = ureq::post(&token_endpoint)
        .timeout(std::time::Duration::from_secs(30))
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("Accept", "application/json")
        .send_string(&body)
        .ok()?;
    let mut updated: Value = response.into_json().ok()?;
    // Servers may omit the refresh token when it hasn't changed (RFC 6749 §6).
    if updated["refresh_token"]
        .as_str()
        .map_or(true, str::is_empty)
    {
        updated["refresh_token"] = stored["refresh_token"].clone();
    }
    updated["_mcp_token_endpoint"] = Value::String(token_endpoint);
    if let Some(expires_in) = updated["expires_in"].as_u64() {
        updated["_mcp_expires_at"] = json!(now_secs().saturating_add(expires_in));
    }
    log::info!("[mcp-gateway] refreshed the stored token for '{server}'");
    save(dir, server, &updated, mirror_keychain).ok()?;
    Some(updated)
}

fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[cfg(not(target_family = "wasm"))]
fn keychain_load(server: &str) -> Option<Value> {
    let json = crate::secrets::get(
        dragent_paths::keychain_service(),
        &format!("mcp_token:{server}"),
    )
    .ok()??;
    serde_json::from_str(&json).ok()
}

#[cfg(not(target_family = "wasm"))]
fn keychain_save(server: &str, json: &str) {
    if let Err(error) = crate::secrets::set(
        dragent_paths::keychain_service(),
        &format!("mcp_token:{server}"),
        json,
    ) {
        log::debug!("[mcp-gateway] keychain copy skipped for '{server}': {error}");
    }
}

#[cfg(target_family = "wasm")]
fn keychain_load(_server: &str) -> Option<Value> {
    None
}

#[cfg(target_family = "wasm")]
fn keychain_save(_server: &str, _json: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_token_is_read_from_the_file() {
        let dir = std::env::temp_dir().join(format!("dragent-gw-token-{}", uuid::Uuid::new_v4()));
        save(&dir, "my server", &json!({"access_token": "secret"}), false).unwrap();
        assert_eq!(
            access_token(&load(&dir, "my server").unwrap()).as_deref(),
            Some("secret")
        );
        assert!(token_path(&dir, "my server").ends_with("my_server.json"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unexpired_token_is_not_refreshed() {
        let dir = std::env::temp_dir().join(format!("dragent-gw-token-{}", uuid::Uuid::new_v4()));
        let far = now_secs() + 3600;
        save(
            &dir,
            "srv",
            &json!({"access_token": "a", "_mcp_expires_at": far}),
            false,
        )
        .unwrap();
        assert_eq!(valid_access_token(&dir, "srv", false).as_deref(), Some("a"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
