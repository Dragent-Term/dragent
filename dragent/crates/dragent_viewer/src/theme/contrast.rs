//! Quiet lines that must still show in every theme: the border of the small
//! outlined + buttons, and the track of the rail's rings. And the least
//! contrast the interface's text is drawn at, whatever a theme asks for.

use super::{blend, ensure_text_contrast, relative_luminance, with_alpha, ColorU, Theme};

/// Least contrast between a + button's border and what it sits on: clearly
/// there, still quieter than text.
const MIN_CONTRAST: f32 = 1.8;
/// The same for a ring's unfilled track, which sits beside its filled part.
const MIN_TRACK_CONTRAST: f32 = 1.45;

/// Least contrast of secondary text (descriptions, input hints) and of
/// coloured words on a card.
pub(super) const SECONDARY_TEXT_CONTRAST: f32 = 4.5;
/// Least contrast of the quietest text (disabled, timestamps) on a card:
/// faint, still legible.
pub(super) const QUIET_TEXT_CONTRAST: f32 = 3.0;

fn contrast(a: ColorU, b: ColorU) -> f32 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Theme {
    /// The theme's foreground at `alpha`, or as much more as it takes to
    /// reach `least` contrast on the theme's raised surfaces.
    pub(super) fn readable_ink(&self, alpha: f32, least: f32) -> ColorU {
        let beneath = self.surface_2();
        let ink = self.ink();
        let alpha = std::iter::successors(Some(alpha), |alpha| Some(alpha + 0.02))
            .take_while(|alpha| *alpha < 1.0)
            .find(|alpha| contrast(blend(beneath, ink, *alpha), beneath) >= least)
            .unwrap_or(1.0);
        with_alpha(self.foreground, alpha)
    }

    /// `hue` as the colour of a word: moved toward black or white only as
    /// far as it takes to show on the theme's raised surfaces.
    pub(super) fn readable_hue(&self, hue: ColorU) -> ColorU {
        ensure_text_contrast(hue, self.surface_2(), SECONDARY_TEXT_CONTRAST)
    }

    /// The accent as the colour of words and small icons on the theme's
    /// surfaces (text on an accent fill is [`Theme::accent_text`]).
    pub fn accent_ink(&self) -> ColorU {
        self.readable_hue(self.accent)
    }

    /// Border for an outlined button on the header or a sidebar. The shared
    /// `outline` is a fixed mix, which fades on the header band and on filled
    /// rows; this one takes as much ink as those need to show it.
    pub fn button_border(&self) -> ColorU {
        self.line_over(&self.button_surfaces(), MIN_CONTRAST)
    }

    /// Unfilled track of a usage ring; on its own, the whole ring of an
    /// account with no reading. Opaque: the ring is painted as overlapping
    /// dots, which would stack a translucent colour.
    pub fn app_rail_ring_track(&self) -> ColorU {
        self.line_over(&self.ring_surfaces(), MIN_TRACK_CONTRAST)
    }

    /// The faintest ink mix that reaches `least` contrast on every surface.
    fn line_over(&self, beneath: &[ColorU], least: f32) -> ColorU {
        (0..=20)
            .map(|step| blend(self.surface(), self.ink(), 0.10 + step as f32 * 0.03))
            .find(|line| {
                beneath
                    .iter()
                    .all(|surface| contrast(*line, *surface) >= least)
            })
            .unwrap_or_else(|| self.ink())
    }

    fn ring_surfaces(&self) -> [ColorU; 2] {
        [self.app_rail_tone(), self.sidebar_tone()]
    }

    fn button_surfaces(&self) -> [ColorU; 4] {
        [
            self.app_rail_tone(),
            self.sidebar_tone(),
            self.sidebar_row_hover(),
            self.surface(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_shows_in_every_theme() {
        for info in Theme::all_infos() {
            let theme = Theme::from_id(info.id);
            for surface in [theme.surface(), theme.surface_1(), theme.surface_2()] {
                let shown = |text: ColorU| {
                    let solid = ColorU::new(text.r, text.g, text.b, 255);
                    contrast(blend(surface, solid, text.a as f32 / 255.0), surface)
                };
                // A hair under the floors: colours are rounded to whole steps.
                for (name, text, least) in [
                    ("main", theme.main_text(), SECONDARY_TEXT_CONTRAST),
                    ("secondary", theme.sub_text(), SECONDARY_TEXT_CONTRAST),
                    ("disabled", theme.disabled_text(), QUIET_TEXT_CONTRAST),
                    ("accent", theme.accent_ink(), SECONDARY_TEXT_CONTRAST),
                    ("red", theme.ui_red(), SECONDARY_TEXT_CONTRAST),
                    ("green", theme.ui_green(), SECONDARY_TEXT_CONTRAST),
                    ("yellow", theme.ui_yellow(), SECONDARY_TEXT_CONTRAST),
                ] {
                    let ratio = shown(text);
                    assert!(ratio >= least - 0.1, "{} {name}: {ratio:.2}", info.id);
                }
            }
        }
    }

    #[test]
    fn ring_tracks_show_in_every_theme() {
        for info in Theme::all_infos() {
            let theme = Theme::from_id(info.id);
            let track = theme.app_rail_ring_track();
            for surface in theme.ring_surfaces() {
                let ratio = contrast(track, surface);
                assert!(ratio >= MIN_TRACK_CONTRAST, "{}: {ratio:.2}", info.id);
            }
        }
    }

    #[test]
    fn button_borders_show_in_every_theme() {
        for info in Theme::all_infos() {
            let theme = Theme::from_id(info.id);
            let border = theme.button_border();
            for surface in theme.button_surfaces() {
                let ratio = contrast(border, surface);
                assert!(ratio >= MIN_CONTRAST, "{}: {ratio:.2}", info.id);
            }
        }
    }
}
