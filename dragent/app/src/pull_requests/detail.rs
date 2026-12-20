use super::*;

impl PullRequestsView {
    pub(crate) fn visible_items(&self) -> Vec<&Item> {
        let q = self.query.to_lowercase();
        self.items
            .iter()
            .filter(|p| {
                let hay = format!(
                    "{} {} {} #{} {}",
                    text(&p.data, "title"),
                    text(&p.data, "headRefName"),
                    login(&p.data),
                    p.number(),
                    p.target.label
                )
                .to_lowercase();
                self.project
                    .and_then(|i| self.targets.get(i))
                    .is_none_or(|t| t.root == p.target.root)
                    && (self.state == "all"
                        || text(&p.data, "state").eq_ignore_ascii_case(&self.state))
                    && (q.is_empty() || hay.contains(&q) || self.server_query == self.query)
                    && match self.filter {
                        Filter::Attention => [
                            "Conflicts",
                            "Checks failing",
                            "Changes requested",
                            "Review needed",
                        ]
                        .contains(&attention(&p.data).0),
                        Filter::Ready => attention(&p.data).0 == "Ready to merge",
                        _ => true,
                    }
            })
            .collect()
    }
    pub(crate) fn connection_target(&self) -> Option<&Target> {
        self.project
            .and_then(|i| self.targets.get(i))
            .or_else(|| self.detail.as_ref().map(|p| &p.target))
            .or_else(|| self.targets.first())
    }
    pub(crate) fn can_submit_review(&self) -> bool {
        if self.review != ReviewKind::Comment
            && !self
                .detail
                .as_ref()
                .is_some_and(|p| text(&p.data, "state") == "OPEN")
        {
            return false;
        }
        match self.review {
            ReviewKind::Approve => true,
            ReviewKind::RequestChanges => !self.body.trim().is_empty(),
            ReviewKind::Comment => !self.body.trim().is_empty() || !self.pending.is_empty(),
        }
    }
    pub(crate) fn file_values(&self) -> &[Value] {
        if self.commit.is_some() {
            self.commit_files.as_deref().unwrap_or(&[])
        } else {
            &self.files
        }
    }
}
