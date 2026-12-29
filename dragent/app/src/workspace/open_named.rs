//! Opening a file that was named somewhere, in a terminal or by an agent:
//! what was written may be seen from another folder than the one it names,
//! be only the end of a path, or be of a kind the editor doesn't show.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dragent_editor::{TextPosition, TextRange};
use warpui::ViewContext;
use web_time::Instant;

use super::error_notices::ErrorNotice;
use super::project_documents::is_visual_asset;
use super::project_sidebar::detect::{find_git_root, normalize_path};
use super::view::WorkspaceView;
use crate::remote_fs;
use crate::terminal::render::block_output::resolve_terminal_path;

/// What another app shows better than the editor would.
const DOCUMENTS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pages", "numbers", "key", "odt", "ods", "odp", "rtf", "epub",
    "mp4", "mov", "webm", "mkv", "avi", "m4v", "mp3", "wav", "m4a", "aac", "flac", "ogg", "heic", "psd", "ttf", "otf",
];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Found {
    /// The editor shows it.
    File { root: PathBuf, path: PathBuf },
    /// The computer opens it: a folder, a document.
    Outside(PathBuf),
    /// Neither: a program, an archive. It is shown where it lies, never run.
    Beside(PathBuf),
    Nowhere,
}

impl WorkspaceView {
    /// Opens `path`, which something in a terminal or a chat named, at the
    /// line it named.
    pub(crate) fn open_terminal_detected_path(
        &mut self,
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
        ctx: &mut ViewContext<Self>,
    ) {
        let active = self.tabs.iter().find(|tab| tab.id == self.active_tab_id);
        let workspace = active.and_then(|tab| tab.project_root.clone());
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        ctx.spawn(async move { find(&path, workspace.as_deref()) }, move |view, found, ctx| match found {
            Found::File { root, path } => {
                if let Some(line) = line {
                    let character = column.unwrap_or(1).saturating_sub(1);
                    let at = TextPosition { line: line.saturating_sub(1), character };
                    view.pending_language_navigation = Some((path.clone(), TextRange { start: at, end: at }));
                }
                view.open_document_path_at_root(root, path, true, ctx);
            }
            Found::Outside(path) => ctx.open_file_path(&path),
            Found::Beside(path) => ctx.open_file_path_in_explorer(&path),
            Found::Nowhere => {
                let words = crate::i18n::translate_fmt(
                    "workspace.open_named.not-found",
                    "“{name}” wasn't found in this workspace.",
                    &[("name", &name)],
                );
                view.show_error_notice(ErrorNotice::CouldntOpenFile, words, ctx);
            }
        });
    }
}

fn exists(path: &Path) -> bool {
    if remote_fs::is_remote(path) { remote_fs::exists(path) } else { path.exists() }
}

fn is_dir(path: &Path) -> bool {
    if remote_fs::is_remote(path) { remote_fs::is_dir(path) } else { path.is_dir() }
}

pub(super) fn find(path: &Path, workspace: Option<&Path>) -> Found {
    // A shell on another machine names that machine's files.
    let machine = workspace.and_then(remote_fs::resolve).map(|there| there.machine_id);
    let path = machine.map_or(path.to_path_buf(), |machine| remote_fs::alias_remote_path(&machine, path));
    let Some(path) = locate(&path, workspace, Files::Now) else {
        return Found::Nowhere;
    };
    let remote = remote_fs::is_remote(&path);
    if is_dir(&path) {
        return match path.extension().is_some_and(|ending| ending == "app") {
            _ if remote => Found::Nowhere,
            true => Found::Beside(path),
            false => Found::Outside(path),
        };
    }
    if !remote && !is_visual_asset(&path) {
        let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if DOCUMENTS.contains(&ending.as_str()) {
            return Found::Outside(path);
        }
        if !is_text(&path) {
            return Found::Beside(path);
        }
    }
    let root_of = |path: &Path| find_git_root(path).or_else(|| path.parent().map(Path::to_path_buf));
    let Some(mut root) = root_of(&path) else {
        return Found::Nowhere;
    };
    // The editor keeps to the project: a link out of it opens where it goes.
    let mut real = path;
    if !remote {
        real = normalize_path(&real);
        if !real.starts_with(normalize_path(&root)) {
            root = root_of(&real).unwrap_or(root);
        }
    }
    let inside = real.strip_prefix(&root).or_else(|_| real.strip_prefix(normalize_path(&root)).map(|path| path));
    match inside.map(Path::to_path_buf) {
        Ok(path) => Found::File { root, path },
        Err(_) => Found::Nowhere,
    }
}

/// Whether its start reads as text; what can't be read is left to the editor
/// to explain.
fn is_text(path: &Path) -> bool {
    let mut start = Vec::new();
    match std::fs::File::open(path).and_then(|file| file.take(8192).read_to_end(&mut start)) {
        Ok(_) => !start.contains(&0),
        Err(_) => true,
    }
}

/// `path` itself, or the file of the project it is meant to be: a program
/// names files from the folder it works in, agents from the top of the
/// project whatever folder the shell is in; both leave out folders, and
/// copy the `a/` and `b/` of a diff.
fn locate(path: &Path, workspace: Option<&Path>, files: Files) -> Option<PathBuf> {
    if exists(path) {
        return Some(path.to_path_buf());
    }
    // The folder it was seen from, or the last of its own that is there.
    let from = path.ancestors().skip(1).find(|folder| exists(folder))?;
    // Either may be reached through a link.
    let near_in = |base: &Path| {
        if let Ok(near) = from.strip_prefix(base) {
            return Some(near.to_path_buf());
        }
        if remote_fs::is_remote(base) || remote_fs::is_remote(from) {
            return None;
        }
        normalize_path(from).strip_prefix(normalize_path(base)).ok().map(Path::to_path_buf)
    };
    let rest = path.strip_prefix(from).ok()?;
    let within = |base: &Path| near_in(base).map(|near| near.join(rest));
    let project = workspace
        .and_then(|base| Some((base.to_path_buf(), within(base)?)))
        .or_else(|| find_git_root(from).and_then(|base| Some((base.clone(), within(&base)?))))
        .or_else(|| from.parent().and_then(|_| Some((from.to_path_buf(), within(from)?))));
    let (base, rest, whole) = match project {
        Some((base, rest)) => (base, rest, false),
        // `…/pay/checkout.ts` reads as a path from the top of the disk: all
        // of what is left of it has to fit.
        None => (workspace?.to_path_buf(), path.strip_prefix("/").ok()?.to_path_buf(), true),
    };
    let parts: Vec<_> = rest.components().filter(|part| matches!(part, std::path::Component::Normal(_))).collect();
    let ends: Vec<PathBuf> = (0..parts.len()).map(|from| parts[from..].iter().collect()).collect();
    let ends = if whole { ends.get(..1)? } else { &ends[..] };
    // To be a link a name has to say more than what the file itself is
    // called, unless that is all it says.
    let named = match files {
        Files::Now => ends.len(),
        Files::Lately => {
            let near = near_in(&base).map_or(0, |near| near.components().count());
            let left_out = parts.iter().skip(near).take_while(|part| matches!(part.as_os_str().to_str(), Some("…" | "..." | "a" | "b")));
            let whole = near + left_out.count();
            ends.len().saturating_sub(1).max(whole + 1).min(ends.len())
        }
    };
    let ends = &ends[..named];
    if let Some(there) = ends.iter().map(|end| base.join(end)).find(|path| exists(path)) {
        return Some(there);
    }
    // All of someone's files are not a project to look through.
    if std::env::var_os("HOME").is_some_and(|home| Path::new(&home).starts_with(&base)) {
        return None;
    }
    let near = near_in(&base).unwrap_or_default();
    let fit = |files: &[PathBuf]| best_fit(files, ends, &near, &base);
    let near_files = |look: Look| match files {
        Files::Now => fit(&look.at(&base)),
        Files::Lately => fit(&lately(look, &base)),
    };
    near_files(Look::Listed).or_else(|| if remote_fs::is_remote(&base) { None } else { near_files(Look::Walked) })
}

/// Which of the files `names`, as written by an agent working in `folder`,
/// can be opened. Looks through the disk: not for the interface thread.
pub(crate) fn those_there(names: &[String], folder: &Path) -> Vec<String> {
    let there = |name: &&String| locate(&resolve_terminal_path(name, folder), Some(folder), Files::Lately).is_some();
    names.iter().filter(there).cloned().collect()
}

#[derive(Clone, Copy)]
enum Files {
    /// As they are, for a click.
    Now,
    /// As they were a moment ago, for the many names of a conversation.
    Lately,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Listed,
    Walked,
}

impl Look {
    fn at(self, base: &Path) -> Vec<PathBuf> {
        match self {
            Look::Listed => listed(base),
            Look::Walked => walked(base),
        }
    }
}

/// The files of the folder last looked through, kept for a moment: a
/// conversation is looked up a message at a time, all at once.
fn lately(look: Look, base: &Path) -> Arc<Vec<PathBuf>> {
    type Kept = Option<(PathBuf, Instant, Arc<Vec<PathBuf>>)>;
    static LISTED: Mutex<Kept> = Mutex::new(None);
    static WALKED: Mutex<Kept> = Mutex::new(None);
    let held = if look == Look::Listed { &LISTED } else { &WALKED };
    let mut held = held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, _, files)) = held.as_ref().filter(|(of, at, _)| of == base && at.elapsed() < Duration::from_secs(10)) {
        return files.clone();
    }
    // Dropped first: a big folder's names are not held twice.
    *held = None;
    let files = Arc::new(look.at(base));
    *held = Some((base.to_path_buf(), Instant::now(), files.clone()));
    files
}

/// The file the most of the path fits. Of several, one under the folder it
/// was seen from, and of those the one that changed last: it is what the
/// words are about.
fn best_fit(files: &[PathBuf], ends: &[PathBuf], near: &Path, base: &Path) -> Option<PathBuf> {
    let fits = ends.iter().map(|end| files.iter().filter(|file| file.ends_with(end)).collect::<Vec<_>>());
    let mut fits = fits.into_iter().find(|fits| !fits.is_empty())?;
    if fits.iter().any(|file| file.starts_with(near)) {
        fits.retain(|file| file.starts_with(near));
    }
    if let [only] = fits[..] {
        return Some(base.join(only)).filter(|path| exists(path));
    }
    let there = fits.into_iter().map(|file| base.join(file)).filter(|path| exists(path));
    there.max_by_key(|path| path.metadata().and_then(|about| about.modified()).ok())
}

/// The other files of the project `name` fits as well as `opened`, for an
/// agent to say so. Looks through the disk: not for the interface thread.
pub(super) fn also_named(name: &Path, base: &Path, opened: &Path) -> Vec<PathBuf> {
    if name.is_absolute() || remote_fs::is_remote(base) {
        return Vec::new();
    }
    // The folder may have been reached through a link.
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (base, opened) = (real(base), real(opened));
    if opened == base.join(name) {
        return Vec::new();
    }
    let files = listed(&base).into_iter().filter(|file| file.ends_with(name) && base.join(file) != opened);
    files.take(8).collect()
}

/// The files git knows or would add.
fn listed(base: &Path) -> Vec<PathBuf> {
    let listed = crate::git_cmd::GitCommand::new()
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(base)
        .output();
    let listed = listed.map(|output| output.stdout).unwrap_or_default();
    String::from_utf8_lossy(&listed).split('\0').filter(|file| !file.is_empty()).map(PathBuf::from).collect()
}

/// The files that lie there, for a folder without git, the repositories in
/// one and what git leaves out, but for other people's packages.
fn walked(base: &Path) -> Vec<PathBuf> {
    const MOST: usize = 100_000;
    let kept = |entry: &ignore::DirEntry| !matches!(entry.file_name().to_str(), Some(".git" | "node_modules" | "target"));
    ignore::WalkBuilder::new(base)
        .standard_filters(false)
        .filter_entry(kept)
        .build()
        .take(MOST)
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| !kind.is_dir()))
        .filter_map(|entry| entry.path().strip_prefix(base).ok().map(Path::to_path_buf))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, PathBuf) {
        let held = tempfile::tempdir().unwrap();
        let root = normalize_path(held.path());
        for (file, words) in [
            ("src/pay/checkout.ts", &b"a"[..]),
            ("src/index.ts", b"a"),
            ("web/index.ts", b"a"),
            ("Makefile", b"all:"),
            ("report.pdf", b"%PDF\0"),
            ("tool", b"\x7fELF\0"),
            ("logo.png", b"\x89PNG\0"),
        ] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), words).unwrap();
        }
        std::process::Command::new("git").args(["init", "-q"]).current_dir(&root).status().unwrap();
        (held, root)
    }

    #[test]
    fn a_file_is_found_however_it_is_named() {
        let (_held, root) = project();
        let found = |from: &str| find(&root.join(from), Some(&root));
        let file = |path: &str| Found::File { root: root.clone(), path: path.into() };
        for named in [
            "src/pay/checkout.ts",
            // From the top, seen from a folder in it.
            "src/src/pay/checkout.ts",
            "src/pay/b/src/pay/checkout.ts",
            "@/pay/checkout.ts",
            "web/checkout.ts",
            "checkout.ts",
        ] {
            assert_eq!(found(named), file("src/pay/checkout.ts"), "{named}");
        }
        assert_eq!(found("Makefile"), file("Makefile"));
        assert_eq!(found("web/index.ts"), file("web/index.ts"));
        assert_eq!(found("…/pay/checkout.ts"), file("src/pay/checkout.ts"));
        assert_eq!(find(Path::new("/pay/checkout.ts"), Some(&root)), file("src/pay/checkout.ts"), "cut short");
        assert_eq!(find(Path::new("/other/checkout.ts"), Some(&root)), Found::Nowhere, "another place");
        assert_eq!(found("gone.ts"), Found::Nowhere);
        // Without a workspace, by the repository it would be in.
        assert_eq!(find(&root.join("web/checkout.ts"), None), file("src/pay/checkout.ts"));
    }

    #[test]
    fn of_two_files_with_a_name_the_nearer_and_newer_one_opens() {
        let (_held, root) = project();
        let found = |from: &str| find(&root.join(from), Some(&root));
        let file = |path: &str| Found::File { root: root.clone(), path: path.into() };
        std::fs::create_dir_all(root.join("web/ui")).unwrap();
        for (near, newer) in [("src/index.ts", 100), ("web/ui/index.ts", 200)] {
            let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(newer);
            std::fs::write(root.join(near), "a").unwrap();
            std::fs::File::options().write(true).open(root.join(near)).unwrap().set_modified(when).unwrap();
        }
        std::fs::remove_file(root.join("web/index.ts")).unwrap();
        assert_eq!(found("index.ts"), file("web/ui/index.ts"), "the newer");
        assert_eq!(found("src/pay/index.ts"), file("web/ui/index.ts"));
        assert_eq!(found("web/index.ts"), file("web/ui/index.ts"), "under the folder it was seen from");
    }

    #[test]
    fn files_git_leaves_out_and_folders_without_git_are_looked_through() {
        let (_held, root) = project();
        std::fs::write(root.join(".gitignore"), "dist\n").unwrap();
        std::fs::create_dir_all(root.join("dist/js")).unwrap();
        std::fs::write(root.join("dist/js/app.js"), "a").unwrap();
        assert_eq!(find(&root.join("app.js"), Some(&root)), Found::File { root: root.clone(), path: "dist/js/app.js".into() });
        std::fs::remove_dir_all(root.join(".git")).unwrap();
        assert_eq!(locate(&root.join("checkout.ts"), Some(&root), Files::Now), Some(root.join("src/pay/checkout.ts")));
        assert_eq!(locate(&root.join("checkout.ts"), None, Files::Now), Some(root.join("src/pay/checkout.ts")));
    }

    /// In a conversation: a name is a link when a click on it finds the file.
    #[test]
    fn an_agents_short_names_are_there_and_made_up_ones_are_not() {
        let (_held, root) = project();
        let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        let there = names(&[
            "checkout.ts", "pay/checkout.ts", "src/pay/checkout.ts", "…/checkout.ts", "a/src/index.ts",
            "shop/src/pay/checkout.ts", "Makefile",
        ]);
        assert_eq!(those_there(&there, &root), there);
        assert_eq!(those_there(&names(&["example/checkout.ts", "gone.ts", "and/or"]), &root), names(&[]));
        assert_eq!(those_there(&names(&["index.ts"]), &root.join("web")), names(&["index.ts"]));
    }

    #[test]
    fn each_kind_opens_where_it_can_be_seen() {
        let (_held, root) = project();
        let found = |from: &str| find(&root.join(from), Some(&root));
        assert_eq!(found("logo.png"), Found::File { root: root.clone(), path: "logo.png".into() });
        assert_eq!(found("report.pdf"), Found::Outside(root.join("report.pdf")));
        assert_eq!(found("src"), Found::Outside(root.join("src")));
        assert_eq!(found("tool"), Found::Beside(root.join("tool")), "a program is never run");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_opens_where_it_goes() {
        let (_held, root) = project();
        let (_other, elsewhere) = project();
        std::os::unix::fs::symlink(elsewhere.join("src/index.ts"), root.join("linked.ts")).unwrap();
        assert_eq!(find(&root.join("linked.ts"), Some(&root)), Found::File { root: elsewhere, path: "src/index.ts".into() });
    }
}
