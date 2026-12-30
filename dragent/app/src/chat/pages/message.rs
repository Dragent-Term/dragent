//! What a page is allowed to tell us, and how tall it may become.
//!
//! The bridge in [`super::document`] posts JSON strings. [`parse`] keeps the
//! few messages a page may send and drops everything else. [`HeightLimit`]
//! keeps a page that keeps growing by itself from growing forever.

use std::collections::VecDeque;

use serde_json::Value;

/// The tallest a page may report, before the block's own 640 px limit.
pub const MAX_HEIGHT: f32 = 20_000.0;
/// The longest image address we carry back (a `data:` image is the page).
pub const MAX_IMAGE_BYTES: usize = 1_500_000;
/// The longest link we carry back.
pub const MAX_LINK_CHARS: usize = 2048;

/// The longest question or answer a button in a page gives.
pub const MAX_PICK_CHARS: usize = 300;

/// One message from a page.
#[derive(Clone, Debug, PartialEq)]
pub enum PageMessage {
    /// The page's content height, already clamped.
    Height(f32),
    /// A link was clicked; only http(s).
    OpenLink(String),
    /// An image was clicked.
    OpenImage {
        url: String,
        width: u32,
        height: u32,
    },
    /// A button that chooses something was clicked: what it answers, and with
    /// what. Only words: they go with the person's next message if they send it.
    Pick { question: String, answer: String },
    /// Escape was pressed in the page.
    Escape,
    /// The person clicked or typed in it.
    Used,
    /// Scrolling the page has no use for, in points; positive towards the end.
    Wheel(f32),
}

/// A link we are willing to open: http or https, plain text, not too long.
pub fn is_web_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && url.len() <= MAX_LINK_CHARS
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && url::Url::parse(url)
            .map(|parsed| matches!(parsed.scheme(), "http" | "https"))
            .unwrap_or(false)
}

/// An image we are willing to open: a `data:` image, since a page has no
/// network, not too long.
pub fn is_image_url(url: &str) -> bool {
    url.len() <= MAX_IMAGE_BYTES
        && url
            .get(..11)
            .map(|start| start.eq_ignore_ascii_case("data:image/"))
            .unwrap_or(false)
}

fn clamp_height(height: f64) -> Option<f32> {
    if !height.is_finite() {
        return None;
    }
    Some(height.clamp(0.0, MAX_HEIGHT as f64) as f32)
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// Read one bridge message; anything else, or anything malformed, is
/// ignored.
pub fn parse(text: &str) -> Option<PageMessage> {
    if text.len() > MAX_IMAGE_BYTES + 4096 {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    match object.get("kind")?.as_str()? {
        "height" => clamp_height(number(object.get("height")?)?).map(PageMessage::Height),
        "link" => {
            let url = object.get("url")?.as_str()?;
            is_web_link(url).then(|| PageMessage::OpenLink(url.to_string()))
        }
        "image" => {
            let url = object.get("url")?.as_str()?;
            if !is_image_url(url) {
                return None;
            }
            let side = |name: &str| {
                object
                    .get(name)
                    .and_then(number)
                    .map(|value| value.clamp(0.0, MAX_HEIGHT as f64) as u32)
                    .unwrap_or(0)
            };
            Some(PageMessage::OpenImage {
                url: url.to_string(),
                width: side("width"),
                height: side("height"),
            })
        }
        "pick" => {
            let words = |name: &str| {
                let words = object.get(name)?.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
                (!words.is_empty() && words.chars().count() <= MAX_PICK_CHARS).then_some(words)
            };
            Some(PageMessage::Pick { question: words("question")?, answer: words("answer")? })
        }
        "escape" => Some(PageMessage::Escape),
        "used" => Some(PageMessage::Used),
        "wheel" => {
            let by = number(object.get("by")?)?;
            Some(PageMessage::Wheel(by.clamp(-2_000.0, 2_000.0) as f32))
        }
        _ => None,
    }
}

/// A script error reported by the preview bridge.
pub fn script_error(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    if object.get("kind")?.as_str()? != "error" {
        return None;
    }
    let message = object.get("message")?.as_str()?;
    let message: String = message.chars().take(500).collect();
    (!message.trim().is_empty()).then_some(message)
}

/// Stop a page that keeps growing by itself.
///
/// Every reported height is remembered with its time. A page that climbs by
/// more than [`CLIMB`] within [`WINDOW_MS`] without a click is frozen where
/// it was: an animation or a late image is slower than that, a runaway loop
/// is not. A click starts over, because the person asked for the change.
#[derive(Debug, Default)]
pub struct HeightLimit {
    seen: VecDeque<(u64, f32)>,
    frozen: Option<f32>,
}

impl HeightLimit {
    /// Growth inside one window that counts as runaway.
    pub const CLIMB: f32 = 2_000.0;
    /// The window growth is measured over.
    pub const WINDOW_MS: u64 = 1_000;
    /// At least this many increases before a freeze is possible.
    pub const STEPS: usize = 8;

    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the page is frozen now.
    pub fn frozen(&self) -> Option<f32> {
        self.frozen
    }

    /// The height to use for a page that just reported `height`.
    pub fn observe(&mut self, height: f32, now_ms: u64, clicked: bool) -> f32 {
        let height = height.clamp(0.0, MAX_HEIGHT);
        if clicked {
            self.frozen = None;
            self.seen.clear();
            self.seen.push_back((now_ms, height));
            return height;
        }
        if let Some(frozen) = self.frozen {
            return frozen;
        }
        while let Some((at, _)) = self.seen.front() {
            if now_ms.saturating_sub(*at) <= Self::WINDOW_MS {
                break;
            }
            self.seen.pop_front();
        }
        self.seen.push_back((now_ms, height));
        if let Some((at, base)) = self.seen.front().copied() {
            let climbing = height - base;
            let steps = self.seen.len();
            if steps >= Self::STEPS
                && climbing > Self::CLIMB
                && now_ms.saturating_sub(at) <= Self::WINDOW_MS
            {
                self.frozen = Some(height);
            }
        }
        if height >= MAX_HEIGHT {
            self.frozen = Some(MAX_HEIGHT);
        }
        height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_messages_are_read() {
        assert_eq!(
            parse(r#"{"kind":"height","height":321.4}"#),
            Some(PageMessage::Height(321.4))
        );
        assert_eq!(
            parse(r#"{"kind":"link","url":"https://example.com/a?b=1"}"#),
            Some(PageMessage::OpenLink("https://example.com/a?b=1".into()))
        );
        assert_eq!(parse(r#"{"kind":"escape"}"#), Some(PageMessage::Escape));
        assert_eq!(parse(r#"{"kind":"used"}"#), Some(PageMessage::Used));
        assert_eq!(parse(r#"{"kind":"wheel","by":-9e9}"#), Some(PageMessage::Wheel(-2_000.0)));
        assert!(matches!(
            parse(r#"{"kind":"image","url":"data:image/png;base64,AAAA","width":4,"height":3}"#),
            Some(PageMessage::OpenImage {
                width: 4,
                height: 3,
                ..
            })
        ));
    }

    #[test]
    fn anything_else_is_ignored() {
        for text in [
            "",
            "hello",
            r#"{"kind":"focus"}"#,
            r#"{"kind":"zoom","step":1}"#,
            r#"{"kind":"error","message":"boom"}"#,
            r#"{"kind":42}"#,
            r#"not json"#,
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_choice_is_a_few_words_on_one_line() {
        assert_eq!(
            parse(r#"{"kind":"pick","question":"Which\n one?","answer":" A "}"#),
            Some(PageMessage::Pick { question: "Which one?".into(), answer: "A".into() })
        );
        assert_eq!(parse(r#"{"kind":"pick","question":"Which?","answer":" "}"#), None);
        let long = format!(r#"{{"kind":"pick","question":"q","answer":"{}"}}"#, "a".repeat(301));
        assert_eq!(parse(&long), None);
    }

    #[test]
    fn only_http_and_https_links_open() {
        for good in ["http://a.test", "https://a.test/x"] {
            assert!(is_web_link(good), "{good}");
        }
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "mailto:a@b.test",
            "https://a.test/a b",
            "HTTPS://",
        ] {
            assert!(!is_web_link(bad), "{bad}");
        }
        let long = format!("https://a.test/{}", "x".repeat(MAX_LINK_CHARS));
        assert!(!is_web_link(&long));
        assert_eq!(
            parse(r#"{"kind":"link","url":"javascript:alert(1)"}"#),
            None
        );
    }

    #[test]
    fn only_data_images_open() {
        assert!(is_image_url("data:image/png;base64,AAAA"));
        assert!(!is_image_url("https://a.test/cat.png"));
        assert!(!is_image_url("file:///etc/passwd"));
        assert!(!is_image_url("data:text/html,hi"));
        assert_eq!(
            parse(r#"{"kind":"image","url":"https://a.test/x.png","width":1,"height":1}"#),
            None
        );
    }

    #[test]
    fn heights_are_clamped() {
        assert_eq!(
            parse(r#"{"kind":"height","height":-5}"#),
            Some(PageMessage::Height(0.0))
        );
        assert_eq!(
            parse(&format!(
                r#"{{"kind":"height","height":{}}}"#,
                MAX_HEIGHT + 500.0
            )),
            Some(PageMessage::Height(MAX_HEIGHT))
        );
        assert_eq!(parse(r#"{"kind":"height","height":"tall"}"#), None);
    }

    #[test]
    fn a_page_that_grows_by_itself_is_frozen() {
        let mut limit = HeightLimit::new();
        let mut height = 100.0;
        for step in 0..40 {
            height = limit.observe(height, step * 25, false);
            if limit.frozen().is_some() {
                break;
            }
            height += 400.0;
        }
        let frozen = limit.frozen().expect("a runaway page freezes");
        // Once frozen, later reports change nothing.
        assert_eq!(limit.observe(19_000.0, 5_000, false), frozen);
        assert_eq!(limit.observe(19_500.0, 6_000, false), frozen);
    }

    #[test]
    fn ordinary_growth_and_clicks_are_not_frozen() {
        let mut limit = HeightLimit::new();
        // A slow, small growth: an image arriving, a line of text.
        assert_eq!(limit.observe(120.0, 0, false), 120.0);
        assert_eq!(limit.observe(160.0, 400, false), 160.0);
        assert_eq!(limit.observe(180.0, 900, false), 180.0);
        assert_eq!(limit.frozen(), None);

        // Fast growth after a click is the person's doing.
        let mut clicked = HeightLimit::new();
        let mut height = 200.0;
        for step in 0..30 {
            height = clicked.observe(height, step * 10, true);
            height += 500.0;
        }
        assert_eq!(clicked.frozen(), None);
    }

    #[test]
    fn a_page_at_the_top_limit_is_frozen_there() {
        let mut limit = HeightLimit::new();
        assert_eq!(limit.observe(MAX_HEIGHT + 10.0, 0, false), MAX_HEIGHT);
        assert_eq!(limit.frozen(), Some(MAX_HEIGHT));
    }
}
