//! The card's look.

use std::time::Duration;

use warpui::color::ColorU;
use warpui::elements::shimmering_text::{ShimmerConfig, ShimmeringTextElement};
use warpui::elements::{
    ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element,
    Empty, Expanded, Flex, Hoverable, MainAxisAlignment, MainAxisSize, ParentElement, ScrollbarWidth, Shrinkable, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::platform::Cursor;
use warpui::ViewHandle;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::change::{Kind, Shown};
use super::offer::{is_risky, What};
use super::spoken::Meant;
use super::work::{Undo, Wanted};
use super::{key_name, Stage, Suggestion};
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::BlockRenderContext;
use crate::terminal::view::actions::{SuggestAct, TerminalAction};
use crate::theme::{text_size, Theme};
use crate::chat::composer::ChatComposer;

/// Lines of a change that show before all of it is asked for.
pub const FEW_LINES: usize = 12;
/// The most that show in a block: the list it stands in scrolls.
const MOST_LINES: usize = 400;
/// All of a long change scrolls in this.
const TALLEST: f32 = 340.0;
/// Narrower than this, the buttons go under the card's words.
const WIDE: f32 = 640.0;
pub(super) const EDGE: f32 = 14.0;
const CODE: f32 = 13.0;

pub struct Card<'a> {
    pub card: &'a Suggestion,
    pub ctx: &'a BlockRenderContext<'a>,
    /// To ask in.
    pub field: &'a ViewHandle<ChatComposer>,
    pub scroll: ClippedScrollStateHandle,
    /// A command runs now, so another can't be started.
    pub running: bool,
    /// The turn of the block it is, once it stands among the commands.
    pub on: Option<u64>,
    /// Its keys work: only those of one card do.
    pub keys: bool,
}

impl Card<'_> {
    pub fn render(&self) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let body = match &self.card.stage {
            Stage::Ready | Stage::Trouble(_) if self.card.small => self.one_line(),
            Stage::Asking => self.asking(),
            _ if self.card.is_live() && self.card.want().is_none() => self.status(),
            _ => self.whole(),
        };
        Container::new(body)
            .with_background_color(theme.surface_1())
            .with_border(Border::top(1.0).with_border_color(theme.outline()))
            .with_horizontal_padding(EDGE)
            .with_vertical_padding(10.0)
            .finish()
    }

    /// What a click on it asks: this block's, wherever it stands.
    pub(super) fn action(&self, act: SuggestAct) -> TerminalAction {
        match self.on {
            Some(turn) => TerminalAction::SuggestOn(turn, act),
            None => TerminalAction::Suggest(act),
        }
    }

    fn keys_of(&self, act: SuggestAct) -> &'static str {
        if self.keys { key_name(act) } else { "" }
    }

    /// The mouse is over one block's button, not over every block's.
    pub(super) fn key(&self, name: &str) -> String {
        self.on.map_or_else(|| name.to_string(), |turn| format!("{name}:{turn}"))
    }

    pub(super) fn ui(&self) -> FamilyId {
        crate::fonts::ui_role(self.ctx.mono)
    }

    pub(super) fn text(&self, words: impl Into<String>, size: f32, color: ColorU) -> Text {
        Text::new(words.into(), self.ui(), text_size(size)).with_color(color)
    }

    pub(super) fn face(&self, size: f32) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        match self.card.agent {
            Some(agent) => crate::workspace::prompt_agent_image(agent, &theme, size, 1.0),
            None => render_icon(AppIcon::Agent, theme.sub_text(), size),
        }
    }

    /// The agent looked while nobody asked: one line to open what it found.
    fn one_line(&self) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let title = match self.card.work.jobs.first() {
            Some(job) => translate_fmt("terminal.suggest.still-runs", "Runs in the background: {what}", &[("what", &job.title)]),
            None if matches!(self.card.stage, Stage::Trouble(_)) => translate("terminal.suggest.no-fix", "No fix this time"),
            None => self.card.answer.as_ref().map_or("", |answer| answer.offer.title.as_str()).to_string(),
        };
        let (face, words, keys) = (self.face(16.0), title, key(key_name(SuggestAct::Do), theme.sub_text(), theme.surface_3(), self.ui()));
        let label = self.text(words, 13.0, theme.main_text()).soft_wrap(false).finish();
        let chip = Hoverable::new(self.ctx.mouse_state(&self.key("suggest-open")), move |state| {
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(face)
                    .with_child(Shrinkable::new(1.0, label).finish())
                    .with_child(keys)
                    .finish(),
            )
            .with_background_color(if state.is_hovered() { theme.surface_3() } else { theme.surface_2() })
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(10.0)
            .with_padding_right(7.0)
            .with_vertical_padding(6.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(|event, _, _| event.dispatch_typed_action(TerminalAction::Suggest(SuggestAct::Do)));
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_spacing(8.0)
            .with_child(Shrinkable::new(1.0, chip.finish()).finish())
            .with_child(self.icon(AppIcon::XClose, &translate("terminal.suggest.dismiss", "Dismiss"), SuggestAct::Close))
            .finish()
    }

    /// Only the field, with who is asked.
    fn asking(&self) -> Box<dyn Element> {
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            // Beside its last line, however many there are.
            .with_cross_axis_alignment(CrossAxisAlignment::End)
            .with_spacing(8.0)
            .with_child(Container::new(self.face(16.0)).with_padding_bottom(12.0).finish())
            .with_child(Expanded::new(1.0, self.reply()).finish())
            .with_child(
                Container::new(self.icon(AppIcon::XClose, &translate("terminal.suggest.close", "Close"), SuggestAct::Close))
                    .with_padding_bottom(8.0)
                    .finish(),
            )
            .finish()
    }

    /// What it is at, while all it says and does shows among the commands.
    fn status(&self) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let team = self.card.crews.iter().find(|crew| crew.running).filter(|_| self.card.stage == Stage::Ready);
        let doing = match team {
            Some(crew) => {
                let words = format!("{} · {}", translate("chat.crew.team", "Team"), crate::chat::tab::crew::far(crew));
                self.text(words, 13.0, theme.sub_text()).soft_wrap(false).finish()
            }
            None => self.doing(),
        };
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(self.face(14.0))
            .with_child(Expanded::new(1.0, doing).finish())
            .with_child(self.buttons());
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(row.finish());
        if self.card.can(SuggestAct::Send) {
            column = column.with_child(self.reply());
        }
        column.finish()
    }

    fn doing(&self) -> Box<dyn Element> {
        let (theme, card) = (self.ctx.theme, self.card);
        let agent = [("agent", card.agent.map_or("", |agent| agent.label()))];
        let began = !card.work.steps.is_empty() || !card.work.said.is_empty();
        let doing = match (card.work.now(), &card.words) {
            (Some(step), _) => super::card_work::doing(step),
            (None, _) if began => translate_fmt("terminal.suggest.goes-on", "{agent} is working on it…", &agent),
            (None, Some(_)) => translate_fmt("terminal.suggest.thinking", "{agent} is looking into it…", &agent),
            (None, None) => translate("terminal.suggest.fixing", "Looking for a fix…"),
        };
        ShimmeringTextElement::new(
            crate::chat::layout::first_line(&doing, 120),
            self.ui(),
            text_size(13.0),
            theme.sub_text(),
            theme.main_text(),
            ShimmerConfig { period: Duration::from_millis(1600), shimmer_radius: 5, padding: 6 },
            self.ctx.shimmer_state("suggest-looking"),
        )
        .finish()
    }

    fn whole(&self) -> Box<dyn Element> {
        let wide = self.ctx.content_width_px >= WIDE;
        let mut head = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(10.0)
            .with_child(Container::new(self.face(16.0)).with_padding_top(5.0).finish())
            .with_child(Expanded::new(1.0, Container::new(self.words()).with_padding_top(4.0).finish()).finish());
        let buttons = self.buttons();
        let mut under = None;
        let few = matches!(self.card.stage, Stage::Looking | Stage::Writing) && self.card.want().is_none();
        match wide || few {
            true => head = head.with_child(buttons),
            false => under = Some(buttons),
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(10.0)
            .with_child(head.finish());
        if let Some(what) = self.what() {
            column = column.with_child(what);
        }
        column = column.with_children(self.permits());
        if !self.card.is_live() {
            for more in [self.checked(), self.background(), self.beside()].into_iter().flatten() {
                column = column.with_child(more);
            }
        }
        if let Some(buttons) = under {
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::End)
                .with_child(buttons);
            column = column.with_child(row.finish());
        }
        if self.card.can(SuggestAct::Send) {
            column = column.with_child(self.reply());
        }
        column.finish()
    }

    /// The line at the top, and what there is to say under it.
    fn words(&self) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let card = self.card;
        let name = card.agent.map_or("", |agent| agent.label());
        let offer = card.answer.as_ref().map(|answer| &answer.offer);
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Start).with_spacing(3.0);
        let mut dim = Vec::new();
        let title = match &card.stage {
            Stage::Ready | Stage::Stopped | Stage::Trouble(_) if card.work.undo == Undo::Done => {
                Some(translate("terminal.suggest.undone", "Changes undone"))
            }
            Stage::Looking if card.want().is_some() => card.want().map(|want| self.wanted(want, name)),
            Stage::Looking => {
                column = column.with_child(self.doing());
                None
            }
            Stage::Writing => Some(translate("terminal.suggest.writing", "Writing the change…")),
            Stage::Written => {
                let names: Vec<_> = card.changes().iter().map(|change| change.name.as_str()).collect();
                Some(translate_fmt("terminal.suggest.written", "Changed {files}", &[("files", &names.join(", "))]))
            }
            Stage::Stopped => Some(translate("terminal.suggest.stopped", "Stopped")),
            Stage::Trouble(why) => {
                dim.push(why.clone());
                Some(match card.words.is_none() && card.block.is_some() {
                    true => translate("terminal.suggest.no-fix", "No fix this time"),
                    false => translate("terminal.suggest.no-answer", "No answer this time"),
                })
            }
            Stage::Ready | Stage::Asking => {
                column = column.with_children(offer.filter(|offer| !offer.text.is_empty()).map(|offer| self.prose(&offer.text, 0)));
                None
            }
        };
        if card.work.undo == Undo::Done {
            dim = vec![translate("terminal.suggest.put-back", "The files are as they were before.")];
        }
        if let Some(title) = title {
            let title = self.text(title, 14.0, theme.main_text()).with_style(Properties { weight: Weight::Medium, ..Default::default() });
            column = column.with_child(title.finish());
        }
        for words in dim {
            column = column.with_child(self.text(words, 13.0, theme.sub_text()).finish());
        }
        column = column.with_children(self.warning());
        if card.stage == Stage::Ready {
            column = column.with_children(self.kept_back());
        }
        column.finish()
    }

    /// Said beside a command that may not be put right again.
    pub(super) fn warning(&self) -> Option<Box<dyn Element>> {
        let command = match self.card.want().map(|want| &want.what) {
            Some(Wanted::Run { command, .. }) => Some(command.as_str()),
            _ => self.card.command(),
        };
        command.filter(|command| is_risky(command)).map(|_| {
            let warning = translate("terminal.suggest.risky", "This can delete or overwrite things for good. Read it first.");
            self.text(warning, 13.0, self.ctx.theme.ui_yellow()).finish()
        })
    }

    /// How many secrets the agent wasn't told.
    pub(super) fn kept_back(&self) -> Option<Box<dyn Element>> {
        let theme = self.ctx.theme;
        let name = self.card.agent.map_or("", |agent| agent.label());
        let hidden = self.card.answer.as_ref().map(|answer| answer.hidden).filter(|hidden| *hidden > 0)?;
        let kept = match hidden {
            1 => translate_fmt("agent.helper.hid-one", "Hid 1 secret from {agent}", &[("agent", name)]),
            _ => translate_fmt(
                "agent.helper.hid-many",
                "Hid {count} secrets from {agent}",
                &[("count", &hidden.to_string()), ("agent", name)],
            ),
        };
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(render_icon(AppIcon::Lock, theme.disabled_text(), 11.0))
            .with_child(self.text(kept, 12.0, theme.disabled_text()).finish());
        Some(row.finish())
    }

    /// The command, or the change.
    pub(super) fn what(&self) -> Option<Box<dyn Element>> {
        let theme = self.ctx.theme;
        let code = |command: &str| {
            let command = Text::new(command.to_string(), self.ctx.mono, text_size(CODE)).with_color(theme.main_text());
            Container::new(command.finish()).with_horizontal_padding(12.0).with_vertical_padding(9.0).finish()
        };
        let pictures = self.card.pictures();
        let offered = self.card.answer.as_ref().map(|answer| &answer.offer.what);
        let inside = match (&self.card.stage, self.card.want().map(|want| &want.what), offered) {
            (_, Some(Wanted::Run { command, .. }), _) => code(command),
            (_, Some(Wanted::Change(_)), _) if !pictures.is_empty() => self.changes(&pictures, true),
            (_, Some(_), _) | (Stage::Looking | Stage::Asking, ..) => return None,
            (_, None, Some(What::Run(command))) if pictures.is_empty() && self.card.stage == Stage::Ready => code(command),
            _ if !pictures.is_empty() && self.card.work.undo != Undo::Done => match (self.card.command(), self.card.works) {
                (Some(command), true) => Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_child(self.changes(&pictures, true))
                    .with_child(
                        Container::new(code(command)).with_border(Border::top(1.0).with_border_color(theme.outline())).finish(),
                    )
                    .finish(),
                _ => self.changes(&pictures, true),
            },
            _ => return None,
        };
        let boxed = Container::new(inside)
            .with_background_color(theme.content_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
        Some(boxed.finish())
    }

    pub(super) fn changes(&self, changes: &[(String, Vec<Shown>)], named: bool) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let whole = self.card.whole;
        let mut left = match whole {
            true if self.on.is_some() => MOST_LINES,
            true => usize::MAX,
            false => FEW_LINES,
        };
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (at, (file, lines)) in changes.iter().enumerate() {
            let count = |kind| lines.iter().flatten().filter(|(_, each, _)| *each == kind).count();
            let mut name = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Shrinkable::new(1.0, self.text(file.clone(), 12.5, theme.main_text()).soft_wrap(false).finish()).finish());
            for (kind, sign, color) in [(Kind::New, '+', theme.ui_green()), (Kind::Gone, '−', theme.ui_red())] {
                if count(kind) > 0 {
                    name = name.with_child(self.text(format!("{sign}{}", count(kind)), 12.0, color).finish());
                }
            }
            let mut head = Container::new(name.finish()).with_horizontal_padding(12.0).with_vertical_padding(6.0);
            if at > 0 {
                head = head.with_border(Border::top(1.0).with_border_color(theme.outline()));
            }
            if named {
                column = column.with_child(head.finish());
            }
            let widest = lines.iter().flatten().map(|(number, ..)| number.to_string().len()).max().unwrap_or(1);
            for line in lines.iter().take(left) {
                column = column.with_child(self.line(line.clone(), widest));
                left = left.saturating_sub(1);
            }
        }
        let all: usize = changes.iter().map(|(_, lines)| lines.len()).sum();
        if !whole && all > FEW_LINES {
            column = column.with_child(self.rest(all - FEW_LINES));
        }
        let column = Container::new(column.finish()).with_padding_bottom(5.0).finish();
        if self.on.is_some() || !(whole && self.card.is_long()) {
            return column;
        }
        let scroll = ClippedScrollable::vertical(
            self.scroll.clone(),
            column,
            ScrollbarWidth::Auto,
            theme.disabled_text().into(),
            theme.sub_text().into(),
            theme.content_background().into(),
        );
        ConstrainedBox::new(scroll.with_overlayed_scrollbar().finish()).with_max_height(TALLEST).finish()
    }

    /// How much of the change isn't on the screen; opens it.
    fn rest(&self, more: usize) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let words = match more {
            1 => translate("terminal.suggest.more-line", "1 more line"),
            _ => translate_fmt("terminal.suggest.more-lines", "{count} more lines", &[("count", &more.to_string())]),
        };
        let ui = self.ui();
        let action = self.action(SuggestAct::Details);
        Hoverable::new(self.ctx.mouse_state(&self.key("suggest-rest")), move |state| {
            let ink = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
            let words = Text::new(words, ui, text_size(12.5)).with_color(ink).soft_wrap(false);
            Container::new(words.finish()).with_horizontal_padding(12.0).with_padding_top(5.0).with_padding_bottom(2.0).finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(action.clone()))
        .finish()
    }

    fn line(&self, line: super::change::Shown, widest: usize) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let code = |words: String, color| {
            Text::new(words, self.ctx.mono, text_size(CODE)).with_color(color).soft_wrap(false).finish()
        };
        let Some((number, kind, words)) = line else {
            let dots = code(format!("{:>widest$}", "⋯"), theme.disabled_text());
            return Container::new(dots).with_horizontal_padding(12.0).finish();
        };
        let tint = |color: ColorU| ColorU::new(color.r, color.g, color.b, 30);
        let (sign, ground) = match kind {
            Kind::Same => (' ', None),
            Kind::Gone => ('−', Some(tint(theme.ui_red()))),
            Kind::New => ('+', Some(tint(theme.ui_green()))),
        };
        let color = if kind == Kind::Same { theme.sub_text() } else { theme.main_text() };
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(code(format!("{number:>widest$} {sign} "), theme.disabled_text()))
            .with_child(Shrinkable::new(1.0, code(words.replace('\t', "    "), color)).finish());
        let row = Container::new(row.finish()).with_horizontal_padding(12.0).with_vertical_padding(1.0);
        match ground {
            Some(ground) => row.with_background_color(ground).finish(),
            None => row.finish(),
        }
    }

    pub(super) fn buttons(&self) -> Box<dyn Element> {
        let card = self.card;
        let edits = !card.changes().is_empty();
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0);
        let want = card.want();
        let close = match card.stage {
            _ if want.is_some_and(|want| want.allow.is_none()) => translate("terminal.suggest.skip", "Skip"),
            _ if want.is_some() => translate("terminal.suggest.refuse", "Don’t allow"),
            Stage::Looking => translate("terminal.suggest.stop", "Stop"),
            _ if card.leads() => translate("terminal.block.hide", "Hide"),
            Stage::Written => translate("terminal.suggest.done", "Done"),
            _ => translate("terminal.suggest.dismiss", "Dismiss"),
        };
        // A block is history: it stays.
        if card.stage != Stage::Writing && self.on.is_none() {
            row = row.with_child(self.quiet(&close, SuggestAct::Close));
        }
        if card.can(SuggestAct::Undo) {
            row = row.with_child(self.quiet(&translate("terminal.suggest.undo", "Undo"), SuggestAct::Undo));
        }
        if card.can(SuggestAct::Edit) {
            row = row.with_child(self.quiet(&translate("terminal.suggest.edit", "Edit"), SuggestAct::Edit));
        }
        // Among the commands its files open by themselves.
        if card.can(SuggestAct::Details) && !(card.is_live() && want.is_none()) {
            let label = match card.whole {
                true => translate("terminal.suggest.less", "Show less"),
                false => translate("terminal.suggest.details", "Show all"),
            };
            row = row.with_child(self.quiet(&label, SuggestAct::Details));
        }
        row = row.with_children(self.settings());
        if card.can(SuggestAct::Do) {
            let label = match card.stage {
                _ if want.is_some_and(|want| want.allow.is_none()) => translate("terminal.suggest.done", "Done"),
                _ if want.is_some() => translate("terminal.suggest.allow", "Allow"),
                Stage::Ready if card.command().is_none() && card.runs_again() => translate("terminal.suggest.again", "Run again"),
                Stage::Written => translate("terminal.suggest.again", "Run again"),
                Stage::Trouble(_) => translate("terminal.suggest.retry", "Try again"),
                _ if edits => translate("terminal.suggest.accept", "Accept"),
                _ => translate("terminal.suggest.run", "Run"),
            };
            row = row.with_child(Container::new(self.strong(&label)).with_padding_left(4.0).finish());
        }
        row.finish()
    }

    pub(super) fn quiet(&self, label: &str, act: SuggestAct) -> Box<dyn Element> {
        let (theme, ui, label) = (self.ctx.theme, self.ui(), label.to_string());
        let (action, keys) = (self.action(act), self.keys_of(act));
        let look = Hoverable::new(self.ctx.mouse_state(&self.key(&format!("suggest-{act:?}"))), move |state| {
            let (ink, ground) = match state.is_hovered() {
                true => (theme.main_text(), theme.surface_3()),
                false => (theme.sub_text(), theme.scrim(0)),
            };
            button(&label, keys, ui, ink, theme.disabled_text(), ground, theme.surface_2())
        });
        look.with_cursor(Cursor::PointingHand)
            .on_click(move |event, _, _| event.dispatch_typed_action(action.clone()))
            .finish()
    }

    fn strong(&self, label: &str) -> Box<dyn Element> {
        let (theme, ui, label) = (self.ctx.theme, self.ui(), label.to_string());
        let starts = self.card.command().is_some()
            || self.card.stage == Stage::Written
            || (self.card.stage == Stage::Ready && self.card.changes().is_empty());
        let (action, keys) = (self.action(SuggestAct::Do), self.keys_of(SuggestAct::Do));
        if self.running && starts {
            let dim = theme.disabled_text();
            return button(&label, keys, ui, dim, dim, theme.surface_2(), theme.surface_3());
        }
        Hoverable::new(self.ctx.mouse_state(&self.key("suggest-do")), move |state| {
            let ground = if state.is_hovered() { theme.solid_button_hover() } else { theme.solid_button_background() };
            let ink = theme.solid_button_text();
            let shade = ColorU::new(ink.r, ink.g, ink.b, 38);
            button(&label, keys, ui, ink, ink, ground, shade)
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(action.clone()))
        .finish()
    }

    /// The box to write in, there at any time.
    fn reply(&self) -> Box<dyn Element> {
        ChildView::new(self.field).finish()
    }

    /// Nobody can be asked yet: where that is put right.
    fn settings(&self) -> Option<Box<dyn Element>> {
        let nobody = matches!(self.card.stage, Stage::Trouble(_)) && self.card.words.is_none() && self.card.block.is_none();
        let (theme, ui) = (self.ctx.theme, self.ui());
        nobody.then(|| {
            let label = translate("terminal.suggest.open-settings", "Open settings");
            Hoverable::new(self.ctx.mouse_state(&self.key("suggest-settings")), move |state| {
                let ground = if state.is_hovered() { theme.surface_3() } else { theme.surface_2() };
                button(&label, "", ui, theme.main_text(), theme.disabled_text(), ground, ground)
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(|event, _, _| {
                event.dispatch_typed_action(crate::workspace::WorkspaceAction::OpenSettingsSection(
                    crate::settings::SettingsSection::AgentGeneral,
                ));
            })
            .finish()
        })
    }

    pub(super) fn icon(&self, icon: AppIcon, name: &str, act: SuggestAct) -> Box<dyn Element> {
        let (theme, ui, name) = (self.ctx.theme, self.ui(), name.to_string());
        let action = self.action(act);
        Hoverable::new(self.ctx.mouse_state(&self.key(&format!("suggest-icon-{act:?}"))), move |state| {
            let ink = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
            let look = Container::new(render_icon(icon, ink, 14.0))
                .with_uniform_padding(5.0)
                .with_background_color(if state.is_hovered() { theme.surface_3() } else { theme.scrim(0) })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .finish();
            crate::workspace::ide_chrome::tooltip_above(look, state.is_hovered(), name, &theme, ui)
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(action.clone()))
        .finish()
    }
}

/// A key as it is written on a button.
fn key(name: &str, ink: ColorU, ground: ColorU, ui: FamilyId) -> Box<dyn Element> {
    if name.is_empty() {
        return Empty::new().finish();
    }
    Container::new(Text::new(name.to_string(), ui, text_size(11.0)).with_color(ink).soft_wrap(false).finish())
        .with_background_color(ground)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
        .with_horizontal_padding(5.0)
        .with_vertical_padding(1.5)
        .finish()
}

pub(super) fn button(
    label: &str,
    keys: &str,
    ui: FamilyId,
    ink: ColorU,
    key_ink: ColorU,
    ground: ColorU,
    key_ground: ColorU,
) -> Box<dyn Element> {
    let label = Text::new(label.to_string(), ui, text_size(13.0))
        .with_color(ink)
        .soft_wrap(false)
        .with_style(Properties { weight: Weight::Medium, ..Default::default() });
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(label.finish());
    if !keys.is_empty() {
        row = row.with_child(key(keys, key_ink, key_ground, ui));
    }
    Container::new(row.finish())
        .with_background_color(ground)
        .with_corner_radius(CornerRadius::with_all(crate::theme::PILL))
        .with_padding_left(10.0)
        .with_padding_right(if keys.is_empty() { 10.0 } else { 6.0 })
        .with_vertical_padding(5.0)
        .finish()
}

/// "Ask", beside the terminal's folder: the way in that shows. While a
/// sentence is typed it says who gets it, and by which key.
pub fn ask_button(agent: Option<crate::workspace::PromptAgent>, ctx: &BlockRenderContext<'_>, meant: Meant) -> Box<dyn Element> {
    let theme: Theme = ctx.theme;
    let ui = crate::fonts::ui_role(ctx.mono);
    let (words, keys) = match (meant, agent) {
        (Meant::Shell, _) | (_, None) => (translate("terminal.suggest.ask-button", "Ask"), key_name(SuggestAct::Ask)),
        (_, Some(agent)) => (
            translate_fmt("terminal.suggest.ask-agent", "Ask {agent}", &[("agent", agent.label())]),
            if meant == Meant::Agent { "⏎" } else { key_name(SuggestAct::Ask) },
        ),
    };
    Hoverable::new(ctx.mouse_state("suggest-ask"), move |state| {
        let ink = match meant {
            Meant::Agent => theme.accent_ink(),
            Meant::Shell if !state.is_hovered() => theme.sub_text(),
            _ => theme.main_text(),
        };
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        if let Some(agent) = agent {
            row = row.with_child(crate::workspace::prompt_agent_image(agent, &theme, 14.0, 1.0));
        }
        let label = Text::new(words, ui, text_size(12.5)).with_color(ink).soft_wrap(false);
        row = row.with_child(label.finish()).with_child(key(keys, theme.sub_text(), theme.surface_2(), ui));
        Container::new(row.finish())
            .with_background_color(if state.is_hovered() { theme.surface_2() } else { theme.scrim(0) })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .with_horizontal_padding(7.0)
            .with_vertical_padding(4.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(|event, _, _| event.dispatch_typed_action(TerminalAction::Suggest(SuggestAct::Ask)))
    .finish()
}
