//! Answering a terminal agent's question form from its chat: the person
//! answers every question in the chat, then the answers are typed into the
//! agent's own form, as a person would. Each agent's form takes keys its own
//! way; an agent whose way isn't known here gets no keys at all (its card
//! offers the terminal instead of guessing).
//!
//! How each form takes answers, and where that was learned:
//!
//! Claude Code (real sessions):
//! - one choice: ↓ to the option, Enter (a form moves on to its next
//!   question). Several choices: Enter toggles; below the options come
//!   "Type something" and "Submit": ↓ to Submit, Enter.
//! - own words: ↓ to "Type something.", type, Enter.
//! - after a form's last question (or several choices): "Review your
//!   answers" with "Submit answers": Enter, once that screen shows.
//! - "Chat about this": the row after "Type something." (after "Submit"
//!   with several choices); Enter leaves the form to talk it over.
//!
//! OpenCode (its TUI's `routes/session/question.tsx`, then real sessions):
//! - the number keys 1–9 pick the option with that number: one choice
//!   answers it (and moves on); several toggles it. Used instead of ↓ and
//!   Enter: OpenCode's screen can fall behind fast keys, and a lost ↓ would
//!   put the next Enter on the wrong row; a number can't. (↓ / Enter past 9.)
//! - several: then Tab on.
//! - own words: the number of "Type your own answer", type, Enter.
//! - after a form's last question: its confirm tab, Enter.
//! - Esc rejects the question.
//!
//! Codex (real sessions, Plan mode: the only mode with the tool):
//! - one choice: ↓, Enter (moves on; after the last it's sent). No several
//!   choices.
//! - own words: ↓ to "None of the above", Tab (its notes), type, Enter.
//! - Esc interrupts it.
//!
//! Gemini CLI (its `AskUserDialog`):
//! - one choice: ↓, Enter. Several: Enter toggles; after the options come
//!   "All of the above" (two or more options), the own-words row and "Done":
//!   ↓ to Done, Enter.
//! - own words: ↓ to the own-words row, type, Enter. A question with no
//!   options takes words only: type, Enter.
//! - after a form: "Review your answers": Enter, once that screen shows.
//!
//! Qwen Code (its `AskUserQuestionDialog`):
//! - one choice: ↓, Enter. Several: Space toggles; ↓ to the row after the
//!   options, Enter.
//! - own words: ↓ to that row, type, Enter.
//! - after a form's last question: its Submit tab, Enter.
//! - Esc cancels the question.
//!
//! Cursor's CLI and Copilot have no question form (they ask in plain text,
//! answered in the chat's input).

use dragent_host::agent_transcript::{AgentAsk, AskQuestion};

/// Down arrow, as a terminal sends it.
pub(crate) const DOWN: &str = "\x1b[B";
pub(crate) const ENTER: &str = "\r";
pub(crate) const TAB: &str = "\t";
pub(crate) const ESC: &str = "\x1b";
pub(crate) const SPACE: &str = " ";

/// One key (or typed text), how long to wait after it (ms), and for a tick
/// in a several-choices list the option it ticks: the chat confirms the
/// tick on screen before going on (keys sent close together can reach the
/// agent as one chunk, read as pasted text, and the tick is lost).
pub(crate) type Key = (String, u64, Option<String>);

const BETWEEN_KEYS_MS: u64 = 100;
const AFTER_TICK_MS: u64 = 250;
const AFTER_QUESTION_MS: u64 = 400;
/// After each of OpenCode's number keys: a busy OpenCode can fall behind
/// and read two presses that arrive close together as one (seen in the
/// app: three picks, two taken). Its numbers always hit the right row, so
/// only time is needed.
const OPENCODE_KEY_MS: u64 = 700;

/// The agents whose question forms the chat can fill in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Claude,
    OpenCode,
    Codex,
    Gemini,
    Qwen,
}

impl Form {
    pub(crate) fn of(provider: &str) -> Option<Self> {
        match provider {
            "claude" => Some(Form::Claude),
            "opencode" => Some(Form::OpenCode),
            "codex" => Some(Form::Codex),
            "gemini" => Some(Form::Gemini),
            "qwen" => Some(Form::Qwen),
            _ => None,
        }
    }

    /// Its "leave the form" choice, as the card names it (`None`: it has none).
    pub(crate) fn leave_label(self) -> Option<&'static str> {
        match self {
            Form::Claude => Some("Chat about this"),
            Form::OpenCode | Form::Qwen => Some("Dismiss"),
            Form::Codex => Some("Stop"),
            Form::Gemini => None,
        }
    }

    /// Localized leave-form button label.
    pub(crate) fn leave_label_localized(self) -> Option<String> {
        match self {
            Form::Claude => Some(crate::i18n::translate(
                crate::terminal::ids::FORM_LEAVE_CHAT,
                "Chat about this",
            )),
            Form::OpenCode | Form::Qwen => Some(crate::i18n::translate(
                crate::terminal::ids::FORM_LEAVE_DISMISS,
                "Dismiss",
            )),
            Form::Codex => Some(crate::i18n::translate(
                crate::terminal::ids::FORM_LEAVE_STOP,
                "Stop",
            )),
            Form::Gemini => None,
        }
    }

    /// Whether it takes several choices on one question.
    pub(crate) fn takes_several(self) -> bool {
        self != Form::Codex
    }
}

/// What finishes a form once every question is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Finish {
    /// Nothing more: the last answer sent it.
    Sent,
    /// A review screen showing this text: Enter, only once it shows.
    Review(&'static str),
}

/// One question's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The chosen options' indexes.
    Options(Vec<usize>),
    /// The person's own words.
    Words(String),
}

impl Answer {
    pub(crate) fn is_given(&self) -> bool {
        match self {
            Answer::Options(chosen) => !chosen.is_empty(),
            Answer::Words(text) => !text.trim().is_empty(),
        }
    }
}

fn key(k: &str, wait: u64) -> Key {
    (k.to_string(), wait, None)
}

fn downs(keys: &mut Vec<Key>, n: usize) {
    keys.extend(std::iter::repeat_n(key(DOWN, BETWEEN_KEYS_MS), n));
}

/// A single question, one choice: answering it sends the form at once.
fn sent_at_once(ask: &AgentAsk) -> bool {
    ask.questions.len() == 1 && !ask.questions[0].multi_select
}

/// The number key picking row `index` (counting from 0), where the form
/// takes one: OpenCode's 1–9.
fn number_key(form: Form, index: usize) -> Option<String> {
    (form == Form::OpenCode && index < 9).then(|| (index + 1).to_string())
}

/// The keys answering one question.
fn question_keys(
    form: Form,
    question: &AskQuestion,
    answer: &Answer,
    keys: &mut Vec<Key>,
) -> Option<()> {
    let count = question.options.len();
    match answer {
        Answer::Words(text) => {
            let text = text.trim().replace(['\r', '\n'], " ");
            if text.is_empty() || !question.custom || question.multi_select {
                return None;
            }
            // To the own-words row (none to move past for a words-only one).
            match number_key(form, count) {
                Some(n) => keys.push((n, OPENCODE_KEY_MS, None)),
                None => downs(keys, count),
            }
            match form {
                // The number opened the field; after ↓ it takes an Enter.
                Form::OpenCode if count >= 9 => keys.push(key(ENTER, BETWEEN_KEYS_MS)),
                Form::OpenCode => {}
                Form::Codex => keys.push(key(TAB, BETWEEN_KEYS_MS)), // its notes
                Form::Claude | Form::Gemini | Form::Qwen => {}
            }
            // Typed in one go, Enter apart from it (a burst with the Enter
            // in it can read as a paste).
            keys.push((text, BETWEEN_KEYS_MS * 2, None));
            keys.push(key(ENTER, AFTER_QUESTION_MS));
        }
        Answer::Options(chosen) => {
            if chosen.is_empty() || chosen.iter().any(|&i| i >= count) {
                return None;
            }
            if question.multi_select {
                if !form.takes_several() {
                    return None;
                }
                let toggle = if form == Form::Qwen { SPACE } else { ENTER };
                let mut picks = chosen.clone();
                picks.sort_unstable();
                picks.dedup();
                // Claude's list shows the tick ("[✔] Docker"): the chat waits
                // for it before going on. (OpenCode's numbers need no wait.)
                let shows_ticks = form == Form::Claude;
                let mut at = 0;
                for pick in picks {
                    let ticks = shows_ticks.then(|| question.options[pick].label.clone());
                    match number_key(form, pick) {
                        Some(n) => keys.push((n, OPENCODE_KEY_MS, ticks)),
                        None => {
                            downs(keys, pick - at);
                            keys.push((toggle.to_string(), AFTER_TICK_MS, ticks));
                            at = pick;
                        }
                    }
                }
                match form {
                    // Past "Type something" to "Submit".
                    Form::Claude => {
                        downs(keys, count + 1 - at);
                        keys.push(key(ENTER, AFTER_QUESTION_MS));
                    }
                    // Its next tab.
                    Form::OpenCode => keys.push(key(TAB, OPENCODE_KEY_MS)),
                    // Past "All of the above" (two or more options) and the
                    // own-words row to "Done".
                    Form::Gemini => {
                        let all = usize::from(count > 1);
                        downs(keys, count + all + 1 - at);
                        keys.push(key(ENTER, AFTER_QUESTION_MS));
                    }
                    // The row after the options.
                    Form::Qwen => {
                        downs(keys, count - at);
                        keys.push(key(ENTER, AFTER_QUESTION_MS));
                    }
                    Form::Codex => return None,
                }
            } else {
                let [pick] = chosen.as_slice() else {
                    return None;
                };
                match number_key(form, *pick) {
                    Some(n) => keys.push((n, OPENCODE_KEY_MS, None)),
                    None => {
                        downs(keys, *pick);
                        keys.push(key(ENTER, AFTER_QUESTION_MS));
                    }
                }
            }
        }
    }
    Some(())
}

/// The keys answering `ask` with `answers` (one per question). `None` when
/// they don't fit the form: a question unanswered, an option that isn't
/// there, several choices where one is taken, words where none are.
pub(crate) fn answer_keys(form: Form, ask: &AgentAsk, answers: &[Answer]) -> Option<Vec<Key>> {
    if answers.len() != ask.questions.len() {
        return None;
    }
    let mut keys = Vec::new();
    for (question, answer) in ask.questions.iter().zip(answers) {
        question_keys(form, question, answer, &mut keys)?;
    }
    // A form's own confirm tab follows its last question: Enter. OpenCode
    // shows it for anything but one question with one choice; Qwen only for
    // several questions.
    // A form's own confirm tab follows its last question: Enter. OpenCode
    // shows it for anything but one question with one choice (seen live:
    // its numbers, Tab, Enter sent exactly the picks); Qwen only for
    // several questions.
    let confirm_tab = match form {
        Form::OpenCode => !sent_at_once(ask),
        Form::Qwen => ask.questions.len() > 1,
        _ => false,
    };
    if confirm_tab {
        keys.push(key(
            ENTER,
            if form == Form::OpenCode {
                OPENCODE_KEY_MS
            } else {
                AFTER_QUESTION_MS
            },
        ));
    }
    Some(keys)
}

/// What finishes the form after `answer_keys` (a review screen is answered
/// only once it shows).
pub(crate) fn finish(form: Form, ask: &AgentAsk) -> Finish {
    match form {
        Form::Claude if !sent_at_once(ask) => Finish::Review("Review your answers"),
        Form::Gemini if !sent_at_once(ask) => Finish::Review("Review your answers"),
        _ => Finish::Sent,
    }
}

/// Whether the agent's review screen (after `marker`) lists exactly these
/// answers: every chosen option there, no other option of that question,
/// and the person's own words. `None` while the review isn't showing.
pub(crate) fn review_matches(
    screen: &str,
    marker: &str,
    ask: &AgentAsk,
    answers: &[Answer],
) -> Option<bool> {
    let at = screen.rfind(marker)?;
    // The review's text as one line (the agent may wrap it anywhere).
    let review: String = screen[at + marker.len()..]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let has = |label: &str| {
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        review.match_indices(&label).any(|(i, _)| {
            let before = review[..i].chars().last();
            let after = review[i + label.len()..].chars().next();
            let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            edge(before) && edge(after)
        })
    };
    for (question, answer) in ask.questions.iter().zip(answers) {
        match answer {
            Answer::Options(chosen) => {
                for (i, option) in question.options.iter().enumerate() {
                    if chosen.contains(&i) != has(&option.label) {
                        return Some(false);
                    }
                }
            }
            Answer::Words(words) => {
                if !has(words.trim()) {
                    return Some(false);
                }
            }
        }
    }
    Some(true)
}

/// The keys leaving the form at question `current`: Claude's "Chat about
/// this" (the questions before it answered first, as in the form), or the
/// others' Esc. `None` where the form has no way out.
pub(crate) fn leave_keys(
    form: Form,
    ask: &AgentAsk,
    answers: &[Answer],
    current: usize,
) -> Option<Vec<Key>> {
    let question = ask.questions.get(current)?;
    form.leave_label()?;
    match form {
        Form::Claude => {
            let mut keys = Vec::new();
            for (question, answer) in ask.questions.iter().zip(answers).take(current) {
                question_keys(form, question, answer, &mut keys)?;
            }
            // "Type something.", then "Chat about this" (after "Submit" too
            // with several choices).
            let extra = if question.multi_select { 2 } else { 1 };
            downs(&mut keys, question.options.len() + extra);
            keys.push(key(ENTER, 0));
            Some(keys)
        }
        _ => Some(vec![key(ESC, 0)]),
    }
}

/// Whether Claude's list shows option `label` ticked (`Some(true)`, "[✔]
/// Docker"), plainly unticked (`Some(false)`, "[ ] Docker"), or neither
/// can be read (`None`: then nothing is pressed again).
pub(crate) fn tick_state(screen: &str, label: &str) -> Option<bool> {
    let label = label.trim();
    for line in screen.lines() {
        let Some(at) = line.find(label) else { continue };
        let before = &line[..at];
        let Some(open) = before.rfind('[') else {
            continue;
        };
        let mark: String = before[open..]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        match mark.as_str() {
            "[✔]" | "[✓]" | "[x]" | "[X]" => return Some(true),
            "[]" => return Some(false),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::agent_transcript::AskOption;

    const ALL: [Form; 5] = [
        Form::Claude,
        Form::OpenCode,
        Form::Codex,
        Form::Gemini,
        Form::Qwen,
    ];

    fn question(options: &[&str], multi: bool) -> AskQuestion {
        AskQuestion {
            header: String::new(),
            question: "?".into(),
            options: options
                .iter()
                .map(|l| AskOption {
                    label: l.to_string(),
                    description: String::new(),
                })
                .collect(),
            multi_select: multi,
            custom: true,
        }
    }

    fn keys_of(keys: &[Key]) -> Vec<&str> {
        keys.iter().map(|(k, _, _)| k.as_str()).collect()
    }

    fn pick(i: usize) -> Answer {
        Answer::Options(vec![i])
    }

    fn two() -> AgentAsk {
        AgentAsk {
            questions: vec![
                question(&["Red", "Blue"], false),
                question(&["Small", "Large"], false),
            ],
        }
    }

    #[test]
    fn one_question_is_down_to_the_choice_and_enter_for_every_agent() {
        let ask = AgentAsk {
            questions: vec![question(&["Apple", "Pear"], false)],
        };
        for form in ALL {
            let expected = if form == Form::OpenCode {
                vec!["2"]
            } else {
                vec![DOWN, ENTER]
            };
            assert_eq!(
                keys_of(&answer_keys(form, &ask, &[pick(1)]).unwrap()),
                expected,
                "{form:?}"
            );
            assert_eq!(finish(form, &ask), Finish::Sent, "{form:?}: sent at once");
        }
    }

    #[test]
    fn each_agent_finishes_a_form_its_own_way() {
        let answers = [pick(1), pick(0)];
        // Claude, Codex, Gemini: each answer moves on; Claude and Gemini then review.
        for form in [Form::Claude, Form::Codex, Form::Gemini] {
            assert_eq!(
                keys_of(&answer_keys(form, &two(), &answers).unwrap()),
                vec![DOWN, ENTER, ENTER],
                "{form:?}"
            );
        }
        assert_eq!(
            finish(Form::Claude, &two()),
            Finish::Review("Review your answers")
        );
        assert_eq!(
            finish(Form::Gemini, &two()),
            Finish::Review("Review your answers")
        );
        assert_eq!(
            finish(Form::Codex, &two()),
            Finish::Sent,
            "Codex sends after the last answer"
        );
        // OpenCode and Qwen: their confirm / Submit tab, Enter.
        assert_eq!(
            keys_of(&answer_keys(Form::Qwen, &two(), &answers).unwrap()),
            vec![DOWN, ENTER, ENTER, ENTER]
        );
        assert_eq!(
            keys_of(&answer_keys(Form::OpenCode, &two(), &answers).unwrap()),
            vec!["2", "1", ENTER],
            "numbers, then its confirm tab"
        );
        assert_eq!(finish(Form::Qwen, &two()), Finish::Sent);
        assert_eq!(finish(Form::OpenCode, &two()), Finish::Sent);
        let keys = answer_keys(Form::Claude, &two(), &answers).unwrap();
        assert_eq!(
            keys[1].1, AFTER_QUESTION_MS,
            "the form redraws before the next question"
        );
    }

    #[test]
    fn several_choices_toggle_and_finish_each_agents_way() {
        // Hammer, Saw, Drill; picking Drill and Hammer.
        let ask = AgentAsk {
            questions: vec![question(&["Hammer", "Saw", "Drill"], true)],
        };
        let answer = [Answer::Options(vec![2, 0])];
        let keys = |form| {
            keys_of(&answer_keys(form, &ask, &answer).unwrap())
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        // Claude: toggle, toggle, down past "Type something" (3) to "Submit" (4).
        assert_eq!(
            keys(Form::Claude),
            [ENTER, DOWN, DOWN, ENTER, DOWN, DOWN, ENTER]
        );
        // OpenCode: the numbers toggle them (seen live: 1, 3, 4 at 250 ms
        // ticked exactly those), Tab to its confirm tab, Enter.
        assert_eq!(keys(Form::OpenCode), ["1", "3", TAB, ENTER]);
        // Gemini: past "All of the above" (3) and the own-words row (4) to "Done" (5).
        assert_eq!(
            keys(Form::Gemini),
            [ENTER, DOWN, DOWN, ENTER, DOWN, DOWN, DOWN, ENTER]
        );
        // Qwen: Space toggles; the row after the options (3) submits it.
        assert_eq!(keys(Form::Qwen), [SPACE, DOWN, DOWN, SPACE, DOWN, ENTER]);
        // Codex takes one choice only.
        assert!(answer_keys(Form::Codex, &ask, &answer).is_none());
    }

    #[test]
    fn opencodes_number_presses_are_spaced_well_apart() {
        let ask = AgentAsk {
            questions: vec![question(&["Git", "Docker", "Make", "npm"], true)],
        };
        let keys = answer_keys(Form::OpenCode, &ask, &[Answer::Options(vec![0, 2, 3])]).unwrap();
        assert_eq!(keys_of(&keys), vec!["1", "3", "4", TAB, ENTER]);
        assert!(
            keys.iter().all(|(_, wait, _)| *wait >= OPENCODE_KEY_MS),
            "{keys:?}"
        );
    }

    #[test]
    fn own_words_go_in_each_agents_own_field() {
        let ask = AgentAsk {
            questions: vec![question(&["Apple", "Pear"], false)],
        };
        let words = [Answer::Words("Mango".into())];
        let keys = |form| {
            keys_of(&answer_keys(form, &ask, &words).unwrap())
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(Form::Claude), [DOWN, DOWN, "Mango", ENTER]);
        assert_eq!(
            keys(Form::OpenCode),
            ["3", "Mango", ENTER],
            "the number of 'Type your own answer'"
        );
        assert_eq!(keys(Form::Codex), [DOWN, DOWN, TAB, "Mango", ENTER]);
        assert_eq!(keys(Form::Gemini), [DOWN, DOWN, "Mango", ENTER]);
        assert_eq!(keys(Form::Qwen), [DOWN, DOWN, "Mango", ENTER]);
        // A words-only question: just type.
        let words_only = AgentAsk {
            questions: vec![question(&[], false)],
        };
        assert_eq!(
            keys_of(&answer_keys(Form::Gemini, &words_only, &words).unwrap()),
            vec!["Mango", ENTER]
        );
        // Not where the agent takes none.
        let mut strict = question(&["Apple"], false);
        strict.custom = false;
        assert!(answer_keys(
            Form::Claude,
            &AgentAsk {
                questions: vec![strict]
            },
            &words
        )
        .is_none());
    }

    #[test]
    fn leaving_takes_each_agents_way_out() {
        let answers = [pick(1), Answer::Options(vec![])];
        // Claude: question 1 answered (Blue), then on question 2 down past its
        // 2 options and "Type something." to "Chat about this".
        assert_eq!(
            keys_of(&leave_keys(Form::Claude, &two(), &answers, 1).unwrap()),
            vec![DOWN, ENTER, DOWN, DOWN, DOWN, ENTER]
        );
        for form in [Form::OpenCode, Form::Codex, Form::Qwen] {
            assert_eq!(
                keys_of(&leave_keys(form, &two(), &answers, 1).unwrap()),
                vec![ESC],
                "{form:?}"
            );
        }
        assert!(
            leave_keys(Form::Gemini, &two(), &answers, 1).is_none(),
            "Gemini has no way out to offer"
        );
    }

    #[test]
    fn answers_that_dont_fit_the_form_send_nothing() {
        let ask = two();
        assert!(
            answer_keys(Form::Claude, &ask, &[pick(0)]).is_none(),
            "a question unanswered"
        );
        assert!(
            answer_keys(Form::Claude, &ask, &[pick(0), pick(5)]).is_none(),
            "no such option"
        );
        assert!(
            answer_keys(Form::Claude, &ask, &[Answer::Options(vec![0, 1]), pick(0)]).is_none(),
            "two choices on a one-choice question"
        );
        assert!(
            answer_keys(Form::Claude, &ask, &[pick(0), Answer::Options(vec![])]).is_none(),
            "nothing chosen"
        );
        assert_eq!(
            Form::of("cursor-agent"),
            None,
            "no form: it asks in plain text"
        );
    }

    #[test]
    fn claudes_ticks_are_read_from_its_screen_and_marked_on_its_keys() {
        let screen = "Which tools do you use?\n❯ 1. [ ] Git\n  2. [✔] Docker\n  3. [ ] Make";
        assert_eq!(tick_state(screen, "Docker"), Some(true));
        assert_eq!(tick_state(screen, "Make"), Some(false));
        assert_eq!(
            tick_state(screen, "npm"),
            None,
            "not on screen: nothing is pressed again"
        );
        let ask = AgentAsk {
            questions: vec![question(&["Git", "Docker", "Make"], true)],
        };
        let keys = answer_keys(Form::Claude, &ask, &[Answer::Options(vec![1, 2])]).unwrap();
        let ticks: Vec<_> = keys.iter().filter_map(|(_, _, t)| t.as_deref()).collect();
        assert_eq!(ticks, vec!["Docker", "Make"]);
        // OpenCode's numbers aren't waited on; Qwen's aren't read either.
        let opencode = answer_keys(Form::OpenCode, &ask, &[Answer::Options(vec![2])]).unwrap();
        assert!(opencode.iter().all(|(_, _, t)| t.is_none()));
        assert_eq!(tick_state("[✓] Make", "Make"), Some(true));
        let qwen = answer_keys(Form::Qwen, &ask, &[Answer::Options(vec![1])]).unwrap();
        assert!(qwen.iter().all(|(_, _, t)| t.is_none()));
    }

    #[test]
    fn nothing_is_submitted_unless_the_review_shows_exactly_the_picks() {
        let ask = AgentAsk {
            questions: vec![question(&["Git", "Docker", "Make", "npm"], true)],
        };
        let picks = [Answer::Options(vec![0, 2, 3])];
        // OpenCode's review, as seen live (wrapped anywhere).
        let opencode = "options Git, Docker, Make and npm\nTools Confirm\nReview\nTools:\nGit,\nMake, npm\nenter submit";
        assert_eq!(
            review_matches(opencode, "Review", &ask, &picks),
            Some(true),
            "the prompt above the review doesn't count"
        );
        // One extra (Docker) or one missing (npm): not submitted.
        let extra = "Review\nTools: Git, Docker, Make, npm";
        assert_eq!(review_matches(extra, "Review", &ask, &picks), Some(false));
        let missing = "Review\nTools: Git, Make";
        assert_eq!(review_matches(missing, "Review", &ask, &picks), Some(false));
        // Claude's review.
        let claude = "Review your answers\n● Which tools do you use?\n → Git, Make, npm\n❯ 1. Submit answers\n2. Cancel";
        assert_eq!(
            review_matches(claude, "Review your answers", &ask, &picks),
            Some(true)
        );
        // Not showing yet.
        assert_eq!(
            review_matches(
                "Which tools do you use?\n[ ] Git",
                "Review your answers",
                &ask,
                &picks
            ),
            None
        );
        // Whole words: "Git" isn't found inside "GitHub".
        let ask2 = AgentAsk {
            questions: vec![question(&["Git", "GitHub"], true)],
        };
        assert_eq!(
            review_matches(
                "Review\nTools: GitHub",
                "Review",
                &ask2,
                &[Answer::Options(vec![1])]
            ),
            Some(true)
        );
    }
}
