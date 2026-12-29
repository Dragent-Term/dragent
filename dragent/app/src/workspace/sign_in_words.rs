//! What the person is told to do in a login that goes on in the terminal.

use crate::i18n::translate;

/// For the agent known as `provider` (its CLI key).
pub(super) fn instructions(provider: &str) -> String {
    match provider {
        "devin" => translate("workspace.sign_in_words.devin", "Pick your Devin or Windsurf login and go through the browser or enterprise sign-in screens."),
        "agy" => translate("workspace.sign_in_words.agy", "Go through Antigravity's sign-in steps. Your browser or the system keychain may ask you to allow access."),
        "droid" => translate("workspace.sign_in_words.droid", "Step through Droid's startup questions and its browser sign-in."),
        "opencode" | "kilo" | "mimo" | "cline" | "goose" => translate("workspace.sign_in_words.provider", "Select a model provider, then set it up with its sign-in or an API key."),
        "pi" | "omp" => translate("workspace.sign_in_words.pi", "Answer any startup questions, then open Sign-in options, pick a model provider and log in."),
        "gemini" | "qwen" | "codebuddy" => translate("workspace.sign_in_words.slash", "Answer any startup questions. If it doesn't ask how you want to sign in, open Sign-in options."),
        _ => translate("workspace.sign_in_words.steps", "Follow the steps in the terminal below. Some of them may open your browser."),
    }
}
