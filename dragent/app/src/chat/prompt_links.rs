//! Links that open Dragent with a message written: `dragent://prompt?text=…`.
//! Opening one only fills the box of a new chat. It never sends, and it says
//! nothing about the agent or what that may do: whoever made the link could
//! be anyone.

use std::sync::Mutex;

/// Longer than this, other apps cut the link short.
const LONGEST: usize = 16_000;
/// More at once is a mistake somewhere, not a person clicking.
const MOST: usize = 5;

static WAITING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A link that fills the box with `text`; `None` when it is too long for one.
pub fn link_to(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.len() > LONGEST {
        return None;
    }
    let scheme = dragent_paths::url_scheme();
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("text", text);
    // A plus reads as a space only in some places, %20 in all.
    Some(format!(
        "{scheme}://prompt?{}",
        query.finish().replace('+', "%20")
    ))
}

/// Whether it is one of these links, a good one or not.
pub fn is_one(link: &str) -> bool {
    let after = link.strip_prefix(dragent_paths::url_scheme());
    let after = after.and_then(|rest| rest.strip_prefix("://prompt"));
    after.is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '/']))
}

/// The words `link` holds, with nothing in them the person couldn't see.
pub fn text_of(link: &str) -> Option<String> {
    if !is_one(link) {
        return None;
    }
    let url = url::Url::parse(link).ok()?;
    let (_, text) = url.query_pairs().find(|(name, _)| name == "text")?;
    if text.len() > LONGEST {
        return None;
    }
    let text = text.replace("\r\n", "\n");
    let text: String = text.chars().filter(|c| !is_hidden(*c)).collect();
    Some(text.trim().to_string()).filter(|text| !text.is_empty())
}

/// Draws as nothing, or turns the text around it: it could say something to
/// the agent that the person doesn't see.
fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c,
            '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
            | '\u{180B}'..='\u{180F}' | '\u{200B}' | '\u{200C}' | '\u{200E}' | '\u{200F}'
            | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FEFF}'
            | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Opened from another app: it waits here for a window.
pub fn push(link: &str) {
    let Some(text) = text_of(link) else {
        log::info!("[chat] a prompt link had nothing in it, or too much");
        return;
    };
    if let Ok(mut waiting) = WAITING.lock() {
        if waiting.len() < MOST {
            waiting.push(text);
        }
    }
}

pub fn take() -> Vec<String> {
    WAITING
        .lock()
        .map(|mut waiting| std::mem::take(&mut *waiting))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_brings_back_the_very_words() {
        let words = "Fix 1 + 1 & \"that\" #42\n\n```rs\nlet a = 100%;\n```\né 👍";
        let link = link_to(words).unwrap();
        assert!(is_one(&link) && !link.contains([' ', '\n', '+']));
        assert_eq!(text_of(&link).as_deref(), Some(words));
        assert_eq!(link_to("  "), None);
        assert_eq!(link_to(&"a".repeat(LONGEST + 1)), None);
    }

    #[test]
    fn it_holds_words_only_and_all_of_them_can_be_seen() {
        let scheme = dragent_paths::url_scheme();
        let link = |rest: &str| format!("{scheme}://prompt{rest}");
        assert_eq!(
            text_of(&link(
                "?access=full&send=1&text=Hi%E2%80%8B%E2%80%AE%F3%A0%81%81%1B%5B31m"
            ))
            .as_deref(),
            Some("Hi[31m")
        );
        assert_eq!(text_of(&link("?access=full")), None);
        assert_eq!(text_of(&link("er?text=Hi")), None);
        assert_eq!(text_of("https://example.com/prompt?text=Hi"), None);
        assert!(!is_one(&format!("{scheme}://automations/1")));
    }
}
