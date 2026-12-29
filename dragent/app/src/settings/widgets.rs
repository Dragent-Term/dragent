//! Shared settings row widgets — Dragent settings design system.
//! Hub: layout constants + re-exports of the widget submodules.

pub const NAV_WIDTH: f32 = 226.0;
/// Collapsed icon-rail width while the theme chooser is open.
pub const NAV_RAIL_WIDTH: f32 = 56.0;
/// Widest a page's content gets: every page's, so all share the same side
/// margins.
pub const CONTENT_MAX_WIDTH: f32 = 848.0;
/// Room above and below a page's content.
pub const CONTENT_PADDING_Y: f32 = 32.0;
pub const CONTENT_PADDING: f32 = 40.0;
/// Least space between a row's text and the control at its right end
/// (a switch, a button, a picker), so a long description never runs up
/// against the control.
pub const ROW_CONTROL_GAP: f32 = 32.0;
/// Side padding inside a settings card: every row's control ends this far
/// from the card's right edge, so switches, pickers and buttons line up down
/// the page (and the labels down the left).
pub const ROW_INSET_X: f32 = 16.0;
/// Room above and below a card row's content.
pub const ROW_INSET_Y: f32 = 12.0;
/// Corner radius of a settings card.
pub const CARD_RADIUS: f32 = crate::theme::CARD_RADIUS;
/// Between a row's title and its description.
pub const ROW_TEXT_GAP: f32 = 4.0;
/// From the end of one section to the label of the next.
pub const SECTION_GAP: f32 = 24.0;
/// From a section's label to its card.
pub const SECTION_LABEL_GAP: f32 = 10.0;
/// From a page's description to its first section.
pub const PAGE_HEADER_GAP: f32 = 24.0;
/// Between two cards of one section.
pub const CARD_GAP: f32 = 12.0;
/// Room above and below the text of a button or picker: 28 tall in all, with
/// the border and a line of [`title_text`].
pub const CONTROL_PADDING_Y: f32 = 3.0;
/// Room at the sides of a button's text.
pub const CONTROL_PADDING_X: f32 = 10.0;

/// Least width of a picker, so the pickers of a page line up.
pub const PICKER_MIN_WIDTH: f32 = 160.0;
/// A description's lines get no longer than this.
pub const NOTE_MAX_WIDTH: f32 = 672.0;

/// The size of a row's title, and of the text in its controls.
pub fn title_size() -> f32 {
    crate::theme::scaled(14.0)
}

/// The size of what is said under a title.
pub fn note_size() -> f32 {
    crate::theme::scaled(12.5)
}

/// The size of a section's label.
pub fn section_size() -> f32 {
    crate::theme::scaled(15.0)
}

/// Line heights, by the size of the text: 20, 18 and 24 at the usual size.
pub const TITLE_LINE: f32 = 20.0 / 14.0;
pub const NOTE_LINE: f32 = 1.5;
pub const SECTION_LINE: f32 = 1.5;

/// Text as large as a row's title.
pub fn title_text(text: impl Into<String>, ui: warpui::fonts::FamilyId) -> warpui::elements::Text {
    warpui::elements::Text::new(text.into(), ui, title_size()).with_line_height_ratio(TITLE_LINE)
}

/// Text as small as a row's description.
pub fn note_text(text: impl Into<String>, ui: warpui::fonts::FamilyId) -> warpui::elements::Text {
    warpui::elements::Text::new(text.into(), ui, note_size()).with_line_height_ratio(NOTE_LINE)
}

/// What a row says under its title.
pub fn row_note(theme: &crate::theme::Theme, ui: warpui::fonts::FamilyId, text: &str) -> Box<dyn warpui::elements::Element> {
    use warpui::elements::Element as _;
    warpui::elements::ConstrainedBox::new(note_text(text, ui).with_color(theme.sub_text()).finish())
        .with_max_width(NOTE_MAX_WIDTH)
        .finish()
}

/// A text button standing outside a card, its words in line with the card's
/// edge (the button brings its own padding).
pub fn button_beside_cards(button: Box<dyn warpui::elements::Element>) -> Box<dyn warpui::elements::Element> {
    use warpui::elements::Element as _;
    warpui::elements::Container::new(button)
        .with_margin_left(-CONTROL_PADDING_X)
        .with_margin_right(-CONTROL_PADDING_X)
        .finish()
}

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
pub const PAGE_TITLE_SIZE: f32 = 21.0;
pub const PAGE_CAPTION_SIZE: f32 = 13.0;
pub const CATEGORY_LABEL_SIZE: f32 = 10.5;
pub const NAV_ITEM_RADIUS: f32 = 6.0;
pub const NAV_ITEM_H_MARGIN: f32 = 10.0;
pub const SHORTCUT_ROW_HEIGHT: f32 = 40.0;
pub const SHORTCUT_ROW_PADDING_X: f32 = ROW_INSET_X;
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
