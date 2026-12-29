//! Pages an agent made to be shown in the conversation. Each is a file of the
//! chat, so it still works without the agent; its entry only names it. The
//! apps MCP tools come with are kept the same way.

use super::*;

const PAGES: &str = "pages";
/// Everything a page needs is in it, pictures too.
const MAX_PAGE: usize = 2 * 1024 * 1024;
const MAX_TITLE: usize = 120;

fn file(folder: &Path, id: Uuid) -> PathBuf {
    folder.join(PAGES).join(format!("{id}.html"))
}

impl LiveChat {
    pub fn show_page(&self, title: &str, html: &str) -> Result<(), String> {
        if html.trim().is_empty() {
            return Err("The page is empty.".into());
        }
        if html.len() > MAX_PAGE {
            return Err("The page is too big: 2 MB at most, with everything in it.".into());
        }
        let title: String = title.trim().chars().take(MAX_TITLE).collect();
        let id = Uuid::new_v4();
        let mut inner = self.lock();
        if inner.deleted {
            return Err(CHAT_GONE.into());
        }
        let path = file(&inner.folder, id);
        store::private_dir(&inner.folder.join(PAGES))
            .and_then(|()| store::write_private(&path, html.as_bytes()))
            .map_err(|error| format!("Couldn't save the page: {error}"))?;
        let turn = inner.turn_to_log();
        let mut events: Vec<ChatEvent> = inner.translator.flush().into_iter().collect();
        events.push(ChatEvent::Page { id, title });
        if !inner.record(turn, events) {
            let _ = std::fs::remove_file(path);
            return Err("Couldn't save the page.".into());
        }
        Ok(())
    }

    pub fn page(&self, id: Uuid) -> Result<String, String> {
        let path = file(&self.lock().folder, id);
        std::fs::read_to_string(path).map_err(|_| "This page is no longer there.".into())
    }
}

/// Keep an app's HTML in the chat's `folder`. It is named after what is in it:
/// a tool called again, or after a restart, uses the file that is there.
pub fn keep_app(folder: &Path, html: &str) -> std::io::Result<Uuid> {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(html.as_bytes());
    let id = Uuid::from_slice(&hash[..16]).map_err(std::io::Error::other)?;
    let path = file(folder, id);
    if !path.exists() {
        store::private_dir(&folder.join(PAGES))?;
        store::write_private(&path, html.as_bytes())?;
    }
    Ok(id)
}

/// Copy the pages and apps `entries` show for a chat of their own.
pub(super) fn take(entries: &[Entry], from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in entries {
        let (ChatEvent::Page { id, .. } | ChatEvent::App { page: id, .. }) = entry.event else {
            continue;
        };
        store::private_dir(&to.join(PAGES))?;
        match std::fs::copy(file(from, id), file(to, id)) {
            // One that was lost before can't be shown there either.
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("dragent-apps-{}", Uuid::new_v4()));
        store::private_dir(&folder).unwrap();
        folder
    }

    #[test]
    fn an_app_is_kept_once_and_goes_along_to_a_branch() {
        let (from, to) = (folder(), folder());
        let page = keep_app(&from, "<p>hi</p>").unwrap();
        assert_eq!(keep_app(&from, "<p>hi</p>").unwrap(), page);
        assert_ne!(keep_app(&from, "<p>other</p>").unwrap(), page);
        assert_eq!(std::fs::read_dir(from.join(PAGES)).unwrap().count(), 2);

        let event = ChatEvent::App {
            page,
            call: "c1".into(),
            service: "maps".into(),
            title: "route".into(),
            input: serde_json::json!({"from": "a"}),
            result: serde_json::json!({"content": []}),
        };
        EventLog::open(&from).unwrap().append(1, vec![event.clone()], 1).unwrap();
        // Opened again, as after a restart.
        let log = EventLog::open(&from).unwrap();
        let entries = store::read_places(log.path(), &log.after(0, usize::MAX)).unwrap();
        assert_eq!(entries[0].event, event);

        take(&entries, &from, &to).unwrap();
        std::fs::remove_dir_all(&from).unwrap();
        assert_eq!(std::fs::read_to_string(file(&to, page)).unwrap(), "<p>hi</p>");
        std::fs::remove_dir_all(&to).unwrap();
    }
}
