//! Dragent's own tools need its account. When the agent was refused one, the
//! chat shows the way in, and goes on once the person signed in.

use uuid::Uuid;
use warpui::elements::Element;
use warpui::ViewContext;

use super::acts::Act;
use super::view::{now_ms, ChatTabEvent, ChatTabView};
use super::welcome::{button, card_of, Look};
use crate::i18n::translate;
use crate::workspace::PromptAgent;

/// Said by the card, in a chat and in a terminal.
pub(crate) fn words() -> (String, String) {
    (
        translate("chat.account.title", "Sign in to Dragent"),
        translate(
            "chat.account.about",
            "The agent needs your Dragent account for this, so nothing was done yet. Sign in, and it goes on by itself.",
        ),
    )
}

/// What the agent is told then.
pub(crate) fn go_on() -> String {
    translate(
        "chat.account.go-on",
        "I'm signed in to Dragent now. Go on with what I asked for.",
    )
}

pub(super) fn card(look: &Look<'_>) -> Box<dyn Element> {
    let buttons = vec![
        button(
            look,
            "account-later",
            translate("chat.account.later", "Not now"),
            false,
            Act::Account(false),
        ),
        button(
            look,
            "account",
            translate("chat.missing.sign-in", "Sign in"),
            true,
            Act::Account(true),
        ),
    ];
    let icon = crate::workspace::prompt_agent_image(PromptAgent::Dragent, &look.theme, 18.0, 1.0);
    card_of(look, icon, words(), buttons)
}

impl ChatTabView {
    /// Its agent was refused one of Dragent's tools.
    pub(crate) fn needs_account(&mut self, ctx: &mut ViewContext<Self>) {
        self.needs_account = true;
        ctx.notify();
    }

    /// The person signed in to Dragent. Whoever chose "Not now" goes on when
    /// they want to.
    pub(crate) fn has_account(&mut self, ctx: &mut ViewContext<Self>) {
        if !std::mem::take(&mut self.needs_account) {
            return;
        }
        let id = Uuid::new_v4();
        self.rows.sent(id);
        let orders = self.chat.send(id, go_on(), Vec::new(), false, now_ms());
        self.carry_out(orders);
        self.settle(ctx);
    }

    pub(super) fn act_on_account(&mut self, sign_in: bool, ctx: &mut ViewContext<Self>) {
        match sign_in {
            true => ctx.emit(ChatTabEvent::DragentSignIn),
            false => self.needs_account = false,
        }
        ctx.notify();
    }
}
