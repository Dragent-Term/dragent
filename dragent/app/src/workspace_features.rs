//! Release gates for the Agentic Workspace.

/// Whether work items are a feature a person can switch on. Off: no setting
/// shows them, and a switch left on from before no longer counts. Work items
/// that are already open go on working.
pub const WORK_ITEMS_OFFERED: bool = false;

/// Whether experimental Shape, Coordinate, and Review layouts may be used.
///
/// The persisted preference counts only while work items are offered. The
/// Cargo feature and environment override are intentionally available for
/// development and automated testing without rewriting a user's settings file.
pub fn agentic_workspace_enabled(persisted_opt_in: bool) -> bool {
    cfg!(feature = "agentic-workspace")
        || (WORK_ITEMS_OFFERED && persisted_opt_in)
        || std::env::var("DRAGENT_AGENTIC_WORKSPACE")
            .ok()
            .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
}

/// Resolve the presentation at the release boundary. This keeps recovery and
/// live event handling consistent: a completed Coordinate run reopens in
/// Review, while disabling the experiment always returns to Develop.
pub fn effective_workspace_layout(
    persisted: dragent_workspace_model::BuiltInLayout,
    work_status: Option<dragent_workspace_model::WorkStatus>,
    enabled: bool,
) -> dragent_workspace_model::BuiltInLayout {
    use dragent_workspace_model::{BuiltInLayout, WorkStatus};
    if !enabled {
        BuiltInLayout::Develop
    } else if persisted == BuiltInLayout::Coordinate && work_status == Some(WorkStatus::Completed) {
        BuiltInLayout::Review
    } else {
        persisted
    }
}

#[cfg(test)]
mod tests {
    use super::{agentic_workspace_enabled, effective_workspace_layout, WORK_ITEMS_OFFERED};
    use dragent_workspace_model::{BuiltInLayout, WorkStatus};

    #[test]
    fn a_switch_left_on_counts_only_while_work_items_are_offered() {
        if cfg!(feature = "agentic-workspace")
            || std::env::var_os("DRAGENT_AGENTIC_WORKSPACE").is_some()
        {
            return;
        }
        assert_eq!(agentic_workspace_enabled(true), WORK_ITEMS_OFFERED);
        assert!(!agentic_workspace_enabled(false));
    }

    #[test]
    fn disabled_experiment_always_returns_to_develop() {
        assert_eq!(
            effective_workspace_layout(
                BuiltInLayout::Coordinate,
                Some(WorkStatus::Executing),
                false
            ),
            BuiltInLayout::Develop
        );
    }

    #[test]
    fn completed_coordinate_run_recovers_into_review() {
        assert_eq!(
            effective_workspace_layout(
                BuiltInLayout::Coordinate,
                Some(WorkStatus::Completed),
                true
            ),
            BuiltInLayout::Review
        );
    }
}
