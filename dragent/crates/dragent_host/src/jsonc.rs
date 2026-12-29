//! One value set or removed in a program's own JSON settings, everything
//! else in the file left exactly as the person has it: order, spacing and
//! comments, which many programs allow there.

use std::ops::Range;

use serde_json::Value;

/// What `text` says, comments and trailing commas read past.
pub fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(text)
        .ok()
        .or_else(|| serde_json::from_str(&without_comments(text)).ok())
}

/// `text` without `//` and `/* */` comments and trailing commas outside strings.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let (mut quoted, mut escaped) = (false, false);
    while let Some(c) = chars.next() {
        if quoted {
            quoted = escaped || c != '"';
            escaped = !escaped && c == '\\';
            out.push(c);
            continue;
        }
        match (c, chars.peek()) {
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            ('}' | ']', _) => {
                let kept = out.trim_end();
                if let Some(kept) = kept.strip_suffix(',') {
                    out.truncate(kept.len());
                }
                out.push(c);
            }
            _ => {
                quoted = c == '"';
                out.push(c);
            }
        }
    }
    out
}

/// The value at `path` in `value`.
pub fn at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |value, key| value.get(key))
}

struct Member {
    key: String,
    /// Where its name starts.
    start: usize,
    value: Range<usize>,
}

/// Past spaces and comments.
fn skip(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    loop {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let rest = &text[at..];
        at += match () {
            _ if rest.starts_with("//") => rest.find('\n').unwrap_or(rest.len()),
            _ if rest.starts_with("/*") => rest.find("*/").map_or(rest.len(), |end| end + 2),
            _ => return at,
        };
    }
}

fn string_end(text: &str, start: usize) -> Option<usize> {
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate().skip(start + 1) {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return Some(at + 1),
            _ => {}
        }
    }
    None
}

fn value_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    match bytes.get(start)? {
        b'"' => string_end(text, start),
        b'{' | b'[' => {
            let (mut at, mut depth) = (start, 0);
            loop {
                match bytes.get(at)? {
                    b'"' => {
                        at = string_end(text, at)?;
                        continue;
                    }
                    b'/' => {
                        at = skip(text, at).max(at + 1);
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => depth -= 1,
                    _ => {}
                }
                at += 1;
                if depth == 0 {
                    return Some(at);
                }
            }
        }
        _ => {
            let ends = |byte: &u8| matches!(byte, b',' | b'}' | b']' | b'/') || byte.is_ascii_whitespace();
            Some(bytes[start..].iter().position(ends).map_or(text.len(), |len| start + len))
        }
    }
}

/// The members of the object that opens at `open`.
fn members(text: &str, open: usize) -> Option<Vec<Member>> {
    let mut found = Vec::new();
    let mut at = skip(text, open + 1);
    while text[at..].starts_with('"') {
        let end = string_end(text, at)?;
        let colon = skip(text, end);
        let value = skip(text, text[colon..].starts_with(':').then_some(colon + 1)?);
        let value = value..value_end(text, value)?;
        let after = skip(text, value.end);
        let key = serde_json::from_str(&text[at..end]).ok()?;
        found.push(Member { key, start: at, value });
        at = if text[after..].starts_with(',') { skip(text, after + 1) } else { after };
    }
    text[at..].starts_with('}').then_some(found)
}

/// The spaces its line begins with.
fn indent(text: &str, at: usize) -> &str {
    let line = &text[text[..at].rfind('\n').map_or(0, |end| end + 1)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// `text` with `path` set to `value`, or without it for `None`. `None` when
/// the file can't be understood well enough to change nothing else.
pub fn change(text: &str, path: &[&str], value: Option<&Value>) -> Option<String> {
    let before = match text.trim().is_empty() {
        true => Value::Object(Default::default()),
        false => parse(text)?,
    };
    if !before.is_object() || path.is_empty() {
        return None;
    }
    let changed = match value {
        Some(value) => set(text, path, value)?,
        None => remove(text, path)?,
    };
    let after = parse(&changed)?;
    let only_that = at(&after, path) == value && pruned(after, path) == pruned(before, path);
    only_that.then_some(changed)
}

fn set(text: &str, path: &[&str], value: &Value) -> Option<String> {
    let line = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if text.trim().is_empty() {
        return Some(format!("{{{line}  {}{line}}}{line}", nested(path, value, "  ", line)));
    }
    let mut open = skip(text, text.len() - text.trim_start_matches('\u{feff}').len());
    for (depth, key) in path.iter().enumerate() {
        let there = members(text, open)?;
        let Some(member) = there.iter().find(|member| member.key == *key) else {
            let rest = &path[depth..];
            let (instead_of, added) = match there.last() {
                Some(last) => {
                    let own_line = text[..last.start].trim_end_matches([' ', '\t']).ends_with('\n');
                    let spaces = indent(text, last.start);
                    let member = nested(rest, value, spaces, line);
                    let end = last.value.end;
                    // A note behind the last one stays behind it.
                    let note = text[end..].find(line).map(|len| &text[end..end + len]);
                    if let Some(note) = note.filter(|note| own_line && !note.contains("/*") && !note.contains('}')) {
                        let comma = text[skip(text, end)..].starts_with(',');
                        let (before, after) = if comma { ("", ",") } else { (",", "") };
                        (end..end + note.len(), format!("{before}{note}{line}{spaces}{member}{after}"))
                    } else {
                        let between = if own_line { format!("{line}{spaces}") } else { " ".into() };
                        (end..end, format!(",{between}{member}"))
                    }
                }
                None => {
                    let outer = indent(text, open);
                    let spaces = format!("{outer}  ");
                    let after = if text[open + 1..].trim_start_matches([' ', '\t']).starts_with(['\n', '\r']) {
                        String::new()
                    } else {
                        format!("{line}{outer}")
                    };
                    (open + 1..open + 1, format!("{line}{spaces}{}{after}", nested(rest, value, &spaces, line)))
                }
            };
            return Some(format!("{}{added}{}", &text[..instead_of.start], &text[instead_of.end..]));
        };
        if depth + 1 == path.len() {
            return Some(format!("{}{value}{}", &text[..member.value.start], &text[member.value.end..]));
        }
        open = member.value.start;
        if !text[open..].starts_with('{') {
            return None;
        }
    }
    None
}

/// `"a": {"b": value}` for the path a, b, its lines indented after `spaces`.
fn nested(path: &[&str], value: &Value, spaces: &str, line: &str) -> String {
    let Some((key, rest)) = path.split_first() else { return value.to_string() };
    let key = Value::from(*key);
    if rest.is_empty() {
        return format!("{key}: {value}");
    }
    let inner = format!("{spaces}  ");
    format!("{key}: {{{line}{inner}{}{line}{spaces}}}", nested(rest, value, &inner, line))
}

fn remove(text: &str, path: &[&str]) -> Option<String> {
    if text.trim().is_empty() {
        return Some(text.to_string());
    }
    let mut open = skip(text, text.len() - text.trim_start_matches('\u{feff}').len());
    for (depth, key) in path.iter().enumerate() {
        let there = members(text, open)?;
        let Some(index) = there.iter().position(|member| member.key == *key) else {
            return Some(text.to_string());
        };
        let member = &there[index];
        // What only held it goes with it.
        let holds_one = there.len() == 1 && !text[open..member.start].contains('/');
        if depth + 1 < path.len() {
            open = member.value.start;
            if !text[open..].starts_with('{') {
                return Some(text.to_string());
            }
            continue;
        }
        if holds_one && depth > 0 {
            return remove(text, &path[..depth]);
        }
        let comma = skip(text, member.value.end);
        if text[comma..].starts_with(',') {
            let rest = &text[comma + 1..];
            let rest = rest.trim_start_matches([' ', '\t']);
            // On a line of its own, its line goes.
            let from = text[..member.start].trim_end_matches([' ', '\t']).len();
            let own_line = text[..from].ends_with('\n') && rest.starts_with(['\n', '\r']);
            return Some(match own_line {
                true => format!("{}{}", &text[..from], rest.trim_start_matches('\r').strip_prefix('\n')?),
                false => format!("{}{rest}", &text[..member.start]),
            });
        }
        let from = text[..member.start].trim_end();
        let from = match index.checked_sub(1).map(|index| &there[index]) {
            // The comma before it goes, what is written after that stays.
            Some(last) => {
                let comma = skip(text, last.value.end);
                format!("{}{}", &text[..comma], &from[comma + 1..])
            }
            None => from.to_string(),
        };
        return Some(from + &text[member.value.end..]);
    }
    None
}

/// `value` without `path`, nor what only held it.
fn pruned(mut value: Value, path: &[&str]) -> Value {
    fn prune(value: &mut Value, path: &[&str]) {
        let (Some(object), Some((key, rest))) = (value.as_object_mut(), path.split_first()) else { return };
        let Some(inner) = object.get_mut(*key) else { return };
        if !rest.is_empty() {
            prune(inner, rest);
        }
        if rest.is_empty() || inner.as_object().is_some_and(|inner| inner.is_empty()) {
            object.remove(*key);
        }
    }
    prune(&mut value, path);
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: [&str; 2] = ["ui", "full"];

    #[test]
    fn a_value_is_added_changed_and_taken_out_again() {
        let on = Value::Bool(true);
        for text in [
            "{\n  \"a\": 1\n}\n",
            "{\n  // mine\n  \"a\": [1, 2], // two\n}\n",
            "{\"a\": \"}\\\"{\", \"b\": {\"c\": null}}",
            "{\n  \"ui\": {\n    \"theme\": \"x\"\n  },\n  \"a\": 1\n}",
            "{\n\t\"ui\": {\n\t\t\"theme\": \"x\" /* , */\n\t}\n}",
            "{\r\n  \"a\": 1\r\n}\r\n",
        ] {
            let added = change(text, &PATH, Some(&on)).expect(text);
            assert_eq!(at(&parse(&added).unwrap(), &PATH), Some(&on), "{added}");
            assert_eq!(change(&added, &PATH, None).expect(&added), text, "{added}");
            let off = change(&added, &PATH, Some(&Value::Bool(false))).unwrap();
            assert_eq!(off, added.replace("true", "false"));
        }
    }

    #[test]
    fn added_lines_look_like_the_others() {
        let on = Value::Bool(true);
        assert_eq!(
            change("{\n    \"a\": 1\n}", &PATH, Some(&on)).unwrap(),
            "{\n    \"a\": 1,\n    \"ui\": {\n      \"full\": true\n    }\n}"
        );
        for empty in ["", " \n", "{}", "{\n}"] {
            let text = change(empty, &["full"], Some(&on)).unwrap();
            assert_eq!(text.trim(), "{\n  \"full\": true\n}", "{empty:?}");
        }
        // In the middle, and the first of two.
        let text = "{\n  \"full\": true,\n  \"a\": 1\n}";
        assert_eq!(change(text, &["full"], None).unwrap(), "{\n  \"a\": 1\n}");
        assert_eq!(change("{\"full\": true, \"a\": 1}", &["full"], None).unwrap(), "{\"a\": 1}");
        // Nothing to take out.
        assert_eq!(change(text, &["b", "c"], None).unwrap(), text);
    }

    #[test]
    fn what_is_not_understood_is_left_alone() {
        let on = Value::Bool(true);
        for text in ["[1]", "{\"a\": ", "{\"ui\": 3}", "not json", "{\"a\" 1}"] {
            assert_eq!(change(text, &PATH, Some(&on)), None, "{text}");
        }
    }

    #[test]
    fn comments_and_trailing_commas_are_read_past() {
        let text = "{\n // no \"updates\"\n \"url\": \"https://x/*y*/\", /* a */\n \"b\": false,\n}";
        let value = parse(text).unwrap();
        assert_eq!(value["url"], "https://x/*y*/");
        assert_eq!(value["b"], false);
    }
}
