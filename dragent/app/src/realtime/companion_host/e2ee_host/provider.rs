use super::*;

// -----------------------------------------------------------------------
// Provider executor (F6: desktop's own `gh` / `glab`)
// -----------------------------------------------------------------------

/// One work item from `gh` / `glab`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItem {
    pub id: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
    pub repo: String,
}

/// Runs `gh` / `glab`. The default shells out with a bounded argv (no
/// shell, so no injection); tests inject a fake.
pub trait ProviderRunner: Send + Sync {
    fn list_github(&self, query: &str, repo: &str) -> Result<Vec<WorkItem>, Failure>;
    fn list_gitlab(&self, query: &str, project: &str) -> Result<Vec<WorkItem>, Failure>;
}

/// Real runner: `gh search issues --include-prs` and
/// `glab issue/mr list`. Timeouts and output caps keep the daemon bounded.
pub struct CliRunner {
    pub timeout: Duration,
    pub max_items: usize,
}

impl Default for CliRunner {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(8),
            max_items: 50,
        }
    }
}

fn check_search(query: &str, scope: &str) -> Result<(), Failure> {
    if query.len() > 256 || scope.len() > 256 {
        return Err(Failure::Invalid);
    }
    if query.contains('\0') || scope.contains('\0') {
        return Err(Failure::Invalid);
    }
    Ok(())
}

fn run_capped(program: &str, args: &[String], timeout: Duration) -> Result<String, Failure> {
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|_| Failure::Unavailable)?;
    let (tx, rx) = mpsc::channel::<std::io::Result<std::process::Output>>();
    std::thread::spawn(move || {
        let out = child.wait_with_output();
        let _ = tx.send(out);
    });
    let output = rx
        .recv_timeout(timeout)
        .map_err(|_| Failure::Unavailable)?
        .map_err(|_| Failure::Unavailable)?;
    if !output.status.success() {
        return Err(Failure::Unavailable);
    }
    let text = String::from_utf8(output.stdout).map_err(|_| Failure::Unavailable)?;
    if text.len() > 512 * 1024 {
        return Err(Failure::Unavailable);
    }
    Ok(text)
}

fn sanitize_item(
    id: &str,
    number: u64,
    title: &str,
    url: &str,
    state: &str,
    repo: &str,
) -> Option<WorkItem> {
    let id = id.trim();
    let url = url.trim();
    let state = state.trim();
    let repo = repo.trim();
    if id.is_empty()
        || id.len() > 256
        || url.is_empty()
        || !url.starts_with("http")
        || url.len() > 2048
    {
        return None;
    }
    if state.len() > 64 || repo.len() > 256 || title.len() > 2048 {
        return None;
    }
    Some(WorkItem {
        id: id.to_string(),
        number,
        title: title.to_string(),
        url: url.to_string(),
        state: state.to_string(),
        repo: repo.to_string(),
    })
}

impl ProviderRunner for CliRunner {
    fn list_github(&self, query: &str, repo: &str) -> Result<Vec<WorkItem>, Failure> {
        check_search(query, repo)?;
        let mut args = vec![
            "search".to_string(),
            "issues".to_string(),
            "--include-prs".to_string(),
            "--json=id,number,title,url,state,repository".to_string(),
            format!("--limit={}", self.max_items.min(50)),
        ];
        if !repo.is_empty() {
            args.push(format!("--repo={}", repo));
        }
        if !query.is_empty() {
            if query.starts_with('-') {
                args.push("--".to_string());
            }
            args.push(query.to_string());
        }
        let raw = run_capped("gh", &args, self.timeout)?;
        let v: Value = serde_json::from_str(&raw).map_err(|_| Failure::Unavailable)?;
        let arr = v.as_array().ok_or(Failure::Unavailable)?;
        let mut out = Vec::new();
        for e in arr.iter().take(self.max_items) {
            let id = e.get("id").and_then(|x| x.as_str()).unwrap_or("");
            let number = e.get("number").and_then(|x| x.as_u64()).unwrap_or(0);
            let title = e.get("title").and_then(|x| x.as_str()).unwrap_or("");
            let url = e.get("url").and_then(|x| x.as_str()).unwrap_or("");
            let state = e.get("state").and_then(|x| x.as_str()).unwrap_or("");
            let repo_name = e
                .get("repository")
                .and_then(|r| r.get("nameWithOwner"))
                .and_then(|x| x.as_str())
                .unwrap_or(repo);
            if let Some(item) = sanitize_item(id, number, title, url, state, repo_name) {
                out.push(item);
            }
        }
        Ok(out)
    }

    fn list_gitlab(&self, query: &str, project: &str) -> Result<Vec<WorkItem>, Failure> {
        check_search(query, project)?;
        let mut issue_args = vec![
            "issue".to_string(),
            "list".to_string(),
            "--all".to_string(),
            "-O=json".to_string(),
            format!("-P={}", self.max_items.min(50)),
        ];
        let mut mr_args = vec![
            "mr".to_string(),
            "list".to_string(),
            "--all".to_string(),
            "-F=json".to_string(),
            format!("-P={}", self.max_items.min(50)),
        ];
        if !query.is_empty() {
            issue_args.push(format!("--search={}", query));
            mr_args.push(format!("--search={}", query));
        }
        if !project.is_empty() {
            issue_args.push("-R".to_string());
            issue_args.push(project.to_string());
            mr_args.push("-R".to_string());
            mr_args.push(project.to_string());
        }
        let raw_issues = run_capped("glab", &issue_args, self.timeout)?;
        let raw_mrs = run_capped("glab", &mr_args, self.timeout)?;
        let mut out = Vec::new();
        for raw in [raw_issues, raw_mrs] {
            let v: Value = serde_json::from_str(&raw).map_err(|_| Failure::Unavailable)?;
            let arr = v.as_array().ok_or(Failure::Unavailable)?;
            for e in arr.iter().take(self.max_items) {
                let id = e.get("id").map(|x| x.to_string()).unwrap_or_default();
                let number = e
                    .get("iid")
                    .and_then(|x| x.as_u64())
                    .or_else(|| e.get("number").and_then(|x| x.as_u64()))
                    .unwrap_or(0);
                let title = e.get("title").and_then(|x| x.as_str()).unwrap_or("");
                let url = e
                    .get("web_url")
                    .and_then(|x| x.as_str())
                    .or_else(|| e.get("url").and_then(|x| x.as_str()))
                    .unwrap_or("");
                let state = e.get("state").and_then(|x| x.as_str()).unwrap_or("");
                if let Some(item) = sanitize_item(&id, number, title, url, state, project) {
                    out.push(item);
                }
                if out.len() >= self.max_items {
                    break;
                }
            }
        }
        Ok(out)
    }
}
