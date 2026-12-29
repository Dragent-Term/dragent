//! What the agent does for the card while it works by itself: its steps, the
//! files it changed, what it wants to be allowed, and what it left running.

use std::path::PathBuf;

use super::change::{Kind, Shown};

/// What there is to show of a piece of work.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub steps: Vec<Step>,
    /// What it said, all of it.
    pub said: Vec<Said>,
    /// The files it changed, in the order it first touched them.
    pub edited: Vec<Edited>,
    /// What waits for the person; the first one shows.
    pub wants: Vec<Want>,
    /// Still running beside it.
    pub jobs: Vec<Background>,
    /// The workspaces it made.
    pub made: Vec<super::crew::Made>,
    pub undo: Undo,
    /// Its chat, and the message that began this.
    pub at: Option<(uuid::Uuid, uuid::Uuid)>,
    /// The agent is at it now.
    pub busy: bool,
    /// Secrets that were kept from the agent.
    pub hidden: usize,
    /// Where it works: pictures it names are named from there.
    pub folder: Option<PathBuf>,
    /// The pictures its steps took or made.
    pub taken: Vec<Taken>,
    /// The live pages it answered with.
    pub pages: Vec<LivePage>,
}

/// A picture, and how many steps there were once it was there.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Taken {
    pub after: usize,
    pub path: PathBuf,
}

/// A page the agent made, kept with its chat; and how many steps and words
/// there were by then.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LivePage {
    pub after: usize,
    pub said: usize,
    pub id: uuid::Uuid,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Undo {
    /// There is nothing to put back, or no way to.
    #[default]
    No,
    Can,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Doing {
    Read,
    Change,
    Run,
    Search,
    Web,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Went {
    Now,
    Well,
    Badly,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Step {
    pub id: String,
    pub doing: Doing,
    /// The command, the file, what it looks for.
    pub about: String,
    pub went: Went,
}

/// Words the agent said in one go, and how many steps it had taken by then.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Said {
    pub after: usize,
    pub text: String,
}

/// A file the agent changed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Edited {
    pub name: String,
    pub lines: Vec<Shown>,
}

impl Edited {
    /// `diff` in the unified form; more of the same file goes below.
    pub fn add(&mut self, diff: &str) {
        let (mut old, mut new) = (1usize, 1usize);
        let mut inside = false;
        let mut lines = Vec::new();
        for line in diff.lines() {
            if let Some((from, to)) = line.strip_prefix("@@ -").and_then(|rest| rest.split_once(" +")) {
                let first = |part: &str| part.split([',', ' ']).next().and_then(|n| n.parse().ok()).unwrap_or(1);
                (old, new, inside) = (first(from), first(to), true);
                if !lines.is_empty() {
                    lines.push(None);
                }
                continue;
            }
            if !inside || line.starts_with('\\') {
                continue;
            }
            let words = line.get(1..).unwrap_or_default().to_string();
            lines.push(Some(match line.as_bytes().first() {
                Some(b'+') => {
                    new += 1;
                    (new - 1, Kind::New, words)
                }
                Some(b'-') => {
                    old += 1;
                    (old - 1, Kind::Gone, words)
                }
                _ => {
                    (old, new) = (old + 1, new + 1);
                    (new - 1, Kind::Same, words)
                }
            }));
        }
        if !self.lines.is_empty() && !lines.is_empty() {
            self.lines.push(None);
        }
        self.lines.extend(lines);
    }
}

/// Something the agent may not go on without.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub id: String,
    pub what: Wanted,
    /// The answers it takes, by the agent's own id.
    pub allow: Option<String>,
    pub refuse: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    Run {
        command: String,
        /// What "always allow" would allow.
        always: Option<String>,
    },
    Change(Vec<Edited>),
    /// Anything else, in the agent's words.
    Other(String),
    /// It asks something.
    Know(Vec<Asked>),
}

/// One question, with what can be picked and what was.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// The field it fills; empty: picking is the whole answer.
    pub field: String,
    pub question: String,
    pub options: Vec<Pick>,
    pub many: bool,
    /// Own words are an answer too.
    pub other: bool,
    pub given: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pick {
    pub value: String,
    pub label: String,
    pub about: String,
    pub on: bool,
}

/// Work the agent left running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Background {
    pub id: String,
    pub title: String,
}

impl Want {
    /// The question to be answered now.
    pub fn asked(&self) -> Option<&Asked> {
        match &self.what {
            Wanted::Know(all) => all.iter().find(|one| one.given.is_none()),
            _ => None,
        }
    }

    /// Takes `pick` as an answer, or `None` for what is ticked. True once
    /// everything is answered.
    pub fn answer(&mut self, pick: Option<usize>) -> bool {
        let Wanted::Know(all) = &mut self.what else {
            return false;
        };
        let Some(asked) = all.iter_mut().find(|one| one.given.is_none()) else {
            return true;
        };
        match pick {
            Some(at) if asked.many => {
                if let Some(option) = asked.options.get_mut(at) {
                    option.on = !option.on;
                }
                return false;
            }
            Some(at) => match asked.options.get(at) {
                Some(option) => asked.given = Some(vec![option.value.clone()]),
                None => return false,
            },
            None => {
                let on = asked.options.iter().filter(|option| option.on);
                asked.given = Some(on.map(|option| option.value.clone()).collect());
            }
        }
        all.iter().all(|one| one.given.is_some())
    }

    /// Takes the person's own words as the answer. `None`: that isn't an
    /// answer to this; else whether everything is answered.
    pub fn say(&mut self, words: &str) -> Option<bool> {
        let Wanted::Know(all) = &mut self.what else {
            return None;
        };
        let asked = all.iter_mut().find(|one| one.given.is_none())?;
        if !asked.other || asked.field.is_empty() {
            return None;
        }
        asked.given = Some(vec![words.to_string()]);
        Some(all.iter().all(|one| one.given.is_some()))
    }
}

impl Work {
    /// Pictures of step `id`, or of what it is at when that isn't a step of
    /// its own. True when they are new.
    pub fn took(&mut self, id: &str, pictures: &[PathBuf]) -> bool {
        let known = self.steps.iter().position(|step| step.id == id);
        let after = known.map_or(self.steps.len(), |at| at + 1);
        let before = self.taken.len();
        for path in pictures {
            if self.taken.iter().all(|taken| taken.path != *path) {
                self.taken.push(Taken { after, path: path.clone() });
            }
        }
        self.taken.len() != before
    }

    /// The pictures of these steps.
    pub fn taken_in(&self, steps: &std::ops::Range<usize>) -> Vec<PathBuf> {
        let of = |taken: &&Taken| steps.contains(&taken.after.saturating_sub(1));
        self.taken.iter().filter(of).map(|taken| taken.path.clone()).collect()
    }

    /// More of its words; `anew`: they don't go on from the last ones.
    pub fn say(&mut self, words: &str, anew: bool) {
        match self.said.last_mut().filter(|_| !anew) {
            Some(last) => last.text += words,
            None => self.said.push(Said { after: self.steps.len(), text: words.to_string() }),
        }
    }

    /// What it is at now.
    pub fn now(&self) -> Option<&Step> {
        self.steps.iter().rev().find(|step| step.went == Went::Now)
    }

    /// The command it ran last, after its last change, and whether it went
    /// well: how it knows that it works.
    pub fn checked(&self) -> Option<(&str, bool)> {
        let changed = self.steps.iter().rposition(|step| step.doing == Doing::Change && step.went == Went::Well)?;
        let last = self.steps[changed + 1..].iter().rev().find(|step| {
            // Dragent's own commands start work; they check none.
            step.doing == Doing::Run && step.went != Went::Now && !step.about.contains("dragent ")
        })?;
        Some((&last.about, last.went == Went::Well))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_is_shown_with_its_line_numbers() {
        let mut edited = Edited { name: "a.py".into(), lines: Vec::new() };
        edited.add("--- a/a.py\n+++ b/a.py\n@@ -3,3 +3,4 @@ def x\n one\n-two\n+2\n+2b\n three\n\\ No newline at end of file\n");
        let line = |n, kind, words: &str| Some((n, kind, words.to_string()));
        assert_eq!(
            edited.lines,
            [
                line(3, Kind::Same, "one"),
                line(4, Kind::Gone, "two"),
                line(4, Kind::New, "2"),
                line(5, Kind::New, "2b"),
                line(6, Kind::Same, "three"),
            ]
        );
        edited.add("@@ -20 +21 @@\n-a\n+b\n");
        assert_eq!(edited.lines[5..], [None, line(20, Kind::Gone, "a"), line(21, Kind::New, "b")]);
    }

    #[test]
    fn pictures_belong_to_the_steps_that_took_them() {
        let step = |id: &str| Step { id: id.into(), doing: Doing::Other, about: id.into(), went: Went::Well };
        let mut work = Work { steps: vec![step("a"), step("b")], ..Work::default() };
        assert!(work.took("a", &["/1.png".into()]) && work.took("a helper's", &["/2.png".into()]));
        assert!(!work.took("b", &["/1.png".into()]), "told twice");
        assert_eq!(work.taken_in(&(0..1)), [PathBuf::from("/1.png")]);
        assert_eq!(work.taken_in(&(1..2)), [PathBuf::from("/2.png")]);
    }

    #[test]
    fn it_is_checked_only_by_what_ran_after_the_last_change() {
        let step = |doing, about: &str, went| Step { id: about.into(), doing, about: about.into(), went };
        let mut work = Work { steps: vec![step(Doing::Run, "npm test", Went::Badly)], ..Work::default() };
        assert_eq!(work.checked(), None);
        work.steps.push(step(Doing::Change, "a.js", Went::Well));
        assert_eq!(work.checked(), None);
        work.steps.push(step(Doing::Run, "npm test", Went::Well));
        work.steps.push(step(Doing::Run, "dragent team create x", Went::Well));
        assert_eq!(work.checked(), Some(("npm test", true)));
        work.steps.push(step(Doing::Change, "a.js", Went::Now));
        assert_eq!(work.now().unwrap().about, "a.js");
    }

    #[test]
    fn questions_are_answered_one_after_another() {
        let pick = |value: &str| Pick { value: value.into(), label: value.into(), ..Pick::default() };
        let one = Asked { field: "a".into(), options: vec![pick("x"), pick("y")], ..Asked::default() };
        let many = Asked { many: true, other: true, field: "b".into(), ..one.clone() };
        let mut want = Want { id: "q".into(), what: Wanted::Know(vec![one, many.clone()]), allow: None, refuse: None };
        assert_eq!(want.say("own words"), None, "not taken here");
        assert!(!want.answer(Some(1)));
        assert_eq!(want.asked(), Some(&many));
        assert!(!want.answer(Some(0)) && !want.answer(Some(1)) && !want.answer(Some(0)));
        assert!(want.clone().say("neither") == Some(true));
        assert!(want.answer(None));
        let Wanted::Know(all) = &want.what else { panic!() };
        assert_eq!(all[0].given.as_deref(), Some(&["y".to_string()][..]));
        assert_eq!(all[1].given.as_deref(), Some(&["y".to_string()][..]));
    }
}
