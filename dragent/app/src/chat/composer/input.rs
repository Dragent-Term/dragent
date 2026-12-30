//! What a key does, given what is open. The fields keep the keys they use and
//! pass the rest up; `wants` says which of those the box takes.

use warpui::UpdateView as _;
use warpui::{TypedActionView as _, ViewAsRef, ViewContext};
use warpui_core::keymap::Keystroke;

use super::keys::{self, Chord, Enter, Turn};
use super::menu::{self, Menu, Pick};
use super::view::Stop;
use super::{ChatComposer, ComposerAction, ComposerEvent};

fn chord(key: &Keystroke) -> Chord {
    Chord {
        shift: key.shift,
        alt: key.alt,
        cmd: key.cmd || key.meta,
        ctrl: key.ctrl,
    }
}

fn is_enter(key: &str) -> bool {
    matches!(key, "enter" | "numpadenter")
}

/// Cmd/Ctrl+1 to 9 in the agent menu: which model.
fn model_key(key: &Keystroke) -> Option<usize> {
    let primary = if cfg!(target_os = "macos") {
        key.cmd
    } else {
        key.ctrl
    };
    let digit = key.key.parse::<usize>().ok()?;
    (primary && !key.shift && !key.alt && (1..=9).contains(&digit)).then(|| digit - 1)
}

/// Whether the box takes a key that reached it. `in_field`: one of its text
/// fields has the keyboard. `stop`: the keyboard is on a control.
pub(super) fn wants(key: &Keystroke, in_field: bool, stop: bool, menu: bool) -> bool {
    if (key.cmd || key.ctrl || key.meta) && !is_enter(&key.key) {
        return menu && model_key(key).is_some();
    }
    let inside = in_field || stop || menu;
    match key.key.as_str() {
        key if is_enter(key) => inside,
        "tab" | "up" | "down" | "escape" => inside,
        "left" | "right" => stop || (menu && !in_field),
        " " => stop || menu,
        key => stop && key.chars().count() == 1,
    }
}

impl ChatComposer {
    pub(super) fn turn(&self) -> Turn {
        Turn {
            working: self.state.working,
            can_steer: self.state.can_steer,
            steer_on_enter: self.state.steer_on_enter,
        }
    }

    pub(super) fn has_draft(&self, app: &impl ViewAsRef) -> bool {
        !self.text(app).trim().is_empty()
            || !self.goes_bare()
    }

    /// Nothing goes with the words.
    pub(super) fn goes_bare(&self) -> bool {
        self.attachments.is_empty() && self.links.is_empty() && self.quotes.is_empty()
    }

    /// The controls Tab steps through, in the order they are drawn.
    pub(super) fn stops(&self, app: &impl ViewAsRef) -> Vec<Stop> {
        let mut stops = Vec::new();
        let waiting = self.waiting();
        if !waiting.is_empty() && self.paused().is_some() {
            stops.push(Stop::Resume);
        }
        for entry in waiting {
            if self
                .editing
                .as_ref()
                .is_some_and(|edit| edit.id == entry.id)
            {
                continue;
            }
            if self.can_send_now() {
                stops.push(Stop::SendNow(entry.id));
            }
            stops.push(Stop::Edit(entry.id));
            stops.push(Stop::Remove(entry.id));
        }
        if menu::available(&self.state, Menu::Project) && !self.guest {
            stops.push(Stop::Menu(Menu::Project));
        }
        for (at, quote) in self.quotes.iter().enumerate() {
            // An answer says it all already.
            if super::answers::read(quote).is_none() {
                stops.push(Stop::CommentQuote(at));
            }
            stops.push(Stop::RemoveQuote(at));
        }
        stops.extend((0..self.others.len()).map(Stop::RemoveOther));
        for item in self.attachments.items() {
            if item.picture.is_some() || !(item.writing || item.folder) {
                stops.push(Stop::File(item.path.clone()));
            }
            stops.push(Stop::RemoveFile(item.path.clone()));
        }
        stops.extend((0..self.links.len()).map(Stop::RemoveLink));
        stops.push(Stop::Attach);
        if menu::available(&self.state, Menu::Access) {
            stops.push(Stop::Menu(Menu::Access));
        }
        if self.state.context.is_some() {
            stops.push(Stop::Context);
        }
        if menu::available(&self.state, Menu::Agent) {
            stops.push(Stop::Menu(Menu::Agent));
        }
        if crate::voice::supported() {
            stops.push(Stop::Mic);
        }
        if self.state.working {
            stops.push(Stop::StopTurn);
        }
        if self.has_draft(app) {
            stops.push(Stop::Send);
        }
        stops
    }

    pub(super) fn on_key(&mut self, key: &Keystroke, ctx: &mut ViewContext<Self>) {
        if self.menu.is_some() {
            return self.menu_key(key, ctx);
        }
        if self.slash_key(key, ctx) {
            return;
        }
        if self.mention_key(key, ctx) {
            return;
        }
        let shift = key.shift;
        let plain = !(key.cmd || key.ctrl || key.alt || key.meta || shift);
        let edits = self.editing.is_some() || self.commenting.is_some();
        if edits && self.edit_editor.as_ref(ctx).is_focused(ctx) {
            match key.key.as_str() {
                k if is_enter(k) && !shift && !key.alt => self.save_edit(ctx),
                "escape" => self.cancel_edit(ctx),
                "tab" => self.cycle(shift, ctx),
                _ => {}
            }
            return;
        }
        if let Some(stop) = self.stop.clone() {
            return self.stop_key(stop, key, ctx);
        }
        match key.key.as_str() {
            k if is_enter(k) => {
                match keys::enter(chord(key), cfg!(target_os = "macos"), self.turn()) {
                    Enter::Send { steer } => self.send(steer, ctx),
                    Enter::NewLine => ctx.update_view(&self.editor, |editor, ectx| {
                        editor.insert_line(ectx)
                    }),
                    Enter::Ignore => {}
                }
            }
            "up" if key.alt && !(shift || key.cmd || key.ctrl || key.meta) => {
                self.edit_newest_waiting(ctx)
            }
            "up" if plain => {
                let current = self.text(ctx);
                if let Some(text) = self.history.earlier(&current) {
                    self.put_text(&text, ctx);
                }
            }
            "down" if plain => {
                let current = self.text(ctx);
                if let Some(text) = self.history.later(&current) {
                    self.put_text(&text, ctx);
                }
            }
            "tab" if plain && self.take_suggestion(ctx) => {}
            "tab" => self.cycle(shift, ctx),
            "escape" if self.drop_suggestion(ctx) => {}
            "escape" => {
                // Leave the field; the next Escape is the tab's.
                ctx.focus_self();
                self.redraw_fields(ctx);
            }
            _ => {}
        }
    }

    fn menu_key(&mut self, key: &Keystroke, ctx: &mut ViewContext<Self>) {
        let Some(open) = self.menu else {
            return;
        };
        if open.menu == Menu::Agent {
            if let Some(at) = model_key(key) {
                return self.pick_highlighted(at, ctx);
            }
        }
        let count = match open.menu {
            Menu::Agent => self.model_rows(ctx).len(),
            Menu::Access => menu::levels(&self.state.agent).len(),
            Menu::Snooze => crate::chat::snooze::choices(crate::chat::snooze::now()).len(),
            Menu::Project => super::project::picks(&self.state).len(),
            Menu::Aside => self.aside.len(),
            Menu::Others => self.askable(ctx).len(),
        };
        let searching = self.filter_editor.as_ref(ctx).is_focused(ctx);
        match key.key.as_str() {
            // From the search to the effort, for the arrows.
            "tab" if open.menu == Menu::Agent && !self.state.efforts.is_empty() => {
                if searching {
                    ctx.focus_self();
                } else {
                    ctx.focus(&self.filter_editor);
                }
                self.redraw_fields(ctx);
            }
            "escape" | "tab" => self.close_menu(ctx),
            "left" | "right" if open.menu == Menu::Agent => {
                self.step_effort(key.key == "right", ctx)
            }
            "up" | "down" => {
                let at = menu::step(open.highlight, count, key.key == "down");
                if let Some(open) = &mut self.menu {
                    open.highlight = at;
                }
                match open.menu {
                    Menu::Agent => self.show_highlight(at),
                    Menu::Project => self.show_project(at),
                    Menu::Aside => self.show_aside(at),
                    Menu::Others => self.show_other(at),
                    Menu::Access | Menu::Snooze => {}
                }
            }
            k if is_enter(k) || (k == " " && !searching) => match open.menu {
                Menu::Agent => self.pick_highlighted(open.highlight, ctx),
                Menu::Access => {
                    if let Some(level) = menu::levels(&self.state.agent).get(open.highlight) {
                        self.pick(Pick::Access(level.access), ctx);
                    }
                }
                Menu::Project => {
                    let picks = super::project::picks(&self.state);
                    if let Some(root) = picks.into_iter().nth(open.highlight) {
                        self.pick(Pick::Project(root), ctx);
                    }
                }
                Menu::Aside => self.bring_back(open.highlight, ctx),
                Menu::Others => self.toggle_highlighted_other(open.highlight, ctx),
                Menu::Snooze => {
                    if let Some((_, at)) =
                        crate::chat::snooze::choices(crate::chat::snooze::now()).get(open.highlight)
                    {
                        self.pick(Pick::Snooze(at.timestamp_millis()), ctx);
                    }
                }
            },
            _ => {}
        }
    }

    /// Keys for the `@` list. True when it took one.
    fn mention_key(&mut self, key: &Keystroke, ctx: &mut ViewContext<Self>) -> bool {
        let editor = self.editor.as_ref(ctx);
        if !editor.is_focused(ctx) {
            return false;
        }
        let Some((_, _, entries, selected, _)) = editor.chat_mention_menu() else {
            return false;
        };
        let count = entries.len();
        let close = |view: &mut Self, ctx: &mut ViewContext<Self>| {
            ctx.update_view(&view.editor, |editor, ectx| editor.close_mention(ectx));
        };
        match key.key.as_str() {
            "escape" => close(self, ctx),
            // Nothing to pick: the key means what it usually does.
            _ if count == 0 => {
                close(self, ctx);
                return false;
            }
            "up" | "down" => {
                let at = menu::step(selected, count, key.key == "down");
                ctx.update_view(&self.editor, |editor, ectx| {
                    editor.set_mention_selected(at, ectx)
                });
            }
            k if (is_enter(k) || k == "tab") && !key.shift => {
                ctx.update_view(&self.editor, |editor, ectx| {
                    editor.pick_mention_index(selected, ectx)
                });
            }
            _ => return false,
        }
        true
    }

    fn cycle(&mut self, back: bool, ctx: &mut ViewContext<Self>) {
        let stops = self.stops(ctx);
        let at = self
            .stop
            .as_ref()
            .and_then(|stop| stops.iter().position(|s| s == stop));
        let next = match (at, back) {
            (None, false) => Some(0),
            (None, true) => stops.len().checked_sub(1),
            (Some(at), false) => Some(at + 1),
            (Some(at), true) => at.checked_sub(1),
        };
        self.stop = next.and_then(|next| stops.get(next).cloned());
        if self.stop.is_some() {
            ctx.focus_self();
            self.redraw_fields(ctx);
        } else {
            self.focus_field(ctx);
        }
    }

    fn stop_key(&mut self, stop: Stop, key: &Keystroke, ctx: &mut ViewContext<Self>) {
        match key.key.as_str() {
            "tab" => self.cycle(key.shift, ctx),
            "left" => self.cycle(true, ctx),
            "right" => self.cycle(false, ctx),
            "escape" => {
                self.stop = None;
                self.focus_field(ctx);
            }
            "up" | "down" if key.alt => {
                let (Stop::SendNow(id) | Stop::Edit(id) | Stop::Remove(id)) = stop else {
                    return;
                };
                let Some(at) = self.waiting().iter().position(|entry| entry.id == id) else {
                    return;
                };
                let to = if key.key == "up" {
                    at.saturating_sub(1)
                } else {
                    at + 1
                };
                self.move_waiting(id, to, ctx);
            }
            "up" | "down" => {}
            k if is_enter(k) || k == " " => self.activate(stop, ctx),
            typed if typed.chars().count() == 1 => {
                // Typing goes back to the message.
                let typed = typed.to_string();
                self.insert_text(&typed, ctx);
            }
            _ => {}
        }
    }

    fn activate(&mut self, stop: Stop, ctx: &mut ViewContext<Self>) {
        let at = self.stops(ctx).iter().position(|s| *s == stop).unwrap_or(0);
        let action = match stop.clone() {
            Stop::Resume => ComposerAction::Resume,
            Stop::SendNow(id) => ComposerAction::SendNow(id),
            Stop::Edit(id) => ComposerAction::Edit(id),
            Stop::Remove(id) => ComposerAction::RemoveWaiting(id),
            Stop::File(path) => ComposerAction::OpenFile(path),
            Stop::RemoveFile(path) => ComposerAction::RemoveFile(path),
            Stop::RemoveLink(at) => ComposerAction::RemoveLink(at),
            Stop::CommentQuote(at) => ComposerAction::CommentQuote(at),
            Stop::RemoveQuote(at) => ComposerAction::RemoveQuote(at),
            Stop::RemoveOther(at) => ComposerAction::RemoveOther(at),
            Stop::Attach => ComposerAction::OpenAdd,
            Stop::Menu(menu) => {
                self.toggle_menu(menu, ctx);
                return;
            }
            Stop::Context => return,
            Stop::Mic => ComposerAction::Mic,
            Stop::StopTurn => {
                ctx.emit(ComposerEvent::Stop);
                return;
            }
            Stop::Send => ComposerAction::Send,
        };
        self.handle_action(&action, ctx);
        // The control went away: stay in the same place.
        if self.stop.as_ref() == Some(&stop) {
            let stops = self.stops(ctx);
            if !stops.contains(&stop) {
                self.stop = stops.get(at.min(stops.len().saturating_sub(1))).cloned();
            }
        }
    }
}
