//! The terminals below the editor, for `dragent panes`: agents see and use
//! them as they do the other panes. Their ids start at [`DOCK_IDS`], since
//! the window counts them apart.

use std::path::PathBuf;

use dragent_host::open_now::DOCK_IDS;
use dragent_host::outcome::{Failure, Status};
use serde_json::{json, Value};
use warpui::{ReadView, TypedActionView, UpdateView, ViewContext};

use super::pane::WorkspacePane;
use super::view::{DocumentTerminalTab, WorkspaceView};
use super::WorkspaceAction;

/// A new terminal below the editor.
#[derive(Default)]
pub(super) struct NewDock {
    pub command: Option<String>,
    pub label: Option<String>,
    /// Shown beside this one.
    pub beside: Option<usize>,
    pub take_focus: bool,
}

impl WorkspaceView {
    pub(super) fn dock_terminal(&self, id: usize) -> Option<&DocumentTerminalTab> {
        let id = id.checked_sub(DOCK_IDS)?;
        self.document_terminals.iter().find(|tab| tab.id == id)
    }

    /// The workspace tab a terminal below the editor belongs to.
    pub(super) fn surface_of_dock(&self, id: usize) -> Option<usize> {
        let root = self.dock_terminal(id)?.owner_root.as_path();
        if self.document_owner_root.as_deref() == Some(root) {
            return Some(self.active_workspace_tab_id);
        }
        let parked = self.parked_workspace_tabs.iter().find(|tab| tab.ui.root.as_deref() == Some(root));
        parked.map(|tab| tab.id).or_else(|| {
            self.surfaces()
                .find(|(_, panes)| panes.iter().any(|tab| tab.project_root.as_deref() == Some(root)))
                .map(|(surface, _)| surface)
        })
        .or(Some(self.active_workspace_tab_id))
    }

    /// On screen now, by the id the window counts it with.
    pub(super) fn dock_terminal_shown(&self, id: usize) -> bool {
        self.document_center_open
            && self.document_terminal_visible
            && [self.document_terminal_active_id, self.document_terminal_split_id].contains(&Some(id))
            && self.document_terminals.iter().any(|tab| tab.id == id && self.document_owner_root.as_ref() == Some(&tab.owner_root))
    }

    pub(super) fn dock_title(&self, tab: &DocumentTerminalTab, ctx: &ViewContext<Self>) -> String {
        tab.label.clone().unwrap_or_else(|| tab.pane.display_title(ctx))
    }

    /// The terminals below the editor of workspace tab `surface`.
    pub(super) fn describe_dock(&self, surface: usize, caller: Option<(usize, usize)>, ctx: &ViewContext<Self>) -> Vec<Value> {
        self.document_terminals
            .iter()
            .filter(|tab| self.surface_of_dock(DOCK_IDS + tab.id) == Some(surface))
            .map(|tab| {
                let id = DOCK_IDS + tab.id;
                json!({
                    "id": id,
                    "kind": "terminal",
                    "place": "dock",
                    "title": self.dock_title(tab, ctx),
                    "active": self.document_terminal_active_id == Some(tab.id),
                    "visible": self.dock_terminal_shown(tab.id),
                    "in_split": false,
                    "running": tab.pane.is_running(ctx),
                    "folder": tab.pane.cwd(ctx).display().to_string(),
                    "project": tab.owner_root.display().to_string(),
                    "you": caller.is_some_and(|(_, own)| own == id),
                })
            })
            .collect()
    }

    /// Show the editor of `root` with the terminals below it. The files of
    /// another project are never closed for it.
    fn show_dock_of(&mut self, root: PathBuf, ctx: &mut ViewContext<Self>) -> Result<(), Failure> {
        let same = self.document_owner_root.as_ref() == Some(&root);
        if !same && self.document_center_open && !self.document_open_paths.is_empty() {
            return Err(Failure::new(
                Status::InvalidTarget,
                "editor_in_use",
                "The editor shows files of another project, and its terminals belong to them.",
            )
            .next("Open a pane beside yours instead: `dragent panes open --right COMMAND`."));
        }
        match self.document_requested_path.clone().filter(|_| same && !self.document_center_open) {
            Some(file) => self.open_document_path_at_root(root, file, false, ctx),
            None => {
                if !same {
                    self.document_open_paths.clear();
                    self.document_preview_path = None;
                    self.document_requested_path = None;
                }
                self.show_document_center(ctx);
                self.document_tab_id = Some(self.active_tab_id);
                self.document_index_root = root.clone();
                self.document_owner_root = Some(root);
            }
        }
        self.document_terminal_visible = true;
        self.set_document_terminal_backdrops(true, ctx);
        Ok(())
    }

    /// Open a terminal below the editor of `root`; its id.
    pub(super) fn open_dock_terminal(&mut self, root: PathBuf, new: NewDock, ctx: &mut ViewContext<Self>) -> Result<usize, Failure> {
        let beside = new.beside.and_then(|id| self.dock_terminal(id)).map(|tab| (tab.id, tab.pane.cwd(ctx)));
        let cwd = beside.as_ref().map(|(_, cwd)| cwd.clone()).filter(|cwd| cwd.is_dir()).unwrap_or_else(|| root.clone());
        self.show_dock_of(root, ctx)?;
        let id = self.create_document_terminal(cwd, new.take_focus, ctx);
        let split = beside.map(|(id, _)| id);
        self.document_terminal_active_id = Some(id);
        self.document_terminal_split_id = split;
        if let Some(tab) = self.document_terminals.iter_mut().find(|tab| tab.id == id) {
            (tab.label, tab.by_agent) = (new.label, true);
            if let (Some(command), WorkspacePane::Terminal(terminal)) = (new.command, tab.pane.clone()) {
                ctx.update_view(&terminal, |view, ctx| view.submit_shell_command_preserving_focus(&command, ctx));
            }
        }
        self.document_terminal_tabs_scroll.scroll_to(warpui_core::units::Pixels::new(f32::MAX));
        Ok(DOCK_IDS + id)
    }

    /// Show it and give it the keyboard. Its workspace tab is in front.
    pub(super) fn focus_dock_terminal(&mut self, id: usize, ctx: &mut ViewContext<Self>) -> Result<(), Failure> {
        let Some(tab) = self.dock_terminal(id) else {
            return Ok(());
        };
        let (own, root) = (tab.id, tab.owner_root.clone());
        self.show_dock_of(root, ctx)?;
        self.handle_action(&WorkspaceAction::SelectDockedTerminal { terminal_id: own }, ctx);
        Ok(())
    }

    /// Close it. What the person started in it isn't an agent's to end, and
    /// closing it here would not ask them.
    pub(super) fn close_dock_terminal(&mut self, id: usize, ctx: &mut ViewContext<Self>) -> Result<(), Failure> {
        let Some(tab) = self.dock_terminal(id) else {
            return Ok(());
        };
        if tab.pane.is_running(ctx) && !tab.by_agent {
            return Err(Failure::new(
                Status::NeedsApproval,
                "still_running",
                format!("Something the person started runs in pane {id}."),
            )
            .next("Ask them to close it, or to stop it first."));
        }
        let terminal_id = tab.id;
        self.handle_action(&WorkspaceAction::CloseDockedTerminal { terminal_id }, ctx);
        Ok(())
    }

    /// Where the host keeps the terminal of pane `id`, for reading it.
    pub(super) fn terminal_behind(&self, id: usize, ctx: &ViewContext<Self>) -> Result<Value, Failure> {
        let pane = match self.dock_terminal(id) {
            Some(tab) => Some(&tab.pane),
            None => self.surfaces().find_map(|(_, panes)| panes.iter().find(|tab| tab.id == id)).map(|tab| &tab.pane),
        };
        let not = |code: &str, words: &str| Failure::new(Status::InvalidTarget, code, format!("Pane {id} {words}"));
        let Some(WorkspacePane::Terminal(terminal)) = pane else {
            return Err(not("not_a_terminal", "isn't a terminal.").next(
                "Read a browser with `dragent browser snapshot`, a chat with `dragent agents read ID`.",
            ));
        };
        let owned = self.host_owned_tabs.values().find(|owned| owned.pane.id() == terminal.id());
        let Some((owned, session)) = owned.and_then(|owned| Some((owned, owned.persisted_session_id()?))) else {
            return Err(not("not_ready", "has no shell yet.").next("Try again in a moment."));
        };
        if owned.remote_host.is_some() {
            return Err(not("on_another_machine", "is on another machine; only the person can read it here."));
        }
        let folder = terminal.read(ctx, |view, ctx| view.cwd(ctx));
        Ok(json!({ "workspace": owned.workspace_id, "session": session, "folder": folder }))
    }
}
