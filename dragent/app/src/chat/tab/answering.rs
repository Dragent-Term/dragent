//! Answering what the agent asks: its question forms, its plans, and looking
//! in on its subagents.

use dragent_host::chat::{Access, Answers, ChatRequest, FieldKind};
use uuid::Uuid;
use warpui::fonts::FamilyId;
use warpui::{ViewContext, ViewHandle};

use super::view::{in_background, now_ms, ChatTabEvent, ChatTabView};
use crate::chat::actions::ChatAction;
use crate::theme::{type_scale, Theme};
use crate::workspace::{InputEditor, InputEditorEvent, InputMode};

/// The field for the person's own words, plain or hidden.
pub(super) struct Answering {
    plain: ViewHandle<InputEditor>,
    hidden: ViewHandle<InputEditor>,
    /// The question, and which of its parts, the field was made ready for.
    ready: Option<(String, usize)>,
}

impl Answering {
    pub fn new(theme: Theme, ui: FamilyId, ctx: &mut ViewContext<ChatTabView>) -> Self {
        let mut field = |secure: bool| {
            let key = format!("chat-answer-{secure}-{:?}", ctx.view_id());
            let field = ctx.add_typed_action_view(|inner| {
                InputEditor::new_secure(
                    &crate::i18n::translate("chat.form.own-words", "Your own answer"),
                    ui,
                    type_scale::body(),
                    theme.main_text(),
                    theme.disabled_text(),
                    theme.accent,
                    theme,
                    InputMode::Plain { key },
                    inner.focus_handle(),
                    secure,
                    "",
                )
            });
            ctx.subscribe_to_view(&field, |view, _, event, ctx| {
                if let InputEditorEvent::Changed { text, .. } = event {
                    view.wrote(text, ctx);
                }
            });
            field
        };
        Answering { plain: field(false), hidden: field(true), ready: None }
    }

    pub fn set_theme(&self, theme: Theme, ctx: &mut ViewContext<ChatTabView>) {
        for field in [&self.plain, &self.hidden] {
            field.update(ctx, |field, ctx| field.set_theme(theme, ctx));
        }
    }
}

impl ChatTabView {
    /// The field the open form uses.
    pub(super) fn answer_field(&self) -> &ViewHandle<InputEditor> {
        let form = self.chat.form();
        let secret = form.and_then(|(_, form, filling)| Some(filling.field(form)?.secret));
        match secret {
            Some(true) => &self.answering.hidden,
            _ => &self.answering.plain,
        }
    }

    /// Have the field hold what was typed for the question shown now.
    pub(super) fn ready_field(&mut self, ctx: &mut ViewContext<Self>) {
        let now = self.chat.form().map(|(question, form, filling)| {
            let typing = filling
                .field(form)
                .is_some_and(|field| field.options.is_empty() && field.kind != FieldKind::YesNo);
            ((question.id.clone(), filling.at), filling.typed().to_string(), typing)
        });
        let key = now.as_ref().map(|(key, ..)| key.clone());
        if self.answering.ready == key {
            return;
        }
        let (had, moved_on) = (self.answering.ready.is_some(), now.is_none());
        let writing = [&self.answering.plain, &self.answering.hidden]
            .into_iter()
            .any(|field| field.as_ref(ctx).is_focused(ctx));
        self.answering.ready = key;
        // A secret is not kept once it was sent.
        for field in [self.answering.plain.clone(), self.answering.hidden.clone()] {
            field.update(ctx, |field, ctx| field.set_text("", ctx));
        }
        if let Some((_, typed, typing)) = now {
            let field = self.answer_field().clone();
            field.update(ctx, |field, ctx| field.set_text(&typed, ctx));
            // Between the parts of a form the keyboard stays with it.
            if had && typing && self.active() {
                ctx.focus(&field);
                return;
            }
        }
        if writing && (moved_on || had) && self.active() {
            self.focus_box(ctx);
        }
    }

    fn wrote(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
        let same = self.chat.form().is_none_or(|(_, _, filling)| filling.typed() == words);
        if !same {
            self.chat.fill(|form, filling| filling.write(form, words));
            self.rows.sync(&self.chat, &self.tell);
            ctx.notify();
        }
    }

    fn send_form(&mut self, question: &str, answers: Option<Answers>) {
        if let Some(request) = self.chat.reply(question, answers) {
            self.link.ask(request);
        }
    }

    /// On to the next question, or to the first one left out, or send it all.
    fn form_next(&mut self) {
        let Some((question, form, filling)) = self.chat.form() else { return };
        if !filling.can_go_on(form) {
            return;
        }
        if !filling.is_last(form) {
            self.chat.fill(|_, filling| filling.at += 1);
            return;
        }
        match (filling.answers(form), filling.missing(form)) {
            (Some(answers), _) => {
                let question = question.id.clone();
                self.send_form(&question, Some(answers));
            }
            (None, Some(missing)) => {
                self.chat.fill(|_, filling| filling.at = missing);
            }
            (None, None) => {}
        }
    }

    fn pick(&mut self, option: usize) {
        let settled = self.chat.fill(|form, filling| {
            let settled = filling.pick(form, option);
            // The only question is answered with the one click; the last of
            // several waits for "Send answers".
            settled && (form.fields.len() == 1 || !filling.is_last(form))
        });
        if settled == Some(true) {
            self.form_next();
        }
    }

    /// The same for someone who answers from a phone.
    pub(super) fn pick_option(&mut self, option: usize, ctx: &mut ViewContext<Self>) {
        self.pick(option);
        self.settle(ctx);
    }

    pub(super) fn next_part(&mut self, ctx: &mut ViewContext<Self>) {
        self.form_next();
        self.settle(ctx);
    }

    /// Number key `number` on the open form.
    pub(super) fn pick_number(&mut self, number: usize) -> bool {
        let open = self.chat.form().is_some();
        if open && number > 0 {
            self.pick(number - 1);
        }
        open
    }

    /// How many number keys mean something now.
    pub(super) fn number_keys(&self) -> usize {
        if self.chat.viewing().is_some() {
            return 0;
        }
        if let Some((_, form, filling)) = self.chat.form() {
            let field = filling.field(form);
            return field.map_or(0, |field| crate::chat::form::options(field).len().min(9));
        }
        (1..=9).take_while(|n| self.chat.numbered_choice(*n).is_some()).count()
    }

    /// Rows' requests that have to do with answers and subagents.
    pub(super) fn answer_action(&mut self, action: ChatAction, ctx: &mut ViewContext<Self>) {
        let chat = self.chat.id();
        match action {
            ChatAction::Pick(option) => self.pick(option),
            ChatAction::FormNext => self.form_next(),
            ChatAction::FormBack => {
                self.chat.fill(|_, filling| filling.at = filling.at.saturating_sub(1));
            }
            ChatAction::FormSkip { question } => self.send_form(&question, None),
            ChatAction::OpenPage(url) => {
                // Only what the open question really asks for.
                let asked = self.chat.form().filter(|(_, form, _)| form.url.as_ref() == Some(&url));
                if let Some(question) = asked.map(|(question, ..)| question.id.clone()) {
                    ctx.emit(ChatTabEvent::OpenLink(url));
                    self.send_form(&question, Some(Answers::new()));
                }
            }
            action @ (ChatAction::FormPickFiles(_)
            | ChatAction::FormAttach { .. }
            | ChatAction::FormPaste { .. }
            | ChatAction::FormRemoveFile { .. }) => self.form_files(action, ctx),
            ChatAction::CopyPromptLink { key, text } => match crate::chat::prompt_links::link_to(&text) {
                Some(link) => self.copy(key, link, ctx),
                None => self.notice = Some(crate::chat::composer::no_prompt_link()),
            },
            ChatAction::SavePlan(plan) => self.save_plan(plan, ctx),
            ChatAction::CarryOutPlan => {
                if self.box_state().access == Access::Plan {
                    let back = self.plan_before.take().unwrap_or(Access::Full);
                    self.set_access(back.for_agent(self.chat.agent()));
                }
                let words = crate::i18n::translate("chat.plan.go", "Carry out the plan.");
                let id = Uuid::new_v4();
                self.rows.sent(id);
                let orders = self.chat.send(id, words, Vec::new(), false, now_ms());
                self.carry_out(orders);
            }
            ChatAction::OpenAgent(call) => {
                self.chat.view_agent(Some(call));
                self.leave_find(ctx);
                // Escape comes here.
                ctx.focus_self();
            }
            ChatAction::OpenWorker { session, folder } => {
                ctx.emit(ChatTabEvent::OpenWorker(session, folder));
            }
            ChatAction::OpenTeam(team) => ctx.emit(ChatTabEvent::OpenTeam(team)),
            ChatAction::CloseAgent => {
                self.chat.view_agent(None);
                self.leave_find(ctx);
                self.focus_box(ctx);
            }
            ChatAction::StopJob(job) => {
                if let Some(chat) = chat {
                    self.link.ask(ChatRequest::StopJob { chat, job });
                }
            }
            ChatAction::SignIn(service) => self.begin_sign_in(service),
            ChatAction::HideSignIn(service) => self.hide_sign_in(service),
            _ => {}
        }
        self.settle(ctx);
    }

    fn save_plan(&mut self, plan: String, ctx: &mut ViewContext<Self>) {
        let config = warpui_core::platform::SaveFilePickerConfiguration::new()
            .with_default_filename("plan.md".to_string());
        ctx.open_save_file_picker(
            move |chosen, _, ctx| {
                let Some(chosen) = chosen else { return };
                in_background(
                    ctx,
                    move || std::fs::write(chosen, plan),
                    |view: &mut Self, saved, ctx| {
                        if let Err(error) = saved {
                            view.notice = Some(crate::i18n::translate_fmt(
                                "chat.plan.not-saved",
                                "The plan couldn’t be saved: {error}",
                                &[("error", &error.to_string())],
                            ));
                            ctx.notify();
                        }
                    },
                );
            },
            config,
        );
    }
}
