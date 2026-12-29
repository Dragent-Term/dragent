//! Task-folder materialization for multi-repo projects.
//!
//! Creating a workspace in a project that spans several repositories /
//! folders produces one *task folder*: a fresh per-workspace directory.
//! Every git member gets a linked worktree of its own repository on the
//! same new branch; plain-folder members and loose top-level files at
//! the anchor become symlinks (never copies). When the anchor is itself
//! a git repository, the anchor's own worktree is the task-folder root
//! and companion members live inside it; otherwise the task folder is a
//! plain new directory holding every member.
//!
//! What was created is recorded in a manifest store keyed by task-folder
//! path (`task-folders.json` beside the other workspace-setup state):
//! per member its effective branch, whether Dragent created that branch,
//! the base it started from and its gitdir identity. Teardown walks that
//! manifest — never a guess — so originals under the anchor are never
//! touched and pre-existing branches are never pruned.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::process_ext::NoWindow;

use crate::settings::project_members::{MemberKind, ProjectMember};

/// How a member appears inside the task folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberMaterializationKind {
    /// A linked git worktree.
    Worktree,
    /// A symlink to a plain folder (or to the anchor itself).
    Symlink,
}

impl From<MemberKind> for MemberMaterializationKind {
    fn from(kind: MemberKind) -> Self {
        match kind {
            MemberKind::GitRepo => Self::Worktree,
            MemberKind::Folder => Self::Symlink,
        }
    }
}

/// One member as materialized in a task folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberMaterialization {
    /// Absolute source path (the original, never written to).
    pub source_path: String,
    pub kind: MemberMaterializationKind,
    /// Path relative to the task-folder root; "." for the root member.
    pub task_rel: String,
    /// The branch this member's worktree is on (git members only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Whether Dragent created `branch` for this worktree. Only such
    /// branches may be pruned at teardown, and only when safe.
    #[serde(default)]
    pub branch_created: bool,
    /// The start point the worktree was created from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_used: Option<String>,
    /// Absolute gitdir identity of the worktree at creation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gitdir: Option<String>,
}

/// A loose top-level anchor file linked into the task folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LooseLink {
    pub task_rel: String,
    pub target: String,
}

/// Everything Dragent created for one task folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFolderManifest {
    /// Absolute anchor path the project was added from.
    pub anchor_root: String,
    /// Absolute task-folder path (the workspace root).
    pub task_root: String,
    /// The shared workspace branch name.
    pub branch: String,
    pub members: Vec<MemberMaterialization>,
    #[serde(default)]
    pub loose_links: Vec<LooseLink>,
}

/// The manifest store: task-root string -> manifest.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ManifestStore {
    #[serde(default)]
    folders: BTreeMap<String, TaskFolderManifest>,
}

/// Where the manifest store lives by default (beside the other
/// workspace-setup state for this organisation).
pub(crate) fn default_manifest_path() -> PathBuf {
    dragent_paths::organisation_dir()
        .join("workspace-setup")
        .join("task-folders.json")
}

fn load_store(path: &Path) -> ManifestStore {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Persist the store, failing loudly: a materialized task folder whose
/// manifest did not save must not be reported as created (its setup
/// gate and teardown both key on this record).
fn save_store(path: &Path, store: &ManifestStore) -> Result<(), String> {
    // Unit tests must never touch the developer's real state.
    #[cfg(test)]
    if path == default_manifest_path() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-create-manifest-folder", "Could not create manifest folder: {error}", &[("error", &error.to_string())]))?;
    }
    let text = serde_json::to_string_pretty(store)
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-serialize-manifest", "Could not serialize task-folder manifest: {error}", &[("error", &error.to_string())]))?;
    let part = path.with_extension("json.part");
    std::fs::write(&part, text)
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-save-manifest", "Could not save task-folder manifest: {error}", &[("error", &error.to_string())]))?;
    std::fs::rename(&part, path)
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-save-manifest", "Could not save task-folder manifest: {error}", &[("error", &error.to_string())]))
}

fn key_for(task_root: &Path) -> String {
    task_root.display().to_string()
}

/// The manifest recorded for `task_root` in the store at `path`.
pub fn manifest_at(path: &Path, task_root: &Path) -> Option<TaskFolderManifest> {
    load_store(path).folders.remove(&key_for(task_root))
}

/// The manifest recorded for `task_root` in the default store.
pub(crate) fn manifest_for(task_root: &Path) -> Option<TaskFolderManifest> {
    manifest_at(&default_manifest_path(), task_root)
}

/// The anchor a task folder was materialized from, when known.
pub(crate) fn anchor_for_task_folder(task_root: &Path) -> Option<PathBuf> {
    manifest_for(task_root).map(|manifest| PathBuf::from(manifest.anchor_root))
}

/// Whether `anchor` + `members` should materialize as a task folder:
/// more than one member, or a single member that is not the anchor
/// repository itself. A lone git member at the anchor keeps the plain
/// single-worktree flow, and an explicit empty list has nothing to do.
pub(crate) fn is_task_folder_project(anchor: &Path, members: &[ProjectMember]) -> bool {
    if members.is_empty() {
        return false;
    }
    if members.len() > 1 {
        return true;
    }
    let only = &members[0];
    let only_path = Path::new(&only.source_path);
    let is_anchor = same_path(only_path, anchor);
    !(is_anchor && only.kind.is_git())
}

/// Whether `anchor` + `members` must materialize as a task folder for a
/// new-workspace creation: a multi-repo project (any git member) that is
/// not itself an already-materialized task folder. The composer's
/// selected-worktree choice never suppresses this — opening an agent in
/// a multi-repo project starts from a task folder, never the anchor or
/// its member originals. A caller whose creation cannot materialize
/// must fail closed rather than fall back to the anchor.
pub(crate) fn is_task_folder_creation(
    anchor: &Path,
    members: &[ProjectMember],
    already_task_folder: bool,
) -> bool {
    !already_task_folder
        && is_task_folder_project(anchor, members)
        && members.iter().any(|member| member.kind.is_git())
}

/// How a composer submission creates its workspace: a task folder for a
/// multi-repo project (even when a worktree/checkout is selected for
/// the anchor), otherwise the selected checkout or a new worktree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ComposerCreationPlan {
    pub task_folder_project: bool,
    pub selected_checkout: bool,
}

pub(crate) fn composer_creation_plan(
    anchor: &Path,
    members: &[ProjectMember],
    selected_worktree: Option<&Path>,
    worktree_available: bool,
    already_task_folder: bool,
) -> ComposerCreationPlan {
    let task_folder_project = is_task_folder_creation(anchor, members, already_task_folder);
    let selected_checkout =
        (selected_worktree.is_some() || !worktree_available) && !task_folder_project;
    ComposerCreationPlan {
        task_folder_project,
        selected_checkout,
    }
}

/// The project's members for `root` from settings (stored list, or the
/// implicit single member).
pub(crate) fn project_members(root: &Path) -> Vec<ProjectMember> {
    crate::settings::git_consumers::effective_repo(Some(root)).effective_members(root)
}

/// The repositories the creation overlay lists for `root`: the stored
/// members, or, for an anchor opened before its members were saved (the
/// implicit single member is then the non-git anchor itself), a fresh
/// scan of the repositories inside it — the same fallback the branch list
/// and the Changes row use. A plain folder holding no repositories has
/// none to list: the creation screen offers Initialize Git for it instead
/// of an empty "Other repositories…" menu.
pub(crate) fn creation_repositories(root: &Path) -> Vec<ProjectMember> {
    let members = project_members(root);
    let implicit_anchor = members.len() == 1
        && same_path(Path::new(&members[0].source_path), root)
        && !members[0].kind.is_git();
    if implicit_anchor {
        return crate::settings::project_members::scan_anchor(root);
    }
    members
}

/// After `git init` in a member folder, record it as a repository so the
/// next task folder gives it a worktree instead of a symlink.
pub(crate) fn mark_member_git(anchor: &Path, member: &Path) {
    let stored = project_members(anchor);
    if !stored
        .iter()
        .any(|m| same_path(Path::new(&m.source_path), member) && !m.kind.is_git())
    {
        return;
    }
    crate::settings::RepoSettingsStore::mutate(anchor, |settings| {
        for m in settings.members.iter_mut() {
            if same_path(Path::new(&m.source_path), member) {
                m.kind = crate::settings::project_members::MemberKind::GitRepo;
            }
        }
    });
}

/// Whether a workspace can start in a new worktree (or task folder) for
/// `root`: a checkout with a commit, or a multi-repo anchor whose members
/// include a git repository (the task-folder flow creates their worktrees).
pub(crate) fn worktree_creation_available(root: &Path) -> bool {
    if super::project_naming::worktree_available(root) {
        return true;
    }
    let members = project_members(root);
    is_task_folder_project(root, &members) && members.iter().any(|member| member.kind.is_git())
}

/// Path equality modulo canonicalization (tmp dirs and symlinked
/// spellings of one folder must compare equal).
fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn git_output(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    crate::git_cmd::GitCommand::new()
        .args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .no_window()
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-run-git", "Could not run git: {error}", &[("error", &error.to_string())]))
}

fn git_ok(root: &Path, args: &[&str]) -> bool {
    git_output(root, args).is_ok_and(|output| output.status.success())
}

fn git_text(root: &Path, args: &[&str]) -> Option<String> {
    git_output(root, args)
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|text| !text.is_empty())
}

/// The main checkout a member source belongs to (itself when plain).
fn member_main(source: &Path) -> PathBuf {
    super::project_naming::worktree_main_checkout(source).unwrap_or_else(|| source.to_path_buf())
}

fn branch_exists(main: &Path, branch: &str) -> bool {
    git_ok(
        main,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
}

fn ref_exists(main: &Path, reference: &str) -> bool {
    git_ok(main, &["rev-parse", "--verify", "--quiet", reference])
}

/// The branch a member starts from when none was chosen: the remote's
/// HEAD branch, else the source's current local branch, else HEAD.
fn default_base(main: &Path, remote: &str) -> String {
    if let Some(head) = git_text(
        main,
        &[
            "symbolic-ref",
            "--short",
            &format!("refs/remotes/{remote}/HEAD"),
        ],
    ) {
        if let Some(branch) = head.strip_prefix(&format!("{remote}/")) {
            if !branch.is_empty() {
                return branch.to_string();
            }
        }
    }
    super::project_naming::local_branch_name(main).unwrap_or_else(|| "HEAD".to_string())
}

/// Resolve where a member's new branch starts: its chosen base branch
/// (or the caller's selection for the anchor member, or the repo
/// default), preferring `<remote>/<base>` when that ref is available.
fn member_start_point(
    main: &Path,
    member: &ProjectMember,
    selected_base: Option<&str>,
) -> Result<String, String> {
    let remote = member.effective_remote();
    let base = member
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|base| !base.is_empty())
        .or_else(|| selected_base.map(str::trim).filter(|base| !base.is_empty()))
        .map(str::to_string)
        .unwrap_or_else(|| default_base(main, remote));
    // Refresh the chosen ref when configured to; a failed fetch simply
    // leaves the best available local ref as the start point.
    if crate::settings::git_consumers::should_refresh_base_ref() {
        let _ = git_output(main, &["fetch", "--no-tags", remote, &base]);
    }
    let remote_ref = format!("refs/remotes/{remote}/{base}");
    if ref_exists(main, &format!("{remote_ref}^{{commit}}")) {
        return Ok(format!("{remote}/{base}"));
    }
    if branch_exists(main, &base) {
        return Ok(base);
    }
    if ref_exists(main, &format!("{base}^{{commit}}")) {
        return Ok(base);
    }
    Err(crate::i18n::translate_fmt("workspace.task_folder.base-branch-no-commit", "Base branch {base} has no commit yet in {project}. Create an initial commit or choose another base.", &[("base", &base), ("project", &main.display().to_string())]))
}

/// Whether a manifest/stored relative path is safe to join onto a
/// root: non-empty, relative, and free of `..` (in either separator
/// style). The only exemption is the root member's own `"."`, which
/// callers check separately. Absolute paths, `..` escapes and drive
/// prefixes are all rejected — a tampered or hand-written manifest
/// must never be able to aim teardown outside the task folder.
fn safe_relative(rel: &str) -> bool {
    if rel.is_empty() || rel == "." {
        return false;
    }
    let path = Path::new(rel);
    if path.is_absolute() {
        return false;
    }
    use std::path::Component;
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                if part.to_string_lossy() == ".." {
                    return false;
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    // Catch `..` hidden behind backslashes on Unix.
    !rel.replace('\\', "/").split('/').any(|part| part == "..")
}

/// The task-relative path for a member: its path relative to the anchor
/// when nested under it, else its folder name, de-duplicated. Derived
/// from canonical paths only — a source that cannot be canonicalized
/// (missing, or spelled through a `..` escape) is rejected outright
/// rather than relativized lexically, so the result can never contain
/// a `..` or absolute component.
fn member_rel(anchor: &Path, source: &Path, used: &mut BTreeSet<String>) -> Result<String, String> {
    let canonical_anchor = anchor
        .canonicalize()
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-resolve-anchor", "Could not resolve anchor {path}: {error}", &[("path", &anchor.display().to_string()), ("error", &error.to_string())]))?;
    let canonical_source = source.canonicalize().map_err(|error| {
crate::i18n::translate_fmt("workspace.task_folder.could-not-resolve-member", "Could not resolve member {path} (missing, or spelled with ..) : {error}", &[("path", &source.display().to_string()), ("error", &error.to_string())])
    })?;
    let candidate = if canonical_source == canonical_anchor {
        ".".to_string()
    } else if let Ok(rel) = canonical_source.strip_prefix(&canonical_anchor) {
        rel.display().to_string()
    } else {
        canonical_source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty() && name != "..")
            .ok_or_else(|| {
crate::i18n::translate_fmt("workspace.task_folder.member-no-folder-name", "Member {path} has no folder name to place in the task folder.", &[("path", &source.display().to_string())])
            })?
    };
    if candidate == "." {
        return Ok(candidate);
    }
    if !safe_relative(&candidate) {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.member-would-escape", "Member {path} would escape the task folder; refused.", &[("path", &source.display().to_string())]));
    }
    let mut chosen = candidate.clone();
    let mut suffix = 2;
    while used.contains(&chosen) {
        chosen = format!("{candidate}-{suffix}");
        suffix += 1;
    }
    used.insert(chosen.clone());
    Ok(chosen)
}

#[cfg(unix)]
fn symlink_entry(target: &Path, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link)
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-link", "Could not link {path}: {error}", &[("path", &link.display().to_string()), ("error", &error.to_string())]))
}

#[cfg(windows)]
fn symlink_entry(target: &Path, link: &Path) -> Result<(), String> {
    let result = if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    };
    result.map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-link", "Could not link {path}: {error}", &[("path", &link.display().to_string()), ("error", &error.to_string())]))
}

#[cfg(not(any(unix, windows)))]
fn symlink_entry(_target: &Path, _link: &Path) -> Result<(), String> {
    Err(crate::i18n::translate("workspace.task_folder.symlinks-unavailable", "Symlinks are unavailable on this platform"))
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// The absolute gitdir of a worktree folder, from its `.git` pointer
/// file or from git itself.
fn worktree_gitdir(worktree: &Path) -> Option<String> {
    if let Ok(text) = std::fs::read_to_string(worktree.join(".git")) {
        if let Some(dir) = text.trim().strip_prefix("gitdir:") {
            let dir = dir.trim();
            let path = if Path::new(dir).is_absolute() {
                PathBuf::from(dir)
            } else {
                worktree.join(dir)
            };
            return Some(path.to_string_lossy().into_owned());
        }
    }
    git_text(worktree, &["rev-parse", "--absolute-git-dir"])
}

/// Create one linked worktree (new branch included) and record it.
fn create_member_worktree(
    main: &Path,
    source: &Path,
    dest: &Path,
    branch: &str,
    start: &str,
) -> Result<MemberMaterialization, String> {
    let rel_note = dest.display().to_string();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-folder", "Could not create the worktree folder: {error}", &[("error", &error.to_string())]))?;
    }
    let mut command = crate::git_cmd::GitCommand::new();
    command
        .args(["worktree", "add", "--no-track", "-b", branch, "--"])
        .arg(dest)
        .arg(start)
        .current_dir(main)
        .env("GIT_TERMINAL_PROMPT", "0")
        .no_window();
    let output = command
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-worktree", "Could not create the worktree: {error}", &[("error", &error.to_string())]))?;
    if !output.status.success() {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.could-not-create-worktree-at", "Could not create worktree {path}: {error}", &[("path", rel_note.as_str()), ("error", &String::from_utf8_lossy(&output.stderr).trim().to_string())]));
    }
    // Shared paths (Project settings -> Workspaces) link in from the
    // member's main checkout, like the single-repo flow.
    let repo = crate::settings::git_consumers::effective_repo(Some(main));
    crate::settings::project_config::link_shared_paths(main, dest, &repo.symlink_paths);
    Ok(MemberMaterialization {
        source_path: source.display().to_string(),
        kind: MemberMaterializationKind::Worktree,
        task_rel: String::new(),
        branch: Some(branch.to_string()),
        branch_created: true,
        base_used: Some(start.to_string()),
        gitdir: worktree_gitdir(dest),
    })
}

/// Materialize a task folder. `task_root_for` maps the chosen shared
/// branch to the task-folder path (production: the workspace directory
/// for the anchor; tests: a tempdir path). The manifest is recorded in
/// the store at `manifest_path` on success; on failure everything
/// created so far is rolled back and nothing is recorded.
pub fn materialize_task_folder_at<F: Fn(&str) -> PathBuf>(
    anchor: &Path,
    members: &[ProjectMember],
    desired_branch: &str,
    selected_base: Option<&str>,
    task_root_for: F,
    manifest_path: &Path,
) -> Result<TaskFolderManifest, String> {
    if crate::remote_fs::is_remote(anchor) {
        return Err(crate::i18n::translate("workspace.task_folder.created-on-this-machine-only", "Task folders are created on this machine only."));
    }
    if members.is_empty() {
        return Err(
            crate::i18n::translate("workspace.task_folder.no-repositories-or-folders", "This project has no repositories or folders to create a workspace from."),
        );
    }
    let anchor = anchor
        .canonicalize()
        .unwrap_or_else(|_| anchor.to_path_buf());

    // Choose one branch name usable in every git member, so the whole
    // task shares a branch. A pre-existing branch is never claimed:
    // the candidate moves on instead of attaching to someone's branch.
    let mains: Vec<PathBuf> = members
        .iter()
        .filter(|member| member.kind.is_git())
        .map(|member| member_main(Path::new(&member.source_path)))
        .collect();
    let mut branch: Option<String> = None;
    for number in 1..100 {
        let candidate = if number == 1 {
            desired_branch.to_string()
        } else {
            format!("{desired_branch}-{number}")
        };
        let root = task_root_for(&candidate);
        if crate::remote_fs::path_exists(&root) {
            continue;
        }
        if mains.iter().all(|main| !branch_exists(main, &candidate)) {
            branch = Some(candidate);
            break;
        }
    }
    let Some(branch) = branch else {
        return Err(crate::i18n::translate("workspace.task_folder.no-available-branch-name", "Could not find an available branch name for this workspace."));
    };
    let task_root = task_root_for(&branch);

    let git_anchor = members
        .iter()
        .any(|member| member.kind.is_git() && same_path(Path::new(&member.source_path), &anchor));

    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut materialized: Vec<MemberMaterialization> = Vec::new();
    let mut loose_links: Vec<LooseLink> = Vec::new();

    let build = |used: &mut BTreeSet<String>,
                 materialized: &mut Vec<MemberMaterialization>,
                 loose_links: &mut Vec<LooseLink>|
     -> Result<(), String> {
        if git_anchor {
            // The anchor's own worktree is the task-folder root.
            if let Some(parent) = task_root.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-create-task-folder", "Could not create task folder: {error}", &[("error", &error.to_string())]))?;
            }
        } else if let Some(parent) = task_root.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-create-task-folder", "Could not create task folder: {error}", &[("error", &error.to_string())]))?;
            std::fs::create_dir(&task_root)
                .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-create-task-folder", "Could not create task folder: {error}", &[("error", &error.to_string())]))?;
        }

        for member in members {
            let source = Path::new(&member.source_path);
            let rel = member_rel(&anchor, source, used)?;
            match member.kind {
                MemberKind::GitRepo => {
                    let main = member_main(source);
                    let is_root_member = git_anchor && rel == ".";
                    let dest = if is_root_member {
                        task_root.clone()
                    } else {
                        task_root.join(&rel)
                    };
                    let selected = if same_path(source, &anchor) {
                        selected_base
                    } else {
                        None
                    };
                    let start = member_start_point(&main, member, selected)?;
                    let mut done = create_member_worktree(&main, source, &dest, &branch, &start)?;
                    done.task_rel = rel.clone();
                    materialized.push(done);
                }
                MemberKind::Folder => {
                    if rel == "." {
                        // The anchor itself as a folder member: the task
                        // folder already represents it; loose files below
                        // link in. No self-symlink.
                        materialized.push(MemberMaterialization {
                            source_path: source.display().to_string(),
                            kind: MemberMaterializationKind::Symlink,
                            task_rel: rel,
                            branch: None,
                            branch_created: false,
                            base_used: None,
                            gitdir: None,
                        });
                        continue;
                    }
                    let dest = task_root.join(&rel);
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-create-task-folder", "Could not create task folder: {error}", &[("error", &error.to_string())]))?;
                    }
                    symlink_entry(source, &dest)?;
                    materialized.push(MemberMaterialization {
                        source_path: source.display().to_string(),
                        kind: MemberMaterializationKind::Symlink,
                        task_rel: rel,
                        branch: None,
                        branch_created: false,
                        base_used: None,
                        gitdir: None,
                    });
                }
            }
        }

        // Loose top-level files at the anchor (never directories) link
        // in by symlink — unless a member already took that name, or
        // (git-rooted anchor) the file is already in the worktree.
        if let Ok(entries) = std::fs::read_dir(&anchor) {
            let mut names: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            names.sort();
            for path in names {
                let Some(name) = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                else {
                    continue;
                };
                if name == ".git" || used.contains(&name) {
                    continue;
                }
                let is_file = path.metadata().is_ok_and(|meta| meta.is_file());
                if !is_file {
                    continue;
                }
                let dest = task_root.join(&name);
                if git_anchor && dest.exists() {
                    continue;
                }
                symlink_entry(&path, &dest)?;
                loose_links.push(LooseLink {
                    task_rel: name,
                    target: path.display().to_string(),
                });
            }
        }
        Ok(())
    };

    if let Err(error) = build(&mut used, &mut materialized, &mut loose_links) {
        // Roll back partial work: remove what was created, prune only
        // branches Dragent made, record nothing.
        let partial = TaskFolderManifest {
            anchor_root: anchor.display().to_string(),
            task_root: task_root.display().to_string(),
            branch: branch.clone(),
            members: materialized,
            loose_links,
        };
        let _ = teardown_manifest(&partial, true, true);
        return Err(error);
    }

    let manifest = TaskFolderManifest {
        anchor_root: anchor.display().to_string(),
        task_root: task_root.display().to_string(),
        branch: branch.clone(),
        members: materialized,
        loose_links,
    };
    let mut store = load_store(manifest_path);
    store.folders.insert(key_for(&task_root), manifest.clone());
    if let Err(error) = save_store(manifest_path, &store) {
        // Without its manifest the folder has no safe setup gate or
        // teardown record: roll everything back and fail.
        let _ = teardown_manifest(&manifest, true, true);
        return Err(error);
    }
    Ok(manifest)
}

/// Production materialization: the task folder lives where the anchor's
/// worktrees live, and the sidebar learns the task folder's project
/// heading immediately (persisted), so it groups under the anchor even
/// before the background pass runs — including the plain-anchor variant
/// whose root is not itself a git worktree.
pub(crate) fn materialize_for_project(
    anchor: &Path,
    members: &[ProjectMember],
    desired_branch: &str,
    selected_base: Option<&str>,
) -> Result<TaskFolderManifest, String> {
    let anchor_owned = anchor.to_path_buf();
    let manifest = materialize_task_folder_at(
        anchor,
        members,
        desired_branch,
        selected_base,
        |branch| super::project_naming::worktree_dir(&anchor_owned, branch),
        &default_manifest_path(),
    )?;
    super::project_naming::remember_project_roots(vec![(
        PathBuf::from(&manifest.task_root),
        anchor_owned,
    )]);
    Ok(manifest)
}

/// What teardown removed / kept, for reporting and tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TeardownReport {
    pub removed_worktrees: Vec<String>,
    pub removed_links: Vec<String>,
    pub deleted_branches: Vec<String>,
    /// Branches Dragent created but kept (still checked out or unmerged).
    pub kept_branches: Vec<String>,
    pub removed_task_root: bool,
}

fn safe_delete_branch(main: &Path, branch: &str, report: &mut TeardownReport) {
    if !branch_exists(main, branch) {
        return;
    }
    // Never delete a branch still checked out anywhere, or the main
    // checkout's current branch.
    if super::project_naming::local_branch_name(main).as_deref() == Some(branch) {
        report.kept_branches.push(branch.to_string());
        return;
    }
    if let Some(listing) = git_text(main, &["worktree", "list", "--porcelain"]) {
        if listing
            .lines()
            .any(|line| line == format!("branch refs/heads/{branch}"))
        {
            report.kept_branches.push(branch.to_string());
            return;
        }
    }
    // `-d` only: an unmerged Dragent branch stays rather than being
    // force-deleted.
    let output = git_output(main, &["branch", "-d", branch]);
    if output.is_ok_and(|output| output.status.success()) {
        report.deleted_branches.push(branch.to_string());
    } else {
        report.kept_branches.push(branch.to_string());
    }
}

/// The gitdir named by a worktree folder's `.git` pointer *file*
/// (never `rev-parse`, which also answers for a main checkout whose
/// `.git` is a directory). `None` for anything else.
fn gitdir_from_pointer_file(worktree: &Path) -> Option<String> {
    let dot_git = worktree.join(".git");
    if !dot_git.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let dir = text.trim().strip_prefix("gitdir:")?.trim();
    let path = if Path::new(dir).is_absolute() {
        PathBuf::from(dir)
    } else {
        worktree.join(dir)
    };
    Some(path.to_string_lossy().into_owned())
}

/// Whether two recorded gitdir identities are the same folder
/// (canonical when both exist, exact string otherwise).
fn same_gitdir(stored: &str, current: &str) -> bool {
    let (stored_path, current_path) = (Path::new(stored), Path::new(current));
    match (stored_path.canonicalize(), current_path.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => stored.trim() == current.trim(),
    }
}

/// Remove one member's worktree from its source repo. Identity-gated:
/// the folder's current `.git` pointer must name **exactly** the
/// gitdir recorded at creation, and the folder (canonicalized, so
/// intermediate symlinks are resolved) must sit inside the canonical
/// task root (or be the root itself). Anything else — a planted
/// pointer file in a real folder, some other worktree of the same
/// repo, a main checkout — is left untouched. There is deliberately
/// no recursive-delete fallback: if git refuses the removal, the
/// folder stays and the error is reported.
fn remove_member_worktree(
    source: &Path,
    task_path: &Path,
    expected_gitdir: Option<&str>,
    task_root: &Path,
) -> Result<(), String> {
    let main = member_main(source);
    let Some(expected) = expected_gitdir.filter(|dir| !dir.trim().is_empty()) else {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.no-gitdir-identity", "{path} has no recorded gitdir identity; left untouched", &[("path", &task_path.display().to_string())]));
    };
    let Some(current) = gitdir_from_pointer_file(task_path) else {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.not-a-linked-worktree", "{path} is not a linked worktree (no .git pointer file); left untouched", &[("path", &task_path.display().to_string())]));
    };
    if !same_gitdir(expected, &current) {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.points-at-other-worktree", "{path} points at {current}, not the recorded worktree {expected}; left untouched", &[("path", &task_path.display().to_string()), ("current", current.as_str()), ("expected", expected)]));
    }
    if task_path.exists() {
        let canonical_root = task_root
            .canonicalize()
            .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-resolve-task-folder", "Could not resolve task folder: {error}", &[("error", &error.to_string())]))?;
        let canonical_path = task_path
            .canonicalize()
            .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-resolve-path", "Could not resolve {path}: {error}", &[("path", &task_path.display().to_string()), ("error", &error.to_string())]))?;
        if canonical_path != canonical_root && !canonical_path.starts_with(&canonical_root) {
            return Err(crate::i18n::translate_fmt("workspace.task_folder.resolves-outside", "{path} resolves outside the task folder; left untouched", &[("path", &task_path.display().to_string())]));
        }
    }
    let output = crate::git_cmd::GitCommand::new()
        .args(["worktree", "remove", "--force", "--"])
        .arg(task_path)
        .current_dir(&main)
        .env("GIT_TERMINAL_PROMPT", "0")
        .no_window()
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-run-git", "Could not run git: {error}", &[("error", &error.to_string())]))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(crate::i18n::translate_fmt("workspace.task_folder.git-would-not-remove", "Git would not remove the worktree {path} from {main}: {error}; left in place", &[("path", &task_path.display().to_string()), ("main", &main.display().to_string()), ("error", &String::from_utf8_lossy(&output.stderr).trim().to_string())]))
    }
}

/// Unlink one recorded symlink inside the task folder. The final
/// entry is never followed (it must itself be a symlink), and its
/// parent — canonicalized, resolving any intermediate symlinks —
/// must stay inside the canonical task root. Anything else is left
/// untouched. Answers whether a link was removed.
fn remove_link_inside(task_root: &Path, task_path: &Path) -> Result<bool, String> {
    if !is_symlink(task_path) {
        return Ok(false);
    }
    let canonical_root = task_root
        .canonicalize()
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-resolve-task-folder", "Could not resolve task folder: {error}", &[("error", &error.to_string())]))?;
    let parent = task_path.parent().unwrap_or(task_root);
    let canonical_parent = parent
        .canonicalize()
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-resolve-path", "Could not resolve {path}: {error}", &[("path", &parent.display().to_string()), ("error", &error.to_string())]))?;
    if canonical_parent != canonical_root && !canonical_parent.starts_with(&canonical_root) {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.resolves-outside", "{path} resolves outside the task folder; left untouched", &[("path", &task_path.display().to_string())]));
    }
    std::fs::remove_file(task_path)
        .map(|()| true)
        .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-remove", "Could not remove {path}: {error}", &[("path", &task_path.display().to_string()), ("error", &error.to_string())]))
}

/// Remove `dir` and any now-empty subdirectories under it; stops at
/// the first non-empty directory (its contents are the person's).
fn remove_empty_tree(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !is_symlink(&path) {
                remove_empty_tree(&path);
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Component-normalized view of a path for containment checks: `.`
/// dropped, `..` pops the previous component. A `..` that climbs past
/// every component stays as a marker so it can never compare inside.
fn normalized_components(path: &Path) -> Vec<String> {
    use std::path::Component;
    let mut out: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir => out.push("/".to_string()),
            Component::Prefix(prefix) => {
                out.push(format!("prefix:{}", prefix.as_os_str().to_string_lossy()))
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if out.len() > 1 || (out.len() == 1 && out[0] != "/") {
                    out.pop();
                } else {
                    out.push("..".to_string());
                }
            }
            Component::Normal(part) => out.push(part.to_string_lossy().into_owned()),
        }
    }
    out
}

/// Whether `path` is `root` or inside it, component-aware: lexical
/// `starts_with` alone would accept `root/../evil` and absolute
/// escapes, so both sides are normalized first (`..` pops).
fn inside(root: &Path, path: &Path) -> bool {
    let root_parts = normalized_components(root);
    let path_parts = normalized_components(path);
    path_parts.len() >= root_parts.len() && path_parts[..root_parts.len()] == root_parts[..]
}

/// Tear down one manifest's creations. With `remove_root_worktree` the
/// root member's worktree is removed too (standalone teardown); without
/// it, the caller removes the root worktree itself, and that member's
/// branch is left for the caller to prune afterwards via
/// [`prune_created_branches`]. Symlink entries are removed only when
/// they are still symlinks. Originals under the anchor are never
/// written to: git worktree removal unregisters the linked checkout,
/// and links are unlinked, never followed.
fn teardown_manifest(
    manifest: &TaskFolderManifest,
    remove_root_worktree: bool,
    delete_branches: bool,
) -> Result<TeardownReport, String> {
    let mut report = TeardownReport::default();
    let task_root = Path::new(&manifest.task_root);
    let mut errors: Vec<String> = Vec::new();

    for member in manifest.members.iter().rev() {
        let source = Path::new(&member.source_path);
        if member.task_rel == "." && !remove_root_worktree {
            continue;
        }
        // A recorded relative path must be a plain inside path — a
        // manifest naming `../`, an absolute path or similar aims
        // teardown outside the task folder and is refused wholesale
        // (no removal, no branch pruning for that member).
        if member.task_rel != "." && !safe_relative(&member.task_rel) {
            errors.push(crate::i18n::translate_fmt("workspace.task_folder.recorded-path-not-safe", "Recorded path {stored} for {path} is not a safe inside path; left untouched", &[("stored", &format!("{:?}", member.task_rel)), ("path", &source.display().to_string())]));
            continue;
        }
        let task_path = if member.task_rel == "." {
            task_root.to_path_buf()
        } else {
            task_root.join(&member.task_rel)
        };
        match member.kind {
            MemberMaterializationKind::Worktree => {
                if !inside(task_root, &task_path) {
                    errors.push(crate::i18n::translate_fmt("workspace.task_folder.escapes-task-folder", "{path} escapes the task folder; left untouched", &[("path", &task_path.display().to_string())]));
                    continue;
                }
                if task_path.exists() {
                    match remove_member_worktree(
                        source,
                        &task_path,
                        member.gitdir.as_deref(),
                        task_root,
                    ) {
                        Ok(()) => report
                            .removed_worktrees
                            .push(task_path.display().to_string()),
                        Err(error) => errors.push(error),
                    }
                }
                let is_root_member = member.task_rel == ".";
                if delete_branches && member.branch_created {
                    if let Some(branch) = &member.branch {
                        if !(is_root_member && !remove_root_worktree) {
                            safe_delete_branch(&member_main(source), branch, &mut report);
                        }
                    }
                }
            }
            MemberMaterializationKind::Symlink => {
                if member.task_rel == "." {
                    continue;
                }
                if !inside(task_root, &task_path) {
                    errors.push(crate::i18n::translate_fmt("workspace.task_folder.escapes-task-folder", "{path} escapes the task folder; left untouched", &[("path", &task_path.display().to_string())]));
                    continue;
                }
                match remove_link_inside(task_root, &task_path) {
                    Ok(true) => report.removed_links.push(task_path.display().to_string()),
                    Ok(false) => {}
                    Err(error) => errors.push(error),
                }
            }
        }
    }

    for link in &manifest.loose_links {
        if !safe_relative(&link.task_rel) {
            errors.push(crate::i18n::translate_fmt("workspace.task_folder.recorded-loose-link-not-safe", "Recorded loose-link path {path} is not a safe inside path; left untouched", &[("path", &format!("{:?}", link.task_rel))]));
            continue;
        }
        let task_path = task_root.join(&link.task_rel);
        if !inside(task_root, &task_path) {
            errors.push(crate::i18n::translate_fmt("workspace.task_folder.escapes-task-folder", "{path} escapes the task folder; left untouched", &[("path", &task_path.display().to_string())]));
            continue;
        }
        match remove_link_inside(task_root, &task_path) {
            Ok(true) => report.removed_links.push(task_path.display().to_string()),
            Ok(false) => {}
            Err(error) => errors.push(error),
        }
    }

    // A plain task folder (no root worktree) is Dragent-created: once
    // its members are gone the folder itself goes too.
    let root_is_worktree = manifest
        .members
        .iter()
        .any(|member| member.task_rel == "." && member.kind == MemberMaterializationKind::Worktree);
    if !root_is_worktree && task_root.is_dir() {
        // Only remove when nothing but empty dirs remains — anything
        // the person added inside the folder stays put.
        remove_empty_tree(task_root);
        if !task_root.exists() {
            report.removed_task_root = true;
        }
    }

    if errors.is_empty() {
        Ok(report)
    } else {
        Err(errors.join("\n"))
    }
}

/// Prune the manifest's Dragent-created branches that are now safe to
/// delete (used after the caller removed the root worktree).
pub(crate) fn prune_created_branches(manifest: &TaskFolderManifest) -> TeardownReport {
    let mut report = TeardownReport::default();
    for member in &manifest.members {
        if member.kind == MemberMaterializationKind::Worktree && member.branch_created {
            if let Some(branch) = &member.branch {
                safe_delete_branch(
                    &member_main(Path::new(&member.source_path)),
                    branch,
                    &mut report,
                );
            }
        }
    }
    report
}

/// Tear down the task folder at `task_root` using the store at
/// `manifest_path`: companion worktrees and links, created branches
/// when safe, the root worktree itself, and the manifest entry.
pub fn teardown_task_folder_at(
    manifest_path: &Path,
    task_root: &Path,
) -> Result<TeardownReport, String> {
    let mut store = load_store(manifest_path);
    let Some(manifest) = store.folders.remove(&key_for(task_root)) else {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.no-task-folder-recorded", "No task folder is recorded for {path}", &[("path", &task_root.display().to_string())]));
    };
    let result = teardown_manifest(&manifest, true, true);
    // The entry is dropped either way (the folder is gone or partly
    // torn down); a failed save is reported, never silently swallowed.
    save_store(manifest_path, &store)?;
    result
}

/// Production teardown for a closing workspace: companions and links
/// now, the root worktree and its branch handled by the caller (finished
/// by [`finish_task_folder_teardown`] once the root is gone). Returns
/// the manifest so the caller can finish the job; the store entry is
/// kept until then.
pub(crate) fn teardown_companions(task_root: &Path) -> Option<TaskFolderManifest> {
    let manifest = manifest_for(task_root)?;
    teardown_companions_for(&manifest);
    Some(manifest)
}

/// Tear down a manifest's companions and links (root worktree left to
/// [`remove_root_worktree_gated`]). The manifest is passed in so
/// callers that already looked it up (or test stores) don't re-read
/// the default store.
pub(crate) fn teardown_companions_for(manifest: &TaskFolderManifest) {
    let _ = teardown_manifest(manifest, false, true);
}

/// Remove a git-rooted task folder's root worktree — but only through
/// the same identity gate its companions pass. The generic managed
/// removal accepts any folder whose `.git` pointer lands under *some*
/// `<main>/.git/worktrees/<id>` and, when git reports it is not a
/// working tree, deletes the folder anyway; that must never be
/// reachable for a manifest task folder. Here the root member's
/// recorded gitdir must exactly equal (canonical) the gitdir the
/// folder's current `.git` pointer file names, and only then is the
/// generic fast removal delegated to. A planted pointer, a missing
/// record, or a main checkout fails the gate and the folder stays.
/// A plain task folder has no root worktree: `Ok` (its folder already
/// went with the companions).
pub(crate) fn remove_root_worktree_gated(manifest: &TaskFolderManifest) -> Result<(), String> {
    let task_root = Path::new(&manifest.task_root);
    let Some(root_member) = manifest.members.iter().find(|member| {
        member.task_rel == "." && member.kind == MemberMaterializationKind::Worktree
    }) else {
        return Ok(());
    };
    let Some(expected) = root_member
        .gitdir
        .as_deref()
        .filter(|dir| !dir.trim().is_empty())
    else {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.no-gitdir-identity-root", "{path} has no recorded gitdir identity for its root worktree; left untouched", &[("path", &task_root.display().to_string())]));
    };
    let Some(current) = gitdir_from_pointer_file(task_root) else {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.not-a-linked-worktree", "{path} is not a linked worktree (no .git pointer file); left untouched", &[("path", &task_root.display().to_string())]));
    };
    if !same_gitdir(expected, &current) {
        return Err(crate::i18n::translate_fmt("workspace.task_folder.points-at-other-root", "{path} points at {current}, not the recorded root worktree {expected}; left untouched", &[("path", &task_root.display().to_string()), ("current", current.as_str()), ("expected", expected)]));
    }
    match super::project_naming::worktree_main_checkout(task_root) {
        Some(main) => crate::git_status::worktree::force_remove_worktree(&main, task_root),
        None => Err(crate::i18n::translate_fmt("workspace.task_folder.could-not-resolve-main-checkout", "Could not resolve the main checkout of {path}; root worktree left in place", &[("path", &task_root.display().to_string())])),
    }
}

/// Finish a closing workspace whose root worktree the caller removed:
/// prune its Dragent-created branches and forget the manifest.
pub(crate) fn finish_task_folder_teardown(manifest: &TaskFolderManifest) {
    let _ = prune_created_branches(manifest);
    let path = default_manifest_path();
    let mut store = load_store(&path);
    store
        .folders
        .remove(&key_for(Path::new(&manifest.task_root)));
    if let Err(error) = save_store(&path, &store) {
        log::warn!("[task-folder] {error}");
    }
}

/// The shared branch label for a task folder (every git member is on
/// it), for sidebar / source-control status when the task root itself
/// is not a git checkout.
pub(crate) fn member_branch_label(task_root: &Path) -> Option<String> {
    let manifest = manifest_for(task_root)?;
    manifest
        .members
        .iter()
        .find(|member| member.kind == MemberMaterializationKind::Worktree)
        .and_then(|member| member.branch.clone())
        .or_else(|| (!manifest.branch.is_empty()).then_some(manifest.branch.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) {
        let output = git_output(root, args).unwrap();
        assert!(
            output.status.success(),
            "git {args:?} in {}: {}",
            root.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo(root: &Path, file: &str, content: &str) -> PathBuf {
        std::fs::create_dir_all(root).unwrap();
        git(root, &["init", "--initial-branch=main"]);
        git(
            root,
            &["config", "user.email", "task-folder-test@example.invalid"],
        );
        git(root, &["config", "user.name", "Task Folder Test"]);
        std::fs::write(root.join(file), content).unwrap();
        git(root, &["add", file]);
        git(
            root,
            &["commit", "--no-verify", "--no-gpg-sign", "-m", "initial"],
        );
        root.to_path_buf()
    }

    fn member(path: &Path, kind: MemberKind) -> ProjectMember {
        ProjectMember {
            source_path: path.display().to_string(),
            kind,
            remote: "origin".to_string(),
            base_branch: None,
        }
    }

    /// anchor/{api,web} git repos + anchor/docs plain folder + loose
    /// files, materialized into a temp task folder.
    struct Fixture {
        _temp: tempfile::TempDir,
        anchor: PathBuf,
        api: PathBuf,
        web: PathBuf,
        docs: PathBuf,
        store: PathBuf,
        task_root: PathBuf,
    }

    fn plain_anchor_fixture() -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let anchor = temp.path().join("anchor");
        std::fs::create_dir_all(&anchor).unwrap();
        let api = init_repo(&anchor.join("api"), "api.txt", "api original\n");
        let web = init_repo(&anchor.join("web"), "web.txt", "web original\n");
        let docs = anchor.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("guide.md"), "guide\n").unwrap();
        std::fs::write(anchor.join("AGENTS.md"), "be careful\n").unwrap();
        std::fs::write(anchor.join("docker-compose.yml"), "services: {}\n").unwrap();
        Fixture {
            task_root: temp.path().join("tasks").join("my-work"),
            store: temp.path().join("task-folders.json"),
            anchor,
            api,
            web,
            docs,
            _temp: temp,
        }
    }

    fn materialize_plain(fixture: &Fixture, branch: &str) -> TaskFolderManifest {
        let members = vec![
            member(&fixture.api, MemberKind::GitRepo),
            member(&fixture.web, MemberKind::GitRepo),
            member(&fixture.docs, MemberKind::Folder),
        ];
        let task_root = fixture.task_root.clone();
        materialize_task_folder_at(
            &fixture.anchor,
            &members,
            branch,
            None,
            |candidate| {
                if candidate == branch {
                    task_root.clone()
                } else {
                    task_root.with_file_name(format!("my-work-{candidate}"))
                }
            },
            &fixture.store,
        )
        .unwrap()
    }

    #[test]
    fn plain_anchor_materializes_worktrees_symlinks_and_loose_files() {
        let fixture = plain_anchor_fixture();
        let manifest = materialize_plain(&fixture, "my-work");
        let root = Path::new(&manifest.task_root);

        assert_eq!(manifest.branch, "my-work");
        for (name, original, file) in [
            ("api", &fixture.api, "api.txt"),
            ("web", &fixture.web, "web.txt"),
        ] {
            let worktree = root.join(name);
            assert!(worktree.join(".git").is_file(), "{name} worktree");
            assert_eq!(
                git_text(&worktree, &["branch", "--show-current"]).as_deref(),
                Some("my-work")
            );
            assert!(worktree.join(file).exists());
            // The original checkout is untouched and still on main.
            assert_eq!(
                git_text(original, &["branch", "--show-current"]).as_deref(),
                Some("main")
            );
            let recorded = manifest
                .members
                .iter()
                .find(|member| member.task_rel == name)
                .unwrap();
            assert!(recorded.branch_created);
            assert!(recorded.gitdir.is_some(), "gitdir identity recorded");
            assert_eq!(recorded.base_used.as_deref(), Some("main"));
        }

        // Plain folder member + loose files are symlinks, never copies.
        assert!(is_symlink(&root.join("docs")));
        assert_eq!(
            std::fs::read_link(root.join("docs")).unwrap(),
            fixture.docs.as_path()
        );
        for name in ["AGENTS.md", "docker-compose.yml"] {
            let link = root.join(name);
            assert!(is_symlink(&link), "{name} is a symlink");
            assert_eq!(
                std::fs::read_link(&link).unwrap(),
                fixture.anchor.join(name).canonicalize().unwrap()
            );
        }
        // Editing through the link edits the original (same file).
        std::fs::write(root.join("AGENTS.md"), "edited through link\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(fixture.anchor.join("AGENTS.md")).unwrap(),
            "edited through link\n"
        );
        // Directories that are not members never appear.
        assert!(!root.join("nope").exists());
    }

    #[test]
    fn teardown_removes_worktrees_links_and_created_branches_only() {
        let fixture = plain_anchor_fixture();
        // A pre-existing branch with the would-be workspace name in one
        // member: materialization must step around it, never claim it.
        git(&fixture.api, &["branch", "my-work"]);
        let manifest = materialize_plain(&fixture, "my-work");
        assert_eq!(manifest.branch, "my-work-2");

        let root = Path::new(&manifest.task_root);
        std::fs::write(root.join("AGENTS.md"), "edited\n").unwrap();

        let report = teardown_task_folder_at(&fixture.store, root).unwrap();
        assert_eq!(report.removed_worktrees.len(), 2);
        assert!(report.deleted_branches.contains(&"my-work-2".to_string()));
        assert!(!report.deleted_branches.contains(&"my-work".to_string()));
        assert!(!root.exists(), "task folder removed");

        // Originals untouched: checkouts, files, and the pre-existing
        // branch all survive; the created branch is pruned.
        for original in [&fixture.api, &fixture.web] {
            assert_eq!(
                git_text(original, &["branch", "--show-current"]).as_deref(),
                Some("main")
            );
        }
        assert!(
            branch_exists(&fixture.api, "my-work"),
            "pre-existing branch preserved"
        );
        assert!(!branch_exists(&fixture.api, "my-work-2"));
        assert!(!branch_exists(&fixture.web, "my-work-2"));
        assert_eq!(
            std::fs::read_to_string(fixture.anchor.join("AGENTS.md")).unwrap(),
            "edited\n"
        );
        assert!(fixture.docs.join("guide.md").exists());
        assert!(
            manifest_at(&fixture.store, root).is_none(),
            "manifest forgotten"
        );
    }

    #[test]
    fn teardown_never_deletes_a_branch_dragent_did_not_create() {
        let fixture = plain_anchor_fixture();
        let manifest = materialize_plain(&fixture, "claimed");
        // Pretend the branch pre-existed (e.g. checked out, not created).
        let mut store = load_store(&fixture.store);
        let entry = store
            .folders
            .get_mut(&key_for(Path::new(&manifest.task_root)))
            .unwrap();
        for member in &mut entry.members {
            member.branch_created = false;
        }
        save_store(&fixture.store, &store).unwrap();

        let report =
            teardown_task_folder_at(&fixture.store, Path::new(&manifest.task_root)).unwrap();
        assert!(report.deleted_branches.is_empty());
        assert!(
            branch_exists(&fixture.api, "claimed"),
            "pre-existing branch preserved"
        );
        assert!(branch_exists(&fixture.web, "claimed"));
    }

    #[test]
    fn git_rooted_anchor_worktree_is_the_task_folder_root() {
        let temp = tempfile::tempdir().unwrap();
        let anchor = init_repo(&temp.path().join("anchor"), "anchor.txt", "anchor\n");
        let web = init_repo(&anchor.join("web"), "web.txt", "web\n");
        std::fs::write(anchor.join("notes.txt"), "untracked note\n").unwrap();
        let store = temp.path().join("task-folders.json");
        let task_root = temp.path().join("tasks").join("feature");
        let members = vec![
            member(&anchor, MemberKind::GitRepo),
            member(&web, MemberKind::GitRepo),
        ];
        let manifest = materialize_task_folder_at(
            &anchor,
            &members,
            "feature",
            None,
            |_| task_root.clone(),
            &store,
        )
        .unwrap();

        // Root member: the task folder itself is the anchor worktree.
        assert_eq!(
            git_text(&task_root, &["branch", "--show-current"]).as_deref(),
            Some("feature")
        );
        // Companion nested inside it, on the same branch.
        assert!(task_root.join("web/.git").is_file());
        assert_eq!(
            git_text(&task_root.join("web"), &["branch", "--show-current"]).as_deref(),
            Some("feature")
        );
        // Untracked loose file at the anchor is linked in.
        assert!(is_symlink(&task_root.join("notes.txt")));
        // Anchor original untouched.
        assert_eq!(
            git_text(&anchor, &["branch", "--show-current"]).as_deref(),
            Some("main")
        );
        assert_eq!(
            std::fs::read_to_string(anchor.join("notes.txt")).unwrap(),
            "untracked note\n"
        );

        let root_path = PathBuf::from(&manifest.task_root);
        let report = teardown_task_folder_at(&store, &root_path).unwrap();
        assert!(!task_root.exists(), "root worktree removed");
        assert!(report.deleted_branches.contains(&"feature".to_string()));
        assert_eq!(
            git_text(&anchor, &["branch", "--show-current"]).as_deref(),
            Some("main")
        );
        assert!(
            anchor.join("web/.git").is_dir(),
            "nested original untouched"
        );
        assert!(!branch_exists(&anchor, "feature"));
        assert!(!branch_exists(&web, "feature"));
    }

    /// A git-rooted anchor + nested web repo, materialized into a temp
    /// task folder; returns everything the root-gate tests need.
    fn git_rooted_materialized() -> (
        tempfile::TempDir,
        PathBuf,
        PathBuf,
        PathBuf,
        TaskFolderManifest,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let anchor = init_repo(&temp.path().join("anchor"), "anchor.txt", "anchor\n");
        let web = init_repo(&anchor.join("web"), "web.txt", "web\n");
        let store = temp.path().join("task-folders.json");
        let task_root = temp.path().join("tasks").join("feature");
        let members = vec![
            member(&anchor, MemberKind::GitRepo),
            member(&web, MemberKind::GitRepo),
        ];
        let manifest = materialize_task_folder_at(
            &anchor,
            &members,
            "feature",
            None,
            |_| task_root.clone(),
            &store,
        )
        .unwrap();
        (temp, anchor, web, task_root, manifest)
    }

    #[test]
    fn planted_root_folder_is_left_untouched_by_gated_root_removal() {
        // Regression: production root teardown must pass the manifest
        // identity gate. The generic managed removal would accept a
        // planted pointer under <main>/.git/worktrees/<any> and delete
        // the folder; the gated path must refuse and leave it.
        let (_temp, anchor, _web, task_root, manifest) = git_rooted_materialized();
        let task_root_str = task_root.to_str().unwrap().to_string();
        git(&anchor, &["worktree", "remove", "--force", &task_root_str]);
        std::fs::create_dir_all(&task_root).unwrap();
        std::fs::write(task_root.join("sentinel.txt"), "not dragent's\n").unwrap();
        std::fs::write(
            task_root.join(".git"),
            format!(
                "gitdir: {}\n",
                anchor.join(".git/worktrees/planted-id").display()
            ),
        )
        .unwrap();

        let error = remove_root_worktree_gated(&manifest).unwrap_err();
        assert!(error.contains("left untouched"), "{error}");
        assert_eq!(
            std::fs::read_to_string(task_root.join("sentinel.txt")).unwrap(),
            "not dragent's\n",
            "planted root folder untouched"
        );
        assert_eq!(
            git_text(&anchor, &["branch", "--show-current"]).as_deref(),
            Some("main"),
            "anchor original untouched"
        );
    }

    #[test]
    fn gated_root_removal_removes_the_recorded_root_worktree() {
        let (_temp, anchor, web, task_root, manifest) = git_rooted_materialized();
        remove_root_worktree_gated(&manifest).unwrap();
        assert!(!task_root.exists(), "recorded root worktree removed");
        assert_eq!(
            git_text(&anchor, &["branch", "--show-current"]).as_deref(),
            Some("main")
        );
        assert!(anchor.join(".git").is_dir(), "original untouched");
        assert!(web.join(".git").is_dir(), "nested original untouched");
    }

    #[test]
    fn member_base_branch_and_remote_are_honoured() {
        let fixture = plain_anchor_fixture();
        git(&fixture.api, &["branch", "develop"]);
        let mut api_member = member(&fixture.api, MemberKind::GitRepo);
        api_member.base_branch = Some("develop".into());
        let members = vec![api_member, member(&fixture.web, MemberKind::GitRepo)];
        let task_root = fixture.task_root.clone();
        let manifest = materialize_task_folder_at(
            &fixture.anchor,
            &members,
            "from-develop",
            Some("main"), // selected base must not override the member's own
            |_| task_root.clone(),
            &fixture.store,
        )
        .unwrap();
        let api = manifest
            .members
            .iter()
            .find(|member| member.task_rel == "api")
            .unwrap();
        assert_eq!(api.base_used.as_deref(), Some("develop"));
        let web = manifest
            .members
            .iter()
            .find(|member| member.task_rel == "web")
            .unwrap();
        assert_eq!(web.base_used.as_deref(), Some("main"));
    }

    #[test]
    fn task_folder_project_detection() {
        let anchor = Path::new("/tmp/anchor-x");
        let repo = member(Path::new("/tmp/anchor-x"), MemberKind::GitRepo);
        assert!(!is_task_folder_project(anchor, std::slice::from_ref(&repo)));
        assert!(!is_task_folder_project(anchor, &[]));
        let folder = member(anchor, MemberKind::Folder);
        assert!(is_task_folder_project(
            anchor,
            std::slice::from_ref(&folder)
        ));
        let child = member(Path::new("/tmp/anchor-x/web"), MemberKind::GitRepo);
        assert!(is_task_folder_project(anchor, &[repo.clone(), child]));
    }

    /// Regression (composer QA defect): opening a multi-repo project
    /// sets the prompt's selected worktree to the anchor, and that used
    /// to bypass task-folder materialization — the agent opened in the
    /// anchor and edited member originals. The plan the composer now
    /// follows must pick the task folder for a selected anchor, and
    /// materializing it puts the workspace cwd inside the task folder
    /// (member worktrees, not originals). A single-repo project's
    /// selected checkout is unchanged.
    #[test]
    fn composer_plan_materializes_task_folder_for_selected_multi_repo_anchor() {
        let fixture = plain_anchor_fixture();
        let members = vec![
            member(&fixture.api, MemberKind::GitRepo),
            member(&fixture.web, MemberKind::GitRepo),
            member(&fixture.docs, MemberKind::Folder),
        ];
        // The composer path: prompt_selected_worktree = Some(anchor).
        let plan = composer_creation_plan(
            &fixture.anchor,
            &members,
            Some(&fixture.anchor),
            false,
            false,
        );
        assert!(
            plan.task_folder_project,
            "selected anchor still materializes"
        );
        assert!(!plan.selected_checkout, "never the anchor/originals");

        let manifest = materialize_plain(&fixture, "composer-work");
        let agent_cwd = Path::new(&manifest.task_root);
        assert_ne!(agent_cwd, fixture.anchor.as_path());
        for name in ["api", "web"] {
            assert!(
                agent_cwd.join(name).join(".git").is_file(),
                "{name} is a worktree inside the task folder"
            );
            assert_eq!(
                git_text(&agent_cwd.join(name), &["branch", "--show-current"]).as_deref(),
                Some("composer-work")
            );
        }
        for original in [&fixture.api, &fixture.web] {
            assert_eq!(
                git_text(original, &["branch", "--show-current"]).as_deref(),
                Some("main"),
                "originals stay on main"
            );
        }

        // Single-repo project, selected checkout: unchanged.
        let single = composer_creation_plan(
            &fixture.api,
            std::slice::from_ref(&member(&fixture.api, MemberKind::GitRepo)),
            Some(&fixture.api),
            true,
            false,
        );
        assert!(!single.task_folder_project);
        assert!(single.selected_checkout);

        // An already-materialized task folder selected as the checkout
        // to work in stays a selected checkout (no re-materialization).
        let existing = composer_creation_plan(
            &fixture.anchor,
            &members,
            Some(&fixture.anchor),
            false,
            true,
        );
        assert!(!existing.task_folder_project);
        assert!(existing.selected_checkout);
    }

    #[test]
    fn failed_materialize_rolls_back_without_touching_originals() {
        let fixture = plain_anchor_fixture();
        // A git member whose source is not a repository at all.
        let bogus = fixture.anchor.join("bogus");
        std::fs::create_dir_all(bogus.join(".git")).unwrap();
        let members = vec![
            member(&fixture.api, MemberKind::GitRepo),
            member(&bogus, MemberKind::GitRepo),
        ];
        let task_root = fixture.task_root.clone();
        let result = materialize_task_folder_at(
            &fixture.anchor,
            &members,
            "doomed",
            None,
            |_| task_root.clone(),
            &fixture.store,
        );
        assert!(result.is_err());
        assert!(!task_root.exists(), "partial task folder rolled back");
        assert!(
            !branch_exists(&fixture.api, "doomed"),
            "rolled-back branch pruned"
        );
        assert_eq!(
            git_text(&fixture.api, &["branch", "--show-current"]).as_deref(),
            Some("main")
        );
        assert!(manifest_at(&fixture.store, &task_root).is_none());
    }

    #[test]
    fn manifest_save_failure_rolls_back_and_fails() {
        let fixture = plain_anchor_fixture();
        // The manifest path lives under a regular file: saving must
        // fail, and materialization must roll back rather than report
        // a folder with no teardown/setup record.
        let blocker = fixture._temp.path().join("blocker");
        std::fs::write(&blocker, "a file, not a folder").unwrap();
        let store = blocker.join("task-folders.json");
        let members = vec![
            member(&fixture.api, MemberKind::GitRepo),
            member(&fixture.web, MemberKind::GitRepo),
        ];
        let task_root = fixture.task_root.clone();
        let result = materialize_task_folder_at(
            &fixture.anchor,
            &members,
            "unsaved",
            None,
            |_| task_root.clone(),
            &store,
        );
        assert!(result.is_err(), "manifest-save failure propagates");
        assert!(!task_root.exists(), "unsaved task folder rolled back");
        assert!(!branch_exists(&fixture.api, "unsaved"));
        assert!(!branch_exists(&fixture.web, "unsaved"));
        assert_eq!(
            git_text(&fixture.api, &["branch", "--show-current"]).as_deref(),
            Some("main")
        );
    }

    #[test]
    fn planted_git_pointer_folder_is_left_untouched_at_teardown() {
        // Regression: teardown must require the EXACT gitdir recorded
        // at creation. A real folder planted at the worktree path with
        // a .git pointer file (even one aimed inside the repo's
        // .git/worktrees/) is not ours: never recursively delete it.
        let fixture = plain_anchor_fixture();
        let manifest = materialize_plain(&fixture, "planted");
        let root = Path::new(&manifest.task_root);
        let api_task = root.join("api");
        let api_task_str = api_task.to_str().unwrap().to_string();
        git(
            &fixture.api,
            &["worktree", "remove", "--force", &api_task_str],
        );
        std::fs::create_dir_all(&api_task).unwrap();
        std::fs::write(api_task.join("sentinel.txt"), "not dragent's\n").unwrap();
        std::fs::write(
            api_task.join(".git"),
            format!(
                "gitdir: {}\n",
                fixture.api.join(".git/worktrees/planted-id").display()
            ),
        )
        .unwrap();

        let error = teardown_task_folder_at(&fixture.store, root).unwrap_err();
        assert!(error.contains("left untouched"), "{error}");
        assert_eq!(
            std::fs::read_to_string(api_task.join("sentinel.txt")).unwrap(),
            "not dragent's\n",
            "planted folder untouched"
        );
        // The sibling member still tore down normally.
        assert!(!root.join("web").exists());
        assert!(fixture.web.join(".git").is_dir());
    }

    #[test]
    fn escaping_rel_paths_are_rejected_everywhere() {
        // safe_relative: no absolute, no .. in either separator style.
        for bad in ["../evil", "..", "a/../../b", "/abs/path", "a\\..\\b", ""] {
            assert!(!safe_relative(bad), "{bad:?} rejected");
        }
        assert!(safe_relative("a/b"));
        assert!(safe_relative("api"));

        // inside(): component-aware, .. pops instead of matching.
        let root = Path::new("/tmp/task/root");
        assert!(inside(root, &root.join("a/b")));
        assert!(inside(root, root));
        assert!(!inside(root, &root.join("../evil")));
        assert!(!inside(root, &root.join("a/../../evil")));
        assert!(!inside(root, Path::new("/tmp/task/evil")));
        assert!(!inside(root, Path::new("/etc/passwd")));

        // member_rel: a member spelled through .. that cannot be
        // canonicalized is rejected, never relativized lexically;
        // an existing member outside the anchor lands by plain name.
        let fixture = plain_anchor_fixture();
        let mut used = BTreeSet::new();
        let missing_escape = fixture.anchor.join("../evil-missing");
        assert!(member_rel(&fixture.anchor, &missing_escape, &mut used).is_err());
        let web_rel = member_rel(&fixture.anchor, &fixture.web, &mut used).unwrap();
        assert_eq!(web_rel, "web");
        assert!(safe_relative(&web_rel));
    }

    #[test]
    fn tampered_manifest_rel_cannot_aim_teardown_outside() {
        let fixture = plain_anchor_fixture();
        let manifest = materialize_plain(&fixture, "tampered");
        let root = Path::new(&manifest.task_root);
        // A victim folder outside the task folder, with a sentinel.
        let victim = fixture._temp.path().join("victim");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("sentinel.txt"), "keep me\n").unwrap();

        let mut store = load_store(&fixture.store);
        let entry = store
            .folders
            .get_mut(&key_for(root))
            .expect("manifest recorded");
        let api = entry
            .members
            .iter_mut()
            .find(|member| member.task_rel == "api")
            .unwrap();
        api.task_rel = "../../victim".to_string();
        save_store(&fixture.store, &store).unwrap();

        let error = teardown_task_folder_at(&fixture.store, root).unwrap_err();
        assert!(error.contains("left untouched"), "{error}");
        assert_eq!(
            std::fs::read_to_string(victim.join("sentinel.txt")).unwrap(),
            "keep me\n",
            "outside folder untouched"
        );
        // The tampered member's branch was not pruned either: its
        // teardown was refused wholesale.
        assert!(branch_exists(&fixture.api, "tampered"));
        // Other members still tore down.
        assert!(!root.join("web").exists());
    }

    /// A plain folder with no repositories inside has nothing for "Other
    /// repositories…" to list, so the creation card offers Initialize Git
    /// instead of an empty repository menu.
    #[test]
    fn creation_repositories_plain_folder_is_empty() {
        let temp = tempfile::tempdir().unwrap();
        let plain = temp.path().canonicalize().unwrap().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(plain.join("notes.txt"), "x").unwrap();
        assert!(creation_repositories(&plain).is_empty());
    }

    /// The creation overlay against a real anchor: a plain folder holding
    /// two repositories, never saved as a project. Its repositories are
    /// listed, each reads as its own checkout, and one with no remote
    /// offers Publish repository; with a member dirty, Commit comes first.
    #[test]
    fn creation_overlay_lists_and_reads_anchor_members() {
        use crate::workspace::creation_repos::{quick_action, read_status, QuickKind, RepoGitOp};
        let temp = tempfile::tempdir().unwrap();
        let anchor = temp.path().canonicalize().unwrap().join("anchor");
        let api = init_repo(&anchor.join("api"), "a.txt", "a");
        let web = init_repo(&anchor.join("web"), "w.txt", "w");
        std::fs::write(anchor.join("AGENTS.md"), "x").unwrap();

        let repositories = creation_repositories(&anchor);
        let paths: Vec<_> = repositories
            .iter()
            .map(|m| PathBuf::from(&m.source_path))
            .collect();
        assert_eq!(paths, vec![api.clone(), web.clone()]);
        assert!(repositories.iter().all(|m| m.kind.is_git()));
        assert!(is_task_folder_project(&anchor, &repositories));

        let status = read_status(&api, false);
        assert!(status.is_repo && status.has_commits && !status.has_remote);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(quick_action(&status).kind, QuickKind::Publish);

        std::fs::write(web.join("w.txt"), "changed\nlines\n").unwrap();
        let dirty = read_status(&web, false);
        assert_eq!(dirty.changed_files, 1);
        assert!(dirty.added >= 1);
        assert_eq!(quick_action(&dirty).kind, QuickKind::Run(RepoGitOp::Commit));
    }
}
