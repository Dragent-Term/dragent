//! Git history loading for the sidebar: runs `git log`, parses it, and
//! works out the hosting remote for commit avatars. Moved verbatim from
//! `sidebar_githistory.rs`; same behavior.

#![allow(unused_imports)]

use super::detect;
use super::detect::QuickAction;
use super::model::{ErrorLevel, ProjectInfo, ProjectSidebarModel, SidebarEvent};
use crate::icons::{render_icon, AppIcon, ICON_SIZE_SM};
use crate::process_ext::NoWindow;
use crate::terminal::render::markdown::render_markdown_document_with_links;
use crate::theme::Theme;
use crate::workspace::{
    editor_render,
    share_sheet::{avatar_sized, avatar_sized_from_source},
    EditorContextMenuCommand, InlineRenameState, InputEditor, InputEditorEvent, InputMode,
    LanguageNavigationCapabilities, LanguageNavigationKind, WorkspaceAction,
};
use dragent_editor::{
    find_buffer_matches, lsp_range_to_char_range, BufferSearchOptions, LineChangeKind, TextRange,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use warpui::color::ColorU;
use warpui::elements::new_scrollable::{
    ClippedAxisConfiguration, DualAxisConfig, ScrollableAppearance,
};
use warpui::elements::{
    Align, ChildAnchor, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CrossAxisAlignment, DispatchEventResult, DraggableState, Element, Empty,
    EventHandler, Expanded, Fill, Flex, Highlight, Image, MainAxisAlignment, MainAxisSize,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Point, Resizable,
    ResizableStateHandle, SavePosition, ScrollbarWidth, Shrinkable, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::r#async::Timer;
use warpui::{
    AfterLayoutContext, AppContext, Entity, EntityId, EventContext, LayoutContext, ModelHandle,
    PaintContext, SizeConstraint, TypedActionView, UpdateModel, UpdateView, View, ViewContext,
    ViewHandle,
};
use warpui_core::assets::asset_cache::{AssetSource, AsyncAssetId, AsyncAssetType};
use warpui_core::elements::{ui_line_height_ratio, Clipped, Hoverable, MouseStateHandle};
use warpui_core::event::DispatchedEvent;
use warpui_core::image_cache::CacheOption;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;
use warpui_core::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui_core::ui_components::tool_tip::Tooltip;
use warpui_core::units::Pixels;
use web_time::Instant;

use super::sidebar_explorer::buffer_search_tooltip;
use super::sidebar_gitstatus::{
    git_changes_sticky_group, render_git_file_row, render_git_group_header, render_git_history,
    render_git_sticky_group_header,
};
use super::sidebar_panels::{panel_section, section_title_inline, with_alpha};
use super::view::{
    GitCommitAvatar, GitHistoryEntry, GitHistoryState, GitLabAvatarAsset, GitPanelMode,
    ProjectSidebarView, SidebarAction,
};
use super::view::{META_SIZE, NAME_SIZE, PATH_SIZE, ROW_SIZE, SCRIPT_CMD_SIZE, SECTION_SIZE};

pub(crate) fn fetch_git_history(cwd: &Path) -> Result<Vec<GitHistoryEntry>, String> {
    let root = crate::git_status::repo_root(cwd);
    let output = crate::git_cmd::GitCommand::new()
        .no_window()
        .args([
            "log",
            "-n",
            "200",
            "--date=relative",
            "--pretty=format:%H%x1f%h%x1f%an%x1f%ae%x1f%ar%x1f%s",
        ])
        .current_dir(&root)
        .output()
        .map_err(|error| format!("git log failed: {error}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        // An unborn repository has no history, but that is a valid empty state.
        if error.contains("does not have any commits yet") || error.contains("your current branch")
        {
            return Ok(Vec::new());
        }
        return Err(error);
    }
    let mut entries = parse_git_history(&String::from_utf8_lossy(&output.stdout));
    if let Some(remote) = fetch_git_remote(&root) {
        for entry in &mut entries {
            entry.avatar = remote.avatar_for(entry);
        }
    }
    Ok(entries)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GitHostingRemote {
    GitHub,
    GitLab { host: String, project: String },
}

impl GitHostingRemote {
    pub(crate) fn avatar_for(&self, entry: &GitHistoryEntry) -> Option<GitCommitAvatar> {
        let email = entry
            .author_email
            .trim()
            .trim_matches(['<', '>'])
            .to_lowercase();
        if email.is_empty() {
            return None;
        }
        match self {
            Self::GitHub if !email.ends_with("[bot]@users.noreply.github.com") => {
                let email =
                    url::form_urlencoded::byte_serialize(email.as_bytes()).collect::<String>();
                Some(GitCommitAvatar::GitHub(format!(
                    "https://avatars.githubusercontent.com/u/e?email={email}&s=128"
                )))
            }
            Self::GitHub => None,
            Self::GitLab { host, project } => Some(GitCommitAvatar::GitLab {
                host: host.clone(),
                project: project.clone(),
                sha: entry.sha.clone(),
                email,
            }),
        }
    }
}

fn fetch_git_remote(root: &Path) -> Option<GitHostingRemote> {
    let output = crate::git_cmd::GitCommand::new()
        .no_window()
        .args(["remote", "get-url", "origin"])
        .current_dir(root)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout))
        .and_then(|remote| parse_git_hosting_remote(remote.trim()))
}

pub(crate) fn parse_git_hosting_remote(remote: &str) -> Option<GitHostingRemote> {
    let (host, path) = if remote.contains("://") {
        let url = url::Url::parse(remote).ok()?;
        (
            url.host_str()?.to_lowercase(),
            url.path().trim_matches('/').to_string(),
        )
    } else {
        let (_, location) = remote.rsplit_once('@')?;
        let (host, path) = location.split_once(':')?;
        (host.to_lowercase(), path.trim_matches('/').to_string())
    };
    let project = path.strip_suffix(".git").unwrap_or(&path).to_string();
    if host == "github.com" {
        Some(GitHostingRemote::GitHub)
    } else if host == "gitlab.com" || host.contains("gitlab") {
        Some(GitHostingRemote::GitLab { host, project })
    } else {
        None
    }
}

pub(crate) fn gitlab_avatar_source(
    host: &str,
    project: &str,
    sha: &str,
    email: &str,
) -> AssetSource {
    let key = format!("gitlab:{host}:{project}:{sha}:{email}");
    let host = host.to_string();
    let email = email.to_string();
    AssetSource::Async {
        id: AsyncAssetId::new::<GitLabAvatarAsset>(&key),
        fetch: Arc::new(move || {
            let host = host.clone();
            let email = email.clone();
            Box::pin(fetch_gitlab_avatar(host, email))
        }),
    }
}

#[cfg(not(target_family = "wasm"))]
async fn fetch_gitlab_avatar(host: String, email: String) -> anyhow::Result<bytes::Bytes> {
    let (tx, rx) = futures::channel::oneshot::channel();
    crate::bg::detach(move || {
        let email = url::form_urlencoded::byte_serialize(email.as_bytes()).collect::<String>();
        let endpoint = format!("https://{host}/api/v4/avatar?email={email}");
        let result = (|| {
            let response = ureq::get(&endpoint)
                .timeout(std::time::Duration::from_secs(10))
                .call()?;
            let payload: serde_json::Value = response.into_json()?;
            let avatar_url = payload
                .get("avatar_url")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("GitLab returned no avatar"))?;
            crate::settings::pages::account::fetch_avatar_bytes(avatar_url)
        })();
        let _ = tx.send(result);
    });
    rx.await
        .map_err(|_| anyhow::anyhow!("GitLab avatar fetch thread dropped"))?
}

#[cfg(target_family = "wasm")]
async fn fetch_gitlab_avatar(_host: String, _email: String) -> anyhow::Result<bytes::Bytes> {
    anyhow::bail!("GitLab avatars are unavailable in the web viewer")
}

pub(crate) fn parse_git_history(output: &str) -> Vec<GitHistoryEntry> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(6, '\u{1f}');
            Some(GitHistoryEntry {
                sha: fields.next()?.to_string(),
                short_sha: fields.next()?.to_string(),
                author: fields.next()?.to_string(),
                author_email: fields.next()?.to_string(),
                relative_time: fields.next()?.to_string(),
                subject: fields.next()?.to_string(),
                avatar: None,
            })
        })
        .collect()
}
