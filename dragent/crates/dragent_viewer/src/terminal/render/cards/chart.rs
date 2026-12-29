//! Bar and line charts drawn by one small painting element: gridlines at
//! round ticks, grouped bars or stepped lines, and the values under the
//! pointer. The panel around it (title, legend, tick and category labels)
//! is ordinary layout, so the plot itself only has to paint rectangles.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize,
    ParentElement, Text,
};
use warpui::fonts::{FamilyId, Weight};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::elements::Point;
use warpui_core::event::{DispatchedEvent, Event};
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::TextAlignment;

use super::spec::{display_number, ChartKind, Series};
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::theme::Theme;

const PLOT_HEIGHT: f32 = 168.0;
const TICK_WIDTH: f32 = 52.0;

thread_local! {
    static HOVERS: RefCell<HashMap<String, Rc<Cell<Option<usize>>>>> =
        RefCell::new(HashMap::new());
}

fn hover_cell(key: &str) -> Rc<Cell<Option<usize>>> {
    HOVERS.with(|held| {
        let mut held = held.borrow_mut();
        if let Some(cell) = held.get(key) {
            return cell.clone();
        }
        if held.len() >= 2048 {
            held.clear();
        }
        let cell = Rc::new(Cell::new(None));
        held.insert(key.to_string(), cell.clone());
        cell
    })
}

/// Round axis bounds holding `min`..`max`: a step of the form 1, 2, 2.5 or
/// 5 times a power of ten, at most six intervals. With `force_zero` the
/// axis includes zero, as bars need.
pub(crate) fn nice_ticks(min: f64, max: f64, force_zero: bool) -> (f64, f64, f64) {
    let (mut min, mut max) = (min, max);
    if !min.is_finite() || !max.is_finite() {
        return (0.0, 1.0, 0.25);
    }
    if (max - min).abs() < f64::EPSILON {
        min -= 1.0;
        max += 1.0;
    }
    if force_zero {
        if min > 0.0 {
            min = 0.0;
        }
        if max < 0.0 {
            max = 0.0;
        }
    }
    let raw_step = (max - min) / 4.0;
    let magnitude = 10f64.powf(raw_step.log10().floor());
    let mut step = magnitude;
    for factor in [1.0, 2.0, 2.5, 5.0, 10.0] {
        if magnitude * factor >= raw_step * (1.0 - 1e-9) {
            step = magnitude * factor;
            break;
        }
    }
    let bounds = |step: f64| {
        let lo = (min / step).floor() * step;
        let hi = (max / step).ceil() * step;
        (clean(lo), clean(hi))
    };
    let (mut lo, mut hi) = bounds(step);
    // Six intervals at most, so labels stay readable in a narrow reply.
    for _ in 0..10 {
        if ((hi - lo) / step).round() <= 5.0 {
            break;
        }
        step *= 2.0;
        (lo, hi) = bounds(step);
    }
    (lo, hi, clean(step))
}

fn clean(value: f64) -> f64 {
    (value * 1e10).round() / 1e10
}

fn tick_text(value: f64, step: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if step >= 1.0 {
        return grouped_fixed(value.round(), 0);
    }
    let mut places = 0;
    let mut scaled = step;
    while places < 6 && (scaled - scaled.round()).abs() > 1e-9 {
        places += 1;
        scaled *= 10.0;
    }
    let mut text = grouped_fixed(value, places);
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        text = "0".to_string();
    }
    text
}

fn grouped_fixed(value: f64, places: usize) -> String {
    let raw = format!("{:.*}", places, value);
    let (sign, rest) = match raw.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", raw.as_str()),
    };
    let (whole, fraction) = match rest.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (rest, None),
    };
    let mut out = String::new();
    for (index, ch) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    match fraction {
        Some(fraction) => format!("{sign}{out}.{fraction}"),
        None => format!("{sign}{out}"),
    }
}

fn series_colors(theme: &Theme, count: usize) -> Vec<ColorU> {
    let palette = [
        theme.accent,
        theme.ui_green(),
        theme.ansi_normal[5],
        theme.ui_yellow(),
        theme.ansi_normal[6],
        theme.ui_red(),
    ];
    (0..count)
        .map(|index| palette[index % palette.len()])
        .collect()
}

// ── The painting element ──────────────────────────────────────────────────────

struct ChartCanvas {
    bar: bool,
    lo: f64,
    hi: f64,
    ticks: Vec<f64>,
    values: Vec<Vec<Option<f64>>>,
    colors: Vec<ColorU>,
    hover: Rc<Cell<Option<usize>>>,
    grid: ColorU,
    axis: ColorU,
    ring: ColorU,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl ChartCanvas {
    fn plot(&self, origin: Vector2F, size: Vector2F) -> (f32, f32, f32, f32) {
        (
            origin.x(),
            origin.x() + size.x(),
            origin.y() + 4.0,
            origin.y() + size.y() - 4.0,
        )
    }

    fn y_at(&self, top: f32, bottom: f32, value: f64) -> f32 {
        let fraction = ((value - self.lo) / (self.hi - self.lo)).clamp(0.0, 1.0) as f32;
        bottom - fraction * (bottom - top)
    }

    fn group_width(&self, size: Vector2F) -> f32 {
        let count = self.values.first().map_or(1, Vec::len).max(1) as f32;
        (size.x() / count).max(1.0)
    }

    fn set_hover(&self, at: Option<usize>, ctx: &mut EventContext) -> bool {
        if self.hover.get() == at {
            return false;
        }
        self.hover.set(at);
        ctx.notify();
        true
    }
}

impl Element for ChartCanvas {
    fn layout(
        &mut self,
        constraint: warpui::elements::SizeConstraint,
        _ctx: &mut LayoutContext,
        _app: &AppContext,
    ) -> Vector2F {
        let width = if constraint.max.x().is_finite() && constraint.max.x() > 0.0 {
            constraint.max.x()
        } else {
            600.0
        };
        let size = vec2f(width, PLOT_HEIGHT);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, _ctx: &mut AfterLayoutContext, _app: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, _app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let Some(size) = self.size else {
            return;
        };
        let (x0, x1, top, bottom) = self.plot(origin, size);
        let zero_y = self.y_at(top, bottom, 0.0);
        let hovered = self.hover.get();

        for tick in &self.ticks {
            let y = self.y_at(top, bottom, *tick);
            let is_zero = tick.abs() < f64::EPSILON;
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    vec2f(x0, y - 0.5),
                    vec2f(x1 - x0, 1.0),
                ))
                .with_background(if is_zero { self.axis } else { self.grid });
        }

        let group = self.group_width(size);
        let categories = self.values.first().map_or(0, Vec::len);
        let series_count = self.values.len().max(1);
        let center = |category: usize| x0 + group * (category as f32 + 0.5);

        if hovered.is_some_and(|category| category < categories) {
            let cx = center(hovered.unwrap());
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    vec2f(cx - 0.5, top),
                    vec2f(1.0, bottom - top),
                ))
                .with_background(self.axis);
        }

        if self.bar {
            let slot = group * 0.66;
            let bar_w = (slot / series_count as f32).max(1.0);
            for (series_index, values) in self.values.iter().enumerate() {
                for (category, value) in values.iter().enumerate() {
                    let Some(value) = value else {
                        continue;
                    };
                    if *value == 0.0 {
                        continue;
                    }
                    let value_y = self.y_at(top, bottom, *value);
                    let (y0, y1) = if value_y < zero_y {
                        (value_y, zero_y)
                    } else {
                        (zero_y, value_y)
                    };
                    let x = x0
                        + group * category as f32
                        + (group - slot) / 2.0
                        + bar_w * series_index as f32;
                    let color = self.colors[series_index % self.colors.len()];
                    ctx.scene
                        .draw_rect_without_hit_recording(RectF::new(
                            vec2f(x, y0),
                            vec2f(bar_w.max(1.0), (y1 - y0).max(1.0)),
                        ))
                        .with_background(color)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)));
                    if hovered == Some(category) {
                        ctx.scene
                            .draw_rect_without_hit_recording(RectF::new(
                                vec2f(x, y0),
                                vec2f(bar_w.max(1.0), (y1 - y0).max(1.0)),
                            ))
                            .with_background(ColorU::new(255, 255, 255, 70))
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)));
                    }
                }
            }
        } else {
            for (series_index, values) in self.values.iter().enumerate() {
                let color = self.colors[series_index % self.colors.len()];
                let mut previous: Option<(f32, f32)> = None;
                for (category, value) in values.iter().enumerate() {
                    let Some(value) = value else {
                        previous = None;
                        continue;
                    };
                    let point = (center(category), self.y_at(top, bottom, *value));
                    if let Some(from) = previous {
                        // The scene draws rectangles only, so a line is a
                        // short run of small ones along the slope.
                        let dx = point.0 - from.0;
                        let dy = point.1 - from.1;
                        let steps = (((dx.abs().max(dy.abs())) / 3.0).ceil() as usize).clamp(1, 80);
                        for step in 0..=steps {
                            let t = step as f32 / steps as f32;
                            ctx.scene
                                .draw_rect_without_hit_recording(RectF::new(
                                    vec2f(from.0 + dx * t - 1.5, from.1 + dy * t - 1.0),
                                    vec2f(3.0, 2.0),
                                ))
                                .with_background(color);
                        }
                    }
                    ctx.scene
                        .draw_rect_without_hit_recording(RectF::new(
                            vec2f(point.0 - 3.0, point.1 - 3.0),
                            vec2f(6.0, 6.0),
                        ))
                        .with_background(color)
                        .with_border(Border::all(1.0).with_border_color(self.ring))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)));
                    if hovered == Some(category) {
                        ctx.scene
                            .draw_rect_without_hit_recording(RectF::new(
                                vec2f(point.0 - 6.0, point.1 - 6.0),
                                vec2f(12.0, 12.0),
                            ))
                            .with_border(Border::all(1.5).with_border_color(color))
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
                    }
                    previous = Some(point);
                }
            }
        }
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        _app: &AppContext,
    ) -> bool {
        let position = match event.raw_event() {
            Event::MouseMoved { position, .. }
            | Event::LeftMouseDown { position, .. }
            | Event::LeftMouseDragged { position, .. } => *position,
            _ => return false,
        };
        let (Some(origin), Some(size)) = (self.origin, self.size) else {
            return false;
        };
        let x = position.x();
        let y = position.y();
        if x < origin.x()
            || x > origin.x() + size.x()
            || y < origin.y()
            || y > origin.y() + size.y()
        {
            return self.set_hover(None, ctx);
        }
        let group = self.group_width(size);
        let categories = self.values.first().map_or(0, Vec::len);
        let category = (((x - origin.x()) / group).floor() as i64)
            .clamp(0, categories.saturating_sub(1) as i64);
        self.set_hover(Some(category.max(0) as usize), ctx)
    }
}

// ── The panel around the plot ─────────────────────────────────────────────────

fn legend(
    series: &[Series],
    colors: &[ColorU],
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let per_row = if series.len() > 2 { 2 } else { series.len() };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(4.0);
    for chunk_start in (0..series.len()).step_by(per_row.max(1)) {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(14.0);
        for (offset, item) in series[chunk_start..(chunk_start + per_row).min(series.len())]
            .iter()
            .enumerate()
        {
            let color = colors[(chunk_start + offset) % colors.len()];
            let swatch = ConstrainedBox::new(Empty::new().finish())
                .with_width(10.0)
                .with_height(10.0)
                .finish();
            let swatch = Container::new(swatch)
                .with_background_color(color)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
                .finish();
            let name = if item.name.is_empty() {
                super::inline_el(
                    "Series",
                    crate::theme::type_scale::caption(),
                    Weight::Normal,
                    theme.sub_text(),
                    theme,
                    style,
                )
            } else {
                super::inline_el(
                    &item.name,
                    crate::theme::type_scale::caption(),
                    Weight::Normal,
                    theme.main_text(),
                    theme,
                    style,
                )
            };
            row = row
                .with_child(swatch)
                .with_child(name)
                .with_child(Empty::new().finish());
        }
        column = column.with_child(row.finish());
    }
    column.finish()
}

fn hover_text(
    hover: Option<usize>,
    categories: &[String],
    series: &[Series],
    unit: Option<&str>,
    theme: Theme,
    font: FamilyId,
) -> Box<dyn Element> {
    let text = hover
        .and_then(|category| categories.get(category))
        .map(|label| {
            let mut parts = vec![label.clone()];
            for item in series {
                if let Some(Some(value)) = item.values.get(hover.unwrap()) {
                    let name = if item.name.is_empty() {
                        String::new()
                    } else {
                        format!("{}: ", item.name)
                    };
                    let suffix = unit.map_or(String::new(), |unit| {
                        if unit.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
                            format!(" {unit}")
                        } else {
                            unit.to_string()
                        }
                    });
                    parts.push(format!("{name}{}{suffix}", display_number(*value)));
                }
            }
            parts.join(" · ")
        });
    ConstrainedBox::new(
        Text::new(
            text.unwrap_or_default(),
            font,
            crate::theme::type_scale::caption(),
        )
        .with_color(theme.sub_text())
        .finish(),
    )
    .with_height(16.0)
    .finish()
}

/// Draw a bar or line chart panel.
pub(crate) fn render_chart(
    kind: ChartKind,
    title: Option<&str>,
    unit: Option<&str>,
    categories: &[String],
    series: &[Series],
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let bar = matches!(kind, ChartKind::Bar);
    // Pad or cut each series to the category count; missing reads as a gap.
    let values: Vec<Vec<Option<f64>>> = series
        .iter()
        .map(|item| {
            let mut values = item.values.clone();
            values.resize(categories.len(), None);
            values
        })
        .collect();
    let present: Vec<f64> = values.iter().flatten().flatten().copied().collect();
    let (mut min, mut max) = (0.0, 1.0);
    if let (Some(first), Some(last)) = (
        present.iter().copied().reduce(|a, b| a.min(b)),
        present.iter().copied().reduce(|a, b| a.max(b)),
    ) {
        min = first;
        max = last;
    }
    let (lo, hi, step) = nice_ticks(min, max, bar);
    let mut ticks = Vec::new();
    let mut value = lo;
    while value <= hi + step / 2.0 && ticks.len() <= 8 {
        ticks.push(clean(value));
        value += step;
    }
    let colors = series_colors(&theme, series.len().max(1));
    let hover = hover_cell(key);

    // Tick labels, highest first, each centred on its gridline: the first
    // sits at the plot's top inset, the rest one line-spacing below.
    let spacing = if ticks.len() > 1 {
        (PLOT_HEIGHT - 8.0) / (ticks.len() - 1) as f32
    } else {
        0.0
    };
    let mut tick_column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(0.0);
    for (index, tick) in ticks.iter().rev().enumerate() {
        let label = Text::new(
            tick_text(*tick, step),
            style.body_font,
            crate::theme::type_scale::tiny(),
        )
        .with_color(theme.sub_text())
        .with_alignment(TextAlignment::Right)
        .finish();
        tick_column = tick_column.with_child(
            Container::new(label)
                .with_padding_right(6.0)
                .with_padding_top(if index == 0 {
                    0.0
                } else {
                    (spacing - 13.0).max(0.0)
                })
                .finish(),
        );
    }
    let ticks_el = ConstrainedBox::new(tick_column.finish())
        .with_width(TICK_WIDTH)
        .with_height(PLOT_HEIGHT)
        .finish();

    let canvas = ChartCanvas {
        bar,
        lo,
        hi,
        ticks: ticks.clone(),
        values: values.clone(),
        colors: colors.clone(),
        hover: hover.clone(),
        grid: theme.outline(),
        axis: theme.sub_text(),
        ring: theme.surface_1(),
        size: None,
        origin: None,
    }
    .finish();

    let plot_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(0.0)
        .with_child(ticks_el)
        .with_child(Expanded::new(1.0, canvas).finish())
        .finish();

    let mut labels = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(0.0)
        .with_child(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(TICK_WIDTH)
                .finish(),
        );
    for category in categories {
        labels = labels.with_child(
            Expanded::new(
                1.0,
                Text::new(
                    category.clone(),
                    style.body_font,
                    crate::theme::type_scale::tiny(),
                )
                .with_color(theme.sub_text())
                .with_alignment(TextAlignment::Center)
                .finish(),
            )
            .finish(),
        );
    }

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(6.0);
    if series.len() > 1 {
        column = column.with_child(legend(series, &colors, theme, style));
    }
    column = column
        .with_child(plot_row)
        .with_child(labels.finish())
        .with_child(hover_text(
            hover.get(),
            categories,
            series,
            unit,
            theme,
            style.body_font,
        ));

    let title_row = unit.filter(|unit| !unit.is_empty()).map(|unit| {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(
                Text::new(
                    unit.to_string(),
                    style.body_font,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .finish()
    });
    super::card_shell_with_right(title, title_row, column.finish(), theme, style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_round_and_include_zero_for_bars() {
        assert_eq!(nice_ticks(0.0, 47.0, true), (0.0, 60.0, 20.0));
        assert_eq!(nice_ticks(0.0, 10.0, true), (0.0, 10.0, 2.5));
        assert_eq!(nice_ticks(3.0, 9.0, true), (0.0, 10.0, 2.5));
        assert_eq!(nice_ticks(-30.0, 10.0, true), (-30.0, 10.0, 10.0));
        assert_eq!(nice_ticks(-50.0, -10.0, true), (-60.0, 0.0, 20.0));
    }

    #[test]
    fn line_ticks_may_start_above_zero() {
        let (lo, hi, step) = nice_ticks(40.0, 52.0, false);
        assert!(lo > 0.0 && hi >= 52.0 && step > 0.0, "{lo} {hi} {step}");
        let (lo, hi, _) = nice_ticks(5.0, 5.0, false);
        assert!(lo < 5.0 && hi > 5.0, "{lo} {hi}");
    }

    #[test]
    fn tick_labels_trim_and_group() {
        assert_eq!(tick_text(12500.0, 2500.0), "12,500");
        assert_eq!(tick_text(0.5, 0.25), "0.5");
        assert_eq!(tick_text(0.25, 0.25), "0.25");
        assert_eq!(tick_text(1.0, 0.25), "1");
        assert_eq!(tick_text(-0.0, 1.0), "0");
    }
}
