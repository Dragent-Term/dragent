use super::*;

#[test]
fn only_files_of_no_open_project_are_outside() {
    let held = tempfile::tempdir().unwrap();
    let base = held.path();
    for folder in ["shop/web/src", "worker/src", "elsewhere"] {
        std::fs::create_dir_all(base.join(folder)).unwrap();
    }
    std::process::Command::new("git").args(["init", "-q"]).current_dir(base.join("shop")).status().unwrap();
    for file in ["shop/readme.md", "shop/web/a.ts", "worker/src/b.ts", "elsewhere/c.ts"] {
        std::fs::write(base.join(file), "a").unwrap();
    }
    let projects = Projects { front: Some(base.join("shop/web")), open: vec![base.join("shop/web"), base.join("worker")] };
    assert!(!projects.leave_out(&base.join("shop/web/a.ts")));
    assert!(!projects.leave_out(&base.join("shop/readme.md")), "the shell is in a folder of the repository");
    assert!(!projects.leave_out(&base.join("worker/src/b.ts")), "another open workspace");
    assert!(!projects.leave_out(&normalize_path(&base.join("shop/web")).join("a.ts")), "by its real path");
    assert!(projects.leave_out(&base.join("elsewhere/c.ts")));
    let nowhere = Projects { front: None, open: vec![base.join("worker")] };
    assert!(!nowhere.leave_out(&base.join("elsewhere/c.ts")));
}
