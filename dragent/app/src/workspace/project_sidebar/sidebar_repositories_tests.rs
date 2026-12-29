use std::path::Path;

use super::{matching_files, pinned_section, ChangeGroups, RepositorySections};
use crate::console::git_status::{GitStatus, GitStatusEntry};

fn entry(rel_path: &str, index: char, work: char) -> GitStatusEntry {
    GitStatusEntry {
        rel_path: rel_path.to_string(),
        index,
        work,
    }
}

fn status() -> GitStatus {
    GitStatus {
        entries: vec![
            entry("src/App.rs", 'M', 'M'),
            entry("src/lib.rs", 'A', ' '),
            entry("notes.md", '?', '?'),
        ],
        ..Default::default()
    }
}

#[test]
fn a_section_is_open_until_the_person_folds_it() {
    let api = Path::new("/work/api");
    let mut sections = RepositorySections::default();
    assert!(sections.is_open(api));
    sections.set_open(api, false);
    assert!(!sections.is_open(api));
    assert!(sections.is_open(Path::new("/work/web")));
    sections.set_open(api, true);
    assert!(sections.is_open(api));
}

#[test]
fn groups_fold_for_one_repository_only() {
    let (api, web) = (Path::new("/work/api"), Path::new("/work/web"));
    let mut sections = RepositorySections::default();
    sections.toggle_group(api, true);
    assert!(sections.group_folded(api, true));
    assert!(!sections.group_folded(api, false));
    assert!(!sections.group_folded(web, true));
    sections.toggle_group(api, true);
    assert!(!sections.group_folded(api, true));
}

#[test]
fn the_header_of_the_section_scrolled_through_is_pinned() {
    // Open, folded, open.
    let sections = [(300.0, true), (40.0, false), (500.0, true)];
    let pinned = |scroll| pinned_section(scroll, 40.0, &sections);
    assert_eq!(pinned(0.0), None);
    assert_eq!(pinned(1.0), Some(0));
    assert_eq!(pinned(260.0), Some(0));
    // The next header is coming up: it is never covered.
    assert_eq!(pinned(261.0), None);
    // Over a folded section, and exactly at the third one's start.
    assert_eq!(pinned(320.0), None);
    assert_eq!(pinned(340.0), None);
    assert_eq!(pinned(400.0), Some(2));
    assert_eq!(pinned(2000.0), None);
    assert_eq!(pinned_section(10.0, 40.0, &[]), None);
}

#[test]
fn the_filter_leaves_out_files_and_repositories_that_dont_match() {
    let status = status();
    assert_eq!(matching_files(&status, ""), 3);
    assert_eq!(matching_files(&status, "app"), 1);
    assert_eq!(matching_files(&status, "missing"), 0);

    let groups = ChangeGroups::new(&status, "src/");
    assert_eq!(groups.staged.len(), 2);
    assert_eq!(groups.changes.len(), 1);

    let groups = ChangeGroups::new(&status, "notes");
    assert!(groups.staged.is_empty());
    assert!(groups.has_staged);
    assert_eq!(groups.changes[0].rel_path, "notes.md");
}

#[test]
fn each_repository_keeps_its_own_unsent_message() {
    let (api, web) = (Path::new("/work/api"), Path::new("/work/web"));
    let mut sections = RepositorySections::default();
    assert_eq!(
        sections.swap_draft(Some(api), Some(web), "Fix login"),
        Some(String::new())
    );
    assert_eq!(
        sections.swap_draft(Some(web), Some(api), "New page"),
        Some("Fix login".to_string())
    );
    // Sent or emptied: nothing comes back.
    assert_eq!(
        sections.swap_draft(Some(api), Some(web), ""),
        Some("New page".to_string())
    );
    assert_eq!(
        sections.swap_draft(Some(web), Some(api), ""),
        Some(String::new())
    );
}

#[test]
fn picking_the_same_repository_or_the_first_one_keeps_the_text() {
    let api = Path::new("/work/api");
    let mut sections = RepositorySections::default();
    assert_eq!(sections.swap_draft(Some(api), Some(api), "Fix"), None);
    assert_eq!(sections.swap_draft(None, Some(api), "Fix"), None);

    sections.set_draft(api, "Written for me");
    assert_eq!(
        sections.swap_draft(None, Some(api), ""),
        Some("Written for me".to_string())
    );
}
