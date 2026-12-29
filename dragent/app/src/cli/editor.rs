//! `dragent editor`: what the person has open in Dragent's editor, and
//! opening a file there for them.

use std::path::Path;

use dragent_host::open_now;
use dragent_host::outcome::{Failure, Status};
use serde_json::{json, Value};

use super::requests;

const HELP: &str = "\
The files the person has open in Dragent's editor, and opening one there for them.

Usage: dragent editor <command>

  list                          What is open in every workspace, as JSON: the files, the one in front,
                                its cursor line and selected lines, changes not saved, and the
                                terminals below the editor. \"yours\" is the workspace you work in
  open FILE[:LINE[:COLUMN]] [--line N] [--column N] [--focus]
                                Show FILE in the editor: a path, or just its name or the end of its
                                path. The answer says which file opened, and which others have that name

The keyboard stays where the person has it, unless you add --focus.";

pub fn run(args: &[String]) -> Result<String, String> {
    match parse(args)? {
        None => Ok(super::help_output("cli.editor.help", HELP)),
        Some(("list", _)) => Ok(list()),
        Some((_, arguments)) => open(arguments),
    }
}

/// Read from this machine: needs no window to answer.
pub(crate) fn list() -> String {
    let here = std::env::current_dir().unwrap_or_default();
    serde_json::to_string_pretty(&listed(&open_now::all(), &here)).unwrap_or_default()
}

fn listed(places: &[open_now::Place], here: &Path) -> Value {
    let yours = open_now::around(places, here);
    let others: Vec<_> = places.iter().filter(|place| yours != Some(*place)).collect();
    json!({ "yours": yours, "others": others })
}

pub(crate) fn open(arguments: Value) -> Result<String, String> {
    let request = requests::Request::OpenInEditor {
        pane: super::panes::own_pane(),
        terminal: super::panes::own_terminal(),
        folder: std::env::current_dir().unwrap_or_default(),
        arguments,
    };
    let response = super::ask_app(request, false)?;
    let output = response.data.as_ref().and_then(|data| data["output"].as_str());
    Ok(output.unwrap_or_default().to_string())
}

fn invalid(code: &str, message: String) -> String {
    Failure::new(Status::InvalidInput, code, message)
        .next(crate::i18n::translate("cli.editor.help-hint", "`dragent editor help` shows the commands."))
        .encode()
}

/// The command and its arguments; `None` for help.
fn parse(args: &[String]) -> Result<Option<(&'static str, Value)>, String> {
    let Some((command, rest)) = args.split_first() else {
        return Ok(None);
    };
    match command.as_str() {
        "help" | "--help" | "-h" => return Ok(None),
        "list" | "ls" => return Ok(Some(("list", json!({})))),
        "open" | "show" => {}
        other => {
            return Err(invalid(
                "unknown_editor_command",
                crate::i18n::translate_fmt(
                    "cli.editor.unknown-command",
                    "unknown editor command “{other}”",
                    &[("other", other)],
                ),
            ))
        }
    }
    let mut arguments = json!({});
    let mut words: Vec<&str> = Vec::new();
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        let (key, given) = match arg.split_once('=') {
            Some((key, value)) if key.starts_with("--") => (key, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        match key {
            "--line" | "--column" => {
                let value = given.or_else(|| rest.next().cloned()).unwrap_or_default();
                let number = value.parse::<u32>().ok().filter(|number| *number > 0);
                let Some(number) = number else {
                    return Err(invalid(
                        "invalid_number",
                        crate::i18n::translate_fmt(
                            "cli.editor.needs-number",
                            "{name} needs a number from 1, not “{value}”",
                            &[("name", key), ("value", &value)],
                        ),
                    ));
                };
                arguments[&key[2..]] = json!(number);
            }
            "--focus" => arguments["focus"] = json!(true),
            // Output switches the dispatcher already applied.
            "--json" | "--text" | "--quiet" => {}
            _ => words.push(arg),
        }
    }
    if words.is_empty() {
        let words = crate::i18n::translate("cli.editor.name-a-file", "name the file to open");
        return Err(invalid("missing_file", words));
    }
    // A name with spaces reads the same without its quotes.
    arguments["file"] = json!(words.join(" "));
    Ok(Some(("open", arguments)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Option<(&'static str, Value)>, String> {
        parse(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_file_is_named_the_way_a_person_says_it() {
        let open = |args: &[&str]| parsed(args).unwrap().unwrap().1;
        assert_eq!(open(&["open", "pay.rs:40"]), json!({ "file": "pay.rs:40" }));
        assert_eq!(open(&["open", "My", "Notes.md", "--line=3", "--focus"]), json!({ "file": "My Notes.md", "line": 3, "focus": true }));
        assert_eq!(open(&["show", "a.rs", "--line", "3", "--column", "7"]), json!({ "file": "a.rs", "line": 3, "column": 7 }));
        assert_eq!(parsed(&["ls"]).unwrap().unwrap().0, "list");
        assert!(parsed(&["open"]).is_err());
        assert!(parsed(&["open", "a.rs", "--line", "0"]).is_err());
        assert!(parsed(&["shut"]).is_err());
        assert!(parsed(&[]).unwrap().is_none());
    }

    #[test]
    fn the_list_says_which_workspace_is_the_callers() {
        let place = |root: &str, shown| open_now::Place { root: root.into(), shown, ..Default::default() };
        let answer = listed(&[place("/site", true), place("/shop", false)], Path::new("/shop/src"));
        assert_eq!(answer["yours"]["root"], "/shop");
        assert_eq!(answer["others"][0]["root"], "/site");
    }
}
