//! What is done to the words after they are heard: sounds that are no words
//! go, and the person's own words get their spelling.

use serde::{Deserialize, Serialize};

/// A word the person taught, and how it is heard instead.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub word: String,
    #[serde(default)]
    pub heard_as: Vec<String>,
}

/// Only sounds that are never a word of the language.
fn fillers(language: &str) -> &'static [&'static str] {
    match crate::catalog::base(language) {
        "en" => &["um", "umm", "uh", "uhh", "uhm", "erm", "hmm", "hm", "mhm"],
        "de" => &["äh", "ähm", "öh", "öhm", "hm", "hmm"],
        "fr" => &["euh", "heu", "hum", "hmm"],
        "es" => &["eh", "em", "ehm", "mmm", "hmm"],
        "pt" => &["hum", "hã", "hmm"],
        "it" => &["ehm", "uhm", "mmm", "hmm"],
        "nl" => &["eh", "ehm", "uhm", "hmm"],
        "ru" => &["эм", "эмм", "ммм", "хм"],
        "tr" => &["ııı", "eee", "hmm"],
        _ => &["hmm"],
    }
}

/// `None` as language: only what is a filler everywhere.
pub fn tidy(text: &str, language: Option<&str>, drop_fillers: bool, words: &[Word]) -> String {
    let text = text.trim();
    let text = if drop_fillers {
        without(text, fillers(language.unwrap_or("")))
    } else {
        text.to_string()
    };
    spelled(&text, words)
}

fn without(text: &str, fillers: &[&str]) -> String {
    let mut kept: Vec<String> = Vec::new();
    // The start of a sentence went; the next word begins it.
    let ends = |word: &String| word.ends_with(['.', '?', '!', '…']);
    let mut begins = false;
    for token in text.split_whitespace() {
        let core = token.trim_matches(|c: char| !c.is_alphanumeric());
        if !core.is_empty() && fillers.contains(&core.to_lowercase().as_str()) {
            begins |= kept.last().is_none_or(ends);
            // The end of the sentence stays, on the word before.
            let end = token.trim_start_matches(|c: char| c.is_alphanumeric());
            if let (Some(mark), Some(last)) =
                (end.chars().find(|c| matches!(c, '.' | '?' | '!' | '…')), kept.last_mut())
            {
                if !ends(last) {
                    *last = format!("{}{mark}", last.trim_end_matches([',', ';', ':']));
                }
            }
            continue;
        }
        let mut token = token.to_string();
        if std::mem::take(&mut begins) {
            let mut letters = token.chars();
            if let Some(first) = letters.next() {
                token = first.to_uppercase().chain(letters).collect();
            }
        }
        kept.push(token);
    }
    kept.join(" ")
}

fn spelled(text: &str, words: &[Word]) -> String {
    let mut rules: Vec<(Vec<char>, &str)> = words
        .iter()
        .filter(|word| !word.word.trim().is_empty())
        .flat_map(|word| {
            std::iter::once(&word.word)
                .chain(&word.heard_as)
                .map(|heard| (heard.trim().chars().collect::<Vec<_>>(), word.word.trim()))
        })
        .filter(|(heard, _)| !heard.is_empty())
        .collect();
    if rules.is_empty() {
        return text.to_string();
    }
    // "Dragent Cloud" before "Dragent".
    rules.sort_by_key(|(heard, _)| std::cmp::Reverse(heard.len()));
    let letters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < letters.len() {
        let rule = rules.iter().find(|(heard, _)| matches_at(&letters, at, heard));
        if let Some((heard, word)) = rule {
            out.push_str(word);
            at += heard.len();
        } else {
            out.push(letters[at]);
            at += 1;
        }
    }
    out
}

fn matches_at(text: &[char], at: usize, heard: &[char]) -> bool {
    let Some(part) = text.get(at..at + heard.len()) else {
        return false;
    };
    let same = part.iter().zip(heard).all(|(a, b)| a == b || a.to_lowercase().eq(b.to_lowercase()));
    // Not inside another word, in scripts that put spaces between words.
    let joins = |a: Option<&char>, b: Option<&char>| match (a, b) {
        (Some(a), Some(b)) => a.is_alphanumeric() && b.is_alphanumeric() && !(unspaced(*a) || unspaced(*b)),
        _ => false,
    };
    same && !joins(at.checked_sub(1).and_then(|before| text.get(before)), heard.first())
        && !joins(heard.last(), text.get(at + heard.len()))
}

/// Chinese and Japanese put no space between words.
pub(crate) fn unspaced(letter: char) -> bool {
    matches!(letter, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff00}'..='\u{ff65}')
}

/// Two phrases, one after the other.
#[cfg(any(test, feature = "engine"))]
pub(crate) fn join(before: &mut String, after: &str) {
    let after = after.trim();
    if let (Some(last), Some(first)) = (before.chars().last(), after.chars().next()) {
        if !unspaced(last) && !unspaced(first) {
            before.push(' ');
        }
    }
    before.push_str(after);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(word: &str, heard_as: &[&str]) -> Word {
        Word { word: word.into(), heard_as: heard_as.iter().map(|h| h.to_string()).collect() }
    }

    #[test]
    fn sounds_go_and_the_sentence_stays_whole() {
        let tidy = |text| tidy(text, Some("en-GB"), true, &[]);
        assert_eq!(tidy("Um, so open the, uh, file."), "So open the, file.");
        assert_eq!(tidy("I think so, um. Then stop"), "I think so. Then stop");
        assert_eq!(tidy("The umbrella and the hum"), "The umbrella and the hum");
        assert_eq!(tidy("um, stop. uh, go"), "Stop. Go");
        assert_eq!(tidy("Uh."), "");
    }

    #[test]
    fn a_filler_of_one_language_is_a_word_of_another() {
        assert_eq!(tidy("um dia", Some("pt-BR"), true, &[]), "um dia");
        assert_eq!(tidy("um dia", None, true, &[]), "um dia");
        assert_eq!(tidy("um, yes", Some("en"), false, &[]), "um, yes");
    }

    #[test]
    fn taught_words_are_spelled_as_taught() {
        let words = [word("Dragent", &["dragon t", "drag ent"]), word("Dragent Cloud", &[]), word("Kubernetes", &["cube"])];
        let tidy = |text| tidy(text, Some("en"), false, &words);
        assert_eq!(tidy("open dragon T, then drag ent."), "open Dragent, then Dragent.");
        assert_eq!(tidy("dragent cloud on cubes and cube"), "Dragent Cloud on cubes and Kubernetes");
    }

    #[test]
    fn words_are_found_where_nothing_separates_them() {
        assert_eq!(tidy("打开龙根吧", Some("zh"), false, &[word("龙亘", &["龙根"])]), "打开龙亘吧");
    }

    #[test]
    fn phrases_join_as_the_script_does() {
        let mut text = String::new();
        join(&mut text, " Hello. ");
        join(&mut text, "World.");
        assert_eq!(text, "Hello. World.");
        let mut text = "你好。".to_string();
        join(&mut text, "世界");
        assert_eq!(text, "你好。世界");
    }
}
