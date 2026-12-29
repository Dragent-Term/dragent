//! `dragent editor open` and the `editor_open` tool: an agent opens a file in
//! the editor for the person who asked for it.

use std::path::{Path, PathBuf};

use dragent_editor::{TextPosition, TextRange};
use dragent_host::cli_requests::Response;
use dragent_host::outcome::{Failure, Status};
use serde_json::{json, Value};
use warpui::{TypedActionView, UpdateView, ViewContext};

use super::chat_list::in_background;
use super::open_named::{self, Found};
use super::project_sidebar::detect::find_git_root;
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::cli::inbox::CliInbox;
use crate::terminal::render::block_output::resolve_terminal_path;

/// Who asks, and from where.
pub(super) struct Asker {
    pub pane: Option<String>,
    pub terminal: Option<String>,
    pub folder: PathBuf,
}

/// `name:40` and `name:40:7` are places in a file, unless it is called that.
pub(super) fn place_in(name: &str) -> (&str, Option<u32>, Option<u32>) {
    let number = |text: &str| text.parse::<u32>().ok().filter(|number| *number > 0);
    let last = |text: &'_ str| -> Option<(usize, u32)> {
        let at = text.rfind(':')?;
        Some((at, number(&text[at + 1..])?))
    };
    let Some((at, second)) = last(name).filter(|(at, _)| *at > 0) else {
        return (name, None, None);
    };
    match last(&name[..at]).filter(|(at, _)| *at > 0) {
        Some((before, line)) => (&name[..before], Some(line), Some(second)),
        None => (&name[..at], Some(second), None),
    }
}

impl WorkspaceView {
    /// Answers request `id` once the file is found.
    pub(super) fn open_in_editor_for_cli(&mut self, id: &str, asker: Asker, arguments: &Value, ctx: &mut ViewContext<Self>) {
        let refuse = |failure: Failure| CliInbox::respond(id, &Response::failure(failure));
        let named = arguments["file"].as_str().map(str::trim).unwrap_or_default();
        if named.is_empty() {
            return refuse(Failure::new(Status::InvalidInput, "missing_file", "Name the file to open."));
        }
        let number = |key: &str| arguments[key].as_u64().filter(|number| *number > 0).map(|number| number as u32);
        let (name, line, column) = place_in(named);
        let (line, column) = (number("line").or(line), number("column").or(column));
        let take_focus = arguments["focus"].as_bool() == Some(true);

        let caller = self.cli_caller_tab(asker.pane.as_deref(), asker.terminal.as_deref(), ctx);
        let home = caller.and_then(|(_, tab)| self.project_of_pane(tab));
        let roots: Vec<PathBuf> = self.workspaces.iter().map(|workspace| workspace.root.clone()).collect();
        let (name, folder) = (name.to_string(), asker.folder);
        let look = in_background(move || {
            let workspace = home.or_else(|| workspace_around(roots, &folder));
            let base = workspace.clone().or_else(|| find_git_root(&folder)).unwrap_or_else(|| folder.clone());
            let found = open_named::find(&resolve_terminal_path(&name, &folder), Some(&base));
            let others = match &found {
                Found::File { root, path } => open_named::also_named(Path::new(&name), &base, &root.join(path)),
                _ => Vec::new(),
            };
            (workspace, name, found, others)
        });
        let id = id.to_string();
        ctx.spawn(look, move |view, looked, ctx| {
            let answer = match looked {
                Some((workspace, name, found, others)) => view
                    .show_found(caller, workspace, (name, found), (line, column), take_focus, ctx)
                    .map(|file| json!({ "status": "ok", "opened": file, "line": line, "also_named": others })),
                None => Err(Failure::new(Status::Failed, "look_failed", "Dragent couldn't look for the file.")),
            };
            CliInbox::respond(&id, &match answer {
                Ok(value) => Response::with_data(json!({ "output": serde_json::to_string_pretty(&value).unwrap_or_default() })),
                Err(failure) => Response::failure(failure),
            });
        });
    }

    fn show_found(
        &mut self,
        caller: Option<(usize, usize)>,
        workspace: Option<PathBuf>,
        (name, found): (String, Found),
        (line, column): (Option<u32>, Option<u32>),
        take_focus: bool,
        ctx: &mut ViewContext<Self>,
    ) -> Result<PathBuf, Failure> {
        let not = |code: &str, words: String| Failure::new(Status::InvalidTarget, code, words);
        let (root, path) = match found {
            Found::File { root, path } => (root, path),
            Found::Outside(path) if path.is_dir() => {
                return Err(not("a_folder", format!("{} is a folder.", path.display()))
                    .next("Name a file in it, or show the folder with `dragent open PATH`."))
            }
            // A document, which another app shows better.
            Found::Outside(path) => {
                ctx.open_file_path(&path);
                return Ok(path);
            }
            Found::Beside(path) => {
                return Err(not("not_text", format!("The editor can't show {}: it isn't text or a picture.", path.display())))
            }
            Found::Nowhere => {
                return Err(not("no_such_file", format!("No file “{name}” was found in this workspace."))
                    .next("Look for it with your own tools, then give its path."))
            }
        };
        self.bring_workspace_forward(caller, workspace.as_deref(), ctx);
        if let Some(line) = line {
            let at = TextPosition { line: line - 1, character: column.unwrap_or(1).saturating_sub(1) };
            self.pending_language_navigation = Some((path.clone(), TextRange { start: at, end: at }));
        }
        let file = root.join(&path);
        self.open_document_path_at_root(root, path, false, ctx);
        ctx.update_view(&self.project_sidebar_view, |sidebar, _| sidebar.tools.keep_keyboard = !take_focus);
        if !take_focus {
            self.editor_pane_focused = false;
        }
        Ok(file)
    }

    /// The file opens where the one who asked for it works.
    fn bring_workspace_forward(&mut self, caller: Option<(usize, usize)>, workspace: Option<&Path>, ctx: &mut ViewContext<Self>) {
        if let Some((surface, _)) = caller {
            if surface != self.active_workspace_tab_id {
                self.handle_action(&WorkspaceAction::SelectWorkspaceTab { workspace_tab_id: surface }, ctx);
            }
            return;
        }
        let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id).and_then(|tab| tab.project_root.as_deref());
        if workspace.is_none() || front == workspace {
            return;
        }
        if let Some(workspace_id) = workspace.and_then(|root| self.workspace_for(root)) {
            self.handle_action(&WorkspaceAction::SelectProjectWorkspace { workspace_id }, ctx);
        }
    }

    fn project_of_pane(&self, id: usize) -> Option<PathBuf> {
        if let Some(tab) = self.dock_terminal(id) {
            return Some(tab.owner_root.clone());
        }
        self.surfaces().find_map(|(_, panes)| panes.iter().find(|tab| tab.id == id)).and_then(|tab| tab.project_root.clone())
    }
}

/// The workspace of `roots` that `folder` is in, the closest one, whatever
/// link either is reached through. Looks at the disk.
fn workspace_around(roots: Vec<PathBuf>, folder: &Path) -> Option<PathBuf> {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let folder = real(folder);
    let around = roots.into_iter().map(|root| (real(&root), root)).filter(|(real, _)| folder.starts_with(real));
    around.max_by_key(|(real, _)| real.components().count()).map(|(_, root)| root)
}
