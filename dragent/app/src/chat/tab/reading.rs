//! A reply being read aloud in this tab: the word it is at, kept in view, and
//! the little player over the message box.

use super::view::ChatTabView;
use super::welcome::Look;
use warpui::elements::Element;
use warpui::ViewContext;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderAct {
    /// Hold on, or go on.
    Pause,
    /// The next speed.
    Speed,
    /// Show the word it is at, and keep up with it again.
    Back,
    Stop,
}

/// Where the voice is.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// The reply's line.
    pub line: String,
    pub word: Option<Word>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub row: String,
    pub text: String,
    /// Which one of its kind it is in the row.
    pub nth: usize,
    /// About how far down the row it is.
    down: f32,
}

#[derive(Default)]
pub struct Reading {
    place: Option<Place>,
    /// The person scrolled away from the word.
    left: bool,
}

impl Reading {
    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }
}

#[cfg(target_family = "wasm")]
impl ChatTabView {
    pub(super) fn read_from(&mut self, _: &str, _: &mut ViewContext<Self>) {}
    pub(super) fn read_on(&mut self, _: &mut ViewContext<Self>) {}
    pub(super) fn reader_act(&mut self, _: ReaderAct, _: &mut ViewContext<Self>) {}
    pub(super) fn scrolled_reading(&mut self) {}
    pub(super) fn reader(&self, _: &Look<'_>) -> Option<Box<dyn Element>> {
        None
    }
}

#[cfg(not(target_family = "wasm"))]
mod native {
    use dragent_viewer::terminal::render::markdown_find::{folded, matches, plain_text};
    use dragent_viewer::terminal::render::markdown_spoken::Spoken;
    use warpui::elements::{
        CrossAxisAlignment, Expanded, Flex, Hoverable, MainAxisSize, ParentElement, Text,
    };
    use warpui::platform::Cursor;

    use super::super::acts::Act;
    use super::super::find::{lines_before, place_of};
    use super::super::rows::Rows;
    use super::super::welcome::{boxed, mouse};
    use super::*;
    use crate::chat::read_aloud;
    use crate::icons::{render_icon, AppIcon};
    use crate::theme::type_scale;

    /// A word nearer to the foot of the view than this moves it up.
    const FOOT: f32 = 90.0;

    impl ChatTabView {
        /// The button under a reply: read it, or stop.
        pub(in crate::chat::tab) fn read_aloud(
            &mut self,
            key: &str,
            text: &str,
            ctx: &mut ViewContext<Self>,
        ) {
            let Some(chat) = self.chat.id() else { return };
            if read_aloud::is_reading(chat, key) {
                read_aloud::stop();
                return self.read_on(ctx);
            }
            self.start_reading(key, Spoken::new(text), 0, ctx);
        }

        fn start_reading(
            &mut self,
            key: &str,
            text: Spoken,
            from: usize,
            ctx: &mut ViewContext<Self>,
        ) {
            let Some(chat) = self.chat.id() else { return };
            let tell = self.tell.clone();
            read_aloud::start(chat, key, text, from, move |trouble| {
                tell.act(Act::ReadOut(trouble))
            });
            self.reading.left = false;
            self.read_on(ctx);
        }

        /// Read on from the highlighted `words`: to the end of the reply they
        /// are in, or else just them.
        pub(in crate::chat::tab) fn read_from(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
            let (from, to) = self.highlight.pointer.get();
            match self.reply_at(words, from.y().min(to.y())) {
                Some((line, reply, at)) => self.start_reading(&line, Spoken::new(&reply), at, ctx),
                None => self.start_reading("", Spoken::plain(words), 0, ctx),
            }
        }

        /// The reply drawn at `y` with `words` in it: its line, its text and
        /// how far into that they are.
        fn reply_at(&self, words: &str, y: f32) -> Option<(String, String, usize)> {
            let first = words.lines().map(str::trim).find(|line| !line.is_empty())?;
            let query = folded(first);
            let (row, top) = self.rows.row_at(y)?;
            let (line, reply) = self
                .chat
                .shown()
                .rows()
                .iter()
                .find_map(|entry| match entry {
                    crate::chat::layout::Entry::Reply {
                        id,
                        text,
                        streaming: false,
                        ..
                    } => {
                        let line = format!("reply:{id}");
                        let parts = self.rows.of_line(&line);
                        parts
                            .iter()
                            .any(|(key, _)| *key == row)
                            .then(|| (line, text.clone()))
                    }
                    _ => None,
                })?;
            // The one nearest to where the highlight is, of those in that row.
            let mut before = 0;
            for (key, text) in self.rows.of_line(&line) {
                let drawn = folded(&plain_text(&text));
                let found = matches(&drawn, &query);
                if key != row {
                    before += found.len();
                    continue;
                }
                let far = |at: usize| {
                    let over = lines_before(&drawn[..at], self.rows.columns());
                    (top + Rows::down(over) - y).abs()
                };
                let nearest = (0..found.len())
                    .min_by(|a, b| far(found[*a].start).total_cmp(&far(found[*b].start)))?;
                let all = folded(&plain_text(&reply));
                let at = matches(&all, &query).get(before + nearest)?.start;
                return Some((line, reply, at));
            }
            None
        }

        /// The voice is at another word, or done.
        pub(in crate::chat::tab) fn read_on(&mut self, ctx: &mut ViewContext<Self>) {
            let shown = self.chat.id().and_then(read_aloud::shown);
            self.reading.place = shown.map(|shown| {
                let word = shown.word.and_then(|(text, nth)| {
                    let parts = self.rows.of_line(&shown.key);
                    let (row, nth, over) =
                        place_of(&parts, &folded(&text), nth, self.rows.columns())?;
                    Some(Word {
                        row,
                        text,
                        nth,
                        down: Rows::down(over),
                    })
                });
                Place {
                    line: shown.key,
                    word,
                }
            });
            if !self.reading.left {
                self.show_word(false);
            }
            ctx.notify();
        }

        /// Whether the word being read is on screen.
        fn word_in_view(&self) -> Option<bool> {
            let word = self.reading.place.as_ref()?.word.as_ref()?;
            let Some(top) = self.rows.top_of(&word.row) else {
                return Some(false);
            };
            let y = top + word.down;
            let height = self.rows.height();
            Some(height <= 0.0 || (y >= 0.0 && y <= height - FOOT.min(height / 3.0)))
        }

        fn show_word(&self, always: bool) {
            let word = self
                .reading
                .place
                .as_ref()
                .and_then(|place| place.word.as_ref());
            let Some(word) = word else { return };
            if always || self.word_in_view() == Some(false) {
                self.rows.show_row(
                    &word.row,
                    if word.down > 200.0 {
                        140.0 - word.down
                    } else {
                        90.0
                    },
                );
            }
        }

        /// The person scrolled: they may look elsewhere while it reads.
        pub(in crate::chat::tab) fn scrolled_reading(&mut self) {
            if let Some(seen) = self.word_in_view() {
                self.reading.left = !seen;
            }
        }

        pub(in crate::chat::tab) fn reader_act(
            &mut self,
            act: ReaderAct,
            ctx: &mut ViewContext<Self>,
        ) {
            match act {
                ReaderAct::Pause => read_aloud::pause(),
                ReaderAct::Speed => read_aloud::next_speed(),
                ReaderAct::Stop => read_aloud::stop(),
                ReaderAct::Back => {
                    self.reading.left = false;
                    self.show_word(true);
                }
            }
            self.read_on(ctx);
        }

        /// The player, while something is read in this chat.
        pub(in crate::chat::tab) fn reader(&self, look: &Look<'_>) -> Option<Box<dyn Element>> {
            use crate::i18n::translate;
            let shown = self.chat.id().and_then(read_aloud::shown)?;
            let theme = look.theme;
            let label = if shown.paused {
                translate("chat.reader.paused", "Reading paused")
            } else {
                translate("chat.reader.reading", "Reading aloud")
            };
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(
                    AppIcon::Asset("icons/speaker.svg"),
                    theme.sub_text(),
                    14.0,
                ))
                .with_child(Expanded::new(1.0, words(look, label, theme.main_text())).finish());
            if self.reading.left {
                let label = translate("chat.reader.back", "Back to the word");
                row = row.with_child(button(look, ReaderAct::Back, None, label, String::new()));
            }
            let speed = translate("chat.reader.speed", "How fast it reads");
            row = row.with_child(button(
                look,
                ReaderAct::Speed,
                None,
                read_aloud::speed_name(),
                speed,
            ));
            let (icon, name) = if shown.paused {
                (AppIcon::Play, translate("chat.reader.go-on", "Go on"))
            } else {
                (
                    AppIcon::Asset("icons/pause.svg"),
                    translate("chat.reader.pause", "Pause"),
                )
            };
            row = row.with_child(button(
                look,
                ReaderAct::Pause,
                Some(icon),
                String::new(),
                name,
            ));
            let stop = translate("chat.reply.stop-reading", "Stop reading");
            row = row.with_child(button(
                look,
                ReaderAct::Stop,
                Some(AppIcon::XClose),
                String::new(),
                stop,
            ));
            Some(boxed(look, row.finish()))
        }

        /// For the interface previews: the first answer being read.
        pub(in crate::chat::tab) fn preview_reading(
            &mut self,
            word: &str,
            ctx: &mut ViewContext<Self>,
        ) {
            let reply = self
                .chat
                .shown()
                .rows()
                .iter()
                .rev()
                .find_map(|entry| match entry {
                    crate::chat::layout::Entry::Reply { id, text, .. } => {
                        Some((format!("reply:{id}"), text.clone()))
                    }
                    _ => None,
                });
            if let (Some(chat), Some((key, text))) = (self.chat.id(), reply) {
                read_aloud::preview(chat, &key, &text, word);
                self.rows.sync(&self.chat, &self.tell);
                self.reading.left = true;
                self.read_on(ctx);
            }
        }
    }

    fn words(look: &Look<'_>, words: String, color: warpui::color::ColorU) -> Box<dyn Element> {
        Text::new(words, look.ui, type_scale::body())
            .with_color(color)
            .soft_wrap(false)
            .finish()
    }

    /// An icon or a word, with `name` over it when the pointer is there.
    fn button(
        look: &Look<'_>,
        act: ReaderAct,
        icon: Option<AppIcon>,
        label: String,
        name: String,
    ) -> Box<dyn Element> {
        use warpui::elements::{Container, CornerRadius, Radius};
        let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
        Hoverable::new(mouse(look, &format!("reader:{act:?}")), move |state| {
            let color = if state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            let inside = match icon {
                Some(icon) => render_icon(icon, color, 14.0),
                None => Text::new(label, ui, type_scale::small())
                    .with_color(color)
                    .soft_wrap(false)
                    .finish(),
            };
            let mut body = Container::new(inside)
                .with_horizontal_padding(6.0)
                .with_vertical_padding(4.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
            if state.is_hovered() {
                body = body.with_background_color(theme.surface_3());
            }
            if name.is_empty() {
                return body.finish();
            }
            crate::workspace::ide_chrome::tooltip_above(
                body.finish(),
                state.is_hovered(),
                name,
                &theme,
                ui,
            )
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |_, _, _| tell.act(Act::Reader(act)))
        .finish()
    }
}
