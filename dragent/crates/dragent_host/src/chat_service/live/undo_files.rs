//! Pictures of a chat folder's files, kept as git objects, and putting them
//! back.
//!
//! A picture is a commit of the whole repository the folder is in (the folder
//! may be a subfolder of it), made with an index of its own so the person's
//! index, HEAD, branches, stash and hooks are never touched. Each is kept by a
//! ref under `refs/dragent/chats/<chat>/<turn>-before|after`.
//!
//! A file is put back only when it still holds what the last undone turn left,
//! and nobody changed it between those turns. The person and other agents may
//! work in the same folder at the same time, so only files the agent's own
//! edits named are put back: what else changed during a turn may be someone
//! else's, or a command's, and is left alone.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use uuid::Uuid;

/// How long one git call may take before it is stopped.
const GIT_LIMIT: Duration = Duration::from_secs(20);
/// How long a caller waits for a queued picture.
const WAIT_LIMIT: Duration = Duration::from_secs(25);
/// Untracked files over this are left out of a picture.
const BIG: u64 = 10 * 1024 * 1024;
/// With more untracked than this there is no picture: it would copy a whole
/// disk of downloads or a home folder.
const MOST_UNTRACKED: u64 = 256 * 1024 * 1024;
const MOST_UNTRACKED_FILES: usize = 20_000;
/// Where refs of chat pictures live.
const REFS: &str = "refs/dragent/chats";
/// Git's modes, as it writes them (octal).
const MODE_FILE: u32 = 0o100644;
const MODE_EXE: u32 = 0o100755;
const MODE_LINK: u32 = 0o120000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Before,
    After,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Before => "before",
            Side::After => "after",
        }
    }
}

/// A file as a picture holds it: its mode and the object of its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Held {
    pub mode: u32,
    pub sha: String,
}

/// What is on disk at a path.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Disk {
    Missing,
    File(Held),
    /// A folder, or something else undoing won't touch.
    Odd,
}

/// A file undoing would handle, and what stands in its way.
#[derive(Clone, Debug)]
pub(super) struct Planned {
    /// From the repository's root.
    pub path: PathBuf,
    /// What the person is shown.
    pub shown: String,
    /// What it was before the first turn that changed it.
    pub target: Option<Held>,
    /// What the last turn that changed it left.
    pub after_last: Option<Held>,
    /// A turn changed it without the agent's edits naming it.
    pub unsure: bool,
    pub changed_since: bool,
}

// ── The repository ──

/// The repository a chat's folder is in.
pub(super) struct Repo {
    root: PathBuf,
    /// The folder the chat works in, which undoing never removes.
    folder: PathBuf,
}

fn now_unique() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Git's answer without the line's end, which is no part of a path.
fn line_of(bytes: &[u8]) -> &[u8] {
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    bytes.strip_suffix(b"\r").unwrap_or(bytes)
}

fn str_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_string()
}

#[cfg(unix)]
fn os_from_bytes(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    OsStr::from_bytes(bytes).to_os_string()
}

#[cfg(not(unix))]
fn os_from_bytes(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(unix)]
fn bytes_of(os: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    os.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn bytes_of(os: &OsStr) -> Vec<u8> {
    os.to_string_lossy().as_bytes().to_vec()
}

#[cfg(unix)]
fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &std::fs::Metadata) -> bool {
    false
}

fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let bits = match mode {
            MODE_EXE => 0o755,
            _ => 0o644,
        };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits))?;
    }
    let _ = (path, mode);
    Ok(())
}

impl Repo {
    /// The repository `folder` is in, or `None` when it isn't in one.
    pub fn find(folder: &Path) -> Option<Self> {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(folder)
            .args(["rev-parse", "--show-toplevel"])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let out = command.output().ok()?;
        if !out.status.success() {
            return None;
        }
        let root = PathBuf::from(os_from_bytes(line_of(&out.stdout)));
        let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        // A home folder kept in git holds far more than work.
        let home = dirs::home_dir().and_then(|home| home.canonicalize().ok());
        let root_is_home = home.is_some() && root.canonicalize().ok() == home;
        (root.is_dir() && !root_is_home).then_some(Repo { root, folder })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn command(&self, args: &[OsString], env: &[(&str, OsString)]) -> Command {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.root);
        for config in [
            "user.name=Dragent",
            "user.email=chat@dragent.local",
            "commit.gpgsign=false",
            "tag.gpgsign=false",
            "gc.auto=0",
            "advice.detachedHead=false",
            "core.hooksPath=/dev/null",
        ] {
            command.arg("-c").arg(config);
        }
        command
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "true")
            .env("GIT_PAGER", "cat")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
        for (name, value) in env {
            command.env(name, value);
        }
        command
    }

    /// Run git, and give its output. Never waits longer than [`GIT_LIMIT`].
    fn git(
        &self,
        args: &[OsString],
        env: &[(&str, OsString)],
        stdin: Option<&[u8]>,
    ) -> Result<Vec<u8>, String> {
        let out_path = std::env::temp_dir().join(format!("dragent-git-out-{}", now_unique()));
        let err_path = std::env::temp_dir().join(format!("dragent-git-err-{}", now_unique()));
        let out = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
        let err = std::fs::File::create(&err_path).map_err(|e| e.to_string())?;
        let mut command = self.command(args, env);
        command
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err))
            .stdin(match stdin {
                Some(_) => Stdio::piped(),
                None => Stdio::null(),
            });
        let result = (|| {
            let mut child = command
                .spawn()
                .map_err(|e| format!("Couldn't run git: {e}"))?;
            if let (Some(bytes), Some(mut into)) = (stdin, child.stdin.take()) {
                use std::io::Write;
                let _ = into.write_all(bytes);
                drop(into);
            }
            let deadline = Instant::now() + GIT_LIMIT;
            let mut pause = Duration::from_millis(1);
            loop {
                match child.try_wait().map_err(|e| e.to_string())? {
                    Some(status) => break Ok(status.success()),
                    None if Instant::now() >= deadline => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err("git took too long, so it was stopped.".to_string());
                    }
                    None => {
                        std::thread::sleep(pause);
                        pause = (pause * 2).min(Duration::from_millis(20));
                    }
                }
            }
        })();
        let said = std::fs::read(&out_path).unwrap_or_default();
        let wrong = std::fs::read(&err_path).unwrap_or_default();
        let _ = std::fs::remove_file(&out_path);
        let _ = std::fs::remove_file(&err_path);
        match result? {
            true => Ok(said),
            false => Err(format!(
                "git failed: {}",
                str_of(&wrong).lines().next().unwrap_or("no reason")
            )),
        }
    }

    fn git_str(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        self.git(&args, &[], None)
    }

    /// The repository's own index, which is only ever read.
    fn real_index(&self) -> Option<PathBuf> {
        let out = self.git_str(&["rev-parse", "--git-path", "index"]).ok()?;
        let path = PathBuf::from(os_from_bytes(line_of(&out)));
        Some(if path.is_absolute() {
            path
        } else {
            self.root.join(path)
        })
    }

    /// The commit kept at `chat`'s ref for `turn` and `side`.
    pub fn picture(&self, chat: Uuid, turn: u64, side: Side) -> Option<String> {
        let name = format!("{REFS}/{chat}/{turn}-{}", side.name());
        let out = self
            .git_str(&["rev-parse", "--verify", "--quiet", &name])
            .ok()?;
        let sha = str_of(&out);
        (!sha.is_empty()).then_some(sha)
    }

    /// Take a picture of everything now, under `chat`'s ref for `turn`.
    /// `index` is a file of its own, thrown away after.
    pub fn take(&self, index: &Path, chat: Uuid, turn: u64, side: Side) -> Result<(), String> {
        let taken = self.take_with(index, chat, turn, side);
        let _ = std::fs::remove_file(index);
        let _ = std::fs::remove_file(format!("{}.lock", index.display()));
        taken
    }

    fn take_with(&self, index: &Path, chat: Uuid, turn: u64, side: Side) -> Result<(), String> {
        if let Some(real) = self.real_index() {
            if real.exists() {
                std::fs::copy(&real, index).map_err(|e| e.to_string())?;
            }
        }
        let env = [("GIT_INDEX_FILE", index.as_os_str().to_os_string())];
        let mut add: Vec<OsString> = vec!["add".into(), "-A".into(), "--".into(), ".".into()];
        for big in self.big_untracked(index)? {
            add.push(OsString::from(format!(":(exclude,literal){}", big)));
        }
        self.git(&add, &env, None)?;
        let tree = str_of(&self.git(&[OsString::from("write-tree")], &env, None)?);
        let message = format!("Dragent chat {chat} turn {turn} {}\n", side.name());
        let commit = str_of(&self.git(
            &[OsString::from("commit-tree"), OsString::from(&tree)],
            &[],
            Some(message.as_bytes()),
        )?);
        let name = format!("{REFS}/{chat}/{turn}-{}", side.name());
        self.git(
            &[
                OsString::from("update-ref"),
                OsString::from(name),
                OsString::from(commit),
            ],
            &[],
            None,
        )?;
        Ok(())
    }

    /// Untracked files too big to keep, from the working tree.
    fn big_untracked(&self, index: &Path) -> Result<Vec<String>, String> {
        let env = [("GIT_INDEX_FILE", index.as_os_str().to_os_string())];
        let args: Vec<OsString> = ["ls-files", "-z", "--others", "--exclude-standard"]
            .iter()
            .map(OsString::from)
            .collect();
        let out = self.git(&args, &env, None)?;
        let mut big = Vec::new();
        let (mut files, mut bytes) = (0usize, 0u64);
        for raw in out.split(|byte| *byte == 0) {
            if raw.is_empty() {
                continue;
            }
            let relative = os_from_bytes(raw);
            let meta = std::fs::symlink_metadata(self.root.join(&relative));
            let size = meta.map_or(0, |meta| if meta.is_file() { meta.len() } else { 0 });
            if size > BIG {
                big.push(relative.to_string_lossy().into_owned());
                continue;
            }
            files += 1;
            bytes += size;
            if files > MOST_UNTRACKED_FILES || bytes > MOST_UNTRACKED {
                return Err("Too much here isn't in the repository.".into());
            }
        }
        Ok(big)
    }

    /// The files of a picture: from the repository's root to their mode and
    /// object. Submodules are left out.
    fn files_at(&self, commit: &str) -> Result<BTreeMap<PathBuf, Held>, String> {
        let args: Vec<OsString> = ["ls-tree", "-r", "-z", commit]
            .iter()
            .map(OsString::from)
            .collect();
        let out = self.git(&args, &[], None)?;
        let mut files = BTreeMap::new();
        for record in out.split(|byte| *byte == 0) {
            if record.is_empty() {
                continue;
            }
            let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
                continue;
            };
            let (head, path) = (&record[..tab], &record[tab + 1..]);
            let head = str_of(head);
            let mut parts = head.split(' ');
            let (Some(mode), Some(kind), Some(sha)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if kind != "blob" {
                continue;
            }
            let Ok(mode) = u32::from_str_radix(mode, 8) else {
                continue;
            };
            files.insert(
                PathBuf::from(os_from_bytes(path)),
                Held {
                    mode,
                    sha: sha.to_string(),
                },
            );
        }
        Ok(files)
    }

    /// What is on disk now at `path` (from the root).
    fn disk(&self, path: &Path) -> Result<Disk, String> {
        let abs = self.root.join(path);
        // Through a link, the file would be one outside the repository.
        let mut parent = path.parent();
        while let Some(folder) = parent.filter(|folder| !folder.as_os_str().is_empty()) {
            let meta = std::fs::symlink_metadata(self.root.join(folder));
            if meta.is_ok_and(|meta| !meta.is_dir()) {
                return Ok(Disk::Odd);
            }
            parent = folder.parent();
        }
        let meta = match std::fs::symlink_metadata(&abs) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Disk::Missing),
            Err(error) => return Err(error.to_string()),
        };
        let kind = meta.file_type();
        if kind.is_symlink() {
            let target = std::fs::read_link(&abs).map_err(|e| e.to_string())?;
            let sha = self.hash(&bytes_of(target.as_os_str()))?;
            return Ok(Disk::File(Held {
                mode: MODE_LINK,
                sha,
            }));
        }
        if kind.is_dir() {
            return Ok(Disk::Odd);
        }
        let mode = if executable(&meta) {
            MODE_EXE
        } else {
            MODE_FILE
        };
        let sha = self.hash_file(path)?;
        Ok(Disk::File(Held { mode, sha }))
    }

    fn hash(&self, bytes: &[u8]) -> Result<String, String> {
        let args = [OsString::from("hash-object"), OsString::from("--stdin")];
        let out = self.git(&args, &[], Some(bytes))?;
        Ok(str_of(&out))
    }

    fn hash_file(&self, path: &Path) -> Result<String, String> {
        let args = vec![
            OsString::from("hash-object"),
            OsString::from(format!("--path={}", path.to_string_lossy())),
            OsString::from("--"),
            self.root.join(path).into_os_string(),
        ];
        let out = self.git(&args, &[], None)?;
        Ok(str_of(&out))
    }

    /// A file's bytes as git would check them out: line ends and files kept
    /// elsewhere are as on disk, not as stored.
    fn checked_out(&self, path: &Path, sha: &str) -> Result<Vec<u8>, String> {
        let args = [
            OsString::from("cat-file"),
            OsString::from("--filters"),
            OsString::from(format!("--path={}", path.to_string_lossy())),
            OsString::from(sha),
        ];
        self.git(&args, &[], None)
    }

    /// The bytes of an object.
    fn blob(&self, sha: &str) -> Result<Vec<u8>, String> {
        let args = [
            OsString::from("cat-file"),
            OsString::from("blob"),
            OsString::from(sha),
        ];
        self.git(&args, &[], None)
    }

    /// Put `path` back as `target` says, after checking it is still safe.
    /// True when it was put back (or already was), false when it was kept.
    pub fn restore(&self, planned: &Planned) -> Result<bool, String> {
        let disk = self.disk(&planned.path)?;
        let held = match &disk {
            Disk::Missing => None,
            Disk::File(held) => Some(held.clone()),
            Disk::Odd => None,
        };
        // Already as it was before: nothing to lose, and undoing twice is safe.
        if held == planned.target && !matches!(disk, Disk::Odd) {
            return Ok(true);
        }
        let still_safe =
            !planned.unsure && held == planned.after_last && !matches!(disk, Disk::Odd);
        if !still_safe {
            return Ok(false);
        }
        match &planned.target {
            None => self.remove(&planned.path)?,
            Some(target) => self.put(&planned.path, target)?,
        }
        Ok(true)
    }

    fn put(&self, path: &Path, target: &Held) -> Result<(), String> {
        let abs = self.root.join(path);
        let parent = abs
            .parent()
            .ok_or_else(|| "That file has no folder.".to_string())?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temp = parent.join(format!(".dragent-undo-{}", now_unique()));
        let result = (|| {
            if target.mode == MODE_LINK {
                let bytes = self.blob(&target.sha)?;
                let link = PathBuf::from(os_from_bytes(&bytes));
                #[cfg(unix)]
                std::os::unix::fs::symlink(&link, &temp).map_err(|e| e.to_string())?;
                #[cfg(not(unix))]
                let _ = link;
            } else {
                let bytes = self.checked_out(path, &target.sha)?;
                std::fs::write(&temp, &bytes).map_err(|e| e.to_string())?;
                set_mode(&temp, target.mode).map_err(|e| e.to_string())?;
            }
            std::fs::rename(&temp, &abs).map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    }

    fn remove(&self, path: &Path) -> Result<(), String> {
        let abs = self.root.join(path);
        match std::fs::remove_file(&abs) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        let mut at = abs.parent().map(Path::to_path_buf);
        while let Some(dir) = at {
            if dir == self.root || !dir.starts_with(&self.root) || self.folder.starts_with(&dir) {
                break;
            }
            if std::fs::remove_dir(&dir).is_err() {
                break;
            }
            at = dir.parent().map(Path::to_path_buf);
        }
        Ok(())
    }

    /// Forget the pictures of `chat`'s turns from `from` on.
    pub fn forget(&self, chat: Uuid, from: u64) -> Result<(), String> {
        let prefix = format!("{REFS}/{chat}/");
        let out = self.git_str(&[
            "for-each-ref",
            "--format=%(refname)",
            &format!("{REFS}/{chat}/"),
        ])?;
        let mut doomed = Vec::new();
        for name in str_of(&out).lines() {
            let Some(rest) = name.strip_prefix(&prefix) else {
                continue;
            };
            let turn = rest
                .split('-')
                .next()
                .and_then(|turn| turn.parse::<u64>().ok())
                .unwrap_or(0);
            if turn >= from {
                doomed.push(name.to_string());
            }
        }
        self.delete_refs(&doomed)
    }

    /// Forget all of `chat`'s pictures.
    #[cfg(test)]
    pub fn forget_all(&self, chat: Uuid) -> Result<(), String> {
        self.forget(chat, 0)
    }

    /// Give `to` the pictures `chat` has for its turns up to `up_to`.
    pub fn copy_refs(&self, chat: Uuid, to: Uuid, up_to: u64) -> Result<(), String> {
        let prefix = format!("{REFS}/{chat}/");
        let out = self.git_str(&[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            &format!("{REFS}/{chat}/"),
        ])?;
        let mut input = String::new();
        for line in str_of(&out).lines() {
            let Some((name, sha)) = line.split_once(' ') else {
                continue;
            };
            let Some(rest) = name.strip_prefix(&prefix) else {
                continue;
            };
            let turn = rest
                .split('-')
                .next()
                .and_then(|turn| turn.parse::<u64>().ok())
                .unwrap_or(u64::MAX);
            if turn > up_to {
                continue;
            }
            input.push_str(&format!("update {REFS}/{to}/{rest} {sha}\n"));
        }
        self.update_refs(&input)
    }

    fn delete_refs(&self, names: &[String]) -> Result<(), String> {
        let input: String = names.iter().map(|name| format!("delete {name}\n")).collect();
        self.update_refs(&input)
    }

    /// Change many refs with one call, one instruction a line.
    fn update_refs(&self, input: &str) -> Result<(), String> {
        if input.is_empty() {
            return Ok(());
        }
        self.git(
            &[OsString::from("update-ref"), OsString::from("--stdin")],
            &[],
            Some(input.as_bytes()),
        )?;
        Ok(())
    }
}

// ── Working out what to put back ──

fn changed(
    before: &BTreeMap<PathBuf, Held>,
    after: &BTreeMap<PathBuf, Held>,
) -> Vec<(PathBuf, Option<Held>, Option<Held>)> {
    let mut paths: Vec<&PathBuf> = before.keys().chain(after.keys()).collect();
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .filter_map(|path| {
            let was = before.get(path).cloned();
            let is = after.get(path).cloned();
            (was != is).then(|| (path.clone(), was, is))
        })
        .collect()
}

/// The files an agent's edits named, from the repository's root. They are
/// named whole, or from the chat's folder.
fn named_here(repo: &Repo, chat_folder: &Path, names: &HashSet<String>) -> HashSet<PathBuf> {
    let root = repo.root.canonicalize().unwrap_or_else(|_| repo.root.clone());
    names
        .iter()
        .filter_map(|name| {
            let whole = chat_folder.join(name);
            // The file may be gone, and its folder too: what is left of the
            // way there tells where it was.
            let mut there = whole.parent()?.to_path_buf();
            let mut rest = PathBuf::from(whole.file_name()?);
            loop {
                if let Ok(real) = there.canonicalize() {
                    return Some(real.join(rest).strip_prefix(&root).ok()?.to_path_buf());
                }
                rest = Path::new(there.file_name()?).join(rest);
                there = there.parent()?.to_path_buf();
            }
        })
        .collect()
}

/// What undoing `turns` of `chat` would do. `named`: for each turn, the files
/// its tool changes named.
pub(super) fn plan(
    repo: &Repo,
    chat_folder: &Path,
    chat: Uuid,
    turns: &[u64],
    named: &HashMap<u64, HashSet<String>>,
) -> Result<Vec<Planned>, String> {
    struct Seen {
        target: Option<Held>,
        after_last: Option<Held>,
        unsure: bool,
    }
    let mut seen: BTreeMap<PathBuf, Seen> = BTreeMap::new();
    let mut dirty: HashSet<PathBuf> = HashSet::new();
    let mut previous: Option<BTreeMap<PathBuf, Held>> = None;
    for turn in turns {
        let (Some(before_sha), Some(after_sha)) = (
            repo.picture(chat, *turn, Side::Before),
            repo.picture(chat, *turn, Side::After),
        ) else {
            continue;
        };
        let before = repo.files_at(&before_sha)?;
        let after = repo.files_at(&after_sha)?;
        // Someone worked in the folder between these two turns.
        if let Some(left) = &previous {
            dirty.extend(changed(left, &before).into_iter().map(|(path, _, _)| path));
        }
        let names = named
            .get(turn)
            .map(|names| named_here(repo, chat_folder, names))
            .unwrap_or_default();
        for (path, was, is) in changed(&before, &after) {
            let unsure = !names.contains(&path);
            let held = seen.entry(path).or_insert(Seen {
                target: was,
                after_last: None,
                unsure: false,
            });
            held.after_last = is;
            held.unsure |= unsure;
        }
        previous = Some(after);
    }
    let mut planned = Vec::new();
    for (path, held) in seen {
        let disk = repo.disk(&path)?;
        let now = match &disk {
            Disk::Missing => None,
            Disk::File(now) => Some(now.clone()),
            Disk::Odd => None,
        };
        let odd = matches!(disk, Disk::Odd);
        // Already as it was: nothing to put back.
        if !odd && now == held.target {
            continue;
        }
        let changed_since =
            odd || now != held.after_last || held.unsure || dirty.contains(&path);
        planned.push(Planned {
            shown: shown_path(chat_folder, repo.root(), &path),
            path,
            target: held.target,
            after_last: held.after_last,
            unsure: held.unsure,
            changed_since,
        });
    }
    Ok(planned)
}

/// A path as the person knows it: from the chat's folder, or whole when it is
/// outside it.
fn shown_path(chat_folder: &Path, root: &Path, path: &Path) -> String {
    let whole = root.join(path);
    // The same folder may be named two ways (/var and /private/var).
    let chat_folder = chat_folder
        .canonicalize()
        .unwrap_or_else(|_| chat_folder.to_path_buf());
    let whole = whole.canonicalize().unwrap_or(whole);
    match whole.strip_prefix(&chat_folder) {
        Ok(inside) => inside.to_string_lossy().replace('\\', "/"),
        Err(_) => whole.to_string_lossy().replace('\\', "/"),
    }
}

// ── Pictures in the background ──

enum Job {
    Take {
        turn: u64,
        side: Side,
        done: Option<Sender<()>>,
    },
    Forget {
        from: u64,
        done: Option<Sender<()>>,
    },
    Copy {
        to: Uuid,
        up_to: u64,
        done: Option<Sender<()>>,
    },
    Wait {
        done: Sender<()>,
    },
    Stop,
}

struct Shared {
    chat: Uuid,
    folder: PathBuf,
    jobs: Sender<Job>,
    worker: Mutex<Option<Receiver<Job>>>,
    started: AtomicBool,
}

/// A chat's pictures, taken in the background, one at a time and in order.
#[derive(Clone)]
pub(super) struct UndoStore {
    shared: Arc<Shared>,
}

fn wait(done: Receiver<()>) {
    let _ = done.recv_timeout(WAIT_LIMIT);
}

impl UndoStore {
    pub fn new(chat: Uuid, folder: PathBuf) -> Self {
        let (jobs, worker) = channel();
        UndoStore {
            shared: Arc::new(Shared {
                chat,
                folder,
                jobs,
                worker: Mutex::new(Some(worker)),
                started: AtomicBool::new(false),
            }),
        }
    }

    fn send(&self, job: Job) {
        let shared = &self.shared;
        if !shared.started.swap(true, Ordering::SeqCst) {
            let worker = shared
                .worker
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            if let Some(worker) = worker {
                let shared = shared.clone();
                std::thread::spawn(move || work(shared, worker));
            }
        }
        let _ = shared.jobs.send(job);
    }

    /// A picture of the files as they are now, before `turn` is sent. Waits
    /// for it, so it is taken first.
    pub fn before(&self, turn: u64) {
        let (done, waited) = channel();
        self.send(Job::Take {
            turn,
            side: Side::Before,
            done: Some(done),
        });
        wait(waited);
    }

    /// The same, without waiting: for turns the agent begins itself.
    pub fn note_before(&self, turn: u64) {
        self.send(Job::Take {
            turn,
            side: Side::Before,
            done: None,
        });
    }

    /// A picture of the files as the turn left them.
    pub fn after(&self, turn: u64) {
        self.send(Job::Take {
            turn,
            side: Side::After,
            done: None,
        });
    }

    /// Wait until every picture asked for so far is taken.
    pub fn settle(&self) {
        let (done, waited) = channel();
        self.send(Job::Wait { done });
        wait(waited);
    }

    /// Forget turns `from` on, once, and wait for it.
    pub fn forget_from(&self, from: u64) {
        let (done, waited) = channel();
        self.send(Job::Forget {
            from,
            done: Some(done),
        });
        wait(waited);
    }

    /// Forget everything, and stop the worker.
    pub fn forget_all(&self) {
        let (done, waited) = channel();
        self.send(Job::Forget {
            from: 0,
            done: Some(done),
        });
        wait(waited);
        self.send(Job::Stop);
    }

    /// Give `to` this chat's pictures up to `up_to`, and wait.
    pub fn copy_to(&self, to: Uuid, up_to: u64) {
        let (done, waited) = channel();
        self.send(Job::Copy {
            to,
            up_to,
            done: Some(done),
        });
        wait(waited);
    }
}

fn work(shared: Arc<Shared>, jobs: Receiver<Job>) {
    let mut repo = Repo::find(&shared.folder);
    let mut index = None;
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Take { turn, side, done } => {
                let result = (|| {
                    if repo.is_none() {
                        repo = Repo::find(&shared.folder);
                    }
                    let repo = repo.as_ref().ok_or("This folder isn't in a repository.")?;
                    let index = index.get_or_insert_with(|| {
                        std::env::temp_dir().join(format!("dragent-index-{}", now_unique()))
                    });
                    repo.take(&*index, shared.chat, turn, side)
                })();
                if let Err(error) = result {
                    log::info!(
                        "[chat] no picture of chat {} turn {turn}: {error}",
                        shared.chat
                    );
                }
                if let Some(done) = done {
                    let _ = done.send(());
                }
            }
            Job::Forget { from, done } => {
                let result = repo
                    .as_ref()
                    .ok_or_else(|| "This folder isn't in a repository.".to_string())
                    .and_then(|repo| repo.forget(shared.chat, from));
                if let Err(error) = result {
                    log::info!("[chat] couldn't forget pictures: {error}");
                }
                if let Some(done) = done {
                    let _ = done.send(());
                }
            }
            Job::Copy { to, up_to, done } => {
                let result = repo
                    .as_ref()
                    .ok_or_else(|| "This folder isn't in a repository.".to_string())
                    .and_then(|repo| repo.copy_refs(shared.chat, to, up_to));
                if let Err(error) = result {
                    log::info!("[chat] couldn't copy pictures: {error}");
                }
                if let Some(done) = done {
                    let _ = done.send(());
                }
            }
            Job::Wait { done } => {
                let _ = done.send(());
            }
            Job::Stop => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A real temporary repository with a chat folder in it.
    struct Bench {
        dir: PathBuf,
        folder: PathBuf,
        repo: Repo,
        chat: Uuid,
        index: PathBuf,
    }

    impl Bench {
        fn new(sub: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("dragent-undo-test-{}", now_unique()));
            std::fs::create_dir_all(&dir).unwrap();
            git(&dir, &["init", "-q"]);
            git(&dir, &["config", "user.name", "Test"]);
            git(&dir, &["config", "user.email", "test@example.invalid"]);
            let folder = dir.join(sub);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(dir.join("a.txt"), "one").unwrap();
            std::fs::write(dir.join("b.txt"), "two").unwrap();
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-qm", "start"]);
            let repo = Repo::find(&folder).expect("a repository");
            let index = std::env::temp_dir().join(format!("dragent-undo-index-{}", now_unique()));
            Bench {
                dir,
                folder,
                repo,
                chat: Uuid::new_v4(),
                index,
            }
        }

        fn write(&self, name: &str, words: &str) {
            let path = self.dir.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, words).unwrap();
        }

        fn read(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.dir.join(name)).ok()
        }

        fn snap(&self, turn: u64, side: Side) {
            self.repo.take(&self.index, self.chat, turn, side).unwrap();
        }

        fn plan(&self, turns: &[u64], named: &[(&str, &[&str])]) -> Vec<Planned> {
            let named: HashMap<u64, HashSet<String>> = named
                .iter()
                .map(|(turn, files)| {
                    (
                        turn.parse().unwrap(),
                        files.iter().map(|f| f.to_string()).collect(),
                    )
                })
                .collect();
            plan(&self.repo, &self.folder, self.chat, turns, &named).unwrap()
        }

        fn restore(&self, planned: &[Planned]) -> Vec<(String, bool)> {
            planned
                .iter()
                .map(|one| (one.shown.clone(), self.repo.restore(one).unwrap()))
                .collect()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
            let _ = std::fs::remove_file(&self.index);
        }
    }

    #[test]
    fn a_turn_that_edits_creates_and_deletes_is_put_back() {
        let bench = Bench::new("");
        let head = git(&bench.dir, &["rev-parse", "HEAD"]);
        bench.snap(1, Side::Before);
        bench.write("a.txt", "agent");
        bench.write("c.txt", "made");
        std::fs::remove_file(bench.dir.join("b.txt")).unwrap();
        bench.snap(1, Side::After);

        let edits: &[(&str, &[&str])] = &[("1", &["a.txt", "b.txt", "c.txt"])];
        let planned = bench.plan(&[1], edits);
        let names: Vec<&str> = planned.iter().map(|one| one.shown.as_str()).collect();
        assert_eq!(names, ["a.txt", "b.txt", "c.txt"]);
        assert!(planned.iter().all(|one| !one.changed_since));
        assert_eq!(
            bench.restore(&planned),
            [
                ("a.txt".into(), true),
                ("b.txt".into(), true),
                ("c.txt".into(), true)
            ]
        );
        assert_eq!(bench.read("a.txt").as_deref(), Some("one"));
        assert_eq!(bench.read("b.txt").as_deref(), Some("two"));
        assert_eq!(bench.read("c.txt"), None);
        // The person's index and HEAD never moved.
        assert_eq!(git(&bench.dir, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&bench.dir, &["diff", "--cached", "--name-only"]), "");
        // Doing it again is safe: everything is already as it was.
        assert!(bench.plan(&[1], edits).is_empty());
        assert!(bench.restore(&planned).iter().all(|(_, put)| *put));
        assert_eq!(bench.read("a.txt").as_deref(), Some("one"));
    }

    #[test]
    fn a_file_the_person_changed_afterwards_is_left_alone() {
        let bench = Bench::new("");
        bench.snap(1, Side::Before);
        bench.write("a.txt", "agent");
        bench.snap(1, Side::After);
        bench.write("a.txt", "person");
        let planned = bench.plan(&[1], &[("1", &["a.txt"])]);
        assert!(planned[0].changed_since);
        assert_eq!(bench.restore(&planned), [("a.txt".into(), false)]);
        assert_eq!(bench.read("a.txt").as_deref(), Some("person"));
    }

    #[test]
    fn another_file_the_person_changed_during_the_turn_is_kept() {
        let bench = Bench::new("");
        bench.snap(1, Side::Before);
        // The agent edits a; the person edits b meanwhile.
        bench.write("a.txt", "agent");
        bench.write("b.txt", "person");
        bench.snap(1, Side::After);
        // Only a is named by the agent's tools, so b is not clearly the agent's.
        let planned = bench.plan(&[1], &[("1", &["a.txt"])]);
        let by = |name: &str| planned.iter().find(|one| one.shown == name).unwrap();
        assert!(!by("a.txt").changed_since);
        assert!(by("b.txt").changed_since);
        bench.restore(&planned);
        assert_eq!(bench.read("a.txt").as_deref(), Some("one"));
        assert_eq!(bench.read("b.txt").as_deref(), Some("person"));
    }

    #[test]
    fn a_change_between_two_turns_is_someone_elses() {
        let bench = Bench::new("");
        bench.snap(1, Side::Before);
        bench.write("a.txt", "agent 1");
        bench.snap(1, Side::After);
        // Someone else works while no turn runs.
        bench.write("a.txt", "someone");
        bench.snap(2, Side::Before);
        bench.write("a.txt", "agent 2");
        bench.write("b.txt", "agent 2");
        bench.snap(2, Side::After);
        // Also when the agent changed the same file after them.
        let planned = bench.plan(&[1, 2], &[("1", &["a.txt"]), ("2", &["a.txt", "b.txt"])]);
        let a = planned.iter().find(|one| one.shown == "a.txt").unwrap();
        assert!(a.changed_since);
        let b = planned.iter().find(|one| one.shown == "b.txt").unwrap();
        assert!(!b.changed_since);
    }

    #[test]
    fn a_chat_in_a_subfolder_covers_the_whole_repository() {
        let bench = Bench::new("sub");
        bench.snap(1, Side::Before);
        bench.write("a.txt", "agent");
        bench.write("sub/in.txt", "inside");
        bench.snap(1, Side::After);
        let whole = bench.dir.join("a.txt").to_string_lossy().into_owned();
        let planned = bench.plan(&[1], &[("1", &[&whole, "in.txt"])]);
        let shown: Vec<&str> = planned.iter().map(|one| one.shown.as_str()).collect();
        assert!(shown.contains(&"in.txt"));
        let outside = bench
            .dir
            .canonicalize()
            .unwrap()
            .join("a.txt")
            .to_string_lossy()
            .into_owned();
        assert!(shown.contains(&outside.as_str()), "{shown:?}");
        bench.restore(&planned);
        assert_eq!(bench.read("a.txt").as_deref(), Some("one"));
        assert_eq!(bench.read("sub/in.txt"), None);
        // The chat goes on working in its folder, though it is empty now.
        assert!(bench.folder.is_dir());
    }

    #[test]
    fn what_no_edit_named_may_be_another_agents_and_is_kept() {
        let bench = Bench::new("");
        bench.snap(1, Side::Before);
        bench.write("a.txt", "another agent");
        bench.snap(1, Side::After);
        let planned = bench.plan(&[1], &[]);
        assert!(planned[0].changed_since);
        assert_eq!(bench.restore(&planned), [("a.txt".into(), false)]);
        // A file of the same name elsewhere is not this one.
        assert!(bench.plan(&[1], &[("1", &["docs/a.txt"])])[0].changed_since);
    }

    #[test]
    fn a_tracked_file_the_repository_ignores_is_in_the_picture() {
        let bench = Bench::new("");
        bench.write(".gitignore", "a.txt\n");
        bench.snap(1, Side::Before);
        bench.write("a.txt", "agent");
        bench.snap(1, Side::After);
        let planned = bench.plan(&[1], &[("1", &["a.txt"])]);
        bench.restore(&planned);
        assert_eq!(bench.read("a.txt").as_deref(), Some("one"));
        assert!(!bench.index.exists(), "its own index is thrown away");
    }

    #[test]
    fn line_ends_come_back_as_they_were_on_disk() {
        let bench = Bench::new("");
        bench.write(".gitattributes", "*.txt text eol=crlf\n");
        bench.write("a.txt", "one\r\ntwo\r\n");
        bench.snap(1, Side::Before);
        bench.write("a.txt", "agent\r\n");
        bench.snap(1, Side::After);
        bench.restore(&bench.plan(&[1], &[("1", &["a.txt"])]));
        assert_eq!(bench.read("a.txt").as_deref(), Some("one\r\ntwo\r\n"));
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_written_through_a_linked_folder() {
        let bench = Bench::new("");
        bench.write("in/x.txt", "before");
        bench.snap(1, Side::Before);
        bench.write("in/x.txt", "agent");
        bench.snap(1, Side::After);
        let planned = bench.plan(&[1], &[("1", &["in/x.txt"])]);
        std::fs::rename(bench.dir.join("in"), bench.dir.join("moved")).unwrap();
        std::os::unix::fs::symlink(bench.dir.join("moved"), bench.dir.join("in")).unwrap();
        assert_eq!(bench.restore(&planned), [("in/x.txt".into(), false)]);
        assert_eq!(bench.read("moved/x.txt").as_deref(), Some("agent"));
    }

    #[test]
    fn odd_names_and_an_unborn_branch_work() {
        let dir = std::env::temp_dir().join(format!("dragent-undo-test-{}", now_unique()));
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        let repo = Repo::find(&dir).unwrap();
        let index = std::env::temp_dir().join(format!("dragent-undo-index-{}", now_unique()));
        let chat = Uuid::new_v4();
        let zig = dir.join("a b/ü ñ.txt");
        std::fs::create_dir_all(zig.parent().unwrap()).unwrap();
        std::fs::write(&zig, "before").unwrap();
        repo.take(&index, chat, 1, Side::Before).unwrap();
        std::fs::write(&zig, "after").unwrap();
        repo.take(&index, chat, 1, Side::After).unwrap();
        let planned = {
            let named = HashMap::from([(1, HashSet::from(["a b/ü ñ.txt".to_string()]))]);
            plan(&repo, &dir, chat, &[1], &named).unwrap()
        };
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].shown, "a b/ü ñ.txt");
        repo.restore(&planned[0]).unwrap();
        assert_eq!(std::fs::read_to_string(&zig).unwrap(), "before");
        let _ = std::fs::remove_file(&index);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_big_untracked_file_is_not_kept() {
        let bench = Bench::new("");
        bench.write("big.bin", &"x".repeat((BIG + 1) as usize));
        bench.write("small.txt", "small");
        bench.snap(1, Side::Before);
        let sha = bench.repo.picture(bench.chat, 1, Side::Before).unwrap();
        let files = bench.repo.files_at(&sha).unwrap();
        assert!(files.contains_key(Path::new("small.txt")));
        assert!(!files.contains_key(Path::new("big.bin")));
    }

    #[test]
    fn a_branch_takes_the_pictures_it_kept_and_a_deleted_chat_leaves_none() {
        let bench = Bench::new("");
        bench.snap(1, Side::Before);
        bench.snap(1, Side::After);
        bench.snap(2, Side::Before);
        bench.snap(2, Side::After);
        let copy = Uuid::new_v4();
        bench.repo.copy_refs(bench.chat, copy, 1).unwrap();
        assert!(bench.repo.picture(copy, 1, Side::Before).is_some());
        assert!(bench.repo.picture(copy, 1, Side::After).is_some());
        assert!(bench.repo.picture(copy, 2, Side::Before).is_none());
        bench.repo.forget(bench.chat, 2).unwrap();
        assert!(bench.repo.picture(bench.chat, 1, Side::Before).is_some());
        assert!(bench.repo.picture(bench.chat, 2, Side::After).is_none());
        bench.repo.forget_all(bench.chat).unwrap();
        bench.repo.forget_all(copy).unwrap();
        let refs = git(&bench.dir, &["for-each-ref", "--format=%(refname)", REFS]);
        assert_eq!(refs, "");
    }
}
