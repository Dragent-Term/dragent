//! The sidebar setup card for a workspace on another machine.
//!
//! Everything the card is built from (the workspace's setup config, the
//! files a setup is detected from, launch profiles) is a network read on a
//! remote workspace. Building it during a sidebar refresh froze the whole
//! app for seconds whenever a remote workspace was opened, so it is built
//! on a worker instead: the sidebar shows the last known card for that
//! workspace (nothing on first open) and refreshes when the worker answers.
//! At most one build per workspace runs at a time, and a finished card is
//! reused for a minute, like the remote text cache it reads through.

use std::path::{Path, PathBuf};

use dragent_workspace_setup::config::WorkspaceConfig;
use warpui::ViewContext;

use super::super::WorkspaceView;
use super::{
    effective_config, launch_profiles_for, setup_card_for, LaunchProfileRow, ProjectActionRow,
    SetupCardState,
};

/// How long a built card is reused before it is rebuilt, in minutes.
fn minute_bucket() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64 / 60_000)
        .unwrap_or(0)
}

struct RemoteCard {
    root: PathBuf,
    bucket: i64,
    card: Option<SetupCardState>,
    profiles: Vec<LaunchProfileRow>,
    config: Option<WorkspaceConfig>,
}

#[derive(Default)]
pub(crate) struct RemoteSetupCache {
    built: Option<RemoteCard>,
    building: Option<(PathBuf, i64)>,
}

impl RemoteSetupCache {
    /// Whether a build for `root` in `bucket` should start now.
    fn needs_build(&self, root: &Path, bucket: i64) -> bool {
        let fresh = self
            .built
            .as_ref()
            .is_some_and(|built| built.root == root && built.bucket == bucket);
        let running = self
            .building
            .as_ref()
            .is_some_and(|(building, at)| building == root && *at == bucket);
        !fresh && !running
    }

    fn finish(&mut self, card: RemoteCard) {
        if self
            .building
            .as_ref()
            .is_some_and(|(root, bucket)| *root == card.root && *bucket == card.bucket)
        {
            self.building = None;
        }
        self.built = Some(card);
    }
}

impl WorkspaceView {
    /// The remote workspace's card, launch profiles and action rows as last
    /// built; starts a background build when that is missing or stale.
    /// Never reads the machine on this thread.
    pub(crate) fn remote_setup_card(
        &self,
        root: &Path,
        ctx: &mut ViewContext<Self>,
    ) -> (
        Option<SetupCardState>,
        Vec<LaunchProfileRow>,
        Vec<ProjectActionRow>,
    ) {
        let bucket = minute_bucket();
        let start = {
            let mut cache = self.remote_setup.borrow_mut();
            let start = cache.needs_build(root, bucket);
            if start {
                cache.building = Some((root.to_path_buf(), bucket));
            }
            start
        };
        if start {
            let job_root = root.to_path_buf();
            ctx.spawn(
                async move {
                    tokio::task::spawn_blocking(move || {
                        let card = setup_card_for(&job_root, None);
                        let profiles = launch_profiles_for(&job_root);
                        let config = effective_config(&job_root);
                        RemoteCard {
                            root: job_root,
                            bucket,
                            card,
                            profiles,
                            config,
                        }
                    })
                    .await
                    .ok()
                },
                move |view, built, ctx| {
                    match built {
                        Some(card) => view.remote_setup.borrow_mut().finish(card),
                        None => view.remote_setup.borrow_mut().building = None,
                    }
                    view.sync_left_panel(ctx);
                },
            );
        }
        let cache = self.remote_setup.borrow();
        match cache.built.as_ref().filter(|built| built.root == root) {
            Some(built) => (
                built.card.clone(),
                built.profiles.clone(),
                self.project_action_rows_from(root, built.config.clone()),
            ),
            None => (None, Vec::new(), Vec::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built(root: &str, bucket: i64) -> RemoteCard {
        RemoteCard {
            root: PathBuf::from(root),
            bucket,
            card: None,
            profiles: Vec::new(),
            config: None,
        }
    }

    #[test]
    fn one_build_at_a_time_and_reused_within_the_minute() {
        let mut cache = RemoteSetupCache::default();
        let root = Path::new("/r/a");
        assert!(cache.needs_build(root, 5));
        cache.building = Some((root.to_path_buf(), 5));
        assert!(!cache.needs_build(root, 5), "a build is already running");
        cache.finish(built("/r/a", 5));
        assert!(cache.building.is_none());
        assert!(!cache.needs_build(root, 5), "fresh within the minute");
        assert!(cache.needs_build(root, 6), "stale next minute");
        assert!(cache.needs_build(Path::new("/r/b"), 5), "another workspace");
    }
}
