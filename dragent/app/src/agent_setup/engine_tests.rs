use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use super::*;

/// An agent whose installer and sign-in are small scripts.
#[derive(Default)]
struct Pretend {
    installed: AtomicBool,
    signed_in: Arc<AtomicBool>,
    /// What its sign-in does.
    script: &'static str,
    /// Its installer fails with this.
    broken: Option<&'static str>,
    /// It is there all the same.
    there: bool,
    no_node: bool,
    /// It says whether it is signed in while it signs in.
    tells: bool,
    ready: AtomicBool,
}

impl World for Pretend {
    fn installed(&self, _: PromptAgent) -> Installed {
        if self.installed.load(Ordering::SeqCst) { Installed::Yes } else { Installed::No { needs_node: self.no_node } }
    }
    fn install(&self, _: PromptAgent) -> Result<(), String> {
        self.installed.store(self.there, Ordering::SeqCst);
        if let Some(why) = self.broken {
            return Err(why.into());
        }
        self.installed.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn lets_in(&self, _: PromptAgent, _: bool) -> Option<bool> {
        Some(self.signed_in.load(Ordering::SeqCst))
    }
    fn can_tell(&self, _: PromptAgent) -> bool {
        self.tells
    }
    fn sign_in(&self, _: PromptAgent) -> Result<(Quiet, mpsc::Receiver<Said>), String> {
        let words = ["sh", "-c", self.script].map(std::ffi::OsString::from);
        let (quiet, heard) = dragent_pty::run_quietly(&words, &[], std::path::Path::new("/")).unwrap();
        let (tell, passed) = mpsc::channel();
        let signed_in = self.signed_in.clone();
        std::thread::spawn(move || {
            while let Ok(said) = heard.recv() {
                if matches!(&said, Said::Output(text) if text.contains("Welcome")) {
                    signed_in.store(true, Ordering::SeqCst);
                }
                if tell.send(said).is_err() {
                    return;
                }
            }
        });
        Ok((quiet, passed))
    }
    fn ready(&self, _: PromptAgent) {
        self.ready.store(true, Ordering::SeqCst);
    }
}

const AGENT: PromptAgent = PromptAgent::Codex;

fn until(engine: &Engine, wanted: impl Fn(&Stage) -> bool) -> Stage {
    let began = Instant::now();
    loop {
        let stage = engine.stage(AGENT);
        if wanted(&stage) {
            return stage;
        }
        assert!(began.elapsed() < Duration::from_secs(15), "still {stage:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn over(stage: &Stage) -> bool {
    matches!(stage, Stage::Ready | Stage::Failed { .. })
}

#[test]
fn it_installs_shows_the_page_takes_the_code_and_is_ready() {
    let world = Arc::new(Pretend {
        script: "echo 'If it did not open, visit:'; echo https://example.com/sign?in=1; printf 'Paste code here > '; read code; [ \"$code\" = right ] && echo Welcome",
        ..Default::default()
    });
    let engine = Engine::new(world.clone());
    let news = engine.listen();
    engine.begin(AGENT);
    let stage = until(&engine, |stage| matches!(stage, Stage::SigningIn(now) if now.asks_code));
    let Stage::SigningIn(now) = stage else { unreachable!() };
    assert_eq!(now.url.as_deref(), Some("https://example.com/sign?in=1"));
    assert!(!world.ready.load(Ordering::SeqCst));
    engine.answer(AGENT, " right\n");
    assert_eq!(until(&engine, over), Stage::Ready);
    assert!(world.ready.load(Ordering::SeqCst) && engine.was_installed(AGENT) && news.try_recv().is_ok());
}

#[test]
fn one_that_keeps_running_is_ready_once_the_person_is_in() {
    let world = Pretend { script: "echo Welcome; sleep 60", tells: true, ..Default::default() };
    let engine = Engine::new(Arc::new(world));
    engine.begin(AGENT);
    assert_eq!(until(&engine, over), Stage::Ready);
}

#[test]
fn a_refused_sign_in_says_why() {
    let world = Pretend { script: "echo 'Error: access denied by your organisation'; exit 1", ..Default::default() };
    let engine = Engine::new(Arc::new(world));
    engine.begin(AGENT);
    let Stage::Failed { why, get_node } = until(&engine, over) else { panic!("it wasn't signed in") };
    assert_eq!((why.as_str(), get_node), ("Error: access denied by your organisation", false));
}

#[test]
fn without_node_the_installer_is_not_tried() {
    let world = Arc::new(Pretend { no_node: true, broken: Some("npm: command not found"), ..Default::default() });
    let engine = Engine::new(world);
    engine.begin(AGENT);
    assert!(matches!(until(&engine, over), Stage::Failed { get_node: true, why } if why.contains("Node.js")));
}

#[test]
fn an_installer_that_fails_after_its_work_is_done_stops_nothing() {
    let world = Pretend { broken: Some("Checksum verification failed"), there: true, script: "echo Welcome", ..Default::default() };
    let engine = Engine::new(Arc::new(world));
    engine.begin(AGENT);
    assert_eq!(until(&engine, over), Stage::Ready);
}

#[test]
fn a_failed_install_can_be_tried_again() {
    let engine = Engine::new(Arc::new(Pretend { broken: Some("The disk is full."), ..Default::default() }));
    engine.begin(AGENT);
    assert!(matches!(until(&engine, over), Stage::Failed { get_node: false, why } if why == "The disk is full."));
    engine.begin(AGENT);
    assert!(engine.stage(AGENT).busy() || over(&engine.stage(AGENT)));
}

#[test]
fn stopping_ends_the_sign_in_and_what_it_says_later_is_ignored() {
    let world = Pretend { installed: true.into(), script: "echo https://example.com/a; sleep 60", ..Default::default() };
    let engine = Engine::new(Arc::new(world));
    engine.begin(AGENT);
    until(&engine, |stage| matches!(stage, Stage::SigningIn(now) if now.url.is_some()));
    engine.stop(AGENT);
    assert_eq!(engine.stage(AGENT), Stage::SignedOut);
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(engine.stage(AGENT), Stage::SignedOut);
}

#[test]
fn looking_changes_nothing() {
    let engine = Engine::new(Arc::new(Pretend::default()));
    assert_eq!(engine.stage(AGENT), Stage::Looking);
    engine.look(vec![AGENT]);
    assert_eq!(until(&engine, |stage| *stage != Stage::Looking), Stage::Missing);
    let engine = Engine::new(Arc::new(Pretend { installed: true.into(), ..Default::default() }));
    engine.look(vec![AGENT]);
    assert_eq!(until(&engine, |stage| *stage != Stage::Looking), Stage::SignedOut);
}

#[test]
fn a_code_to_type_on_the_page_is_told_from_other_words() {
    let github = "! First copy your one-time code: 4F2A-9C1D\nPress Enter to open https://github.com/login/device";
    assert_eq!(code_to_type(github).as_deref(), Some("4F2A-9C1D"));
    assert!(waits_for_enter(github));
    assert_eq!(code_to_type("codex version GPT-5 is ready"), None);
    assert_eq!(code_to_type("Enter the code XKCD-QRST."), Some("XKCD-QRST".into()));
    assert!(!waits_for_enter("Paste the authorization code and press Enter:"));
}

#[test]
fn a_sign_in_that_says_nothing_useful_is_shown_in_its_own_words() {
    assert_eq!(read("Which region?", Duration::from_secs(1)).says, None);
    assert_eq!(read("Which region?\n\n1 US\n2 EU", Duration::from_secs(30)).says.as_deref(), Some("Which region?\n1 US\n2 EU"));
    assert_eq!(read("https://example.com/a", Duration::from_secs(30)).says, None);
}

/// `HOME=<empty folder> DRAGENT_SET_UP=codex <tests> real_agent --ignored --nocapture`
#[test]
#[ignore = "downloads and starts a real agent: only in an empty home folder"]
fn a_real_agent_goes_from_nothing_to_its_sign_in() {
    let key = std::env::var("DRAGENT_SET_UP").expect("which agent");
    assert!(dirs::home_dir().unwrap().join("throwaway").exists(), "not in a real home");
    let agent = PromptAgent::ALL.into_iter().find(|agent| agent.command_key() == key).unwrap();
    let engine = Engine::new(Arc::new(super::super::world::ThisComputer));
    engine.look(vec![agent]);
    let (began, mut last) = (Instant::now(), Stage::Looking);
    engine.begin(agent);
    while began.elapsed() < Duration::from_secs(100) {
        let now = engine.stage(agent);
        if now != last {
            println!("{:>3}s {now:?}", began.elapsed().as_secs());
            last = now;
        }
        if over(&last) || matches!(&last, Stage::SigningIn(how) if how.url.is_some() || how.shows_code.is_some() || how.says.is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));
    println!("at last {:?}", engine.stage(agent));
    engine.stop(agent);
}
