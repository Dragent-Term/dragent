//! Passwords, keys and tokens, taken out of words before an agent gets them. It hides what it recognises, which is never everything.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::{Captures, Regex};

/// A project's settings files are small; more than this isn't one.
const MAX_ENV_FILE: u64 = 256 * 1024;
const SHORTEST_KNOWN: usize = 6;

/// A value that must not be seen, and the name it goes by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Masked {
    pub text: String,
    /// How many values were taken out.
    pub hidden: usize,
}

struct Rules {
    private_key: Regex,
    key: Regex,
    bearer: Regex,
    address: Regex,
    login_flag: Regex,
    flag: Regex,
    named: Regex,
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let rule = |pattern: &str| Regex::new(pattern).expect("a valid pattern");
        Rules {
            private_key: rule(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----|\z)"),
            key: rule(concat!(
                r"\b(?:sk-[A-Za-z0-9_-]{16,}|[srp]k_(?:live|test)_[A-Za-z0-9]{12,}|whsec_[A-Za-z0-9+/=]{16,}",
                r"|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|glpat-[A-Za-z0-9_-]{16,}",
                r"|xox[abeoprs]-[A-Za-z0-9-]{10,}|xapp-[A-Za-z0-9-]{10,}|(?:AKIA|ASIA)[0-9A-Z]{16}",
                r"|AIza[0-9A-Za-z_-]{35}|ya29\.[A-Za-z0-9_-]{16,}|npm_[A-Za-z0-9]{30,}|pypi-[A-Za-z0-9_-]{30,}",
                r"|hf_[A-Za-z0-9]{24,}|SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}|dop_v1_[a-f0-9]{32,}",
                r"|shp(?:at|ca|pa|ss)_[a-fA-F0-9]{32}|lin_api_[A-Za-z0-9]{20,}|sbp_[a-f0-9]{32,}",
                r"|eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+)",
            )),
            bearer: rule(r"(?i)\b(bearer|basic)(\s+)([A-Za-z0-9._~+/=-]{8,})"),
            address: rule(r"([A-Za-z][A-Za-z0-9+.-]*://[^\s/:@]*:)([^\s@/]+)(@)"),
            login_flag: rule(r"(\s(?:-u|--user)[ =]+[^\s:]+:)(\S+)"),
            flag: rule(r#"(?i)(\s--?[a-z-]*(?:password|passwd|passphrase|secret|token|api-?key)[a-z-]*(?:\s+|=)["']?)([^\s"'-][^\s"']*)"#),
            named: rule(r#"([A-Za-z][A-Za-z0-9_.-]*)(["']?\s*[:=]\s*)("[^"\n]*"|'[^'\n]*'|[^\s"',;&]+)"#),
        }
    })
}

/// `text` without the secrets in it: the `known` ones, and what looks like one.
pub fn mask(text: &str, known: &[Known]) -> Masked {
    let rules = rules();
    let mut hidden = 0;
    let mut text = text.to_string();
    for known in known {
        let (without, found) = replaced(&text, known);
        (text, hidden) = (without, hidden + found);
    }
    let mut swap = |rule: &Regex, with: &dyn Fn(&Captures<'_>) -> Option<String>| {
        let swapped = rule
            .replace_all(&text, |found: &Captures<'_>| match with(found) {
                Some(new) => {
                    hidden += 1;
                    new
                }
                None => found[0].to_string(),
            })
            .into_owned();
        text = swapped;
    };
    swap(&rules.private_key, &|_| Some(put("private key")));
    swap(&rules.key, &|_| Some(put("key")));
    swap(&rules.bearer, &|found| {
        // "Basic information" is only words.
        let sure = found[3].chars().any(|c| c.is_ascii_digit() || c == '=');
        sure.then(|| format!("{}{}{}", &found[1], &found[2], put("token")))
    });
    swap(&rules.address, &|found| {
        (!is_put(&found[2])).then(|| format!("{}{}{}", &found[1], put("password"), &found[3]))
    });
    swap(&rules.login_flag, &|found| {
        (!is_put(&found[2])).then(|| format!("{}{}", &found[1], put("password")))
    });
    swap(&rules.flag, &|found| {
        (!is_put(&found[2])).then(|| format!("{}{}", &found[1], put("password")))
    });
    swap(&rules.named, &|found| {
        let (name, value) = (&found[1], &found[3]);
        let bare = value.trim_matches(['"', '\'']);
        let quote = if value.len() > bare.len() { &value[..1] } else { "" };
        (names_a_secret(name) && !is_put(bare) && is_a_value(name, bare, !quote.is_empty()))
            .then(|| format!("{name}{}{quote}{}{quote}", &found[2], put(name)))
    });
    Masked { text, hidden }
}

/// A short value counts only where it stands alone.
fn replaced(text: &str, known: &Known) -> (String, usize) {
    let alone = known.value.chars().count() < SHORTEST_KNOWN;
    let (mut out, mut from, mut found) = (String::with_capacity(text.len()), 0, 0);
    for (at, value) in text.match_indices(&known.value) {
        let end = at + value.len();
        let joined = text[..at].ends_with(char::is_alphanumeric) || text[end..].starts_with(char::is_alphanumeric);
        if value.is_empty() || (alone && joined) {
            continue;
        }
        out += &text[from..at];
        out += &put(&known.name);
        (from, found) = (end, found + 1);
    }
    out += &text[from..];
    (out, found)
}

fn put(name: &str) -> String {
    format!("[hidden {name}]")
}

fn is_put(value: &str) -> bool {
    value.starts_with("[hidden")
}

/// `name` is what a password, key or token is called.
pub fn names_a_secret(name: &str) -> bool {
    // aB → a_b, so `apiKey` reads as `api_key`.
    let mut words = String::with_capacity(name.len() + 4);
    let mut lower = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && lower {
            words.push('_');
        }
        lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        words.push(if matches!(c, '-' | '.') { '_' } else { c.to_ascii_lowercase() });
    }
    let words: Vec<&str> = words.split('_').collect();
    let pair = |first: &str, second: &str| words.windows(2).any(|two| two == [first, second]);
    let last = words.last().copied().unwrap_or_default();
    words.iter().any(|word| {
        matches!(*word, "password" | "passwd" | "passphrase" | "secret" | "secrets" | "apikey" | "credential" | "credentials" | "dsn")
    }) || matches!(last, "token" | "pass" | "auth" | "pat" | "pw")
        || (last == "pwd" && words.len() > 1 && words[0] != "old")
        || (last == "key" && ["api", "access", "private", "encryption", "signing", "master", "service", "secret", "auth"].iter().any(|first| pair(first, "key")))
}

/// `value` can be a secret, not code or a word: a compiler's
/// "expected token: `;`" stays as it is.
fn is_a_value(name: &str, value: &str, quoted: bool) -> bool {
    let as_setting = name.chars().any(|c| c.is_ascii_uppercase())
        && !name.chars().any(|c| c.is_ascii_lowercase());
    if value.is_empty() || matches!(value, "true" | "false" | "null" | "none" | "None" | "undefined") {
        return false;
    }
    if value.starts_with(['$', '<', '{', '(']) {
        return false;
    }
    if as_setting {
        return value.chars().any(char::is_alphanumeric);
    }
    let digits = value.chars().any(|c| c.is_ascii_digit());
    let plain = value.chars().all(|c| c.is_alphanumeric() || "_-+/=.!@#%^*~:".contains(c));
    plain && !value.contains("::") && ((quoted && value.len() >= 4) || (digits && value.len() >= 8))
}

/// The secrets of the project `folder` is in: what its `.env` files and the
/// environment say. Reads the disk.
pub fn known_in(folder: &Path) -> Vec<Known> {
    let mut known: Vec<Known> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, value)| names_a_secret(name) && value.len() >= 8)
        .map(|(name, value)| Known { name, value })
        .collect();
    for file in env_files(folder) {
        let small = std::fs::metadata(&file).is_ok_and(|about| about.is_file() && about.len() <= MAX_ENV_FILE);
        if let Some(text) = small.then(|| std::fs::read_to_string(&file).ok()).flatten() {
            known.extend(from_env_file(&text));
        }
    }
    tidy(known)
}

/// Longest first, so one that contains another goes whole.
pub fn tidy(mut known: Vec<Known>) -> Vec<Known> {
    known.sort_by(|a, b| b.value.len().cmp(&a.value.len()).then_with(|| a.value.cmp(&b.value)));
    known.dedup_by(|a, b| a.value == b.value);
    known
}

/// `.env`, `.env.local`… in `folder` and up to the top of its project.
fn env_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for folder in folder.ancestors().take(12) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let example = ["example", "sample", "template"].iter().any(|word| name.contains(word));
            if (name == ".env" || name.starts_with(".env.") || name == ".envrc") && !example {
                files.push(entry.path());
            }
        }
        if folder.join(".git").exists() {
            break;
        }
    }
    files
}

fn from_env_file(text: &str) -> Vec<Known> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("export ").unwrap_or(line);
            let (name, value) = line.split_once('=')?;
            let name = name.trim();
            if name.starts_with('#') {
                return None;
            }
            let value = value.trim();
            let value = match value.chars().next() {
                Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
                _ => value.split(" #").next().unwrap_or_default().trim(),
            };
            let named = names_a_secret(name) && value.len() >= SHORTEST_KNOWN;
            (named || is_random(value)).then(|| Known { name: name.to_string(), value: value.to_string() })
        })
        .collect()
}

/// Letters and digits mixed, long, and not an address or a path.
pub fn is_random(value: &str) -> bool {
    value.len() >= 20
        && value.chars().all(|c| c.is_ascii_alphanumeric() || "_-+/=.".contains(c))
        && value.chars().any(|c| c.is_ascii_digit())
        && value.chars().any(|c| c.is_ascii_alphabetic())
        && !value.starts_with(['/', '.'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(text: &str) -> String {
        mask(text, &[]).text
    }

    #[test]
    fn secrets_are_taken_out() {
        let ghp = format!("ghp_{}", "a1".repeat(18));
        let cases = [
            (format!("remote: bad credentials {ghp}"), "remote: bad credentials [hidden key]"),
            ("Authorization: Bearer abc123def456".into(), "Authorization: Bearer [hidden token]"),
            ("postgres://me:hunter2@db:5432/x".into(), "postgres://me:[hidden password]@db:5432/x"),
            ("curl -u me:hunter2 https://x.dev".into(), "curl -u me:[hidden password] https://x.dev"), // made up; gitleaks:allow
            ("deploy --token abcdef --dry-run".into(), "deploy --token [hidden password] --dry-run"),
            ("DB_PASSWORD=hunter2 npm test".into(), "DB_PASSWORD=[hidden DB_PASSWORD] npm test"),
            (r#"{"apiKey": "abcd1234", "port": 80}"#.into(), r#"{"apiKey": "[hidden apiKey]", "port": 80}"#),
            (
                "-----BEGIN RSA PRIVATE KEY-----\nMIIE\nabc\n-----END RSA PRIVATE KEY-----\nok".into(),
                "[hidden private key]\nok",
            ),
        ];
        for (text, want) in cases {
            assert_eq!(masked(&text), want);
            assert!(mask(&text, &[]).hidden >= 1);
        }
    }

    #[test]
    fn ordinary_output_stays_as_it_is() {
        for text in [
            "error: expected token: `;`, found `}`",
            "SyntaxError: Unexpected token: u in JSON at position 0",
            "password: String,",
            "let token = parser.next()?;",
            "MAX_TOKENS=4096",
            "PWD=/Users/me/project",
            "secret: None",
            "Basic information about https://example.com:8080/path",
            "src/auth.rs:12:5: error[E0308]: mismatched types",
            "TOKEN=$GITHUB_TOKEN make",
            "key: value",
        ] {
            assert_eq!(mask(text, &[]), Masked { text: text.into(), hidden: 0 });
        }
    }

    #[test]
    fn what_the_projects_settings_say_is_hidden_wherever_it_shows() {
        let project = std::env::temp_dir().join(format!("dragent-masking-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(project.join(".git")).unwrap();
        std::fs::create_dir(project.join("api")).unwrap();
        std::fs::write(
            project.join(".env.local"),
            "# DB_PASSWORD=older-one\nexport DB_PASSWORD='blue horse'\nPORT=3000\nCODE=ab12cd34ef56ab78cd90 # note\n",
        )
        .unwrap();
        std::fs::write(project.join(".env.example"), "DB_PASSWORD=change-me\n").unwrap();
        let known = known_in(&project.join("api"));
        assert!(known.iter().any(|known| known.name == "CODE"));
        assert!(!known.iter().any(|known| known.value == "change-me" || known.value == "older-one"));
        let out = mask("login failed for me/blue horse on 3000 (ab12cd34ef56ab78cd90)", &known);
        assert_eq!(out.text, "login failed for me/[hidden DB_PASSWORD] on 3000 ([hidden CODE])");
        assert_eq!(out.hidden, 2);
        let _ = std::fs::remove_dir_all(project);
    }
}
