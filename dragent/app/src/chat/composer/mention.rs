//! The `@` menu, which the `+` opens too: files of the chat's folder, files
//! from the computer, and work to link. Its rows are the quick chat's, found
//! off the interface thread.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dragent_host::chat::{Chat, ChatAnswer, ChatRequest};
use warpui::UpdateView as _;
use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::ChatComposer;
use crate::chat::chat_links;
use crate::chat::tab::link::host_of;
use crate::console::mention_popup::{MentionEntry, MentionKind};
use crate::terminal::view::chat_mentions;
use crate::workspace::project_links::PromptLink;

/// A service is asked once typing pauses.
const PAUSE: Duration = Duration::from_millis(250);

/// The chats of the computer `folder` is on. Waits for its host.
fn chats(folder: &Path) -> Vec<Chat> {
    match host_of(folder).chat(ChatRequest::List) {
        Ok(ChatAnswer::Chats { chats }) => chats,
        _ => Vec::new(),
    }
}

/// "Folder…", after "Attach files…".
fn add_folder(rows: &mut Vec<MentionEntry>, query: &str) {
    let label = crate::i18n::translate("terminal.mentions.folder", "Folder…");
    let query = query.to_lowercase();
    if !label.to_lowercase().contains(&query) && !"folder".contains(&query) {
        return;
    }
    let at = usize::from(rows.first().is_some_and(|row| row.payload == "attach"));
    let row = MentionEntry {
        label,
        kind: MentionKind::Action,
        detail: crate::i18n::translate(
            "terminal.mentions.pick-folder",
            "The agent reads it where it is; nothing is copied",
        ),
        payload: "folder".into(),
        ..Default::default()
    };
    rows.insert(at, row);
}

/// "Copy prompt link", last of what can be added.
fn add_prompt_link(rows: &mut Vec<MentionEntry>) {
    let adds = |row: &MentionEntry| row.kind == MentionKind::Action && row.payload != "connect";
    let at = rows.iter().take_while(|row| adds(row)).count();
    let row = MentionEntry {
        label: crate::i18n::translate("chat.copy.prompt-link", "Copy prompt link"),
        kind: MentionKind::Action,
        detail: crate::i18n::translate(
            "chat.prompt-link.about",
            "Opens Dragent with this message written, not sent",
        ),
        payload: "prompt-link".into(),
        ..Default::default()
    };
    rows.insert(at, row);
}

/// Why there is no link to a message.
pub fn no_prompt_link() -> String {
    crate::i18n::translate(
        "chat.prompt-link.too-long",
        "This message is too long for a link.",
    )
}

impl ChatComposer {
    /// The words of the message, with its quotes, as a link. Files stay here:
    /// they are only on this computer.
    fn copy_prompt_link(&mut self, ctx: &mut ViewContext<Self>) {
        let text = super::quotes::joined(&self.quotes, self.named_text(ctx).trim());
        self.notice = Some(match crate::chat::prompt_links::link_to(&text) {
            None => no_prompt_link(),
            Some(link) => {
                ctx.clipboard().write(ClipboardContent::plain_text(link));
                match self.attachments.is_empty() {
                    true => crate::i18n::translate("chat.prompt-link.copied", "Link copied."),
                    false => crate::i18n::translate(
                        "chat.prompt-link.copied-no-files",
                        "Link copied. The files aren't in it.",
                    ),
                }
            }
        });
    }

    /// The folder the chat works in, or the one a new chat will.
    pub(super) fn folder(&self) -> Option<PathBuf> {
        self.state
            .chat
            .as_ref()
            .map(|chat| chat.folder.clone())
            .or_else(|| Some(self.state.folder.clone()))
            .filter(|folder| !folder.as_os_str().is_empty())
    }

    /// The `+`: a second press closes what the first opened.
    pub(super) fn open_add(&mut self, ctx: &mut ViewContext<Self>) {
        self.stop = None;
        self.close_menu(ctx);
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.toggle_mention_menu(ectx);
        });
        self.focus_field(ctx);
    }

    /// Something other than a file was picked.
    pub(super) fn on_mention_pick(
        &mut self,
        kind: MentionKind,
        payload: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        match kind {
            MentionKind::Action if payload == "attach" => self.pick_files(false, ctx),
            MentionKind::Action if payload == "prompt-link" => self.copy_prompt_link(ctx),
            MentionKind::Action if payload == "folder" => self.pick_files(true, ctx),
            MentionKind::Action if payload.starts_with("snap-") => ctx.dispatch_typed_action_deferred(
                crate::workspace::WorkspaceAction::Snap { page: payload == "snap-page" },
            ),
            MentionKind::Action if payload == "connect" => ctx.dispatch_typed_action_deferred(
                crate::workspace::WorkspaceAction::OpenSettingsSection(
                    crate::settings::SettingsSection::Integrations,
                ),
            ),
            MentionKind::LinkKind => self.link_kind = serde_json::from_str(payload).ok(),
            MentionKind::Link => {
                self.link_kind = None;
                let Ok(link) = serde_json::from_str::<PromptLink>(payload) else {
                    return;
                };
                let same = |l: &PromptLink| l.url == link.url && l.identifier == link.identifier;
                if !self.links.iter().any(same) {
                    self.links.push(link);
                }
            }
            _ => {}
        }
        self.changed(ctx);
    }

    pub(super) fn search_mentions(
        &mut self,
        anchor: usize,
        query: String,
        ctx: &mut ViewContext<Self>,
    ) {
        self.mention_generation += 1;
        let generation = self.mention_generation;
        let folder = self.folder().unwrap_or_default();
        let (searching, recent) = (self.link_kind, self.recent.clone());
        let connected = chat_mentions::connected_kinds();
        let own = self.state.chat.as_ref().map(|chat| chat.id);
        let others = match searching {
            None => self.other_rows(&query, ctx),
            Some(_) => Vec::new(),
        };
        // Offered when there is something to link to besides the `@` itself.
        let written = !self.text(ctx).trim().trim_end_matches('@').is_empty() || !self.quotes.is_empty();
        let wait = searching.is_some() && !query.is_empty();
        let done = crate::bg::run_result(move || {
            if wait {
                std::thread::sleep(PAUSE);
            }
            let mut rows = chat_mentions::at_rows(
                &folder, &query, searching, &connected, &recent,
            );
            if searching.is_none() {
                add_folder(&mut rows, &query);
                if written && query.is_empty() {
                    add_prompt_link(&mut rows);
                }
                rows.extend(others);
            }
            if searching.is_none() && !query.trim().is_empty() {
                rows.extend(chat_links::rows(chats(&folder), &query, own));
            }
            Ok(rows)
        });
        ctx.spawn(done, move |view, rows, ctx| {
            if generation != view.mention_generation {
                return;
            }
            let Ok(rows) = rows else {
                return;
            };
            ctx.update_view(&view.editor, |editor, ectx| {
                editor.set_mention_candidates(anchor, rows, ectx)
            });
            view.changed(ctx);
        });
    }
}
