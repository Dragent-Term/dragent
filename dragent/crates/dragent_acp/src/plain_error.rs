//! An agent's error in the words a person can read.
//!
//! Agents pass on what their service answered: JSON, JSON inside a string of
//! other JSON, JSON behind "API Error: 400", or a web page. The one sentence
//! that says what went wrong is in there somewhere; this finds it, and tells
//! what sort of trouble it is so that the way out can be offered.

use serde_json::Value;

/// What sort of trouble an error is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The API key is missing or refused.
    Key,
    /// Not signed in, or signed out since.
    SignIn,
    /// The account's allowance or credit is used up.
    Limit,
    /// The service is overloaded or broken for now.
    Busy,
    /// The service can't be reached.
    Network,
    /// The conversation no longer fits the model.
    TooLong,
    /// The model isn't there, or not for this account.
    Model,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlainError {
    /// The sentence itself; empty when the agent gave none.
    pub words: String,
    pub kind: ErrorKind,
    /// The service's HTTP status, when it was passed on.
    pub status: Option<u16>,
}

/// Longer than this is a report, not a sentence.
const LONGEST: usize = 400;
/// JSON in JSON in JSON: nobody wraps deeper than this.
const DEEPEST: usize = 8;

/// What `raw` says, without the JSON around it.
pub fn plain_error(raw: &str) -> PlainError {
    let mut found = Found::default();
    let words = found.text(raw, 0).unwrap_or_default();
    let words = tidy(&words);
    let kind = kind_of(&words, &found);
    PlainError { words, kind, status: found.status }
}

/// `raw` as a line to show: its words, or itself when there are none to find.
pub fn plain_words(raw: &str) -> String {
    let words = plain_error(raw).words;
    if words.is_empty() { raw.trim().to_string() } else { words }
}

/// Whether `raw` carries JSON with an error's words in it.
pub fn is_wrapped(raw: &str) -> bool {
    raw.contains('{') && {
        let mut found = Found::default();
        found.text(raw, 0).is_some_and(|words| found.unwrapped && !words.is_empty())
    }
}

/// What is known besides the words.
#[derive(Default)]
struct Found {
    status: Option<u16>,
    /// The service's own names for the error, such as `overloaded_error`.
    names: String,
    unwrapped: bool,
}

impl Found {
    /// The words in `raw`. `None`: it is JSON that says nothing.
    fn text(&mut self, raw: &str, depth: usize) -> Option<String> {
        let raw = raw.trim();
        if depth > DEEPEST {
            return Some(raw.to_string());
        }
        for (at, _) in raw.match_indices(['{', '[']) {
            let mut parts = serde_json::Deserializer::from_str(&raw[at..]).into_iter::<Value>();
            let Some(Ok(value)) = parts.next() else {
                // Cut off before its end: what is whole further in may be
                // nothing but a detail of it.
                if let Some(words) = cut_off(&raw[at..]) {
                    self.status_in(&raw[..at]);
                    self.unwrapped = true;
                    return Some(words);
                }
                continue;
            };
            // "[1]" in a sentence is not an answer from a service.
            if !(value.is_object() || at == 0 && value.is_array()) {
                continue;
            }
            self.status_in(&raw[..at]);
            if let Some(words) = self.value(&value, depth + 1) {
                self.unwrapped = true;
                return Some(words);
            }
            // The whole of it is JSON without a word of explanation.
            if at == 0 && raw[parts.byte_offset()..].trim().is_empty() {
                return None;
            }
            let before = opening_off(&raw[..at]);
            return Some(if error_like(&value) { before } else { raw.to_string() });
        }
        self.status_in(raw);
        if let Some(title) = page_title(raw) {
            self.unwrapped = true;
            self.status_in(&format!("status {title}"));
            return Some(title);
        }
        Some(opening_off(raw))
    }

    fn value(&mut self, value: &Value, depth: usize) -> Option<String> {
        if depth > DEEPEST {
            return None;
        }
        match value {
            Value::String(text) => self.text(text, depth).filter(|words| !words.is_empty()),
            Value::Array(items) => items.iter().find_map(|item| self.value(item, depth + 1)),
            Value::Object(fields) => {
                for name in ["code", "status", "statusCode", "status_code", "http_code", "type", "reason"] {
                    match fields.get(name) {
                        Some(Value::Number(number)) => self.found_status(number.as_u64()),
                        Some(Value::String(name)) => {
                            match name.parse() {
                                Ok(number) => self.found_status(Some(number)),
                                Err(_) => {
                                    self.names.push_str(&name.to_lowercase());
                                    self.names.push(' ');
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // What a go-between was told says more than its own words.
                let told = fields.get("metadata").and_then(|more| more.get("raw"));
                let mut vague = None;
                let nested = ["error", "cause", "data", "message", "error_message", "errorMessage"];
                let words = ["error_description", "detail", "details", "errors", "msg", "description", "title"];
                let inner = nested.iter().chain(&words).filter_map(|name| fields.get(*name));
                for part in told.into_iter().chain(inner) {
                    // A bare name like "invalid_request" is not a sentence.
                    match self.value(part, depth + 1) {
                        Some(words) if !is_vague(&words) => return Some(words),
                        Some(words) => vague = vague.or(Some(words)),
                        None => {}
                    }
                }
                vague
            }
            _ => None,
        }
    }

    fn found_status(&mut self, number: Option<u64>) {
        if let Some(number) = number.filter(|number| (400..600).contains(number)) {
            self.status = Some(number as u16);
        }
    }

    /// "API Error: 529", "status code 401", "HTTP 503".
    fn status_in(&mut self, text: &str) {
        let lower = text.to_lowercase();
        let mut before = "";
        for word in lower.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()) {
            if word.len() == 3 && matches!(before, "error" | "status" | "code" | "http") {
                self.found_status(word.parse().ok());
            }
            before = word;
        }
    }
}

fn error_like(value: &Value) -> bool {
    ["error", "code", "status", "type"].iter().any(|name| value.get(*name).is_some())
}

/// Words that only say that something failed.
fn is_vague(words: &str) -> bool {
    let plain = words.trim().trim_end_matches('.').to_lowercase();
    !plain.contains(' ')
        || matches!(
            plain.as_str(),
            "internal error"
                | "internal server error"
                | "bad request"
                | "unknown error"
                | "an error occurred"
                | "provider returned error"
                | "request failed"
                | "server error"
        )
}

/// `text` without "API Error: 400" and the like in front.
fn opening_off(text: &str) -> String {
    let mut rest = text.trim();
    loop {
        let before = rest;
        for opening in ["api error", "error", "uncaught exception", "got status", "status code", "status", "http"] {
            let Some(start) = rest.get(..opening.len()) else { continue };
            if start.eq_ignore_ascii_case(opening) {
                let after = &rest[opening.len()..];
                let number = after.trim_start_matches([':', ' ']);
                if after.starts_with(':') || after != number && starts_with_status(number) {
                    rest = number;
                }
            }
        }
        if rest != text.trim() && starts_with_status(rest) {
            rest = rest[3..].trim_start_matches([':', ' ', '-', ',']);
        }
        if rest == before {
            return rest.trim_end_matches([':', ' ']).to_string();
        }
    }
}

fn starts_with_status(text: &str) -> bool {
    text.get(..3).and_then(|code| code.parse::<u16>().ok()).is_some_and(|code| (400..600).contains(&code))
        && !text[3..].starts_with(|c: char| c.is_alphanumeric())
}

/// The words of JSON that was cut off before its end.
fn cut_off(text: &str) -> Option<String> {
    if !text.contains('{') || !text.contains("message") {
        return None;
    }
    // Undo the escaping of JSON kept in a string, however deep.
    let mut flat = text.to_string();
    for _ in 0..DEEPEST {
        let next = flat.replace("\\\\", "\\").replace("\\\"", "\"").replace("\\n", "\n");
        if next == flat {
            break;
        }
        flat = next;
    }
    flat.match_indices("\"message\"").find_map(|(at, name)| {
        let after = flat[at + name.len()..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
        let words = after.split('"').next()?.trim();
        (!words.is_empty() && !words.starts_with(['{', '['])).then(|| words.to_string())
    })
}

/// What a web page sent in place of an answer calls itself.
fn page_title(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if !(lower.contains("<html") || lower.contains("<!doctype html")) {
        return None;
    }
    let start = lower.find("<title>")? + "<title>".len();
    let end = start + lower[start..].find("</title>")?;
    Some(text[start..end].trim().to_string())
}

/// A sentence or two: no program's own trail, no long report.
fn tidy(words: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for line in words.lines().map(str::trim_end) {
        let bare = line.trim_start();
        let trail = bare.starts_with("at ") && (bare.contains(':') || bare.contains('('));
        if !trail {
            kept.push(line);
        }
    }
    let kept = kept.join("\n");
    let kept = kept.trim();
    if kept == "[object Object]" {
        return String::new();
    }
    match kept.char_indices().nth(LONGEST) {
        None => kept.to_string(),
        Some((end, _)) => {
            let start = &kept[..end];
            let end = start.rfind([' ', '\n']).unwrap_or(end);
            format!("{}…", start[..end].trim_end())
        }
    }
}

fn kind_of(words: &str, found: &Found) -> ErrorKind {
    let text = format!("{} {}", words.to_lowercase(), found.names);
    let has = |any: &[&str]| any.iter().any(|part| text.contains(part));
    let word = |any: &[&str]| {
        text.split(|c: char| !c.is_alphanumeric()).any(|word| any.iter().any(|part| word.starts_with(part)))
    };
    let key = has(&["api key", "api_key", "apikey", "api-key"]);
    if has(&[
        "context_length", "context length", "context window", "maximum context", "prompt is too long",
        "input is too long", "context limit", "token count exceeds", "too many tokens",
    ]) {
        ErrorKind::TooLong
    } else if has(&["model_not_found"])
        || has(&["model"])
            && has(&["not found", "not exist", "not supported", "isn't available", "not available", "unknown model"])
    {
        ErrorKind::Model
    } else if key
        && (found.status == Some(401)
            || has(&["valid", "incorrect", "missing", "expired", "not found", "not set", "no api", "required", "must", "wrong", "denied"]))
    {
        ErrorKind::Key
    } else if found.status == Some(402)
        || has(&[
            "usage limit", "quota", "credit balance", "out of credits", "insufficient credits", "insufficient_credits",
            "insufficient balance", "resource_exhausted", "billing_error", "payment required",
        ])
        || has(&["hit your"]) && has(&["limit"])
    {
        ErrorKind::Limit
    } else if found.status != Some(401) && has(&[
        "fetch failed", "enotfound", "econnrefused", "econnreset", "etimedout", "getaddrinfo", "socket hang up",
        "network error", "connection refused", "connection reset", "connection error", "dns error",
        "error sending request", "unable to connect",
    ]) {
        ErrorKind::Network
    } else if found.status == Some(401)
        || word(&["authent", "authoriz", "unauth", "oauth"])
        || text.split(|c: char| !c.is_alphanumeric()).any(|word| word == "auth")
        || has(&["log in", "login", "logged in", "sign in", "signed in", "signed out", "invalid_grant"])
    {
        ErrorKind::SignIn
    } else if matches!(found.status, Some(429 | 500 | 502 | 503 | 504 | 529))
        || has(&["overloaded", "rate limit", "rate_limit", "too many requests", "high demand", "service unavailable", "temporarily unavailable"])
    {
        ErrorKind::Busy
    } else {
        ErrorKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> (String, ErrorKind) {
        let plain = plain_error(raw);
        (plain.words, plain.kind)
    }

    /// What Gemini CLI says to a key that isn't one, word for word.
    fn gemini() -> String {
        let inner = serde_json::json!({"error": {
            "code": 400,
            "message": "API key not valid. Please pass a valid API key.",
            "status": "INVALID_ARGUMENT",
            "details": [
                {"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "API_KEY_INVALID",
                 "domain": "googleapis.com", "metadata": {"service": "generativelanguage.googleapis.com"}},
                {"@type": "type.googleapis.com/google.rpc.LocalizedMessage", "locale": "en-US",
                 "message": "API key not valid. Please pass a valid API key."},
            ],
        }});
        let inner = serde_json::to_string_pretty(&inner).unwrap();
        serde_json::json!({"error": {"message": inner, "code": 400, "status": "Bad Request"}}).to_string()
    }

    #[test]
    fn json_in_json_is_read_to_the_sentence() {
        let plain = plain_error(&gemini());
        assert_eq!(plain.words, "API key not valid. Please pass a valid API key.");
        assert_eq!(plain.kind, ErrorKind::Key);
        assert_eq!(plain.status, Some(400));
        assert!(is_wrapped(&gemini()));
    }

    #[test]
    fn json_cut_off_anywhere_after_the_sentence_is_still_read() {
        let raw = gemini();
        let from = raw.find("valid API key.").unwrap() + "valid API key.".len() + 3;
        for end in (from..raw.len()).step_by(7) {
            assert!(plain_error(&raw[..end]).words.starts_with("API key not valid."), "{}", &raw[..end]);
        }
    }

    #[test]
    fn every_agents_way_of_failing() {
        for (raw, words, kind) in [
            (
                r#"API Error: 529 {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
                "Overloaded",
                ErrorKind::Busy,
            ),
            (
                r#"API Error: 401 {"type":"error","error":{"type":"authentication_error","message":"OAuth token has expired."}} · Please run /login"#,
                "OAuth token has expired.",
                ErrorKind::SignIn,
            ),
            (
                r#"{"error":{"message":"Incorrect API key provided: sk-12.","type":"invalid_request_error","code":"invalid_api_key"}}"#,
                "Incorrect API key provided: sk-12.",
                ErrorKind::Key,
            ),
            (
                r#"{"detail":"The 'gpt-9' model is not supported when using Codex with a ChatGPT account."}"#,
                "The 'gpt-9' model is not supported when using Codex with a ChatGPT account.",
                ErrorKind::Model,
            ),
            (
                r#"{"error":{"message":"Provider returned error","code":429,"metadata":{"raw":"{\"error\":{\"message\":\"Slow down, please.\"}}"}}}"#,
                "Slow down, please.",
                ErrorKind::Busy,
            ),
            (
                r#"{"message":"Internal error","data":{"details":"You exceeded your current quota."}}"#,
                "You exceeded your current quota.",
                ErrorKind::Limit,
            ),
            (
                r#"[{"error":{"code":503,"message":"The model is overloaded. Try later.","status":"UNAVAILABLE"}}]"#,
                "The model is overloaded. Try later.",
                ErrorKind::Busy,
            ),
            ("TypeError: fetch failed\n    at node:internal/deps/undici:1:2", "TypeError: fetch failed", ErrorKind::Network),
            ("API Error: 400 prompt is too long: 210000 tokens", "prompt is too long: 210000 tokens", ErrorKind::TooLong),
            ("Error: Please run /login", "Please run /login", ErrorKind::SignIn),
            (
                "OAuth token refresh failed: fetch failed",
                "OAuth token refresh failed: fetch failed",
                ErrorKind::Network,
            ),
            (
                "<!DOCTYPE html><html><head><title>502 Bad Gateway</title></head></html>",
                "502 Bad Gateway",
                ErrorKind::Busy,
            ),
        ] {
            assert_eq!(read(raw), (words.to_string(), kind), "{raw}");
        }
    }

    #[test]
    fn nothing_said_is_nothing_shown() {
        let plain = plain_error(r#"{"error":{"code":500}}"#);
        assert_eq!((plain.words.as_str(), plain.kind, plain.status), ("", ErrorKind::Busy, Some(500)));
        assert_eq!(plain_error("[object Object]").words, "");
        assert_eq!(plain_error("").words, "");
    }

    #[test]
    fn ordinary_words_stay_as_they_are() {
        for words in [
            "The agent reached its limit of steps for one turn.",
            "Couldn't read {name} in [1]",
            r#"The tool was given {"path":"a.txt"} twice"#,
            "Written by the author of it",
            "Error handling is missing",
        ] {
            assert_eq!(read(words), (words.to_string(), ErrorKind::Other));
            assert!(!is_wrapped(words), "{words}");
        }
    }

    #[test]
    fn a_long_report_is_cut_between_words() {
        let words = plain_error(&"né word ".repeat(200)).words;
        assert!(words.ends_with('…') && words.chars().count() <= LONGEST + 1, "{words}");
    }
}
