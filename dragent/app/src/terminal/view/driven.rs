//! What a test that drives the running app may do with a hand: type, press a
//! key, right-click, drop a file.

use warpui::event::KeyEventDetails;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::keymap::Keystroke;
use warpui::Event;

/// `type:words`, `key:cmd-s`, `right:x,y`, `drop:x,y,path`. Points are from
/// the window's top left.
pub(super) fn events(action: &str) -> Option<Vec<Event>> {
    let (what, rest) = action.split_once(':')?;
    match what {
        "type" => Some(rest.chars().map(typed).collect()),
        "key" => Some(vec![pressed(Keystroke::parse(rest).ok()?, String::new())]),
        "right" => {
            let (position, _) = point(rest)?;
            Some(vec![Event::RightMouseDown {
                position,
                cmd: false,
                shift: false,
                click_count: 1,
            }])
        }
        "drop" => {
            let (location, path) = point(rest)?;
            Some(vec![Event::DragAndDropFiles {
                paths: vec![path.to_string()],
                location,
            }])
        }
        _ => None,
    }
}

fn typed(letter: char) -> Event {
    let key = if letter == ' ' {
        "space".to_string()
    } else {
        letter.to_string()
    };
    let shift = letter.is_uppercase();
    pressed(
        Keystroke {
            key,
            shift,
            ..Default::default()
        },
        letter.to_string(),
    )
}

fn pressed(keystroke: Keystroke, chars: String) -> Event {
    Event::KeyDown {
        keystroke,
        chars,
        details: KeyEventDetails::default(),
        is_composing: false,
    }
}

fn point(text: &str) -> Option<(Vector2F, &str)> {
    let mut parts = text.splitn(3, ',');
    let x = parts.next()?.parse().ok()?;
    let y = parts.next()?.parse().ok()?;
    Some((vec2f(x, y), parts.next().unwrap_or("")))
}
