use super::*;

const TS: Language = Language::TypeScript;
const RUST: Language = Language::Rust;
const PY: Language = Language::Python;

/// Hermetic indent width: tests must not depend on the machine's
/// personal settings (the global `indent_unit()` reads the live
/// user config, which is 2 spaces on some machines and 4 on others).
const UNIT: &str = "    ";

/// How a line begins, read from the top of the text.
fn from_top(text: &TextStore, line: usize, language: Language) -> LineStart {
    let mut start = LineStart::default();
    (0..line).for_each(|line| start.read_line(&text.line(line), language));
    start
}

fn newline_indent_with(
    chars: &[char],
    cursor: usize,
    language: Language,
    unit: &str,
) -> NewlineIndent {
    let text: TextStore = chars.iter().copied().collect();
    let start_of = |line| from_top(&text, line, language);
    newline_indent(&text, cursor, language, unit, start_of)
}

fn closer_line_indent(
    chars: &[char],
    cursor: usize,
    closer: char,
    language: Language,
) -> Option<String> {
    let text: TextStore = chars.iter().copied().collect();
    let start_of = |line| from_top(&text, line, language);
    super::closer_line_indent(&text, cursor, closer, language, start_of)
}

fn jsx_closing_tag_indent(chars: &[char], cursor: usize) -> Option<String> {
    super::jsx_closing_tag_indent(&chars.iter().copied().collect(), cursor)
}

fn indent_after(text: &str, language: Language) -> String {
    let chars: Vec<char> = text.chars().collect();
    newline_indent_with(&chars, chars.len(), language, UNIT).indent
}

fn vc(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn enter(text: &str, language: Language) -> String {
    // Simulate Enter at the end of `text` and return the resulting buffer.
    let chars = vc(text);
    let result = newline_indent_with(&chars, chars.len(), language, UNIT);
    let closer = result.closer_line.unwrap_or_default();
    format!("{text}\n{}{closer}", result.indent)
}

#[test]
fn same_level_indent_is_preserved() {
    let text = "function run() {\n    const first = 1;";
    assert_eq!(indent_after(text, TS), "    ");
}

#[test]
fn opening_brace_increases_indentation() {
    assert_eq!(indent_after("if (ready) {", TS), "    ");
    assert_eq!(indent_after("fn main() {", RUST), "    ");
}

#[test]
fn nested_blocks_accumulate() {
    let text = "function run() {\n    if (ready) {";
    assert_eq!(indent_after(text, TS), "        ");
}

#[test]
fn brace_in_string_does_not_increase() {
    let text = "const value = \"{\";";
    assert_eq!(indent_after(text, TS), "");
}

#[test]
fn brace_in_comment_does_not_increase() {
    let text = "// start block {";
    assert_eq!(indent_after(text, TS), "");
}

#[test]
fn brace_in_template_literal_does_not_increase() {
    let text = "const message = `\nhello {";
    assert_eq!(indent_after(text, TS), "");
}

#[test]
fn blank_lines_keep_block_indentation() {
    let text = "function run() {\n    const x = 1;\n\n";
    assert_eq!(indent_after(text, TS), "    ");
}

#[test]
fn between_braces_expands_block() {
    let result = newline_indent_with(&vc("function run() {}"), 16, TS, UNIT);
    assert_eq!(result.indent, "    ");
    assert_eq!(result.closer_line.as_deref(), Some("\n"));
}

#[test]
fn between_brackets_expands() {
    let result = newline_indent_with(&vc("const users = []"), 15, TS, UNIT);
    assert_eq!(result.indent, "    ");
    assert_eq!(result.closer_line.as_deref(), Some("\n"));
}

#[test]
fn rust_match_and_impl_use_brace_rules() {
    assert_eq!(indent_after("match result {", RUST), "    ");
    assert_eq!(indent_after("impl Editor {", RUST), "    ");
}

#[test]
fn python_colon_increases_indentation() {
    assert_eq!(indent_after("if ready:", PY), "    ");
    assert_eq!(indent_after("def calculate_total():", PY), "    ");
}

#[test]
fn python_dict_opener_still_indents_as_continuation() {
    // A `{` opens a dict — the continuation line indents one level even
    // though Python has no brace-block rule.
    assert_eq!(indent_after("data = {", PY), "    ");
}

#[test]
fn jsx_tag_increases_indentation() {
    assert_eq!(indent_after("return (", TS), "    ");
    assert_eq!(indent_after("<div>", TS), "    ");
    assert_eq!(indent_after("const x = <Dialog>", TS), "    ");
}

#[test]
fn jsx_closing_tag_does_not_increase() {
    let text = "<div>\n    content\n    </div>";
    assert_eq!(indent_after(text, TS), "");
}

#[test]
fn generics_do_not_count_as_jsx() {
    let text = "const items: Array<string> = [];";
    assert_eq!(indent_after(text, TS), "");
}

#[test]
fn arrow_functions_do_not_count_as_jsx() {
    assert_eq!(indent_after("const f = () =>", TS), "");
}

#[test]
fn closer_line_indent_matches_opener_line() {
    let text = "function run() {\n    if (ready) {\n        performWork();\n";
    let chars: Vec<char> = text.chars().collect();
    assert_eq!(
        closer_line_indent(&chars, chars.len(), '}', TS),
        Some("    ".to_string())
    );
}

#[test]
fn closer_line_indent_none_at_top_level() {
    let chars = vc("fn main() {}");
    assert_eq!(closer_line_indent(&chars, chars.len(), '}', RUST), None);
}

#[test]
fn jsx_closing_tag_indent_matches_opener() {
    let text = "<div>\n    <section>\n        content\n        </section";
    let chars: Vec<char> = text.chars().collect();
    assert_eq!(
        jsx_closing_tag_indent(&chars, chars.len()),
        Some("    ".to_string())
    );
}

#[test]
fn full_enter_between_braces_produces_block() {
    let chars = vc("function run() {}");
    let result = newline_indent_with(&chars, 16, TS, UNIT);
    assert_eq!(result.indent, "    ");
    assert_eq!(result.closer_line.as_deref(), Some("\n"));
}

#[test]
fn markdown_stays_plain() {
    let chars = vc("# Heading {");
    let result = newline_indent_with(&chars, chars.len(), Language::Markdown, UNIT);
    assert_eq!(result.indent, "");
    assert!(result.closer_line.is_none());
}

#[test]
fn indent_width_flows_from_settings() {
    // The Editor → Tab size setting reaches every construct: 2-space,
    // 4-space, and tab units all shape the same code identically.
    let chars = vc("function run() {}");
    let two = newline_indent_with(&chars, 16, TS, "  ");
    assert_eq!(two.indent, "  ");
    assert_eq!(two.closer_line.as_deref(), Some("\n"));
    let tab = newline_indent_with(&chars, 16, TS, "\t");
    assert_eq!(tab.indent, "\t");

    // The reference line's literal base ("    ") is preserved; the
    // configured unit appends exactly one level on top of it.
    let nested = vc("if (ready) {\n    if (set) {");
    let deep_two = newline_indent_with(&nested, nested.len(), TS, "  ");
    assert_eq!(deep_two.indent, "      ");
    let deep_tab = newline_indent_with(&nested, nested.len(), TS, "\t");
    assert_eq!(deep_tab.indent, "    \t");
}

#[test]
fn indent_unit_for_builds_widths() {
    assert_eq!(indent_unit_for(4, true), "    ");
    assert_eq!(indent_unit_for(2, true), "  ");
    assert_eq!(indent_unit_for(4, false), "\t");
    // Clamped, never empty.
    assert_eq!(indent_unit_for(0, true), " ");
    assert_eq!(indent_unit_for(99, true), "        ");
}

/// A page of tags nobody closed, as HTML allows, nests as deep as it is long.
#[test]
fn very_deep_nesting_is_dropped_and_compared_without_running_out_of_stack() {
    let text = TextStore::from("<br>\n".repeat(200_000));
    let start = from_top(&text, 200_000, Language::Html);
    assert_eq!(start.depth(), 200_000);
    let again = from_top(&text, 200_000, Language::Html);
    assert!(start == again);
}
