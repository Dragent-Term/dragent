//! Which agents are signed in where the chat runs: one that isn't can't be
//! picked for a chat, its sign-in opens instead. (In a terminal the agent
//! asks for it itself.)

use uuid::Uuid;
use warpui::ViewContext;

use super::link::Host;
use super::view::{in_background, ChatTabEvent, ChatTabView};
use crate::chat::composer::ComposerEvent;

/// An account of an agent: "system", or a profile's id.
pub(super) type Who = (String, String);

/// Known not to be signed in. One that can't be told isn't.
pub(super) fn is_out(host: &dyn Host, (agent, account): &Who, again: bool) -> bool {
    let known = host.lets_in(agent, Uuid::parse_str(account).ok(), again);
    known.is_some_and(|who| !who.signed_in && !who.unknown && who.error.is_none())
}

/// Whether `agent` is known not to be signed in on this computer. Waits for
/// it: background threads only.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn known_signed_out(agent: &str, account: Option<Uuid>, again: bool) -> bool {
    let account = account.map_or_else(|| "system".to_string(), |id| id.to_string());
    is_out(&super::link::LocalHost::default(), &(agent.to_string(), account), again)
}

impl ChatTabView {
    fn usual_account(&self, agent: &str) -> String {
        let usual = self.accounts.get(agent).map(|(_, account)| account.clone());
        usual.filter(|account| !account.is_empty()).unwrap_or_else(|| "system".to_string())
    }

    /// `agent`'s accounts, the one it is used with here first.
    fn accounts_of(&self, agent: &str) -> Vec<Who> {
        let usual = self.usual_account(agent);
        let accounts = self.accounts.get(agent).map(|(accounts, _)| accounts.clone()).unwrap_or_default();
        let others = accounts.into_iter().map(|account| account.id).filter(|id| *id != usual);
        std::iter::once(usual.clone()).chain(others).map(|account| (agent.to_string(), account)).collect()
    }

    /// The first account of `agent` that isn't known to be signed out.
    pub(super) fn usable_account(&self, agent: &str) -> Option<String> {
        let mut all = self.accounts_of(agent).into_iter();
        all.find(|who| !self.signed_out.contains(who)).map(|(_, account)| account)
    }

    /// The account a new chat with `agent` needs picked: its usual one is
    /// signed out and another isn't.
    pub(super) fn other_account(&self, agent: &str) -> Option<String> {
        self.usable_account(agent).filter(|account| *account != self.usual_account(agent))
    }

    /// The installed agents none of whose accounts is signed in.
    pub(super) fn signed_out_agents(&self) -> Vec<String> {
        let installed = self.installed.iter().filter(|(_, found)| **found);
        let mut out: Vec<String> = installed
            .map(|(agent, _)| agent.clone())
            .filter(|agent| self.usable_account(agent).is_none())
            .collect();
        out.sort();
        out
    }

    /// Ask the installed ones among `agents` that are switched on, each until an account of it is
    /// signed in. Answers are kept where the agents are, so this is quick the
    /// next time.
    pub(super) fn ask_signed_in(&mut self, agents: Vec<String>, ctx: &mut ViewContext<Self>) {
        for agent in agents {
            let wanted = crate::agent_offer::is_on(&agent) || agent == self.chat.agent();
            if !wanted || self.installed.get(&agent) != Some(&true) {
                continue;
            }
            let (host, all) = (self.host.clone(), self.accounts_of(&agent));
            in_background(
                ctx,
                move || {
                    let mut told = Vec::new();
                    for who in all {
                        let out = is_out(&*host, &who, false);
                        told.push((who, out));
                        if !out {
                            break;
                        }
                    }
                    told
                },
                |view, told, ctx| view.told_signed_in(told, ctx),
            );
        }
    }

    pub(super) fn told_signed_in(&mut self, told: Vec<(Who, bool)>, ctx: &mut ViewContext<Self>) {
        let before = self.signed_out.clone();
        for (who, out) in told {
            match out {
                true => self.signed_out.insert(who),
                false => self.signed_out.remove(&who),
            };
        }
        if self.signed_out != before {
            self.settle(ctx);
        }
    }

    /// `agent`, which is signed out, was picked: once it is signed in the
    /// chat goes on with it.
    pub(super) fn sign_in_first(&mut self, agent: String, ctx: &mut ViewContext<Self>) {
        self.pick_after_sign_in = Some(agent.clone());
        let Some((_, account)) = self.accounts_of(&agent).into_iter().next() else { return };
        let (host, who) = (self.host.clone(), (agent, account));
        in_background(
            ctx,
            move || {
                // The person may have signed in somewhere else meanwhile.
                let out = is_out(&*host, &who, true);
                (who, out)
            },
            |view, (who, out), ctx| match out {
                true => view.open_sign_in(who, ctx),
                false => view.told_after_sign_in(who, false, ctx),
            },
        );
    }

    /// The sign-in just made for `who` worked, or not.
    fn told_after_sign_in(&mut self, who: Who, out: bool, ctx: &mut ViewContext<Self>) {
        let agent = who.0.clone();
        self.told_signed_in(vec![(who, out)], ctx);
        if out || self.pick_after_sign_in.as_ref() != Some(&agent) {
            return;
        }
        self.pick_after_sign_in = None;
        if agent == self.chat.agent() && self.hand_over.is_none() {
            return;
        }
        let picked = match self.chat.id() {
            None => ComposerEvent::Agent(agent),
            Some(_) if self.chat.working() => return,
            Some(_) => ComposerEvent::HandOverAgent(agent),
        };
        self.from_box(picked, ctx);
    }

    /// A sign-in this tab opened is over: look whether it worked.
    pub(super) fn look_after_sign_in(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(agent) = self.pick_after_sign_in.clone() else { return };
        let Some(who) = self.accounts_of(&agent).into_iter().next() else { return };
        let host = self.host.clone();
        in_background(
            ctx,
            move || {
                let out = is_out(&*host, &who, true);
                (who, out)
            },
            |view, (who, out), ctx| view.told_after_sign_in(who, out, ctx),
        );
    }

    /// Ask the workspace to sign `who` in.
    pub(super) fn open_sign_in(&mut self, (agent, account): Who, ctx: &mut ViewContext<Self>) {
        let known = dragent_acp::chat_agent(&agent).and_then(|known| known.sign_in);
        let account = Uuid::parse_str(&account).ok();
        // It signs in to the usual account, never to a chosen one.
        let fallback = known.filter(|_| account.is_none()).map(str::to_string);
        let host = self.host.clone();
        in_background(
            ctx,
            move || {
                let command = host.sign_in(&agent, account);
                let command = command.or_else(|why| fallback.ok_or(why))?;
                let before = host.signed_in(&agent, account);
                Ok(ChatTabEvent::SignIn { agent, account, command, before })
            },
            |view, ask: Result<ChatTabEvent, String>, ctx| match ask {
                Ok(ask) => ctx.emit(ask),
                Err(why) => {
                    view.notice = Some(why);
                    ctx.notify();
                }
            },
        );
    }
}
