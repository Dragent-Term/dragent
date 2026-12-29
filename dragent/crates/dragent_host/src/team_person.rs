//! What the person wrote to a lead, out of the text the lead got.

/// The person's own words in what the courier made of them (`person_text`), for whoever
/// shows the lead's conversation; `None` for anything else.
pub fn person_said(text: &str) -> Option<String> {
    let told = text.strip_prefix("[Dragent team ")?.split_once("] ")?.1;
    if let Some(said) = told.strip_prefix("The person acknowledged on the team's page (") {
        let said = said.rsplit_once("). Nothing to answer")?.0;
        let words = said.split(", #").filter_map(|one| Some(one.split_once(" \"")?.1.trim_end_matches('"')));
        return Some(words.collect::<Vec<_>>().join("\n"));
    }
    let messages = told.strip_prefix("The person wrote to you from the team's page.")?.split_once("\n\nMessage #")?.1;
    let messages = messages.rsplit_once("\n\nAct on it now.")?.0;
    let words = messages.split("\n\nMessage #").filter_map(|one| Some(one.split_once(":\n")?.1.trim()));
    Some(words.collect::<Vec<_>>().join("\n\n"))
}
