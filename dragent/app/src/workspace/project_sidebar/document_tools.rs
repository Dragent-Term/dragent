//! What the bars over an open file offer besides editing it: the file list
//! out of the way, a web page as it looks, the whole text copied.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dragent_workspace_model::BrowserPaneSession;
use warpui::clipboard::ClipboardContent;
use warpui::color::ColorU;
use warpui::elements::{Container, Element, Flex, ParentElement};
use warpui::r#async::Timer;
use warpui::{AppContext, UpdateView, ViewContext, ViewHandle};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};

use super::sidebar_explorer::buffer_search_tooltip;
use super::sidebar_panels::with_alpha;
use super::view::ProjectSidebarView;
use super::ProjectSidebarModel;
use crate::browser::{file_server, BrowserAction, BrowserEvent, BrowserView};
use crate::i18n::translate;
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;
use crate::workspace::WorkspaceAction;

/// How long the copy button says it copied.
const COPIED: Duration = Duration::from_secs(2);
/// Pages keep their cookies here, away from the browser's sign-ins.
const PAGES: &str = "page-preview";

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentAction {
    ToggleExplorer,
    /// A web page as it looks, or its source.
    TogglePage,
    OpenPageInBrowser,
    CopyContents,
    /// A link in the page to somewhere else.
    FollowLink(String),
}

/// The state behind those, kept by the sidebar.
#[derive(Default)]
pub(crate) struct DocumentTools {
    /// The person put the file list away while a file is open.
    pub explorer_hidden: bool,
    /// Web pages open as their source.
    pub page_source: bool,
    /// The open file was asked for at a line, which only its source has.
    line_asked: bool,
    /// It was opened for the person while they write somewhere else.
    pub keep_keyboard: bool,
    page: Option<(PathBuf, ViewHandle<BrowserView>)>,
    copied: bool,
    copies: usize,
}

/// The web page `model` has open, as its folder and its name in it.
fn open_page(model: &ProjectSidebarModel) -> Option<(PathBuf, PathBuf)> {
    let preview = model
        .preview
        .as_ref()
        .filter(|preview| preview.error.is_none())?;
    let file = &preview.relative_path;
    let page = file_server::is_page(file) && !on_review(model) && cfg!(not(target_family = "wasm"));
    page.then(|| (model.workspace_root().to_path_buf(), file.clone()))
}

/// Changes or search results are shown in the file's place.
fn on_review(model: &ProjectSidebarModel) -> bool {
    model.git_file_diff.is_some()
        || model.git_multi_diff.is_some()
        || model.git_diff_loading
        || model.global_search_results.is_some()
}

impl ProjectSidebarView {
    /// The open file was (or wasn't) asked for at a line.
    pub(super) fn opened_at_line(&mut self, line: bool) {
        self.tools.line_asked = line;
    }

    /// The person clicked the file that is already open: its page comes back
    /// from wherever its links led, or from the line it was opened at.
    pub(crate) fn document_asked_for(
        &mut self,
        file: &Path,
        at_line: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.tools.keep_keyboard = false;
        let open = self.model.read(ctx, |model, _| open_page(model));
        let Some((folder, inside)) = open.filter(|(folder, inside)| folder.join(inside) == file)
        else {
            return;
        };
        self.tools.line_asked = at_line;
        let (Some((shown, page)), Some(address)) = (
            self.tools.page.clone(),
            file_server::address(&folder, &inside),
        ) else {
            return;
        };
        if !at_line && shown == file && page.read(ctx, |page, _| page.session().url != address) {
            ctx.update_view(&page, |page, ctx| page.navigate(address, ctx));
        }
    }

    fn shows_page(&self) -> bool {
        !self.tools.page_source && !self.tools.line_asked
    }

    /// The page drawn instead of the open file's source.
    pub(super) fn page(&self, model: &ProjectSidebarModel) -> Option<&ViewHandle<BrowserView>> {
        let (folder, file) = open_page(model).filter(|_| self.shows_page())?;
        let (shown, page) = self.tools.page.as_ref()?;
        (*shown == folder.join(file)).then_some(page)
    }

    pub(crate) fn page_shown(&self, app: &AppContext) -> bool {
        self.model.read(app, |model, _| self.page(model).is_some())
    }

    pub(crate) fn explorer_hidden(&self) -> bool {
        self.tools.explorer_hidden
    }

    pub(crate) fn set_explorer_hidden(&mut self, hidden: bool, ctx: &mut ViewContext<Self>) {
        self.tools.explorer_hidden = hidden;
        ctx.notify();
    }

    /// Follow the open file: start, keep or drop the page's web view.
    pub(super) fn sync_page(&mut self, ctx: &mut ViewContext<Self>) {
        let (loading, open, draft) = self.model.read(ctx, |model, _| {
            let unsaved = model.buffer.as_ref().filter(|buffer| buffer.is_dirty());
            let open = open_page(model);
            let draft = open
                .as_ref()
                .and(unsaved)
                .map(|buffer| buffer.text().to_string());
            (model.preview.is_none(), open, draft)
        });
        // The same file read again keeps its page.
        if loading {
            return;
        }
        let Some((folder, file)) = open.filter(|_| self.shows_page()) else {
            self.tools.page = None;
            return;
        };
        let whole = folder.join(&file);
        if self
            .tools
            .page
            .as_ref()
            .is_some_and(|(shown, _)| *shown == whole)
        {
            return;
        }
        let Some(address) = file_server::address(&folder, &file) else {
            self.tools.page = None;
            return;
        };
        file_server::set_draft(&whole, draft);
        let owner = crate::workspace::browser_tabs::browser_owner(PAGES, Some(&folder));
        let session = BrowserPaneSession::new(owner, address);
        let (theme, font) = (self.theme, self.ui_font);
        let page = ctx.add_typed_action_view(|ctx| {
            let mut page = BrowserView::new(session, Some(folder), theme, font, ctx);
            page.show_page_only();
            page
        });
        ctx.subscribe_to_view(&page, |_, _, event, ctx| match event {
            BrowserEvent::OpenInNewTab(url) => {
                let link = DocumentAction::FollowLink(url.as_str().to_string());
                ctx.dispatch_typed_action_deferred(WorkspaceAction::Document(link));
            }
            // The shortcuts are the editor's while the person is in the page.
            BrowserEvent::Focused => {
                ctx.dispatch_typed_action_deferred(WorkspaceAction::FocusSplitPane {
                    tab_id: crate::workspace::EDITOR_PANE_ID,
                });
            }
            _ => {}
        });
        self.tools.page = Some((whole, page));
        ctx.notify();
    }

    pub(super) fn set_page_theme(&self, theme: Theme, ctx: &mut ViewContext<Self>) {
        if let Some((_, page)) = &self.tools.page {
            ctx.update_view(page, |page, ctx| page.set_theme(theme, ctx));
        }
    }

    /// Files of the project changed: a page made of them is drawn again.
    pub(crate) fn files_changed(&mut self, changed: &[PathBuf], ctx: &mut ViewContext<Self>) {
        let Some((file, page)) = self.tools.page.clone() else {
            return;
        };
        if !changed
            .iter()
            .any(|path| file_server::is_part_of_a_page(path))
        {
            return;
        }
        let saved = self.model.read(ctx, |model, _| {
            model
                .buffer
                .as_ref()
                .is_none_or(|buffer| !buffer.is_dirty())
        });
        if saved {
            file_server::set_draft(&file, None);
        }
        ctx.update_view(&page, |page, ctx| page.reload_page(ctx));
    }

    pub(crate) fn toggle_page(&mut self, ctx: &mut ViewContext<Self>) {
        let shown = self.page_shown(ctx);
        self.tools.page_source = shown;
        self.tools.line_asked = false;
        if !shown && self.buffer_search_open {
            self.close_buffer_search(ctx);
        }
        self.sync_page(ctx);
        match &self.tools.page {
            // The keyboard follows what is on screen.
            Some((_, page)) => {
                let page = page.clone();
                ctx.focus(&page);
            }
            None => {
                let editor = self.document_editor.clone();
                ctx.focus(&editor);
            }
        }
        ctx.notify();
    }

    /// The open page's folder and its address.
    pub(crate) fn page_address(
        &self,
        app: &AppContext,
    ) -> Option<(PathBuf, dragent_workspace_model::BrowserUrl)> {
        let (folder, file) = self.model.read(app, |model, _| open_page(model))?;
        let address = file_server::address(&folder, &file)?;
        Some((folder, address))
    }

    pub(crate) fn copy_contents(&mut self, ctx: &mut ViewContext<Self>) {
        let text = self.model.read(ctx, |model, _| {
            model
                .buffer
                .as_ref()
                .map(|buffer| buffer.text().to_string())
        });
        let Some(text) = text else { return };
        ctx.clipboard().write(ClipboardContent::plain_text(text));
        self.tools.copied = true;
        self.tools.copies += 1;
        let copy = self.tools.copies;
        ctx.spawn(Timer::after(COPIED), move |view, _, ctx| {
            if view.tools.copies == copy {
                view.tools.copied = false;
                ctx.notify();
            }
        });
        ctx.notify();
    }

    /// The bar's buttons for these, left of close.
    pub(super) fn with_document_tools(
        &self,
        mut bar: Flex,
        model: &ProjectSidebarModel,
        theme: &Theme,
    ) -> Flex {
        if on_review(model) {
            return bar;
        }
        if open_page(model).is_some() {
            let (icon, words) = if self.page(model).is_some() {
                (
                    AppIcon::Code,
                    translate("workspace.document_tools.show-source", "Show source"),
                )
            } else {
                (
                    AppIcon::Eye,
                    translate("workspace.document_tools.show-page", "Show page"),
                )
            };
            bar = bar
                .with_child(self.tool("page", icon, words, DocumentAction::TogglePage, theme))
                .with_child(self.tool(
                    "page_browser",
                    AppIcon::Globe,
                    translate(
                        "workspace.ports_bar.open-in-browser",
                        "Open in browser",
                    ),
                    DocumentAction::OpenPageInBrowser,
                    theme,
                ));
        }
        if model.buffer.is_some() {
            let (icon, words) = if self.tools.copied {
                (
                    AppIcon::Check,
                    translate("chat.copy.done", "Copied"),
                )
            } else {
                (
                    AppIcon::Copy,
                    translate("workspace.document_tools.copy-contents", "Copy contents"),
                )
            };
            bar =
                bar.with_child(self.tool("copy", icon, words, DocumentAction::CopyContents, theme));
        }
        bar
    }

    /// Shows or hides the file list. It sits at the end of the row of file
    /// tabs, after the terminal's button. `None` where there is no list to
    /// put away.
    pub(crate) fn explorer_button(&self, app: &AppContext, theme: &Theme) -> Option<Box<dyn Element>> {
        if !self.explorer_can_hide() || self.model.read(app, |model, _| on_review(model)) {
            return None;
        }
        let words = if self.tools.explorer_hidden {
            translate(
                "workspace.document_tools.show-explorer",
                "Show file explorer",
            )
        } else {
            translate(
                "workspace.document_tools.hide-explorer",
                "Hide file explorer",
            )
        };
        let icon = AppIcon::Asset("icons/folder-tree.svg");
        Some(self.tool("explorer", icon, words, DocumentAction::ToggleExplorer, theme))
    }

    /// Only the list of files goes away, not search results or changes.
    pub(crate) fn explorer_can_hide(&self) -> bool {
        self.sidebar_tab == super::SidebarTab::Files
    }

    fn tool(
        &self,
        key: &str,
        icon: AppIcon,
        words: String,
        action: DocumentAction,
        theme: &Theme,
    ) -> Box<dyn Element> {
        let mouse = self
            .document_action_mouse_states
            .borrow_mut()
            .entry(format!("tool_{key}"))
            .or_insert_with(MouseStateHandle::default)
            .clone();
        // On: the explorer showing, as a pressed button.
        let on = action == DocumentAction::ToggleExplorer && !self.tools.explorer_hidden;
        let (workspace, font, theme) = (self.workspace_view_id, self.ui_font, *theme);
        Hoverable::new(mouse, move |state| {
            let color = if on || state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            let button = Container::new(render_icon(icon, color, 16.0))
                .with_uniform_padding(5.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                .with_background_color(if state.is_hovered() {
                    with_alpha(color, 0.12)
                } else {
                    ColorU::new(0, 0, 0, 0)
                })
                .finish();
            buffer_search_tooltip(button, state.is_hovered(), &words, &theme, font)
        })
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(workspace, WorkspaceAction::Document(action.clone()));
        })
        .with_cursor(Cursor::PointingHand)
        .finish()
    }
}

#[cfg(test)]
#[path = "document_tools_tests.rs"]
mod tests;
