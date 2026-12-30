//! The JSON an agent writes in a `dragent` fence, checked into the blocks
//! the panels draw. Every size is capped here, so a stray reply cannot ask
//! for a thousand series or a nest of tabs.

use serde_json::{Map, Value};

pub(crate) const MAX_SOURCE: usize = 32 * 1024;
pub(crate) const MAX_DEPTH: usize = 2;

const MAX_FIGURES: usize = 6;
const MAX_CATEGORIES: usize = 12;
const MAX_SERIES: usize = 4;
const MAX_COLUMNS: usize = 6;
const MAX_ROWS: usize = 50;
const MAX_ITEMS: usize = 12;
const MAX_OPTIONS: usize = 4;
const MAX_POINTS: usize = 6;
const MAX_CHOICES: usize = 6;
const MAX_TABS: usize = 5;
const MAX_INPUTS: usize = 6;
const MAX_RESULTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ChartKind {
    Bar,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tone {
    Note,
    Tip,
    Warning,
    Danger,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Status {
    Done,
    Doing,
    Todo,
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) struct Figure {
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) change: Option<String>,
    pub(crate) up: Option<bool>,
    pub(crate) good: Option<bool>,
    pub(crate) note: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Series {
    pub(crate) name: String,
    pub(crate) values: Vec<Option<f64>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Column {
    pub(crate) title: String,
    pub(crate) align: Align,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) status: Status,
}

#[derive(Clone, Debug)]
pub(crate) struct CompareOption {
    pub(crate) name: String,
    pub(crate) recommended: bool,
    pub(crate) points_for: Vec<String>,
    pub(crate) points_against: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Choice {
    pub(crate) label: String,
    /// A line under it on what choosing it means.
    pub(crate) note: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum TabBody {
    Markdown(String),
    Card(Box<Card>),
}

#[derive(Clone, Debug)]
pub(crate) struct Tab {
    pub(crate) label: String,
    pub(crate) body: TabBody,
}

#[derive(Clone, Debug)]
pub(crate) enum CalcInputKind {
    Number { min: f64, max: f64, step: f64 },
    Select { options: Vec<(String, f64)> },
}

#[derive(Clone, Debug)]
pub(crate) struct CalcInput {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) kind: CalcInputKind,
    pub(crate) default: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct CalcResult {
    pub(crate) label: String,
    pub(crate) formula: String,
    pub(crate) prefix: String,
    pub(crate) suffix: String,
    pub(crate) decimals: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) enum Card {
    Figures {
        title: Option<String>,
        figures: Vec<Figure>,
    },
    Chart {
        kind: ChartKind,
        title: Option<String>,
        unit: Option<String>,
        categories: Vec<String>,
        series: Vec<Series>,
    },
    Table {
        title: Option<String>,
        columns: Vec<Column>,
        rows: Vec<Vec<String>>,
    },
    Items {
        steps: bool,
        title: Option<String>,
        items: Vec<Item>,
    },
    Callout {
        tone: Tone,
        title: Option<String>,
        text: String,
    },
    Compare {
        title: Option<String>,
        options: Vec<CompareOption>,
    },
    Choices {
        question: String,
        /// More than one of them can be chosen.
        many: bool,
        options: Vec<Choice>,
    },
    Tabs {
        title: Option<String>,
        tabs: Vec<Tab>,
    },
    Calculator {
        title: Option<String>,
        inputs: Vec<CalcInput>,
        results: Vec<CalcResult>,
    },
}

/// Parse a whole fence body: size cap, JSON syntax, then the block itself.
pub(crate) fn parse_card(source: &str) -> Result<Card, String> {
    if source.len() > MAX_SOURCE {
        return Err("this block is too large".to_string());
    }
    let value: Value =
        serde_json::from_str(source).map_err(|_| "the JSON is not valid".to_string())?;
    parse_card_value(&value, 0)
}

fn parse_card_value(value: &Value, depth: usize) -> Result<Card, String> {
    if depth > MAX_DEPTH {
        return Err("the blocks are nested too deeply".to_string());
    }
    let obj = as_obj(value, "a block")?;
    let kind = req_str(obj, "type", "a block")?;
    match kind.as_str() {
        "figures" => figures(obj),
        "bar" | "line" => chart(obj, kind == "bar"),
        "table" => table(obj),
        "list" => items(obj, false),
        "steps" => items(obj, true),
        "callout" => callout(obj),
        "compare" => compare(obj),
        "choices" => choices(obj),
        // Tabs inside tabs inside tabs is where nesting stops; a plain
        // block may still sit at the deepest level.
        "tabs" if depth >= 2 => Err("the blocks are nested too deeply".to_string()),
        "tabs" => tabs(obj, depth),
        "calculator" => calculator(obj),
        other => Err(format!("unknown type \"{other}\"")),
    }
}

fn figures(obj: &Map<String, Value>) -> Result<Card, String> {
    let raw = req_arr(obj, "figures", "figures")?;
    if raw.is_empty() {
        return Err("figures: needs at least one figure".to_string());
    }
    if raw.len() > MAX_FIGURES {
        return Err(format!("figures: at most {MAX_FIGURES} figures"));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (index, item) in raw.iter().enumerate() {
        let where_ = format!("figures[{index}]");
        let item = as_obj(item, &where_)?;
        let (change, up, good) = read_change(item, &where_)?;
        out.push(Figure {
            value: req_str(item, "value", &where_)?,
            label: req_str(item, "label", &where_)?,
            change,
            up,
            good,
            note: opt_str(item, "note", &where_, 300)?,
        });
    }
    Ok(Card::Figures {
        title: opt_str(obj, "title", "figures", 120)?,
        figures: out,
    })
}

fn read_change(
    item: &Map<String, Value>,
    where_: &str,
) -> Result<(Option<String>, Option<bool>, Option<bool>), String> {
    let mut change = None;
    let mut up = None;
    let mut good = opt_bool(item, "good")?;
    match item.get("change") {
        None | Some(Value::Null) => {}
        Some(Value::Object(extra)) => {
            change = Some(
                first_str(extra, &["text", "value"])
                    .ok_or_else(|| format!("{where_}.change: needs text"))?,
            );
            if let Some(dir) = first_str(extra, &["direction", "trend"]) {
                up = Some(parse_direction(&dir, where_)?);
            }
            if good.is_none() {
                good = opt_bool(extra, "good")?;
            }
        }
        Some(other) => {
            change =
                Some(scalar_text(other).ok_or_else(|| format!("{where_}.change: needs text"))?);
        }
    }
    if let Some(dir) = opt_str(item, "direction", where_, 16)? {
        up = Some(parse_direction(&dir, where_)?);
    }
    if up.is_none() {
        if let Some(dir) = opt_str(item, "trend", where_, 16)? {
            up = Some(parse_direction(&dir, where_)?);
        }
    }
    if up.is_none() {
        if let Some(text) = &change {
            if text.trim_start().starts_with('-') {
                up = Some(false);
            } else if text.trim_start().starts_with('+') {
                up = Some(true);
            }
        }
    }
    Ok((change, up, good))
}

fn parse_direction(dir: &str, where_: &str) -> Result<bool, String> {
    match dir.trim().to_ascii_lowercase().as_str() {
        "up" | "▲" => Ok(true),
        "down" | "▼" => Ok(false),
        _ => Err(format!("{where_}: direction must be up or down")),
    }
}

fn chart(obj: &Map<String, Value>, bar: bool) -> Result<Card, String> {
    let kind_name = if bar { "bar" } else { "line" };
    let raw_categories = first_present(obj, &["categories", "x", "labels"])
        .ok_or_else(|| format!("{kind_name}: needs categories"))?;
    let categories = text_list(raw_categories, &format!("{kind_name}.categories"))?;
    if categories.is_empty() {
        return Err(format!("{kind_name}: needs at least one category"));
    }
    if categories.len() > MAX_CATEGORIES {
        return Err(format!("{kind_name}: at most {MAX_CATEGORIES} categories"));
    }
    let series = match obj.get("series") {
        Some(Value::Array(raw)) => {
            if raw.is_empty() {
                return Err(format!("{kind_name}: needs at least one series"));
            }
            if raw.len() > MAX_SERIES {
                return Err(format!("{kind_name}: at most {MAX_SERIES} series"));
            }
            let mut out = Vec::with_capacity(raw.len());
            for (index, item) in raw.iter().enumerate() {
                let where_ = format!("{kind_name}.series[{index}]");
                let item = as_obj(item, &where_)?;
                let name = match item.get("name") {
                    None | Some(Value::Null) => String::new(),
                    Some(other) => {
                        scalar_text(other).ok_or_else(|| format!("{where_}.name: needs text"))?
                    }
                };
                check_len(&name, 60, &format!("{where_}.name"))?;
                let values = req_arr(item, "values", &where_)?;
                out.push(Series {
                    name,
                    values: number_list(values, &format!("{where_}.values"))?,
                });
            }
            out
        }
        Some(Value::String(name)) => {
            let values = req_arr(obj, "values", kind_name)?;
            vec![Series {
                name: name.clone(),
                values: number_list(values, &format!("{kind_name}.values"))?,
            }]
        }
        None => {
            let values = req_arr(obj, "values", kind_name)?;
            let name = match obj.get("name") {
                None | Some(Value::Null) => String::new(),
                Some(other) => {
                    scalar_text(other).ok_or_else(|| format!("{kind_name}.name: needs text"))?
                }
            };
            vec![Series {
                name,
                values: number_list(values, &format!("{kind_name}.values"))?,
            }]
        }
        Some(_) => return Err(format!("{kind_name}.series: needs a list")),
    };
    if series.iter().all(|s| s.values.iter().all(Option::is_none)) {
        return Err(format!("{kind_name}: the values are all missing"));
    }
    Ok(Card::Chart {
        kind: if bar { ChartKind::Bar } else { ChartKind::Line },
        title: opt_str(obj, "title", kind_name, 120)?,
        unit: opt_str(obj, "unit", kind_name, 24)?,
        categories,
        series,
    })
}

fn table(obj: &Map<String, Value>) -> Result<Card, String> {
    let raw_columns = req_arr(obj, "columns", "table")?;
    if raw_columns.is_empty() {
        return Err("table: needs at least one column".to_string());
    }
    if raw_columns.len() > MAX_COLUMNS {
        return Err(format!("table: at most {MAX_COLUMNS} columns"));
    }
    let mut columns = Vec::with_capacity(raw_columns.len());
    for (index, raw) in raw_columns.iter().enumerate() {
        let where_ = format!("table.columns[{index}]");
        let (title, align) = match raw {
            Value::Object(col) => {
                let title = first_str(col, &["title", "header", "name", "label"])
                    .ok_or_else(|| format!("{where_}: needs a title"))?;
                let align = match opt_str(col, "align", &where_, 16)? {
                    None => Align::Left,
                    Some(dir) => match dir.trim().to_ascii_lowercase().as_str() {
                        "left" | "l" => Align::Left,
                        "center" | "centre" | "c" => Align::Center,
                        "right" | "r" => Align::Right,
                        _ => return Err(format!("{where_}.align: use left, center or right")),
                    },
                };
                (title, align)
            }
            other => (
                scalar_text(other).ok_or_else(|| format!("{where_}: needs text"))?,
                Align::Left,
            ),
        };
        check_len(&title, 80, &where_)?;
        columns.push(Column { title, align });
    }
    let raw_rows = req_arr(obj, "rows", "table")?;
    if raw_rows.len() > MAX_ROWS {
        return Err(format!("table: at most {MAX_ROWS} rows"));
    }
    let mut rows = Vec::with_capacity(raw_rows.len());
    for (index, raw) in raw_rows.iter().enumerate() {
        let where_ = format!("table.rows[{index}]");
        let cells = text_list(raw, &where_)?;
        let mut cells: Vec<String> = cells.into_iter().take(columns.len()).collect();
        while cells.len() < columns.len() {
            cells.push(String::new());
        }
        rows.push(cells);
    }
    Ok(Card::Table {
        title: opt_str(obj, "title", "table", 120)?,
        columns,
        rows,
    })
}

fn items(obj: &Map<String, Value>, steps: bool) -> Result<Card, String> {
    let kind_name = if steps { "steps" } else { "list" };
    let raw = req_arr(obj, "items", kind_name)?;
    if raw.is_empty() {
        return Err(format!("{kind_name}: needs at least one item"));
    }
    if raw.len() > MAX_ITEMS {
        return Err(format!("{kind_name}: at most {MAX_ITEMS} items"));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (index, item) in raw.iter().enumerate() {
        let where_ = format!("{kind_name}.items[{index}]");
        let (title, text, status) = match item {
            Value::Object(item) => {
                let title = first_str(item, &["title", "label", "name"]).unwrap_or_default();
                let text = first_str(item, &["text", "body", "description"]).unwrap_or_default();
                if title.is_empty() && text.is_empty() {
                    return Err(format!("{where_}: needs a title or text"));
                }
                let status = match opt_str(item, "status", &where_, 24)? {
                    None => Status::Todo,
                    Some(raw) => parse_status(&raw).ok_or_else(|| {
                        format!("{where_}.status: use done, doing, todo or failed")
                    })?,
                };
                (title, text, status)
            }
            other => (
                scalar_text(other).ok_or_else(|| format!("{where_}: needs text"))?,
                String::new(),
                Status::Todo,
            ),
        };
        check_len(&title, 200, &format!("{where_}.title"))?;
        check_len(&text, 1000, &format!("{where_}.text"))?;
        out.push(Item {
            title,
            text,
            status,
        });
    }
    Ok(Card::Items {
        steps,
        title: opt_str(obj, "title", kind_name, 120)?,
        items: out,
    })
}

fn parse_status(raw: &str) -> Option<Status> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "done" | "complete" | "completed" | "ok" => Some(Status::Done),
        "doing" | "active" | "current" | "in-progress" | "in_progress" => Some(Status::Doing),
        "todo" | "pending" | "open" | "" => Some(Status::Todo),
        "failed" | "error" | "fail" => Some(Status::Failed),
        _ => None,
    }
}

fn callout(obj: &Map<String, Value>) -> Result<Card, String> {
    let tone_raw = opt_str(obj, "tone", "callout", 24)?.unwrap_or_else(|| "note".to_string());
    let tone = match tone_raw.trim().to_ascii_lowercase().as_str() {
        "note" | "info" | "important" => Tone::Note,
        "tip" | "success" => Tone::Tip,
        "warning" | "warn" => Tone::Warning,
        "danger" | "caution" | "error" => Tone::Danger,
        _ => return Err("callout.tone: use note, tip, warning or danger".to_string()),
    };
    let text = first_str(obj, &["text", "body", "markdown"])
        .ok_or_else(|| "callout: needs text".to_string())?;
    check_len(&text, 4000, "callout.text")?;
    Ok(Card::Callout {
        tone,
        title: opt_str(obj, "title", "callout", 120)?,
        text,
    })
}

fn compare(obj: &Map<String, Value>) -> Result<Card, String> {
    let raw = req_arr(obj, "options", "compare")?;
    if raw.len() < 2 {
        return Err("compare: needs at least two options".to_string());
    }
    if raw.len() > MAX_OPTIONS {
        return Err(format!("compare: at most {MAX_OPTIONS} options"));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (index, item) in raw.iter().enumerate() {
        let where_ = format!("compare.options[{index}]");
        let item = as_obj(item, &where_)?;
        let name = first_str(item, &["name", "title", "label"])
            .ok_or_else(|| format!("{where_}: needs a name"))?;
        check_len(&name, 80, &where_)?;
        let points = |keys: &[&str], what: &str| -> Result<Vec<String>, String> {
            match first_present(item, keys) {
                None | Some(Value::Null) => Ok(Vec::new()),
                Some(raw) => {
                    let list = text_list(raw, &format!("{where_}.{what}"))?;
                    if list.len() > MAX_POINTS {
                        return Err(format!("{where_}: at most {MAX_POINTS} points"));
                    }
                    Ok(list)
                }
            }
        };
        out.push(CompareOption {
            name,
            recommended: opt_bool(item, "recommended")?.unwrap_or(false),
            points_for: points(&["for", "pros"], "for")?,
            points_against: points(&["against", "cons"], "against")?,
        });
    }
    Ok(Card::Compare {
        title: opt_str(obj, "title", "compare", 120)?,
        options: out,
    })
}

fn choices(obj: &Map<String, Value>) -> Result<Card, String> {
    let question = first_str(obj, &["question", "title"])
        .ok_or_else(|| "choices: needs a question".to_string())?;
    check_len(&question, 300, "choices.question")?;
    let raw = req_arr(obj, "options", "choices")?;
    if raw.is_empty() {
        return Err("choices: needs at least one option".to_string());
    }
    if raw.len() > MAX_CHOICES {
        return Err(format!("choices: at most {MAX_CHOICES} options"));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (index, item) in raw.iter().enumerate() {
        let where_ = format!("choices.options[{index}]");
        let choice = match item {
            Value::Object(item) => {
                let label = first_str(item, &["label", "text", "title", "name"])
                    .ok_or_else(|| format!("{where_}: needs a label"))?;
                let note = first_str(item, &["note", "description"]);
                if let Some(note) = &note {
                    check_len(note, 300, &format!("{where_}.note"))?;
                }
                Choice { label, note }
            }
            other => Choice {
                label: scalar_text(other).ok_or_else(|| format!("{where_}: needs text"))?,
                note: None,
            },
        };
        check_len(&choice.label, 120, &where_)?;
        out.push(choice);
    }
    Ok(Card::Choices {
        question,
        many: opt_bool(obj, "many")?.unwrap_or(false),
        options: out,
    })
}

fn tabs(obj: &Map<String, Value>, depth: usize) -> Result<Card, String> {
    let raw = req_arr(obj, "tabs", "tabs")?;
    if raw.is_empty() {
        return Err("tabs: needs at least one tab".to_string());
    }
    if raw.len() > MAX_TABS {
        return Err(format!("tabs: at most {MAX_TABS} tabs"));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (index, item) in raw.iter().enumerate() {
        let where_ = format!("tabs[{index}]");
        let item = as_obj(item, &where_)?;
        let label = first_str(item, &["label", "title", "name"])
            .ok_or_else(|| format!("{where_}: needs a label"))?;
        check_len(&label, 60, &where_)?;
        let body = if let Some(card) = item.get("card") {
            TabBody::Card(Box::new(parse_card_value(card, depth + 1)?))
        } else if let Some(content) = item.get("content") {
            match content {
                Value::String(text) => {
                    check_len(text, 8000, &where_)?;
                    TabBody::Markdown(text.clone())
                }
                Value::Object(_) => TabBody::Card(Box::new(parse_card_value(content, depth + 1)?)),
                _ => return Err(format!("{where_}.content: needs text or a block")),
            }
        } else if let Some(text) = first_str(item, &["markdown", "text", "body"]) {
            check_len(&text, 8000, &where_)?;
            TabBody::Markdown(text)
        } else {
            return Err(format!("{where_}: needs markdown or a card"));
        };
        out.push(Tab { label, body });
    }
    Ok(Card::Tabs {
        title: opt_str(obj, "title", "tabs", 120)?,
        tabs: out,
    })
}

fn calculator(obj: &Map<String, Value>) -> Result<Card, String> {
    let raw_inputs = req_arr(obj, "inputs", "calculator")?;
    if raw_inputs.is_empty() {
        return Err("calculator: needs at least one input".to_string());
    }
    if raw_inputs.len() > MAX_INPUTS {
        return Err(format!("calculator: at most {MAX_INPUTS} inputs"));
    }
    let mut inputs = Vec::with_capacity(raw_inputs.len());
    for (index, item) in raw_inputs.iter().enumerate() {
        let where_ = format!("calculator.inputs[{index}]");
        let item = as_obj(item, &where_)?;
        let name = req_str(item, "name", &where_)?;
        if !valid_name(&name) {
            return Err(format!("{where_}.name: use letters, numbers and _"));
        }
        if inputs.iter().any(|input: &CalcInput| input.name == name) {
            return Err(format!("calculator: two inputs are named \"{name}\""));
        }
        let label = first_str(item, &["label", "title"]).unwrap_or_else(|| name.clone());
        check_len(&label, 80, &where_)?;
        let kind_raw = opt_str(item, "kind", &where_, 16)?.unwrap_or_default();
        let (kind, default) = match kind_raw.trim().to_ascii_lowercase().as_str() {
            "select" | "choice" | "options" => {
                let raw_options = req_arr(item, "options", &where_)?;
                if raw_options.is_empty() {
                    return Err(format!("{where_}: needs at least one option"));
                }
                if raw_options.len() > 12 {
                    return Err(format!("{where_}: at most 12 options"));
                }
                let mut options = Vec::with_capacity(raw_options.len());
                for (opt_index, raw_opt) in raw_options.iter().enumerate() {
                    let opt_where = format!("{where_}.options[{opt_index}]");
                    let (label, value) = match raw_opt {
                        Value::Object(opt) => {
                            let value = req_number(opt, "value", &opt_where)?;
                            let label = first_str(opt, &["label", "text", "name"])
                                .unwrap_or_else(|| display_number(value));
                            (label, value)
                        }
                        Value::Number(num) => {
                            let value = num.as_f64().unwrap_or(0.0);
                            (display_number(value), value)
                        }
                        _ => {
                            return Err(format!(
                                "{opt_where}: needs a number or an object with value"
                            ))
                        }
                    };
                    check_len(&label, 60, &opt_where)?;
                    options.push((label, value));
                }
                let wanted = opt_number(item, "value").or_else(|| opt_number(item, "default"));
                let default = match wanted {
                    Some(value) if options.iter().any(|(_, v)| *v == value) => value,
                    _ => options[0].1,
                };
                (CalcInputKind::Select { options }, default)
            }
            _ => {
                let min = opt_number(item, "min").unwrap_or(0.0);
                let max = opt_number(item, "max").unwrap_or(100.0);
                let step = opt_number(item, "step").unwrap_or(1.0);
                if !(min < max) {
                    return Err(format!("{where_}: max must be above min"));
                }
                if !(step > 0.0) || !step.is_finite() {
                    return Err(format!("{where_}.step: must be above zero"));
                }
                let wanted = opt_number(item, "value")
                    .or_else(|| opt_number(item, "default"))
                    .unwrap_or_else(|| min + (max - min) / 2.0);
                let default = snap(wanted.clamp(min, max), min, step, max);
                (CalcInputKind::Number { min, max, step }, default)
            }
        };
        inputs.push(CalcInput {
            name,
            label,
            kind,
            default,
        });
    }
    let raw_results = req_arr(obj, "results", "calculator")?;
    if raw_results.is_empty() {
        return Err("calculator: needs at least one result".to_string());
    }
    if raw_results.len() > MAX_RESULTS {
        return Err(format!("calculator: at most {MAX_RESULTS} results"));
    }
    let mut results = Vec::with_capacity(raw_results.len());
    for (index, item) in raw_results.iter().enumerate() {
        let where_ = format!("calculator.results[{index}]");
        let item = as_obj(item, &where_)?;
        let label = first_str(item, &["label", "title", "name"])
            .ok_or_else(|| format!("{where_}: needs a label"))?;
        check_len(&label, 80, &where_)?;
        let formula = req_str(item, "formula", &where_)?;
        check_len(&formula, 300, &format!("{where_}.formula"))?;
        let decimals = match item.get("decimals") {
            None | Some(Value::Null) => None,
            Some(Value::Number(num)) => {
                let value = num
                    .as_i64()
                    .ok_or_else(|| format!("{where_}.decimals: use a whole number from 0 to 4"))?;
                if !(0..=4).contains(&value) {
                    return Err(format!("{where_}.decimals: use a whole number from 0 to 4"));
                }
                Some(value as u32)
            }
            Some(_) => return Err(format!("{where_}.decimals: use a whole number from 0 to 4")),
        };
        results.push(CalcResult {
            label,
            formula,
            prefix: opt_str(item, "prefix", &where_, 12)?.unwrap_or_default(),
            suffix: opt_str(item, "suffix", &where_, 12)?.unwrap_or_default(),
            decimals,
        });
    }
    Ok(Card::Calculator {
        title: opt_str(obj, "title", "calculator", 120)?,
        inputs,
        results,
    })
}

/// The nearest step at or above `min`, never past `max` (the last step may
/// be short of `max` itself).
pub(crate) fn snap(value: f64, min: f64, step: f64, max: f64) -> f64 {
    let steps = ((value - min) / step).round();
    (min + steps * step).clamp(min, max)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 24
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// ── Small readers over the JSON ───────────────────────────────────────────────

fn as_obj<'a>(value: &'a Value, where_: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{where_}: needs an object"))
}

fn first_present<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| obj.get(*key))
}

fn first_str(obj: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| match obj.get(*key) {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    })
}

fn req_str(obj: &Map<String, Value>, key: &str, where_: &str) -> Result<String, String> {
    match obj.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => {
            check_len(text, 4000, &format!("{where_}.{key}"))?;
            Ok(text.clone())
        }
        _ => Err(format!("{where_}: needs \"{key}\" as text")),
    }
}

fn opt_str(
    obj: &Map<String, Value>,
    key: &str,
    where_: &str,
    max: usize,
) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.is_empty() => Ok(None),
        Some(Value::String(text)) => {
            check_len(text, max, &format!("{where_}.{key}"))?;
            Ok(Some(text.clone()))
        }
        Some(other) => match scalar_text(other) {
            Some(text) => {
                check_len(&text, max, &format!("{where_}.{key}"))?;
                Ok(Some(text))
            }
            None => Err(format!("{where_}.{key}: needs text")),
        },
    }
}

fn req_arr<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    where_: &str,
) -> Result<&'a Vec<Value>, String> {
    match obj.get(key) {
        Some(Value::Array(list)) => Ok(list),
        _ => Err(format!("{where_}: needs \"{key}\" as a list")),
    }
}

fn opt_bool(obj: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("{key}: needs true or false")),
    }
}

fn opt_number(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    match obj.get(key) {
        Some(Value::Number(num)) => num.as_f64().filter(|v| v.is_finite()),
        Some(Value::String(text)) => text.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn req_number(obj: &Map<String, Value>, key: &str, where_: &str) -> Result<f64, String> {
    opt_number(obj, key).ok_or_else(|| format!("{where_}: needs \"{key}\" as a number"))
}

fn check_len(text: &str, max: usize, where_: &str) -> Result<(), String> {
    if text.chars().count() > max {
        return Err(format!("{where_}: too long (at most {max} characters)"));
    }
    Ok(())
}

/// A JSON scalar as the text a person reads: numbers without a trailing
/// `.0`, booleans as words.
pub(crate) fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(flag) => Some(if *flag { "true" } else { "false" }.to_string()),
        Value::Number(num) => num.as_f64().map(display_number),
        _ => None,
    }
}

fn text_list(raw: &Value, where_: &str) -> Result<Vec<String>, String> {
    match raw {
        Value::Array(list) => {
            let mut out = Vec::with_capacity(list.len());
            for (index, item) in list.iter().enumerate() {
                match scalar_text(item) {
                    Some(text) => out.push(text),
                    None => return Err(format!("{where_}[{index}]: needs text or a number")),
                }
            }
            Ok(out)
        }
        _ => Err(format!("{where_}: needs a list")),
    }
}

fn number_list(raw: &[Value], where_: &str) -> Result<Vec<Option<f64>>, String> {
    let mut out = Vec::with_capacity(raw.len());
    for (index, item) in raw.iter().enumerate() {
        let value = match item {
            Value::Null => None,
            Value::Number(num) => num.as_f64().filter(|v| v.is_finite()),
            Value::String(text) => text.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
            _ => None,
        };
        match (item, value) {
            (_, Some(number)) => out.push(Some(number)),
            (Value::Null, None) => out.push(None),
            _ => return Err(format!("{where_}[{index}]: needs a number or null")),
        }
    }
    Ok(out)
}

/// A number as people write it: grouped thousands, no forced decimals,
/// otherwise two places with the trailing zeros cut.
pub(crate) fn display_number(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let rounded = (value * 100.0).round() / 100.0;
    let sign = if rounded.is_sign_negative() && rounded != 0.0 {
        "-"
    } else {
        ""
    };
    let magnitude = rounded.abs();
    let whole = magnitude.trunc() as u64;
    let fraction = ((magnitude - magnitude.trunc()) * 100.0).round() as u32;
    let mut text = format!("{sign}{}", group_thousands(whole));
    if fraction > 0 {
        let digits = format!("{fraction:02}");
        text.push('.');
        text.push_str(digits.trim_end_matches('0'));
    }
    text
}

fn group_thousands(mut whole: u64) -> String {
    if whole < 1000 {
        return whole.to_string();
    }
    let mut groups = Vec::new();
    while whole >= 1000 {
        groups.push(format!("{:03}", whole % 1000));
        whole /= 1000;
    }
    groups.push(whole.to_string());
    groups.reverse();
    groups.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(json: &str) -> Card {
        parse_card(json).expect("valid example")
    }

    #[test]
    fn each_block_type_reads_its_json() {
        assert!(matches!(
            card(r#"{"type":"figures","figures":[{"value":"9","label":"days"}]}"#),
            Card::Figures { .. }
        ));
        assert!(matches!(
            card(r#"{"type":"bar","categories":["a"],"series":[{"name":"s","values":[1]}]}"#),
            Card::Chart { .. }
        ));
        assert!(matches!(
            card(r#"{"type":"table","columns":["a"],"rows":[["1"]]}"#),
            Card::Table { .. }
        ));
        assert!(matches!(
            card(r#"{"type":"steps","items":[{"title":"go","status":"doing"}]}"#),
            Card::Items { steps: true, .. }
        ));
        assert!(matches!(
            card(r#"{"type":"callout","tone":"warning","text":"careful"}"#),
            Card::Callout { .. }
        ));
        assert!(matches!(
            card(r#"{"type":"compare","options":[{"name":"a"},{"name":"b"}]}"#),
            Card::Compare { .. }
        ));
        assert!(matches!(
            card(r#"{"type":"choices","question":"pick","options":["one"]}"#),
            Card::Choices { .. }
        ));
        assert!(matches!(
            card(r#"{"type":"tabs","tabs":[{"label":"a","markdown":"hi"}]}"#),
            Card::Tabs { .. }
        ));
        assert!(matches!(
            card(
                r#"{"type":"calculator","inputs":[{"name":"n","min":0,"max":10}],"results":[{"label":"r","formula":"n*2"}]}"#
            ),
            Card::Calculator { .. }
        ));
    }

    #[test]
    fn malformed_blocks_say_what_is_wrong() {
        let cases = [
            ("{}", "type"),
            (r#"{"type":"nope"}"#, "unknown type"),
            (r#"{"type":"figures","figures":[]}"#, "at least one"),
            (r#"{"type":"figures","figures":[{"value":"1"}]}"#, "label"),
            (r#"{"type":"bar","categories":["a"]}"#, "values"),
            (
                r#"{"type":"line","categories":["a"],"series":[{"name":"s","values":[1]},{"name":"t","values":[1]},{"name":"u","values":[1]},{"name":"v","values":[1]},{"name":"w","values":[1]}]}"#,
                "at most 4",
            ),
            (
                r#"{"type":"callout","tone":"loud","text":"x"}"#,
                "note, tip, warning or danger",
            ),
            (
                r#"{"type":"calculator","inputs":[{"name":"1bad"}],"results":[{"label":"r","formula":"1"}]}"#,
                "letters",
            ),
            ("not json", "JSON"),
        ];
        for (source, needle) in cases {
            let error = parse_card(source).expect_err("malformed");
            assert!(error.contains(needle), "{source} -> {error}");
        }
    }

    #[test]
    fn numbers_read_as_people_write_them() {
        assert_eq!(display_number(42.0), "42");
        assert_eq!(display_number(12500.0), "12,500");
        assert_eq!(display_number(3.5), "3.5");
        assert_eq!(display_number(3.25), "3.25");
        assert_eq!(display_number(-1200.5), "-1,200.5");
        assert_eq!(display_number(0.004), "0");
    }

    #[test]
    fn nested_tabs_stop_at_the_depth_cap() {
        let inner = r#"{"type":"tabs","tabs":[{"label":"x","markdown":"hi"}]}"#;
        let wrapped = format!(r#"{{"type":"tabs","tabs":[{{"label":"a","card":{inner}}}]}}"#);
        let wrapped2 = format!(r#"{{"type":"tabs","tabs":[{{"label":"a","card":{wrapped}}}]}}"#);
        assert!(parse_card(&wrapped).is_ok());
        let error = parse_card(&wrapped2).expect_err("too deep");
        assert!(error.contains("nested too deeply"), "{error}");
    }
}
