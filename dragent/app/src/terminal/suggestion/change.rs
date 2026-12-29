//! A suggested change to files: checked against what is on disk before it is
//! shown, written only when the person accepts it, and undone while nobody
//! touched the file since.

use std::path::PathBuf;

/// One file as it would be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub file: PathBuf,
    /// As the card names it.
    pub name: String,
    /// `None`: the file is new.
    pub before: Option<String>,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Same,
    Gone,
    New,
}

/// A line of the picture. `None` for lines left out between two parts.
pub type Shown = Option<(usize, Kind, String)>;

/// Lines around a change that are shown with it.
const AROUND: usize = 2;

impl Change {
    /// The changed lines with a few around them.
    pub fn lines(&self) -> Vec<Shown> {
        let old: Vec<&str> = self.before.as_deref().unwrap_or_default().lines().collect();
        let new: Vec<&str> = self.after.lines().collect();
        let all = compare(&old, &new);
        let near = |at: usize| {
            let from = at.saturating_sub(AROUND);
            all[from..(at + AROUND + 1).min(all.len())].iter().any(|(_, kind, _)| *kind != Kind::Same)
        };
        let mut shown = Vec::new();
        for (at, line) in all.iter().enumerate() {
            if near(at) {
                shown.push(Some(line.clone()));
            } else if shown.last().is_some_and(Option::is_some) {
                shown.push(None);
            }
        }
        if shown.last() == Some(&None) {
            shown.pop();
        }
        shown
    }
}

/// `old` turned into `new`, line by line, with each line's number.
fn compare(old: &[&str], new: &[&str]) -> Vec<(usize, Kind, String)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let mut lines: Vec<_> = new[..start].iter().enumerate().map(|(at, line)| (at + 1, Kind::Same, line.to_string())).collect();
    let gone = |at: usize| (start + at + 1, Kind::Gone, a[at].to_string());
    let added = |at: usize| (start + at + 1, Kind::New, b[at].to_string());
    // Two far-apart parts of a long file: too much to compare line by line.
    const MOST: usize = 4_000_000;
    if a.len().saturating_mul(b.len()) > MOST {
        lines.extend((0..a.len()).map(gone));
        lines.extend((0..b.len()).map(added));
    } else {
        // The longest run of lines both have, from each place on.
        let wide = b.len() + 1;
        let mut common = vec![0u32; (a.len() + 1) * wide];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                common[i * wide + j] = match a[i] == b[j] {
                    true => common[(i + 1) * wide + j + 1] + 1,
                    false => common[(i + 1) * wide + j].max(common[i * wide + j + 1]),
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i] == b[j] {
                lines.push((start + j + 1, Kind::Same, b[j].to_string()));
                (i, j) = (i + 1, j + 1);
            } else if j == b.len() || (i < a.len() && common[(i + 1) * wide + j] >= common[i * wide + j + 1]) {
                lines.push(gone(i));
                i += 1;
            } else {
                lines.push(added(j));
                j += 1;
            }
        }
    }
    lines.extend((new.len() - end..new.len()).map(|at| (at + 1, Kind::Same, new[at].to_string())));
    lines
}

#[cfg(not(target_family = "wasm"))]
pub use files::{apply, prepare, undo};

#[cfg(not(target_family = "wasm"))]
mod files {
    use std::path::{Component, Path, PathBuf};

    use super::super::offer::Edit;
    use super::Change;
    use crate::remote_fs;

    /// Larger files aren't changed from a card.
    const LARGEST: u64 = 2 * 1024 * 1024;

    /// What `edits` make of the files in the project `top`, with the terminal
    /// in `folder`. `Err`: why not, told to the agent. Reads the disk:
    /// background threads only.
    pub fn prepare(folder: &Path, top: &Path, edits: &[Edit]) -> Result<Vec<Change>, String> {
        let mut changes: Vec<Change> = Vec::new();
        for edit in edits {
            let name = &edit.path;
            if edit.old.contains("[hidden ") || edit.new.contains("[hidden ") {
                return Err(format!("{name}: \"[hidden …]\" stands for a secret and can't be written to a file."));
            }
            let file = find(folder, top, name)?;
            let at = match changes.iter().position(|change| change.file == file) {
                Some(at) => at,
                None => {
                    let before = read(&file).map_err(|why| format!("{name}: {why}"))?;
                    changes.push(Change {
                        name: file.strip_prefix(top).unwrap_or(&file).display().to_string(),
                        after: before.clone().unwrap_or_default(),
                        before,
                        file,
                    });
                    changes.len() - 1
                }
            };
            let change = &mut changes[at];
            let windows = change.after.contains("\r\n");
            let ends = |text: &str| if windows { text.replace('\n', "\r\n") } else { text.to_string() };
            let (old, new) = (ends(&edit.old), ends(&edit.new));
            if old.is_empty() {
                if !change.after.is_empty() {
                    return Err(format!("{name}: the file exists, so say which lines are to change."));
                }
                change.after = format!("{new}\n");
                continue;
            }
            let after = match change.after.matches(old.as_str()).count() {
                1 if new.is_empty() => {
                    // Lines that go take their line's end with them.
                    let end = if windows { "\r\n" } else { "\n" };
                    let whole = format!("{old}{end}");
                    let gone = if change.after.contains(&whole) { whole } else { old };
                    change.after.replacen(&gone, "", 1)
                }
                1 => change.after.replacen(&old, &new, 1),
                0 => return Err(format!("{name}: the lines to change aren't in the file as you wrote them.")),
                _ => return Err(format!("{name}: the lines to change are in the file more than once. Give more of them.")),
            };
            change.after = after;
        }
        changes.retain(|change| change.before.as_ref() != Some(&change.after));
        match changes.is_empty() {
            true => Err("The change leaves everything as it is.".to_string()),
            false => Ok(changes),
        }
    }

    /// The file an agent calls `name`, never one outside the project.
    fn find(folder: &Path, top: &Path, name: &str) -> Result<PathBuf, String> {
        let outside = || format!("{name}: only files in this project can be changed.");
        // An agent on another machine names a file by its path there.
        let there = remote_fs::resolve(top).filter(|_| name.starts_with('/'));
        let name_here = there.map_or(PathBuf::from(name), |there| remote_fs::alias(&there.machine_id, name));
        let candidates = [plainly(&folder.join(&name_here)), plainly(&top.join(&name_here))];
        // A new file goes where the first folder of its name already is.
        let first = name_here.components().find(|part| matches!(part, Component::Normal(_)));
        let known = |base: &Path| name_here.components().count() > 1 && first.is_some_and(|part| remote_fs::path_exists(&base.join(part)));
        let from_top = !name_here.is_absolute() && !known(folder) && known(top);
        let inside = |file: &&PathBuf| file.starts_with(top) && *file != top;
        let file = candidates
            .iter()
            .filter(inside)
            .find(|file| remote_fs::path_exists(file))
            .or_else(|| candidates.iter().skip(usize::from(from_top)).find(inside))
            .ok_or_else(outside)?
            .clone();
        if remote_fs::is_remote(top) {
            return Ok(file);
        }
        // Through links too: what is really there has to be inside.
        let real_top = top.canonicalize().map_err(|error| format!("{name}: {error}"))?;
        let there = file.ancestors().find(|above| above.exists()).unwrap_or(top);
        let real = there.canonicalize().map_err(|error| format!("{name}: {error}"))?;
        real.starts_with(&real_top).then_some(file).ok_or_else(outside)
    }

    /// `path` without `.` and `..`.
    fn plainly(path: &Path) -> PathBuf {
        let mut plain = PathBuf::new();
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => drop(plain.pop()),
                part => plain.push(part),
            }
        }
        plain
    }

    fn read(file: &Path) -> Result<Option<String>, String> {
        let bytes = if remote_fs::is_remote(file) {
            match remote_fs::path_exists(file) {
                true => remote_fs::read(file)?,
                false => return Ok(None),
            }
        } else {
            match std::fs::metadata(file) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.to_string()),
                Ok(about) if !about.is_file() => return Err("it isn't a file.".to_string()),
                Ok(about) if about.len() > LARGEST => return Err("the file is too large.".to_string()),
                Ok(_) => std::fs::read(file).map_err(|error| error.to_string())?,
            }
        };
        String::from_utf8(bytes).map(Some).map_err(|_| "it isn't a text file.".to_string())
    }

    fn write(file: &Path, text: &str) -> Result<(), String> {
        if remote_fs::is_remote(file) {
            if let Some(above) = file.parent().filter(|above| !remote_fs::path_exists(above)) {
                remote_fs::create_dir_all(above)?;
            }
            return remote_fs::write(file, text.as_bytes());
        }
        let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
        folder.and_then(|()| std::fs::write(file, text)).map_err(|error| error.to_string())
    }

    /// Writes all of `changes`, or none. Background threads only.
    pub fn apply(changes: &[Change]) -> Result<(), String> {
        for change in changes {
            if read(&change.file)? != change.before {
                return Err(crate::i18n::translate_fmt(
                    "terminal.suggest.file-changed",
                    "{file} changed since, so nothing was written. Ask again.",
                    &[("file", &change.name)],
                ));
            }
        }
        for (at, change) in changes.iter().enumerate() {
            if let Err(why) = write(&change.file, &change.after) {
                // The one that failed may be half written.
                put_back(&changes[..=at]);
                return Err(format!("{}: {why}", change.name));
            }
        }
        Ok(())
    }

    /// Puts the files back, unless one was touched since.
    pub fn undo(changes: &[Change]) -> Result<(), String> {
        for change in changes {
            if read(&change.file)?.as_ref() != Some(&change.after) {
                return Err(crate::i18n::translate_fmt(
                    "terminal.suggest.cannot-undo",
                    "{file} changed since, so it was left as it is.",
                    &[("file", &change.name)],
                ));
            }
        }
        put_back(changes).map_or(Ok(()), Err)
    }

    /// Why one of them couldn't be.
    fn put_back(changes: &[Change]) -> Option<String> {
        let mut failed = None;
        for change in changes {
            let done = match &change.before {
                Some(before) => write(&change.file, before),
                None if remote_fs::is_remote(&change.file) => remote_fs::remove(&change.file),
                None => std::fs::remove_file(&change.file).map_err(|error| error.to_string()),
            };
            if let Err(why) = done {
                failed = Some(format!("{}: {why}", change.name));
            }
        }
        failed
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::super::offer::Edit;
    use super::*;

    fn edit(path: &str, old: &str, new: &str) -> Edit {
        Edit { path: path.into(), old: old.into(), new: new.into() }
    }

    fn project() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("src")).unwrap();
        std::fs::write(folder.path().join("src/a.py"), "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n").unwrap();
        folder
    }

    #[test]
    fn a_change_is_shown_written_and_undone() {
        let folder = project();
        let (top, src) = (folder.path(), folder.path().join("src"));
        // Named from the terminal's folder, and from the project's top.
        let edits = [edit("a.py", "two", "2"), edit("src/a.py", "seven", "7\n7b"), edit("src/new/b.txt", "", "hi")];
        let changes = prepare(&src, top, &edits).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(std::fs::read_to_string(src.join("a.py")).unwrap().lines().nth(1), Some("two"), "nothing is written yet");
        let shown: Vec<_> = changes[0]
            .lines()
            .into_iter()
            .map(|line| line.map_or("…".into(), |(at, kind, text)| format!("{at}{}{text}", match kind { Kind::Same => ' ', Kind::Gone => '-', Kind::New => '+' })))
            .collect();
        assert_eq!(shown, ["1 one", "2-two", "2+2", "3 three", "4 four", "5 five", "6 six", "7-seven", "7+7", "8+7b", "9 eight"]);
        apply(&changes).unwrap();
        assert_eq!(std::fs::read_to_string(src.join("a.py")).unwrap(), "one\n2\nthree\nfour\nfive\nsix\n7\n7b\neight\n");
        assert_eq!(std::fs::read_to_string(src.join("new/b.txt")).unwrap(), "hi\n");
        undo(&changes).unwrap();
        assert!(std::fs::read_to_string(src.join("a.py")).unwrap().contains("two") && !src.join("new/b.txt").exists());
    }

    #[test]
    fn what_was_touched_since_is_left_alone() {
        let folder = project();
        let file = folder.path().join("src/a.py");
        let changes = prepare(folder.path(), folder.path(), &[edit("src/a.py", "two", "2")]).unwrap();
        std::fs::write(&file, "mine\n").unwrap();
        assert!(apply(&changes).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        assert!(undo(&changes).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
    }

    #[test]
    fn a_change_that_does_not_fit_is_refused() {
        let folder = project();
        let top = folder.path();
        let refused = |edits: &[Edit]| prepare(top, top, edits).unwrap_err();
        assert!(refused(&[edit("src/a.py", "nine", "9")]).contains("aren't in the file"));
        assert!(refused(&[edit("src/a.py", "e", "9")]).contains("more than once"));
        assert!(refused(&[edit("src/a.py", "", "9")]).contains("exists"));
        assert!(refused(&[edit("src/a.py", "two", "two")]).contains("as it is"));
        assert!(refused(&[edit("src/a.py", "two", "[hidden key]")]).contains("secret"));
        assert!(refused(&[edit("../outside", "", "9")]).contains("in this project"));
        assert!(refused(&[edit("/etc/hosts", "a", "9")]).contains("in this project"));
        #[cfg(unix)]
        {
            let away = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(away.path(), top.join("link")).unwrap();
            assert!(refused(&[edit("link/x", "", "9")]).contains("in this project"));
        }
    }

    #[test]
    fn lines_go_whole_and_windows_line_ends_stay() {
        let folder = project();
        let file = folder.path().join("w.txt");
        std::fs::write(&file, "a\r\nb\r\nc\r\n").unwrap();
        let top = folder.path();
        assert_eq!(prepare(top, top, &[edit("w.txt", "a\nb", "x\ny")]).unwrap()[0].after, "x\r\ny\r\nc\r\n");
        assert_eq!(prepare(top, top, &[edit("w.txt", "b", "")]).unwrap()[0].after, "a\r\nc\r\n");
    }
}
