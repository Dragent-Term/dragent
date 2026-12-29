//! The Changes column of a workspace holding several repositories, on
//! made-up ones that never touch the disk.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use warpui::elements::{Align, ChildView, ConstrainedBox, Element, Empty};
use warpui::{ModelHandle, UpdateModel, UpdateView, ViewContext};
use warpui_core::units::IntoPixels;

use super::Preview;
use crate::console::git_status::{GitDiffFileStat, GitStatus, GitStatusEntry};
use crate::git_status::{GitRepoStatusEvent, GitRepoStatusModel};
use crate::theme::Theme;
use crate::workspace::project_sidebar::{
    GitPanelRepository, GitPanelState, ProjectSidebarModel, ProjectSidebarView, SidebarTab,
};

const HEIGHT: f32 = 760.0;

fn width_of(state: &str) -> f32 {
    if state == "narrow" {
        260.0
    } else {
        340.0
    }
}

/// Path, index and worktree letters, lines added and removed.
type File = (&'static str, char, char, u32, u32);

struct Repository {
    name: &'static str,
    branch: &'static str,
    ahead: u32,
    behind: u32,
    files: &'static [File],
}

const WEB: &[File] = &[
    ("src/checkout/summary.tsx", 'M', ' ', 24, 6),
    ("src/checkout/total.ts", 'M', 'M', 12, 3),
    ("src/cart/cart.tsx", ' ', 'M', 8, 8),
    ("src/cart/empty.tsx", '?', '?', 0, 0),
    ("src/old-banner.tsx", ' ', 'D', 0, 41),
];

const MOBILE: &[File] = &[
    ("app/screens/Checkout.tsx", ' ', 'M', 31, 9),
    ("app/screens/Cart.tsx", ' ', 'M', 4, 1),
    ("app/theme.ts", ' ', 'M', 2, 2),
];

const MANY: &[File] = &[
    ("src/index.ts", 'M', ' ', 6, 1),
    ("src/routes.ts", 'M', ' ', 18, 4),
    ("src/handlers/create.ts", ' ', 'M', 22, 7),
    ("src/handlers/list.ts", ' ', 'M', 5, 5),
    ("src/handlers/remove.ts", ' ', 'M', 3, 12),
    ("src/lib/retry.ts", '?', '?', 0, 0),
    ("src/lib/time.ts", ' ', 'M', 1, 1),
    ("test/handlers.test.ts", ' ', 'M', 44, 0),
    ("README.md", ' ', 'M', 3, 1),
];

const LONG: &[File] = &[
    (
        "packages/design-system/src/components/navigation/BreadcrumbOverflowMenu.tsx",
        'M',
        ' ',
        120,
        48,
    ),
    (
        "packages/design-system/src/tokens/generated-color-tokens.ts",
        ' ',
        'M',
        1204,
        988,
    ),
];

fn repository(
    name: &'static str,
    branch: &'static str,
    (ahead, behind): (u32, u32),
    files: &'static [File],
) -> Repository {
    Repository {
        name,
        branch,
        ahead,
        behind,
        files,
    }
}

fn repositories(state: &str) -> Vec<Repository> {
    match state {
        "narrow" => vec![
            repository(
                "customer-facing-storefront-web-application",
                "feature/checkout-redesign-with-saved-payment-methods",
                (12, 3),
                LONG,
            ),
            repository(
                "internal-design-system-and-component-library",
                "chore/upgrade-everything-to-the-new-colour-tokens",
                (0, 128),
                MOBILE,
            ),
            repository("api", "main", (0, 0), &[]),
        ],
        "scrolled" => [
            "api", "web", "mobile", "billing", "search", "emails", "admin", "docs", "infra",
        ]
        .into_iter()
        .map(|name| repository(name, "feat/checkout", (1, 0), MANY))
        .collect(),
        "clean" => vec![
            repository("api", "main", (0, 2), &[]),
            repository("web", "feat/checkout", (3, 1), &[]),
        ],
        _ => vec![
            repository("api", "main", (0, 2), &[]),
            repository("web", "feat/checkout", (3, 1), WEB),
            repository("mobile", "feat/checkout", (1, 0), MOBILE),
            repository("docs", "main", (0, 0), &[]),
        ],
    }
}

fn status(repository: &Repository) -> GitStatus {
    let files = repository.files;
    let staged = |file: &&File| file.1 != ' ' && file.1 != '?';
    let untracked = files.iter().filter(|file| file.1 == '?').count();
    GitStatus {
        branch: repository.branch.into(),
        changed_files: (files.len() - untracked) as u32,
        staged: files.iter().filter(staged).count() as u32,
        modified: files
            .iter()
            .filter(|file| file.2 != ' ' && file.2 != '?')
            .count() as u32,
        untracked: untracked as u32,
        ahead: repository.ahead,
        behind: repository.behind,
        added: files.iter().map(|file| file.3).sum(),
        deleted: files.iter().map(|file| file.4).sum(),
        diff_files: files
            .iter()
            .map(|&(path, _, _, added, deleted)| {
                let (folder, filename) = path.rsplit_once('/').unwrap_or(("", path));
                GitDiffFileStat {
                    filename: filename.into(),
                    dir_short: folder.into(),
                    added,
                    deleted,
                    rel_path: path.into(),
                }
            })
            .collect(),
        staged_rel_paths: files
            .iter()
            .filter(staged)
            .map(|file| file.0.to_string())
            .collect(),
        entries: files
            .iter()
            .map(|&(path, index, work, ..)| GitStatusEntry {
                rel_path: path.into(),
                index,
                work,
            })
            .collect(),
    }
}

/// A model that always reports `status`. Its own first read finds no such
/// folder and clears it, so it is put back whenever that lands.
fn model(
    root: PathBuf,
    status: GitStatus,
    ctx: &mut ViewContext<Preview>,
) -> ModelHandle<GitRepoStatusModel> {
    let model = ctx.add_model(|model_ctx| GitRepoStatusModel::new(root, model_ctx));
    ctx.update_model(&model, |model, _| model.status = Some(status.clone()));
    ctx.subscribe_to_model(&model, move |preview, model, event, ctx| {
        if !matches!(event, GitRepoStatusEvent::Updated { status: None, .. }) {
            return;
        }
        ctx.update_model(&model, |model, _| model.status = Some(status.clone()));
        preview.redraw_changes_repositories(ctx);
    });
    model
}

impl Preview {
    fn redraw_changes_repositories(&self, ctx: &mut ViewContext<Self>) {
        if let Some(view) = &self.changes_repositories {
            ctx.update_view(view, |_, view_ctx| view_ctx.notify());
        }
        ctx.notify();
    }

    pub(super) fn prepare_changes_repositories(
        &mut self,
        state: &'static str,
        dark: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let (ui, mono, id) = (self.ui, self.code, self.view_id);
        let repositories: Vec<GitPanelRepository> = repositories(state)
            .iter()
            .map(|repository| {
                let root = PathBuf::from("/no-such-folder/shop").join(repository.name);
                GitPanelRepository {
                    name: repository.name.into(),
                    root: root.clone(),
                    model: model(root, status(repository), ctx),
                }
            })
            .collect();
        // As on arrival: the first one with changes.
        let active = match state {
            "narrow" | "scrolled" => &repositories[0],
            _ => &repositories[1],
        };
        let panel = GitPanelState {
            git_model: Some(active.model.clone()),
            cwd: Some(active.root.clone()),
            repositories: repositories.clone(),
            ..Default::default()
        };
        let sidebar_model = ctx.add_model(|_| ProjectSidebarModel::new());
        let view = ctx.add_typed_action_view(|view_ctx| {
            let panel = Rc::new(RefCell::new(panel));
            ProjectSidebarView::new(sidebar_model, id, theme, ui, mono, panel, view_ctx)
        });
        ctx.update_view(&view, |view, view_ctx| {
            view.sidebar_tab = SidebarTab::SourceControl;
            view.open_sidebar_tabs = vec![SidebarTab::SourceControl];
            if state == "filter" {
                view.git_filter_open = true;
                view.git_filter_text = "cart".into();
                let editor = view.git_filter_editor.clone();
                view_ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text("cart", editor_ctx)
                });
            }
            if state == "scrolled" {
                view.git_changes_scroll.scroll_to(760.0.into_pixels());
            }
            view_ctx.notify();
        });
        self.changes_repositories = Some(view);
        // The pinned header follows the scroll position of the frame before.
        ctx.spawn(
            async { warpui::r#async::Timer::after(Duration::from_millis(200)).await },
            |preview, _, ctx| preview.redraw_changes_repositories(ctx),
        );
    }

    pub(super) fn changes_repositories_preview(&self, state: &str) -> Box<dyn Element> {
        let Some(view) = &self.changes_repositories else {
            return Empty::new().finish();
        };
        let panel = ConstrainedBox::new(ChildView::new(view).finish())
            .with_width(width_of(state))
            .with_height(HEIGHT)
            .finish();
        Align::new(panel).finish()
    }
}
