//! The Files tab: the selected file's diff with the changed files beside it,
//! as a tree that can be filtered and hidden.

use std::path::Path;

use dragent_editor::FileKind;

use super::page::{diff, empty, icon_button, pad, rule, scroll};
use super::*;
use crate::automations::widgets::one_line;
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::medium;
use crate::shared_input::{shared_input, SharedInputIcon, SharedInputOpts, SharedInputWidth};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Empty, Expanded, Flex, MainAxisSize,
    ParentElement,
};
use warpui_core::elements::{CacheOption, Hoverable, Image};
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};

const ROW_HEIGHT: f32 = 28.0;
const ROW_RADIUS: f32 = 6.0;
/// A row's inset, and how much further in each level starts.
const ROW_INSET: f32 = 8.0;
const INDENT: f32 = 12.0;
const ICON: f32 = 14.0;
const TEXT: f32 = 13.0;
/// The panel's share of the review beside it, within these widths.
const SHARE: f32 = 0.3;
const MIN_WIDTH: f32 = 200.0;
const MAX_WIDTH: f32 = 320.0;

// ── The tree ─────────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq)]
enum Node<'a> {
    /// `name` spans several folders when each holds only the next one.
    Folder {
        name: String,
        path: String,
        children: Vec<Node<'a>>,
    },
    File {
        name: &'a str,
        path: &'a str,
    },
}

/// Folders first, then files, each in name order.
fn build<'a>(paths: &[&'a str]) -> Vec<Node<'a>> {
    level(
        paths.iter().map(|path| (*path, *path)).collect(),
        String::new(),
    )
}

/// One level: each file's full path, and what is left of it below `parent`.
fn level<'a>(files: Vec<(&'a str, &'a str)>, parent: String) -> Vec<Node<'a>> {
    let mut folders: Vec<(&str, Vec<(&'a str, &'a str)>)> = Vec::new();
    let mut nodes = Vec::new();
    for (path, rest) in files {
        match rest.split_once('/') {
            Some((folder, below)) => match folders.iter_mut().find(|(name, _)| *name == folder) {
                Some((_, inside)) => inside.push((path, below)),
                None => folders.push((folder, vec![(path, below)])),
            },
            None => nodes.push(Node::File { name: rest, path }),
        }
    }
    let by_name = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b));
    folders.sort_by(|a, b| by_name(a.0, b.0));
    nodes.sort_by(|a, b| match (a, b) {
        (Node::File { name: a, .. }, Node::File { name: b, .. }) => by_name(a, b),
        _ => std::cmp::Ordering::Equal,
    });
    let mut all: Vec<Node> = folders
        .into_iter()
        .map(|(name, inside)| {
            let path = if parent.is_empty() {
                name.to_string()
            } else {
                format!("{parent}/{name}")
            };
            let mut children = level(inside, path.clone());
            // A folder holding only a folder shares its row.
            if let [Node::Folder { .. }] = children.as_slice() {
                if let Some(Node::Folder {
                    name: inner,
                    path,
                    children,
                }) = children.pop()
                {
                    return Node::Folder {
                        name: format!("{name}/{inner}"),
                        path,
                        children,
                    };
                }
            }
            Node::Folder {
                name: name.to_string(),
                path,
                children,
            }
        })
        .collect();
    all.append(&mut nodes);
    all
}

fn matches(path: &str, query: &str) -> bool {
    path.to_lowercase().contains(&query.trim().to_lowercase())
}

// ── The tab ──────────────────────────────────────────────────────────────────

pub(super) fn files(v: &PullRequestsView, p: &Item) -> Box<dyn Element> {
    let values = v.file_values();
    let selected = values
        .iter()
        .find(|file| Some(text(file, "filename")) == v.selected_file.as_deref());
    let loading = v.detail_loading && values.is_empty();
    let code = match selected {
        Some(file) => diff(v, p, file),
        None if loading => empty(
            v,
            &crate::i18n::translate("reviews.files.loading_title", "Loading changed files…"),
            &crate::i18n::translate("reviews.files.loading_body", "The review overview is ready. File diffs will appear as soon as the provider returns them."),
        ),
        None => empty(
            v,
            &crate::i18n::translate("reviews.files.empty_title", "No file selected"),
            &crate::i18n::translate("reviews.files.empty_body", "Choose a changed file to review its diff. Binary or oversized diffs can be opened on the provider."),
        ),
    };
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(Expanded::new(1.0, code).finish());
    // Its button is in the file's own bar, so with no file it always shows.
    if !v.tree && selected.is_some() {
        return row.finish();
    }
    let width = (super::page::detail_width(v) * SHARE).clamp(MIN_WIDTH, MAX_WIDTH);
    row.with_child(rule(&v.theme, true))
        .with_child(
            ConstrainedBox::new(panel(v, p, loading, selected.is_some()))
                .with_width(width)
                .finish(),
        )
        .finish()
}

fn viewed(v: &PullRequestsView, p: &Item, path: &str) -> bool {
    v.viewed
        .contains(&format!("{}:{}:{}", p.key(), v.pending_head, path))
}

fn panel(v: &PullRequestsView, p: &Item, loading: bool, closable: bool) -> Box<dyn Element> {
    let filter = shared_input(
        &v.theme,
        &v.file_filter,
        SharedInputOpts {
            leading_icon: Some(SharedInputIcon {
                icon: AppIcon::Search,
                size: 13.0,
            }),
            width: SharedInputWidth::Fill,
            ..Default::default()
        },
    );
    let mut head = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0)
        .with_child(Expanded::new(1.0, filter).finish())
        .with_child(icon_button(
            v,
            "files-hide-viewed",
            if v.hide_viewed {
                AppIcon::EyeOff
            } else {
                AppIcon::Eye
            },
            if v.hide_viewed {
                crate::i18n::translate("reviews.files.show_viewed", "Show viewed files")
            } else {
                crate::i18n::translate("reviews.files.hide_viewed_files", "Hide viewed files")
            },
            Some(Action::HideViewed),
        ));
    if closable {
        head = head.with_child(icon_button(
            v,
            "files-close",
            AppIcon::XClose,
            crate::i18n::translate("reviews.files.hide_tree", "Hide file tree"),
            Some(Action::Tree),
        ));
    }
    let values = v.file_values();
    let shown: Vec<&str> = values
        .iter()
        .map(|file| text(file, "filename"))
        .filter(|path| !v.hide_viewed || !viewed(v, p, path))
        .filter(|path| matches(path, &v.file_query))
        .collect();
    let body = if loading {
        loading_rows(v)
    } else if shown.is_empty() {
        message(
            v,
            if values.is_empty() {
                crate::i18n::intern_label(crate::i18n::translate("reviews.files.no_files_changed", "No files changed"))
            } else if v.file_query.trim().is_empty() {
                crate::i18n::intern_label(crate::i18n::translate("reviews.files.every_file_viewed", "Every file is viewed"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("reviews.files.no_matching_files", "No matching files"))
            },
        )
    } else {
        let mut rows = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min);
        add_rows(v, p, &build(&shown), 0, &mut rows);
        scroll(v, &v.files_scroll, pad(rows.finish(), 4.0, 4.0))
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(pad(head.finish(), 8.0, 8.0))
        .with_child(rule(&v.theme, false))
        .with_child(Expanded::new(1.0, body).finish())
        .finish()
}

fn add_rows(v: &PullRequestsView, p: &Item, nodes: &[Node], depth: usize, rows: &mut Flex) {
    // A filter shows every match, whatever was folded.
    let filtering = !v.file_query.trim().is_empty();
    for node in nodes {
        match node {
            Node::Folder {
                name,
                path,
                children,
            } => {
                let open = filtering || !v.collapsed_dirs.contains(path);
                rows.add_child(row(
                    v,
                    depth,
                    Row {
                        key: format!("dir-{path}"),
                        name,
                        leading: Leading::Folder { open },
                        selected: false,
                        viewed: false,
                        action: Action::ToggleDirectory(path.clone()),
                    },
                ));
                if open {
                    add_rows(v, p, children, depth + 1, rows);
                }
            }
            Node::File { name, path } => rows.add_child(row(
                v,
                depth,
                Row {
                    key: format!("file-{path}"),
                    name,
                    leading: Leading::File(FileKind::from_path(Path::new(path)).icon_asset()),
                    selected: v.selected_file.as_deref() == Some(*path),
                    viewed: viewed(v, p, path),
                    action: Action::File(path.to_string()),
                },
            )),
        }
    }
}

#[derive(Clone, Copy)]
enum Leading {
    Folder { open: bool },
    File(&'static str),
}

struct Row<'a> {
    key: String,
    name: &'a str,
    leading: Leading,
    selected: bool,
    viewed: bool,
    action: Action,
}

fn row(v: &PullRequestsView, depth: usize, row: Row) -> Box<dyn Element> {
    let (theme, ui, id) = (v.theme, v.ui, v.id);
    let Row {
        key,
        name,
        leading,
        selected,
        viewed,
        action,
    } = row;
    let name = name.to_string();
    Hoverable::new(v.mouse(&key), move |mouse| {
        let lit = selected || mouse.is_hovered();
        let ink = if lit && !viewed {
            theme.main_text()
        } else if viewed && !lit {
            theme.disabled_text()
        } else {
            theme.sub_text()
        };
        let (mark, label) = match leading {
            Leading::Folder { open } => (
                render_icon(
                    if open {
                        AppIcon::ChevronDown
                    } else {
                        AppIcon::ChevronRight
                    },
                    theme.sub_text(),
                    ICON,
                ),
                medium(ui, &name, TEXT, ink),
            ),
            Leading::File(asset) => (
                ConstrainedBox::new(
                    Image::new(
                        warpui_core::assets::asset_cache::AssetSource::Bundled { path: asset },
                        CacheOption::BySize,
                    )
                    .contain()
                    .finish(),
                )
                .with_width(ICON)
                .with_height(ICON)
                .finish(),
                one_line(ui, &name, TEXT, ink),
            ),
        };
        let mut content = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(mark)
            .with_child(Expanded::new(1.0, label).finish());
        if viewed {
            content = content.with_child(render_icon(AppIcon::Check, theme.sub_text(), 12.0));
        }
        ConstrainedBox::new(
            Container::new(content.finish())
                .with_background_color(if selected {
                    theme.surface_3()
                } else if mouse.is_hovered() {
                    theme.surface_2()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(ROW_RADIUS)))
                .with_padding_left(ROW_INSET + depth as f32 * INDENT)
                .with_padding_right(ROW_INSET)
                .finish(),
        )
        .with_height(ROW_HEIGHT)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, action.clone()))
    .finish()
}

fn message(v: &PullRequestsView, words: &str) -> Box<dyn Element> {
    Align::new(one_line(v.ui, words, 12.0, v.theme.disabled_text())).finish()
}

/// Rows-to-be while the provider answers.
fn loading_rows(v: &PullRequestsView) -> Box<dyn Element> {
    let block = |width: f32, height: f32, radius: f32| {
        ConstrainedBox::new(
            Container::new(Empty::new().finish())
                .with_background_color(v.theme.surface_2())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)))
                .finish(),
        )
        .with_width(width)
        .with_height(height)
        .finish()
    };
    let mut rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(14.0);
    for (index, width) in [130.0, 90.0, 120.0, 75.0, 105.0].into_iter().enumerate() {
        let bar = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(block(ICON, ICON, 3.0))
            .with_child(block(width, 10.0, 5.0))
            .finish();
        rows = rows.with_child(
            Container::new(bar)
                .with_padding_left((index % 2) as f32 * INDENT)
                .finish(),
        );
    }
    pad(rows.finish(), 12.0, 12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(nodes: &[Node], depth: usize, out: &mut Vec<String>) {
        for node in nodes {
            match node {
                Node::Folder { name, children, .. } => {
                    out.push(format!("{}{name}/", "  ".repeat(depth)));
                    outline(children, depth + 1, out);
                }
                Node::File { name, .. } => out.push(format!("{}{name}", "  ".repeat(depth))),
            }
        }
    }

    #[test]
    fn folders_lead_and_lone_ones_share_a_row() {
        let tree = build(&[
            "README.md",
            "src/invitations.ts",
            "src/components/dialogs/Invite.tsx",
            "src/components/dialogs/Alert.tsx",
            "app/web/index.ts",
            "Cargo.toml",
        ]);
        let mut rows = Vec::new();
        outline(&tree, 0, &mut rows);
        assert_eq!(
            rows,
            [
                "app/web/",
                "  index.ts",
                "src/",
                "  components/dialogs/",
                "    Alert.tsx",
                "    Invite.tsx",
                "  invitations.ts",
                "Cargo.toml",
                "README.md",
            ]
        );
        // Folding a shared row folds the innermost folder.
        let Node::Folder { path, .. } = &tree[0] else {
            panic!("a folder first");
        };
        assert_eq!(path, "app/web");
    }

    #[test]
    fn a_file_and_a_folder_can_share_a_name() {
        let tree = build(&["foo", "foo/bar.ts"]);
        assert_eq!(tree.len(), 2);
        assert!(matches!(&tree[0], Node::Folder { name, .. } if name == "foo"));
        assert!(matches!(&tree[1], Node::File { path: "foo", .. }));
    }

    #[test]
    fn the_filter_reads_the_whole_path() {
        assert!(matches("src/Components/Invite.tsx", " components/inv "));
        assert!(!matches("src/Components/Invite.tsx", "tests"));
        assert!(matches("anything", ""));
    }
}
