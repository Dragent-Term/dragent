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

struct Rules {
    picture: Regex,
    image: Regex,
    link: Regex,
    summary: Regex,
    strong: Regex,
    emphasis: Regex,
    code: Regex,
    wrapper: Regex,
    attribute_alt: Regex,
    attribute_href: Regex,
    task: Regex,
    blank_lines: Regex,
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
            wrapper: rule(&format!(r"(?i)</?(?:{WRAPPERS})\b[^>]*/?>")),
            attribute_alt: rule(r#"(?i)\balt\s*=\s*"([^"]*)""#),
            attribute_href: rule(r#"(?i)\bhref\s*=\s*"([^"]*)""#),
            task: rule(r"^(\s*[-*+]\s+)\[([ xX])\]\s"),
            blank_lines: rule(r"\n{3,}"),
        }
    })
}

/// `body` with its HTML turned into the Markdown it stands for.
pub(crate) fn readable(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut in_comment = false;
    let mut fence: Option<String> = None;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(marker) = &fence {
            out.push_str(line);
            out.push('\n');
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
        if !in_comment && fence_marker(rest.trim_start()).is_some() {
            fence = fence_marker(rest.trim_start());
            out.push_str(&rest);
            out.push('\n');
            continue;
        }
        let (text, opens_comment) = without_comments(&rest);
        in_comment = opens_comment;
        out.push_str(&convert_line(&text));
        out.push('\n');
    }
    let rules = rules();
    rules
        .blank_lines
        .replace_all(out.trim(), "\n\n")
        .into_owned()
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

fn convert_line(line: &str) -> String {
    let rules = rules();
    let mut out = String::new();
    for (i, segment) in code_segments(line).into_iter().enumerate() {
        if i % 2 == 1 {
            out.push_str(segment);
        } else {
            out.push_str(&convert_html(segment));
        }
    }
    let task = rules.task.replace(&out, |caps: &Captures| {
        let mark = if &caps[2] == " " { "☐" } else { "☑" };
        format!("{}{mark} ", &caps[1])
    });
    // A line that held only markup is empty now; keep it so paragraphs stay
    // apart. Lines without markup keep their trailing spaces (a line break).
    if task.trim().is_empty() {
        String::new()
    } else if task != line {
        task.trim_end().to_string()
    } else {
        task.into_owned()
    }
}

fn convert_html(text: &str) -> String {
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
    let text = rules.wrapper.replace_all(&text, "");
    let text = rules.link.replace_all(&text, |caps: &Captures| {
        let label = caps[2].trim();
        match attribute(&rules.attribute_href, &caps[1]) {
            Some(href) if !label.is_empty() => format!("[{label}]({href})"),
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
            "[Explain Change →](https://app.example/change)"
        );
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
