//! Whether the person is signed in to Dragent, for what needs it: told to a
//! machine reached over SSH by the desktop (yes or no, never the sign-in
//! itself), and kept there while no desktop is connected. Whoever is refused
//! leaves its conversation's id, which the desktop shows the way in at.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use uuid::Uuid;

use crate::agent_skills::AGENT_PANE_ENV;
use crate::outcome::{Failure, Status};

/// The desktop's call that tells a machine, and hears whom it refused.
pub const TELL: &str = "host_account";

/// What a refused agent does then.
pub const STOP_HERE: &str = "Stop: nothing was done, and no other Dragent tool or command works until the person signs in, \
so don't try another way. Tell the person now, in one sentence, that this needs them to sign in to Dragent and that \
Dragent shows a Sign in button for it. Then end your turn.";

/// The conversation this command was run by, when an agent ran it.
pub fn asking() -> Option<Uuid> {
    Uuid::parse_str(std::env::var(AGENT_PANE_ENV).ok()?.trim()).ok()
}

/// Shared by all organisations: signing in may change which one is open.
pub fn folder() -> PathBuf {
    dragent_paths::home().join("cli-sign-in")
}

pub fn note(folder: &Path, pane: Uuid) {
    let wrote = std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(folder.join(pane.to_string()), b""));
    if let Err(error) = wrote {
        log::warn!("[account] couldn't tell Dragent that {pane} needs a sign-in: {error}");
    }
}

/// The conversations refused since this was last asked, each told once.
pub fn take(folder: &Path) -> Vec<Uuid> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let named = entries.flatten().filter_map(|entry| {
        let pane = Uuid::parse_str(entry.file_name().to_str()?).ok()?;
        std::fs::remove_file(entry.path()).ok().map(|()| pane)
    });
    named.collect()
}

/// There while the desktop last said that nobody is signed in. A machine
/// that was never told lets everything through.
fn mark(home: &Path) -> PathBuf {
    home.join("account-signed-out")
}

/// This service's folder, and those here of the desktop's other
/// `organisations` (their keys): a desktop that signed out while this machine
/// was away comes back to a folder of its own.
fn homes(home: &Path, organisations: &Value) -> Vec<PathBuf> {
    let whole = |folder: &Path| {
        let name = folder.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.starts_with("runtime-v"))
    };
    let root = [Some(home), home.parent()]
        .into_iter()
        .flatten()
        .find(|folder| whole(folder));
    let mut homes = vec![home.to_path_buf()];
    if let Some(root) = root {
        let keys = organisations
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let keys =
            keys.filter(|key| !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_hexdigit()));
        homes.extend(std::iter::once(root.to_path_buf()).chain(keys.map(|key| root.join(key))));
    }
    homes.sort();
    homes.dedup();
    homes.retain(|home| home.is_dir());
    homes
}

/// What the desktop says, if it says anything new, and whom this machine
/// refused since.
pub(crate) fn told(home: &Path, args: &Value) -> Result<Value, String> {
    let homes = homes(home, &args["organisations"]);
    for home in &homes {
        let kept = match args["signed_in"].as_bool() {
            None => Ok(()),
            Some(false) => std::fs::write(mark(home), b""),
            Some(true) => match std::fs::remove_file(mark(home)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
        };
        kept.map_err(|error| format!("Couldn't keep whether the person is signed in: {error}"))?;
    }
    let refused: Vec<Uuid> = homes
        .iter()
        .flat_map(|home| take(&home.join("cli-sign-in")))
        .collect();
    Ok(json!({"refused": refused}))
}

/// On a machine reached over SSH: nobody is signed in on the desktop.
pub(crate) fn signed_out() -> bool {
    mark(&dragent_paths::home()).exists()
}

/// Why something is refused there.
fn failure(next: &str) -> Failure {
    let words = "You're not signed in to Dragent. Sign in on the desktop, then run this again.";
    Failure::new(Status::NeedsAuth, "signed_out", words).next(next)
}

/// Lets a worker or lead start, unless nobody is signed in.
pub(crate) fn needed() -> Result<(), String> {
    match signed_out() {
        true => Err(failure("Ask the person to sign in to Dragent, then start it again.").encode()),
        false => Ok(()),
    }
}

/// The same for a command or tool: the desktop shows the way in where it
/// was asked.
pub(crate) fn needed_here() -> Result<(), String> {
    if !signed_out() {
        return Ok(());
    }
    let next = match asking() {
        Some(pane) => {
            note(&folder(), pane);
            STOP_HERE
        }
        None => "Sign in to Dragent on the desktop, then run the command again.",
    };
    Err(failure(next).encode())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("dragent-account-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn whoever_was_refused_is_told_once() {
        let home = scratch();
        let folder = home.join("cli-sign-in");
        assert!(take(&folder).is_empty());
        let (one, other) = (Uuid::new_v4(), Uuid::new_v4());
        for pane in [one, one, other] {
            note(&folder, pane);
        }
        std::fs::write(folder.join("notes.txt"), b"x").unwrap();
        let mut told = take(&folder);
        told.sort();
        let mut both = vec![one, other];
        both.sort();
        assert_eq!(told, both);
        assert!(take(&folder).is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_machine_keeps_what_the_desktop_said_last() {
        let home = scratch();
        assert!(!mark(&home).exists(), "never told");
        // Signing in twice is no trouble.
        for _ in 0..2 {
            told(&home, &json!({"signed_in": true})).unwrap();
            assert!(!mark(&home).exists());
        }
        told(&home, &json!({"signed_in": false})).unwrap();
        assert!(mark(&home).exists());
        let pane = Uuid::new_v4();
        note(&home.join("cli-sign-in"), pane);
        assert_eq!(
            told(&home, &json!({"signed_in": false})).unwrap()["refused"],
            json!([pane])
        );
        assert_eq!(
            told(&home, &json!({"signed_in": true})).unwrap()["refused"],
            json!([])
        );
        assert!(!mark(&home).exists());
        // Asking whom it refused changes nothing.
        told(&home, &json!({})).unwrap();
        assert!(!mark(&home).exists());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_desktop_that_signed_out_meanwhile_reaches_its_other_organisations() {
        let above = scratch();
        let root = above.join("runtime-v1");
        let (mine, theirs, now) = (root.join("aa11"), root.join("bb22"), root.join("cc33"));
        for home in [&mine, &theirs, &now] {
            std::fs::create_dir_all(home).unwrap();
        }
        let pane = Uuid::new_v4();
        note(&mine.join("cli-sign-in"), pane);
        let known = json!(["aa11", "dd44", "../..", ""]);
        let answer = told(&now, &json!({"signed_in": false, "organisations": known})).unwrap();
        assert_eq!(answer["refused"], json!([pane]));
        for home in [&root, &mine, &now] {
            assert!(mark(home).exists(), "{home:?}");
        }
        // Not somebody else's, none that isn't there, and nothing outside.
        assert!(!mark(&theirs).exists() && !root.join("dd44").exists() && !mark(&above).exists());
        told(&now, &json!({"signed_in": true, "organisations": known})).unwrap();
        assert!([&root, &mine, &now].iter().all(|home| !mark(home).exists()));
        std::fs::remove_dir_all(&above).unwrap();
    }

    #[test]
    fn an_agent_is_told_to_stop_and_say_so() {
        let said = Failure::decode(&failure(STOP_HERE).encode()).unwrap();
        assert_eq!(
            (said.status, said.code.as_str()),
            (Status::NeedsAuth, "signed_out")
        );
        assert!(said.next.unwrap().contains("Sign in button"));
    }
}
