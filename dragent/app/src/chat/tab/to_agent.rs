//! Writing to a subagent from its own page. No agent takes messages for its
//! subagents from outside, so the agent that has the chat passes them on;
//! the answer comes back on the subagent's page.

use dragent_host::chat::{for_subagent, Pass};
use uuid::Uuid;
use warpui::elements::{Container, Element, Text};
use warpui::{ViewContext, ViewHandle};

use super::state::agent_name;
use super::view::{now_ms, ChatTabView};
use super::welcome::Look;
use crate::chat::composer::{ChatComposer, ComposerEvent, ComposerFonts, ComposerState};
use crate::chat::layout::Entry;
use crate::chat::subagents::Subagent;
use crate::theme::{type_scale, Theme};

/// The most of a subagent's words told to an agent that never knew it.
const RETOLD: usize = 6_000;

pub(super) fn new_box(
    theme: Theme,
    fonts: ComposerFonts,
    ctx: &mut ViewContext<ChatTabView>,
) -> ViewHandle<ChatComposer> {
    let field = ctx.add_typed_action_view(move |ctx| {
        let mut field = ChatComposer::new(theme, fonts, ctx);
        // Words only: files and settings are the main conversation's.
        field.set_guest(true, ctx);
        field
    });
    ctx.subscribe_to_view(&field, |view, _, event, ctx| {
        if let ComposerEvent::Send { id, text, .. } = event {
            view.write_to_agent(*id, text, ctx);
        }
    });
    field
}

/// The start of the first and the end of the last thing said in `agent`'s
/// conversation: what it was sent for, and what it came back with.
fn retold(agent: &Subagent) -> (String, String) {
    let rows = agent.conversation().rows();
    let asked = rows.iter().find_map(|row| match row {
        Entry::You { text, .. } => Some(text.as_str()),
        _ => None,
    });
    let said = rows.iter().rev().find_map(|row| match row {
        Entry::Reply { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
        _ => None,
    });
    let cut = |text: Option<&str>| text.unwrap_or_default().trim().chars().take(RETOLD).collect();
    (cut(asked), cut(said))
}

/// What agent `next` is told, for `agent` to get `words`. `now` has the chat.
fn message(agent: &Subagent, now: &str, next: &str, words: &str) -> String {
    let title = crate::chat::subagent_view::title(agent);
    let (asked, said) = retold(agent);
    let pass = if agent.whose(now) == next {
        Pass::On
    } else {
        Pass::Anew { asked: &asked, said: &said }
    };
    for_subagent(&agent.call, &title, words, pass)
}

impl ChatTabView {
    /// Who has the chat when the next message arrives.
    fn passes_on(&self) -> &str {
        self.hand_over.as_ref().map_or(self.chat.agent(), |to| &to.agent)
    }

    pub(super) fn write_to_agent(&mut self, id: Uuid, words: &str, ctx: &mut ViewContext<Self>) {
        let Some(agent) = self.chat.viewing().filter(|_| !words.trim().is_empty()) else {
            return;
        };
        let text = message(agent, self.chat.agent(), self.passes_on(), words.trim());
        self.notice = None;
        let to = self.hand_over.clone();
        // Into the running turn when the agent takes that, else after it.
        let orders = self.chat.send_to(to, id, text, Vec::new(), self.chat.working(), now_ms());
        self.carry_out(orders);
        self.settle(ctx);
    }

    /// The box's state: nothing to pick, and nothing of the chat's.
    pub(super) fn ready_agent_box(&mut self, ctx: &mut ViewContext<Self>) {
        let state = ComposerState {
            agent: self.chat.agent().to_string(),
            asks: Some(crate::i18n::translate("chat.agents.write", "Message this subagent…")),
            live_formatting: crate::settings::AppSettings::global().chat_box.live_formatting,
            ..Default::default()
        };
        self.agent_box.update(ctx, |field, ctx| field.set_state(state, ctx));
    }

    /// Who the message goes through, under the box.
    pub(super) fn agent_box_words(&self, look: &Look<'_>, agent: &Subagent) -> Box<dyn Element> {
        let next = self.passes_on();
        let name = agent_name(next);
        let said = if agent.whose(self.chat.agent()) == next {
            crate::i18n::translate_fmt(
                "chat.agents.passes-on",
                "{name} passes it on. The answer comes here.",
                &[("name", &name)],
            )
        } else {
            crate::i18n::translate_fmt(
                "chat.agents.starts-anew",
                "{name} starts a new subagent with this one's work and your message.",
                &[("name", &name)],
            )
        };
        let line = Text::new(said, look.ui, type_scale::small())
            .with_color(look.theme.sub_text())
            .soft_wrap(true)
            .finish();
        Container::new(line).with_horizontal_padding(12.0).finish()
    }
}

#[cfg(test)]
#[path = "to_agent_tests.rs"]
mod tests;
