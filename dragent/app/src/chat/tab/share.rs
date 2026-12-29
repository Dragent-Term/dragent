//! Sharing this chat: the small panel over the message box, the quiet line
//! above it, and the tab a guest sees.
//!
//! The owner keeps every control: access level, approvals, answers, undo,
//! files, going back and hand-over are never offered to a guest, and a guest's
//! words only reach the agent through the owner.

mod guest;
mod panel;
mod preview;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dragent_host::chat::{ChatEvent, ChatRequest, Entry};
use dragent_session_protocol::{ParticipantId, TerminalDelta};
use uuid::Uuid;
use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::state::News;
use super::view::ChatTabView;
use crate::realtime::chat_share::guest::{safe_relative, GuestShare, MAX_PICTURE};
use crate::realtime::chat_share::keys::{ChatShareLink, GuestAccess};
use crate::realtime::chat_share::owner::{GuestView, Outbound, OwnerEvent, OwnerShare};
use crate::realtime::chat_share::{handshake, session, SharedMeta};
use crate::realtime::controller::SessionController;
use crate::realtime::session::{SessionEvent, SessionState};
use crate::realtime::RealtimeEvent;

pub use super::address::SHARED_AGENT;
/// The session title the relay sees: a neutral word, never the chat's.
pub const SESSION_TITLE: &str = session::SESSION_TITLE;
/// The server link role. The Go hub only carries a viewer's agent query from a
/// controller; what a guest may really do is enforced end to end.
pub const LINK_ACCESS: &str = session::LINK_ACCESS;

static PENDING_GUEST: Mutex<Option<ChatShareLink>> = Mutex::new(None);

/// Keep a link for the tab that is about to open.
pub fn put_pending(link: ChatShareLink) {
    if let Ok(mut held) = PENDING_GUEST.lock() {
        *held = Some(link);
    }
}

/// Whether a link waits for a window to open in.
pub fn is_waiting() -> bool {
    PENDING_GUEST.lock().is_ok_and(|held| held.is_some())
}

fn take_pending() -> Option<ChatShareLink> {
    PENDING_GUEST.lock().ok().and_then(|mut held| held.take())
}

/// Read a chat share link and keep it for the tab that opens next. False when
/// this is not one of our links.
pub fn open_link(url: &str) -> bool {
    let Ok(link) = ChatShareLink::from_url(url) else {
        return false;
    };
    put_pending(link);
    true
}

/// What the panel's buttons ask.
#[derive(Clone, Debug, PartialEq)]
pub enum ShareAct {
    Start,
    Copy,
    AccessRead,
    AccessWrite,
    Remove([u8; 8]),
    Stop,
    Close,
}

/// The share of one tab, owner or guest.
#[derive(Default)]
pub(super) struct Share {
    panel: bool,
    owner: Option<OwnerShare>,
    controller: Option<SessionController>,
    join_url: Option<String>,
    token: Option<String>,
    link: Option<String>,
    session: Option<String>,
    guests: Vec<GuestView>,
    watching: u32,
    access: GuestAccess,
    starting: bool,
    copied: bool,
    trouble: Option<String>,
    /// Pictures the conversation showed, by their short name.
    pictures: HashMap<String, PathBuf>,
    /// Viewers the host last reported, to spot a new one for the plain notice
    /// an older app can read.
    last_peers: usize,
    /// The connection dropped; guests join again once it is back.
    was_off: bool,
    guest_tab: bool,
    guest: Option<GuestShare>,
    guest_controller: Option<SessionController>,
    guest_started: bool,
    /// When this guest last asked to join.
    asked_in: Option<Instant>,
    /// When this guest sent frames, within the last hour.
    sent: VecDeque<Instant>,
    guest_trouble: Option<String>,
    guest_meta: Option<SharedMeta>,
    requested_pictures: HashSet<String>,
}

impl Drop for Share {
    fn drop(&mut self) {
        if let Some(guest) = self.guest.as_mut() {
            let bye = guest.bye();
            if let Some(bye) = bye {
                session::send_query(self.guest_controller.as_ref(), bye);
            }
        }
        if let Some(controller) = self.guest_controller.take() {
            controller.stop();
        }
        if let Some(mut controller) = self.controller.take() {
            controller.end(Some(crate::i18n::translate(
                "chat.share.ended",
                "Sharing ended.",
            )));
        }
    }
}

impl Share {
    pub(super) fn is_guest(&self) -> bool {
        self.guest_tab
    }

    pub(super) fn toggle(&mut self) {
        self.panel = !self.panel;
    }

    pub(super) fn close(&mut self) {
        self.panel = false;
    }

    pub(super) fn panel_open(&self) -> bool {
        self.panel
    }

    pub(super) fn access(&self) -> GuestAccess {
        self.access
    }

    pub(super) fn guests(&self) -> &[GuestView] {
        &self.guests
    }

    pub(super) fn watching(&self) -> u32 {
        self.watching
    }

    pub(super) fn link(&self) -> Option<&str> {
        self.link.as_deref()
    }

    pub(super) fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    pub(super) fn copied(&self) -> bool {
        self.copied
    }

    pub(super) fn sharing(&self) -> bool {
        self.owner.is_some() || self.guest.is_some()
    }

    pub(super) fn has_owner(&self) -> bool {
        self.owner.is_some()
    }

    /// Nothing is shared any more.
    fn forget(&mut self) {
        self.owner = None;
        self.controller = None;
        self.join_url = None;
        self.token = None;
        self.link = None;
        self.session = None;
        self.guests.clear();
        self.watching = 0;
        self.access = GuestAccess::Read;
        self.starting = false;
        self.copied = false;
        self.pictures.clear();
        self.last_peers = 0;
        self.was_off = false;
    }

    fn rebuild_link(&mut self) {
        let (Some(owner), Some(join)) = (self.owner.as_ref(), self.join_url.as_ref()) else {
            return;
        };
        self.link = Some(owner.link("", "").to_url(join));
    }

    fn refresh_guests(&mut self) {
        let (guests, watching, access) = match self.owner.as_ref() {
            Some(owner) => (owner.guests(), owner.watching(), owner.access()),
            None => (Vec::new(), 0, GuestAccess::Read),
        };
        self.guests = guests;
        self.watching = watching;
        self.access = access;
    }

    /// One entry or page the owner's tab took in: keep it, and pass it on.
    pub(super) fn hear(&mut self, news: &News, folder: &Path) {
        if self.owner.is_none() {
            return;
        }
        let entries: Vec<Entry> = match news {
            News::Entries(entries) => entries.clone(),
            News::Loaded(page) => page.entries.iter().map(|entry| (**entry).clone()).collect(),
            _ => return,
        };
        for entry in entries {
            self.keep_pictures(&entry, folder);
            let frames = match self.owner.as_mut() {
                Some(owner) => owner.record(&entry),
                None => Vec::new(),
            };
            self.send_frames(frames);
        }
    }

    fn keep_pictures(&mut self, entry: &Entry, folder: &Path) {
        for (name, path) in pictures_of(entry, folder) {
            self.pictures.insert(name, path);
        }
    }

    pub(super) fn send_frames(&self, frames: Vec<Outbound>) {
        for frame in frames {
            session::broadcast_sealed(self.controller.as_ref(), frame.frame);
        }
    }
}

/// The plain text an app too old to read sealed frames can still show.
pub(super) fn old_app_notice() -> TerminalDelta {
    let notice = crate::i18n::translate(
        "chat.share.old-app",
        "This is a shared chat. Open this link in Dragent, or update Dragent to join.",
    );
    use base64::Engine as _;
    TerminalDelta::OutputChunk {
        block_id: String::new(),
        seq: 0,
        data_base64: base64::engine::general_purpose::STANDARD.encode(notice.as_bytes()),
    }
}

/// The pictures one entry names, by the short path a guest sees and where the
/// file is.
fn pictures_of(entry: &Entry, folder: &Path) -> Vec<(String, PathBuf)> {
    fn add(out: &mut Vec<(String, PathBuf)>, path: &Path, folder: &Path) {
        if !crate::chat::tab::state::is_image(path) {
            return;
        }
        if let Some(name) = shorten(path, folder) {
            if safe_relative(&name) {
                let full = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    folder.join(path)
                };
                out.push((name, full));
            }
            return;
        }
        if path.is_relative() && safe_relative(&path.to_string_lossy()) {
            out.push((path.to_string_lossy().into_owned(), folder.join(path)));
        }
    }
    let mut out = Vec::new();
    match &entry.event {
        ChatEvent::You { files, .. } => files.iter().for_each(|path| add(&mut out, path, folder)),
        ChatEvent::ToolUpdate { images, .. } => {
            images.iter().for_each(|path| add(&mut out, path, folder))
        }
        ChatEvent::Text { text, .. } => {
            for path in crate::chat::tab::pictures::media_in_text(text) {
                add(&mut out, &path, folder);
            }
        }
        _ => {}
    }
    out
}

/// A picture's bytes when it is small enough and really in the chat's folder:
/// a link inside it may point anywhere.
fn picture_bytes(path: &Path, folder: &Path) -> Option<Vec<u8>> {
    let path = path.canonicalize().ok()?;
    if !path.starts_with(folder.canonicalize().ok()?) {
        return None;
    }
    let size = std::fs::metadata(&path)
        .ok()
        .filter(|file| file.is_file())?;
    if size.len() == 0 || size.len() > MAX_PICTURE as u64 {
        return None;
    }
    std::fs::read(path)
        .ok()
        .filter(|bytes| bytes.len() <= MAX_PICTURE)
}

/// What to say of a connection that failed.
fn why(error: &str) -> String {
    if error.starts_with("auth failed") {
        return crate::i18n::translate(
            "chat.share.sign-in",
            "Sign in to Dragent first: shared chats need an account.",
        );
    }
    error.to_string()
}

fn shorten(path: &Path, folder: &Path) -> Option<String> {
    path.strip_prefix(folder)
        .ok()
        .map(|rel| rel.to_string_lossy().into_owned())
}

fn mime_of(name: &str) -> &'static str {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/jpeg",
    }
}

fn secret_of(join_url: &str) -> Option<String> {
    let url = url::Url::parse(join_url).ok()?;
    url.query_pairs()
        .find(|(name, _)| name == "secret")
        .map(|(_, value)| value.into_owned())
}

impl ChatTabView {
    /// `/share`, or a menu entry: open the panel over the message box.
    pub(super) fn open_share(&mut self, ctx: &mut ViewContext<Self>) {
        if self.share.is_guest() {
            self.notice = Some(crate::i18n::translate(
                "chat.share.guest-cannot",
                "A guest can't share the chat on.",
            ));
        } else {
            self.share.toggle();
        }
        ctx.notify();
    }

    pub(super) fn share_act(&mut self, act: ShareAct, ctx: &mut ViewContext<Self>) {
        match act {
            ShareAct::Start => self.start_sharing(ctx),
            ShareAct::Copy => {
                if let Some(link) = self.share.link.clone() {
                    ctx.clipboard().write(ClipboardContent::plain_text(link));
                    self.share.copied = true;
                }
            }
            ShareAct::AccessRead | ShareAct::AccessWrite => {
                let access = if act == ShareAct::AccessRead {
                    GuestAccess::Read
                } else {
                    GuestAccess::Write
                };
                let frames = match self.share.owner.as_mut() {
                    Some(owner) => owner.set_access(access),
                    None => Vec::new(),
                };
                self.share.access = access;
                self.share.send_frames(frames);
                self.share.refresh_guests();
            }
            ShareAct::Remove(guest) => {
                let who = self
                    .share
                    .owner
                    .as_ref()
                    .and_then(|owner| owner.participant(guest));
                let (frames, stopped) = match self.share.owner.as_mut() {
                    Some(owner) => {
                        let frames = owner.remove_guest(guest);
                        (frames, owner.stopped())
                    }
                    None => (Vec::new(), false),
                };
                self.share.send_frames(frames);
                if let (Some(who), Some(controller)) = (who, self.share.controller.as_ref()) {
                    controller.remove_participant(ParticipantId(who));
                }
                self.share.link = None;
                self.share.join_url = None;
                self.share.copied = false;
                self.share.refresh_guests();
                if stopped {
                    self.stop_sharing(ctx);
                    self.share.trouble = Some(crate::i18n::translate(
                        "chat.share.ended-all",
                        "Sharing ended for everyone because the guests could not be moved to a new link.",
                    ));
                } else {
                    self.rotate_share_link(ctx);
                }
            }
            ShareAct::Stop => self.stop_sharing(ctx),
            ShareAct::Close => self.share.close(),
        }
        ctx.notify();
    }

    fn start_sharing(&mut self, ctx: &mut ViewContext<Self>) {
        if self.share.owner.is_some() {
            return;
        }
        let Some(chat) = self.chat.chat().cloned() else {
            self.notice = Some(crate::i18n::translate(
                "chat.share.need-chat",
                "Send a message first to start the chat.",
            ));
            return;
        };
        let meta = SharedMeta {
            title: if chat.title.trim().is_empty() {
                crate::i18n::translate("chat.tab.title", "Agent chat")
            } else {
                chat.title.clone()
            },
            agent: self.chat.agent_name(),
        };
        let folder = self.folder.clone();
        match OwnerShare::start(meta, folder.clone(), dirs::home_dir()) {
            Ok(mut owner) => {
                let entries: Vec<Entry> = self
                    .chat
                    .entries()
                    .iter()
                    .map(|entry| (**entry).clone())
                    .collect();
                for entry in &entries {
                    self.share.keep_pictures(entry, &folder);
                }
                owner.seed(&entries);
                self.share.owner = Some(owner);
                self.share.access = GuestAccess::Read;
                self.share.trouble = None;
                self.share.copied = false;
                self.share.last_peers = 0;
                self.begin_owner_session(ctx);
                self.share.refresh_guests();
                self.share.panel = true;
            }
            Err(_) => {
                self.share.trouble = Some(crate::i18n::translate(
                    "chat.share.could-not-start",
                    "Could not start sharing.",
                ))
            }
        }
    }

    fn begin_owner_session(&mut self, ctx: &mut ViewContext<Self>) {
        if self.share.controller.is_some() {
            return;
        }
        let (tx, rx) = async_channel::unbounded::<RealtimeEvent>();
        let controller = session::start_host(tx);
        self.share.controller = Some(controller);
        ctx.spawn_stream_local(
            rx,
            |view, event, ctx| view.owner_realtime(event, ctx),
            |_, _| {},
        );
    }

    fn owner_realtime(&mut self, event: RealtimeEvent, ctx: &mut ViewContext<Self>) {
        let events = match self.share.controller.as_mut() {
            Some(controller) => controller.on_event(event),
            None => return,
        };
        for event in events {
            self.owner_session_event(event, ctx);
        }
    }

    fn owner_session_event(&mut self, event: SessionEvent, ctx: &mut ViewContext<Self>) {
        match event {
            SessionEvent::Connectivity { online: false } => self.share.was_off = true,
            SessionEvent::Connectivity { online: true } => self.share.trouble = None,
            SessionEvent::StateChanged => {
                let live = self.share.controller.as_ref().and_then(|controller| {
                    match controller.state() {
                        SessionState::HostLive { session, .. } => Some(session.to_string()),
                        _ => None,
                    }
                });
                if let Some(session) = live {
                    if std::mem::take(&mut self.share.was_off) {
                        // What was said meanwhile never reached the guests.
                        session::broadcast_sealed(
                            self.share.controller.as_ref(),
                            handshake::REJOIN.to_string(),
                        );
                    }
                    self.share.session = Some(session.clone());
                    if self.share.join_url.is_none() && !self.share.starting {
                        self.share.starting = true;
                        ctx.spawn(
                            async move {
                                crate::realtime::rest::create_share_link(&session, LINK_ACCESS)
                            },
                            |view, result, ctx| {
                                view.share.starting = false;
                                match result {
                                    Ok(link) => {
                                        view.share.join_url = Some(link.join_url);
                                        view.share.token = Some(link.token);
                                        view.share.rebuild_link();
                                    }
                                    Err(error) => {
                                        view.share.trouble = Some(crate::i18n::translate_fmt(
                                            "chat.share.no-link",
                                            "Could not make a link: {why}",
                                            &[("why", &format!("{error:?}"))],
                                        ))
                                    }
                                }
                                ctx.notify();
                            },
                        );
                    }
                }
            }
            SessionEvent::ParticipantsChanged => {
                self.guests_left();
                self.tell_old_apps();
            }
            SessionEvent::RunAgentQuery { from, query, .. } => self.from_guest(from, query, ctx),
            SessionEvent::Error(error) => self.share.trouble = Some(why(&error)),
            SessionEvent::Ended(why) => {
                self.share.forget();
                self.share.trouble = Some(why);
            }
            // Everything a terminal's viewer could ask for (commands, keys,
            // sizes, stopping the agent) is refused: only sealed frames count.
            _ => {}
        }
        ctx.notify();
    }

    /// Guests who closed the chat or lost it leave the list.
    fn guests_left(&mut self) {
        let here: HashSet<Uuid> = match self
            .share
            .controller
            .as_ref()
            .map(|controller| controller.state())
        {
            Some(SessionState::HostLive { participants, .. }) => {
                participants.iter().map(|person| person.id.0).collect()
            }
            _ => return,
        };
        let frames = match self.share.owner.as_mut() {
            Some(owner) => owner.only_these(&here),
            None => Vec::new(),
        };
        self.share.send_frames(frames);
        self.share.refresh_guests();
    }

    /// An app too old to read sealed frames can still read plain output: say
    /// what to do in the shared terminal.
    fn tell_old_apps(&mut self) {
        let people = match self
            .share
            .controller
            .as_ref()
            .map(|controller| controller.state())
        {
            Some(SessionState::HostLive { participants, .. }) => participants.len(),
            _ => return,
        };
        if people <= self.share.last_peers {
            self.share.last_peers = people;
            return;
        }
        self.share.last_peers = people;
        if let Some(controller) = self.share.controller.as_ref() {
            controller.broadcast_delta(old_app_notice());
        }
    }

    fn from_guest(&mut self, from: ParticipantId, query: String, ctx: &mut ViewContext<Self>) {
        if let Some(hs1) = handshake::read_hello(&query) {
            let accepted = self
                .share
                .owner
                .as_mut()
                .and_then(|owner| owner.accept(&hs1).ok());
            if let Some(reply) = accepted {
                if let Some(controller) = self.share.controller.as_ref() {
                    controller.broadcast_delta(TerminalDelta::Sealed {
                        data: handshake::reply_text(reply.guest, &reply.hs2),
                    });
                }
                let frames = match self.share.owner.as_mut() {
                    Some(owner) => {
                        owner.came_as(reply.guest, from.0);
                        owner.greet(reply.guest)
                    }
                    None => Vec::new(),
                };
                self.share.send_frames(frames);
                self.share.refresh_guests();
            }
            ctx.notify();
            return;
        }
        let taken = self
            .share
            .owner
            .as_mut()
            .and_then(|owner| owner.receive_any(&query));
        if let Some((_, events)) = taken {
            for event in events {
                self.owner_event(event, ctx);
            }
        }
    }

    fn owner_event(&mut self, event: OwnerEvent, ctx: &mut ViewContext<Self>) {
        match event {
            OwnerEvent::Write { name, text, .. } => {
                if let Some(chat) = self.chat.id() {
                    self.link.ask(ChatRequest::Send {
                        chat,
                        id: Uuid::new_v4(),
                        text,
                        files: Vec::new(),
                        steer: false,
                        // Never to be taken for the owner's own words.
                        from: Some(format!("{}{name}", crate::chat::passed_on::GUEST)),
                    });
                }
            }
            OwnerEvent::RefusedWrite { name, .. } => {
                self.notice = Some(crate::i18n::translate_fmt(
                    "chat.share.refused-write",
                    "{name} tried to write, but may only read.",
                    &[("name", &name)],
                ));
            }
            OwnerEvent::PicturesRequested { guest, of } => {
                for of in of {
                    self.send_picture(guest, &of, ctx);
                }
            }
            OwnerEvent::GuestLeft { .. } => {
                let frames = match self.share.owner.as_mut() {
                    Some(owner) => owner.announce_watching(),
                    None => Vec::new(),
                };
                self.share.send_frames(frames);
            }
            OwnerEvent::Rekeyed => {}
        }
        self.share.refresh_guests();
        ctx.notify();
    }

    fn send_picture(&mut self, guest: [u8; 8], of: &str, ctx: &mut ViewContext<Self>) {
        let Some(path) = self.share.pictures.get(of).cloned() else {
            return;
        };
        let (name, folder) = (of.to_string(), self.folder.clone());
        ctx.spawn(
            async move { picture_bytes(&path, &folder).map(|bytes| (name, bytes)) },
            move |view, result, ctx| {
                let Some((name, bytes)) = result else {
                    return;
                };
                if crate::chat::media::validate_image_bytes(&bytes).is_err() {
                    return;
                }
                use base64::Engine as _;
                let mime = mime_of(&name);
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                let frames = match view.share.owner.as_mut() {
                    Some(owner) => owner.send_picture(guest, &name, mime, &data),
                    None => Vec::new(),
                };
                view.share.send_frames(frames);
                ctx.notify();
            },
        );
    }

    fn rotate_share_link(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(session) = self.share.session.clone() else {
            return;
        };
        let old_token = self.share.token.take();
        self.share.starting = true;
        ctx.spawn(
            async move {
                let fresh = crate::realtime::rest::create_share_link(&session, LINK_ACCESS)?;
                if let Some(old) = old_token {
                    let _ = crate::realtime::rest::revoke_share_link(&old);
                }
                Ok::<_, crate::api::ApiError>(fresh)
            },
            |view, result, ctx| {
                view.share.starting = false;
                if view.share.owner.is_none() {
                    return;
                }
                if let Ok(fresh) = result {
                    let secret = secret_of(&fresh.join_url);
                    view.share.join_url = Some(fresh.join_url);
                    view.share.token = Some(fresh.token);
                    view.share.rebuild_link();
                    if let Some(secret) = secret {
                        let frames = match view.share.owner.as_mut() {
                            Some(owner) => owner.rekey_secret(&secret),
                            None => Vec::new(),
                        };
                        view.share.send_frames(frames);
                    }
                    view.share.trouble = None;
                } else {
                    view.share.trouble = Some(crate::i18n::translate(
                        "chat.share.could-not-make-link",
                        "Could not make a new link.",
                    ));
                }
                ctx.notify();
            },
        );
    }

    fn stop_sharing(&mut self, ctx: &mut ViewContext<Self>) {
        let frames = match self.share.owner.as_mut() {
            Some(owner) => owner.stop(),
            None => Vec::new(),
        };
        self.share.send_frames(frames);
        if let Some(mut controller) = self.share.controller.take() {
            controller.end(Some(crate::i18n::translate(
                "chat.share.ended",
                "Sharing ended.",
            )));
        }
        if let Some(token) = self.share.token.take() {
            ctx.spawn(
                async move {
                    let _ = crate::realtime::rest::revoke_share_link(&token);
                },
                |_, _, _| {},
            );
        }
        self.share.forget();
    }
}
