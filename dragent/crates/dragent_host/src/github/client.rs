//! Minimal GitHub REST client for the operations that `gh` only forwarded to
//! REST anyway. Responses keep `gh`'s `--slurp` shape (an array of pages) so the
//! app-side consumers need no changes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::token;
use crate::pull_requests::{remote_identity, Operation};

const LIST_QUERY: &str = r#"query($owner:String!,$name:String!,$first:Int!,$after:String,$states:[PullRequestState!]){repository(owner:$owner,name:$name){pullRequests(first:$first,after:$after,states:$states,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{number title body url state isDraft author{login} baseRefName headRefName headRefOid updatedAt createdAt additions deletions changedFiles reviewDecision mergeable mergeStateStatus labels(first:50){nodes{name}} assignees(first:20){nodes{login}} reviewRequests(first:20){nodes{requestedReviewer{... on User{login} ... on Team{name}}}} commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{__typename ... on CheckRun{status conclusion name} ... on StatusContext{state context}}}}}}}} pageInfo{hasNextPage endCursor}}}}"#;

const SEARCH_QUERY: &str = r#"query($q:String!,$first:Int!,$after:String){search(query:$q,type:ISSUE,first:$first,after:$after){nodes{... on PullRequest{number title url state isDraft author{login} baseRefName headRefName headRefOid updatedAt createdAt additions deletions changedFiles reviewDecision mergeable mergeStateStatus labels(first:50){nodes{name}} assignees(first:20){nodes{login}} reviewRequests(first:20){nodes{requestedReviewer{... on User{login} ... on Team{name}}}} commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{__typename ... on CheckRun{status conclusion name} ... on StatusContext{state context}}}}}}}}} pageInfo{hasNextPage endCursor}}}"#;

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY: u64 = 8 * 1024 * 1024;
const MAX_PAGES: usize = 100;

struct Repo {
    host: String,
    owner: String,
    name: String,
}

struct Client {
    root: PathBuf,
    repo: Repo,
    token: Zeroizing<String>,
    agent: ureq::Agent,
}

/// Run `operation` against GitHub directly, or `None` to let the `gh` path
/// handle it (no repository, no token, or an operation not migrated yet).
pub fn try_execute(root: &Path, operation: &Operation) -> Option<Result<String, String>> {
    let client = Client::new(root)?;
    client.run(operation)
}

impl Client {
    fn new(root: &Path) -> Option<Self> {
        let repo = detect_repo(root)?;
        let token = token::token(&repo.host).ok()?;
        let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
        Some(Self {
            root: root.to_path_buf(),
            repo,
            token,
            agent,
        })
    }

    fn run(&self, operation: &Operation) -> Option<Result<String, String>> {
        let repo = &self.repo;
        let repo_path = format!("{}/{}", repo.owner, repo.name);
        let output = match operation {
            Operation::Files { number } => self.slurp(&format!(
                "/repos/{repo_path}/pulls/{number}/files?per_page=100"
            )),
            Operation::Commit { sha } => self.slurp(&format!("/repos/{repo_path}/commits/{sha}")),
            Operation::Commits { number } => self.slurp(&format!(
                "/repos/{repo_path}/pulls/{number}/commits?per_page=100"
            )),
            Operation::Conversation { number } => self.slurp(&format!(
                "/repos/{repo_path}/issues/{number}/comments?per_page=100"
            )),
            Operation::Reviews { number } => self.slurp(&format!(
                "/repos/{repo_path}/pulls/{number}/reviews?per_page=100"
            )),
            Operation::Branches => self.slurp(&format!("/repos/{repo_path}/branches?per_page=100")),
            Operation::Blob { sha } => {
                self.get_json(&format!("/repos/{repo_path}/git/blobs/{sha}"))
            }
            Operation::Diff { number } => self.get_with_accept(
                &format!("/repos/{repo_path}/pulls/{number}"),
                "application/vnd.github.v3.diff",
            ),
            Operation::Create {
                title,
                body,
                base,
                draft,
                source,
                ..
            } => {
                let payload = json!({
                    "title": title,
                    "body": body,
                    "head": source,
                    "base": base,
                    "draft": draft,
                });
                self.call("POST", &format!("/repos/{repo_path}/pulls"), Some(&payload))
                    .and_then(|text| {
                        let value: Value =
                            serde_json::from_str(&text).map_err(|error| error.to_string())?;
                        Ok(value["html_url"].as_str().unwrap_or(&text).to_string())
                    })
            }
            Operation::Edit {
                number,
                title,
                body,
                base,
            } => {
                let payload = json!({ "title": title, "body": body, "base": base });
                self.call(
                    "PATCH",
                    &format!("/repos/{repo_path}/pulls/{number}"),
                    Some(&payload),
                )
            }
            Operation::Comment { number, body } => {
                let payload = json!({ "body": body });
                self.call(
                    "POST",
                    &format!("/repos/{repo_path}/issues/{number}/comments"),
                    Some(&payload),
                )
            }
            Operation::SetState { number, open } => {
                let payload = json!({ "state": if *open { "open" } else { "closed" } });
                self.call(
                    "PATCH",
                    &format!("/repos/{repo_path}/pulls/{number}"),
                    Some(&payload),
                )
            }
            Operation::UpdateBranch { number, head } => {
                let payload = json!({ "expected_head_sha": head });
                self.call(
                    "PUT",
                    &format!("/repos/{repo_path}/pulls/{number}/update-branch"),
                    Some(&payload),
                )
            }
            Operation::Review {
                number,
                head,
                kind,
                body,
                comments,
            } => {
                let event = match kind {
                    crate::pull_requests::ReviewKind::Comment => "COMMENT",
                    crate::pull_requests::ReviewKind::Approve => "APPROVE",
                    crate::pull_requests::ReviewKind::RequestChanges => "REQUEST_CHANGES",
                };
                let comments: Vec<Value> = comments
                    .iter()
                    .map(|comment| {
                        let mut value = json!({
                            "path": comment.path,
                            "line": comment.line,
                            "side": comment.side,
                            "body": comment.body,
                        });
                        if let Some(start_line) = comment.start_line {
                            value["start_line"] = json!(start_line);
                        }
                        if let Some(start_side) = &comment.start_side {
                            value["start_side"] = json!(start_side);
                        }
                        value
                    })
                    .collect();
                let payload = json!({
                    "commit_id": head,
                    "event": event,
                    "body": body,
                    "comments": comments,
                });
                self.call(
                    "POST",
                    &format!("/repos/{repo_path}/pulls/{number}/reviews"),
                    Some(&payload),
                )
            }
            Operation::Reply {
                number,
                comment,
                body,
            } => {
                let payload = json!({ "body": body });
                self.call(
                    "POST",
                    &format!("/repos/{repo_path}/pulls/{number}/comments/{comment}/replies"),
                    Some(&payload),
                )
            }
            Operation::Metadata {
                number,
                field,
                value,
                remove,
            } => self.metadata(repo_path.as_str(), *number, *field, value, *remove),
            Operation::Rerun { run, failed_only } => {
                let suffix = if *failed_only {
                    "rerun-failed-jobs"
                } else {
                    "rerun"
                };
                self.call(
                    "POST",
                    &format!("/repos/{repo_path}/actions/runs/{run}/{suffix}"),
                    None,
                )
            }
            Operation::Resolve { thread, resolved } => (|| -> Result<String, String> {
                let query = if *resolved {
                    "mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{id isResolved}}}"
                } else {
                    "mutation($id:ID!){unresolveReviewThread(input:{threadId:$id}){thread{id isResolved}}}"
                };
                self.graphql(query, json!({ "id": thread }))?;
                Ok("thread updated".to_string())
            })(),
            Operation::Draft { number, draft } => (|| -> Result<String, String> {
                let id = self.pull_request_node_id(repo_path.as_str(), *number)?;
                let query = if *draft {
                    "mutation($id:ID!){convertPullRequestToDraft(input:{pullRequestId:$id}){pullRequest{id isDraft}}}"
                } else {
                    "mutation($id:ID!){markPullRequestReadyForReview(input:{pullRequestId:$id}){pullRequest{id isDraft}}}"
                };
                self.graphql(query, json!({ "id": id }))?;
                Ok("draft updated".to_string())
            })(),
            Operation::Merge {
                number,
                head,
                method,
                auto,
            } => (|| -> Result<String, String> {
                let id = self.pull_request_node_id(repo_path.as_str(), *number)?;
                let method = graphql_merge_method(*method);
                if *auto {
                    self.graphql(
                        "mutation($id:ID!,$method:PullRequestMergeMethod!){enablePullRequestAutoMerge(input:{pullRequestId:$id,mergeMethod:$method}){pullRequest{id}}}",
                        json!({ "id": id, "method": method }),
                    )?;
                } else {
                    self.graphql(
                        "mutation($id:ID!,$method:PullRequestMergeMethod!,$head:GitObjectID!){mergePullRequest(input:{pullRequestId:$id,mergeMethod:$method,expectedHeadOid:$head}){pullRequest{id merged}}}",
                        json!({ "id": id, "method": method, "head": head }),
                    )?;
                }
                Ok("merged".to_string())
            })(),
            Operation::DisableAutoMerge { number } => (|| -> Result<String, String> {
                let id = self.pull_request_node_id(repo_path.as_str(), *number)?;
                self.graphql(
                    "mutation($id:ID!){disablePullRequestAutoMerge(input:{pullRequestId:$id}){pullRequest{id}}}",
                    json!({ "id": id }),
                )?;
                Ok("auto-merge disabled".to_string())
            })(),
            Operation::OverrideMerge {
                number,
                head,
                method,
                acknowledgement,
            } => (|| -> Result<String, String> {
                let _ = acknowledgement;
                let id = self.pull_request_node_id(repo_path.as_str(), *number)?;
                self.graphql(
                    "mutation($id:ID!,$method:PullRequestMergeMethod!,$head:GitObjectID!){mergePullRequest(input:{pullRequestId:$id,mergeMethod:$method,expectedHeadOid:$head}){pullRequest{id merged}}}",
                    json!({ "id": id, "method": graphql_merge_method(*method), "head": head }),
                )?;
                Ok("merged".to_string())
            })(),
            Operation::Threads { number } => self.threads(*number),
            Operation::List {
                state,
                search,
                limit,
            } => self.list(state, search, *limit),
            Operation::Detail { number } => self.detail(*number),
            Operation::Repository => self.repository(),
            _ => return None,
        };
        Some(output)
    }

    fn graphql_url(&self) -> String {
        if self.repo.host.eq_ignore_ascii_case("github.com") {
            "https://api.github.com/graphql".to_string()
        } else {
            format!("https://{}/api/graphql", self.repo.host)
        }
    }

    fn graphql(&self, query: &str, variables: Value) -> Result<Value, String> {
        let payload = json!({ "query": query, "variables": variables });
        let text = self.call_url("POST", &self.graphql_url(), Some(&payload))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| format!("GitHub returned invalid JSON: {error}"))?;
        if let Some(errors) = value.get("errors").filter(|errors| !errors.is_null()) {
            return Err(format!("GitHub GraphQL: {errors}"));
        }
        Ok(value)
    }

    /// The GraphQL node id mutations act on.
    fn pull_request_node_id(&self, repo_path: &str, number: u64) -> Result<String, String> {
        let text = self.get_json(&format!("/repos/{repo_path}/pulls/{number}"))?;
        let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        value["node_id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "GitHub did not return the pull request id".to_string())
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let output = crate::host_tools::command("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|error| format!("Couldn't run git: {error}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn repository(&self) -> Result<String, String> {
        let repo_path = format!("{}/{}", self.repo.owner, self.repo.name);
        let text = self.get_json(&format!("/repos/{repo_path}"))?;
        let repository: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        let permissions = &repository["permissions"];
        let viewer_permission = if permissions["admin"] == true {
            "ADMIN"
        } else if permissions["push"] == true {
            "WRITE"
        } else {
            "READ"
        };
        let current = self
            .git(&["symbolic-ref", "--quiet", "--short", "HEAD"])
            .unwrap_or_default();
        Ok(json!({
            "defaultBranchRef": {
                "name": repository["default_branch"].as_str().unwrap_or("main"),
            },
            "currentBranch": current.trim(),
            "localBranches": crate::pull_requests::local_branches(&self.root),
            "viewerPermission": viewer_permission,
            "squashMergeAllowed": repository["allow_squash_merge"],
            "mergeCommitAllowed": repository["allow_merge_commit"],
            "rebaseMergeAllowed": repository["allow_rebase_merge"],
            "provider": "github",
        })
        .to_string())
    }

    fn detail(&self, number: u64) -> Result<String, String> {
        let query = r#"query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){number title body url state isDraft author{login ... on User{name}} baseRefName headRefName headRefOid updatedAt createdAt additions deletions changedFiles reviewDecision mergeable mergeStateStatus autoMergeRequest{enabledAt mergeMethod} labels(first:50){nodes{name}} assignees(first:20){nodes{login}} reviewRequests(first:20){nodes{requestedReviewer{... on User{login} ... on Team{name}}}} commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{__typename ... on CheckRun{status conclusion name} ... on StatusContext{state context}}}}}}}}}}"#;
        let page = self.graphql(
            query,
            json!({ "owner": self.repo.owner, "name": self.repo.name, "number": number }),
        )?;
        let pull = &page["data"]["repository"]["pullRequest"];
        if pull.is_null() {
            return Err(format!("Pull request #{number} was not found"));
        }
        let mut detail = pull.clone();
        apply_rollup(&mut detail);
        flatten_connections(&mut detail, &["labels", "assignees", "reviewRequests"]);
        Ok(detail.to_string())
    }

    fn list(&self, state: &str, search: &str, limit: u32) -> Result<String, String> {
        if !["open", "closed", "merged", "all"].contains(&state) {
            return Err("Invalid PR state".into());
        }
        let limit = limit.clamp(1, 500) as usize;
        let searching = !search.trim().is_empty();
        let mut items: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            if items.len() >= limit {
                break;
            }
            let first = (limit - items.len()).min(100) as i64;
            let page = if searching {
                let qualifier = match state {
                    "open" => "is:open ",
                    "closed" => "is:closed ",
                    "merged" => "is:merged ",
                    _ => "",
                };
                let query = format!(
                    "repo:{}/{} is:pr {}{}",
                    self.repo.owner,
                    self.repo.name,
                    qualifier,
                    search.trim()
                );
                self.graphql(
                    SEARCH_QUERY,
                    json!({ "q": query, "first": first, "after": cursor }),
                )?
            } else {
                let states = match state {
                    "open" => json!(["OPEN"]),
                    "closed" => json!(["CLOSED"]),
                    "merged" => json!(["MERGED"]),
                    _ => Value::Null,
                };
                self.graphql(
                    LIST_QUERY,
                    json!({
                        "owner": self.repo.owner,
                        "name": self.repo.name,
                        "first": first,
                        "after": cursor,
                        "states": states,
                    }),
                )?
            };
            let (nodes, has_next, end) = if searching {
                let connection = &page["data"]["search"];
                (
                    connection["nodes"].as_array().cloned().unwrap_or_default(),
                    connection["pageInfo"]["hasNextPage"]
                        .as_bool()
                        .unwrap_or(false),
                    connection["pageInfo"]["endCursor"]
                        .as_str()
                        .map(str::to_string),
                )
            } else {
                let connection = &page["data"]["repository"]["pullRequests"];
                (
                    connection["nodes"].as_array().cloned().unwrap_or_default(),
                    connection["pageInfo"]["hasNextPage"]
                        .as_bool()
                        .unwrap_or(false),
                    connection["pageInfo"]["endCursor"]
                        .as_str()
                        .map(str::to_string),
                )
            };
            for node in nodes {
                if node.is_null() {
                    continue;
                }
                let mut node = node;
                apply_rollup(&mut node);
                flatten_connections(&mut node, &["labels", "assignees", "reviewRequests"]);
                items.push(node);
                if items.len() >= limit {
                    break;
                }
            }
            if !has_next {
                break;
            }
            cursor = end;
        }
        serde_json::to_string(&items).map_err(|error| error.to_string())
    }

    fn threads(&self, number: u64) -> Result<String, String> {
        const QUERY: &str = r#"query($owner:String!,$name:String!,$number:Int!,$endCursor:String){repository(owner:$owner,name:$name){pullRequest(number:$number){reviewThreads(first:100,after:$endCursor){nodes{id isResolved isOutdated path line startLine diffSide comments(first:100){nodes{id databaseId body url createdAt author{login avatarUrl} diffHunk} pageInfo{hasNextPage endCursor}}} pageInfo{hasNextPage endCursor}}}}}"#;
        let mut pages: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let page = self.graphql(
                QUERY,
                json!({
                    "owner": self.repo.owner,
                    "name": self.repo.name,
                    "number": number,
                    "endCursor": cursor,
                }),
            )?;
            let page = self.expand_threads(page)?;
            let connection = &page["data"]["repository"]["pullRequest"]["reviewThreads"];
            let has_next = connection["pageInfo"]["hasNextPage"]
                .as_bool()
                .unwrap_or(false);
            let end = connection["pageInfo"]["endCursor"]
                .as_str()
                .map(str::to_string);
            pages.push(page);
            if !has_next {
                break;
            }
            cursor = end;
        }
        serde_json::to_string(&pages).map_err(|error| error.to_string())
    }

    /// Load the comments past the first 100 in each thread, as `gh`'s
    /// post-processing did.
    fn expand_threads(&self, mut page: Value) -> Result<Value, String> {
        let pending: Vec<(usize, String, String)> = {
            let Some(nodes) =
                page["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"].as_array()
            else {
                return Ok(page);
            };
            nodes
                .iter()
                .enumerate()
                .filter(|(_, thread)| {
                    thread["comments"]["pageInfo"]["hasNextPage"].as_bool() == Some(true)
                })
                .filter_map(|(index, thread)| {
                    Some((
                        index,
                        thread["id"].as_str()?.to_string(),
                        thread["comments"]["pageInfo"]["endCursor"]
                            .as_str()?
                            .to_string(),
                    ))
                })
                .collect()
        };
        for (index, id, mut cursor) in pending {
            for _ in 0..MAX_PAGES {
                let more = self.graphql(
                    "query($id:ID!,$after:String){node(id:$id){... on PullRequestReviewThread{comments(first:100,after:$after){nodes{id databaseId body url createdAt author{login avatarUrl} diffHunk} pageInfo{hasNextPage endCursor}}}}}",
                    json!({ "id": id, "after": cursor }),
                )?;
                let comments = &more["data"]["node"]["comments"];
                if let (Some(more_nodes), Some(existing)) = (
                    comments["nodes"].as_array(),
                    page["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"][index]
                        ["comments"]["nodes"]
                        .as_array_mut(),
                ) {
                    existing.extend(more_nodes.iter().cloned());
                }
                if comments["pageInfo"]["hasNextPage"].as_bool() != Some(true) {
                    break;
                }
                cursor = comments["pageInfo"]["endCursor"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
        }
        Ok(page)
    }

    fn metadata(
        &self,
        repo_path: &str,
        number: u64,
        field: crate::pull_requests::MetadataField,
        value: &str,
        remove: bool,
    ) -> Result<String, String> {
        use crate::pull_requests::MetadataField;
        match (field, remove) {
            (MetadataField::Reviewer, remove) => {
                let path = format!("/repos/{repo_path}/pulls/{number}/requested_reviewers");
                let payload = json!({ "reviewers": [value] });
                if remove {
                    self.call("DELETE", &path, Some(&payload))
                } else {
                    self.call("POST", &path, Some(&payload))
                }
            }
            (MetadataField::Assignee, remove) => {
                let path = format!("/repos/{repo_path}/issues/{number}/assignees");
                let payload = json!({ "assignees": [value] });
                if remove {
                    self.call("DELETE", &path, Some(&payload))
                } else {
                    self.call("POST", &path, Some(&payload))
                }
            }
            (MetadataField::Label, remove) => {
                if remove {
                    self.call(
                        "DELETE",
                        &format!(
                            "/repos/{repo_path}/issues/{number}/labels/{}",
                            encode_path(value)
                        ),
                        None,
                    )
                } else {
                    let payload = json!({ "labels": [value] });
                    self.call(
                        "POST",
                        &format!("/repos/{repo_path}/issues/{number}/labels"),
                        Some(&payload),
                    )
                }
            }
        }
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<String, String> {
        self.call_url(method, &format!("{}{}", self.api_base(), path), body)
    }

    fn call_url(&self, method: &str, url: &str, body: Option<&Value>) -> Result<String, String> {
        let request = self
            .agent
            .request(method, url)
            .set("Authorization", &format!("Bearer {}", self.token.as_str()))
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28")
            .set("User-Agent", "dragent");
        let result = match body {
            Some(body) => request.send_json(body.clone()),
            None => request.call(),
        };
        match result {
            Ok(response) => Ok(read_body(response)),
            Err(ureq::Error::Status(code, response)) => {
                let body = read_body(response);
                Err(format!("GitHub answered {code}: {}", body.trim()))
            }
            Err(ureq::Error::Transport(error)) => Err(format!("Couldn't reach GitHub: {error}")),
        }
    }

    fn api_base(&self) -> String {
        if self.repo.host.eq_ignore_ascii_case("github.com") {
            "https://api.github.com".to_string()
        } else {
            format!("https://{}/api/v3", self.repo.host)
        }
    }

    fn request(&self, url: &str, accept: &str) -> Result<ureq::Response, String> {
        let request = self
            .agent
            .get(url)
            .set("Authorization", &format!("Bearer {}", self.token.as_str()))
            .set("Accept", accept)
            .set("X-GitHub-Api-Version", "2022-11-28")
            .set("User-Agent", "dragent");
        match request.call() {
            Ok(response) => Ok(response),
            Err(ureq::Error::Status(code, response)) => {
                let body = read_body(response);
                Err(format!("GitHub answered {code}: {}", body.trim()))
            }
            Err(ureq::Error::Transport(error)) => Err(format!("Couldn't reach GitHub: {error}")),
        }
    }

    fn get_json(&self, path: &str) -> Result<String, String> {
        let url = format!("{}{}", self.api_base(), path);
        let response = self.request(&url, "application/vnd.github+json")?;
        Ok(read_body(response))
    }

    fn get_with_accept(&self, path: &str, accept: &str) -> Result<String, String> {
        let url = format!("{}{}", self.api_base(), path);
        let response = self.request(&url, accept)?;
        Ok(read_body(response))
    }

    /// Collect every page as its own JSON value, matching `gh api --paginate
    /// --slurp`.
    fn slurp(&self, path: &str) -> Result<String, String> {
        let mut url = format!("{}{}", self.api_base(), path);
        let mut pages: Vec<Value> = Vec::new();
        for _ in 0..MAX_PAGES {
            let response = self.request(&url, "application/vnd.github+json")?;
            let next = next_link(&response);
            let body = read_body(response);
            let page: Value = serde_json::from_str(&body)
                .map_err(|error| format!("GitHub returned invalid JSON: {error}"))?;
            pages.push(page);
            match next {
                Some(next) => url = next,
                None => break,
            }
        }
        serde_json::to_string(&pages).map_err(|error| error.to_string())
    }
}

/// Run a raw GitHub REST request for callers outside the pull-request
/// surface, or `None` to let them fall back to the CLI.
pub fn api(
    root: &Path,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Option<Result<String, String>> {
    let client = Client::new(root)?;
    Some(client.call(method, path, body))
}

/// Check a token against `/user` and return the login it belongs to.
pub fn verify_token(host: &str, token: &str) -> Result<String, String> {
    let base = if host.eq_ignore_ascii_case("github.com") {
        "https://api.github.com".to_string()
    } else {
        format!("https://{host}/api/v3")
    };
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let response = agent
        .get(&format!("{base}/user"))
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "dragent")
        .call();
    match response {
        Ok(response) => {
            let text = read_body(response);
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("GitHub returned invalid JSON: {error}"))?;
            value["login"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "GitHub did not say which account the token belongs to".to_string())
        }
        Err(ureq::Error::Status(401, _)) => Err(
            "GitHub rejected the token. Check that it is valid and has repo access.".to_string(),
        ),
        Err(ureq::Error::Status(code, response)) => Err(format!(
            "GitHub answered {code}: {}",
            read_body(response).trim()
        )),
        Err(ureq::Error::Transport(error)) => Err(format!("Couldn't reach GitHub: {error}")),
    }
}

/// `owner/name` for the workspace repository.
pub fn repository_slug(root: &Path) -> Option<String> {
    detect_repo(root).map(|repo| format!("{}/{}", repo.owner, repo.name))
}

/// The signed-in GitHub login, from the token alone (no repository needed).
pub fn user_login() -> Option<Result<String, String>> {
    let token = token::token("github.com").ok()?;
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let response = agent
        .get("https://api.github.com/user")
        .set("Authorization", &format!("Bearer {}", token.as_str()))
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "dragent")
        .call();
    Some(match response {
        Ok(response) => {
            let text = read_body(response);
            match serde_json::from_str::<Value>(&text) {
                Ok(value) => Ok(value["login"].as_str().unwrap_or_default().to_string()),
                Err(error) => Err(format!("GitHub returned invalid JSON: {error}")),
            }
        }
        Err(ureq::Error::Status(code, response)) => Err(format!(
            "GitHub answered {code}: {}",
            read_body(response).trim()
        )),
        Err(ureq::Error::Transport(error)) => Err(format!("Couldn't reach GitHub: {error}")),
    })
}

/// The open pull request for the current branch, if any, straight from the
/// API: number and web URL.
pub fn current_pull_request(root: &Path) -> Option<Result<Option<(u64, String)>, String>> {
    let client = Client::new(root)?;
    Some((|| {
        let branch = client
            .git(&["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_string();
        if branch.is_empty() || branch == "HEAD" {
            return Ok(None);
        }
        let repo_path = format!("{}/{}", client.repo.owner, client.repo.name);
        let text = client.get_json(&format!(
            "/repos/{repo_path}/pulls?head={}:{branch}&state=open&per_page=1",
            client.repo.owner
        ))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| format!("GitHub returned invalid JSON: {error}"))?;
        let Some(pull) = value.as_array().and_then(|pulls| pulls.first()) else {
            return Ok(None);
        };
        Ok(Some((
            pull["number"].as_u64().unwrap_or(0),
            pull["html_url"].as_str().unwrap_or_default().to_string(),
        )))
    })())
}

/// Push-free pull request creation from the current branch: the last
/// commit's subject and body, into the repository's default branch.
pub fn create_pull_request_from_head(root: &Path) -> Option<Result<String, String>> {
    let client = Client::new(root)?;
    Some((|| {
        let branch = client
            .git(&["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_string();
        if branch.is_empty() || branch == "HEAD" {
            return Err("Check out a branch before creating the pull request.".to_string());
        }
        let repo_path = format!("{}/{}", client.repo.owner, client.repo.name);
        let repository: Value =
            serde_json::from_str(&client.get_json(&format!("/repos/{repo_path}"))?)
                .map_err(|error| error.to_string())?;
        let base = repository["default_branch"]
            .as_str()
            .unwrap_or("main")
            .to_string();
        if base == branch {
            return Err(
                "The current branch is the default branch; check out a feature branch first."
                    .to_string(),
            );
        }
        let title = client
            .git(&["log", "-1", "--format=%s"])?
            .trim()
            .to_string();
        if title.is_empty() {
            return Err("There is no commit to describe the pull request.".to_string());
        }
        let body = client
            .git(&["log", "-1", "--format=%b"])
            .unwrap_or_default();
        let payload = json!({
            "title": title,
            "body": body.trim(),
            "head": branch,
            "base": base,
            "draft": false,
        });
        let text = client.call("POST", &format!("/repos/{repo_path}/pulls"), Some(&payload))?;
        let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        Ok(value["html_url"].as_str().unwrap_or_default().to_string())
    })())
}

/// Run a GitHub GraphQL query for callers outside the pull-request surface.
pub fn graphql(root: &Path, query: &str, variables: Value) -> Option<Result<Value, String>> {
    let client = Client::new(root)?;
    Some(client.graphql(query, variables))
}

/// The workspace repository's web URL, without asking `gh`.
pub fn repository_url(root: &Path) -> Option<String> {
    let repo = detect_repo(root)?;
    Some(format!(
        "https://{}/{}/{}",
        repo.host, repo.owner, repo.name
    ))
}

fn detect_repo(root: &Path) -> Option<Repo> {
    let output = crate::host_tools::command("git")
        .args(["remote", "-v"])
        .current_dir(root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let remotes = String::from_utf8_lossy(&output.stdout);
    let mut urls: Vec<(String, String)> = Vec::new();
    for line in remotes.lines() {
        let mut words = line.split_whitespace();
        let name = words.next()?;
        let url = words.next()?;
        if !urls.iter().any(|(known, _)| known == name) {
            urls.push((name.to_string(), url.to_string()));
        }
    }
    let url = urls
        .iter()
        .find(|(name, _)| name == "origin")
        .or_else(|| urls.first())
        .map(|(_, url)| url.clone())?;
    let (host, path) = remote_identity(&url)?;
    let (owner, name) = path.split_once('/')?;
    Some(Repo {
        host,
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

/// Turn the nested `statusCheckRollup.contexts.nodes` into the flat array
/// `gh --json` emits.
fn apply_rollup(value: &mut Value) {
    let contexts = value["commits"]["nodes"]
        .as_array()
        .and_then(|nodes| nodes.first())
        .map(|commit| commit["commit"]["statusCheckRollup"]["contexts"]["nodes"].clone())
        .unwrap_or_else(|| json!([]));
    value["statusCheckRollup"] = contexts;
}

fn flatten_connections(value: &mut Value, keys: &[&str]) {
    for key in keys {
        let nodes = value[*key]["nodes"].clone();
        if nodes.is_array() {
            value[*key] = nodes;
        }
    }
}

fn graphql_merge_method(method: crate::pull_requests::MergeMethod) -> &'static str {
    use crate::pull_requests::MergeMethod;
    match method {
        MergeMethod::Squash => "SQUASH",
        MergeMethod::Merge => "MERGE",
        MergeMethod::Rebase => "REBASE",
    }
}

fn encode_path(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn read_body(response: ureq::Response) -> String {
    let mut body = String::new();
    let _ = response
        .into_reader()
        .take(MAX_BODY)
        .read_to_string(&mut body);
    body
}

fn next_link(response: &ureq::Response) -> Option<String> {
    next_link_from_header(response.header("link")?)
}

fn next_link_from_header(link: &str) -> Option<String> {
    for part in link.split(',') {
        let part = part.trim();
        if part.contains("rel=\"next\"") {
            let start = part.find('<')? + 1;
            let end = part.find('>')?;
            return Some(part[start..end].to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{encode_path, next_link_from_header};

    #[test]
    fn the_next_page_is_read_from_the_link_header() {
        let header = "<https://api.github.com/repositories/1/pulls/2/files?page=2>; rel=\"next\", <https://api.github.com/repositories/1/pulls/2/files?page=9>; rel=\"last\"";
        assert_eq!(
            next_link_from_header(header).as_deref(),
            Some("https://api.github.com/repositories/1/pulls/2/files?page=2")
        );
        assert_eq!(next_link_from_header("<https://x/y>; rel=\"last\""), None);
    }

    #[test]
    fn label_paths_are_percent_encoded() {
        assert_eq!(encode_path("bug fix/1"), "bug%20fix%2F1");
        assert_eq!(encode_path("a-b_c.d~e"), "a-b_c.d~e");
    }
}
