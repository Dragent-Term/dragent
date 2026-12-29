//! What the pane draws while a command floods it with output: text keeps
//! arriving between measuring the document and painting it.

use super::TerminalView;
use crate::realtime::manager::SessionManager;
use crate::terminal::manager::pty_writer::HostPtyBinding;
use std::sync::Arc;
use warpui::elements::{ChildView, ConstrainedBox, Element};
use warpui::geometry::vector::Vector2F;
use warpui::platform::WindowStyle;
use warpui::{
    App, AppContext, Entity, ReadView, TypedActionView, UpdateView, View, ViewContext, ViewHandle,
    WindowId,
};
use warpui_core::WindowInvalidation;

const SIZE: (f32, f32) = (700.0, 600.0);

struct Root {
    pane: ViewHandle<TerminalView>,
}

impl Entity for Root {
    type Event = ();
}

impl TypedActionView for Root {
    type Action = ();
}

impl View for Root {
    fn ui_name() -> &'static str {
        "TerminalFloodRoot"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        ConstrainedBox::new(ChildView::new(&self.pane).finish())
            .with_width(SIZE.0)
            .with_height(SIZE.1)
            .finish()
    }
}

pub(super) fn with_pane(test: impl FnOnce(&mut App, WindowId, &ViewHandle<TerminalView>) + 'static) {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let directory = tempfile::tempdir().unwrap();
        let root_path = directory.path().to_path_buf();
        app.update(|ctx| {
            ctx.add_singleton_model(crate::auth::AuthManager::preview);
            ctx.add_singleton_model(crate::settings::AccountStore::new);
            ctx.add_singleton_model(|_| SessionManager {
                session: None,
                forwards: Vec::new(),
                forward_error: None,
                forward_busy: false,
                #[cfg(not(target_family = "wasm"))]
                _forward_tunnel: None,
                idle_epoch: 0,
                share_busy: None,
                viewer_theme_id: None,
            });
        });
        let (window, view) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            let pane = ctx.add_typed_action_view(|ctx: &mut ViewContext<TerminalView>| {
                TerminalView::new_host(root_path.clone(), Arc::new(HostPtyBinding::new()), ctx)
            });
            Root { pane }
        });
        let pane = view.read(&app, |root, _| root.pane.clone());
        test(&mut app, window, &pane);
    });
}

pub(super) fn feed(app: &mut App, pane: &ViewHandle<TerminalView>, bytes: &[u8]) {
    pane.read(app, |view, ctx| {
        view.model.read(ctx, |m, _| m.feed_for_test(bytes));
    });
}

pub(super) fn with_scene(
    app: &mut App,
    window: WindowId,
    pane: &ViewHandle<TerminalView>,
    look: impl FnOnce(&warpui_core::Scene),
) {
    let presenter = app.presenter(window).unwrap();
    app.update(|ctx| {
        let mut presenter = presenter.borrow_mut();
        presenter.invalidate(
            WindowInvalidation {
                updated: [ctx.root_view_id(window).unwrap(), pane.id()]
                    .into_iter()
                    .collect(),
                ..Default::default()
            },
            ctx,
        );
        look(&presenter.build_scene(Vector2F::new(SIZE.0, SIZE.1), 1.0, None, ctx));
    });
}

/// How many rows of text are drawn, and where the last one sits.
pub(super) fn drawn(app: &mut App, window: WindowId, pane: &ViewHandle<TerminalView>) -> (usize, f32) {
    let mut rows: Vec<i32> = letters(app, window, pane)
        .into_iter()
        .map(|(y, _)| y)
        .collect();
    rows.dedup();
    (rows.len(), rows.last().copied().unwrap_or(0) as f32)
}

#[test]
fn a_flood_never_draws_a_blank_frame() {
    with_pane(|app, window, pane| {
        feed(app, pane, b"\x1b]7979;preexec;yes\x07");
        let burst = b"y\r\n".repeat(400);
        // Until the kept history is about to drop its oldest lines.
        for _ in 0..28 {
            feed(app, pane, &burst);
        }
        pane.update(app, |view, ctx| {
            view.handle_terminal_wakeup(ctx);
            view.rebuild_height_index(ctx);
            view.scroll_to_bottom();
        });
        drawn(app, window, pane);
        pane.update(app, |view, ctx| view.sync_height_index(ctx));
        let full = drawn(app, window, pane);
        assert!(full.0 > 10, "the pane is full of text: {full:?}");
        for step in 0..40 {
            feed(app, pane, &burst);
            let now = drawn(app, window, pane);
            assert_eq!(now, full, "frame {step}");
        }
    });
}

#[test]
fn the_end_of_a_flood_never_draws_a_blank_frame() {
    with_pane(|app, window, pane| {
        feed(app, pane, b"\x1b]7979;preexec;yes\x07");
        for _ in 0..20 {
            feed(app, pane, &b"y\r\n".repeat(400));
        }
        pane.update(app, |view, ctx| {
            view.handle_terminal_wakeup(ctx);
            view.rebuild_height_index(ctx);
            view.scroll_to_bottom();
        });
        let full = drawn(app, window, pane);
        assert!(full.0 > 10, "the pane is full of text: {full:?}");
        // Finished, and drawn before the view has heard of it.
        feed(app, pane, b"\x1b]7979;precmd;0;/repo\x07");
        assert!(!pane.read(app, |view, ctx| view
            .model
            .read(ctx, |m, _| m.is_command_running())));
        let unheard = drawn(app, window, pane);
        assert!(unheard.0 + 2 >= full.0, "{unheard:?} of {full:?}");
        // Then heard of, with only the running height ever measured.
        for step in 0..3 {
            pane.update(app, |view, ctx| view.rebuild_height_index(ctx));
            let now = drawn(app, window, pane);
            assert!(now.0 + 2 >= full.0, "step {step}: {now:?} of {full:?}");
        }
    });
}

/// Rows of text down the screen: where each is, and how many characters it has.
/// (Every character has the same glyph in tests, so its length names a line.)
pub(super) fn letters(app: &mut App, window: WindowId, pane: &ViewHandle<TerminalView>) -> Vec<(i32, usize)> {
    let mut rows = std::collections::BTreeMap::new();
    with_scene(app, window, pane, |scene| {
        for glyph in scene.layers().flat_map(|layer| layer.glyphs.iter()) {
            *rows.entry(glyph.position.y().round() as i32).or_insert(0) += 1;
        }
    });
    rows.into_iter().collect()
}

/// The same lines in the same places, but for rounding.
fn same_rows(a: &[(i32, usize)], b: &[(i32, usize)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| (a.0 - b.0).abs() <= 1 && a.1 == b.1)
}

fn scrolled_to(app: &mut App, pane: &ViewHandle<TerminalView>) -> (f32, f32) {
    pane.read(app, |view, ctx| {
        let total = view.model.read(ctx, |m, _| {
            m.with_core(|core| view.paint_height_index(core).total_height_px())
        });
        let position = *view.block_scroll_pos.lock().unwrap();
        (
            position.scroll_top_px(total, view.output_viewport_height_px),
            total,
        )
    })
}

/// A command whose history is full, read from a hundred rows up.
fn full_and_scrolled_up(app: &mut App, window: WindowId, pane: &ViewHandle<TerminalView>) {
    feed(app, pane, b"\x1b]7979;preexec;letters\x07");
    for _ in 0..30 {
        feed(app, pane, alphabet(16).as_bytes());
    }
    pane.update(app, |view, ctx| {
        view.handle_terminal_wakeup(ctx);
        view.rebuild_height_index(ctx);
    });
    let (top, _) = {
        drawn(app, window, pane);
        scrolled_to(app, pane)
    };
    pane.update(app, |view, _| {
        view.auto_scroll = false;
        *view.block_scroll_pos.lock().unwrap() = crate::terminal::viewport::ScrollPosition::fixed(
            top - 100.0 * view.cell_metrics.height,
        );
    });
    drawn(app, window, pane);
}

/// `times` rounds of 26 lines, each a character longer than the last.
fn alphabet(times: usize) -> String {
    (1..=26)
        .map(|length| format!("{}\r\n", "x".repeat(length)))
        .collect::<String>()
        .repeat(times)
}

#[test]
fn the_scrollbar_rests_while_a_flood_runs_below() {
    with_pane(|app, window, pane| {
        full_and_scrolled_up(app, window, pane);
        let rest = scrolled_to(app, pane);
        for step in 0..40 {
            feed(app, pane, alphabet(17).as_bytes());
            if step % 3 == 0 {
                pane.update(app, |view, ctx| view.sync_height_index(ctx));
            }
            drawn(app, window, pane);
            assert_eq!(scrolled_to(app, pane), rest, "frame {step}");
        }
    });
}

#[test]
fn text_being_read_stays_while_lines_leave_a_full_history() {
    with_pane(|app, window, pane| {
        full_and_scrolled_up(app, window, pane);
        let reading = letters(app, window, pane);
        assert!(reading.len() > 10);
        for step in 0..30 {
            feed(app, pane, b"new\r\nnew\r\nnew\r\n");
            let now = letters(app, window, pane);
            assert!(
                same_rows(&now, &reading),
                "frame {step}: {now:?} was {reading:?}"
            );
        }
        // The command ends, and its finished text takes the running text's place.
        feed(app, pane, b"\x1b]7979;precmd;0;/repo\x07");
        for step in 0..3 {
            let now = letters(app, window, pane);
            assert!(
                same_rows(&now, &reading),
                "ended {step}: {now:?} was {reading:?}"
            );
            pane.update(app, |view, ctx| view.rebuild_height_index(ctx));
        }
    });
}

#[test]
fn text_after_clear_grows_down_without_jumping() {
    with_pane(|app, window, pane| {
        feed(app, pane, b"\x1b]7979;preexec;seq\x07");
        feed(app, pane, &b"old\r\n".repeat(60));
        feed(app, pane, b"\x1b]7979;precmd;0;/repo\x07");
        pane.update(app, |view, ctx| {
            view.editor_settings.terminal.input_position =
                crate::console::editor_settings::TerminalInputPosition::PinToBottom;
            view.handle_terminal_wakeup(ctx);
            view.rebuild_height_index(ctx);
            let last = view.model.read(ctx, |m, _| {
                m.with_core(|c| c.blocks().blocks().last().unwrap().id)
            });
            view.model.update(ctx, |m, mctx| {
                m.restore_clear_gap(500.0, Some(last), false, mctx)
            });
            // Blocks are ordered by their millisecond.
            std::thread::sleep(std::time::Duration::from_millis(5));
            view.model.read(ctx, |m, _| {
                m.feed_for_test(b"\x1b]7979;preexec;yes\x07y\r\n")
            });
            view.rebuild_height_index(ctx);
            view.scroll_to_bottom();
        });
        assert!(
            pane.read(app, |view, _| view.block_height_index.viewport_clear_gap())
                .is_some_and(|(_, height)| height > 200.0),
            "the space `clear` leaves is still there"
        );
        let before = drawn(app, window, pane);
        feed(app, pane, b"y\r\ny\r\ny\r\n");
        let grown = drawn(app, window, pane);
        pane.update(app, |view, ctx| view.sync_height_index(ctx));
        assert_eq!(drawn(app, window, pane), grown, "the sync moves nothing");
        assert!(grown.0 >= before.0, "{grown:?} after {before:?}");
    });
}

/// Output that fits is not cut, so nothing may move when its command ends.
#[test]
fn text_being_read_stays_when_a_short_command_ends() {
    with_pane(|app, window, pane| {
        feed(app, pane, b"\x1b]7979;preexec;letters\x07");
        feed(app, pane, alphabet(8).as_bytes());
        pane.update(app, |view, ctx| view.rebuild_height_index(ctx));
        pane.update(app, |view, _| {
            view.auto_scroll = false;
            *view.block_scroll_pos.lock().unwrap() =
                crate::terminal::viewport::ScrollPosition::fixed(60.0 * view.cell_metrics.height);
        });
        let reading = letters(app, window, pane);
        assert!(reading.len() > 10);
        feed(app, pane, b"\x1b]7979;precmd;0;/repo\x07");
        let now = letters(app, window, pane);
        assert!(same_rows(&now, &reading), "{now:?} was {reading:?}");
    });
}

/// The input's rows, the agent's card among them, end inside the pane
/// wherever the input stands.
#[test]
fn the_agents_card_shows_wherever_the_input_stands() {
    use crate::console::editor_settings::TerminalInputPosition;
    use crate::terminal::suggestion::{Stage, Suggestion};
    with_pane(|app, window, pane| {
        let rects = |app: &mut App| {
            pane.update(app, |view, ctx| {
                let pane = ctx.element_position_by_id(view.pane_save_position_id()).unwrap();
                let group = ctx.element_position_by_id(view.input_group_save_position_id()).unwrap();
                (pane.min_y(), pane.max_y(), group.min_y(), group.max_y())
            })
        };
        for lines in [2, 80] {
            feed(app, pane, b"\x1b]7979;preexec;seq\x07");
            feed(app, pane, &b"line\r\n".repeat(lines));
            feed(app, pane, b"\x1b]7979;precmd;1;/repo\x07");
            for position in TerminalInputPosition::ALL {
                pane.update(app, |view, ctx| {
                    view.editor_settings.terminal.input_position = position;
                    view.suggestion = None;
                    view.handle_terminal_wakeup(ctx);
                    view.rebuild_height_index(ctx);
                    view.scroll_to_bottom();
                });
                for _ in 0..3 {
                    drawn(app, window, pane);
                    pane.update(app, |view, ctx| view.after_terminal_view_layout(Vector2F::new(SIZE.0, SIZE.1), ctx));
                }
                let before = rects(app);
                pane.update(app, |view, _| view.suggestion = Some(Suggestion::new(None, Stage::Asking)));
                drawn(app, window, pane);
                let now = rects(app);
                assert!(now.3 - now.2 > before.3 - before.2 + 30.0, "the card is there");
                assert!(now.2 >= now.0 - 1.0 && now.3 <= now.1 + 1.0, "{lines} {position:?}: {now:?}");
                // The output then follows, down to its last line.
                pane.update(app, |view, ctx| view.after_terminal_view_layout(Vector2F::new(SIZE.0, SIZE.1), ctx));
                let last = drawn(app, window, pane).1;
                assert_eq!(rects(app), now, "{lines} {position:?}: it stays put");
                // Under the input the text goes on past the pane, cut there.
                let end = if position == TerminalInputPosition::PinToTop { f32::MAX } else { now.2 };
                assert!(last > 0.0 && last <= end, "{lines} {position:?}: {last}");
                let room = pane.read(app, |view, _| view.output_viewport_height_px);
                assert!((room - (now.1 - now.0 - (now.3 - now.2))).abs() <= 1.0, "{lines} {position:?}: {room}");
            }
        }
    });
}

/// `clear` takes the pinned header of what was cleared with it, wherever the
/// input stands, and what comes after it doesn't bring it back.
#[test]
fn a_cleared_pane_pins_no_old_header() {
    use crate::console::editor_settings::TerminalInputPosition;
    for lines in [3, 80] {
        for position in TerminalInputPosition::ALL {
            with_pane(move |app, window, pane| {
                let look = |app: &mut App, step: &str| {
                    for _ in 0..3 {
                        drawn(app, window, pane);
                        pane.update(app, |view, ctx| {
                            view.after_terminal_view_layout(Vector2F::new(SIZE.0, SIZE.1), ctx);
                            view.sync_sticky_header(ctx);
                            let pinned = view.sticky_header.as_ref().map(|header| header.command.clone());
                            let at = (view.effective_chron_scroll_top(view.block_height_index.total_height_px(), view.output_viewport_height_px), view.block_height_index.viewport_clear_gap());
                            assert_ne!(pinned.as_deref(), Some("seq"), "{lines} {position:?} {step}: {at:?}");
                        });
                    }
                };
                pane.update(app, |view, _| view.editor_settings.terminal.input_position = position);
                feed(app, pane, b"\x1b]7979;preexec;seq\x07");
                feed(app, pane, &b"line\r\n".repeat(lines));
                feed(app, pane, b"\x1b]7979;precmd;0;/repo\x07");
                pane.update(app, |view, ctx| {
                    view.handle_terminal_wakeup(ctx);
                    view.rebuild_height_index(ctx);
                    view.scroll_to_bottom();
                });
                for _ in 0..2 {
                    drawn(app, window, pane);
                }
                let pinned = pane.update(app, |view, ctx| {
                    view.after_terminal_view_layout(Vector2F::new(SIZE.0, SIZE.1), ctx);
                    view.rebuild_height_index(ctx);
                    view.scroll_to_bottom();
                    view.sync_sticky_header(ctx);
                    view.sticky_header.is_some()
                });
                assert_eq!(pinned, lines == 80 && position != TerminalInputPosition::PinToTop, "{position:?}");
                feed(app, pane, b"\x1b]7979;preexec;clear\x07\x1b[3J\x1b[H\x1b[2J\x1b]7979;precmd;0;/repo\x07");
                pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
                assert!(pane.read(app, |view, _| view.block_height_index.viewport_clear_gap()).is_some(), "it was cleared");
                pane.read(app, |view, _| {
                    let index = &view.block_height_index;
                    let top = view.effective_chron_scroll_top(index.total_height_px(), view.output_viewport_height_px);
                    let at = (top, index.viewport_clear_gap(), view.is_following_newest_output());
                    assert!(view.sticky_header.is_none(), "{lines} {position:?}: gone at once, {at:?}");
                });
                look(app, "cleared");
                pane.update(app, |view, _| {
                    let card = crate::terminal::suggestion::Suggestion::new(None, crate::terminal::suggestion::Stage::Asking);
                    view.suggestion = Some(card);
                });
                look(app, "with the card");
                feed(app, pane, b"\x1b]7979;preexec;pwd\x07/repo\r\n\x1b]7979;precmd;0;/repo\x07");
                pane.update(app, |view, ctx| {
                    view.handle_terminal_wakeup(ctx);
                    view.rebuild_height_index(ctx);
                });
                look(app, "one command later");
            });
        }
    }
}

/// What the agent did takes its place among the commands, stays there, and
/// is worked on by the keys only until something else happens.
#[test]
fn what_the_agent_did_stands_where_it_happened() {
    use super::actions::SuggestAct;
    use crate::terminal::model::block_height_tree::BlockListEntry;
    use crate::terminal::suggestion::offer::{Offer, What};
    use crate::terminal::suggestion::{Answer, Stage, Suggestion};
    with_pane(|app, window, pane| {
        let run = |app: &mut App, command: &str| {
            let bytes = format!("\x1b]7979;preexec;{command}\x07out\r\n\x1b]7979;precmd;0;/repo\x07");
            feed(app, pane, bytes.as_bytes());
            pane.update(app, |view, ctx| {
                view.command_starts_beside_suggestion();
                view.handle_terminal_wakeup(ctx);
                view.rebuild_height_index(ctx);
                view.scroll_to_bottom();
            });
            std::thread::sleep(std::time::Duration::from_millis(3));
        };
        run(app, "one");
        let turn = pane.update(app, |view, ctx| {
            let offer = Offer { title: "Added the page".into(), text: "Added the page. **It works.**".into(), what: What::Words };
            let mut card = Suggestion::new(None, Stage::Ready);
            card.answer = Some(Answer { offer, changes: Vec::new(), hidden: 0 });
            (card.words, card.works, card.turn) = (Some("add a page".into()), true, 7);
            let step = crate::terminal::suggestion::work::Step {
                id: "1".into(),
                doing: crate::terminal::suggestion::work::Doing::Run,
                about: "npm test".into(),
                went: crate::terminal::suggestion::work::Went::Well,
            };
            card.work.steps = vec![step.clone(), step];
            view.suggestion = Some(card);
            view.settle(ctx).unwrap()
        });
        assert_eq!(turn, 7);
        pane.read(app, |view, _| {
            assert!(view.suggestion.is_none() && view.suggestion_at_hand().is_some());
        });
        std::thread::sleep(std::time::Duration::from_millis(3));
        run(app, "two");
        for _ in 0..3 {
            drawn(app, window, pane);
        }
        let heights = |app: &mut App| {
            pane.update(app, |view, ctx| view.rebuild_height_index(ctx));
            pane.read(app, |view, _| {
                let entries = view.block_height_index.visible_entries(0.0, f32::INFINITY);
                let kinds = entries.iter().filter_map(|one| match one.entry {
                    BlockListEntry::Block { height_px, .. } => Some(("command", height_px)),
                    BlockListEntry::AgentBlock { height_px, .. } => Some(("agent", height_px)),
                    _ => None,
                });
                kinds.collect::<Vec<_>>()
            })
        };
        let before = heights(app);
        assert_eq!(before.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(), ["command", "agent", "command"]);
        pane.update(app, |view, ctx| {
            assert!(view.suggestion_at_hand().is_none(), "it is history now");
            view.act_on_suggestion(SuggestAct::Steps(0), ctx);
            assert!(view.agent_did.get(7).unwrap().card.opened.is_empty(), "its keys are off");
            view.act_on_block(7, SuggestAct::Steps(0), ctx);
            assert_eq!(view.agent_did.get(7).unwrap().card.opened, [0], "a click works at any time");
        });
        for _ in 0..3 {
            drawn(app, window, pane);
        }
        let after = heights(app);
        assert!(after[1].1 > before[1].1 + 5.0, "{before:?} {after:?}: the list makes room for the steps");
        assert_eq!(after[2], before[2]);
    });
}

/// The card of an agent that leads a team stays above the command line while
/// the team works, then takes its place; a new question takes the team along.
#[test]
fn the_card_of_a_team_at_work_stays_at_the_bottom() {
    use super::actions::SuggestAct;
    use crate::chat::workers::{sample, Crew, Standing};
    use crate::terminal::suggestion::offer::{Offer, What};
    use crate::terminal::suggestion::{Answer, Stage, Suggestion};
    with_pane(|app, _, pane| {
        let (chat, other) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let crew = |team: &str, running| Crew {
            team: team.into(),
            running,
            done: 0,
            total: 1,
            messages: 0,
            workers: vec![sample("t1", Standing::Working, 1, None)],
            asks: Vec::new(),
            over: None,
        };
        let hear = |app: &mut App, all: Vec<(uuid::Uuid, Crew)>| {
            let crews = all.into_iter().map(|(chat, crew)| (chat, vec![crew])).collect();
            pane.update(app, |view, ctx| view.show_crews(&crews, ctx));
        };
        pane.update(app, |view, ctx| {
            let offer = Offer { title: "They are at it".into(), text: "They are at it".into(), what: What::Words };
            let mut card = Suggestion::new(None, Stage::Ready);
            card.answer = Some(Answer { offer, changes: Vec::new(), hidden: 0 });
            (card.works, card.turn, card.work.at) = (true, 7, Some((chat, chat)));
            view.suggestion = Some(card);
            view.settle(ctx);
        });
        hear(app, vec![(other, crew("x", true))]);
        pane.read(app, |view, _| assert!(view.suggestion.is_none(), "another chat's team"));
        hear(app, vec![(chat, crew("a", true))]);
        pane.update(app, |view, _| {
            assert!(view.suggestion.as_ref().is_some_and(|card| card.leads()), "back to where it works");
            assert!(view.agent_did.is_empty());
            view.command_starts_beside_suggestion();
            assert!(view.suggestion.is_some(), "a command beside it changes nothing");
        });
        hear(app, vec![(chat, crew("a", false))]);
        pane.read(app, |view, _| assert!(view.suggestion.is_none() && view.agent_did.get(7).is_some(), "done"));
        // Put away by the person, it stays away.
        hear(app, vec![(chat, crew("a", false)), (other, crew("x", true))]);
        hear(app, vec![(chat, crew("b", true))]);
        pane.update(app, |view, ctx| {
            assert!(view.suggestion.is_some());
            view.act_on_suggestion(SuggestAct::Close, ctx);
            assert!(view.suggestion.is_none());
        });
        let mut now = crew("b", true);
        now.done = 1;
        hear(app, vec![(chat, now)]);
        pane.update(app, |view, _| {
            assert!(view.suggestion.is_none(), "hidden is hidden");
            let card = &view.agent_did.get(7).unwrap().card;
            assert_eq!(card.crews.iter().find(|crew| crew.team == "b").unwrap().done, 1, "it still says how far it is");
            let (crews, _) = view.agent_did.hand_on();
            assert_eq!(crews.iter().map(|crew| crew.team.as_str()).collect::<Vec<_>>(), ["b"]);
            assert!(!view.agent_did.get(7).unwrap().card.leads());
        });
    });
}

/// How tall the scrollbar's handle is, when there is one.
fn scroll_handle(app: &mut App, window: WindowId, pane: &ViewHandle<TerminalView>) -> Option<f32> {
    let mut height = None;
    with_scene(app, window, pane, |scene| {
        for rect in scene.layers().flat_map(|layer| layer.rects.iter()) {
            let (left, wide, tall) = (rect.bounds.min_x(), rect.bounds.width(), rect.bounds.height());
            // The track it runs in has no round ends.
            let round = rect.corner_radius != warpui::elements::CornerRadius::default();
            if round && left > SIZE.0 - 20.0 && (3.0..=16.0).contains(&wide) && tall >= 16.0 {
                height = Some(tall);
            }
        }
    });
    height
}

/// With all of it in view there is nothing to scroll, so no bar shows,
/// wherever the input stands; an agent's words are no exception.
#[test]
fn no_scrollbar_shows_when_everything_fits() {
    use crate::console::editor_settings::TerminalInputPosition;
    use crate::terminal::suggestion::{Stage, Suggestion};
    for position in TerminalInputPosition::ALL {
        with_pane(move |app, window, pane| {
            let settle = |app: &mut App| {
                for _ in 0..3 {
                    drawn(app, window, pane);
                    pane.update(app, |view, ctx| {
                        view.after_terminal_view_layout(Vector2F::new(SIZE.0, SIZE.1), ctx);
                        view.rebuild_height_index(ctx);
                        view.scroll_to_bottom();
                    });
                }
            };
            pane.update(app, |view, _| view.editor_settings.terminal.input_position = position);
            feed(app, pane, b"\x1b]7979;preexec;ls\x07one\r\ntwo\r\n\x1b]7979;precmd;0;/repo\x07");
            pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
            settle(app);
            assert_eq!(scroll_handle(app, window, pane), None, "{position:?}");
            pane.update(app, |view, _| {
                let mut card = Suggestion::new(None, Stage::Looking);
                (card.words, card.turn) = (Some("what is this?".into()), 7);
                card.work.say("## A shop\n\n- one\n- two", true);
                view.suggestion = Some(card);
            });
            settle(app);
            assert_eq!(scroll_handle(app, window, pane), None, "{position:?} with the agent");
            feed(app, pane, b"\x1b]7979;preexec;seq\x07");
            feed(app, pane, &b"line\r\n".repeat(80));
            feed(app, pane, b"\x1b]7979;precmd;0;/repo\x07");
            pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
            settle(app);
            assert!(scroll_handle(app, window, pane).is_some(), "{position:?}: there is more than fits");
        });
    }
}

/// An agent at work has its block at the end of the list, which grows with
/// its words; when it is done the block stays, in the same place.
#[test]
fn an_agent_at_work_writes_into_its_own_block() {
    use crate::terminal::model::block_height_tree::BlockListEntry;
    use crate::terminal::suggestion::offer::{Offer, What};
    use crate::terminal::suggestion::{Answer, Stage, Suggestion};
    with_pane(|app, window, pane| {
        let list = |app: &mut App| {
            for _ in 0..3 {
                drawn(app, window, pane);
                pane.update(app, |view, ctx| {
                    view.after_terminal_view_layout(Vector2F::new(SIZE.0, SIZE.1), ctx);
                    view.rebuild_height_index(ctx);
                });
            }
            pane.read(app, |view, _| {
                let entries = view.block_height_index.visible_entries(0.0, f32::INFINITY);
                let kinds = entries.iter().filter_map(|one| match one.entry {
                    BlockListEntry::Block { height_px, .. } => Some(("command", height_px)),
                    BlockListEntry::AgentBlock { height_px, .. } => Some(("agent", height_px)),
                    _ => None,
                });
                kinds.collect::<Vec<_>>()
            })
        };
        let kinds = |list: &[(&'static str, f32)]| list.iter().map(|(kind, _)| *kind).collect::<Vec<_>>();
        let run = |app: &mut App| {
            feed(app, pane, b"\x1b]7979;preexec;ls\x07out\r\n\x1b]7979;precmd;0;/repo\x07");
            pane.update(app, |view, ctx| {
                view.command_starts_beside_suggestion();
                view.handle_terminal_wakeup(ctx);
            });
            std::thread::sleep(std::time::Duration::from_millis(3));
        };
        run(app);
        pane.update(app, |view, _| {
            let mut card = Suggestion::new(None, Stage::Looking);
            (card.words, card.works, card.turn) = (Some("what is this?".into()), true, 7);
            view.suggestion = Some(card);
        });
        let begun = list(app);
        assert_eq!(kinds(&begun), ["command", "agent"], "it is there at once");
        pane.update(app, |view, _| {
            view.suggestion.as_mut().unwrap().work.say("# A shop\n\n- one\n- two\n- three", true);
        });
        let written = list(app);
        assert!(written[1].1 > begun[1].1 + 40.0, "{begun:?} {written:?}");
        run(app);
        assert_eq!(kinds(&list(app)), ["command", "command", "agent"], "what is run beside it goes above");
        pane.update(app, |view, ctx| {
            let card = view.suggestion.as_mut().unwrap();
            let offer = Offer { title: "A shop".into(), text: "# A shop".into(), what: What::Words };
            (card.answer, card.stage) = (Some(Answer { offer, changes: Vec::new(), hidden: 0 }), Stage::Ready);
            view.settle(ctx).unwrap();
        });
        let over = list(app);
        assert_eq!(kinds(&over), ["command", "command", "agent"], "one block, where it was");
        assert!((over[2].1 - written[1].1).abs() < 12.0, "{written:?} {over:?}: it doesn't jump");
        std::thread::sleep(std::time::Duration::from_millis(3));
        run(app);
        assert_eq!(kinds(&list(app)), ["command", "command", "agent", "command"]);
    });
}
