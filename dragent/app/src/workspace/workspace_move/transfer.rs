//! Moving a workspace checkout to another machine, without ever touching
//! the shared remote or the source checkout.
//!
//! The committed work travels as a git bundle (`git bundle create -`) of
//! the branch since its merge-base with the branch it came from (a full
//! bundle when the destination lacks that base, or when an incremental
//! unbundle fails). Uncommitted work — staged, unstaged and untracked —
//! travels as a binary patch made against a temporary index
//! (`GIT_INDEX_FILE` + `git add -A` + `git diff --cached --binary HEAD`),
//! so the real index, `HEAD` and every file at the source stay exactly
//! as they were. Nothing is committed on the person's behalf.
//!
//! Bytes move only over the existing host connections: git runs through
//! [`crate::git_cmd::GitCommand`] (this computer's host locally, the
//! machine's host over SSH remotely), so a bundle created on one machine
//! is piped back as stdout bytes and unbundled (`git bundle unbundle -`)
//! through stdin on the destination. Dragent's server never sees them.
//!
//! Every function here blocks (git processes, host RPCs, disk), so
//! callers run them via `tokio::task::spawn_blocking`, never on the UI
//! thread. Paths are display paths: a local path, or a machine's
//! stand-in path (see [`crate::remote_fs`]); `GitCommand` routes stand-in
//! paths to the machine itself.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Output;

use super::super::project_naming::{worktree_dir, worktree_main_checkout_blocking};
use crate::git_cmd::GitCommand;

/// What the move dialog needs to know about the source checkout.
#[derive(Clone, Debug)]
pub struct SourceInfo {
    pub branch: String,
    pub head: String,
    pub origin: Option<String>,
    /// Staged, unstaged or untracked changes (ignored files excluded,
    /// matching what the patch carries).
    pub dirty: bool,
}

/// A move ready to execute. Roots are display paths (see module docs).
#[derive(Clone, Debug)]
pub struct MovePlan {
    pub source_root: PathBuf,
    pub dest_project_root: PathBuf,
    pub source_label: String,
    pub dest_label: String,
}

/// Where the moved workspace landed.
#[derive(Clone, Debug)]
pub struct MoveOutcome {
    pub dest_worktree: PathBuf,
    pub branch: String,
    pub head: String,
    pub dest_project_root: PathBuf,
}

fn git(root: &Path, args: &[&str]) -> Result<Output, String> {
    GitCommand::new()
        .args(args.iter().copied())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-run-git", "Could not run git: {error}", &[("error", &error.to_string())]))
}

fn git_env(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<Output, String> {
    let mut command = GitCommand::new();
    command
        .args(args.iter().copied())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0");
    for (key, value) in env {
        command.env(key, value);
    }
    command
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-run-git", "Could not run git: {error}", &[("error", &error.to_string())]))
}

fn git_stdin(root: &Path, args: &[&str], input: &[u8]) -> Result<Output, String> {
    GitCommand::new()
        .args(args.iter().copied())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output_with_stdin(input)
        .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-run-git", "Could not run git: {error}", &[("error", &error.to_string())]))
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn stderr_text(output: &Output) -> String {
    let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if message.is_empty() {
        format!("git failed (exit {:?})", output.status.code())
    } else {
        message
    }
}

fn ok_text(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = git(root, args)?;
    if output.status.success() {
        Ok(text(&output))
    } else {
        Err(stderr_text(&output))
    }
}

/// The branch `root` is on, its HEAD commit, its `origin` URL and
/// whether it carries uncommitted work. Blocking.
pub fn inspect_source(root: &Path) -> Result<SourceInfo, String> {
    let branch_output = git(root, &["symbolic-ref", "--short", "HEAD"])?;
    if !branch_output.status.success() {
        return Err(
            crate::i18n::translate("workspace.workspace_move.detached-commit", "This workspace is on a detached commit, not a branch. Move is only available for a workspace on a branch."),
        );
    }
    let branch = text(&branch_output);
    if branch.is_empty() {
        return Err(crate::i18n::translate("workspace.workspace_move.not-on-a-branch", "This workspace is not on a branch."));
    }
    let head_output = git(root, &["rev-parse", "HEAD"])?;
    if !head_output.status.success() {
        return Err(
            crate::i18n::translate("workspace.workspace_move.no-commits-yet", "This workspace has no commits yet, so there is no branch to move. Make a first commit, then move it."),
        );
    }
    let head = text(&head_output);
    let origin = git(root, &["remote", "get-url", "origin"])
        .ok()
        .filter(|output| output.status.success())
        .map(|output| text(&output))
        .filter(|url| !url.is_empty());
    let status = git(root, &["status", "--porcelain", "--untracked-files=normal"])?;
    if !status.status.success() {
        return Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-read-git-status", "Could not read this workspace's git status: {error}", &[("error", &stderr_text(&status))]));
    }
    Ok(SourceInfo {
        branch,
        head,
        origin,
        dirty: !status.stdout.is_empty(),
    })
}

/// Whether two remote URLs name the same repository: identical text, or
/// the same canonical host/path key (scheme, user, port, `.git` suffix
/// and case differences ignored).
pub fn remote_urls_match(left: &str, right: &str) -> bool {
    let left = left.trim();
    let right = right.trim();
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return true;
    }
    match (
        dragent_tasks::project_key(left),
        dragent_tasks::project_key(right),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The main checkout behind a candidate folder (itself when it already
/// is the main checkout), as a display path.
fn main_checkout_display(top: &Path) -> PathBuf {
    worktree_main_checkout_blocking(top).unwrap_or_else(|| top.to_path_buf())
}

fn git_toplevel(candidate: &Path) -> Option<PathBuf> {
    let output = git(candidate, &["rev-parse", "--show-toplevel"]).ok()?;
    if !output.status.success() {
        return None;
    }
    let root = text(&output);
    (!root.is_empty()).then(|| PathBuf::from(root))
}

fn origin_of(root: &Path) -> Option<String> {
    let output = git(root, &["remote", "get-url", "origin"]).ok()?;
    output
        .status
        .success()
        .then(|| text(&output))
        .filter(|url| !url.is_empty())
}

/// Find, among `candidates`, a checkout of the same repository as the
/// source (matched by `origin` remote URL): returns its main checkout
/// as a display path. Blocking: runs git in each candidate, on its own
/// machine when the candidate is a stand-in path.
pub fn find_matching_project(
    candidates: &[PathBuf],
    source_origin: Option<&str>,
) -> Option<PathBuf> {
    let source_origin = source_origin?;
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for candidate in candidates {
        let Some(top) = git_toplevel(candidate) else {
            continue;
        };
        let Some(origin) = origin_of(&top) else {
            continue;
        };
        if !remote_urls_match(source_origin, &origin) {
            continue;
        }
        let main = main_checkout_display(&top);
        if seen.insert(main.clone()) {
            return Some(main);
        }
    }
    None
}

/// Validate a folder the person picked as the destination project:
/// it must be a git checkout of the same repository as the source.
/// Returns its main checkout as a display path. Blocking.
pub fn validate_destination_folder(
    chosen: &Path,
    source_origin: Option<&str>,
) -> Result<PathBuf, String> {
    let Some(top) = git_toplevel(chosen) else {
        return Err(crate::i18n::translate("workspace.workspace_move.folder-not-a-repo", "That folder isn't a Git repository."));
    };
    if let Some(source_origin) = source_origin {
        match origin_of(&top) {
            None => {
                return Err(
                    crate::i18n::translate("workspace.workspace_move.folder-no-origin", "That folder has no origin remote, so it can't be matched to this workspace's repository. Choose a checkout of the same repository."),
                );
            }
            Some(origin) if !remote_urls_match(source_origin, &origin) => {
                return Err(crate::i18n::translate_fmt("workspace.workspace_move.folder-different-repo", "That folder is a different repository (its origin is {origin}, and this workspace's is {source_origin}). Choose a checkout of the same repository.", &[("origin", origin.as_str()), ("source_origin", source_origin)]));
            }
            _ => {}
        }
    }
    Ok(main_checkout_display(&top))
}

/// The merge-base of `head` with the branch it most likely came from
/// (its upstream, then the remote's default branch, then the usual
/// base names), when that base is not `head` itself.
fn base_commit(root: &Path, branch: &str, head: &str) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(upstream) = ok_text(
        root,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            &format!("{branch}@{{upstream}}"),
        ],
    ) {
        if !upstream.is_empty() {
            candidates.push(upstream);
        }
    }
    for name in [
        "origin/HEAD",
        "main",
        "master",
        "develop",
        "origin/main",
        "origin/master",
        "origin/develop",
    ] {
        candidates.push(name.to_string());
    }
    for candidate in candidates {
        if candidate == branch {
            continue;
        }
        let verified = git(
            root,
            &["rev-parse", "--verify", &format!("{candidate}^{{commit}}")],
        )
        .ok()
        .is_some_and(|output| output.status.success());
        if !verified {
            continue;
        }
        let Ok(base) = ok_text(root, &["merge-base", head, &candidate]) else {
            continue;
        };
        if !base.is_empty() && base != head {
            return Some(base);
        }
    }
    None
}

fn dest_has_commit(dest_project_root: &Path, commit: &str) -> bool {
    git(
        dest_project_root,
        &["cat-file", "-e", &format!("{commit}^{{commit}}")],
    )
    .is_ok_and(|output| output.status.success())
}

/// A bundle of `branch`'s commits: since `since` when given (which then
/// becomes a prerequisite), else the branch's full history. Bytes come
/// back on stdout; nothing is written at the source. Blocking.
fn make_bundle(root: &Path, branch: &str, since: Option<&str>) -> Result<Vec<u8>, String> {
    let reference = format!("refs/heads/{branch}");
    let exclusion = since.map(|base| format!("^{base}"));
    let mut args: Vec<&str> = vec!["bundle", "create", "-"];
    if let Some(exclusion) = &exclusion {
        args.push(exclusion.as_str());
    }
    args.push(reference.as_str());
    let output = git(root, &args)?;
    if !output.status.success() {
        return Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-bundle", "Could not bundle this workspace's commits: {error}", &[("error", &stderr_text(&output))]));
    }
    if output.stdout.is_empty() {
        return Err(crate::i18n::translate("workspace.workspace_move.git-wrote-no-bundle", "Could not bundle this workspace's commits: git wrote no bundle."));
    }
    Ok(output.stdout)
}

/// The temporary index for the uncommitted patch: an env value git
/// understands on the source host, and the display path to clean up.
/// Locally both are the same temp file; on a machine the env value is
/// the machine's own `/tmp` path (env values are not stand-in
/// translated) while cleanup goes through the stand-in.
fn temp_index_for(root: &Path) -> (String, PathBuf) {
    let unique = uuid::Uuid::new_v4().to_string();
    match crate::remote_fs::resolve(root) {
        Some(remote) => {
            let real = format!("/tmp/dragent-move-{unique}.index");
            let display = crate::remote_fs::alias(&remote.machine_id, &real);
            (real, display)
        }
        None => {
            let path = std::env::temp_dir().join(format!("dragent-move-{unique}.index"));
            (path.to_string_lossy().into_owned(), path)
        }
    }
}

fn remove_host_file(display: &Path) {
    if crate::remote_fs::is_remote(display) {
        let _ = crate::remote_fs::remove(display);
        let lock = display.with_extension("index.lock");
        let _ = crate::remote_fs::remove(&lock);
    } else {
        let _ = std::fs::remove_file(display);
        let lock = PathBuf::from(format!("{}.lock", display.display()));
        let _ = std::fs::remove_file(lock);
    }
}

/// The uncommitted patch: every staged, unstaged and untracked change
/// against HEAD, produced through a temporary index so the real index
/// and working tree at the source are untouched (no `git stash`).
/// Empty when the checkout is clean. Blocking.
fn make_uncommitted_patch(root: &Path, head: &str) -> Result<Vec<u8>, String> {
    let (index_env, index_display) = temp_index_for(root);
    let result = (|| {
        let added = git_env(root, &["add", "-A"], &[("GIT_INDEX_FILE", &index_env)])?;
        if !added.status.success() {
            return Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-pack-uncommitted", "Could not pack the uncommitted changes: {error}", &[("error", &stderr_text(&added))]));
        }
        let diff = git_env(
            root,
            &["diff", "--cached", "--binary", head],
            &[("GIT_INDEX_FILE", &index_env)],
        )?;
        if !diff.status.success() {
            return Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-pack-uncommitted", "Could not pack the uncommitted changes: {error}", &[("error", &stderr_text(&diff))]));
        }
        Ok(diff.stdout)
    })();
    remove_host_file(&index_display);
    result
}

/// Unbundle into the destination repository (objects only; no ref is
/// created). Blocking.
fn unbundle_at(dest_project_root: &Path, bundle: &[u8]) -> Result<(), String> {
    let output = git_stdin(dest_project_root, &["bundle", "unbundle", "-"], bundle)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-unpack", "The destination could not unpack the transferred commits: {error}", &[("error", &stderr_text(&output))]))
    }
}

/// `(path, head)` of the worktree `branch` is checked out in, when it
/// is checked out anywhere in this repository.
fn checked_out_worktree(
    dest_project_root: &Path,
    branch: &str,
) -> Result<Option<(PathBuf, String)>, String> {
    let output = git(dest_project_root, &["worktree", "list", "--porcelain"])?;
    if !output.status.success() {
        return Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-list-worktrees", "Could not list the destination's worktrees: {error}", &[("error", &stderr_text(&output))]));
    }
    let wanted = format!("branch refs/heads/{branch}");
    let mut path: Option<PathBuf> = None;
    let mut head = String::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(found) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(found));
            head = String::new();
        } else if let Some(found) = line.strip_prefix("HEAD ") {
            head = found.trim().to_string();
        } else if line == wanted {
            return Ok(path.map(|path| (path, head)));
        }
    }
    Ok(None)
}

fn branch_commit(dest_project_root: &Path, branch: &str) -> Option<String> {
    let output = git(
        dest_project_root,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
    )
    .ok()?;
    output
        .status
        .success()
        .then(|| text(&output))
        .filter(|value| !value.is_empty())
}

fn is_ancestor(dest_project_root: &Path, old: &str, new: &str) -> bool {
    git(
        dest_project_root,
        &["merge-base", "--is-ancestor", old, new],
    )
    .is_ok_and(|output| output.status.success())
}

fn set_branch_ref(dest_project_root: &Path, branch: &str, commit: &str) -> Result<(), String> {
    let output = git(
        dest_project_root,
        &["update-ref", &format!("refs/heads/{branch}"), commit],
    )?;
    if output.status.success() {
        Ok(())
    } else {
        Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-branch", "Could not create branch {branch} on the destination: {error}", &[("branch", branch), ("error", &stderr_text(&output))]))
    }
}

fn delete_branch_ref(dest_project_root: &Path, branch: &str) {
    let _ = git(
        dest_project_root,
        &["update-ref", "-d", &format!("refs/heads/{branch}")],
    );
}

fn create_parent_dir(path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    if crate::remote_fs::is_remote(parent) {
        crate::remote_fs::create_dir_all(parent)
    } else {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())
    }
    .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-folder", "Could not create the worktree folder: {error}", &[("error", &error.to_string())]))
}

/// Point the destination branch at the transferred head, add its
/// worktree (same branch name), and apply the uncommitted patch.
/// On any failure after the branch ref moved, the destination branch
/// is restored and the new worktree removed — the source is never in
/// scope here. Blocking.
fn materialise_worktree(
    dest_project_root: &Path,
    branch: &str,
    head: &str,
    patch: &[u8],
    dest_label: &str,
    progress: &dyn Fn(&str),
) -> Result<PathBuf, String> {
    progress(&crate::i18n::translate("workspace.workspace_move.creating-workspace-destination", "Creating the workspace on the destination…"));
    if let Some((path, _)) = checked_out_worktree(dest_project_root, branch)? {
        return Err(crate::i18n::translate_fmt("workspace.workspace_move.branch-already-checked-out", "Branch {branch} is already checked out on {dest} at {path}. Close that workspace there, or move this workspace to a different branch name first.", &[("branch", branch), ("dest", dest_label), ("path", &path.display().to_string())]));
    }

    // Branch ref: create, keep, or fast-forward — never rewind or
    // overwrite a branch that has commits the transfer does not.
    let previous = branch_commit(dest_project_root, branch);
    let mut created_branch = false;
    let mut moved_branch_from: Option<String> = None;
    match &previous {
        Some(current) if current == head => {}
        Some(current) if is_ancestor(dest_project_root, current, head) => {
            set_branch_ref(dest_project_root, branch, head)?;
            moved_branch_from = Some(current.clone());
        }
        Some(current) => {
            return Err(crate::i18n::translate_fmt("workspace.workspace_move.branch-exists-different-commit", "Branch {branch} already exists on {dest} at a different commit ({current}), and the transferred work ({head}) does not include it. Nothing was changed there.", &[("branch", branch), ("dest", dest_label), ("current", current.as_str()), ("head", head)]));
        }
        None => {
            set_branch_ref(dest_project_root, branch, head)?;
            created_branch = true;
        }
    }
    let rollback_branch = |dest_project_root: &Path| {
        if created_branch {
            delete_branch_ref(dest_project_root, branch);
        } else if let Some(previous) = &moved_branch_from {
            let _ = git(
                dest_project_root,
                &[
                    "update-ref",
                    &format!("refs/heads/{branch}"),
                    previous.as_str(),
                ],
            );
        }
    };

    let mut worktree: Option<PathBuf> = None;
    let mut last_error = String::new();
    for number in 1..100usize {
        let dir_branch = if number == 1 {
            branch.to_string()
        } else {
            format!("{branch}-{number}")
        };
        let path = worktree_dir(dest_project_root, &dir_branch);
        if crate::remote_fs::path_exists(&path) {
            continue;
        }
        create_parent_dir(&path).map_err(|error| {
            rollback_branch(dest_project_root);
            error
        })?;
        let output = GitCommand::new()
            .args(["worktree", "add", "--"])
            .arg(&path)
            .arg(branch)
            .current_dir(dest_project_root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-worktree", "Could not create the worktree: {error}", &[("error", &error.to_string())]))?;
        if output.status.success() {
            worktree = Some(path);
            break;
        }
        last_error = stderr_text(&output);
        if !last_error.contains("already exists") {
            break;
        }
    }
    let Some(worktree) = worktree else {
        rollback_branch(dest_project_root);
        return Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-worktree-on", "Could not create the worktree on {dest}: {error}", &[("dest", dest_label), ("error", last_error.as_str())]));
    };
    crate::remote_fs::ensure_stand_in(&worktree);

    if !patch.is_empty() {
        progress(&crate::i18n::translate("workspace.workspace_move.applying-uncommitted", "Applying the uncommitted changes…"));
        let output = git_stdin(&worktree, &["apply", "--binary"], patch)?;
        if !output.status.success() {
            let error = crate::i18n::translate_fmt("workspace.workspace_move.uncommitted-not-applied", "The uncommitted changes could not be applied on {dest}: {error}", &[("dest", dest_label), ("error", &stderr_text(&output))]);
            let removed = GitCommand::new()
                .args(["worktree", "remove", "--force", "--"])
                .arg(&worktree)
                .current_dir(dest_project_root)
                .output()
                .is_ok_and(|output| output.status.success());
            if !removed {
                if crate::remote_fs::is_remote(&worktree) {
                    let _ = crate::remote_fs::remove(&worktree);
                } else {
                    let _ = std::fs::remove_dir_all(&worktree);
                }
                let _ = git(dest_project_root, &["worktree", "prune"]);
            }
            rollback_branch(dest_project_root);
            return Err(error);
        }
    }

    // A remote destination project joins the saved registry, so it
    // reopens like any other saved machine project.
    if let Some(remote) = crate::remote_fs::resolve(dest_project_root) {
        let machine_id = remote.machine_id.clone();
        let root = remote.path.clone();
        let registered = dragent_host::machine_registry::MachineRegistry::update_at(
            &dragent_host::machine_registry::MachineRegistry::path(),
            |registry| registry.add_project(&machine_id, root),
        );
        if let Err(error) = registered {
            log::warn!("[workspace-move] could not save the destination project: {error}");
        }
    }
    Ok(worktree)
}

/// Move the workspace: pack at the source, transfer in memory over the
/// host connections, unpack and check out at the destination. The
/// source is only read. Blocking; call from `spawn_blocking`.
pub fn execute_move(plan: &MovePlan, progress: &dyn Fn(&str)) -> Result<MoveOutcome, String> {
    progress(&crate::i18n::translate_fmt("workspace.workspace_move.reading-source", "Reading {source}…", &[("source", plan.source_label.as_str())]));
    let source = inspect_source(&plan.source_root)?;
    let branch = source.branch.clone();
    let head = source.head.clone();

    progress(&crate::i18n::translate("workspace.workspace_move.packing-uncommitted", "Packing the uncommitted changes…"));
    let patch = make_uncommitted_patch(&plan.source_root, &head)?;

    progress(&crate::i18n::translate("workspace.workspace_move.bundling-committed", "Bundling the committed work…"));
    let since = base_commit(&plan.source_root, &branch, &head)
        .filter(|base| dest_has_commit(&plan.dest_project_root, base));
    let bundle = make_bundle(&plan.source_root, &branch, since.as_deref())?;

    progress(&crate::i18n::translate_fmt("workspace.workspace_move.sending-to", "Sending to {dest}…", &[("dest", plan.dest_label.as_str())]));
    if let Err(error) = unbundle_at(&plan.dest_project_root, &bundle) {
        if since.is_none() {
            return Err(error);
        }
        // The destination lacks the incremental base after all: retry
        // once with the branch's full history. Nothing has been
        // created at the destination yet beyond imported objects.
        progress(&crate::i18n::translate("workspace.workspace_move.retrying-full-history", "Retrying with the full history…"));
        let full = make_bundle(&plan.source_root, &branch, None)?;
        unbundle_at(&plan.dest_project_root, &full)
            .map_err(|retry| crate::i18n::translate_fmt("workspace.workspace_move.retry-also-failed", "{error} (retry also failed: {retry})", &[("error", error.as_str()), ("retry", retry.as_str())]))?;
    }
    let object = git(&plan.dest_project_root, &["cat-file", "-t", &head])?;
    if !object.status.success() || text(&object) != "commit" {
        return Err(crate::i18n::translate_fmt("workspace.workspace_move.commits-didnt-arrive", "The transferred commits didn't arrive intact on {dest} (missing {head}).", &[("dest", plan.dest_label.as_str()), ("head", head.as_str())]));
    }

    let dest_worktree = materialise_worktree(
        &plan.dest_project_root,
        &branch,
        &head,
        &patch,
        &plan.dest_label,
        progress,
    )?;
    progress(&crate::i18n::translate("workspace.workspace_move.finishing", "Finishing…"));
    Ok(MoveOutcome {
        dest_worktree,
        branch,
        head,
        dest_project_root: plan.dest_project_root.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn run(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn init_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        run(dir, &["init", "-q", "--initial-branch=main"]);
        run(dir, &["config", "user.email", "move-test@example.invalid"]);
        run(dir, &["config", "user.name", "Move Test"]);
    }

    fn commit_file(dir: &Path, name: &str, content: &str, message: &str) {
        std::fs::write(dir.join(name), content).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-qm", message]);
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dragent-move-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Remove a moved worktree from wherever the managed worktrees
    /// root put it, so tests leave nothing behind.
    fn remove_moved_worktree(dest_project: &Path, worktree: &Path) {
        let removed = GitCommand::new()
            .args(["worktree", "remove", "--force", "--"])
            .arg(worktree)
            .current_dir(dest_project)
            .output()
            .is_ok_and(|output| output.status.success());
        if !removed && worktree.exists() {
            let _ = std::fs::remove_dir_all(worktree);
            let _ = git(dest_project, &["worktree", "prune"]);
        }
    }

    #[test]
    fn remote_urls_match_across_spellings() {
        assert!(remote_urls_match(
            "git@github.com:Acme/App.git",
            "https://github.com/acme/app"
        ));
        assert!(remote_urls_match(
            "ssh://git@github.com:2222/acme/app.git",
            "git@github.com:acme/app"
        ));
        assert!(remote_urls_match(
            "https://github.com/acme/app/",
            "https://github.com/acme/app.git/"
        ));
        assert!(!remote_urls_match(
            "git@github.com:acme/app.git",
            "git@github.com:acme/other.git"
        ));
        assert!(!remote_urls_match("", "git@github.com:acme/app.git"));
        assert!(!remote_urls_match("/srv/app", "/elsewhere/app"));
        assert!(remote_urls_match("/srv/app", "/srv/app"));
    }

    #[test]
    fn local_to_local_move_carries_commits_and_uncommitted_work() {
        let temp = temp_root("local");
        // Origin: main, then a feature branch with its own commit.
        let origin = temp.join("origin-repo");
        init_repo(&origin);
        commit_file(&origin, "file.txt", "base\n", "base");
        run(&origin, &["checkout", "-qb", "feature/move-me"]);
        commit_file(&origin, "file.txt", "feature\n", "feature work");
        let head = run(&origin, &["rev-parse", "HEAD"]);

        // Source clone standing in for the source machine, checked out
        // on the feature branch with uncommitted work.
        let source = temp.join("source-clone");
        run(
            &temp,
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                source.to_str().unwrap(),
            ],
        );
        run(
            &source,
            &["config", "user.email", "move-test@example.invalid"],
        );
        run(&source, &["config", "user.name", "Move Test"]);
        run(&source, &["checkout", "-q", "feature/move-me"]);
        std::fs::write(source.join("file.txt"), "feature + edits\n").unwrap();
        std::fs::write(source.join("notes.bin"), [0u8, 1, 2, 250]).unwrap();
        run(
            &source,
            &["remote", "set-url", "origin", "git@github.com:acme/app.git"],
        );

        // Destination clone standing in for the destination machine.
        let dest = temp.join(format!(
            "dest-clone-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        run(
            &temp,
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                dest.to_str().unwrap(),
            ],
        );
        run(
            &dest,
            &["config", "user.email", "move-test@example.invalid"],
        );
        run(&dest, &["config", "user.name", "Move Test"]);
        run(
            &dest,
            &["remote", "set-url", "origin", "git@github.com:acme/app.git"],
        );
        // The clone checked out the origin's branch (the feature); a
        // real destination machine sits on its own branch with the
        // feature present only as a remote ref. Put it on main and
        // drop the local feature branch so the move creates it.
        run(&dest, &["checkout", "-q", "-B", "main", "origin/main"]);
        run(&dest, &["branch", "-D", "feature/move-me"]);

        let source_info = inspect_source(&source).unwrap();
        assert_eq!(source_info.branch, "feature/move-me");
        assert_eq!(source_info.head, head);
        assert!(source_info.dirty);
        assert_eq!(
            find_matching_project(
                &[origin.clone(), dest.clone()],
                source_info.origin.as_deref()
            ),
            Some(dest.canonicalize().unwrap()),
            "the matching checkout is found by remote URL, skipping the origin itself"
        );

        let before_status = run(&source, &["status", "--porcelain"]);
        let before_index = run(&source, &["diff", "--cached", "--name-only"]);
        let plan = MovePlan {
            source_root: source.clone(),
            dest_project_root: dest.clone(),
            source_label: "source".into(),
            dest_label: "destination".into(),
        };
        let steps = std::cell::RefCell::new(Vec::<String>::new());
        let outcome = execute_move(&plan, &|step: &str| {
            steps.borrow_mut().push(step.to_string())
        })
        .expect("move succeeds");
        assert!(!steps.borrow().is_empty());
        assert_eq!(outcome.branch, "feature/move-me");
        assert_eq!(outcome.head, head);
        assert_eq!(
            std::fs::read_to_string(outcome.dest_worktree.join("file.txt")).unwrap(),
            "feature + edits\n"
        );
        assert_eq!(
            std::fs::read(outcome.dest_worktree.join("notes.bin")).unwrap(),
            vec![0u8, 1, 2, 250]
        );
        assert_eq!(run(&outcome.dest_worktree, &["rev-parse", "HEAD"]), head);
        assert_eq!(
            run(&outcome.dest_worktree, &["branch", "--show-current"]),
            "feature/move-me"
        );
        let dest_status = run(&outcome.dest_worktree, &["status", "--porcelain"]);
        assert!(
            dest_status.contains("file.txt"),
            "edits carried: {dest_status}"
        );
        assert!(
            dest_status.contains("notes.bin"),
            "untracked carried: {dest_status}"
        );

        // The source is untouched: same HEAD, status and real index.
        assert_eq!(run(&source, &["rev-parse", "HEAD"]), head);
        assert_eq!(run(&source, &["status", "--porcelain"]), before_status);
        assert_eq!(
            run(&source, &["diff", "--cached", "--name-only"]),
            before_index
        );
        assert_eq!(
            std::fs::read_to_string(source.join("file.txt")).unwrap(),
            "feature + edits\n"
        );

        remove_moved_worktree(&dest, &outcome.dest_worktree);
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_conflicting_destination_branch_fails_without_touching_the_source() {
        let temp = temp_root("conflict");
        let origin = temp.join(format!("origin-{}", uuid::Uuid::new_v4()));
        init_repo(&origin);
        commit_file(&origin, "file.txt", "base\n", "base");
        run(&origin, &["checkout", "-qb", "feature/move-me"]);
        commit_file(&origin, "file.txt", "feature\n", "feature work");

        let source = temp.join("source-clone");
        run(
            &temp,
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                source.to_str().unwrap(),
            ],
        );
        run(&source, &["checkout", "-q", "feature/move-me"]);
        std::fs::write(source.join("file.txt"), "source edits\n").unwrap();

        // Destination: the same branch at a divergent commit.
        let dest = temp.join(format!(
            "dest-clone-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        run(
            &temp,
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                dest.to_str().unwrap(),
            ],
        );
        run(
            &dest,
            &["config", "user.email", "move-test@example.invalid"],
        );
        run(&dest, &["config", "user.name", "Move Test"]);
        run(&dest, &["checkout", "-q", "feature/move-me"]);
        commit_file(&dest, "file.txt", "divergent\n", "divergent work");
        let dest_head = run(&dest, &["rev-parse", "HEAD"]);
        run(&dest, &["checkout", "-q", "main"]);

        let before_status = run(&source, &["status", "--porcelain"]);
        let before_head = run(&source, &["rev-parse", "HEAD"]);
        let plan = MovePlan {
            source_root: source.clone(),
            dest_project_root: dest.clone(),
            source_label: "source".into(),
            dest_label: "destination".into(),
        };
        let error = execute_move(&plan, &|_| {}).expect_err("conflicting branch must fail");
        assert!(error.contains("different commit"), "{error}");
        assert_eq!(run(&source, &["rev-parse", "HEAD"]), before_head);
        assert_eq!(run(&source, &["status", "--porcelain"]), before_status);
        assert_eq!(
            std::fs::read_to_string(source.join("file.txt")).unwrap(),
            "source edits\n"
        );
        // The destination branch was not rewound, and no worktree appeared.
        assert_eq!(run(&dest, &["rev-parse", "feature/move-me"]), dest_head);
        let list = run(&dest, &["worktree", "list", "--porcelain"]);
        assert_eq!(
            list.matches("feature/move-me").count(),
            0,
            "no moved worktree: {list}"
        );
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn an_incremental_bundle_needs_its_base_but_a_full_bundle_does_not() {
        let temp = temp_root("bundle");
        let origin = temp.join("origin-repo");
        init_repo(&origin);
        commit_file(&origin, "file.txt", "a\n", "a");
        // Destination clone made now: it will never see the base commit.
        let dest = temp.join("dest-clone");
        run(
            &temp,
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                dest.to_str().unwrap(),
            ],
        );
        commit_file(&origin, "file.txt", "b\n", "b");
        let base = run(&origin, &["rev-parse", "HEAD"]);
        run(&origin, &["checkout", "-qb", "feature/move-me"]);
        commit_file(&origin, "file.txt", "c\n", "c");
        let head = run(&origin, &["rev-parse", "HEAD"]);

        let incremental = make_bundle(&origin, "feature/move-me", Some(&base)).unwrap();
        assert!(
            unbundle_at(&dest, &incremental).is_err(),
            "the incremental bundle's prerequisite is missing at the destination"
        );
        let full = make_bundle(&origin, "feature/move-me", None).unwrap();
        unbundle_at(&dest, &full).unwrap();
        assert!(dest_has_commit(&dest, &head));
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_detached_source_is_refused_before_anything_moves() {
        let temp = temp_root("detached");
        let repo = temp.join("repo");
        init_repo(&repo);
        commit_file(&repo, "file.txt", "base\n", "base");
        commit_file(&repo, "file.txt", "next\n", "next");
        run(&repo, &["checkout", "-q", "HEAD~1"]);
        let error = inspect_source(&repo).expect_err("detached HEAD must be refused");
        assert!(error.contains("detached"), "{error}");
        let _ = std::fs::remove_dir_all(&temp);
    }
}
