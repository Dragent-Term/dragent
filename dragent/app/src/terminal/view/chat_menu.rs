//! The `@` / `/` menu over a chat's message box, drawn the same for every
//! kind of chat; each says what its rows do.

use std::rc::Rc;

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult, Element, Empty,
    EventHandler, Expanded, Flex, Image, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::EventContext;
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::image_cache::CacheOption;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
use warpui_core::text_layout::ClipConfig;

use super::chat_mentions::MENU_VISIBLE_ROWS;
use crate::console::mention_popup::{MentionEntry, MentionKind};
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;
use crate::workspace::project_links::{LinkKind, PromptLink};
use crate::workspace::project_prompt::link_mark;

/// What the person did in the menu.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ChatMenuAct {
    Hover { index: usize, x: f32, y: f32 },
    Pick(usize),
    Scroll { down: bool },
}

pub(crate) struct ChatMenu<'a> {
    pub theme: Theme,
    pub font: FamilyId,
    /// `@` or `/`.
    pub trigger: char,
    pub query: &'a str,
    pub rows: &'a [MentionEntry],
    pub selected: usize,
    /// The kind of linked work being searched.
    pub searching: Option<LinkKind>,
    /// The first row on show.
    pub offset: usize,
    pub tell: Rc<dyn Fn(&mut EventContext, ChatMenuAct)>,
}

pub(crate) fn render(menu: ChatMenu<'_>) -> Box<dyn Element> {
    let ChatMenu {
        theme,
        font,
        trigger,
        query,
        rows,
        selected,
        searching,
        offset,
        tell,
    } = menu;
    let dim = |text: String, size: f32| -> Box<dyn Element> {
        Text::new(text, font, crate::theme::text_size(size))
            .with_color(theme.sub_text())
            .finish()
    };
    let medium = Properties::default().weight(Weight::Medium);
    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(1.0);
    if let Some(kind) = searching {
        list = list.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(link_mark(
                        &theme, font, kind, 12.0,
                    ))
                    .with_child(dim(
                        crate::i18n::translate_fmt(
                            "terminal.cli.searching",
                            "Searching {kind}s · type to filter · Esc to close",
                            &[("kind", &kind.label())],
                        ),
                        11.0,
                    ))
                    .finish(),
            )
            .with_padding_left(8.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .finish(),
        );
    }
    if rows.is_empty() {
        let empty: &str = if searching.is_some() {
            if query.is_empty() {
                crate::i18n::translate_static("terminal.cli.loading", "Loading…")
            } else {
                crate::i18n::translate_static("chat.composer.nothing-found", "Nothing found")
            }
        } else if trigger == '/' {
            crate::i18n::translate_static(
                "terminal.cli.no-matching-commands-skills",
                "No matching commands or skills",
            )
        } else if trigger == '#' {
            crate::i18n::translate_static(
                "chat.composer.no-matching-pull-requests",
                "No matching pull requests",
            )
        } else {
            crate::i18n::translate_static("chat.composer.no-matching-files", "No matching files")
        };
        list = list.with_child(
            Container::new(dim(empty.to_string(), 12.5))
                .with_uniform_padding(8.0)
                .finish(),
        );
    }
    let group = |r: &MentionEntry| -> &'static str {
        match r.kind {
            MentionKind::Skill => {
                crate::i18n::translate_static("terminal.cli.group-skills", "Skills")
            }
            MentionKind::Command => {
                crate::i18n::translate_static("terminal.cli.group-commands", "Commands")
            }
            MentionKind::Action if r.payload == "attach" || ["folder", "prompt-link"].contains(&r.payload.as_str()) || r.payload.starts_with("snap-") => {
                crate::i18n::translate_static("terminal.cli.group-add", "Add")
            }
            MentionKind::Action | MentionKind::LinkKind => {
                crate::i18n::translate_static("terminal.cli.group-link-work", "Link work")
            }
            MentionKind::Link => {
                crate::i18n::translate_static("terminal.cli.group-results", "Results")
            }
            MentionKind::Chat => crate::i18n::translate_static("terminal.cli.group-chats", "Chats"),
            MentionKind::Said => match r.payload.as_str() {
                "skill" => crate::i18n::translate_static("terminal.cli.group-skills", "Skills"),
                "project" => {
                    crate::i18n::translate_static("terminal.cli.group-projects", "Projects")
                }
                _ => crate::i18n::translate_static("terminal.cli.group-models", "Models"),
            },
            MentionKind::File | MentionKind::Mcp => {
                crate::i18n::translate_static("terminal.cli.group-files", "Files")
            }
        }
    };
    let groups: std::collections::HashSet<&str> = rows.iter().map(group).collect();
    for (index, row) in rows.iter().enumerate().skip(offset).take(MENU_VISIBLE_ROWS) {
        if groups.len() > 1
            && searching.is_none()
            && (index == offset || group(&rows[index - 1]) != group(row))
        {
            list = list.with_child(
                Container::new(dim(group(row).to_string(), 11.0))
                    .with_padding_left(8.0)
                    .with_padding_top(if index == offset { 2.0 } else { 6.0 })
                    .with_padding_bottom(2.0)
                    .finish(),
            );
        }
        let icon: Option<Box<dyn Element>> = match row.kind {
            MentionKind::File if row.is_dir => Some(render_icon(
                AppIcon::Folder,
                theme.sub_text(),
                14.0,
            )),
            MentionKind::File => Some(
                ConstrainedBox::new(
                    Image::new(
                        AssetSource::Bundled {
                            path: dragent_editor::FileKind::from_path(&row.path).icon_asset(),
                        },
                        CacheOption::BySize,
                    )
                    .contain()
                    .finish(),
                )
                .with_width(14.0)
                .with_height(14.0)
                .finish(),
            ),
            MentionKind::Skill => Some(render_icon(
                AppIcon::Sparkle,
                theme.sub_text(),
                13.0,
            )),
            MentionKind::Mcp => Some(render_icon(
                AppIcon::Plug,
                theme.sub_text(),
                13.0,
            )),
            MentionKind::Chat => Some(render_icon(AppIcon::Agent, theme.sub_text(), 13.0)),
            MentionKind::Command => None,
            MentionKind::Said => Some(match row.payload.as_str() {
                "skill" => render_icon(AppIcon::Sparkle, theme.sub_text(), 13.0),
                "project" => render_icon(AppIcon::Folder, theme.sub_text(), 13.0),
                agent => crate::chat::tab::agent_icon(agent, &theme, 13.0),
            }),
            MentionKind::Action => Some(match row.payload.as_str() {
                "attach" => render_icon(
                    AppIcon::Asset("icons/paperclip.svg"),
                    theme.sub_text(),
                    13.0,
                ),
                "folder" => render_icon(AppIcon::Folder, theme.sub_text(), 13.0),
                "prompt-link" => render_icon(AppIcon::ExternalLink, theme.sub_text(), 13.0),
                "snap-window" => render_icon(
                    AppIcon::Asset("icons/app-window.svg"),
                    theme.sub_text(),
                    13.0,
                ),
                "snap-page" => render_icon(
                    AppIcon::Asset("icons/globe.svg"),
                    theme.sub_text(),
                    13.0,
                ),
                "connect" => render_icon(
                    AppIcon::Plug,
                    theme.sub_text(),
                    13.0,
                ),
                _ => render_icon(
                    AppIcon::TriangleAlert,
                    theme.ui_yellow(),
                    13.0,
                ),
            }),
            MentionKind::LinkKind | MentionKind::Link => Some(
                serde_json::from_str::<LinkKind>(&row.payload)
                    .ok()
                    .or_else(|| {
                        serde_json::from_str::<PromptLink>(
                            &row.payload,
                        )
                        .ok()
                        .map(|l| l.kind)
                    })
                    .map(|kind| {
                        link_mark(&theme, font, kind, 13.0)
                    })
                    .unwrap_or_else(|| {
                        render_icon(
                            AppIcon::TaskList,
                            theme.sub_text(),
                            13.0,
                        )
                    }),
            ),
        };
        let (name, hint, detail) = if row.kind == MentionKind::File {
            let trimmed = row.label.trim_end_matches('/');
            let name = trimmed.rsplit('/').next().unwrap_or(trimmed).to_string();
            let folder = trimmed
                .strip_suffix(name.as_str())
                .unwrap_or("")
                .trim_end_matches('/')
                .to_string();
            (
                if row.is_dir { format!("{name}/") } else { name },
                String::new(),
                folder,
            )
        } else if row.kind == MentionKind::LinkKind {
            (row.label.clone(), "›".to_string(), row.detail.clone())
        } else {
            (
                row.label.clone(),
                row.hint.clone(),
                row.detail.lines().next().unwrap_or_default().to_string(),
            )
        };
        let mut line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0);
        // Every row keeps the icon's room, so names line up.
        line = line.with_child(
            ConstrainedBox::new(
                icon.unwrap_or_else(|| Empty::new().finish()),
            )
            .with_width(14.0)
            .finish(),
        );
        line = line.with_child(
            Text::new(name, font, crate::theme::type_scale::body())
                .soft_wrap(false)
                .with_color(theme.main_text())
                .with_style(medium)
                .finish(),
        );
        if !hint.is_empty() {
            line = line.with_child(dim(hint, 11.5));
        }
        line = line.with_child(Box::new(Expanded::new(
            1.0,
            // One line: some agents' skills say a paragraph about themselves.
            Text::new(detail, font, crate::theme::text_size(12.0))
                .with_color(theme.sub_text())
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
        )));
        // Where a skill lives (Project, Personal, Plugin), or that a
        // command shows the agent's own screen in the terminal.
        if (row.kind == MentionKind::Skill && !row.tag.is_empty())
            || row.tag == "Terminal"
            || row.tag == "Recent"
        {
            // Tags are stored as English ids ("Terminal", "Recent");
            // the words are picked here, where the tag is drawn.
            let tag_text = match row.tag.as_str() {
                "Terminal" => crate::i18n::translate_static(
                    "terminal.mentions.tag-terminal",
                    "Terminal",
                )
                .to_string(),
                "Recent" => crate::i18n::translate_static(
                    "terminal.mentions.tag-recent",
                    "Recent",
                )
                .to_string(),
                other => other.to_string(),
            };
            line = line.with_child(dim(tag_text, 11.0));
        }
        let mut cell = Container::new(line.finish())
            .with_padding_left(8.0)
            .with_padding_right(8.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
        if index == selected {
            cell = cell.with_background_color(theme.accent_overlay());
        }
        list = list.with_child(
            EventHandler::new(cell.finish())
                .on_mouse_in(
                    {
                        let tell = tell.clone();
                        move |event_ctx, _app, pos| {
                            tell(
                                event_ctx,
                                ChatMenuAct::Hover {
                                    index,
                                    x: pos.x(),
                                    y: pos.y(),
                                },
                            );
                            DispatchEventResult::PropagateToParent
                        }
                    },
                    None,
                )
                .on_left_mouse_down({
                    let tell = tell.clone();
                    move |event_ctx, _app, _pos| {
                        tell(event_ctx, ChatMenuAct::Pick(index));
                        DispatchEventResult::StopPropagation
                    }
                })
                .finish(),
        );
    }
    // The menu keeps its clicks and wheel to itself.
    let menu = EventHandler::new(
        Container::new(list.finish())
            .with_background_color(theme.float_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(30),
                offset: vec2f(0.0, 3.0),
                blur_radius: 12.0,
                spread_radius: 0.0,
            })
            .with_uniform_padding(4.0)
            .finish(),
    )
    .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
    .on_scroll_wheel(move |event_ctx, _app, _pos, delta, _precise, _mods| {
        if delta.y().abs() > 0.5 {
            tell(
                event_ctx,
                ChatMenuAct::Scroll {
                    down: delta.y() < 0.0,
                },
            );
        }
        DispatchEventResult::StopPropagation
    })
    .finish();
    // As wide as the input, whatever the pane's width.
    ConstrainedBox::new(menu).with_min_width(100_000.0).finish()
}
