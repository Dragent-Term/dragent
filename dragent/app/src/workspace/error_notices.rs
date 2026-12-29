use super::{view::WorkspaceView, WorkspaceAction};
use warpui::elements::{
    ChildAnchor, DispatchEventResult, Element, EventHandler, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Stack,
};
use warpui::geometry::vector::vec2f;
use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

/// One error the app can raise, named by a stable id that never changes with
/// the language. The English words (and their translation) are only used when
/// the notice is drawn or logged, never to decide what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ErrorNotice {
    // Git
    GitOperationFailed,
    GitIndexFailed,
    CommitFailed,
    CommitPushFailed,
    BranchOperationFailed,
    BranchSwitchFailed,
    InvalidBranchName,
    ReviewOperationFailed,
    CouldntDeleteWorkspaceFolder,
    CouldntGenerateCommitMessage,
    // Input bar
    DictationFailed,
    InputFailed,
    AttachmentFailed,
    AgentRequestFailed,
    // Project scripts / setup
    CouldntRunScript,
    // Explanations
    ProviderAccounts,
    YourOtherAgents,
    PullRequests,
    ReviewSetup,
    SplitPane,
    AgentChat,
    // Raised through the stored error fields, which are always shown.
    CouldntImportWorktrees,
    CouldntCreateProject,
    WorktreeOperationFailed,
    CouldntCloneRepository,
    // Logged only, as before: the popup is for errors written for the user.
    Tasks,
    CouldntStartCoordinationLead,
    PastSession,
    CouldntOpenFile,
    ContinueConversation,
    CouldntSendComment,
    CouldntOpenRemoteAgent,
    CouldntRestartRemoteLead,
    CouldntSaveSetupScript,
    SshTerminal,
    EnvironmentRecipeWarning,
    TerminalOperationFailed,
    TerminalConnectionFailed,
}

impl ErrorNotice {
    /// Every kind the popup shows, in the order the English list used to hold
    /// them. The test walks this to prove nothing disappears in another
    /// language.
    pub(crate) const USER_FACING: &'static [ErrorNotice] = &[
        Self::GitOperationFailed,
        Self::GitIndexFailed,
        Self::CommitFailed,
        Self::CommitPushFailed,
        Self::BranchOperationFailed,
        Self::BranchSwitchFailed,
        Self::InvalidBranchName,
        Self::ReviewOperationFailed,
        Self::CouldntDeleteWorkspaceFolder,
        Self::CouldntGenerateCommitMessage,
        Self::DictationFailed,
        Self::InputFailed,
        Self::AttachmentFailed,
        Self::AgentRequestFailed,
        Self::CouldntOpenFile,
        Self::CouldntRunScript,
        Self::ProviderAccounts,
        Self::YourOtherAgents,
        Self::PullRequests,
        Self::ReviewSetup,
        Self::SplitPane,
        Self::AgentChat,
        Self::ContinueConversation,
        Self::CouldntImportWorktrees,
        Self::CouldntCreateProject,
        Self::WorktreeOperationFailed,
        Self::CouldntCloneRepository,
    ];

    /// English source text, also the log line's wording (logs stay English).
    pub(crate) fn english(self) -> &'static str {
        match self {
            Self::GitOperationFailed => "Git operation failed",
            Self::GitIndexFailed => "Git index failed",
            Self::CommitFailed => "Commit failed",
            Self::CommitPushFailed => "Commit & push failed",
            Self::BranchOperationFailed => "Branch operation failed",
            Self::BranchSwitchFailed => "Branch switch failed",
            Self::InvalidBranchName => "Invalid branch name",
            Self::ReviewOperationFailed => "Review operation failed",
            Self::CouldntDeleteWorkspaceFolder => "Couldn’t delete workspace folder",
            Self::CouldntGenerateCommitMessage => "Couldn’t generate commit message",
            Self::DictationFailed => "Dictation failed",
            Self::InputFailed => "Input failed",
            Self::AttachmentFailed => "Attachment failed",
            Self::AgentRequestFailed => "Agent request failed",
            Self::CouldntRunScript => "Couldn't run script",
            Self::ProviderAccounts => "Provider accounts",
            Self::YourOtherAgents => "Your other agents",
            Self::PullRequests => "Pull requests",
            Self::ReviewSetup => "Review setup",
            Self::SplitPane => "Split pane",
            Self::AgentChat => "Agent chat",
            Self::CouldntImportWorktrees => "Couldn’t import worktrees",
            Self::CouldntCreateProject => "Couldn’t create project",
            Self::WorktreeOperationFailed => "Worktree operation failed",
            Self::CouldntCloneRepository => "Couldn’t clone repository",
            Self::Tasks => "Tasks",
            Self::CouldntStartCoordinationLead => "Couldn't start coordination lead",
            Self::PastSession => "Past session",
            Self::CouldntOpenFile => "Couldn't open the file",
            Self::ContinueConversation => "Couldn't continue the conversation",
            Self::CouldntSendComment => "Couldn't send comment",
            Self::CouldntOpenRemoteAgent => "Couldn't open remote agent",
            Self::CouldntRestartRemoteLead => "Couldn't restart remote lead",
            Self::CouldntSaveSetupScript => "Couldn't save setup script",
            Self::SshTerminal => "SSH terminal",
            Self::EnvironmentRecipeWarning => "Environment recipe warning",
            Self::TerminalOperationFailed => "Terminal operation failed",
            Self::TerminalConnectionFailed => "Terminal connection failed",
        }
    }

    /// Stable catalogue id for the drawn title.
    fn key(self) -> &'static str {
        match self {
            Self::GitOperationFailed => "workspace.error_notices.git-operation-failed",
            Self::GitIndexFailed => "workspace.error_notices.git-index-failed",
            Self::CommitFailed => "workspace.error_notices.commit-failed",
            Self::CommitPushFailed => "workspace.error_notices.commit-push-failed",
            Self::BranchOperationFailed => "workspace.error_notices.branch-operation-failed",
            Self::BranchSwitchFailed => "workspace.error_notices.branch-switch-failed",
            Self::InvalidBranchName => "workspace.error_notices.invalid-branch-name",
            Self::ReviewOperationFailed => "workspace.error_notices.review-operation-failed",
            Self::CouldntDeleteWorkspaceFolder => {
                "workspace.error_notices.couldnt-delete-workspace-folder"
            }
            Self::CouldntGenerateCommitMessage => {
                "workspace.error_notices.couldnt-generate-commit-message"
            }
            Self::DictationFailed => "workspace.error_notices.dictation-failed",
            Self::InputFailed => "workspace.error_notices.input-failed",
            Self::AttachmentFailed => "workspace.error_notices.attachment-failed",
            Self::AgentRequestFailed => "workspace.error_notices.agent-request-failed",
            Self::CouldntRunScript => "workspace.error_notices.couldnt-run-script",
            Self::ProviderAccounts => "workspace.error_notices.provider-accounts",
            Self::YourOtherAgents => "workspace.error_notices.your-other-agents",
            Self::PullRequests => "workspace.error_notices.pull-requests",
            Self::ReviewSetup => "workspace.error_notices.review-setup",
            Self::SplitPane => "workspace.error_notices.split-pane",
            Self::AgentChat => "workspace.error_notices.agent-chat",
            Self::CouldntImportWorktrees => "workspace.error_notices.couldnt-import-worktrees",
            Self::CouldntCreateProject => "workspace.error_notices.couldnt-create-project",
            Self::WorktreeOperationFailed => "workspace.error_notices.worktree-operation-failed",
            Self::CouldntCloneRepository => "workspace.error_notices.couldnt-clone-repository",
            Self::Tasks => "workspace.error_notices.tasks",
            Self::CouldntStartCoordinationLead => {
                "workspace.error_notices.couldnt-start-coordination-lead"
            }
            Self::PastSession => "workspace.error_notices.past-session",
            Self::CouldntOpenFile => "workspace.error_notices.couldnt-open-file",
            Self::ContinueConversation => "workspace.error_notices.continue-conversation",
            Self::CouldntSendComment => "workspace.error_notices.couldnt-send-comment",
            Self::CouldntOpenRemoteAgent => "workspace.error_notices.couldnt-open-remote-agent",
            Self::CouldntRestartRemoteLead => "workspace.error_notices.couldnt-restart-remote-lead",
            Self::CouldntSaveSetupScript => "workspace.error_notices.couldnt-save-setup-script",
            Self::SshTerminal => "workspace.error_notices.ssh-terminal",
            Self::EnvironmentRecipeWarning => {
                "workspace.error_notices.environment-recipe-warning"
            }
            Self::TerminalOperationFailed => "workspace.error_notices.terminal-operation-failed",
            Self::TerminalConnectionFailed => "workspace.error_notices.terminal-connection-failed",
        }
    }

    /// The title as drawn, in the current language.
    pub(crate) fn title(self) -> String {
        match self {
            Self::GitOperationFailed => crate::i18n::translate("workspace.error_notices.git-operation-failed", "Git operation failed"),
            Self::GitIndexFailed => crate::i18n::translate("workspace.error_notices.git-index-failed", "Git index failed"),
            Self::CommitFailed => crate::i18n::translate("workspace.error_notices.commit-failed", "Commit failed"),
            Self::CommitPushFailed => crate::i18n::translate("workspace.error_notices.commit-push-failed", "Commit & push failed"),
            Self::BranchOperationFailed => crate::i18n::translate("workspace.error_notices.branch-operation-failed", "Branch operation failed"),
            Self::BranchSwitchFailed => crate::i18n::translate("workspace.error_notices.branch-switch-failed", "Branch switch failed"),
            Self::InvalidBranchName => crate::i18n::translate("workspace.error_notices.invalid-branch-name", "Invalid branch name"),
            Self::ReviewOperationFailed => crate::i18n::translate("workspace.error_notices.review-operation-failed", "Review operation failed"),
            Self::CouldntDeleteWorkspaceFolder => crate::i18n::translate("workspace.error_notices.couldnt-delete-workspace-folder", "Couldn’t delete workspace folder"),
            Self::CouldntGenerateCommitMessage => crate::i18n::translate("workspace.error_notices.couldnt-generate-commit-message", "Couldn’t generate commit message"),
            Self::DictationFailed => crate::i18n::translate("workspace.error_notices.dictation-failed", "Dictation failed"),
            Self::InputFailed => crate::i18n::translate("workspace.error_notices.input-failed", "Input failed"),
            Self::AttachmentFailed => crate::i18n::translate("workspace.error_notices.attachment-failed", "Attachment failed"),
            Self::AgentRequestFailed => crate::i18n::translate("workspace.error_notices.agent-request-failed", "Agent request failed"),
            Self::CouldntRunScript => crate::i18n::translate("workspace.error_notices.couldnt-run-script", "Couldn't run script"),
            Self::ProviderAccounts => crate::i18n::translate("workspace.error_notices.provider-accounts", "Provider accounts"),
            Self::YourOtherAgents => crate::i18n::translate("workspace.error_notices.your-other-agents", "Your other agents"),
            Self::PullRequests => crate::i18n::translate("workspace.error_notices.pull-requests", "Pull requests"),
            Self::ReviewSetup => crate::i18n::translate("workspace.error_notices.review-setup", "Review setup"),
            Self::SplitPane => crate::i18n::translate("workspace.error_notices.split-pane", "Split pane"),
            Self::AgentChat => crate::i18n::translate("workspace.error_notices.agent-chat", "Agent chat"),
            Self::CouldntImportWorktrees => crate::i18n::translate("workspace.error_notices.couldnt-import-worktrees", "Couldn’t import worktrees"),
            Self::CouldntCreateProject => crate::i18n::translate("workspace.error_notices.couldnt-create-project", "Couldn’t create project"),
            Self::WorktreeOperationFailed => crate::i18n::translate("workspace.error_notices.worktree-operation-failed", "Worktree operation failed"),
            Self::CouldntCloneRepository => crate::i18n::translate("workspace.error_notices.couldnt-clone-repository", "Couldn’t clone repository"),
            Self::Tasks => crate::i18n::translate("workspace.error_notices.tasks", "Tasks"),
            Self::CouldntStartCoordinationLead => crate::i18n::translate("workspace.error_notices.couldnt-start-coordination-lead", "Couldn't start coordination lead"),
            Self::CouldntOpenFile => crate::i18n::translate("workspace.error_notices.couldnt-open-file", "Couldn't open the file"),
            Self::PastSession => crate::i18n::translate("workspace.error_notices.past-session", "Past session"),
            Self::ContinueConversation => crate::i18n::translate("workspace.error_notices.continue-conversation", "Couldn't continue the conversation"),
            Self::CouldntSendComment => crate::i18n::translate("workspace.error_notices.couldnt-send-comment", "Couldn't send comment"),
            Self::CouldntOpenRemoteAgent => crate::i18n::translate("workspace.error_notices.couldnt-open-remote-agent", "Couldn't open remote agent"),
            Self::CouldntRestartRemoteLead => crate::i18n::translate("workspace.error_notices.couldnt-restart-remote-lead", "Couldn't restart remote lead"),
            Self::CouldntSaveSetupScript => crate::i18n::translate("workspace.error_notices.couldnt-save-setup-script", "Couldn't save setup script"),
            Self::SshTerminal => crate::i18n::translate("workspace.error_notices.ssh-terminal", "SSH terminal"),
            Self::EnvironmentRecipeWarning => crate::i18n::translate("workspace.error_notices.environment-recipe-warning", "Environment recipe warning"),
            Self::TerminalOperationFailed => crate::i18n::translate("workspace.error_notices.terminal-operation-failed", "Terminal operation failed"),
            Self::TerminalConnectionFailed => crate::i18n::translate("workspace.error_notices.terminal-connection-failed", "Terminal connection failed"),
        }
    }

    pub(crate) fn is_user_facing(self) -> bool {
        Self::USER_FACING.contains(&self)
    }
}

impl WorkspaceView {
    pub(crate) fn show_error_notice(
        &mut self,
        notice: ErrorNotice,
        message: impl Into<String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }
        if !notice.is_user_facing() {
            log::warn!("{}: {}", notice.english(), message);
            return;
        }
        let entry = (notice, message);
        if !self.error_notices.contains(&entry) {
            if self.error_notices.len() >= 32 {
                self.error_notices.pop_back();
            }
            self.error_notices.push_back(entry);
        }
        ctx.notify();
    }

    fn active_error_notice(&self) -> Option<(&str, ErrorNotice, &str)> {
        if let Some((notice, message)) = self.error_notices.front() {
            return Some(("queued", *notice, message));
        }
        if let Some(message) = &self.import_project_worktrees_error {
            return Some((
                "import_project_worktrees_error",
                ErrorNotice::CouldntImportWorktrees,
                message,
            ));
        }
        if let Some(message) = &self.review_action_error {
            return Some((
                "review_action_error",
                ErrorNotice::GitOperationFailed,
                message,
            ));
        }
        if let Some(message) = &self.create_project_error {
            return Some((
                "create_project_error",
                ErrorNotice::CouldntCreateProject,
                message,
            ));
        }
        if let Some(message) = &self.worktree_error {
            return Some((
                "worktree_error",
                ErrorNotice::WorktreeOperationFailed,
                message,
            ));
        }
        if let Some(message) = &self.clone_url_error {
            return Some((
                "clone_url_error",
                ErrorNotice::CouldntCloneRepository,
                message,
            ));
        }
        None
    }

    pub(crate) fn handle_error_notice_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::ShowErrorNotice { notice, message } => {
                self.show_error_notice(*notice, message.clone(), ctx)
            }
            WorkspaceAction::DismissErrorNotice => {
                let source = self
                    .active_error_notice()
                    .map(|(source, _, _)| source.to_string());
                match source.as_deref() {
                    Some("queued") => {
                        self.error_notices.pop_front();
                    }
                    Some("import_project_worktrees_error") => {
                        self.import_project_worktrees_error = None
                    }
                    Some("review_action_error") => self.review_action_error = None,
                    Some("create_project_error") => self.create_project_error = None,
                    Some("worktree_error") => self.worktree_error = None,
                    Some("clone_url_error") => self.clone_url_error = None,
                    _ => {}
                }
                self.error_notice_copied = None;
                self.error_notice_scroll = Default::default();
                ctx.notify();
            }
            WorkspaceAction::CopyErrorNotice => {
                if let Some((_, _, message)) = self.active_error_notice() {
                    let text = message.to_string();
                    ctx.clipboard()
                        .write(ClipboardContent::plain_text(text.clone()));
                    self.error_notice_copied = Some(text.clone());
                    ctx.notify();
                    ctx.spawn(
                        warpui::r#async::Timer::after(std::time::Duration::from_millis(1500)),
                        move |view, _, ctx| {
                            if view.error_notice_copied.as_ref() == Some(&text) {
                                view.error_notice_copied = None;
                                ctx.notify();
                            }
                        },
                    );
                }
            }
            _ => {}
        }
    }

    pub(crate) fn overlay_error_notice(&self, root: Box<dyn Element>) -> Box<dyn Element> {
        let Some((_, notice, message)) = self.active_error_notice() else {
            return root;
        };
        let title = notice.title();
        let popup = crate::error_notice::render(
            &title,
            message,
            &self.theme,
            self.mono_font,
            self.error_notice_scroll.clone(),
            self.error_notice_copied.as_deref() == Some(message),
            self.workspace_view_id,
            WorkspaceAction::DismissErrorNotice,
            WorkspaceAction::CopyErrorNotice,
        );
        Stack::new()
            .with_child(root)
            .with_positioned_overlay_child(
                popup,
                OffsetPositioning::offset_from_parent(
                    vec2f(-12.0, -12.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::BottomRight,
                    ChildAnchor::BottomRight,
                ),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::ErrorNotice;

    #[test]
    fn every_user_facing_error_is_shown_in_german() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_main_ui_language("de");
        for notice in ErrorNotice::USER_FACING {
            assert!(
                notice.is_user_facing(),
                "{notice:?} would be dropped in German"
            );
        }
        // A translated title is what used to be compared against the English
        // list; the German words must differ from the English ones.
        assert_ne!(
            ErrorNotice::GitOperationFailed.title(),
            ErrorNotice::GitOperationFailed.english()
        );
        crate::i18n::set_main_ui_language("en");
    }
}
