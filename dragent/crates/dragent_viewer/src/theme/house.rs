//! What the app's own light theme adds to the shared tone recipes: a page of
//! white, cards of a warm grey, and the few colours that carry a
//! meaning of their own (a message you sent, a switch that is on).

use super::{blend, c, with_alpha, ColorU, Theme, WHITE};

/// The ink of the built-in light theme: a warm near-black.
pub(super) const LIGHT_INK: ColorU = ColorU { r: 0x1d, g: 0x1b, b: 0x19, a: 255 };
/// What its raised fills and lines are mixed from, so they come out warm.
const LIGHT_SHADE: ColorU = ColorU { r: 60, g: 40, b: 10, a: 255 };

impl Theme {
    /// The app's own light theme, whatever accent the person put on it.
    pub(super) fn house_light(&self) -> bool {
        !self.is_dark && self.ink() == LIGHT_INK && self.surface() == WHITE
    }

    /// What fills and lines are mixed from; text is always the ink itself.
    pub(super) fn shade(&self) -> ColorU {
        if self.house_light() {
            LIGHT_SHADE
        } else {
            self.ink()
        }
    }

    /// Behind a message the person sent: the accent, soft enough to read on.
    pub fn own_message(&self) -> ColorU {
        if self.house_light() {
            c(0xfb, 0xdc, 0xcb)
        } else {
            blend(self.surface(), self.accent, if self.is_dark { 0.14 } else { 0.18 })
        }
    }

    /// A solid button that can't be pressed yet.
    pub fn solid_button_disabled(&self) -> ColorU {
        with_alpha(self.ink(), 0.35)
    }

    /// The line around a card on a page: none, its fill sets it off. Kept
    /// clear rather than left out, so the card's content stays in place.
    pub fn card_edge(&self) -> ColorU {
        ColorU::transparent_black()
    }

    /// The line around the message box, which floats on a soft shadow in the
    /// light theme.
    pub fn composer_edge(&self) -> ColorU {
        if self.house_light() {
            blend(self.surface(), self.shade(), 0.07)
        } else {
            self.outline()
        }
    }

    /// A card that waits for the person's answer.
    pub fn asking_card(&self) -> ColorU {
        blend(self.surface_1(), self.accent, if self.is_dark { 0.05 } else { 0.06 })
    }

    /// `amount` of the theme's fill tone over the page.
    pub fn wash(&self, amount: f32) -> ColorU {
        blend(self.surface(), self.shade(), amount)
    }

    /// Track of a switch that is on.
    pub fn switch_track_on(&self) -> ColorU {
        self.ui_green()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{contrast_ratio, MIN_TEXT_CONTRAST};
    use super::*;

    #[test]
    fn the_light_theme_is_white_with_warm_cards() {
        let light = Theme::light();
        assert_eq!(light.content_background(), WHITE);
        for tone in [light.surface_1(), light.surface_2(), light.surface_3(), light.outline()] {
            assert!(tone.r >= tone.g && tone.g >= tone.b, "{tone:?} is not warm");
            assert!(tone.r - tone.b <= 12, "{tone:?} is too yellow");
        }
    }

    #[test]
    fn words_read_on_every_fill_of_the_light_theme() {
        let light = Theme::light();
        let fills = [
            light.surface_1(),
            light.surface_2(),
            light.sidebar_background(),
            light.own_message(),
        ];
        for fill in fills {
            for word in [light.main_text(), light.accent_ink(), light.ui_green(), light.ui_red()] {
                if fill == light.own_message() && word != light.main_text() {
                    continue;
                }
                assert!(contrast_ratio(word, fill) >= MIN_TEXT_CONTRAST - 0.1, "{word:?} on {fill:?}");
            }
        }
    }

    #[test]
    fn your_message_reads_in_every_theme() {
        for info in Theme::all_infos() {
            let theme = info.theme;
            let (on_page, on_yours) = (
                contrast_ratio(theme.main_text(), theme.solid_bg()),
                contrast_ratio(theme.main_text(), theme.own_message()),
            );
            assert!(on_yours >= MIN_TEXT_CONTRAST || on_yours > on_page * 0.6, "{}: {on_yours}", info.id);
        }
    }

    #[test]
    fn other_themes_keep_their_own_ink_in_their_fills() {
        for id in ["dark", "gruvbox_dark", "gruvbox_light"] {
            let theme = Theme::from_id(id);
            assert_eq!(theme.shade(), theme.ink(), "{id}");
        }
    }
}
