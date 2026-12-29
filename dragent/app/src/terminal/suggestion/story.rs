//! What the agent says and does, in the order it happened: its words as they
//! are written, and its steps where it took them.

use std::ops::Range;
use std::path::PathBuf;

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement,
    Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;

use super::card::Card;
use super::settled::row_of;
use super::work::LivePage;
use super::{Stage, Suggestion};
use crate::i18n::translate_fmt;
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown::render_markdown_agent_document;
use crate::terminal::view::actions::SuggestAct;
use crate::terminal::view::agent_show::AgentShow;
use crate::theme::text_size;

/// Wider than this and words are hard to read.
const LANE: f32 = 860.0;
/// Steps that show while it takes them: the last of them.
const FEW_STEPS: usize = 4;

/// Something the person added while the agent worked, and what there was of
/// its steps and words by then.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Added {
    pub steps: usize,
    pub said: usize,
    pub words: String,
    #[serde(default)]
    pub files: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bit<'a> {
    Words(&'a str),
    /// What the person added, and the files they sent with it.
    Yours(&'a str, &'a [PathBuf]),
    /// Steps taken without a word between them.
    Steps(Range<usize>),
    /// A live page it answered with.
    Page(&'a LivePage),
}

/// `words` without the change they end with, which has a form of its own:
/// it may still be on its way.
pub(super) fn shown(words: &str) -> &str {
    let end = if words.starts_with("```change") { Some(0) } else { words.find("\n```change") };
    words[..end.unwrap_or(words.len())].trim()
}

impl Suggestion {
    /// All of it in its order.
    pub fn story(&self) -> Vec<Bit<'_>> {
        let said = self.work.said.iter().enumerate().map(|(at, said)| (said.after, 2 * at + 1, Bit::Words(shown(&said.text))));
        let added = self.added.iter().map(|added| (added.steps, 2 * added.said, Bit::Yours(&added.words, &added.files)));
        let pages = self.work.pages.iter().map(|page| (page.after, 2 * page.said, Bit::Page(page)));
        let mut words: Vec<_> = said.chain(added).chain(pages).collect();
        words.sort_by_key(|(steps, order, _)| (*steps, *order));
        let (mut story, mut taken) = (Vec::new(), 0);
        let all = self.work.steps.len();
        for (steps, _, bit) in words {
            if matches!(bit, Bit::Words("")) {
                continue;
            }
            let steps = steps.min(all);
            if steps > taken {
                story.push(Bit::Steps(taken..steps));
                taken = steps;
            }
            story.push(bit);
        }
        if all > taken {
            story.push(Bit::Steps(taken..all));
        }
        if self.work.said.is_empty() {
            let answer = self.answer.as_ref().map(|answer| answer.offer.text.as_str());
            story.extend(answer.filter(|text| !text.is_empty()).map(Bit::Words));
        }
        story
    }
}

impl Card<'_> {
    /// The agent's words, formatted.
    /// `at`: which of its words, as the buttons and links in each are its own.
    pub(super) fn prose(&self, words: &str, at: usize) -> Box<dyn Element> {
        let over = self.card.stage != Stage::Looking;
        let id = row_of(self.card.turn).wrapping_add(at << 16);
        let words = render_markdown_agent_document(words, id, self.ctx, self.ctx.theme, self.ui(), self.ctx.mono, over);
        let lane = ConstrainedBox::new(words).with_max_width(LANE).finish();
        Flex::row().with_child(Shrinkable::new(1.0, lane).finish()).finish()
    }

    pub(super) fn story(&self, show: Option<&AgentShow>) -> Vec<Box<dyn Element>> {
        let story = self.card.story();
        let last = story.len().saturating_sub(1);
        let looking = self.card.stage == Stage::Looking;
        let mut parts = Vec::new();
        for (at, bit) in story.iter().enumerate() {
            let now = at == last && looking;
            match bit {
                Bit::Words(words) => {
                    parts.push(self.prose(words, at));
                    parts.extend(show.and_then(|show| self.named(words, now, show)));
                }
                Bit::Yours(words, files) => {
                    parts.extend(self.quoted(words));
                    let own = crate::chat::composer::quotes::split(words).1;
                    if !own.trim().is_empty() {
                        parts.push(self.yours(own));
                    }
                    parts.extend(show.map(|show| self.sent(files, at + 1, show)).unwrap_or_default());
                }
                Bit::Steps(steps) => {
                    parts.push(self.steps(steps.clone(), now, show));
                    let all = steps.len() == 1 || self.card.opened.contains(&steps.start);
                    parts.extend(show.and_then(|show| self.step_pictures(steps, all, show)));
                }
                Bit::Page(page) => parts.extend(show.map(|show| self.page(page, show))),
            }
        }
        parts
    }

    fn yours(&self, words: &str) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let words = self.text(words, 14.0, theme.main_text()).with_style(Properties { weight: Weight::Medium, ..Default::default() });
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.0)
            .with_child(Container::new(render_icon(AppIcon::CornerDownLeft, theme.sub_text(), 12.0)).with_padding_top(3.0).finish())
            .with_child(Expanded::new(1.0, words.finish()).finish())
            .finish()
    }

    /// Steps in a row: one is told as it is, more fold into a line that says
    /// how many. `now`: it is at them, so the last ones show.
    fn steps(&self, which: Range<usize>, now: bool, show: Option<&AgentShow>) -> Box<dyn Element> {
        let steps = &self.card.work.steps[which.clone()];
        if steps.len() == 1 || (now && steps.len() <= FEW_STEPS) {
            return self.step_rows(steps, show);
        }
        let theme = self.ctx.theme;
        let words = translate_fmt("terminal.block.steps", "{count} steps", &[("count", &steps.len().to_string())]);
        let (ui, open, act) = (self.ui(), self.card.opened.contains(&which.start), self.action(SuggestAct::Steps(which.start)));
        let key = self.key(&format!("suggest-steps-{}", which.start));
        let line = Hoverable::new(self.ctx.mouse_state(&key), move |state| {
            let ink = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
            Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(if open { AppIcon::ChevronDown } else { AppIcon::ChevronRight }, ink, 13.0))
                .with_child(Text::new(words, ui, text_size(12.5)).with_color(ink).soft_wrap(false).finish())
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(act.clone()));
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(Flex::row().with_child(line.finish()).finish());
        let few = match (open, now) {
            (true, _) => steps,
            (false, true) => &steps[steps.len() - FEW_STEPS..],
            (false, false) => &[],
        };
        if !few.is_empty() {
            column = column.with_child(self.step_rows(few, show));
        }
        column.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::super::offer::{Offer, What};
    use super::super::work::{Doing, Said, Step, Went};
    use super::super::Answer;
    use super::*;

    #[test]
    fn words_and_steps_are_told_in_their_order() {
        let mut card = Suggestion::new(None, Stage::Looking);
        let step = |id: &str| Step { id: id.into(), doing: Doing::Run, about: id.into(), went: Went::Well };
        card.work.say("Let me look.", false);
        card.work.steps = vec![step("a"), step("b")];
        card.added = vec![Added { steps: 2, said: 1, words: "use pnpm".into(), files: Vec::new() }];
        card.work.say("It works", true);
        card.work.say(" now.\n```change a.js\n<<<", false);
        card.work.steps.push(step("c"));
        let story = [Bit::Words("Let me look."), Bit::Steps(0..2), Bit::Yours("use pnpm", &[]), Bit::Words("It works now."), Bit::Steps(2..3)];
        assert_eq!(card.story(), story);
    }

    #[test]
    fn a_page_stands_where_the_agent_made_it() {
        let mut card = Suggestion::new(None, Stage::Ready);
        card.work.say("Here it is.", true);
        let page = |said| LivePage { after: 0, said, id: uuid::Uuid::nil(), title: "Sales".into() };
        card.work.pages = vec![page(1)];
        card.work.say("Ask for more.", true);
        assert_eq!(card.story(), [Bit::Words("Here it is."), Bit::Page(&page(1)), Bit::Words("Ask for more.")]);
    }

    #[test]
    fn an_answer_without_a_story_is_told_after_the_steps() {
        let mut card = Suggestion::new(None, Stage::Ready);
        let offer = Offer { title: "Done".into(), text: "**Done**".into(), what: What::Words };
        card.answer = Some(Answer { offer, changes: Vec::new(), hidden: 0 });
        assert_eq!(card.story(), [Bit::Words("**Done**")]);
        card.work.said = vec![Said { after: 9, text: "All of it".into() }];
        assert_eq!(card.story(), [Bit::Words("All of it")]);
    }
}
