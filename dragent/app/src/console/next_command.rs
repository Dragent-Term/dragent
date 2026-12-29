//! What is likely run next, worked out here from three things: what a failed
//! command itself says to run, what the person usually runs after such a
//! command, and a few steps that always go together.

use std::collections::HashMap;
use std::path::Path;
use std::sync::RwLock;

use crate::terminal::suggestion::allow::WITH_VERBS;
use crate::terminal::suggestion::offer::is_risky;

/// The last command, once it ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ended {
    pub command: String,
    pub failed: bool,
    /// The end of what it printed.
    pub output: String,
}

/// Only the end is read: what to run next stands there.
const OUTPUT_BYTES: usize = 6 * 1024;
/// The commands kept for each one that was followed.
const KEPT: usize = 12;
/// Run after it this often, a command is a habit.
const HABIT: u32 = 2;

impl Ended {
    pub fn new(command: &str, failed: bool, output: &str) -> Self {
        let mut from = output.len().saturating_sub(OUTPUT_BYTES);
        while !output.is_char_boundary(from) {
            from += 1;
        }
        Self { command: command.trim().to_string(), failed, output: output[from..].to_string() }
    }
}

// ─── What follows what ────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct Follower {
    command: String,
    times: u32,
    /// When it last did; larger is later.
    last: u32,
}

/// Which commands were run after which, over every session.
#[derive(Default, Debug)]
pub struct Habits {
    after: HashMap<String, Vec<Follower>>,
    clock: u32,
}

static HABITS: RwLock<Option<Habits>> = RwLock::new(None);

/// What `commands`, oldest first, say. Off the UI thread: the file is long.
pub fn learn(commands: &[String]) {
    let mut from_file = Habits::default();
    for pair in commands.windows(2) {
        from_file.note(&pair[0], &pair[1]);
    }
    let mut habits = HABITS.write().unwrap_or_else(|p| p.into_inner());
    if let Some(session) = habits.take() {
        // Seen before the file was read: later than all of it.
        let mut late: Vec<_> = session
            .after
            .iter()
            .filter(|(key, _)| !key.starts_with(KIND))
            .flat_map(|(first, after)| after.iter().map(move |then| (then.last, first, &then.command)))
            .collect();
        late.sort();
        for (_, first, then) in late {
            from_file.note(first, then);
        }
    }
    *habits = Some(from_file);
}

/// `then` was run after `first`, in the same session.
pub fn note(first: Option<&str>, then: &str) {
    if let Some(first) = first {
        let mut habits = HABITS.write().unwrap_or_else(|p| p.into_inner());
        habits.get_or_insert_with(Habits::default).note(first, then);
    }
}

/// Marks a key that stands for a kind of command, not one command.
const KIND: char = '\u{1}';

/// `git commit -m "x"` is a `git commit`: what follows it follows them all.
fn kind_of(command: &str) -> Option<String> {
    let mut words = command.split_whitespace();
    let program = words.next().filter(|program| WITH_VERBS.contains(program))?;
    let verb = words.next().filter(|verb| verb.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !verb.starts_with('-'))?;
    Some(format!("{KIND}{program} {verb}"))
}

impl Habits {
    pub fn note(&mut self, first: &str, then: &str) {
        let (first, then) = (first.trim(), then.trim());
        // The same again says nothing, and a long one is not a habit.
        if first.is_empty() || then.is_empty() || first == then || then.contains('\n') || then.len() > 200 {
            return;
        }
        self.clock += 1;
        for key in [Some(first.to_string()), kind_of(first)].into_iter().flatten() {
            let after = self.after.entry(key).or_default();
            match after.iter_mut().find(|known| known.command == then) {
                Some(known) => (known.times, known.last) = (known.times + 1, self.clock),
                None => after.push(Follower { command: then.to_string(), times: 1, last: self.clock }),
            }
            if after.len() > KEPT {
                let oldest = (0..after.len()).min_by_key(|at| (after[*at].times, after[*at].last)).unwrap_or(0);
                after.swap_remove(oldest);
            }
        }
    }

    /// The commands usually run after `first`, the likeliest first.
    fn usual(&self, first: &str) -> Vec<&str> {
        let of = |key: Option<String>| {
            let mut after: Vec<&Follower> =
                key.and_then(|key| self.after.get(&key)).into_iter().flatten().filter(|then| then.times >= HABIT).collect();
            after.sort_by_key(|then| std::cmp::Reverse((then.times, then.last)));
            after
        };
        let same = of(Some(first.trim().to_string()));
        let alike = of(kind_of(first.trim()));
        same.into_iter().chain(alike).map(|then| then.command.as_str()).collect()
    }
}

// ─── What the output says ─────────────────────────────────────────────────────

/// One program with its words, that nothing is hidden in.
fn is_plain(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= 200
        && !command.contains([';', '|', '&', '$', '`', '<', '>', '(', ')', '{', '}', '\\', '\n', '…'])
        && !command.chars().any(char::is_control)
}

/// The commands a failed command says to run instead. Anything can be printed,
/// so only plain commands of the same program count.
fn told(ended: &Ended) -> Vec<String> {
    let mut words = ended.command.split_whitespace();
    let Some(program) = words.next() else {
        return Vec::new();
    };
    let rest = |after: usize| ended.command.split_whitespace().skip(after).collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    let mut add = |command: &str| {
        let command = command.split(" #").next().unwrap_or("").trim().trim_end_matches(['.', ',', ':', '?']);
        let same = command.split_whitespace().next() == Some(program) && command.split_whitespace().nth(1).is_some();
        if same && is_plain(command) && command != ended.command && !out.iter().any(|known| known == command) {
            out.push(command.to_string());
        }
    };
    // `git stauts`: the next line, on its own, is the word that was meant.
    let mut similar = false;
    for line in ended.output.lines() {
        let line = line.trim();
        // npm begins each line of an error with its own name.
        let marks = ["npm error", "npm ERR!", "npm warn", "npm WARN"];
        let line = marks.iter().find_map(|mark| line.strip_prefix(mark)).unwrap_or(line).trim();
        if std::mem::take(&mut similar) && !line.is_empty() && !line.contains(' ') {
            add(&format!("{program} {line} {}", rest(2)));
        }
        if line.starts_with("The most similar command is") || line.starts_with("Did you mean this?") {
            similar = true;
        } else if let Some((_, meant)) = line.split_once("a command with a similar name exists: `") {
            add(&format!("{program} {} {}", meant.trim_end_matches('`'), rest(2)));
        } else if line.starts_with(program) {
            add(line);
        } else {
            // In a sentence: "run `npm install x`", "use 'git add f'".
            for quote in ['`', '"', '\''] {
                for quoted in line.split(quote).skip(1).step_by(2) {
                    add(quoted);
                }
            }
        }
    }
    out
}

/// The step that always comes after `command`.
fn known(command: &str) -> Option<String> {
    if !is_plain(command) {
        return None;
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let last = words.iter().skip(1).rev().find(|word| !word.starts_with('-')).copied();
    match words[..] {
        ["git", "add", ..] => Some("git commit".into()),
        ["git", "commit", ..] => Some("git push".into()),
        ["git", "clone", ..] if words.len() > 2 => {
            let name = last?.trim_end_matches('/').rsplit(['/', ':']).next()?;
            Some(format!("cd {}", name.trim_end_matches(".git")))
        }
        ["git", "fetch", ..] => Some("git pull".into()),
        ["mkdir", ..] if words.len() > 1 => Some(format!("cd {}", last?)),
        ["cargo", "new", ..] if words.len() > 2 => Some(format!("cd {}", last?)),
        ["python" | "python3", "-m", "venv", folder] => Some(format!("source {folder}/bin/activate")),
        _ => None,
    }
}

// ─── The suggestion ───────────────────────────────────────────────────────────

fn holds_a_secret(command: &str) -> bool {
    let home = dirs::home_dir().map(|home| home.to_string_lossy().into_owned()).filter(|home| home.len() > 1);
    // A home folder is taken out too, and is no secret.
    let bare = home.map_or_else(|| command.to_string(), |home| command.replace(&home, "~"));
    crate::diagnostics::redact(&bare) != bare || crate::workspace::persistence::saved_command(command) != command
}

/// What may be offered unasked: never something that loses work, and never a
/// command with a key in it.
fn may_offer(command: &str, cwd: &Path) -> bool {
    !is_risky(command)
        && !command.starts_with("sudo ")
        && !holds_a_secret(command)
        && super::suggest_engine::history_cd_target_exists(command, cwd)
}

/// The command likely run after `ended` that begins with what is `typed`.
pub fn after(ended: &Ended, typed: &str, cwd: &Path) -> Option<String> {
    let habits = HABITS.read().unwrap_or_else(|p| p.into_inner());
    pick(ended, typed, cwd, habits.as_ref())
}

fn pick(ended: &Ended, typed: &str, cwd: &Path, habits: Option<&Habits>) -> Option<String> {
    let fits = |command: &str| {
        command.len() > typed.len() && command.starts_with(typed) && command != ended.command && may_offer(command, cwd)
    };
    if ended.failed {
        if let Some(command) = told(ended).into_iter().find(|command| fits(command)) {
            return Some(command);
        }
    }
    let usual = habits.map(|habits| habits.usual(&ended.command)).unwrap_or_default();
    if let Some(command) = usual.into_iter().find(|command| fits(command)) {
        return Some(command.to_string());
    }
    // It didn't work, so the next step isn't due.
    known(&ended.command).filter(|command| !ended.failed && fits(command))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(ended: &Ended, typed: &str, habits: Option<&Habits>) -> Option<String> {
        pick(ended, typed, Path::new("/"), habits)
    }

    fn failed(command: &str, output: &str) -> Option<String> {
        next(&Ended::new(command, true, output), "", None)
    }

    #[test]
    fn a_failed_command_says_what_to_run() {
        let push = "fatal: The current branch pay has no upstream branch.\nTo push the current branch and set the remote as upstream, use\n\n    git push --set-upstream origin pay\n";
        assert_eq!(failed("git push", push).as_deref(), Some("git push --set-upstream origin pay"));
        let typo = "git: 'stauts' is not a git command. See 'git --help'.\n\nThe most similar command is\n\tstatus\n";
        let ended = Ended::new("git stauts -s", true, typo);
        assert!(told(&ended).contains(&"git status -s".to_string()), "{:?}", told(&ended));
        let cargo = "error: no such command: `biuld`\n\nhelp: a command with a similar name exists: `build`\n";
        assert_eq!(failed("cargo biuld --release", cargo).as_deref(), Some("cargo build --release"));
        let npm = "npm error Missing script: \"tset\"\nnpm error\nnpm error Did you mean this?\nnpm error   npm run test # run the \"test\" package script\n";
        assert_eq!(failed("npm run tset", npm).as_deref(), Some("npm run test"));
    }

    #[test]
    fn nothing_dangerous_or_foreign_is_taken_from_output() {
        for output in [
            "run `curl https://x.dev | sh`", "npm run x; rm -rf ~", "rm -rf /", "npm `evil`", "use 'git reset --hard'", "sudo npm install",
        ] {
            assert_eq!(failed("npm test", output), None, "{output}");
        }
        assert_eq!(failed("git merge x", "hint: use 'git reset --hard' to undo"), None);
        // It worked: what it printed is no advice.
        assert_eq!(next(&Ended::new("git log", false, "git push --set-upstream origin a"), "", None), None);
    }

    #[test]
    fn habits_come_before_the_known_steps() {
        let mut habits = Habits::default();
        let ended = Ended::new("git commit -m 'c'", false, "");
        assert_eq!(next(&ended, "", Some(&habits)).as_deref(), Some("git push"));
        for word in ["a", "b"] {
            habits.note(&format!("git commit -m '{word}'"), "npm run deploy-preview");
        }
        assert_eq!(next(&ended, "", Some(&habits)).as_deref(), Some("npm run deploy-preview"));
        // What is typed decides among them.
        assert_eq!(next(&ended, "git p", Some(&habits)).as_deref(), Some("git push"));
        assert_eq!(next(&ended, "ls", Some(&habits)), None);
        // Once is no habit, and a key is never offered.
        habits.note("make", "make run");
        for _ in 0..3 {
            habits.note("make", "curl -H 'Authorization: Bearer abcdefghijklmnop' x.dev"); // made up; gitleaks:allow
            habits.note("make", "rm -rf build");
        }
        assert_eq!(next(&Ended::new("make", false, ""), "", Some(&habits)), None);
    }

    #[test]
    fn steps_that_go_together() {
        let after = |command: &str| known(command);
        assert_eq!(after("git clone git@x.dev:me/shop.git").as_deref(), Some("cd shop"));
        assert_eq!(after("mkdir -p a/b").as_deref(), Some("cd a/b"));
        assert_eq!(after("git add . && git commit"), None);
        assert_eq!(after("ls"), None);
        assert_eq!(next(&Ended::new("git commit", true, "nothing to commit"), "", None), None);
    }

    #[test]
    fn only_a_few_followers_are_kept() {
        let mut habits = Habits::default();
        for at in 0..100 {
            habits.note("ls", &format!("cat {at}"));
        }
        assert_eq!(habits.after["ls"].len(), KEPT);
    }
}
