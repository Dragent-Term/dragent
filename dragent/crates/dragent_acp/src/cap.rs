//! One tool's result can't fill the saved conversation.

/// The most text kept from one tool's result.
pub(crate) const RESULT_BYTES: usize = 64 * 1024;

/// The largest start of a line at or before `at`.
fn line_start_before(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    match text[..at].rfind('\n') {
        Some(end) => end + 1,
        None => 0,
    }
}

/// The smallest start of a line at or after `at`.
fn line_start_after(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    match text[at..].find('\n') {
        Some(end) => at + end + 1,
        None => text.len(),
    }
}

/// `text`, cut in the middle when longer than `max`: both ends stay, and a
/// line says how many lines were left out. Whole lines where there are any.
pub(crate) fn capped(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    // Room for "… 12345 lines left out …\n".
    let keep = max.saturating_sub(32);
    let head = line_start_before(text, keep * 3 / 5);
    let tail = line_start_after(text, text.len() - (keep - keep * 3 / 5));
    if head == 0 && tail >= text.len() {
        // One huge line: cut by characters instead.
        let mut end = max.saturating_sub(1);
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        return format!("{}…", &text[..end]);
    }
    let left = text[head..tail].lines().count();
    let marker = match left {
        0 => String::new(),
        1 => "… 1 line left out …\n".to_string(),
        n => format!("… {n} lines left out …\n"),
    };
    format!("{}{}{}", &text[..head], marker, &text[tail..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_result_keeps_both_ends_and_says_what_is_missing() {
        let text: String = (0..5_000).map(|i| format!("line {i}\n")).collect();
        let cut = capped(&text, 4_000);
        assert!(cut.len() <= 4_000);
        assert!(cut.starts_with("line 0\n"));
        assert!(cut.ends_with("line 4999\n"));
        let marker = cut
            .lines()
            .find(|line| line.contains("lines left out"))
            .expect("a line saying what is missing");
        let left: usize = marker
            .split_whitespace()
            .nth(1)
            .and_then(|n| n.parse().ok())
            .unwrap();
        let kept = cut.lines().filter(|line| !line.contains("left out")).count();
        assert_eq!(kept + left, 5_000);
        // Short text is untouched.
        assert_eq!(capped("a\nb", 100), "a\nb");
    }
}
