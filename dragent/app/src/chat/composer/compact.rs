//! The box where a terminal's agent is written to: one row, on the card above
//! the command line. The agent, its model and what it may do are chosen in
//! Settings, so nothing here offers them.

use std::path::PathBuf;

use warpui::elements::{
    ChildView, Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement,
    Wrap,
};
use warpui::{AppContext, ViewContext};
use warpui_core::keymap::Keystroke;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::paste::PasteCatcher;
use super::render::{click, Fit};
use super::{ChatComposer, ComposerAction};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::TerminalAction;

/// What the box shows for a terminal alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compact {
    /// Commands whose output goes along: their block, and what was run.
    pub blocks: Vec<(usize, String)>,
}

/// Cmd/Ctrl+Enter is the card's: it allows, runs or accepts what is there.
pub fn is_cards(key: &Keystroke) -> bool {
    let command = if cfg!(target_os = "macos") {
        key.cmd
    } else {
        key.ctrl
    };
    command && !key.shift && !key.alt && matches!(key.key.as_str(), "enter" | "numpadenter")
}

impl ChatComposer {
    pub(super) fn render_compact(&self, app: &AppContext, compact: &Compact) -> Box<dyn Element> {
        let theme = self.theme;
        let editor = self.editor.clone();
        let field = PasteCatcher::new(ChildView::new(&self.editor).finish(), move |app| {
            editor.read(app, |editor, app| editor.is_focused(app))
        });
        let (left, right) = self.control_parts(app, Fit::Compact);
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::End)
            .with_spacing(4.0)
            // Level with the round button, on the last line.
            .with_child(Container::new(left).with_padding_bottom(4.5).finish())
            .with_child(
                Expanded::new(
                    1.0,
                    Container::new(field.finish())
                        .with_padding_top(4.0)
                        .with_padding_bottom(9.0)
                        .finish(),
                )
                .finish(),
            )
            .with_child(right);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.0);
        if !compact.blocks.is_empty() {
            let mut chips = Wrap::row().with_spacing(6.0).with_run_spacing(6.0);
            for (block, command) in &compact.blocks {
                chips = chips.with_child(self.render_block_chip(*block, command));
            }
            let chips = Container::new(chips.finish())
                .with_horizontal_padding(4.0)
                .with_padding_top(4.0);
            column = column.with_child(chips.finish());
        }
        let boxed = Container::new(column.with_child(row.finish()).finish())
            .with_background_color(theme.composer_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
            .with_uniform_padding(4.0);
        click(boxed.finish(), ComposerAction::FocusEditor)
    }

    /// A command that goes along, with its output.
    fn render_block_chip(&self, block: usize, command: &str) -> Box<dyn Element> {
        let theme = self.theme;
        let command = command.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = match command.is_empty() {
            true => crate::i18n::translate_fmt(
                "terminal.panels.block-number",
                "Block #{id}",
                &[("id", &block.to_string())],
            ),
            false => command,
        };
        let remove = warpui::elements::Hoverable::new(
            self.hover(format!("remove-block-{block}")),
            move |state| {
                let ink = if state.is_hovered() {
                    theme.main_text()
                } else {
                    theme.sub_text()
                };
                Container::new(render_icon(AppIcon::XClose, ink, 10.0))
                    .with_uniform_padding(3.5)
                    .finish()
            },
        )
        .on_mouse_down(move |event, _, _| {
            event.dispatch_typed_action(TerminalAction::DetachBlock { block_id: block })
        });
        self.render_chip(
            render_icon(AppIcon::Terminal, theme.sub_text(), 12.0),
            &name,
            false,
            remove.finish(),
        )
    }

    /// The keyboard is somewhere in the box, also on a control or in the
    /// message being changed. Asked of each view: keys are on their way.
    pub fn holds_focus(&self, app: &AppContext) -> bool {
        self.has_focus(app)
            || [&self.edit_editor, &self.filter_editor]
                .iter()
                .any(|field| field.is_focused(app))
    }

    /// Give words and files back to the person, before what they typed since.
    /// The keyboard stays where it is.
    pub fn put_back(&mut self, text: &str, files: Vec<PathBuf>, ctx: &mut ViewContext<Self>) {
        let typed = self.text(ctx);
        let (mut quotes, text) = super::quotes::split(text);
        quotes.append(&mut self.quotes);
        self.quotes = quotes;
        let parts: Vec<&str> = [text, typed.as_str()]
            .into_iter()
            .filter(|part| !part.trim().is_empty())
            .collect();
        let text = parts.join("\n\n");
        self.put_text(&text, ctx);
        self.attach(files, ctx);
    }

    /// Say `words` over the box, until something is typed.
    pub fn say(&mut self, words: String, ctx: &mut ViewContext<Self>) {
        self.notice = Some(words);
        self.changed(ctx);
    }
}
