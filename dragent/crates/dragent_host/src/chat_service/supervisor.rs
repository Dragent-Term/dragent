//! The host's side of the chat service: find the running one or start it, put
//! it back when it dies, and pass the app's requests on.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::wire::{self, Ask, Reply, CHAT_SERVICE_ARG, CHAT_SERVICE_VERSION};
use crate::chat::{ChatAnswer, ChatRequest};
use crate::protocol::{
    read_message, write_message, Response, ResponseEnvelope, ServiceEndpoint, PROTOCOL_VERSION,
};
use crate::pty_supervisor::{respawn_delay, CRASH_WINDOW, MAX_CRASHES, WATCH_INTERVAL};
use crate::stale;
use crate::transport::Stream;

/// How long a new service gets to answer: the one before it may still be
/// closing its agents.
const START_WAIT: Duration = Duration::from_secs(15);
/// How long a service may live without answering before it is replaced.
const SILENT_FOR: Duration = Duration::from_secs(60);
/// Longest any one request may take (adding to a running turn asks the agent).
const ANSWER_WAIT: Duration = Duration::from_secs(45);
const NOT_ANSWERING: &str =
    "The chat service isn't responding yet. Your chats are safe; try again in a moment.";

#[derive(Default)]
struct State {
    child: Option<Child>,
    crashes: VecDeque<Instant>,
    /// The dead service already counted.
    counted: Option<String>,
    /// The service that stopped answering, and since when.
    silent: Option<(String, Instant)>,
}

pub struct ChatSupervisor {
    org_dir: PathBuf,
    exe: PathBuf,
    build_id: String,
    state: Mutex<State>,
    starting: Mutex<()>,
}

/// Whether `build` was made after `other`: ids end in the file's time.
fn is_newer(build: &str, other: &str) -> bool {
    let made = |id: &str| id.rsplit('-').next()?.parse::<u128>().ok();
    matches!((made(build), made(other)), (Some(a), Some(b)) if a > b)
}

fn alive(record: &ServiceEndpoint) -> bool {
    stale::service_may_be_alive(record.pid, record.started_at_unix_ms, CHAT_SERVICE_ARG)
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl ChatSupervisor {
    /// Starts nothing: the service comes up with the first chat request.
    pub fn new(org_dir: PathBuf, exe: PathBuf) -> Self {
        let build_id = crate::build_identity::executable(&exe).unwrap_or_default();
        Self {
            org_dir,
            exe,
            build_id,
            state: Mutex::default(),
            starting: Mutex::new(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn fits(&self, record: &ServiceEndpoint) -> bool {
        record.version == CHAT_SERVICE_VERSION && !is_newer(&self.build_id, &record.build_id)
    }

    /// The running service, started if there is none.
    pub fn ensure(&self) -> Result<ServiceEndpoint, String> {
        if let Some(record) = wire::read_record(&self.org_dir) {
            if self.fits(&record) && wire::hello(&record) {
                self.state().silent = None;
                return Ok(record);
            }
        }
        let _starting = self.starting.lock().unwrap_or_else(|p| p.into_inner());
        // A dead child looks alive until it is reaped.
        self.reap();
        if let Some(record) = wire::read_record(&self.org_dir) {
            if alive(&record) {
                if let Some(record) = self.settle(record)? {
                    return Ok(record);
                }
            } else {
                self.count_crash(&record.host_id);
            }
        }
        self.start()
    }

    /// Deal with the live service `record` names: `Some` to go on using it,
    /// `None` once it is gone and another may start.
    fn settle(&self, record: ServiceEndpoint) -> Result<Option<ServiceEndpoint>, String> {
        // A busy computer can hold up a healthy service for a moment.
        if !wait_until(Duration::from_millis(500), || wire::hello(&record)) {
            self.replace_silent(&record)?;
            return Ok(None);
        }
        self.state().silent = None;
        if self.fits(&record) {
            return Ok(Some(record));
        }
        match wire::ask(&record, Ask::MakeWay, Duration::from_secs(10)) {
            Ok(Reply::Leaving(true)) => {
                wait_until(Duration::from_secs(10), || !stale::process_may_be_alive(record.pid) || self.reap());
                Ok(None)
            }
            // It has a turn running, which an update must not stop. It leaves
            // by itself when that ends.
            _ if record.version == CHAT_SERVICE_VERSION => Ok(Some(record)),
            _ => Err("An agent is still working in the previous version of Dragent. Its chat opens here when it finishes.".into()),
        }
    }

    /// The service lives but doesn't answer. Two must never run at once, so
    /// give it time, then stop it.
    fn replace_silent(&self, record: &ServiceEndpoint) -> Result<(), String> {
        let since = {
            let mut state = self.state();
            match &state.silent {
                Some((id, since)) if *id == record.host_id => *since,
                _ => {
                    let now = Instant::now();
                    state.silent = Some((record.host_id.clone(), now));
                    now
                }
            }
        };
        if since.elapsed() < SILENT_FOR {
            return Err(NOT_ANSWERING.into());
        }
        log::warn!(
            "[chat] the chat service pid={} stopped answering; replacing it",
            record.pid
        );
        if !stale::terminate_outdated(record.pid, CHAT_SERVICE_ARG) && alive(record) {
            return Err(NOT_ANSWERING.into());
        }
        self.state().silent = None;
        Ok(())
    }

    fn count_crash(&self, id: &str) {
        let mut state = self.state();
        if state.counted.as_deref() != Some(id) {
            state.counted = Some(id.to_string());
            state.crashes.push_back(Instant::now());
        }
    }

    /// Crashes recent enough to matter.
    fn crashes(&self) -> u32 {
        let mut state = self.state();
        while state
            .crashes
            .front()
            .is_some_and(|at| at.elapsed() >= CRASH_WINDOW)
        {
            state.crashes.pop_front();
        }
        state.crashes.len() as u32
    }

    /// Reap our child if it exited; true when it has.
    fn reap(&self) -> bool {
        let mut state = self.state();
        let gone = state
            .child
            .as_mut()
            .is_some_and(|child| !matches!(child.try_wait(), Ok(None)));
        if gone {
            state.child = None;
        }
        gone
    }

    fn start(&self) -> Result<ServiceEndpoint, String> {
        if self.crashes() > MAX_CRASHES {
            return Err(
                "The chat service keeps stopping. Dragent will try again in a minute.".into(),
            );
        }
        self.reap();
        let mut child = service_command(self)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            // The host's own: its log file when it has one.
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("Couldn't start the chat service: {e}"))?;
        let pid = child.id();
        let mut exited = None;
        let mut ready = None;
        wait_until(START_WAIT, || {
            ready = wire::read_record(&self.org_dir)
                .filter(|record| record.pid == pid && wire::hello(record));
            exited = child.try_wait().ok().flatten();
            ready.is_some() || exited.is_some()
        });
        if let Some(record) = ready {
            log::info!("[chat] chat service up pid={pid}");
            self.state().child = Some(child);
            return Ok(record);
        }
        let _ = child.kill();
        let _ = child.wait();
        self.count_crash(&format!("start-{pid}"));
        Err(match exited {
            Some(status) => format!("The chat service stopped while starting ({status})."),
            None => "The chat service didn't start in time.".into(),
        })
    }

    /// Ask the service, once more if it was just closing.
    pub fn call(&self, request: &ChatRequest) -> Result<ChatAnswer, String> {
        let ask = || wire::ask(&self.ensure()?, wire::chat(request)?, ANSWER_WAIT);
        let answer = match ask() {
            Err(error) if not_heard(&error) => ask(),
            answer => answer,
        };
        match answer? {
            Reply::Chat(answer) => Ok(answer),
            other => Err(format!("unexpected chat service reply: {other:?}")),
        }
    }

    /// Answer one app connection: a request, or a subscription kept open
    /// until either side goes away.
    pub fn serve(&self, app: &Stream, request: ChatRequest) {
        if !matches!(request, ChatRequest::Subscribe { .. }) {
            return crate::server::reply(app, self.call(&request).map(Response::Chat));
        }
        { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dragent-diag.log")) { let _ = writeln!(f, "pid={} relay: subscribe starts", std::process::id()); } }
        let open = || wire::open(&self.ensure()?, wire::chat(&request)?, wire::KEEPALIVE * 3);
        let service = match open().or_else(|_| open()) {
            Ok(service) => service,
            Err(error) => return crate::server::reply(app, Err(error)),
        };
        let _ = app.set_read_timeout(None);
        let _ = app.set_write_timeout(Some(crate::fanout::STUCK_SUBSCRIBER_TIMEOUT));
        let relayed = AtomicBool::new(false);
        std::thread::scope(|scope| {
            // The app sends nothing more: when it hangs up, so does this
            // relay, and the service hears it without waiting a keepalive.
            scope.spawn(|| {
                while !relayed.load(Ordering::SeqCst) {
                    if app.hung_up() {
                        { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dragent-diag.log")) { let _ = writeln!(f, "pid={} relay watcher: app hung up", std::process::id()); } }
                        service.shutdown();
                        return;
                    }
                    std::thread::sleep(wire::HANG_UP_LOOK);
                }
            });
            while let Ok(reply) = read_message::<Result<Reply, String>>(&mut &service) {
                let result = match reply {
                    Ok(Reply::News(news)) => Ok(Response::ChatNews(news)),
                    Ok(other) => Err(format!("unexpected chat service reply: {other:?}")),
                    Err(error) => Err(error),
                };
                let last = result.is_err();
                let envelope = ResponseEnvelope {
                    version: PROTOCOL_VERSION,
                    result,
                };
                if write_message(&mut &*app, &envelope).is_err() || last {
                    { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dragent-diag.log")) { let _ = writeln!(f, "pid={} relay: write to app failed or last={}", std::process::id(), last); } }
                    break;
                }
            }
            { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dragent-diag.log")) { let _ = writeln!(f, "pid={} relay: loop ended", std::process::id()); } }
            relayed.store(true, Ordering::SeqCst);
        });
        service.shutdown();
    }

    /// Put the service back when it dies with work in hand, so its chats say
    /// what happened without waiting for someone to look.
    pub fn watch(&self, shutdown: &AtomicBool) {
        while !shutdown.load(Ordering::SeqCst) {
            std::thread::sleep(WATCH_INTERVAL);
            self.reap();
            // One that closed on purpose takes its record with it.
            let died = wire::read_record(&self.org_dir)
                .is_some_and(|record| !stale::process_may_be_alive(record.pid));
            if !died || shutdown.load(Ordering::SeqCst) {
                continue;
            }
            if let Some(wait) = respawn_delay(self.crashes() + 1) {
                std::thread::sleep(wait);
                if let Err(error) = self.ensure() {
                    log::warn!("[chat] {error}");
                }
            }
        }
    }

    /// Everything Dragent runs here is being stopped, chats included.
    pub fn stop(&self) {
        let Some(record) = wire::read_record(&self.org_dir) else {
            return;
        };
        let _ = wire::ask(&record, Ask::Shutdown, Duration::from_secs(5));
        if !wait_until(Duration::from_secs(5), || {
            self.reap() || !stale::process_may_be_alive(record.pid)
        }) {
            stale::terminate_outdated(record.pid, CHAT_SERVICE_ARG);
        }
    }
}

/// The request certainly had no effect.
fn not_heard(error: &str) -> bool {
    error == wire::ASK_AGAIN || error.starts_with("chat service connect:")
}

/// This same program again, as the chat service.
#[cfg(not(test))]
fn service_command(supervisor: &ChatSupervisor) -> Command {
    let mut command = Command::new(&supervisor.exe);
    command
        .arg(CHAT_SERVICE_ARG)
        .arg(dragent_paths::organisation_arg());
    command
}

/// The test program again, running only the test that is the chat service
/// (with the scripted agent).
#[cfg(test)]
fn service_command(supervisor: &ChatSupervisor) -> Command {
    let mut command = Command::new(&supervisor.exe);
    command
        .args(super::tests::only("serve_chats"))
        .arg(CHAT_SERVICE_ARG);
    command
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_chat_service_only_makes_way_for_a_later_build() {
        assert!(super::is_newer("10-200", "10-100"));
        assert!(!super::is_newer("10-100", "10-200"));
        assert!(!super::is_newer("10-100", "20-100"));
        assert!(!super::is_newer("", "10-100"));
    }
}
