//! Whether an agent lets the person in, before a chat with it begins.
//!
//! Some agents say so in their status. Of the others only a sign-in file is
//! known, and they can be used without one (an API key, free models), so its
//! absence proves nothing: those are opened, without sending anything, to see
//! whether they ask for a sign-in.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::agent::{plain_command, start_bare, StartError};
use crate::development::AccountIdentityView;

/// Their status is an answer from the agent itself.
const SAY: [&str; 3] = ["claude", "codex", "cursor-agent"];
/// How long an agent may take to open.
const PATIENCE: Duration = Duration::from_secs(20);
/// Answers are asked for again after this: the person may have signed in or
/// out elsewhere. Every chat that opens wants them, and each one starts a
/// program.
const LASTS: Duration = Duration::from_secs(5 * 60);

/// By agent and account.
type Answers = HashMap<(String, String), (AccountIdentityView, Instant)>;

static ANSWERS: Mutex<Option<Answers>> = Mutex::new(None);
/// Held while an agent is opened: they are started one at a time.
static OPENING: Mutex<()> = Mutex::new(());

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn remembered(who: &(String, String)) -> Option<AccountIdentityView> {
    let answers = held(&ANSWERS);
    let (answer, at) = answers.as_ref()?.get(who)?;
    // One that was opened and let the person in is not opened again.
    let opened = answer.signed_in && !SAY.contains(&answer.provider.as_str());
    (opened || at.elapsed() < LASTS).then(|| answer.clone())
}

/// Whether `agent` lets the person in with `target`, from its `status` where
/// that can tell; else the agent is started, and waited for. `again`:
/// whatever was answered before.
pub fn ask(
    agent: &str,
    target: Option<uuid::Uuid>,
    again: bool,
    status: impl FnOnce() -> Result<AccountIdentityView, String>,
) -> Result<AccountIdentityView, String> {
    let account = target.map_or_else(|| "system".to_string(), |id| id.to_string());
    let who = (agent.to_string(), account);
    if let Some(answer) = remembered(&who).filter(|_| !again) {
        return Ok(answer);
    }
    let status = status()?;
    if status.error.is_some() {
        return Ok(status);
    }
    let answer = if status.signed_in || SAY.contains(&agent) {
        status
    } else {
        let _one = held(&OPENING);
        // Someone else may have asked meanwhile.
        if let Some(answer) = remembered(&who).filter(|_| !again) {
            return Ok(answer);
        }
        let heard = if never_set_up(agent, &who.1) { Some(false) } else { open(agent, &who.1) };
        AccountIdentityView { signed_in: heard == Some(true), unknown: heard.is_none(), ..status }
    };
    held(&ANSWERS).get_or_insert_with(Answers::new).insert(who, (answer.clone(), Instant::now()));
    Ok(answer)
}

/// Open `agent` and see. `None`: it didn't say.
fn open(agent: &str, account: &str) -> Option<bool> {
    let folder = std::env::temp_dir().join("dragent-agent-models");
    std::fs::create_dir_all(&folder).ok()?;
    if agent == "agy" {
        return antigravity(account, &folder);
    }
    let driver = match start_bare(agent, account, &folder) {
        Ok(driver) => driver,
        Err(StartError::SignIn(_)) => return Some(false),
        Err(_) => return None,
    };
    let (tell, heard) = mpsc::channel();
    let opening = driver.clone();
    std::thread::spawn(move || {
        let _ = tell.send(match opening.open(&folder, None) {
            Ok(_) => Some(true),
            Err(error) if error.needs_login() => Some(false),
            Err(_) => None,
        });
    });
    let answer = heard.recv_timeout(PATIENCE).ok().flatten();
    driver.shutdown();
    answer
}

/// Opening Antigravity leaves an empty conversation in the person's history,
/// so its list of models is asked for: it needs a sign-in too.
fn antigravity(account: &str, folder: &Path) -> Option<bool> {
    let mut command = plain_command("agy", account, folder, &["models"]).ok()?;
    let said = folder.join(format!("agy-{}", uuid::Uuid::new_v4()));
    command.stderr(std::fs::File::create(&said).ok()?);
    let ended = crate::agent_usage_live::run_keeping_errors(command, PATIENCE);
    let errors = std::fs::read(&said).unwrap_or_default();
    let _ = std::fs::remove_file(&said);
    let (code, _) = ended?;
    antigravity_says(code == Some(0), &String::from_utf8_lossy(&errors))
}

/// `None`: it failed for another reason, such as no internet.
fn antigravity_says(listed: bool, errors: &str) -> Option<bool> {
    let refused = errors.to_lowercase().contains("sign in");
    listed.then_some(true).or(refused.then_some(false))
}

/// Gemini opens without a sign-in and only refuses the first message. With no
/// way in chosen, no sign-in and no key, it will.
fn never_set_up(agent: &str, account: &str) -> bool {
    if agent != "gemini" || account != "system" {
        return false;
    }
    let Some(home) = dirs::home_dir() else { return false };
    let command = crate::host_tools::command("gemini");
    let given = command.get_envs().any(|(key, value)| value.is_some() && is_gemini_key(&key.to_string_lossy()));
    !given && !std::env::vars_os().any(|(key, _)| is_gemini_key(&key.to_string_lossy())) && !gemini_has_a_way_in(&home)
}

fn is_gemini_key(name: &str) -> bool {
    name.starts_with("GEMINI_API_KEY") || name.starts_with("GOOGLE_")
}

fn gemini_has_a_way_in(home: &Path) -> bool {
    let own = home.join(".gemini");
    let keyed = [own.join(".env"), home.join(".env")].iter().any(|file| {
        std::fs::read_to_string(file)
            .is_ok_and(|text| text.lines().any(|line| is_gemini_key(line.trim_start().trim_start_matches("export ").trim_start())))
    });
    let chosen = std::fs::read(own.join("settings.json")).is_ok_and(|bytes| {
        // One that can't be read (it may have comments) isn't known to choose nothing.
        serde_json::from_slice::<serde_json::Value>(&bytes).map_or(true, |settings| {
            settings.pointer("/security/auth/selectedType").or_else(|| settings.get("selectedAuthType")).is_some()
        })
    });
    keyed || chosen || own.join("oauth_creds.json").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(provider: &str, signed_in: bool, unknown: bool) -> AccountIdentityView {
        AccountIdentityView { provider: provider.into(), signed_in, unknown, ..Default::default() }
    }

    #[test]
    fn an_agent_that_says_so_itself_is_not_opened() {
        let heard = ask("claude", None, true, || Ok(status("claude", false, false))).unwrap();
        assert!(!heard.signed_in && !heard.unknown);
        // Asked once for all the chats that open now, and again when told to.
        let never = || panic!("asked again");
        assert_eq!(ask("claude", None, false, never).unwrap(), heard);
        assert!(ask("claude", None, true, || Ok(status("claude", true, false))).unwrap().signed_in);
        let with_file = ask("test-file", None, false, || Ok(status("test-file", true, false))).unwrap();
        assert!(with_file.signed_in);
    }

    #[test]
    fn an_answer_is_remembered_for_a_while() {
        let who = |agent: &str| (agent.to_string(), "system".to_string());
        let Some(old) = Instant::now().checked_sub(LASTS * 2) else { return };
        for (agent, signed_in, at) in [
            ("test-in", true, old),
            ("test-out", false, Instant::now()),
            ("test-out-long-ago", false, old),
            ("codex", true, old),
        ] {
            let answer = (status(agent, signed_in, false), at);
            held(&ANSWERS).get_or_insert_with(Answers::new).insert(who(agent), answer);
        }
        assert!(remembered(&who("test-in")).unwrap().signed_in);
        assert!(!remembered(&who("test-out")).unwrap().signed_in);
        assert_eq!(remembered(&who("test-out-long-ago")), None);
        assert_eq!(remembered(&who("codex")), None);
    }

    #[test]
    fn gemini_is_out_only_with_no_way_in_at_all() {
        let home = std::env::temp_dir().join(format!("dragent-gemini-{}", uuid::Uuid::new_v4()));
        let own = home.join(".gemini");
        std::fs::create_dir_all(&own).unwrap();
        assert!(!gemini_has_a_way_in(&home));
        std::fs::write(own.join("settings.json"), r#"{"ui":{}}"#).unwrap();
        assert!(!gemini_has_a_way_in(&home));
        std::fs::write(own.join(".env"), "# keys\nexport GEMINI_API_KEY=abc\n").unwrap();
        assert!(gemini_has_a_way_in(&home));
        std::fs::remove_file(own.join(".env")).unwrap();
        std::fs::write(own.join("settings.json"), r#"{"security":{"auth":{"selectedType":"oauth-personal"}}}"#).unwrap();
        assert!(gemini_has_a_way_in(&home));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn antigravity_is_signed_out_only_when_it_says_so() {
        assert_eq!(antigravity_says(true, "Fetching available models..."), Some(true));
        let refused = "Error: Please sign in to view available models. Launch the CLI without arguments to sign in.";
        assert_eq!(antigravity_says(false, refused), Some(false));
        assert_eq!(antigravity_says(false, "Error: no such host"), None);
    }

    /// Starts the agents on this computer: `cargo test … -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_agents_here() {
        for agent in ["agy", "opencode", "gemini", "qwen", "auggie", "cline", "codebuddy", "copilot", "hermes", "mimo"] {
            let began = Instant::now();
            let heard = ask(agent, None, true, || Ok(status(agent, false, true))).unwrap();
            println!("{agent}: in={} unknown={} {:.1}s", heard.signed_in, heard.unknown, began.elapsed().as_secs_f32());
        }
    }
}
