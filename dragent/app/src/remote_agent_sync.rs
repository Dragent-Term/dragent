//! Mirror a remote pane's agent session state into this Mac's store.
//!
//! A remote agent's hooks run on its machine and write the session record
//! and hook activity (`session.json`, `activity.json`, …) into that
//! machine's runtime folder. Every desktop consumer — sidebar status,
//! tab header, Done/permission notifications, the Chat view, task-agent
//! idle detection — reads those files from the local organisation
//! folder, so without this mirror a remote agent's hooks might as well
//! not exist: it would never show as working, asking, or finished.
//!
//! While a remote host tab is bound, a small thread per pane copies the
//! state files across with the machine's filesystem RPCs and writes them
//! here atomically, so all the local readers work unchanged. The record
//! is re-stamped with this organisation's id: the machine's host runs
//! organisation-less (`local`), and the local store only accepts records
//! belonging to the selected organisation.
//!
//! The reverse direction matters just as much: state the desktop writes
//! for a pane — putting it to sleep or waking it (`asleep`,
//! `wake-requests/<pane>.json`), the account/custom-agent staging the
//! machine-side launcher reads before starting the agent
//! (`account.json`, `custom-agent.json`) — is pushed to the machine with
//! the same RPCs ([`push_state`]/[`push_state_file`], called right after
//! the local writes). Hook-owned files (`session.json`, `activity.json`,
//! `reply.json`) are only ever pulled: the machine stays their author.
//! `activity-seen` stays local-only — it records this desktop's (and the
//! phone's, through it) viewing, which no machine-side reader consults.
//! Permission answers need no file at all: they are typed into the
//! terminal like any other keystrokes.
//!
//! When the machine is disconnected the mirror thread parks (no RPCs, a
//! cheap local flag check) and resumes polling on reconnect; a superseded
//! registration (tab closed and reopened) ends the old thread, so at
//! most one thread polls a pane.
//!
//! Desktop-side only: the reads and writes are ordinary protocol RPCs
//! the published host already serves, so this works against the current
//! runtime.
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dragent_host::development::{DevelopmentRequest, DevelopmentResponse, FsRequest};
use dragent_host::protocol::{Request, Response};
use dragent_host::HostClient;
use uuid::Uuid;

/// State files that make hook activity readable locally. `asleep` is a
/// bare marker mirrored in both directions (see the module docs).
const FILES: [&str; 4] = [
    "session.json",
    "activity.json",
    "activity-version",
    "reply.json",
];
const ASLEEP: &str = "asleep";
/// Launch staging the machine-side launcher reads before starting the
/// agent: pushed when a pane is first watched (the desktop writes these
/// before the tab binds, hence before any watch exists).
const STAGED: [&str; 2] = ["account.json", "custom-agent.json"];
const POLL: Duration = Duration::from_secs(1);
const PARK: Duration = Duration::from_millis(200);
const RPC_TIMEOUT: Duration = Duration::from_secs(5);

struct Entry {
    tab_id: usize,
    client: Mutex<HostClient>,
    machine_id: String,
    /// Runtime folder suffix for this desktop's organisation.
    scope: String,
    home: Mutex<Option<String>>,
    stop: Arc<AtomicBool>,
    /// The local `asleep` marker was created by a pull (not by the
    /// desktop): only then may a later pull remove it again, so a
    /// desktop-side clear is never undone by a stale machine copy.
    pulled_asleep: Mutex<bool>,
    staged_pushed: Mutex<bool>,
}

fn entries() -> &'static Mutex<HashMap<Uuid, Arc<Entry>>> {
    static ENTRIES: OnceLock<Mutex<HashMap<Uuid, Arc<Entry>>>> = OnceLock::new();
    ENTRIES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Watch one remote pane's agent state. Idempotent per pane: a later call
/// (a rebound tab, a reconnected machine) refreshes the client it reads
/// through. Called from the host-tab pump for remote tabs only.
pub fn watch(pane: Uuid, tab_id: usize, client: HostClient, machine_id: &str) {
    let mut all = entries().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = all.get(&pane) {
        if let Ok(mut current) = entry.client.lock() {
            *current = client;
        }
        return;
    }
    let entry = Arc::new(Entry {
        tab_id,
        client: Mutex::new(client),
        machine_id: machine_id.to_string(),
        scope: dragent_host::remote::runtime_scope(),
        home: Mutex::new(None),
        stop: Arc::new(AtomicBool::new(false)),
        pulled_asleep: Mutex::new(false),
        staged_pushed: Mutex::new(false),
    });
    all.insert(pane, entry.clone());
    let stop = entry.stop.clone();
    std::thread::Builder::new()
        .name("remote-agent-sync".into())
        .spawn(move || run(pane, entry, stop))
        .ok();
}

/// Stop watching the pane of tab `tab_id` (its host tab went away).
pub fn unwatch_tab(tab_id: usize) {
    let mut all = entries().lock().unwrap_or_else(|p| p.into_inner());
    let panes: Vec<Uuid> = all
        .iter()
        .filter(|(_, entry)| entry.tab_id == tab_id)
        .map(|(pane, _)| *pane)
        .collect();
    for pane in panes {
        if let Some(entry) = all.remove(&pane) {
            entry.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn entry_for(pane: Uuid) -> Option<Arc<Entry>> {
    entries()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&pane)
        .cloned()
}

/// The connection a watched remote pane's agent runs behind; `None` for a
/// pane on this computer.
pub fn client_of(pane: Uuid) -> Option<HostClient> {
    entry_for(pane)?
        .client
        .lock()
        .ok()
        .map(|client| client.clone())
}

/// Whether a newer registration replaced this thread's entry (the tab was
/// closed and reopened): the old thread must stop so panes never end up
/// with two pollers.
fn superseded(pane: Uuid, entry: &Entry) -> bool {
    let all = entries().lock().unwrap_or_else(|p| p.into_inner());
    !all.get(&pane)
        .is_some_and(|current| std::ptr::eq(Arc::as_ptr(current), entry))
}

/// Whether the pane's machine is explicitly disconnected. Background
/// polling must not silently reconnect it (the connection layer refuses
/// RPCs while suspended; the mirror parks here instead of poking it).
fn suspended(entry: &Entry) -> bool {
    entry
        .client
        .lock()
        .map(|client| {
            client
                .remote_connection()
                .is_some_and(|remote| remote.is_suspended())
        })
        .unwrap_or(false)
}

fn run(pane: Uuid, entry: Arc<Entry>, stop: Arc<AtomicBool>) {
    push_staged(pane, &entry);
    loop {
        if stop.load(Ordering::Relaxed) || superseded(pane, &entry) {
            return;
        }
        if suspended(&entry) {
            std::thread::sleep(PARK);
            continue;
        }
        if let Err(error) = cycle(pane, &entry) {
            log::debug!("[remote-agent-sync] pane {pane}: {error}");
        }
        std::thread::sleep(POLL);
    }
}

/// Push launch staging written before this pane was watched. Runs once
/// per registration, before the first pull; later stagings go through
/// [`push_state_file`] at their write sites.
fn push_staged(pane: Uuid, entry: &Entry) {
    {
        let mut pushed = entry
            .staged_pushed
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if *pushed {
            return;
        }
        *pushed = true;
    }
    let Ok(client) = entry.client.lock().map(|c| c.clone()) else {
        return;
    };
    for name in STAGED {
        if let Ok(bytes) = std::fs::read(local_dir(pane).join(name)) {
            if let Err(error) =
                push_bytes(&client, &entry.home, &entry.scope, pane, name, Some(&bytes))
            {
                log::debug!("[remote-agent-sync] pane {pane} staging {name}: {error}");
            }
        }
    }
}

/// The machine-side path of one state file (`rel` is relative to the
/// pane folder, or `wake-requests/<pane>.json` beside it — callers pass
/// the full suffix after `agent-sessions/`).
fn remote_state_path(home: &str, scope: &str, rel: &str) -> String {
    format!(
        "{home}/.dragent/remote/runtime-v{}{}/agent-sessions/{rel}",
        dragent_host::protocol::PROTOCOL_VERSION,
        scope,
    )
}

/// `name` as the machine sees it, relative to `agent-sessions/`: pane
/// files nest under the pane folder; a name already carrying a folder
/// (`wake-requests/<pane>.json`) is used as-is.
fn state_suffix(pane: Uuid, name: &str) -> String {
    if name.contains('/') {
        name.to_string()
    } else {
        format!("{pane}/{name}")
    }
}

fn push_bytes(
    client: &HostClient,
    home_cache: &Mutex<Option<String>>,
    scope: &str,
    pane: Uuid,
    name: &str,
    content: Option<&[u8]>,
) -> Result<(), String> {
    let home = home(client, home_cache)?;
    let path = remote_state_path(&home, scope, &state_suffix(pane, name));
    match content {
        Some(bytes) => {
            // The parent exists for pane files; wake-requests may not.
            if let Some(parent) = path.rsplit_once('/').map(|(parent, _)| parent) {
                let _ = development(
                    client,
                    DevelopmentRequest::Fs(FsRequest::CreateDir {
                        path: parent.into(),
                    }),
                );
            }
            let _ = development(
                client,
                DevelopmentRequest::Fs(FsRequest::Write {
                    path,
                    data: bytes.to_vec(),
                }),
            )?;
            Ok(())
        }
        None => {
            // Already gone on the machine is the goal state, not a failure.
            let _ = development(client, DevelopmentRequest::Fs(FsRequest::Remove { path }));
            Ok(())
        }
    }
}

/// Mirror one desktop state write to the pane's machine, without blocking
/// the caller: `content` is written to the machine's state file of the
/// same name, `None` deletes it there. Panes with no remote watch (local
/// panes) are a no-op — their local writes already landed where every
/// reader looks. Call right after the local write succeeds.
pub fn push_state(pane: Uuid, name: &str, content: Option<&[u8]>) {
    let Some(entry) = entry_for(pane) else { return };
    if name == ASLEEP {
        if let Ok(mut pulled) = entry.pulled_asleep.lock() {
            *pulled = false;
        }
    }
    let name = name.to_string();
    let content = content.map(<[u8]>::to_vec);
    std::thread::Builder::new()
        .name("remote-agent-push".into())
        .spawn(move || {
            if entry.stop.load(Ordering::Relaxed) {
                return;
            }
            let Ok(client) = entry.client.lock().map(|c| c.clone()) else {
                return;
            };
            if let Err(error) = push_bytes(
                &client,
                &entry.home,
                &entry.scope,
                pane,
                &name,
                content.as_deref(),
            ) {
                log::debug!("[remote-agent-sync] pane {pane} push {name}: {error}");
            }
        })
        .ok();
}

/// Push the exact bytes of a just-written local state file to the pane's
/// machine. Used where the call site knows the pane's folder only from a
/// stand-in path (`hint`): panes not yet watched (staged before the tab
/// binds) resolve their machine from the hint instead of the registry.
pub fn push_state_file(pane: Uuid, name: &str, hint: Option<&Path>) {
    let Ok(bytes) = std::fs::read(local_dir(pane).join(name)) else {
        return;
    };
    if entry_for(pane).is_some() {
        push_state(pane, name, Some(&bytes));
        return;
    }
    let Some(remote) = hint.and_then(crate::remote_fs::resolve) else {
        return;
    };
    let Ok(client) = crate::remote_fs::client(&remote.machine_id) else {
        return;
    };
    let scope = dragent_host::remote::runtime_scope();
    let home_cache = Mutex::new(crate::remote_fs::home(&remote.machine_id));
    let name = name.to_string();
    std::thread::Builder::new()
        .name("remote-agent-push".into())
        .spawn(move || {
            if let Err(error) = push_bytes(&client, &home_cache, &scope, pane, &name, Some(&bytes))
            {
                log::debug!("[remote-agent-sync] pane {pane} staged push {name}: {error}");
            }
        })
        .ok();
}

fn development(
    client: &HostClient,
    request: DevelopmentRequest,
) -> Result<DevelopmentResponse, String> {
    match client.rpc_pooled(Request::Development(request), RPC_TIMEOUT)? {
        Response::Development(response) => Ok(response),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

fn home(client: &HostClient, cache: &Mutex<Option<String>>) -> Result<String, String> {
    if let Ok(home) = cache.lock() {
        if let Some(home) = home.as_deref() {
            return Ok(home.to_string());
        }
    }
    match development(client, DevelopmentRequest::Environment)? {
        DevelopmentResponse::Environment { home, .. } => {
            if let Ok(mut cached) = cache.lock() {
                *cached = Some(home.clone());
            }
            Ok(home)
        }
        other => Err(format!("unexpected environment response: {other:?}")),
    }
}

fn read_remote(client: &HostClient, path: &str) -> Result<Vec<u8>, String> {
    match development(
        client,
        DevelopmentRequest::Fs(FsRequest::Read { path: path.into() }),
    )? {
        DevelopmentResponse::File { data, .. } => Ok(data),
        other => Err(format!("unexpected read response: {other:?}")),
    }
}

/// The local pane folder every local reader consults.
fn local_dir(pane: Uuid) -> PathBuf {
    dragent_paths::organisation_dir()
        .join("agent-sessions")
        .join(pane.to_string())
}

fn write_if_changed(dir: &std::path::Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let path = dir.join(name);
    if std::fs::read(&path).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let tmp = dir.join(format!(".{name}.mirror-{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path)
}

/// Re-stamp a session record with the selected organisation. The remote
/// host writes `local` (it serves every organisation from its own scoped
/// folder without selecting one); the local store rejects records of any
/// other organisation, this pane's own included.
fn restamp(bytes: &[u8]) -> Vec<u8> {
    let organisation = dragent_paths::organisation_id();
    match serde_json::from_slice::<serde_json::Value>(bytes) {
        Ok(mut value) => {
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "organisation_id".into(),
                    serde_json::Value::String(organisation),
                );
            }
            serde_json::to_vec(&value).unwrap_or_else(|_| bytes.to_vec())
        }
        Err(_) => bytes.to_vec(),
    }
}

fn cycle(pane: Uuid, entry: &Entry) -> Result<(), String> {
    let client = entry
        .client
        .lock()
        .map(|client| client.clone())
        .map_err(|_| "agent sync client lock poisoned".to_string())?;
    let home = home(&client, &entry.home)?;
    // The machine id is only used for logs here: the reads go through
    // this pane's client, to this machine's runtime folder.
    let _ = &entry.machine_id;
    let remote_dir = remote_state_path(&home, &entry.scope, &pane.to_string());
    let local = local_dir(pane);
    // The reads are independent round trips; run them together so one
    // slow tunnel doesn't serialise the whole pane's state.
    let names: Vec<&str> = FILES
        .iter()
        .copied()
        .chain(std::iter::once(ASLEEP))
        .collect();
    let results: Vec<(String, Result<Vec<u8>, String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = names
            .iter()
            .map(|name| {
                let client = &client;
                let path = format!("{remote_dir}/{name}");
                scope.spawn(move || ((*name).to_string(), read_remote(client, &path)))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| ("?".into(), Err("read panicked".into())))
            })
            .collect()
    });
    let mut any = false;
    for (name, result) in results {
        match result {
            Ok(bytes) => {
                any = true;
                if name == ASLEEP {
                    // Presence only, and only create: a marker the desktop
                    // wrote (or cleared) itself is never second-guessed.
                    if !local.join(ASLEEP).exists() {
                        if write_if_changed(&local, &name, &bytes).is_ok() {
                            if let Ok(mut pulled) = entry.pulled_asleep.lock() {
                                *pulled = true;
                            }
                        }
                    }
                    continue;
                }
                let bytes = if name == "session.json" {
                    restamp(&bytes)
                } else {
                    bytes
                };
                if let Err(error) = write_if_changed(&local, &name, &bytes) {
                    log::debug!("[remote-agent-sync] pane {pane} {name}: {error}");
                }
            }
            Err(_) => {
                if name == ASLEEP {
                    // The machine cleared its marker: drop the local copy
                    // too — but only one a pull created. A desktop-set
                    // marker pushes its own deletion instead.
                    let pulled = entry.pulled_asleep.lock().map(|p| *p).unwrap_or(false);
                    if pulled && local.join(ASLEEP).exists() {
                        let _ = std::fs::remove_file(local.join(ASLEEP));
                        if let Ok(mut pulled) = entry.pulled_asleep.lock() {
                            *pulled = false;
                        }
                    }
                }
                // Any other missing file is ordinary (no reply yet);
                // the state simply lags a cycle behind.
            }
        }
    }
    if any {
        Ok(())
    } else {
        Err("no agent state readable yet".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restamp_rewrites_the_organisation_and_leaves_other_files_alone() {
        let record = br#"{"organisation_id":"local","pane_uuid":"p","active":true}"#;
        let stamped: serde_json::Value =
            serde_json::from_slice(&restamp(record)).expect("valid json");
        assert_eq!(
            stamped["organisation_id"],
            serde_json::Value::String(dragent_paths::organisation_id())
        );
        assert_eq!(stamped["pane_uuid"], "p");
        // Not a record: bytes pass through untouched.
        assert_eq!(restamp(b"not json"), b"not json");
    }

    #[test]
    fn remote_state_paths_address_the_pane_and_wake_folders() {
        let pane = Uuid::nil();
        assert_eq!(
            state_suffix(pane, "asleep"),
            format!("{pane}/asleep"),
            "pane files nest under the pane folder"
        );
        assert_eq!(
            state_suffix(pane, &format!("wake-requests/{pane}.json")),
            format!("wake-requests/{pane}.json"),
            "foldered names pass through"
        );
        assert_eq!(
            remote_state_path("/home/u", "/orgkey", &state_suffix(pane, "asleep")),
            format!(
                "/home/u/.dragent/remote/runtime-v{}/orgkey/agent-sessions/{pane}/asleep",
                dragent_host::protocol::PROTOCOL_VERSION
            )
        );
    }

    #[test]
    fn write_if_changed_writes_once_and_replaces_atomically() {
        let dir = std::env::temp_dir().join(format!("dragent-sync-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_if_changed(&dir, "activity.json", b"one").expect("first write");
        assert_eq!(std::fs::read(dir.join("activity.json")).unwrap(), b"one");
        let mtime = std::fs::metadata(dir.join("activity.json"))
            .unwrap()
            .modified()
            .unwrap();
        std::thread::sleep(Duration::from_millis(20));
        write_if_changed(&dir, "activity.json", b"one").expect("unchanged write");
        assert_eq!(
            std::fs::metadata(dir.join("activity.json"))
                .unwrap()
                .modified()
                .unwrap(),
            mtime,
            "unchanged content is not rewritten"
        );
        write_if_changed(&dir, "activity.json", b"two").expect("changed write");
        assert_eq!(std::fs::read(dir.join("activity.json")).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
