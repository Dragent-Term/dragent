//! Live resume-frame probe against a real machine running the v17 runtime.
//! Ignored by default: it needs SSH reachability and creates (then closes)
//! its own terminals. Run explicitly:
//!
//! ```text
//! cargo test -p dragent_host --test live_resume_probe -- --ignored --nocapture
//! ```
#![cfg(not(target_family = "wasm"))]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
struct Summary {
    base: u64,
    total: u64,
    data_len: usize,
    data_preview: String,
    resume: Option<String>,
    markers: Vec<String>,
}

fn describe_resume(resume: &dragent_host::screen_protocol::TerminalResume) -> String {
    let mut emulator = dragent_terminal::Emulator::with_scrollback(24, 80, 2_000);
    match emulator.restore_display_checkpoint(&resume.display) {
        Ok(()) => {
            let alt = emulator.alt_screen_active();
            let lines: Vec<String> = if alt {
                emulator
                    .alt_screen_all_lines()
                    .iter()
                    .map(|l| l.plain_text())
                    .collect()
            } else {
                emulator
                    .grid()
                    .screen_styled_lines()
                    .iter()
                    .map(|l| l.plain_text())
                    .collect()
            };
            let dims = emulator.dimensions();
            let shown: Vec<String> = lines
                .iter()
                .filter(|l| !l.trim().is_empty())
                .take(4)
                .cloned()
                .collect();
            format!(
                "command={:?} shell_ready={} starting={:?} cwd={:?} alt={} dims={:?} first_lines={shown:?}",
                resume.command, resume.shell_ready, resume.starting, resume.cwd, alt, dims
            )
        }
        Err(e) => format!(
            "command={:?} shell_ready={} starting={:?} decode_error={e}",
            resume.command, resume.shell_ready, resume.starting
        ),
    }
}

fn markers_of(chunk: &dragent_host::TerminalChunk) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(ops) = &chunk.operations {
        for op in ops.iter() {
            if let dragent_terminal::operations::Operation::Osc(payload) = op {
                let text = String::from_utf8_lossy(payload);
                for needle in ["7979;precmd", "7979;preexec", "133;"] {
                    if text.contains(needle) {
                        out.push(text.chars().take(80).collect());
                        break;
                    }
                }
            }
        }
    }
    out
}

struct Collector {
    stop: Arc<AtomicBool>,
    chunks: Arc<Mutex<Vec<Summary>>>,
    last_total: Arc<Mutex<u64>>,
}

impl Collector {
    fn new() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(false)),
            chunks: Arc::new(Mutex::new(Vec::new())),
            last_total: Arc::new(Mutex::new(0)),
        }
    }
    fn summaries(&self) -> Vec<Summary> {
        self.chunks.lock().unwrap().clone()
    }
    fn total(&self) -> u64 {
        *self.last_total.lock().unwrap()
    }
    fn wait_for(&self, what: &str, timeout: Duration, pred: impl Fn(&[Summary]) -> bool) {
        let deadline = Instant::now() + timeout;
        loop {
            if pred(&self.summaries()) {
                return;
            }
            if Instant::now() >= deadline {
                dump(&format!("timeout waiting for {what}"), &self.summaries());
                panic!("timed out waiting for {what}");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn spawn_stream(
    client: dragent_host::HostClient,
    workspace: String,
    session: String,
    offset: u64,
) -> Collector {
    let collector = Collector::new();
    let stop = collector.stop.clone();
    let chunks = collector.chunks.clone();
    let last_total = collector.last_total.clone();
    std::thread::spawn(move || {
        let result = client.stream_terminal_operations(&workspace, &session, offset, |chunk| {
            *last_total.lock().unwrap() = chunk.total;
            let preview: String = String::from_utf8_lossy(&chunk.data)
                .chars()
                .map(|c| if c.is_control() { '·' } else { c })
                .take(120)
                .collect();
            chunks.lock().unwrap().push(Summary {
                base: chunk.base,
                total: chunk.total,
                data_len: chunk.data.len(),
                data_preview: preview,
                resume: chunk.resume.as_ref().map(describe_resume),
                markers: markers_of(&chunk),
            });
            !stop.load(Ordering::Relaxed)
        });
        if let Err(e) = result {
            eprintln!("[probe] stream ended: {e}");
        }
    });
    collector
}

fn dump(label: &str, summaries: &[Summary]) {
    println!("== {label}: {} chunks", summaries.len());
    for (i, s) in summaries.iter().enumerate().take(12) {
        println!(
            "  [{i}] base={} total={} data_len={} data={:?} resume={} markers={:?}",
            s.base,
            s.total,
            s.data_len,
            s.data_preview,
            s.resume.as_deref().unwrap_or("-"),
            s.markers
        );
    }
}

fn dump_snapshot(label: &str, client: &dragent_host::HostClient, ws: &str, sid: &str) {
    match client.read_terminal_screen(ws, sid) {
        Ok(screen) => {
            let lines: Vec<String> = screen
                .lines
                .iter()
                .map(|row| {
                    row.spans
                        .iter()
                        .map(|sp| sp.text.as_str())
                        .collect::<String>()
                })
                .filter(|l| !l.trim().is_empty())
                .take(4)
                .collect();
            println!(
                "[probe] snapshot {label}: alt={} rows={} cols={} offset={} lines={lines:?}",
                screen.alternate_screen, screen.rows, screen.cols, screen.output_offset
            );
        }
        Err(e) => println!("[probe] snapshot {label} failed: {e}"),
    }
}

fn ssh_host() -> dragent_host::remote::SshHost {
    // The machine comes only from the environment: LIVE_SSH_HOST and
    // LIVE_SSH_KEY are required, LIVE_SSH_USER is optional.
    dragent_host::remote::SshHost {
        host: std::env::var("LIVE_SSH_HOST").expect("set LIVE_SSH_HOST to the machine to probe"),
        name: String::new(),
        proxy_jump: None,
        user: std::env::var("LIVE_SSH_USER").ok(),
        port: None,
        identity_file: Some(
            std::env::var_os("LIVE_SSH_KEY")
                .map(PathBuf::from)
                .expect("set LIVE_SSH_KEY to the SSH key for LIVE_SSH_HOST"),
        ),
        config_file: Some(PathBuf::from("/dev/null")),
        forward_agent: false,
        authentication: Default::default(),
        proxy_command: None,
        identity_agent: None,
    }
}

struct CloseOnDrop {
    client: dragent_host::HostClient,
    workspace: String,
    session: String,
}

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let _ = self.client.close_terminal(&self.workspace, &self.session);
        println!("[probe] terminal closed");
    }
}

#[test]
#[ignore = "live probe: needs SSH to the test machine; creates and closes its own terminals"]
fn probe_resume_frames_idle_and_htop() {
    let client = dragent_host::HostClient::connect_remote(ssh_host()).unwrap();
    println!(
        "[probe] connected, endpoint token len={}",
        client.endpoint().token.len()
    );

    // ── A: idle prompt, then reattach at the current offset ──────────────
    let (ws, _home, session) = client
        .create_tab_terminal(&remote_home(), &remote_home(), None, None, 80, 24)
        .unwrap();
    let sid = session.id.clone();
    let _guard = CloseOnDrop {
        client: client.clone(),
        workspace: ws.clone(),
        session: sid.clone(),
    };
    let c1 = spawn_stream(client.clone(), ws.clone(), sid.clone(), 0);
    c1.wait_for("first resume", Duration::from_secs(20), |s| {
        s.iter().any(|c| c.resume.is_some())
    });
    client
        .send_terminal_input(&ws, &sid, b"echo probe-a\n")
        .unwrap();
    c1.wait_for("echo precmd", Duration::from_secs(20), |s| {
        s.iter()
            .any(|c| c.markers.iter().any(|m| m.starts_with("7979;precmd")))
    });
    dump_snapshot("A idle before detach", &client, &ws, &sid);
    std::thread::sleep(Duration::from_millis(500));
    let off = c1.total();
    c1.stop.store(true, Ordering::Relaxed);
    println!("[probe] A idle: detaching at offset {off}");
    let c2 = spawn_stream(client.clone(), ws.clone(), sid.clone(), off);
    std::thread::sleep(Duration::from_secs(3));
    dump("A reattach-at-offset (idle)", &c2.summaries());
    dump_snapshot("A idle after reattach", &client, &ws, &sid);
    c2.stop.store(true, Ordering::Relaxed);
    let _ = client.close_terminal(&ws, &sid);
    println!("[probe] A terminal closed");

    // ── B/C: htop running, reattach; then htop quits while detached ──────
    let (ws, _home, session) = client
        .create_tab_terminal(&remote_home(), &remote_home(), None, None, 80, 24)
        .unwrap();
    let sid = session.id.clone();
    let _guard = CloseOnDrop {
        client: client.clone(),
        workspace: ws.clone(),
        session: sid.clone(),
    };
    let c1 = spawn_stream(client.clone(), ws.clone(), sid.clone(), 0);
    c1.wait_for("first resume", Duration::from_secs(20), |s| {
        s.iter().any(|c| c.resume.is_some())
    });
    client.send_terminal_input(&ws, &sid, b"htop\n").unwrap();
    c1.wait_for("htop preexec", Duration::from_secs(20), |s| {
        s.iter()
            .any(|c| c.markers.iter().any(|m| m.contains("preexec")))
    });
    std::thread::sleep(Duration::from_secs(2));
    dump_snapshot("B htop before detach", &client, &ws, &sid);
    let off = c1.total();
    c1.stop.store(true, Ordering::Relaxed);
    println!("[probe] B htop running: detaching at offset {off}");
    let c2 = spawn_stream(client.clone(), ws.clone(), sid.clone(), off);
    std::thread::sleep(Duration::from_secs(3));
    dump("B reattach-at-offset (htop still running)", &c2.summaries());
    dump_snapshot("B htop after reattach", &client, &ws, &sid);
    // Quit htop while DETACHED (no stream attached), then reattach.
    c2.stop.store(true, Ordering::Relaxed);
    let off2 = c2.total();
    client.send_terminal_input(&ws, &sid, b"q").unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let alt = client
            .read_terminal_screen(&ws, &sid)
            .map(|s| s.alternate_screen)
            .unwrap_or(false);
        if !alt {
            break;
        }
        assert!(Instant::now() < deadline, "htop did not exit");
        std::thread::sleep(Duration::from_millis(200));
    }
    dump_snapshot("C after htop exit while detached", &client, &ws, &sid);
    println!("[probe] C htop exited while detached; reattaching at offset {off2}");
    let c3 = spawn_stream(client.clone(), ws.clone(), sid.clone(), off2);
    std::thread::sleep(Duration::from_secs(3));
    dump("C reattach-at-offset (after htop exit)", &c3.summaries());
    dump_snapshot("C idle after reattach", &client, &ws, &sid);
    c3.stop.store(true, Ordering::Relaxed);
    let _ = client.close_terminal(&ws, &sid);
    println!("[probe] B terminal closed");
}

/// Where the probe's terminals start on the machine (LIVE_SSH_CWD, else `/tmp`).
fn remote_home() -> String {
    std::env::var("LIVE_SSH_CWD").unwrap_or_else(|_| "/tmp".into())
}
