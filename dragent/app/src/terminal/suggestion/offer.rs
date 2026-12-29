//! What an agent suggests, read from its answer: a command to run, a change
//! to files, or only words.

/// An answer, ready for its card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// Its first line, without any marks, for where there is only one.
    pub title: String,
    /// All it says, in markdown, without the command or the change.
    pub text: String,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Words,
    Run(String),
    Edit(Vec<Edit>),
}

/// `old` becomes `new` in the file `path`; no `old`: the file is made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub old: String,
    pub new: String,
}

/// How an agent is to answer, told with everything it is asked.
pub const FORM: &str = "\
(Your answer is shown on a small card in my terminal, not in a chat. Look at files if you need to, but change \
nothing, run nothing that changes anything, ask no questions and present no plan: only suggest. Answer like this:
- First one line of at most ten words: what is wrong, or the answer. No heading, no markdown.
- Then, only when it helps, an empty line and at most two short sentences, in markdown.
- When a shell command is what I need, end with that one command in a ```sh block. It runs in the terminal's folder.
- When files have to change instead, end with one block for each file:
```change path/to/file
<<<<<<<
the lines as they are now, exactly, enough of them to be found only once in the file
=======
the lines as they should be
>>>>>>>
```
A block may hold several such parts. For a new file, leave the first part empty. Suggest a command or a change, never both. \
Never only describe a change to a file: I accept it with one click, so write the block itself. When a value is mine \
to choose, pick a sensible one.)";

/// How an agent that may work is to go about it, told with everything it is
/// asked.
pub const WORK: &str = "\
(You work in my terminal: what you write shows there while you write it, as formatted markdown between my commands, along with each step you take. Do the whole job yourself, with \
every tool you have: look around, change the files, run commands, search the web. Don't just tell me what to do. \
When something failed, find the cause, put it right, then run the failed command again, or the smallest test that \
proves it, and go on until it works or you know why it can't. Start what doesn't end by itself, such as a server, in \
the background. Change files with your editing tool, not with a command, so that I can undo it. When a choice has a sensible answer, take it; ask me only when you can't go on without me. Leave \
everything else in the project as it is. If I only asked something, look it up and answer.
A whole feature is a job like any other: build all of it, piece by piece, and check it as you go. The `dragent` command and the skill of that name do what this app can: when I ask for a workspace, a task for another agent, several agents or a team, or an automation, use it. In a team you lead: plan it, start the workers yourself, and end your turn; its news reaches you here. Workers and new workspaces show by themselves, so don't list them.
Before a stretch of work, say in one short sentence what you are about to do. Don't tell every step: they show by themselves.
Always end with your answer:
- First a sentence with what you did, or the answer itself. No heading above it.
- Then only what helps: the cause, and how you know it works. A few short sentences are enough for most jobs. When I \
asked you to explain or list something, write as much as that takes, in short paragraphs and lists, with headings only \
when it is long. Put names of files, commands and code in backticks.
- Only when there is a command left that I have to run myself, because it needs my password, a file closed to you or \
my own terminal, end with that one command in a ```sh block. Never put a command there that you could run.)";

/// Asked when an agent worked and then said nothing.
pub const SAY: &str = "\
Say in one line of at most ten words what came of it. Then, only when it helps, an empty line and at most three short \
sentences. Do nothing else.";

const OLD: &str = "<<<<<<<";
const MIDDLE: &str = "=======";
const NEW: &str = ">>>>>>>";

/// The longest a title is; the rest goes below it.
const TITLE: usize = 110;

/// Longer than this and an answer explains: a command in the middle of it is
/// one of its examples.
const SHORT: usize = 600;

/// `None`: nothing was said.
pub fn read(said: &str) -> Option<Offer> {
    let mut words: Vec<&str> = Vec::new();
    // Where among the words each command block is.
    let mut commands: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut edits = Vec::new();
    let mut lines = said.lines();
    while let Some(line) = lines.next() {
        let Some(info) = line.trim().strip_prefix("```") else {
            words.push(line);
            continue;
        };
        let mut info = info.trim().splitn(2, char::is_whitespace);
        let kind = info.next().unwrap_or_default().to_lowercase();
        if kind == "change" {
            let path = info.next().unwrap_or_default().trim().trim_matches('`').to_string();
            edits.extend(read_edits(&path, &mut lines));
            continue;
        }
        let block: Vec<&str> = lines.by_ref().take_while(|line| line.trim() != "```").collect();
        let from = words.len();
        words.push(line);
        words.extend(&block);
        words.push("```");
        if matches!(kind.as_str(), "sh" | "bash" | "zsh" | "shell" | "fish" | "console" | "powershell" | "pwsh") {
            commands.extend(one_command(&block).map(|command| (from..words.len(), command)));
        }
    }
    let is_last = |at: &std::ops::Range<usize>| words[at.end..].iter().all(|line| line.trim().is_empty());
    let only = commands.len() == 1 && said.len() < SHORT;
    let run = commands.pop().filter(|(at, _)| only || is_last(at));
    let what = match run {
        // Changes say more exactly what is to happen than a command beside them.
        _ if !edits.is_empty() => What::Edit(edits),
        Some((at, command)) => {
            words.drain(at);
            What::Run(command)
        }
        None => What::Words,
    };
    let text = words.join("\n").trim().to_string();
    if text.is_empty() && what == What::Words {
        return None;
    }
    let first = text.lines().next().unwrap_or_default();
    let mut title = first;
    if first.chars().count() > TITLE {
        // Everything on one line: its first sentence.
        title = first.split_inclusive(['.', '?', '!']).next().unwrap_or(first);
        if title.chars().count() > TITLE {
            let end = first.char_indices().nth(TITLE).map_or(first.len(), |(at, _)| at);
            title = &first[..first[..end].rfind(' ').unwrap_or(end)];
        }
    }
    let title = plain(title);
    let title = title.strip_suffix(['.', ':']).unwrap_or(&title).to_string();
    Some(Offer { title, text, what })
}

/// The parts of one change block. Its content may hold ``` of its own.
fn read_edits<'a>(path: &str, lines: &mut impl Iterator<Item = &'a str>) -> Vec<Edit> {
    #[derive(PartialEq)]
    enum In {
        Between,
        Old,
        New,
    }
    let mut edits = Vec::new();
    let (mut old, mut new) = (Vec::new(), Vec::new());
    let mut place = In::Between;
    for line in lines {
        match place {
            In::Between if line.trim() == "```" => break,
            In::Between if line.starts_with(OLD) => place = In::Old,
            In::Between => {}
            In::Old if line.trim_end() == MIDDLE => place = In::New,
            In::Old => old.push(line),
            In::New if line.starts_with(NEW) => {
                let joined = |lines: &mut Vec<&str>| std::mem::take(lines).join("\n");
                edits.push(Edit { path: path.to_string(), old: joined(&mut old), new: joined(&mut new) });
                place = In::Between;
            }
            In::New => new.push(line),
        }
    }
    if path.is_empty() {
        edits.clear();
    }
    edits
}

/// One line to run: several commands follow each other only as each succeeds.
fn one_command(block: &[&str]) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in block {
        let line = line.trim();
        let line = line.strip_prefix("$ ").unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match lines.last_mut().filter(|above| above.ends_with('\\')) {
            Some(above) => {
                above.pop();
                *above = format!("{} {line}", above.trim_end());
            }
            None => lines.push(line.to_string()),
        }
    }
    // A loop or a here-document is one command over several lines.
    let whole = |line: &String| !line.contains("<<") && !line.ends_with(['{', '(', '|', '&', ';']);
    let blocks = ["do", "then", "done", "fi", "else", "}", ")"];
    if lines.len() > 1 && (!lines.iter().all(whole) || lines.iter().any(|line| blocks.contains(&line.as_str()))) {
        return Some(block.join("\n").trim().to_string());
    }
    (!lines.is_empty()).then(|| lines.join(" && "))
}

/// Without the marks of markdown.
fn plain(line: &str) -> String {
    line.trim_start_matches('#').trim().replace("**", "").replace('`', "")
}

/// Whether running `command` can lose something for good.
pub fn is_risky(command: &str) -> bool {
    let words: Vec<&str> =
        command.split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')')).filter(|w| !w.is_empty()).collect();
    let has = |wanted: &str| words.contains(&wanted);
    let program = |name: &str| words.iter().any(|word| word.rsplit('/').next() == Some(name));
    let flag = |short: char, long: &str| {
        words.iter().any(|word| {
            word.starts_with(long)
                || (word.starts_with('-') && !word.starts_with("--") && word[1..].contains(short))
        })
    };
    let git = program("git");
    ["rm", "rmdir", "unlink", "dd", "mkfs", "shred", "truncate", "Remove-Item", "del"].iter().any(|name| program(name))
        || (git && has("reset") && has("--hard"))
        || (git && has("clean") && flag('f', "--force"))
        || (git && has("push") && flag('f', "--force"))
        || (git && has("branch") && has("-D"))
        || (git && (has("restore") || (has("checkout") && has("--"))))
        || (git && has("stash") && (has("drop") || has("clear")))
        || (program("kill") && has("-9"))
        || program("killall")
        || program("pkill")
        || (program("docker") && (has("prune") || has("rm") || has("rmi")))
        || (program("find") && has("-delete"))
        || (program("kubectl") && has("delete"))
        || (program("terraform") && has("destroy"))
        || command.to_lowercase().contains("drop table")
        || command.to_lowercase().contains("drop database")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_read_with_its_words() {
        let offer = read("The **stripe** package isn't installed.\n\nThe tests import it.\n\n```sh\nnpm install stripe\n```\n");
        let offer = offer.unwrap();
        assert_eq!(offer.title, "The stripe package isn't installed");
        assert_eq!(offer.text, "The **stripe** package isn't installed.\n\nThe tests import it.");
        assert_eq!(offer.what, What::Run("npm install stripe".into()));
    }

    #[test]
    fn a_change_is_read_even_with_fences_in_it() {
        let said = "Close the bracket\n\n```change src/hello.py\n<<<<<<<\nprint(\"a\"\n=======\nprint(\"a\")\n>>>>>>>\n<<<<<<<\n```\nb\n=======\nc\n>>>>>>>\n```\n```change new.txt\n<<<<<<<\n=======\nhi\n>>>>>>>\n```";
        let offer = read(said).unwrap();
        let edit = |path: &str, old: &str, new: &str| Edit { path: path.into(), old: old.into(), new: new.into() };
        assert_eq!(
            offer.what,
            What::Edit(vec![
                edit("src/hello.py", "print(\"a\"", "print(\"a\")"),
                edit("src/hello.py", "```\nb", "c"),
                edit("new.txt", "", "hi"),
            ])
        );
        assert_eq!((offer.title.as_str(), offer.text.as_str()), ("Close the bracket", "Close the bracket"));
    }

    #[test]
    fn words_alone_and_nothing_at_all() {
        let long = format!("Port 3000 is used by node. {}", "It has been running since this morning. ".repeat(4));
        let offer = read(&long).unwrap();
        assert_eq!(offer.title, "Port 3000 is used by node");
        assert_eq!(offer.text, long.trim());
        assert_eq!(offer.what, What::Words);
        assert_eq!(read(" \n"), None);
        // No sentence ends in time, and the letters are wide.
        assert!(read(&"é ".repeat(200)).unwrap().title.chars().count() <= TITLE);
        // Cut short in the middle of a block.
        assert_eq!(read("x\n```change a\n<<<<<<<\nq").unwrap().what, What::Words);
    }

    #[test]
    fn an_explanation_keeps_its_examples() {
        let long = format!("# Setup\n\nInstall it:\n\n```sh\nnpm install\n```\n\n{}", "Then it works. ".repeat(60));
        let offer = read(&long).unwrap();
        assert_eq!((offer.title.as_str(), &offer.what), ("Setup", &What::Words));
        assert_eq!(offer.text, long.trim(), "as it was written");
        let offer = read(&format!("{long}\n```sh\nnpm start\n```\n")).unwrap();
        assert_eq!((offer.text.as_str(), offer.what), (long.trim(), What::Run("npm start".into())));
        let js = "Use this:\n```js\nlet a = 1;\n```";
        assert_eq!(read(js).unwrap().text, js);
    }

    #[test]
    fn several_lines_become_one_command() {
        let run = |block: &str| match read(&format!("x\n```sh\n{block}\n```")).unwrap().what {
            What::Run(command) => command,
            other => panic!("{other:?}"),
        };
        assert_eq!(run("# first\n$ npm install\nnpm test"), "npm install && npm test");
        assert_eq!(run("docker run \\\n  -p 80:80 nginx"), "docker run -p 80:80 nginx");
        assert_eq!(run("for f in *; do\necho $f\ndone"), "for f in *; do\necho $f\ndone");
    }

    #[test]
    fn what_can_lose_work_is_told_apart() {
        for risky in ["rm -rf build", "sudo /bin/rm x", "git reset --hard HEAD~1", "git push -f", "git push --force-with-lease", "kill -9 $(lsof -ti :3000)", "docker system prune", "ls && rm a"] {
            assert!(is_risky(risky), "{risky}");
        }
        for fine in ["npm install", "git push", "git push --set-upstream origin a", "git checkout -b x", "lsof -i :3000", "npm run format", "git commit -m 'rmx'"] {
            assert!(!is_risky(fine), "{fine}");
        }
    }
}
