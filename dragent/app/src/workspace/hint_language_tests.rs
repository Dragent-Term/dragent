//! Opens the real workspace in one language and switches to another: no input
//! may keep its hint in the first one.

use warpui::App;

use super::input_editor::InputEditor;

#[test]
fn no_input_keeps_its_hint_in_the_old_language() {
    super::pane_focus_tests::run_isolated(
        "workspace::hint_language_tests::isolated_language_change",
        "the workspace never opened",
    );
}

fn chinese(text: &str) -> bool {
    text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

#[test]
#[ignore = "launched by no_input_keeps_its_hint_in_the_old_language in a private DRAGENT_HOME"]
fn isolated_language_change() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        crate::i18n::set_main_ui_language("zh-CN");
        let (window, _workspace, _terminal) = super::dock_fit_tests::open_workspace(&mut app);
        let hints = |app: &App| -> Vec<String> {
            // In the order they were made.
            let editors = app.views_of_type::<InputEditor>(window).unwrap_or_default();
            app.read(|ctx| {
                editors
                    .iter()
                    .map(|editor| editor.as_ref(ctx).placeholder_text())
                    .collect()
            })
        };
        let before = hints(&app);
        let translated = before.iter().filter(|hint| chinese(hint)).count();
        assert!(translated > 30, "only {translated} hints in Chinese: {before:?}");

        crate::i18n::set_main_ui_language("en");
        let kept: Vec<_> = hints(&app).into_iter().filter(|h| chinese(h)).collect();
        assert!(kept.is_empty(), "still in Chinese: {kept:?}");

        crate::i18n::set_main_ui_language("zh-CN");
        assert_eq!(hints(&app), before);
    });
}

#[test]
fn no_input_keeps_the_old_themes_colours() {
    super::pane_focus_tests::run_isolated(
        "workspace::hint_language_tests::isolated_theme_change",
        "the workspace never opened",
    );
}

#[test]
#[ignore = "launched by no_input_keeps_the_old_themes_colours in a private DRAGENT_HOME"]
fn isolated_theme_change() {
    use crate::theme::Theme;
    use warpui::color::ColorU;

    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let (window, workspace, _terminal) = super::dock_fit_tests::open_workspace(&mut app);
        let light = |c: ColorU| u32::from(c.r) + u32::from(c.g) + u32::from(c.b) > 3 * 128;
        let wrong = |app: &App, dark: bool| -> Vec<String> {
            let editors = app.views_of_type::<InputEditor>(window).unwrap_or_default();
            assert!(editors.len() > 30, "only {} inputs", editors.len());
            app.read(|ctx| {
                editors
                    .iter()
                    .map(|editor| editor.as_ref(ctx))
                    .filter(|e| light(e.text_color) != dark || light(e.placeholder_color) != dark)
                    .map(|e| e.placeholder_text())
                    .collect()
            })
        };
        // As the window opens, a hint is as readable as after a theme change.
        app.read(|ctx| {
            for editor in app.views_of_type::<InputEditor>(window).unwrap_or_default() {
                let editor = editor.as_ref(ctx);
                assert!(
                    editor.placeholder_color.a >= editor.theme.sub_text().a,
                    "{:?} opens fainter than the theme's hints",
                    editor.placeholder_text()
                );
            }
        });
        for id in ["light", "dark", "gruvbox_light", "github_dark"] {
            let theme = Theme::from_id(id);
            workspace.update(&mut app, |view, ctx| view.apply_theme(theme, id, ctx));
            assert_eq!(wrong(&app, theme.is_dark), Vec::<String>::new(), "{id}");
        }
        // Settings on its own finds every field it made.
        let settings = workspace.read(&app, |view, _| view.settings_view.clone());
        let fields = |app: &App, dark: bool| {
            app.read(|ctx| {
                let fields = ctx.child_views_of_type::<InputEditor>(window, settings.id());
                assert!(fields.len() > 20, "only {} fields", fields.len());
                fields.iter().filter(|f| light(f.as_ref(ctx).text_color) != dark).count()
            })
        };
        for (id, dark) in [("light", false), ("dark", true)] {
            settings.update(&mut app, |view, ctx| view.follow_theme(id, ctx));
            assert_eq!(fields(&app, dark), 0, "{id}");
        }
    });
}
