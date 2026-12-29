//! Pictures for the message box: of the window in front, by a shortcut that
//! works in every app, and of the page in the browser beside a chat.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use warpui::keymap::Keystroke;
use warpui::{AppContext, Entity, SingletonEntity, UpdateView, ViewContext, ViewHandle, WindowId};

use super::environment_panel::EnvironmentPage;
use super::pane::WorkspacePane;
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::browser::agent::AgentCommand;
use crate::browser::BrowserView;
use crate::chat::composer::new_paste_path;
use crate::chat::tab::ChatTabView;

const ACTION: &str = "workspace:snap_window";

/// Outlives any one window: the shortcut works with none in front.
struct Snaps;

impl Entity for Snaps {
    type Event = ();
}

impl SingletonEntity for Snaps {}

/// One at a time: in Dragent itself both ways of hearing the shortcut may.
static BUSY: AtomicBool = AtomicBool::new(false);

pub(super) fn register(ctx: &mut AppContext) {
    ctx.add_singleton_model(|_| Snaps);
    ctx.add_global_action(ACTION, |_: &(), ctx: &mut AppContext| snap_for_last_chat(ctx));
}

/// Listen for the shortcut in every app, or stop, as the settings now say.
pub(super) fn sync_shortcut(ctx: &mut AppContext) {
    static HEARD: Mutex<Option<Keystroke>> = Mutex::new(None);
    let settings = crate::settings::AppSettings::global();
    let chord = settings.shortcuts.effective_chord("snap-window");
    let wanted = chord
        .filter(|_| settings.computer_use.window_shortcut)
        .and_then(|chord| Keystroke::parse(chord.trim()).ok());
    let mut heard = HEARD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *heard == wanted {
        return;
    }
    if let Some(before) = heard.take() {
        ctx.unregister_global_shortcut(&before);
    }
    if let Some(chord) = &wanted {
        ctx.register_global_shortcut(chord.clone(), ACTION, ());
    }
    *heard = wanted;
}

/// A picture of the window in front, as a file named after its app. Waits
/// for the system.
fn picture_window() -> Result<PathBuf, String> {
    use dragent_computer::{Access, PermissionKind};
    if dragent_computer::permissions().screen_recording == Access::Missing {
        // The system asks once; after that only its settings page helps.
        if !dragent_computer::request_permission(PermissionKind::ScreenRecording) {
            let _ = dragent_computer::open_permission_settings(PermissionKind::ScreenRecording);
            return Err(crate::i18n::translate(
                "chat.snap.not-allowed",
                "Dragent isn't allowed to record the screen yet. Allow it in System Settings, then open Dragent again.",
            ));
        }
    }
    let made = new_paste_path("window.png");
    let folder = made.parent().ok_or("no folder for the picture")?.to_path_buf();
    crate::chat::composer::write_private(&made, b"")?;
    let app = dragent_computer::picture_in_front(made.clone()).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&folder);
    })?;
    let named = folder.join(file_name(&app));
    match std::fs::rename(&made, &named) {
        Ok(()) => Ok(named),
        Err(_) => Ok(made),
    }
}

/// The app's name as a file's, for the agent and the person to go by.
fn file_name(app: &str) -> String {
    let name: String = app
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '-' })
        .take(60)
        .collect();
    match name.trim_matches(|c: char| c == '.' || c.is_whitespace()) {
        "" => "window.png".into(),
        name => format!("{name}.png"),
    }
}

fn snap_for_last_chat(ctx: &mut AppContext) {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    Snaps::handle(ctx).update(ctx, |_, ctx| {
        // Taken before Dragent comes to the front and covers it.
        ctx.spawn(crate::bg::run_result(picture_window), |_, taken, ctx| {
            BUSY.store(false, Ordering::Release);
            put_in_last_chat(taken, ctx);
        });
    });
}

fn put_in_last_chat(taken: Result<PathBuf, String>, ctx: &mut AppContext) {
    let Some(chat) = super::chat_tabs::show_last_chat(ctx).or_else(|| new_chat(ctx)) else {
        log::warn!("[snap] there is no window to put the picture in");
        return;
    };
    give(&chat, taken, ctx);
}

fn give(chat: &ViewHandle<ChatTabView>, taken: Result<PathBuf, String>, ctx: &mut impl UpdateView) {
    ctx.update_view(chat, |chat, ctx| match taken {
        Ok(picture) => chat.attach_made(picture, ctx),
        Err(why) => chat.say(why, ctx),
    });
}

/// A new chat, in the window used last.
fn new_chat(ctx: &mut AppContext) -> Option<ViewHandle<ChatTabView>> {
    let windows: Vec<WindowId> = ctx.windows().active_window().into_iter().chain(ctx.window_ids()).collect();
    let (window, workspace) = windows.into_iter().find_map(|window| {
        let found = ctx.views_of_type::<WorkspaceView>(window)?.into_iter().next()?;
        Some((window, found))
    })?;
    ctx.windows().show_window_and_focus_app(window);
    ctx.update_view(&workspace, |workspace, ctx| {
        let address = crate::chat::tab::Address {
            chat: None,
            agent: dragent_acp::agents::AGENTS[0].id.to_string(),
            reading: None,
            seen: 0,
        };
        workspace.open_new_chat(address, None, ctx)
    })
}

impl WorkspaceView {
    /// The `+` menu's pictures, and the shortcut inside Dragent: for the chat
    /// or agent in front, else the last chat.
    pub(super) fn snap_for_pane_in_front(&mut self, page: bool, ctx: &mut ViewContext<Self>) {
        let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id);
        let pane = front.map(|tab| (tab.id, tab.pane.clone()));
        if page {
            let Some((tab, pane)) = pane else { return };
            return self.picture_page(tab, ctx, move |_, taken, ctx| give_pane(&pane, taken, ctx));
        }
        if BUSY.swap(true, Ordering::AcqRel) {
            return;
        }
        ctx.spawn(crate::bg::run_result(picture_window), move |_, taken, ctx| {
            BUSY.store(false, Ordering::Release);
            match pane {
                Some((_, pane @ (WorkspacePane::Chat(_) | WorkspacePane::Terminal(_)))) => give_pane(&pane, taken, ctx),
                _ => ctx.dispatch_global_action(ACTION, ()),
            }
        });
    }

    /// A message in chat tab `tab` is about the page beside it.
    pub(super) fn picture_page_for_message(
        &mut self,
        tab: usize,
        chat: &ViewHandle<ChatTabView>,
        ctx: &mut ViewContext<Self>,
    ) {
        let chat = chat.clone();
        self.picture_page(tab, ctx, move |_, taken, ctx| {
            chat.update(ctx, |chat, ctx| chat.page_came(taken.ok(), ctx))
        });
    }

    /// The browser the person sees beside tab `tab`: in the right sidebar,
    /// or in a pane next to it.
    fn browser_in_view(&self, tab: usize) -> Option<ViewHandle<BrowserView>> {
        if self.right_panel_visible && self.environment_page == EnvironmentPage::Browser {
            return self.active_dock_browser().map(|(_, browser)| browser);
        }
        let layout = self.split_tree.as_ref().filter(|layout| layout.contains(tab))?;
        self.tabs.iter().find_map(|other| match &other.pane {
            WorkspacePane::Browser(browser) if layout.contains(other.id) => Some(browser.clone()),
            _ => None,
        })
    }

    fn picture_page(
        &mut self,
        tab: usize,
        ctx: &mut ViewContext<Self>,
        then: impl FnOnce(&mut Self, Result<PathBuf, String>, &mut ViewContext<Self>) + 'static,
    ) {
        let Some(browser) = self.browser_in_view(tab) else {
            let none = crate::i18n::translate("chat.snap.no-page", "No page is open in the browser beside this.");
            return then(self, Err(none), ctx);
        };
        let made = new_paste_path("page.png");
        let (sender, answer) = futures::channel::oneshot::channel();
        // The folder first: the page writes its picture itself.
        let ready = {
            let made = made.clone();
            crate::bg::run_result(move || crate::chat::composer::write_private(&made, b""))
        };
        ctx.spawn(ready, move |_, ready, ctx| {
            let reply: crate::browser::agent::AgentReply = Box::new(move |saved| {
                let _ = sender.send(saved);
            });
            match ready {
                Ok(()) => browser.update(ctx, |browser, ctx| browser.picture(AgentCommand::Screenshot(Some(made.clone())), reply, ctx)),
                Err(error) => reply(Err(error)),
            }
            let answer = async move { answer.await.unwrap_or_else(|_| Err("the page closed".into())) };
            ctx.spawn(answer, move |view, saved, ctx| {
                if saved.is_err() {
                    let made = made.clone();
                    crate::bg::detach(move || crate::chat::composer::delete_paste(&made));
                }
                then(view, saved.map(|_| made), ctx)
            });
        });
    }
}

fn give_pane(pane: &WorkspacePane, taken: Result<PathBuf, String>, ctx: &mut ViewContext<WorkspaceView>) {
    match pane {
        WorkspacePane::Chat(chat) => give(chat, taken, ctx),
        WorkspacePane::Terminal(terminal) => ctx.update_view(terminal, |terminal, ctx| match taken {
            Ok(picture) => terminal.receive_context_files(vec![picture], ctx),
            Err(why) => terminal.say_not_attached(why, ctx),
        }),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn a_window_picture_is_named_after_its_app() {
        assert_eq!(file_name("Google Chrome"), "Google Chrome.png");
        assert_eq!(file_name("../a/b:c"), "-a-b-c.png");
        assert_eq!(file_name(" "), "window.png");
    }
}
