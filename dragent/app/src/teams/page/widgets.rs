use super::*;

pub(super) fn rule(theme: &Theme, vertical: bool) -> Box<dyn Element> {
    let line = Container::new(Empty::new().finish())
        .with_background_color(theme.outline())
        .finish();
    if vertical {
        ConstrainedBox::new(line).with_width(1.0).finish()
    } else {
        ConstrainedBox::new(line).with_height(1.0).finish()
    }
}

pub(super) fn tint(color: ColorU, alpha: u8) -> ColorU {
    ColorU::new(color.r, color.g, color.b, alpha)
}

pub(super) fn centered(view: &TeamsView, text: &str, color: ColorU) -> Box<dyn Element> {
    Align::new(label(view.ui_font, text, 13.0, color)).finish()
}

pub(super) fn scroll(
    theme: &Theme,
    handle: &warpui::elements::ClippedScrollStateHandle,
    content: Box<dyn Element>,
) -> Box<dyn Element> {
    ClippedScrollable::vertical(
        handle.clone(),
        content,
        ScrollbarWidth::Auto,
        theme.outline().into(),
        theme.sub_text().into(),
        theme.content_background().into(),
    )
    .with_overlayed_scrollbar()
    .finish()
}

/// The word for a state in its own colour, over a light tint of it.
/// A coordination at work: its mark inside a faint gold ring that a light
/// laps, as the sidebar's working tile does, glowing softly in turn.
pub(super) fn working_mark(icon: AppIcon, size: f32) -> Box<dyn Element> {
    let amber = crate::workspace::worktree_status::WORKING_AMBER;
    let side = size + 10.0;
    let ring = Container::new(
        ConstrainedBox::new(Align::new(render_icon(icon, amber, size)).finish())
            .with_width(side - 2.0)
            .with_height(side - 2.0)
            .finish(),
    )
    .with_background_color(tint(amber, 26))
    .with_border(Border::all(1.0).with_border_color(tint(amber, 70)))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(side / 2.0)))
    .finish();
    let lapped = Box::new(crate::workspace::workspace_activity::EdgeLap::new(
        ring,
        amber,
        side / 2.0,
    ));
    Box::new(crate::workspace::workspace_activity::FacePulse::new(
        lapped, 0, 3, amber,
    ))
}

/// A coordination's state mark: animated while it works.
pub(super) fn state_mark(
    icon: AppIcon,
    color: ColorU,
    status: TeamStatus,
    size: f32,
) -> Box<dyn Element> {
    if status == TeamStatus::Running {
        working_mark(icon, size)
    } else {
        render_icon(icon, color, size)
    }
}

pub(super) fn pill(
    ui: FamilyId,
    mark: Box<dyn Element>,
    text: &str,
    color: ColorU,
) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(mark)
            .with_child(medium(ui, text, 11.5, color))
            .finish(),
    )
    .with_background_color(tint(color, 30))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(11.0)))
    .with_padding_left(9.0)
    .with_padding_right(10.0)
    .with_padding_top(3.0)
    .with_padding_bottom(3.0)
    .finish()
}

/// Medium-weight text on one line, cut short with an ellipsis.
pub(super) fn medium_line(ui: FamilyId, text: &str, size: f32, color: ColorU) -> Box<dyn Element> {
    warpui::elements::Text::new(text.to_string(), ui, crate::theme::text_size(size))
        .with_color(color)
        .with_style(warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium))
        .soft_wrap(false)
        .with_clip(warpui_core::text_layout::ClipConfig::ellipsis())
        .finish()
}

pub(super) fn small_count(ui: FamilyId, text: &str, color: ColorU) -> Box<dyn Element> {
    Container::new(medium(ui, text, 10.5, color))
        .with_background_color(tint(color, 34))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_padding_left(6.0)
        .with_padding_right(6.0)
        .with_padding_top(1.0)
        .with_padding_bottom(1.0)
        .finish()
}

pub(super) fn dot(color: ColorU, size: f32) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(size / 2.0)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

pub(super) fn separator(view: &TeamsView, theme: &Theme) -> Box<dyn Element> {
    label(view.ui_font, "·", 12.0, theme.disabled_text())
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

pub(super) fn ago(at_ms: i64) -> String {
    crate::automations::compact_ago(at_ms, now_ms())
}

pub(super) fn project_name(root: &str) -> String {
    std::path::Path::new(root)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string())
}

pub(crate) fn agent_label(key: &str) -> String {
    crate::automations::executor::prompt_agent(key)
        .map(|agent| agent.label().to_string())
        .unwrap_or_else(|| key.to_string())
}

/// The agent's own icon, or the generic one for an agent Dragent doesn't know.
pub(crate) fn agent_icon(theme: &Theme, key: &str, size: f32) -> Box<dyn Element> {
    match crate::automations::executor::prompt_agent(key) {
        Some(agent) => crate::workspace::prompt_agent_image(agent, theme, size, 1.0),
        None => render_icon(AppIcon::Agent, theme.sub_text(), size),
    }
}

/// Unfinished work whose lead isn't running: nothing moves until a lead
/// takes over, whatever stage the store last recorded.
pub(super) fn needs_lead(view: &TeamsView, team: &Team) -> bool {
    matches!(team.status, TeamStatus::Planning | TeamStatus::Running)
        && team.lead.is_some()
        && view.lead.state.is_none()
        && view.lead.asleep.is_none()
}

/// A coordination's state: its mark, colour and word.
pub(super) fn team_style(theme: &Theme, status: TeamStatus) -> (AppIcon, ColorU, &'static str) {
    match status {
        TeamStatus::Planning => (AppIcon::Clock, theme.accent, crate::i18n::intern_label(crate::i18n::translate("teams.status.planning", "Planning"))),
        TeamStatus::Running => (
            AppIcon::Activity,
            crate::workspace::worktree_status::WORKING_AMBER,
            crate::i18n::intern_label(crate::i18n::translate("teams.status.running", "At work")),
        ),
        TeamStatus::Done => (AppIcon::CircleCheck, theme.ansi_blue(), crate::i18n::intern_label(crate::i18n::translate("teams.status.done", "Done"))),
        TeamStatus::Stopped => (AppIcon::CircleX, theme.disabled_text(), crate::i18n::intern_label(crate::i18n::translate("teams.status.stopped", "Stopped"))),
    }
}

pub(super) fn shows(filter: ListFilter, status: TeamStatus) -> bool {
    match filter {
        ListFilter::All => true,
        ListFilter::Active => matches!(status, TeamStatus::Planning | TeamStatus::Running),
        ListFilter::Finished => matches!(status, TeamStatus::Done | TeamStatus::Stopped),
    }
}

// ── The list ─────────────────────────────────────────────────────────────────
