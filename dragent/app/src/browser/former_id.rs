//! Keeps the browser pane's website sign-ins across the Mac app's change of
//! bundle identifier: WebKit files them under the identifier.

use std::path::Path;

const FORMER: &str = "com.dragent.app";
const CURRENT: &str = "com.dragent.desktop";

/// Call before the first web view exists. A single rename, so it is cheap
/// and never leaves half of the data behind.
pub fn adopt_website_data() {
    // A chosen data folder is a test or side-by-side run, not the person's app.
    if dragent_paths::is_dev() || std::env::var_os("DRAGENT_HOME").is_some() {
        return;
    }
    let Some(home) = dirs::home_dir() else { return };
    match adopt(&home.join("Library/WebKit")) {
        Ok(true) => log::info!("[browser] kept website data from {FORMER}"),
        Ok(false) => {}
        Err(error) => log::warn!("[browser] couldn't keep website data from {FORMER}: {error}"),
    }
}

fn adopt(webkit: &Path) -> std::io::Result<bool> {
    let former = webkit.join(FORMER).join("WebsiteDataStore");
    let current = webkit.join(CURRENT).join("WebsiteDataStore");
    if !former.is_dir() || current.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(webkit.join(CURRENT))?;
    std::fs::rename(former, current)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(webkit: &Path, id: &str, cookie: &str) {
        let dir = webkit.join(id).join("WebsiteDataStore/site");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cookies"), cookie).unwrap();
    }

    fn cookie(webkit: &Path) -> String {
        std::fs::read_to_string(webkit.join(CURRENT).join("WebsiteDataStore/site/cookies")).unwrap()
    }

    #[test]
    fn website_data_moves_once() {
        let webkit = tempfile::tempdir().unwrap();
        assert!(!adopt(webkit.path()).unwrap());
        store(webkit.path(), FORMER, "signed in");
        assert!(adopt(webkit.path()).unwrap());
        assert_eq!(cookie(webkit.path()), "signed in");
        assert!(!adopt(webkit.path()).unwrap());
    }

    #[test]
    fn newer_website_data_is_never_replaced() {
        let webkit = tempfile::tempdir().unwrap();
        store(webkit.path(), FORMER, "old");
        store(webkit.path(), CURRENT, "new");
        assert!(!adopt(webkit.path()).unwrap());
        assert_eq!(cookie(webkit.path()), "new");
    }
}
