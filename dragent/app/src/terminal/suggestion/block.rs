//! The look of the agent's block among the commands: what was asked where a
//! command block has its command, and under it what came of it.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisAlignment, MainAxisSize, ParentElement,
    Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::card::Card;
use super::change::Kind;
use super::work::Undo;
use super::Stage;
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::block_card_element::format_duration;
use crate::terminal::view::actions::{BlockAct, SuggestAct, TerminalAction};
use crate::terminal::view::agent_show::AgentShow;
use crate::terminal::view::copy_confirmation::copy_glyph;
use crate::theme::text_size;

/// Where a command block's command begins.
const INDENT: f32 = 28.0;
const FACE: f32 = 14.0;
const RIGHT: f32 = 13.0;
/// Between what it says and what it does.
const GAP: f32 = 12.0;

impl Card<'_> {
    /// The block, from the first word on. `took_ms`: how long the agent was at
    /// it, once it is done. `show`: its pictures, and what is open in it.
    pub fn block(&self, took_ms: Option<u64>, show: Option<&AgentShow>) -> Box<dyn Element> {
        if self.card.gone {
            return self.taken_back();
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(GAP)
            .with_children(self.card.words.as_deref().map(|words| self.quoted(words)).unwrap_or_default())
            .with_children(show.map(|show| self.sent(&self.card.files, 0, show)).unwrap_or_default())
            .with_children(show.and_then(|show| self.going_back(show)))
            .with_children(self.story(show))
            .with_children(self.outcome());
        if self.card.stage == Stage::Looking {
            // What it wants is asked above the command line.
            column = column.with_children(self.did().filter(|_| self.card.want().is_none()));
        } else if self.card.command().is_some() || !self.card.changes().is_empty() {
            column = column.with_children(self.what());
            column = column.with_child(self.at_end(self.buttons()));
        } else if let Some(did) = self.did() {
            column = column.with_child(did);
        } else if self.card.can(SuggestAct::Do) {
            column = column.with_child(self.at_end(self.buttons()));
        }
        column = column.with_children(self.beside());
        let block = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.asked(took_ms, show))
            .with_child(
                Container::new(column.finish())
                    .with_padding_left(INDENT)
                    .with_padding_right(RIGHT)
                    .with_padding_bottom(6.0)
                    .finish(),
            )
            .finish();
        match show {
            Some(show) => self.with_words(block, show),
            None => block,
        }
    }

    /// What was asked for, in the person's words.
    pub(super) fn request(&self) -> String {
        self.card.request_line()
    }

    fn asked(&self, took_ms: Option<u64>, show: Option<&AgentShow>) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let words = self
            .text(self.request(), 14.0, theme.main_text())
            .with_style(Properties { weight: Weight::Medium, ..Default::default() });
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(INDENT - FACE - 7.0)
            .with_child(Container::new(self.face(FACE)).with_padding_top(2.0).finish())
            .with_child(Expanded::new(1.0, words.finish()).finish());
        let mut right = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center).with_spacing(8.0);
        if let Some(took) = took_ms {
            let took = self.text(format_duration(took), 12.0, theme.disabled_text()).soft_wrap(false);
            right = right.with_child(took.finish());
        }
        right = right.with_children(show.and_then(|show| self.back_button(show)));
        right = right.with_children(self.aloud()).with_children(self.copy());
        row = row.with_child(right.finish());
        Container::new(row.finish())
            .with_padding_left(7.0)
            .with_padding_right(RIGHT)
            .with_padding_top(18.0)
            .with_padding_bottom(6.0)
            .finish()
    }

    /// Reads its answer to the person.
    #[cfg(not(target_family = "wasm"))]
    fn aloud(&self) -> Option<Box<dyn Element>> {
        self.on.filter(|_| self.card.answer.is_some())?;
        let reading = crate::chat::read_aloud::is_reading(self.card.chat_id(), &format!("block:{}", self.card.turn));
        let (icon, label) = match reading {
            true => (AppIcon::Square, translate("chat.reply.stop-reading", "Stop reading")),
            false => (AppIcon::Asset("icons/speaker.svg"), translate("chat.reply.read-aloud", "Read aloud")),
        };
        Some(self.small("block-aloud", icon, label, reading, BlockAct::ReadAloud))
    }

    #[cfg(target_family = "wasm")]
    fn aloud(&self) -> Option<Box<dyn Element>> {
        None
    }

    fn copy(&self) -> Option<Box<dyn Element>> {
        let offer = &self.card.answer.as_ref()?.offer;
        let text = offer.text.clone();
        let (theme, key) = (self.ctx.theme, self.key("suggest-copy"));
        let copied = self.ctx.is_copied(&key);
        let button = Hoverable::new(self.ctx.mouse_state(&key), move |state| {
            let ink = if state.is_hovered() { theme.main_text() } else { theme.disabled_text() };
            let (icon, ink) = copy_glyph(copied, ink, theme);
            Container::new(render_icon(icon, ink, 13.0))
                .with_uniform_padding(4.0)
                .with_background_color(if state.is_hovered() { theme.surface_3() } else { theme.scrim(0) })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
                .finish()
        });
        let key = self.key("suggest-copy");
        let copy = move |event: &mut warpui::EventContext, _: &warpui::AppContext, _| {
            event.dispatch_typed_action(TerminalAction::CopyWithConfirmation { key: key.clone(), text: text.clone() });
        };
        Some(button.with_cursor(Cursor::PointingHand).on_click(copy).finish())
    }

    /// How it ended, where its own words don't say.
    fn outcome(&self) -> Option<Box<dyn Element>> {
        let theme = self.ctx.theme;
        let card = self.card;
        let said = match &card.stage {
            _ if card.work.undo == Undo::Done => Some((
                translate("terminal.suggest.undone", "Changes undone"),
                translate("terminal.suggest.put-back", "The files are as they were before."),
            )),
            Stage::Trouble(why) => Some((translate("terminal.suggest.no-answer", "No answer this time"), why.clone())),
            Stage::Stopped => Some((translate("terminal.suggest.stopped", "Stopped"), String::new())),
            Stage::Writing => Some((translate("terminal.suggest.writing", "Writing the change…"), String::new())),
            _ => None,
        };
        let mut rows = Vec::new();
        if let Some((title, more)) = said {
            rows.push(self.text(title, 14.0, theme.sub_text()).finish());
            if !more.is_empty() {
                rows.push(self.text(more, 13.0, theme.sub_text()).finish());
            }
        }
        rows.extend(self.warning());
        rows.extend(self.kept_back());
        let column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(4.0);
        (!rows.is_empty()).then(|| column.with_children(rows).finish())
    }

    /// The files it changed, how it checked itself and what still runs, in
    /// one frame.
    fn did(&self) -> Option<Box<dyn Element>> {
        let theme = self.ctx.theme;
        let mut rows: Vec<Box<dyn Element>> = Vec::new();
        let pictures = self.card.pictures();
        if !pictures.is_empty() && self.card.work.undo != Undo::Done {
            rows.push(self.files(&pictures));
            if self.card.whole {
                rows.push(self.changes(&pictures, pictures.len() > 1));
            }
        }
        let padded = |row| Container::new(row).with_horizontal_padding(12.0).with_vertical_padding(8.0).finish();
        rows.extend(self.checked().map(padded));
        rows.extend(self.background().map(padded));
        if rows.is_empty() {
            return None;
        }
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (at, row) in rows.into_iter().enumerate() {
            let line = Border::top(if at == 0 { 0.0 } else { 1.0 }).with_border_color(theme.outline());
            column = column.with_child(Container::new(row).with_border(line).finish());
        }
        let frame = Container::new(column.finish())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
        Some(frame.finish())
    }

    /// "3 files changed", which opens to the lines, and what to do with it.
    fn files(&self, pictures: &[(String, Vec<super::change::Shown>)]) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let count = |kind| {
            pictures.iter().flat_map(|(_, lines)| lines.iter().flatten()).filter(|(_, each, _)| *each == kind).count()
        };
        let words = match pictures {
            [(name, _)] => name.clone(),
            _ => translate_fmt("terminal.block.files", "{count} files changed", &[("count", &pictures.len().to_string())]),
        };
        let (new, gone) = (count(Kind::New), count(Kind::Gone));
        let (ui, open) = (self.ui(), self.card.whole);
        let act = self.action(SuggestAct::Details);
        let names = Hoverable::new(self.ctx.mouse_state(&self.key("suggest-files")), move |state| {
            let ink = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
            let words = Text::new(words, ui, text_size(13.0)).with_color(theme.main_text());
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(7.0)
                .with_child(render_icon(if open { AppIcon::ChevronDown } else { AppIcon::ChevronRight }, ink, 12.0))
                .with_child(
                    Shrinkable::new(1.0, words.soft_wrap(false).with_clip(ClipConfig::ellipsis()).finish()).finish(),
                );
            for (sign, count, color) in [('+', new, theme.ui_green()), ('−', gone, theme.ui_red())] {
                if count > 0 {
                    let count = Text::new(format!("{sign}{count}"), ui, text_size(12.0)).with_color(color);
                    row = row.with_child(count.soft_wrap(false).finish());
                }
            }
            Container::new(row.finish()).with_vertical_padding(4.0).finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(act.clone()));
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0)
            .with_child(Expanded::new(1.0, names.finish()).finish());
        for (act, words) in [
            (SuggestAct::Undo, translate("terminal.suggest.undo", "Undo")),
            (SuggestAct::Do, translate("terminal.suggest.again", "Run again")),
        ] {
            if self.card.can(act) && !(act == SuggestAct::Do && self.running) {
                row = row.with_child(self.quiet(&words, act));
            }
        }
        Container::new(row.finish())
            .with_padding_left(12.0)
            .with_padding_right(6.0)
            .with_vertical_padding(4.0)
            .finish()
    }

    fn at_end(&self, buttons: Box<dyn Element>) -> Box<dyn Element> {
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_child(buttons)
            .finish()
    }
}
