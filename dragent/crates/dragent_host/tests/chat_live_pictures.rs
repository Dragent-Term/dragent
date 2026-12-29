//! Does a real agent see the pictures it takes, and does the chat show them?
//! Dragent itself has to run, for its browser; run by hand:
//!
//! ```text
//! CHAT_LIVE=claude CHAT_LIVE_HOME=/data/folder/of/the/running/app \
//!     cargo test -p dragent_host --test chat_live_pictures -- --ignored --nocapture
//! ```
#![cfg(unix)]

mod live_rig;

use dragent_host::chat::{Access, ChatEvent, ChatRequest};
use live_rig::*;

/// The page writes a word with a script, so that reading the file alone
/// doesn't give it away at a glance.
const PAGE: &str = "<!doctype html><title>Card</title>
<body style=\"font:20px sans-serif\"><h1 id=t>Welcome</h1><p id=w style=\"font-size:64px\"></p>
<script>document.getElementById('w').textContent=[78,69,75,75,65,82].map((c,i)=>String.fromCharCode(c+[1,-4,0,-1,0,0][i])).join('')</script>";
/// What the script above writes.
const WORD: &str = "oakjar";

/// `folder`, served to the browser until dropped.
struct Site {
    server: std::process::Child,
    address: String,
}

impl Site {
    fn of(folder: std::path::PathBuf) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let server = std::process::Command::new("python3")
            .args(["-m", "http.server", &port.to_string(), "--bind", "127.0.0.1"])
            .current_dir(folder)
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        Self { server, address: format!("http://127.0.0.1:{port}/") }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// The pictures the chat shows after entry `seq`.
fn pictures(app: &App, seq: u64) -> Vec<std::path::PathBuf> {
    let entries = app.entries().into_iter().filter(|entry| entry.seq > seq);
    let images = entries.filter_map(|entry| match entry.event {
        ChatEvent::ToolUpdate { images, .. } => Some(images),
        _ => None,
    });
    images.flatten().collect()
}

fn show(app: &App, seq: u64) {
    for entry in app.entries().iter().filter(|entry| entry.seq > seq) {
        let line = format!("{:?}", entry.event);
        eprintln!("   {}", line.chars().take(400).collect::<String>());
    }
}

#[test]
#[ignore = "talks to a real agent, with the app running"]
fn a_real_agent_sees_the_page_and_so_does_the_person() {
    let rig = Rig::in_running_app();
    std::fs::write(rig.work().join("index.html"), PAGE).unwrap();
    let chat = rig.create(Access::Full);
    let app = rig.open(chat);
    let site = Site::of(rig.work());

    app.send(&format!(
        "Open {} (index.html of this folder) in Dragent's browser (browser_open, or `dragent browser open`), take a screenshot of it \
         with Dragent's own tool, and look at the picture. Reply with the big word under the heading, nothing else.",
        site.address
    ));
    let end = app.end_of(1);
    show(&app, 0);
    let shown = pictures(&app, 0);
    let said = app.said().to_lowercase();
    eprintln!("RESULT asked: {end:?}, {} pictures, saw the word: {}", shown.len(), said.contains(WORD));

    let before = app.entries().last().map_or(0, |entry| entry.seq);
    app.send("In index.html make the heading red and centred.");
    let end = app.end_of(2);
    show(&app, before);
    let unasked = pictures(&app, before);
    eprintln!("RESULT unasked: {end:?}, {} pictures", unasked.len());
    let _ = app.ask(ChatRequest::Close { chat });

    assert!(said.contains(WORD), "it didn't see the picture");
    assert!(!shown.is_empty(), "the chat shows no picture");
    assert!(shown.iter().chain(&unasked).all(|picture| picture.is_file()));
}
