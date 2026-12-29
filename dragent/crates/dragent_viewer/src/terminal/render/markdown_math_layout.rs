//! Drawing a parsed formula: rows and columns of text boxes and thin rules.
//! A formula that cannot be read is drawn as its source in the code font.
//! Copying a formula gives its LaTeX back: the element is selectable and its
//! selection fragment is the source, while the text boxes inside it are not
//! selectable themselves.

use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollable, Container, CrossAxisAlignment, Element, Empty, Flex,
    MainAxisAlignment, MainAxisSize, ParentElement, ScrollbarWidth, Shrinkable, Text,
};
use warpui::fonts::{FamilyId, Properties, Style, Weight};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, LayoutContext, PaintContext};
use warpui_core::elements::{
    Fill, SelectableElement, Selection, SelectionFragment, SmartSelectFn, SELECTED_HIGHLIGHT_COLOR,
};
use warpui_core::scene::Border;
use warpui_core::text::word_boundaries::WordBoundariesPolicy;
use warpui_core::text::{IsRect, SelectionDirection, SelectionType};

use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_math::{
    cached_parse, Accent, MatrixKind, Node, TextStyle as MathTextStyle,
};
use crate::terminal::render::markdown_math_boxes::{Grid, Side};
use crate::terminal::render::markdown_state::scroll_handle;
use crate::theme::Theme;

#[derive(Clone, Copy)]
struct Ctx {
    font: FamilyId,
    size: f32,
    color: ColorU,
    display: bool,
    /// In a script: no room around operators.
    tight: bool,
}

impl Ctx {
    fn script(self, factor: f32) -> Self {
        Self { tight: true, ..self.smaller(factor) }
    }

    fn smaller(self, factor: f32) -> Self {
        Self {
            size: self.size * factor,
            ..self
        }
    }
}

/// A formula drawn inline at `size`; an unreadable one as `$latex$` source.
pub(crate) fn inline_formula(
    latex: &str,
    font: FamilyId,
    code_font: FamilyId,
    size: f32,
    color: ColorU,
    display: bool,
) -> Box<dyn Element> {
    let ctx = Ctx { font, size, color, display, tight: false };
    match cached_parse(latex) {
        Some(tree) => Box::new(MathElement {
            inner: layout(&tree, ctx),
            latex: latex.to_string(),
            size: None,
            origin: None,
        }),
        None => fallback(latex, "$", "$", code_font, size, color),
    }
}

/// A standalone formula block (`$$...$$` alone, or a `math` fence): centred
/// when it fits, scrolling sideways when it does not.
pub(crate) fn render_math_block(
    latex: &str,
    theme: Theme,
    style: MarkdownStyle,
    key: &str,
) -> Box<dyn Element> {
    let ctx = Ctx {
        font: style.body_font,
        size: style.body_size * 1.12,
        color: theme.main_text(),
        display: true,
        tight: false,
    };
    let inner: Box<dyn Element> = match cached_parse(latex) {
        Some(tree) => Box::new(MathElement {
            inner: layout(&tree, ctx),
            latex: latex.to_string(),
            size: None,
            origin: None,
        }),
        None => fallback(latex, "", "", style.code_font, ctx.size, ctx.color),
    };
    let transparent = ColorU::new(0, 0, 0, 0);
    let scrolled = ClippedScrollable::horizontal(
        scroll_handle(&format!("{key}:mathscroll")),
        inner,
        ScrollbarWidth::None,
        transparent.into(),
        transparent.into(),
        transparent.into(),
    )
    .finish();
    let centred = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::Center)
        .with_child(Shrinkable::new(1.0, scrolled).finish())
        .finish();
    Container::new(centred).with_padding_top(6.0).with_padding_bottom(6.0).finish()
}

fn fallback(
    latex: &str,
    open: &str,
    close: &str,
    font: FamilyId,
    size: f32,
    color: ColorU,
) -> Box<dyn Element> {
    Text::new(format!("{open}{latex}{close}"), font, size)
        .with_color(color)
        .with_line_height_ratio(1.25)
        .with_selectable(false)
        .finish()
}

fn text_el(text: &str, style: MathTextStyle, size: f32, ctx: Ctx) -> Box<dyn Element> {
    if text.is_empty() {
        return Empty::new().finish();
    }
    let properties = match style {
        MathTextStyle::Bold => Properties {
            weight: Weight::Bold,
            ..Default::default()
        },
        MathTextStyle::Italic => Properties {
            style: Style::Italic,
            ..Default::default()
        },
        MathTextStyle::Upright | MathTextStyle::Normal => Properties::default(),
    };
    Text::new(text.to_string(), ctx.font, size)
        .with_color(ctx.color)
        .with_style(properties)
        .with_line_height_ratio(1.15)
        .with_selectable(false)
        .finish()
}

fn row(
    children: Vec<Box<dyn Element>>,
    cross: CrossAxisAlignment,
    spacing: f32,
) -> Box<dyn Element> {
    let mut flex = Flex::row()
        .with_cross_axis_alignment(cross)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(spacing);
    for child in children {
        flex = flex.with_child(child);
    }
    flex.finish()
}

fn column(
    children: Vec<Box<dyn Element>>,
    cross: CrossAxisAlignment,
    spacing: f32,
) -> Box<dyn Element> {
    let mut flex = Flex::column()
        .with_cross_axis_alignment(cross)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(spacing);
    for child in children {
        flex = flex.with_child(child);
    }
    flex.finish()
}

/// What `text` ends with, for the operator that may follow.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    Nothing,
    Operand,
}

/// `text` with room around the operators that stand between two things. A
/// sign in front of something keeps close to it.
fn spaced(text: &str, before: &mut Before) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        let c = if c == '-' { '−' } else { c };
        let sign = matches!(c, '+' | '−' | '±' | '∓');
        let between = sign
            || matches!(c, '=' | '<' | '>' | '×' | '÷' | '⋅' | '∘' | '∗' | '⊕' | '⊗' | '∖')
            || matches!(c, '∈'..='∍' | '∧'..='∪' | '∼'..='⊉' | '⊢'..='⊨')
            || matches!(c, '←'..='⇿' | '⟵'..='⟿' | '∣' | '∥');
        if between && !(sign && *before == Before::Nothing) {
            out.push(' ');
            out.push(c);
            out.push(' ');
            *before = Before::Nothing;
        } else {
            out.push(c);
            if c == ',' || c == ';' {
                out.push(' ');
            }
            if !c.is_whitespace() {
                let opens = between || matches!(c, '(' | '[' | '{' | ',' | ';' | '⟨');
                *before = if opens { Before::Nothing } else { Before::Operand };
            }
        }
    }
    out
}

fn layout(node: &Node, ctx: Ctx) -> Box<dyn Element> {
    match node {
        Node::Text(text, MathTextStyle::Normal) if !ctx.tight => {
            text_el(&spaced(text, &mut Before::Nothing), MathTextStyle::Normal, ctx.size, ctx)
        }
        Node::Text(text, style) => text_el(text, *style, ctx.size, ctx),
        Node::Row(nodes) => {
            if nodes.is_empty() {
                Empty::new().finish()
            } else if nodes.len() == 1 {
                layout(&nodes[0], ctx)
            } else {
                let mut before = Before::Nothing;
                let part = |node: &Node| match node {
                    Node::Text(text, MathTextStyle::Normal) if !ctx.tight => text_el(
                        &spaced(text, &mut before),
                        MathTextStyle::Normal,
                        ctx.size,
                        ctx,
                    ),
                    node => {
                        before = Before::Operand;
                        layout(node, ctx)
                    }
                };
                row(nodes.iter().map(part).collect(), CrossAxisAlignment::Center, ctx.size * 0.04)
            }
        }
        Node::Frac(num, den) => {
            let small = ctx.smaller(0.88);
            let (top, bottom) = (layout(num, small), layout(den, small));
            Grid::ruled(Some(top), Some(bottom), ctx.color, ctx.size * 0.12, ctx.size * 0.06)
                .finish()
        }
        Node::Sqrt { index, body } => {
            let mut children = Vec::new();
            if let Some(index) = index {
                children.push(layout(index, ctx.script(0.62)));
            }
            children.push(text_el("√", MathTextStyle::Normal, ctx.size * 1.45, ctx));
            let body = Grid::ruled(
                None,
                Some(layout(body, ctx)),
                ctx.color,
                ctx.size * 0.09,
                ctx.size * 0.04,
            );
            children.push(body.finish());
            row(children, CrossAxisAlignment::Start, ctx.size * 0.03)
        }
        Node::Script { base, sup, sub } => script_row(layout(base, ctx), sup, sub, ctx),
        Node::BigOp {
            glyph,
            lower,
            upper,
            side,
        } => {
            if !*side && ctx.display && (lower.is_some() || upper.is_some()) {
                let mut children = Vec::new();
                if let Some(upper) = upper {
                    children.push(layout(upper, ctx.script(0.7)));
                }
                children.push(text_el(
                    &glyph.to_string(),
                    MathTextStyle::Normal,
                    ctx.size * 1.5,
                    ctx,
                ));
                if let Some(lower) = lower {
                    children.push(layout(lower, ctx.script(0.7)));
                }
                column(children, CrossAxisAlignment::Center, ctx.size * 0.02)
            } else {
                // Limits ride beside the operator, as scripts on its glyph.
                let scripted = Node::Script {
                    base: Box::new(Node::Text(glyph.to_string(), MathTextStyle::Normal)),
                    sup: upper.clone(),
                    sub: lower.clone(),
                };
                layout(&scripted, ctx.smaller(1.3))
            }
        }
        Node::Func(name, arg) => {
            let mut children = vec![text_el(name, MathTextStyle::Upright, ctx.size, ctx)];
            if let Some(arg) = arg {
                children.push(layout(arg, ctx));
            }
            row(children, CrossAxisAlignment::Center, ctx.size * 0.14)
        }
        Node::Accent { mark, body } => match mark {
            Accent::Combining(ch) => match append_combining(body, *ch) {
                Some(merged) => layout(&merged, ctx),
                None => column(
                    vec![
                        text_el(&ch.to_string(), MathTextStyle::Normal, ctx.smaller(0.8).size, ctx),
                        layout(body, ctx),
                    ],
                    CrossAxisAlignment::Center,
                    0.0,
                ),
            },
            Accent::Over => {
                let body = Some(layout(body, ctx));
                Grid::ruled(None, body, ctx.color, ctx.size * 0.05, ctx.size * 0.05).finish()
            }
            Accent::Under => {
                let body = Some(layout(body, ctx));
                Grid::ruled(body, None, ctx.color, ctx.size * 0.05, ctx.size * 0.05).finish()
            }
        },
        Node::Bracket {
            open,
            close,
            scale,
            body,
        } => {
            let mut children = Vec::new();
            if let Some(open) = open {
                children.push(text_el(
                    &open.to_string(),
                    MathTextStyle::Normal,
                    ctx.size * *scale,
                    ctx,
                ));
            }
            if !matches!(**body, Node::Row(ref nodes) if nodes.is_empty()) {
                children.push(layout(body, ctx));
            }
            if let Some(close) = close {
                children.push(text_el(
                    &close.to_string(),
                    MathTextStyle::Normal,
                    ctx.size * *scale,
                    ctx,
                ));
            }
            row(children, CrossAxisAlignment::Center, ctx.size * 0.06)
        }
        Node::Matrix { kind, rows } => matrix(kind, rows, ctx),
        Node::Aligned(rows) => aligned(rows, ctx),
        Node::OverSet {
            over,
            over_node,
            body,
        } => {
            let small = layout(over_node, ctx.script(0.7));
            let main = layout(body, ctx);
            if *over {
                column(
                    vec![small, main],
                    CrossAxisAlignment::Center,
                    ctx.size * 0.02,
                )
            } else {
                column(
                    vec![main, small],
                    CrossAxisAlignment::Center,
                    ctx.size * 0.02,
                )
            }
        }
        Node::Boxed(body) => Container::new(layout(body, ctx))
            .with_padding_left(ctx.size * 0.18)
            .with_padding_right(ctx.size * 0.18)
            .with_padding_top(ctx.size * 0.1)
            .with_padding_bottom(ctx.size * 0.1)
            .with_border(Border::all(1.0).with_border_color(ctx.color))
            .finish(),
    }
}

/// A base with its raised/lowered scripts; the base shifts down when a
/// superscript is present so the line's other words stay on its baseline.
fn script_row(
    base: Box<dyn Element>,
    sup: &Option<Box<Node>>,
    sub: &Option<Box<Node>>,
    ctx: Ctx,
) -> Box<dyn Element> {
    let small = ctx.script(0.68);
    let mut script_children = Vec::new();
    if let Some(sup) = sup {
        script_children.push(layout(sup, small));
    }
    if let Some(sub) = sub {
        script_children.push(layout(sub, small));
    }
    let scripts = column(script_children, CrossAxisAlignment::Start, 0.0);
    let scripts = if sup.is_none() && sub.is_some() {
        Container::new(scripts)
            .with_padding_top(ctx.size * 0.48)
            .finish()
    } else {
        scripts
    };
    let base = if sup.is_some() {
        Container::new(base)
            .with_padding_top(ctx.size * 0.25)
            .finish()
    } else {
        base
    };
    row(
        vec![base, scripts],
        CrossAxisAlignment::Start,
        ctx.size * 0.04,
    )
}

fn matrix(kind: &MatrixKind, rows: &[Vec<Node>], ctx: Ctx) -> Box<dyn Element> {
    let cells = rows.iter().map(|row| row.iter().map(|cell| layout(cell, ctx)).collect()).collect();
    let sides: fn(usize) -> Side = match kind {
        MatrixKind::Cases => |_| Side::Left,
        _ => |_| Side::Middle,
    };
    let body = Grid::new(cells, sides, vec2f(ctx.size * 0.8, ctx.size * 0.2)).finish();
    let (open, close) = match kind {
        MatrixKind::Plain => (None, None),
        MatrixKind::Paren => (Some('('), Some(')')),
        MatrixKind::Bracket => (Some('['), Some(']')),
        MatrixKind::Brace => (Some('{'), Some('}')),
        MatrixKind::Abs => (Some('|'), Some('|')),
        MatrixKind::Norm => (Some('‖'), Some('‖')),
        MatrixKind::Cases => (Some('{'), None),
    };
    if open.is_none() && close.is_none() {
        return body;
    }
    let scale = (1.0 + rows.len() as f32 * 0.55).clamp(1.0, 2.9);
    let mut children = Vec::new();
    if let Some(open) = open {
        children.push(text_el(
            &open.to_string(),
            MathTextStyle::Normal,
            ctx.size * scale,
            ctx,
        ));
    }
    children.push(body);
    if let Some(close) = close {
        children.push(text_el(
            &close.to_string(),
            MathTextStyle::Normal,
            ctx.size * scale,
            ctx,
        ));
    }
    row(children, CrossAxisAlignment::Center, ctx.size * 0.08)
}

fn aligned(rows: &[Vec<Node>], ctx: Ctx) -> Box<dyn Element> {
    let cells = rows.iter().map(|row| row.iter().map(|cell| layout(cell, ctx)).collect()).collect();
    // Pairs read as `left &= right`: even cells right, odd cells left.
    let sides = |at: usize| if at % 2 == 0 { Side::Right } else { Side::Left };
    Grid::new(cells, sides, vec2f(ctx.size * 0.1, ctx.size * 0.25)).finish()
}

/// The body with a combining accent merged into its last text, when it has one.
fn append_combining(node: &Node, ch: char) -> Option<Node> {
    match node {
        Node::Text(text, style) => Some(Node::Text(format!("{text}{ch}"), *style)),
        Node::Row(nodes) => {
            let mut nodes = nodes.clone();
            let last = nodes.last_mut()?;
            *last = append_combining(last, ch)?;
            Some(Node::Row(nodes))
        }
        _ => None,
    }
}

// ── A formula element whose selection copies its LaTeX ────────────────────────

struct MathElement {
    inner: Box<dyn Element>,
    latex: String,
    size: Option<Vector2F>,
    origin: Option<warpui::elements::Point>,
}

impl Element for MathElement {
    fn layout(
        &mut self,
        constraint: warpui::elements::SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.inner.layout(constraint, ctx, app);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.inner.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(warpui::elements::Point::from_vec2f(origin, ctx.scene.z_index()));
        let selected = ctx.current_selection.is_some_and(|selection| {
            self.get_selection(selection.start, selection.end, selection.is_rect).is_some()
        });
        if let Some(size) = self.size.filter(|_| selected) {
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(origin, size))
                .with_background(Fill::Solid(*SELECTED_HIGHLIGHT_COLOR));
        }
        self.inner.paint(origin, ctx, app);
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<warpui::elements::Point> {
        self.origin
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        Some(self)
    }

    fn dispatch_event(
        &mut self,
        event: &warpui_core::event::DispatchedEvent,
        ctx: &mut warpui_core::EventContext,
        app: &AppContext,
    ) -> bool {
        self.inner.dispatch_event(event, ctx, app)
    }
}

impl MathElement {
    fn bounds(&self) -> Option<(Vector2F, Vector2F)> {
        let origin = self.origin?.xy();
        let size = self.size?;
        Some((origin, vec2f(origin.x() + size.x(), origin.y() + size.y())))
    }

    fn contains(&self, point: Vector2F) -> bool {
        match self.bounds() {
            Some((min, max)) => {
                point.x() >= min.x()
                    && point.x() <= max.x()
                    && point.y() >= min.y()
                    && point.y() <= max.y()
            }
            None => false,
        }
    }
}

/// Whether a selection between two points takes in the box from `min` to
/// `max`, in reading order: a line below the first point's, or on it and to
/// its right, and the same the other way round for the last.
fn covered((min, max): (Vector2F, Vector2F), one: Vector2F, other: Vector2F) -> bool {
    let (first, last) = if one.y() < min.y() || (other.y() > max.y() && one.y() <= max.y()) {
        (one, other)
    } else if other.y() < min.y() || one.y() > max.y() {
        (other, one)
    } else if one.x() <= other.x() {
        (one, other)
    } else {
        (other, one)
    };
    let middle = (min.x() + max.x()) / 2.0;
    let after_first = first.y() < min.y() || (first.y() <= max.y() && first.x() <= middle);
    let before_last = last.y() > max.y() || (last.y() >= min.y() && last.x() >= middle);
    one != other && after_first && before_last
}

impl SelectableElement for MathElement {
    fn get_selection(
        &self,
        selection_start: Vector2F,
        selection_end: Vector2F,
        _is_rect: IsRect,
    ) -> Option<Vec<SelectionFragment>> {
        if !covered(self.bounds()?, selection_start, selection_end) {
            return None;
        }
        let origin = self.origin?;
        Some(vec![SelectionFragment {
            text: self.latex.clone(),
            origin,
        }])
    }

    fn expand_selection(
        &self,
        absolute_point: Vector2F,
        direction: SelectionDirection,
        _unit: SelectionType,
        _word_boundaries_policy: &WordBoundariesPolicy,
    ) -> Option<Vector2F> {
        let (min, max) = self.bounds()?;
        if absolute_point.y() < min.y() || absolute_point.y() > max.y() {
            return None;
        }
        Some(match direction {
            SelectionDirection::Forward => max,
            SelectionDirection::Backward => min,
        })
    }

    fn is_point_semantically_before(
        &self,
        absolute_point_one: Vector2F,
        absolute_point_other: Vector2F,
    ) -> Option<bool> {
        let (min, max) = self.bounds()?;
        match (
            self.contains(absolute_point_one),
            self.contains(absolute_point_other),
        ) {
            (false, false) => None,
            (false, true) => {
                if absolute_point_one.y() < min.y() {
                    Some(true)
                } else if absolute_point_one.y() > max.y() {
                    Some(false)
                } else {
                    Some(absolute_point_one.x() < min.x())
                }
            }
            (true, false) => {
                if absolute_point_other.y() < min.y() {
                    Some(false)
                } else if absolute_point_other.y() > max.y() {
                    Some(true)
                } else {
                    Some(absolute_point_other.x() >= max.x())
                }
            }
            (true, true) => Some(absolute_point_one.x() <= absolute_point_other.x()),
        }
    }

    fn smart_select(
        &self,
        absolute_point: Vector2F,
        _smart_select_fn: SmartSelectFn,
    ) -> Option<(Vector2F, Vector2F)> {
        let (min, max) = self.bounds()?;
        if absolute_point.y() < min.y() || absolute_point.y() > max.y() {
            return None;
        }
        Some((min, max))
    }

    fn calculate_clickable_bounds(&self, _current_selection: Option<Selection>) -> Vec<RectF> {
        match self.bounds() {
            Some((min, max)) => vec![RectF::new(min, vec2f(max.x() - min.x(), max.y() - min.y()))],
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operators_have_room_and_signs_dont() {
        let space = |text: &str| spaced(text, &mut Before::Nothing);
        assert_eq!(space("a+b=c"), "a + b = c");
        assert_eq!(space("-x"), "−x");
        assert_eq!(space("a=-b"), "a = −b");
        assert_eq!(space("f(-1,2)"), "f(−1, 2)");
        assert_eq!(space("n!"), "n!");
        // After a fraction, say, a sign stands between two things.
        assert_eq!(spaced("-b", &mut Before::Operand), " − b");
    }

    #[test]
    fn a_formula_is_selected_in_reading_order() {
        let at = (vec2f(50.0, 100.0), vec2f(90.0, 120.0));
        let covers = |a: (f32, f32), b: (f32, f32)| {
            let (a, b) = (vec2f(a.0, a.1), vec2f(b.0, b.1));
            assert_eq!(covered(at, a, b), covered(at, b, a));
            covered(at, a, b)
        };
        // From a line above, ending left or right of it on its own line.
        assert!(!covers((300.0, 40.0), (20.0, 110.0)));
        assert!(covers((300.0, 40.0), (200.0, 110.0)));
        // From its line down to one below, wherever that one ends.
        assert!(covers((10.0, 110.0), (0.0, 160.0)));
        assert!(!covers((200.0, 110.0), (300.0, 160.0)));
        // Right across it, and wholly elsewhere.
        assert!(covers((10.0, 110.0), (200.0, 110.0)));
        assert!(!covers((10.0, 20.0), (200.0, 40.0)));
        assert!(!covers((70.0, 110.0), (70.0, 110.0)));
    }

    #[test]
    fn accents_merge_into_text() {
        let body = Node::Text("x".into(), MathTextStyle::Normal);
        let merged = append_combining(&body, '\u{0302}').expect("merges");
        assert_eq!(
            merged,
            Node::Text("x\u{0302}".into(), MathTextStyle::Normal)
        );
        let frac = Node::Frac(Box::new(body.clone()), Box::new(body));
        assert!(append_combining(&frac, '\u{0302}').is_none());
    }
}
