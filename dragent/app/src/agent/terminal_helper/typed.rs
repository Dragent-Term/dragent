//! Passwords typed as part of a command: found by the way the command is
//! written, and remembered while Dragent runs, so they are known again in
//! what a later command prints. They are never written anywhere.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::RwLock;

use super::secrets::{is_random, mask, names_a_secret, Known};

/// Longer than this it is a pasted file, not a command.
const LONGEST: usize = 64 * 1024;
const MOST_REMEMBERED: usize = 200;
/// Shorter, or a mere word of this length, it would be found all over.
const SHORTEST: usize = 4;
const SURE: usize = 6;

static REMEMBERED: RwLock<Vec<Known>> = RwLock::new(Vec::new());

/// Remember the passwords in `command`, which is about to run.
pub(crate) fn note(command: &str) {
    let found: Vec<Known> = spans(command)
        .into_iter()
        .map(|span| Known { value: plain(&command[span.at]), name: span.name })
        .filter(|known| worth_knowing(&known.value))
        .collect();
    if found.is_empty() {
        return;
    }
    let mut remembered = REMEMBERED.write().unwrap_or_else(|poison| poison.into_inner());
    for known in found {
        remembered.retain(|old| old.value != known.value);
        remembered.push(known);
    }
    let excess = remembered.len().saturating_sub(MOST_REMEMBERED);
    remembered.drain(..excess);
}

pub(crate) fn remembered() -> Vec<Known> {
    REMEMBERED.read().unwrap_or_else(|poison| poison.into_inner()).clone()
}

fn worth_knowing(value: &str) -> bool {
    let length = value.chars().count();
    length >= SURE || (length >= SHORTEST && value.chars().any(|c| !c.is_alphabetic()))
}

/// `command` without the passwords in it, and how many there were.
pub(crate) fn hide(command: &str) -> (String, usize) {
    let mut text = command.to_string();
    let spans = spans(command);
    for span in spans.iter().rev() {
        text.replace_range(span.at.clone(), &format!("[hidden {}]", span.name));
    }
    let masked = mask(&text, &[]);
    (masked.text, spans.len() + masked.hidden)
}

/// As it is saved: also without a password typed in an earlier command.
pub(crate) fn hidden(command: &str) -> String {
    mask(&hide(command).0, &remembered()).text
}

/// Where a password stands in a command, without the quotes around it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    at: Range<usize>,
    name: String,
}

/// A word of a command as it is written, quotes and all.
#[derive(Clone, Copy)]
struct Word<'a> {
    at: usize,
    text: &'a str,
}

impl<'a> Word<'a> {
    fn from(self, skip: usize) -> Self {
        Self { at: self.at + skip, text: &self.text[skip..] }
    }

    fn is(self, one_of: &[&str]) -> bool {
        one_of.contains(&self.text)
    }
}

/// The value without its quotes and backslashes.
fn plain(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

/// The commands of a line, each with its words, and whether the one before it
/// is piped into it.
fn parts(command: &str) -> Vec<(Vec<Word<'_>>, bool)> {
    let mut parts = vec![(Vec::new(), false)];
    let (mut start, mut quote, mut escaped) = (None, None, false);
    let mut before = ' ';
    for (at, c) in command.char_indices().chain([(command.len(), '\n')]) {
        let end = at == command.len();
        if !end && escaped {
            escaped = false;
            continue;
        }
        if let Some(open) = quote.filter(|_| !end) {
            match c {
                '\\' if open == '"' => escaped = true,
                _ if c == open => quote = None,
                _ => {}
            }
            continue;
        }
        let splits = matches!(c, ';' | '|' | '&' | '\n' | '(' | ')') && !(c == '&' && matches!(before, '>' | '<'));
        if end || splits || c.is_whitespace() {
            if let Some(from) = start.take() {
                parts.last_mut().unwrap().0.push(Word { at: from, text: &command[from..at] });
            }
            if splits && !end {
                match parts.last_mut().unwrap() {
                    (words, piped) if words.is_empty() => *piped = false,
                    _ => parts.push((Vec::new(), c == '|')),
                }
            }
        } else {
            start.get_or_insert(at);
            match c {
                '\\' => escaped = true,
                '\'' | '"' => quote = Some(c),
                _ => {}
            }
        }
        before = c;
    }
    parts.retain(|(words, _)| !words.is_empty());
    parts
}

const SETS: [&str; 8] = ["export", "declare", "typeset", "readonly", "local", "env", "setenv", "setx"];
/// Put before a program, they run it.
const BEFORE: [&str; 7] = ["sudo", "env", "command", "exec", "nohup", "time", "doas"];

/// Options that stand for a password in these programs only.
fn short_options(program: &str, words: &[Word<'_>]) -> (&'static [&'static str], bool) {
    let logs_in = || words.iter().any(|word| word.is(&["login"]));
    // The option, and whether the password can only be written right after it.
    match program {
        "mysql" | "mysqldump" | "mysqladmin" | "mysqlimport" | "mariadb" | "mariadb-dump" | "mariadb-admin" | "7z" | "7za" | "7zz"
        | "rar" | "unrar" => (&["-p"], true),
        "sshpass" | "mongo" | "mongosh" | "mongodump" | "mongorestore" => (&["-p"], false),
        "redis-cli" | "valkey-cli" => (&["-a"], false),
        "sqlcmd" | "zip" | "unzip" => (&["-P"], false),
        "ldapsearch" | "ldapadd" | "ldapmodify" => (&["-w"], false),
        "security" => (&["-w", "-p"], false),
        "docker" | "podman" | "helm" | "az" | "oc" | "nerdctl" | "buildah" | "skopeo" if logs_in() => (&["-p"], false),
        _ => (&[], false),
    }
}

/// `words` read a password from what is piped into them.
fn takes_a_password(words: &[Word<'_>]) -> bool {
    let has = |one_of: &[&str]| words.iter().any(|word| word.is(one_of));
    has(&["--password-stdin", "--with-token", "chpasswd", "passwd", "cryptsetup", "kinit", "smbpasswd"])
        || (has(&["sudo"]) && has(&["-S", "--stdin", "-kS", "-Sk"]))
        || (has(&["secret", "secrets"]) && has(&["set", "put", "create", "add"]))
        || (has(&["vercel"]) && has(&["env"]) && has(&["add"]))
}

fn spans(command: &str) -> Vec<Span> {
    if command.len() > LONGEST {
        return Vec::new();
    }
    let mut found = Found { spans: Vec::new() };
    let parts = parts(command);
    for (index, (words, _)) in parts.iter().enumerate() {
        let feeds = parts.get(index + 1).is_some_and(|(next, piped)| *piped && takes_a_password(next));
        in_part(words, feeds, &mut found);
    }
    let mut spans = found.spans;
    spans.sort_by_key(|span| (span.at.start, std::cmp::Reverse(span.at.end)));
    let mut until = 0;
    spans.retain(|span| {
        let fits = span.at.start >= until;
        if fits {
            until = span.at.end;
        }
        fits
    });
    spans
}

struct Found {
    spans: Vec<Span>,
}

impl Found {
    /// `value` is a password called `name`, unless it only says where one is.
    fn add(&mut self, name: &str, value: Word<'_>) {
        let (at, text) = inside(value);
        let points = text.starts_with(['$', '`', '<', '>', '@']) || text.starts_with("[hidden");
        let empty = matches!(text, "" | "true" | "false" | "null" | "none");
        if !points && !empty {
            self.spans.push(Span { at: at..at + text.len(), name: name.to_string() });
        }
    }
}

/// Without the quotes around it.
fn inside(word: Word<'_>) -> (usize, &str) {
    for quote in ['"', '\''] {
        if let Some(rest) = word.text.strip_prefix(quote) {
            return (word.at + 1, rest.split(quote).next().unwrap_or(rest));
        }
    }
    (word.at, word.text)
}

fn in_part(words: &[Word<'_>], feeds: bool, found: &mut Found) {
    let first = words.iter().position(|word| !(word.is(&BEFORE) || word.text.starts_with('-') || is_assignment(word.text)));
    let first = first.unwrap_or(words.len());
    let program = words.get(first).map_or("", |word| word.text.rsplit('/').next().unwrap_or(word.text));
    let rest = words.get(first + 1..).unwrap_or_default();
    let sets = SETS.contains(&program);
    let (short, only_joined) = short_options(program, rest);

    for (index, word) in words.iter().enumerate() {
        let next = words.get(index + 1).copied();
        let assigns = index < first || (sets && index > first);
        if let Some((name, value)) = assigned(*word) {
            if names_a_secret(name) || (assigns && is_assignment(word.text) && looks_like_one(name, value)) {
                found.add(name, value);
                continue;
            }
        }
        // `--db-password hunter2`
        if let Some(option) = word.text.strip_prefix('-').map(|option| option.trim_start_matches('-')) {
            let tells = ["stdin", "file", "path", "id", "name", "env", "var", "type", "length", "policy"];
            let last = option.rsplit('-').next().unwrap_or(option);
            let named = option.len() > 1 && names_a_secret(option) && !option.starts_with("no-") && !tells.contains(&last);
            if let Some(value) = next.filter(|next| named && !option.contains('=') && !next.text.starts_with('-')) {
                found.add("password", value);
            }
        }
        if index > first {
            for option in short {
                if word.text == *option && !only_joined {
                    if let Some(value) = next {
                        found.add("password", value);
                    }
                } else if word.text.starts_with(option) && word.text.len() > option.len() {
                    found.add("password", word.from(option.len()));
                }
            }
        }
        if word.text == "<<<" && takes_a_password(words) {
            if let Some(value) = next {
                found.add("password", value);
            }
        }
        if let Some(value) = word.text.strip_prefix("pass:").filter(|_| program == "openssl") {
            found.add("password", word.from(word.text.len() - value.len()));
        }
    }

    // `set -x DB_PASSWORD hunter2`, `config set registry:_authToken abc`
    let setter = matches!(program, "set" | "setenv" | "setx") || rest.iter().any(|word| word.is(&["set", "config", "put"]));
    if setter {
        for pair in rest.windows(2) {
            let name = pair[0].text.rsplit(['/', ':', '.']).next().unwrap_or_default();
            let is_verb = pair[0].is(&["secret", "secrets", "password", "passwd"]) && pair[1].is(&["set", "put", "create", "add"]);
            if !is_verb && !pair[0].text.starts_with('-') && !name.contains('=') && names_a_secret(name) && !pair[1].text.starts_with('-') {
                found.add(name, pair[1]);
            }
        }
        // `gh secret set NAME --body abc`
        if rest.iter().any(|word| word.is(&["secret", "secrets"])) {
            for pair in rest.windows(2).filter(|pair| pair[0].is(&["--body", "-b", "--value"])) {
                found.add("secret", pair[1]);
            }
        }
    }
    if feeds && matches!(program, "echo" | "printf" | "print") {
        for word in rest.iter().filter(|word| !word.text.starts_with('-') && !word.text.contains('%')) {
            found.add("password", *word);
        }
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// `NAME=value`, also at the end of `--set auth.password=x` and
/// `https://x.dev?token=x`: the first name that is a secret's, or the first.
fn assigned(word: Word<'_>) -> Option<(&str, Word<'_>)> {
    let mut first = None;
    let mut from = 0;
    for (at, _) in word.text.match_indices('=') {
        let name = word.text[from..at].rsplit(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))).next();
        let name = name.unwrap_or_default().trim_start_matches('-');
        from = at + 1;
        if name.is_empty() {
            continue;
        }
        let value = word.from(at + 1);
        if names_a_secret(name) {
            // In an address the next setting begins at `&`.
            let ends = value.text.find('&').filter(|_| !value.text.starts_with(['"', '\'']));
            return Some((name, Word { at: value.at, text: &value.text[..ends.unwrap_or(value.text.len())] }));
        }
        first.get_or_insert((name, value));
    }
    first
}

/// What a variable with an ordinary name is set to looks like a password:
/// `MY_LOGIN=hunter2`, not `NODE_ENV=test`, a folder, an address or a version.
fn looks_like_one(name: &str, value: Word<'_>) -> bool {
    let (_, value) = inside(value);
    let ordinary = matches!(name, "PATH" | "PS1" | "PWD" | "HOME" | "SHELL" | "TERM" | "LANG" | "EDITOR" | "HOSTNAME");
    let is_place = value.starts_with(['/', '~', '.', '-', '$']) || value.contains("://") || value.contains(':');
    if ordinary || is_place || value.contains(char::is_whitespace) {
        return false;
    }
    let has = |test: fn(char) -> bool| value.chars().any(test);
    let (letters, digits) = (has(|c| c.is_alphabetic()), has(|c| c.is_ascii_digit()));
    let odd = value.contains(['!', '#', '%', '^', '*', '?', '\\']);
    let word = value.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '@' | '!' | '#' | '%' | '^' | '*' | '?' | '\\'));
    value.len() >= SURE && ((letters && digits && word) || (letters && odd) || is_random(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_in_a_command_are_hidden_however_they_are_written() {
        for (command, want) in [
            ("export password=hunter2", "export password=[hidden password]"),
            ("export API_KEY=abc", "export API_KEY=[hidden API_KEY]"),
            ("export DB_PASSWORD='blue horse' && ls", "export DB_PASSWORD='[hidden DB_PASSWORD]' && ls"),
            ("export A=1 pin_token=xy", "export A=1 pin_token=[hidden pin_token]"),
            ("export MY_LOGIN=hunter2", "export MY_LOGIN=[hidden MY_LOGIN]"),
            ("MY_LOGIN=hunter2 npm test", "MY_LOGIN=[hidden MY_LOGIN] npm test"),
            ("mysql -u root -phunter2 shop", "mysql -u root -p[hidden password] shop"),
            ("sudo mysqldump -p'a b' shop", "sudo mysqldump -p'[hidden password]' shop"),
            ("sshpass -p hunter2 ssh me@x -p 22", "sshpass -p [hidden password] ssh me@x -p [hidden password]"),
            ("sshpass -phunter2 ssh me@x", "sshpass -p[hidden password] ssh me@x"),
            ("echo hunter2 | sudo -S ls", "echo [hidden password] | sudo -S ls"),
            ("echo -n \"hunter2\" | docker login -u me --password-stdin", "echo -n \"[hidden password]\" | docker login -u me --password-stdin"),
            ("docker login -u me -p hunter2", "docker login -u me -p [hidden password]"),
            ("sudo -S ls <<< hunter2", "sudo -S ls <<< [hidden password]"),
            ("set -gx DB_PASSWORD hunter2", "set -gx DB_PASSWORD [hidden DB_PASSWORD]"),
            ("redis-cli -a hunter2 ping", "redis-cli -a [hidden password] ping"),
            ("npm config set //registry.npmjs.org/:_authToken abc", "npm config set //registry.npmjs.org/:_authToken [hidden _authToken]"),
            ("helm install x --set auth.password=blue", "helm install x --set auth.password=[hidden auth.password]"),
            ("gh secret set DEPLOY --body blue", "gh secret set DEPLOY --body [hidden secret]"),
            ("deploy --db-password blue --dry-run", "deploy --db-password [hidden password] --dry-run"),
            ("curl 'https://x.dev?token=abc&a=1'", "curl 'https://x.dev?token=[hidden token]&a=1'"), // made up; gitleaks:allow
            ("export DATABASE_URL=postgres://me:hunter2@db/x", "export DATABASE_URL=postgres://me:[hidden password]@db/x"),
            ("curl -H 'Authorization: Bearer abc123def456' x.dev", "curl -H 'Authorization: Bearer [hidden token]' x.dev"),
            ("openssl enc -k x -pass pass:blue", "openssl enc -k x -pass [hidden password]"),
        ] {
            assert_eq!(hidden(command), want);
            assert!(hide(command).1 > 0, "{command}");
        }
    }

    #[test]
    fn other_commands_stay_as_they_are() {
        for command in [
            "export NODE_ENV=production", "export PATH=$HOME/bin:$PATH", "export DB_PASSWORD=$OTHER", "export TOKEN=$(cat token)",
            "export PORT=3000", "export VERSION=1.20.3", "export HOST=db.internal", "export JAVA_HOME=/opt/java17",
            "NODE_OPTIONS=--max-old-space-size=4096 npm start", "docker run -p 8080:80 web", "mkdir -p a/b1", "ssh -p 2222 me@x",
            "mysql -u root -p shop", "echo hunter2 | grep h", "git commit -m 'fix the password form'", "cd seever", "npm run biuld",
            "docker login --password-stdin", "MAX_TOKENS=4096 x", "ls 2>&1 | head",
            "git log --author=me2024x", "echo 'don", "", "=", "a==b", "| | ;", "set -e", "psql -p 5432", "cargo test token::parses",
        ] {
            assert_eq!(hide(command), (command.to_string(), 0));
        }
    }

    #[test]
    fn a_typed_password_is_known_in_what_comes_later() {
        note("export SHOP_PASSWORD='violet horse' SHOP_PIN_TOKEN=93a1 SHOP_SECRET=blue");
        let known = remembered();
        let out = mask("login as me with violet horse failed, pin 93a1, not 193a12, blue sky", &known).text;
        assert_eq!(out, "login as me with [hidden SHOP_PASSWORD] failed, pin [hidden SHOP_PIN_TOKEN], not 193a12, blue sky");
        assert_eq!(hidden("login 'violet horse'"), "login '[hidden SHOP_PASSWORD]'");
    }
}
