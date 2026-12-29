//! Draws the box: the field, the row of controls under it and the files that
//! go with the message. It is made of the creation screen's pieces.

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ChildView, Clipped, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment,
    DispatchEventResult, DropTarget, Element, Empty, EventHandler, Expanded, Flex, Hoverable, Image,
    ParentElement, SavePosition, ScrollbarWidth, SizeConstraintCondition, SizeConstraintSwitch, Text, Wrap,
};
use warpui::elements::{OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::AppContext;
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::elements::EventDispatchMode;
use warpui_core::image_cache::CacheOption;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::draft::Attachment;
use super::input;
use super::menu::{self, Menu};
use super::paste::PasteCatcher;
use super::view::Stop;
use super::{ChatComposer, ComposerAction};
use crate::agent::file_drag::AgentInputDropTarget;
use crate::chat::media::{self, ImageSource, TileState};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::TerminalView;
use crate::theme::{type_scale, Theme};
use crate::workspace::project_prompt::{
    link_mark, prompt_card, prompt_context_label, prompt_context_row, prompt_field,
    prompt_icon_button, prompt_microphone, prompt_plus, prompt_stop_square, prompt_submit, Submit,
};

/// Below this width the pickers drop their words to fit.
const COMPACT_UNDER: f32 = 520.0;
/// Below this one they are icons alone, so send never leaves the box.
const ICONS_UNDER: f32 = 340.0;
const THUMB: f32 = 64.0;
/// What goes with the message scrolls past this height.
const FILES_HEIGHT: f32 = 220.0;

/// How much the controls under the field say.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    Roomy,
    Compact,
    Icons,
}

pub(super) fn click(element: Box<dyn Element>, action: ComposerAction) -> Box<dyn Element> {
    EventHandler::new(element)
        .on_left_mouse_down(move |ctx, _, _| {
            ctx.dispatch_typed_action(action.clone());
            DispatchEventResult::StopPropagation
        })
        .finish()
}

pub(super) fn words(content: impl Into<String>, font: FamilyId, size: f32, color: ColorU) -> Text {
    Text::new(content.into(), font, size)
        .with_color(color)
        .soft_wrap(false)
}

pub(super) fn medium() -> Properties {
    Properties::default().weight(Weight::Medium)
}

pub(super) fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    text.chars()
        .take(limit.saturating_sub(1))
        .chain(std::iter::once('…'))
        .collect()
}

/// An outline that shows where the keyboard is, without moving anything.
pub(super) fn ringed(
    element: Box<dyn Element>,
    on: bool,
    radius: f32,
    theme: &Theme,
) -> Box<dyn Element> {
    let color = if on {
        theme.accent
    } else {
        ColorU::transparent_black()
    };
    Container::new(element)
        .with_border(Border::all(1.5).with_border_color(color))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)))
        .finish()
}

pub(super) fn square(size: f32, color: ColorU, radius: f32) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

pub(in crate::chat) fn file_icon(path: &std::path::Path, folder: bool, theme: &Theme) -> Box<dyn Element> {
    if folder {
        return render_icon(AppIcon::Folder, theme.sub_text(), 14.0);
    }
    ConstrainedBox::new(
        Image::new(
            AssetSource::Bundled {
                path: dragent_editor::FileKind::from_path(path).icon_asset(),
            },
            CacheOption::BySize,
        )
        .contain()
        .finish(),
    )
    .with_width(14.0)
    .with_height(14.0)
    .finish()
}

impl ChatComposer {
    pub(super) fn ui_font(&self) -> FamilyId {
        crate::fonts::ui_role(self.fonts.ui)
    }

    pub(super) fn at(&self, stop: &Stop) -> bool {
        self.stop.as_ref() == Some(stop)
    }

    pub(super) fn render_box(&self, app: &AppContext) -> Box<dyn Element> {
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if let Some(tab) = self.render_tab(app) {
            column = column.with_child(tab);
        }
        column = column.with_child(self.render_pill(app));
        let mut body = column.finish();
        if !self.guest {
            if let Some(menu) = self.render_mention_menu(app) {
                body = TerminalView::above_full_width(body, menu);
            }
            if let Some(menu) = self.render_slash_menu(app) {
                body = TerminalView::above_full_width(body, menu);
            }
        }
        if self.menu.is_some_and(|open| open.menu == super::Menu::Snooze) {
            body = TerminalView::above_full_width(body, self.render_snooze_menu());
        }
        if self.menu.is_some_and(|open| open.menu == super::Menu::Aside) {
            body = TerminalView::above_full_width(body, self.render_aside_menu());
        }
        if let Some(notice) = &self.notice {
            body = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(self.render_notice(notice))
                .with_child(body)
                .finish();
        }
        let body = SavePosition::new(body, &self.position_id()).finish();

        let focus = self.focus_handle.clone();
        let fields = [
            self.editor.clone(),
            self.edit_editor.clone(),
            self.filter_editor.clone(),
        ];
        let stop = self.stop.is_some();
        let menu = self.menu.is_some();
        let compact = self.state.compact.is_some();
        // Files from the explorer and chats from the sidebar.
        let body = DropTarget::new(body, AgentInputDropTarget::Chat(self.view_id())).finish();
        EventHandler::new(body)
            .on_keydown(move |ctx, app, key| {
                // Asked of each view: the whole-subtree query borrows the
                // presenter, which is busy delivering this key.
                let in_field = fields.iter().any(|field| field.is_focused(app));
                if !in_field && !focus.is_focused(app) {
                    return DispatchEventResult::PropagateToParent;
                }
                if compact && super::compact::is_cards(key) {
                    return DispatchEventResult::PropagateToParent;
                }
                if !input::wants(key, in_field, stop, menu) {
                    return DispatchEventResult::PropagateToParent;
                }
                ctx.dispatch_typed_action(ComposerAction::Key(key.clone()));
                DispatchEventResult::StopPropagation
            })
            .on_files_dropped(|ctx, _, paths, _| {
                ctx.dispatch_typed_action(ComposerAction::AttachPaths(paths.to_vec()));
                DispatchEventResult::StopPropagation
            })
            .finish()
    }

    fn render_notice(&self, notice: &str) -> Box<dyn Element> {
        let theme = self.theme;
        Container::new(
            Text::new(notice.to_string(), self.ui_font(), type_scale::body())
                .with_color(theme.main_text())
                .finish(),
        )
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
        .with_padding_left(12.0)
        .with_padding_right(12.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .finish()
    }

    fn render_pill(&self, app: &AppContext) -> Box<dyn Element> {
        let theme = self.theme;
        let editor = self.editor.clone();
        let field = PasteCatcher::new(prompt_field(&theme, &self.editor), move |app| {
            editor.read(app, |editor, app| editor.is_focused(app))
        })
        .suggesting(self.suggested().is_some() && !self.has_draft(app))
        .finish();
        if let Some(compact) = &self.state.compact {
            return self.render_compact(app, compact);
        }
        let controls = SizeConstraintSwitch::new(
            self.render_controls(app, Fit::Roomy),
            [
                (
                    SizeConstraintCondition::WidthLessThan(ICONS_UNDER),
                    self.render_controls(app, Fit::Icons),
                ),
                (
                    SizeConstraintCondition::WidthLessThan(COMPACT_UNDER),
                    self.render_controls(app, Fit::Compact),
                ),
            ],
        )
        .finish();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0);
        if let Some(place) = self.render_place(app) {
            column = column.with_child(place);
        }
        let card = prompt_card(&theme, column.with_child(field).with_child(controls).finish());
        click(card, ComposerAction::FocusEditor)
    }

    /// Where a new chat will work.
    fn render_place(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let place = self.state.place.as_ref()?;
        if self.state.chat.is_some() {
            return None;
        }
        let theme = self.theme;
        let label =
            |icon, words: &str| prompt_context_label(&theme, self.ui_font(), icon, words, false, false);
        let mut left = vec![
            label(AppIcon::Monitor, &place.computer),
        ];
        left.extend(self.render_project_chip(app));
        if let Some(branch) = &place.branch {
            left.push(label(AppIcon::GitBranch, &shorten(branch, 32)));
        }
        Some(Clipped::new(prompt_context_row(&theme, left, Vec::new())).finish())
    }

    fn render_controls(&self, app: &AppContext, fit: Fit) -> Box<dyn Element> {
        let (left, right) = self.control_parts(app, fit);
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1.0, Clipped::new(left).finish()).finish())
            .with_child(right)
            .finish()
    }

    /// What goes with the message, and what happens to it.
    pub(super) fn control_parts(&self, app: &AppContext, fit: Fit) -> (Box<dyn Element>, Box<dyn Element>) {
        let theme = self.theme;
        let view_id = self.view_id();
        let send = move |action: ComposerAction| {
            move |ctx: &mut warpui::EventContext| {
                ctx.dispatch_typed_action_for(view_id, action.clone())
            }
        };
        // The outline that shows the keyboard takes the other half.
        let gap = if fit == Fit::Roomy { 3.0 } else { 1.0 };
        let left = if self.guest {
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(gap)
                .finish()
        } else {
            let mut left = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(gap)
                .with_child(ringed(
                    prompt_plus(&theme, self.hover("attach"), send(ComposerAction::OpenAdd)),
                    self.at(&Stop::Attach),
                    5.0,
                    &theme,
                ));
            if menu::available(&self.state, Menu::Access) {
                left = left.with_child(self.render_access_chip(app, fit));
            }
            left.finish()
        };

        let mut right = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(gap);
        if !self.guest {
            if let Some(memory) = &self.state.context {
                right = right.with_child(super::context::ring(
                    memory,
                    self.hover("context"),
                    self.at(&Stop::Context),
                    self.ui_font(),
                    self.theme,
                ));
            }
            if menu::available(&self.state, Menu::Agent) {
                right = right.with_child(self.render_agent_chip(app, fit));
            }
        }
        if !self.guest && crate::voice::supported() {
            right = right.with_child(ringed(
                prompt_microphone(
                    &theme,
                    self.dictation.ui,
                    self.dictation.spin,
                    self.hover("mic"),
                    send(ComposerAction::Mic),
                ),
                self.at(&Stop::Mic),
                5.0,
                &theme,
            ));
        }
        let has_draft = self.has_draft(app);
        let stops = self.state.working && !has_draft;
        // Stop, while there is also something to send.
        if self.state.working && has_draft {
            right = right.with_child(ringed(
                prompt_icon_button(
                    &theme,
                    move |_| {
                        let square = prompt_stop_square(9.0, theme.main_text());
                        ConstrainedBox::new(Align::new(square).finish())
                            .with_width(15.0)
                            .with_height(15.0)
                            .finish()
                    },
                    self.hover("small-stop"),
                    send(ComposerAction::StopTurn),
                ),
                self.at(&Stop::StopTurn),
                5.0,
                &theme,
            ));
        }
        let (state, action) = if stops {
            (Submit::Busy, Some(ComposerAction::StopTurn))
        } else if has_draft {
            (Submit::Ready, Some(ComposerAction::Send))
        } else {
            (Submit::Empty, None)
        };
        let submit = prompt_submit(
            &theme,
            self.fonts.ui,
            state,
            false,
            self.hover("send"),
            action.map(|action| -> Box<dyn Fn(&mut warpui::EventContext)> { Box::new(send(action)) }),
        );
        let on = self.at(if stops { &Stop::StopTurn } else { &Stop::Send });
        right = right.with_child(ringed(submit, on, 18.0, &theme));
        (left, right.finish())
    }

    /// The tab on the box's top edge: waiting messages, then files.
    fn render_tab(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let waiting = self.render_waiting(app);
        let files = self.render_files();
        if waiting.is_none() && files.is_none() {
            return None;
        }
        let theme = self.theme;
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let divided = waiting.is_some() && files.is_some();
        if let Some(waiting) = waiting {
            column = column.with_child(waiting);
        }
        if let Some(files) = files {
            let mut cell = Container::new(files)
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0);
            if divided {
                cell = cell.with_border(Border::top(1.0).with_border_color(theme.outline()));
            }
            column = column.with_child(cell.finish());
        }
        let mut edge = Border::all(1.0).with_border_color(theme.outline());
        edge.bottom = false;
        Some(
            Container::new(
                Container::new(column.finish())
                    .with_background_color(theme.surface_1())
                    .with_border(edge)
                    .with_corner_radius(CornerRadius::with_top(Radius::Pixels(14.0)))
                    .finish(),
            )
            .with_padding_left(18.0)
            .with_padding_right(18.0)
            .finish(),
        )
    }

    fn render_files(&self) -> Option<Box<dyn Element>> {
        if self.goes_bare() && self.others.is_empty() {
            return None;
        }
        let mut row = Wrap::row().with_spacing(8.0).with_run_spacing(8.0);
        row.extend(self.other_chips());
        for (at, words) in self.quotes.iter().enumerate() {
            row = row.with_child(self.render_quote(at, words));
        }
        for item in self.attachments.items() {
            row = row.with_child(match item.picture {
                Some(size) => self.render_picture(item, size),
                None => self.render_file_chip(item),
            });
        }
        for (at, link) in self.links.iter().enumerate() {
            let words = format!("{} {}", link.identifier, link.title);
            row = row.with_child(self.render_chip(
                link_mark(&self.theme, self.ui_font(), link.kind, 13.0),
                words.trim(),
                false,
                self.render_remove(
                    Stop::RemoveLink(at),
                    ComposerAction::RemoveLink(at),
                    false,
                ),
            ));
        }
        let list = ClippedScrollable::vertical(
            self.files_scroll.clone(),
            row.finish(),
            ScrollbarWidth::Auto,
            self.theme.disabled_text().into(),
            self.theme.sub_text().into(),
            self.theme.surface_1().into(),
        )
        .with_overlayed_scrollbar()
        .finish();
        let list = ConstrainedBox::new(list).with_max_height(FILES_HEIGHT).finish();
        if self.commenting.is_none() {
            return Some(list);
        }
        let column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(list)
            .with_child(self.render_edit_row());
        Some(column.finish())
    }

    pub(super) fn render_remove(
        &self,
        stop: Stop,
        action: ComposerAction,
        on_picture: bool,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let focused = self.at(&stop);
        let button = Hoverable::new(
            self.hover(format!("remove-{stop:?}")),
            move |state| {
                let color = if state.is_hovered() || focused {
                    theme.main_text()
                } else {
                    theme.sub_text()
                };
                let mut cell = Container::new(render_icon(AppIcon::XClose, color, 10.0))
                    .with_uniform_padding(if on_picture { 4.0 } else { 2.0 });
                if on_picture {
                    cell = cell
                        .with_background_color(theme.surface_1())
                        .with_border(Border::all(1.0).with_border_color(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)));
                }
                ringed(cell.finish(), focused, 10.0, &theme)
            },
        )
        .finish();
        click(button, action)
    }

    fn render_remove_file(&self, item: &Attachment, on_picture: bool) -> Box<dyn Element> {
        self.render_remove(
            Stop::RemoveFile(item.path.clone()),
            ComposerAction::RemoveFile(item.path.clone()),
            on_picture,
        )
    }

    /// A press shows the file; the cross, which hears it first, takes it off.
    fn render_file_chip(&self, item: &Attachment) -> Box<dyn Element> {
        let chip = self.render_chip(
            file_icon(&item.path, item.folder, &self.theme),
            &item.name(),
            item.writing,
            self.render_remove_file(item, false),
        );
        if item.writing || item.folder {
            return chip;
        }
        let stop = Stop::File(item.path.clone());
        let chip = ringed(chip, self.at(&stop), 8.0, &self.theme);
        let look = ComposerAction::OpenFile(item.path.clone());
        let hover = self.hover(format!("look-{stop:?}"));
        click(Hoverable::new(hover, move |_| chip).finish(), look)
    }

    fn render_picture(&self, item: &Attachment, size: (u32, u32)) -> Box<dyn Element> {
        let theme = self.theme;
        // Small pictures fill the thumbnail's height too.
        let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let wide = (THUMB * width / height).clamp(THUMB * 0.6, THUMB * 1.8);
        let tile = media::render_image_tile(
            &ImageSource::local(item.path.clone()),
            &TileState::Ready { size },
            wide,
            THUMB,
            &theme,
            self.ui_font(),
            None,
            None,
        );
        let tile = ringed(tile, self.at(&Stop::File(item.path.clone())), 8.0, &theme);
        let tile = Container::new(click(tile, ComposerAction::OpenFile(item.path.clone())))
            .with_padding_top(5.0)
            .with_padding_right(5.0)
            .finish();
        // Top first, so removing a picture doesn't also open it.
        Stack::new()
            .with_event_dispatch_mode(EventDispatchMode::Waterfall)
            .with_child(tile)
            .with_positioned_child(
                self.render_remove_file(item, true),
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, 0.0),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                ),
            )
            .finish()
    }

    /// Something that goes with the message: its mark, its name and a way to
    /// take it off.
    pub(super) fn render_chip(
        &self,
        icon: Box<dyn Element>,
        name: &str,
        writing: bool,
        remove: Box<dyn Element>,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let font = self.ui_font();
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(icon)
            .with_child(
                words(
                    shorten(name, 40),
                    font,
                    type_scale::body(),
                    theme.main_text(),
                )
                .finish(),
            );
        if writing {
            row = row
                .with_child(words("saving…", font, type_scale::small(), theme.sub_text()).finish());
        }
        Container::new(row.with_child(remove).finish())
            .with_background_color(theme.panel_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(7.0)
            .with_padding_right(4.0)
            .with_padding_top(3.0)
            .with_padding_bottom(3.0)
            .finish()
    }
}
