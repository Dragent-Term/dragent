//! A look at an attached or sent file without leaving the chat: code,
//! Markdown, tables, JSON, audio, the pages of a PDF, Word, PowerPoint and
//! Excel files, notebooks and what an archive holds. Pictures have the picture viewer.

mod numbers;
mod office;
mod pdf;
pub mod read;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use warpui::assets::asset_cache::AssetSource;
use warpui::color::ColorU;
use warpui::elements::{
    Align, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, Element, Empty, Expanded, Flex, Hoverable, Image, MainAxisSize,
    ParentElement, ScrollStateHandle, Scrollable, ScrollableElement, ScrollbarWidth, Text,
    UniformList, UniformListState,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::elements::{DispatchEventResult, EventHandler, MouseStateHandle};
use warpui_core::image_cache::CacheOption;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use self::read::{ending, Contents, Entry, Line, Preview};
use super::composer::file_icon;
use super::media::{audio_size_text, ImageSource};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown::render_markdown_agent_document;
use crate::terminal::render::BlockRenderContext;
use crate::theme::{text_size, type_scale, Theme};
use crate::workspace::editor_render::highlighted_source_from_spans;

const WIDEST: f32 = 980.0;
/// The room left around the panel in a small window.
const AROUND: f32 = 32.0;
const CODE: f32 = 12.0;
const NUMBERS: f32 = 48.0;
const SIDE: f32 = 16.0;
const LINE: f32 = 19.0;
const ROW: f32 = 28.0;
/// The narrowest column of a table that still says something.
const NARROWEST: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreviewAct {
    Close,
    /// Open the file itself, where a click on its name would.
    Open,
}

pub type OnPreview = Arc<dyn Fn(PreviewAct) + Send + Sync>;

/// The file being looked at.
pub struct FilePreview {
    pub path: PathBuf,
    /// `None` while it is read.
    shown: Option<Preview>,
    pages: Vec<(AssetSource, (u32, u32))>,
    list: UniformListState,
    list_scroll: ScrollStateHandle,
    scroll: ClippedScrollStateHandle,
    mice: RefCell<HashMap<String, MouseStateHandle>>,
    shimmers:
        RefCell<HashMap<String, warpui_core::elements::shimmering_text::ShimmeringTextStateHandle>>,
    diagrams: RefCell<HashMap<String, crate::terminal::render::DiagramCanvasState>>,
}

/// How wide the panel is in a window `width` wide.
fn panel(width: f32) -> f32 {
    (width - 2.0 * AROUND).clamp(200.0, WIDEST)
}

/// How many characters of code fit on a line of the panel.
pub fn columns(window: f32) -> usize {
    let room = panel(window) - NUMBERS - 2.0 * SIDE;
    // A character of the code font is six tenths as wide as it is high.
    (room / (text_size(CODE) * 0.61)) as usize
}

fn words(content: impl Into<String>, font: FamilyId, size: f32, color: ColorU) -> Text {
    Text::new_inline(content.into(), font, size)
        .with_color(color)
        .with_clip(ClipConfig::ellipsis())
}

fn height(child: Box<dyn Element>, height: f32) -> Box<dyn Element> {
    ConstrainedBox::new(child).with_height(height).finish()
}

fn width(child: Box<dyn Element>, width: f32) -> Box<dyn Element> {
    ConstrainedBox::new(child).with_width(width).finish()
}

impl FilePreview {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            shown: None,
            pages: Vec::new(),
            list: Default::default(),
            list_scroll: Default::default(),
            scroll: Default::default(),
            mice: Default::default(),
            shimmers: Default::default(),
            diagrams: Default::default(),
        }
    }

    pub fn landed(&mut self, preview: Preview) {
        if let Contents::Pages(pages) = &preview.contents {
            let source = |page: &read::Page| ImageSource::Bytes {
                data: page.png.clone(),
                name: None,
            };
            // Naming a picture reads all of it, so once is enough.
            self.pages = pages
                .iter()
                .map(|page| (source(page).asset_source(), page.size))
                .collect();
        }
        self.shown = Some(preview);
    }

    /// Over a window of `window` size. `audio` is the tile that plays the file
    /// when it is one that plays.
    pub fn render(
        &self,
        window: (f32, f32),
        theme: &Theme,
        ui: FamilyId,
        mono: FamilyId,
        audio: Option<Box<dyn Element>>,
        on: &OnPreview,
    ) -> Box<dyn Element> {
        let theme = *theme;
        let wide = panel(window.0);
        let high = (window.1 - 2.0 * AROUND).max(160.0);
        let mut note = self.shown.as_ref().and_then(|shown| shown.note.clone());
        let playing = audio.is_some();
        let body = match (audio, self.shown.as_ref().map(|shown| &shown.contents)) {
            (Some(tile), _) => Container::new(tile).with_uniform_padding(SIDE).finish(),
            (None, None | Some(Contents::Audio)) => {
                let reading = crate::i18n::translate("chat.preview.reading", "Opening the file…");
                let size = type_scale::body();
                Align::new(words(reading, ui, size, theme.sub_text()).finish()).finish()
            }
            (None, Some(Contents::Lines(lines))) => self.lines(lines, &theme, mono),
            (None, Some(Contents::Markdown(text))) => {
                self.markdown(text, wide - 2.0 * 28.0, &theme, ui, mono)
            }
            (None, Some(Contents::Table(rows))) => {
                let (table, hidden) = self.table(rows, wide, &theme, ui);
                if hidden > 0 {
                    note = Some(read::first_part());
                }
                table
            }
            (None, Some(Contents::Archive(entries))) => self.archive(entries, &theme, ui),
            (None, Some(Contents::Pages(_))) => self.pages(wide, &theme),
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.head(&theme, ui, on));
        if playing {
            column = column
                .with_main_axis_size(MainAxisSize::Min)
                .with_child(body);
        } else {
            column = column.with_child(Expanded::new(1.0, body).finish());
        }
        if let Some(note) = note {
            column = column.with_child(
                Container::new(words(note, ui, type_scale::small(), theme.sub_text()).finish())
                    .with_horizontal_padding(SIDE)
                    .with_vertical_padding(8.0)
                    .with_border(Border::top(1.0).with_border_color(theme.outline()))
                    .finish(),
            );
        }
        let card = Container::new(column.finish())
            .with_background_color(theme.pane_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
            .finish();
        let mut card = ConstrainedBox::new(card).with_width(wide);
        card = if playing {
            card.with_max_height(high)
        } else {
            card.with_height(high)
        };
        // Neither a press nor the wheel reaches what is behind.
        let card = EventHandler::new(card.finish())
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();
        let close = on.clone();
        EventHandler::new(
            Container::new(Align::new(card).finish())
                .with_background_color(theme.scrim(160))
                .finish(),
        )
        .on_left_mouse_down(move |_, _, _| {
            close(PreviewAct::Close);
            DispatchEventResult::StopPropagation
        })
        .on_scroll_wheel(|_, _, _, _, _, _| DispatchEventResult::StopPropagation)
        .finish()
    }

    fn button(
        &self,
        key: &str,
        act: PreviewAct,
        on: &OnPreview,
        inside: impl FnOnce(bool) -> Box<dyn Element> + 'static,
    ) -> Box<dyn Element> {
        let mouse = self
            .mice
            .borrow_mut()
            .entry(key.into())
            .or_default()
            .clone();
        let on = on.clone();
        Hoverable::new(mouse, move |state| inside(state.is_hovered()))
            .with_cursor(Cursor::PointingHand)
            .on_click(move |_, _, _| on(act))
            .finish()
    }

    /// Its name and folder, and the ways out.
    fn head(&self, theme: &Theme, ui: FamilyId, on: &OnPreview) -> Box<dyn Element> {
        let theme = *theme;
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        let folder = self.path.parent().map(from_home);
        let names = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(file_icon(&self.path, false, &theme))
            .with_child(
                words(
                    name.to_string_lossy(),
                    ui,
                    type_scale::body(),
                    theme.main_text(),
                )
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish(),
            )
            .with_child(
                Expanded::new(
                    1.0,
                    words(
                        folder.unwrap_or_default(),
                        ui,
                        type_scale::small(),
                        theme.sub_text(),
                    )
                    .finish(),
                )
                .finish(),
            );
        let open = if matches!(ending(&self.path).as_str(), "html" | "htm") {
            crate::i18n::translate("chat.preview.open-page", "Open as a page")
        } else {
            crate::i18n::translate("chat.preview.open", "Open file")
        };
        let open = self.button("open", PreviewAct::Open, on, move |hovered| {
            let ink = if hovered {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            let button = Container::new(words(open, ui, type_scale::small(), ink).finish())
                .with_horizontal_padding(9.0)
                .with_vertical_padding(5.0)
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
            match hovered {
                true => button.with_background_color(theme.surface_2()).finish(),
                false => button.finish(),
            }
        });
        let close = self.button("close", PreviewAct::Close, on, move |hovered| {
            let ink = if hovered {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            Container::new(render_icon(AppIcon::XClose, ink, 14.0))
                .with_uniform_padding(6.0)
                .finish()
        });
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(Expanded::new(1.0, names.finish()).finish())
            .with_child(open)
            .with_child(close);
        Container::new(row.finish())
            .with_padding_left(SIDE)
            .with_padding_right(10.0)
            .with_vertical_padding(8.0)
            .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
            .finish()
    }

    /// Rows of one height, of which only those in sight are drawn.
    fn rows(
        &self,
        count: usize,
        theme: &Theme,
        draw: impl Fn(usize) -> Box<dyn Element> + 'static,
    ) -> Box<dyn Element> {
        let rows = UniformList::new(self.list.clone(), count, move |range, _| {
            range.map(&draw).collect::<Vec<_>>().into_iter()
        });
        Scrollable::vertical(
            self.list_scroll.clone(),
            rows.finish_scrollable(),
            ScrollbarWidth::Auto,
            theme.disabled_text().into(),
            theme.sub_text().into(),
            theme.pane_surface().into(),
        )
        .finish()
    }

    fn scrolled(&self, body: Box<dyn Element>, theme: &Theme) -> Box<dyn Element> {
        ClippedScrollable::vertical(
            self.scroll.clone(),
            body,
            ScrollbarWidth::Auto,
            theme.disabled_text().into(),
            theme.sub_text().into(),
            theme.pane_surface().into(),
        )
        .finish()
    }

    fn lines(&self, lines: &Arc<Vec<Line>>, theme: &Theme, mono: FamilyId) -> Box<dyn Element> {
        let (lines, theme) = (lines.clone(), *theme);
        let count = lines.len();
        let list = self.rows(count, &theme.clone(), move |at| {
            let line = &lines[at];
            let size = text_size(CODE);
            let number = line.number.map(|number| number.to_string());
            let number = words(
                number.unwrap_or_default(),
                mono,
                size,
                theme.disabled_text(),
            );
            let code = highlighted_source_from_spans(
                &line.text,
                &line.spans,
                &theme,
                mono,
                size,
                Weight::Normal,
                false,
            );
            let row = Flex::row()
                .with_child(width(Align::new(number.finish()).top_left().finish(), NUMBERS))
                .with_child(Expanded::new(1.0, code.finish()).finish());
            let row = Container::new(row.finish()).with_horizontal_padding(SIDE);
            height(row.finish(), LINE * text_size(CODE) / CODE)
        });
        Container::new(list).with_vertical_padding(8.0).finish()
    }

    fn markdown(
        &self,
        text: &str,
        room: f32,
        theme: &Theme,
        ui: FamilyId,
        mono: FamilyId,
    ) -> Box<dyn Element> {
        let context = BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.mice,
            shimmer_states: &self.shimmers,
            diagram_states: &self.diagrams,
            content_width_px: room,
            theme: *theme,
            mono,
            dir_sort: Default::default(),
            dir_view: Default::default(),
            feedback_editor: None,
            question_editor: None,
            block_filter_editor: None,
            block_filter_match_index: 0,
            block_divider_enabled: true,
            copied_key: None,
            fixing: None,
        };
        let id = super::view::numeric_id(&self.path.to_string_lossy());
        let body = render_markdown_agent_document(text, id, &context, *theme, ui, mono, true);
        let body = Container::new(body)
            .with_horizontal_padding(28.0)
            .with_vertical_padding(20.0)
            .finish();
        self.scrolled(body, theme)
    }

    /// The table, and how many columns had no room.
    fn table(
        &self,
        rows: &Arc<Vec<Vec<String>>>,
        wide: f32,
        theme: &Theme,
        ui: FamilyId,
    ) -> (Box<dyn Element>, usize) {
        let theme = *theme;
        let Some(head) = rows.first() else {
            return (Empty::new().finish(), 0);
        };
        let (widths, hidden) = column_widths(rows, wide - 2.0 * SIDE);
        let line = {
            let widths = widths.clone();
            move |cells: &[String], first: bool| {
                let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
                for (cell, wide) in cells.iter().zip(&widths) {
                    let ink = theme.main_text();
                    let mut cell = words(cell.clone(), ui, type_scale::small(), ink);
                    if first {
                        cell = cell.with_style(Properties::default().weight(Weight::Semibold));
                    }
                    let cell = Container::new(cell.finish())
                        .with_padding_right(14.0)
                        .finish();
                    row = row.with_child(width(cell, *wide));
                }
                let row = Container::new(row.finish())
                    .with_horizontal_padding(SIDE)
                    .with_border(Border::bottom(1.0).with_border_color(theme.outline()));
                height(
                    match first {
                        true => row.with_background_color(theme.surface_1()).finish(),
                        false => row.finish(),
                    },
                    ROW * text_size(CODE) / CODE,
                )
            }
        };
        let head = line(head, true);
        let all = rows.clone();
        let list = self.rows(rows.len() - 1, &theme, move |at| line(&all[at + 1], false));
        let table = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(head)
            .with_child(Expanded::new(1.0, list).finish());
        (table.finish(), hidden)
    }

    fn archive(&self, entries: &Arc<Vec<Entry>>, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
        let theme = *theme;
        if entries.is_empty() {
            let empty =
                crate::i18n::translate("chat.preview.empty-archive", "This archive is empty.");
            let empty = words(empty, ui, type_scale::body(), theme.sub_text());
            return Align::new(empty.finish()).finish();
        }
        let (count, entries) = (entries.len(), entries.clone());
        let list = self.rows(count, &theme, move |at| {
            let entry = &entries[at];
            let size = type_scale::small();
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(file_icon(Path::new(&entry.name), entry.folder, &theme))
                .with_child(
                    Expanded::new(
                        1.0,
                        words(entry.name.clone(), ui, size, theme.main_text()).finish(),
                    )
                    .finish(),
                );
            if !entry.folder {
                let length = audio_size_text(entry.size);
                row = row.with_child(words(length, ui, size, theme.sub_text()).finish());
            }
            let row = Container::new(row.finish()).with_horizontal_padding(SIDE);
            height(row.finish(), ROW * text_size(CODE) / CODE)
        });
        Container::new(list).with_vertical_padding(8.0).finish()
    }

    fn pages(&self, wide: f32, theme: &Theme) -> Box<dyn Element> {
        let room = wide - 2.0 * 28.0;
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(16.0);
        for (source, size) in &self.pages {
            let high = room * size.1 as f32 / size.0.max(1) as f32;
            let page = Image::new(source.clone(), CacheOption::Original).contain();
            let page = ConstrainedBox::new(page.finish())
                .with_width(room)
                .with_height(high);
            column = column.with_child(
                Container::new(page.finish())
                    .with_background_color(ColorU::white())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .finish(),
            );
        }
        let body = Container::new(column.finish())
            .with_horizontal_padding(27.0)
            .with_vertical_padding(20.0)
            .finish();
        self.scrolled(body, theme)
    }
}

/// "~/project/docs" for a folder of the person's own.
fn from_home(folder: &Path) -> String {
    let home = dirs::home_dir();
    match home
        .as_deref()
        .and_then(|home| folder.strip_prefix(home).ok())
    {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => folder.display().to_string(),
    }
}

/// A width for every column that has room, from what is in it, and how many
/// had none.
fn column_widths(rows: &[Vec<String>], room: f32) -> (Vec<f32>, usize) {
    let count = rows.first().map_or(0, Vec::len);
    let fits = ((room / NARROWEST) as usize).clamp(1, count.max(1));
    let mut widths: Vec<f32> = (0..count.min(fits))
        .map(|column| {
            let longest = rows.iter().take(200).map(|row| row[column].chars().count());
            let longest = longest.max().unwrap_or(0).min(40) as f32;
            (longest * type_scale::small() * 0.6 + 22.0).max(NARROWEST)
        })
        .collect();
    let total: f32 = widths.iter().sum();
    if total > room {
        // The wide ones give way; none gets too narrow to read.
        let spare: f32 = widths.iter().map(|wide| wide - NARROWEST).sum();
        let give = ((total - room) / spare.max(1.0)).min(1.0);
        for wide in &mut widths {
            *wide -= (*wide - NARROWEST) * give;
        }
    }
    (widths, count.saturating_sub(fits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_columns_of_a_table_share_the_room_there_is() {
        let row = |cells: &[&str]| cells.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        let rows = vec![row(&["id", "about"]), row(&["1", &"long ".repeat(40)])];
        let (widths, hidden) = column_widths(&rows, 900.0);
        assert_eq!(hidden, 0);
        assert!(widths[0] < widths[1] && widths.iter().sum::<f32>() <= 900.0);
        let (widths, _) = column_widths(&rows, 200.0);
        assert!(widths.iter().sum::<f32>() <= 201.0, "{widths:?}");
        assert!(widths.iter().all(|wide| *wide >= NARROWEST));

        let many = vec![vec!["word".repeat(9); 20]];
        let (widths, hidden) = column_widths(&many, 640.0);
        assert_eq!((widths.len(), hidden), (10, 10));
    }
}
