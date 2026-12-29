//! The `/` list above the box: Dragent's commands, then the agent's, then
//! its skills, drawn like the `@` list.

use std::rc::Rc;

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult, Element, Empty,
    EventHandler, Expanded, Flex, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::AppContext;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
use warpui_core::text_layout::ClipConfig;

use super::slash::{Group, SlashEntry};
use super::{ChatComposer, ComposerAction};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::chat_mentions::MENU_VISIBLE_ROWS;
use crate::theme::Theme;

fn icon(group: Group, theme: &Theme, size: f32) -> Box<dyn Element> {
    match group {
        Group::Dragent => render_icon(AppIcon::Terminal, theme.sub_text(), size),
        Group::Commands => render_icon(AppIcon::Code, theme.sub_text(), size),
        Group::Skills => render_icon(AppIcon::Sparkle, theme.sub_text(), size),
    }
}

impl ChatComposer {
    /// The `/` menu, full width above the box, while a command word is typed.
    pub(super) fn render_slash_menu(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let (_, rows, selected) = self.slash_open(app)?;
        let offset = selected
            .saturating_sub(MENU_VISIBLE_ROWS - 1)
            .min(rows.len().saturating_sub(MENU_VISIBLE_ROWS));
        let theme = self.theme;
        let font: FamilyId = self.ui_font();
        let dim = |text: String, size: f32| -> Box<dyn Element> {
            Text::new(text, font, crate::theme::text_size(size))
                .with_color(theme.sub_text())
                .finish()
        };
        let medium = Properties::default().weight(Weight::Medium);
        let groups: std::collections::HashSet<Group> = rows.iter().map(|row| row.group).collect();
        let view_id = self.view_id();
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, row) in rows.iter().enumerate().skip(offset).take(MENU_VISIBLE_ROWS) {
            if groups.len() > 1 && (index == offset || rows[index - 1].group != row.group) {
                list = list.with_child(
                    Container::new(dim(row.group.name(), 11.0))
                        .with_padding_left(8.0)
                        .with_padding_top(if index == offset { 2.0 } else { 6.0 })
                        .with_padding_bottom(2.0)
                        .finish(),
                );
            }
            list = list.with_child(self.slash_row(
                &theme,
                font,
                medium,
                index,
                row,
                index == selected,
                view_id,
            ));
        }
        let view_id = self.view_id();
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
                event_ctx.dispatch_typed_action_for(
                    view_id,
                    ComposerAction::SlashScroll {
                        down: delta.y() < 0.0,
                    },
                );
            }
            DispatchEventResult::StopPropagation
        })
        .finish();
        Some(
            warpui::elements::SavePosition::new(
                ConstrainedBox::new(menu).with_min_width(100_000.0).finish(),
                "chat-composer-slash-menu",
            )
            .finish(),
        )
    }

    fn slash_row(
        &self,
        theme: &Theme,
        font: FamilyId,
        medium: Properties,
        index: usize,
        row: &SlashEntry,
        chosen: bool,
        view_id: warpui::EntityId,
    ) -> Box<dyn Element> {
        let mut line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0);
        line = line.with_child(
            ConstrainedBox::new(icon(row.group, theme, 13.0))
                .with_width(14.0)
                .finish(),
        );
        line = line.with_child(
            Text::new(
                format!("/{}", row.name),
                font,
                crate::theme::type_scale::body(),
            )
            .with_color(theme.main_text())
            .with_style(medium)
            .finish(),
        );
        if let Some(hint) = &row.hint {
            line = line.with_child(
                Text::new(hint.clone(), font, crate::theme::text_size(11.5))
                    .with_color(theme.sub_text())
                    .soft_wrap(false)
                    .finish(),
            );
        }
        line = line.with_child(Box::new(Expanded::new(
            1.0,
            Text::new(row.about.clone(), font, crate::theme::text_size(12.0))
                .with_color(theme.sub_text())
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
        )) as Box<dyn Element>);
        let mut cell = Container::new(line.finish())
            .with_padding_left(8.0)
            .with_padding_right(8.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
        if chosen {
            cell = cell.with_background_color(theme.accent_overlay());
        }
        EventHandler::new(cell.finish())
            .on_mouse_in(
                {
                    let tell: Rc<dyn Fn(&mut warpui::EventContext, ComposerAction)> =
                        Rc::new(move |ctx, act| {
                            ctx.dispatch_typed_action_for(view_id, act);
                        });
                    let tell = tell.clone();
                    move |event_ctx, _app, _pos| {
                        tell(event_ctx, ComposerAction::SlashHover(index));
                        DispatchEventResult::PropagateToParent
                    }
                },
                None,
            )
            .on_left_mouse_down(move |event_ctx, _app, _pos| {
                event_ctx.dispatch_typed_action_for(view_id, ComposerAction::SlashPick(index));
                DispatchEventResult::StopPropagation
            })
            .finish()
    }
}
