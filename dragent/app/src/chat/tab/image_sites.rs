//! Sites the person lets pictures in a reply load from. Asked about once,
//! then known to every open chat.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// `None` until read from disk: nothing loads before that.
static ALLOWED: RwLock<Option<BTreeSet<String>>> = RwLock::new(None);

#[cfg(not(test))]
fn file() -> PathBuf {
    dragent_paths::home().join("agent-chats").join("image-sites.json")
}

/// Never the person's own.
#[cfg(test)]
fn file() -> PathBuf {
    std::env::temp_dir().join(format!("dragent-image-sites-{}.json", std::process::id()))
}

fn read(file: &Path) -> BTreeSet<String> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Read the choices made in earlier runs. Background only.
pub fn load() {
    if ALLOWED.read().unwrap_or_else(|p| p.into_inner()).is_some() {
        return;
    }
    let sites = read(&file());
    ALLOWED.write().unwrap_or_else(|p| p.into_inner()).get_or_insert_default().extend(sites);
}

pub fn allowed(site: &str) -> bool {
    let held = ALLOWED.read().unwrap_or_else(|p| p.into_inner());
    held.as_ref().is_some_and(|sites| sites.contains(site))
}

/// Pictures from `site` load without asking from now on.
pub fn allow(site: String) {
    let mut held = ALLOWED.write().unwrap_or_else(|p| p.into_inner());
    held.get_or_insert_default().insert(site.clone());
    drop(held);
    crate::bg::detach(move || {
        if let Err(error) = add(&file(), site) {
            log::warn!("[chat] couldn't remember the site: {error}");
        }
    });
}

fn add(file: &Path, site: String) -> std::io::Result<()> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let mut sites = read(file);
    if !sites.insert(site) {
        return Ok(());
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let fresh = file.with_extension("json.new");
    std::fs::write(&fresh, serde_json::to_vec_pretty(&sites)?)?;
    std::fs::rename(fresh, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_remembered_next_to_the_others() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("chats").join("sites.json");
        assert!(read(&file).is_empty());
        add(&file, "a.example".into()).unwrap();
        add(&file, "b.example:8080".into()).unwrap();
        add(&file, "a.example".into()).unwrap();
        assert_eq!(read(&file), BTreeSet::from(["a.example".into(), "b.example:8080".into()]));
    }
}
