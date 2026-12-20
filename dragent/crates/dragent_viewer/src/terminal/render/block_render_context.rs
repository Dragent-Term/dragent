//! Block render context and colored-line rendering (split from
//! `block_output` by pure moves; link detection lives there).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ClippedScrollStateHandle, ConstrainedBox, Container, CrossAxisAlignment,
    Element, Empty, Expanded, Fill, Flex, Hoverable, Image, MainAxisSize, OffsetPositioning,
    ParentAnchor, ParentElement, ParentOffsetBounds, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::platform::Cursor;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::ui_components::tool_tip::Tooltip;
use warpui_core::EventContext;
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::image_cache::CacheOption;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::console::dir_listing::{
    DIR_GRID_ROW_SPACING, DirEntry, DirSort, DirView, EntryKind, dir_grid_column_count,
    entry_click_hint_label, link_click_hint_label, modifier_click_label,
};
use crate::console::escape_parse::ColoredLine;
use crate::terminal::model::block::Block;
use crate::terminal::view::actions::{EntryHint, LinkHint, TerminalAction};
use crate::theme::{TERMINAL_PADDING_LEFT, Theme, mono_font_size};
use super::block_output::URL_REGEX;

const BOOTSTRAP_LINK_BLOCK_ID: usize = usize::MAX;

/// Placeholder editor type for consumers (the wasm web viewer) that don't embed
/// interactive editors inside blocks. The desktop app instantiates the render
/// context with its real `InputEditor` instead. `BlockRenderContext` never calls
/// methods on the editor — it only holds optional references — so any `Entity`
/// works.
pub struct NoEditor;
impl warpui::Entity for NoEditor {
    type Event = ();
}

pub struct BlockRenderContext<'a, E: warpui::Entity = NoEditor> {
    pub entry_hint: Option<&'a EntryHint>,
    pub link_hint: Option<&'a LinkHint>,
    /// The link/path currently under the pointer, persisted on the view (see
    /// `TerminalView::hovered_link` for why this can't live on the paint
    /// element itself). Seeds `BlockListElement`'s hover-underline each
    /// render, the same way `link_hint` seeds its "selected" highlight.
    pub hovered_link: Option<&'a LinkHint>,
    /// `ls` card hover, persisted on the view (see `DirHover`).
    pub dir_hover: crate::terminal::view::actions::DirHover,
    pub mouse_states: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub shimmer_states: &'a RefCell<HashMap<String, ShimmerStateHandle>>,
    pub content_width_px: f32,
    pub theme: Theme,
    pub mono: FamilyId,
    pub dir_sort: DirSort,
    pub dir_view: DirView,
    pub feedback_editor: Option<&'a warpui::ViewHandle<E>>,
    /// Embedded editor for typing a custom answer to an `ask_user` question.
    pub question_editor: Option<&'a warpui::ViewHandle<E>>,
    /// Embedded editor for the active block output filter (when a filter is open).
    pub block_filter_editor: Option<&'a warpui::ViewHandle<E>>,
    /// Current match selection for the active block output filter.
    pub block_filter_match_index: usize,
    /// The copy button currently confirming a copy, by its
    /// `TerminalAction::CopyWithConfirmation` key.
    pub copied_key: Option<&'a str>,
    /// Draw the 1px hairline at each block's bottom edge, inside it.
    pub block_divider_enabled: bool,
    /// Persistent per-Mermaid-diagram canvas state (pan + zoom), keyed by
    /// "diagram:block_id:index" so it survives re-renders.
    pub diagram_states: &'a RefCell<HashMap<String, DiagramCanvasState>>,
}

type MouseStateHandle = warpui_core::elements::MouseStateHandle;
type ShimmerStateHandle = warpui_core::elements::shimmering_text::ShimmeringTextStateHandle;

/// Pan (scroll) + zoom state for one Mermaid diagram canvas. Cheap to clone
/// (both fields are shared handles), so it's vended from the map like the
/// mouse/shimmer state handles.
#[derive(Clone)]
pub struct DiagramCanvasState {
    pub scroll: ClippedScrollStateHandle,
    pub zoom: Rc<Cell<f32>>,
}

impl Default for DiagramCanvasState {
    fn default() -> Self {
        Self {
            scroll: ClippedScrollStateHandle::new(),
            zoom: Rc::new(Cell::new(1.0)),
        }
    }
}

#[derive(Clone, Copy)]
enum ZoomOp {
    In,
    Out,
    Reset,
}

impl<'a, E: warpui::Entity> BlockRenderContext<'a, E> {
    /// Whether the copy button named `key` should show its confirmation.
    pub fn is_copied(&self, key: &str) -> bool {
        self.copied_key == Some(key)
    }

    pub fn mouse_state(&self, key: &str) -> MouseStateHandle {
        let mut map = self.mouse_states.borrow_mut();
        map.entry(key.to_string())
            .or_insert_with(MouseStateHandle::default)
            .clone()
    }

    pub fn shimmer_state(&self, key: &str) -> ShimmerStateHandle {
        let mut map = self.shimmer_states.borrow_mut();
        map.entry(key.to_string())
            .or_insert_with(ShimmerStateHandle::new)
            .clone()
    }

    fn diagram_state(&self, key: &str) -> DiagramCanvasState {
        self.diagram_states
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    /// Render a Mermaid code block as a pan/zoom "diagram canvas": a panel bordered
    /// in the active tab's accent color, with a zoom toolbar, that scrolls the
    /// diagram so large ones can be inspected. Content is shown as-is (no diagram
    /// engine); zoom scales the monospace font size.
    pub fn render_mermaid_canvas(
        &self,
        code: &str,
        block_id: usize,
        idx: usize,
        diagrams_live: bool,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let mono = self.mono;
        let key = format!("diagram:{block_id}:{idx}");
        let state = self.diagram_state(&key);
        let zoom = state.zoom.get().clamp(0.4, 4.0);
        let font_size = (12.5 * zoom).clamp(5.0, 50.0);

        let header_title = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Text::new("diagram".to_string(), mono, crate::theme::type_scale::caption())
                    .with_color(theme.sub_text())
                    .finish(),
            )
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .finish();
        let zoom_controls = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(self.zoom_button("−", &key, ZoomOp::Out))
            .with_child(
                Container::new(
                    Text::new(
                        format!("{}%", (zoom * 100.0).round() as i32),
                        mono,
                        crate::theme::type_scale::tiny(),
                    )
                    .with_color(theme.disabled_text())
                    .finish(),
                )
                .with_padding_left(5.0)
                .with_padding_right(5.0)
                .finish(),
            )
            .with_child(self.zoom_button("+", &key, ZoomOp::In))
            .with_child(self.zoom_button("reset", &key, ZoomOp::Reset))
            .finish();
        let header = Stack::new()
            .with_child(header_title)
            .with_child(Align::new(zoom_controls).finish())
            .finish();

        let header_bar = Container::new(header)
            .with_padding_left(10.0)
            .with_padding_right(8.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .with_background_color(theme.surface_3())
            .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
            .finish();

        // The source view (also used as a fallback). While the message is still
        // streaming the fenced block is incomplete, so we must NOT spawn a render
        // on a partial diagram — show source until the message completes.
        use crate::terminal::render::mermaid_render::{DiagramState, get_or_render};
        let source_view = |c: &str| -> Box<dyn Element> {
            Container::new(
                Text::new(c.to_string(), mono, font_size)
                    .with_color(theme.main_text())
                    .finish(),
            )
            .with_padding_left(12.0)
            .with_padding_right(12.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish()
        };
        let body: Box<dyn Element> = if !diagrams_live {
            source_view(code)
        } else {
            match get_or_render(code) {
                DiagramState::Ready {
                    path,
                    width,
                    height,
                } => {
                    // Fit to the block width, scaled by zoom, aspect preserved. Width
                    // is capped at the available width so the image never overflows
                    // horizontally (which would bleed over the input bar) — no inner
                    // scrollable needed. Height grows naturally; the outer list scrolls.
                    // Diagrams are vector-rendered on demand (CacheOption::Original), so
                    // scaling up costs nothing in quality — always fill at least most of
                    // the available width by default instead of only ever shrinking down
                    // to the diagram's raw SVG viewBox size (which left small diagrams
                    // looking cramped).
                    let avail = if self.content_width_px > 80.0 {
                        self.content_width_px
                    } else {
                        640.0
                    };
                    let min_w = (avail * 0.7).max(360.0);
                    let base_w = width.max(min_w).min(avail);
                    let disp_w = (base_w * zoom).clamp(200.0, avail.max(base_w));
                    let disp_h = (disp_w * (height / width)).clamp(200.0, 8000.0);
                    let path_str = path.to_string_lossy().into_owned();
                    let path_for_render = path_str.clone();
                    let mouse = self.mouse_state(&format!("diagram-open:{key}"));
                    let clickable = Hoverable::new(mouse, move |st| {
                        let img = Image::new(
                            AssetSource::LocalFile {
                                path: path_for_render.clone(),
                            },
                            CacheOption::Original,
                        )
                        .contain()
                        .finish();
                        let sized = ConstrainedBox::new(img)
                            .with_max_width(disp_w)
                            .with_height(disp_h)
                            .finish();
                        let mut c = Container::new(sized);
                        if st.is_hovered() {
                            c = c.with_border(Border::all(1.5).with_border_color(theme.accent));
                        }
                        c.finish()
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |event_ctx, _app, _pos| {
                        event_ctx.dispatch_typed_action(TerminalAction::OpenDiagramViewer {
                            path: path_str.clone(),
                            width,
                            height,
                        });
                    })
                    .finish();
                    Container::new(clickable)
                        .with_padding_left(10.0)
                        .with_padding_right(10.0)
                        .with_padding_top(10.0)
                        .with_padding_bottom(10.0)
                        .finish()
                }
                DiagramState::Pending => Container::new(
                    Text::new(
                        "rendering diagram…".to_string(),
                        mono,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.sub_text())
                    .finish(),
                )
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(16.0)
                .with_padding_bottom(16.0)
                .finish(),
                DiagramState::Failed(msg) => Container::new(
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_child(
                            Text::new(
                                format!("diagram render failed: {msg}"),
                                mono,
                                crate::theme::type_scale::caption(),
                            )
                            .with_color(theme.ansi_red())
                            .finish(),
                        )
                        .with_child(
                            Container::new(Empty::new().finish())
                                .with_margin_bottom(6.0)
                                .finish(),
                        )
                        .with_child(
                            Text::new(code.to_string(), mono, font_size)
                                .with_color(theme.main_text())
                                .finish(),
                        )
                        .finish(),
                )
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .finish(),
            }
        };
        let _ = &state.scroll;

        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Min)
                .with_child(header_bar)
                .with_child(body)
                .finish(),
        )
        .with_background_color(theme.surface_2())
        .with_border(Border::all(1.5).with_border_color(theme.accent))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_margin_top(4.0)
        .with_margin_bottom(4.0)
        .finish()
    }

    fn zoom_button(&self, label: &str, key: &str, op: ZoomOp) -> Box<dyn Element> {
        let theme = self.theme;
        let mono = self.mono;
        let label = label.to_string();
        let mouse = self.mouse_state(&format!("zoom:{key}:{label}"));
        let zoom = self.diagram_state(key).zoom;
        Hoverable::new(mouse, move |st| {
            let hovered = st.is_hovered();
            let color = if hovered {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            let mut c = Container::new(
                Text::new(label.clone(), mono, crate::theme::type_scale::small())
                    .with_color(color)
                    .finish(),
            )
            .with_padding_left(6.0)
            .with_padding_right(6.0)
            .with_padding_top(1.0)
            .with_padding_bottom(1.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)));
            if hovered {
                c = c.with_background_color(theme.fg_overlay_1());
            }
            c.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            let cur = zoom.get();
            let next = match op {
                ZoomOp::In => cur * 1.2,
                ZoomOp::Out => cur / 1.2,
                ZoomOp::Reset => 1.0,
            };
            zoom.set(next.clamp(0.4, 4.0));
            event_ctx.notify();
        })
        .finish()
    }

    fn tooltip_styles(&self) -> UiComponentStyles {
        UiComponentStyles {
            font_family_id: Some(self.mono),
            font_size: Some(crate::theme::type_scale::small()),
            font_color: Some(self.theme.main_text()),
            background: Some(Fill::Solid(self.theme.surface_2())),
            border_color: Some(Fill::Solid(self.theme.outline())),
            border_width: Some(1.0),
            border_radius: Some(CornerRadius::with_all(Radius::Pixels(6.0))),
            padding: Some(Coords {
                top: 5.0,
                bottom: 5.0,
                left: 8.0,
                right: 8.0,
            }),
            ..Default::default()
        }
    }

    fn with_tooltip(&self, child: Box<dyn Element>, hint_label: String) -> Box<dyn Element> {
        let tooltip = Tooltip::new(hint_label, self.tooltip_styles())
            .build()
            .finish();
        Stack::new()
            .with_child(child)
            .with_positioned_overlay_child(
                tooltip,
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, -6.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopMiddle,
                    ChildAnchor::BottomMiddle,
                ),
            )
            .finish()
    }

    fn render_link(&self, block_id: usize, url: String, base_color: ColorU) -> Box<dyn Element> {
        self.render_link_text(block_id, url.clone(), url, base_color)
    }

    /// Like [`Self::render_link`] but shows `display` text while opening
    /// `url` (OSC 8 spans, whose text differs from their URI).
    fn render_link_text(
        &self,
        block_id: usize,
        display: String,
        url: String,
        base_color: ColorU,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let mono = self.mono;
        let mouse_state = self.mouse_state(&format!("url:{block_id}:{url}"));
        let selected = self
            .link_hint
            .is_some_and(|h| h.block_id == block_id && h.url == url);
        let url_open = url.clone();
        let url_select = url.clone();

        let link_el = Hoverable::new(mouse_state, move |state| {
            let hovered = state.is_hovered();
            let color = if hovered || selected {
                theme.link()
            } else {
                base_color
            };
            let mut text = Text::new(display.clone(), mono, mono_font_size()).with_color(color);
            if hovered || selected {
                text = text.with_style(Properties {
                    weight: Weight::Semibold,
                    ..Default::default()
                });
            }
            let mut container = Container::new(text.finish())
                .with_padding_left(1.0)
                .with_padding_right(1.0)
                .with_padding_top(1.0)
                .with_padding_bottom(1.0);
            if selected {
                container = container
                    .with_background_color(theme.link_surface())
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
            } else if hovered {
                container = container
                    .with_background_color(theme.fg_overlay_1())
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
            } else {
                container =
                    container.with_border(Border::bottom(1.0).with_border_color(theme.link()));
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .with_propagate_drag()
        .on_mouse_down_with_modifiers(move |event_ctx: &mut EventContext, _app, pos, mods| {
            if mods.cmd || mods.ctrl {
                event_ctx.dispatch_typed_action(TerminalAction::OpenLink {
                    block_id,
                    url: url_open.clone(),
                });
            } else {
                event_ctx.dispatch_typed_action(TerminalAction::SelectLink {
                    block_id,
                    url: url_select.clone(),
                    occurrence: None,
                    absolute_position: pos,
                });
            }
        })
        .on_click_with_modifiers(move |event_ctx: &mut EventContext, _app, _pos, _mods| {
            event_ctx.dispatch_typed_action(TerminalAction::ClearBlockHints);
        })
        .finish();

        if selected {
            self.with_tooltip(link_el, link_click_hint_label())
        } else {
            link_el
        }
    }

    fn render_dir_grid_cell(&self, block_id: usize, entry: &DirEntry) -> Box<dyn Element> {
        let theme = self.theme;
        let mono = self.mono;
        let is_dir = entry.kind == EntryKind::Directory;
        let dim = entry.name.starts_with('.');
        let name = entry.name.clone();
        let name_click = entry.name.clone();
        let hint_name = entry.name.clone();
        let entry_size = entry.size;
        let entry_modified = entry.modified.clone();
        let mouse_state = self.mouse_state(&format!("entry:{block_id}:{name}"));
        let selected = self
            .entry_hint
            .is_some_and(|h| h.block_id == block_id && h.name == name);

        let base_color = if dim {
            theme.disabled_text()
        } else if is_dir {
            theme.ansi_blue()
        } else {
            theme.main_text()
        };

        let (glyph, glyph_color) = file_glyph(&entry.name, is_dir, &theme);

        let mut meta_row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        let mut has_meta = false;

        if let Some(sz) = entry_size {
            meta_row = meta_row.with_child(
                Text::new(fmt_size(sz), mono, crate::theme::type_scale::tiny())
                    .with_color(theme.disabled_text())
                    .finish(),
            );
            has_meta = true;
        }

        if let Some(ref mdf) = entry_modified {
            if has_meta {
                meta_row = meta_row
                    .with_child(Text::new("  ", mono, crate::theme::type_scale::tiny()).finish());
            }
            meta_row = meta_row.with_child(
                Text::new(mdf.clone(), mono, crate::theme::type_scale::tiny())
                    .with_color(theme.disabled_text())
                    .finish(),
            );
            has_meta = true;
        }

        let name_hoverable = Hoverable::new(mouse_state, move |state| {
            let hovered = state.is_hovered();
            let text_color = if hovered {
                theme.main_text()
            } else {
                base_color
            };

            let name_label = Text::new(
                format!("{}{}", name, if is_dir { "/" } else { "" }),
                mono,
                crate::theme::type_scale::small(),
            )
            .with_color(text_color)
            .with_style(Properties {
                weight: if is_dir {
                    Weight::Semibold
                } else {
                    Weight::Normal
                },
                ..Default::default()
            })
            .finish();

            let glyph_label = Text::new(glyph, mono, crate::theme::type_scale::caption())
                .with_color(glyph_color)
                .finish();

            let first_row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Container::new(glyph_label).with_padding_right(6.0).finish())
                .with_child(name_label)
                .finish();

            let mut container = Container::new(first_row)
                .with_padding_left(6.0)
                .with_padding_right(6.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0);

            if selected {
                container = container
                    .with_background_color(theme.link_surface())
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
            } else if hovered {
                container = container
                    .with_background_color(theme.fg_overlay_1())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
            }

            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .with_propagate_drag()
        .on_mouse_down_with_modifiers(move |event_ctx: &mut EventContext, _app, _pos, mods| {
            let name_val = name_click.clone();
            if mods.cmd || mods.ctrl {
                event_ctx.dispatch_typed_action(TerminalAction::OpenDirEntry {
                    block_id,
                    name: name_val,
                    is_dir,
                });
            } else {
                event_ctx.dispatch_typed_action(TerminalAction::SelectDirEntry {
                    block_id,
                    name: name_val,
                    is_dir,
                });
            }
        })
        .on_click_with_modifiers(move |event_ctx: &mut EventContext, _app, _pos, _mods| {
            event_ctx.dispatch_typed_action(TerminalAction::ClearBlockHints);
        })
        .finish();

        let name_interactive = if selected {
            self.with_tooltip(name_hoverable, entry_click_hint_label(is_dir, &hint_name))
        } else {
            name_hoverable
        };

        let mut cell_col = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(name_interactive);

        if has_meta {
            cell_col = cell_col.with_child(
                Container::new(meta_row.finish())
                    .with_padding_left(16.0)
                    .with_padding_top(2.0)
                    .finish(),
            );
        }

        cell_col.finish()
    }

    fn append_colored_range(
        &self,
        text: &str,
        range: Range<usize>,
        color_ranges: &[(usize, usize, ColorU)],
        fallback: ColorU,
        current: &mut Option<Text>,
        children: &mut Vec<Box<dyn Element>>,
    ) {
        if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
            return;
        }
        let mut covered = false;
        for &(start, end, color) in color_ranges {
            let overlap_start = range.start.max(start);
            let overlap_end = range.end.min(end);
            if overlap_start < overlap_end
                && text.is_char_boundary(overlap_start)
                && text.is_char_boundary(overlap_end)
            {
                covered = true;
                append_text_fragment(
                    current,
                    children,
                    &text[overlap_start..overlap_end],
                    color,
                    self.mono,
                );
            }
        }
        if !covered {
            append_text_fragment(
                current,
                children,
                &text[range.start..range.end],
                fallback,
                self.mono,
            );
        }
        flush_text(current, children);
    }

    pub fn render_colored_line(
        &self,
        line: &ColoredLine,
        block_id: usize,
        horizontal_inset: f32,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let fallback = theme.main_text();

        let mut combined = String::new();
        let mut color_ranges: Vec<(usize, usize, ColorU)> = Vec::new();
        // OSC 8 ranges (byte offsets + URI) claim their text before the
        // regex pass, so a link's own text is never re-detected as a URL.
        let mut osc8_ranges: Vec<(usize, usize, String)> = Vec::new();
        for span in &line.spans {
            if span.text.is_empty() {
                continue;
            }
            let start = combined.len();
            combined.push_str(&span.text);
            color_ranges.push((start, combined.len(), span.color.unwrap_or(fallback)));
            if let Some(link) = &span.hyperlink {
                if !link.uri.is_empty() {
                    osc8_ranges.push((start, combined.len(), link.uri.clone()));
                }
            }
        }

        let mut link_ranges: Vec<(usize, usize, String)> = osc8_ranges.clone();
        for mat in URL_REGEX.find_iter(&combined) {
            let (start, end) = (mat.start(), mat.end());
            if osc8_ranges
                .iter()
                .any(|&(s, e, _)| start < e && s < end)
            {
                continue;
            }
            link_ranges.push((
                start,
                end,
                sanitize_terminal_url(&combined[start..end]),
            ));
        }
        link_ranges.sort_by_key(|&(s, _, _)| s);

        let mut children: Vec<Box<dyn Element>> = Vec::new();
        let mut current_text: Option<Text> = None;
        let mut last_idx = 0usize;

        for (start, end, url) in link_ranges {
            if start > last_idx {
                self.append_colored_range(
                    &combined,
                    last_idx..start,
                    &color_ranges,
                    fallback,
                    &mut current_text,
                    &mut children,
                );
            }
            flush_text(&mut current_text, &mut children);
            let link_color = color_at_byte_offset(&color_ranges, start, fallback);
            children.push(self.render_link_text(
                block_id,
                combined[start..end].to_string(),
                url,
                link_color,
            ));
            last_idx = end;
        }

        if last_idx < combined.len() {
            self.append_colored_range(
                &combined,
                last_idx..combined.len(),
                &color_ranges,
                fallback,
                &mut current_text,
                &mut children,
            );
        }
        flush_text(&mut current_text, &mut children);

        let line_bottom_pad = if horizontal_inset == 0.0 { 3.0 } else { 2.0 };
        if children.is_empty() {
            return Container::new(Empty::new().finish())
                .with_padding_left(horizontal_inset)
                .with_padding_bottom(line_bottom_pad)
                .finish();
        }
        let inner = if children.len() == 1 {
            children.remove(0)
        } else {
            let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
            for child in children {
                row = row.with_child(child);
            }
            row.finish()
        };
        Container::new(inner)
            .with_padding_left(horizontal_inset)
            .with_padding_bottom(line_bottom_pad)
            .finish()
    }

    fn sort_dir_entries(&self, entries: &mut [DirEntry]) {
        entries.sort_by(|a, b| {
            let a_dir = a.kind == EntryKind::Directory;
            let b_dir = b.kind == EntryKind::Directory;
            if a_dir != b_dir {
                return if a_dir {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                };
            }
            match self.dir_sort {
                DirSort::Size => b.size.unwrap_or(0).cmp(&a.size.unwrap_or(0)),
                DirSort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            }
        });
    }

    pub fn render_dir_listing_grid(&self, block: &Block) -> Option<Box<dyn Element>> {
        // A failed command's output is error text, not a directory listing.
        if block.status.exit_code().unwrap_or(0) != 0 {
            return None;
        }
        let mut entries = block.listing(&self.theme)?.entries;
        if entries.is_empty() {
            return None;
        }
        self.sort_dir_entries(&mut entries);

        let theme = self.theme;
        let mono = self.mono;
        let block_id = block.id;

        let main_content: Box<dyn Element> = match self.dir_view {
            DirView::Grid => self.render_dir_grid_body(block_id, &entries),
            DirView::List => self.render_dir_list_body(block_id, &entries),
        };

        let entry_count = entries.len();
        let footer = Container::new(Box::new(
            Text::new(
                format!(
                    "{entry_count} items — click a name, {} to open",
                    modifier_click_label()
                ),
                mono,
                crate::theme::type_scale::small(),
            )
            .with_color(theme.sub_text()),
        ))
        .with_padding_top(10.0)
        .finish();

        Some(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(main_content)
                .with_child(footer)
                .finish(),
        )
    }

    fn render_dir_grid_body(&self, block_id: usize, entries: &[DirEntry]) -> Box<dyn Element> {
        let column_count = dir_grid_column_count(self.content_width_px);

        let mut grid = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch);

        for (row_idx, chunk) in entries.chunks(column_count).enumerate() {
            if row_idx > 0 {
                grid = grid.with_child(
                    Container::new(Empty::new().finish())
                        .with_padding_top(DIR_GRID_ROW_SPACING)
                        .finish(),
                );
            }

            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Start);

            for col in 0..column_count {
                let slot = if let Some(entry) = chunk.get(col) {
                    Align::new(self.render_dir_grid_cell(block_id, entry))
                        .top_left()
                        .finish()
                } else {
                    Empty::new().finish()
                };
                row = row.with_child(Expanded::new(1.0, slot).finish());
            }

            grid = grid.with_child(row.finish());
        }

        Container::new(grid.finish())
            .with_padding_top(4.0)
            .with_padding_bottom(2.0)
            .finish()
    }

    fn render_dir_list_body(&self, block_id: usize, entries: &[DirEntry]) -> Box<dyn Element> {
        let theme = self.theme;
        let mono = self.mono;
        let mut col = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_main_axis_size(MainAxisSize::Min);

        for entry in entries {
            let is_dir = entry.kind == EntryKind::Directory;
            let dim = entry.name.starts_with('.');
            let mouse_state = self.mouse_state(&format!("list:{}:{block_id}", entry.name));
            let name = entry.name.clone();
            let name_click = entry.name.clone();
            let hint_name = entry.name.clone();
            let entry_size = entry.size;
            let entry_modified = entry.modified.clone();
            let (glyph, glyph_color) = file_glyph(&entry.name, is_dir, &theme);
            let selected = self
                .entry_hint
                .is_some_and(|h| h.block_id == block_id && h.name == name);

            let base_color = if dim {
                theme.disabled_text()
            } else if is_dir {
                theme.ansi_blue()
            } else {
                theme.main_text()
            };

            let size_label = Text::new(
                entry_size.map(fmt_size).unwrap_or_default(),
                mono,
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.disabled_text())
            .finish();

            let modified_label = Text::new(
                entry_modified.clone().unwrap_or_default(),
                mono,
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.disabled_text())
            .finish();

            let name_hoverable = Hoverable::new(mouse_state, move |state| {
                let hovered = state.is_hovered();
                let text_color = if hovered {
                    theme.main_text()
                } else {
                    base_color
                };

                let name_label = Text::new(
                    format!("{}{}", name, if is_dir { "/" } else { "" }),
                    mono,
                    crate::theme::type_scale::small(),
                )
                .with_color(text_color)
                .with_style(Properties {
                    weight: if is_dir {
                        Weight::Semibold
                    } else {
                        Weight::Normal
                    },
                    ..Default::default()
                })
                .finish();

                let glyph_label = Text::new(glyph, mono, crate::theme::type_scale::caption())
                    .with_color(glyph_color)
                    .finish();

                let name_side = Flex::row()
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(Container::new(glyph_label).with_padding_right(8.0).finish())
                    .with_child(name_label)
                    .finish();

                let mut container = Container::new(name_side)
                    .with_padding_left(8.0)
                    .with_padding_right(8.0)
                    .with_padding_top(4.0)
                    .with_padding_bottom(4.0);

                if selected {
                    container = container
                        .with_background_color(theme.link_surface())
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
                } else if hovered {
                    container = container
                        .with_background_color(theme.fg_overlay_1())
                        .with_border(Border::all(1.0).with_border_color(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
                }

                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .with_propagate_drag()
            .on_mouse_down_with_modifiers(move |event_ctx: &mut EventContext, _app, _pos, mods| {
                let name_val = name_click.clone();
                if mods.cmd || mods.ctrl {
                    event_ctx.dispatch_typed_action(TerminalAction::OpenDirEntry {
                        block_id,
                        name: name_val,
                        is_dir,
                    });
                } else {
                    event_ctx.dispatch_typed_action(TerminalAction::SelectDirEntry {
                        block_id,
                        name: name_val,
                        is_dir,
                    });
                }
            })
            .on_click_with_modifiers(move |event_ctx: &mut EventContext, _app, _pos, _mods| {
                event_ctx.dispatch_typed_action(TerminalAction::ClearBlockHints);
            })
            .finish();

            let name_interactive = if selected {
                self.with_tooltip(name_hoverable, entry_click_hint_label(is_dir, &hint_name))
            } else {
                name_hoverable
            };

            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Expanded::new(1.0, name_interactive).finish())
                .with_child(Container::new(size_label).with_padding_right(12.0).finish())
                .with_child(modified_label)
                .finish();

            col = col.with_child(row);
        }

        Container::new(col.finish())
            .with_padding_top(4.0)
            .with_padding_bottom(2.0)
            .finish()
    }

    pub fn render_block_body(&self, block: &Block) -> Box<dyn Element> {
        if let Some(grid) = self.render_dir_listing_grid(block) {
            return grid;
        }
        let mut col = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min);

        for line in block.finished.all_colored(&self.theme) {
            col = col.with_child(self.render_colored_line(&line, block.id, 0.0));
        }
        col.finish()
    }

    pub fn render_bootstrap_lines(&self, lines: &[ColoredLine]) -> Box<dyn Element> {
        let mut col = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min);
        for line in lines {
            col = col.with_child(self.render_colored_line(
                line,
                BOOTSTRAP_LINK_BLOCK_ID,
                TERMINAL_PADDING_LEFT,
            ));
        }
        Container::new(col.finish())
            .with_padding_left(0.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish()
    }
}

fn append_text_fragment(
    current: &mut Option<Text>,
    _children: &mut Vec<Box<dyn Element>>,
    text: &str,
    color: ColorU,
    mono: FamilyId,
) {
    if text.is_empty() {
        return;
    }
    if current.is_none() {
        *current = Some(Text::new(String::new(), mono, mono_font_size()));
    }
    if let Some(t) = current.as_mut() {
        t.add_text_with_highlights(text, color, Properties::default());
    }
}

fn flush_text(current: &mut Option<Text>, children: &mut Vec<Box<dyn Element>>) {
    if let Some(t) = current.take() {
        children.push(Box::new(t));
    }
}

fn color_at_byte_offset(
    ranges: &[(usize, usize, ColorU)],
    offset: usize,
    fallback: ColorU,
) -> ColorU {
    for &(start, end, color) in ranges {
        if offset >= start && offset < end {
            return color;
        }
    }
    fallback
}

pub fn sanitize_terminal_url(url: &str) -> String {
    url.trim_end_matches(|c: char| {
        matches!(c, ')' | ']' | '}' | '>' | '"' | '\'' | ',' | ';' | '.')
    })
    .to_string()
}

fn file_glyph(name: &str, is_dir: bool, theme: &Theme) -> (&'static str, ColorU) {
    if is_dir {
        ("▸", theme.ansi_blue())
    } else {
        let name_lower = name.to_lowercase();
        if name_lower.ends_with(".rs") {
            ("⬡", ColorU::new(239, 107, 48, 255))
        } else if name_lower.ends_with(".toml")
            || name_lower.ends_with(".json")
            || name_lower.ends_with(".yaml")
            || name_lower.ends_with(".yml")
            || name_lower.ends_with(".lock")
        {
            ("⚙", theme.sub_text())
        } else if name_lower.ends_with(".md") {
            ("✎", ColorU::new(178, 102, 255, 255))
        } else if name_lower.ends_with(".png")
            || name_lower.ends_with(".jpg")
            || name_lower.ends_with(".jpeg")
            || name_lower.ends_with(".gif")
            || name_lower.ends_with(".webp")
        {
            ("⌼", ColorU::new(0, 204, 204, 255))
        } else {
            ("·", theme.disabled_text())
        }
    }
}

fn fmt_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}
