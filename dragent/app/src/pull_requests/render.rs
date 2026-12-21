use super::*;

impl View for PullRequestsView {
    fn ui_name() -> &'static str {
        "PullRequestsView"
    }
    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        if !self.preview && !self.scope.is_empty() && self.scope != dragent_paths::organisation_id()
        {
            return warpui::elements::Empty::new().finish();
        }
        page::render(self, app)
    }
}

/// A title from a branch name, as GitHub suggests one:
/// `feat/team-invites` → "Team invites".
pub(crate) fn branch_title(branch: &str) -> String {
    let words = branch
        .rsplit('/')
        .next()
        .unwrap_or(branch)
        .replace(['-', '_'], " ");
    let words = words.trim();
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::branch_title;

    #[test]
    fn branch_names_suggest_titles() {
        assert_eq!(branch_title("feat/team-invites"), "Team invites");
        assert_eq!(branch_title("fix_session_timeout"), "Fix session timeout");
        assert_eq!(branch_title("main"), "Main");
        assert_eq!(branch_title(""), "");
    }
}
