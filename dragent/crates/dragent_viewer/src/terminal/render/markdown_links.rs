//! Words as they are drawn in a reply: one text a paragraph, with the links
//! in it to click and its newest words fading in.
//!
//! What a link does and which words are new belong to the caller. Drawing
//! runs through plain functions, so both are held for the time of a render.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use warpui::color::ColorU;
use warpui::elements::{Element, MouseStateHandle, Point, SizeConstraint, Text};
use warpui::fonts::Weight;
use warpui::geometry::vector::Vector2F;
use warpui::platform::Cursor;
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::elements::{PartialClickableElement, SelectableElement};
use warpui_core::event::{DispatchedEvent, Event, ModifiersState};

use crate::terminal::render::markdown_bidi;
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_formula_line::{FormulaLines, Piece, Reads};
use crate::terminal::render::markdown_inline::CharStyle;
use crate::terminal::render::markdown_state::{mouse_handle, state_key};
use crate::terminal::render::markdown_tables::styled_text;
use crate::theme::Theme;

/// A link in a text: its characters, and the address or file it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) range: Range<usize>,
    pub(crate) to: String,
}

/// One math span inside [`Inline`]: its character range (delimiters
/// included, as drawn when it cannot be typeset), its LaTeX, and whether it
/// was display maths.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MathSpan {
    pub(crate) range: Range<usize>,
    pub(crate) latex: String,
    pub(crate) display: bool,
}

/// A run of words with the style of each character. No styles: all plain.
#[derive(Clone, Default)]
pub(crate) struct Inline {
    pub(crate) text: String,
    pub(crate) styles: Vec<CharStyle>,
    pub(crate) links: Vec<Link>,
    pub(crate) maths: Vec<MathSpan>,
}

impl Inline {
    /// The characters in `range` alone, with the links wholly in it.
    pub(crate) fn slice(&self, range: Range<usize>) -> Inline {
        let end = range.end.min(self.styles.len());
        Inline {
            text: self
                .text
                .chars()
                .skip(range.start)
                .take(range.len())
                .collect(),
            styles: self
                .styles
                .get(range.start..end)
                .unwrap_or_default()
                .to_vec(),
            links: self
                .links
                .iter()
                .filter(|link| link.range.start >= range.start && link.range.end <= range.end)
                .map(|link| Link {
                    range: link.range.start - range.start..link.range.end - range.start,
                    to: link.to.clone(),
                })
                .collect(),
            maths: self
                .maths
                .iter()
                .filter(|span| span.range.start >= range.start && span.range.end <= range.end)
                .map(|span| MathSpan {
                    range: span.range.start - range.start..span.range.end - range.start,
                    latex: span.latex.clone(),
                    display: span.display,
                })
                .collect(),
        }
    }

    /// Word by word, each with the space after it, and whether the line ends
    /// there. A link keeps to its address in every word it covers.
    fn words(&self) -> Vec<(Inline, bool)> {
        let mut words = Vec::new();
        let mut start = 0usize;
        let chars: Vec<char> = self.text.chars().collect();
        for (index, c) in chars.iter().enumerate() {
            if matches!(c, ' ' | '\n') {
                let end = if *c == ' ' { index + 1 } else { index };
                words.push((self.word(start..end), *c == '\n'));
                start = index + 1;
            }
        }
        words.push((self.word(start..chars.len()), false));
        words
    }

    fn word(&self, range: Range<usize>) -> Inline {
        let mut word = self.slice(range.clone());
        word.links = self
            .links
            .iter()
            .filter(|link| link.range.start < range.end && range.start < link.range.end)
            .map(|link| Link {
                range: link.range.start.max(range.start) - range.start
                    ..link.range.end.min(range.end) - range.start,
                to: link.to.clone(),
            })
            .collect();
        word
    }

    /// The LaTeX when this is a lone display formula and nothing else.
    pub(crate) fn only_display_math(&self) -> Option<&str> {
        let [span] = self.maths.as_slice() else {
            return None;
        };
        if !span.display {
            return None;
        }
        let before: String = self.text.chars().take(span.range.start).collect();
        let after: String = self.text.chars().skip(span.range.end).collect();
        (before.trim().is_empty() && after.trim().is_empty()).then_some(span.latex.as_str())
    }

    /// Body words in `style`.
    pub(crate) fn body(self, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
        self.draw(
            style.body_size,
            Weight::Normal,
            theme.main_text(),
            theme,
            style,
        )
    }

    pub(crate) fn draw(
        mut self,
        size: f32,
        weight: Weight,
        color: ColorU,
        theme: Theme,
        style: MarkdownStyle,
    ) -> Box<dyn Element> {
        if self.text.is_empty() {
            return warpui::elements::Empty::new().finish();
        }
        // Typeset maths need their own boxes. In a link's words they stay
        // `$...$`, so that the whole link can be pressed.
        let in_link = |span: &MathSpan| {
            self.links
                .iter()
                .any(|link| link.range.start < span.range.end && span.range.start < link.range.end)
        };
        if !self.maths.is_empty() && !self.maths.iter().any(in_link) {
            return draw_math_segments(self, size, weight, color, theme, style);
        }
        let target = TARGET.with(|held| held.borrow().last().cloned());
        let Some(target) = target.filter(|_| !self.links.is_empty()) else {
            let text = styled_text(self.text, &self.styles, size, weight, color, theme, style);
            return text.finish();
        };
        if let Some(selected) = &target.selected {
            for link in self.links.iter().filter(|link| link.to == *selected) {
                for style in self
                    .styles
                    .get_mut(link.range.clone())
                    .into_iter()
                    .flatten()
                {
                    style.selected = true;
                }
            }
        }
        let keys: Vec<String> = self
            .links
            .iter()
            .map(|link| hover_key(&self.text, link))
            .collect();
        for (link, key) in self.links.iter().zip(&keys) {
            if mouse_handle(key).lock().is_ok_and(|mouse| mouse.is_hovered()) {
                let styles = self.styles.get_mut(link.range.clone()).into_iter().flatten();
                styles.for_each(|style| style.hovered = true);
            }
        }
        let over = self.links.iter().zip(&keys).map(|(link, key)| (mouse_handle(key), link.to.clone())).collect();
        let pressed: Rc<Cell<Option<Vector2F>>> = Rc::default();
        let used: Rc<Cell<bool>> = Rc::default();
        let pointer: Rc<Cell<Vector2F>> = Rc::new(Cell::new(Vector2F::default()));
        // Whoever set the scope hears when its links are hovered.
        let hover = current_scope().and_then(|scope| scope.hover.clone());
        let mut text = styled_text(self.text, &self.styles, size, weight, color, theme, style);
        for (link, key) in self.links.into_iter().zip(keys) {
            let (open, pressed, used, pointer, hover) = (
                target.open.clone(),
                pressed.clone(),
                used.clone(),
                pointer.clone(),
                hover.clone(),
            );
            let (to, at) = (link.to.clone(), pointer.clone());
            text = text
                .with_hoverable_char_range(
                    link.range.clone(),
                    mouse_handle(&key),
                    Some(Cursor::PointingHand),
                    move |hovered, ctx, _| {
                        ctx.notify();
                        if let Some(hover) = &hover {
                            hover(&to, hovered, at.get(), ctx);
                        }
                    },
                )
                .with_clickable_char_range(link.range, move |keys, ctx, _| {
                    if let (Some(at), false) = (pressed.get(), used.replace(true)) {
                        open(&link.to, at, keys, ctx);
                    }
                });
        }
        LinkedText {
            text,
            pressed,
            used,
            pointer,
            over,
            menu: target.menu,
        }
        .finish()
    }
}

/// A run holding maths: word boxes and formula boxes, so the paragraph still
/// wraps between words around the formulas.
fn draw_math_segments(
    inline: Inline,
    size: f32,
    weight: Weight,
    color: ColorU,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let rtl = markdown_bidi::first_strong_is_rtl(&inline.text);
    let mut pieces: Vec<Piece> = Vec::new();
    let words = |pieces: &mut Vec<Piece>, range: Range<usize>| {
        for (word, breaks) in inline.slice(range).words() {
            // The space is a box of its own: where it goes depends on the line.
            let letters = word.text.trim_end_matches(' ').chars().count();
            let (letters, space) = (
                word.word(0..letters),
                word.word(letters..word.text.chars().count()),
            );
            let reads = markdown_bidi::reads(&letters.text);
            for (part, reads) in [(letters, reads), (space, Reads::Either)] {
                if !part.text.is_empty() {
                    let part = part.draw(size, weight, color, theme, style);
                    pieces.push(Piece::Box(part, reads));
                }
            }
            if breaks {
                pieces.push(Piece::Break);
            }
        }
    };
    let mut cursor = 0usize;
    for span in &inline.maths {
        words(&mut pieces, cursor..span.range.start);
        pieces.push(Piece::Box(
            crate::terminal::render::markdown_math_layout::inline_formula(
                &span.latex,
                style.body_font,
                style.code_font,
                size,
                color,
                span.display,
            ),
            Reads::Either,
        ));
        cursor = span.range.end;
    }
    words(&mut pieces, cursor..inline.text.chars().count());
    FormulaLines::new(pieces, rtl, size * 0.18).finish()
}

/// Kept while a reply is written: what comes after the link doesn't count.
fn hover_key(text: &str, link: &Link) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.chars()
        .take(link.range.end)
        .for_each(|c| c.hash(&mut hasher));
    let words = format!("{:x}", hasher.finish());
    state_key(&format!("link:{words}"), link.range.start, &link.to)
}

// ── What a link does ──────────────────────────────────────────────────────────

type Open = dyn Fn(&str, Vector2F, &ModifiersState, &mut EventContext);
type Menu = dyn Fn(&str, Vector2F, &mut EventContext);

#[derive(Clone)]
struct Target {
    open: Rc<Open>,
    /// What a right click does, when it does anything of its own.
    menu: Option<Rc<Menu>>,
    /// The link whose menu is open.
    selected: Option<String>,
}

thread_local! {
    /// Innermost last: a fold-out draws its own Markdown inside another's.
    static TARGET: RefCell<Vec<Target>> = const { RefCell::new(Vec::new()) };
    static NEW: RefCell<Vec<NewWords>> = const { RefCell::new(Vec::new()) };
}

/// Links are plain words again when dropped.
pub(crate) struct LinksOpen;

impl Drop for LinksOpen {
    fn drop(&mut self) {
        TARGET.with(|held| held.borrow_mut().pop());
    }
}

/// Until the guard goes, links in the words drawn call `open` with what they
/// name, where the press was and the keys held.
#[must_use]
pub(crate) fn links_open(
    selected: Option<String>,
    open: impl Fn(&str, Vector2F, &ModifiersState, &mut EventContext) + 'static,
) -> LinksOpen {
    let target = Target {
        open: Rc::new(open),
        menu: None,
        selected,
    };
    TARGET.with(|held| held.borrow_mut().push(target));
    LinksOpen
}

/// Until the innermost [`links_open`] goes, a right click on a link calls
/// `menu`.
pub(crate) fn links_menu(menu: impl Fn(&str, Vector2F, &mut EventContext) + 'static) {
    TARGET.with(|held| {
        if let Some(target) = held.borrow_mut().last_mut() {
            target.menu = Some(Rc::new(menu));
        }
    });
}

/// Whether links do anything in the render in progress.
pub(crate) fn links_live() -> bool {
    TARGET.with(|held| !held.borrow().is_empty())
}

// ── What the caller knows about the links ─────────────────────────────────────

/// Pull-request tones a link's characters carry. `0` is no tone.
pub const PULL_OPEN: u8 = 1;
pub const PULL_DRAFT: u8 = 2;
pub const PULL_MERGED: u8 = 3;
pub const PULL_CLOSED: u8 = 4;

/// A repository the caller knows, for `#123` shorthands in plain words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRef {
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    /// The address an issue or pull request `number` is named by.
    pub fn issue_url(&self, owner: &str, repo: &str, number: u64) -> String {
        format!("https://{}/{}/{}/issues/{}", self.host, owner, repo, number)
    }
}

/// What the caller has looked up, handed to a render in scope. The renderer
/// never touches the disk or the network: paths are links only when the
/// caller says they are there, and pull-request links carry the tone the
/// caller fetched for their address.
pub struct LinkScopeData {
    /// Paths become links only when they are in `known_files`.
    pub gate_files: bool,
    /// Path forms as written (without any `:line` suffix) that exist.
    pub known_files: Rc<HashSet<String>>,
    /// The project these words are about, for `#123` shorthands.
    pub repo: Option<Rc<RepoRef>>,
    /// Tone by link address, as fetched (`PULL_*`); unknown links have none.
    pub pull_tones: Rc<HashMap<String, u8>>,
    /// Hears when a link is entered or left, with where the pointer is.
    pub hover: Option<Rc<dyn Fn(&str, bool, Vector2F, &mut EventContext)>>,
}

impl Default for LinkScopeData {
    fn default() -> Self {
        LinkScopeData {
            gate_files: false,
            known_files: Rc::new(HashSet::new()),
            repo: None,
            pull_tones: Rc::new(HashMap::new()),
            hover: None,
        }
    }
}

thread_local! {
    static LINK_SCOPE: RefCell<Vec<Rc<LinkScopeData>>> = const { RefCell::new(Vec::new()) };
}

/// The scope a render in progress reads, if the caller set one.
pub(crate) fn current_scope() -> Option<Rc<LinkScopeData>> {
    LINK_SCOPE.with(|held| held.borrow().last().cloned())
}

/// The tone fetched for `to`, if the caller knows one.
pub(crate) fn pull_tone(to: &str) -> u8 {
    let Some(scope) = current_scope() else {
        return 0;
    };
    scope
        .pull_tones
        .get(to)
        .copied()
        .or_else(|| scope.pull_tones.get(to.trim_end_matches('/')).copied())
        .unwrap_or(0)
}

/// Whether a path as written may be a link under the scope in progress:
/// always without one, or when files are not gated.
pub(crate) fn file_allowed(path: &str) -> bool {
    match current_scope() {
        Some(scope) => !scope.gate_files || scope.known_files.contains(path),
        None => true,
    }
}

/// The repository a render in progress may name, if the caller has one.
pub(crate) fn scope_repo() -> Option<Rc<RepoRef>> {
    current_scope().and_then(|scope| scope.repo.clone())
}

/// Links read the scope again when the guard goes.
pub struct LinkScope;

impl Drop for LinkScope {
    fn drop(&mut self) {
        LINK_SCOPE.with(|held| held.borrow_mut().pop());
    }
}

/// Until the guard goes, links drawn read `data` for what exists, what state
/// pull requests are in, and who hears about hovers.
#[must_use]
pub fn link_scope(data: LinkScopeData) -> LinkScope {
    LINK_SCOPE.with(|held| held.borrow_mut().push(Rc::new(data)));
    LinkScope
}

/// A text that notes where the pointer went down before its links are asked.
struct LinkedText {
    text: Text,
    pressed: Rc<Cell<Option<Vector2F>>>,
    /// The press opened a link: it starts no selection.
    used: Rc<Cell<bool>>,
    /// Where the pointer was last seen, for whoever hears about hovers.
    pointer: Rc<Cell<Vector2F>>,
    /// Where each link goes, and whether the pointer is on it.
    over: Vec<(MouseStateHandle, String)>,
    menu: Option<Rc<Menu>>,
}

impl Element for LinkedText {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.text.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.text.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.text.paint(origin, ctx, app);
    }

    fn size(&self) -> Option<Vector2F> {
        self.text.size()
    }

    fn origin(&self) -> Option<Point> {
        self.text.origin()
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        self.text.as_selectable_element()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.used.set(false);
        self.pressed.set(match event.raw_event() {
            Event::LeftMouseDown { position, .. } => Some(*position),
            _ => None,
        });
        if let Event::MouseMoved { position, .. } = event.raw_event() {
            self.pointer.set(*position);
        }
        if let (Event::RightMouseDown { position, .. }, Some(menu)) = (event.raw_event(), &self.menu) {
            let over = self.over.iter().find(|(mouse, _)| mouse.lock().is_ok_and(|mouse| mouse.is_hovered()));
            if let Some((_, to)) = over {
                menu(to, *position, ctx);
                return true;
            }
        }
        let handled = self.text.dispatch_event(event, ctx, app);
        self.used.get() || handled
    }
}

// ── Words fading in ───────────────────────────────────────────────────────────

/// Words of a source text that have just appeared.
struct NewWords {
    /// Where the source is in memory. The parser hands out slices of it, so a
    /// slice's address says which words it holds.
    from: usize,
    len: usize,
    fades: Vec<(Range<usize>, f32)>,
}

/// Everything is drawn in full again when dropped.
pub(crate) struct Fading;

impl Drop for Fading {
    fn drop(&mut self) {
        NEW.with(|held| held.borrow_mut().pop());
    }
}

/// Until the guard goes, words parsed out of `source` are drawn as strongly as
/// `fades` says: byte ranges of it, from 0 (not there yet) to 1. The guard may
/// not outlive `source`.
#[must_use]
pub(crate) fn fading(source: &str, fades: &[(Range<usize>, f32)]) -> Fading {
    let new = NewWords {
        from: source.as_ptr() as usize,
        len: source.len(),
        fades: fades.to_vec(),
    };
    NEW.with(|held| held.borrow_mut().push(new));
    Fading
}

/// How much each character of `words` is held back, 0 for none; `None` when
/// all of it is drawn in full.
pub(crate) fn held_back(words: &str) -> Option<Vec<u8>> {
    NEW.with(|held| {
        let held = held.borrow();
        let new = held.last().filter(|new| !new.fades.is_empty())?;
        let start = (words.as_ptr() as usize).checked_sub(new.from)?;
        let end = start + words.len();
        if end > new.len
            || !new
                .fades
                .iter()
                .any(|(at, _)| at.start < end && at.end > start)
        {
            return None;
        }
        let back = words.char_indices().map(|(at, _)| {
            let opacity = new
                .fades
                .iter()
                .find(|(range, _)| range.contains(&(start + at)))
                .map_or(1.0, |(_, opacity)| opacity.clamp(0.0, 1.0));
            // In a few steps, so words that came together stay one run.
            (((1.0 - opacity) * 32.0).round() * 7.96) as u8
        });
        Some(back.collect())
    })
}

#[cfg(test)]
#[path = "markdown_links_tests.rs"]
mod tests;
