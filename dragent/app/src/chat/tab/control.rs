//! What the person does with the conversation itself: go back, branch,
//! find words and jump about in it.

use std::path::PathBuf;

use dragent_host::chat::{Chat, UndoFile, UndoFrom};
use uuid::Uuid;
use warpui::elements::{
    ChildAnchor, Container, CrossAxisAlignment, Element, Flex, Hoverable, MainAxisSize,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Stack, Text,
};
use warpui::geometry::vector::vec2f;
use warpui::platform::Cursor;
use warpui::{UpdateView, ViewContext, ViewHandle};
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};

use super::acts::Act;
use super::address::Address;
use super::find::{self, FindAct, Search};
use super::marks;
use super::rows::Rows;
use super::state::SEEN_ALL;
use super::view::{ChatTabEvent, ChatTabView};
use super::welcome::{mouse, Look};
use crate::chat::from_events::ChatCard;
use crate::chat::look;
use crate::chat::work_shown::WorkShown;
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;
use crate::workspace::InputEditor;

pub(super) struct Control {
    /// A branch was asked for and isn't there yet.
    branching: bool,
    pub search: Search,
    field: ViewHandle<InputEditor>,
    typed: String,
    finding: bool,
    /// The row with the match the person is at, and which of its matches.
    pub at: Option<(String, usize)>,
}

impl Control {
    pub fn new(field: ViewHandle<InputEditor>) -> Self {
        Control {
            branching: false,
            search: Search::default(),
            field,
            typed: String::new(),
            finding: false,
            at: None,
        }
    }

    /// What is looked for, as typed.
    pub fn find_text(&self) -> &str {
        &self.typed
    }

    pub fn find_field(&self) -> Option<ViewHandle<InputEditor>> {
        self.finding.then(|| self.field.clone())
    }

    pub fn set_theme(&self, theme: crate::theme::Theme, ctx: &mut ViewContext<ChatTabView>) {
        self.field.update(ctx, |field, ctx| field.set_theme(theme, ctx));
    }

    /// Words to mark in the conversation.
    pub fn marked(&self) -> Option<&Search> {
        (self.finding && !self.search.is_empty()).then_some(&self.search)
    }
}

impl ChatTabView {
    // ── Going back and branching ──

    pub(super) fn go_back(&mut self, id: &str, ctx: &mut ViewContext<Self>) {
        if let Some((chat, message)) = self.chat.going_back(id) {
            self.notice = None;
            self.link.go_back(chat, message);
        }
        self.settle(ctx);
    }

    /// Ask the host what undoing `from` would do, once.
    pub(super) fn ask_undoable(&mut self, from: UndoFrom) {
        if let Some(chat) = self.chat.id() {
            if self.chat.ask_undo(&from) {
                self.link.undoable(chat, from);
            }
        }
    }

    /// Go back to before `id`, putting the agent's files back first.
    pub(super) fn go_back_undo(&mut self, id: &str, ctx: &mut ViewContext<Self>) {
        if let Some((chat, message)) = self.chat.going_back(id) {
            self.notice = None;
            let from = UndoFrom::Message { id: message.id };
            self.link.undo_then_go_back(chat, from, message);
        }
        self.settle(ctx);
    }

    /// Say your message `id` in a new chat instead of going back here.
    fn say_afresh_of(&mut self, id: &str) -> Option<ChatTabEvent> {
        let agent = self.chat.agent().to_string();
        let (_, message) = self.chat.going_back(id)?;
        Some(ChatTabEvent::NewChatSaying { agent, text: message.text, files: message.files })
    }

    pub(super) fn say_afresh(&mut self, id: &str, ctx: &mut ViewContext<Self>) {
        if let Some(event) = self.say_afresh_of(id) {
            ctx.emit(event);
        }
        self.settle(ctx);
    }

    /// Put a message taken back into the box, to be edited and sent again.
    pub fn went_back(
        &mut self,
        text: &str,
        files: Vec<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.message_box
            .update(ctx, |message_box, ctx| message_box.take_back(text, files, ctx));
    }

    pub(super) fn branch(&mut self, turn: u64) {
        if let Some(chat) = self.chat.id() {
            if !std::mem::replace(&mut self.control.branching, true) {
                self.link.branch(chat, turn);
            }
        }
    }

    pub(super) fn branched(&mut self, made: Result<Chat, String>, ctx: &mut ViewContext<Self>) {
        self.control.branching = false;
        match made {
            Ok(chat) => ctx.emit(ChatTabEvent::OpenChat(Address {
                chat: Some(chat.id),
                agent: chat.agent,
                reading: None,
                seen: SEEN_ALL,
            }, None)),
            Err(why) => self.notice = Some(why),
        }
    }

    // ── Finding ──

    pub(super) fn find(&mut self, act: FindAct, ctx: &mut ViewContext<Self>) {
        match act {
            FindAct::Open if self.chat.is_new() || !self.chat.loaded() => return,
            FindAct::Open => {
                self.control.finding = true;
                // Words in hidden work are found too.
                self.chat.show_work(Some(WorkShown::All));
                self.rows.sync(&self.chat, &self.tell);
                let field = self.control.field.clone();
                ctx.focus(&field);
                field.update(ctx, |field, ctx| field.select_all(ctx));
                self.search_again(ctx);
            }
            FindAct::Step(by) => {
                self.control.search.step(by);
                self.show_match(ctx);
            }
            FindAct::Close => {
                self.control.finding = false;
                self.control.at = None;
                self.chat.show_work(None);
                self.rows.sync(&self.chat, &self.tell);
                self.focus_box(ctx);
            }
        }
        self.rows.redraw();
        ctx.notify();
    }

    /// Another conversation is shown: nothing is looked for in it yet.
    pub(super) fn leave_find(&mut self, ctx: &mut ViewContext<Self>) {
        if self.control.finding {
            self.find(FindAct::Close, ctx);
        }
        self.highlight.forget();
    }

    pub(super) fn look_for(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
        self.control.typed = words.to_string();
        self.control.search.set_query(words);
        self.search_again(ctx);
        self.rows.redraw();
        ctx.notify();
    }

    /// The conversation or the words changed: look again, and in what came
    /// before it too.
    pub(super) fn search_again(&mut self, ctx: &mut ViewContext<Self>) {
        if self.control.marked().is_none() {
            return;
        }
        let had = self.control.search.at().cloned();
        self.control.search.read(self.chat.shown());
        if self.control.search.at().is_none() {
            self.control.search.step(1);
        }
        if self.control.search.at() != had.as_ref() {
            self.show_match(ctx);
        }
        if self.chat.has_earlier() && self.chat.trouble().is_none() && self.chat.viewing().is_none() {
            self.tell.act(Act::Earlier);
        }
    }

    /// Go to where quoted words are from: the file's lines, or the message
    /// that says them.
    pub(super) fn go_to_quote(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
        if let Some(comment) = crate::chat::line_comment::LineComment::read(words) {
            let line = comment.lines.filter(|_| !comment.removed).map(|(first, _)| first as u32);
            return self.open_file_at(comment.path.into(), line, ctx);
        }
        // Markdown is drawn apart, so one whole line is looked for.
        let answer = crate::chat::composer::answers::read(words);
        let (quoted, _) = crate::chat::composer::quotes::commented(words);
        let quoted = answer.as_ref().map_or(quoted, |answer| &answer.question);
        let line = quoted.lines().max_by_key(|line| line.chars().count()).unwrap_or_default();
        let line: String = line.trim().chars().take(120).collect();
        let mut search = super::find::Search::default();
        search.set_query(&line);
        search.read(self.chat.shown());
        if search.step(1).is_none() {
            self.notice = Some(crate::i18n::translate(
                "chat.quote.not-found",
                "Those words aren't in the part of this chat that's open.",
            ));
            return;
        }
        // The find bar's own search stays as it was.
        let kept = (std::mem::replace(&mut self.control.search, search), self.control.at.take());
        self.show_match(ctx);
        (self.control.search, self.control.at) = kept;
    }

    fn show_match(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(hit) = self.control.search.at().cloned() else {
            self.control.at = None;
            return;
        };
        self.chat.reveal(&hit.line);
        self.rows.sync(&self.chat, &self.tell);
        let columns = self.rows.columns();
        let search = &self.control.search;
        let parts = self.rows.of_line(&hit.line);
        let (row, nth, over) = search
            .row_of(&parts, hit.nth, columns)
            .unwrap_or_else(|| (hit.line.clone(), hit.nth, search.lines_over(&hit.line, hit.nth, columns)));
        // Far down a long row, the row's top is above the view.
        let down = Rows::down(over);
        self.rows.show_row(&row, if down > 200.0 { 140.0 - down } else { 90.0 });
        self.control.at = Some((row, nth));
        ctx.notify();
    }

    /// One moment of `stage` of the speed test (`ui_preview/chat_speed.rs`).
    pub(crate) fn speed_step(&mut self, stage: &str, step: u32, ctx: &mut ViewContext<Self>) {
        match stage {
            "typing" => self.act(Act::Typed(if step % 6 == 5 { " " } else { "a" }.into()), ctx),
            "scrolling" => {
                self.rows.scroll_by(if step < 180 { -40.0 } else { 40.0 });
                self.act(Act::Scrolled, ctx);
            }
            _ => {}
        }
    }

    /// For the interface previews: the find bar open, or asked to go back.
    pub(crate) fn preview_controls(&mut self, state: &str, ctx: &mut ViewContext<Self>) {
        const FIRST: u128 = 1;
        // These change what the chat says, so it has to be there.
        let needs_chat = matches!(state, "hand_over" | "handed_over_open" | "compact_first" | "comment" | "commented" | "reading" | "turn_diff" | "jobs");
        if needs_chat && (!self.chat.loaded() || self.chat.chat().is_none()) {
            let state = state.to_string();
            let soon = warpui::r#async::Timer::after(std::time::Duration::from_millis(20));
            ctx.spawn(soon, move |view, _, ctx| view.preview_controls(&state, ctx));
            return;
        }
        match state {
            "highlight" => {
                self.preview_highlight("the sidebar", vec2f(130.0, 170.0), vec2f(480.0, 170.0));
                self.quote("Step 3 now opens the sidebar before pointing at it", ctx);
            }
            "find" => {
                self.control.finding = true;
                let field = self.control.field.clone();
                field.update(ctx, |field, ctx| field.set_text("tour", ctx));
                self.look_for("tour", ctx);
            }
            #[cfg(not(target_family = "wasm"))]
            "reading" => self.preview_reading("sidebar", ctx),
            "reply_menu" => self.open_menu(super::menu::MenuOn::Reply(String::new()), vec2f(520.0, 330.0), ctx),
            "turn_diff" => {
                let turn = self.chat.conversation().ended_turn();
                self.chat.toggle(format!("turn-diff:{turn}:src/tour/tour.ts"));
                self.rows.sync(&self.chat, &self.tell);
            }
            "jobs" => {
                self.chat.toggle("pinned:jobs".into());
                self.chat.toggle(super::job_output::key("b1"));
                ctx.notify();
            }
            "menu" => {
                let on = super::menu::MenuOn::Picture("/work/acme-app/docs/tour.png".into());
                self.open_menu(on, vec2f(560.0, 360.0), ctx);
            }
            "work_done" => self.chat.show_work(Some(WorkShown::HideDone)),
            "work_answers" => self.chat.show_work(Some(WorkShown::AnswersOnly)),
            "asks_picked" => {
                use dragent_viewer::terminal::render::cards::choices::Pick;
                let page = "What should the page show?";
                for (question, answer, many) in [
                    ("Which vibe fits you best?", "Vibe and playful", false),
                    (page, "Selected work", true),
                    (page, "Writing", true),
                ] {
                    let pick = Pick { question: question.into(), answer: answer.into(), many };
                    self.row_action(crate::chat::actions::ChatAction::PickAnswer(pick), ctx);
                }
            }
            "comment" | "commented" => self.preview_comment(state == "comment", ctx),
            "inside" => {
                self.chat.view_agent(Some("a1".into()));
                self.rows.sync(&self.chat, &self.tell);
            }
            "agents" => self.chat.toggle("pinned:tasks".into()),
            "go_back" => {
                let id = uuid::Uuid::from_u128(FIRST).to_string();
                self.chat.toggle(crate::chat::message::asking_key(&id));
            }
            "hand_over" => {
                self.next_agent("codex".into(), ctx);
                self.settle(ctx);
            }
            "handed_over_open" => {
                let line = self.chat.lines().into_iter().find_map(|line| match line {
                    crate::chat::layout::Line::Card { card: ChatCard::HandedOver { key, .. }, .. } => Some(key),
                    _ => None,
                });
                line.into_iter().for_each(|key| self.chat.toggle(key));
                self.settle(ctx);
            }
            "compact_first" => {
                self.preview_idle();
                self.settle(ctx);
            }
            "hand_over_limit" => {
                for agent in ["codex", "opencode"] {
                    self.installed.insert(agent.to_string(), true);
                }
                self.settle(ctx);
            }
            "undo_question" => {
                let id = uuid::Uuid::from_u128(FIRST);
                self.chat.undo_heard(
                    UndoFrom::Message { id },
                    Ok(vec![
                        UndoFile { path: "src/tour/tour.ts".into(), changed_since: false },
                        UndoFile { path: "src/tour/tour-anchor.ts".into(), changed_since: true },
                    ]),
                );
                self.chat.toggle(crate::chat::message::asking_key(&id.to_string()));
            }
            "undo_card" => {
                self.chat.undo_heard(
                    UndoFrom::Turn { turn: 1 },
                    Ok(vec![
                        UndoFile { path: "src/tour/tour.ts".into(), changed_since: false },
                        UndoFile { path: "src/tour/tour-anchor.ts".into(), changed_since: false },
                    ]),
                );
                self.chat.toggle("undo:confirm:1".into());
            }
            _ => {}
        }
    }

    // ── Drawing ──

    /// The conversation with the find bar, the marks and the highlight bar over it.
    pub(super) fn with_controls(&self, body: Box<dyn Element>, look: &Look<'_>) -> Box<dyn Element> {
        let mut stack = Stack::new().with_child(self.with_highlight_bar(body, look));
        let width = self.rows.width();
        let current = self.rows.reading_about();
        let shown = marks::shown(self.chat.shown(), current.as_deref());
        if !shown.is_empty() {
            let fit = marks::fit(look::lane(width).0);
            stack = stack.with_positioned_child(
                marks::render(look, shown, current.as_deref(), fit),
                OffsetPositioning::offset_from_parent(
                    vec2f(-fit.from_edge, 0.0),
                    ParentOffsetBounds::ParentBySize,
                    ParentAnchor::MiddleRight,
                    ChildAnchor::MiddleRight,
                ),
            );
        }
        if self.control.finding {
            let bar = find::bar(
                look,
                &self.control.search,
                &self.control.field,
                self.chat.has_earlier() && self.chat.trouble().is_none(),
            );
            stack = stack.with_positioned_child(
                bar,
                OffsetPositioning::offset_from_parent(
                    vec2f(-14.0, 10.0),
                    ParentOffsetBounds::ParentByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                ),
            );
        }
        let pages = self.chat.conversation().pages();
        let mut closed: Vec<Box<dyn Element>> = Vec::new();
        closed.extend(self.side_to_reopen(look));
        if let Some(id) = self.pages.to_reopen(pages) {
            closed.push(pages_button(look, id, pages.len()));
        }
        if !closed.is_empty() {
            stack = stack.with_positioned_child(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_spacing(6.0)
                    .with_children(closed)
                    .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(-14.0, -8.0),
                    ParentOffsetBounds::ParentByPosition,
                    ParentAnchor::BottomRight,
                    ChildAnchor::BottomRight,
                ),
            );
        }
        stack.finish()
    }
}

/// Back to the pages of this chat, beside the conversation.
fn pages_button(look: &Look<'_>, id: Uuid, count: usize) -> Box<dyn Element> {
    let label = match count {
        1 => crate::i18n::translate("chat.page.reopen-one", "Page"),
        _ => crate::i18n::translate_fmt(
            "chat.page.reopen-many",
            "{count} pages",
            &[("count", &count.to_string())],
        ),
    };
    floating(look, "pages", AppIcon::SplitHorizontal, label, Act::ReopenPage(id))
}

pub(super) fn floating(look: &Look<'_>, key: &str, icon: AppIcon, label: String, act: Act) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    Hoverable::new(mouse(look, key), move |state| {
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(icon, theme.main_text(), 12.0))
            .with_child(
                Text::new(label, ui, type_scale::small())
                .with_color(theme.main_text())
                .soft_wrap(false)
                .finish(),
            )
            .finish();
        Container::new(row)
            .with_horizontal_padding(10.0)
            .with_vertical_padding(6.0)
            .with_background_color(if state.is_hovered() {
                theme.surface_3()
            } else {
                theme.surface_2()
            })
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(90),
                offset: vec2f(0.0, 2.0),
                blur_radius: 10.0,
                spread_radius: 0.0,
            })
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_mouse_down(move |_, _, _| tell.act(act.clone()))
    .finish()
}
