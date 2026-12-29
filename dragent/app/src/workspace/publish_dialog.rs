//! The Publish repository dialog: a three-step wizard (Provider,
//! Repository, Summary) that creates a hosted repository for a folder
//! with no remote, points a remote at it and pushes the current branch.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildView, ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult, Element,
    Empty, EventHandler, Expanded, Flex, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::EntityId;
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::automations::widgets::{button, ButtonKind};
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

use super::action::{PublishAction, WorkspaceAction};
use super::creation_repos::{PublishDialog, PublishProvider};

const STEPS: [&str; 3] = ["Provider", "Repository", "Summary"];

fn mouse(states: &RefCell<HashMap<String, MouseStateHandle>>, key: &str) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

fn publish(action: PublishAction) -> WorkspaceAction {
    WorkspaceAction::PublishRepository(action)
}

fn text(value: impl Into<String>, ui: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(value.into(), ui, crate::theme::text_size(size))
        .with_color(color)
        .finish()
}

fn strong(value: impl Into<String>, ui: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(value.into(), ui, crate::theme::text_size(size))
        .with_color(color)
        .with_style(Properties::default().weight(Weight::Semibold))
        .finish()
}

fn field_label(theme: &Theme, ui: FamilyId, label: &str) -> Box<dyn Element> {
    Container::new(strong(label, ui, 11.5, theme.main_text()))
        .with_margin_bottom(6.0)
        .finish()
}

fn provider_icon(provider: PublishProvider) -> AppIcon {
    match provider {
        PublishProvider::GitHub => AppIcon::GitHub,
        PublishProvider::GitLab => AppIcon::GitBranch,
    }
}

/// A selectable card (provider, visibility): icon, title, optional
/// description, and an accent ring when selected.
#[allow(clippy::too_many_arguments)]
fn choice_card(
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    mouse: MouseStateHandle,
    icon: AppIcon,
    title: &str,
    description: Option<&str>,
    selected: bool,
    // Shown instead of selecting, when the choice can't be used yet.
    unavailable: Option<&str>,
    action: WorkspaceAction,
) -> Box<dyn Element> {
    let theme = *theme;
    let title = title.to_string();
    let description = description.map(str::to_string);
    let unavailable = unavailable.map(str::to_string);
    let enabled = unavailable.is_none();
    Hoverable::new(mouse, move |state| {
        let hovered = state.is_hovered() && enabled;
        let mut words = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Start);
        words = words.with_child(
            Text::new(title.clone(), ui, crate::theme::type_scale::body())
                .with_color(if enabled {
                    theme.main_text()
                } else {
                    theme.sub_text()
                })
                .with_style(Properties::default().weight(Weight::Medium))
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
        );
        if let Some(description) = &description {
            words = words.with_child(text(description.clone(), ui, 11.5, theme.sub_text()));
        }
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(render_icon(
                icon,
                if enabled {
                    theme.main_text()
                } else {
                    theme.disabled_text()
                },
                if description.is_some() { 15.0 } else { 20.0 },
            ))
            .with_child(Expanded::new(1.0, words.finish()).finish());
        if let Some(tag) = &unavailable {
            row = row.with_child(
                Container::new(text(tag.clone(), ui, 10.5, theme.ui_yellow()))
                    .with_border(Border::all(1.0).with_border_color(theme.ui_yellow()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
                    .with_padding_left(6.0)
                    .with_padding_right(6.0)
                    .with_padding_top(2.0)
                    .with_padding_bottom(2.0)
                    .finish(),
            );
        }
        Container::new(row.finish())
            .with_background_color(if selected {
                theme.accent_overlay()
            } else if hovered {
                theme.surface_3()
            } else {
                theme.surface_2()
            })
            .with_border(
                Border::all(if selected { 2.0 } else { 1.0 }).with_border_color(if selected {
                    theme.accent
                } else {
                    theme.outline()
                }),
            )
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
            .with_padding_left(12.0)
            .with_padding_right(12.0)
            .with_padding_top(if description.is_some() { 9.0 } else { 12.0 })
            .with_padding_bottom(if description.is_some() { 9.0 } else { 12.0 })
            .finish()
    })
    .with_cursor(if enabled {
        Cursor::PointingHand
    } else {
        Cursor::Arrow
    })
    .on_click(move |event_ctx, _, _| {
        if enabled {
            event_ctx.dispatch_typed_action_for(id, action.clone());
        }
    })
    .finish()
}

/// Two cards side by side.
fn card_pair(left: Box<dyn Element>, right: Box<dyn Element>) -> Box<dyn Element> {
    Flex::row()
        .with_spacing(8.0)
        .with_child(Expanded::new(1.0, left).finish())
        .with_child(Expanded::new(1.0, right).finish())
        .finish()
}

/// The step strip under the title: number, name, and (for steps already
/// passed) what was chosen there. Earlier steps can be clicked back to.
fn steps_strip(
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    dialog: &PublishDialog,
    repository: &str,
) -> Box<dyn Element> {
    let mut row = Flex::row().with_spacing(6.0);
    for (index, name) in STEPS.iter().enumerate() {
        let theme_copy = *theme;
        let current = index == dialog.step;
        let done = index < dialog.step;
        let summary = match index {
            0 if done || dialog.outcome.is_some() => Some(dialog.provider.label().to_string()),
            1 if dialog.outcome.is_some() => dialog
                .outcome
                .as_ref()
                .map(|outcome| outcome.name_with_owner.clone()),
            1 if done && !repository.is_empty() => Some(repository.to_string()),
            _ => None,
        };
        let clickable = done && dialog.outcome.is_none() && !dialog.busy;
        let name = match index {
            0 => crate::i18n::translate("workspace.publish_dialog.step-provider", "Provider"),
            1 => crate::i18n::translate("workspace.publish_dialog.step-repository", "Repository"),
            _ => crate::i18n::translate("workspace.publish_dialog.step-summary", "Summary"),
        };
        let cell = Hoverable::new(
            mouse(states, &format!("publish_step_{index}")),
            move |state| {
                let theme = theme_copy;
                // A fixed 18×18 circle with its number (or check) centered in
                // it: the size box is outermost, so neither padding nor the
                // row around it can stretch the circle into a pill.
                let badge = ConstrainedBox::new(
                    Container::new(
                        Align::new(if done {
                            render_icon(AppIcon::Check, theme.accent_text(), 10.0)
                        } else {
                            text(
                                (index + 1).to_string(),
                                ui,
                                10.5,
                                if current {
                                    theme.accent_text()
                                } else {
                                    theme.sub_text()
                                },
                            )
                        })
                        .finish(),
                    )
                    .with_background_color(if current || done {
                        theme.accent
                    } else {
                        theme.surface_3()
                    })
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
                    .finish(),
                )
                .with_width(18.0)
                .with_height(18.0)
                .finish();
                let mut words = Flex::column().with_child(
                    Text::new(name.clone(), ui, crate::theme::type_scale::body())
                        .with_color(if current {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        })
                        .with_style(Properties::default().weight(if current {
                            Weight::Semibold
                        } else {
                            Weight::Normal
                        }))
                        .finish(),
                );
                if let Some(summary) = &summary {
                    words = words.with_child(
                        Text::new(summary.clone(), ui, crate::theme::type_scale::caption())
                            .with_color(theme.disabled_text())
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    );
                }
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(7.0)
                        .with_child(badge)
                        .with_child(Expanded::new(1.0, words.finish()).finish())
                        .finish(),
                )
                .with_background_color(if state.is_hovered() && clickable {
                    theme.surface_2()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .with_padding_left(6.0)
                .with_padding_right(6.0)
                .with_padding_top(5.0)
                .with_padding_bottom(5.0)
                .finish()
            },
        )
        .with_cursor(if clickable {
            Cursor::PointingHand
        } else {
            Cursor::Arrow
        })
        .on_click(move |event_ctx, _, _| {
            if clickable {
                event_ctx.dispatch_typed_action_for(id, publish(PublishAction::Step(index)));
            }
        })
        .finish();
        row = row.with_child(Expanded::new(1.0, cell).finish());
    }
    row.finish()
}

/// The Provider step: one card per hosting service; a service whose CLI
/// is missing or signed out says "Setup required" and can't be picked.
fn provider_step(
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    dialog: &PublishDialog,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(field_label(theme, ui, &crate::i18n::translate("workspace.publish_dialog.step-provider", "Provider")));
    if dialog.readiness.is_none() {
        return column
            .with_child(text(crate::i18n::translate("workspace.publish_dialog.checking-providers", "Checking providers…"), ui, 12.0, theme.sub_text()))
            .finish();
    }
    // Ready providers first.
    let mut providers = PublishProvider::ALL.to_vec();
    providers.sort_by_key(|provider| !dialog.provider_ready(*provider));
    let cards: Vec<Box<dyn Element>> = providers
        .iter()
        .map(|provider| {
            let ready = dialog.provider_ready(*provider);
            choice_card(
                theme,
                ui,
                id,
                mouse(states, &format!("publish_provider_{}", provider.label())),
                provider_icon(*provider),
                provider.label(),
                None,
                ready && dialog.provider == *provider,
                (!ready).then_some(crate::i18n::intern_label(crate::i18n::translate("workspace.publish_dialog.setup-required", "Setup Required"))),
                publish(PublishAction::Provider(*provider)),
            )
        })
        .collect();
    let mut cards = cards.into_iter();
    if let (Some(left), Some(right)) = (cards.next(), cards.next()) {
        column = column.with_child(card_pair(left, right));
    }
    let unready: Vec<PublishProvider> = PublishProvider::ALL
        .into_iter()
        .filter(|provider| !dialog.provider_ready(*provider))
        .collect();
    for provider in unready {
        column = column.with_child(
            Container::new(text(provider.setup_hint(), ui, 11.0, theme.disabled_text()))
                .with_margin_top(8.0)
                .finish(),
        );
    }
    column.finish()
}

/// The Repository step: where the repository goes (`host/` + owner/name),
/// its visibility, and (folded) the remote name and protocol.
#[allow(clippy::too_many_arguments)]
fn repository_step(
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    dialog: &PublishDialog,
    repository_editor: &warpui::ViewHandle<super::InputEditor>,
    remote_editor: &warpui::ViewHandle<super::InputEditor>,
) -> Box<dyn Element> {
    let input = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(render_icon(
                            provider_icon(dialog.provider),
                            theme.sub_text(),
                            12.0,
                        ))
                        .with_child(text(
                            format!("{}/", dialog.provider.host()),
                            ui,
                            12.0,
                            theme.sub_text(),
                        ))
                        .finish(),
                )
                .with_background_color(theme.surface_3())
                .with_border(Border::right(1.0).with_border_color(theme.outline()))
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(9.0)
                .with_padding_bottom(9.0)
                .finish(),
            )
            .with_child(
                Expanded::new(
                    1.0,
                    Container::new(
                        ConstrainedBox::new(ChildView::new(repository_editor).finish())
                            .with_height(20.0)
                            .finish(),
                    )
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .finish(),
                )
                .finish(),
            )
            .finish(),
    )
    .with_background_color(theme.surface_2())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
    .finish();

    let visibility = card_pair(
        choice_card(
            theme,
            ui,
            id,
            mouse(states, "publish_private"),
            AppIcon::Lock,
            &crate::i18n::translate("workspace.publish_dialog.private", "Private"),
            Some(&crate::i18n::translate("workspace.publish_dialog.private-detail", "Only invited people")),
            dialog.private,
            None,
            publish(PublishAction::Private(true)),
        ),
        choice_card(
            theme,
            ui,
            id,
            mouse(states, "publish_public"),
            AppIcon::Globe,
            &crate::i18n::translate("workspace.publish_dialog.public", "Public"),
            Some(&crate::i18n::translate("workspace.publish_dialog.public-detail", "Anyone on the web")),
            !dialog.private,
            None,
            publish(PublishAction::Private(false)),
        ),
    );

    let theme_copy = *theme;
    let advanced_open = dialog.advanced;
    let advanced_toggle = Hoverable::new(mouse(states, "publish_advanced"), move |state| {
        let theme = theme_copy;
        let color = if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0)
            .with_child(render_icon(
                if advanced_open {
                    AppIcon::ChevronDown
                } else {
                    AppIcon::ChevronRight
                },
                color,
                12.0,
            ))
            .with_child(
                Text::new(
                    crate::i18n::translate("workspace.publish_dialog.advanced", "Advanced"),
                    ui,
                    crate::theme::type_scale::small(),
                )
                .with_color(color)
                .with_style(Properties::default().weight(Weight::Medium))
                .finish(),
            )
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| {
        event_ctx.dispatch_typed_action_for(id, publish(PublishAction::ToggleAdvanced));
    })
    .finish();

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(field_label(theme, ui, &crate::i18n::translate("workspace.publish_dialog.step-repository", "Repository")))
        .with_child(input)
        .with_child(
            Container::new(field_label(theme, ui, &crate::i18n::translate("workspace.publish_dialog.visibility", "Visibility")))
                .with_margin_top(18.0)
                .finish(),
        )
        .with_child(visibility)
        .with_child(
            Container::new(advanced_toggle)
                .with_margin_top(16.0)
                .finish(),
        );

    if dialog.advanced {
        let remote = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(field_label(theme, ui, &crate::i18n::translate("workspace.publish_dialog.remote", "Remote")))
            .with_child(
                Container::new(
                    ConstrainedBox::new(ChildView::new(remote_editor).finish())
                        .with_height(20.0)
                        .finish(),
                )
                .with_background_color(theme.surface_2())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .finish(),
            )
            .finish();
        let toggle = |key: &str, label: &str, on: bool, https: bool| {
            let theme = *theme;
            let label = label.to_string();
            Hoverable::new(mouse(states, key), move |state| {
                Container::new(
                    Text::new(label.clone(), ui, crate::theme::type_scale::body())
                        .with_color(if on {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        })
                        .with_style(Properties::default().weight(Weight::Medium))
                        .finish(),
                )
                .with_background_color(if on {
                    theme.surface_3()
                } else if state.is_hovered() {
                    theme.surface_2()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(7.0)
                .with_padding_bottom(7.0)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |event_ctx, _, _| {
                event_ctx.dispatch_typed_action_for(id, publish(PublishAction::Https(https)));
            })
            .finish()
        };
        let protocol = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(field_label(theme, ui, &crate::i18n::translate("workspace.publish_dialog.protocol", "Protocol")))
            .with_child(
                Container::new(
                    Flex::row()
                        .with_spacing(2.0)
                        .with_child(toggle("publish_ssh", "SSH", !dialog.https, false))
                        .with_child(toggle("publish_https", "HTTPS", dialog.https, true))
                        .finish(),
                )
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_uniform_padding(2.0)
                .finish(),
            )
            .finish();
        column = column.with_child(
            Container::new(card_pair(remote, protocol))
                .with_margin_top(12.0)
                .finish(),
        );
    }

    if dialog.busy {
        column = column.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(render_icon(AppIcon::RefreshCw, theme.sub_text(), 12.0))
                    .with_child(text(
                        crate::i18n::translate_fmt("workspace.publish_dialog.publishing-to", "Publishing repository to {provider}…", &[("provider", dialog.provider.label())]),
                        ui,
                        11.5,
                        theme.sub_text(),
                    ))
                    .finish(),
            )
            .with_background_color(theme.surface_2())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_margin_top(16.0)
            .with_uniform_padding(9.0)
            .finish(),
        );
    } else if let Some(error) = &dialog.error {
        column = column.with_child(
            Container::new(
                Flex::column()
                    .with_child(strong(crate::i18n::translate("workspace.publish_dialog.publish-failed", "Publish failed"), ui, 11.5, theme.ui_red()))
                    .with_child(
                        Text::new(error.clone(), ui, crate::theme::type_scale::small())
                            .with_color(theme.ui_red())
                            .finish(),
                    )
                    .finish(),
            )
            .with_background_color(ColorU::new(
                theme.ui_red().r,
                theme.ui_red().g,
                theme.ui_red().b,
                26,
            ))
            .with_border(Border::all(1.0).with_border_color(ColorU::new(
                theme.ui_red().r,
                theme.ui_red().g,
                theme.ui_red().b,
                100,
            )))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_margin_top(16.0)
            .with_uniform_padding(10.0)
            .finish(),
        );
    }
    column.finish()
}

/// The Summary step: what happened and where it lives now.
fn summary_step(
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    dialog: &PublishDialog,
) -> Box<dyn Element> {
    let Some(outcome) = &dialog.outcome else {
        return text(crate::i18n::translate("workspace.publish_dialog.result-unavailable", "Publish result unavailable."), ui, 12.0, theme.sub_text());
    };
    let provider = dialog.provider.label();
    let (title, description) = if outcome.pushed {
        let branch = outcome.branch.clone().unwrap_or_else(|| crate::i18n::translate("workspace.publish_dialog.the-branch", "The branch"));
        (
            crate::i18n::translate("workspace.publish_dialog.repository-published", "Repository published"),
            crate::i18n::translate_fmt("workspace.publish_dialog.now-live", "{what} is now live on {provider}.", &[("what", branch.as_str()), ("provider", provider)]),
        )
    } else if let Some(error) = &outcome.push_error {
        (
            crate::i18n::translate("workspace.publish_dialog.repository-created", "Repository created"),
            crate::i18n::translate_fmt("workspace.publish_dialog.remote-push-failed", "Remote \"{remote}\" is set up, but the push failed: {error}", &[("remote", outcome.remote.as_str()), ("error", error.as_str())]),
        )
    } else {
        (
            crate::i18n::translate("workspace.publish_dialog.repository-created", "Repository created"),
            crate::i18n::translate_fmt("workspace.publish_dialog.remote-set-up", "Remote \"{remote}\" is set up. Make a commit and push it to share your code.", &[("remote", outcome.remote.as_str())]),
        )
    };
    let check = Container::new(
        ConstrainedBox::new(
            Container::new(render_icon(AppIcon::Check, theme.ui_green(), 16.0))
                .with_padding_left(8.0)
                .with_padding_top(8.0)
                .finish(),
        )
        .with_width(32.0)
        .with_height(32.0)
        .finish(),
    )
    .with_background_color(ColorU::new(
        theme.ui_green().r,
        theme.ui_green().g,
        theme.ui_green().b,
        38,
    ))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(16.0)))
    .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(check)
        .with_child(strong(title, ui, 13.5, theme.main_text()))
        .with_child(
            ConstrainedBox::new(
                Text::new(description, ui, crate::theme::type_scale::small())
                    .with_color(theme.sub_text())
                    .finish(),
            )
            .with_max_width(340.0)
            .finish(),
        )
        .with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(render_icon(
                        provider_icon(dialog.provider),
                        theme.sub_text(),
                        12.0,
                    ))
                    .with_child(
                        Expanded::new(
                            1.0,
                            text(outcome.name_with_owner.clone(), ui, 12.0, theme.main_text()),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .with_background_color(theme.surface_2())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_margin_top(6.0)
            .with_uniform_padding(10.0)
            .finish(),
        )
        .with_child(
            Flex::row()
                .with_child(
                    Expanded::new(
                        1.0,
                        button(
                            theme,
                            ui,
                            id,
                            mouse(states, "publish_open_result"),
                            Some(AppIcon::ExternalLink),
                            &crate::i18n::translate_fmt("workspace.publish_dialog.open-on", "Open on {provider}", &[("provider", provider)]),
                            ButtonKind::Secondary,
                            Some(publish(PublishAction::OpenResult)),
                        ),
                    )
                    .finish(),
                )
                .finish(),
        )
        .finish()
}

pub(crate) fn render(
    id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    dialog: &PublishDialog,
    repository: &str,
    repository_editor: &warpui::ViewHandle<super::InputEditor>,
    remote_editor: &warpui::ViewHandle<super::InputEditor>,
) -> Box<dyn Element> {
    let header = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(strong(crate::i18n::translate("workspace.publish_dialog.title", "Publish repository"), ui, 15.0, theme.main_text()))
        .with_child(text(
            crate::i18n::translate("workspace.publish_dialog.subtitle", "Pick where to host it, then point us at a repo to push to."),
            ui,
            12.0,
            theme.sub_text(),
        ))
        .with_child(
            Container::new(steps_strip(theme, ui, id, states, dialog, repository))
                .with_margin_top(12.0)
                .finish(),
        )
        .finish();

    let panel = match dialog.step {
        0 => provider_step(theme, ui, id, states, dialog),
        1 => repository_step(
            theme,
            ui,
            id,
            states,
            dialog,
            repository_editor,
            remote_editor,
        ),
        _ => summary_step(theme, ui, id, states, dialog),
    };

    let mut footer = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish());
    if dialog.step >= 2 {
        footer = footer.with_child(button(
            theme,
            ui,
            id,
            mouse(states, "publish_done"),
            None,
            &crate::i18n::translate("automations.agent-state.done", "Done"),
            ButtonKind::Primary,
            Some(publish(PublishAction::Close)),
        ));
    } else {
        let back = if dialog.step == 0 {
            (crate::i18n::translate("tasks.form.cancel", "Cancel"), publish(PublishAction::Close))
        } else {
            (crate::i18n::translate("workspace.tour.back", "Back"), publish(PublishAction::Step(0)))
        };
        footer = footer.with_child(button(
            theme,
            ui,
            id,
            mouse(states, "publish_back"),
            None,
            &back.0,
            ButtonKind::Secondary,
            (!dialog.busy).then_some(back.1),
        ));
        let ready = dialog.provider_ready(dialog.provider);
        footer = footer.with_child(if dialog.step == 0 {
            button(
                theme,
                ui,
                id,
                mouse(states, "publish_next"),
                None,
                &crate::i18n::translate("workspace.tour.next", "Next"),
                ButtonKind::Primary,
                ready.then_some(publish(PublishAction::Step(1))),
            )
        } else {
            // The name is checked on submit (the field edits without
            // re-rendering this footer).
            let can_submit = ready && !dialog.busy;
            button(
                theme,
                ui,
                id,
                mouse(states, "publish_submit"),
                Some(AppIcon::ArrowUp),
                if dialog.busy {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.publish_dialog.publishing", "Publishing…"))
                } else {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.publish_dialog.publish", "Publish"))
                },
                ButtonKind::Primary,
                can_submit.then_some(publish(PublishAction::Submit)),
            )
        });
    }

    let body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header)
        .with_child(
            Container::new(panel)
                .with_margin_top(18.0)
                .with_margin_bottom(20.0)
                .finish(),
        )
        .with_child(footer.finish())
        .finish();

    let modal = ConstrainedBox::new(
        Container::new(body)
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
            .with_uniform_padding(22.0)
            .finish(),
    )
    .with_width(480.0)
    .finish();
    EventHandler::new(modal)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .on_keydown(move |ctx, _, key| {
            if key.key == "escape" {
                ctx.dispatch_typed_action_for(id, publish(PublishAction::Close));
                DispatchEventResult::StopPropagation
            } else {
                DispatchEventResult::PropagateToParent
            }
        })
        .finish()
}
