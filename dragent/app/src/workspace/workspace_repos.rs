//! A running multi-repo workspace's repositories: the members of its task
//! folder (one worktree per repository, links for plain folders), or the
//! members of a multi-repo project opened at its anchor. The Environment
//! card lists them with their git state and pull requests, the Changes
//! column switches between them, and batch actions commit, push or open
//! pull requests across all of them at once.
//!
//! Everything here that runs git or `gh` blocks: callers run it off the
//! UI thread.

use std::path::{Path, PathBuf};

use super::creation_repos::{self, PrChecks, RepoGitOp, RepoStatus};

/// One repository (or plain folder) of the running workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkspaceRepo {
    /// Its folder inside the workspace (the worktree, not the original).
    pub root: PathBuf,
    /// The member's name (its original folder's name).
    pub name: String,
    pub is_git: bool,
}

impl WorkspaceRepo {
    pub(crate) fn key(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }
}

/// The workspace's repositories, or nothing for a single-repository
/// workspace (its one repository is the workspace itself).
pub(crate) fn workspace_repositories(root: &Path) -> Vec<WorkspaceRepo> {
    if let Some(manifest) = super::task_folder::manifest_for(root) {
        let task_root = PathBuf::from(&manifest.task_root);
        let repos: Vec<WorkspaceRepo> = manifest
            .members
            .iter()
            .filter_map(|member| {
                let path = if member.task_rel == "." {
                    task_root.clone()
                } else {
                    task_root.join(&member.task_rel)
                };
                if !path.exists() {
                    return None;
                }
                Some(WorkspaceRepo {
                    name: crate::settings::project_members::display_name_for(Path::new(
                        &member.source_path,
                    )),
                    is_git: member.kind == super::task_folder::MemberMaterializationKind::Worktree,
                    root: path,
                })
            })
            .collect();
        return if repos.len() > 1 { repos } else { Vec::new() };
    }
    let members = super::task_folder::creation_repositories(root);
    if !super::task_folder::is_task_folder_project(root, &members) {
        return Vec::new();
    }
    members
        .iter()
        // Remote members live behind stand-ins with no local folder for
        // children; keep them (the machine decides reachability).
        .filter(|member| {
            crate::remote_fs::is_remote(Path::new(&member.source_path))
                || Path::new(&member.source_path).exists()
        })
        .map(|member| WorkspaceRepo {
            root: PathBuf::from(&member.source_path),
            name: member.name(),
            is_git: member.kind.is_git(),
        })
        .collect()
}

/// The repository the Changes column shows by default: the workspace
/// itself when it is a repository, else its first git member.
pub(crate) fn default_changes_repo(root: &Path, repos: &[WorkspaceRepo]) -> Option<PathBuf> {
    if crate::console::dir_context::is_git_repo(root) {
        return None;
    }
    repos
        .iter()
        .find(|repo| repo.is_git)
        .map(|repo| repo.root.clone())
}

/// What a batch action does to every included repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchOp {
    Commit,
    CommitPush,
    Push,
    /// Push where needed, then open a pull request where none is open.
    CreatePrs,
}

impl BatchOp {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Commit => crate::i18n::intern_label(crate::i18n::translate("workspace.workspace_repos.commit-all", "Commit all")),
            Self::CommitPush => crate::i18n::intern_label(crate::i18n::translate("workspace.workspace_repos.commit-push-all", "Commit & push all")),
            Self::Push => crate::i18n::intern_label(crate::i18n::translate("workspace.workspace_repos.push-all", "Push all")),
            Self::CreatePrs => crate::i18n::intern_label(crate::i18n::translate("workspace.workspace_repos.create-missing-prs", "Create missing pull requests")),
        }
    }

    pub(crate) fn progress_label(self) -> &'static str {
        match self {
            Self::Commit => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.committing", "Committing…")),
            Self::CommitPush => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.committing-and-pushing", "Committing and pushing…")),
            Self::Push => crate::i18n::intern_label(crate::i18n::translate("workspace.header_menus.pushing", "Pushing…")),
            Self::CreatePrs => crate::i18n::intern_label(crate::i18n::translate("workspace.workspace_repos.creating-prs", "Creating pull requests…")),
        }
    }

    pub(crate) fn includes_commit(self) -> bool {
        matches!(self, Self::Commit | Self::CommitPush)
    }

    /// Whether a repository in `status` has anything for this action.
    pub(crate) fn applies_to(self, status: &RepoStatus) -> bool {
        if !status.is_repo || (!status.has_commits && !self.includes_commit()) {
            return false;
        }
        match self {
            Self::Commit => status.changed_files > 0,
            Self::CommitPush => {
                status.changed_files > 0
                    || status.has_remote
                        && status.branch.is_some()
                        && (status.ahead > 0 || !status.has_upstream)
            }
            Self::Push => {
                status.has_remote
                    && status.branch.is_some()
                    && (status.ahead > 0 || !status.has_upstream)
            }
            Self::CreatePrs => {
                status.has_remote
                    && status.branch.is_some()
                    && !status.is_default_branch
                    && status.pull_request.is_none()
            }
        }
    }
}

/// One repository's outcome in a batch.
#[derive(Clone, Debug)]
pub(crate) struct BatchOutcome {
    pub name: String,
    pub result: Result<String, String>,
}

/// Run `op` on one repository: commit / push with the shared git steps,
/// and for pull requests push first, then open one unless one is open.
pub(crate) fn run_batch_one(root: &Path, op: BatchOp, message: &str) -> Result<String, String> {
    match op {
        BatchOp::Commit => creation_repos::run_op(root, RepoGitOp::Commit, message),
        BatchOp::Push => creation_repos::run_op(root, RepoGitOp::Push, message),
        BatchOp::CommitPush => {
            let status = creation_repos::read_status(root, false);
            if status.changed_files > 0 {
                creation_repos::run_op(root, RepoGitOp::CommitPush, message)
            } else {
                creation_repos::run_op(root, RepoGitOp::Push, message)
            }
        }
        BatchOp::CreatePrs => {
            let status = creation_repos::read_status(root, false);
            if status.ahead > 0 || !status.has_upstream {
                creation_repos::run_op(root, RepoGitOp::Push, message)?;
            }
            if let Some(((number, _), _)) = creation_repos::open_pull_request(root) {
                return Ok(crate::i18n::translate_fmt("workspace.workspace_repos.pr-already-open", "#{number} already open", &[("number", &number.to_string())]));
            }
            #[cfg(not(target_family = "wasm"))]
            if let Some(result) = dragent_host::github::create_pull_request_from_head(root) {
                let url = result
                    .map_err(|error| crate::i18n::translate_fmt("workspace.action_review_git.could-not-create-pr", "Could not create the pull request: {error}", &[("error", &error.to_string())]))?;
                return Ok(if url.is_empty() {
                    crate::i18n::translate("workspace.action_review_git.pull-request-created", "Pull request created.")
                } else {
                    crate::i18n::translate_fmt("workspace.workspace_repos.opened-url", "Opened {url}", &[("url", url.as_str())])
                });
            }
            #[cfg(not(target_family = "wasm"))]
            {
                let output = super::action_review_git::run_gh(root, &["pr", "create", "--fill"])
                    .map_err(|error| {
                        if error.is_empty() {
                            crate::i18n::translate("workspace.workspace_repos.could-not-create-pr-gh", "Could not create the pull request. Check `gh auth status`.")
                        } else {
                            error
                        }
                    })?;
                Ok(super::action_review_git::pr_url_from_output(&output)
                    .map(|url| crate::i18n::translate_fmt("workspace.workspace_repos.opened-url", "Opened {url}", &[("url", url.as_str())]))
                    .unwrap_or_else(|| crate::i18n::translate("workspace.action_review_git.pull-request-created", "Pull request created.")))
            }
            #[cfg(target_family = "wasm")]
            {
                Err(crate::i18n::translate("workspace.workspace_repos.prs-desktop-app-only", "Pull requests are created from the desktop app."))
            }
        }
    }
}

/// One line for a finished batch: what succeeded, and the first failure.
pub(crate) fn batch_summary(op: BatchOp, outcomes: &[BatchOutcome]) -> String {
    if outcomes.is_empty() {
        return crate::i18n::translate("workspace.project_prompt.nothing-to-do-repositories", "Nothing to do in the chosen repositories.");
    }
    let done = outcomes.iter().filter(|o| o.result.is_ok()).count();
    let failed: Vec<&BatchOutcome> = outcomes.iter().filter(|o| o.result.is_err()).collect();
    let verb = match op {
        BatchOp::Commit => crate::i18n::translate("workspace.workspace_repos.verb-committed", "Committed"),
        BatchOp::CommitPush => crate::i18n::translate("workspace.workspace_repos.verb-committed-and-pushed", "Committed and pushed"),
        BatchOp::Push => crate::i18n::translate("workspace.workspace_repos.verb-pushed", "Pushed"),
        BatchOp::CreatePrs => crate::i18n::translate("workspace.workspace_repos.prs-ready", "Pull requests ready"),
    };
    let repos = |n: usize| {
        if n == 1 {
            crate::i18n::translate("workspace.environment_panel.one-repository", "1 repository")
        } else {
            crate::i18n::translate_fmt("workspace.environment_panel.repositories-count", "{count} repositories", &[("count", &n.to_string())])
        }
    };
    match failed.first() {
        None => format!("{verb}: {}.", repos(done)),
        Some(first) => format!(
            "{verb}: {} · {} failed ({}: {})",
            repos(done),
            failed.len(),
            first.name,
            first
                .result
                .as_ref()
                .err()
                .map(String::as_str)
                .unwrap_or("")
        ),
    }
}

/// Pull requests open across the repositories, and their checks.
pub(crate) struct PrRollup {
    pub open: usize,
    /// Git repositories that can have a pull request (have a remote).
    pub possible: usize,
    pub checks: Option<PrChecks>,
}

pub(crate) fn pr_rollup<'a>(statuses: impl IntoIterator<Item = &'a RepoStatus>) -> PrRollup {
    let mut open = 0;
    let mut possible = 0;
    let mut checks = Vec::new();
    for status in statuses {
        if !status.is_repo || !status.has_remote {
            continue;
        }
        possible += 1;
        if status.pull_request.is_some() {
            open += 1;
            if let Some(state) = status.checks {
                checks.push(state);
            }
        }
    }
    PrRollup {
        open,
        possible,
        checks: PrChecks::combine(checks),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(changed: usize, ahead: usize, upstream: bool, pr: bool) -> RepoStatus {
        RepoStatus {
            is_repo: true,
            branch: Some("feature".into()),
            has_commits: true,
            has_remote: true,
            has_upstream: upstream,
            ahead,
            changed_files: changed,
            pull_request: pr.then(|| (7, "https://example.invalid/pr/7".to_string())),
            ..RepoStatus::default()
        }
    }

    #[test]
    fn batch_ops_pick_only_repositories_with_work() {
        assert!(BatchOp::Commit.applies_to(&status(2, 0, true, false)));
        assert!(!BatchOp::Commit.applies_to(&status(0, 1, true, false)));
        assert!(BatchOp::Push.applies_to(&status(0, 1, true, false)));
        assert!(BatchOp::Push.applies_to(&status(0, 0, false, false)));
        assert!(!BatchOp::Push.applies_to(&status(0, 0, true, false)));
        assert!(BatchOp::CommitPush.applies_to(&status(1, 0, true, false)));
        assert!(BatchOp::CreatePrs.applies_to(&status(0, 0, true, false)));
        assert!(!BatchOp::CreatePrs.applies_to(&status(0, 0, true, true)));
        let mut default = status(0, 0, true, false);
        default.is_default_branch = true;
        assert!(!BatchOp::CreatePrs.applies_to(&default));
    }

    #[test]
    fn rollup_counts_open_pull_requests_and_worst_checks() {
        let mut a = status(0, 0, true, true);
        a.checks = Some(PrChecks::Passing);
        let mut b = status(0, 0, true, true);
        b.checks = Some(PrChecks::Running);
        let c = status(0, 0, true, false);
        let rollup = pr_rollup([&a, &b, &c]);
        assert_eq!((rollup.open, rollup.possible), (2, 3));
        assert_eq!(rollup.checks, Some(PrChecks::Running));
        b.checks = Some(PrChecks::Failing);
        assert_eq!(pr_rollup([&a, &b]).checks, Some(PrChecks::Failing));
    }

    #[test]
    fn checks_roll_up_from_gh_json() {
        let value: serde_json::Value = serde_json::from_str(
            r#"[{"status":"COMPLETED","conclusion":"SUCCESS"},{"state":"PENDING"}]"#,
        )
        .unwrap();
        assert_eq!(PrChecks::from_rollup(&value), Some(PrChecks::Running));
        let value: serde_json::Value = serde_json::from_str(
            r#"[{"status":"COMPLETED","conclusion":"FAILURE"},{"state":"SUCCESS"}]"#,
        )
        .unwrap();
        assert_eq!(PrChecks::from_rollup(&value), Some(PrChecks::Failing));
        assert_eq!(PrChecks::from_rollup(&serde_json::json!([])), None);
    }

    #[test]
    fn batch_summary_names_the_first_failure() {
        let outcomes = vec![
            BatchOutcome {
                name: "api".into(),
                result: Ok("Pushed.".into()),
            },
            BatchOutcome {
                name: "web".into(),
                result: Err("rejected".into()),
            },
        ];
        assert_eq!(
            batch_summary(BatchOp::Push, &outcomes),
            "Pushed: 1 repository · 1 failed (web: rejected)"
        );
    }
}
