//! What a block shows beside words: the pictures and files the person sent,
//! those the agent took or named, its live pages, and what a step did.

use std::ops::Range;
use std::path::{Path, PathBuf};

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, Hoverable, MainAxisSize,
    ParentElement, Shrinkable, Text,
};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::card::Card;
use super::work::{LivePage, Step};
use super::Suggestion;
use crate::chat::composer::quotes::{commented, split};
use crate::chat::media::{is_audio_path, is_video_path};
use crate::chat::message::{file_badge, is_image};
use crate::chat::tab::pictures::{media_in_text, web_address};
use crate::i18n::translate;
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::{BlockAct, TerminalAction};
use crate::terminal::view::agent_show::{step_key, AgentShow, Log};
use crate::theme::text_size;

/// As much of a quote as a block shows.
const QUOTED: usize = 400;
const QUOTED_LINES: usize = 4;
/// What stands left and right of a block's words.
const EDGES: f32 = 41.0;
/// Pictures no wider than words are.
const LANE: f32 = 860.0;
/// What the person sent is known to them: smaller.
const SENT: f32 = 420.0;
/// A file's name is cut short there.
const NAME: f32 = 260.0;
/// Pictures that show of steps that are folded: the last of them.
const FEW: usize = 4;

fn is_media(path: &Path) -> bool {
    is_image(path) || is_video_path(path) || is_audio_path(path)
}

impl Suggestion {
    /// The conversation it is part of, for the voice that reads it.
    pub(crate) fn chat_id(&self) -> uuid::Uuid {
        self.work.at.map_or(uuid::Uuid::nil(), |(chat, _)| chat)
    }

    /// `path` as the agent or the person named it, whole.
    fn placed(&self, path: &Path) -> PathBuf {
        match &self.work.folder {
            Some(folder) if web_address(path).is_none() => folder.join(path),
            _ => path.to_path_buf(),
        }
    }

    /// Pictures, videos and audio that `words` of the agent show.
    pub(super) fn named_in(&self, words: &str) -> Vec<PathBuf> {
        media_in_text(words)
            .iter()
            .map(|path| self.placed(path))
            .collect()
    }

    /// Pictures of steps `which`, without those its words show anyway.
    pub(super) fn taken_unnamed(&self, which: &Range<usize>) -> Vec<PathBuf> {
        let mut taken = self.work.taken_in(which);
        if !taken.is_empty() {
            let named: Vec<_> = self
                .work
                .said
                .iter()
                .flat_map(|said| self.named_in(&said.text))
                .collect();
            taken.retain(|path| !named.contains(path));
        }
        taken
    }

    /// All the agent said, for reading it aloud.
    pub(crate) fn words_of_answer(&self) -> String {
        match self.work.said.last() {
            Some(last) => super::story::shown(&last.text).to_string(),
            None => self
                .answer
                .as_ref()
                .map(|answer| answer.offer.text.clone())
                .unwrap_or_default(),
        }
    }

    /// What was asked for on one line, without what it quotes.
    pub(crate) fn request_line(&self) -> String {
        let all = self.request_words();
        let (quotes, words) = split(&all);
        // Nothing but a quote: that is what it is about.
        let quoted = quotes.first().map(|quote| commented(quote)).map(|(words, comment)| comment.unwrap_or(words));
        let words = if words.trim().is_empty() { quoted.unwrap_or_default() } else { words };
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What was asked for as it was written, or what it was about.
    pub(crate) fn request_words(&self) -> String {
        match (&self.words, &self.block) {
            (Some(words), _) => words.clone(),
            (None, Some((_, command))) => crate::i18n::translate_fmt(
                "terminal.block.fix",
                "Fix {command}",
                &[("command", command)],
            ),
            (None, None) => String::new(),
        }
    }
}

/// Every picture a block shows, in its order.
pub(crate) fn pictures_of(card: &Suggestion) -> Vec<PathBuf> {
    if card.gone {
        return Vec::new();
    }
    let added = card.added.iter().flat_map(|added| &added.files);
    let sent = card.files.iter().chain(added).cloned();
    let taken = card.work.taken.iter().map(|taken| taken.path.clone());
    let named = card
        .work
        .said
        .iter()
        .flat_map(|said| card.named_in(&said.text));
    let all = sent.chain(taken).chain(named);
    all.filter(|path| {
        (is_image(path) || web_address(path).is_some())
            && !is_video_path(path)
            && !is_audio_path(path)
    })
    .collect()
}

impl Card<'_> {
    pub(super) fn lane(&self) -> f32 {
        (self.ctx.content_width_px - EDGES).clamp(80.0, LANE)
    }

    pub(super) fn on_block(&self, act: BlockAct) -> TerminalAction {
        TerminalAction::OnBlock(self.card.turn, act)
    }

    fn tiles(&self, paths: &[PathBuf], width: f32, show: &AgentShow) -> Option<Box<dyn Element>> {
        (!paths.is_empty()).then(|| {
            show.book
                .shown(paths, width, &self.ctx.theme, self.ui(), &show.tell)
        })
    }

    /// What the words a message begins with quote, a few lines of each.
    pub(super) fn quoted(&self, message: &str) -> Vec<Box<dyn Element>> {
        let theme = self.ctx.theme;
        let quotes = split(message).0;
        let rows = quotes.iter().map(|quote| {
            let (words, comment) = commented(quote);
            let lines: Vec<&str> = words.lines().take(QUOTED_LINES).collect();
            let mut shown: String = lines.join("\n").chars().take(QUOTED).collect();
            if shown.len() < words.trim_end().len() {
                shown.push('…');
            }
            let said = |words: String, ink| self.text(words, 13.0, ink).with_line_height_ratio(1.4);
            let column = Flex::column()
                .with_spacing(4.0)
                .with_child(said(shown, theme.sub_text()).finish())
                .with_children(comment.map(|words| said(words.to_string(), theme.main_text()).finish()));
            Container::new(column.finish())
                .with_border(Border::left(2.0).with_border_color(theme.outline()))
                .with_padding_left(10.0)
                .finish()
        });
        rows.collect()
    }

    /// The pictures and files the person sent along with their words number
    /// `part`.
    pub(super) fn sent(
        &self,
        files: &[PathBuf],
        part: usize,
        show: &AgentShow,
    ) -> Vec<Box<dyn Element>> {
        let (media, files): (Vec<_>, Vec<_>) =
            files.iter().cloned().partition(|path| is_media(path));
        let mut rows: Vec<_> = self
            .tiles(&media, self.lane().min(SENT), show)
            .into_iter()
            .collect();
        if !files.is_empty() {
            let mut row = warpui::elements::Wrap::row()
                .with_spacing(6.0)
                .with_run_spacing(6.0);
            for (at, path) in files.iter().enumerate() {
                row.add_child(self.chip(&format!("block-file-{part}-{at}"), path, show));
            }
            rows.push(row.finish());
        }
        rows
    }

    /// A file that opens, or says that it is no longer there.
    fn chip(&self, key: &str, path: &Path, show: &AgentShow) -> Box<dyn Element> {
        let (theme, ui, mono) = (self.ctx.theme, self.ui(), self.ctx.mono);
        let gone = show.book.is_there(path, &show.tell) == Some(false);
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let (badge, ink) = (
            file_badge(path),
            if gone {
                theme.disabled_text()
            } else {
                theme.main_text()
            },
        );
        let open = self.on_block(BlockAct::Open(path.to_path_buf()));
        let chip = Hoverable::new(self.ctx.mouse_state(&self.key(key)), move |state| {
            let line = |words: String, font, size, ink| {
                Text::new(words, font, text_size(size))
                    .with_color(ink)
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish()
            };
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(line(badge, mono, 10.0, theme.sub_text()))
                .with_child(
                    ConstrainedBox::new(line(name, ui, 13.0, ink))
                        .with_max_width(NAME)
                        .finish(),
                );
            if gone {
                let words = translate("terminal.block.file-gone", "no longer there");
                row = row.with_child(line(words, ui, 12.0, theme.sub_text()));
            }
            Container::new(row.finish())
                .with_horizontal_padding(10.0)
                .with_vertical_padding(6.0)
                .with_background_color(if state.is_hovered() && !gone {
                    theme.surface_3()
                } else {
                    theme.surface_1()
                })
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish()
        });
        match gone {
            true => chip.finish(),
            false => {
                let chip = chip.with_cursor(Cursor::PointingHand);
                chip.on_click(move |event, _, _| event.dispatch_typed_action(open.clone()))
                    .finish()
            }
        }
    }

    /// What its words show: once they are written, as a name still being
    /// written is another file's.
    pub(super) fn named(
        &self,
        words: &str,
        writing: bool,
        show: &AgentShow,
    ) -> Option<Box<dyn Element>> {
        if writing {
            return None;
        }
        self.tiles(&self.card.named_in(words), self.lane(), show)
    }

    /// The pictures of steps `which`; `all`: not only the last ones.
    pub(super) fn step_pictures(
        &self,
        which: &Range<usize>,
        all: bool,
        show: &AgentShow,
    ) -> Option<Box<dyn Element>> {
        let taken = self.card.taken_unnamed(which);
        let from = if all {
            0
        } else {
            taken.len().saturating_sub(FEW)
        };
        self.tiles(&taken[from..], self.lane(), show)
    }

    pub(super) fn page(&self, page: &LivePage, show: &AgentShow) -> Box<dyn Element> {
        let page = show
            .pages
            .block(page, self.card.turn, &show.tell, &self.ctx.theme, self.ui());
        let page = ConstrainedBox::new(page).with_max_width(LANE).finish();
        Flex::row()
            .with_child(Shrinkable::new(1.0, page).finish())
            .finish()
    }

    /// What step `step` did, while it is open.
    pub(super) fn details(&self, step: &Step, show: &AgentShow) -> Option<Box<dyn Element>> {
        let open = show.open.borrow();
        if !open.contains(&step_key(self.card.turn, &step.id)) {
            return None;
        }
        let theme = self.ctx.theme;
        let say = |words: String| self.text(words, 12.5, theme.sub_text()).finish();
        let agent = self.card.agent.map_or("", |agent| agent.command_key());
        let nothing = || {
            say(translate(
                "terminal.block.nothing-more",
                "There is nothing more to show of this step.",
            ))
        };
        let body = match show.logs.get(&self.card.turn) {
            None | Some(Log::Reading) => say(translate("terminal.block.reading", "Looking it up…")),
            Some(Log::Gone(why)) => say(why.clone()),
            Some(Log::Here(chat)) => crate::chat::in_terminal::call_details(
                chat,
                &step.id,
                agent,
                self.ctx,
                &open,
                show.tell.emit(),
            )
            .unwrap_or_else(nothing),
        };
        Some(
            Container::new(body)
                .with_padding_left(21.0)
                .with_padding_top(3.0)
                .with_padding_bottom(5.0)
                .finish(),
        )
    }

    /// A small icon at the block's right that says what it does.
    pub(super) fn small(
        &self,
        name: &str,
        icon: AppIcon,
        label: String,
        on: bool,
        act: BlockAct,
    ) -> Box<dyn Element> {
        let (theme, ui, act) = (self.ctx.theme, self.ui(), self.on_block(act));
        let button = Hoverable::new(self.ctx.mouse_state(&self.key(name)), move |state| {
            let ink = if on || state.is_hovered() {
                theme.main_text()
            } else {
                theme.disabled_text()
            };
            let icon = Container::new(render_icon(icon, ink, 13.0))
                .with_uniform_padding(4.0)
                .with_background_color(if on || state.is_hovered() {
                    theme.surface_3()
                } else {
                    theme.scrim(0)
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
                .finish();
            crate::workspace::ide_chrome::tooltip_above(icon, state.is_hovered(), label, &theme, ui)
        });
        let button = button.with_cursor(Cursor::PointingHand);
        button
            .on_click(move |event, _, _| event.dispatch_typed_action(act.clone()))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::super::work::{Doing, Went};
    use super::super::Stage;
    use super::*;

    #[test]
    fn a_block_shows_each_picture_once_and_from_where_the_agent_works() {
        let mut card = Suggestion::new(None, Stage::Ready);
        card.work.folder = Some("/w".into());
        card.files = vec!["/home/sketch.png".into(), "/home/spec.pdf".into()];
        card.work.steps = vec![Step {
            id: "a".into(),
            doing: Doing::Other,
            about: "look".into(),
            went: Went::Well,
        }];
        card.work
            .took("a", &["/tmp/1.png".into(), "/w/shots/after.png".into()]);
        card.work.say("Before and after:\n\n![before](/tmp/b.png) ![after](shots/after.png) ![clip](demo.mp4)", true);
        assert_eq!(
            card.named_in(&card.work.said[0].text),
            ["/tmp/b.png", "/w/shots/after.png", "/w/demo.mp4"].map(PathBuf::from)
        );
        assert_eq!(card.taken_unnamed(&(0..1)), [PathBuf::from("/tmp/1.png")]);
        let all = pictures_of(&card);
        assert!(!all
            .iter()
            .any(|path| path.ends_with("spec.pdf") || path.ends_with("demo.mp4")));
        assert_eq!(all[0], Path::new("/home/sketch.png"));
        card.gone = true;
        assert!(pictures_of(&card).is_empty());
    }

    #[test]
    fn a_quote_is_never_shown_with_its_marks() {
        let card = Suggestion { words: Some("> no such table\n> orders\n\nwhy is that?".into()), ..Suggestion::new(None, Stage::Ready) };
        let request = |card: &Suggestion| card.request_line();
        assert_eq!(request(&card), "why is that?");
        let only = Suggestion { words: Some("> no such table".into()), ..card };
        assert_eq!(request(&only), "no such table");
    }
}
