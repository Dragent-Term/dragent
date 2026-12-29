//! "Move to…" for a workspace: relocate a worktree checkout to this
//! computer or to a saved machine (and back), carrying its commits and
//! uncommitted changes, then open it there.
//!
//! The dialog lives on [`super::view::WorkspaceView`]; all git, host
//! RPC and disk work runs in `spawn_blocking` / `ctx.spawn` futures
//! (see [`transfer`]), never on the UI thread.

pub(crate) mod transfer;

mod render;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dragent_host::development::{
    DevelopmentRequest as Request, DevelopmentResponse as Response, FileEntry,
};
use warpui::r#async::Timer;
use warpui::{ReadView, SingletonEntity, TypedActionView, UpdateView, ViewContext};
use warpui_core::platform::FilePickerConfiguration;

use super::project_prompt::this_computer_label;
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::settings::machines_store::MachinesStore;

use transfer::{MovePlan, SourceInfo};

/// Where a workspace can be moved to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveDestination {
    Local,
    Machine { id: String, name: String },
}

impl MoveDestination {
    pub fn label(&self) -> String {
        match self {
            MoveDestination::Local => this_computer_label().to_string(),
            MoveDestination::Machine { name, .. } => name.clone(),
        }
    }

    /// Whether this destination is where the workspace already lives.
    pub fn is_current_location(&self, source_root: &Path) -> bool {
        match crate::remote_fs::resolve(source_root) {
            None => matches!(self, MoveDestination::Local),
            Some(remote) => matches!(
                self,
                MoveDestination::Machine { id, .. } if id == &remote.machine_id
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub enum WorkspaceMoveAction {
    /// Open the dialog for a workspace (from its row menu).
    Open {
        workspace_id: usize,
        root: PathBuf,
    },
    PickDestination(MoveDestination),
    Close,
    ChooseFolder,
    LocalFolderChosen(PathBuf),
    RemoteNavigate(String),
    RemoteUseFolder,
    RemoteBrowserCancel,
    ToggleDeleteSource,
    StartMove,
    RetryMove,
    FinishMove,
}

#[derive(Clone)]
pub enum MoveStage {
    PickDestination,
    Locating {
        dest: MoveDestination,
    },
    ChooseFolder {
        dest: MoveDestination,
        browser: Option<RemoteBrowser>,
    },
    Confirm {
        dest: MoveDestination,
        dest_project: PathBuf,
    },
    Moving {
        dest: MoveDestination,
        dest_project: PathBuf,
        progress: String,
    },
    Failed {
        dest: MoveDestination,
        dest_project: PathBuf,
        error: String,
    },
    Done {
        dest: MoveDestination,
        dest_worktree: PathBuf,
    },
}

/// The add-project remote folder picker's leaner cousin: one folder at
/// a time on the destination machine, listed over its host connection.
#[derive(Clone)]
pub struct RemoteBrowser {
    pub path: String,
    pub entries: Vec<FileEntry>,
    pub loading: bool,
    pub error: Option<String>,
    generation: u64,
    pub scroll: warpui::elements::ClippedScrollStateHandle,
}

pub struct WorkspaceMoveDialog {
    pub workspace_id: usize,
    pub source_root: PathBuf,
    pub source_label: String,
    pub source: Option<SourceInfo>,
    pub source_error: Option<String>,
    pub stage: MoveStage,
    /// Offered from the start, acted on only after a successful move.
    pub delete_source: bool,
    /// Why a picked folder was refused, shown above the picker.
    pub choose_error: Option<String>,
    generation: u64,
    pub scroll: warpui::elements::ClippedScrollStateHandle,
}

fn join_remote(parent: &str, name: &str) -> String {
    if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn parent_remote(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((parent, _)) => parent.into(),
    }
}

impl WorkspaceView {
    fn dialog_generation(&mut self) -> u64 {
        let Some(dialog) = self.workspace_move.as_mut() else {
            return 0;
        };
        dialog.generation += 1;
        dialog.generation
    }

    fn dialog_matches(&self, workspace_id: usize, generation: u64) -> bool {
        self.workspace_move.as_ref().is_some_and(|dialog| {
            dialog.workspace_id == workspace_id && dialog.generation == generation
        })
    }

    pub(crate) fn handle_workspace_move_action(
        &mut self,
        action: &WorkspaceMoveAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceMoveAction::Open { workspace_id, root } => {
                self.open_workspace_move(*workspace_id, root.clone(), ctx);
            }
            WorkspaceMoveAction::PickDestination(dest) => self.pick_destination(dest.clone(), ctx),
            WorkspaceMoveAction::Close => self.close_workspace_move(ctx),
            WorkspaceMoveAction::ChooseFolder => self.choose_folder(ctx),
            WorkspaceMoveAction::LocalFolderChosen(path) => {
                let path = path.clone();
                self.validate_chosen_folder(path, ctx);
            }
            WorkspaceMoveAction::RemoteNavigate(path) => {
                let path = path.clone();
                self.remote_navigate(path, ctx);
            }
            WorkspaceMoveAction::RemoteUseFolder => self.remote_use_folder(ctx),
            WorkspaceMoveAction::RemoteBrowserCancel => {
                if let Some(MoveStage::ChooseFolder { browser, .. }) =
                    self.workspace_move.as_mut().map(|d| &mut d.stage)
                {
                    *browser = None;
                }
                if let Some(dialog) = self.workspace_move.as_mut() {
                    dialog.choose_error = None;
                }
                ctx.notify();
            }
            WorkspaceMoveAction::ToggleDeleteSource => {
                if !matches!(
                    self.workspace_move.as_ref().map(|d| &d.stage),
                    Some(MoveStage::Moving { .. }) | None
                ) {
                    if let Some(dialog) = self.workspace_move.as_mut() {
                        dialog.delete_source = !dialog.delete_source;
                    }
                    ctx.notify();
                }
            }
            WorkspaceMoveAction::StartMove => self.start_move(ctx),
            WorkspaceMoveAction::RetryMove => {
                let retry = match self.workspace_move.as_ref().map(|d| &d.stage) {
                    Some(MoveStage::Failed {
                        dest, dest_project, ..
                    }) => Some((dest.clone(), dest_project.clone())),
                    _ => None,
                };
                if let Some((dest, dest_project)) = retry {
                    if let Some(dialog) = self.workspace_move.as_mut() {
                        dialog.stage = MoveStage::Confirm { dest, dest_project };
                    }
                    ctx.notify();
                }
            }
            WorkspaceMoveAction::FinishMove => self.finish_workspace_move(ctx),
        }
    }

    fn open_workspace_move(
        &mut self,
        workspace_id: usize,
        root: PathBuf,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
            panel.sidebar_menu_tab_id = None;
            panel_ctx.notify();
        });
        let source_label = match crate::remote_fs::resolve(&root) {
            Some(remote) => {
                let store = MachinesStore::handle(ctx);
                store
                    .read(ctx, |s, _| s.machine(&remote.machine_id).map(|m| m.name()))
                    .unwrap_or_else(|| remote.machine_id.clone())
            }
            None => this_computer_label().to_string(),
        };
        self.workspace_move = Some(WorkspaceMoveDialog {
            workspace_id,
            source_root: root.clone(),
            source_label,
            source: None,
            source_error: None,
            stage: MoveStage::PickDestination,
            delete_source: true,
            choose_error: None,
            generation: 0,
            scroll: warpui::elements::ClippedScrollStateHandle::new(),
        });
        let generation = self.dialog_generation();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || transfer::inspect_source(&root))
                    .await
                    .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-read-workspace", "Could not read this workspace: {error}", &[("error", &error.to_string())]))?
            },
            move |view, result, ctx| {
                if !view.dialog_matches(workspace_id, generation) {
                    return;
                }
                if let Some(dialog) = view.workspace_move.as_mut() {
                    match result {
                        Ok(info) => {
                            dialog.source = Some(info);
                            dialog.source_error = None;
                        }
                        Err(error) => dialog.source_error = Some(error),
                    }
                }
                ctx.notify();
            },
        );
        ctx.notify();
    }

    fn close_workspace_move(&mut self, ctx: &mut ViewContext<Self>) {
        match self.workspace_move.as_ref().map(|d| &d.stage) {
            // A move in flight finishes (or fails) on its own; the
            // dialog stays until it reports.
            Some(MoveStage::Moving { .. }) | None => {}
            Some(MoveStage::Done { .. }) => self.finish_workspace_move(ctx),
            Some(_) => {
                self.workspace_move = None;
                ctx.notify();
            }
        }
    }

    /// Project checkouts that could host the moved workspace on
    /// `dest`: here, the open projects and workspace roots; on a
    /// machine, its saved projects plus anything of its already open.
    fn candidate_projects(&self, dest: &MoveDestination, ctx: &ViewContext<Self>) -> Vec<PathBuf> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut push = |path: &Path, out: &mut Vec<PathBuf>| {
            if seen.insert(path.to_string_lossy().into_owned()) {
                out.push(path.to_path_buf());
            }
        };
        let mut out: Vec<PathBuf> = Vec::new();
        match dest {
            MoveDestination::Local => {
                for root in &self.open_project_roots {
                    if !crate::remote_fs::is_remote(root) {
                        push(root, &mut out);
                    }
                }
                for workspace in &self.workspaces {
                    if !crate::remote_fs::is_remote(&workspace.root)
                        && !crate::workspace::home::is_home(&workspace.root)
                    {
                        push(&workspace.root, &mut out);
                    }
                }
            }
            MoveDestination::Machine { id, .. } => {
                let store = MachinesStore::handle(ctx);
                let saved: Vec<PathBuf> = store.read(ctx, |s, _| {
                    s.projects_for(id)
                        .into_iter()
                        .map(|project| crate::remote_fs::alias(id, &project.root))
                        .collect()
                });
                for root in &saved {
                    push(root, &mut out);
                }
                let on_machine = |root: &Path| {
                    crate::remote_fs::resolve(root).is_some_and(|remote| &remote.machine_id == id)
                };
                for root in &self.open_project_roots {
                    if on_machine(root) {
                        push(root, &mut out);
                    }
                }
                for workspace in &self.workspaces {
                    if on_machine(&workspace.root) {
                        push(&workspace.root, &mut out);
                    }
                }
            }
        }
        out
    }

    fn pick_destination(&mut self, dest: MoveDestination, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.workspace_move.as_ref() else {
            return;
        };
        if !matches!(dialog.stage, MoveStage::PickDestination) || dialog.source.is_none() {
            return;
        }
        if dest.is_current_location(&dialog.source_root.clone()) {
            return;
        }
        let origin = dialog
            .source
            .as_ref()
            .and_then(|source| source.origin.clone());
        let candidates = self.candidate_projects(&dest, ctx);
        let workspace_id = dialog.workspace_id;
        if let Some(dialog) = self.workspace_move.as_mut() {
            dialog.stage = MoveStage::Locating { dest: dest.clone() };
            dialog.choose_error = None;
        }
        let generation = self.dialog_generation();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    transfer::find_matching_project(&candidates, origin.as_deref())
                })
                .await
                .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-look-for-project", "Could not look for the project: {error}", &[("error", &error.to_string())]))
            },
            move |view, result, ctx| {
                if !view.dialog_matches(workspace_id, generation) {
                    return;
                }
                let next = match result {
                    Ok(Some(project)) => MoveStage::Confirm {
                        dest,
                        dest_project: project,
                    },
                    Ok(None) => MoveStage::ChooseFolder {
                        dest,
                        browser: None,
                    },
                    Err(error) => {
                        if let Some(dialog) = view.workspace_move.as_mut() {
                            dialog.choose_error = Some(error);
                        }
                        MoveStage::ChooseFolder {
                            dest,
                            browser: None,
                        }
                    }
                };
                if let Some(dialog) = view.workspace_move.as_mut() {
                    dialog.stage = next;
                }
                ctx.notify();
            },
        );
        ctx.notify();
    }

    fn choose_folder(&mut self, ctx: &mut ViewContext<Self>) {
        let dest = match self.workspace_move.as_ref().map(|d| &d.stage) {
            Some(MoveStage::ChooseFolder { dest, .. }) => dest.clone(),
            _ => return,
        };
        match dest {
            MoveDestination::Local => {
                ctx.open_file_picker(
                    move |result, ctx| {
                        if let Ok(paths) = result {
                            if let Some(path) = paths.into_iter().next() {
                                ctx.dispatch_typed_action_deferred(WorkspaceAction::WorkspaceMove(
                                    WorkspaceMoveAction::LocalFolderChosen(PathBuf::from(path)),
                                ));
                            }
                        }
                    },
                    FilePickerConfiguration::new().folders_only(),
                );
            }
            MoveDestination::Machine { id, .. } => {
                let start = crate::remote_fs::home(&id).unwrap_or_else(|| "/".into());
                if let Some(dialog) = self.workspace_move.as_mut() {
                    dialog.choose_error = None;
                    if let MoveStage::ChooseFolder { browser, .. } = &mut dialog.stage {
                        *browser = Some(RemoteBrowser {
                            path: start.clone(),
                            entries: Vec::new(),
                            loading: true,
                            error: None,
                            generation: 0,
                            scroll: warpui::elements::ClippedScrollStateHandle::new(),
                        });
                    }
                }
                self.load_remote_browser(start, ctx);
                ctx.notify();
            }
        }
    }

    fn load_remote_browser(&mut self, path: String, ctx: &mut ViewContext<Self>) {
        let machine_id = match self.workspace_move.as_ref().map(|d| &d.stage) {
            Some(MoveStage::ChooseFolder {
                dest: MoveDestination::Machine { id, .. },
                ..
            }) => id.clone(),
            _ => return,
        };
        let generation = {
            let Some(dialog) = self.workspace_move.as_mut() else {
                return;
            };
            let MoveStage::ChooseFolder {
                browser: Some(browser),
                ..
            } = &mut dialog.stage
            else {
                return;
            };
            browser.generation += 1;
            browser.loading = true;
            browser.error = None;
            dialog.choose_error = None;
            browser.generation
        };
        let (workspace_id, dialog_generation) = self
            .workspace_move
            .as_ref()
            .map(|dialog| (dialog.workspace_id, dialog.generation))
            .unwrap_or((0, 0));
        let client = match crate::remote_fs::client(&machine_id) {
            Ok(client) => client,
            Err(error) => {
                if let Some(MoveStage::ChooseFolder {
                    browser: Some(browser),
                    ..
                }) = self.workspace_move.as_mut().map(|d| &mut d.stage)
                {
                    browser.loading = false;
                    browser.error = Some(error);
                }
                ctx.notify();
                return;
            }
        };
        ctx.spawn(
            async move {
                let Response::Project { root, .. } =
                    client.development(Request::OpenProject { path })?
                else {
                    return Err(crate::i18n::translate("workspace.workspace_move.could-not-open-folder", "Could not open this folder on the machine."));
                };
                let Response::Entries(entries) = client.development(Request::List {
                    root: root.clone(),
                    path: String::new(),
                })?
                else {
                    return Err(crate::i18n::translate("workspace.workspace_move.could-not-list-folder", "Could not list this folder on the machine.").into());
                };
                Ok::<_, String>((root, entries))
            },
            move |view, result, ctx| {
                if !view.dialog_matches(workspace_id, dialog_generation) {
                    return;
                }
                if let Some(MoveStage::ChooseFolder {
                    browser: Some(browser),
                    ..
                }) = view.workspace_move.as_mut().map(|d| &mut d.stage)
                {
                    if browser.generation != generation {
                        return;
                    }
                    browser.loading = false;
                    match result {
                        Ok((root, entries)) => {
                            browser.path = root;
                            browser.entries = entries;
                            browser.error = None;
                        }
                        Err(error) => browser.error = Some(error),
                    }
                }
                ctx.notify();
            },
        );
    }

    fn remote_navigate(&mut self, path: String, ctx: &mut ViewContext<Self>) {
        self.load_remote_browser(path, ctx);
        ctx.notify();
    }

    fn remote_use_folder(&mut self, ctx: &mut ViewContext<Self>) {
        let chosen = match self.workspace_move.as_ref().map(|d| &d.stage) {
            Some(MoveStage::ChooseFolder {
                dest: MoveDestination::Machine { id, .. },
                browser: Some(browser),
            }) => {
                if browser.loading {
                    return;
                }
                crate::remote_fs::alias(id, &browser.path)
            }
            _ => return,
        };
        self.validate_chosen_folder(chosen, ctx);
    }

    fn validate_chosen_folder(&mut self, chosen: PathBuf, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.workspace_move.as_ref() else {
            return;
        };
        let workspace_id = dialog.workspace_id;
        let origin = dialog
            .source
            .as_ref()
            .and_then(|source| source.origin.clone());
        let dest = match &dialog.stage {
            MoveStage::ChooseFolder { dest, .. } => dest.clone(),
            _ => return,
        };
        let generation = self.dialog_generation();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    transfer::validate_destination_folder(&chosen, origin.as_deref())
                })
                .await
                .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-check-folder", "Could not check that folder: {error}", &[("error", &error.to_string())]))?
            },
            move |view, result, ctx| {
                if !view.dialog_matches(workspace_id, generation) {
                    return;
                }
                match result {
                    Ok(project) => {
                        if let Some(dialog) = view.workspace_move.as_mut() {
                            dialog.stage = MoveStage::Confirm {
                                dest,
                                dest_project: project,
                            };
                            dialog.choose_error = None;
                        }
                    }
                    Err(error) => {
                        if let Some(dialog) = view.workspace_move.as_mut() {
                            dialog.choose_error = Some(error);
                        }
                    }
                }
                ctx.notify();
            },
        );
        ctx.notify();
    }

    fn start_move(&mut self, ctx: &mut ViewContext<Self>) {
        let (dest, dest_project) = match self.workspace_move.as_ref().map(|d| &d.stage) {
            Some(MoveStage::Confirm { dest, dest_project }) => (dest.clone(), dest_project.clone()),
            _ => return,
        };
        let (workspace_id, source_root, source_label) = {
            let dialog = self.workspace_move.as_ref().expect("dialog checked above");
            (
                dialog.workspace_id,
                dialog.source_root.clone(),
                dialog.source_label.clone(),
            )
        };
        let plan = MovePlan {
            source_root,
            dest_project_root: dest_project.clone(),
            source_label,
            dest_label: dest.label(),
        };
        let progress: Arc<Mutex<String>> = Arc::new(Mutex::new(crate::i18n::translate("workspace.workspace_move.preparing", "Preparing…")));
        if let Some(dialog) = self.workspace_move.as_mut() {
            dialog.stage = MoveStage::Moving {
                dest,
                dest_project,
                progress: crate::i18n::translate("workspace.workspace_move.preparing", "Preparing…"),
            };
        }
        let generation = self.dialog_generation();
        self.arm_move_progress_poll(progress.clone(), generation, workspace_id, ctx);
        ctx.spawn(
            async move {
                let shared = progress.clone();
                tokio::task::spawn_blocking(move || {
                    let callback = move |step: &str| {
                        if let Ok(mut current) = shared.lock() {
                            *current = step.to_string();
                        }
                    };
                    transfer::execute_move(&plan, &callback)
                })
                .await
                .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-run-move", "Could not run the move: {error}", &[("error", &error.to_string())]))?
            },
            move |view, result, ctx| {
                if !view.dialog_matches(workspace_id, generation) {
                    return;
                }
                let outcome = match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        if let Some(dialog) = view.workspace_move.as_mut() {
                            let stage =
                                std::mem::replace(&mut dialog.stage, MoveStage::PickDestination);
                            if let MoveStage::Moving {
                                dest, dest_project, ..
                            } = stage
                            {
                                dialog.stage = MoveStage::Failed {
                                    dest,
                                    dest_project,
                                    error,
                                };
                            }
                        }
                        ctx.notify();
                        return;
                    }
                };
                let dest_worktree = outcome.dest_worktree.clone();
                let dialog_dest = dest_worktree_display_dest(&outcome, view);
                if let Some(dialog) = view.workspace_move.as_mut() {
                    dialog.stage = MoveStage::Done {
                        dest: dialog_dest,
                        dest_worktree: dest_worktree.clone(),
                    };
                }
                // Open the new workspace; the dialog stays up over it so
                // the source can still be kept or deleted from here.
                view.open_moved_workspace(workspace_id, &outcome, ctx);
                ctx.notify();
            },
        );
        ctx.notify();
    }

    fn arm_move_progress_poll(
        &mut self,
        progress: Arc<Mutex<String>>,
        generation: u64,
        workspace_id: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.spawn(
            Timer::after(Duration::from_millis(150)),
            move |view, _, ctx| {
                let mut still_moving = false;
                if view.dialog_matches(workspace_id, generation) {
                    if let Some(MoveStage::Moving {
                        progress: label, ..
                    }) = view.workspace_move.as_mut().map(|dialog| &mut dialog.stage)
                    {
                        if let Ok(current) = progress.lock() {
                            *label = current.clone();
                        }
                        still_moving = true;
                    }
                }
                if still_moving {
                    ctx.notify();
                    view.arm_move_progress_poll(progress, generation, workspace_id, ctx);
                }
            },
        );
    }

    /// Open the moved worktree as its own workspace (the import flow:
    /// a fresh tab parked as a new surface, then brought to the
    /// front), keeping the source workspace's title.
    fn open_moved_workspace(
        &mut self,
        source_workspace_id: usize,
        outcome: &transfer::MoveOutcome,
        ctx: &mut ViewContext<Self>,
    ) {
        let root = outcome.dest_worktree.clone();
        if !self.open_project_roots.contains(&outcome.dest_project_root) {
            self.open_project_roots
                .push(outcome.dest_project_root.clone());
        }
        if let Some(id) = self.workspace_for(&root) {
            self.handle_action(
                &WorkspaceAction::SelectProjectWorkspace { workspace_id: id },
                ctx,
            );
            return;
        }
        crate::remote_fs::ensure_stand_in(&root);
        // Choosing (or matching) the destination project is the trust
        // decision for the checkout created inside it, as it is for a
        // remote project opened from the registry.
        self.workspace_trust.trust(&outcome.dest_project_root);
        let title = self
            .workspaces
            .iter()
            .find(|workspace| workspace.id == source_workspace_id)
            .map(|workspace| workspace.title.clone())
            .unwrap_or_else(|| outcome.branch.clone());
        let tab = self.create_tab_with_cwd_focus(
            ctx,
            Some(outcome.branch.clone()),
            None,
            root.clone(),
            Some(root.clone()),
            false,
        );
        tab.pane.set_workspace_active(false, ctx);
        let surface_id = self.park_new_surface(root, title, tab);
        self.handle_workspace_tab_action(
            &WorkspaceAction::SelectWorkspaceTab {
                workspace_tab_id: surface_id,
            },
            ctx,
        );
        self.sync_left_panel(ctx);
        self.save_session(ctx);
    }

    /// The dialog is finished: delete the source workspace only now
    /// that the move succeeded, and only if its checkbox is still on.
    fn finish_workspace_move(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.workspace_move.take() else {
            return;
        };
        if dialog.delete_source {
            self.delete_source_workspace(dialog.workspace_id, ctx);
        }
        ctx.notify();
    }

    fn delete_source_workspace(&mut self, workspace_id: usize, ctx: &mut ViewContext<Self>) {
        let Some(active_tab_id) = self
            .workspaces
            .iter()
            .find(|workspace| workspace.id == workspace_id)
            .map(|workspace| workspace.active_tab_id)
        else {
            return;
        };
        self.pending_close_project_workspace = Some(workspace_id);
        self.handle_action(
            &WorkspaceAction::CloseWorkspaceTabConfirmed {
                workspace_tab_id: active_tab_id,
            },
            ctx,
        );
    }
}

/// The destination a finished move landed on, recovered from where the
/// move started (the stage was replaced while it ran).
fn dest_worktree_display_dest(
    _outcome: &transfer::MoveOutcome,
    view: &WorkspaceView,
) -> MoveDestination {
    match view.workspace_move.as_ref().map(|d| &d.stage) {
        Some(MoveStage::Moving { dest, .. }) => dest.clone(),
        _ => MoveDestination::Local,
    }
}
