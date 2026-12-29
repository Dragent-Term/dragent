//! Multi-repo project members: the anchor folder a project was added from
//! and the repositories / folders that belong to it.
//!
//! A project is added at an *anchor* root. When that folder is itself a
//! git repository it is the anchor member and nested repositories inside
//! it may also be members. When it is a plain folder, its direct child
//! directories that are git repositories become members. Plain
//! (non-git) folders may be members too (kind = folder).
//!
//! Single-repository projects store nothing here: their members are
//! implicit (the project root itself). `anchor_root` becoming `Some`
//! marks the member list as explicit, even when it is empty (the user
//! removed every member).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What a member folder is: a git repository, or a plain folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemberKind {
    #[default]
    GitRepo,
    Folder,
}

impl MemberKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::GitRepo => crate::i18n::intern_label(crate::i18n::translate("settings.project_members.repository", "Repository")),
            Self::Folder => crate::i18n::intern_label(crate::i18n::translate("settings.project_members.folder", "Folder")),
        }
    }
    pub fn is_git(self) -> bool {
        matches!(self, Self::GitRepo)
    }
}

fn default_remote() -> String {
    "origin".to_string()
}

/// One repository or folder belonging to a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMember {
    /// Absolute source path of the member folder.
    pub source_path: String,
    #[serde(default)]
    pub kind: MemberKind,
    /// Git remote name used for this member (`origin` unless changed).
    /// Meaningless for folder members; kept so the shape stays uniform.
    #[serde(default = "default_remote")]
    pub remote: String,
    /// Branch new work for this member starts from, when chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
}

impl ProjectMember {
    pub fn name(&self) -> String {
        display_name_for(Path::new(&self.source_path))
    }

    pub fn effective_remote(&self) -> &str {
        let remote = self.remote.trim();
        if remote.is_empty() {
            "origin"
        } else {
            remote
        }
    }
}

/// The folder's own name, or the whole path when it has none (a root).
pub fn display_name_for(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

/// True when `path` has a `.git` entry (directory for a checkout, file
/// for a linked worktree / submodule). Remote folders answer from the
/// cached background stat, never the local stand-in.
pub fn is_git_dir(path: &Path) -> bool {
    if crate::remote_fs::is_remote(path) {
        return crate::remote_probe::exists_cached(&path.join(".git"));
    }
    path.join(".git").exists()
}

fn member_for_path(path: &Path) -> ProjectMember {
    let kind = if is_git_dir(path) {
        MemberKind::GitRepo
    } else {
        MemberKind::Folder
    };
    ProjectMember {
        source_path: path.display().to_string(),
        kind,
        remote: default_remote(),
        base_branch: None,
    }
}

/// The member for an existing directory path, if it is a directory.
/// Remote paths keep the member (the machine decides reachability), like
/// remote project roots elsewhere.
pub fn member_at_path(path: &Path) -> Option<ProjectMember> {
    if crate::remote_fs::is_remote(path) {
        return Some(member_for_path(path));
    }
    path.is_dir().then(|| member_for_path(path))
}

/// How long a remote anchor scan is trusted before a background refresh.
const SCAN_TTL: std::time::Duration = std::time::Duration::from_secs(60);

static SCAN_CACHE: std::sync::LazyLock<crate::remote_probe::ProbeCache<Vec<ProjectMember>>> =
    std::sync::LazyLock::new(crate::remote_probe::ProbeCache::new);

/// Forget remembered remote scans (machine connected or gone, terminal
/// finished). Called from `remote_fs::forget_cached`.
pub fn forget_scan_cache() {
    SCAN_CACHE.forget();
}

/// Scan a remote anchor on the calling thread: list it on its machine and
/// classify each direct child by whether it holds a `.git`. For background
/// callers only (they already run off the UI thread).
fn scan_anchor_remote(anchor: &Path) -> Vec<ProjectMember> {
    fn git_member(path: &Path) -> ProjectMember {
        ProjectMember {
            source_path: path.display().to_string(),
            kind: MemberKind::GitRepo,
            remote: default_remote(),
            base_branch: None,
        }
    }
    let mut members = Vec::new();
    if crate::remote_fs::exists(&anchor.join(".git")) {
        members.push(git_member(anchor));
    }
    if let Ok(entries) = crate::remote_fs::list(anchor) {
        let mut children: Vec<PathBuf> = Vec::new();
        for entry in &entries {
            if !entry.directory {
                continue;
            }
            let name = entry.path.rsplit('/').next().unwrap_or_default();
            if name.is_empty() || name.starts_with('.') {
                continue;
            }
            let child = anchor.join(name);
            if crate::remote_fs::exists(&child.join(".git")) {
                children.push(child);
            }
        }
        children.sort();
        for child in children {
            if child != anchor {
                members.push(git_member(&child));
            }
        }
    }
    members
}

/// Scan an anchor folder for members, waiting for the answer. For
/// background callers (a remote scan is an SSH round trip per child);
/// UI paths use [`scan_anchor`], which answers from the background cache.
pub fn scan_anchor_blocking(anchor: &Path) -> Vec<ProjectMember> {
    if crate::remote_fs::is_remote(anchor) {
        let scanned = scan_anchor_remote(anchor);
        SCAN_CACHE.insert(anchor.to_path_buf(), scanned.clone());
        return scanned;
    }
    scan_anchor(anchor)
}

/// Scan an anchor folder for members.
///
/// Direct child directories that are git repositories become members —
/// whether or not a root `.gitignore` would hide them (ignore rules are
/// never consulted). When the anchor itself is a git repository it is
/// included as the first (anchor) member, followed by any nested
/// repositories among its direct children. Results are sorted with the
/// anchor first, then by path.
///
/// Remote anchors are classified on their machine in the background
/// (see [`scan_anchor_blocking`]): a cold ask starts the scan and answers
/// empty, a stale ask returns the remembered members while refreshing.
pub fn scan_anchor(anchor: &Path) -> Vec<ProjectMember> {
    if crate::remote_fs::is_remote(anchor) {
        return SCAN_CACHE
            .peek(anchor, SCAN_TTL, |probe| scan_anchor_remote(&probe))
            .unwrap_or_default();
    }
    let mut members = Vec::new();
    if is_git_dir(anchor) {
        members.push(member_for_path(anchor));
    }
    if let Ok(entries) = std::fs::read_dir(anchor) {
        let mut children: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .filter(|path| !is_hidden(path))
            .filter(|path| is_git_dir(path))
            .collect();
        children.sort();
        for child in children {
            if child != anchor {
                members.push(member_for_path(&child));
            }
        }
    }
    members
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .map(|name| name.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
}

/// The members a project should show: the stored list when one was ever
/// saved for it (signalled by an anchor root or a non-empty list),
/// otherwise the implicit single member — the project root itself, as a
/// repository when it is one and as a folder when it is not.
pub fn effective_members(
    anchor: &Path,
    anchor_root: Option<&str>,
    members: &[ProjectMember],
) -> Vec<ProjectMember> {
    if anchor_root.is_some() || !members.is_empty() {
        return members.to_vec();
    }
    vec![member_for_path(anchor)]
}

/// Whether a stored member list counts as explicit (saved at least once).
pub fn is_explicit(anchor_root: Option<&str>, members: &[ProjectMember]) -> bool {
    anchor_root.is_some() || !members.is_empty()
}

/// Merge a fresh scan into an existing list: scanned members are added,
/// members already listed keep their chosen remote / base branch, and
/// nothing already listed is dropped (a re-scan never loses work). The
/// anchor member (matching `anchor`) stays first; the rest sort by path.
pub fn merge_members(
    anchor: &Path,
    existing: &[ProjectMember],
    scanned: &[ProjectMember],
) -> Vec<ProjectMember> {
    let anchor_key = anchor.display().to_string();
    let mut merged: Vec<ProjectMember> = existing.to_vec();
    for member in scanned {
        if !merged.iter().any(|m| m.source_path == member.source_path) {
            merged.push(member.clone());
        }
    }
    for member in &mut merged {
        if let Some(fresh) = scanned.iter().find(|s| s.source_path == member.source_path) {
            // Refresh the kind in case a folder gained a `.git` meanwhile.
            member.kind = fresh.kind;
        }
    }
    merged.sort_by(
        |a, b| match (a.source_path == anchor_key, b.source_path == anchor_key) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.source_path.cmp(&b.source_path),
        },
    );
    merged
}

/// Add `member` to `members` unless its path is already listed.
/// Returns false when it was already there.
pub fn add_member(members: &mut Vec<ProjectMember>, member: ProjectMember) -> bool {
    if members.iter().any(|m| m.source_path == member.source_path) {
        return false;
    }
    members.push(member);
    true
}

/// A remote name is usable when it is non-empty and has no whitespace.
pub fn valid_remote(remote: &str) -> bool {
    let remote = remote.trim();
    !remote.is_empty() && !remote.chars().any(char::is_whitespace)
}

/// A base branch is usable when empty (meaning none) or free of
/// whitespace and a leading dash.
pub fn valid_base_branch(branch: &str) -> bool {
    let branch = branch.trim();
    branch.is_empty() || (!branch.starts_with('-') && !branch.chars().any(char::is_whitespace))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_anchor(name: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "dragent-member-test-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git_child(parent: &Path, name: &str) -> PathBuf {
        let dir = parent.join(name);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        dir
    }

    fn plain_child(parent: &Path, name: &str) -> PathBuf {
        let dir = parent.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_plain_anchor_finds_direct_git_children_only() {
        let anchor = temp_anchor("plain");
        let api = git_child(&anchor, "api");
        let web = git_child(&anchor, "web");
        plain_child(&anchor, "notes");
        // A repository nested deeper than a direct child is not found.
        let deep = plain_child(&anchor, "group");
        git_child(&deep, "nested");
        // A `.git` *file* (worktree/submodule style) still counts.
        let linked = plain_child(&anchor, "linked");
        std::fs::write(linked.join(".git"), "gitdir: elsewhere").unwrap();
        // Files never count.
        std::fs::write(anchor.join("README"), "x").unwrap();

        let members = scan_anchor(&anchor);
        let paths: Vec<&str> = members.iter().map(|m| m.source_path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                api.display().to_string().as_str(),
                linked.display().to_string().as_str(),
                web.display().to_string().as_str()
            ]
        );
        assert!(members.iter().all(|m| m.kind == MemberKind::GitRepo));
        assert!(members.iter().all(|m| m.remote == "origin"));
        assert!(members.iter().all(|m| m.base_branch.is_none()));
        let _ = std::fs::remove_dir_all(&anchor);
    }

    #[test]
    fn scan_ignores_gitignore_and_hidden_children() {
        let anchor = temp_anchor("ignored");
        // Even when the anchor's .gitignore names the child, it is found.
        std::fs::write(anchor.join(".gitignore"), "secret/\n").unwrap();
        let secret = git_child(&anchor, "secret");
        git_child(&anchor, ".hidden");
        let members = scan_anchor(&anchor);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].source_path, secret.display().to_string());
        let _ = std::fs::remove_dir_all(&anchor);
    }

    #[test]
    fn scan_git_anchor_includes_itself_first() {
        let anchor = temp_anchor("gitroot");
        std::fs::create_dir_all(anchor.join(".git")).unwrap();
        let child = git_child(&anchor, "child");
        plain_child(&anchor, "plain");
        let members = scan_anchor(&anchor);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].source_path, anchor.display().to_string());
        assert_eq!(members[0].kind, MemberKind::GitRepo);
        assert_eq!(members[1].source_path, child.display().to_string());
        let _ = std::fs::remove_dir_all(&anchor);
    }

    #[test]
    fn scan_plain_anchor_without_repos_is_empty() {
        let anchor = temp_anchor("empty");
        plain_child(&anchor, "docs");
        assert!(scan_anchor(&anchor).is_empty());
        let _ = std::fs::remove_dir_all(&anchor);
    }

    #[test]
    fn effective_members_implicit_is_the_anchor_itself() {
        let anchor = temp_anchor("implicit");
        let git = git_child(&anchor, "repo");
        // Git-rooted project, nothing stored: one implicit repo member.
        let members = effective_members(&git, None, &[]);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].source_path, git.display().to_string());
        assert_eq!(members[0].kind, MemberKind::GitRepo);
        // Plain folder project: implicit folder member.
        let members = effective_members(&anchor, None, &[]);
        assert_eq!(members[0].kind, MemberKind::Folder);
        let _ = std::fs::remove_dir_all(&anchor);
    }

    #[test]
    fn effective_members_explicit_empty_stays_empty() {
        let anchor = temp_anchor("explicit");
        // Anchor root recorded but every member removed: stays empty.
        assert!(effective_members(&anchor, Some("/somewhere"), &[]).is_empty());
        let _ = std::fs::remove_dir_all(&anchor);
    }

    #[test]
    fn member_at_path_classifies_git_and_folder() {
        let anchor = temp_anchor("atpath");
        let repo = git_child(&anchor, "repo");
        let folder = plain_child(&anchor, "folder");
        assert_eq!(member_at_path(&repo).unwrap().kind, MemberKind::GitRepo);
        assert_eq!(member_at_path(&folder).unwrap().kind, MemberKind::Folder);
        assert!(member_at_path(&anchor.join("missing")).is_none());
        let file = anchor.join("file.txt");
        std::fs::write(&file, "x").unwrap();
        assert!(member_at_path(&file).is_none());
        let _ = std::fs::remove_dir_all(&anchor);
    }

    #[test]
    fn merge_scan_preserves_choices_and_adds_new() {
        let anchor = Path::new("/tmp/anchor-merge");
        let existing = vec![
            ProjectMember {
                source_path: "/tmp/anchor-merge/api".into(),
                kind: MemberKind::GitRepo,
                remote: "upstream".into(),
                base_branch: Some("develop".into()),
            },
            ProjectMember {
                source_path: "/tmp/anchor-merge/manual".into(),
                kind: MemberKind::Folder,
                remote: "origin".into(),
                base_branch: None,
            },
        ];
        let scanned = vec![
            ProjectMember {
                source_path: "/tmp/anchor-merge/api".into(),
                kind: MemberKind::GitRepo,
                remote: "origin".into(),
                base_branch: None,
            },
            ProjectMember {
                source_path: "/tmp/anchor-merge/web".into(),
                kind: MemberKind::GitRepo,
                remote: "origin".into(),
                base_branch: None,
            },
        ];
        let merged = merge_members(anchor, &existing, &scanned);
        assert_eq!(merged.len(), 3);
        let api = &merged[0];
        assert!(api.source_path.ends_with("api"));
        assert_eq!(api.remote, "upstream");
        assert_eq!(api.base_branch.as_deref(), Some("develop"));
        // Manual folder members survive a re-scan.
        assert!(merged.iter().any(|m| m.source_path.ends_with("manual")));
        let _ = anchor;
    }

    #[test]
    fn add_member_dedupes_by_path() {
        let mut members = Vec::new();
        let member = ProjectMember {
            source_path: "/tmp/x".into(),
            kind: MemberKind::Folder,
            remote: "origin".into(),
            base_branch: None,
        };
        assert!(add_member(&mut members, member.clone()));
        assert!(!add_member(&mut members, member));
        assert_eq!(members.len(), 1);
    }

    #[test]
    fn member_names_come_from_the_path() {
        assert_eq!(display_name_for(Path::new("/Users/ada/code/web")), "web");
        assert_eq!(display_name_for(Path::new("/")), "/");
        let member = ProjectMember {
            source_path: "/a/b/api-server".into(),
            kind: MemberKind::GitRepo,
            remote: "origin".into(),
            base_branch: None,
        };
        assert_eq!(member.name(), "api-server");
        assert_eq!(member.effective_remote(), "origin");
    }

    #[test]
    fn remote_and_branch_validation() {
        assert!(valid_remote("origin"));
        assert!(valid_remote(" up-stream "));
        assert!(!valid_remote(""));
        assert!(!valid_remote("two words"));
        assert!(valid_base_branch(""));
        assert!(valid_base_branch("develop"));
        assert!(!valid_base_branch("-bad"));
        assert!(!valid_base_branch("two words"));
    }

    #[test]
    fn member_json_round_trip_and_legacy_defaults() {
        let member = ProjectMember {
            source_path: "/tmp/repo".into(),
            kind: MemberKind::GitRepo,
            remote: "upstream".into(),
            base_branch: Some("main".into()),
        };
        let json = serde_json::to_string(&member).unwrap();
        let back: ProjectMember = serde_json::from_str(&json).unwrap();
        assert_eq!(back, member);
        // Old payloads without kind/remote/base_branch still load.
        let legacy: ProjectMember =
            serde_json::from_str(r#"{"source_path": "/tmp/repo"}"#).unwrap();
        assert_eq!(legacy.kind, MemberKind::GitRepo);
        assert_eq!(legacy.remote, "origin");
        assert_eq!(legacy.base_branch, None);
    }

    #[test]
    fn repo_settings_legacy_json_loads_without_members() {
        use crate::settings::RepoSettings;
        let repo: RepoSettings = serde_json::from_str("{}").unwrap();
        assert!(repo.anchor_root.is_none());
        assert!(repo.members.is_empty());
        assert!(repo.is_empty());
        let repo: RepoSettings = serde_json::from_str(
            r#"{"anchor_root": "/tmp/a", "members": [{"source_path": "/tmp/a/web", "kind": "git_repo", "remote": "origin"}]}"#,
        )
        .unwrap();
        assert_eq!(repo.anchor_root.as_deref(), Some("/tmp/a"));
        assert_eq!(repo.members.len(), 1);
        assert_eq!(repo.members[0].name(), "web");
        assert!(!repo.is_empty());
    }
}
