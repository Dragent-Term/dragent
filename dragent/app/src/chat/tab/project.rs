//! Moving a chat that hasn't started to another project, or to none.

use std::path::{Path, PathBuf};

use dragent_host::chat::Access;
use warpui::{ReadView, UpdateView, ViewAsRef, ViewContext};

use super::address::Address;
use super::remember::Setup;
use super::view::{ChatTabEvent, ChatTabView};
use crate::chat::composer::{no_project, Draft, Place, ProjectChoice};
use crate::workspace::{home, project_naming};

/// What a chat that hasn't started takes along.
pub struct Carried {
    setup: Option<Setup>,
    access: Option<Access>,
    plan_before: Option<Access>,
    account: Option<String>,
    leads: Option<String>,
    draft: Draft,
}

/// Where a chat in `folder` works. Reads the disk.
pub(super) fn place(folder: &Path) -> Place {
    let computer = crate::remote_fs::machine_name(folder)
        .unwrap_or_else(crate::workspace::project_prompt::device_label);
    if home::is_home(folder) {
        return Place {
            computer,
            project: no_project(),
            branch: None,
            root: None,
            can_move: true,
        };
    }
    let main = project_naming::worktree_main_checkout(folder);
    let root = main.unwrap_or_else(|| folder.to_path_buf());
    Place {
        computer,
        project: root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy()
            .into_owned(),
        branch: if crate::remote_fs::is_remote(folder) {
            project_naming::local_branch_name(folder)
        } else {
            project_naming::head_branch_from_files(folder).flatten()
        },
        // A worktree was made for what is asked in it.
        can_move: root == folder,
        root: Some(root),
    }
}

impl ChatTabView {
    /// Nothing was said yet.
    pub fn can_move(&self) -> bool {
        self.chat.id().is_none() && !self.start_waits && self.chat.is_blank()
    }

    pub(super) fn move_to(&mut self, project: Option<PathBuf>, ctx: &mut ViewContext<Self>) {
        if self.can_move() {
            ctx.emit(ChatTabEvent::MoveTo(project));
        }
    }

    /// The answer to [`ChatTabEvent::ProjectsWanted`].
    pub fn projects_came(&mut self, projects: Vec<ProjectChoice>, ctx: &mut ViewContext<Self>) {
        self.projects = projects;
        self.settle(ctx);
    }

    /// A new chat with the same agent.
    pub fn same_agent(&self) -> Address {
        Address {
            chat: None,
            agent: self.chat.agent().to_string(),
            reading: None,
            seen: 0,
        }
    }

    /// Take everything out, for the chat that goes on elsewhere.
    pub fn pack(&mut self, ctx: &mut ViewContext<Self>) -> Carried {
        let agent = self.chat.agent();
        let kept = self
            .choices
            .as_ref()
            .and_then(|choices| choices.setups.get(agent));
        let setup = self.given.clone().or_else(|| kept.cloned());
        let draft = self
            .message_box
            .update(ctx, |message_box, ctx| message_box.take_draft(ctx));
        Carried {
            setup: setup.map(|setup| Setup {
                access: self.new_access(agent),
                ..setup
            }),
            access: self.access_picked,
            plan_before: self.plan_before,
            account: self.account.take(),
            leads: self.leads.take(),
            draft,
        }
    }

    #[cfg(test)]
    pub fn unsent(&self, app: &impl ViewAsRef) -> Draft {
        self.message_box.as_ref(app).draft(app)
    }

    pub fn unpack(&mut self, with: Carried, ctx: &mut ViewContext<Self>) {
        self.given = with.setup;
        self.access_picked = with.access;
        self.plan_before = with.plan_before;
        self.account = with.account;
        self.leads = with.leads;
        self.message_box.update(ctx, |message_box, ctx| {
            message_box.restore_draft(with.draft, ctx)
        });
        self.settle(ctx);
    }
}
