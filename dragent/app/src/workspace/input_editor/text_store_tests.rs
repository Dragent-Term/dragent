//! The editor on its shared text: undo, big files, and what a key may cost.

use std::path::Path;

use warpui::elements::{Element, Empty};
use warpui::fonts::FamilyId;
use warpui::keymap::Keystroke;
use warpui::platform::WindowStyle;
use warpui::{App, AppContext, Entity, TypedActionView, View, ViewContext, ViewHandle};

use super::{InputEditor, InputEditorAction, InputMode};
use crate::theme::Theme;

struct Host(ViewHandle<InputEditor>);
impl Entity for Host {
    type Event = ();
}
impl View for Host {
    fn ui_name() -> &'static str {
        "TraceHost"
    }
    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        Empty::new().finish()
    }
}
impl TypedActionView for Host {
    type Action = ();
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

fn key(name: &str) -> Keystroke {
    let mut parts: Vec<&str> = name.split('+').collect();
    let last = parts.pop().unwrap();
    Keystroke {
        ctrl: parts.contains(&"ctrl"),
        alt: parts.contains(&"alt"),
        shift: parts.contains(&"shift"),
        cmd: parts.contains(&"cmd"),
        meta: false,
        key: last.to_string(),
        caps_lock: false,
    }
}

const KEYS: [&str; 24] = [
    "a",
    "é",
    "日",
    "space",
    "{",
    ")",
    "\"",
    "🙂",
    "shift+q",
    "enter",
    "enter",
    "backspace",
    "delete",
    "alt+backspace",
    "tab",
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "shift+left",
    "shift+down",
    "alt+right",
];

fn source_editor(app: &mut App, text: &str) -> ViewHandle<InputEditor> {
    let (_, host) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
        Host(ctx.add_typed_action_view(|ctx| {
            let white = warpui::color::ColorU::white();
            let mode = InputMode::MultiLine {
                key: "text_store".into(),
                max_height: 400,
            };
            InputEditor::new(
                "",
                FamilyId(0),
                13.0,
                white,
                white,
                white,
                Theme::dark(),
                mode,
                ctx.focus_handle(),
            )
        }))
    });
    let editor = host.read(app, |host, _| host.0.clone());
    host.update(app, |_, ctx| ctx.focus(&editor));
    editor.update(app, |editor, ctx| {
        editor.set_document_path(Some(Path::new("a.rs")), ctx);
        editor.set_text(text, ctx);
    });
    editor
}

fn press(app: &mut App, editor: &ViewHandle<InputEditor>, name: &str) {
    editor.update(app, |editor, ctx| {
        editor.handle_action(&InputEditorAction::KeyDown(key(name)), ctx)
    });
}

fn text(app: &App, editor: &ViewHandle<InputEditor>) -> String {
    editor.read(app, |editor, _| editor.get_text().to_string())
}

#[test]
fn undo_goes_all_the_way_back_and_redo_all_the_way_forward() {
    App::test((), |mut app| async move {
        for seed in 1..=6 {
            let start = "fn añadir() {\r\n    call(1);\n}\n".repeat(3);
            let editor = source_editor(&mut app, &start);
            let mut dice = Dice(seed * 0x9E37_79B9 + 7);
            for _ in 0..200 {
                press(&mut app, &editor, KEYS[dice.roll(KEYS.len())]);
            }
            let end = text(&app, &editor);
            assert_ne!(end, start);
            let steps = editor.read(&app, |editor, _| editor.undo_stack.len());
            (0..steps).for_each(|_| press(&mut app, &editor, "cmd+z"));
            assert_eq!(text(&app, &editor), start);
            (0..steps).for_each(|_| press(&mut app, &editor, "cmd+shift+z"));
            assert_eq!(text(&app, &editor), end);
        }
    });
}

#[test]
fn a_document_only_to_be_read_takes_no_change() {
    App::test((), |mut app| async move {
        for start in ["one\ntwo\nthree\n".to_string(), "word word\n".repeat(200_000)] {
            let editor = source_editor(&mut app, &start);
            editor.update(&mut app, |editor, ctx| {
                editor.set_look_only(true, ctx);
                editor.set_cursor_char_index(5, ctx);
            });
            for name in KEYS.iter().copied().chain(["cmd+v", "cmd+a", "cmd+x", "alt+up", "shift+alt+down", "cmd+shift+k"]) {
                press(&mut app, &editor, name);
            }
            editor.update(&mut app, |editor, ctx| {
                editor.insert_text_at_cursor("x", ctx);
                editor.replace_char_ranges(&[0..1], "x", ctx);
                editor.replace_text_with_undo("x", 0, ctx);
                editor.handle_toggle_line_comment(ctx);
                editor.cut_selection(ctx);
            });
            assert!(text(&app, &editor) == start);
            press(&mut app, &editor, "cmd+a");
            assert!(editor.read(&app, |editor, _| editor.selected_text().is_some()), "it can still be selected");
            editor.update(&mut app, |editor, ctx| editor.set_look_only(false, ctx));
            press(&mut app, &editor, "x");
            assert!(text(&app, &editor) == "x");
        }
    });
}

/// A large file used to keep one step back for a whole run of typing.
#[test]
fn a_large_file_undoes_one_key_at_a_time() {
    App::test((), |mut app| async move {
        let start = "let x = 1;\n".repeat(21_000);
        let editor = source_editor(&mut app, &start);
        assert!(editor.read(&app, |editor, _| editor.document_capabilities.large_file));
        ["a", "b", "c"].map(|name| press(&mut app, &editor, name));
        press(&mut app, &editor, "cmd+z");
        assert_eq!(text(&app, &editor), format!("{start}ab"));
        press(&mut app, &editor, "cmd+z");
        assert_eq!(text(&app, &editor), format!("{start}a"));
    });
}

#[test]
fn enter_keeps_the_indent_in_a_large_file_with_accents() {
    App::test((), |mut app| async move {
        let start = format!("{}    añadir", "ñ\n".repeat(21_000));
        let editor = source_editor(&mut app, &start);
        press(&mut app, &editor, "enter");
        press(&mut app, &editor, "x");
        assert_eq!(text(&app, &editor), format!("{start}\n    x"));
    });
}

/// Joining the pieces costs as much as the file is long, so an edit leaves
/// that to whoever needs the whole text later.
#[test]
fn an_edit_never_joins_the_whole_text() {
    App::test((), |mut app| async move {
        let editor = source_editor(&mut app, &"let x = 1;\n".repeat(500));
        editor.update(&mut app, |editor, ctx| {
            for name in [
                "x",
                "(",
                "backspace",
                "left",
                "delete",
                "enter",
                "tab",
                "home",
                "end",
                "@",
                "cmd+z",
                "}",
                "alt+left",
                "alt+right",
                "alt+backspace",
            ] {
                editor.handle_keydown(&key(name), ctx);
                assert!(!editor.text().is_joined(), "{name} joined it");
                editor.render_command_canvas(ctx);
                assert!(!editor.text().is_joined(), "drawing after {name} joined it");
                // The next edit starts from a version nobody has read whole.
                editor.insert_char('y', ctx);
            }
            let commands: [fn(&mut InputEditor, &mut ViewContext<InputEditor>); 8] = [
                |editor, ctx| editor.handle_source_tab(true, ctx),
                |editor, ctx| editor.handle_toggle_line_comment(ctx),
                |editor, ctx| editor.handle_move_line(true, ctx),
                |editor, ctx| editor.handle_move_line(false, ctx),
                |editor, ctx| editor.handle_duplicate_line(true, ctx),
                |editor, ctx| editor.handle_delete_line(ctx),
                |editor, _| drop(editor.selection_to_copy()),
                |editor, _| drop(editor.word_range_at(editor.cursor)),
            ];
            for (number, command) in commands.into_iter().enumerate() {
                command(editor, ctx);
                assert!(!editor.text().is_joined(), "command {number} joined it");
                editor.insert_char('y', ctx);
            }
        });
    });
}

/// Drawing a long file lays out what is on screen, wherever that is.
#[test]
fn drawing_lays_out_a_screenful_and_not_the_file() {
    App::test((), |mut app| async move {
        let lines: String = (0..15_000).map(|n| format!("let x{n} = {n};\n")).collect();
        let editor = source_editor(&mut app, &lines);
        editor.update(&mut app, |editor, ctx| {
            for line in [0, 7_000, 14_990] {
                let at = editor.text().line_start(line);
                editor.navigate_to_char_range(at..at, ctx);
                editor.render_command_canvas(ctx);
            }
            assert!(!editor.text().is_joined());
            let laid_out = editor.line_layout_cache.borrow().len();
            assert!(laid_out < 100, "{laid_out} lines were laid out");
        });
    });
}

/// The comment that fits depends on the parsed file, and reading a long one
/// takes longer than a key may: the comment arrives once that is done.
#[test]
fn a_comment_in_a_long_file_waits_for_its_structure() {
    App::test((), |mut app| async move {
        let page = "export function A() {\n  return <div>\n    hello\n  </div>;\n}\n";
        let start = page.repeat(3_000);
        let editor = source_editor(&mut app, &start);
        let line = 5 * 1_500 + 2;
        editor.update(&mut app, |editor, ctx| {
            editor.set_document_path(Some(Path::new("a.tsx")), ctx);
            let at = editor.text().line_range(line).end;
            editor.navigate_to_char_range(at..at, ctx);
            let asked = std::time::Instant::now();
            editor.handle_toggle_line_comment(ctx);
            assert!(asked.elapsed().as_millis() < 400);
        });
        until(&mut app, &editor, line, "    {/* hello */}").await;
        // Following an edit is quick, though not on a busy computer.
        editor.update(&mut app, |editor, ctx| {
            editor.handle_toggle_line_comment(ctx)
        });
        until(&mut app, &editor, line, "    hello").await;
    });
}

async fn until(app: &mut App, editor: &ViewHandle<InputEditor>, line: usize, wanted: &str) {
    for _ in 0..600 {
        let now = editor.read(app, |editor, _| editor.text().line(line).into_owned());
        if now == wanted {
            return;
        }
        warpui::r#async::Timer::after(std::time::Duration::from_millis(50)).await;
    }
    panic!("line {line} never became {wanted:?}");
}
