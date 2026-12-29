//! Going on with this chat in another agent, or another account of it: who was
//! picked to, from the next message on, and who a usage limit offers.

use dragent_host::chat::{ChatRequest, Successor};
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement,
    Text, Wrap,
};
use warpui::platform::Cursor;
use warpui::{UpdateView as _, ViewContext};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::acts::Act;
use super::state::agent_name;
use super::view::ChatTabView;
use super::welcome::{boxed, button, Look};
use crate::chat::actions::ChatAction;
use crate::chat::view::{ChatView, Extras};
use crate::teams::efforts::in_use;
use crate::theme::type_scale;

impl ChatTabView {
    /// Open the agent menu, for going on with another agent or account.
    pub fn open_hand_over(&mut self, ctx: &mut ViewContext<Self>) {
        if self.chat.chat().is_some() {
            self.message_box
                .update(ctx, |message_box, ctx| message_box.open_agent_menu(ctx));
        }
    }

    /// `to` goes on with this chat from the next message on.
    fn goes_next(&mut self, to: Successor, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.chat.chat().filter(|_| !self.chat.working()) else {
            return;
        };
        let holds = chat.access.kept_by(&to.agent);
        self.notice = (!holds).then(|| {
            crate::i18n::translate_fmt(
                "chat.access.never-asks",
                "{name} can't ask first: it edits files and runs commands on its own.",
                &[("name", agent_name(&to.agent).as_str())],
            )
        });
        self.hand_over = Some(to);
        ctx.notify();
    }

    pub(super) fn next_agent(&mut self, agent: String, ctx: &mut ViewContext<Self>) {
        // The one it has, picked again, takes the change back.
        let current = self.chat.chat().filter(|chat| chat.agent == agent);
        let account = current.map_or_else(|| self.account_for(&agent), |chat| chat.account.clone());
        self.goes_next(self.successor(agent, account), ctx);
    }

    pub(super) fn next_account(&mut self, account: String, ctx: &mut ViewContext<Self>) {
        let agent = self.hand_over.as_ref().map_or(self.chat.agent(), |to| &to.agent).to_string();
        self.goes_next(self.successor(agent, account), ctx);
    }

    pub(super) fn next_model(&mut self, model: String) {
        if let Some(to) = &mut self.hand_over {
            to.model = Some(model).filter(|model| !model.is_empty());
            to.effort = in_use(&to.agent, to.model.as_deref(), to.effort.as_deref());
        }
    }

    pub(super) fn next_effort(&mut self, effort: String) {
        if let Some(to) = &mut self.hand_over {
            to.effort = Some(effort).filter(|effort| !effort.is_empty());
        }
    }

    /// Hand the chat over at once: what a usage limit held goes on.
    pub(super) fn hand_over_now(&mut self, to: Successor, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.chat.id().filter(|_| !self.chat.working()) else {
            return;
        };
        // Shown as picked until the chat says it is so.
        self.hand_over = Some(to.clone());
        self.link.ask(ChatRequest::HandOver { chat, to });
        self.settle(ctx);
    }

    pub(super) fn cancel_hand_over(&mut self, ctx: &mut ViewContext<Self>) {
        self.hand_over = None;
        self.notice = None;
        self.settle(ctx);
    }

    /// Who was picked has the chat now, or had it all along.
    pub(super) fn hand_over_landed(&mut self) {
        let has_it = match (&self.hand_over, self.chat.chat()) {
            (Some(to), Some(chat)) => to.agent == chat.agent && to.account == chat.account,
            _ => return,
        };
        if has_it {
            self.hand_over = None;
            self.account = None;
        }
    }

    #[cfg(test)]
    pub(super) fn has_hand_over(&self) -> bool {
        self.hand_over.is_some()
    }

    /// `agent` under `account`, with the model and effort last picked for it.
    fn successor(&self, agent: String, account: String) -> Successor {
        let same = self.chat.chat().filter(|chat| chat.agent == agent);
        let (model, effort) = match same {
            Some(chat) => (chat.model.clone(), chat.effort.clone()),
            None => self
                .choices
                .as_ref()
                .and_then(|choices| choices.setups.get(&agent))
                .map(|setup| (setup.model.clone(), setup.effort.clone()))
                .unwrap_or_default(),
        };
        // A level it has with that model, as the box shows it.
        let effort = in_use(&agent, model.as_deref(), effort.as_deref());
        Successor { agent, account, model, effort }
    }

    /// The account a chat with `agent` starts with here. Accounts belong to
    /// one agent: the current chat's is never another agent's.
    pub(super) fn account_for(&self, agent: &str) -> String {
        let first = || self.accounts.get(agent).map(|(_, account)| account.clone());
        let chosen = self.usable_account(agent).or_else(first);
        chosen.filter(|account| !account.is_empty()).unwrap_or_else(|| "system".to_string())
    }

    /// Who could take this chat over now, two at most: another account of
    /// its agent, then other installed agents.
    pub(super) fn hand_over_offers(&self) -> Vec<(String, Successor)> {
        let Some(chat) = self.chat.chat() else {
            return Vec::new();
        };
        let current = chat.agent.clone();
        // The same agent under another account is the smallest change.
        let accounts = self.accounts.get(&current).map(|(accounts, _)| accounts.as_slice());
        let another = accounts.unwrap_or_default().iter().find(|account| {
            account.id != chat.account && !self.signed_out.contains(&(current.clone(), account.id.clone()))
        });
        let mut offers: Vec<(String, Successor)> = another
            .map(|account| {
                (account.name.clone(), self.successor(current.clone(), account.id.clone()))
            })
            .into_iter()
            .collect();
        for agent in dragent_acp::agents::AGENTS {
            if self.usable_account(agent.id).is_none() || !crate::agent_offer::is_on(agent.id) {
                continue;
            }
            if offers.len() < 2 && agent.id != current.as_str() && self.installed.get(agent.id) == Some(&true) {
                offers.push((agent_name(agent.id), self.successor(agent.id.to_string(), self.account_for(agent.id))));
            }
        }
        offers
    }

    pub(super) fn refresh_hand_over_offers(&mut self) {
        let offers = self.hand_over_offers();
        self.chat.set_hand_over_offers(offers);
        self.chat.note_goes_on();
        let accounts = self.accounts.values().flat_map(|(accounts, _)| accounts);
        // "system" is every agent's own.
        let own = self.accounts.get(self.chat.agent()).map_or(&[][..], |(accounts, _)| accounts);
        let names = accounts
            .filter(|account| account.id != "system")
            .chain(own.iter().filter(|account| account.id == "system"))
            .map(|account| (account.id.clone(), account.name.clone()))
            .collect();
        self.chat.set_account_names(names);
    }

    /// Above the box: who goes on from the next message, and the way back.
    pub(super) fn hand_over_line(&self, look: &Look<'_>) -> Option<Box<dyn Element>> {
        let to = self.hand_over.as_ref()?;
        let theme = look.theme;
        let account = self
            .accounts
            .get(&to.agent)
            .filter(|_| to.agent == self.chat.agent())
            .and_then(|(accounts, _)| accounts.iter().find(|account| account.id == to.account));
        let name = account.map_or_else(|| agent_name(&to.agent), |account| account.name.clone());
        let words = crate::i18n::translate_fmt(
            "chat.hand-over.next",
            "{agent} goes on from your next message, and is told the conversation so far.",
            &[("agent", name.as_str())],
        );
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(9.0)
            .with_child(super::agent_icon(&to.agent, &theme, 15.0))
            .with_child(
                Expanded::new(
                    1.0,
                    Text::new(words, look.ui, type_scale::body())
                        .with_color(theme.main_text())
                        .soft_wrap(true)
                        .finish(),
                )
                .finish(),
            )
            .with_child(button(
                look,
                "hand-over-cancel",
                crate::i18n::translate("chat.hand-over.cancel", "Cancel"),
                false,
                Act::HandOverCancel,
            ))
            .finish();
        Some(boxed(look, row))
    }
}

/// "Go on with …" under a usage limit, each with its agent's icon.
pub(crate) fn limit_buttons(view: &ChatView<'_>, extras: &Extras<'_>) -> Option<Box<dyn Element>> {
    let offers = extras.chat?.hand_over_offers();
    if offers.is_empty() {
        return None;
    }
    let theme = view.theme;
    let mut row = Wrap::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(8.0)
        .with_run_spacing(8.0);
    for (label, successor) in offers {
        let emit = extras.emit.clone();
        let key = format!("chat-hand-over:{}:{}", successor.agent, successor.account);
        let words = crate::i18n::translate_fmt(
            "chat.hand-over.go-on-with",
            "Go on with {agent}",
            &[("agent", label.as_str())],
        );
        let action = ChatAction::HandOver(successor.clone());
        let icon = super::agent_icon(&successor.agent, &theme, 15.0);
        row = row.with_child(Box::new(
            Hoverable::new(view.ctx.mouse_state(&key), move |state| {
                let hot = state.is_hovered();
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(7.0)
                        .with_child(icon)
                        .with_child(
                            Text::new(words.clone(), view.ui, type_scale::body())
                                .with_color(theme.main_text())
                                .soft_wrap(false)
                                .finish(),
                        )
                        .finish(),
                )
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .with_background_color(if hot {
                    theme.surface_2()
                } else {
                    theme.surface_1()
                })
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |event, _, _| emit(event, action.clone())),
        ));
    }
    Some(Container::new(row.finish()).with_padding_top(3.0).finish())
}
