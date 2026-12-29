//! Disk space, in the bottom status bar: how much room is left on the
//! drive your home folder is on, warm when it runs low, red when it's
//! nearly full. Its panel lists what Dragent can give back without losing
//! anything: build folders of worktrees (marked safe once the worktree is
//! gone) and download caches that are fetched again when needed. Every
//! clear asks a second time before it deletes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds,
    SavePosition, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::EntityId;
use warpui_core::elements::{DispatchEventResult, EventHandler, Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};

use super::status_load::size;
use super::WorkspaceAction;
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

type States = RefCell<HashMap<String, MouseStateHandle>>;

const BUTTON_TAG: &str = "status_disk_button";
const POPOVER_WIDTH: f32 = 390.0;
/// Below this much free the bar warms; below `CRITICAL` it turns red.
const LOW: u64 = 15 * 1024 * 1024 * 1024;
const CRITICAL: u64 = 5 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A worktree's build folder.
    Build,
    /// A download cache.
    Cache,
}

/// Something that can be cleared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Nothing uses it any more (a build folder whose worktree is gone).
    pub safe: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Scan {
    pub entries: Vec<Entry>,
    pub measuring: bool,
    pub scanned: Option<Instant>,
}

fn scan_state() -> &'static Mutex<Scan> {
    static SCAN: std::sync::OnceLock<Mutex<Scan>> = std::sync::OnceLock::new();
    SCAN.get_or_init(|| Mutex::new(Scan::default()))
}

pub(crate) fn scan() -> Scan {
    scan_state().lock().map(|s| s.clone()).unwrap_or_default()
}

/// (free, total) bytes on the drive holding the home folder.
///
/// Called from render. Asking the system for free space can take tens of
/// milliseconds (it consults purgeable space), so after the first answer a
/// stale value is refreshed on a background thread and the last value is
/// shown meanwhile; the next frame picks up the new one.
pub(crate) fn free_space() -> (u64, u64) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static LAST: Mutex<Option<(Instant, (u64, u64))>> = Mutex::new(None);
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    let last = LAST.lock().ok().and_then(|last| *last);
    match last {
        Some((at, value)) if at.elapsed() < std::time::Duration::from_secs(30) => value,
        Some((_, value)) => {
            if !REFRESHING.swap(true, Ordering::AcqRel) {
                let spawned = std::thread::Builder::new()
                    .name("disk-free".into())
                    .spawn(|| {
                        let value = measure_free_space();
                        if let Ok(mut last) = LAST.lock() {
                            *last = Some((Instant::now(), value));
                        }
                        REFRESHING.store(false, Ordering::Release);
                    });
                if spawned.is_err() {
                    REFRESHING.store(false, Ordering::Release);
                }
            }
            value
        }
        None => {
            let value = measure_free_space();
            if let Ok(mut last) = LAST.lock() {
                *last = Some((Instant::now(), value));
            }
            value
        }
    }
}

fn measure_free_space() -> (u64, u64) {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| home.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| (d.available_space(), d.total_space()))
        .unwrap_or((0, 0))
}

/// A cache entry's drawn name: the known caches by their catalogue key,
/// anything else (a worktree folder name) as itself.
fn cache_title_label(title: &str) -> String {
    match title {
        "npm downloads" => crate::i18n::translate("workspace.status_disk.npm-downloads", "npm downloads"),
        "Cargo downloads" => crate::i18n::translate("workspace.status_disk.cargo-downloads", "Cargo downloads"),
        "Homebrew downloads" => crate::i18n::translate("workspace.status_disk.homebrew-downloads", "Homebrew downloads"),
        "pip downloads" => crate::i18n::translate("workspace.status_disk.pip-downloads", "pip downloads"),
        "Yarn downloads" => crate::i18n::translate("workspace.status_disk.yarn-downloads", "Yarn downloads"),
        other => other.to_string(),
    }
}

/// Download caches that are fetched again when needed: (name, folder).
fn caches(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut list = vec![
        ("npm downloads", home.join(".npm/_cacache")),
        ("Cargo downloads", home.join(".cargo/registry/cache")),
    ];
    #[cfg(target_os = "macos")]
    list.extend([
        ("Homebrew downloads", home.join("Library/Caches/Homebrew")),
        ("pip downloads", home.join("Library/Caches/pip")),
        ("Yarn downloads", home.join("Library/Caches/Yarn")),
    ]);
    #[cfg(not(target_os = "macos"))]
    list.extend([
        ("Homebrew downloads", home.join(".cache/Homebrew")),
        ("pip downloads", home.join(".cache/pip")),
        ("Yarn downloads", home.join(".cache/yarn")),
    ]);
    list
}

/// Measure everything again, off the UI thread.
pub(crate) fn rescan() {
    {
        let Ok(mut s) = scan_state().lock() else {
            return;
        };
        if s.measuring {
            return;
        }
        s.measuring = true;
    }
    crate::bg::detach(|| {
        let mut entries = Vec::new();
        let org = dragent_paths::organisation_dir();
        for folder in dragent_host::build_cache::cache_folders(&org) {
            if folder.bytes == 0 {
                continue;
            }
            // A missing worktree whose parent is missing too may sit on an
            // unplugged drive: not called safe.
            let gone =
                !folder.worktree_exists && folder.worktree.parent().is_some_and(Path::exists);
            entries.push(Entry {
                kind: Kind::Build,
                title: folder
                    .worktree
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                detail: if gone {
                    crate::i18n::translate("workspace.status_disk.worktree-removed", "Worktree removed").into()
                } else {
                    crate::i18n::translate("workspace.status_disk.worktree-in-use-it-rebuilds-next-time", "Worktree in use: it rebuilds next time").into()
                },
                path: folder.dir,
                bytes: folder.bytes,
                safe: gone,
            });
        }
        let home = dirs::home_dir().unwrap_or_default();
        for (name, path) in caches(&home) {
            let bytes = dragent_host::build_cache::dir_size(&path);
            if bytes >= 50 * 1024 * 1024 {
                entries.push(Entry {
                    kind: Kind::Cache,
                    title: name.to_string(),
                    detail: crate::i18n::translate("workspace.status_disk.downloaded-again-when-needed", "Downloaded again when needed").into(),
                    path,
                    bytes,
                    safe: true,
                });
            }
        }
        if let Ok(mut s) = scan_state().lock() {
            s.entries = entries;
            s.measuring = false;
            s.scanned = Some(Instant::now());
        }
    });
}

/// Clear one entry. A build folder goes through the build cache's own
/// remover (only Cargo output); a cache folder is emptied and kept.
pub(crate) fn clear(path: &Path) -> Result<u64, String> {
    let entry = scan()
        .entries
        .into_iter()
        .find(|e| e.path == path)
        .ok_or_else(|| crate::i18n::translate("workspace.status_disk.no-longer-listed", "It's no longer listed."))?;
    let freed = match entry.kind {
        Kind::Build => dragent_host::build_cache::remove_cache_folder(&entry.path)
            .map_err(|e| e.to_string())?,
        Kind::Cache => {
            let bytes = dragent_host::build_cache::dir_size(&entry.path);
            std::fs::remove_dir_all(&entry.path).map_err(|e| e.to_string())?;
            let _ = std::fs::create_dir_all(&entry.path);
            bytes
        }
    };
    if let Ok(mut s) = scan_state().lock() {
        s.entries.retain(|e| e.path != path);
    }
    Ok(freed)
}

fn level(free: u64, theme: &Theme) -> ColorU {
    if free < CRITICAL {
        theme.ui_red()
    } else if free < LOW {
        theme.ui_yellow()
    } else {
        theme.sub_text()
    }
}

fn state(states: &States, key: &str) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

/// The bar's button: a drive, and the room left once it gets low.
pub(crate) fn render_disk_button(
    free: u64,
    total: u64,
    open: bool,
    theme: &Theme,
    font: FamilyId,
    mono: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let theme = *theme;
    let color = level(free, &theme);
    let low = free < LOW && total > 0;
    let label = crate::i18n::translate_fmt("workspace.status_disk.free-size", "{size} free", &[("size", &size(free))]);
    let tip = crate::i18n::translate_fmt("workspace.status_disk.free-of", "{free} free of {total}", &[("free", &size(free)), ("total", &size(total))]);
    let button = Hoverable::new(state(states, "status_disk"), move |hover| {
        let hot = open || hover.is_hovered();
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(render_icon(AppIcon::HardDrive, color, 12.5));
        if low {
            row = row.with_child(
                Text::new(
                    label.clone(),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::caption(),
                )
                .with_color(color)
                .finish(),
            );
        }
        let chip = Container::new(row.finish())
            .with_padding_left(7.0)
            .with_padding_right(if low { 8.0 } else { 7.0 })
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_background_color(if low {
                ColorU::new(color.r, color.g, color.b, if hot { 44 } else { 26 })
            } else if hot {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
            .finish();
        if open {
            chip
        } else {
            super::ide_chrome::tooltip_above(chip, hover.is_hovered(), tip.clone(), &theme, font)
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ToggleDiskMenu)
    })
    .finish();
    SavePosition::new(button, BUTTON_TAG).finish()
}

#[allow(clippy::too_many_arguments)]
fn clear_button(
    label: String,
    armed: bool,
    action: WorkspaceAction,
    key: &str,
    theme: &Theme,
    font: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let theme = *theme;
    Hoverable::new(state(states, key), move |hover| {
        let (bg, fg) = if armed {
            (theme.ui_red(), theme.solid_background())
        } else if hover.is_hovered() {
            (theme.surface_3(), theme.main_text())
        } else {
            (theme.surface_2(), theme.main_text())
        };
        Container::new(
            Text::new(label.clone(), font, crate::theme::type_scale::caption())
                .with_color(fg)
                .with_style(Properties::default().weight(Weight::Medium))
                .finish(),
        )
        .with_padding_left(9.0)
        .with_padding_right(9.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .with_background_color(bg)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone()))
    .finish()
}

/// The panel, its click catcher and where it goes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn disk_menu_overlay(
    free: u64,
    total: u64,
    scan: &Scan,
    armed: Option<&Path>,
    notice: Option<&str>,
    theme: &Theme,
    font: FamilyId,
    mono: FamilyId,
    view_id: EntityId,
    states: &States,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let semibold = Properties::default().weight(Weight::Semibold);
    let medium = Properties::default().weight(Weight::Medium);
    let used = total.saturating_sub(free);
    let color = level(free, theme);
    let bar_color = if free < LOW { color } else { theme.accent };
    let width = POPOVER_WIDTH - 28.0;
    let fill = if total == 0 {
        0.0
    } else {
        used as f32 / total as f32 * width
    };

    let header = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::End)
                    .with_child(Box::new(Expanded::new(
                        1.0,
                        Text::new(
                            crate::i18n::translate("workspace.status_disk.disk-space", "Disk space").to_string(),
                            font,
                            crate::theme::type_scale::large(),
                        )
                        .with_color(theme.main_text())
                        .with_style(semibold)
                        .finish(),
                    )))
                    .with_child(
                        Text::new(
                            crate::i18n::translate_fmt("workspace.status_disk.free-of", "{free} free of {total}", &[("free", &size(free)), ("total", &size(total))]),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::small(),
                        )
                        .with_color(if free < LOW { color } else { theme.sub_text() })
                        .finish(),
                    )
                    .finish(),
            )
            .with_child(
                Container::new(
                    ConstrainedBox::new(
                        Container::new(
                            ConstrainedBox::new(Empty::new().finish())
                                .with_width(fill)
                                .with_height(8.0)
                                .finish(),
                        )
                        .with_background_color(bar_color)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                        .finish(),
                    )
                    .with_width(width)
                    .with_height(8.0)
                    .finish(),
                )
                .with_background_color(theme.surface_3())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                .finish(),
            )
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_right(14.0)
    .with_padding_top(12.0)
    .with_padding_bottom(10.0)
    .finish();

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header);
    if let Some(notice) = notice {
        body = body.with_child(
            Container::new(
                Text::new(notice.to_string(), font, crate::theme::type_scale::small())
                    .with_color(theme.ui_green())
                    .finish(),
            )
            .with_padding_left(14.0)
            .with_padding_bottom(6.0)
            .finish(),
        );
    }

    let section =
        |title: &str, about: &str, action: Option<Box<dyn Element>>| -> Box<dyn Element> {
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Box::new(Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(1.0)
                        .with_child(
                            Text::new(title.to_string(), font, crate::theme::type_scale::small())
                                .with_color(theme.main_text())
                                .with_style(medium)
                                .finish(),
                        )
                        .with_child(
                            Text::new(about.to_string(), font, crate::theme::type_scale::caption())
                                .with_color(theme.disabled_text())
                                .finish(),
                        )
                        .finish(),
                )));
            if let Some(action) = action {
                row = row.with_child(action);
            }
            Container::new(row.finish())
                .with_padding_left(14.0)
                .with_padding_right(12.0)
                .with_padding_top(10.0)
                .with_padding_bottom(4.0)
                .with_border(Border::top(1.0).with_border_color(theme.outline()))
                .finish()
        };

    let row = |entry: &Entry| -> Box<dyn Element> {
        let is_armed = armed == Some(entry.path.as_path());
        let label = if is_armed {
            crate::i18n::translate_fmt("workspace.status_disk.clear-size", "Clear {size}?", &[("size", &size(entry.bytes))])
        } else {
            crate::i18n::translate("workspace.shape_view_nav.clear", &crate::i18n::translate("workspace.status_disk.clear", "Clear")).to_string()
        };
        let tag: Box<dyn Element> = if entry.safe && entry.kind == Kind::Build {
            let g = theme.ui_green();
            Container::new(
                Text::new(crate::i18n::translate("workspace.status_disk.safe", "Safe").to_string(), font, crate::theme::type_scale::tiny())
                    .with_color(g)
                    .finish(),
            )
            .with_background_color(ColorU::new(g.r, g.g, g.b, 30))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
            .with_padding_left(5.0)
            .with_padding_right(5.0)
            .with_padding_top(1.0)
            .with_padding_bottom(1.0)
            .finish()
        } else {
            Empty::new().finish()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(
                    ConstrainedBox::new(render_icon(
                        if entry.kind == Kind::Build {
                            AppIcon::Layers
                        } else {
                            AppIcon::Download
                        },
                        theme.sub_text(),
                        13.0,
                    ))
                    .with_width(15.0)
                    .finish(),
                )
                .with_child(Box::new(Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(1.0)
                        .with_child(
                            Flex::row()
                                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                                .with_spacing(6.0)
                                .with_child(
                                    Text::new(
                                        cache_title_label(&entry.title),
                                        font,
                                        crate::theme::type_scale::body(),
                                    )
                                    .with_color(theme.main_text())
                                    .finish(),
                                )
                                .with_child(tag)
                                .finish(),
                        )
                        .with_child(
                            Text::new(
                                entry.detail.clone(),
                                font,
                                crate::theme::type_scale::caption(),
                            )
                            .with_color(theme.sub_text())
                            .finish(),
                        )
                        .finish(),
                )))
                .with_child(
                    Text::new(
                        size(entry.bytes),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(theme.main_text())
                    .finish(),
                )
                .with_child(clear_button(
                    label,
                    is_armed,
                    WorkspaceAction::ClearDiskEntry(entry.path.clone()),
                    &format!("disk_clear_{}", entry.path.display()),
                    theme,
                    font,
                    view_id,
                    states,
                ))
                .finish(),
        )
        .with_padding_left(14.0)
        .with_padding_right(12.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .finish()
    };

    let builds: Vec<&Entry> = scan
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Build)
        .collect();
    let downloads: Vec<&Entry> = scan
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Cache)
        .collect();
    if scan.measuring && scan.entries.is_empty() {
        body = body.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.status_disk.measuring", "Measuring…").to_string(),
                    font,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_padding_left(14.0)
            .with_padding_top(6.0)
            .with_padding_bottom(12.0)
            .finish(),
        );
    }
    if !builds.is_empty() {
        let safe: u64 = builds.iter().filter(|e| e.safe).map(|e| e.bytes).sum();
        let action = (safe > 0).then(|| {
            clear_button(
                crate::i18n::translate_fmt("workspace.status_disk.clear-safe", "Clear safe ({size})", &[("size", &size(safe))]),
                false,
                WorkspaceAction::ClearSafeBuildFolders,
                "disk_clear_safe",
                theme,
                font,
                view_id,
                states,
            )
        });
        body = body.with_child(section(
            &crate::i18n::translate("workspace.status_disk.build-folders", "Build folders"),
            &crate::i18n::translate("workspace.status_disk.build-folders-about", "Each worktree's compiled output"),
            action,
        ));
        for entry in builds.iter().take(6) {
            body = body.with_child(row(entry));
        }
    }
    if !downloads.is_empty() {
        body = body.with_child(section(
            &crate::i18n::translate("workspace.status_disk.download-caches", "Download caches"),
            &crate::i18n::translate("workspace.status_disk.download-caches-about", "Fetched again when a tool needs them"),
            None,
        ));
        for entry in downloads {
            body = body.with_child(row(entry));
        }
    }
    if !scan.measuring && scan.entries.is_empty() {
        body = body.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.status_disk.nothing-dragent-can-safely-clear-right-now", "Nothing Dragent can safely clear right now.").to_string(),
                    font,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_padding_left(14.0)
            .with_padding_top(4.0)
            .with_padding_bottom(10.0)
            .finish(),
        );
    }
    body = body.with_child(
        Container::new(
            Text::new(
                crate::i18n::translate("workspace.status_disk.dragent-only-clears-build-output-and-downloads-i", "Dragent only clears build output and downloads it can rebuild or fetch again. Your code and projects are never touched.").to_string(),
                font,
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.disabled_text())
            .soft_wrap(true)
            .finish(),
        )
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(8.0)
        .with_padding_bottom(10.0)
        .with_margin_top(4.0)
        .with_border(Border::top(1.0).with_border_color(theme.outline()))
        .finish(),
    );

    let menu = ConstrainedBox::new(
        Container::new(body.finish())
            .with_background_color(theme.float_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(45),
                offset: vec2f(0.0, 6.0),
                blur_radius: 22.0,
                spread_radius: 0.0,
            })
            .finish(),
    )
    .with_width(POPOVER_WIDTH)
    .finish();
    let catcher = EventHandler::new(
        Container::new(Empty::new().finish())
            .with_background_color(ColorU::new(0, 0, 0, 0))
            .finish(),
    )
    .on_left_mouse_down(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(view_id, WorkspaceAction::CloseDiskMenu);
        DispatchEventResult::StopPropagation
    })
    .on_scroll_wheel(|_, _, _, _, _, _| DispatchEventResult::PropagateToParent)
    .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        BUTTON_TAG,
        vec2f(0.0, -8.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::TopRight,
        ChildAnchor::BottomRight,
    );
    (menu, catcher, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_only_touches_what_was_listed() {
        assert!(clear(Path::new("/definitely/not/listed")).is_err());
    }

    #[test]
    fn the_known_caches_are_download_folders_in_home() {
        let home = PathBuf::from("/h");
        for (_, path) in caches(&home) {
            assert!(path.starts_with(&home));
        }
    }
}
