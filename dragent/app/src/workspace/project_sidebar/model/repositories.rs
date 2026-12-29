//! A workspace holding several repositories: which one the open buffer
//! belongs to, and the changed-file marks of all of them.

use super::*;

impl ProjectSidebarModel {
    /// The folder the open buffer's path is relative to. Moving to another
    /// one puts away what was shown, so text from one repository is never
    /// saved, compared or commented on as a file of another.
    pub fn set_workspace_root(&mut self, root: PathBuf) {
        if self.workspace_root == root {
            return;
        }
        self.stash_active_draft();
        self.preview = None;
        self.buffer = None;
        self.git_file_diff = None;
        self.git_multi_diff = None;
        self.git_multi_diff_cache = None;
        self.git_review_root = None;
        self.document_diff = DocumentDiff::default();
        self.document_notice = None;
        self.active_base_fingerprint = None;
        self.workspace_root = root;
    }

    /// Git changed something: the comparisons read earlier may be old.
    pub fn forget_loaded_git_diffs(&mut self) {
        self.git_multi_diff_cache = None;
    }

    /// One file's changes are shown, loaded, with nothing typed into them.
    pub fn shows_unedited_git_file(&self) -> bool {
        self.git_file_diff.is_some()
            && self.git_multi_diff.is_none()
            && !self.git_diff_loading
            && self.document_diff.is_empty()
    }

    /// The repositories inside the workspace folder. Their changed files
    /// are marked in the file list like the folder's own.
    pub fn set_member_repositories(&mut self, roots: Vec<PathBuf>, ctx: &mut ModelContext<Self>) {
        if self.member_repositories != roots {
            self.member_repositories = roots;
            self.refresh_git_status(ctx);
        }
    }

    /// Every repository whose changes the file list marks, with the path
    /// from the workspace folder to it.
    pub(super) fn marked_repositories(&self) -> Vec<(PathBuf, PathBuf)> {
        let Some(cwd) = self.active_cwd.as_ref() else {
            return Vec::new();
        };
        let own = detect::find_git_root(cwd);
        let mut roots: Vec<(PathBuf, PathBuf)> = self
            .member_repositories
            .iter()
            .filter(|root| own.as_ref() != Some(*root))
            .filter_map(|root| {
                let inside = root.strip_prefix(cwd).ok()?.to_path_buf();
                (!inside.as_os_str().is_empty()).then(|| (root.clone(), inside))
            })
            .collect();
        if let Some(own) = own {
            roots.insert(0, (own, PathBuf::new()));
        }
        roots
    }
}

/// Changed files and lines of `repositories`, by their path from the
/// workspace folder. Runs git: never on the UI thread.
#[allow(clippy::type_complexity)]
pub(super) fn read_marks(
    repositories: &[(PathBuf, PathBuf)],
) -> (
    HashSet<PathBuf>,
    HashMap<PathBuf, HashMap<usize, dragent_editor::LineChangeKind>>,
) {
    let mut paths = HashSet::new();
    let mut lines = HashMap::new();
    for (root, inside) in repositories {
        paths.extend(
            detect::git_changed_paths(root)
                .into_iter()
                .map(|path| inside.join(path)),
        );
        lines.extend(
            detect::git_changed_line_ranges(root)
                .into_iter()
                .map(|(path, ranges)| (inside.join(path), ranges)),
        );
    }
    (paths, lines)
}
