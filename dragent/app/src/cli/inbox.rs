//! The open app's side of [`super::requests`]: picks up command-line
//! requests and offers each to the windows; the first to take it does it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::{Entity, ModelContext, SingletonEntity};

use super::requests::{self, Request, Response};

const POLL: Duration = Duration::from_secs(1);
/// Nobody took a request in this long: no window is open to do it.
const UNTAKEN: Duration = Duration::from_secs(3);
/// A machine that can't be told of the sign-in holds nobody up for longer.
const TELLING: Duration = Duration::from_secs(10);

pub enum CliInboxEvent {
    /// Request `id` is waiting; take it with [`CliInbox::take`].
    Request(String),
    /// The agent in this conversation was refused: nobody is signed in.
    /// `away`: on a machine reached over SSH.
    NeedsAccount { asked: Uuid, away: bool },
    /// Somebody is now, and an agent was refused before.
    HasAccount,
}

pub struct CliInbox {
    pending: HashMap<String, (Request, Instant)>,
    /// A window is listening. Until then requests wait in the folder: an
    /// app started by `dragent open` takes them once its window is up.
    window_ready: bool,
    /// The organisation the `dragent` launchers were last written for.
    launchers_for: Option<String>,
    /// An agent was refused, and nobody signed in since.
    refused: bool,
    /// When somebody signed in, while machines are still being told.
    signed_in_at: Option<Instant>,
}

impl Entity for CliInbox {
    type Event = CliInboxEvent;
}

impl SingletonEntity for CliInbox {}

impl CliInbox {
    /// An inert inbox for native UI tests: no launchers, agent configuration,
    /// filesystem polling, or messages to a running app.
    #[cfg(test)]
    pub(crate) fn preview(_ctx: &mut ModelContext<Self>) -> Self {
        Self {
            pending: HashMap::new(),
            window_ready: false,
            launchers_for: None,
            refused: false,
            signed_in_at: None,
        }
    }

    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        ctx.spawn(Timer::after(POLL), |this, _, ctx| this.poll(ctx));
        let mut this = Self {
            pending: HashMap::new(),
            window_ready: false,
            launchers_for: None,
            refused: false,
            signed_in_at: None,
        };
        this.ensure_launchers();
        // Other agents' copy of Dragent's skill, per the user's setting.
        let outcome = super::agent_skill::sync();
        if !outcome.written.is_empty() {
            log::info!("[cli] dragent skill written to {:?}", outcome.written);
        }
        if !outcome.removed.is_empty() {
            log::info!(
                "[cli] dragent skills taken out of shared folders: {:?}",
                outcome.removed
            );
            let skills: std::collections::BTreeSet<String> = outcome
                .removed
                .iter()
                .filter_map(|path| {
                    let mut parts = path.components().rev();
                    parts.find_map(|part| {
                        let name = part.as_os_str().to_string_lossy();
                        name.starts_with("dragent").then(|| name.into_owned())
                    })
                })
                .collect();
            super::agent_skill::add_cleanup_note(&{
                let count = skills.len();
                let count_str = count.to_string();
                if count == 1 {
                    crate::i18n::translate_fmt(
                        "cli.inbox.removed-dragent-skill-one",
                        "Removed {count} Dragent skill from the shared skills folder (~/.agents/skills) that other agents read.",
                        &[("count", count_str.as_str())],
                    )
                } else {
                    crate::i18n::translate_fmt(
                        "cli.inbox.removed-dragent-skill-other",
                        "Removed {count} Dragent skills from the shared skills folder (~/.agents/skills) that other agents read.",
                        &[("count", count_str.as_str())],
                    )
                }
            });
        }
        // And the connected services' tools in their MCP settings.
        crate::integrations::agents::sync_in_background();
        this
    }

    /// `dragent` works from the first launch, in the organisation selected
    /// now: written at startup and again after a switch, pointing at this
    /// copy of the app (which may have moved or been updated).
    fn ensure_launchers(&mut self) {
        let organisation = dragent_paths::organisation_id();
        if self.launchers_for.as_deref() == Some(organisation.as_str()) {
            return;
        }
        match super::install_launchers() {
            Ok(_) => self.launchers_for = Some(organisation),
            Err(error) => log::warn!("[cli] command-line launcher: {error}"),
        }
    }

    fn poll(&mut self, ctx: &mut ModelContext<Self>) {
        self.ensure_launchers();
        let identity = Self::identity(ctx);
        self.tell_of_refused(identity.is_some(), ctx);
        if let Some((data, context)) = identity {
            Self::answer_identity_with(&data, &context);
        }
        crate::integrations::remote::refresh_if_stale();
        let folder = requests::folder();
        let untaken: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, (_, since))| since.elapsed() > UNTAKEN)
            .map(|(id, _)| id.clone())
            .collect();
        for id in untaken {
            self.pending.remove(&id);
            requests::respond(
                &folder,
                &id,
                &Response::failed(crate::i18n::translate(
                    "cli.inbox.dragent-has-no-window-open",
                    "Dragent has no window open. Open one and try again.",
                )),
            );
        }
        let claimed = if self.window_ready {
            requests::claim_all(&folder)
        } else {
            Vec::new()
        };
        for (id, request) in claimed {
            self.pending.insert(id.clone(), (request, Instant::now()));
            ctx.emit(CliInboxEvent::Request(id));
        }
        ctx.spawn(Timer::after(POLL), |this, _, ctx| this.poll(ctx));
    }

    fn tell_of_refused(&mut self, signed_in: bool, ctx: &mut ModelContext<Self>) {
        use crate::auth::{AuthManager, AuthStatus};
        let here = dragent_host::account::take(&dragent_host::account::folder());
        // Neither while a saved sign-in is still being looked at.
        let known = match AuthManager::as_ref(ctx).status() {
            _ if signed_in => Some(true),
            AuthStatus::LoggedIn(_) => Some(true),
            AuthStatus::Restoring => None,
            _ => Some(false),
        };
        let away = known.map(super::machine_account::tell).unwrap_or_default();
        if signed_in {
            if !self.refused {
                return;
            }
            // An agent that goes on before its machine knows is refused again.
            let since = *self.signed_in_at.get_or_insert_with(Instant::now);
            if super::machine_account::all_know() || since.elapsed() > TELLING {
                (self.refused, self.signed_in_at) = (false, None);
                ctx.emit(CliInboxEvent::HasAccount);
            }
            return;
        }
        self.signed_in_at = None;
        let both = here.into_iter().map(|asked| (asked, false)).chain(away.into_iter().map(|asked| (asked, true)));
        for (asked, away) in both {
            self.refused = true;
            ctx.emit(CliInboxEvent::NeedsAccount { asked, away });
        }
    }

    /// Who is signed in, and the organisation they are in.
    fn identity(ctx: &ModelContext<Self>) -> Option<(serde_json::Value, String)> {
        use crate::auth::{AuthManager, AuthStatus};
        // Local mode has no server organisation to wait for: answer as the
        // demo identity in the `local` organisation.
        if crate::api::is_local_mode() {
            return Some((crate::api::local_mode::identity_json(), dragent_paths::local_organisation_id()));
        }
        let AuthStatus::LoggedIn(user) = AuthManager::as_ref(ctx).status() else {
            // A signed-out development copy must not answer for another,
            // signed-in instance. Leave discovery to that instance.
            return None;
        };
        let organisation = crate::organisation_context::OrganisationContext::as_ref(ctx);
        let active = organisation.active().filter(|active| {
            !organisation.is_switching() && user.user_id.as_deref() == Some(active.user_id.as_str())
        })?;
        let data = serde_json::json!({
            "signed_in": true,
            "user_id": active.user_id,
            "organisation": active.name,
            "organisation_id": active.organisation_id,
            "context": active.context,
        });
        Some((data, active.context.clone()))
    }

    fn answer_identity_with(data: &serde_json::Value, context: &str) {
        for folder in [
            requests::identity_folder(),
            requests::scoped_identity_folder(context),
        ] {
            for (id, request) in requests::claim_all(&folder) {
                let response = if matches!(request, Request::Whoami) {
                    Response::with_data(data.clone())
                } else {
                    Response::failed(crate::i18n::translate(
                        "cli.inbox.only-identity-discovery-is-supported-here",
                        "Only identity discovery is supported here.",
                    ))
                };
                requests::respond(&folder, &id, &response);
            }
        }
    }

    /// A window subscribed and can take requests.
    pub fn window_ready(&mut self) {
        self.window_ready = true;
    }

    /// The request, for the window that will answer it (once).
    pub fn take(&mut self, id: &str) -> Option<Request> {
        self.pending.remove(id).map(|(request, _)| request)
    }

    pub fn respond(id: &str, response: &Response) {
        requests::respond(&requests::folder(), id, response);
    }
}
