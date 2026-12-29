//! Maths in replies: a small LaTeX reader producing a node tree, cached by
//! source so a streaming reply does not re-read finished formulas on every
//! redraw. Anything it cannot read is `Err` here and drawn as its source.
//!
//! Also rewrites `\(...\)` and `\[...\]` to the dollar forms the Markdown
//! parser understands (outside code spans and fences), leaving `$...$` maths
//! and prices such as "$5 and $10" to the parser's own rules.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use crate::terminal::render::markdown_math_symbols::{big_op_glyph, double_struck, fraktur, script_capital, symbol};

/// How a run of math text is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextStyle {
    Normal,
    Bold,
    Italic,
    Upright,
}

/// Accent or rule over/under a body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Accent {
    Combining(char),
    Over,
    Under,
}

/// How a matrix environment is framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MatrixKind {
    Plain,
    Paren,
    Bracket,
    Brace,
    Abs,
    Norm,
    Cases,
}

/// One piece of a formula.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Node {
    Text(String, TextStyle),
    Row(Vec<Node>),
    Frac(Box<Node>, Box<Node>),
    Sqrt {
        index: Option<Box<Node>>,
        body: Box<Node>,
    },
    Script {
        base: Box<Node>,
        sup: Option<Box<Node>>,
        sub: Option<Box<Node>>,
    },
    BigOp {
        glyph: char,
        lower: Option<Box<Node>>,
        upper: Option<Box<Node>>,
        side: bool,
    },
    Func(String, Option<Box<Node>>),
    Accent {
        mark: Accent,
        body: Box<Node>,
    },
    Bracket {
        open: Option<char>,
        close: Option<char>,
        scale: f32,
        body: Box<Node>,
    },
    Matrix {
        kind: MatrixKind,
        rows: Vec<Vec<Node>>,
    },
    Aligned(Vec<Vec<Node>>),
    OverSet {
        over: bool,
        over_node: Box<Node>,
        body: Box<Node>,
    },
    Boxed(Box<Node>),
}

const MAX_LEN: usize = 8192;
const MAX_DEPTH: usize = 24;
const MAX_NODES: usize = 4000;

/// Parse `latex` into a tree, or `Err(())` when it cannot be read.
pub(crate) fn parse(latex: &str) -> Result<Node, ()> {
    if latex.len() > MAX_LEN || latex.trim().is_empty() {
        return Err(());
    }
    let mut parser = Parser {
        chars: latex.chars().collect(),
        pos: 0,
        depth: 0,
        atoms: 0,
    };
    let nodes = parser.parse_expr(&[], &[])?;
    parser.skip_ws();
    if parser.pos != parser.chars.len() {
        return Err(());
    }
    Ok(match nodes.len() {
        0 => return Err(()),
        1 => nodes.into_iter().next().unwrap(),
        _ => Node::Row(nodes),
    })
}

type ParseCache = Mutex<HashMap<(u64, usize), Arc<Node>>>;

fn parse_cache() -> &'static ParseCache {
    static CACHE: std::sync::OnceLock<ParseCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The cached tree for `latex`, parsed once. `None` means unreadable: the
/// caller shows the source instead.
pub(crate) fn cached_parse(latex: &str) -> Option<Arc<Node>> {
    if latex.len() > MAX_LEN {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    latex.hash(&mut hasher);
    let key = (hasher.finish(), latex.len());
    if let Ok(cache) = parse_cache().lock() {
        if let Some(node) = cache.get(&key) {
            return Some(node.clone());
        }
    }
    let node = Arc::new(parse(latex).ok()?);
    if let Ok(mut cache) = parse_cache().lock() {
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, node.clone());
    }
    Some(node)
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
    atoms: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }

    /// The letters of the command at the cursor (`\frac` → `frac`), without
    /// consuming. `None` for an escaped single character.
    fn command_name(&self) -> Option<String> {
        if self.peek() != Some('\\') {
            return None;
        }
        let mut name = String::new();
        let mut i = self.pos + 1;
        while let Some(&c) = self.chars.get(i) {
            if c.is_ascii_alphabetic() {
                name.push(c);
                i += 1;
            } else {
                break;
            }
        }
        (!name.is_empty()).then_some(name)
    }

    fn count_atom(&mut self) -> Result<(), ()> {
        self.atoms += 1;
        if self.atoms > MAX_NODES {
            return Err(());
        }
        Ok(())
    }

    /// A run of adjacent pieces until a stop character or stop command.
    fn parse_expr(&mut self, stops: &[char], stop_cmds: &[&str]) -> Result<Vec<Node>, ()> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut run = String::new();
        loop {
            let Some(c) = self.peek() else { break };
            if stops.contains(&c) {
                break;
            }
            if c == '\\' {
                if let Some(name) = self.command_name() {
                    if stop_cmds.contains(&name.as_str()) {
                        break;
                    }
                    if name == "left" {
                        self.flush(&mut run, &mut nodes);
                        let bracket = self.parse_bracketed(stops)?;
                        self.attach_scripts(&mut nodes, bracket)?;
                        continue;
                    }
                }
            }
            match c {
                c if c.is_whitespace() => {
                    self.flush(&mut run, &mut nodes);
                    self.pos += 1;
                }
                '{' => {
                    self.flush(&mut run, &mut nodes);
                    self.pos += 1;
                    self.depth += 1;
                    if self.depth > MAX_DEPTH {
                        return Err(());
                    }
                    let inner = self.parse_expr(&['}'], &[])?;
                    self.depth -= 1;
                    if self.bump() != Some('}') {
                        return Err(());
                    }
                    let node = Self::join(inner);
                    self.attach_scripts(&mut nodes, node)?;
                }
                '}' | '&' => break,
                '\\' => {
                    self.flush(&mut run, &mut nodes);
                    let node = self.parse_command_atom()?;
                    self.attach_scripts(&mut nodes, node)?;
                }
                '^' | '_' => {
                    // Scripts bind to the run just read (`x^2`, `abc_1`).
                    self.flush(&mut run, &mut nodes);
                    let base = nodes.pop().ok_or(())?;
                    let is_sup = c == '^';
                    self.pos += 1;
                    let arg = self.parse_arg()?;
                    let scripted = Self::with_script(base, is_sup, arg);
                    self.attach_scripts(&mut nodes, scripted)?;
                }
                _ => {
                    run.push(c);
                    self.pos += 1;
                }
            }
        }
        self.flush(&mut run, &mut nodes);
        Ok(nodes)
    }

    fn flush(&mut self, run: &mut String, nodes: &mut Vec<Node>) {
        if !run.is_empty() {
            nodes.push(Node::Text(std::mem::take(run), TextStyle::Normal));
        }
    }

    fn join(nodes: Vec<Node>) -> Node {
        match nodes.len() {
            0 => Node::Row(Vec::new()),
            1 => nodes.into_iter().next().unwrap(),
            _ => Node::Row(nodes),
        }
    }

    /// Scripts and primes following `node`, folded into it.
    fn attach_scripts(&mut self, nodes: &mut Vec<Node>, mut node: Node) -> Result<(), ()> {
        loop {
            self.skip_ws();
            match self.peek() {
                Some('^') | Some('_') => {
                    let is_sup = self.bump() == Some('^');
                    let arg = self.parse_arg()?;
                    node = Self::with_script(node, is_sup, arg);
                }
                Some('\'') => {
                    let mut primes = String::new();
                    while self.peek() == Some('\'') {
                        self.pos += 1;
                        primes.push('′');
                    }
                    node = Self::with_script(node, true, Node::Text(primes, TextStyle::Normal));
                }
                _ => break,
            }
        }
        nodes.push(node);
        Ok(())
    }

    fn with_script(node: Node, is_sup: bool, arg: Node) -> Node {
        // Big operators take their scripts as limits, and a script may gain
        // its missing half; anything else wraps in a fresh script pair.
        let node = match node {
            Node::BigOp {
                glyph,
                lower,
                upper,
                side,
            } => {
                if is_sup && upper.is_none() {
                    return Node::BigOp {
                        glyph,
                        lower,
                        upper: Some(Box::new(arg)),
                        side,
                    };
                }
                if !is_sup && lower.is_none() {
                    return Node::BigOp {
                        glyph,
                        lower: Some(Box::new(arg)),
                        upper,
                        side,
                    };
                }
                Node::BigOp {
                    glyph,
                    lower,
                    upper,
                    side,
                }
            }
            Node::Script { base, sup, sub } => {
                if is_sup && sup.is_none() {
                    return Node::Script {
                        base,
                        sup: Some(Box::new(arg)),
                        sub,
                    };
                }
                if !is_sup && sub.is_none() {
                    return Node::Script {
                        base,
                        sup,
                        sub: Some(Box::new(arg)),
                    };
                }
                Node::Script { base, sup, sub }
            }
            other => other,
        };
        if is_sup {
            Node::Script {
                base: Box::new(node),
                sup: Some(Box::new(arg)),
                sub: None,
            }
        } else {
            Node::Script {
                base: Box::new(node),
                sup: None,
                sub: Some(Box::new(arg)),
            }
        }
    }

    /// One argument: a braced group, a command, or a single character.
    fn parse_arg(&mut self) -> Result<Node, ()> {
        self.skip_ws();
        self.count_atom()?;
        match self.peek() {
            Some('{') => {
                self.pos += 1;
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(());
                }
                let inner = self.parse_expr(&['}'], &[])?;
                self.depth -= 1;
                if self.bump() != Some('}') {
                    return Err(());
                }
                Ok(Self::join(inner))
            }
            Some('\\') => {
                if self.command_name().as_deref() == Some("left") {
                    return self.parse_bracketed(&[]);
                }
                self.parse_command_atom()
            }
            Some(c) if !matches!(c, '}' | '^' | '_' | '&') => {
                self.pos += 1;
                // A command's single-character argument may be a run's start;
                // scripts attach to this one character only.
                Ok(Node::Text(c.to_string(), TextStyle::Normal))
            }
            _ => Err(()),
        }
    }

    /// `\left<delim> ... \right<delim>`; the cursor is on the backslash.
    fn parse_bracketed(&mut self, stops: &[char]) -> Result<Node, ()> {
        self.count_atom()?;
        self.take_name("left")?;
        self.bracket_body(stops)
    }

    /// The rest of a bracketed group once `\left` is consumed.
    fn bracket_body(&mut self, stops: &[char]) -> Result<Node, ()> {
        let open = self.parse_delim()?;
        let body_nodes = self.parse_expr(stops, &["right"])?;
        if self.command_name().as_deref() != Some("right") {
            return Err(());
        }
        self.take_name("right")?;
        let close = self.parse_delim()?;
        let body = Self::join(body_nodes);
        let units = height_units(&body);
        let scale = if units > 2.6 {
            2.9
        } else if units > 1.9 {
            2.1
        } else if units > 1.15 {
            1.5
        } else {
            1.0
        };
        Ok(Node::Bracket {
            open,
            close,
            scale,
            body: Box::new(body),
        })
    }

    /// Consume the command at the cursor (which must be on its backslash).
    fn take_name(&mut self, want: &str) -> Result<(), ()> {
        let name = self.command_name().ok_or(())?;
        if name != want {
            return Err(());
        }
        self.pos += 1 + name.chars().count();
        Ok(())
    }

    /// A bracket delimiter after `\left`/`\right`, or after a size command.
    /// `.` means no bracket on that side.
    fn parse_delim(&mut self) -> Result<Option<char>, ()> {
        self.skip_ws();
        match self.bump() {
            Some('.') => Ok(None),
            Some(c @ ('(' | ')' | '[' | ']' | '{' | '}' | '|' | '/' | '<' | '>')) => Ok(Some(c)),
            Some('\\') => {
                if self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                    let mut name = String::new();
                    while let Some(c) = self.peek() {
                        if !c.is_ascii_alphabetic() {
                            break;
                        }
                        name.push(c);
                        self.pos += 1;
                    }
                    let ch = match name.as_str() {
                        "langle" => '⟨',
                        "rangle" => '⟩',
                        "lfloor" => '⌊',
                        "rfloor" => '⌋',
                        "lceil" => '⌈',
                        "rceil" => '⌉',
                        "vert" => '|',
                        "Vert" => '‖',
                        _ => return Err(()),
                    };
                    Ok(Some(ch))
                } else {
                    match self.bump() {
                        Some(c @ ('{' | '}' | '|')) => Ok(Some(c)),
                        _ => Err(()),
                    }
                }
            }
            _ => Err(()),
        }
    }

    /// Raw text of a braced argument, spaces kept (for `\text{...}`).
    fn parse_raw_arg(&mut self) -> Result<String, ()> {
        self.skip_ws();
        if self.bump() != Some('{') {
            return Err(());
        }
        let mut depth = 1usize;
        let mut raw = String::new();
        while let Some(c) = self.bump() {
            match c {
                '{' => {
                    depth += 1;
                    raw.push(c);
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(raw);
                    }
                    raw.push(c);
                }
                '\\' if matches!(self.peek(), Some('{') | Some('}') | Some('\\')) => {
                    raw.push(self.bump().unwrap());
                }
                _ => raw.push(c),
            }
        }
        Err(())
    }

    /// A command used as an atom, with its arguments consumed.
    fn parse_command_atom(&mut self) -> Result<Node, ()> {
        self.count_atom()?;
        let name = match self.command_name() {
            Some(name) => {
                self.pos += 1 + name.chars().count();
                name
            }
            None => {
                // An escaped single character: \{ \\ \, and friends.
                self.pos += 1; // backslash
                let c = self.bump().ok_or(())?;
                return Ok(match c {
                    '{' => Node::Text("{".into(), TextStyle::Normal),
                    '}' => Node::Text("}".into(), TextStyle::Normal),
                    '|' => Node::Text("‖".into(), TextStyle::Normal),
                    '&' => Node::Text("&".into(), TextStyle::Normal),
                    '%' => Node::Text("%".into(), TextStyle::Normal),
                    '$' => Node::Text("$".into(), TextStyle::Normal),
                    '#' => Node::Text("#".into(), TextStyle::Normal),
                    '_' => Node::Text("_".into(), TextStyle::Normal),
                    ',' => Node::Text("\u{2009}".into(), TextStyle::Normal),
                    ';' => Node::Text("\u{2003}".into(), TextStyle::Normal),
                    ':' => Node::Text("\u{2009}".into(), TextStyle::Normal),
                    '!' => Node::Text("\u{2009}".into(), TextStyle::Normal),
                    ' ' => Node::Text("\u{2003}".into(), TextStyle::Normal),
                    '\\' => Node::Text("\u{2003}".into(), TextStyle::Normal),
                    _ => return Err(()),
                });
            }
        };
        self.command_node(&name)
    }

    fn command_node(&mut self, name: &str) -> Result<Node, ()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(());
        }
        let result = self.command_node_inner(name);
        self.depth -= 1;
        result
    }

    fn command_node_inner(&mut self, name: &str) -> Result<Node, ()> {
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.parse_arg()?;
                let den = self.parse_arg()?;
                Ok(Node::Frac(Box::new(num), Box::new(den)))
            }
            "sqrt" => {
                self.skip_ws();
                let index = if self.peek() == Some('[') {
                    self.pos += 1;
                    let inner = self.parse_expr(&[']'], &[])?;
                    if self.bump() != Some(']') {
                        return Err(());
                    }
                    Some(Box::new(Self::join(inner)))
                } else {
                    None
                };
                let body = self.parse_arg()?;
                Ok(Node::Sqrt {
                    index,
                    body: Box::new(body),
                })
            }
            "sum" | "prod" | "coprod" | "bigcup" | "bigcap" | "bigoplus" | "bigotimes"
            | "bigodot" | "bigwedge" | "bigvee" => {
                let glyph = big_op_glyph(name).ok_or(())?;
                Ok(Node::BigOp {
                    glyph,
                    lower: None,
                    upper: None,
                    side: false,
                })
            }
            "int" | "oint" | "iint" | "iiint" => {
                let glyph = big_op_glyph(name).ok_or(())?;
                Ok(Node::BigOp {
                    glyph,
                    lower: None,
                    upper: None,
                    side: true,
                })
            }
            "sin" | "cos" | "tan" | "sec" | "csc" | "cot" | "sinh" | "cosh" | "tanh" | "coth"
            | "arcsin" | "arccos" | "arctan" | "log" | "ln" | "lg" | "exp" | "lim" | "liminf"
            | "limsup" | "min" | "max" | "sup" | "inf" | "det" | "dim" | "ker" | "hom" | "arg"
            | "deg" | "gcd" | "Pr" => {
                self.skip_ws();
                let arg = match self.peek() {
                    None | Some('^' | '_' | '}' | '&') => None,
                    Some(_) => Some(Box::new(self.parse_arg()?)),
                };
                Ok(Node::Func(name.to_string(), arg))
            }
            "bmod" => Ok(Node::Text("mod".into(), TextStyle::Upright)),
            "hat" => self.accent(Accent::Combining('\u{0302}')),
            "bar" => self.accent(Accent::Combining('\u{0304}')),
            "vec" => self.accent(Accent::Combining('\u{20D7}')),
            "dot" => self.accent(Accent::Combining('\u{0307}')),
            "ddot" => self.accent(Accent::Combining('\u{0308}')),
            "tilde" => self.accent(Accent::Combining('\u{0303}')),
            "check" => self.accent(Accent::Combining('\u{030C}')),
            "acute" => self.accent(Accent::Combining('\u{0301}')),
            "grave" => self.accent(Accent::Combining('\u{0300}')),
            "breve" => self.accent(Accent::Combining('\u{0306}')),
            "mathring" => self.accent(Accent::Combining('\u{030A}')),
            "overline" => self.accent(Accent::Over),
            "underline" => self.accent(Accent::Under),
            "boxed" => Ok(Node::Boxed(Box::new(self.parse_arg()?))),
            "overset" | "stackrel" => {
                let over = self.parse_arg()?;
                let body = self.parse_arg()?;
                Ok(Node::OverSet {
                    over: true,
                    over_node: Box::new(over),
                    body: Box::new(body),
                })
            }
            "underset" => {
                let over = self.parse_arg()?;
                let body = self.parse_arg()?;
                Ok(Node::OverSet {
                    over: false,
                    over_node: Box::new(over),
                    body: Box::new(body),
                })
            }
            "text" | "textrm" | "mbox" | "operatorname" => {
                let raw = self.parse_raw_arg()?;
                Ok(Node::Text(raw, TextStyle::Upright))
            }
            "textbf" => {
                let raw = self.parse_raw_arg()?;
                Ok(Node::Text(raw, TextStyle::Bold))
            }
            "textit" => {
                let raw = self.parse_raw_arg()?;
                Ok(Node::Text(raw, TextStyle::Italic))
            }
            "mathbf" => {
                let arg = self.parse_arg()?;
                Ok(restyled(arg, TextStyle::Bold))
            }
            "mathrm" | "mathsf" | "mathtt" => {
                let arg = self.parse_arg()?;
                Ok(restyled(arg, TextStyle::Upright))
            }
            "mathit" => {
                let arg = self.parse_arg()?;
                Ok(restyled(arg, TextStyle::Italic))
            }
            "mathbb" => {
                let arg = self.parse_arg()?;
                Ok(mapped(arg, double_struck_or))
            }
            "mathcal" => {
                let arg = self.parse_arg()?;
                Ok(mapped(arg, script_or))
            }
            "mathfrak" => {
                let arg = self.parse_arg()?;
                Ok(mapped(arg, fraktur_or))
            }
            "mathscr" => {
                let arg = self.parse_arg()?;
                Ok(mapped(arg, script_or))
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl"
            | "biggr" | "Biggl" | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                let scale = match name {
                    "big" | "bigl" | "bigr" | "bigm" => 1.5,
                    "Big" | "Bigl" | "Bigr" | "Bigm" => 2.1,
                    "bigg" | "biggl" | "biggr" | "biggm" => 2.9,
                    _ => 3.7,
                };
                let delim = self.parse_delim()?;
                Ok(Node::Bracket {
                    open: delim,
                    close: None,
                    scale,
                    body: Box::new(Node::Row(vec![])),
                })
            }
            "begin" => self.environment(),
            "quad" => Ok(Node::Text("\u{2003}\u{2003}".into(), TextStyle::Normal)),
            "qquad" => Ok(Node::Text(
                "\u{2003}\u{2003}\u{2003}\u{2003}".into(),
                TextStyle::Normal,
            )),
            "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" | "limits"
            | "nolimits" => Ok(Node::Row(Vec::new())),
            "color" => {
                let _ = self.parse_raw_arg()?;
                self.parse_arg()
            }
            "phantom" | "hphantom" | "vphantom" => {
                let _ = self.parse_arg()?;
                Ok(Node::Row(Vec::new()))
            }
            "left" => self.bracket_body(&[]),
            "right" => Err(()),
            _ => match symbol(name) {
                Some(ch) => Ok(Node::Text(ch.to_string(), TextStyle::Normal)),
                None => Err(()),
            },
        }
    }

    fn accent(&mut self, mark: Accent) -> Result<Node, ()> {
        let body = self.parse_arg()?;
        Ok(Node::Accent {
            mark,
            body: Box::new(body),
        })
    }

    /// `\begin{env} ... \end{env}`: the body is collected raw, split into
    /// rows and cells at brace depth zero, then each cell is read on its own.
    fn environment(&mut self) -> Result<Node, ()> {
        let env = self.parse_raw_arg()?;
        let mut body = self.collect_env_body(&env)?;
        if env == "array" {
            // An optional `[pos]` and the column spec `{cc}` come first.
            body = strip_array_head(&body).ok_or(())?;
        }
        if matches!(env.as_str(), "equation" | "equation*" | "displaymath") {
            return Ok(Self::join(parse_pieces(&body)?));
        }
        let rows_raw = split_rows(&body);
        let kind = match env.as_str() {
            "matrix" | "smallmatrix" | "array" => Some(MatrixKind::Plain),
            "pmatrix" => Some(MatrixKind::Paren),
            "bmatrix" => Some(MatrixKind::Bracket),
            "Bmatrix" => Some(MatrixKind::Brace),
            "vmatrix" => Some(MatrixKind::Abs),
            "Vmatrix" => Some(MatrixKind::Norm),
            "cases" | "dcases" => Some(MatrixKind::Cases),
            _ => None,
        };
        let mut rows: Vec<Vec<Node>> = Vec::new();
        for row_raw in &rows_raw {
            let cells = split_cells(row_raw);
            let mut row = Vec::new();
            for cell in &cells {
                let cell = cell.trim();
                if cell.is_empty() {
                    row.push(Node::Row(Vec::new()));
                } else {
                    row.push(parse(cell)?);
                }
            }
            if !row.is_empty() {
                rows.push(row);
            }
        }
        Ok(match kind {
            Some(kind) => Node::Matrix { kind, rows },
            None if matches!(
                env.as_str(),
                "aligned" | "align" | "alignat" | "split" | "gathered"
            ) =>
            {
                Node::Aligned(rows)
            }
            None => return Err(()),
        })
    }

    fn collect_env_body(&mut self, env: &str) -> Result<String, ()> {
        let begin = format!("\\begin{{{env}}}");
        let end = format!("\\end{{{env}}}");
        let rest: String = self.chars[self.pos..].iter().collect();
        let mut body = String::new();
        let mut depth = 1usize;
        let mut i = 0usize;
        let bytes: Vec<char> = rest.chars().collect();
        while i < bytes.len() {
            if rest_at(&bytes, i, &begin) {
                depth += 1;
                body.extend(&bytes[i..i + begin.chars().count()]);
                i += begin.chars().count();
            } else if rest_at(&bytes, i, &end) {
                depth -= 1;
                if depth == 0 {
                    self.pos += body.chars().count() + end.chars().count();
                    return Ok(body);
                }
                body.extend(&bytes[i..i + end.chars().count()]);
                i += end.chars().count();
            } else {
                body.push(bytes[i]);
                i += 1;
            }
        }
        Err(())
    }
}

fn rest_at(chars: &[char], at: usize, pat: &str) -> bool {
    pat.chars()
        .enumerate()
        .all(|(n, c)| chars.get(at + n) == Some(&c))
}

/// Rows of an environment body, split on `\\` at brace depth zero.
fn split_rows(body: &str) -> Vec<String> {
    split_top(body, true)
}

/// Cells of one row, split on `&` at brace depth zero.
fn split_cells(row: &str) -> Vec<String> {
    split_top(row, false)
}

fn split_top(text: &str, rows: bool) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0i32;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if rows && depth == 0 && chars.peek() == Some(&'\\') {
                    chars.next();
                    parts.push(String::new());
                } else {
                    parts.last_mut().unwrap().push(c);
                    if let Some(next) = chars.next() {
                        parts.last_mut().unwrap().push(next);
                    }
                }
            }
            '{' => {
                depth += 1;
                parts.last_mut().unwrap().push(c);
            }
            '}' => {
                depth -= 1;
                parts.last_mut().unwrap().push(c);
            }
            '&' if !rows && depth == 0 => parts.push(String::new()),
            _ => parts.last_mut().unwrap().push(c),
        }
    }
    parts
}

/// Strip an array's optional `[pos]` and its `{spec}` from the body head.
fn strip_array_head(body: &str) -> Option<String> {
    let mut rest = body.trim_start();
    if let Some(after) = rest.strip_prefix('[') {
        rest = &after[after.find(']')? + 1..];
    }
    let rest = rest.trim_start();
    let after = rest.strip_prefix('{')?;
    let mut depth = 1usize;
    for (index, c) in after.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(after[index + c.len_utf8()..].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Read `latex` and return its top-level pieces.
fn parse_pieces(latex: &str) -> Result<Vec<Node>, ()> {
    let mut parser = Parser {
        chars: latex.chars().collect(),
        pos: 0,
        depth: 0,
        atoms: 0,
    };
    let nodes = parser.parse_expr(&[], &[])?;
    parser.skip_ws();
    if parser.pos != parser.chars.len() {
        return Err(());
    }
    Ok(nodes)
}

/// Estimate a node's height in text lines, for bracketing.
pub(crate) fn height_units(node: &Node) -> f32 {
    match node {
        Node::Text(_, _) => 1.0,
        Node::Row(nodes) => nodes.iter().map(height_units).fold(0.0f32, f32::max),
        Node::Frac(_, _) => 2.2,
        Node::Sqrt { .. } => 1.6,
        Node::Script { .. } => 1.3,
        Node::BigOp { lower, upper, .. } => {
            if lower.is_some() || upper.is_some() {
                2.4
            } else {
                1.5
            }
        }
        Node::Func(_, _) => 1.0,
        Node::Accent { .. } => 1.2,
        Node::Bracket { body, .. } => height_units(body) + 0.3,
        Node::Matrix { rows, .. } => (rows.len() as f32) * 1.1,
        Node::Aligned(rows) => (rows.len() as f32) * 1.1,
        Node::OverSet { .. } => 1.8,
        Node::Boxed(body) => height_units(body) + 0.2,
    }
}

fn restyled(node: Node, style: TextStyle) -> Node {
    match node {
        Node::Text(text, _) => Node::Text(text, style),
        Node::Row(nodes) => Node::Row(nodes.into_iter().map(|n| restyled(n, style)).collect()),
        other => other,
    }
}

fn mapped(node: Node, f: fn(char) -> char) -> Node {
    match node {
        Node::Text(text, style) => Node::Text(text.chars().map(f).collect(), style),
        Node::Row(nodes) => Node::Row(nodes.into_iter().map(|n| mapped(n, f)).collect()),
        other => other,
    }
}

fn double_struck_or(c: char) -> char {
    double_struck(c).unwrap_or(c)
}

fn script_or(c: char) -> char {
    script_capital(c).unwrap_or(c)
}

fn fraktur_or(c: char) -> char {
    fraktur(c).unwrap_or(c)
}

/// `\(...\)` and `\[...\]` rewritten to `$...$` / `$$...$$` outside code
/// spans and fenced blocks. Borrowed unchanged when there is nothing to do.
pub(crate) fn rewrite_paren_math(text: &str) -> Cow<'_, str> {
    if !text.contains("\\(") && !text.contains("\\[") {
        return Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut copied = 0usize;
    // Fence state: the mark char and length of the opening fence.
    let mut fence: Option<(char, usize)> = None;
    while i < chars.len() {
        let at_line_start = i == 0 || chars[i - 1] == '\n';
        if at_line_start {
            // The rest of this line, past its newline.
            let line_end = chars[i..]
                .iter()
                .position(|&c| c == '\n')
                .map_or(chars.len(), |at| i + at + 1);
            // A fence line: three or more of the same mark.
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let mark = chars.get(j).copied();
            let mut is_fence_line = false;
            if matches!(mark, Some('`') | Some('~')) {
                let mark = mark.unwrap();
                let mut len = 0usize;
                while chars.get(j + len) == Some(&mark) {
                    len += 1;
                }
                if len >= 3 {
                    is_fence_line = true;
                    match fence {
                        None => fence = Some((mark, len)),
                        Some((open, open_len)) if open == mark && len >= open_len => {
                            fence = None;
                        }
                        _ => {}
                    }
                }
            }
            if is_fence_line || fence.is_some() {
                // Fence lines and fenced content pass through untouched.
                i = line_end;
                continue;
            }
        }
        if fence.is_some() {
            i += 1;
            continue;
        }
        match chars[i] {
            '`' => {
                // A code span: copy through its closing run verbatim.
                let mut len = 0usize;
                while chars.get(i + len) == Some(&'`') {
                    len += 1;
                }
                let mut j = i + len;
                while j < chars.len() {
                    if chars[j] == '`' {
                        let mut run = 0usize;
                        while chars.get(j + run) == Some(&'`') {
                            run += 1;
                        }
                        if run == len {
                            j += run;
                            break;
                        }
                        j += run;
                    } else {
                        j += 1;
                    }
                }
                i = j;
            }
            '\\' => {
                let replacement = match chars.get(i + 1) {
                    Some('(') => Some("$"),
                    Some(')') => Some("$"),
                    Some('[') => Some("$$"),
                    Some(']') => Some("$$"),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    out.push_str(&chars[copied..i].iter().collect::<String>());
                    out.push_str(replacement);
                    i += 2;
                    copied = i;
                } else {
                    i += 2;
                }
            }
            _ => i += 1,
        }
    }
    out.push_str(&chars[copied..].iter().collect::<String>());
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{Event, Options, Parser};

    fn math_events(markdown: &str) -> Vec<String> {
        Parser::new_ext(markdown, Options::ENABLE_MATH)
            .filter_map(|event| match event {
                Event::InlineMath(s) => Some(format!("inline:{s}")),
                Event::DisplayMath(s) => Some(format!("display:{s}")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn prices_are_not_maths() {
        assert!(math_events("It costs $5 and $10 today.\n").is_empty());
        assert!(math_events("Only $5 was charged.\n").is_empty());
        assert!(math_events("Save $5, then $10 more.\n").is_empty());
    }

    #[test]
    fn dollar_maths_become_math_events() {
        assert_eq!(math_events("The area $x^2$ grows.\n"), vec!["inline:x^2"]);
        assert_eq!(math_events("$$x^2$$\n"), vec!["display:x^2"]);
    }

    #[test]
    fn paren_math_is_rewritten_outside_code() {
        assert_eq!(rewrite_paren_math(r"see \(x^2\) here"), "see $x^2$ here");
        assert_eq!(rewrite_paren_math("\\[x\\]"), "$$x$$");
        assert_eq!(
            rewrite_paren_math("`\\(x\\)` and \\(y\\)"),
            "`\\(x\\)` and $y$"
        );
        assert_eq!(
            rewrite_paren_math("```\n\\(x\\)\n```\n\\(y\\)\n"),
            "```\n\\(x\\)\n```\n$y$\n"
        );
        assert_eq!(rewrite_paren_math("no math here"), "no math here");
    }

    #[test]
    fn rewritten_paren_math_parses_as_maths() {
        let source = rewrite_paren_math("see \\(x^2\\)\n");
        assert_eq!(math_events(&source), vec!["inline:x^2"]);
        let display = rewrite_paren_math("\\[\nx^2\n\\]\n");
        assert_eq!(math_events(&display), vec!["display:\nx^2\n"]);
    }

    #[test]
    fn fractions_scripts_and_roots_parse() {
        assert_eq!(
            parse(r"\frac{a}{b}"),
            Ok(Node::Frac(
                Box::new(Node::Text("a".into(), TextStyle::Normal)),
                Box::new(Node::Text("b".into(), TextStyle::Normal)),
            ))
        );
        assert_eq!(
            parse("x^2"),
            Ok(Node::Script {
                base: Box::new(Node::Text("x".into(), TextStyle::Normal)),
                sup: Some(Box::new(Node::Text("2".into(), TextStyle::Normal))),
                sub: None,
            })
        );
        assert!(matches!(parse(r"\sqrt[3]{x}"), Ok(Node::Sqrt { .. })));
        assert!(matches!(
            parse(r"\sqrt{x}"),
            Ok(Node::Sqrt { index: None, .. })
        ));
    }

    #[test]
    fn big_operators_take_limits() {
        match parse(r"\sum_{i=1}^{n} i") {
            Ok(Node::Row(nodes)) => {
                assert!(
                    matches!(nodes[0], Node::BigOp { glyph: '∑', .. }),
                    "{nodes:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse(r"\sin x"),
            Ok(Node::Func(ref name, Some(_))) if name == "sin"
        ));
    }

    #[test]
    fn brackets_and_matrices_parse() {
        assert!(matches!(
            parse(r"\left(\frac{a}{b}\right)"),
            Ok(Node::Bracket {
                open: Some('('),
                close: Some(')'),
                ..
            })
        ));
        match parse("\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}") {
            Ok(Node::Matrix {
                kind: MatrixKind::Paren,
                rows,
            }) => {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].len(), 2);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unreadable_formulas_are_errors_not_panics() {
        assert!(parse(r"\frac{a}{").is_err());
        assert!(parse(r"\nosuchcommand{x}").is_err());
        assert!(parse("").is_err());
        assert!(parse(r"\left( x").is_err());
        assert!(parse("\\begin{pmatrix} a").is_err());
    }

    #[test]
    fn styles_and_text_arguments() {
        assert_eq!(
            parse(r"\mathbf{x}"),
            Ok(Node::Text("x".into(), TextStyle::Bold))
        );
        assert_eq!(
            parse(r"\text{hello world}"),
            Ok(Node::Text("hello world".into(), TextStyle::Upright))
        );
        assert_eq!(
            parse(r"\mathbb{R}"),
            Ok(Node::Text("ℝ".into(), TextStyle::Normal))
        );
    }

    #[test]
    fn parsed_formulas_are_cached_by_source() {
        let first = cached_parse(r"\frac{1}{2}").expect("parses");
        let second = cached_parse(r"\frac{1}{2}").expect("parses");
        assert!(Arc::ptr_eq(&first, &second));
        assert!(cached_parse(r"\frac{1}{").is_none());
    }
}
