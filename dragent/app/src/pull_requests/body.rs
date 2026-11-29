//! Pull and merge request text as people read it on the provider's site.
//!
//! Bodies are Markdown mixed with HTML: bots such as CodeRabbit wrap their
//! reviews in hidden comments, icon `<picture>`s and `<details>` sections.
//! The Markdown renderer shows no HTML, so it is turned into the Markdown it
//! stands for first. Code blocks and inline code are left exactly as written.

use regex::{Captures, Regex};
use std::sync::OnceLock;

/// Tags whose markup carries nothing to read: only their content is kept.
const WRAPPERS: &str = "details|dl|dt|dd|div|span|p|h[1-6]|sub|sup|kbd|ins|del|u|small|big|center|table|thead|tbody|tfoot|tr|td|th|ul|ol|li|blockquote|hr|br|picture|source";

/// Tags that end a line of text: what follows them starts a new one.
const LINE_ENDS: &str = "br|hr|/p|/div|/li|/tr|/h[1-6]|/blockquote|/dd|/dt|/table|/ul|/ol";

struct Rules {
    picture: Regex,
    image: Regex,
    link: Regex,
    summary: Regex,
    strong: Regex,
    emphasis: Regex,
    code: Regex,
    line_end: Regex,
    cell_end: Regex,
    list_item: Regex,
    wrapper: Regex,
    attribute_alt: Regex,
    attribute_href: Regex,
    task: Regex,
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let rule = |pattern: &str| Regex::new(pattern).expect("valid body pattern");
        Rules {
            picture: rule(r"(?is)<picture\b[^>]*>(.*?)</picture\s*>\s*"),
            image: rule(r"(?i)<img\b[^>]*>\s*"),
            link: rule(r"(?is)<a\b([^>]*)>(.*?)</a\s*>"),
            summary: rule(r"(?is)<summary\b[^>]*>(.*?)</summary\s*>"),
            strong: rule(r"(?is)<(?:strong|b)\b[^>]*>(.*?)</(?:strong|b)\s*>"),
            emphasis: rule(r"(?is)<(?:em|i)\b[^>]*>(.*?)</(?:em|i)\s*>"),
            code: rule(r"(?is)<code\b[^>]*>(.*?)</code\s*>"),
            line_end: rule(&format!(r"(?i)<(?:{LINE_ENDS})\b[^>]*/?>")),
            cell_end: rule(r"(?i)</t[dh]\s*>"),
            list_item: rule(r"(?i)<li\b[^>]*>\s*"),
            wrapper: rule(&format!(r"(?i)</?(?:{WRAPPERS})\b[^>]*/?>")),
            attribute_alt: rule(r#"(?i)\balt\s*=\s*"([^"]*)""#),
            attribute_href: rule(r#"(?i)\bhref\s*=\s*"([^"]*)""#),
            task: rule(r"^(\s*[-*+]\s+)\[([ xX])\]\s"),
        }
    })
}

/// `body` with its HTML turned into the Markdown it stands for.
pub(crate) fn readable(body: &str) -> String {
    let mut out = Output::default();
    let mut in_comment = false;
    let mut fence: Option<String> = None;
    let mut indented_code = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(marker) = &fence {
            out.code(line);
            if trimmed.starts_with(marker.as_str()) {
                fence = None;
            }
            continue;
        }
        let mut rest = line.to_string();
        if in_comment {
            match rest.find("-->") {
                Some(end) => {
                    rest = rest[end + 3..].to_string();
                    in_comment = false;
                }
                None => continue,
            }
        }
        // An indented code block starts after a blank line and runs on
        // through indented and blank lines.
        let indented = rest.starts_with("    ") || rest.starts_with('\t');
        indented_code = (indented && (indented_code || out.after_blank()))
            || (indented_code && rest.trim().is_empty());
        if indented_code {
            out.code(&rest);
            continue;
        }
        if fence_marker(rest.trim_start()).is_some() {
            fence = fence_marker(rest.trim_start());
            out.code(&rest);
            continue;
        }
        let (text, opens_comment) = without_comments(&rest);
        in_comment = opens_comment;
        for converted in convert_line(&text).split('\n') {
            out.text(converted);
        }
    }
    out.finish()
}

/// The converted body, one line at a time. Runs of blank lines between text
/// become one; code keeps every line as written.
#[derive(Default)]
struct Output {
    text: String,
    blank: bool,
    started: bool,
}

impl Output {
    fn text(&mut self, line: &str) {
        if line.trim().is_empty() {
            // Blank lines before the first text and repeated ones go.
            if self.started && !self.blank {
                self.text.push('\n');
                self.blank = true;
            }
            return;
        }
        self.push(line);
    }

    fn code(&mut self, line: &str) {
        self.push(line);
    }

    fn push(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push('\n');
        self.blank = false;
        self.started = true;
    }

    /// The last line written was blank (or nothing was written yet).
    fn after_blank(&self) -> bool {
        self.blank || !self.started
    }

    fn finish(self) -> String {
        self.text.trim_end_matches('\n').to_string()
    }
}

/// The marker a line opening a fenced code block uses (```` ``` ```` or `~~~`).
fn fence_marker(line: &str) -> Option<String> {
    ["```", "~~~"].into_iter().find_map(|marker| {
        line.starts_with(marker).then(|| {
            line.chars()
                .take_while(|c| Some(*c) == marker.chars().next())
                .collect()
        })
    })
}

/// `line` without its HTML comments outside inline code, and whether a
/// comment it opens runs on past its end.
fn without_comments(line: &str) -> (String, bool) {
    let mut out = String::new();
    for (i, segment) in code_segments(line).into_iter().enumerate() {
        if i % 2 == 1 {
            out.push_str(segment);
            continue;
        }
        let mut rest = segment;
        loop {
            match rest.find("<!--") {
                Some(start) => {
                    out.push_str(&rest[..start]);
                    match rest[start..].find("-->") {
                        Some(end) => {
                            rest = &rest[start + end + 3..];
                            // `- [ ] <!-- id --> Text` reads `- [ ] Text`.
                            if out.ends_with(' ') {
                                rest = rest.trim_start();
                            }
                        }
                        None => return (out, true),
                    }
                }
                None => {
                    out.push_str(rest);
                    break;
                }
            }
        }
    }
    (out, false)
}

/// `line` split at inline code spans: even entries are text, odd ones are
/// code with its backticks.
fn code_segments(line: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let ticks = bytes[i..].iter().take_while(|b| **b == b'`').count();
            let fence = &line[i..i + ticks];
            if let Some(close) = line[i + ticks..].find(fence) {
                let end = i + ticks + close + ticks;
                segments.push(&line[start..i]);
                segments.push(&line[i..end]);
                start = end;
                i = end;
                continue;
            }
            i += ticks;
            continue;
        }
        i += 1;
    }
    segments.push(&line[start..]);
    segments
}

/// `line` converted; it may now hold several lines, separated by `\n`.
fn convert_line(line: &str) -> String {
    let rules = rules();
    // A line break inside a Markdown table row would end the table.
    let table_row = line.trim_start().starts_with('|');
    let mut out = String::new();
    for (i, segment) in code_segments(line).into_iter().enumerate() {
        if i % 2 == 1 {
            out.push_str(segment);
        } else {
            out.push_str(&convert_html(segment, table_row));
        }
    }
    // Lines without markup keep their trailing spaces (a line break).
    let changed = out != line;
    out.split('\n')
        .map(|part| {
            let task = rules.task.replace(part, |caps: &Captures| {
                let mark = if &caps[2] == " " { "☐" } else { "☑" };
                format!("{}{mark} ", &caps[1])
            });
            if changed {
                task.trim_end().to_string()
            } else {
                task.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn convert_html(text: &str, table_row: bool) -> String {
    let rules = rules();
    // Icons carry no meaning; an image's alt text is kept where it labels
    // something (a link drawn as a button). The space after an icon goes
    // with it, or `**<icon> Minor**` would read `** Minor**`, not bold.
    let alt = |markup: &str| match attribute(&rules.attribute_alt, markup) {
        Some(alt) => format!("{alt} "),
        None => String::new(),
    };
    let text = rules
        .picture
        .replace_all(text, |caps: &Captures| alt(&caps[1]));
    let text = rules
        .image
        .replace_all(&text, |caps: &Captures| alt(&caps[0]));
    let text = rules.code.replace_all(&text, "`$1`");
    let text = rules.strong.replace_all(&text, "**$1**");
    let text = rules.emphasis.replace_all(&text, "*$1*");
    // Tags that separate content keep it apart: `a<br>b` is two lines, not
    // `ab`, and list items read as a list.
    let (line_end, item) = if table_row { (" ", "") } else { ("\n", "- ") };
    let text = rules.line_end.replace_all(&text, line_end);
    let text = rules.cell_end.replace_all(&text, " ");
    let text = rules.list_item.replace_all(&text, item);
    let text = rules.wrapper.replace_all(&text, "");
    let text = rules.link.replace_all(&text, |caps: &Captures| {
        let label = caps[2].trim();
        match attribute(&rules.attribute_href, &caps[1]) {
            Some(href) if !label.is_empty() => format!("[{label}]({})", destination(&href)),
            _ => label.to_string(),
        }
    });
    let text = rules.summary.replace_all(&text, |caps: &Captures| {
        let title = caps[1].trim();
        if title.is_empty() || title.contains("**") {
            title.to_string()
        } else {
            format!("**{title}**")
        }
    });
    text.into_owned()
}

/// A link destination Markdown reads whole: in `<…>`, an unbalanced `)` in
/// the URL doesn't end it. A URL that can't go in `<…>` has its brackets and
/// spaces escaped instead.
fn destination(href: &str) -> String {
    if href.contains(['<', '>']) {
        href.replace('(', "%28")
            .replace(')', "%29")
            .replace(' ', "%20")
    } else {
        format!("<{href}>")
    }
}

fn attribute(rule: &Regex, tag: &str) -> Option<String> {
    rule.captures(tag)
        .map(|caps| caps[1].trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::readable;

    #[test]
    fn hidden_comments_and_icons_disappear() {
        let body = "<!-- coderabbit-ai-generated:v1 -->\n\n**<picture><img src=\"https://x/amber.svg\" width=\"16\" alt=\"\"></picture> Minor** · **Quick win**\n\n<!-- multi\nline -->\nText";
        assert_eq!(readable(body), "**Minor** · **Quick win**\n\nText");
    }

    #[test]
    fn details_read_as_a_heading_and_their_content() {
        let body = "<details>\n<summary><picture><img src=\"bot.svg\" alt=\"\"></picture> Prompt to fix issue</summary>\n<dl>\n<dd>\n\nFix it.\n\n</dd>\n</dl>\n</details>";
        assert_eq!(readable(body), "**Prompt to fix issue**\n\nFix it.");
        let strong = "<details>\n<summary><strong>Walkthrough</strong></summary>\nBody\n</details>";
        assert_eq!(readable(strong), "**Walkthrough**\nBody");
    }

    #[test]
    fn links_drawn_as_images_keep_their_label() {
        let body = "<a href=\"https://app.example/change\"><picture><source srcset=\"d.svg\"><img src=\"l.svg\" alt=\"Explain Change →\" height=\"32\"></picture></a>";
        assert_eq!(
            readable(body),
            "[Explain Change →](<https://app.example/change>)"
        );
    }

    #[test]
    fn a_bracket_in_a_link_does_not_end_it() {
        assert_eq!(
            readable("<a href=\"https://example.test/a)b\">docs</a>"),
            "[docs](<https://example.test/a)b>)"
        );
    }

    #[test]
    fn separating_tags_keep_content_apart() {
        assert_eq!(readable("before<br>after"), "before\nafter");
        assert_eq!(readable("<p>one</p><p>two</p>"), "one\ntwo");
        assert_eq!(readable("<ul><li>a</li><li>b</li></ul>"), "- a\n- b");
        // Inside a table row a line break would end the table.
        assert_eq!(readable("| x<br>y | z |"), "| x y | z |");
    }

    #[test]
    fn indented_code_is_left_exactly_as_written() {
        let body = "Example:\n\n    <!-- kept -->\n    <details><summary>x</summary></details>\n\nAfter <b>bold</b>";
        assert_eq!(
            readable(body),
            "Example:\n\n    <!-- kept -->\n    <details><summary>x</summary></details>\n\nAfter **bold**"
        );
    }

    #[test]
    fn blank_lines_in_code_are_kept() {
        let body = "```text\nfirst\n\n\nsecond\n```\n\n\n\nafter";
        assert_eq!(readable(body), "```text\nfirst\n\n\nsecond\n```\n\nafter");
    }

    #[test]
    fn inline_markup_becomes_markdown() {
        assert_eq!(
            readable(
                "<strong>Merge Risk:</strong> up to <code>1c7a9</code> · <em>observed</em><br>"
            ),
            "**Merge Risk:** up to `1c7a9` · *observed*"
        );
    }

    #[test]
    fn task_boxes_read_as_boxes() {
        let body = "- [ ] <!-- {\"checkboxId\":\"1\"} --> Ask to fix\n- [x] Done";
        assert_eq!(readable(body), "- ☐ Ask to fix\n- ☑ Done");
    }

    #[test]
    fn code_is_left_exactly_as_written() {
        let body = "Use `<details>` here.\n\n```html\n<!-- kept -->\n<details><summary>x</summary></details>\n```\nAfter `Vec<String>` and Vec<String>.";
        assert_eq!(readable(body), body);
    }

    #[test]
    fn plain_markdown_is_unchanged() {
        let body = "## Summary\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |";
        assert_eq!(readable(body), body);
    }
}
