//! The Environment overlay's Local servers list: one row with how many
//! are running, and under it every development server by its page's title,
//! address and folder. The creation screen's card and the running
//! workspace's column draw the same block.

use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment,
    Element, Empty, Expanded, Flex, ParentElement, ScrollbarWidth, Text,
};
use warpui::ViewContext;
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon};

use super::action::WorkspaceAction;
use super::project_prompt::{env_row, EnvRowCtx, EnvironmentTrailing};
use super::WorkspaceView;

/// What the list's controls do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ServersAction {
    /// Fold or unfold the list.
    Toggle,
    /// Open a server on this computer in the browser.
    Open { port: u16 },
    /// Stop a server on this computer.
    Stop { pid: u32 },
}

/// The list's state on the workspace view.
#[derive(Default)]
pub(crate) struct ServersUi {
    pub collapsed: bool,
    /// The port scan last drawn.
    pub drawn: u64,
}

/// Where a server runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Here,
    /// On a remote machine, with the local port it is forwarded to once
    /// opened.
    Machine {
        id: String,
        forwarded: Option<u16>,
    },
}

/// One running development server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServerRow {
    pub pid: u32,
    /// Every port it listens on, lowest first; the first is the one opened.
    pub ports: Vec<u16>,
    /// Its page's title, else the tool that serves it.
    pub label: String,
    /// The last part of the folder it runs in.
    pub folder: Option<String>,
    pub place: Place,
}

impl ServerRow {
    /// "localhost:3000 · marketing".
    fn detail(&self) -> String {
        let mut parts = vec![self
            .ports
            .iter()
            .map(|port| format!("localhost:{port}"))
            .collect::<Vec<_>>()
            .join(", ")];
        if let Place::Machine {
            forwarded: Some(local),
            ..
        } = &self.place
        {
            parts.push(format!("open on localhost:{local}"));
        }
        parts.extend(self.folder.clone());
        parts.join(" · ")
    }
}

/// Every development server on this computer, wherever it runs.
pub(crate) fn rows_here() -> Vec<ServerRow> {
    #[cfg(not(target_family = "wasm"))]
    {
        super::listening_ports::dev_servers()
            .into_iter()
            .map(|server| ServerRow {
                pid: server.pid,
                label: server.title.unwrap_or(server.kind),
                ports: server.ports,
                folder: server.folder,
                place: Place::Here,
            })
            .collect()
    }
    #[cfg(target_family = "wasm")]
    {
        Vec::new()
    }
}

/// One server row's height (label, address and padding).
const ROW_HEIGHT: f32 = 48.0;

/// The list. `scroll`: show two servers at a time and scroll the rest (the
/// creation screen's card, which doesn't scroll itself).
pub(crate) fn render(
    cx: &EnvRowCtx<'_>,
    prefix: &str,
    rows: &[ServerRow],
    collapsed: bool,
    remote: bool,
    scroll: Option<&ClippedScrollStateHandle>,
) -> Box<dyn Element> {
    let theme = cx.theme;
    let mut block = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(env_row(
            cx,
            &format!("{prefix}_servers"),
            AppIcon::Globe,
            if remote { "Servers" } else { "Local servers" },
            None,
            EnvironmentTrailing::Running {
                count: rows.len(),
                open: !collapsed,
            },
            false,
            Some(WorkspaceAction::LocalServers(ServersAction::Toggle)),
        ));
    if collapsed {
        return block.finish();
    }
    if rows.is_empty() {
        return block
            .with_child(
                Container::new(
                    Text::new(
                        "No servers running".to_string(),
                        cx.ui_font,
                        crate::theme::type_scale::small(),
                    )
                    .with_color(theme.disabled_text())
                    .soft_wrap(false)
                    .finish(),
                )
                // Under the row's label.
                .with_padding_left(36.0)
                .with_padding_bottom(8.0)
                .finish(),
            )
            .finish();
    }
    let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for row in rows {
        list = list.with_child(server_row(cx, prefix, row));
    }
    block = match scroll.filter(|_| rows.len() > 2) {
        Some(scroll) => block.with_child(
            ConstrainedBox::new(
                ClippedScrollable::vertical(
                    scroll.clone(),
                    list.finish(),
                    ScrollbarWidth::Auto,
                    theme.disabled_text().into(),
                    theme.sub_text().into(),
                    theme.composer_background().into(),
                )
                .with_overlayed_scrollbar()
                .finish(),
            )
            .with_max_height(ROW_HEIGHT * 2.0)
            .finish(),
        ),
        None => block.with_child(list.finish()),
    };
    block.finish()
}

/// A green "running" dot with a soft halo, as wide as a row's icon.
fn running_dot(green: ColorU) -> Box<dyn Element> {
    let core = Container::new(
        ConstrainedBox::new(Empty::new().finish())
            .with_width(4.0)
            .with_height(4.0)
            .finish(),
    )
    .with_background_color(green)
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
    .finish();
    let halo = Container::new(core)
        .with_uniform_padding(2.0)
        .with_background_color(ColorU::new(green.r, green.g, green.b, 64))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
        .finish();
    Container::new(halo)
        .with_padding_left(4.0)
        .with_padding_right(4.0)
        .finish()
}

fn server_row(cx: &EnvRowCtx<'_>, prefix: &str, server: &ServerRow) -> Box<dyn Element> {
    let theme = cx.theme;
    let ui = cx.ui_font;
    let id = cx.workspace_view_id;
    let states = cx.mouse_states;
    let port = server.ports.first().copied().unwrap_or_default();
    let key = format!("{prefix}_server_{}_{port}", server.pid);
    let mouse = |key: &str| {
        states
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    };
    let stop_mouse = mouse(&format!("{key}_stop"));
    let label = server.label.clone();
    let detail = server.detail();
    // Here the control stops the server; on a machine, the forwarding.
    let (open, stop) = match &server.place {
        Place::Here => (
            WorkspaceAction::LocalServers(ServersAction::Open { port }),
            Some(WorkspaceAction::LocalServers(ServersAction::Stop {
                pid: server.pid,
            })),
        ),
        Place::Machine { id, forwarded } => (
            WorkspaceAction::OpenRemoteServer {
                machine_id: id.clone(),
                port,
            },
            forwarded.map(|_| WorkspaceAction::StopRemoteServerForward {
                machine_id: id.clone(),
                port,
            }),
        ),
    };
    let line = move |text: String, size: f32, color: ColorU| {
        Text::new(text, ui, size)
            .with_color(color)
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish()
    };
    Hoverable::new(mouse(&key), move |state| {
        let hovered = state.is_hovered();
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(running_dot(theme.ui_green()))
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_child(line(
                            label.clone(),
                            crate::theme::type_scale::body(),
                            theme.main_text(),
                        ))
                        .with_child(line(
                            detail.clone(),
                            crate::theme::type_scale::small(),
                            theme.disabled_text(),
                        ))
                        .finish(),
                )
                .finish(),
            );
        if let Some(stop) = stop.clone().filter(|_| hovered) {
            row = row.with_child(
                Hoverable::new(stop_mouse.clone(), move |state| {
                    Container::new(render_icon(
                        AppIcon::Square,
                        if state.is_hovered() {
                            theme.ui_red()
                        } else {
                            theme.disabled_text()
                        },
                        12.0,
                    ))
                    .with_uniform_padding(4.0)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                    .with_background_color(if state.is_hovered() {
                        theme.surface_2()
                    } else {
                        ColorU::transparent_black()
                    })
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, stop.clone()))
                .finish(),
            );
        }
        Container::new(row.finish())
            .with_background_color(if hovered {
                theme.sidebar_row_hover()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(10.0)
            // The stop control's own 4pt padding: it lines up with the
            // other rows' trailing icons.
            .with_padding_right(6.0)
            .with_padding_top(7.0)
            .with_padding_bottom(7.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, open.clone()))
    .finish()
}

impl WorkspaceView {
    pub(crate) fn handle_servers_action(
        &mut self,
        action: &ServersAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            ServersAction::Toggle => self.servers_ui.collapsed = !self.servers_ui.collapsed,
            ServersAction::Open { port } => {
                let url = format!("http://localhost:{port}");
                match dragent_workspace_model::BrowserUrl::parse(&url) {
                    // The creation screen has no browser beside it.
                    Ok(url) if !self.project_start_visible => {
                        let root = self.active_project_root();
                        self.open_dock_browser(Some(url), root, true, ctx);
                    }
                    _ => ctx.open_url(&url),
                }
            }
            ServersAction::Stop { pid } => {
                #[cfg(not(target_family = "wasm"))]
                {
                    // A terminal that ends because of this was stopped, not
                    // lost: it isn't restarted.
                    super::host_tabs::note_deliberate_stop();
                    super::listening_ports::stop(*pid);
                }
                #[cfg(target_family = "wasm")]
                let _ = pid;
            }
        }
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_where_the_server_is() {
        let mut row = ServerRow {
            pid: 1,
            ports: vec![3000, 3001],
            label: "Shop".into(),
            folder: Some("web".into()),
            place: Place::Here,
        };
        assert_eq!(row.detail(), "localhost:3000, localhost:3001 · web");
        row.ports.truncate(1);
        row.place = Place::Machine {
            id: "m".into(),
            forwarded: Some(41001),
        };
        assert_eq!(
            row.detail(),
            "localhost:3000 · open on localhost:41001 · web"
        );
    }
}
