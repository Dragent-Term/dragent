//! Going back from a block: the question under it, and the quiet line that is
//! left of what was taken back.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement,
    Text, Wrap,
};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::card::Card;
use super::Stage;
use crate::chat::undo::{rewinds, some_names, UndoState};
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::BlockAct;
use crate::terminal::view::agent_back::{Back, How};
use crate::terminal::view::agent_show::AgentShow;
use crate::theme::text_size;

impl Card<'_> {
    /// Asks whether to go back to before this.
    pub(super) fn back_button(&self, show: &AgentShow) -> Option<Box<dyn Element>> {
        let done = self.card.stage != Stage::Looking && self.on.is_some();
        self.card.work.at.filter(|_| done)?;
        let asking = show
            .back
            .as_ref()
            .is_some_and(|back| back.turn == self.card.turn);
        let label = translate("terminal.back.button", "Go back to before this");
        Some(self.small(
            "block-back",
            AppIcon::Undo2,
            label,
            asking,
            BlockAct::AskBack,
        ))
    }

    /// The question, when it is about this block.
    pub(super) fn going_back(&self, show: &AgentShow) -> Option<Box<dyn Element>> {
        let back = show
            .back
            .as_ref()
            .filter(|back| back.turn == self.card.turn)?;
        let theme = self.ctx.theme;
        let (question, notes, choices) = self.back_words(back);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(self.text(question, 13.0, theme.main_text()).finish());
        for note in notes {
            column = column.with_child(self.text(note, 12.5, theme.sub_text()).finish());
        }
        if !choices.is_empty() {
            let mut row = Wrap::row().with_spacing(6.0).with_run_spacing(6.0);
            for (at, (label, strong, act)) in choices.into_iter().enumerate() {
                row.add_child(self.choice(at, label, strong, act));
            }
            column = column.with_child(Container::new(row.finish()).with_padding_top(4.0).finish());
        }
        let frame = Container::new(column.finish())
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_horizontal_padding(12.0)
            .with_vertical_padding(10.0);
        Some(frame.finish())
    }

    /// The question, what else to know, and what can be chosen.
    fn back_words(&self, back: &Back) -> (String, Vec<String>, Vec<(String, bool, BlockAct)>) {
        let stay = |label| (label, false, BlockAct::Stay);
        let cancel = || stay(translate("chat.go-back.cancel", "Cancel"));
        let files = match &back.how {
            How::Looking => {
                return (
                    translate("chat.go-back.looking", "Looking at the files…"),
                    Vec::new(),
                    vec![cancel()],
                );
            }
            How::Going => {
                return (
                    translate("terminal.back.going", "Going back…"),
                    Vec::new(),
                    Vec::new(),
                )
            }
            How::No { why, afresh } => {
                let mut choices = vec![stay(translate("terminal.back.ok", "OK"))];
                if *afresh {
                    choices.push((
                        translate("terminal.back.afresh", "Start a new conversation with this"),
                        true,
                        BlockAct::Afresh,
                    ));
                }
                return (why.clone(), Vec::new(), choices);
            }
            How::Ask(files) => files,
        };
        let count = UndoState::undoable(files);
        let question = match count {
            0 => translate(
                "terminal.back.question",
                "Take this and everything after it out of the conversation? Files stay as they are now.",
            ),
            1 => translate(
                "terminal.back.question-one",
                "Take this and everything after it out of the conversation? The agent changed 1 file.",
            ),
            many => translate_fmt(
                "terminal.back.question-files",
                "Take this and everything after it out of the conversation? The agent changed {n} files.",
                &[("n", &many.to_string())],
            ),
        };
        let mut notes = Vec::new();
        if UndoState::kept(files).next().is_some() {
            let names = some_names(UndoState::kept(files));
            let words = "Left alone, changed since or maybe not by the agent: {files}";
            notes.push(translate_fmt(
                "chat.go-back.kept",
                words,
                &[("files", &names)],
            ));
        }
        notes.push(translate(
            "terminal.back.stays",
            "Commands you ran stay here, and your words go back into the message box.",
        ));
        let agent = self
            .card
            .agent
            .filter(|agent| !rewinds(agent.command_key()));
        if let Some(agent) = agent {
            notes.push(translate_fmt(
                "terminal.back.retold",
                "{agent} can't go back in its own memory. It starts fresh and is told what was said before this.",
                &[("agent", agent.label())],
            ));
        }
        let mut choices = vec![cancel()];
        if agent.is_some() {
            choices.push((
                translate("terminal.back.afresh", "Start a new conversation with this"),
                false,
                BlockAct::Afresh,
            ));
        }
        match count {
            0 => choices.push((
                translate("chat.go-back.confirm", "Go back"),
                true,
                BlockAct::Back { undo: false },
            )),
            _ => {
                choices.push((
                    translate("chat.go-back.keep", "Go back, keep files"),
                    false,
                    BlockAct::Back { undo: false },
                ));
                let undo = match count {
                    1 => translate("chat.go-back.undo-one", "Go back and undo 1 file"),
                    many => translate_fmt(
                        "chat.go-back.undo",
                        "Go back and undo {n} files",
                        &[("n", &many.to_string())],
                    ),
                };
                choices.push((undo, true, BlockAct::Back { undo: true }));
            }
        }
        (question, notes, choices)
    }

    fn choice(&self, at: usize, label: String, strong: bool, act: BlockAct) -> Box<dyn Element> {
        let (theme, ui, act) = (self.ctx.theme, self.ui(), self.on_block(act));
        Hoverable::new(
            self.ctx.mouse_state(&self.key(&format!("block-back-{at}"))),
            move |state| {
                let ink = if strong || state.is_hovered() {
                    theme.main_text()
                } else {
                    theme.sub_text()
                };
                let ground = match (strong, state.is_hovered()) {
                    (true, false) => theme.surface_3(),
                    (true, true) | (false, true) => theme.surface_2(),
                    (false, false) => theme.surface_1(),
                };
                Container::new(
                    Text::new(label, ui, text_size(12.5))
                        .with_color(ink)
                        .soft_wrap(false)
                        .finish(),
                )
                .with_horizontal_padding(10.0)
                .with_vertical_padding(5.0)
                .with_background_color(ground)
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(act.clone()))
        .finish()
    }

    /// What is left of a block the person took back.
    pub(super) fn taken_back(&self) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let words = translate_fmt(
            "terminal.back.done",
            "Taken back: {request}",
            &[("request", &self.request())],
        );
        let words = self
            .text(words, 13.0, theme.disabled_text())
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis());
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(render_icon(AppIcon::Undo2, theme.disabled_text(), 13.0))
            .with_child(Expanded::new(1.0, words.finish()).finish());
        Container::new(row.finish())
            .with_padding_left(7.0)
            .with_padding_right(13.0)
            .with_vertical_padding(8.0)
            .finish()
    }
}
