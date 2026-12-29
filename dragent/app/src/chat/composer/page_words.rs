//! A message about the page in the browser beside the chat goes with a
//! picture of that page, taken as it is sent.

use std::path::PathBuf;
use std::time::Duration;

use warpui::r#async::Timer;
use warpui::ViewContext;

use super::draft::Added;
use super::{ChatComposer, ComposerEvent};

/// The message goes without the picture when it takes longer.
const WAIT: Duration = Duration::from_secs(4);

/// How people speak of the page they have open. What they say in the
/// language of the app is added to these.
const WORDS: &str = "in the browser|browser panel|browser tab|open page|this page|look at the page|see the page|the page shows|the page looks|screenshot of the page|picture of the page";

/// Where the picture for the message being sent is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    None,
    /// Being taken, for a message sent with this `steer`. The number tells
    /// one wait from the next.
    Wanted(bool, u64),
    /// Taken, or there is none: the message goes now.
    Came,
}

fn about_page(text: &str) -> bool {
    let text = text.to_lowercase();
    let own = crate::i18n::translate(
        "chat.composer.page-words",
        "in the browser|browser panel|browser tab|open page|this page|look at the page|see the page|the page shows|the page looks|screenshot of the page|picture of the page",
    ).to_lowercase();
    let mut words = WORDS.split('|').chain(own.split('|')).map(str::trim);
    words.any(|word| !word.is_empty() && text.contains(word))
}

impl ChatComposer {
    /// `true` when `text` is about the page and goes once its picture came.
    pub(super) fn wait_for_page(&mut self, text: &str, steer: bool, ctx: &mut ViewContext<Self>) -> bool {
        match self.page {
            Page::Wanted(..) => return true,
            Page::Came => {
                self.page = Page::None;
                return false;
            }
            Page::None => {}
        }
        let wanted = !self.is_guest()
            && self.state.compact.is_none()
            && crate::settings::AppSettings::global().computer_use.page_with_message
            && !self.has_picture()
            && about_page(text);
        if !wanted {
            return false;
        }
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let wait = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.page = Page::Wanted(steer, wait);
        ctx.emit(ComposerEvent::PageWanted);
        ctx.spawn(Timer::after(WAIT), move |view, _, ctx| {
            if matches!(view.page, Page::Wanted(_, now) if now == wait) {
                view.page_came(None, ctx);
            }
        });
        true
    }

    /// The picture for the message that waits, or `None` when no page is
    /// open; the message goes.
    pub fn page_came(&mut self, picture: Option<PathBuf>, ctx: &mut ViewContext<Self>) {
        let Page::Wanted(steer, _) = self.page else {
            // Too late: the message has gone.
            if let Some(picture) = picture {
                crate::bg::detach(move || super::draft::delete_paste(&picture));
            }
            return;
        };
        if let Some(picture) = picture {
            self.attach_made(picture, ctx);
        }
        self.page = Page::Came;
        self.send(steer, ctx);
        // It may have been emptied meanwhile, and then nothing was sent.
        self.page = Page::None;
    }

    /// Attach a picture Dragent wrote for this message: it is deleted when
    /// the person takes it out.
    pub fn attach_made(&mut self, picture: PathBuf, ctx: &mut ViewContext<Self>) {
        if self.is_guest() || self.add_made(picture.clone()) != Added::New {
            crate::bg::detach(move || super::draft::delete_paste(&picture));
            return;
        }
        self.written(picture, Ok(()), ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_message_about_the_page_asks_for_its_picture() {
        assert!(about_page("Why is the button off on This Page?"));
        assert!(about_page("what do you see in the browser"));
        assert!(!about_page("Add a page for signing in"));
        assert!(!about_page("Fix the failing test"));
    }
}
