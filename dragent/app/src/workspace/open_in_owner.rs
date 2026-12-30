//! Opening a conversation in the workspace that owns its folder, whichever
//! one is in front.

use std::path::{Path, PathBuf};

use uuid::Uuid;
use warpui::{ReadModel, SingletonEntity, TypedActionView, ViewContext};

use super::home::is_home;
use super::project_naming::{
    default_pane_cwd, same_folder, worktree_main_checkout, worktree_project_name,
};
use super::trust_store::WorkspaceTrustStore;
use super::view::WorkspaceView;
use super::workspace_tab::WorkspaceTab;
use super::{ProjectFolderIntent, WorkspaceAction};
use crate::chat::tab::Address;
use crate::settings::machines_store::MachinesStore;

/// A tab brought to the front that has nothing in it yet: the next thing
/// opened goes there.
pub(crate) struct Place {
    pub surface: usize,
    pub project: Option<PathBuf>,
}

/// A chat that waits for the person to trust its project.
pub(crate) struct AfterTrust {
    root: PathBuf,
    address: Address,
    folder: PathBuf,
    from: Option<Uuid>,
}

/// What a folder no workspace has open turned out to be.
pub(super) struct Looked {
    /// Its real path.
    real: PathBuf,
    /// The folder its workspace is made for.
    root: PathBuf,
    /// Listed under Projects: `root`, or the checkout it is a worktree of.
    /// `None`: a folder no project can be made of.
    project: Option<PathBuf>,
    gone: bool,
    trusted: bool,
}

/// `root` is the person's own home folder, where terminals without a project
/// start. It is no project, and owns nothing inside it.
fn is_personal(root: &Path) -> bool {
    let home = default_pane_cwd();
    same_folder(root, &home) || same_folder(root, &super::canonical_memo::canonical_or_same(&home))
}

fn depth(path: &Path) -> usize {
    path.components().count()
}

fn is_gone(folder: &Path) -> bool {
    // Only its own computer can tell, which may not answer.
    !crate::remote_fs::is_remote(folder) && !folder.is_dir()
}

/// Reads the disk. Waits for no other computer.
pub(super) fn look(folder: &Path, known: &[PathBuf], trust: &WorkspaceTrustStore) -> Looked {
    let remote = crate::remote_fs::is_remote(folder);
    let real = match remote {
        true => folder.to_path_buf(),
        false => folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf()),
    };
    if is_gone(&real) || is_personal(&real) {
        return Looked { gone: is_gone(&real), root: real.clone(), real, project: None, trusted: true };
    }
    let git = (!remote).then(|| super::project_sidebar::find_git_root(&real)).flatten();
    let root = known
        .iter()
        .filter(|root| real.starts_with(root) && !is_personal(root))
        .cloned()
        .chain(git)
        .max_by_key(|root| depth(root))
        .unwrap_or_else(|| real.clone());
    Looked {
        real,
        project: Some(worktree_main_checkout(&root).unwrap_or_else(|| root.clone())),
        gone: false,
        trusted: trust.is_trusted(&root),
        root,
    }
}

impl WorkspaceView {
    /// Go to the chat when it is open in any window; else open it in the
    /// workspace that owns `folder`, made when there is none.
    pub(crate) fn open_chat_in_its_place(
        &mut self,
        address: Address,
        folder: PathBuf,
        ctx: &mut ViewContext<Self>,
    ) {
        self.open_chat_there(address, folder, None, ctx);
    }

    /// The same; `from` is the pane of a chat that hasn't started and goes on
    /// there.
    pub(super) fn open_chat_there(
        &mut self,
        address: Address,
        folder: PathBuf,
        from: Option<Uuid>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.new_tab_picker_open = false;
        self.chat_tabs.asked_last = address.chat;
        if address.chat.is_some_and(|chat| self.go_to_chat(chat, ctx)) {
            return;
        }
        let home = is_home(&folder);
        if (home && self.show_home(ctx)) || (!home && self.show_owner(&folder, ctx)) {
            return self.open_chat_in_front(address, folder, from, ctx);
        }
        let known = self.known_projects(&folder, ctx);
        let trust = self.workspace_trust.clone();
        ctx.spawn(
            async move {
                let looked = look(&folder, &known, &trust);
                (folder, looked)
            },
            move |view, (folder, looked), ctx| {
                view.chat_looked_at(address, folder, looked, from, ctx)
            },
        );
    }

    /// What was found out about the folder of a chat that was asked for.
    pub(super) fn chat_looked_at(
        &mut self,
        address: Address,
        folder: PathBuf,
        looked: Looked,
        from: Option<Uuid>,
        ctx: &mut ViewContext<Self>,
    ) {
        let chat = address.chat;
        self.open_chat_looked_at(address, folder, looked, from, ctx);
        // Folders are looked at side by side: when another chat was asked for
        // since and is open already, that one stays in front.
        let last = self.chat_tabs.asked_last.filter(|last| Some(*last) != chat);
        if let Some(last) = last {
            self.go_to_chat(last, ctx);
        }
    }

    fn open_chat_looked_at(
        &mut self,
        address: Address,
        folder: PathBuf,
        looked: Looked,
        from: Option<Uuid>,
        ctx: &mut ViewContext<Self>,
    ) {
        // Clicked twice: the first click opened it.
        if address.chat.is_some_and(|chat| self.go_to_chat(chat, ctx)) {
            return;
        }
        if from.is_some_and(|from| !self.can_move_chat(from, ctx)) {
            return;
        }
        if !self.show_owner(&looked.real, ctx) {
            if self.ask_for_trust(&looked, None, ctx) {
                self.chat_tabs.after_trust =
                    Some(AfterTrust { root: looked.root, address, folder, from });
                return;
            }
            if !self.make_place_for(looked, ctx) {
                return;
            }
        }
        self.open_chat_in_front(address, folder, from, ctx);
    }

    /// Bring the workspace that owns `folder` to the front, made when there is
    /// none, then do `then`: what it opens goes there. It is told `false` when
    /// the folder is gone, and never runs when the person is asked first
    /// whether they trust the project.
    pub(crate) fn with_folder_in_front(
        &mut self,
        folder: &Path,
        ctx: &mut ViewContext<Self>,
        then: impl FnOnce(&mut Self, bool, &mut ViewContext<Self>) + 'static,
    ) {
        if is_home(folder) {
            let shown = self.show_home(ctx);
            return then(self, shown, ctx);
        }
        if self.show_owner(folder, ctx) {
            return then(self, true, ctx);
        }
        let known = self.known_projects(folder, ctx);
        let trust = self.workspace_trust.clone();
        let folder = folder.to_path_buf();
        ctx.spawn(
            async move { look(&folder, &known, &trust) },
            move |view, looked, ctx| {
                let there = !looked.gone
                    && (view.show_owner(&looked.real, ctx) || {
                        let open = Some(ProjectFolderIntent::OpenFolder);
                        if view.ask_for_trust(&looked, open, ctx) {
                            return;
                        }
                        view.make_place_for(looked, ctx)
                    });
                then(view, there, ctx);
            },
        );
    }

    /// The person trusts `root` now: open the chat that waited for it.
    pub(super) fn open_chat_now_trusted(&mut self, root: &Path, ctx: &mut ViewContext<Self>) -> bool {
        let waited = self.chat_tabs.after_trust.take().filter(|waited| waited.root == root);
        let Some(AfterTrust { address, folder, from, .. }) = waited else {
            return false;
        };
        self.open_chat_there(address, folder, from, ctx);
        ctx.notify();
        true
    }

    /// The tab in front is empty and waits for what is opened next.
    pub(super) fn waiting_place(&self) -> Option<&Place> {
        let here = |place: &&Place| place.surface == self.active_workspace_tab_id;
        self.chat_tabs.place.as_ref().filter(here).filter(|_| self.tabs.is_empty())
    }

    /// Bring the open workspace that owns `folder` to the front, if any does.
    pub(super) fn show_owner(&mut self, folder: &Path, ctx: &mut ViewContext<Self>) -> bool {
        let Some((id, root)) = self.owner_of(folder) else {
            return false;
        };
        self.handle_action(&WorkspaceAction::SelectProjectWorkspace { workspace_id: id }, ctx);
        if self.active_workspace_root().as_ref() != Some(&root) {
            return false;
        }
        let heading = self.project_root_of(&root);
        if self.workspace_trust.is_hidden(&heading) {
            self.workspace_trust.show(&heading);
        }
        if self.tabs.is_empty() {
            let project = self.project_of(id);
            self.wait_for_first_tab(project);
        }
        true
    }

    /// Of the open workspaces, the deepest whose folder is or holds `folder`.
    fn owner_of(&self, folder: &Path) -> Option<(usize, PathBuf)> {
        let owned = |workspace: &dragent_persistence::SerializedWorkspace| {
            let root = &workspace.root;
            if same_folder(root, folder) || (is_home(root) && is_home(folder)) {
                return Some(usize::MAX);
            }
            self.project_of(workspace.id)?;
            if folder.starts_with(root) {
                return Some(depth(root));
            }
            // A project's other repositories can be anywhere.
            crate::settings::RepoSettingsStore::get(root)?
                .members
                .iter()
                .map(|member| Path::new(&member.source_path))
                .filter(|member| folder.starts_with(member))
                .map(depth)
                .max()
        };
        self.workspaces
            .iter()
            .filter_map(|workspace| Some((owned(workspace)?, workspace)))
            .max_by_key(|(depth, _)| *depth)
            .map(|(_, workspace)| (workspace.id, workspace.root.clone()))
    }

    /// The project root of what is open in workspace `id`. Home and
    /// terminals without a project have none.
    fn project_of(&self, id: usize) -> Option<PathBuf> {
        let workspace = self.workspaces.iter().find(|workspace| workspace.id == id)?;
        if is_home(&workspace.root) || is_personal(&workspace.root) {
            return None;
        }
        let mut panes = workspace
            .tab_ids
            .iter()
            .flat_map(|surface| self.panes_of(*surface))
            .peekable();
        let project = panes.peek().is_none() || panes.any(|pane| pane.project_root.is_some());
        project.then(|| workspace.root.clone())
    }

    fn open_chat_in_front(
        &mut self,
        address: Address,
        folder: PathBuf,
        from: Option<Uuid>,
        ctx: &mut ViewContext<Self>,
    ) {
        let front = self
            .workspaces
            .iter()
            .find(|workspace| workspace.tab_ids.contains(&self.active_workspace_tab_id))
            .map(|workspace| workspace.id);
        let project = match self.waiting_place() {
            Some(place) => place.project.clone(),
            None => front.and_then(|id| self.project_of(id)),
        };
        let Some(chat) = self.open_or_move(address, folder.clone(), project, from, ctx) else {
            return;
        };
        ctx.spawn(
            async move { is_gone(&folder).then_some(folder) },
            move |_, gone, ctx| {
                let Some(folder) = gone else { return };
                let words = crate::i18n::translate_fmt(
                    "workspace.open_in_owner.folder-gone",
                    "{path} no longer exists. You can read this chat, but its agent can't work until the folder is back.",
                    &[("path", &folder.display().to_string())],
                );
                chat.update(ctx, |chat, ctx| chat.say(words, ctx));
            },
        );
    }

    /// Projects of `folder`'s computer the person has opened or added.
    fn known_projects(&self, folder: &Path, ctx: &mut ViewContext<Self>) -> Vec<PathBuf> {
        let mut known = self.open_project_roots.clone();
        known.extend(self.project_start_recent_projects.iter().cloned());
        if let Some(there) = crate::remote_fs::resolve(folder) {
            let store = MachinesStore::handle(ctx);
            known.extend(store.read(ctx, |store, _| {
                let projects = store.projects_for(&there.machine_id).into_iter();
                projects
                    .map(|project| crate::remote_fs::alias(&there.machine_id, &project.root))
                    .collect::<Vec<_>>()
            }));
        }
        known
    }

    /// `true` when the person is asked first, as when they open the project.
    fn ask_for_trust(
        &mut self,
        looked: &Looked,
        then: Option<ProjectFolderIntent>,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        if looked.trusted || !super::action_projects::workspace_trust_enforced() {
            return false;
        }
        self.chat_tabs.after_trust = None;
        self.pending_workspace_trust_document = None;
        self.pending_project_folder_intent = then;
        self.pending_workspace_trust = Some(looked.root.clone());
        ctx.notify();
        true
    }

    fn make_place_for(&mut self, looked: Looked, ctx: &mut ViewContext<Self>) -> bool {
        if let Some(there) = crate::remote_fs::resolve(&looked.root) {
            self.ensure_machine(&there.machine_id, ctx);
        }
        let title = match is_personal(&looked.root) {
            true => crate::i18n::translate("workspace.action_workspace_tabs.workspace", "Workspace"),
            false => worktree_project_name(&looked.root),
        };
        self.make_place(looked.root, looked.project, title, ctx)
    }

    /// A new workspace on `root`, in front and still empty. `project` is what
    /// Projects lists it under.
    pub(super) fn make_place(
        &mut self,
        root: PathBuf,
        project: Option<PathBuf>,
        title: String,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        self.leave_full_window_screen(ctx);
        let front = self.active_workspace_tab_id;
        if self.begin_fresh_surface(ctx).is_none() {
            return false;
        }
        self.assign_surface_to_workspace(root, title);
        // The new tab was the other workspace's for a moment: coming back to
        // that one shows the tab it was left at.
        for workspace in &mut self.workspaces {
            if workspace.tab_ids.contains(&front) {
                workspace.active_tab_id = front;
            }
        }
        // Not the files and sidebar tabs of the workspace that was in front.
        self.apply_surface_ui(&WorkspaceTab::fresh(self.active_workspace_tab_id, String::new()).ui);
        let root = project.is_some().then(|| self.active_workspace_root()).flatten();
        if let Some(project) = project {
            self.selected_project_root = Some(project.clone());
            if !self.open_project_roots.contains(&project) {
                self.open_project_roots.push(project.clone());
            }
            self.workspace_trust.touch_recent(&project);
            self.project_start_recent_projects = self.workspace_trust.recent_roots();
        }
        self.wait_for_first_tab(root);
        true
    }

    /// Until something is opened the start screen shows.
    fn wait_for_first_tab(&mut self, project: Option<PathBuf>) {
        self.chat_tabs.place = Some(Place { surface: self.active_workspace_tab_id, project });
        self.project_start_visible = true;
    }

    fn leave_full_window_screen(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.full_window_screen() {
            return;
        }
        self.close_settings(ctx);
        #[cfg(not(target_family = "wasm"))]
        {
            self.close_automations(ctx);
            self.close_teams(ctx);
            self.close_tasks(ctx);
            self.close_pull_requests(ctx);
        }
    }
}
