//! Pull requests and issues a link names: reading their addresses, fetching
//! them with the code-review client the app already has, and finding the
//! ones a turn opened. Everything here runs off the interface thread; the
//! results are plain data the store caches.

use std::path::Path;

use dragent_viewer::terminal::render::block_output::{find_terminal_links, TerminalLinkKind};
use dragent_viewer::terminal::render::markdown_links::{
    RepoRef, PULL_CLOSED, PULL_DRAFT, PULL_MERGED, PULL_OPEN,
};
use serde_json::Value;

use crate::chat::layout::{Step, StepKind};

/// Whether an address names a pull request or an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    Pull,
    Issue,
}

/// One pull request or issue an address names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PullRef {
    pub host: String,
    pub owner: String,
    pub repo: String,
    pub kind: RefKind,
    pub number: u64,
    /// The address as written.
    pub url: String,
}

impl PullRef {
    /// Cache key: the same pull request under any written form.
    pub fn key(&self) -> String {
        let kind = match self.kind {
            RefKind::Pull => "pull",
            RefKind::Issue => "issue",
        };
        format!(
            "{}/{}/{}#{kind}:{}",
            self.host.to_ascii_lowercase(),
            self.owner.to_ascii_lowercase(),
            self.repo.to_ascii_lowercase(),
            self.number
        )
    }

    /// `owner/repo`, for showing.
    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }

    /// Whether this is the repository the chat works in. A nested group path
    /// (`group/sub/repo` on GitLab) still matches its last two parts.
    pub fn matches_repo(&self, repo: &RepoRef) -> bool {
        if !self.host.eq_ignore_ascii_case(&repo.host)
            || !self.repo.eq_ignore_ascii_case(&repo.name)
        {
            return false;
        }
        let owner = self.owner.to_ascii_lowercase();
        let theirs = repo.owner.to_ascii_lowercase();
        owner == theirs || owner.ends_with(&format!("/{theirs}"))
    }

    /// Addresses this same pull request or issue is written by, so a fetched
    /// tone finds every spelling of its link.
    pub fn spellings(&self) -> Vec<String> {
        let base = format!("https://{}/{}/{}", self.host, self.owner, self.repo);
        let n = self.number;
        vec![
            self.url.clone(),
            format!("{base}/pull/{n}"),
            format!("{base}/issues/{n}"),
            format!("{base}/-/merge_requests/{n}"),
            format!("{base}/-/issues/{n}"),
            format!("{base}/pull-requests/{n}"),
        ]
    }
}

fn leading_number(segment: &str) -> Option<u64> {
    let digits: String = segment.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// The pull request or issue `url` names, on a host the app reads pull
/// requests from (GitHub, GitLab, Bitbucket), or on `repo_host` with the
/// same address shapes. Anything else is a plain web link.
pub fn classify(url: &str, repo_host: Option<&str>) -> Option<PullRef> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
    let kind_at =
        |kind: RefKind, number_at: usize, owner: String, repo: String| -> Option<PullRef> {
            Some(PullRef {
                host: host.clone(),
                owner,
                repo,
                kind,
                number: leading_number(segs.get(number_at)?)?,
                url: url.to_string(),
            })
        };
    if host == "bitbucket.org" {
        if segs.len() >= 4 {
            return match segs[2] {
                "pull-requests" => kind_at(RefKind::Pull, 3, segs[0].into(), segs[1].into()),
                "issues" => kind_at(RefKind::Issue, 3, segs[0].into(), segs[1].into()),
                _ => None,
            };
        }
        return None;
    }
    if host.contains("gitlab") {
        let dash = segs.iter().position(|s| *s == "-")?;
        if dash >= 2 && segs.len() > dash + 2 {
            let repo = segs[dash - 1].to_string();
            let owner = segs[..dash - 1].join("/");
            return match segs[dash + 1] {
                "merge_requests" | "merge-requests" => {
                    kind_at(RefKind::Pull, dash + 2, owner, repo)
                }
                "issues" => kind_at(RefKind::Issue, dash + 2, owner, repo),
                _ => None,
            };
        }
        return None;
    }
    if repo_host.is_some_and(|h| h.eq_ignore_ascii_case(&host)) {
        if let Some(dash) = segs.iter().position(|s| *s == "-") {
            if dash >= 2 && segs.len() > dash + 2 {
                let repo = segs[dash - 1].to_string();
                let owner = segs[..dash - 1].join("/");
                return match segs[dash + 1] {
                    "merge_requests" | "merge-requests" => {
                        kind_at(RefKind::Pull, dash + 2, owner, repo)
                    }
                    "issues" => kind_at(RefKind::Issue, dash + 2, owner, repo),
                    _ => None,
                };
            }
        }
    }
    let github_shaped =
        host == "github.com" || repo_host.is_some_and(|h| h.eq_ignore_ascii_case(&host));
    if github_shaped && segs.len() >= 4 {
        return match segs[2] {
            "pull" | "pulls" => kind_at(RefKind::Pull, 3, segs[0].into(), segs[1].into()),
            "issues" => kind_at(RefKind::Issue, 3, segs[0].into(), segs[1].into()),
            _ => None,
        };
    }
    None
}

/// `#123` and `owner/repo#123` in `text`, named against `repo`. Mirrors the
/// shorthand the reply renderer links.
pub fn shorthand_refs(text: &str, repo: &RepoRef) -> Vec<PullRef> {
    let bytes = text.as_bytes();
    let wordy =
        |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'/' | b'#' | b'~');
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'#' {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        let number: Option<u64> = (end > i + 1
            && (end == bytes.len() || !bytes[end].is_ascii_alphanumeric()))
        .then(|| text[i + 1..end].parse().ok())
        .flatten();
        let Some(number) = number else {
            i += 1;
            continue;
        };
        let mut r = i;
        while r > 0
            && (bytes[r - 1].is_ascii_alphanumeric() || matches!(bytes[r - 1], b'_' | b'.' | b'-'))
        {
            r -= 1;
        }
        let mut named = None;
        if r > 0 && r < i && bytes[r - 1] == b'/' {
            let mut o = r - 1;
            while o > 0 && (bytes[o - 1].is_ascii_alphanumeric() || bytes[o - 1] == b'-') {
                o -= 1;
            }
            if o < r - 1 && (o == 0 || !wordy(bytes[o - 1])) {
                named = Some(PullRef {
                    host: repo.host.clone(),
                    owner: text[o..r - 1].to_string(),
                    repo: text[r..i].to_string(),
                    kind: RefKind::Issue,
                    number,
                    url: repo.issue_url(&text[o..r - 1], &text[r..i], number),
                });
            }
        }
        if named.is_none() && (i == 0 || !wordy(bytes[i - 1])) {
            named = Some(PullRef {
                host: repo.host.clone(),
                owner: repo.owner.clone(),
                repo: repo.name.clone(),
                kind: RefKind::Issue,
                number,
                url: repo.issue_url(&repo.owner, &repo.name, number),
            });
        }
        if let Some(named) = named {
            out.push(named);
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Where a pull request or issue has got to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl PullState {
    /// The tone the renderer colours its link with.
    pub fn tone(self) -> u8 {
        match self {
            PullState::Open => PULL_OPEN,
            PullState::Draft => PULL_DRAFT,
            PullState::Merged => PULL_MERGED,
            PullState::Closed => PULL_CLOSED,
        }
    }

    /// The word for it, as drawn.
    pub fn label(self) -> String {
        let (key, english) = match self {
            PullState::Open => ("chat.link-card.open", "Open"),
            PullState::Draft => ("reviews.status.draft", "Draft"),
            PullState::Merged => ("reviews.status.merged", "Merged"),
            PullState::Closed => ("reviews.status.closed", "Closed"),
        };
        crate::i18n::translate(key, english)
    }
}

/// Checks on the latest commit, counted up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Checks {
    pub passed: u32,
    pub failed: u32,
    pub running: u32,
}

impl Checks {
    fn count(items: &[Value]) -> Checks {
        use crate::pull_requests::data::{check_state, CheckState};
        let mut checks = Checks::default();
        for item in items {
            match check_state(item) {
                CheckState::Pass => checks.passed += 1,
                CheckState::Fail => checks.failed += 1,
                CheckState::Running => checks.running += 1,
                CheckState::Skipped => {}
            }
        }
        checks
    }
}

/// A pull request or issue as its card shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct PullInfo {
    pub kind: RefKind,
    pub number: u64,
    pub title: String,
    pub state: PullState,
    pub author: String,
    /// As the provider gave it (RFC 3339).
    pub created_at: String,
    pub head_ref: String,
    pub base_ref: String,
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    pub checks: Option<Checks>,
    pub url: String,
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn rollup(value: &Value) -> Option<Checks> {
    let items = match &value["statusCheckRollup"] {
        Value::Array(items) => items.clone(),
        other => other["nodes"]
            .as_array()
            .cloned()
            .or_else(|| other["contexts"].as_array().cloned())
            .or_else(|| other["contexts"]["nodes"].as_array().cloned())
            .unwrap_or_default(),
    };
    (value["statusCheckRollup"] != Value::Null).then(|| Checks::count(&items))
}

/// A pull request out of the code-review client's detail answer. GitHub and
/// GitLab answers share these field names there.
pub fn info_from_detail(reference: &PullRef, value: &Value) -> PullInfo {
    let state = match text_of(value, "state") {
        "MERGED" => PullState::Merged,
        "CLOSED" => PullState::Closed,
        _ if value["isDraft"].as_bool().unwrap_or(false) => PullState::Draft,
        _ => PullState::Open,
    };
    PullInfo {
        kind: reference.kind,
        number: reference.number,
        title: text_of(value, "title").to_string(),
        state,
        author: text_of(&value["author"], "login").to_string(),
        created_at: text_of(value, "createdAt").to_string(),
        head_ref: text_of(value, "headRefName").to_string(),
        base_ref: text_of(value, "baseRefName").to_string(),
        additions: value["additions"].as_u64().map(|n| n as u32),
        deletions: value["deletions"].as_u64().map(|n| n as u32),
        checks: rollup(value),
        url: {
            let url = text_of(value, "url");
            if url.is_empty() {
                reference.url.clone()
            } else {
                url.to_string()
            }
        },
    }
}

/// An issue (or a pull request reached as one) out of the GitHub issue answer.
pub fn info_from_issue(reference: &PullRef, value: &Value) -> PullInfo {
    PullInfo {
        kind: reference.kind,
        number: reference.number,
        title: text_of(value, "title").to_string(),
        state: if text_of(value, "state") == "closed" {
            PullState::Closed
        } else {
            PullState::Open
        },
        author: text_of(&value["user"], "login").to_string(),
        created_at: text_of(value, "created_at").to_string(),
        head_ref: String::new(),
        base_ref: String::new(),
        additions: None,
        deletions: None,
        checks: None,
        url: {
            let url = text_of(value, "html_url");
            if url.is_empty() {
                reference.url.clone()
            } else {
                url.to_string()
            }
        },
    }
}

/// Fetch one pull request or issue through the app's existing clients.
/// Blocking; background only. `Some(repo)` is the chat's own repository,
/// which the folder-based clients can only read.
pub fn fetch(folder: &Path, reference: &PullRef) -> Result<PullInfo, String> {
    use dragent_host::pull_requests::Operation;
    let target = crate::pull_requests::data::Target {
        root: folder.to_path_buf(),
        label: reference.slug(),
    };
    if reference.kind == RefKind::Pull {
        let detail = crate::pull_requests::data::json(
            &target,
            Operation::Detail {
                number: reference.number,
            },
        )?;
        return Ok(info_from_detail(reference, &detail));
    }
    // An issue number may still be a pull request: read it as one first.
    if let Ok(detail) = crate::pull_requests::data::json(
        &target,
        Operation::Detail {
            number: reference.number,
        },
    ) {
        return Ok(info_from_detail(reference, &detail));
    }
    let path = format!(
        "/repos/{}/{}/issues/{}",
        reference.owner, reference.repo, reference.number
    );
    match dragent_host::github::api(folder, "GET", &path, None) {
        Some(Ok(text)) => {
            let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            Ok(info_from_issue(reference, &value))
        }
        Some(Err(why)) => Err(why),
        None => Err(crate::i18n::translate(
            "chat.link-card.unavailable",
            "This repository's pull requests can't be read here.",
        )),
    }
}

// ── Pull requests a turn opened ───────────────────────────────────────────────

/// One finished step, with what the caller knows of its command, tool name
/// and output. The lead fills it from the conversation's step details.
pub struct StepInfo<'a> {
    pub step: &'a Step,
    /// The command it ran, when it ran one.
    pub command: &'a str,
    /// The tool's own name, when it called one.
    pub name: &'a str,
    /// What it printed.
    pub output: &'a str,
}

/// The pull requests `steps` opened: finished steps whose command created
/// one (`gh pr create`, its printed address read back), and finished tool
/// calls named `create_pull_request…` whose output names one.
pub fn opened_pulls(steps: &[StepInfo]) -> Vec<PullRef> {
    let mut out: Vec<PullRef> = Vec::new();
    for info in steps {
        let step = info.step;
        if step.running || step.failed {
            continue;
        }
        let by_command = step.kind == StepKind::Execute && creates_by_command(info.command);
        let by_tool = info.name.contains("create_pull_request");
        if !by_command && !by_tool {
            continue;
        }
        for found in find_terminal_links(info.output) {
            let TerminalLinkKind::Url(url) = found.kind else {
                continue;
            };
            let Some(reference) = classify(&url, None) else {
                continue;
            };
            if reference.kind == RefKind::Pull && !out.contains(&reference) {
                out.push(reference);
            }
        }
    }
    out
}

/// A command that creates a pull request: `gh pr create …` (flags allowed
/// after `create`, never changing the words before it).
fn creates_by_command(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.windows(2).any(|pair| pair == ["pr", "create"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(url: &str) -> PullRef {
        classify(url, None).unwrap_or_else(|| panic!("no reference in {url}"))
    }

    #[test]
    fn addresses_of_each_host_read_as_the_same_pull() {
        let github = reference("https://github.com/o/r/pull/123");
        assert_eq!((github.kind, github.number), (RefKind::Pull, 123));
        assert_eq!(github.slug(), "o/r");
        assert_eq!(
            reference("https://github.com/o/r/issues/7#issuecomment-1").kind,
            RefKind::Issue
        );
        assert_eq!(reference("https://github.com/o/r/pull/9/files").number, 9);
        let gitlab = reference("https://gitlab.example/group/sub/thing/-/merge_requests/4");
        assert_eq!(
            (gitlab.owner.as_str(), gitlab.repo.as_str()),
            ("group/sub", "thing")
        );
        assert_eq!(
            reference("https://bitbucket.org/ws/r/pull-requests/5").kind,
            RefKind::Pull
        );
        assert!(classify("https://example.com/o/r/pull/1", None).is_none());
        let repo = RepoRef {
            host: "git.corp.example".into(),
            owner: "o".into(),
            name: "r".into(),
        };
        assert!(classify(
            "https://git.corp.example/o/r/pull/2",
            Some("git.corp.example")
        )
        .is_some());
        assert!(github.matches_repo(&RepoRef {
            host: "github.com".into(),
            owner: "o".into(),
            name: "r".into(),
        }));
        assert!(!github.matches_repo(&RepoRef {
            host: "github.com".into(),
            owner: "other".into(),
            name: "r".into(),
        }));
        assert!(gitlab.matches_repo(&RepoRef {
            host: "gitlab.example".into(),
            owner: "sub".into(),
            name: "thing".into(),
        }));
    }

    #[test]
    fn shorthands_name_their_reference() {
        let repo = RepoRef {
            host: "github.com".into(),
            owner: "o".into(),
            name: "r".into(),
        };
        let found = shorthand_refs("Fixed #123, see x/y#45, ignore C#9 and a#2b.", &repo);
        let got: Vec<(u64, String)> = found.iter().map(|r| (r.number, r.slug())).collect();
        assert_eq!(got, [(123, "o/r".to_string()), (45, "x/y".to_string())]);
    }

    #[test]
    fn a_detail_answer_reads_as_a_card() {
        let info = info_from_detail(
            &reference("https://github.com/o/r/pull/3"),
            &serde_json::json!({
                "number": 3, "title": "Add thing", "state": "OPEN", "isDraft": true,
                "author": {"login": "kim"}, "createdAt": "2026-12-20T10:00:00Z",
                "headRefName": "feat", "baseRefName": "main", "additions": 41, "deletions": 7,
                "url": "https://github.com/o/r/pull/3",
                "statusCheckRollup": [
                    {"status": "COMPLETED", "conclusion": "SUCCESS"},
                    {"status": "COMPLETED", "conclusion": "FAILURE"},
                    {"status": "IN_PROGRESS"}
                ]
            }),
        );
        assert_eq!(info.state, PullState::Draft);
        assert_eq!(info.state.tone(), PULL_DRAFT);
        assert_eq!(
            info.checks,
            Some(Checks {
                passed: 1,
                failed: 1,
                running: 1
            })
        );
        assert_eq!(info.head_ref, "feat");
    }

    #[test]
    fn pull_state_tones_match_the_review_screens() {
        assert_eq!(PullState::Open.tone(), PULL_OPEN);
        assert_eq!(PullState::Merged.tone(), PULL_MERGED);
        assert_eq!(PullState::Closed.tone(), PULL_CLOSED);
    }

    fn step(kind: StepKind, label: &str, running: bool, failed: bool) -> Step {
        Step {
            id: "s".into(),
            kind,
            verb: None,
            file: None,
            label: label.into(),
            mono: kind == StepKind::Execute,
            detail: None,
            added: None,
            removed: None,
            running,
            failed,
            started_at: None,
        }
    }

    #[test]
    fn created_pulls_are_found_in_finished_steps_only() {
        let command = step(StepKind::Execute, "gh pr create --fill", false, false);
        let running = step(StepKind::Execute, "gh pr create --fill", true, false);
        let tool = step(StepKind::Other, "github: create pull request", false, false);
        let failed = step(StepKind::Other, "github: create pull request", false, true);
        let steps = [
            StepInfo {
                step: &command,
                command: "gh pr create --fill",
                name: "",
                output:
                    "Creating pull request for feat into main\nhttps://github.com/o/r/pull/12\n",
            },
            StepInfo {
                step: &running,
                command: "gh pr create --fill",
                name: "",
                output: "https://github.com/o/r/pull/99",
            },
            StepInfo {
                step: &tool,
                command: "",
                name: "mcp__github__create_pull_request",
                output: "{\"html_url\": \"https://github.com/o/r/pull/12\"}",
            },
            StepInfo {
                step: &failed,
                command: "",
                name: "create_pull_request",
                output: "https://github.com/o/r/pull/55",
            },
            StepInfo {
                step: &command,
                command: "cargo test",
                name: "",
                output: "see https://github.com/o/r/pull/77",
            },
        ];
        let found = opened_pulls(&steps);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].number, 12);
    }
}
