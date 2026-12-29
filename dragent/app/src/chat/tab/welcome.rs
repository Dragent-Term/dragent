//! What a chat shows before anything was said, and what stands in the way of
//! saying it: the agent isn't installed, or isn't signed in.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, Shrinkable, Text, Wrap,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui_core::color::ColorU;
use warpui_core::elements::MouseStateHandle;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::TextAlignment;

use super::acts::{Act, Tell};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{type_scale, Theme};

pub type Mouse = RefCell<HashMap<String, MouseStateHandle>>;

/// Why the agent can't start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// `can_install`: there is a command that installs it.
    Agent {
        can_install: bool,
    },
    /// It is being installed in the background.
    Installing,
    SignIn {
        /// It has an API key, which was refused.
        key: bool,
    },
}

pub struct Look<'a> {
    pub agent: &'a str,
    pub name: &'a str,
    pub theme: Theme,
    pub ui: FamilyId,
    pub mouse: &'a Mouse,
    pub tell: &'a Tell,
}

fn sign_in_title(name: &str, key: bool) -> String {
    match key {
        true => crate::i18n::translate_fmt("chat.tab.sign-in-to", "Sign in to {name}", &[("name", name)]),
        false => crate::i18n::translate_fmt("chat.missing.not-signed-in", "{name} isn't signed in", &[("name", name)]),
    }
}

impl Missing {
    fn words(self, name: &str) -> (String, String) {
        match self {
            Missing::Agent { can_install: true } => (
                crate::i18n::translate_fmt("chat.missing.not-installed", "{name} isn't installed", &[("name", name)]),
                crate::i18n::translate("chat.missing.install-here", "Install it here, and the chat goes on by itself."),
            ),
            Missing::Agent { can_install: false } => (
                crate::i18n::translate_fmt("chat.missing.not-installed", "{name} isn't installed", &[("name", name)]),
                crate::i18n::translate("chat.missing.install-computer", "Install it on this computer, then try again."),
            ),
            Missing::Installing => (
                crate::i18n::translate_fmt("workspace.installs.installing-agent", "Installing {agent}…", &[("agent", name)]),
                crate::i18n::translate("chat.missing.installing", "It runs in the background. The chat goes on by itself when it's done."),
            ),
            Missing::SignIn { key } => (
                sign_in_title(name, key),
                crate::i18n::translate("chat.missing.sign-in-here", "Sign in here, and the chat goes on by itself."),
            ),
        }
    }

    fn repair(self, name: &str) -> Option<String> {
        match self {
            Missing::Agent { can_install } => can_install
                .then(|| crate::i18n::translate_fmt("chat.missing.install", "Install {name}", &[("name", name)])),
            Missing::Installing => None,
            Missing::SignIn { .. } => Some(crate::i18n::translate("chat.missing.sign-in", "Sign in")),
        }
    }
}

/// The greeting over the message box of a new chat in `folder`; `missing`
/// takes the place of its words.
pub fn render(look: &Look<'_>, missing: Option<Missing>, folder: &Path) -> Box<dyn Element> {
    let theme = look.theme;
    let project = folder.file_name().filter(|_| !crate::workspace::home::is_home(folder)).map(|name| name.to_string_lossy());
    let title = match (missing, project) {
        (Some(missing), _) => missing.words(look.name).0,
        (None, Some(project)) => crate::i18n::translate_fmt(
            "chat.welcome.title-in",
            "What should we do in {project}?",
            &[("project", &project)],
        ),
        (None, None) => crate::i18n::translate("chat.welcome.title", "What should we work on?"),
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(16.0)
        .with_child(super::agent_icon(look.agent, &theme, 40.0))
        .with_child(
            Text::new(title, look.ui, type_scale::hero())
                .with_color(theme.main_text())
                .soft_wrap(true)
                .with_alignment(TextAlignment::Center)
                .finish(),
        );
    if let Some(missing) = missing {
        let mut row = Wrap::row()
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_spacing(8.0)
            .with_run_spacing(8.0);
        row.extend(buttons(look, missing));
        column = column
            .with_child(
                Text::new(missing.words(look.name).1, look.ui, type_scale::body())
                    .with_color(theme.sub_text())
                    .soft_wrap(true)
                    .with_alignment(TextAlignment::Center)
                    .finish(),
            )
            .with_child(row.finish());
    }
    Container::new(column.finish())
        .with_padding_left(24.0)
        .with_padding_right(24.0)
        .with_padding_bottom(28.0)
        .finish()
}

pub(super) fn mouse(look: &Look<'_>, key: &str) -> MouseStateHandle {
    look.mouse
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

/// The way out of `missing`, and "Try again".
fn buttons(look: &Look<'_>, missing: Missing) -> Vec<Box<dyn Element>> {
    if missing == Missing::Installing {
        return Vec::new();
    }
    let repair = missing.repair(look.name);
    let main = repair.is_none();
    let mut buttons = Vec::new();
    if let Some(words) = repair {
        buttons.push(button(look, "repair", words, true, Act::Repair));
    }
    buttons.push(button(
        look,
        "again",
        crate::i18n::translate("chat.welcome.try-again", "Try again"),
        main,
        Act::TryAgain,
    ));
    buttons
}

pub(super) fn button(look: &Look<'_>, key: &str, words: String, main: bool, act: Act) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    Hoverable::new(mouse(look, key), move |state| {
        let hot = state.is_hovered();
        let (fill, ink, edge) = if main {
            let accent = theme.accent;
            let fill = ColorU {
                a: if hot { 225 } else { 255 },
                ..accent
            };
            (fill, theme.text_on(accent), fill)
        } else {
            let fill = if hot {
                theme.surface_2()
            } else {
                theme.surface_1()
            };
            (fill, theme.main_text(), theme.outline())
        };
        Container::new(
            Text::new(words.clone(), ui, type_scale::body())
                .with_color(ink)
                .with_style(Properties::default().weight(Weight::Medium))
                .finish(),
        )
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .with_background_color(fill)
        .with_border(Border::all(1.0).with_border_color(edge))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| tell.act(act.clone()))
    .finish()
}

/// The same, as a card under a conversation that couldn't go on.
pub fn card(look: &Look<'_>, missing: Missing) -> Box<dyn Element> {
    let icon = super::agent_icon(look.agent, &look.theme, 18.0);
    card_of(look, icon, missing.words(look.name), buttons(look, missing))
}

/// Such a card: `icon`, a title over what it is about, and its buttons.
pub(super) fn card_of(
    look: &Look<'_>,
    icon: Box<dyn Element>,
    (title, about): (String, String),
    buttons: Vec<Box<dyn Element>>,
) -> Box<dyn Element> {
    let theme = look.theme;
    let words = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(2.0)
        .with_child(
            Text::new(title, look.ui, type_scale::body())
                .with_color(theme.main_text())
                .with_style(Properties::default().weight(Weight::Medium))
                .finish(),
        )
        .with_child(
            Text::new(about, look.ui, type_scale::small())
                .with_color(theme.sub_text())
                .soft_wrap(true)
                .finish(),
        )
        .finish();
    boxed(
        look,
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(icon)
            .with_child(Expanded::new(1.0, words).finish())
            // Not a wrapping row: inside a row it has no width to wrap at.
            .with_child(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_spacing(8.0)
                    .with_children(buttons)
                    .finish(),
            )
            .finish(),
    )
}

/// One line about something that went wrong; `close` lets it be put away.
pub fn notice(look: &Look<'_>, words: &str, close: bool) -> Box<dyn Element> {
    let theme = look.theme;
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(render_icon(AppIcon::Info, theme.sub_text(), 14.0))
        .with_child(
            Shrinkable::new(
                1.0,
                Text::new(words.to_string(), look.ui, type_scale::body())
                    .with_color(theme.main_text())
                    .soft_wrap(true)
                    .finish(),
            )
            .finish(),
        );
    if close {
        let tell = look.tell.clone();
        row = row.with_child(
            Hoverable::new(mouse(look, "hide-notice"), move |state| {
                render_icon(
                    AppIcon::XClose,
                    if state.is_hovered() {
                        theme.main_text()
                    } else {
                        theme.sub_text()
                    },
                    13.0,
                )
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |_, _, _| tell.act(Act::HideNotice))
            .finish(),
        );
    }
    boxed(look, row.finish())
}

pub(super) fn boxed(look: &Look<'_>, content: Box<dyn Element>) -> Box<dyn Element> {
    Container::new(content)
        .with_background_color(look.theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(look.theme.card_edge()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .with_padding_left(12.0)
        .with_padding_right(12.0)
        .with_padding_top(9.0)
        .with_padding_bottom(9.0)
        .finish()
}

/// Words alone in the middle: loading, or a chat that is gone.
pub fn quiet(look: &Look<'_>, words: &str) -> Box<dyn Element> {
    Container::new(
        Align::new(
            Text::new(words.to_string(), look.ui, type_scale::body())
                .with_color(look.theme.sub_text())
                .soft_wrap(true)
                .with_alignment(TextAlignment::Center)
                .finish(),
        )
        .finish(),
    )
    .with_uniform_padding(24.0)
    .finish()
}
