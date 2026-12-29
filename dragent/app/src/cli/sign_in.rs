//! Dragent's own tools and commands need its account. Whoever is refused for
//! want of one is told to stop, and the app is told which conversation asked:
//! it shows the way in there (see `workspace::dragent_sign_in`).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use dragent_host::account::{asking, folder, note, STOP_HERE};
use dragent_host::outcome::{Failure, Status};

/// Why a command was refused while signed out.
pub(crate) const SIGN_IN_FIRST: &str =
    "You're not signed in to Dragent. Open Dragent and sign in, \
then run this again: the command line and the MCP server only work while you're signed in.";

/// [`SIGN_IN_FIRST`] as a structured failure.
pub(crate) fn signed_out() -> String {
    let next = match asking() {
        Some(_) => STOP_HERE.to_string(),
        None => crate::i18n::translate(
            "cli.ask-to-open-dragent-and-sign-in",
            "Ask the person to open Dragent and sign in, then run the command again.",
        ),
    };
    failure(&next).encode()
}

fn failure(next: &str) -> Failure {
    let words = crate::i18n::translate("cli.sign-in-first", SIGN_IN_FIRST);
    Failure::new(Status::NeedsAuth, "signed_out", words).next(next)
}

/// [`signed_out`], and the app shows the way in where it was asked.
pub(crate) fn refuse() -> String {
    if let Some(pane) = asking() {
        note(&folder(), pane);
    }
    signed_out()
}

/// Prefer the app's live identity. When no app answers (including older
/// versions), retain the saved-session check for offline commands.
pub(crate) fn signed_in() -> bool {
    if let Some(identity) = super::live_identity() {
        return identity["signed_in"].as_bool() == Some(true);
    }
    // Local mode: the demo identity is always signed in, with nothing saved.
    // An app that runs in it answers above. One that doesn't is signed out,
    // whatever this process makes of itself: some agents start their tools
    // without the environment that says which service this build is for.
    if crate::api::is_local_mode() && !super::instance::app_running() {
        return true;
    }
    crate::auth::has_saved_session()
        && crate::organisation_context::cached_active()
            .is_some_and(|active| active.context == dragent_paths::organisation_id())
}

/// [`signed_in`] for each worker that starts: asking takes a moment, so what
/// was just learned holds for a while.
pub(crate) fn still_signed_in() -> Result<(), String> {
    const HOLDS: Duration = Duration::from_secs(10);
    static SEEN: Mutex<Option<Instant>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if seen.is_none_or(|at| at.elapsed() > HOLDS) {
        if !signed_in() {
            return Err(signed_out());
        }
        *seen = Some(Instant::now());
    }
    Ok(())
}
