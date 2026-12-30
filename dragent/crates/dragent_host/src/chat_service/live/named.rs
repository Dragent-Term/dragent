//! A chat's title: the person's first words at once, then a name its agent
//! gives it, once the person said what it is about.

use super::aside::{ask, Aside};
use super::*;
use crate::masking;
use crate::naming::{self, Answer, Said};

const TITLE_CHARS: usize = 60;
/// Messages after which an unclear chat keeps its first words.
const MOST_TRIES: u8 = 5;
/// Entries looked at, at the start and the end of a long conversation.
const START: usize = 20;
const END: usize = 2_000;

/// How far the naming of a chat is, while the service runs.
#[derive(Default)]
pub(super) struct Trying {
    now: bool,
    /// Asked for again meanwhile.
    again: bool,
    /// The newest turn a try has read.
    read: u64,
    tried: u8,
}

pub(super) fn title_of(text: &str) -> String {
    let lines = || text.lines().map(str::trim).filter(|line| !line.is_empty());
    // The person's own words name it, not what they quoted.
    let line = lines()
        .find(|line| !line.starts_with('>'))
        .or_else(|| lines().next())
        .map_or("", |line| line.trim_start_matches(['>', ' ']));
    match line.char_indices().nth(TITLE_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_string(),
    }
}

impl Inner {
    /// The title is the person's words, until an agent has named it.
    pub(super) fn call_it(&mut self, words: &str) {
        let more = &self.saved.chat.more;
        if self.saved.chat.title.is_empty() {
            self.saved.chat.title = title_of(words);
            self.saved.chat.more.unnamed = more.listed();
        }
    }

    fn quick(&self, question: String) -> Aside {
        let chat = self.chat();
        Aside::quick(&chat.agent, &chat.account, chat.model.clone(), question)
    }
}

fn said(entries: Vec<Entry>, folder: &Path) -> Said {
    let mut said = Said::default();
    let mut turn = None;
    for entry in entries {
        match entry.event {
            ChatEvent::You { text, .. } => said.person.push(crate::chat::own_words(&text).to_string()),
            ChatEvent::Text { text, .. } => {
                // Pieces of one turn are one answer.
                match said.agent.last_mut().filter(|_| turn == Some(entry.turn)) {
                    Some(answer) => *answer += &text,
                    None => said.agent.push(text),
                }
                turn = Some(entry.turn);
            }
            _ => {}
        }
    }
    said.project = folder.file_name().map(|name| name.to_string_lossy().into_owned());
    said
}

impl LiveChat {
    /// What was said in it up to which turn, without the secrets in that.
    /// Reads the disk.
    fn said(&self) -> Result<(Said, u64), String> {
        let (folder, path, places, newest) = {
            let mut inner = self.lock();
            let folder = inner.chat().folder.clone();
            let log = inner.log()?;
            let mut places = log.after(0, START);
            let first = places.last().map_or(0, |place| place.seq);
            places.extend(log.before(None, END).0.into_iter().filter(|place| place.seq > first));
            (folder, log.path().to_path_buf(), places, log.newest_turn())
        };
        let known = masking::known_in(&folder);
        let said = said(read(&path, &places)?, &folder);
        Ok((said.without(|text| masking::mask(text, &known).text), newest))
    }

    /// Have its agent name a chat that has only the person's first words for
    /// a title, once they say what it is about. Doesn't wait.
    pub(super) fn name_it(self: &Arc<Self>) {
        {
            let mut inner = self.lock();
            if !inner.chat().more.unnamed || inner.naming.tried >= MOST_TRIES {
                return;
            }
            if inner.naming.now {
                inner.naming.again = true;
                return;
            }
            inner.naming.now = true;
        }
        let chat = self.clone();
        std::thread::spawn(move || {
            let answer = chat.said().and_then(|(said, newest)| {
                chat.lock().naming.read = newest;
                if !said.is_enough() {
                    return Ok(None);
                }
                let aside = {
                    let mut inner = chat.lock();
                    inner.naming.tried += 1;
                    inner.quick(said.question(false))
                };
                ask(chat.starter.as_ref(), &aside).map(|answer| naming::read(&answer))
            });
            let mut inner = chat.lock();
            inner.naming.now = false;
            match answer {
                // Not over a name the person gave it meanwhile.
                Ok(Some(Answer::Names(names))) if inner.chat().more.unnamed && !inner.deleted => {
                    inner.saved.chat.title = names.title;
                    inner.saved.chat.more.unnamed = false;
                    inner.save();
                    let record = inner.chat().clone();
                    inner.tell(ChatNews::Chat(record), 0);
                }
                Ok(_) => {}
                Err(why) => log::info!("[chat] {} keeps its title: {why}", inner.chat().id),
            }
            // Said too late for this try to have read it.
            let read = inner.naming.read;
            let more = inner.log().is_ok_and(|log| log.newest_turn() > read);
            if std::mem::take(&mut inner.naming.again) && more {
                drop(inner);
                chat.name_it();
            }
        });
    }

    /// Name it anew from the whole conversation. Waits for the agent.
    pub fn name_again(&self) -> Result<(), String> {
        let said = Said { title: Some(self.chat().title), ..self.said()?.0 };
        if !said.is_enough() {
            return Err(naming::NOTHING_SAID.into());
        }
        let aside = self.lock().quick(said.question(false));
        match naming::read(&ask(self.starter.as_ref(), &aside)?) {
            Some(Answer::Names(names)) => {
                self.rename(names.title);
                Ok(())
            }
            Some(Answer::Unclear) => Err(naming::NOTHING_SAID.into()),
            None => Err(format!("{} gave no title. Try again.", name(&aside.agent))),
        }
    }
}
