//! Opening what the terminal names: web pages, files and folders, from a
//! command's output, an agent's words or a program that fills the screen.

use std::path::Path;

use warpui::event::ModifiersState;
use warpui::ViewContext;

use super::terminal_view::TerminalView;
use crate::terminal::render::block_output::{
    file_address_path, grid_link_at, link_target, resolve_terminal_path, split_path_suffix,
};
use crate::terminal::render::grid_metrics::char_index_at_terminal_column;
use crate::workspace::WorkspaceAction;

impl TerminalView {
    /// Opens `target`: an address, or a path as it was written, seen from
    /// `cwd`, with the line it may end in.
    pub(crate) fn open_target(&mut self, target: &str, cwd: &Path, ctx: &mut ViewContext<Self>) {
        if target.starts_with("http://") || target.starts_with("https://") {
            return self.open_web_link(target.to_string(), ctx);
        }
        if target.starts_with("mailto:") {
            return ctx.open_url(target);
        }
        let named = match target.strip_prefix("file://") {
            Some(_) => file_address_path(target).map(|path| match target.rsplit_once("#L") {
                Some((_, line)) if !path.contains("#L") => format!("{path}#L{line}"),
                _ => path,
            }),
            // Other programs' addresses aren't opened from what one prints.
            None => (!target.contains("://")).then(|| target.to_string()),
        };
        let Some(named) = named else {
            return;
        };
        let (path, line, column) = split_path_suffix(&named);
        if !path.is_empty() {
            let path = resolve_terminal_path(path, cwd);
            ctx.dispatch_typed_action_deferred(WorkspaceAction::OpenTerminalPath { path, line, column });
        }
    }

    /// Whether a click on a link in a full-screen program opens it. Agents
    /// have files in their words, so there a plain click does; another
    /// program that uses the mouse (an editor, a file manager) needs its
    /// clicks, so there it takes Cmd or Ctrl.
    pub(super) fn alt_click_opens(&self, app_wants_mouse: bool, keys: ModifiersState) -> bool {
        keys.cmd || keys.ctrl || (!keys.shift && !keys.alt && (!app_wants_mouse || self.cli_agent_owns_input()))
    }

    /// What the link in this cell of a full-screen program goes to.
    pub(super) fn alt_screen_link_at(&self, row: usize, col: usize, ctx: &ViewContext<Self>) -> Option<String> {
        self.model.read(ctx, |model, _| {
            model.with_core(|core| {
                let screen = core.alt_screen_emulator();
                let styled = screen.alt_screen_all_lines();
                // One the program marked itself comes first.
                let line = styled.get(row)?;
                let mut left = char_index_at_terminal_column(&line.plain_text(), col);
                for span in &line.spans {
                    let count = span.text.chars().count();
                    if left < count {
                        if let Some((_, address)) = screen.hyperlink(span.hyperlink_id).filter(|(_, to)| !to.is_empty()) {
                            return Some(address.to_string());
                        }
                        break;
                    }
                    left -= count;
                }
                let lines: Vec<String> = styled.iter().map(|line| line.plain_text()).collect();
                let wrapped: Vec<bool> = styled.iter().map(|line| line.wrapped).collect();
                let cols = screen.dimensions().1;
                grid_link_at(&lines, &wrapped, cols, Some(core.cwd()), row, col).map(|link| link_target(&link.kind))
            })
        })
    }

    pub(super) fn open_alt_screen_link(&mut self, row: usize, col: usize, ctx: &mut ViewContext<Self>) {
        if let Some(target) = self.alt_screen_link_at(row, col, ctx) {
            let cwd = self.model.read(ctx, |model, _| model.with_core(|core| core.cwd().clone()));
            self.open_target(&target, &cwd, ctx);
        }
    }
}
