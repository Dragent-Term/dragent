//! How far along a workspace is: working, ready for review, in a pull
//! request, merged. Its sidebar card shows this as four bars and a few words.

use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Flex, ParentElement,
};
use warpui_core::scene::{CornerRadius, Radius};

use super::left_panel::TabData;
use super::worktree_status::{SidebarPrBadge, SidebarPrChecks, WorktreeAgentStatus};
use crate::i18n::{translate, translate_fmt};
use crate::theme::Theme;

pub(crate) const BARS: usize = 4;
const BAR: (f32, f32) = (14.0, 3.0);
const BAR_GAP: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    /// At work, or its checks are.
    Working,
    /// Ready, passed or merged. It stays when the person has looked.
    Good,
    NeedsYou,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stage {
    /// How many of the [`BARS`] are filled.
    pub filled: usize,
    pub words: String,
    pub tone: Tone,
    /// What the checks of its open pull request say.
    pub checks: SidebarPrChecks,
}

impl Stage {
    /// None for a folder without a branch: there is no work to follow.
    pub(crate) fn of(tab: &TabData) -> Option<Self> {
        tab.branch.as_ref().filter(|branch| !branch.is_empty())?;
        let changed = tab.diff_files > 0 || tab.diff_added + tab.diff_deleted > 0;
        Some(Self::new(
            &tab.agent_status,
            changed,
            tab.committed,
            tab.pr.as_ref(),
        ))
    }

    /// `changed`: work not committed yet. `committed`: the branch holds
    /// commits of its own.
    pub(crate) fn new(
        status: &WorktreeAgentStatus,
        changed: bool,
        committed: bool,
        pr: Option<&SidebarPrBadge>,
    ) -> Self {
        let pr = pr.filter(|pr| pr.number > 0);
        let in_state = |pr: &SidebarPrBadge, state: &str| pr.state.eq_ignore_ascii_case(state);
        let merged = pr.filter(|pr| in_state(pr, "merged"));
        let open = pr.filter(|pr| !in_state(pr, "merged") && !in_state(pr, "closed"));
        // New changes after a merge are the next round of work.
        let done = merged.filter(|_| !changed);

        let reached = match (done, open) {
            (Some(_), _) => 4,
            (None, Some(_)) => 3,
            (None, None) if changed || (committed && merged.is_none()) => 2,
            (None, None) => 0,
        };
        let checks = open.map(|pr| pr.checks).unwrap_or_default();
        let (filled, words, tone) = match status {
            // An agent at work is what matters now; only a pull request
            // that is already open keeps the bars further along.
            WorktreeAgentStatus::Working { .. } => (
                if reached == 3 { 3 } else { 1 },
                translate("workspace.work_stage.working", "Working"),
                Tone::Working,
            ),
            WorktreeAgentStatus::Permission => (
                if reached == 3 { 3 } else { 1 },
                translate("workspace.work_stage.needs-you", "Needs you"),
                Tone::NeedsYou,
            ),
            WorktreeAgentStatus::Failed => (
                reached.max(1),
                translate("workspace.work_stage.failed", "Stopped with an error"),
                Tone::Failed,
            ),
            WorktreeAgentStatus::Review | WorktreeAgentStatus::Idle => {
                let (words, tone) = if let Some(pr) = done.or(open) {
                    let tone = match pr.checks {
                        _ if done.is_some() => Tone::Good,
                        SidebarPrChecks::Failing => Tone::Failed,
                        _ if pr.is_draft => Tone::Plain,
                        SidebarPrChecks::Pending => Tone::Working,
                        SidebarPrChecks::Passing | SidebarPrChecks::None => Tone::Good,
                    };
                    (pull_request_words(pr, done.is_some()), tone)
                } else if reached == 2 {
                    (translate("workspace.work_stage.ready", "Ready to review"), Tone::Good)
                } else if matches!(status, WorktreeAgentStatus::Review) {
                    // It answered without touching a file.
                    (translate("workspace.work_stage.finished", "Finished"), Tone::Good)
                } else {
                    (translate("workspace.work_stage.nothing", "No changes yet"), Tone::Plain)
                };
                (reached, words, tone)
            }
        };
        Self {
            filled,
            words,
            tone,
            checks,
        }
    }

    /// Nothing was begun, and nothing happened: the title says enough.
    pub(crate) fn is_quiet(&self, status: &WorktreeAgentStatus) -> bool {
        self.filled == 0 && matches!(status, WorktreeAgentStatus::Idle)
    }

    fn tone_color(&self, theme: &Theme) -> Option<ColorU> {
        let status = match self.tone {
            Tone::Plain => return None,
            Tone::Working => WorktreeAgentStatus::Working { label: String::new() },
            Tone::Good => WorktreeAgentStatus::Review,
            Tone::NeedsYou => WorktreeAgentStatus::Permission,
            Tone::Failed => WorktreeAgentStatus::Failed,
        };
        status.mark_color(theme)
    }

    pub(crate) fn words_color(&self, theme: &Theme) -> ColorU {
        match self.tone {
            // They change with every step: the bars and the spinner are
            // colour enough.
            Tone::Working => theme.sub_text(),
            _ => self.tone_color(theme).unwrap_or(theme.disabled_text()),
        }
    }

    pub(crate) fn bars(&self, theme: &Theme) -> Box<dyn Element> {
        let filled = self.tone_color(theme).unwrap_or(theme.sub_text());
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(BAR_GAP);
        for index in 0..BARS {
            let color = if index < self.filled {
                filled
            } else {
                theme.outline()
            };
            row = row.with_child(
                Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(BAR.0)
                        .with_height(BAR.1)
                        .finish(),
                )
                .with_background_color(color)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(BAR.1 / 2.0)))
                .finish(),
            );
        }
        row.finish()
    }
}

fn pull_request_words(pr: &SidebarPrBadge, merged: bool) -> String {
    let (key, english) = if merged {
        ("workspace.work_stage.pr-merged", "PR #{number} · merged")
    } else if pr.checks == SidebarPrChecks::Failing {
        (
            "workspace.work_stage.pr-checks-fail",
            "PR #{number} · checks fail",
        )
    } else if pr.is_draft {
        ("workspace.work_stage.pr-draft", "PR #{number} · draft")
    } else {
        match pr.checks {
            SidebarPrChecks::Passing => (
                "workspace.work_stage.pr-checks-pass",
                "PR #{number} · checks pass",
            ),
            SidebarPrChecks::Pending => (
                "workspace.work_stage.pr-checks-running",
                "PR #{number} · checks running",
            ),
            _ => ("workspace.work_stage.pr-open", "PR #{number} · open"),
        }
    };
    translate_fmt(key, english, &[("number", &pr.number.to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(state: &str, checks: SidebarPrChecks) -> SidebarPrBadge {
        SidebarPrBadge {
            number: 412,
            title: "Team invitations".into(),
            state: state.into(),
            is_draft: state == "draft",
            checks,
        }
    }

    fn working() -> WorktreeAgentStatus {
        WorktreeAgentStatus::Working {
            label: String::new(),
        }
    }

    fn shown(
        status: WorktreeAgentStatus,
        changed: bool,
        committed: bool,
        pr: Option<SidebarPrBadge>,
    ) -> (usize, String) {
        let stage = Stage::new(&status, changed, committed, pr.as_ref());
        (stage.filled, stage.words)
    }

    #[test]
    fn a_workspace_moves_from_nothing_to_merged() {
        use SidebarPrChecks::{Passing, Pending};
        use WorktreeAgentStatus::{Idle, Permission, Review};
        let steps = [
            (shown(Idle, false, false, None), (0, "No changes yet")),
            (shown(working(), false, false, None), (1, "Working")),
            (shown(working(), true, true, None), (1, "Working")),
            (shown(Permission, true, false, None), (1, "Needs you")),
            (shown(Review, true, false, None), (2, "Ready to review")),
            (shown(Idle, false, true, None), (2, "Ready to review")),
            (
                shown(Idle, false, true, Some(pr("OPEN", Pending))),
                (3, "PR #412 · checks running"),
            ),
            (
                shown(Idle, false, true, Some(pr("draft", SidebarPrChecks::None))),
                (3, "PR #412 · draft"),
            ),
            (
                shown(Review, false, true, Some(pr("OPEN", Passing))),
                (3, "PR #412 · checks pass"),
            ),
            (
                shown(Idle, false, true, Some(pr("MERGED", Passing))),
                (4, "PR #412 · merged"),
            ),
        ];
        for ((filled, words), (want, say)) in steps {
            assert_eq!((filled, words.as_str()), (want, say));
        }
    }

    #[test]
    fn an_agent_at_work_on_an_open_pull_request_keeps_its_bars() {
        let open = || Some(pr("open", SidebarPrChecks::Passing));
        assert_eq!(shown(working(), true, true, open()), (3, "Working".into()));
        assert_eq!(
            shown(WorktreeAgentStatus::Permission, true, true, open()),
            (3, "Needs you".into())
        );
    }

    #[test]
    fn work_after_a_merge_or_a_closed_pull_request_counts_again() {
        use WorktreeAgentStatus::Idle;
        let none = SidebarPrChecks::None;
        assert_eq!(
            shown(Idle, true, true, Some(pr("merged", none))),
            (2, "Ready to review".into())
        );
        assert_eq!(
            shown(Idle, false, true, Some(pr("closed", none))),
            (2, "Ready to review".into())
        );
    }

    #[test]
    fn an_answer_without_changes_is_not_ready_to_review() {
        assert_eq!(
            shown(WorktreeAgentStatus::Review, false, false, None),
            (0, "Finished".into())
        );
        assert_eq!(
            Stage::new(&WorktreeAgentStatus::Failed, false, false, None).tone,
            Tone::Failed
        );
    }

    #[test]
    fn every_stage_has_its_colour_also_once_it_was_looked_at() {
        use SidebarPrChecks::{Failing, None as Unchecked, Passing, Pending};
        use WorktreeAgentStatus::{Idle, Permission, Review};
        let tone = |status, changed, pr: Option<SidebarPrBadge>| {
            Stage::new(&status, changed, false, pr.as_ref()).tone
        };
        assert_eq!(tone(Review, true, None), Tone::Good);
        assert_eq!(tone(Idle, true, None), Tone::Good);
        assert_eq!(tone(working(), true, None), Tone::Working);
        assert_eq!(tone(Permission, true, None), Tone::NeedsYou);
        assert_eq!(tone(Idle, false, None), Tone::Plain);
        assert_eq!(tone(Idle, false, Some(pr("open", Passing))), Tone::Good);
        assert_eq!(tone(Idle, false, Some(pr("open", Pending))), Tone::Working);
        assert_eq!(tone(Idle, false, Some(pr("open", Failing))), Tone::Failed);
        assert_eq!(tone(Idle, false, Some(pr("draft", Unchecked))), Tone::Plain);
        // Merged is merged, whatever its checks said.
        assert_eq!(tone(Idle, false, Some(pr("merged", Failing))), Tone::Good);
    }

    #[test]
    fn only_a_workspace_without_work_or_news_is_quiet() {
        use WorktreeAgentStatus::{Idle, Review};
        let quiet = |status, changed| Stage::new(&status, changed, false, None).is_quiet(&status);
        assert!(quiet(Idle, false));
        assert!(!quiet(Idle, true) && !quiet(Review, false) && !quiet(working(), false));
    }
}
