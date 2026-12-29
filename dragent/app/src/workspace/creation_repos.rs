//! The creation overlay's repository sections: each repository's git
//! state, the one git action its row offers first (the "quick action"),
//! the action menu beside it, and publishing a repository that has no
//! remote yet.
//!
//! Everything here that touches git or a provider CLI blocks, so callers
//! run it off the UI thread.

use std::path::{Path, PathBuf};

#[allow(unused_imports)]
use crate::process_ext::NoWindow as _;

/// What git says about one repository, read locally (the open pull
/// request is the one part that asks the provider, and only for the
/// section that is unfolded).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RepoStatus {
    pub is_repo: bool,
    /// The checked-out branch; `None` on a detached HEAD.
    pub branch: Option<String>,
    /// HEAD points at a commit (false on a fresh `git init`).
    pub has_commits: bool,
    /// The repository has any remote to push to.
    pub has_remote: bool,
    pub has_upstream: bool,
    pub ahead: usize,
    pub behind: usize,
    /// Commits on this branch that the remote's default branch lacks.
    pub ahead_of_default: Option<usize>,
    /// This branch is the remote's default branch.
    pub is_default_branch: bool,
    pub changed_files: usize,
    pub added: usize,
    pub deleted: usize,
    /// The branch's open pull request: number and URL.
    pub pull_request: Option<(u64, String)>,
    /// Its checks, rolled up (read with the pull request).
    pub checks: Option<PrChecks>,
}

/// A pull request's checks, rolled up to the one state that matters most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrChecks {
    Passing,
    Running,
    Failing,
}

impl PrChecks {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Passing => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.checks-passing", "Checks passing")),
            Self::Running => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.checks-running", "Checks running")),
            Self::Failing => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.checks-failing", "Checks failing")),
        }
    }

    /// Several pull requests' checks as one: any failure wins, then any
    /// still running, then passing.
    pub(crate) fn combine(all: impl IntoIterator<Item = Self>) -> Option<Self> {
        let mut out = None;
        for checks in all {
            out = Some(match (out, checks) {
                (Some(Self::Failing), _) | (_, Self::Failing) => Self::Failing,
                (Some(Self::Running), _) | (_, Self::Running) => Self::Running,
                _ => Self::Passing,
            });
        }
        out
    }

    /// From `gh pr view --json statusCheckRollup`: check runs carry a
    /// `status`/`conclusion`, commit statuses a `state`.
    pub(crate) fn from_rollup(rollup: &serde_json::Value) -> Option<Self> {
        let items = rollup.as_array()?;
        let mut states = Vec::new();
        for item in items {
            let text = |key: &str| {
                item.get(key)
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_ascii_uppercase()
            };
            let state = text("state");
            let status = text("status");
            let conclusion = text("conclusion");
            let failing = matches!(
                conclusion.as_str(),
                "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
            ) || matches!(state.as_str(), "FAILURE" | "ERROR");
            let running = (!status.is_empty() && status != "COMPLETED")
                || matches!(state.as_str(), "PENDING" | "EXPECTED");
            states.push(if failing {
                Self::Failing
            } else if running {
                Self::Running
            } else {
                Self::Passing
            });
        }
        Self::combine(states)
    }
}

/// One git operation run against a single repository from its section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoGitOp {
    Commit,
    CommitPush,
    CommitPushPr,
    Push,
    /// Push (when needed) and open a pull request.
    CreatePr,
    Pull,
    /// Open the branch's existing pull request.
    ViewPr,
    InitGit,
}

impl RepoGitOp {
    pub fn includes_commit(self) -> bool {
        matches!(self, Self::Commit | Self::CommitPush | Self::CommitPushPr)
    }

    /// What the section shows while it runs.
    pub fn progress_label(self) -> &'static str {
        match self {
            Self::Commit => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.committing", "Committing…")),
            Self::CommitPush | Self::CommitPushPr => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.committing-and-pushing", "Committing and pushing…")),
            Self::Push => crate::i18n::intern_label(crate::i18n::translate("workspace.header_menus.pushing", "Pushing…")),
            Self::CreatePr => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.opening-pull-request", "Opening pull request…")),
            Self::Pull => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.pulling", "Pulling…")),
            Self::ViewPr => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.opening-pull-request", "Opening pull request…")),
            Self::InitGit => crate::i18n::intern_label(crate::i18n::translate("workspace.creation_repos.initializing", "Initializing…")),
        }
    }
}

/// What the primary half of a section's git row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum QuickKind {
    Run(RepoGitOp),
    /// Open the Publish repository dialog.
    Publish,
    /// Nothing to do: the label explains why (disabled).
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuickAction {
    pub label: String,
    pub kind: QuickKind,
    pub disabled: bool,
    pub hint: Option<String>,
}

impl QuickAction {
    fn run(label: &str, op: RepoGitOp) -> Self {
        Self {
            label: label.into(),
            kind: QuickKind::Run(op),
            disabled: false,
            hint: None,
        }
    }

    fn hint(label: &str, hint: &str) -> Self {
        Self {
            label: label.into(),
            kind: QuickKind::Hint,
            disabled: true,
            hint: Some(hint.into()),
        }
    }
}

/// The single most useful next step for a repository, in priority order:
/// uncommitted work first, then a repository with nowhere to push
/// (publish it), then syncing with its upstream, then the pull request.
pub(crate) fn quick_action(status: &RepoStatus) -> QuickAction {
    if !status.is_repo {
        return QuickAction::run(&crate::i18n::translate("workspace.project_prompt.initialize-git", "Initialize Git"), RepoGitOp::InitGit);
    }
    if status.branch.is_none() {
        return QuickAction::hint(
            &crate::i18n::translate("terminal.git.commit", "Commit"),
            &crate::i18n::translate("workspace.creation_repos.checkout-branch-first", "Check out a branch before pushing or opening a pull request."),
        );
    }
    let open_pr = status.pull_request.is_some();
    let dirty = status.changed_files > 0;
    if dirty {
        if status.behind > 0 || (!status.has_upstream && !status.has_remote) {
            return QuickAction::run(&crate::i18n::translate("workspace.tabs_git.commit-label", "Commit"), RepoGitOp::Commit);
        }
        if open_pr || status.is_default_branch {
            return QuickAction::run(&crate::i18n::translate("workspace.tabs_git.commit-push", "Commit & push"), RepoGitOp::CommitPush);
        }
        return QuickAction::run(&crate::i18n::translate("workspace.creation_repos.commit-push-pr", "Commit, push & PR"), RepoGitOp::CommitPushPr);
    }
    if !status.has_upstream {
        if !status.has_remote {
            return QuickAction {
                label: crate::i18n::translate("workspace.creation_repos.publish-repository", "Publish repository"),
                kind: QuickKind::Publish,
                disabled: false,
                hint: None,
            };
        }
        if status.ahead == 0 && status.ahead_of_default.unwrap_or(0) == 0 {
            return QuickAction::hint(&crate::i18n::translate("workspace.header_menus.push", "Push"), &crate::i18n::translate("workspace.creation_repos.no-local-commits-to-push", "No local commits to push."));
        }
        if open_pr || status.is_default_branch {
            return QuickAction::run(&crate::i18n::translate("workspace.header_menus.push", "Push"), RepoGitOp::Push);
        }
        return QuickAction::run(&crate::i18n::translate("workspace.creation_repos.push-and-create-pr", "Push & create PR"), RepoGitOp::CreatePr);
    }
    if status.ahead > 0 && status.behind > 0 {
        return QuickAction::hint(
            &crate::i18n::translate("workspace.creation_repos.sync-branch", "Sync branch"),
            &crate::i18n::translate("workspace.creation_repos.branch-diverged", "The branch has diverged from its upstream. Rebase or merge first."),
        );
    }
    if status.behind > 0 {
        return QuickAction::run(&crate::i18n::translate("workspace.tabs_git.pull", "Pull"), RepoGitOp::Pull);
    }
    if status.ahead > 0 {
        if open_pr || status.is_default_branch {
            return QuickAction::run(&crate::i18n::translate("workspace.header_menus.push", "Push"), RepoGitOp::Push);
        }
        return QuickAction::run(&crate::i18n::translate("workspace.creation_repos.push-and-create-pr", "Push & create PR"), RepoGitOp::CreatePr);
    }
    if open_pr {
        return QuickAction::run(&crate::i18n::translate("workspace.creation_repos.view-pr", "View PR"), RepoGitOp::ViewPr);
    }
    if status.ahead_of_default.unwrap_or(0) > 0 && !status.is_default_branch {
        return QuickAction::run(&crate::i18n::translate("workspace.header_menus.create-pr", "Create PR"), RepoGitOp::CreatePr);
    }
    QuickAction::hint(&crate::i18n::translate("workspace.tabs_git.commit-label", "Commit"), &crate::i18n::translate("workspace.creation_repos.branch-up-to-date", "The branch is up to date. Nothing to do."))
}

/// One entry of a section's action menu, with why it is unavailable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenuItem {
    pub label: String,
    pub op: RepoGitOp,
    pub disabled_reason: Option<String>,
}

pub(crate) fn menu_items(status: &RepoStatus) -> Vec<MenuItem> {
    if !status.is_repo {
        return Vec::new();
    }
    let has_branch = status.branch.is_some();
    let can_push_somewhere = status.has_upstream || status.has_remote;
    let commit_reason = if status.changed_files == 0 {
        Some(crate::i18n::translate("workspace.creation_repos.no-changes-to-commit", "No changes to commit."))
    } else {
        None
    };
    let push_reason = if !has_branch {
        Some(crate::i18n::translate("workspace.creation_repos.checkout-branch-before-pushing", "Check out a branch before pushing."))
    } else if status.behind > 0 {
        Some(crate::i18n::translate("workspace.creation_repos.branch-behind-pull-first", "The branch is behind its upstream. Pull first."))
    } else if !can_push_somewhere {
        Some(crate::i18n::translate("workspace.creation_repos.publish-before-pushing", "Publish the repository before pushing."))
    } else if status.ahead == 0 && status.has_upstream {
        Some(crate::i18n::translate("workspace.creation_repos.no-local-commits-to-push", "No local commits to push."))
    } else if !status.has_commits {
        Some(crate::i18n::translate("workspace.creation_repos.no-commits-to-push-yet", "No commits to push yet."))
    } else {
        None
    };
    let mut items = vec![
        MenuItem {
            label: crate::i18n::translate("workspace.tabs_git.commit-label", "Commit"),
            op: RepoGitOp::Commit,
            disabled_reason: commit_reason,
        },
        MenuItem {
            label: crate::i18n::translate("workspace.header_menus.push", "Push"),
            op: RepoGitOp::Push,
            disabled_reason: push_reason,
        },
    ];
    if status.pull_request.is_some() {
        items.push(MenuItem {
            label: crate::i18n::translate("workspace.creation_repos.view-pr", "View PR"),
            op: RepoGitOp::ViewPr,
            disabled_reason: None,
        });
    } else {
        let pr_reason = if !has_branch {
            Some(crate::i18n::translate("workspace.creation_repos.checkout-branch-before-pr", "Check out a branch before creating a pull request."))
        } else if !can_push_somewhere {
            Some(crate::i18n::translate("workspace.creation_repos.publish-before-pr", "Publish the repository before creating a pull request."))
        } else if status.behind > 0 {
            Some(crate::i18n::translate("workspace.creation_repos.branch-behind-pull-first", "The branch is behind its upstream. Pull first."))
        } else if status.ahead_of_default.unwrap_or(status.ahead) == 0 {
            Some(crate::i18n::translate("workspace.creation_repos.no-commits-for-pr", "No local commits to include in a pull request."))
        } else {
            None
        };
        items.push(MenuItem {
            label: crate::i18n::translate("workspace.header_menus.create-pr", "Create PR"),
            op: RepoGitOp::CreatePr,
            disabled_reason: pr_reason,
        });
    }
    items
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    crate::git_cmd::GitCommand::new()
        .no_window()
        .current_dir(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_result(root: &Path, args: &[&str]) -> Result<String, String> {
    match crate::git_cmd::GitCommand::new()
        .no_window()
        .current_dir(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
    {
        Ok(output) if output.status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => Err(format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_string()),
        Err(error) => Err(error.to_string()),
    }
}

/// `git status --porcelain=v2 --branch` header and entries, parsed.
fn parse_porcelain(text: &str, status: &mut RepoStatus) {
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            status.branch = (head != "(detached)").then(|| head.to_string());
        } else if let Some(oid) = line.strip_prefix("# branch.oid ") {
            status.has_commits = oid != "(initial)";
        } else if line.starts_with("# branch.upstream ") {
            status.has_upstream = true;
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            let mut parts = ab.split_whitespace();
            status.ahead = parts
                .next()
                .and_then(|part| part.trim_start_matches('+').parse().ok())
                .unwrap_or(0);
            status.behind = parts
                .next()
                .and_then(|part| part.trim_start_matches('-').parse().ok())
                .unwrap_or(0);
        } else if !line.starts_with('#') && !line.is_empty() {
            status.changed_files += 1;
        }
    }
}

/// Read one repository's state. `with_pull_request` also asks `gh` for
/// the branch's open pull request (a network call, so only for the
/// unfolded section).
pub(crate) fn read_status(root: &Path, with_pull_request: bool) -> RepoStatus {
    let mut status = RepoStatus::default();
    let Some(porcelain) = git(
        root,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
        ],
    ) else {
        return status;
    };
    status.is_repo = true;
    parse_porcelain(&porcelain, &mut status);
    status.has_remote = git(root, &["remote"]).is_some_and(|text| !text.trim().is_empty());
    if status.has_commits {
        if let Some(numstat) = git(root, &["diff", "--numstat", "HEAD", "--"]) {
            for line in numstat.lines() {
                let mut parts = line.split('\t');
                if let (Some(a), Some(d)) = (parts.next(), parts.next()) {
                    status.added += a.parse::<usize>().unwrap_or(0);
                    status.deleted += d.parse::<usize>().unwrap_or(0);
                }
            }
        }
    }
    if status.has_remote && status.has_commits {
        // `origin/main` style; the remote's own idea of its default.
        if let Some(default) = git(
            root,
            &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        ) {
            let default = default.trim().to_string();
            let short = default
                .split_once('/')
                .map(|(_, rest)| rest)
                .unwrap_or(&default);
            status.is_default_branch = status.branch.as_deref() == Some(short);
            status.ahead_of_default =
                git(root, &["rev-list", "--count", &format!("{default}..HEAD")])
                    .and_then(|count| count.trim().parse().ok());
        }
    }
    if with_pull_request && status.has_remote && status.branch.is_some() {
        if let Some((pull_request, checks)) = open_pull_request(root) {
            status.pull_request = Some(pull_request);
            status.checks = checks;
        }
    }
    status
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn open_pull_request(root: &Path) -> Option<((u64, String), Option<PrChecks>)> {
    // The API answers without the CLI; checks stay for the `gh` path.
    #[cfg(not(target_family = "wasm"))]
    if let Some(result) = dragent_host::github::current_pull_request(root) {
        match result {
            Ok(Some((number, url))) => return Some(((number, url), None)),
            Ok(None) => {}
            Err(error) => log::debug!("[github] current pull request: {error}"),
        }
    }
    let output = crate::process_ext::gh_command()
        .args(["pr", "view", "--json", "number,state,url,statusCheckRollup"])
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PAGER", "")
        .no_window()
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    if value.get("state").and_then(|state| state.as_str()) != Some("OPEN") {
        return None;
    }
    let checks = value
        .get("statusCheckRollup")
        .and_then(PrChecks::from_rollup);
    Some((
        (
            value.get("number")?.as_u64()?,
            value.get("url")?.as_str()?.to_string(),
        ),
        checks,
    ))
}

#[cfg(target_family = "wasm")]
pub(crate) fn open_pull_request(_root: &Path) -> Option<((u64, String), Option<PrChecks>)> {
    None
}

/// Run `op` on the repository at `root`. Returns the notice to show. The
/// pull-request steps (create / view) are left to the caller's existing
/// `gh` flow, which this only prepares by committing and pushing.
pub(crate) fn run_op(root: &Path, op: RepoGitOp, message: &str) -> Result<String, String> {
    match op {
        RepoGitOp::InitGit => {
            git_result(root, &["init"])?;
            return Ok(crate::i18n::translate("workspace.creation_repos.initialized-repo", "Initialized a Git repository."));
        }
        RepoGitOp::Pull => {
            git_result(root, &["pull", "--ff-only"])?;
            return Ok(crate::i18n::translate("workspace.creation_repos.pulled", "Pulled."));
        }
        RepoGitOp::ViewPr => return Ok(String::new()),
        _ => {}
    }
    let mut committed = false;
    if op.includes_commit() {
        if message.trim().is_empty() {
            return Err(crate::i18n::translate("workspace.tabs_git.write-commit-message-first", "Write a commit message first."));
        }
        git_result(root, &["add", "-A"])?;
        git_result(root, &["commit", "-m", message.trim()])?;
        committed = true;
    }
    let pushes = matches!(
        op,
        RepoGitOp::CommitPush | RepoGitOp::CommitPushPr | RepoGitOp::Push
    );
    if pushes {
        let has_upstream = git(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_some();
        if has_upstream {
            git_result(root, &["push"])?;
        } else {
            let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
                .map(|branch| branch.trim().to_string())
                .filter(|branch| !branch.is_empty() && branch != "HEAD")
                .ok_or_else(|| crate::i18n::translate("workspace.creation_repos.checkout-branch-before-pushing", "Check out a branch before pushing."))?;
            let remote = git(root, &["remote"])
                .and_then(|text| {
                    let remotes: Vec<String> = text.lines().map(str::to_string).collect();
                    remotes
                        .iter()
                        .find(|remote| remote.as_str() == "origin")
                        .or_else(|| remotes.first())
                        .cloned()
                })
                .ok_or_else(|| crate::i18n::translate("workspace.creation_repos.publish-before-pushing", "Publish the repository before pushing."))?;
            git_result(root, &["push", "-u", &remote, &branch])?;
        }
    }
    Ok(match (committed, pushes) {
        (true, true) => crate::i18n::translate("workspace.creation_repos.committed-and-pushed", "Committed and pushed."),
        (true, false) => crate::i18n::translate("workspace.tabs_git.committed", "Committed."),
        (false, true) => crate::i18n::translate("workspace.creation_repos.pushed-only", "Pushed."),
        (false, false) => String::new(),
    })
}

// ---------------------------------------------------------------------
// Publishing a repository
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PublishProvider {
    GitHub,
    GitLab,
}

impl PublishProvider {
    pub const ALL: [PublishProvider; 2] = [PublishProvider::GitHub, PublishProvider::GitLab];

    pub fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
        }
    }

    pub fn host(self) -> &'static str {
        match self {
            Self::GitHub => "github.com",
            Self::GitLab => "gitlab.com",
        }
    }

    fn cli(self) -> &'static str {
        match self {
            Self::GitHub => "gh",
            Self::GitLab => "glab",
        }
    }

    pub fn setup_hint(self) -> String {
        crate::i18n::translate_fmt("workspace.creation_repos.install-cli-hint", "Install the {provider} CLI ({cli}) and sign in with `{cli} auth login`.", &[("provider", self.label()), ("cli", self.cli())])
    }

    /// The URL git pushes to for `owner/name`.
    pub fn remote_url(self, path: &str, https: bool) -> String {
        if https {
            format!("https://{}/{path}.git", self.host())
        } else {
            format!("git@{}:{path}.git", self.host())
        }
    }
}

/// Whether a provider's CLI is installed and signed in, and as whom.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProviderReadiness {
    pub ready: bool,
    pub account: Option<String>,
}

#[cfg(not(target_family = "wasm"))]
fn provider_command(provider: PublishProvider) -> std::process::Command {
    match provider {
        PublishProvider::GitHub => crate::process_ext::gh_command(),
        PublishProvider::GitLab => dragent_host::host_tools::command("glab"),
    }
}

#[cfg(not(target_family = "wasm"))]
fn provider_output(provider: PublishProvider, args: &[&str], cwd: &Path) -> Result<String, String> {
    let output = provider_command(provider)
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PAGER", "")
        .env("GLAB_PAGER", "")
        .env("NO_PROMPT", "1")
        .stdin(std::process::Stdio::null())
        .no_window()
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.creation_repos.could-not-start-cli", "Could not start {cli}: {error}", &[("cli", provider.cli()), ("error", &error.to_string())]))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            crate::i18n::translate_fmt("workspace.creation_repos.cli-exited-with-error", "{cli} exited with an error.", &[("cli", provider.cli())])
        } else {
            stderr
        })
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn provider_readiness(provider: PublishProvider) -> ProviderReadiness {
    #[cfg(not(target_family = "wasm"))]
    if provider == PublishProvider::GitHub {
        if let Some(result) = dragent_host::github::user_login() {
            return match result {
                Ok(login) => ProviderReadiness {
                    ready: true,
                    account: Some(login).filter(|login| !login.is_empty()),
                },
                Err(_) => ProviderReadiness::default(),
            };
        }
    }
    let cwd = std::env::temp_dir();
    let signed_in = provider_output(provider, &["auth", "status"], &cwd).is_ok();
    if !signed_in {
        return ProviderReadiness::default();
    }
    let account = provider_output(provider, &["api", "user"], &cwd)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            let key = match provider {
                PublishProvider::GitHub => "login",
                PublishProvider::GitLab => "username",
            };
            value.get(key)?.as_str().map(str::to_string)
        });
    ProviderReadiness {
        ready: true,
        account,
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn provider_readiness(_provider: PublishProvider) -> ProviderReadiness {
    ProviderReadiness::default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublishRequest {
    pub root: PathBuf,
    pub provider: PublishProvider,
    /// `owner/name`.
    pub repository: String,
    pub private: bool,
    pub remote: String,
    pub https: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublishOutcome {
    pub name_with_owner: String,
    pub url: String,
    /// The branch went up too (false when there was nothing to push, or
    /// the push failed — `push_error` then says why).
    pub pushed: bool,
    pub branch: Option<String>,
    pub remote: String,
    pub push_error: Option<String>,
}

/// Split `owner/name`, both parts present.
pub(crate) fn split_repository(path: &str) -> Option<(String, String)> {
    let (owner, name) = path.trim().split_once('/')?;
    let (owner, name) = (owner.trim(), name.trim().trim_end_matches(".git"));
    (!owner.is_empty() && !name.is_empty()).then(|| (owner.to_string(), name.to_string()))
}

/// Create the hosted repository, point a remote at it, and push the
/// current branch when it has commits.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn publish(request: &PublishRequest) -> Result<PublishOutcome, String> {
    let (owner, name) =
        split_repository(&request.repository).ok_or_else(|| crate::i18n::translate("workspace.creation_repos.enter-owner-name", "Enter the repository as owner/name."))?;
    let path = format!("{owner}/{name}");
    let visibility = if request.private {
        "--private"
    } else {
        "--public"
    };
    // Outside the repository, so the CLI never rewires its remotes itself.
    provider_output(
        request.provider,
        &["repo", "create", &path, visibility],
        &std::env::temp_dir(),
    )?;
    let remote = if request.remote.trim().is_empty() {
        "origin".to_string()
    } else {
        request.remote.trim().to_string()
    };
    let url = request.provider.remote_url(&path, request.https);
    let remotes = git(&request.root, &["remote"]).unwrap_or_default();
    if remotes.lines().any(|line| line.trim() == remote) {
        git_result(&request.root, &["remote", "set-url", &remote, &url])?;
    } else {
        git_result(&request.root, &["remote", "add", &remote, &url])?;
    }
    let branch = git(&request.root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|branch| branch.trim().to_string())
        .filter(|branch| !branch.is_empty() && branch != "HEAD");
    let has_commits = git(&request.root, &["rev-parse", "--verify", "HEAD"]).is_some();
    let (pushed, push_error) = match (&branch, has_commits) {
        (Some(branch), true) => match git_result(&request.root, &["push", "-u", &remote, branch]) {
            Ok(_) => (true, None),
            Err(error) => (false, Some(error)),
        },
        _ => (false, None),
    };
    Ok(PublishOutcome {
        name_with_owner: path.clone(),
        url: format!("https://{}/{path}", request.provider.host()),
        pushed,
        branch,
        remote,
        push_error,
    })
}

#[cfg(target_family = "wasm")]
pub(crate) fn publish(_request: &PublishRequest) -> Result<PublishOutcome, String> {
    Err(crate::i18n::translate("workspace.creation_repos.publishing-desktop-only", "Publishing runs on the desktop app."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> RepoStatus {
        RepoStatus {
            is_repo: true,
            branch: Some("feature".into()),
            has_commits: true,
            has_remote: true,
            has_upstream: true,
            ..RepoStatus::default()
        }
    }

    #[test]
    fn not_a_repository_offers_init() {
        let action = quick_action(&RepoStatus::default());
        assert_eq!(action.kind, QuickKind::Run(RepoGitOp::InitGit));
    }

    #[test]
    fn no_remote_and_clean_offers_publish() {
        let status = RepoStatus {
            has_remote: false,
            has_upstream: false,
            ..repo()
        };
        assert_eq!(quick_action(&status).kind, QuickKind::Publish);
        assert_eq!(quick_action(&status).label, "Publish repository");
    }

    #[test]
    fn dirty_without_remote_only_commits() {
        let status = RepoStatus {
            has_remote: false,
            has_upstream: false,
            changed_files: 2,
            ..repo()
        };
        assert_eq!(
            quick_action(&status).kind,
            QuickKind::Run(RepoGitOp::Commit)
        );
    }

    #[test]
    fn dirty_feature_branch_commits_pushes_and_opens_pr() {
        let status = RepoStatus {
            changed_files: 1,
            ..repo()
        };
        assert_eq!(quick_action(&status).label, "Commit, push & PR");
        let default = RepoStatus {
            is_default_branch: true,
            ..status
        };
        assert_eq!(
            quick_action(&default).kind,
            QuickKind::Run(RepoGitOp::CommitPush)
        );
    }

    #[test]
    fn sync_states() {
        assert_eq!(
            quick_action(&RepoStatus {
                behind: 2,
                ..repo()
            })
            .kind,
            QuickKind::Run(RepoGitOp::Pull)
        );
        assert!(
            quick_action(&RepoStatus {
                behind: 1,
                ahead: 1,
                ..repo()
            })
            .disabled
        );
        assert_eq!(
            quick_action(&RepoStatus { ahead: 1, ..repo() }).label,
            "Push & create PR"
        );
        assert!(quick_action(&repo()).disabled);
        let with_pr = RepoStatus {
            pull_request: Some((7, "u".into())),
            ..repo()
        };
        assert_eq!(
            quick_action(&with_pr).kind,
            QuickKind::Run(RepoGitOp::ViewPr)
        );
    }

    #[test]
    fn porcelain_header_parses() {
        let mut status = RepoStatus::default();
        parse_porcelain(
            "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +3 -1\n1 .M N... 100644 100644 100644 a b src/x.rs\n? new.txt\n",
            &mut status,
        );
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert!(status.has_commits && status.has_upstream);
        assert_eq!(
            (status.ahead, status.behind, status.changed_files),
            (3, 1, 2)
        );
        let mut fresh = RepoStatus::default();
        parse_porcelain(
            "# branch.oid (initial)\n# branch.head (detached)\n",
            &mut fresh,
        );
        assert!(!fresh.has_commits && fresh.branch.is_none());
    }

    #[test]
    fn menu_reasons() {
        let items = menu_items(&RepoStatus {
            has_remote: false,
            has_upstream: false,
            ..repo()
        });
        assert_eq!(items[0].disabled_reason.as_deref(), Some("No changes to commit."));
        assert_eq!(
            items[1].disabled_reason.as_deref(),
            Some("Publish the repository before pushing.")
        );
    }

    #[test]
    fn repository_paths_and_urls() {
        assert_eq!(
            split_repository(" me/app.git "),
            Some(("me".into(), "app".into()))
        );
        assert_eq!(split_repository("me/"), None);
        assert_eq!(
            PublishProvider::GitHub.remote_url("me/app", false),
            "git@github.com:me/app.git"
        );
        assert_eq!(
            PublishProvider::GitLab.remote_url("me/app", true),
            "https://gitlab.com/me/app.git"
        );
    }
}

/// The Publish repository dialog's state (a three-step wizard: provider,
/// repository, summary).
#[derive(Clone, Debug)]
pub(crate) struct PublishDialog {
    pub root: PathBuf,
    /// The folder's own name, the default repository name.
    pub folder_name: String,
    pub step: usize,
    pub provider: PublishProvider,
    /// Each provider's readiness, once checked (`None` while checking).
    pub readiness: Option<Vec<(PublishProvider, ProviderReadiness)>>,
    pub private: bool,
    pub advanced: bool,
    pub https: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub outcome: Option<PublishOutcome>,
}

impl PublishDialog {
    pub fn new(root: PathBuf) -> Self {
        let folder_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            root,
            folder_name,
            step: 0,
            provider: PublishProvider::GitHub,
            readiness: None,
            private: true,
            advanced: false,
            https: false,
            busy: false,
            error: None,
            outcome: None,
        }
    }

    pub fn readiness_of(&self, provider: PublishProvider) -> Option<&ProviderReadiness> {
        self.readiness
            .as_ref()?
            .iter()
            .find(|(candidate, _)| *candidate == provider)
            .map(|(_, readiness)| readiness)
    }

    pub fn provider_ready(&self, provider: PublishProvider) -> bool {
        self.readiness_of(provider)
            .is_some_and(|readiness| readiness.ready)
    }
}
