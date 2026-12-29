//! The pill above the text box while someone dictates into it: throw away,
//! level, state, time, done. Also the one-time download of the model.

use std::cell::Cell;
use std::time::Duration;

use warpui::color::ColorU;
use warpui::elements::{
    AnchorPair, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Flex,
    Hoverable, MainAxisSize, MouseStateHandle, OffsetPositioning, OffsetType, ParentElement,
    PositionedElementOffsetBounds, PositioningAxis, Shrinkable, Stack, Text, XAxisAnchor,
    YAxisAnchor,
};
use warpui::fonts::FamilyId;
use warpui::platform::Cursor;
use warpui::r#async::Timer;
use warpui::{AppContext, Entity, TypedActionView, View, ViewContext, ViewHandle};
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::live::{self, Live, Phase};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{type_scale, Theme};

const TURN: Duration = Duration::from_millis(80);
const WIDEST: f32 = 460.0;
const ROUND: f32 = 22.0;

pub struct DictationPill {
    /// Set by the window that shows it.
    pub look: Cell<Option<(Theme, FamilyId)>>,
    shown: Option<Live>,
    spin: usize,
    turning: bool,
    cancel_hover: MouseStateHandle,
    done_hover: MouseStateHandle,
}

#[derive(Clone, Debug)]
pub enum PillAction {
    Cancel,
    Finish,
}

impl DictationPill {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.spawn_stream_local(
            live::watch(),
            |pill, (), ctx| {
                pill.refresh();
                pill.turn(ctx);
                ctx.notify();
            },
            |_, _| {},
        );
        Self {
            look: Cell::new(None),
            shown: None,
            spin: 0,
            turning: false,
            cancel_hover: MouseStateHandle::default(),
            done_hover: MouseStateHandle::default(),
        }
    }

    fn refresh(&mut self) {
        self.shown = live::now();
    }

    /// Keeps what moves by itself moving, and takes a note away in time.
    fn turn(&mut self, ctx: &mut ViewContext<Self>) {
        if self.turning || !self.shown.as_ref().is_some_and(Live::moves) {
            return;
        }
        self.turning = true;
        ctx.spawn(Timer::after(TURN), |pill, _, ctx| {
            pill.turning = false;
            pill.spin = (pill.spin + 1) % crate::icons::SPINNER_FRAMES;
            pill.refresh();
            pill.turn(ctx);
            ctx.notify();
        });
    }

    #[cfg(any(test, debug_assertions))]
    pub fn show(&mut self, live: Live, theme: Theme, ui: FamilyId) {
        self.shown = Some(live);
        self.look.set(Some((theme, ui)));
    }
}

impl Entity for DictationPill {
    type Event = ();
}

impl TypedActionView for DictationPill {
    type Action = PillAction;

    fn handle_action(&mut self, action: &PillAction, ctx: &mut ViewContext<Self>) {
        match action {
            PillAction::Cancel => {
                live::cancel();
            }
            PillAction::Finish => live::finish(),
        }
        self.refresh();
        ctx.notify();
    }
}

impl View for DictationPill {
    fn ui_name() -> &'static str {
        "DictationPill"
    }

    fn render(&self, _app: &AppContext) -> Box<dyn Element> {
        match (&self.shown, self.look.get()) {
            (Some(live), Some((theme, ui))) => self.pill(live, &theme, ui),
            _ => Empty::new().finish(),
        }
    }
}

impl DictationPill {
    fn pill(&self, live: &Live, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(8.0)
            .with_child(round_button(
                AppIcon::XClose,
                self.cancel_hover.clone(),
                theme.sub_text(),
                theme.surface_3(),
                PillAction::Cancel,
            ));
        let words = |text: String, color: ColorU| -> Box<dyn Element> {
            Text::new_inline(text, ui, type_scale::body())
                .with_color(color)
                .with_clip(ClipConfig::ellipsis())
                .finish()
        };
        use crate::i18n::{translate, translate_fmt};
        match &live.phase {
            Phase::Listening => {
                row = row.with_child(meter(live, theme.accent));
                let said = tail(&live.words);
                row = row.with_child(
                    Shrinkable::new(
                        1.0,
                        if said.is_empty() {
                            words(translate("voice.pill.listening", "Listening…"), theme.sub_text())
                        } else {
                            words(said, theme.main_text())
                        },
                    )
                    .finish(),
                );
                let seconds = live.listening_since.map_or(0, |since| since.elapsed().as_secs());
                row = row
                    .with_child(words(clock(seconds), theme.sub_text()))
                    .with_child(round_button(
                        AppIcon::Check,
                        self.done_hover.clone(),
                        theme.background,
                        theme.accent,
                        PillAction::Finish,
                    ));
            }
            Phase::Starting | Phase::Finishing => {
                let label = if live.phase == Phase::Starting {
                    translate("voice.pill.starting", "Starting…")
                } else {
                    translate("voice.pill.finishing", "Finishing…")
                };
                row = row
                    .with_child(crate::icons::render_spinner(self.spin, theme.accent, 14.0))
                    .with_child(words(label, theme.sub_text()));
            }
            Phase::Downloading { model, percent } => {
                let percent_text = percent.to_string();
                row = row
                    .with_child(crate::icons::render_spinner(self.spin, theme.accent, 14.0))
                    .with_child(
                        Shrinkable::new(
                            1.0,
                            words(
                                translate_fmt(
                                    "voice.pill.downloading",
                                    "Downloading {model}, once: {percent}%",
                                    &[("model", model), ("percent", &percent_text)],
                                ),
                                theme.main_text(),
                            ),
                        )
                        .finish(),
                    )
                    .with_child(bar(*percent, theme));
            }
            Phase::Note { text, failed } => {
                let color = if *failed { theme.ui_red() } else { theme.main_text() };
                row = row.with_child(
                    Shrinkable::new(
                        1.0,
                        Text::new(text.clone(), ui, type_scale::body()).with_color(color).finish(),
                    )
                    .finish(),
                );
            }
        }
        let pill = Container::new(row.finish())
            .with_padding_left(6.0)
            .with_padding_right(if live.phase == Phase::Listening { 6.0 } else { 14.0 })
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .with_background_color(theme.popover_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(17.0)))
            .finish();
        ConstrainedBox::new(pill).with_max_width(WIDEST).finish()
    }
}

fn round_button(
    icon: AppIcon,
    hover: MouseStateHandle,
    color: ColorU,
    background: ColorU,
    action: PillAction,
) -> Box<dyn Element> {
    let solid = matches!(icon, AppIcon::Check);
    Hoverable::new(hover, move |state| {
        let background = if solid || state.is_hovered() {
            background
        } else {
            ColorU::transparent_black()
        };
        let glyph = ConstrainedBox::new(
            warpui::elements::Align::new(render_icon(icon, color, 12.0)).finish(),
        )
        .with_width(ROUND)
        .with_height(ROUND)
        .finish();
        Container::new(glyph)
            .with_background_color(background)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(ROUND / 2.0)))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}

/// The loudness of the last moments, the newest to the right.
fn meter(live: &Live, color: ColorU) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(2.0);
    for level in live.levels {
        row = row.with_child(block(2.0, 3.0 + 13.0 * level, color));
    }
    ConstrainedBox::new(row.finish()).with_height(16.0).finish()
}

fn bar(percent: u8, theme: &Theme) -> Box<dyn Element> {
    const WIDTH: f32 = 90.0;
    let done = WIDTH * f32::from(percent.min(100)) / 100.0;
    let mut row = Flex::row().with_main_axis_size(MainAxisSize::Min);
    if done >= 1.0 {
        row = row.with_child(block(done, 4.0, theme.accent));
    }
    Container::new(
        ConstrainedBox::new(row.finish())
            .with_width(WIDTH)
            .with_height(4.0)
            .finish(),
    )
    .with_background_color(theme.slider_track())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
    .finish()
}

fn block(width: f32, height: f32, color: ColorU) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(width.min(height) / 2.0)))
            .finish(),
    )
    .with_width(width)
    .with_height(height)
    .finish()
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The newest words, as many as the pill has room for.
fn tail(words: &str) -> String {
    const ROOM: usize = 38;
    let count = words.chars().count();
    if count <= ROOM {
        return words.to_string();
    }
    let end: String = words.chars().skip(count - ROOM).collect();
    let whole = end.split_once(' ').map_or(end.as_str(), |(_, rest)| rest);
    format!("… {whole}")
}

/// `root` with the pill over it, above the text box that is dictated into.
/// In a window without that text box nothing shows.
pub fn over(
    root: Box<dyn Element>,
    pill: &ViewHandle<DictationPill>,
    theme: &Theme,
    ui: FamilyId,
    app: &AppContext,
) -> Box<dyn Element> {
    let Some(place) = pill.read(app, |pill, _| {
        pill.look.set(Some((*theme, ui)));
        pill.shown.as_ref().map(|live| live.place)
    }) else {
        return root;
    };
    let id = super::place_id(place);
    let mut stack = Stack::new().with_child(root);
    stack.add_positioned_overlay_child(
        ChildView::new(pill).finish(),
        OffsetPositioning::from_axes(
            PositioningAxis::relative_to_stack_child(
                id.clone(),
                PositionedElementOffsetBounds::WindowByPosition,
                OffsetType::Pixel(0.0),
                AnchorPair::new(XAxisAnchor::Middle, XAxisAnchor::Middle),
            )
            .with_conditional_anchor(),
            PositioningAxis::relative_to_stack_child(
                id,
                PositionedElementOffsetBounds::WindowByPosition,
                OffsetType::Pixel(-8.0),
                AnchorPair::new(YAxisAnchor::Top, YAxisAnchor::Bottom),
            )
            .with_conditional_anchor(),
        ),
    );
    stack.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_and_the_newest_words_fit() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(299), "4:59");
        assert_eq!(tail("short words"), "short words");
        let long = tail("then rename the button to save changes and run all the tests");
        assert!(long.starts_with("… ") && long.ends_with("all the tests"), "{long}");
        assert!(long.chars().count() <= 40);
    }
}
