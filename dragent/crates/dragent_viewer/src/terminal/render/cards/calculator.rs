//! A small calculator block: sliders and choices the person moves, and
//! result lines worked out by a tiny formula language. Formulas are parsed
//! to a tree and walked; nothing an agent writes is ever run as code.
//!
//! Grammar, loosest first: comparisons, `+ -`, `* / %`, unary `-`, `^`
//! (right-associative), then numbers, names, brackets and the calls
//! `if(cond, a, b)`, `min(…)`, `max(…)`, `round(x[, n])`, `abs(x)`,
//! `sqrt(x)`. A comparison reads as 1 or 0. `if` only works out the branch
//! it takes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, Hoverable,
    MainAxisSize, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::Cursor;
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::elements::Point;
use warpui_core::event::{DispatchedEvent, Event};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::spec::{snap, CalcInput, CalcInputKind, CalcResult};
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_code::header_button;
use crate::terminal::render::markdown_state::mouse_handle;
use crate::theme::Theme;

// ── Kept values ───────────────────────────────────────────────────────────────

thread_local! {
    static VALUES: RefCell<HashMap<String, Rc<Cell<f64>>>> = RefCell::new(HashMap::new());
}

/// The kept value for one input, seeded with the block's default the first
/// time it is drawn and kept across redraws, like other reply state.
pub(crate) fn value_cell(key: &str, default: f64) -> Rc<Cell<f64>> {
    VALUES.with(|held| {
        let mut held = held.borrow_mut();
        if let Some(cell) = held.get(key) {
            return cell.clone();
        }
        if held.len() >= 2048 {
            held.clear();
        }
        let cell = Rc::new(Cell::new(default));
        held.insert(key.to_string(), cell.clone());
        cell
    })
}

// ── Formulas ──────────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq)]
pub(crate) enum FormulaError {
    Syntax,
    UnknownName(String),
    UnknownFunction(String),
    WrongArguments(String),
    DivisionByZero,
    OutOfRange,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug)]
enum Expr {
    Num(f64),
    Name(String),
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

const MAX_TOKENS: usize = 128;
const MAX_DEPTH: usize = 32;

/// Work out `formula` with `lookup` answering input names.
pub(crate) fn evaluate(
    formula: &str,
    lookup: &dyn Fn(&str) -> Option<f64>,
) -> Result<f64, FormulaError> {
    let tokens = lex(formula)?;
    let mut parser = Parser {
        tokens,
        at: 0,
        depth: 0,
    };
    let expr = parser.comparison()?;
    if parser.at != parser.tokens.len() {
        return Err(FormulaError::Syntax);
    }
    let value = eval(&expr, lookup)?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(FormulaError::OutOfRange)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f64),
    Name(String),
    Op(Op),
    Open,
    Close,
    Comma,
}

fn lex(formula: &str) -> Result<Vec<Token>, FormulaError> {
    let chars: Vec<char> = formula.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            c if c.is_whitespace() => i += 1,
            '0'..='9' | '.' => {
                let start = i;
                let mut seen_digit = false;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    seen_digit |= chars[i].is_ascii_digit();
                    i += 1;
                }
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    let mut j = i + 1;
                    if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                        j += 1;
                    }
                    if j < chars.len() && chars[j].is_ascii_digit() {
                        i = j;
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                if !seen_digit {
                    return Err(FormulaError::Syntax);
                }
                let text: String = chars[start..i].iter().collect();
                let value: f64 = text.parse().map_err(|_| FormulaError::Syntax)?;
                tokens.push(Token::Num(value));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                tokens.push(Token::Name(chars[start..i].iter().collect()));
            }
            '(' => {
                tokens.push(Token::Open);
                i += 1;
            }
            ')' => {
                tokens.push(Token::Close);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '+' => {
                tokens.push(Token::Op(Op::Add));
                i += 1;
            }
            '-' => {
                tokens.push(Token::Op(Op::Sub));
                i += 1;
            }
            '*' => {
                tokens.push(Token::Op(Op::Mul));
                i += 1;
            }
            '/' => {
                tokens.push(Token::Op(Op::Div));
                i += 1;
            }
            '^' => {
                tokens.push(Token::Op(Op::Pow));
                i += 1;
            }
            '%' => {
                tokens.push(Token::Op(Op::Mod));
                i += 1;
            }
            '<' => {
                if chars.get(i + 1) == Some(&'=') {
                    tokens.push(Token::Op(Op::Le));
                    i += 2;
                } else {
                    tokens.push(Token::Op(Op::Lt));
                    i += 1;
                }
            }
            '>' => {
                if chars.get(i + 1) == Some(&'=') {
                    tokens.push(Token::Op(Op::Ge));
                    i += 2;
                } else {
                    tokens.push(Token::Op(Op::Gt));
                    i += 1;
                }
            }
            '=' => {
                if chars.get(i + 1) == Some(&'=') {
                    tokens.push(Token::Op(Op::Eq));
                    i += 2;
                } else {
                    return Err(FormulaError::Syntax);
                }
            }
            '!' => {
                if chars.get(i + 1) == Some(&'=') {
                    tokens.push(Token::Op(Op::Ne));
                    i += 2;
                } else {
                    return Err(FormulaError::Syntax);
                }
            }
            _ => return Err(FormulaError::Syntax),
        }
        if tokens.len() > MAX_TOKENS {
            return Err(FormulaError::Syntax);
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn bump(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        if token.is_some() {
            self.at += 1;
        }
        token
    }

    fn comparison(&mut self) -> Result<Expr, FormulaError> {
        let mut left = self.additive()?;
        loop {
            let op = match self.peek() {
                Some(Token::Op(op @ (Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge))) => *op,
                _ => break,
            };
            self.at += 1;
            let right = self.additive()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn additive(&mut self) -> Result<Expr, FormulaError> {
        let mut left = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                Some(Token::Op(Op::Add)) => Op::Add,
                Some(Token::Op(Op::Sub)) => Op::Sub,
                _ => break,
            };
            self.at += 1;
            let right = self.multiplicative()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn multiplicative(&mut self) -> Result<Expr, FormulaError> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Token::Op(Op::Mul)) => Op::Mul,
                Some(Token::Op(Op::Div)) => Op::Div,
                Some(Token::Op(Op::Mod)) => Op::Mod,
                _ => break,
            };
            self.at += 1;
            let right = self.unary()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, FormulaError> {
        if self.peek() == Some(&Token::Op(Op::Sub)) {
            self.at += 1;
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(FormulaError::Syntax);
            }
            let inner = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Neg(Box::new(inner)));
        }
        if self.peek() == Some(&Token::Op(Op::Add)) {
            self.at += 1;
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Result<Expr, FormulaError> {
        let base = self.primary()?;
        if self.peek() == Some(&Token::Op(Op::Pow)) {
            self.at += 1;
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(FormulaError::Syntax);
            }
            // Through unary: right-associative, and 2^-1 reads.
            let exponent = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Bin(Op::Pow, Box::new(base), Box::new(exponent)));
        }
        Ok(base)
    }

    fn primary(&mut self) -> Result<Expr, FormulaError> {
        match self.bump() {
            Some(Token::Num(value)) => Ok(Expr::Num(value)),
            Some(Token::Open) => {
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(FormulaError::Syntax);
                }
                let inner = self.comparison()?;
                self.depth -= 1;
                if self.bump() != Some(Token::Close) {
                    return Err(FormulaError::Syntax);
                }
                Ok(inner)
            }
            Some(Token::Name(name)) => {
                if self.peek() == Some(&Token::Open) {
                    self.at += 1;
                    let mut args = Vec::new();
                    if self.peek() != Some(&Token::Close) {
                        loop {
                            self.depth += 1;
                            if self.depth > MAX_DEPTH {
                                return Err(FormulaError::Syntax);
                            }
                            args.push(self.comparison()?);
                            self.depth -= 1;
                            if self.peek() == Some(&Token::Comma) {
                                self.at += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    if self.bump() != Some(Token::Close) {
                        return Err(FormulaError::Syntax);
                    }
                    Ok(Expr::Call(name, args))
                } else {
                    Ok(Expr::Name(name))
                }
            }
            _ => Err(FormulaError::Syntax),
        }
    }
}

fn eval(expr: &Expr, lookup: &dyn Fn(&str) -> Option<f64>) -> Result<f64, FormulaError> {
    match expr {
        Expr::Num(value) => Ok(*value),
        Expr::Name(name) => lookup(name).ok_or_else(|| FormulaError::UnknownName(name.clone())),
        Expr::Neg(inner) => Ok(-eval(inner, lookup)?),
        Expr::Bin(op, left, right) => {
            let a = eval(left, lookup)?;
            let b = eval(right, lookup)?;
            let value = match op {
                Op::Add => a + b,
                Op::Sub => a - b,
                Op::Mul => a * b,
                Op::Div => {
                    if b == 0.0 {
                        return Err(FormulaError::DivisionByZero);
                    }
                    a / b
                }
                Op::Mod => {
                    if b == 0.0 {
                        return Err(FormulaError::DivisionByZero);
                    }
                    a % b
                }
                Op::Pow => a.powf(b),
                Op::Eq => {
                    return Ok(if a == b { 1.0 } else { 0.0 });
                }
                Op::Ne => {
                    return Ok(if a != b { 1.0 } else { 0.0 });
                }
                Op::Lt => {
                    return Ok(if a < b { 1.0 } else { 0.0 });
                }
                Op::Le => {
                    return Ok(if a <= b { 1.0 } else { 0.0 });
                }
                Op::Gt => {
                    return Ok(if a > b { 1.0 } else { 0.0 });
                }
                Op::Ge => {
                    return Ok(if a >= b { 1.0 } else { 0.0 });
                }
            };
            if value.is_finite() {
                Ok(value)
            } else {
                Err(FormulaError::OutOfRange)
            }
        }
        Expr::Call(name, args) => call(name, args, lookup),
    }
}

fn call(
    name: &str,
    args: &[Expr],
    lookup: &dyn Fn(&str) -> Option<f64>,
) -> Result<f64, FormulaError> {
    let lower = name.to_ascii_lowercase();
    let value = |index: usize| -> Result<f64, FormulaError> { eval(&args[index], lookup) };
    let arity = |counts: &[usize]| -> Result<(), FormulaError> {
        if counts.contains(&args.len()) {
            Ok(())
        } else {
            Err(FormulaError::WrongArguments(name.to_string()))
        }
    };
    let result = match lower.as_str() {
        // Only the branch taken is worked out, so if(1, x, 1/0) is safe.
        "if" => {
            arity(&[3])?;
            if value(0)? != 0.0 {
                value(1)?
            } else {
                value(2)?
            }
        }
        "min" | "max" => {
            if args.is_empty() {
                return Err(FormulaError::WrongArguments(name.to_string()));
            }
            let mut best = value(0)?;
            for index in 1..args.len() {
                let next = value(index)?;
                best = if lower == "min" {
                    best.min(next)
                } else {
                    best.max(next)
                };
            }
            best
        }
        "round" => {
            arity(&[1, 2])?;
            let places = if args.len() == 2 {
                value(1)?.round().clamp(-6.0, 6.0) as i32
            } else {
                0
            };
            let scale = 10f64.powi(places);
            (value(0)? * scale).round() / scale
        }
        "abs" => {
            arity(&[1])?;
            value(0)?.abs()
        }
        "sqrt" => {
            arity(&[1])?;
            let input = value(0)?;
            if input < 0.0 {
                return Err(FormulaError::OutOfRange);
            }
            input.sqrt()
        }
        _ => return Err(FormulaError::UnknownFunction(name.to_string())),
    };
    if result.is_finite() {
        Ok(result)
    } else {
        Err(FormulaError::OutOfRange)
    }
}

fn error_text(error: &FormulaError) -> String {
    match error {
        FormulaError::Syntax | FormulaError::WrongArguments(_) => {
            dragent_i18n::translate("viewer.cards.calc.syntax", "Check this formula")
        }
        FormulaError::UnknownName(name) => dragent_i18n::translate_fmt(
            "viewer.cards.calc.unknown-name",
            "Unknown input: {name}",
            &[("name", name)],
        ),
        FormulaError::UnknownFunction(name) => dragent_i18n::translate_fmt(
            "viewer.cards.calc.unknown-function",
            "Unknown function: {name}",
            &[("name", name)],
        ),
        FormulaError::DivisionByZero => {
            dragent_i18n::translate("viewer.cards.calc.division-by-zero", "Division by zero")
        }
        FormulaError::OutOfRange => {
            dragent_i18n::translate("viewer.cards.calc.out-of-range", "Result is out of range")
        }
    }
}

/// A result value as shown: the block's decimals when given (grouped),
/// otherwise the plain trimmed form; prefix and suffix wrap it.
pub(crate) fn format_result(value: f64, result: &CalcResult) -> String {
    let number = match result.decimals {
        Some(places) => grouped(value, places as usize),
        None => super::spec::display_number(value),
    };
    format!("{}{}{}", result.prefix, number, result.suffix)
}

/// `value` with exactly `places` decimals and thousands grouped.
fn grouped(value: f64, places: usize) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if !value.is_finite() {
        return "—".to_string();
    }
    let raw = format!("{:.*}", places, value);
    let (sign, rest) = match raw.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", raw.as_str()),
    };
    let (whole, fraction) = match rest.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (rest, None),
    };
    let mut grouped_whole = String::new();
    for (index, ch) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped_whole.push(',');
        }
        grouped_whole.push(ch);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped_whole}.{fraction}"),
        None => format!("{sign}{grouped_whole}"),
    }
}

/// Places a slider step needs when shown: 1 for 0.5, 0 for whole steps.
fn step_places(step: f64) -> usize {
    for places in 0..=6 {
        let scaled = step * 10f64.powi(places as i32);
        if (scaled - scaled.round()).abs() < 1e-9 {
            return places;
        }
    }
    6
}

// ── The slider ────────────────────────────────────────────────────────────────

struct Slider {
    cell: Rc<Cell<f64>>,
    min: f64,
    max: f64,
    step: f64,
    theme: Theme,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Slider {
    fn set_from_x(&self, x: f32) -> bool {
        let (Some(origin), Some(size)) = (self.origin, self.size) else {
            return false;
        };
        let width = size.x();
        if width <= 16.0 {
            return false;
        }
        let fraction = ((x - origin.x() - 8.0) / (width - 16.0)).clamp(0.0, 1.0) as f64;
        let value = snap(
            self.min + fraction * (self.max - self.min),
            self.min,
            self.step,
            self.max,
        );
        if value == self.cell.get() {
            return false;
        }
        self.cell.set(value);
        true
    }
}

impl Element for Slider {
    fn layout(
        &mut self,
        constraint: warpui::elements::SizeConstraint,
        _ctx: &mut LayoutContext,
        _app: &AppContext,
    ) -> Vector2F {
        let width = if constraint.max.x().is_finite() && constraint.max.x() > 0.0 {
            constraint.max.x()
        } else {
            200.0
        };
        let size = vec2f(width, 20.0);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, _ctx: &mut AfterLayoutContext, _app: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, _app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let Some(size) = self.size else {
            return;
        };
        let width = size.x();
        let center_y = origin.y() + 10.0;
        let fraction =
            ((self.cell.get() - self.min) / (self.max - self.min)).clamp(0.0, 1.0) as f32;
        let knob_x = origin.x() + 8.0 + fraction * (width - 16.0);
        ctx.scene
            .draw_rect_with_hit_recording(RectF::new(
                vec2f(origin.x() + 8.0, center_y - 2.0),
                vec2f((width - 16.0).max(0.0), 4.0),
            ))
            .with_background(self.theme.slider_track())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)));
        if fraction > 0.0 {
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    vec2f(origin.x() + 8.0, center_y - 2.0),
                    vec2f(((width - 16.0) * fraction).max(0.0), 4.0),
                ))
                .with_background(self.theme.accent)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)));
        }
        ctx.scene
            .draw_rect_with_hit_recording(RectF::new(
                vec2f(knob_x - 7.0, center_y - 7.0),
                vec2f(14.0, 14.0),
            ))
            .with_background(self.theme.control_knob())
            .with_border(Border::all(1.0).with_border_color(self.theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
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
            Event::LeftMouseDown { position, .. } | Event::LeftMouseDragged { position, .. } => {
                *position
            }
            _ => return false,
        };
        if self.set_from_x(position.x()) {
            ctx.notify();
        }
        true
    }
}

fn slider(
    key: &str,
    cell: Rc<Cell<f64>>,
    min: f64,
    max: f64,
    step: f64,
    theme: Theme,
) -> Box<dyn Element> {
    let track = Slider {
        cell,
        min,
        max,
        step,
        theme,
        size: None,
        origin: None,
    }
    .finish();
    Hoverable::new(mouse_handle(&format!("{key}:slider")), move |_| track)
        .with_cursor(Cursor::PointingHand)
        .finish()
}

fn step_button(
    key: &str,
    label: &str,
    cell: Rc<Cell<f64>>,
    delta: f64,
    min: f64,
    max: f64,
    step: f64,
    theme: Theme,
    font: FamilyId,
) -> Box<dyn Element> {
    header_button(
        key,
        label.to_string(),
        false,
        theme,
        font,
        move |event_ctx: &mut EventContext| {
            let next = snap(cell.get() + delta, min, step, max);
            cell.set(next);
            event_ctx.notify();
        },
    )
}

fn select_pill(
    key: &str,
    label: &str,
    selected: bool,
    value: f64,
    cell: Rc<Cell<f64>>,
    theme: Theme,
    font: FamilyId,
) -> Box<dyn Element> {
    let background = if selected {
        theme.accent_bg()
    } else {
        ColorU::new(0, 0, 0, 0)
    };
    let border = if selected {
        theme.accent
    } else {
        theme.outline()
    };
    let pill = Container::new(
        Text::new(label.to_string(), font, crate::theme::type_scale::small())
            .with_color(if selected {
                theme.main_text()
            } else {
                theme.sub_text()
            })
            .with_style(Properties {
                weight: if selected {
                    Weight::Semibold
                } else {
                    Weight::Normal
                },
                ..Default::default()
            })
            .finish(),
    )
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(4.0)
    .with_padding_bottom(4.0)
    .with_background_color(background)
    .with_border(Border::all(1.0).with_border_color(border))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
    .finish();
    Hoverable::new(mouse_handle(key), move |_| pill)
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx: &mut EventContext, _, _| {
            cell.set(value);
            event_ctx.notify();
        })
        .finish()
}

// ── Drawing the block ─────────────────────────────────────────────────────────

pub(crate) fn render_calculator(
    title: Option<&str>,
    inputs: &[CalcInput],
    results: &[CalcResult],
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(10.0);

    let mut cells: Vec<Rc<Cell<f64>>> = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let cell = value_cell(&format!("{key}/calc/{}", input.name), input.default);
        let label_el = super::inline_el(
            &input.label,
            crate::theme::type_scale::small(),
            Weight::Semibold,
            theme.main_text(),
            theme,
            style,
        );
        let mut block = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(4.0);
        match &input.kind {
            CalcInputKind::Number { min, max, step } => {
                let value_text = grouped(cell.get(), step_places(*step));
                let head = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(8.0)
                    .with_child(label_el)
                    .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                    .with_child(
                        Text::new(
                            value_text,
                            style.body_font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.main_text())
                        .with_style(Properties {
                            weight: Weight::Semibold,
                            ..Default::default()
                        })
                        .finish(),
                    )
                    .finish();
                block = block.with_child(head);
                let row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(4.0)
                    .with_child(step_button(
                        &format!("{key}/calc/{}:minus", input.name),
                        "−",
                        cell.clone(),
                        -*step,
                        *min,
                        *max,
                        *step,
                        theme,
                        style.body_font,
                    ))
                    .with_child(
                        Expanded::new(
                            1.0,
                            slider(
                                &format!("{key}/calc/{}", input.name),
                                cell.clone(),
                                *min,
                                *max,
                                *step,
                                theme,
                            ),
                        )
                        .finish(),
                    )
                    .with_child(step_button(
                        &format!("{key}/calc/{}:plus", input.name),
                        "+",
                        cell.clone(),
                        *step,
                        *min,
                        *max,
                        *step,
                        theme,
                        style.body_font,
                    ))
                    .finish();
                block = block.with_child(row);
                let _ = index;
            }
            CalcInputKind::Select { options } => {
                let head = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(8.0)
                    .with_child(label_el)
                    .finish();
                block = block.with_child(head);
                // At most three pills a row, so a narrow reply never squeezes.
                for chunk in options.chunks(3) {
                    let mut row = Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0);
                    for (label, value) in chunk {
                        row = row.with_child(select_pill(
                            &format!("{key}/calc/{}/opt:{label}", input.name),
                            label,
                            cell.get() == *value,
                            *value,
                            cell.clone(),
                            theme,
                            style.body_font,
                        ));
                    }
                    block = block.with_child(row.finish());
                }
            }
        }
        cells.push(cell);
        column = column.with_child(block.finish());
    }

    let values: HashMap<String, f64> = inputs
        .iter()
        .zip(cells.iter())
        .map(|(input, cell)| (input.name.clone(), cell.get()))
        .collect();
    for result in results {
        let label_el = super::inline_el(
            &result.label,
            crate::theme::type_scale::small(),
            Weight::Normal,
            theme.sub_text(),
            theme,
            style,
        );
        let right: Box<dyn Element> =
            match evaluate(&result.formula, &|name| values.get(name).copied()) {
                Ok(value) => Text::new(
                    format_result(value, result),
                    style.body_font,
                    crate::theme::type_scale::large(),
                )
                .with_color(theme.main_text())
                .with_style(Properties {
                    weight: Weight::Semibold,
                    ..Default::default()
                })
                .finish(),
                Err(error) => Text::new(
                    error_text(&error),
                    style.body_font,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.ui_red())
                .finish(),
            };
        column = column.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(10.0)
                    .with_child(Expanded::new(1.0, label_el).finish())
                    .with_child(ConstrainedBox::new(right).with_max_width(240.0).finish())
                    .finish(),
            )
            .with_padding_top(7.0)
            .with_border(Border::top(1.0).with_border_color(theme.outline()))
            .finish(),
        );
    }

    super::card_shell(title, column.finish(), theme, style)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(formula: &str) -> Result<f64, FormulaError> {
        let values: HashMap<String, f64> =
            [("amount".to_string(), 1200.0), ("months".to_string(), 12.0)].into();
        evaluate(formula, &|name| values.get(name).copied())
    }

    #[test]
    fn formulas_follow_the_usual_precedence() {
        assert_eq!(run("2 + 3 * 4").unwrap(), 14.0);
        assert_eq!(run("(2 + 3) * 4").unwrap(), 20.0);
        assert_eq!(run("2 ^ 3 ^ 2").unwrap(), 512.0);
        assert_eq!(run("2 ^ -1").unwrap(), 0.5);
        assert_eq!(run("-3 + 5").unwrap(), 2.0);
        assert_eq!(run("17 % 5").unwrap(), 2.0);
        assert_eq!(run("amount / months").unwrap(), 100.0);
        assert_eq!(run("1.5e3").unwrap(), 1500.0);
    }

    #[test]
    fn comparisons_read_as_one_or_zero_and_if_picks_a_branch() {
        assert_eq!(run("3 > 2").unwrap(), 1.0);
        assert_eq!(run("3 == 4").unwrap(), 0.0);
        assert_eq!(run("if(amount > 1000, 1, 2)").unwrap(), 1.0);
        // The untaken branch is never worked out.
        assert_eq!(run("if(1, 5, 1 / 0)").unwrap(), 5.0);
        assert_eq!(run("if(0, 1 / 0, 7)").unwrap(), 7.0);
    }

    #[test]
    fn the_named_functions_work() {
        assert_eq!(run("min(3, 1, 2)").unwrap(), 1.0);
        assert_eq!(run("max(3, 1, 2)").unwrap(), 3.0);
        assert_eq!(run("round(2.567, 2)").unwrap(), 2.57);
        assert_eq!(run("round(2.5)").unwrap(), 3.0);
        assert_eq!(run("abs(-4)").unwrap(), 4.0);
        assert_eq!(run("sqrt(16)").unwrap(), 4.0);
        assert_eq!(run("MAX(amount, 9)").unwrap(), 1200.0);
    }

    #[test]
    fn bad_formulas_say_why() {
        assert_eq!(run("1 / 0"), Err(FormulaError::DivisionByZero));
        assert_eq!(run("5 % 0"), Err(FormulaError::DivisionByZero));
        assert_eq!(
            run("nope + 1"),
            Err(FormulaError::UnknownName("nope".to_string()))
        );
        assert_eq!(
            run("shout(1)"),
            Err(FormulaError::UnknownFunction("shout".to_string()))
        );
        assert_eq!(run("sqrt(-1)"), Err(FormulaError::OutOfRange));
        assert_eq!(run("2 +"), Err(FormulaError::Syntax));
        assert_eq!(run("(2"), Err(FormulaError::Syntax));
        assert_eq!(run(""), Err(FormulaError::Syntax));
    }

    #[test]
    fn results_format_with_groups_prefix_and_suffix() {
        let result = CalcResult {
            label: "Each month".to_string(),
            formula: "amount / months".to_string(),
            prefix: "$".to_string(),
            suffix: " /mo".to_string(),
            decimals: Some(2),
        };
        assert_eq!(format_result(100.0, &result), "$100.00 /mo");
        assert_eq!(format_result(12345.678, &result), "$12,345.68 /mo");
        let plain = CalcResult {
            decimals: None,
            ..result.clone()
        };
        assert_eq!(format_result(1200.5, &plain), "$1,200.5 /mo");
    }

    #[test]
    fn a_kept_value_survives_a_redraw_with_a_new_default() {
        let first = value_cell("test:key", 5.0);
        first.set(9.0);
        let again = value_cell("test:key", 1.0);
        assert_eq!(again.get(), 9.0);
    }
}
