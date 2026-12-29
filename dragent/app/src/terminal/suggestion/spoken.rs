//! Telling a sentence from a command: what is typed at the command line may
//! be meant for the agent.

/// Who a typed line is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meant {
    /// The shell's, as far as anyone can tell.
    Shell,
    /// It reads like a sentence and begins like a command: `make the button
    /// red`. The shell gets it, unless the agent is asked.
    Either,
    /// The shell could only answer that there is no such command.
    Agent,
}

/// Words sentences are made with and commands hardly are.
const SMALL: &[&str] = &[
    "a", "an", "and", "are", "can", "for", "from", "how", "i", "in", "into", "is", "it", "its", "me", "my", "new", "not", "of",
    "on", "our", "please", "should", "so", "that", "the", "them", "then", "there", "these", "this", "to", "use", "using", "we",
    "what", "when", "where", "which", "who", "why", "with", "you",
];

/// Reads `line`. `known`: the shell knows this program.
pub fn read(line: &str, known: impl Fn(&str) -> bool) -> Meant {
    let line = line.trim();
    let words: Vec<&str> = line.split_whitespace().collect();
    let Some(first) = words.first() else {
        return Meant::Shell;
    };
    if words.len() < 3 || is_code(line, &words) {
        return Meant::Shell;
    }
    let plain = |word: &&&str| {
        let word = word.trim_matches(|c: char| ",.?!:'\"’“”()".contains(c));
        word.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '’' || c == '-') && !word.is_empty()
    };
    let small = words[1..].iter().filter(|word| SMALL.contains(&word.to_lowercase().trim_matches(','))).count();
    let plain = words.iter().filter(plain).count();
    let asks = line.ends_with('?');
    // Mostly words: a file or a number may be among them.
    let prose = plain * 4 >= words.len() * 3;
    if known(first) {
        let either = words.len() >= 4 && (small >= 2 || (small == 1 && words.len() >= 5) || asks) && prose;
        return if either { Meant::Either } else { Meant::Shell };
    }
    match first.chars().next().is_some_and(char::is_alphabetic) && prose {
        true if small > 0 || asks || words.len() >= 5 => Meant::Agent,
        // Short and without a small word: as likely a command misspelt.
        true => Meant::Either,
        false => Meant::Shell,
    }
}

/// It has what only a shell would read.
fn is_code(line: &str, words: &[&str]) -> bool {
    let first = words[0];
    line.contains(['|', ';', '<', '>', '$', '`', '\\', '{', '}', '\n', '#'])
        || line.contains(" & ")
        || line.contains("&&")
        || first.contains(['/', '=', '~', '.', ':', '@', '_', '('])
        || words[1..].iter().any(|word| word.len() > 1 && word.starts_with('-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(name: &str) -> bool {
        ["git", "make", "find", "open", "test", "docker", "npm", "echo", "sort", "ls", "cat"].contains(&name)
    }

    #[test]
    fn sentences_go_to_the_agent() {
        for line in [
            "create a workspace for the login page",
            "add a discount field to checkout, with tests",
            "why does the build fail?",
            "start a team to build the invoices page",
            "fix src/pay.ts so the tests pass",
            "crea una nueva página para las facturas",
            "ändere die Farbe vom Knopf",
        ] {
            assert_eq!(read(line, known), Meant::Agent, "{line}");
        }
    }

    #[test]
    fn what_begins_like_a_command_is_the_shells_unless_asked() {
        for line in ["make the button on the home page red", "find where the token is checked", "gti push origin", "open the page in my browser"] {
            assert_eq!(read(line, known), Meant::Either, "{line}");
        }
    }

    #[test]
    fn commands_stay_commands() {
        for line in [
            "",
            "ls",
            "git push origin main",
            "gti commit -m 'the new page for the shop'",
            "make test lint build",
            "echo a b c",
            "docker compose up web db",
            "./run the thing now",
            "FOO=1 npm test now",
            "cat a.txt | sort the lines",
            "echo this is it > out.txt",
            "npm run build",
            "tool-x --what is this for",
        ] {
            assert_eq!(read(line, known), Meant::Shell, "{line}");
        }
    }
}
