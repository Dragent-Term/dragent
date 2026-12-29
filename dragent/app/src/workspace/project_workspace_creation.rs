//! Naming and Git preparation for a new project worktree.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::process_ext::NoWindow;

use super::action::PromptAgent;
use super::project_naming::{workspace_title_from_prompt, worktree_dir};

#[derive(Debug)]
pub(crate) struct WorkspaceNames {
    pub title: String,
    pub branch: String,
}

/// Words a request starts with that say nothing about the work.
const LEAD_INS: [&str; 22] = [
    "hi",
    "hey",
    "hello",
    "ok",
    "okay",
    "so",
    "please",
    "can you",
    "could you",
    "would you",
    "i want you to",
    "i want to",
    "i would like to",
    "i'd like to",
    "i need you to",
    "i need to",
    "we need to",
    "we want to",
    "we are working on",
    "we're working on",
    "i am working on",
    "i'm working on",
];

/// Words that add nothing to a branch name.
const FILLER_WORDS: [&str; 18] = [
    "a", "an", "the", "to", "of", "for", "and", "in", "on", "is", "it", "this", "that", "with",
    "we", "i", "my", "our",
];

/// Longest title made from the request itself.
const REQUEST_TITLE_LIMIT: usize = 60;
/// Longest branch name, before the configured prefix.
const BRANCH_LIMIT: usize = 40;
/// How long one agent gets to answer. Naming happens beside the running agent,
/// so nobody waits on this.
const NAMING_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a caller that does wait for the name gives all the agents together.
const WAITED_NAMING_TIMEOUT: Duration = Duration::from_secs(25);

/// The request's first sentence, without the words leading up to the work.
fn request_subject(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let mut subject = line
        .split_inclusive(['.', '?', '!'])
        .next()
        .unwrap_or(line)
        .trim_end_matches(['.', '?', '!', ' '])
        .trim();
    loop {
        let lower = subject.to_lowercase();
        let lead_in = LEAD_INS.iter().find(|lead_in| {
            lower.strip_prefix(**lead_in).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace() || c == ',')
            })
        });
        let Some(lead_in) = lead_in else {
            return subject.to_string();
        };
        subject = subject[lead_in.len()..].trim_start_matches([',', ' ']);
    }
}

/// A name made from the request itself, shown until the agent has named the
/// work, or for good when no agent could.
fn fallback_names(prompt: &str) -> WorkspaceNames {
    let subject = match dragent_host::naming::is_small_talk(prompt) {
        true => String::new(),
        false => request_subject(prompt),
    };
    let words: Vec<String> = subject
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .filter(|word| !FILLER_WORDS.contains(&word.as_str()))
        .take(6)
        .collect();
    let branch = clean_branch(&words.join("-")).unwrap_or_else(super::naming::new_branch);
    let mut characters = subject.chars();
    let title = match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect::<String>(),
        None => super::naming::new_work(),
    };
    let title = match title.char_indices().nth(REQUEST_TITLE_LIMIT) {
        Some((end, _)) => {
            let cut = &title[..end];
            cut.rsplit_once(' ')
                .map_or(cut, |(words, _)| words)
                .to_string()
        }
        None => title,
    };
    WorkspaceNames { title, branch }
}

/// The name a new worktree starts under, right away.
pub(crate) fn provisional_names(prompt: &str) -> WorkspaceNames {
    let mut names = fallback_names(prompt);
    names.branch = crate::settings::git_consumers::final_branch_name(&names.branch);
    names
}

/// Kebab case, cut between words so a name never ends halfway through one.
pub(super) fn clean_branch(raw: &str) -> Option<String> {
    let mut slug = String::new();
    for word in raw
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        let extra = word.len() + usize::from(!slug.is_empty());
        if slug.len() + extra > BRANCH_LIMIT {
            if slug.is_empty() {
                slug.push_str(&word[..BRANCH_LIMIT]);
            }
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&word.to_ascii_lowercase());
    }
    (!slug.is_empty()).then_some(slug)
}

/// How an agent that can't be a chat is asked one question.
fn noninteractive_flags(agent: PromptAgent) -> Option<&'static str> {
    match agent {
        PromptAgent::Antigravity => Some("-p"),
        PromptAgent::Charm => Some("run"),
        PromptAgent::Codebuff => Some(""),
        PromptAgent::CommandCode => Some("--trust --skip-onboarding --yolo"),
        PromptAgent::Continue => Some("--auto"),
        PromptAgent::Letta => Some("--yolo"),
        PromptAgent::PrimeAgent => Some(""),
        PromptAgent::Rovo => Some("--yolo"),
        PromptAgent::Zero => Some("--skip-permissions-unsafe"),
        _ => None,
    }
}

/// `agent`'s whole answer to `question`. Waits: background threads only.
pub(super) fn name_with_cli(question: &str, agent: PromptAgent) -> Option<String> {
    let flags = noninteractive_flags(agent)?;
    let executable = super::action_projects::prompt_agent_launch_command(agent)?;
    let input = crate::terminal::view::terminal_helpers::shell_quote(question);
    let command = format!("{executable} {flags} {input}");
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let mut child = tokio::process::Command::new(shell);
    child
        .arg("-lc")
        .arg(command)
        .current_dir(std::env::temp_dir())
        // Some agents read a prompt from stdin when it isn't a terminal, and
        // wait for it to end: one the app inherited never does.
        .stdin(std::process::Stdio::null())
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .kill_on_drop(true);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    let result = runtime.block_on(async { tokio::time::timeout(NAMING_TIMEOUT, child.output()).await });
    match result {
        Ok(Ok(result)) if result.status.success() => Some(String::from_utf8_lossy(&result.stdout).into_owned()),
        Ok(Ok(result)) => {
            log::info!("[workspace] {} gave no name (exit {:?})", agent.label(), result.status.code());
            None
        }
        Ok(Err(error)) => {
            log::info!("[workspace] naming with {} failed: {error}", agent.label());
            None
        }
        Err(_) => {
            log::info!("[workspace] naming with {} timed out", agent.label());
            None
        }
    }
}

/// Give a worktree's branch the name it should have had: only while it's still
/// checked out there under `from` and hasn't been pushed, so nothing that
/// already refers to it breaks. Returns the name it ended up with.
pub(crate) fn rename_worktree_branch(
    root: &Path,
    from: &str,
    desired: &str,
) -> Result<String, String> {
    if from == desired {
        return Ok(from.to_string());
    }
    let head = git_output(root, &["symbolic-ref", "--short", "HEAD"])?;
    if String::from_utf8_lossy(&head.stdout).trim() != from {
        return Err(crate::i18n::translate_fmt("workspace.project_workspace_creation.from-no-longer-checked-out", "{from} is no longer checked out there", &[("from", from)]));
    }
    let upstream = git_output(
        root,
        &["rev-parse", "--abbrev-ref", &format!("{from}@{{upstream}}")],
    )?;
    if upstream.status.success() {
        return Err(crate::i18n::translate_fmt("workspace.project_workspace_creation.from-already-pushed", "{from} has already been pushed", &[("from", from)]));
    }
    for number in 1..=20 {
        let candidate = if number == 1 {
            desired.to_string()
        } else {
            format!("{desired}-{number}")
        };
        let taken = git_output(
            root,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{candidate}"),
            ],
        )?;
        if taken.status.success() {
            continue;
        }
        let renamed = git_output(root, &["branch", "-m", from, &candidate])?;
        if renamed.status.success() {
            return Ok(candidate);
        }
        return Err(String::from_utf8_lossy(&renamed.stderr).trim().to_string());
    }
    Err(crate::i18n::translate_fmt("workspace.project_workspace_creation.every-name-taken", "every name like {desired} is taken", &[("desired", desired)]))
}

/// Names for a caller that needs them before creating the worktree of
/// `project`.
pub(crate) async fn generate_names(prompt: &str, agent: PromptAgent, project: &Path) -> WorkspaceNames {
    use dragent_host::naming::{Answer, Names};
    let asked = super::naming::names_for(prompt, agent, project);
    // Settings → Version Control prefix and Jira casing shape names Dragent
    // makes up; a branch someone names (CLI, PR, automation) stays as given.
    match tokio::time::timeout(WAITED_NAMING_TIMEOUT, asked).await.ok().flatten() {
        Some(Answer::Names(names)) => super::naming::shaped(names),
        Some(Answer::Unclear) => super::naming::shaped(Names { title: super::naming::new_work(), branch: Some(super::naming::new_branch()) }),
        None => provisional_names(prompt),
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

/// Fetch the base branch's upstream without changing the user's checkout.
/// A failed fetch leaves the best available local ref as the start point.
pub(crate) fn latest_start_point(
    root: &Path,
    selected_base: Option<&str>,
) -> Result<String, String> {
    // Per-project base-ref override wins, then the selected base.
    let effective = crate::settings::git_consumers::effective_base_ref(Some(root), selected_base);
    let base = effective
        .or_else(|| super::project_naming::local_branch_name(root))
        .unwrap_or_else(|| "HEAD".into());
    // Refresh the base ref on create when enabled.
    if crate::settings::git_consumers::should_refresh_base_ref() {
        let _ = git_output(root, &["fetch", "--no-tags", "origin", &base]);
    }
    let upstream_arg = format!("{base}@{{upstream}}");
    let upstream = git_output(
        root,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            &upstream_arg,
        ],
    )
    .ok()
    .filter(|output| output.status.success())
    .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    .filter(|value| !value.is_empty());
    if let Some(upstream) = upstream {
        let remote_key = format!("branch.{base}.remote");
        let remote = git_output(root, &["config", "--get", &remote_key])
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string());
        if let Some((remote, branch)) = remote.as_deref().and_then(|remote| {
            upstream
                .strip_prefix(&format!("{remote}/"))
                .map(|branch| (remote, branch))
        }) {
            let fetched = git_output(root, &["fetch", "--no-tags", remote, branch]);
            if fetched.as_ref().is_ok_and(|output| output.status.success()) {
                return Ok(upstream);
            }
            log::warn!("[worktree] fetch of {upstream} failed; using available ref");
        }
        return Ok(upstream);
    }
    let check = git_output(
        root,
        &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
    )?;
    if !check.status.success() {
        return Err(crate::i18n::translate_fmt("workspace.project_workspace_creation.base-branch-no-commit", "Base branch {base} has no commit yet. Create an initial commit or choose Current checkout.", &[("base", base.as_str())]));
    }
    Ok(base)
}

pub(crate) fn create_worktree(
    root: &Path,
    desired_branch: &str,
    start: &str,
) -> Result<(PathBuf, String), String> {
    let main =
        super::project_naming::worktree_main_checkout(root).unwrap_or_else(|| root.to_path_buf());
    let mut branch = desired_branch.to_string();
    for number in 1..100 {
        if number > 1 {
            branch = format!("{desired_branch}-{number}");
        }
        let path = worktree_dir(&main, &branch);
        let ref_name = format!("refs/heads/{branch}");
        let exists = git_output(&main, &["show-ref", "--verify", "--quiet", &ref_name])?
            .status
            .success();
        if exists || crate::remote_fs::path_exists(&path) {
            continue;
        }
        if let Some(parent) = path.parent() {
            if crate::remote_fs::is_remote(parent) {
                crate::remote_fs::create_dir_all(parent)
            } else {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())
            }
            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-folder", "Could not create the worktree folder: {error}", &[("error", &error.to_string())]))?;
        }
        let output = crate::git_cmd::GitCommand::new()
            .args(["worktree", "add", "--no-track", "-b", &branch, "--"])
            .arg(&path)
            .arg(start)
            .current_dir(&main)
            .env("GIT_TERMINAL_PROMPT", "0")
            .no_window()
            .output()
            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-worktree", "Could not create the worktree: {error}", &[("error", &error.to_string())]))?;
        if output.status.success() {
            crate::remote_fs::ensure_stand_in(&path);
            // Per-project identity override (Name <email>).
            let repo = crate::settings::git_consumers::effective_repo(Some(&main));
            if let Some(identity) = repo.identity {
                let identity = identity.trim().to_string();
                if !identity.is_empty() {
                    // Split 'Name <email>' or use whole string as name.
                    let (name, email) = identity
                        .rsplit_once('<')
                        .map(|(n, e)| {
                            (
                                n.trim().trim_end_matches('(').trim(),
                                e.trim().trim_end_matches('>').trim(),
                            )
                        })
                        .unwrap_or((identity.as_str(), ""));
                    if !name.is_empty() {
                        let _ = git_output(&path, &["config", "user.name", name]);
                    }
                    if !email.is_empty() && email.contains('@') {
                        let _ = git_output(&path, &["config", "user.email", email]);
                    }
                }
            }
            // Shared paths (Project settings → Workspaces) are linked in
            // from the main checkout.
            let repo = crate::settings::git_consumers::effective_repo(Some(&main));
            crate::settings::project_config::link_shared_paths(&main, &path, &repo.symlink_paths);
            return Ok((path, branch));
        }
        return Err(crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-worktree", "Could not create the worktree: {error}", &[("error", &String::from_utf8_lossy(&output.stderr).trim().to_string())]));
    }
    Err(crate::i18n::translate(
        "workspace.project_workspace_creation.could-not-find-an-available-worktree-branch-name",
        "Could not find an available worktree branch name",
    ))
}

/// The checkout (main or linked worktree) that has `branch` checked out.
pub(crate) fn worktree_for_branch(root: &Path, branch: &str) -> Option<PathBuf> {
    let output = git_output(root, &["worktree", "list", "--porcelain"]).ok()?;
    if !output.status.success() {
        return None;
    }
    let wanted = format!("branch refs/heads/{branch}");
    let mut current: Option<PathBuf> = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            current = Some(PathBuf::from(path));
        } else if line == wanted {
            return current.filter(|path| crate::remote_fs::path_exists(path));
        }
    }
    None
}

/// Attach the pinned review branch without creating a second task branch or
/// changing the user's checkout. Existing work is never reset or cleaned.
pub(crate) fn create_review_worktree(
    root: &Path,
    branch: &str,
    head: &str,
) -> Result<(PathBuf, String), String> {
    let main =
        super::project_naming::worktree_main_checkout(root).unwrap_or_else(|| root.to_path_buf());
    let path = worktree_dir(&main, branch);
    attach_review_worktree(&main, branch, head, &path)
}

/// Opening an existing checkout preserves local edits; starting a fresh agent
/// review above remains strict about a clean snapshot.
pub(crate) fn open_review_worktree(
    root: &Path,
    branch: &str,
    head: &str,
) -> Result<(PathBuf, String), String> {
    let main =
        super::project_naming::worktree_main_checkout(root).unwrap_or_else(|| root.to_path_buf());
    let path = worktree_dir(&main, branch);
    attach_review_worktree_mode(&main, branch, head, &path, true)
}

fn attach_review_worktree(
    root: &Path,
    branch: &str,
    head: &str,
    path: &Path,
) -> Result<(PathBuf, String), String> {
    attach_review_worktree_mode(root, branch, head, path, false)
}

fn attach_review_worktree_mode(
    root: &Path,
    branch: &str,
    head: &str,
    path: &Path,
    preserve_edits: bool,
) -> Result<(PathBuf, String), String> {
    if ![40, 64].contains(&head.len()) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(crate::i18n::translate(
            "workspace.project_workspace_creation.the-review-is-missing-a-valid-pinned-commit-refr",
            "The review is missing a valid pinned commit. Refresh and try again.",
        ));
    }
    let output = git_output(
        root,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
    )?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != head {
        return Err(crate::i18n::translate(
            "workspace.project_workspace_creation.the-review-branch-no-longer-matches-its-pinned-c",
            "The review branch no longer matches its pinned commit. Refresh and try again.",
        ));
    }
    if let Some(existing) = worktree_for_branch(root, branch) {
        let same = existing.canonicalize().unwrap_or(existing.clone())
            == path.canonicalize().unwrap_or(path.to_path_buf());
        if !same {
            return Err(
                crate::i18n::translate("workspace.project_workspace_creation.review-branch-checked-out-elsewhere", "The review branch is checked out elsewhere. Its checkout was left untouched."),
            );
        }
    } else {
        if crate::remote_fs::path_exists(path) {
            return Err(
                crate::i18n::translate("workspace.project_workspace_creation.review-folder-exists-outside", "The review folder already exists outside this checkout. It was left untouched."),
            );
        }
        if let Some(parent) = path.parent() {
            if crate::remote_fs::is_remote(parent) {
                crate::remote_fs::create_dir_all(parent)?;
            } else {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let output = crate::git_cmd::GitCommand::new()
            .args(["worktree", "add", "--"])
            .arg(path)
            .arg(branch)
            .current_dir(root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .no_window()
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(crate::i18n::translate_fmt("workspace.project_workspace_creation.could-not-create-review-workspace", "Could not create the review workspace: {error}", &[("error", &String::from_utf8_lossy(&output.stderr).trim().to_string())]));
        }
        crate::remote_fs::ensure_stand_in(path);
    }
    let actual = git_output(path, &["rev-parse", "HEAD"])?;
    let status = git_output(path, &["status", "--porcelain", "--untracked-files=normal"])?;
    if !actual.status.success() || String::from_utf8_lossy(&actual.stdout).trim() != head {
        return Err(crate::i18n::translate("workspace.project_workspace_creation.the-review-checkout-changed-its-commits-were-pre", "The review checkout changed. Its commits were preserved; start a fresh review snapshot."));
    }
    if !status.status.success() || (!preserve_edits && !status.stdout.is_empty()) {
        return Err(crate::i18n::translate("workspace.project_workspace_creation.this-review-workspace-contains-local-changes-com", "This review workspace contains local changes. Commit or move them before reusing it; nothing was overwritten."));
    }
    Ok((path.to_path_buf(), branch.to_string()))
}

/// A new linked worktree on an existing branch: the local branch, or one
/// tracking `origin/<branch>` when only the remote has it.
pub(crate) fn checkout_existing_branch(root: &Path, branch: &str) -> Result<PathBuf, String> {
    let main =
        super::project_naming::worktree_main_checkout(root).unwrap_or_else(|| root.to_path_buf());
    let has_ref = |name: &str| {
        git_output(&main, &["show-ref", "--verify", "--quiet", name])
            .map(|output| output.status.success())
            .unwrap_or(false)
    };
    let local = has_ref(&format!("refs/heads/{branch}"));
    if !local {
        // Bring a branch that only exists on the remote within reach.
        let _ = git_output(&main, &["fetch", "--no-tags", "origin", branch]);
    }
    let remote = !local && has_ref(&format!("refs/remotes/origin/{branch}"));
    if !local && !remote {
        return Err(crate::i18n::translate_fmt("workspace.project_workspace_creation.branch-doesnt-exist", "Branch {branch} doesn't exist in this project.", &[("branch", branch)]));
    }
    let path = super::project_naming::worktree_dir(&main, branch);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-folder", "Could not create the worktree folder: {error}", &[("error", &error.to_string())]))?;
    }
    let mut command = crate::git_cmd::GitCommand::new();
    command.args(["worktree", "add"]);
    if remote {
        command
            .args(["--track", "-b", branch, "--"])
            .arg(&path)
            .arg(format!("origin/{branch}"));
    } else {
        command.arg("--").arg(&path).arg(branch);
    }
    let output = command
        .current_dir(&main)
        .env("GIT_TERMINAL_PROMPT", "0")
        .no_window()
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-worktree", "Could not create the worktree: {error}", &[("error", &error.to_string())]))?;
    if output.status.success() {
        Ok(path)
    } else {
        Err(crate::i18n::translate_fmt("workspace.project_workspace_creation.could-not-check-out", "Could not check out {branch}: {error}", &[("branch", branch), ("error", &String::from_utf8_lossy(&output.stderr).trim().to_string())]))
    }
}

/// Gitignored paths in a checkout, relative to it (wholly ignored folders
/// as one `dir/` entry rather than every file inside).
pub(crate) fn ignored_files(root: &Path) -> Vec<String> {
    git_output(
        root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    )
    .ok()
    .filter(|output| output.status.success())
    .map(|output| {
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| String::from_utf8_lossy(entry).into_owned())
            .collect()
    })
    .unwrap_or_default()
}

/// Push a new branch and track it, on the remote its base branch tracks
/// (or `origin`).
pub(crate) fn publish_branch(
    worktree: &Path,
    branch: &str,
    base: Option<&str>,
) -> Result<String, String> {
    let configured = |key: String| {
        git_output(worktree, &["config", "--get", &key])
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let remote = base
        .and_then(|base| configured(format!("branch.{base}.remote")))
        .or_else(|| {
            git_output(worktree, &["remote"]).ok().and_then(|output| {
                let remotes = String::from_utf8_lossy(&output.stdout).to_string();
                let names: Vec<&str> = remotes.lines().map(str::trim).collect();
                names
                    .iter()
                    .find(|name| **name == "origin")
                    .or_else(|| names.first())
                    .map(|name| name.to_string())
            })
        })
        .ok_or_else(|| {
            crate::i18n::translate(
                "workspace.project_workspace_creation.the-project-has-no-remote-to-publish-to",
                "The project has no remote to publish to.",
            )
        })?;
    let output = crate::git_cmd::GitCommand::new()
        .args(["push", "--set-upstream", &remote, branch])
        .current_dir(worktree)
        .env("GIT_TERMINAL_PROMPT", "0")
        .no_window()
        .output()
        .map_err(|error| crate::i18n::translate_fmt("workspace.project_workspace_creation.could-not-run-git-push", "Could not run git push: {error}", &[("error", &error.to_string())]))?;
    if output.status.success() {
        Ok(remote)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// A project's checkouts a run can be pinned to: the main checkout first,
/// then its linked worktrees, as (path, label).
pub(crate) fn project_workspaces(root: &Path) -> Vec<(PathBuf, String)> {
    let main =
        super::project_naming::worktree_main_checkout(root).unwrap_or_else(|| root.to_path_buf());
    let mut out = vec![(
        main.clone(),
        crate::i18n::translate(
            "workspace.project_workspace_creation.project-checkout",
            "Project checkout",
        ),
    )];
    let Ok(output) = git_output(&main, &["worktree", "list", "--porcelain"]) else {
        return out;
    };
    let mut path: Option<PathBuf> = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(found) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(found));
        } else if let Some(branch) = line.strip_prefix("branch refs/heads/") {
            if let Some(found) = path.take().filter(|p| *p != main && p.is_dir()) {
                out.push((found, branch.to_string()));
            }
        } else if line == "detached" {
            if let Some(found) = path.take().filter(|p| *p != main && p.is_dir()) {
                let label = found
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.push((found, label));
            }
        }
    }
    out
}

#[cfg(test)]
mod review_worktree_tests {
    use super::*;
    fn git(root: &Path, args: &[&str]) -> String {
        let result = git_output(root, args).unwrap();
        assert!(
            result.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8_lossy(&result.stdout).trim().into()
    }
    fn repository() -> (tempfile::TempDir, PathBuf, String, String) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project with spaces");
        std::fs::create_dir(&root).unwrap();
        git(&root, &["init", "--initial-branch=main"]);
        git(
            &root,
            &["config", "user.email", "review-test@example.invalid"],
        );
        git(&root, &["config", "user.name", "Review Test"]);
        std::fs::write(root.join("file.txt"), "original\n").unwrap();
        git(&root, &["add", "file.txt"]);
        git(
            &root,
            &["commit", "--no-verify", "--no-gpg-sign", "-m", "initial"],
        );
        let head = git(&root, &["rev-parse", "HEAD"]);
        let branch = format!("dragent/pr-42-{}", &head[..7]);
        git(&root, &["branch", &branch]);
        (temp, root, head, branch)
    }
    #[test]
    fn a_branch_name_never_ends_halfway_through_a_word() {
        assert_eq!(
            clean_branch("assess-mobile-build-feasibility").as_deref(),
            Some("assess-mobile-build-feasibility")
        );
        let long = "add-a-very-long-explanation-of-the-mobile-build-feasibility-work";
        let branch = clean_branch(long).unwrap();
        assert!(branch.len() <= BRANCH_LIMIT, "{branch}");
        assert!(
            long.starts_with(&format!("{branch}-")),
            "cut mid-word: {branch}"
        );
    }

    #[test]
    fn a_request_names_the_work_without_its_lead_in() {
        let names = fallback_names(
            "we are working on a mobile build feasibility study, can you check the desktop app",
        );
        assert_eq!(
            names.title,
            "A mobile build feasibility study, can you check the desktop"
        );
        assert_eq!(names.branch, "mobile-build-feasibility-study-can-you");
        let names = fallback_names("Hi, please fix the login page. It breaks on Safari.");
        assert_eq!(names.title, "Fix the login page");
        assert_eq!(names.branch, "fix-login-page");
        let names = fallback_names("  ✨  ");
        assert_eq!(names.title, "New work");
        assert!(names.branch.starts_with("new-work-"), "{}", names.branch);
        for prompt in ["", "hey", "Hello there!"] {
            let names = fallback_names(prompt);
            assert_eq!(names.title, "New work", "a greeting is no name");
            assert!(names.branch.starts_with("new-work-"), "{}", names.branch);
        }
    }

    #[test]
    fn a_branch_is_renamed_only_while_nothing_refers_to_it() {
        let (_folder, root, _, _) = repository();
        let branch = "good-name";
        git(&root, &["branch", branch]);
        git(&root, &["checkout", "-b", "temporary-name"]);
        // Taken names get a number; the name it ended up with is returned.
        assert_eq!(
            rename_worktree_branch(&root, "temporary-name", branch).unwrap(),
            format!("{branch}-2")
        );
        assert_eq!(
            git(&root, &["symbolic-ref", "--short", "HEAD"]),
            format!("{branch}-2")
        );
        // No longer checked out under that name: left alone.
        assert!(rename_worktree_branch(&root, "temporary-name", "other").is_err());
        // Pushed: left alone, since the remote has the old name.
        git(
            &root,
            &["config", &format!("branch.{branch}-2.remote"), "."],
        );
        git(
            &root,
            &[
                "config",
                &format!("branch.{branch}-2.merge"),
                &format!("refs/heads/{branch}"),
            ],
        );
        git(&root, &["branch", "-f", branch, "HEAD"]);
        assert!(rename_worktree_branch(&root, &format!("{branch}-2"), "other").is_err());
        assert_eq!(
            git(&root, &["symbolic-ref", "--short", "HEAD"]),
            format!("{branch}-2")
        );
    }

    #[test]
    fn isolated_review_preserves_current_branch_and_uncommitted_work() {
        let (temp, root, head, branch) = repository();
        std::fs::write(root.join("file.txt"), "unfinished implementation\n").unwrap();
        let path = temp.path().join("review snapshot");
        let (review, _) = attach_review_worktree(&root, &branch, &head, &path).unwrap();
        assert_eq!(git(&review, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&root, &["branch", "--show-current"]), "main");
        assert_eq!(
            std::fs::read_to_string(root.join("file.txt")).unwrap(),
            "unfinished implementation\n"
        );
        assert_eq!(
            std::fs::read_to_string(review.join("file.txt")).unwrap(),
            "original\n"
        );
    }
    #[test]
    fn reuses_only_a_clean_worktree_at_the_exact_reviewed_commit() {
        let (temp, root, head, branch) = repository();
        let path = temp.path().join("review");
        attach_review_worktree(&root, &branch, &head, &path).unwrap();
        assert_eq!(
            attach_review_worktree(&root, &branch, &head, &path)
                .unwrap()
                .0,
            path
        );
        std::fs::write(path.join("notes.txt"), "keep this feedback").unwrap();
        assert!(attach_review_worktree(&root, &branch, &head, &path)
            .unwrap_err()
            .contains("local changes"));
        assert_eq!(
            std::fs::read_to_string(path.join("notes.txt")).unwrap(),
            "keep this feedback"
        );
    }
    #[test]
    fn refuses_changed_heads_and_foreign_checkouts_without_resetting_them() {
        let (temp, root, head, branch) = repository();
        let path = temp.path().join("review");
        assert!(attach_review_worktree(&root, &branch, &"b".repeat(40), &path).is_err());
        assert!(!path.exists());
        let elsewhere = temp.path().join("manual checkout");
        git(
            &root,
            &["worktree", "add", elsewhere.to_str().unwrap(), &branch],
        );
        assert!(attach_review_worktree(&root, &branch, &head, &path)
            .unwrap_err()
            .contains("elsewhere"));
        assert_eq!(git(&elsewhere, &["rev-parse", "HEAD"]), head);
        assert!(!path.exists());
    }
    #[test]
    fn never_overwrites_an_existing_folder() {
        let (temp, root, head, branch) = repository();
        let path = temp.path().join("review");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("mine"), "preserve").unwrap();
        assert!(attach_review_worktree(&root, &branch, &head, &path).is_err());
        assert_eq!(
            std::fs::read_to_string(path.join("mine")).unwrap(),
            "preserve"
        );
    }
    #[test]
    fn opening_an_existing_snapshot_preserves_edits_while_agent_review_stays_strict() {
        let (temp, root, head, branch) = repository();
        let path = temp.path().join("review");
        attach_review_worktree(&root, &branch, &head, &path).unwrap();
        std::fs::write(path.join("file.txt"), "unfinished review fix\n").unwrap();
        assert_eq!(
            attach_review_worktree_mode(&root, &branch, &head, &path, true)
                .unwrap()
                .0,
            path
        );
        assert_eq!(
            std::fs::read_to_string(path.join("file.txt")).unwrap(),
            "unfinished review fix\n"
        );
        assert!(attach_review_worktree(&root, &branch, &head, &path).is_err());
        assert_eq!(git(&root, &["branch", "--show-current"]), "main");
    }
}
