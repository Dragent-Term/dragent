//! Bringing in the projects the person already works on.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use dragent_host::known_projects::KnownProject;

use crate::i18n::translate;

/// Chosen before there was a workspace to open them in.
static WAITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub(super) const LIMIT: usize = 30;

pub(crate) fn bring_in(projects: Vec<PathBuf>) {
    *WAITING.lock().unwrap_or_else(PoisonError::into_inner) = projects;
}

pub(crate) fn take_waiting() -> Vec<PathBuf> {
    std::mem::take(&mut *WAITING.lock().unwrap_or_else(PoisonError::into_inner))
}

/// `~/code/shop · 12 conversations`
pub(super) fn about(project: &KnownProject) -> String {
    let place = short(&project.root);
    let used = match project.conversations {
        0 => translate("agent-setup.projects.in-editor", "opened in your editor"),
        1 => translate("agent-setup.projects.one", "1 conversation"),
        count => crate::i18n::translate_fmt(
            "agent-setup.projects.many",
            "{count} conversations",
            &[("count", &count.to_string())],
        ),
    };
    format!("{place} · {used}")
}

fn short(path: &Path) -> String {
    let inside = dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf));
    match inside {
        Some(inside) => format!("~{}{}", std::path::MAIN_SEPARATOR, inside.display()),
        None => path.display().to_string(),
    }
}

pub(super) fn name(project: &KnownProject) -> String {
    project.root.file_name().unwrap_or(project.root.as_os_str()).to_string_lossy().into_owned()
}
