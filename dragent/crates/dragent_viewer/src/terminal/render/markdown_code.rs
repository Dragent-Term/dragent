//! Code blocks with their header: language or file name, a Copy button
//! that confirms with a tick, and a per-block wrap toggle. Unwrapped code
//! scrolls sideways inside the block; the page itself never moves.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use dragent_editor::{FileKind, Language};
use web_time::Instant;

use pulldown_cmark::CodeBlockKind;
use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, Hoverable, Image, MainAxisSize, ParentElement, ScrollbarWidth, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::image_cache::CacheOption;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::EventContext;

use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_run::runnable;
use crate::terminal::render::markdown_state::{
    copied_cell, mouse_handle, scroll_handle, toggle_cell,
};
use crate::terminal::render::markdown_tables::{
    code_block_body, markdown_code_language, markdown_code_tag,
};
use crate::terminal::view::actions::TerminalAction;
use crate::theme::Theme;

/// The exact text a Copy button puts on the clipboard: the code between
/// the fences, line endings as written, without the closing newline.
pub(crate) fn code_copy_text(code: &str) -> String {
    code.trim_end_matches(|c| c == '\n' || c == '\r')
        .to_string()
}

/// The header label from a fence info string: its `title=` when given,
/// else its first word (the language or a file name), else "code".
pub(crate) fn fence_label(info: &str) -> String {
    if let Some(at) = info.find("title=") {
        let rest = &info[at + "title=".len()..];
        let title = if let Some(quoted) = rest.strip_prefix('"').or_else(|| rest.strip_prefix('\''))
        {
            let quote = rest.chars().next().unwrap_or('"');
            quoted.split(quote).next().unwrap_or_default()
        } else {
            rest.split_whitespace().next().unwrap_or_default()
        };
        if !title.is_empty() {
            return title.to_string();
        }
    }
    info.split_whitespace()
        .next()
        .filter(|word| !word.is_empty())
        .unwrap_or("code")
        .to_string()
}

/// The icon for a fence: its file's when it names one, else its language's.
fn fence_icon(label: &str, language: Language) -> &'static str {
    if label.contains('.') {
        return FileKind::from_path(Path::new(label)).icon_asset();
    }
    match language {
        Language::PlainText => FileKind::from_path(Path::new(&format!("a.{label}"))).icon_asset(),
        known => known.icon_asset(),
    }
}

/// How long a button without a host says it copied.
use crate::terminal::render::drawn_with::COPIED_FOR;

/// The app-wide action that puts its text on the clipboard, for pages that
/// have no copy confirmation of their own.
pub const COPY_ACTION: &str = "markdown:copy";

/// Where the "copied" tick comes from: the host view's confirmation (agent
/// replies) or the button's own clock (plain documents).
#[derive(Clone)]
pub(crate) enum CopiedSource {
    Host(bool),
    Local(Rc<Cell<Option<Instant>>>),
}

impl CopiedSource {
    pub(crate) fn local(key: &str) -> Self {
        Self::Local(copied_cell(key))
    }

    pub(crate) fn is_copied(&self) -> bool {
        match self {
            Self::Host(copied) => *copied,
            Self::Local(at) => at.get().is_some_and(|at| at.elapsed() < COPIED_FOR),
        }
    }

    pub(crate) fn copy(&self, key: &str, text: &str, event: &mut EventContext) {
        if text.is_empty() {
            return;
        }
        match self {
            Self::Host(_) => event.dispatch_typed_action(TerminalAction::CopyWithConfirmation {
                key: key.to_string(),
                text: text.to_string(),
            }),
            Self::Local(at) => {
                at.set(Some(Instant::now()));
                event.dispatch_action(COPY_ACTION, text.to_string());
                event.notify_after(COPIED_FOR + Duration::from_millis(20));
            }
        }
        event.notify();
    }
}

/// One header button: small text, quiet until hovered.
pub(crate) fn header_button(
    key: &str,
    label: String,
    active: bool,
    theme: Theme,
    font: FamilyId,
    mut on_click: impl FnMut(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let label_color = if active {
        theme.accent
    } else {
        theme.sub_text()
    };
    let button = Hoverable::new(mouse_handle(key), move |state| {
        let mut container = Container::new(
            Text::new(label.clone(), font, crate::theme::type_scale::caption())
                // A button's name is not part of the text around it.
                .with_selectable(false)
                .with_color(if state.is_hovered() || active {
                    theme.main_text()
                } else {
                    label_color
                })
                .with_style(Properties {
                    weight: if active {
                        Weight::Semibold
                    } else {
                        Weight::Normal
                    },
                    ..Default::default()
                })
                .finish(),
        )
        .with_padding_left(7.0)
        .with_padding_right(7.0)
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
        if state.is_hovered() || active {
            container = container.with_background_color(theme.fg_overlay_1());
        }
        container.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| on_click(event_ctx))
    .finish();
    button
}

/// A code block with its header. `key` must be stable for this block across
/// redraws (callers use block id + event index, or a content hash).
pub(crate) fn render_code_block_chrome(
    code: &str,
    kind: &CodeBlockKind<'_>,
    theme: Theme,
    style: MarkdownStyle,
    key: &str,
    copied: CopiedSource,
) -> Box<dyn Element> {
    let display_code = code_copy_text(code);
    let tag = markdown_code_tag(kind);
    let label = match kind {
        CodeBlockKind::Fenced(info) => fence_label(info),
        CodeBlockKind::Indented => "code".to_string(),
    };
    // Maths and Markdown fences are drawn, not listed as code.
    if tag.is_some_and(|tag| {
        tag.eq_ignore_ascii_case("math")
            || tag.eq_ignore_ascii_case("tex")
            || tag.eq_ignore_ascii_case("latex")
    }) {
        return crate::terminal::render::markdown_math_layout::render_math_block(
            &display_code, theme, style, key,
        );
    }
    if crate::terminal::render::markdown_source::is_markdown_fence(tag) {
        return crate::terminal::render::markdown_source::render_markdown_block(
            code, &label, theme, style, key, copied,
        );
    }
    let wrap_cell = toggle_cell(&format!("{key}:wrap"), true);
    let wrap = wrap_cell.get();
    let is_copied = copied.is_copied();

    let icon = ConstrainedBox::new(
        Image::new(
            AssetSource::Bundled {
                path: fence_icon(&label, markdown_code_language(kind)),
            },
            CacheOption::BySize,
        )
        .contain()
        .finish(),
    )
    .with_width(14.0)
    .with_height(14.0)
    .finish();

    let copy_key = format!("{key}:copy");
    let name = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(icon)
        .with_child(
            Text::new(label, style.code_font, crate::theme::type_scale::caption())
                .with_selectable(false)
                .with_color(theme.sub_text())
                .with_style(Properties {
                    weight: Weight::Semibold,
                    ..Default::default()
                })
                .finish(),
        )
        .finish();

    let wrap_click_cell = wrap_cell.clone();
    let wrap_button = header_button(
        &format!("{key}:wrap-btn"),
        dragent_i18n::translate("viewer.markdown.wrap", "Wrap"),
        wrap,
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            wrap_click_cell.set(!wrap_click_cell.get());
            event_ctx.notify();
        },
    );

    let copy_text = display_code.clone();
    let copy_button = header_button(
        &format!("{key}:copy-btn"),
        if is_copied {
            format!("✓ {}", dragent_i18n::translate("viewer.markdown.copied", "Copied"))
        } else {
            dragent_i18n::translate("viewer.markdown.copy", "Copy")
        },
        is_copied,
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            copied.copy(&copy_key, &copy_text, event_ctx);
        },
    );

    let run_button = runnable(&display_code, tag).map(|(command, run)| {
        header_button(
            &format!("{key}:run-btn"),
            dragent_i18n::translate("viewer.markdown.run", "Run"),
            false,
            theme,
            style.code_font,
            move |event_ctx: &mut EventContext| run(&command, event_ctx),
        )
    });

    let mut header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(6.0)
        .with_child(name)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish());
    if let Some(run_button) = run_button {
        header = header.with_child(run_button);
    }
    let header = header.with_child(wrap_button).with_child(copy_button).finish();
    let header = Container::new(header)
        .with_padding_left(if style.document { 12.0 } else { 10.0 })
        .with_padding_right(8.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .finish();

    let body = code_block_body(
        &display_code,
        tag,
        markdown_code_language(kind),
        theme,
        style,
        wrap,
    );
    let body: Box<dyn Element> = if wrap {
        body
    } else {
        // Sideways inside the block only: the reply column keeps its width.
        let transparent = ColorU::new(0, 0, 0, 0);
        ClippedScrollable::horizontal(
            scroll_handle(&format!("{key}:scroll")),
            body,
            ScrollbarWidth::Auto,
            transparent.into(),
            transparent.into(),
            transparent.into(),
        )
        .finish()
    };

    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_child(header)
            .with_child(body)
            .finish(),
    )
    .with_background_color(theme.surface_2())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(if style.document {
        8.0
    } else {
        4.0
    })))
    .finish()
}

/// One coloured run inside a code line.
#[derive(Clone, Copy)]
pub(crate) struct CodeSpan {
    pub start: usize,
    pub end: usize,
    pub kind: dragent_editor::TokenKind,
}

type HighlightKey = (u64, usize, String, &'static str);
type HighlightCache =
    std::sync::Mutex<std::collections::HashMap<HighlightKey, std::sync::Arc<Vec<Vec<CodeSpan>>>>>;

/// Most finished blocks whose colouring we keep; cleared wholesale past
/// this, like the editor's own highlight cache.
const MAX_CACHED_BLOCKS: usize = 128;
/// Blocks larger than this are coloured fresh (streaming mega-blocks).
const MAX_CACHED_BYTES: usize = 65_536;

fn highlight_cache() -> &'static HighlightCache {
    static CACHE: std::sync::OnceLock<HighlightCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn compute_code_lines(
    code: &str,
    fence_tag: Option<&str>,
    language: dragent_editor::Language,
) -> Vec<Vec<CodeSpan>> {
    // The fence's grammar colors the block when it is compiled in; the
    // lexical scanner is only the fallback for unknown fences.
    let syntax = fence_tag
        .and_then(dragent_editor::grammar_for_fence)
        .and_then(|grammar| dragent_editor::highlight_document_cached(grammar, code));
    let mut comment_state = dragent_editor::HighlightState::default();
    let mut lines: Vec<Vec<CodeSpan>> = Vec::new();
    for (line_index, line) in code.split('\n').enumerate() {
        let raw = match syntax.as_ref().and_then(|doc| doc.lines.get(line_index)) {
            Some(spans) => spans.clone(),
            None => dragent_editor::LexicalHighlighter::highlight_line_with_state(
                language,
                line,
                &mut comment_state,
            ),
        };
        let mut spans: Vec<CodeSpan> = Vec::new();
        let mut cursor = 0usize;
        for span in raw {
            if span.range.start < cursor || span.range.end > line.len() {
                continue;
            }
            if span.range.end > span.range.start {
                spans.push(CodeSpan {
                    start: span.range.start,
                    end: span.range.end,
                    kind: span.kind,
                });
            }
            cursor = span.range.end;
        }
        lines.push(spans);
    }
    lines
}

/// Highlighted spans for a code block, cached by content, language and
/// theme so finished blocks are not recoloured on every redraw.
pub(crate) fn highlighted_code_lines(
    code: &str,
    fence_tag: Option<&str>,
    language: dragent_editor::Language,
    theme: &Theme,
) -> std::sync::Arc<Vec<Vec<CodeSpan>>> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    code.hash(&mut hasher);
    let language_key = fence_tag
        .map(|tag| tag.to_ascii_lowercase())
        .unwrap_or_else(|| format!("{language:?}"));
    let key: HighlightKey = (hasher.finish(), code.len(), language_key, theme.id);
    let cache = highlight_cache();
    if code.len() <= MAX_CACHED_BYTES {
        if let Some(hit) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return hit;
        }
    }
    let computed = std::sync::Arc::new(compute_code_lines(code, fence_tag, language));
    if code.len() <= MAX_CACHED_BYTES {
        if let Ok(mut c) = cache.lock() {
            if c.len() >= MAX_CACHED_BLOCKS {
                c.clear();
            }
            c.insert(key, computed.clone());
        }
    }
    computed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fence_gets_the_icon_of_its_file_or_language() {
        assert_eq!(fence_icon("rust", Language::Rust), "icons/rust.svg");
        assert_eq!(
            fence_icon("app.tsx", Language::TypeScript),
            "icons/react_ts.svg"
        );
        assert_eq!(fence_icon("sql", Language::PlainText), "icons/database.svg");
    }

    #[test]
    fn copy_gives_exactly_the_code() {
        assert_eq!(code_copy_text("fn main() {}\n"), "fn main() {}");
        assert_eq!(code_copy_text("a  \n\nb\t\n"), "a  \n\nb\t");
        assert_eq!(code_copy_text("no newline"), "no newline");
        assert_eq!(code_copy_text(""), "");
        assert_eq!(code_copy_text("line\r\n"), "line");
    }

    #[test]
    fn highlight_cache_reuses_finished_blocks() {
        let theme = Theme::dark();
        let code = "fn main() { let x = 1; }\n";
        let first =
            highlighted_code_lines(code, Some("rust"), dragent_editor::Language::Rust, &theme);
        let second =
            highlighted_code_lines(code, Some("rust"), dragent_editor::Language::Rust, &theme);
        assert!(
            std::sync::Arc::ptr_eq(&first, &second),
            "same content, language and theme hits the cache"
        );
        let other_theme = highlighted_code_lines(
            code,
            Some("rust"),
            dragent_editor::Language::Rust,
            &Theme::light(),
        );
        assert!(
            !std::sync::Arc::ptr_eq(&first, &other_theme),
            "a theme change recolors"
        );
        let other_code = highlighted_code_lines(
            "let y = 2;\n",
            Some("rust"),
            dragent_editor::Language::Rust,
            &theme,
        );
        assert!(!std::sync::Arc::ptr_eq(&first, &other_code));
    }

    #[test]
    fn header_label_uses_title_then_language() {
        assert_eq!(fence_label("rust"), "rust");
        assert_eq!(fence_label("tsx title=app.tsx"), "app.tsx");
        assert_eq!(fence_label("python title=\"my script.py\""), "my script.py");
        assert_eq!(fence_label(""), "code");
        assert_eq!(fence_label("src/main.rs"), "src/main.rs");
    }
}
