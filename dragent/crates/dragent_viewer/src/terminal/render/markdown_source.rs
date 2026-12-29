//! Fenced blocks with a view switch in their header: a `markdown` fence
//! drawn rendered or as source (rendered first), and a mermaid diagram as
//! picture or code, with Copy code and Copy picture. The diagram canvas
//! itself (pan/zoom frame) is drawn by the host's render context.

use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollable, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize,
    ParentElement, ScrollbarWidth, Text,
};
use warpui::fonts::Weight;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::EventContext;

use crate::terminal::render::markdown_blocks::{render_markdown_with_style, MarkdownStyle};
use crate::terminal::render::markdown_code::{code_copy_text, header_button, CopiedSource};
use crate::terminal::render::markdown_picture::PictureCopy;
use crate::terminal::render::markdown_state::{scope, scroll_handle, toggle_cell};
use crate::terminal::render::markdown_tables::code_block_body;
use crate::terminal::view::actions::TerminalAction;
use crate::theme::Theme;

/// Whether a fence tag names Markdown (`md` or `markdown`).
pub(crate) fn is_markdown_fence(tag: Option<&str>) -> bool {
    tag.is_some_and(|tag| tag.eq_ignore_ascii_case("markdown") || tag.eq_ignore_ascii_case("md"))
}

fn copied_words() -> String {
    format!("✓ {}", dragent_i18n::translate("viewer.markdown.copied", "Copied"))
}

fn copied_label(copied: &CopiedSource) -> String {
    if copied.is_copied() {
        copied_words()
    } else {
        dragent_i18n::translate("viewer.markdown.copy", "Copy")
    }
}

fn card_header(
    label: &str,
    middle: Vec<Box<dyn Element>>,
    copy_button: Box<dyn Element>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(6.0)
        .with_child(
            Text::new(
                label.to_string(),
                style.code_font,
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.sub_text())
            .with_style(warpui::fonts::Properties {
                weight: Weight::Semibold,
                ..Default::default()
            })
            .finish(),
        )
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish());
    for button in middle {
        row = row.with_child(button);
    }
    row = row.with_child(copy_button);
    Container::new(row.finish())
        .with_padding_left(if style.document { 12.0 } else { 10.0 })
        .with_padding_right(8.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .finish()
}

fn card(body: Box<dyn Element>, style: MarkdownStyle, theme: Theme) -> Box<dyn Element> {
    Container::new(body)
        .with_background_color(theme.surface_2())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(if style.document {
            8.0
        } else {
            4.0
        })))
        .finish()
}

/// A `markdown`/`md` fence: rendered Markdown first, with a source switch.
pub(crate) fn render_markdown_block(
    code: &str,
    label: &str,
    theme: Theme,
    style: MarkdownStyle,
    key: &str,
    copied: CopiedSource,
) -> Box<dyn Element> {
    let display_code = code_copy_text(code);
    let source_cell = toggle_cell(&format!("{key}:src"), false);
    let source = source_cell.get();

    let rendered_cell = source_cell.clone();
    let rendered_button = header_button(
        &format!("{key}:rendered-btn"),
        dragent_i18n::translate("viewer.markdown.rendered", "Rendered"),
        !source,
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            rendered_cell.set(false);
            event_ctx.notify();
        },
    );
    let source_click = source_cell.clone();
    let source_button = header_button(
        &format!("{key}:source-btn"),
        dragent_i18n::translate("viewer.markdown.source", "Source"),
        source,
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            source_click.set(true);
            event_ctx.notify();
        },
    );
    let copy_key = format!("{key}:copy");
    let copy_text = display_code.clone();
    let copy_button = header_button(
        &format!("{key}:copy-btn"),
        copied_label(&copied),
        copied.is_copied(),
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            copied.copy(&copy_key, &copy_text, event_ctx);
        },
    );
    let header = card_header(
        label,
        vec![rendered_button, source_button],
        copy_button,
        theme,
        style,
    );

    let body: Box<dyn Element> = if source {
        code_block_body(
            &display_code,
            Some("markdown"),
            dragent_editor::Language::Markdown,
            theme,
            style,
            true,
        )
    } else {
        // Rendered first; the inner scope keeps inner blocks' state apart.
        let _inside = scope(&format!("mdblock:{key}"));
        Container::new(render_markdown_with_style(&display_code, theme, style))
            .with_padding_left(12.0)
            .with_padding_right(12.0)
            .with_padding_top(10.0)
            .with_padding_bottom(10.0)
            .with_background_color(theme.surface_2())
            .finish()
    };

    card(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_child(header)
            .with_child(body)
            .finish(),
        style,
        theme,
    )
}

/// A mermaid block: `canvas` (the host's pan/zoom diagram) or its code,
/// switched in this header, which also copies the code and the picture.
pub(crate) fn render_mermaid_block(
    code: &str,
    canvas: Box<dyn Element>,
    theme: Theme,
    style: MarkdownStyle,
    key: &str,
    copied: CopiedSource,
    picture: Option<PictureCopy>,
) -> Box<dyn Element> {
    let display_code = code_copy_text(code);
    let code_cell = toggle_cell(&format!("{key}:codeview"), false);
    let show_code = code_cell.get();

    let picture_cell = code_cell.clone();
    let picture_button = header_button(
        &format!("{key}:picture-btn"),
        dragent_i18n::translate("viewer.markdown.picture", "Picture"),
        !show_code,
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            picture_cell.set(false);
            event_ctx.notify();
        },
    );
    let code_click = code_cell.clone();
    let code_button = header_button(
        &format!("{key}:code-btn"),
        dragent_i18n::translate("viewer.markdown.code", "Code"),
        show_code,
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            code_click.set(true);
            event_ctx.notify();
        },
    );
    let copy_key = format!("{key}:copy");
    let copy_text = display_code.clone();
    let copy_source = copied.clone();
    let copy_button = header_button(
        &format!("{key}:copy-code-btn"),
        if copied.is_copied() {
            copied_words()
        } else {
            dragent_i18n::translate("viewer.markdown.copy-code", "Copy code")
        },
        copied.is_copied(),
        theme,
        style.code_font,
        move |event_ctx: &mut EventContext| {
            copy_source.copy(&copy_key, &copy_text, event_ctx);
        },
    );
    let mut buttons = vec![picture_button, code_button, copy_button];
    if let Some(picture) = picture {
        let ticked = picture.is_copied();
        let picture_button = header_button(
            &format!("{key}:copy-picture-btn"),
            if ticked {
                copied_words()
            } else {
                dragent_i18n::translate("viewer.markdown.copy-picture", "Copy picture")
            },
            ticked,
            theme,
            style.code_font,
            move |event_ctx: &mut EventContext| {
                picture.copy(event_ctx);
            },
        );
        buttons.push(picture_button);
    }

    if crate::terminal::render::markdown_picture::can_open_diagrams() {
        let source = code.to_string();
        buttons.push(header_button(
            &format!("{key}:open-btn"),
            dragent_i18n::translate("viewer.markdown.full-view", "Full view"),
            false,
            theme,
            style.code_font,
            move |event_ctx: &mut EventContext| {
                let code = source.clone();
                event_ctx.dispatch_typed_action(TerminalAction::OpenDiagram { code });
            },
        ));
    }

    let toolbar = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(6.0)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .with_children(buttons)
        .finish();
    let toolbar = Container::new(toolbar).with_padding_bottom(4.0).finish();

    let body: Box<dyn Element> = if show_code {
        let code_body = code_block_body(
            &display_code,
            Some("mermaid"),
            dragent_editor::Language::PlainText,
            theme,
            style,
            false,
        );
        let transparent = ColorU::new(0, 0, 0, 0);
        card(
            ClippedScrollable::horizontal(
                scroll_handle(&format!("{key}:codeview-scroll")),
                code_body,
                ScrollbarWidth::Auto,
                transparent.into(),
                transparent.into(),
                transparent.into(),
            )
            .finish(),
            style,
            theme,
        )
    } else {
        canvas
    };

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(toolbar)
        .with_child(body)
        .finish()
}
