//! Machines reached over SSH run their own teams and tools, and can't see
//! whether the person is signed in to Dragent. Each connected one is told
//! yes or no, never the sign-in itself, and keeps the last word while this
//! computer is away. While it is no, it says whom it refused.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use dragent_host::account::TELL;
use uuid::Uuid;

/// How often a machine is asked whom it refused, and a call that failed is
/// made again.
const AGAIN: Duration = Duration::from_secs(2);

/// A machine that knows is told again this often: another computer of the
/// person, signed out, may have told it otherwise.
const REMIND: Duration = Duration::from_secs(60);

/// What one connection to a machine was told.
struct Told {
    connection: usize,
    signed_in: Option<bool>,
    at: Instant,
    busy: bool,
    /// Its service is of an earlier Dragent, which doesn't know this.
    deaf: bool,
}

#[derive(Default)]
struct State {
    machines: HashMap<String, Told>,
    refused: Vec<Uuid>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    /// What to tell `machine` now, if anything: `Some(None)` only asks whom
    /// it refused. It then counts as being told.
    fn due(
        &mut self,
        machine: &str,
        connection: usize,
        signed_in: bool,
        now: Instant,
    ) -> Option<Option<bool>> {
        let told = self
            .machines
            .get(machine)
            .filter(|told| told.connection == connection);
        let before = told.and_then(|told| told.signed_in);
        let knows = before == Some(signed_in);
        if let Some(told) = told {
            let wait = match before {
                Some(_) if !knows => Duration::ZERO,
                Some(true) => REMIND,
                _ => AGAIN,
            };
            if told.busy || told.deaf || now.duration_since(told.at) < wait {
                return None;
            }
        }
        let telling = Told {
            connection,
            signed_in: before,
            at: now,
            busy: true,
            deaf: false,
        };
        self.machines.insert(machine.to_string(), telling);
        // Said once while signed out: a computer that is signed in has the
        // last word.
        Some((signed_in || !knows).then_some(signed_in))
    }

    fn answered(
        &mut self,
        machine: &str,
        connection: usize,
        signed_in: bool,
        answer: Result<Vec<Uuid>, String>,
    ) {
        let Some(told) = self
            .machines
            .get_mut(machine)
            .filter(|told| told.connection == connection)
        else {
            return;
        };
        (told.busy, told.at) = (false, Instant::now());
        match answer {
            Ok(refused) => {
                told.signed_in = Some(signed_in);
                self.refused.extend(refused);
            }
            Err(error) if error.contains("Unknown team tool") => told.deaf = true,
            Err(error) => {
                told.signed_in = None;
                log::warn!("[account] {machine} wasn't told about the sign-in: {error}");
            }
        }
    }
}

/// The organisations used on this computer, by the names of their folders.
fn organisations() -> Vec<String> {
    let folders = std::fs::read_dir(dragent_paths::home().join("organisations"));
    let names = folders
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name());
    names.filter_map(|name| name.into_string().ok()).collect()
}

/// Tell each connected machine what it doesn't know yet, in the background.
/// The conversations refused there since the last time.
pub(super) fn tell(signed_in: bool) -> Vec<Uuid> {
    let machines = crate::remote_fs::connected_machines();
    let mut state = state();
    let state = state.get_or_insert_with(State::default);
    state
        .machines
        .retain(|machine, _| machines.contains(machine));
    for machine in machines {
        let Ok(client) = crate::remote_fs::client(&machine) else {
            continue;
        };
        let connection = client
            .remote_connection()
            .map_or(0, |remote| std::sync::Arc::as_ptr(remote) as usize);
        let Some(say) = state.due(&machine, connection, signed_in, Instant::now()) else {
            continue;
        };
        std::thread::spawn(move || {
            let person = serde_json::to_value(super::team::Caller::person()).unwrap_or_default();
            let answer = client
                .coordination(
                    TELL,
                    serde_json::json!({"signed_in": say, "organisations": organisations()}),
                    person,
                )
                .map(|answer| {
                    serde_json::from_value(answer["refused"].clone()).unwrap_or_default()
                });
            if let Some(state) = self::state().as_mut() {
                state.answered(&machine, connection, signed_in, answer);
            }
        });
    }
    std::mem::take(&mut state.refused)
}

/// Every connected machine knows that the person is signed in now.
pub(super) fn all_know() -> bool {
    let state = state();
    let machines = state.iter().flat_map(|state| state.machines.values());
    machines
        .into_iter()
        .all(|told| told.deaf || told.signed_in == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_is_told_once_and_asked_while_signed_out() {
        const YES: Option<Option<bool>> = Some(Some(true));
        const NO: Option<Option<bool>> = Some(Some(false));
        let mut state = State::default();
        let start = Instant::now();
        assert_eq!(state.due("box", 1, true, start), YES);
        assert_eq!(
            state.due("box", 1, true, start + REMIND * 2),
            None,
            "still being told"
        );
        state.answered("box", 1, true, Ok(vec![]));
        assert_eq!(
            state.due("box", 1, true, Instant::now() + AGAIN),
            None,
            "it knows"
        );
        assert_eq!(
            state.due("box", 1, true, Instant::now() + REMIND),
            YES,
            "a reminder"
        );
        state.answered("box", 1, true, Ok(vec![]));
        // Signing out is told at once; then it is only asked, now and again.
        assert_eq!(state.due("box", 1, false, Instant::now()), NO);
        let pane = Uuid::new_v4();
        state.answered("box", 1, false, Ok(vec![pane]));
        assert_eq!(state.refused, [pane]);
        assert_eq!(state.due("box", 1, false, Instant::now()), None);
        assert_eq!(
            state.due("box", 1, false, Instant::now() + AGAIN),
            Some(None)
        );
        state.answered("box", 1, false, Ok(vec![]));
        // Signing in too, and each new connection.
        assert_eq!(state.due("box", 1, true, Instant::now()), YES);
        assert_eq!(state.due("box", 2, true, Instant::now()), YES);
        // An answer of the connection before says nothing of this one.
        state.answered("box", 1, true, Ok(vec![]));
        assert_eq!(state.due("box", 2, true, Instant::now() + REMIND), None);
        // One that failed is made again, not at once.
        state.answered("box", 2, true, Err("gone".into()));
        assert_eq!(state.due("box", 2, true, Instant::now()), None);
        assert_eq!(state.due("box", 2, true, Instant::now() + AGAIN), YES);
        // An earlier Dragent there isn't asked for ever.
        state.answered(
            "box",
            2,
            true,
            Err("Unknown team tool: host_account".into()),
        );
        assert_eq!(state.due("box", 2, false, Instant::now() + REMIND), None);
    }
}
