//! Web links other apps open with Dragent, when it is the default browser.
//! They can arrive before there is a window, so they wait here for one.

use std::sync::Mutex;

static WAITING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// More than this at once is a mistake somewhere, not a person clicking.
const MOST: usize = 20;

/// A web address another app opened with Dragent.
pub fn is_web(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

pub fn push(url: String) {
    if let Ok(mut waiting) = WAITING.lock() {
        if waiting.len() < MOST {
            waiting.push(url);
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
    fn only_web_addresses_are_taken() {
        assert!(is_web("https://github.com/x?a=1"));
        assert!(is_web("HTTP://localhost:3000"));
        assert!(!is_web("dragent://automations/1"));
        assert!(!is_web("file:///etc/passwd"));
        assert!(!is_web("javascript:alert(1)"));
    }
}
