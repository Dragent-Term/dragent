//! Answers picked on the questions of a reply. Each goes with the message the
//! way a quote does: the question, and what was picked under it. So it is
//! kept, taken back and sent like one, and the agent reads both.

use std::collections::HashMap;
use std::rc::Rc;

use dragent_viewer::terminal::render::cards::choices::{questions, Choosing, Pick, Standing};
use warpui::{EventContext, ViewContext};

use super::ChatComposer;
use crate::chat::actions::{ChatAction, Emit};
use crate::chat::from_events::Conversation;
use crate::chat::layout::Entry;

/// Before each answer. Not translated: it is for the agent, and [`read`] has
/// to know it again.
const ANSWER: &str = "**Answer:** ";

/// A question, and the answers to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub question: String,
    pub said: Vec<String>,
}

impl Answer {
    /// The answers on one line.
    pub fn line(&self) -> String {
        self.said.join(", ")
    }

    /// What its chip says: the answers, after the question when those are too
    /// short to be understood alone.
    pub fn tag(&self) -> String {
        const SHORT: usize = 12;
        let line = self.line();
        match line.chars().count() {
            0..=SHORT => format!("{}  {line}", super::render::shorten(&self.question, 24)),
            _ => line,
        }
    }

    fn to_words(&self) -> String {
        let said: Vec<String> = self.said.iter().map(|said| format!("{ANSWER}{said}")).collect();
        format!("{}\n\n{}", self.question, said.join("\n"))
    }
}

/// The answer a quote holds.
pub fn read(quote: &str) -> Option<Answer> {
    let (question, said) = quote.split_once("\n\n")?;
    let said: Option<Vec<String>> =
        said.lines().map(|line| line.strip_prefix(ANSWER).map(str::to_string)).collect();
    let said = said.filter(|said| !said.is_empty())?;
    (!question.contains('\n')).then(|| Answer { question: question.to_string(), said })
}

/// The answers among `quotes`.
pub fn all(quotes: &[String]) -> Vec<Answer> {
    quotes.iter().filter_map(|quote| read(quote)).collect()
}

/// Click an answer: it is picked, or no longer when it was.
fn click(quotes: &mut Vec<String>, pick: &Pick) {
    let at = quotes.iter().position(|quote| read(quote).is_some_and(|held| held.question == pick.question));
    let mut said = at.and_then(|at| read(&quotes[at])).map(|held| held.said).unwrap_or_default();
    match said.iter().position(|held| *held == pick.answer) {
        Some(again) => {
            said.remove(again);
        }
        None => {
            if !pick.many {
                said.clear();
            }
            said.push(pick.answer.clone());
        }
    }
    let words = Answer { question: pick.question.clone(), said: said.clone() }.to_words();
    match (at, said.is_empty()) {
        (Some(at), true) => {
            quotes.remove(at);
        }
        (Some(at), false) => quotes[at] = words,
        (None, _) => quotes.push(words),
    }
}

impl ChatComposer {
    /// An answer was clicked in a reply. Enter sends it, so the keyboard is
    /// here from now on.
    pub fn pick_answer(&mut self, pick: &Pick, ctx: &mut ViewContext<Self>) {
        self.cancel_comment(ctx);
        self.notice = None;
        click(&mut self.quotes, pick);
        self.changed(ctx);
        self.focus(ctx);
    }

    pub fn picked_answers(&self) -> Vec<Answer> {
        all(&self.quotes)
    }
}

/// What a conversation knows of answers beside its own messages.
pub struct Answering<'a> {
    /// Picked, and still in the message box.
    pub picked: &'a [Answer],
    /// Messages sent that the conversation doesn't have yet.
    pub on_the_way: Vec<&'a str>,
}

struct Reply {
    asks: Vec<String>,
    picked: Vec<Answer>,
    answered: HashMap<String, Vec<String>>,
    emit: Emit,
}

/// Where the questions of the reply `id` take their answers.
pub fn of_reply(id: &str, text: &str, chat: &Conversation, now: &Answering<'_>, emit: &Emit) -> Rc<dyn Choosing> {
    let asks = questions(text);
    let mut answered = HashMap::new();
    if !asks.is_empty() {
        let later = chat.rows().iter().rev();
        let later = later.take_while(|row| !matches!(row, Entry::Reply { id: held, .. } if held == id));
        let later = later.filter_map(|row| match row {
            Entry::You { text, .. } => Some(text.as_str()),
            _ => None,
        });
        // Newest first: what was answered first stays.
        for message in now.on_the_way.iter().rev().copied().chain(later) {
            for answer in all(&super::quotes::split(message).0) {
                answered.insert(answer.question, answer.said);
            }
        }
    }
    Rc::new(Reply { asks, picked: now.picked.to_vec(), answered, emit: emit.clone() })
}

impl Choosing for Reply {
    fn standing(&self, question: &str) -> Standing {
        let held = |question: &str| self.picked.iter().find(|held| held.question == question);
        let open: Vec<&String> = self.asks.iter().filter(|ask| !self.answered.contains_key(*ask)).collect();
        let last = open.last().is_some_and(|last| *last == question);
        Standing {
            picked: held(question).map(|held| held.said.clone()).unwrap_or_default(),
            answered: self.answered.get(question).cloned().unwrap_or_default(),
            progress: last.then(|| (open.iter().filter(|ask| held(ask).is_some()).count(), open.len())),
        }
    }

    fn pick(&self, pick: Pick, ctx: &mut EventContext) {
        (self.emit)(ctx, ChatAction::PickAnswer(pick));
    }

    fn send(&self, ctx: &mut EventContext) {
        (self.emit)(ctx, ChatAction::SendAnswers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::composer::quotes::{joined, named_by, split};

    fn pick(question: &str, answer: &str, many: bool) -> Pick {
        Pick { question: question.into(), answer: answer.into(), many }
    }

    #[test]
    fn a_click_picks_another_replaces_it_and_the_same_one_takes_it_back() {
        let mut quotes = vec!["some words".to_string()];
        click(&mut quotes, &pick("Which vibe?", "Calm", false));
        click(&mut quotes, &pick("Dark?", "Yes", false));
        click(&mut quotes, &pick("Which vibe?", "Playful", false));
        let held = all(&quotes);
        assert_eq!(held.iter().map(Answer::line).collect::<Vec<_>>(), ["Playful", "Yes"]);
        click(&mut quotes, &pick("Dark?", "Yes", false));
        assert_eq!(all(&quotes).len(), 1);
        assert_eq!(quotes[0], "some words");
    }

    #[test]
    fn a_chip_says_the_answer_and_a_short_one_with_its_question() {
        let tag = |question: &str, said: &str| {
            Answer { question: question.into(), said: vec![said.into()] }.tag()
        };
        assert_eq!(tag("Ship it?", "Yes"), "Ship it?  Yes");
        assert_eq!(tag("Which vibe fits you best?", "Vibe and playful"), "Vibe and playful");
    }

    #[test]
    fn several_can_be_picked_where_the_question_allows_it() {
        let mut quotes = Vec::new();
        for answer in ["A", "B, or C", "A", "D"] {
            click(&mut quotes, &pick("Which?", answer, true));
        }
        assert_eq!(all(&quotes)[0].said, ["B, or C", "D"]);
    }

    #[test]
    fn an_answer_is_sent_with_its_question_and_read_again() {
        let mut quotes = Vec::new();
        click(&mut quotes, &pick("Which vibe?", "Playful", false));
        let sent = joined(&quotes, "Go on");
        assert_eq!(sent, "> Which vibe?\n>\n> **Answer:** Playful\n\nGo on");
        assert_eq!(all(&split(&sent).0), all(&quotes));
        assert_eq!(named_by(&joined(&quotes, "")), "Playful");
        assert_eq!(read("words\n\nmore"), None);
        assert_eq!(read("words\n\n**Comment:** no"), None);
    }

    #[test]
    fn a_question_stands_open_until_a_later_message_answers_it() {
        let ask = |question: &str| format!("```dragent\n{{\"type\":\"choices\",\"question\":\"{question}\",\"options\":[\"a\",\"b\"]}}\n```\n");
        let reply = format!("{}\n{}", ask("One?"), ask("Two?"));
        let chat = Conversation::new("claude");
        let emit: Emit = crate::chat::actions::terminal_emit();
        let mut quotes = Vec::new();
        click(&mut quotes, &pick("Two?", "b", false));
        let picked = all(&quotes);

        let now = Answering { picked: &picked, on_the_way: Vec::new() };
        let standing = of_reply("1", &reply, &chat, &now, &emit);
        assert_eq!(standing.standing("One?"), Standing::default());
        assert_eq!(standing.standing("Two?").picked, ["b"]);
        assert_eq!(standing.standing("Two?").progress, Some((1, 2)));

        let sent = joined(&quotes, "");
        let now = Answering { picked: &[], on_the_way: vec![&sent] };
        let standing = of_reply("1", &reply, &chat, &now, &emit);
        assert_eq!(standing.standing("Two?").answered, ["b"]);
        assert_eq!(standing.standing("One?").progress, Some((0, 1)));
    }
}
