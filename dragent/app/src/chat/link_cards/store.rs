//! What a chat knows about its links: which named files are there, what
//! state its pull requests are in, what its web pages say, and which link
//! the pointer rests on. Lookups and fetches run in the background and
//! report through an inbox the tab empties each frame; nothing here touches
//! the disk, a process or the network on the interface thread directly.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use dragent_viewer::terminal::render::block_output::{
    find_terminal_links, split_path_suffix, TerminalLinkKind,
};
use dragent_viewer::terminal::render::markdown_links::{LinkScopeData, RepoRef};

use super::page::{fetch_page, PageInfo};
use super::pull::{classify, fetch, shorthand_refs, PullInfo, PullRef, RefKind};

/// What a background job found, for the tab to take in.
enum Done {
    Folder(bool),
    /// The files and pull requests a reply names.
    Named { files: Vec<String>, pulls: Vec<PullRef> },
    /// (host, owner, name) of the chat folder's repository, when it has one.
    Repo(Option<(String, String, String)>),
    /// The files asked about, and which of them are there.
    Files { asked: Vec<String>, there: Vec<String> },
    Pull(String, PullRef, Result<PullInfo, String>),
    Page(String, Result<PageInfo, String>),
}

/// Findings on their way to the tab, which each one wakes.
#[derive(Clone)]
struct Inbox {
    done: Arc<Mutex<VecDeque<Done>>>,
    wake: async_channel::Sender<()>,
}

fn put(inbox: &Inbox, done: Done) {
    inbox
        .done
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push_back(done);
    // One waiting wake-up is enough.
    let _ = inbox.wake.try_send(());
}

/// What an address's hover card would be.
#[derive(Clone, Debug, PartialEq)]
pub enum HoverKind {
    Pull(PullRef),
    Page(String),
}

/// The link under the pointer, and how far its card has got.
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub target: String,
    pub kind: HoverKind,
    /// Where the pointer is, in window coordinates.
    pub at: (f32, f32),
    /// The pointer rested half a second: fetches are under way, card open.
    pub rested: bool,
    pub open: bool,
    /// The pointer left the link: the card closes unless it is on the card.
    pub pointer_off: bool,
}

pub struct Store {
    folder: PathBuf,
    inbox: Inbox,
    /// `None` until asked: the folder is checked in the background, and a
    /// chat with no local folder keeps links as they were.
    local: Option<bool>,
    /// Path forms as written that exist; the snapshot is what the renderer
    /// reads.
    known: HashSet<String>,
    known_snapshot: Rc<HashSet<String>>,
    /// Written forms already asked about, so each is looked up once.
    candidates: HashSet<String>,
    /// Reply keys scanned, with the length their text had then.
    scanned: HashMap<String, usize>,
    repo: Option<Rc<RepoRef>>,
    /// Fetched pull tones by every spelling of their address.
    tones: HashMap<String, u8>,
    tones_snapshot: Rc<HashMap<String, u8>>,
    pulls: HashMap<String, PullInfo>,
    pulls_inflight: HashSet<String>,
    pull_seen: HashSet<String>,
    pages: HashMap<String, PageInfo>,
    pages_inflight: HashSet<String>,
    hover: Option<Hover>,
    card_hovered: bool,
    window: (f32, f32),
}

const BATCH: usize = 128;

impl Store {
    /// With what wakes the tab when something was found.
    pub fn new(folder: PathBuf) -> (Self, async_channel::Receiver<()>) {
        let (wake, found) = async_channel::bounded(1);
        let inbox = Inbox { done: Arc::default(), wake };
        let store = Store {
            folder: folder.clone(),
            inbox: inbox.clone(),
            local: None,
            known: HashSet::new(),
            known_snapshot: Rc::new(HashSet::new()),
            candidates: HashSet::new(),
            scanned: HashMap::new(),
            repo: None,
            tones: HashMap::new(),
            tones_snapshot: Rc::new(HashMap::new()),
            pulls: HashMap::new(),
            pulls_inflight: HashSet::new(),
            pull_seen: HashSet::new(),
            pages: HashMap::new(),
            pages_inflight: HashSet::new(),
            hover: None,
            card_hovered: false,
            window: (1200.0, 800.0),
        };
        let (folder_probe, inbox_probe) = (folder.clone(), inbox.clone());
        crate::bg::detach(move || {
            put(&inbox_probe, Done::Folder(folder_probe.is_dir()));
        });
        let inbox_repo = inbox.clone();
        crate::bg::detach(move || {
            let repo = dragent_host::github::repository_url(&folder).and_then(|url| {
                let segs: Vec<&str> = url.split('/').filter(|s| !s.is_empty()).collect();
                (segs.len() >= 4).then(|| {
                    (
                        segs[1].to_string(),
                        segs[2].to_string(),
                        segs[3].to_string(),
                    )
                })
            });
            put(&inbox_repo, Done::Repo(repo));
        });
        (store, found)
    }

    pub fn window(&self) -> (f32, f32) {
        self.window
    }

    pub fn set_window(&mut self, window: (f32, f32)) {
        self.window = window;
    }

    /// Take in what the background found. `true` when what is drawn should
    /// change: a file now known there, a tone fetched.
    pub fn poll(&mut self) -> bool {
        let mut layout = false;
        loop {
            let done = self
                .inbox
                .done
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .pop_front();
            let Some(done) = done else { break };
            match done {
                Done::Folder(local) => {
                    layout |= self.local != Some(local);
                    self.local = Some(local);
                }
                Done::Named { files, pulls } => self.look_up(files, pulls),
                Done::Repo(repo) => {
                    self.repo =
                        repo.map(|(host, owner, name)| Rc::new(RepoRef { host, owner, name }));
                    // Shorthands read against the repository: scan afresh.
                    self.scanned.clear();
                    layout = true;
                }
                Done::Files { asked, there } => {
                    let mut news = false;
                    for path in asked.iter().filter(|path| !there.contains(path)) {
                        news |= self.known.remove(path);
                    }
                    for path in there {
                        news |= self.known.insert(path);
                    }
                    if news {
                        layout = true;
                        self.known_snapshot = Rc::new(self.known.clone());
                    }
                }
                Done::Pull(key, reference, Ok(info)) => {
                    self.pulls_inflight.remove(&key);
                    let tone = info.state.tone();
                    for spelling in reference.spellings() {
                        self.tones.insert(spelling, tone);
                    }
                    self.tones.insert(info.url.clone(), tone);
                    self.tones_snapshot = Rc::new(self.tones.clone());
                    self.pulls.insert(key, info);
                    layout = true;
                }
                Done::Pull(key, reference, Err(_)) => {
                    self.pulls_inflight.remove(&key);
                    if !self.pulls.contains_key(&key) {
                        self.nothing_to_show(&HoverKind::Pull(reference));
                    }
                }
                Done::Page(url, Ok(info)) => {
                    self.pages_inflight.remove(&url);
                    self.pages.insert(url, info);
                    layout = true;
                }
                Done::Page(url, Err(_)) => {
                    self.pages_inflight.remove(&url);
                    self.nothing_to_show(&HoverKind::Page(url));
                }
            }
        }
        layout
    }

    /// What the card waited for can't be had: it closes.
    fn nothing_to_show(&mut self, kind: &HoverKind) {
        if self.hover.as_ref().is_some_and(|hover| hover.kind == *kind) {
            self.clear_hover();
        }
    }

    /// What a render in progress reads.
    pub fn scope_data(
        &self,
        hover: Option<
            Rc<dyn Fn(&str, bool, warpui::geometry::vector::Vector2F, &mut warpui::EventContext)>,
        >,
    ) -> LinkScopeData {
        LinkScopeData {
            gate_files: self.local != Some(false),
            known_files: self.known_snapshot.clone(),
            repo: self.repo.clone(),
            pull_tones: self.tones_snapshot.clone(),
            hover,
        }
    }

    /// Note the file paths and pull links in one settled reply text, and
    /// look up the ones not yet known. `key` names the text: another text
    /// needs another, or each would be read again for the other. Reading and
    /// looking happen in the background.
    pub fn scan(&mut self, key: &str, text: &str) {
        if self.scanned.get(key) == Some(&text.len()) {
            return;
        }
        self.scanned.insert(key.to_string(), text.len());
        let (text, repo) = (text.to_string(), self.repo.as_deref().cloned());
        let inbox = self.inbox.clone();
        crate::bg::detach(move || {
            let (files, pulls) = named_in(&text, repo.as_ref());
            if !(files.is_empty() && pulls.is_empty()) {
                put(&inbox, Done::Named { files, pulls });
            }
        });
    }

    fn look_up(&mut self, files: Vec<String>, pulls: Vec<PullRef>) {
        let mut fresh = files;
        fresh.retain(|path| self.local != Some(false) && self.candidates.insert(path.clone()));
        for reference in pulls {
            self.queue_pull(reference);
        }
        for batch in fresh.chunks(BATCH) {
            let (folder, inbox, batch) = (self.folder.clone(), self.inbox.clone(), batch.to_vec());
            crate::bg::detach(move || {
                let there = crate::workspace::open_named::those_there(&batch, &folder);
                put(&inbox, Done::Files { asked: batch, there });
            });
        }
    }

    fn repo_host(&self) -> Option<&str> {
        self.repo.as_ref().map(|repo| repo.host.as_str())
    }

    /// Fetch `reference` if it is this chat's own repository and not already
    /// on its way. Background only.
    pub fn queue_pull(&mut self, reference: PullRef) -> bool {
        let key = reference.key();
        if self.pull_seen.contains(&key) {
            return false;
        }
        let fetchable = self
            .repo
            .as_ref()
            .is_some_and(|repo| reference.matches_repo(repo));
        if !fetchable {
            return false;
        }
        self.pull_seen.insert(key.clone());
        self.pulls_inflight.insert(key.clone());
        let (folder, inbox) = (self.folder.clone(), self.inbox.clone());
        crate::bg::detach(move || {
            let got = fetch(&folder, &reference);
            put(&inbox, Done::Pull(key, reference, got));
        });
        true
    }

    pub fn pull_info(&self, reference: &PullRef) -> Option<&PullInfo> {
        self.pulls.get(&reference.key())
    }

    pub fn page_info(&self, url: &str) -> Option<&PageInfo> {
        self.pages.get(url)
    }

    // ── The pointer ──

    fn kind_of(&self, target: &str) -> Option<HoverKind> {
        if !(target.contains("://") || target.starts_with("mailto:")) {
            return None;
        }
        // Another project's can't be read here; its page still can.
        let ours = |reference: &PullRef| self.repo.as_ref().is_some_and(|repo| reference.matches_repo(repo));
        if let Some(reference) = classify(target, self.repo_host()).filter(ours) {
            return Some(HoverKind::Pull(reference));
        }
        crate::chat::media::check_web_url(target)
            .ok()
            .map(|_| HoverKind::Page(target.to_string()))
    }

    /// The pointer came onto a link. Returns whether a card can follow.
    pub fn hover_enter(&mut self, target: &str, at: (f32, f32)) -> bool {
        let Some(kind) = self.kind_of(target) else {
            self.hover = None;
            self.card_hovered = false;
            return false;
        };
        if let HoverKind::Pull(reference) = &kind {
            let reference = reference.clone();
            self.queue_pull(reference);
        }
        self.hover = Some(Hover {
            target: target.to_string(),
            kind,
            at,
            rested: false,
            open: false,
            pointer_off: false,
        });
        self.card_hovered = false;
        true
    }

    /// The pointer left the link: the card stays until the leave check.
    pub fn hover_leave(&mut self, target: &str) {
        if self
            .hover
            .as_ref()
            .is_some_and(|hover| hover.target == target)
        {
            if let Some(hover) = &mut self.hover {
                hover.pointer_off = true;
            }
        }
    }

    /// The pointer rested: fetch what a card needs and open it. `true` when
    /// the card opened.
    pub fn rest(&mut self, target: &str) -> bool {
        let Some(hover) = self.hover.clone() else {
            return false;
        };
        if hover.target != target || hover.pointer_off {
            return false;
        }
        let open = match &hover.kind {
            HoverKind::Pull(reference) => {
                let key = reference.key();
                self.pulls.contains_key(&key)
                    || self.pulls_inflight.contains(&key)
                    || self.queue_pull(reference.clone())
            }
            HoverKind::Page(url) => {
                if !self.pages_inflight.contains(url) && !self.pages.contains_key(url) {
                    self.pages_inflight.insert(url.clone());
                    let (inbox, url) = (self.inbox.clone(), url.clone());
                    crate::bg::detach(move || {
                        let got = fetch_page(&url);
                        put(&inbox, Done::Page(url, got));
                    });
                }
                true
            }
        };
        if let Some(hover) = &mut self.hover {
            hover.rested = true;
            hover.open = open;
        }
        open
    }

    /// The pointer is on the card itself, or left it.
    pub fn card_hover(&mut self, on: bool) {
        self.card_hovered = on;
    }

    /// After the grace: close unless the pointer is on the card. `true`
    /// when it closed.
    pub fn leave_check(&mut self, target: &str) -> bool {
        let gone = self
            .hover
            .as_ref()
            .is_some_and(|hover| hover.target == target && hover.pointer_off && !self.card_hovered);
        if gone {
            self.hover = None;
            self.card_hovered = false;
        }
        gone
    }

    pub fn clear_hover(&mut self) -> bool {
        let had = self.hover.take().is_some();
        self.card_hovered = false;
        had
    }

    pub fn hover(&self) -> Option<&Hover> {
        self.hover.as_ref()
    }

    pub fn hover_target(&self) -> Option<String> {
        self.hover.as_ref().map(|hover| hover.target.clone())
    }

    /// A turn ended: files may have come and gone, pull states moved. The
    /// next draws look everything up again; what is known stands until then.
    pub fn turn_ended(&mut self) {
        self.candidates.clear();
        self.scanned.clear();
        self.pull_seen = self.pulls_inflight.clone();
    }
}

/// The files and pull requests `text` names.
fn named_in(text: &str, repo: Option<&RepoRef>) -> (Vec<String>, Vec<PullRef>) {
    let (mut files, mut pulls) = (Vec::new(), Vec::new());
    for found in find_terminal_links(text) {
        match found.kind {
            TerminalLinkKind::FilePath { raw, .. } => {
                let path = split_path_suffix(&raw).0;
                if !path.is_empty() {
                    files.push(path.to_string());
                }
            }
            TerminalLinkKind::Url(url) => {
                pulls.extend(classify(&url, repo.map(|repo| repo.host.as_str())));
            }
        }
    }
    if let Some(repo) = repo {
        pulls.extend(shorthand_refs(text, repo));
    }
    (files, pulls)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let folder =
            std::env::temp_dir().join(format!("dragent-link-store-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Store::new(folder).0
    }

    fn repo() -> Rc<RepoRef> {
        Rc::new(RepoRef {
            host: "github.com".into(),
            owner: "o".into(),
            name: "r".into(),
        })
    }

    #[test]
    fn a_remote_folder_keeps_links_as_they_were() {
        let mut store = store();
        assert!(store.scope_data(None).gate_files);
        store.local = Some(false);
        let data = store.scope_data(None);
        assert!(!data.gate_files);
        assert!(data.known_files.is_empty());
    }

    #[test]
    fn found_files_join_the_scope_the_renderer_reads() {
        let mut store = store();
        put(&store.inbox, Done::Files { asked: vec!["src/main.rs".into()], there: vec!["src/main.rs".into()] });
        assert!(store.poll());
        let data = store.scope_data(None);
        assert!(data.known_files.contains("src/main.rs"));
        assert!(!data.known_files.contains("src/other.rs"));
    }

    #[test]
    fn a_file_named_without_its_folders_is_a_link_too() {
        let held = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(held.path().join("src/pay")).unwrap();
        std::fs::write(held.path().join("src/pay/checkout.ts"), "a").unwrap();
        let (mut store, _found) = Store::new(held.path().to_path_buf());
        store.scan("reply", "`checkout.ts:12` and pay/checkout.ts are right, gone.ts is not");
        for _ in 0..200 {
            store.poll();
            if !store.known.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let known = store.scope_data(None).known_files;
        assert!(known.contains("checkout.ts") && known.contains("pay/checkout.ts"), "{known:?}");
        assert_eq!(known.len(), 2, "{known:?}");
    }

    #[test]
    fn a_text_is_read_once_until_a_turn_ends() {
        let mut store = store();
        store.scan("reply", "see src/main.rs");
        assert_eq!(store.scanned.len(), 1);
        let reads = |store: &Store| Arc::strong_count(&store.inbox.done);
        while reads(&store) > 1 {
            std::thread::yield_now();
        }
        store.scan("reply", "see src/main.rs");
        assert_eq!(reads(&store), 1, "nothing was started");
        store.turn_ended();
        assert!(store.scanned.is_empty());
    }

    #[test]
    fn a_fetched_pull_colours_every_spelling_of_its_link() {
        let mut store = store();
        store.repo = Some(repo());
        let reference = classify("https://github.com/o/r/pull/12", None).unwrap();
        assert_eq!(reference.kind, RefKind::Pull);
        let info = PullInfo {
            kind: RefKind::Pull,
            number: 12,
            title: "Add thing".into(),
            state: super::super::pull::PullState::Merged,
            author: "kim".into(),
            created_at: "2026-12-20T10:00:00Z".into(),
            head_ref: "feat".into(),
            base_ref: "main".into(),
            additions: Some(3),
            deletions: Some(1),
            checks: None,
            url: "https://github.com/o/r/pull/12".into(),
        };
        put(
            &store.inbox,
            Done::Pull(reference.key(), reference, Ok(info)),
        );
        assert!(store.poll());
        let tones = store.scope_data(None).pull_tones;
        assert_eq!(tones.get("https://github.com/o/r/issues/12"), Some(&3));
        assert_eq!(tones.get("https://github.com/o/r/pull/12"), Some(&3));
    }

    #[test]
    fn the_card_waits_for_the_rest_and_closes_after_the_pointer() {
        let mut store = store();
        let url = "https://example.com/page";
        assert!(store.hover_enter(url, (10.0, 20.0)));
        assert!(!store.hover().unwrap().open);
        // The page is already known, so resting opens without a fetch.
        put(
            &store.inbox,
            Done::Page(
                url.to_string(),
                Ok(PageInfo {
                    url: url.into(),
                    final_url: url.into(),
                    site: "example.com".into(),
                    title: "Page".into(),
                    description: String::new(),
                    image: None,
                }),
            ),
        );
        assert!(store.poll());
        assert!(store.rest(url));
        assert!(store.hover().unwrap().open);
        // On the card: stays. Off it: closes.
        store.hover_leave(url);
        store.card_hover(true);
        assert!(!store.leave_check(url));
        assert!(store.hover().is_some());
        store.card_hover(false);
        assert!(store.leave_check(url));
        assert!(store.hover().is_none());
    }

    #[test]
    fn a_file_link_has_no_card_and_turn_end_looks_again() {
        let mut store = store();
        assert!(!store.hover_enter("src/main.rs", (0.0, 0.0)));
        put(&store.inbox, Done::Files { asked: vec!["src/main.rs".into()], there: vec!["src/main.rs".into()] });
        assert!(store.poll());
        assert!(store.scope_data(None).known_files.contains("src/main.rs"));
        store.turn_ended();
        assert!(store.scope_data(None).known_files.contains("src/main.rs"), "until it is looked up");
        put(&store.inbox, Done::Files { asked: vec!["src/main.rs".into()], there: Vec::new() });
        assert!(store.poll());
        assert!(store.scope_data(None).known_files.is_empty());
    }

    #[test]
    fn a_card_with_nothing_to_show_closes_and_what_is_found_wakes_the_tab() {
        let (mut store, found) = Store::new(std::env::temp_dir());
        let url = "https://example.com/gone";
        assert!(store.hover_enter(url, (0.0, 0.0)));
        while found.try_recv().is_ok() {}
        put(&store.inbox, Done::Page(url.into(), Err("no".into())));
        assert!(found.recv_blocking().is_ok());
        store.poll();
        assert!(store.hover().is_none());
    }

    #[test]
    fn a_pull_of_another_project_previews_as_a_page() {
        let mut store = store();
        store.repo = Some(repo());
        assert!(store.hover_enter("https://github.com/else/where/pull/3", (0.0, 0.0)));
        assert!(matches!(store.hover().unwrap().kind, HoverKind::Page(_)));
    }
}
