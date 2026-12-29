//! A guest's tab: joining from the link, following the chat and, when the
//! owner allows it, writing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dragent_host::chat::{Access, Chat, ChatEvent, ChatState, Entry};
use dragent_session_protocol::TerminalDelta;
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::{AppContext, ReadModel, SingletonEntity, ViewContext};

use super::super::acts::Act;
use super::super::state::News;
use super::super::view::ChatTabView;
use super::{take_pending, Share, SHARED_AGENT};
use crate::chat::actions::ChatAction;
use crate::chat::composer::ComposerEvent;
use crate::realtime::chat_share::guest::{
    safe_relative, GuestEvent, GuestShare, GuestStatus, MAX_PICTURE,
};
use crate::realtime::chat_share::handshake;
use crate::realtime::chat_share::keys::{ChatShareLink, GuestAccess};
use crate::realtime::chat_share::wire::MAX_PICTURES;
use crate::realtime::chat_share::{session, SharedMeta};
use crate::realtime::session::{SessionEvent, SessionState};
use crate::realtime::RealtimeEvent;

impl Share {
    /// Seal and send a guest's message to the owner. Why not, when it wasn't.
    pub(in crate::chat::tab) fn guest_write(&mut self, text: &str) -> Result<(), String> {
        if !self.may_send(SENDS) {
            return Err(crate::i18n::translate(
                "chat.share.too-many",
                "That's a lot of messages for one hour. Wait a while, then send it again.",
            ));
        }
        let frame = self
            .guest
            .as_mut()
            .and_then(|guest| guest.write(text).ok().flatten());
        let Some(frame) = frame else {
            return Err(crate::i18n::translate(
                "chat.share.not-sent",
                "This wasn't sent. You can't write in this chat right now.",
            ));
        };
        self.send_from_guest(frame);
        Ok(())
    }

    fn send_from_guest(&mut self, frame: String) {
        self.sent.push_back(Instant::now());
        session::send_query(self.guest_controller.as_ref(), frame);
    }

    /// The relay takes 60 frames an hour from one guest and silently drops the
    /// rest, so fewer are sent, and the person is told instead.
    fn may_send(&mut self, most: usize) -> bool {
        while self
            .sent
            .front()
            .is_some_and(|sent| sent.elapsed() > Duration::from_secs(3600))
        {
            self.sent.pop_front();
        }
        self.sent.len() < most
    }

    /// Ask for pictures not asked for yet, together.
    fn ask_for(&mut self, names: Vec<String>) {
        let new: Vec<String> = names
            .into_iter()
            .filter(|name| !self.requested_pictures.contains(name))
            .collect();
        for some in new.chunks(MAX_PICTURES) {
            if !self.may_send(PICTURE_SENDS) {
                return;
            }
            let frame = self.guest.as_mut().and_then(|guest| guest.pictures(some));
            if let Some(frame) = frame {
                self.requested_pictures.extend(some.iter().cloned());
                self.send_from_guest(frame);
            }
        }
    }
}

/// Frames a guest sends in an hour at most: under the relay's 60, with room
/// to join again.
const SENDS: usize = 50;
/// Pictures stop earlier, so messages still get through.
const PICTURE_SENDS: usize = 25;
/// How long an owner may take to let a guest in.
const PATIENCE: Duration = Duration::from_secs(20);
/// Joining again waits this long after the last time.
const BETWEEN_JOINS: Duration = Duration::from_secs(5);

/// The pictures a guest can ask for from one entry, by their relative name.
fn guest_pictures(entry: &Entry) -> Vec<String> {
    fn add(out: &mut Vec<String>, path: &Path) {
        if !crate::chat::tab::state::is_image(path) {
            return;
        }
        let name = path.to_string_lossy().into_owned();
        if safe_relative(&name) && !out.contains(&name) {
            out.push(name);
        }
    }
    let mut out = Vec::new();
    match &entry.event {
        ChatEvent::You { files, .. } => files.iter().for_each(|path| add(&mut out, path)),
        ChatEvent::ToolUpdate { images, .. } => images.iter().for_each(|path| add(&mut out, path)),
        ChatEvent::Text { text, .. } => {
            for path in crate::chat::tab::pictures::media_in_text(text) {
                add(&mut out, &path);
            }
        }
        _ => {}
    }
    out
}

/// The name a guest writes under, from the signed-in account if there is one.
fn guest_name(ctx: &AppContext) -> String {
    use crate::auth::{AuthManager, AuthStatus};
    let auth = AuthManager::handle(ctx);
    let name = ctx.read_model(&auth, |manager: &AuthManager, _| match manager.status() {
        AuthStatus::LoggedIn(user) => {
            let name = [user.first_name.as_deref(), user.last_name.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            name
        }
        _ => String::new(),
    });
    if name.trim().is_empty() {
        crate::i18n::translate("chat.share.guest-name", "Guest")
    } else {
        name
    }
}

impl ChatTabView {
    /// Called when a tab opens for a shared chat: keep the link for it.
    pub(in crate::chat::tab) fn begin_share_guest(&mut self, ctx: &mut ViewContext<Self>) {
        self.share.guest_tab = true;
        match take_pending() {
            Some(link) => self.begin_guest(link, ctx),
            // The key was only in the link, so it isn't kept over a restart.
            None => {
                self.share.guest_trouble = Some(crate::i18n::translate(
                    "chat.share.open-again",
                    "This shared chat is closed. Open its link again to go on.",
                ));
            }
        }
    }

    /// Open a shared chat from a link, in this tab.
    pub(in crate::chat::tab) fn begin_guest(
        &mut self,
        link: ChatShareLink,
        ctx: &mut ViewContext<Self>,
    ) {
        self.share.guest_tab = true;
        self.message_box
            .update(ctx, |message_box, ctx| message_box.set_guest(true, ctx));
        let name = guest_name(ctx);
        let (tx, rx) = async_channel::unbounded::<RealtimeEvent>();
        let Ok(controller) = session::start_guest(&link, &name, tx) else {
            self.share.guest_trouble = Some(crate::i18n::translate(
                "chat.share.bad-link",
                "This link can't be opened here.",
            ));
            return;
        };
        self.share.guest = Some(GuestShare::new(&link));
        self.share.guest_controller = Some(controller);
        self.share.guest_started = false;
        self.share.guest_trouble = None;
        ctx.spawn_stream_local(
            rx,
            |view, event, ctx| view.guest_realtime(event, ctx),
            |_, _| {},
        );
    }

    fn guest_realtime(&mut self, event: RealtimeEvent, ctx: &mut ViewContext<Self>) {
        let events = match self.share.guest_controller.as_mut() {
            Some(controller) => controller.on_event(event),
            None => return,
        };
        for event in events {
            match event {
                SessionEvent::Connectivity { online } => {
                    // Whatever was said meanwhile is lost to this connection:
                    // join again for the whole conversation.
                    self.share.guest_started = false;
                    if online {
                        self.share.guest_trouble = None;
                    }
                }
                SessionEvent::StateChanged => {
                    let live = self
                        .share
                        .guest_controller
                        .as_ref()
                        .is_some_and(|controller| {
                            matches!(controller.state(), SessionState::ViewerLive { .. })
                        });
                    if live && !self.share.guest_started {
                        self.share.guest_started = true;
                        self.start_guest_handshake(ctx);
                    }
                }
                SessionEvent::Delta(TerminalDelta::Sealed { data }) => self.guest_frame(&data, ctx),
                SessionEvent::Delta(_) => {}
                SessionEvent::Ended(why) => {
                    self.share.guest_trouble = Some(why);
                    self.share.guest = None;
                    if let Some(controller) = self.share.guest_controller.take() {
                        controller.stop();
                    }
                    self.settle(ctx);
                }
                SessionEvent::Error(error) => {
                    self.share.guest_trouble = Some(super::why(&error));
                    self.settle(ctx);
                }
                _ => {}
            }
        }
    }

    fn start_guest_handshake(&mut self, ctx: &mut ViewContext<Self>) {
        let name = guest_name(ctx);
        let hello = self
            .share
            .guest
            .as_mut()
            .and_then(|guest| guest.start(&name).ok());
        let Some(query) = hello else {
            return;
        };
        let asked = Instant::now();
        self.share.asked_in = Some(asked);
        self.share.send_from_guest(query);
        ctx.spawn(Timer::after(PATIENCE), move |view, _, ctx| {
            let waiting = view.share.asked_in == Some(asked)
                && view.share.guest.as_ref().is_some_and(|guest| {
                    matches!(guest.status(), GuestStatus::Waiting | GuestStatus::Joining)
                });
            if waiting {
                view.share.guest_trouble = Some(crate::i18n::translate(
                    "chat.share.no-answer",
                    "No answer yet. The owner may be offline, or the link was replaced: ask for a new one.",
                ));
                view.settle(ctx);
            }
        });
    }

    /// Join again after frames were lost, though not over and over.
    fn join_again(&mut self, ctx: &mut ViewContext<Self>) {
        let lately = self
            .share
            .asked_in
            .is_some_and(|asked| asked.elapsed() < BETWEEN_JOINS);
        if !lately && self.share.guest.is_some() {
            self.start_guest_handshake(ctx);
        }
    }

    fn guest_frame(&mut self, data: &str, ctx: &mut ViewContext<Self>) {
        if data == handshake::REJOIN {
            self.join_again(ctx);
            return;
        }
        if data.starts_with(handshake::REPLY_PREFIX) {
            if let Some(guest) = self.share.guest.as_mut() {
                let _ = guest.accept(data);
            }
            return;
        }
        let events = match self.share.guest.as_mut() {
            Some(guest) => guest.receive(data),
            None => return,
        };
        for event in events {
            match event {
                GuestEvent::Meta(meta) => {
                    self.share.guest_meta = Some(meta.clone());
                    self.share.guest_trouble = None;
                    self.ensure_guest_chat(&meta);
                    self.chat.set_agent_label(&meta.agent);
                    self.chat.set_read_only();
                }
                GuestEvent::Snapshot { entries, .. } => {
                    let meta = self.share.guest_meta.clone().unwrap_or(SharedMeta {
                        title: crate::i18n::translate("chat.share.untitled", "Shared chat"),
                        agent: String::new(),
                    });
                    self.ensure_guest_chat(&meta);
                    self.ask_for_pictures(&entries);
                    self.chat.take(News::Entries(entries));
                }
                GuestEvent::Entry(entry) => {
                    self.ask_for_pictures(std::slice::from_ref(&entry));
                    self.chat.take(News::Entries(vec![entry]));
                }
                GuestEvent::Access(access) => self.share.access = access,
                GuestEvent::Watching(count) => self.share.watching = count,
                GuestEvent::Picture { of, data, .. } => {
                    use base64::Engine as _;
                    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&data) {
                        if bytes.len() <= MAX_PICTURE
                            && self.pictures.set_shared(PathBuf::from(of), Arc::new(bytes))
                        {
                            self.rows.redraw();
                        }
                    }
                }
                GuestEvent::Rekey { .. } => {
                    let secret = self.share.guest.as_ref().map(|guest| guest.link().secret);
                    if let (Some(secret), Some(controller)) =
                        (secret, self.share.guest_controller.as_mut())
                    {
                        controller.set_viewer_secret(&secret);
                    }
                }
                over @ (GuestEvent::Removed(_) | GuestEvent::Ended(_)) => {
                    self.share.guest_trouble = Some(if matches!(over, GuestEvent::Removed(_)) {
                        crate::i18n::translate(
                            "chat.share.removed",
                            "The owner removed you from this chat.",
                        )
                    } else {
                        crate::i18n::translate("chat.share.ended", "Sharing ended.")
                    });
                    self.share.guest = None;
                    if let Some(controller) = self.share.guest_controller.take() {
                        controller.stop();
                    }
                }
                GuestEvent::Missed => self.join_again(ctx),
                GuestEvent::Trouble(trouble) => log::warn!("[chat share] refused: {trouble}"),
            }
        }
        self.settle(ctx);
    }

    fn ask_for_pictures(&mut self, entries: &[Entry]) {
        let mut names: Vec<String> = Vec::new();
        for entry in entries {
            for name in guest_pictures(entry) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        self.share.ask_for(names);
    }

    /// The picture loader asked for one by `path`: ask the owner instead of
    /// reading the guest's own disk.
    pub(in crate::chat::tab) fn request_guest_picture(
        &mut self,
        path: PathBuf,
        ctx: &mut ViewContext<Self>,
    ) {
        let name = path.to_string_lossy().into_owned();
        if !safe_relative(&name) {
            return;
        }
        self.share.ask_for(vec![name]);
        ctx.notify();
    }

    /// What a guest's app may do from the conversation: read, fold, copy and
    /// open safe links. Everything that changes the chat or files stays with
    /// the owner.
    pub(in crate::chat::tab) fn guest_may(&self, act: &Act) -> bool {
        match act {
            Act::Selected(_) | Act::CopySelected | Act::Latest | Act::Redraw | Act::GoTo(_) | Act::Scrolled => true,
            Act::Row(ChatAction::Toggle(key))
                if !key.starts_with("go-back:") && !key.starts_with("undo:") =>
            {
                true
            }
            Act::Row(ChatAction::Copy { .. })
            | Act::Row(ChatAction::ReadAloud { .. })
            | Act::Row(ChatAction::OpenLink(_))
            | Act::Row(ChatAction::OpenAgent(_))
            | Act::Row(ChatAction::CloseAgent) => true,
            _ => false,
        }
    }

    pub(super) fn ensure_guest_chat(&mut self, meta: &SharedMeta) {
        if self.chat.chat().is_some() {
            return;
        }
        let id = Uuid::new_v4();
        let chat = Chat {
            id,
            workspace: None,
            folder: PathBuf::new(),
            agent: SHARED_AGENT.to_string(),
            account: String::new(),
            session: None,
            title: meta.title.clone(),
            model: None,
            effort: None,
            access: Access::Ask,
            created_at_ms: 0,
            updated_at_ms: 0,
            state: ChatState::Idle,
            waiting: Vec::new(),
            paused: None,
            sign_ins: Vec::new(),
            more: Default::default(),
        };
        self.chat.take(News::Chat(chat));
        self.chat.set_read_only();
        if !meta.agent.is_empty() {
            self.chat.set_agent_label(&meta.agent);
        }
    }

    /// Take a composer event a guest has no business with. True: it was taken.
    pub(in crate::chat::tab) fn guest_box(
        &mut self,
        event: &ComposerEvent,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        if !self.share.is_guest() {
            return false;
        }
        match event {
            ComposerEvent::Send { text, .. } => {
                if let Err(why) = self.share.guest_write(text) {
                    self.share.guest_trouble = Some(why);
                    // Theirs to send later: the box is empty by now.
                    let text = text.clone();
                    self.message_box.update(ctx, |message_box, ctx| {
                        message_box.take_back(&text, Vec::new(), ctx)
                    });
                    ctx.notify();
                }
            }
            ComposerEvent::Drafted => return false,
            _ => {}
        }
        true
    }
}

#[cfg(test)]
impl ChatTabView {
    /// Make this tab draw as a guest, here, for tests.
    pub(in crate::chat::tab) fn become_guest_for_test(
        &mut self,
        access: GuestAccess,
        ctx: &mut ViewContext<Self>,
    ) {
        let link = ChatShareLink {
            session: Uuid::from_u128(1).to_string(),
            secret: "secret".to_string(),
            share: crate::realtime::chat_share::ShareId::new(),
            owner: dragent_e2ee::noise::keys::StaticKeypair::generate()
                .unwrap()
                .public(),
            epoch: 1,
            key: crate::realtime::chat_share::ShareKey::generate().unwrap(),
        };
        let mut guest = GuestShare::new(&link);
        guest.preview_here(access);
        self.share.guest_tab = true;
        self.share.guest = Some(guest);
        self.share.access = access;
        self.message_box
            .update(ctx, |message_box, ctx| message_box.set_guest(true, ctx));
    }
}
