//! Commands the person always allows the terminal's agent: kept in a file of
//! their own, so that Settings, open in another window, never saves over one
//! just added.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

static RULES: Mutex<Option<Vec<String>>> = Mutex::new(None);

fn file() -> PathBuf {
    dragent_paths::home().join("terminal_agent_allowed.json")
}

fn read() -> Vec<String> {
    let text = std::fs::read_to_string(file()).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn held() -> MutexGuard<'static, Option<Vec<String>>> {
    RULES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Read from the disk once, then known.
pub(crate) fn all() -> Vec<String> {
    held().get_or_insert_with(read).clone()
}

pub(crate) fn allow(rule: String) {
    change(move |rules| {
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    });
}

pub(crate) fn forget(rule: &str) {
    change(|rules| rules.retain(|known| known != rule));
}

/// Known at once; written in the background, the newest last.
fn change(what: impl FnOnce(&mut Vec<String>)) {
    what(held().get_or_insert_with(read));
    if cfg!(test) {
        return;
    }
    crate::bg::detach(|| {
        static WRITING: Mutex<()> = Mutex::new(());
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let rules = held().clone().unwrap_or_default();
        let text = serde_json::to_string_pretty(&rules).unwrap_or_default();
        if let Err(error) = std::fs::write(file(), text) {
            log::warn!("[helper] couldn't keep what is always allowed: {error}");
        }
    });
}
