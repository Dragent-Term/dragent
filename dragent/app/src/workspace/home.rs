//! Home, which the person knows as "No project": a place for chats that belong to no project. Its workspace is there
//! while something is open in it, and has no project root.

use std::path::{Path, PathBuf};

use uuid::Uuid;
use warpui::ViewContext;

use super::view::WorkspaceView;
use super::ErrorNotice;
use crate::chat::tab::Address;
use crate::i18n::translate;

/// Home's folder. Never the person's real home folder.
pub(crate) fn folder() -> PathBuf {
    dragent_paths::chats_home()
}

/// `path` is Home, or inside it.
pub(crate) fn is_home(path: &Path) -> bool {
    // Workspaces keep the folder's real path.
    let real = super::canonical_memo::canonical_or_same(&dragent_paths::organisation_dir());
    path.starts_with(folder()) || path.starts_with(real.join("home"))
}

pub(crate) fn title() -> String {
    crate::chat::composer::no_project()
}

/// Home's folder, there and only the person's. Background threads only.
fn made() -> std::io::Result<PathBuf> {
    let folder = folder();
    std::fs::create_dir_all(&folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(folder)
}

impl WorkspaceView {
    /// A new chat in Home, in front. The chat itself picks the agent and
    /// settings last used in its folder.
    pub(crate) fn open_home_chat(&mut self, ctx: &mut ViewContext<Self>) {
        self.open_home_chat_from(None, ctx);
    }

    /// The same; `from` is the pane of a chat that hasn't started and goes on
    /// there.
    pub(super) fn open_home_chat_from(&mut self, from: Option<Uuid>, ctx: &mut ViewContext<Self>) {
        self.new_tab_picker_open = false;
        if std::mem::replace(&mut self.chat_tabs.home_coming, true) {
            return;
        }
        ctx.spawn(async move { made() }, move |view, made, ctx| {
            view.chat_tabs.home_coming = false;
            let folder = match made {
                Ok(folder) => folder,
                Err(error) => {
                    log::warn!("[home] couldn't make its folder: {error}");
                    let words = translate(
                        "workspace.home.no-chats-folder",
                        "The folder for chats without a project couldn't be made. Check that your disk isn't full, then try again.",
                    );
                    return view.show_error_notice(ErrorNotice::AgentChat, words, ctx);
                }
            };
            if from.is_some_and(|from| !view.can_move_chat(from, ctx)) {
                return;
            }
            if view.show_home(ctx) {
                let address = Address {
                    chat: None,
                    agent: dragent_acp::agents::AGENTS[0].id.to_string(),
                    reading: None,
                    seen: 0,
                };
                view.open_or_move(address, folder, None, from, ctx);
            }
        });
    }

    /// Bring Home's workspace to the front, made if it isn't there.
    pub(super) fn show_home(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        self.show_owner(&folder(), ctx) || self.make_place(folder(), None, title(), ctx)
    }
}
