//! Cards and the rows of a list card.

use super::*;

/// A card, on the same surface as every settings card.
pub fn card(theme: &Theme, child: Box<dyn Element>) -> Box<dyn Element> {
    crate::settings::card_surface(
        theme,
        Container::new(child)
            .with_horizontal_padding(ROW_PAD_X)
            .with_vertical_padding(ROW_PAD_Y)
            .finish(),
    )
}

/// A bordered card of rows separated by hairlines; rows bring their own
/// padding (see [`list_row`]).
pub fn list_card(theme: &Theme, rows: Vec<Box<dyn Element>>) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min);
    for (index, row) in rows.into_iter().enumerate() {
        column = column.with_child(if index == 0 {
            row
        } else {
            Container::new(row)
                .with_border(Border::top(1.0).with_border_color(theme.outline()))
                .finish()
        });
    }
    crate::settings::card_surface(theme, column.finish())
}

/// One list row: leading visual, title over an optional detail line, and
/// trailing controls, padded on the shared row scale.
pub fn list_row(
    ui: FamilyId,
    theme: &Theme,
    leading: Option<Box<dyn Element>>,
    title: Box<dyn Element>,
    detail: Option<String>,
    trailing: Vec<Box<dyn Element>>,
) -> Box<dyn Element> {
    let mut labels = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(crate::settings::widgets::ROW_TEXT_GAP)
        .with_child(title);
    if let Some(detail) = detail {
        labels = labels.with_child(line(ui, detail, 11.5, theme.sub_text()));
    }
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0);
    if let Some(leading) = leading {
        row = row.with_child(leading);
    }
    row = row.with_child(Expanded::new(1.0, labels.finish()).finish());
    for control in trailing {
        row = row.with_child(control);
    }
    Container::new(row.finish())
        .with_padding_left(ROW_PAD_X)
        .with_padding_right(ROW_PAD_X)
        .with_padding_top(ROW_PAD_Y)
        .with_padding_bottom(ROW_PAD_Y)
        .finish()
}
