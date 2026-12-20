//! The picked project's page: a header (who it is, what can be done with
//! it), a strip of sections, and one section's cards at a time.
//!
//! Fields on the computer (name, colour, where workspaces start, the default
//! agent …) save as they are edited, and the header says "Saved". The
//! commands and files live in the repository's `.dragent/workspace.json`, so
//! they save with one explicit button that checks them first.
use super::action::SettingsAction;
use super::project_config::{self, Loaded};
use super::projects::{
    avatar, short_path, ProjectPageAction, ProjectSection, ProjectSettingsAction,
    ProjectSettingsEntry,
};
use super::settings_view::SettingsView;
use super::widgets::{card_rows, setting_row};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Tone, Variant};
use crate::theme::Theme;
use warpui::color::ColorU;
use warpui::elements::{
    ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex,
    MainAxisSize, ParentElement, Wrap,
};
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

pub(crate) const PROJECT_AGENT_CHIP_TAG: &str = "settings_project_agent_chip";

fn page(action: ProjectPageAction) -> SettingsAction {
    SettingsAction::ProjectPage(action)
}

fn project_action(action: ProjectSettingsAction) -> SettingsAction {
    SettingsAction::Project(action)
}

/// The project's colour as stored, for its avatar and swatches.
/// Shortens a long path from the middle so its end stays visible:
/// `~/code/…/apps/web/src`.
fn middle_path(path: &str, max: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max {
        return path.to_string();
    }
    let head = (max / 3).max(4);
    let tail = max - head - 1;
    let a: String = chars[..head].iter().collect();
    let b: String = chars[chars.len() - tail..].iter().collect();
    format!("{a}…{b}")
}

fn stored_color(root: &std::path::Path) -> Option<ColorU> {
    project_config::project_color(root)
}

fn hex(color: ColorU) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

pub(super) fn project_detail(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let key = project.root.display().to_string();
    let section = view.project_page.section;
    let tint = stored_color(&project.root);

    // ── header ──
    let saved_note: Box<dyn Element> = match &view.project_page.just_saved {
        Some((root, _)) if root == &project.root => Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(render_icon(AppIcon::Check, theme.ui_green(), 13.0))
            .with_child(mui::text(ui, "Saved", 12.0, theme.sub_text()))
            .finish(),
        _ => warpui::elements::Empty::new().finish(),
    };
    let title = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(14.0)
        .with_child(header_picture(
            ui,
            theme,
            &project.root,
            &project.name,
            tint,
            52.0,
        ))
        .with_child(
            Expanded::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(4.0)
                    .with_child(mui::semibold(
                        ui,
                        project.name.clone(),
                        19.0,
                        theme.main_text(),
                    ))
                    .with_child(mui::line(
                        ui,
                        middle_path(&short_path(&project.path), 56),
                        12.5,
                        theme.sub_text(),
                    ))
                    .finish(),
            )
            .finish(),
        )
        .with_child(saved_note)
        .finish();

    let (status, tone) = if project.hidden {
        ("Hidden", Tone::Neutral)
    } else if project.in_sidebar {
        ("In sidebar", Tone::Success)
    } else {
        ("Saved", Tone::Neutral)
    };
    let meta_item = |icon: AppIcon, text: String| {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(icon, theme.sub_text(), 13.0))
            .with_child(mui::text(ui, text, 12.5, theme.sub_text()))
            .finish()
    };
    let meta = Wrap::row()
        .with_spacing(16.0)
        .with_run_spacing(8.0)
        .with_child(mui::pill(theme, ui, status, tone))
        .with_child(meta_item(
            if project.remote {
                AppIcon::Monitor
            } else {
                AppIcon::Monitor
            },
            if project.remote {
                project.machine.clone()
            } else {
                "This computer".into()
            },
        ))
        .with_child(meta_item(
            AppIcon::FolderGit,
            mui::count(project.workspaces, "workspace", "workspaces"),
        ))
        .finish();

    let mut actions = Wrap::row()
        .with_spacing(8.0)
        .with_run_spacing(8.0)
        .with_child(mui::button(
            theme,
            ui,
            id,
            view.hover(&format!("project_open:{key}")),
            Some(AppIcon::FolderOpen),
            "Open",
            Variant::Primary,
            Size::Md,
            true,
            project_action(ProjectSettingsAction::Open(project.root.clone())),
        ));

    // ── section strip ──
    let tabs: Vec<Box<dyn Element>> = ProjectSection::ALL
        .iter()
        .map(|candidate| {
            mui::tab_compact(
                theme,
                ui,
                id,
                view.hover(&format!("project_section:{}", candidate.label())),
                candidate.icon(),
                candidate.label(),
                *candidate == section,
                page(ProjectPageAction::Section(*candidate)),
            )
        })
        .collect();
    // Wraps onto a second line when the page is narrow.
    let mut strip_row = Wrap::row().with_spacing(14.0).with_run_spacing(8.0);
    for tab in tabs {
        strip_row = strip_row.with_child(tab);
    }
    let strip: Box<dyn Element> = Container::new(strip_row.finish())
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .finish();

    let body = match section {
        ProjectSection::General => general(view, theme, project),
        ProjectSection::Workspaces => workspaces(view, theme, project),
        ProjectSection::Repositories => repositories(view, theme, project),
        ProjectSection::Commands => commands(view, theme, project),
        ProjectSection::Files => files(view, theme, project),
        ProjectSection::Defaults => defaults(view, theme, project),
        ProjectSection::Danger => danger(view, theme, project),
    };

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(title)
        .with_child(Container::new(meta).with_padding_top(14.0).finish())
        .with_child(
            Container::new(actions.finish())
                .with_padding_top(16.0)
                .finish(),
        )
        .with_child(Container::new(strip).with_padding_top(22.0).finish())
        .with_child(Container::new(body).with_padding_top(20.0).finish())
        .finish()
}

/// The project's picture at `size`: its resolved icon when it has one,
/// else the tinted letter tile.
fn header_picture(
    ui: warpui::fonts::FamilyId,
    theme: &Theme,
    root: &std::path::Path,
    name: &str,
    tint: Option<ColorU>,
    size: f32,
) -> Box<dyn Element> {
    let letter = || avatar_tinted(ui, name, size, tint);
    match crate::workspace::project_icons::icon_for(root) {
        Some(path) => {
            use warpui_core::assets::asset_cache::AssetSource;
            use warpui_core::image_cache::CacheOption;
            Container::new(
                ConstrainedBox::new(
                    warpui::elements::Image::new(
                        AssetSource::LocalFile {
                            path: path.to_string_lossy().into_owned(),
                        },
                        CacheOption::BySize,
                    )
                    .contain()
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                        (size * 0.24).round(),
                    )))
                    .before_load(letter())
                    .on_load_failure(letter())
                    .finish(),
                )
                .with_width(size)
                .with_height(size)
                .finish(),
            )
            .with_background_color(theme.surface_2())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                (size * 0.24).round(),
            )))
            .finish()
        }
        None => letter(),
    }
}

fn avatar_tinted(
    ui: warpui::fonts::FamilyId,
    name: &str,
    size: f32,
    tint: Option<ColorU>,
) -> Box<dyn Element> {
    match tint {
        None => avatar(ui, name, size),
        Some(color) => {
            let initial = name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "·".into());
            Container::new(mui::sized(
                warpui::elements::Align::new(mui::semibold(
                    ui,
                    initial,
                    (size * 0.42).round(),
                    color,
                ))
                .finish(),
                size,
                size,
            ))
            .with_background_color(mui::alpha(color, 0x24))
            .with_border(Border::all(1.0).with_border_color(mui::alpha(color, 0x55)))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                (size * 0.28).round(),
            )))
            .finish()
        }
    }
}

// ── building blocks ─────────────────────────────────────────────────────────

/// A section's one-line promise, over its cards.
fn section_intro(view: &SettingsView, theme: &Theme, title: &str, blurb: &str) -> Box<dyn Element> {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(mui::semibold(view.ui_font, title, 15.0, theme.main_text()))
        .with_child(mui::text(view.ui_font, blurb, 12.5, theme.sub_text()))
        .finish()
}

fn stack(children: Vec<Box<dyn Element>>) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(16.0);
    for child in children {
        column = column.with_child(child);
    }
    column.finish()
}

fn card_body(theme: &Theme, children: Vec<Box<dyn Element>>) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(20.0);
    for child in children {
        column = column.with_child(child);
    }
    mui::card(theme, column.finish())
}

fn input(view: &SettingsView, theme: &Theme, editor_key: &str) -> Box<dyn Element> {
    match view.repo_editors.get(editor_key) {
        Some(editor) => crate::shared_input::shared_input(
            theme,
            editor,
            crate::shared_input::SharedInputOpts {
                height: Some(mui::CONTROL_HEIGHT),
                radius: mui::RADIUS_CONTROL,
                pad_left: 11.0,
                pad_right: 11.0,
                ..Default::default()
            },
        ),
        None => mui::text(view.ui_font, "…", 12.5, theme.sub_text()),
    }
}

/// A text field with its hint, or the reason its value isn't saved.
fn field(
    view: &SettingsView,
    theme: &Theme,
    root_key: &str,
    field: &'static str,
    label: &str,
    hint: &str,
) -> Box<dyn Element> {
    let control = input(view, theme, &format!("repo_{field}:{root_key}"));
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(7.0)
        .with_child(mui::medium(view.ui_font, label, 12.5, theme.sub_text()))
        .with_child(control);
    match view.project_page.field_errors.get(field) {
        Some(problem) => {
            column = column.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(render_icon(AppIcon::CircleX, theme.ui_red(), 12.0))
                    .with_child(mui::text(
                        view.ui_font,
                        problem.clone(),
                        11.5,
                        theme.ui_red(),
                    ))
                    .finish(),
            )
        }
        None => {
            column = column.with_child(mui::text(view.ui_font, hint, 11.5, theme.disabled_text()))
        }
    }
    column.finish()
}

fn chip(
    theme: &Theme,
    ui: warpui::fonts::FamilyId,
    hover: warpui_core::elements::MouseStateHandle,
    view_id: warpui::EntityId,
    label: String,
    remove: SettingsAction,
) -> Box<dyn Element> {
    let theme = *theme;
    Hoverable::new(hover, move |state| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(mui::text(ui, label.clone(), 12.0, theme.main_text()))
                .with_child(render_icon(
                    AppIcon::XClose,
                    if state.is_hovered() {
                        theme.ui_red()
                    } else {
                        theme.disabled_text()
                    },
                    11.0,
                ))
                .finish(),
        )
        .with_background_color(theme.surface_2())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_padding_left(9.0)
        .with_padding_right(8.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, remove.clone()))
    .finish()
}

/// A line of guidance under an empty list.
fn hint(view: &SettingsView, theme: &Theme, text: &str) -> Box<dyn Element> {
    mui::text(view.ui_font, text, 12.0, theme.disabled_text())
}

fn add_row(
    view: &SettingsView,
    theme: &Theme,
    editors: &[&str],
    button_key: &str,
    label: &str,
    action: ProjectPageAction,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0);
    for editor in editors {
        row = row.with_child(Expanded::new(1.0, input(view, theme, editor)).finish());
    }
    row.with_child(mui::button(
        theme,
        view.ui_font,
        view.view_id,
        view.hover(button_key),
        Some(AppIcon::Plus),
        label,
        Variant::Secondary,
        Size::Md,
        true,
        page(action),
    ))
    .finish()
}

fn draft_problem(view: &SettingsView, theme: &Theme) -> Option<Box<dyn Element>> {
    view.project_page.field_errors.get("draft").map(|problem| {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::CircleX, theme.ui_red(), 12.0))
            .with_child(mui::text(
                view.ui_font,
                problem.clone(),
                11.5,
                theme.ui_red(),
            ))
            .finish()
    })
}

// ── General ─────────────────────────────────────────────────────────────────

fn general(view: &SettingsView, theme: &Theme, project: &ProjectSettingsEntry) -> Box<dyn Element> {
    let ui = view.ui_font;
    let key = project.root.display().to_string();
    let current = RepoColor::of(&project.root);

    let swatch = |color: Option<ColorU>, name: &str| {
        let selected = current.matches(color);
        let theme = *theme;
        let value = color.map(hex);
        let hover = view.hover(&format!("project_color:{key}:{name}"));
        let view_id = view.view_id;
        Hoverable::new(hover, move |state| {
            let fill = color.unwrap_or(theme.surface_2());
            Container::new(
                ConstrainedBox::new(
                    warpui::elements::Align::new(if color.is_none() {
                        render_icon(AppIcon::XClose, theme.disabled_text(), 11.0)
                    } else if selected {
                        render_icon(AppIcon::Check, theme.text_on(fill), 12.0)
                    } else {
                        warpui::elements::Empty::new().finish()
                    })
                    .finish(),
                )
                .with_width(26.0)
                .with_height(26.0)
                .finish(),
            )
            .with_background_color(fill)
            .with_border(
                Border::all(if selected || state.is_hovered() {
                    2.0
                } else {
                    1.0
                })
                .with_border_color(if selected {
                    theme.main_text()
                } else if state.is_hovered() {
                    theme.sub_text()
                } else {
                    theme.outline()
                }),
            )
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(view_id, page(ProjectPageAction::Color(value.clone())))
        })
        .finish()
    };
    let mut swatches = Wrap::row().with_spacing(8.0).with_run_spacing(8.0);
    for (index, color) in crate::workspace::tab_color_options()
        .into_iter()
        .enumerate()
    {
        swatches = swatches.with_child(swatch(color, &index.to_string()));
    }
    let color_field = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(mui::medium(ui, "Letter colour", 12.5, theme.sub_text()))
        .with_child(swatches.finish())
        .with_child(hint(
            view,
            theme,
            "Tints the letter tile when the project has no picture.",
        ))
        .finish();

    // The project icon: a live preview beside its source — automatic
    // (the repo's own icon or GitHub avatar), a typed path, or one of
    // the icon files already in the project.
    let stored_icon = crate::settings::RepoSettingsStore::get(&project.root)
        .and_then(|settings| settings.icon_path)
        .filter(|path| !path.trim().is_empty());
    let icon_status = match &stored_icon {
        Some(rel) => format!("Custom icon · {rel}"),
        None => {
            "Automatic — this project's own icon or its GitHub avatar, else the letter.".to_string()
        }
    };
    let mut icon_col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(mui::medium(ui, "Project icon", 12.5, theme.sub_text()))
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(10.0)
                .with_child(
                    Expanded::new(
                        1.0,
                        mui::text(ui, icon_status, 12.5, theme.main_text()),
                    )
                    .finish(),
                )
                .with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("project_icon_browse:{key}")),
                    Some(AppIcon::FolderOpen),
                    "Browse…",
                    Variant::Secondary,
                    Size::Md,
                    true,
                    page(ProjectPageAction::BrowseIcon),
                ))
                .finish(),
        )
        .with_child(field(
            view,
            theme,
            &key,
            "icon_path",
            "Image path",
            "PNG, JPG or SVG inside this project, e.g. assets/icon.png. Leave empty for automatic, or Browse for a file.",
        ));
    let candidates = crate::workspace::project_icons::candidates_in(&project.root);
    if !candidates.is_empty() {
        icon_col = icon_col.with_child(mui::text(
            ui,
            "Found in this project",
            11.5,
            theme.disabled_text(),
        ));
        let mut picks = Wrap::row().with_spacing(6.0).with_run_spacing(6.0);
        for candidate in &candidates {
            let rel = candidate
                .strip_prefix(&project.root)
                .map(|rel| rel.to_string_lossy().into_owned())
                .unwrap_or_else(|_| candidate.to_string_lossy().into_owned());
            let selected = stored_icon.as_deref() == Some(rel.as_str());
            let hover = view.hover(&format!("project_icon_pick:{key}:{rel}"));
            let theme_owned = *theme;
            let rel_owned = rel.clone();
            let rel_for_click = rel.clone();
            let path_owned = candidate.clone();
            let view_id = view.view_id;
            picks = picks.with_child(
                Hoverable::new(hover, move |state| {
                    let theme = theme_owned;
                    let fg = if state.is_hovered() {
                        theme.main_text()
                    } else {
                        theme.sub_text()
                    };
                    Container::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(7.0)
                            .with_child(
                                ConstrainedBox::new(
                                    warpui::elements::Image::new(
                                        warpui_core::assets::asset_cache::AssetSource::LocalFile {
                                            path: path_owned.to_string_lossy().into_owned(),
                                        },
                                        warpui_core::image_cache::CacheOption::BySize,
                                    )
                                    .contain()
                                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                                    .finish(),
                                )
                                .with_width(18.0)
                                .with_height(18.0)
                                .finish(),
                            )
                            .with_child(mui::text(ui, rel_owned.clone(), 12.0, fg))
                            .with_child(if selected {
                                render_icon(AppIcon::Check, theme.main_text(), 12.0)
                            } else {
                                warpui::elements::Empty::new().finish()
                            })
                            .finish(),
                    )
                    .with_background_color(if selected || state.is_hovered() {
                        theme.surface_2()
                    } else {
                        ColorU::transparent_black()
                    })
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                    .with_padding_left(8.0)
                    .with_padding_right(8.0)
                    .with_padding_top(5.0)
                    .with_padding_bottom(5.0)
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(
                        view_id,
                        page(ProjectPageAction::SetIconPath(Some(rel_for_click.clone()))),
                    );
                })
                .finish(),
            );
        }
        icon_col = icon_col.with_child(picks.finish());
    }
    if stored_icon.is_some() {
        icon_col = icon_col.with_child(
            Flex::row()
                .with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("project_icon_auto:{key}")),
                    Some(AppIcon::RefreshCw),
                    "Use automatic",
                    Variant::Secondary,
                    Size::Xs,
                    true,
                    page(ProjectPageAction::SetIconPath(None)),
                ))
                .finish(),
        );
    }
    let icon_block = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(16.0)
        .with_child(header_picture(
            ui,
            theme,
            &project.root,
            &project.name,
            stored_color(&project.root),
            56.0,
        ))
        .with_child(Expanded::new(1.0, icon_col.finish()).finish())
        .finish();

    let identity = card_body(
        theme,
        vec![
            icon_block,
            field(
                view,
                theme,
                &key,
                "display_name",
                "Name",
                "What the sidebar calls this project. Empty uses the folder name.",
            ),
            color_field,
        ],
    );

    // The repository this folder came from, read from git.
    let repo: Box<dyn Element> = match project.origin.as_deref() {
        Some(remote) => {
            let github = project_config::github_repo(remote);
            let shown = github
                .as_ref()
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| remote.to_string());
            let mut right = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0);
            if let Some((_, url)) = github {
                right = right.with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("project_github:{key}")),
                    Some(AppIcon::GitHub),
                    "Open on GitHub",
                    Variant::Secondary,
                    Size::Xs,
                    true,
                    project_action(ProjectSettingsAction::OpenUrl(url)),
                ));
            }
            setting_row(
                theme,
                ui,
                "Repository",
                Some("Read from git. Change the remote in git to move this project."),
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(12.0)
                    .with_child(
                        ConstrainedBox::new(mui::line(ui, shown, 12.5, theme.main_text()))
                            .with_max_width(220.0)
                            .finish(),
                    )
                    .with_child(right.finish())
                    .finish(),
            )
        }
        None => setting_row(
            theme,
            ui,
            "Repository",
            Some(if project.remote {
                "This project lives on another machine; its git remote is read there."
            } else {
                "No remote called origin. Add one in git to link this project to a hosted repository."
            }),
            mui::pill(
                theme,
                ui,
                if project.remote {
                    "On a machine"
                } else {
                    "Not linked"
                },
                Tone::Neutral,
            ),
        ),
    };
    let integrations = integrations_row(view, theme);
    let visibility = setting_row(
        theme,
        ui,
        "Show in sidebar",
        Some("Hidden projects stay in Dragent, under Hidden projects in the sidebar."),
        mui::switch(
            theme,
            view.view_id,
            view.hover(&format!("project_visible:{key}")),
            !project.hidden,
            project_action(ProjectSettingsAction::ToggleVisibility(
                project.root.clone(),
            )),
        ),
    );
    stack(vec![
        section_intro(
            view,
            theme,
            "General",
            "Icon, name, colour and where this project comes from.",
        ),
        identity,
        card_rows(theme, vec![repo, integrations, visibility]),
    ])
}

/// The colour a project has now, to mark its swatch.
struct RepoColor(Option<ColorU>);

impl RepoColor {
    fn of(root: &std::path::Path) -> Self {
        Self(stored_color(root))
    }
    fn matches(&self, other: Option<ColorU>) -> bool {
        self.0 == other
    }
}

/// Connected code hosts and issue trackers, with a way to manage them.
fn integrations_row(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::integrations::{Category, Provider, Status};
    let ui = view.ui_font;
    let connected: Vec<&'static str> = Provider::ALL
        .into_iter()
        .filter(|provider| matches!(provider.category(), Category::Code | Category::Issues))
        .filter(|provider| {
            matches!(
                view.integrations.statuses.get(provider),
                Some(Status::Connected { .. })
            )
        })
        .map(Provider::label)
        .collect();
    let mut right = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0);
    if connected.is_empty() {
        right = right.with_child(mui::pill(theme, ui, "None connected", Tone::Neutral));
    }
    for label in connected.iter().take(3) {
        right = right.with_child(mui::pill(theme, ui, label, Tone::Success));
    }
    right = right.with_child(mui::button(
        theme,
        ui,
        view.view_id,
        view.hover("project_manage_integrations"),
        None,
        "Manage",
        Variant::Secondary,
        Size::Xs,
        true,
        SettingsAction::SelectSection(super::SettingsSection::Integrations),
    ));
    setting_row(
        theme,
        ui,
        "Code host and issue tracker",
        Some("Connected for the whole organisation. Agents and tasks use them with this project."),
        right.finish(),
    )
}

// ── Workspaces ──────────────────────────────────────────────────────────────

fn workspaces(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let key = project.root.display().to_string();
    let stored = super::RepoSettingsStore::get(&project.root).unwrap_or_default();
    let fields = card_body(
        theme,
        vec![
            field(
                view,
                theme,
                &key,
                "base_ref",
                "Start from",
                "The branch new workspaces start from. Empty uses the branch you pick, or the current one.",
            ),
            field(
                view,
                theme,
                &key,
                "base_path",
                "Worktree folder",
                "Where this project's worktrees are created. Empty uses Settings → General.",
            ),
            field(
                view,
                theme,
                &key,
                "identity",
                "Commit as",
                "Set in each new worktree. Empty uses your usual git identity.",
            ),
        ],
    );

    let mut shared = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(12.0)
        .with_child(mui::medium(ui, "Shared paths", 12.5, theme.sub_text()));
    if stored.symlink_paths.is_empty() {
        shared = shared.with_child(hint(
            view,
            theme,
            "No shared paths yet. Paths listed here are linked into each new worktree instead of being copied, like node_modules.",
        ));
    } else {
        let mut chips = Wrap::row().with_spacing(8.0).with_run_spacing(8.0);
        for (index, path) in stored.symlink_paths.iter().enumerate() {
            chips = chips.with_child(chip(
                theme,
                ui,
                view.hover(&format!("shared_chip:{key}:{index}")),
                view.view_id,
                path.clone(),
                page(ProjectPageAction::RemoveShared(index)),
            ));
        }
        shared = shared.with_child(chips.finish());
    }
    shared = shared.with_child(add_row(
        view,
        theme,
        &["pdraft_shared"],
        &format!("shared_add:{key}"),
        "Add path",
        ProjectPageAction::AddShared,
    ));
    if let Some(problem) = draft_problem(view, theme) {
        shared = shared.with_child(problem);
    }
    stack(vec![
        section_intro(
            view,
            theme,
            "Workspaces",
            "How new workspaces for this project are created.",
        ),
        fields,
        card_body(theme, vec![shared.finish()]),
    ])
}

// ── Repositories & folders ──────────────────────────────────────────────────

fn repositories(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let key = project.root.display().to_string();
    let intro = section_intro(
        view,
        theme,
        "Repositories & folders",
        "The repositories and folders that belong to this project, anchored at the folder it was added from.",
    );
    if project.remote {
        return stack(vec![
            intro,
            mui::notice(
                theme,
                ui,
                Tone::Info,
                "Members belong to the machine that owns this project",
                Some(format!(
                    "Open it on {} to edit its members.",
                    project.machine
                )),
                None,
            ),
        ]);
    }
    use crate::settings::project_members::MemberKind;
    let stored = super::RepoSettingsStore::get(&project.root).unwrap_or_default();
    let members = stored.effective_members(&project.root);
    let explicit = crate::settings::project_members::is_explicit(
        stored.anchor_root.as_deref(),
        &stored.members,
    );

    let anchor_row = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(mui::medium(ui, "Anchor folder", crate::theme::type_scale::body(), theme.sub_text()))
        .with_child(mui::text(ui, short_path(&key), crate::theme::type_scale::body(), theme.main_text()))
        .with_child(hint(
            view,
            theme,
            if explicit {
                "Members are saved for this project."
            } else {
                "Single-repository project: this folder itself is the only member until you add more."
            },
        ))
        .finish();

    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(mui::medium(
            ui,
            "Members",
            crate::theme::type_scale::body(),
            theme.sub_text(),
        ));
    if members.is_empty() {
        list = list.with_child(hint(
            view,
            theme,
            "No members yet. Add a repository or folder, or re-scan the anchor folder.",
        ));
    }
    for (index, member) in members.iter().enumerate() {
        let is_git = member.kind == MemberKind::GitRepo;
        let mut labels = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.0)
            .with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(mui::medium(
                        ui,
                        member.name(),
                        crate::theme::type_scale::body(),
                        theme.main_text(),
                    ))
                    .with_child(mui::pill(
                        theme,
                        ui,
                        member.kind.label(),
                        if is_git { Tone::Info } else { Tone::Neutral },
                    ))
                    .finish(),
            )
            .with_child(mui::line(
                ui,
                short_path(&member.source_path),
                crate::theme::type_scale::small(),
                theme.disabled_text(),
            ));
        if is_git {
            labels = labels.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(8.0)
                    .with_child(
                        Expanded::new(1.0, member_field(view, theme, &key, index, true)).finish(),
                    )
                    .with_child(
                        Expanded::new(1.0, member_field(view, theme, &key, index, false)).finish(),
                    )
                    .finish(),
            );
        }
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(10.0)
            .with_child(render_icon(
                if is_git {
                    AppIcon::GitBranch
                } else {
                    AppIcon::Folder
                },
                theme.sub_text(),
                13.0,
            ))
            .with_child(Expanded::new(1.0, labels.finish()).finish())
            .with_child(crate::settings::widgets::trailing_control(
                mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("member_remove:{key}:{index}")),
                    Some(AppIcon::XClose),
                    "Remove",
                    Variant::Ghost,
                    Size::Xs,
                    true,
                    page(ProjectPageAction::RemoveMember(index)),
                ),
                10.0,
            ))
            .finish();
        list = list.with_child(
            Container::new(row)
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
                .with_padding_left(12.0)
                .with_padding_right(6.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .finish(),
        );
    }

    let mut actions = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(mui::medium(ui, "Add a member", crate::theme::type_scale::body(), theme.sub_text()))
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Expanded::new(1.0, input(view, theme, "pdraft_member")).finish())
                .with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("member_browse:{key}")),
                    Some(AppIcon::FolderOpen),
                    "Browse…",
                    Variant::Secondary,
                    Size::Md,
                    true,
                    page(ProjectPageAction::BrowseMember),
                ))
                .with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("member_add:{key}")),
                    Some(AppIcon::Plus),
                    "Add",
                    Variant::Primary,
                    Size::Md,
                    true,
                    page(ProjectPageAction::AddMemberTyped),
                ))
                .finish(),
        )
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("member_rescan:{key}")),
                    Some(AppIcon::RefreshCw),
                    "Re-scan anchor",
                    Variant::Secondary,
                    Size::Md,
                    true,
                    page(ProjectPageAction::RescanMembers),
                ))
                .with_child(mui::text(
                    ui,
                    "Finds repositories directly under the anchor folder and adds any that are new.",
                    crate::theme::type_scale::small(),
                    theme.disabled_text(),
                ))
                .finish(),
        );
    if let Some(problem) = view.project_page.field_errors.get("member") {
        actions = actions.with_child(mui::text(
            ui,
            problem.clone(),
            crate::theme::type_scale::small(),
            theme.ui_red(),
        ));
    }
    if let Some(note) = &view.project_page.member_note {
        actions = actions.with_child(mui::text(
            ui,
            note.clone(),
            crate::theme::type_scale::small(),
            theme.sub_text(),
        ));
    }

    stack(vec![
        intro,
        card_body(theme, vec![anchor_row, list.finish()]),
        card_body(theme, vec![actions.finish()]),
    ])
}

/// Remote / base-branch editor for one member, with its label.
fn member_field(
    view: &SettingsView,
    theme: &Theme,
    root_key: &str,
    index: usize,
    is_remote: bool,
) -> Box<dyn Element> {
    let label = if is_remote { "Remote" } else { "Base branch" };
    let editor_key = if is_remote {
        format!("member_remote:{root_key}:{index}")
    } else {
        format!("member_base:{root_key}:{index}")
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(mui::medium(
            view.ui_font,
            label,
            crate::theme::type_scale::small(),
            theme.sub_text(),
        ))
        .with_child(input(view, theme, &editor_key))
        .finish()
}

// ── Commands ────────────────────────────────────────────────────────────────

/// A multiline editor in its frame.
fn command_editor(
    view: &SettingsView,
    theme: &Theme,
    key: &str,
    field_name: &str,
    label: &str,
    hint_text: &str,
) -> Box<dyn Element> {
    let editor: Box<dyn Element> = match view.repo_editors.get(&format!("pcmd_{field_name}:{key}"))
    {
        Some(editor) => Container::new(ChildView::new(editor).finish())
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
            .with_padding_left(11.0)
            .with_padding_right(11.0)
            .with_padding_top(9.0)
            .with_padding_bottom(9.0)
            .finish(),
        None => mui::text(view.ui_font, "…", 12.5, theme.sub_text()),
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(7.0)
        .with_child(mui::medium(view.ui_font, label, 12.5, theme.sub_text()))
        .with_child(editor)
        .with_child(hint(view, theme, hint_text))
        .finish()
}

/// Save, revert and what the last save found.
fn save_bar(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let state = &view.project_page;
    let key = project.root.display().to_string();
    let dirty = state.dirty();
    let status: Box<dyn Element> = if dirty {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::Info, theme.ui_yellow(), 13.0))
            .with_child(mui::text(ui, "Unsaved changes", 12.5, theme.sub_text()))
            .finish()
    } else if state.file_saved {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::Check, theme.ui_green(), 13.0))
            .with_child(mui::text(
                ui,
                "Saved to .dragent/workspace.json",
                12.5,
                theme.sub_text(),
            ))
            .finish()
    } else {
        mui::text(
            ui,
            "Stored in .dragent/workspace.json, shared with your team.",
            12.5,
            theme.disabled_text(),
        )
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(12.0);
    if !state.errors.is_empty() {
        column = column.with_child(mui::notice(
            theme,
            ui,
            Tone::Error,
            "These need fixing before saving",
            Some(state.errors.join("\n")),
            None,
        ));
    }
    column
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Expanded::new(1.0, status).finish())
                .with_child(crate::settings::widgets::trailing_control(
                    mui::button(
                        theme,
                        ui,
                        view.view_id,
                        view.hover(&format!("project_revert:{key}")),
                        Some(AppIcon::RotateCcw),
                        "Revert",
                        Variant::Ghost,
                        Size::Md,
                        dirty,
                        page(ProjectPageAction::Revert),
                    ),
                    8.0,
                ))
                .with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("project_save:{key}")),
                    Some(AppIcon::Save),
                    "Save",
                    Variant::Primary,
                    Size::Md,
                    dirty,
                    page(ProjectPageAction::Save),
                ))
                .finish(),
        )
        .finish()
}

/// What stands in place of the editors until the file exists, or when it
/// can't be edited.
fn missing_file(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Option<Box<dyn Element>> {
    let ui = view.ui_font;
    match view.project_page.loaded.as_ref()? {
        Loaded::Found(_) => None,
        Loaded::Missing => Some(mui::empty_state(
            theme,
            ui,
            AppIcon::FilePlus,
            "No .dragent/workspace.json yet",
            "Add one to describe setup, dev and cleanup commands, files to copy and the variables every workspace in this project needs.",
            Some(mui::button(
                theme,
                ui,
                view.view_id,
                view.hover(&format!("project_create_file:{}", project.root.display())),
                Some(AppIcon::FilePlus),
                "Create file",
                Variant::Primary,
                Size::Md,
                !project.remote,
                page(ProjectPageAction::CreateFile),
            )),
        )),
        Loaded::Broken(error) => Some(mui::notice(
            theme,
            ui,
            Tone::Error,
            "This file can't be edited here",
            Some(format!("{error}\nFix it in your editor; nothing here overwrites it.")),
            None,
        )),
    }
}

fn commands(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let key = project.root.display().to_string();
    let intro = section_intro(
        view,
        theme,
        "Commands",
        "What runs around a workspace's life: when it is created, while it runs, and when it closes.",
    );
    if project.remote {
        return stack(vec![
            intro,
            mui::notice(
                theme,
                view.ui_font,
                Tone::Info,
                "Commands run on the machine that owns this project",
                Some(format!(
                    "Open it on {} to edit its commands.",
                    project.machine
                )),
                None,
            ),
        ]);
    }
    let mut parts = vec![intro];
    if let Some(stand_in) = missing_file(view, theme, project) {
        parts.push(stand_in);
    } else {
        let ui = view.ui_font;
        let mut editors = vec![
            mui::medium(ui, "Workspace lifecycle", 13.0, theme.main_text()),
            hint(
                view,
                theme,
                "Runs in the workspace folder, top to bottom. One command per line; leave a step empty to skip it.",
            ),
            command_editor(
                view,
                theme,
                &key,
                "setup",
                "1 · When the workspace is created",
                "Installs dependencies, copies .env files, and so on.",
            ),
            command_editor(
                view,
                theme,
                &key,
                "dev",
                "2 · While it runs",
                "The last line keeps running. This is what Start dev uses.",
            ),
            command_editor(
                view,
                theme,
                &key,
                "cleanup",
                "3 · When it closes",
                "Stops servers and removes what the workspace started.",
            ),
        ];
        if let Some(ready) = view.project_page.saved.ready.as_ref() {
            editors.push(hint(
                view,
                theme,
                &format!("Start dev waits for {ready} before it reports the server as running."),
            ));
        }
        if project_config::has_local_override(&project.root) {
            editors.push(hint(view, theme, ".dragent/workspace.local.json also exists and wins over these where it sets the same key."));
        }
        editors.push(save_bar(view, theme, project));
        parts.push(card_body(theme, editors));
        parts.push(actions_section(view, theme, project));
    }
    // Saved on this computer: the fallback Start dev runs when the repository
    // has no dev profile.
    let ui = view.ui_font;
    parts.push(card_body(
        theme,
        vec![
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(mui::medium(
                    ui,
                    "Fallback dev command",
                    13.0,
                    theme.main_text(),
                ))
                .with_child(mui::pill(theme, ui, "This computer only", Tone::Neutral))
                .finish(),
            field(
                view,
                theme,
                &key,
                "dev_command",
                "Command",
                "Start dev runs this when the repository has no Dev command above and no dev profile of its own.",
            ),
        ],
    ));
    stack(parts)
}

// ── Actions ─────────────────────────────────────────────────────────────────

/// The glyph for an action icon name (same mapping as the sidebar).
fn action_icon(icon: &str) -> AppIcon {
    match icon {
        "test" => AppIcon::CircleCheck,
        "lint" => AppIcon::Check,
        "configure" => AppIcon::Sliders,
        "build" => AppIcon::Code,
        "debug" => AppIcon::Terminal,
        _ => AppIcon::Play,
    }
}

/// One toggle row of the action form.
fn action_toggle(
    view: &SettingsView,
    theme: &Theme,
    key: &str,
    flag: &'static str,
    label: &str,
    hint_text: &str,
    on: bool,
) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(mui::switch(
            theme,
            view.view_id,
            view.hover(&format!("action_{flag}:{key}")),
            on,
            page(ProjectPageAction::ToggleActionFlag(flag)),
        ))
        .with_child(
            Flex::column()
                .with_spacing(2.0)
                .with_child(mui::text(view.ui_font, label, 12.5, theme.main_text()))
                .with_child(mui::text(
                    view.ui_font,
                    hint_text,
                    11.5,
                    theme.disabled_text(),
                ))
                .finish(),
        )
        .finish()
}

/// The editor form for one action (new or being edited). Text fields
/// are the page's draft editors; toggles/icon are the draft's. There
/// is no shortcut-capture field: bind the action's
/// `script.<id>.run` command in Settings → Keyboard.
fn action_form(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let key = project.root.display().to_string();
    let draft = view.project_page.action_draft.as_ref().expect("form open");
    let editing = draft.editing_id.is_some();
    let mut parts: Vec<Box<dyn Element>> = vec![
        mui::medium(ui, if editing { "Edit action" } else { "New action" }, 13.5, theme.main_text()),
        action_field(view, theme, "pdraft_act_name", "Name"),
        Flex::column()
            .with_spacing(7.0)
            .with_child(mui::medium(ui, "Icon", 12.5, theme.sub_text()))
            .with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_children(
                        dragent_workspace_setup::ACTION_ICONS
                            .iter()
                            .map(|icon| {
                                mui::button(
                                    theme,
                                    ui,
                                    view.view_id,
                                    view.hover(&format!("action_icon_{icon}:{key}")),
                                    Some(action_icon(icon)),
                                    icon,
                                    if draft.icon == *icon { Variant::Primary } else { Variant::Ghost },
                                    Size::Xs,
                                    true,
                                    page(ProjectPageAction::SetActionIcon(icon.to_string())),
                                )
                            })
                            .collect::<Vec<_>>(),
                    )
                    .finish(),
            )
            .finish(),
        command_editor(view, theme, &key, "action", "Command", "Runs in a terminal at the workspace root. Several lines run in order."),
        action_field(view, theme, "pdraft_act_description", "Description (optional)"),
        action_field(view, theme, "pdraft_act_preview", "Preview page (optional)"),
        action_toggle(view, theme, &key, "run_on_create", "Run automatically on worktree creation", "Saving this unclaims any other action set to run on creation.", draft.run_on_create),
        action_toggle(view, theme, &key, "wait_for_create", "Wait for it to finish before the agent starts", if draft.run_on_create { "The first agent starts only after this action completes." } else { "Turn on “Run automatically on worktree creation” first." }, draft.wait_for_create),
        action_toggle(view, theme, &key, "run_on_settle", "Run when the agent finishes", "Saving this unclaims any other action set to run on finish.", draft.run_on_settle),
        action_toggle(view, theme, &key, "stop_on_settle", "Stop this action when the agent finishes", "Its terminal closes when an agent turn settles in the workspace." , draft.stop_on_settle),
        action_toggle(view, theme, &key, "auto_open_preview", "Open preview automatically when this action runs", "Needs a preview page above.", draft.auto_open_preview),
        hint(view, theme, "Saved in .dragent/workspace.local.json (this computer only). Bind a shortcut for it under Settings → Keyboard → Project actions."),
    ];
    if let Some(error) = &draft.error {
        parts.push(mui::notice(
            theme,
            ui,
            Tone::Error,
            "This action needs fixing",
            Some(error.clone()),
            None,
        ));
    }
    let mut buttons = Flex::row().with_spacing(8.0);
    if editing {
        buttons = buttons.with_child(super::widgets::danger_button(
            theme,
            ui,
            view.view_id,
            view.hover(&format!("action_delete:{key}")),
            if draft.confirm_delete {
                "Click again to delete"
            } else {
                "Delete action"
            },
            page(ProjectPageAction::DeleteEditedAction),
        ));
    }
    buttons = buttons
        .with_child(Expanded::new(1.0, warpui::elements::Empty::new().finish()).finish())
        .with_child(mui::button(
            theme,
            ui,
            view.view_id,
            view.hover(&format!("action_cancel:{key}")),
            None,
            "Cancel",
            Variant::Ghost,
            Size::Md,
            true,
            page(ProjectPageAction::CancelAction),
        ))
        .with_child(mui::button(
            theme,
            ui,
            view.view_id,
            view.hover(&format!("action_save:{key}")),
            Some(AppIcon::Save),
            "Save action",
            Variant::Primary,
            Size::Md,
            true,
            page(ProjectPageAction::SaveAction),
        ));
    parts.push(buttons.finish());
    card_body(theme, parts)
}

/// The labelled text input for one action-form field, using the
/// page's draft editors.
fn action_field(
    view: &SettingsView,
    theme: &Theme,
    editor_key: &str,
    label: &str,
) -> Box<dyn Element> {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(7.0)
        .with_child(mui::medium(view.ui_font, label, 12.5, theme.sub_text()))
        .with_child(input(view, theme, editor_key))
        .finish()
}

/// The Actions section of the Commands page: the merged actions with
/// Edit, an Add button, and the editor form when open. Actions save
/// to the local override; shared ones come from workspace.json.
fn actions_section(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let key = project.root.display().to_string();
    let state = &view.project_page;
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(mui::medium(ui, "Actions", 13.0, theme.main_text()))
                .with_child(mui::pill(
                    theme,
                    ui,
                    &state.project_actions.len().to_string(),
                    Tone::Neutral,
                ))
                .with_child(
                    Expanded::new(1.0, warpui::elements::Empty::new().finish()).finish(),
                )
                .with_child(mui::button(
                    theme,
                    ui,
                    view.view_id,
                    view.hover(&format!("action_add:{key}")),
                    Some(AppIcon::Plus),
                    "Add action",
                    Variant::Secondary,
                    Size::Xs,
                    state.project_actions.len() < dragent_workspace_setup::MAX_ACTIONS,
                    page(ProjectPageAction::OpenNewAction),
                ))
                .finish(),
        );
    if state.project_actions.is_empty() {
        column = column.with_child(hint(
            view,
            theme,
            "No actions yet. Actions are named commands anyone can run from the sidebar's Scripts section, on creation, or when an agent finishes.",
        ));
    }
    for (index, action) in state.project_actions.iter().enumerate() {
        let mut line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(render_icon(
                action_icon(&action.icon),
                theme.sub_text(),
                14.0,
            ))
            .with_child(
                Expanded::new(
                    1.0,
                    mui::line(ui, action.name.clone(), 12.5, theme.main_text()),
                )
                .finish(),
            );
        if action.run_on_create {
            line = line.with_child(mui::pill(theme, ui, "on creation", Tone::Info));
        }
        if action.run_on_settle {
            line = line.with_child(mui::pill(theme, ui, "on finish", Tone::Info));
        }
        if action.stop_on_settle {
            line = line.with_child(mui::pill(theme, ui, "stops on finish", Tone::Neutral));
        }
        if action.preview_url.is_some() {
            line = line.with_child(mui::pill(theme, ui, "preview", Tone::Neutral));
        }
        line = line.with_child(mui::button(
            theme,
            ui,
            view.view_id,
            view.hover(&format!("action_edit:{key}:{index}")),
            Some(AppIcon::Edit),
            "Edit",
            Variant::Ghost,
            Size::Xs,
            true,
            page(ProjectPageAction::OpenEditAction(index)),
        ));
        column = column.with_child(
            Container::new(line.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
                .with_padding_left(12.0)
                .with_padding_right(6.0)
                .with_padding_top(5.0)
                .with_padding_bottom(5.0)
                .finish(),
        );
    }
    column = column.with_child(hint(
        view,
        theme,
        "Saved in .dragent/workspace.local.json; actions in workspace.json are shared.",
    ));
    let mut parts = vec![card_body(theme, vec![column.finish()])];
    if state.action_draft.is_some() {
        parts.push(action_form(view, theme, project));
    }
    stack(parts)
}

// ── Files & environment ─────────────────────────────────────────────────────

fn files(view: &SettingsView, theme: &Theme, project: &ProjectSettingsEntry) -> Box<dyn Element> {
    let ui = view.ui_font;
    let key = project.root.display().to_string();
    let intro = section_intro(
        view,
        theme,
        "Files & environment",
        "Files copied into new workspaces, and the variables they need.",
    );
    if project.remote {
        return stack(vec![
            intro,
            mui::notice(
                theme,
                ui,
                Tone::Info,
                "These belong to the machine that owns this project",
                Some(format!("Open it on {} to edit them.", project.machine)),
                None,
            ),
        ]);
    }
    if let Some(stand_in) = missing_file(view, theme, project) {
        return stack(vec![intro, stand_in]);
    }
    let state = &view.project_page;

    let mut copy = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(mui::medium(ui, "Files to copy", 12.5, theme.sub_text()));
    if state.draft.copy.is_empty() {
        copy = copy.with_child(hint(
            view,
            theme,
            "No files are copied yet. A typical one copies .env.example to .env. An existing file is never overwritten.",
        ));
    }
    for (index, row) in state.draft.copy.iter().enumerate() {
        let mut line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(render_icon(AppIcon::File, theme.sub_text(), 13.0))
            .with_child(
                Expanded::new(
                    1.0,
                    mui::line(
                        ui,
                        format!("{}  →  {}", row.from, row.to),
                        12.5,
                        theme.main_text(),
                    ),
                )
                .finish(),
            );
        if row.example {
            line = line.with_child(mui::pill(theme, ui, "from example", Tone::Neutral));
        }
        line = line.with_child(mui::button(
            theme,
            ui,
            view.view_id,
            view.hover(&format!("copy_remove:{key}:{index}")),
            Some(AppIcon::XClose),
            "",
            Variant::Ghost,
            Size::Xs,
            true,
            page(ProjectPageAction::RemoveCopy(index)),
        ));
        copy = copy.with_child(
            Container::new(line.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
                .with_padding_left(12.0)
                .with_padding_right(6.0)
                .with_padding_top(5.0)
                .with_padding_bottom(5.0)
                .finish(),
        );
    }
    copy = copy.with_child(add_row(
        view,
        theme,
        &["pdraft_copy_from", "pdraft_copy_to"],
        &format!("copy_add:{key}"),
        "Add file",
        ProjectPageAction::AddCopy,
    ));
    copy = copy.with_child(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(mui::switch(
                theme,
                view.view_id,
                view.hover(&format!("copy_example:{key}")),
                state.copy_example,
                page(ProjectPageAction::ToggleCopyExample),
            ))
            .with_child(mui::text(
                ui,
                "The first path is a committed example the second is created from",
                12.0,
                theme.sub_text(),
            ))
            .finish(),
    );
    if let Some(problem) = draft_problem(view, theme) {
        copy = copy.with_child(problem);
    }

    let mut env = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(mui::medium(
            ui,
            "Required environment",
            12.5,
            theme.sub_text(),
        ));
    if state.draft.env.is_empty() {
        env = env.with_child(hint(
            view,
            theme,
            "No variables required. Names only: values stay in your shell or .env files.",
        ));
    } else {
        let mut chips = Wrap::row().with_spacing(8.0).with_run_spacing(8.0);
        for (index, name) in state.draft.env.iter().enumerate() {
            chips = chips.with_child(chip(
                theme,
                ui,
                view.hover(&format!("env_chip:{key}:{index}")),
                view.view_id,
                name.clone(),
                page(ProjectPageAction::RemoveEnv(index)),
            ));
        }
        env = env.with_child(chips.finish());
    }
    env = env.with_child(add_row(
        view,
        theme,
        &["pdraft_env"],
        &format!("env_add:{key}"),
        "Add name",
        ProjectPageAction::AddEnv,
    ));

    let mut parts = vec![intro, card_body(theme, vec![copy.finish(), env.finish()])];
    if let Some(ready) = state.saved.ready.as_ref() {
        parts.push(card_rows(
            theme,
            vec![setting_row(
                theme,
                ui,
                "Ports",
                Some("Dragent doesn't assign ports. The dev commands decide; this is what Start dev waits for."),
                mui::pill(theme, ui, &ready.clone(), Tone::Info),
            )],
        ));
    }
    parts.push(save_bar(view, theme, project));
    stack(parts)
}

// ── Defaults ────────────────────────────────────────────────────────────────

fn defaults(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let stored = super::RepoSettingsStore::get(&project.root).unwrap_or_default();
    let current = stored.default_agent.as_deref().and_then(|key| {
        crate::workspace::PromptAgent::ALL
            .into_iter()
            .find(|agent| agent.command_key() == key)
    });
    let toggle = move |ectx: &mut warpui::EventContext| {
        ectx.dispatch_typed_action_for(
            id,
            SettingsAction::TogglePicker("project_agent".to_string()),
        )
    };
    let chip = match current {
        Some(agent) => crate::workspace::agent_chip(
            theme,
            ui,
            Some(agent),
            view.hover("project_agent_btn"),
            toggle,
        ),
        None => crate::workspace::labelled_agent_chip(
            theme,
            ui,
            render_icon(AppIcon::Agent, theme.sub_text(), 16.0),
            "My default agent".to_string(),
            None,
            None,
            view.hover("project_agent_btn"),
            toggle,
        ),
    };
    let mut control = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(warpui::elements::SavePosition::new(chip, PROJECT_AGENT_CHIP_TAG).finish());
    if current.is_some() {
        control = control.with_child(super::widgets::link_button(
            theme,
            ui,
            id,
            view.hover("project_agent_reset"),
            "Use my default",
            page(ProjectPageAction::DefaultAgent(None)),
        ));
    }
    stack(vec![
        section_intro(view, theme, "Defaults", "Used when you start new work in this project."),
        card_rows(
            theme,
            vec![setting_row(
                theme,
                ui,
                "Default agent",
                Some("New workspaces and agent tabs in this project start with this agent. Empty uses the default from Settings → Agent."),
                control.finish(),
            )],
        ),
    ])
}

/// The menu under the default-agent chip.
pub(super) fn render_project_agent_menu(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let id = view.view_id;
    #[cfg(not(target_family = "wasm"))]
    let installed: std::collections::HashSet<crate::workspace::PromptAgent> =
        crate::workspace::installed_agents().into_iter().collect();
    #[cfg(target_family = "wasm")]
    let installed: std::collections::HashSet<crate::workspace::PromptAgent> = Default::default();
    let selected = view
        .selected_repo_project
        .as_ref()
        .and_then(|root| super::RepoSettingsStore::get(root))
        .and_then(|settings| settings.default_agent)
        .and_then(|key| {
            crate::workspace::PromptAgent::ALL
                .into_iter()
                .find(|agent| agent.command_key() == key)
        });
    let menu = crate::workspace::render_agent_menu(crate::workspace::AgentMenuProps {
        view_id: id,
        agent: selected.unwrap_or(crate::workspace::PromptAgent::Dragent),
        accounts: &[],
        selected_account: &dragent_host::agent_accounts::Selection::Inherit,
        models: &[],
        selected_model: None,
        favorites: &[],
        effort_stops: &[],
        current_effort: None,
        mode_chat: false,
        theme,
        ui: view.ui_font,
        states: &view.hover_states,
        scroll: &view.agent_menu_scroll,
        strip_scroll: &view.agent_menu_strip_scroll,
        close_on_model: false,
        search_editor: &view.agent_menu_search_editor,
        search: &view.agent_menu_search,
        selected,
        installed: &installed,
        checking: false,
        installed_only: true,
        with_dragent: true,
        pick: std::rc::Rc::new(move |ectx, agent, _| {
            ectx.dispatch_typed_action_for(
                id,
                page(ProjectPageAction::DefaultAgent(Some(
                    agent.command_key().to_string(),
                ))),
            );
        }),
        clear_search: std::rc::Rc::new(move |ectx| {
            ectx.dispatch_typed_action_for(id, SettingsAction::ClearAgentMenuSearch);
        }),
    });
    warpui_core::elements::Dismiss::new(menu)
        .on_dismiss(move |ectx, _| {
            ectx.dispatch_typed_action_for(
                id,
                SettingsAction::TogglePicker("project_agent".to_string()),
            )
        })
        .prevent_interaction_with_other_elements()
        .finish()
}

// ── Danger zone ─────────────────────────────────────────────────────────────

fn danger(view: &SettingsView, theme: &Theme, project: &ProjectSettingsEntry) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let key = project.root.display().to_string();
    use super::widgets::danger_button;
    let mut rows = vec![
        setting_row(
            theme,
            ui,
            "Reset project settings",
            Some("Forget the settings on this page that live on your computer. The repository's own file is left alone."),
            danger_button(
                theme,
                ui,
                id,
                view.hover(&format!("repo_clear:{key}")),
                "Reset",
                SettingsAction::ClearRepoOverride(project.root.clone()),
            ),
        ),
    ];
    if !project.remote {
        rows.push(setting_row(
            theme,
            ui,
            "Archive all workspaces",
            Some("Closes this project's sessions and removes its linked worktrees. The project and its main checkout stay. You're asked to confirm first."),
            danger_button(
                theme,
                ui,
                id,
                view.hover(&format!("project_archive:{key}")),
                "Archive…",
                project_action(ProjectSettingsAction::Archive(project.root.clone())),
            ),
        ));
    }
    rows.push(setting_row(
        theme,
        ui,
        "Delete project",
        Some("Removes it and its worktrees from Dragent. The folder stays on disk. You're asked to confirm first."),
        danger_button(
            theme,
            ui,
            id,
            view.hover(&format!("project_remove:{key}")),
            "Delete…",
            project_action(ProjectSettingsAction::Remove(project.root.clone())),
        ),
    ));
    stack(vec![
        section_intro(
            view,
            theme,
            "Danger zone",
            "Careful: these can't be undone from here.",
        ),
        card_rows(theme, rows),
    ])
}
