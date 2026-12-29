//! Speaking a message, with the app's own dictation.

use std::time::Duration;

use warpui::r#async::Timer;
use warpui::ViewContext;

use super::ChatComposer;
use crate::voice::fold::VoiceFold;
use crate::voice::{FinalDisposition, VoiceEvent, VoiceSession, VoiceUiState};

pub struct Dictation {
    session: Option<VoiceSession>,
    pub(super) ui: VoiceUiState,
    generation: u64,
    pub(super) spin: usize,
    fold: VoiceFold,
    /// Heard, and waiting for a second press to go in.
    pending: Option<String>,
    /// Send was pressed while speaking: the message goes with the last
    /// words, into the running turn when true.
    send_after: Option<bool>,
}

impl Default for Dictation {
    fn default() -> Self {
        Self {
            session: None,
            ui: VoiceUiState::Idle,
            generation: 0,
            spin: 0,
            fold: VoiceFold::default(),
            pending: None,
            send_after: None,
        }
    }
}

impl ChatComposer {
    pub(super) fn stop_dictation(&mut self) {
        let voice = &mut self.dictation;
        voice.ui = VoiceUiState::Idle;
        voice.generation = voice.generation.wrapping_add(1);
        voice.session = None;
        voice.fold = VoiceFold::default();
        voice.pending = None;
        voice.send_after = None;
    }

    /// Send while speaking: the last words are read first. True when the
    /// message will go by itself.
    pub(super) fn send_when_heard(&mut self, steer: bool) -> bool {
        match self.dictation.ui {
            VoiceUiState::Recording => {
                if let Some(session) = self.dictation.session.take() {
                    session.stop();
                }
            }
            VoiceUiState::Finishing => {}
            VoiceUiState::Idle | VoiceUiState::Connecting => return false,
        }
        self.dictation.send_after = Some(steer);
        true
    }

    fn put_spoken(&mut self, text: &str, is_final: bool, ctx: &mut ViewContext<Self>) {
        let current = self.text(ctx);
        let updated = if is_final {
            Some(self.dictation.fold.apply(&current, text, false))
        } else {
            self.dictation.fold.apply_partial(&current, text, false)
        };
        match updated {
            Some(updated) => self.put_text(&updated, ctx),
            None => self.notice = Some(format!("Dictating: {text}")),
        }
    }

    fn on_voice(&mut self, event: VoiceEvent, generation: u64, ctx: &mut ViewContext<Self>) {
        if generation != self.dictation.generation {
            return;
        }
        match event {
            VoiceEvent::Live => self.dictation.ui = VoiceUiState::Recording,
            VoiceEvent::Partial(text) => self.put_spoken(&text, false, ctx),
            VoiceEvent::Finishing => {
                self.dictation.ui = VoiceUiState::Finishing;
                self.spin_while_waiting(generation, ctx);
            }
            VoiceEvent::Final(text) if self.dictation.send_after.is_some() => {
                let steer = self.dictation.send_after.unwrap_or_default();
                self.put_spoken(&text, true, ctx);
                self.stop_dictation();
                self.send(steer, ctx);
            }
            VoiceEvent::Final(text) => match self.dictation.fold.final_disposition(text) {
                FinalDisposition::Insert(text) => {
                    self.put_spoken(&text, true, ctx);
                    self.stop_dictation();
                }
                FinalDisposition::AwaitingConfirm(text) => {
                    let voice = &mut self.dictation;
                    voice.session = None;
                    voice.generation = voice.generation.wrapping_add(1);
                    voice.ui = VoiceUiState::Idle;
                    self.notice = Some(crate::voice::review_notice(&text));
                    voice.pending = Some(text);
                }
            },
            VoiceEvent::Error(message) => {
                self.notice = Some(message);
                self.stop_dictation();
            }
        }
        self.changed(ctx);
    }

    fn spin_while_waiting(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            Timer::after(Duration::from_millis(80)),
            move |view, _, ctx| {
                if view.dictation.generation != generation
                    || !view.dictation.ui.waits()
                {
                    return;
                }
                view.dictation.spin = (view.dictation.spin + 1) % crate::icons::SPINNER_FRAMES;
                view.spin_while_waiting(generation, ctx);
                ctx.notify();
            },
        );
    }

    pub(crate) fn toggle_dictation(&mut self, ctx: &mut ViewContext<Self>) {
        // A held dictation is confirmed by the next press.
        if self.dictation.session.is_none() && self.dictation.ui == VoiceUiState::Idle {
            if let Some(pending) = self.dictation.pending.take() {
                self.put_spoken(&pending, true, ctx);
                self.dictation.fold = VoiceFold::default();
                self.notice = None;
                return;
            }
        }
        if self.dictation.ui == VoiceUiState::Finishing {
            return;
        }
        if self.dictation.ui == VoiceUiState::Connecting {
            self.stop_dictation();
            return;
        }
        if let Some(session) = self.dictation.session.take() {
            session.stop();
            let generation = self.dictation.generation;
            ctx.spawn(Timer::after(crate::voice::finish_wait()), move |view, _, ctx| {
                if view.dictation.generation == generation
                    && view.dictation.ui != VoiceUiState::Idle
                {
                    view.stop_dictation();
                    view.changed(ctx);
                }
            });
            return;
        }
        if self.dictation.ui != VoiceUiState::Idle {
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        let session = match crate::voice::start(tx, ctx.view_id()) {
            Ok(session) => session,
            Err(message) => {
                self.notice = Some(message);
                return;
            }
        };
        let existing = self.text(ctx);
        let voice = &mut self.dictation;
        voice.generation = voice.generation.wrapping_add(1);
        let generation = voice.generation;
        voice.session = Some(session);
        voice.ui = VoiceUiState::Connecting;
        voice.spin = 0;
        voice.fold = crate::voice::new_fold(existing);
        voice.pending = None;
        self.notice = None;
        self.spin_while_waiting(generation, ctx);
        ctx.spawn_stream_local(
            rx,
            move |view, event, ctx| view.on_voice(event, generation, ctx),
            |_, _| {},
        );
        ctx.spawn(Timer::after(crate::voice::CONNECT_WAIT), move |view, _, ctx| {
            if view.dictation.generation == generation
                && view.dictation.ui == VoiceUiState::Connecting
            {
                view.stop_dictation();
                view.notice = Some(crate::i18n::translate("chat.composer.dictation-failed", "Dictation did not connect."));
                view.changed(ctx);
            }
        });
    }
}
