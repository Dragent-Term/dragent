use super::*;
use std::path::Path;

#[test]
fn nested_documents_require_all_parent_directories_to_be_expanded() {
    let mut model = ProjectSidebarModel::new();
    assert!(model.is_document_visible(Path::new("README.md")));
    assert!(!model.is_document_visible(Path::new("src/features/editor.rs")));

    model.expanded_directories.insert(PathBuf::from("src"));
    assert!(model.is_document_visible(Path::new("src/lib.rs")));
    assert!(!model.is_document_visible(Path::new("src/features/editor.rs")));

    model
        .expanded_directories
        .insert(PathBuf::from("src/features"));
    assert!(model.is_document_visible(Path::new("src/features/editor.rs")));
}

#[test]
fn restored_expanded_directories_remain_loaded_for_refreshes() {
    let mut model = ProjectSidebarModel::new();
    model.configure_recovery(
        PathBuf::from("/workspace"),
        Vec::new(),
        vec![PathBuf::from("src"), PathBuf::from("src/features")],
    );

    let loaded = model.loaded_directories();
    assert!(loaded.contains(&PathBuf::new()));
    assert!(loaded.contains(&PathBuf::from("src")));
    assert!(loaded.contains(&PathBuf::from("src/features")));
}

#[test]
fn draft_identity_includes_the_workspace_root() {
    let mut model = ProjectSidebarModel::new();
    model.workspace_root = PathBuf::from("/workspace/one");
    let first = model.draft_key(Path::new("src/main.rs"));
    model.workspace_root = PathBuf::from("/workspace/two");
    let second = model.draft_key(Path::new("src/main.rs"));

    assert_ne!(first, second);
}

#[test]
fn inactive_editor_tab_reports_its_recovery_copy_as_dirty() {
    let mut model = ProjectSidebarModel::new();
    let root = PathBuf::from("/workspace/one");
    let path = PathBuf::from("src/main.rs");
    model.workspace_root = root.clone();
    model.document_drafts.insert(
        (root.clone(), path.clone()),
        PersistedWorkingCopy {
            workspace_root: root.clone(),
            relative_path: path.clone(),
            draft_text: "fn changed() {}".to_string(),
            base_hash: 1,
            base_size: 1,
            base_modified_unix_ms: None,
            revision: 1,
            updated_at_unix_ms: 1,
        },
    );

    assert!(model.document_is_dirty(&root, &path));
    assert!(!model.document_is_dirty(&root, Path::new("src/lib.rs")));
}
