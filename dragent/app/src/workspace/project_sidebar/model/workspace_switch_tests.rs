use super::*;
use std::path::Path;
use std::process::Command;

struct Checkouts {
    _temp: tempfile::TempDir,
    main: PathBuf,
    linked: PathBuf,
}

impl Checkouts {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let main = temp.path().join("project");
        let linked = temp.path().join("automation-workspace");
        std::fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        git(
            &main,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-qm",
                "initial",
            ],
        );
        git(
            &main,
            &[
                "worktree",
                "add",
                "-qb",
                "automation/daily-review",
                linked.to_str().unwrap(),
            ],
        );
        Self {
            _temp: temp,
            main: detect::normalize_path(&main),
            linked: detect::normalize_path(&linked),
        }
    }
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=.git/no-test-hooks",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn select(model: &mut ProjectSidebarModel, cwd: &PathBuf) -> u64 {
    model
        .update_project_context(std::slice::from_ref(cwd), Some(cwd.clone()))
        .unwrap()
        .0
}

fn assert_card(model: &ProjectSidebarModel, cwd: &Path, root: &Path, branch: &str) {
    assert_eq!(model.active_cwd.as_deref(), Some(cwd));
    assert_eq!(model.projects.len(), 1);
    assert_eq!(model.projects[0].path, cwd);
    assert_eq!(model.projects[0].git_root, root);
    assert_eq!(model.projects[0].branch.as_deref(), Some(branch));
}

#[test]
fn public_refresh_updates_identity_in_the_same_ui_update() {
    use warpui::{App, UpdateModel};

    let checkouts = Checkouts::new();
    App::test((), |mut app| async move {
        app.update(|ctx| {
            let sidebar = ctx.add_model(|_| ProjectSidebarModel::new());
            ctx.update_model(&sidebar, |model, model_ctx| {
                // Assert before returning control to the UI event loop:
                // no background callback can have published a card yet.
                for (root, branch) in [
                    (&checkouts.main, "main"),
                    (&checkouts.linked, "automation/daily-review"),
                    (&checkouts.main, "main"),
                ] {
                    model.refresh_all_cwds(
                        std::slice::from_ref(root),
                        Some(root.clone()),
                        model_ctx,
                    );
                    assert_card(model, root, root, branch);
                }
            });
        });
    });
}

#[test]
fn workspace_identity_updates_before_background_detection() {
    let checkouts = Checkouts::new();
    let mut model = ProjectSidebarModel::new();

    select(&mut model, &checkouts.main);
    assert_card(&model, &checkouts.main, &checkouts.main, "main");
    select(&mut model, &checkouts.linked);
    assert_card(
        &model,
        &checkouts.linked,
        &checkouts.linked,
        "automation/daily-review",
    );
    assert_eq!(model.projects[0].name, "project");
    select(&mut model, &checkouts.main);
    assert_card(&model, &checkouts.main, &checkouts.main, "main");
}

#[test]
fn delayed_detection_cannot_restore_an_inactive_workspace() {
    let checkouts = Checkouts::new();
    let mut model = ProjectSidebarModel::new();
    let old_generation = select(&mut model, &checkouts.main);
    let delayed = build_project_identity(&checkouts.main, &checkouts.main);
    let generation = select(&mut model, &checkouts.linked);

    assert!(!model.apply_project_info(old_generation, delayed));
    assert_card(
        &model,
        &checkouts.linked,
        &checkouts.linked,
        "automation/daily-review",
    );
    assert!(model.apply_project_info(
        generation,
        build_project_identity(&checkouts.linked, &checkouts.linked)
    ));
    assert_card(
        &model,
        &checkouts.linked,
        &checkouts.linked,
        "automation/daily-review",
    );
}

#[test]
fn rapid_round_trip_rejects_the_first_visit_even_for_the_same_root() {
    let checkouts = Checkouts::new();
    let mut model = ProjectSidebarModel::new();
    let old_generation = select(&mut model, &checkouts.main);
    let mut delayed = build_project_identity(&checkouts.main, &checkouts.main);
    delayed.status_label = Some("outdated status".into());
    select(&mut model, &checkouts.linked);
    let generation = select(&mut model, &checkouts.main);

    assert!(!model.apply_project_info(old_generation, delayed));
    assert!(model.projects[0].status_label.is_none());
    assert!(model.apply_project_info(
        generation,
        build_project_identity(&checkouts.main, &checkouts.main)
    ));
}

#[test]
fn returning_to_cached_workspace_reads_its_current_branch() {
    let checkouts = Checkouts::new();
    let mut model = ProjectSidebarModel::new();
    let generation = select(&mut model, &checkouts.main);
    let mut info = build_project_identity(&checkouts.main, &checkouts.main);
    info.runtimes.push(RuntimeInfo {
        kind: detect::RuntimeKind::Rust,
        version: "cached".into(),
    });
    assert!(model.apply_project_info(generation, info));
    select(&mut model, &checkouts.linked);
    git(
        &checkouts.main,
        &["checkout", "-qb", "renamed-while-inactive"],
    );

    let (_, pending) = model
        .update_project_context(
            std::slice::from_ref(&checkouts.main),
            Some(checkouts.main.clone()),
        )
        .unwrap();
    assert!(
        pending.is_empty(),
        "completed runtime detection should be reused"
    );
    assert_card(
        &model,
        &checkouts.main,
        &checkouts.main,
        "renamed-while-inactive",
    );
    assert_eq!(model.projects[0].runtimes[0].version, "cached");
}

#[test]
fn cwd_change_inside_the_same_repository_updates_the_displayed_path() {
    let checkouts = Checkouts::new();
    let nested = checkouts.main.join("src");
    std::fs::create_dir(&nested).unwrap();
    let mut model = ProjectSidebarModel::new();
    let generation = select(&mut model, &checkouts.main);
    assert!(model.apply_project_info(
        generation,
        build_project_identity(&checkouts.main, &checkouts.main)
    ));

    select(&mut model, &nested);
    assert_card(&model, &nested, &checkouts.main, "main");
    assert!(model
        .update_project_context(std::slice::from_ref(&nested), Some(nested.clone()))
        .is_none());
}

#[test]
fn leaving_git_or_clearing_context_rejects_pending_cards() {
    let checkouts = Checkouts::new();
    let plain = checkouts._temp.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    let mut model = ProjectSidebarModel::new();
    let generation = select(&mut model, &checkouts.main);

    select(&mut model, &plain);
    assert!(model.projects.is_empty());
    assert!(!model.apply_project_info(
        generation,
        build_project_identity(&checkouts.main, &checkouts.main)
    ));
    let generation = select(&mut model, &checkouts.linked);
    model.update_project_context(&[], None).unwrap();
    assert!(model.projects.is_empty());
    assert!(model.active_cwd.is_none());
    assert!(!model.apply_project_info(
        generation,
        build_project_identity(&checkouts.linked, &checkouts.linked)
    ));
}

#[test]
fn runtime_detection_does_not_overwrite_a_newer_branch_notification() {
    let checkouts = Checkouts::new();
    let mut model = ProjectSidebarModel::new();
    let generation = select(&mut model, &checkouts.main);
    let delayed = build_project_identity(&checkouts.main, &checkouts.main);
    model.projects[0].branch = Some("new-branch".into());

    assert!(model.apply_project_info(generation, delayed));
    assert_card(&model, &checkouts.main, &checkouts.main, "new-branch");
}
