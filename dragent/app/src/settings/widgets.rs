//! Shared settings row widgets — Dragent settings design system.
//! Hub: layout constants + re-exports of the widget submodules.

pub const NAV_WIDTH: f32 = 226.0;
/// Collapsed icon-rail width while the theme chooser is open.
pub const NAV_RAIL_WIDTH: f32 = 56.0;
pub const CONTENT_MAX_WIDTH: f32 = 1040.0;
pub const CONTENT_PADDING: f32 = 40.0;
/// Least space between a row's text and the control at its right end
/// (a switch, a button, a picker), so a long description never runs up
/// against the control.
pub const ROW_CONTROL_GAP: f32 = 32.0;
/// Side padding of a row inside a settings card: every row's control ends
/// this far from the card's right edge, so switches, pickers and buttons
/// line up down the page (and the labels down the left).
pub const ROW_INSET_X: f32 = 8.0;

/// `control` at the right end of a row whose children sit `spacing` apart
/// (an icon beside its text keeps that tight gap): pads it so the text
/// before it ends [`ROW_CONTROL_GAP`] away.
pub fn trailing_control(
    control: Box<dyn warpui::elements::Element>,
    spacing: f32,
) -> Box<dyn warpui::elements::Element> {
    use warpui::elements::Element as _;
    warpui::elements::Container::new(control)
        .with_padding_left((ROW_CONTROL_GAP - spacing).max(0.0))
        .finish()
}
pub const PAGE_TITLE_SIZE: f32 = 20.0;
pub const PAGE_CAPTION_SIZE: f32 = 13.0;
pub const CATEGORY_LABEL_SIZE: f32 = 10.5;
pub const NAV_ITEM_RADIUS: f32 = 8.0;
pub const NAV_ITEM_H_MARGIN: f32 = 10.0;
pub const SHORTCUT_ROW_HEIGHT: f32 = 44.0;
pub const SHORTCUT_ROW_PADDING_X: f32 = 20.0;
pub const SHORTCUT_ROW_PADDING_Y: f32 = 10.0;

pub(crate) use super::widgets_controls::*;
pub(crate) use super::widgets_mcp::*;
pub(crate) use super::widgets_nav::*;
pub(crate) use super::widgets_panels::*;
pub(crate) use super::widgets_rows::*;
pub(crate) use super::widgets_shortcuts::*;

pub(crate) fn with_alpha(color: warpui::color::ColorU, alpha: f32) -> warpui::color::ColorU {
    warpui::color::ColorU::new(
        color.r,
        color.g,
        color.b,
        (255.0 * alpha.clamp(0.0, 1.0)) as u8,
    )
}
