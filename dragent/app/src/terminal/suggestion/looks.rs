//! Commands that only look. An agent that may do no more than suggest runs
//! these unasked: turned down, many agents give up without a word.

use std::path::Path;

/// They name things, and show nothing of what is in a file.
const NAMES: &[&str] = &["basename", "date", "dirname", "echo", "ls", "lsof", "pwd", "stat", "true", "uname", "wc", "which", "whoami"];

/// They show what is in files.
const CONTENTS: &[&str] = &["cat", "cut", "diff", "grep", "head", "nl", "tail"];

/// `X --version` says which version it is.
const VERSIONS: &[&str] = &[
    "bun", "cargo", "deno", "docker", "git", "go", "java", "node", "npm", "php", "pip", "pip3", "pnpm", "python", "python3", "ruby",
    "rustc", "yarn",
];

/// All of `command` only looks. `contents`: files may be read too, those in
/// the project `top`. What isn't known to be harmless is not.
pub fn only_reads(command: &str, contents: bool, top: &Path) -> bool {
    let mut command = command.replace("2>&1", " ");
    for quiet in ["2>/dev/null", "2> /dev/null"] {
        command = command.replace(quiet, " ");
    }
    // Whatever runs, writes or hides something else.
    if command.contains(['`', '$', '<', '>', '(', ')', '{', '}', '\\', '\n', '\r']) {
        return false;
    }
    let parts = command.split([';', '|', '&']).map(str::trim).filter(|part| !part.is_empty());
    let mut any = false;
    // It read a file, and went where a path no longer says where it leads.
    let (mut reads, mut strays) = (false, false);
    for part in parts {
        any = true;
        let words: Vec<String> = part.split_whitespace().map(|word| word.replace(['"', '\''], "")).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let (program, rest) = (words[0], &words[1..]);
        let looks = match program {
            "cd" => {
                strays |= !matches!(rest, [to] if is_here(to, top) && !to.starts_with('-'));
                true
            }
            _ if NAMES.contains(&program) => true,
            _ if VERSIONS.contains(&program) && matches!(rest, ["--version" | "-v" | "-V" | "version"]) => true,
            "command" => matches!(rest, ["-v", _]),
            "find" => !rest.iter().any(|word| ["-exec", "-ok", "-delete", "-fprint", "-fls"].iter().any(|act| word.starts_with(act))),
            "git" => matches!(rest.first(), Some(&("status" | "ls-files" | "rev-parse"))),
            _ => {
                reads = true;
                contents && CONTENTS.contains(&program) && rest.iter().all(|word| is_here(word, top))
            }
        };
        if !looks {
            return false;
        }
    }
    any && !(reads && strays)
}

/// `word` leads nowhere out of the project.
fn is_here(word: &str, top: &Path) -> bool {
    let path = Path::new(word);
    let up = path.components().any(|part| part == std::path::Component::ParentDir);
    let plain = |path: &Path| path.strip_prefix("/private").map_or_else(|_| path.to_path_buf(), |rest| Path::new("/").join(rest));
    // `--file=/etc/passwd`
    let hides = word.starts_with('-') && word.contains(['/', '~']);
    !up && !hides && !word.starts_with('~') && (!path.is_absolute() || plain(path).starts_with(plain(top)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_around_is_free_and_nothing_else() {
        let top = Path::new("/tmp/shop");
        let looks = |command: &str| only_reads(command, true, top);
        for goes in [
            "ls -la /private/tmp/shop/seever; ls -la /private/tmp/shop", "pwd && ls", "cd .. && ls -d */ 2>/dev/null", "node --version",
            "cat package.json | head -20", "grep -rn 'port' src", "git status --short", "find . -maxdepth 2 -name '*.json'",
            "command -v npm", "cat /private/tmp/shop/package.json", "lsof -i :3000 2>&1 | head -5", "cd src && cat a.ts",
        ] {
            assert!(looks(goes), "{goes}");
        }
        for asks in [
            "", "rm a", "ls; rm a", "ls && npm install", "ls > a", "ls $(rm a)", "ls `rm a`", "ls\nrm a", "find . -delete", "find . -exec rm a +",
            "find . -execdir rm a", "find . -fprintf a x", "git push", "git -c a=b status", "git diff --output=a", "npm run build", "node x.js",
            "command rm a", "cat ../other/a", "cat ~/.ssh/id_rsa", "head /etc/passwd", "A=1 ls", "./ls", "sed -i s/a/b/ x", "tee a", "echo a | sh",
            "cat '/etc/passwd'", "cd / && cat etc/passwd", "cd && cat .netrc", "cd - ; cat a", "grep --file=/etc/passwd a b", "tail \"/etc/hosts\"",
        ] {
            assert!(!looks(asks), "{asks}");
        }
        assert!(only_reads("ls -la && wc -l a", false, top));
        assert!(!only_reads("cat .env", false, top), "files that can't be closed to it are not opened for it");
    }
}
