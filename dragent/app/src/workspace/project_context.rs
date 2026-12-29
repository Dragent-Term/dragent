//! Project sidebar context menu and project-level workspace actions.

use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;

use std::time::Duration;
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, Hoverable, MainAxisAlignment, MainAxisSize, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::r#async::Timer;
use warpui::{TypedActionView, UpdateView, ViewContext};
use warpui_core::elements::MouseStateHandle;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use std::cell::RefCell;
use std::collections::HashMap;

use crate::process_ext::NoWindow;

use super::left_panel::sidebar_mouse;
use super::pane_layout::PaneLayout;
use super::panel_nav::{menu_item, menu_separator};
use super::project_naming::{
    belongs_to_project, default_pane_cwd, linked_worktree_branch, parse_worktree_list, same_folder,
    worktree_main_checkout,
};
use super::view::{PaneTab, WorkspaceView};
use super::WorkspaceAction;
use warpui_core::clipboard::ClipboardContent;

use crate::icons::AppIcon;
use crate::theme::Theme;

mod actions;
mod dialogs;
mod menu;

pub(crate) use menu::render_project_context_menu;

/// A dev server started from the project menu, keyed by project root.
/// `profile` is set for a recorded launch profile (stopped through the
/// workspace-setup registry); otherwise `tab_id` is the visible terminal
/// running a typed command.
pub(crate) struct DevRun {
    pub(crate) profile: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) tab_id: Option<usize>,
}

/// The file-manager menu label for this OS.
pub(crate) fn finder_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.open-in-finder", "Open in Finder")) 
    }
    #[cfg(target_os = "windows")]
    {
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.open-in-file-explorer", "Open in File Explorer")) 
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.open-in-files", "Open in Files")) 
    }
}

/// The dev command a project advertises in its `package.json` (`dev`, then
/// `start`), spelled with the package manager its lockfile implies.
fn discovered_dev_command(root: &Path) -> Option<String> {
    let manifest = std::fs::read_to_string(root.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&manifest).ok()?;
    let scripts = value.get("scripts")?.as_object()?;
    let script = ["dev", "start"]
        .into_iter()
        .find(|name| scripts.contains_key(*name))?;
    let manager = if root.join("pnpm-lock.yaml").exists() {
        "pnpm"
    } else if root.join("yarn.lock").exists() {
        "yarn"
    } else if root.join("bun.lockb").exists() || root.join("bun.lock").exists() {
        "bun"
    } else {
        "npm"
    };
    Some(if manager == "yarn" {
        format!("yarn {script}")
    } else {
        format!("{manager} run {script}")
    })
}

/// The launch profile Start dev runs without asking: `dev` when present,
/// else the only profile defined. Its ready-check address, when it has
/// one, becomes the dev-server URL.
fn preferred_dev_profile(
    config: &dragent_workspace_setup::WorkspaceConfig,
) -> Option<(String, Option<String>)> {
    let name = if config.launch.contains_key("dev") {
        Some("dev".to_string())
    } else if config.launch.len() == 1 {
        config.launch.keys().next().cloned()
    } else {
        None
    }?;
    let profile = config.launch.get(&name)?;
    let url = profile.ready.as_ref().and_then(|ready| {
        ready
            .url
            .clone()
            .or_else(|| ready.port.map(|port| format!("http://127.0.0.1:{port}")))
    });
    Some((name, url))
}

fn importable_worktrees(
    output: &str,
    project: &Path,
    known: &HashSet<PathBuf>,
) -> Vec<(PathBuf, String)> {
    let project = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let known = known
        .iter()
        .map(|path| path.canonicalize().unwrap_or_else(|_| path.clone()))
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    parse_worktree_list(output)
        .into_iter()
        .filter(|(path, _)| {
            let Ok(path) = path.canonicalize() else {
                return false;
            };
            path != project && !known.contains(&path) && seen.insert(path)
        })
        .collect()
}

/// A tab an earlier import left in another workspace: scoped to a linked
/// worktree that isn't this workspace, and still named after its branch.
fn is_imported_worktree_tab(tab: &PaneTab, workspace_root: &Path) -> bool {
    let (Some(label), Some(root)) = (&tab.custom_label, &tab.project_root) else {
        return false;
    };
    if root == workspace_root {
        return false;
    }
    linked_worktree_branch(root).as_ref() == Some(label)
        && root.canonicalize().ok().as_deref() != Some(workspace_root)
}

/// Remove such tabs from one surface, which keeps at least one tab and a valid
/// selection. `active_moved` reports that the selected tab was among them.
fn take_imported_tabs(
    panes: &mut Vec<PaneTab>,
    split_tree: &mut Option<PaneLayout>,
    active_tab_id: &mut usize,
    active_pane_id: &mut Option<warpui::EntityId>,
    workspace_root: &Path,
    active_moved: &mut bool,
) -> Vec<PaneTab> {
    let in_split = |id: usize, layout: &Option<PaneLayout>| {
        layout
            .as_ref()
            .is_some_and(|layout| layout.pane_count() > 1 && layout.contains(id))
    };
    let mut imported: Vec<usize> = panes
        .iter()
        .filter(|tab| {
            !in_split(tab.id, split_tree) && is_imported_worktree_tab(tab, workspace_root)
        })
        .map(|tab| tab.id)
        .collect();
    // An empty surface has nothing to keep (and `remove(0)` would panic).
    if !imported.is_empty() && imported.len() == panes.len() {
        imported.remove(0);
    }
    if imported.is_empty() {
        return Vec::new();
    }
    let (moved, kept): (Vec<PaneTab>, Vec<PaneTab>) = std::mem::take(panes)
        .into_iter()
        .partition(|tab| imported.contains(&tab.id));
    *panes = kept;
    if imported.contains(active_tab_id) {
        *active_moved = true;
        if let Some(first) = panes.first() {
            *active_tab_id = first.id;
            *active_pane_id = Some(first.pane.id());
        }
    }
    if split_tree
        .as_ref()
        .is_some_and(|layout| imported.iter().any(|id| layout.contains(*id)))
    {
        *split_tree = None;
    }
    moved
}

fn remove_linked_worktrees(
    project: &Path,
    roots: Vec<PathBuf>,
) -> Result<Vec<PathBuf>, (Vec<PathBuf>, String)> {
    remove_linked_worktrees_with_manifest(project, roots, &|root| {
        super::task_folder::manifest_for(root)
    })
}

/// [`remove_linked_worktrees`] with the task-folder manifest lookup
/// injected (production: the default manifest store). A root with a
/// manifest is a multi-repo task folder and tears down from that
/// manifest — companions and links first, then the root worktree only
/// through the exact-recorded-gitdir gate — never through the generic
/// removal below, which would accept a planted pointer file and
/// delete the folder (and would orphan companion registrations).
fn remove_linked_worktrees_with_manifest(
    project: &Path,
    mut roots: Vec<PathBuf>,
    manifest_for_root: &dyn Fn(&Path) -> Option<super::task_folder::TaskFolderManifest>,
) -> Result<Vec<PathBuf>, (Vec<PathBuf>, String)> {
    roots.sort();
    let canonical_project = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let mut removed = Vec::new();
    for root in roots {
        if root.canonicalize().ok().as_deref() == Some(canonical_project.as_path())
            // Compared as written when the project's folder is gone, or its
            // worktrees could never be removed.
            || !worktree_main_checkout(&root)
                .map(|path| path.canonicalize().unwrap_or(path))
                .is_some_and(|main| same_folder(&main, &canonical_project))
        {
            return Err((
                removed,
                crate::i18n::translate_fmt("workspace.project_context.not-a-linked-worktree", "{path} is not a linked worktree of this project", &[("path", &root.display().to_string())]),
            ));
        }
        if let Some(manifest) = manifest_for_root(&root) {
            super::task_folder::teardown_companions_for(&manifest);
            match super::task_folder::remove_root_worktree_gated(&manifest) {
                Ok(()) => {
                    super::task_folder::finish_task_folder_teardown(&manifest);
                    removed.push(root);
                    continue;
                }
                Err(error) => {
                    return Err((
                        removed,
                        crate::i18n::translate_fmt("workspace.project_context.could-not-remove-path", "Could not remove {path}: {error}", &[("path", &root.display().to_string()), ("error", &error.to_string())]),
                    ));
                }
            }
        }
        if let Err(error) = crate::git_status::worktree::force_remove_worktree(project, &root) {
            return Err((
                removed,
                crate::i18n::translate_fmt("workspace.project_context.could-not-remove-path", "Could not remove {path}: {error}", &[("path", &root.display().to_string()), ("error", &error.to_string())]),
            ));
        }
        removed.push(root);
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_removes_linked_worktree_and_preserves_project_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let worktree = temp.path().join("worktree");
        std::fs::create_dir(&project).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&project)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "start",
        ]);
        git(&[
            "worktree",
            "add",
            "-qb",
            "workspace/test",
            worktree.to_str().unwrap(),
        ]);
        std::fs::write(worktree.join("uncommitted.txt"), "draft").unwrap();

        assert!(remove_linked_worktrees(&project, vec![project.clone()]).is_err());
        assert!(project.is_dir());
        assert_eq!(
            remove_linked_worktrees(&project, vec![worktree.clone()]).unwrap(),
            vec![worktree.clone()]
        );
        assert!(!worktree.exists());
        assert!(project.join(".git").is_dir());
    }

    /// Project archive/delete of a git-rooted task folder: the
    /// recorded root is removed with its companions cleaned, while a
    /// planted folder at a recorded root path (pointer aimed inside
    /// the anchor's worktrees dir, but not the recorded gitdir)
    /// survives — the generic removal this replaced would have
    /// deleted it and orphaned the companions.
    #[test]
    fn project_removal_gates_task_folder_root_on_recorded_gitdir() {
        use crate::settings::project_members::{MemberKind, ProjectMember};
        use crate::workspace::task_folder;

        fn run_git(dir: &Path, args: &[&str]) -> String {
            let output = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?} in {}: {}",
                dir.display(),
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        fn init_repo(dir: &Path, file: &str) {
            std::fs::create_dir_all(dir).unwrap();
            run_git(dir, &["init", "-q", "--initial-branch=main"]);
            run_git(dir, &["config", "user.email", "test@example.com"]);
            run_git(dir, &["config", "user.name", "Test"]);
            std::fs::write(dir.join(file), "content\n").unwrap();
            run_git(dir, &["add", file]);
            run_git(dir, &["commit", "-q", "--no-verify", "-m", "initial"]);
        }
        fn branch_exists(dir: &Path, branch: &str) -> bool {
            Command::new("git")
                .args([
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ])
                .current_dir(dir)
                .status()
                .unwrap()
                .success()
        }
        fn member(path: &Path) -> ProjectMember {
            ProjectMember {
                source_path: path.display().to_string(),
                kind: MemberKind::GitRepo,
                remote: "origin".to_string(),
                base_branch: None,
            }
        }

        let temp = tempfile::tempdir().unwrap();
        let anchor = temp.path().join("anchor");
        init_repo(&anchor, "anchor.txt");
        let web = anchor.join("web");
        init_repo(&web, "web.txt");
        let store = temp.path().join("task-folders.json");
        let members = vec![member(&anchor), member(&web)];
        let materialize = |task_root: &Path| {
            task_folder::materialize_task_folder_at(
                &anchor,
                &members,
                "feature",
                None,
                |_| task_root.to_path_buf(),
                &store,
            )
            .unwrap()
        };
        let lookup = |root: &Path| task_folder::manifest_at(&store, root);

        // Recorded root: removed with companions cleaned (web worktree
        // and both Dragent-created branches gone), originals intact.
        let recorded_root = temp.path().join("tasks/recorded");
        materialize(&recorded_root);
        assert!(
            recorded_root.join("web/.git").is_file(),
            "companion present"
        );
        assert_eq!(
            remove_linked_worktrees_with_manifest(&anchor, vec![recorded_root.clone()], &lookup)
                .unwrap(),
            vec![recorded_root.clone()]
        );
        assert!(!recorded_root.exists(), "recorded root removed");
        assert!(web.join(".git").is_dir(), "web original untouched");
        assert_eq!(run_git(&web, &["branch", "--show-current"]), "main");
        assert!(!branch_exists(&web, "feature"), "companion branch pruned");
        assert!(!branch_exists(&anchor, "feature"), "root branch pruned");
        assert_eq!(run_git(&anchor, &["branch", "--show-current"]), "main");

        // Planted root at a recorded task-folder path: survives.
        let planted_root = temp.path().join("tasks/planted");
        materialize(&planted_root);
        let planted_str = planted_root.to_str().unwrap().to_string();
        run_git(&anchor, &["worktree", "remove", "--force", &planted_str]);
        std::fs::create_dir_all(&planted_root).unwrap();
        std::fs::write(planted_root.join("sentinel.txt"), "not dragent's\n").unwrap();
        std::fs::write(
            planted_root.join(".git"),
            format!(
                "gitdir: {}\n",
                anchor.join(".git/worktrees/planted-id").display()
            ),
        )
        .unwrap();
        let result =
            remove_linked_worktrees_with_manifest(&anchor, vec![planted_root.clone()], &lookup);
        assert!(result.is_err(), "planted root removal refused: {result:?}");
        assert_eq!(
            std::fs::read_to_string(planted_root.join("sentinel.txt")).unwrap(),
            "not dragent's\n",
            "planted root folder untouched"
        );
        assert_eq!(run_git(&anchor, &["branch", "--show-current"]), "main");
    }

    #[test]
    fn import_from_linked_worktree_excludes_main_and_open_workspaces() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let clicked = temp.path().join("clicked");
        let already_open = temp.path().join("open");
        let new = temp.path().join("new");
        for path in [&project, &clicked, &already_open, &new] {
            std::fs::create_dir(path).unwrap();
        }
        let output = format!("worktree {}\nbranch refs/heads/main\n\nworktree {}\nbranch refs/heads/clicked\n\nworktree {}\nbranch refs/heads/open\n\nworktree {}\nbranch refs/heads/new\n\n", project.display(), clicked.display(), already_open.display(), new.display());
        let known = HashSet::from([clicked, already_open]);
        assert_eq!(
            importable_worktrees(&output, &project, &known),
            vec![(new, "new".into())]
        );
    }
}

impl WorkspaceView {
    /// Open one queued worktree as a workspace of its own: the sidebar lists
    /// workspaces, so a tab added to the open one would never appear there.
    /// Ends on the last one opened.
    pub(super) fn import_next_project_worktree(
        &mut self,
        mut pending: VecDeque<(PathBuf, String)>,
        mut last_surface: Option<usize>,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some((path, branch)) = pending.pop_front() {
            let root = path.canonicalize().unwrap_or(path);
            if root.is_dir() && self.workspace_for(&root).is_none() {
                let tab = self.create_tab_with_cwd_focus(
                    ctx,
                    Some(branch.clone()),
                    None,
                    root.clone(),
                    Some(root.clone()),
                    false,
                );
                tab.pane.set_workspace_active(false, ctx);
                last_surface = Some(self.park_new_surface(root, branch, tab));
            }
        }
        if !pending.is_empty() {
            ctx.spawn(
                Timer::after(Duration::from_millis(16)),
                move |view, _, ctx| {
                    view.import_next_project_worktree(pending, last_surface, ctx);
                },
            );
        } else {
            self.import_project_worktrees_busy = false;
            if let Some(workspace_tab_id) = last_surface {
                self.project_start_visible = false;
                self.handle_workspace_tab_action(
                    &WorkspaceAction::SelectWorkspaceTab { workspace_tab_id },
                    ctx,
                );
                self.sync_left_panel(ctx);
                self.save_session(ctx);
            }
        }
        ctx.notify();
    }

    /// Earlier imports added each worktree as a tab of whichever workspace was
    /// open, so it never reached the sidebar. Give those tabs the workspace
    /// they were meant to have. Tabs the user arranged into a split stay put.
    pub(crate) fn rehome_imported_worktree_tabs(&mut self, ctx: &mut ViewContext<Self>) {
        let surfaces: Vec<(usize, PathBuf)> = self
            .workspaces
            .iter()
            .flat_map(|workspace| {
                workspace
                    .tab_ids
                    .iter()
                    .map(|surface| (*surface, workspace.root.clone()))
            })
            .collect();
        for (surface_id, root) in surfaces {
            let active = surface_id == self.active_workspace_tab_id;
            let mut moved = Vec::new();
            let mut active_moved = false;
            if active {
                moved = take_imported_tabs(
                    &mut self.tabs,
                    &mut self.split_tree,
                    &mut self.active_tab_id,
                    &mut self.active_pane_id,
                    &root,
                    &mut active_moved,
                );
            } else if let Some(surface) = self
                .parked_workspace_tabs
                .iter_mut()
                .find(|surface| surface.id == surface_id)
            {
                moved = take_imported_tabs(
                    &mut surface.panes,
                    &mut surface.split_tree,
                    &mut surface.active_tab_id,
                    &mut surface.active_pane_id,
                    &root,
                    &mut active_moved,
                );
            }
            for tab in moved {
                let Some(tab_root) = tab.project_root.clone() else {
                    continue;
                };
                let tab_root = tab_root.canonicalize().unwrap_or(tab_root);
                if active {
                    tab.pane.set_workspace_active(false, ctx);
                }
                match self.workspace_for(&tab_root) {
                    Some(workspace) => self.add_parked_surface(workspace, tab),
                    None => {
                        let title = tab.custom_label.clone().unwrap_or_default();
                        self.park_new_surface(tab_root, title, tab);
                    }
                }
            }
            if active && active_moved {
                self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
                self.update_active_pane(ctx);
            }
        }
    }

    /// Open a visible terminal at a project root (selecting its workspace
    /// when one is open), optionally running `command` in it. Returns the
    /// new tab's id.
    pub(crate) fn open_terminal_at_project(
        &mut self,
        root: PathBuf,
        title: &str,
        command: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) -> Option<usize> {
        if let Some(id) = self
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .map(|workspace| workspace.id)
        {
            self.handle_action(
                &WorkspaceAction::SelectProjectWorkspace { workspace_id: id },
                ctx,
            );
        }
        if self.begin_fresh_surface(ctx).is_none() {
            return None;
        }
        self.assign_surface_to_workspace(root.clone(), title.to_string());
        let tab = self.create_tab_with_cwd(ctx, Some(title.into()), None, root.clone(), Some(root));
        let id = tab.id;
        let terminal = match &tab.pane {
            super::pane::WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
            super::pane::WorkspacePane::Settings(_) | super::pane::WorkspacePane::Browser(_) | super::pane::WorkspacePane::Chat(_) => {
                None
            }
        };
        self.tabs.push(tab);
        self.active_tab_id = id;
        self.split_tree = None;
        self.document_center_open = false;
        self.document_terminal_visible = false;
        self.project_start_visible = false;
        if let Some(command) = &command {
            if let Some(terminal) = &terminal {
                ctx.update_view(terminal, |terminal, terminal_ctx| {
                    terminal.submit_shell_command(command, terminal_ctx);
                });
            }
        }
        self.switch_workspace_work_for_tab(id, ctx);
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        self.sync_left_panel(ctx);
        Some(id)
    }

    /// Start one named launch profile in the background (its last
    /// step keeps running, recorded for stop/status), tracked as the
    /// sidebar dev run so Start dev / Open dev server keep working.
    pub(crate) fn launch_profile_now(
        &mut self,
        root: PathBuf,
        profile: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(config) = dragent_workspace_setup::config::load_merged(&root)
            .ok()
            .flatten()
        else {
            return;
        };
        let Some(profile_def) = config.launch.get(&profile) else {
            return;
        };
        let url = profile_def.ready.as_ref().and_then(|ready| {
            ready
                .url
                .clone()
                .or_else(|| ready.port.map(|port| format!("http://127.0.0.1:{port}")))
        });
        let state_dir = dragent_paths::organisation_dir().join("workspace-setup");
        let worktree = root;
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    (
                        worktree.clone(),
                        dragent_workspace_setup::orchestrate::launch_profile(
                            &config, &profile, &worktree, &state_dir,
                        ),
                        profile,
                        url,
                    )
                })
                .await
            },
            move |view, result, ctx| {
                match result {
                    Ok((worktree, Ok(_), profile, url)) => {
                        view.dev_runs.insert(
                            worktree,
                            DevRun {
                                profile: Some(profile),
                                url,
                                tab_id: None,
                            },
                        );
                    }
                    Ok((worktree, Err(error), _, _)) => {
                        log::warn!("[start-dev] {error}");
                        view.project_dev_root = Some(worktree);
                        view.project_dev_error = Some("Unable to start the dev command.".into());
                    }
                    Err(error) => log::warn!("[start-dev] {error:?}"),
                }
                view.sync_left_panel(ctx);
                ctx.notify();
            },
        );
        ctx.notify();
    }

    /// Stop one named launch profile (recorded process only).
    pub(crate) fn stop_launch_profile(
        &mut self,
        root: &Path,
        profile: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(tab_id) = self
            .dev_runs
            .get(root)
            .filter(|run| run.profile.as_deref() == Some(profile))
            .and_then(|run| run.tab_id)
        {
            self.handle_action(&WorkspaceAction::CloseTabConfirmed { tab_id }, ctx);
        }
        let state_dir = dragent_paths::organisation_dir().join("workspace-setup");
        let root = root.to_path_buf();
        let profile = profile.to_string();
        let stopped_root = root.clone();
        let stopped_profile = profile.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    dragent_workspace_setup::orchestrate::stop_launch(&state_dir, &root, &profile)
                })
                .await
            },
            move |view, result, ctx| {
                if matches!(view.dev_runs.get(&stopped_root), Some(run) if run.profile.as_deref() == Some(stopped_profile.as_str()))
                {
                    view.dev_runs.remove(&stopped_root);
                }
                if let Err(error) = result {
                    log::warn!("[stop-dev] {error:?}");
                }
                view.sync_left_panel(ctx);
                ctx.notify();
            },
        );
        ctx.notify();
    }
}
