//! Dragent's own `/` commands, typed or picked in the message box. Some
//! lead starts elsewhere: a new tab, a branch, the find bar. The ones still
//! being built only say so, until the lead joins them in.

use dragent_host::chat::{Access, ChatRequest};
use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::find::FindAct;
use super::view::{in_background, ChatTabEvent, ChatTabView};
use crate::chat::composer::Command;
use crate::chat::layout::Entry as LayoutEntry;

impl ChatTabView {
    /// Carry out a Dragent command from the message box.
    pub(super) fn command(&mut self, command: Command, ctx: &mut ViewContext<Self>) {
        match command {
            Command::Plan => {
                let now = self.current_access();
                if now == Access::Plan {
                    let back = self.plan_before.take().unwrap_or(Access::Full);
                    self.set_access(back.for_agent(self.chat.agent()));
                } else {
                    self.plan_before = Some(now);
                    self.set_access(Access::Plan);
                }
            }
            Command::Access(level) => {
                if level != Access::Plan {
                    self.plan_before = None;
                }
                self.set_access(level);
            }
            Command::Model(model) => self.change_model(model),
            Command::Effort(effort) => {
                let kept = (!effort.is_empty()).then(|| effort.clone());
                self.choose(move |setup| setup.effort = kept.clone());
                self.ask(self.chat.id(), |chat| ChatRequest::SetEffort {
                    chat,
                    effort,
                });
            }
            Command::Fast => match self.chat.chat().map(|chat| chat.more.clone()) {
                None => self.need_chat(),
                Some(more) if !more.can_go_fast && !more.fast => {
                    self.notice = Some(crate::i18n::translate(
                        "chat.slash.no-fast",
                        "This model has no fast mode.",
                    ));
                }
                Some(more) => {
                    let fast = !more.fast;
                    self.ask(self.chat.id(), |chat| ChatRequest::SetFast { chat, fast });
                }
            },
            Command::Snooze(words) => match words.and_then(|words| crate::chat::snooze::parse_arg(&words, crate::chat::snooze::now())) {
                Some(until_ms) => ctx.emit(ChatTabEvent::Snoozed { until_ms }),
                None => {
                    self.notice = Some(crate::i18n::translate(
                        "chat.slash.snooze-when",
                        "Say when, like 2h, tomorrow or 14:30.",
                    ));
                }
            },
            Command::Compact => match self.chat.id() {
                Some(_) => self.ask(self.chat.id(), |chat| ChatRequest::Compact { chat }),
                None => self.need_chat(),
            },
            Command::Clear => self.new_session(),
            Command::Branch => match self.chat.last_finished_turn() {
                Some(turn) => self.branch(turn),
                None => {
                    self.notice = Some(crate::i18n::translate(
                        "chat.slash.nothing-to-branch",
                        "There's nothing to branch from yet.",
                    ));
                }
            },
            Command::Side(question) => self.ask_side_question(question, ctx),
            Command::Goal(text) => self.goal_command(text, ctx),
            Command::HandOver => self.open_hand_over(ctx),
            Command::Find(words) => {
                if self.chat.is_new() || !self.chat.loaded() {
                    self.notice = Some(crate::i18n::translate(
                        "chat.slash.nothing-to-search",
                        "There's nothing to search yet.",
                    ));
                } else {
                    self.find(FindAct::Open, ctx);
                    self.look_for(&words, ctx);
                }
            }
            Command::Rename(title) => match self.chat.id() {
                Some(_) => self.ask(self.chat.id(), |chat| ChatRequest::Rename { chat, title }),
                None => self.need_chat(),
            },
            Command::Copy => match self.last_reply_text() {
                Some(text) => {
                    ctx.clipboard().write(ClipboardContent::plain_text(text));
                    self.show_toast(ctx);
                }
                None => {
                    self.notice = Some(crate::i18n::translate(
                        "chat.slash.nothing-to-copy",
                        "There's nothing to copy yet.",
                    ));
                }
            },
            Command::Export => self.whole_chat(super::whole_chat::Whole::Save, ctx),
            Command::Share => {
                #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
                self.open_share(ctx);
                #[cfg(not(all(feature = "e2ee", not(target_family = "wasm"))))]
                {
                    let _ = ctx;
                    self.notice = Some(not_ready());
                }
            }
        }
    }

    /// A fresh agent in this chat; what was said stays above.
    pub(crate) fn new_session(&mut self) {
        if self.chat.id().is_none() {
            self.notice = Some(crate::i18n::translate(
                "chat.slash.already-new",
                "This is a new session already.",
            ));
        } else if self.chat.working() {
            self.notice = Some(crate::i18n::translate(
                "chat.slash.stop-first",
                "Stop the agent first, then start a new session.",
            ));
        } else {
            self.ask(self.chat.id(), |chat| ChatRequest::NewSession { chat });
        }
    }

    /// The access in use now, for `/plan`'s way back.
    fn current_access(&self) -> Access {
        if let Some(chat) = self.chat.chat() {
            return chat.access;
        }
        self.new_access(self.chat.agent())
    }

    fn need_chat(&mut self) {
        self.notice = Some(crate::i18n::translate(
            "chat.slash.need-chat",
            "Send a message first to start the chat.",
        ));
    }

    /// The last reply's words, for `/copy`.
    fn last_reply_text(&self) -> Option<String> {
        self.chat
            .conversation()
            .rows()
            .iter()
            .rev()
            .find_map(|row| match row {
                LayoutEntry::Reply { text, .. } => Some(text.clone()),
                _ => None,
            })
    }

    /// The conversation as Markdown, saved where the person picks.
    pub(super) fn export(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.chat.chat().cloned() else {
            return self.need_chat();
        };
        let title = if chat.title.trim().is_empty() {
            crate::i18n::translate("chat.tab.title", "Agent chat")
        } else {
            chat.title.clone()
        };
        let agent = self.chat.agent_name();
        let body = crate::chat::words::whole(&title, self.chat.conversation().rows(), &agent);
        let config = warpui_core::platform::SaveFilePickerConfiguration::new()
            .with_default_filename(format!("{}.md", slug(&title)));
        ctx.open_save_file_picker(
            move |chosen, _, ctx| {
                let Some(chosen) = chosen else { return };
                in_background(
                    ctx,
                    move || std::fs::write(&chosen, &body).map_err(|error| error.to_string()),
                    |view, written, ctx| {
                        view.notice = Some(match written {
                            Ok(()) => {
                                crate::i18n::translate("chat.slash.exported", "Conversation saved.")
                            }
                            Err(why) => crate::i18n::translate_fmt(
                                "chat.slash.export-failed",
                                "Couldn't save the conversation: {why}",
                                &[("why", &why)],
                            ),
                        });
                        view.settle(ctx);
                    },
                );
            },
            config,
        );
    }

    /// Remember the agent's latest commands for this agent and folder, so a
    /// new chat's menu is not empty before its agent starts.
    pub(super) fn remember_commands(&mut self) {
        if self.choices.is_none() {
            return;
        }
        let Some(chat) = self.chat.chat().cloned() else {
            return;
        };
        if chat.more.commands.is_empty() {
            return;
        }
        let (agent, commands) = (chat.agent, chat.more.commands);
        let choices = self.choices.get_or_insert_with(Default::default);
        let setup = choices.setups.entry(agent.clone()).or_default();
        if setup.commands != commands {
            setup.commands = commands.clone();
            let folder = self.folder.clone();
            crate::bg::detach(move || super::remember::keep_commands(&folder, &agent, commands));
        }
    }

    /// The command names a message here may begin with, for its chip.
    pub(super) fn command_names(&self) -> Vec<String> {
        let here = self.chat.chat().map(|chat| &chat.more.commands);
        let setups = self.choices.as_ref().map(|choices| &choices.setups);
        let remembered = setups.and_then(|setups| Some(&setups.get(self.chat.agent())?.commands));
        let mut names: Vec<String> = Vec::new();
        let mut had = std::collections::HashSet::new();
        for command in here.into_iter().chain(remembered).flatten() {
            if had.insert(&command.name) {
                names.push(command.name.clone());
            }
        }
        names
    }
}

/// `title` as a file name stem.
fn slug(title: &str) -> String {
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "agent-chat".to_string()
    } else {
        slug.to_string()
    }
}
