//! Kitty keyboard protocol (`CSI u`) encoding, per the public kitty
//! keyboard-protocol specification.
//!
//! The emulator tracks the application's progressive-enhancement flags
//! (disambiguate 1, event types 2, alternate keys 4, all-as-escape 8,
//! associated text 16); this module decides, per keystroke, whether the
//! event is sent as a `CSI u` / `CSI 1;mod letter` / `CSI n;mod ~` sequence
//! or left to the legacy encoder (`KittyOutcome::Legacy`). With no flags
//! set the caller never reaches this module, so legacy bytes are unchanged.
//!
//! Event types: the current UI path only delivers key-down events, so the
//! app always reports press (1). Auto-repeat arrives as further presses and
//! is indistinguishable from them without key-release events; the encoder
//! still accepts repeat/release so a future key-up-capable path (and the
//! tests) can report them when flag 2 is set.
//!
//! Lock modifiers (caps/num) follow the spec: they are not reported for
//! text-producing keys encoded only because of disambiguation, but are
//! reported for everything under report-all-as-escape (8) and for
//! non-text keys.

use dragent_terminal::TermMode;
use warpui::keymap::Keystroke;

use super::alt_input_policy::kitty_modifier_bits;

/// Key event type sub-field values from the kitty specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KittyEventType {
    #[default]
    Press,
    Repeat,
    Release,
}

impl KittyEventType {
    pub fn code(self) -> u8 {
        match self {
            KittyEventType::Press => 1,
            KittyEventType::Repeat => 2,
            KittyEventType::Release => 3,
        }
    }
}

/// Per-event data the keystroke alone does not carry. All fields default to
/// "unknown": the UI path supplies press/no-num-lock/no-hyper/no-alternate,
/// letting the encoder derive alternate keys and associated text from the
/// keystroke when the corresponding flags ask for them.
#[derive(Debug, Clone, Default)]
pub struct KittyKeyInfo {
    pub event_type: KittyEventType,
    pub num_lock: bool,
    pub hyper: bool,
    /// Shifted alternate key codepoint overriding the derived one.
    pub alternate_key: Option<u32>,
    /// Base-layout (PC-101) key codepoint.
    pub base_layout_key: Option<u32>,
    /// Associated text overriding the derived text character.
    pub associated_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KittyOutcome {
    Encoded(Vec<u8>),
    /// Not a kitty-encoded event: the legacy encoder decides the bytes.
    Legacy,
}

enum Class {
    Text {
        base: char,
        shifted: Option<char>,
        text: char,
    },
    /// Enter (13), Tab (9), Backspace (127), Escape (27).
    Special(u32),
    /// Arrows/home/end/F1/F2/F4/KP_BEGIN: `CSI 1;mod <letter>`.
    Letter(u8),
    /// Insert/delete/page keys/F3/F5–F12: `CSI n;mod ~`.
    Tilde(u16),
    /// F13–F35, keypad, media, lock and modifier keys: `CSI <pua>;mod u`.
    Functional(u32),
}

const FLAG_DISAMBIGUATE: u32 = 1;
const FLAG_EVENT_TYPES: u32 = 2;
const FLAG_ALTERNATE_KEYS: u32 = 4;
const FLAG_ALL_AS_ESCAPE: u32 = 8;
const FLAG_ASSOCIATED_TEXT: u32 = 16;

const LOCK_BITS: u32 = 64 | 128;
/// Modifiers other than shift (alt/ctrl/super/hyper/meta): the ones that
/// make a text key's legacy bytes ambiguous or unencodable.
const NON_SHIFT_BITS: u32 = 2 | 4 | 8 | 16 | 32;

pub fn encode(keystroke: &Keystroke, mode: TermMode, info: &KittyKeyInfo) -> KittyOutcome {
    let flags = mode.kitty_keyboard_flags() as u32;
    if flags == 0 {
        return KittyOutcome::Legacy;
    }
    let disambiguate = flags & FLAG_DISAMBIGUATE != 0;
    let report_events = flags & FLAG_EVENT_TYPES != 0;
    let alternate = flags & FLAG_ALTERNATE_KEYS != 0;
    let all_as_escape = flags & FLAG_ALL_AS_ESCAPE != 0;
    let associated_text = flags & FLAG_ASSOCIATED_TEXT != 0;

    let bits = kitty_modifier_bits(keystroke, info.num_lock, info.hyper);
    let event_code = info.event_type.code();
    let non_press = event_code != 1;
    let event_field = if report_events || non_press {
        Some(event_code)
    } else {
        None
    };

    let Some(class) = classify(&keystroke.key, keystroke.shift) else {
        return KittyOutcome::Legacy;
    };

    match class {
        Class::Text {
            base,
            shifted,
            text,
        } => {
            let needs_csi_u = all_as_escape
                || non_press
                || (disambiguate && bits & NON_SHIFT_BITS != 0)
                || bits & (8 | 16 | 32) != 0;
            if !needs_csi_u {
                return KittyOutcome::Legacy;
            }
            // Lock modifiers are reported for text keys only under
            // report-all-as-escape.
            let report_bits = if all_as_escape {
                bits
            } else {
                bits & !LOCK_BITS
            };
            let shifted_code = if alternate && keystroke.shift {
                info.alternate_key.or_else(|| shifted.map(|c| c as u32))
            } else {
                None
            };
            let base_layout = if alternate {
                info.base_layout_key
            } else {
                None
            };
            let text_codes =
                if associated_text && all_as_escape && info.event_type == KittyEventType::Press {
                    associated_text_codes(info, text)
                } else {
                    None
                };
            KittyOutcome::Encoded(build_csi_u(
                base as u32,
                shifted_code,
                base_layout,
                report_bits,
                report_bits != 0,
                event_field,
                text_codes,
            ))
        }
        Class::Special(27) => {
            // Escape: disambiguated whenever any enhancement that would
            // make a bare ESC ambiguous is on.
            if !(all_as_escape || disambiguate || non_press) {
                return KittyOutcome::Legacy;
            }
            KittyOutcome::Encoded(build_csi_u(
                27,
                None,
                None,
                bits,
                bits != 0,
                event_field,
                None,
            ))
        }
        Class::Special(code) => {
            // Enter/Tab/Backspace keep their legacy bytes unmodified;
            // any modifier (or report-all, or a non-press event) needs
            // the encoding that can carry it, e.g. Shift+Enter.
            if !(all_as_escape || non_press || (disambiguate && bits & !LOCK_BITS != 0)) {
                return KittyOutcome::Legacy;
            }
            KittyOutcome::Encoded(build_csi_u(
                code,
                None,
                None,
                bits,
                bits != 0,
                event_field,
                None,
            ))
        }
        Class::Letter(letter) => {
            if !(disambiguate || all_as_escape || event_field.is_some()) {
                return KittyOutcome::Legacy;
            }
            KittyOutcome::Encoded(build_letter(letter, bits, event_field))
        }
        Class::Tilde(n) => {
            if !(disambiguate || all_as_escape || event_field.is_some()) {
                return KittyOutcome::Legacy;
            }
            KittyOutcome::Encoded(build_tilde(n, bits, event_field))
        }
        Class::Functional(code) => KittyOutcome::Encoded(build_csi_u(
            code,
            None,
            None,
            bits,
            bits != 0,
            event_field,
            None,
        )),
    }
}

fn build_csi_u(
    code: u32,
    shifted: Option<u32>,
    base_layout: Option<u32>,
    mod_bits: u32,
    include_mods: bool,
    event: Option<u8>,
    text_codes: Option<String>,
) -> Vec<u8> {
    let mut out = format!("\x1b[{code}");
    if let Some(s) = shifted {
        out += &format!(":{s}");
        if let Some(b) = base_layout {
            out += &format!(":{b}");
        }
    } else if let Some(b) = base_layout {
        out += &format!("::{b}");
    }
    // The modifiers field must be present when it carries anything, when
    // an event type follows it, or when associated text follows that.
    if include_mods || event.is_some() || text_codes.is_some() {
        out += &format!(";{}", mod_bits + 1);
        if let Some(e) = event {
            out += &format!(":{e}");
        }
    }
    if let Some(text) = text_codes {
        out += &format!(";{text}");
    }
    out.push('u');
    out.into_bytes()
}

fn build_letter(letter: u8, mod_bits: u32, event: Option<u8>) -> Vec<u8> {
    let mut out = String::from("\x1b[");
    if mod_bits != 0 || event.is_some() {
        out += &format!("1;{}", mod_bits + 1);
        if let Some(e) = event {
            out += &format!(":{e}");
        }
    }
    out.push(letter as char);
    out.into_bytes()
}

fn build_tilde(n: u16, mod_bits: u32, event: Option<u8>) -> Vec<u8> {
    let mut out = format!("\x1b[{n}");
    if mod_bits != 0 || event.is_some() {
        out += &format!(";{}", mod_bits + 1);
        if let Some(e) = event {
            out += &format!(":{e}");
        }
    }
    out.push('~');
    out.into_bytes()
}

/// Associated-text codepoints (colon-joined). Control codes are excluded:
/// the field is for text the key produced, and C0/C1/DEL never count.
fn associated_text_codes(info: &KittyKeyInfo, derived: char) -> Option<String> {
    let chars: Vec<char> = match &info.associated_text {
        Some(text) => text.chars().filter(|c| valid_text_char(*c)).collect(),
        None => {
            if valid_text_char(derived) {
                vec![derived]
            } else {
                Vec::new()
            }
        }
    };
    if chars.is_empty() {
        None
    } else {
        Some(
            chars
                .iter()
                .map(|c| (*c as u32).to_string())
                .collect::<Vec<_>>()
                .join(":"),
        )
    }
}

fn valid_text_char(c: char) -> bool {
    let cp = c as u32;
    cp >= 0x20 && !(0x7f..0xa0).contains(&cp)
}

fn classify(key: &str, shift: bool) -> Option<Class> {
    match key {
        "escape" => return Some(Class::Special(27)),
        "enter" => return Some(Class::Special(13)),
        "tab" => return Some(Class::Special(9)),
        "backspace" => return Some(Class::Special(127)),
        "space" => {
            return Some(Class::Text {
                base: ' ',
                shifted: None,
                text: ' ',
            })
        }
        "up" => return Some(Class::Letter(b'A')),
        "down" => return Some(Class::Letter(b'B')),
        "right" => return Some(Class::Letter(b'C')),
        "left" => return Some(Class::Letter(b'D')),
        "home" => return Some(Class::Letter(b'H')),
        "end" => return Some(Class::Letter(b'F')),
        "insert" => return Some(Class::Tilde(2)),
        "delete" => return Some(Class::Tilde(3)),
        "pageup" => return Some(Class::Tilde(5)),
        "pagedown" => return Some(Class::Tilde(6)),
        "f1" => return Some(Class::Letter(b'P')),
        "f2" => return Some(Class::Letter(b'Q')),
        "f3" => return Some(Class::Tilde(13)),
        "f4" => return Some(Class::Letter(b'S')),
        "f5" => return Some(Class::Tilde(15)),
        "f6" => return Some(Class::Tilde(17)),
        "f7" => return Some(Class::Tilde(18)),
        "f8" => return Some(Class::Tilde(19)),
        "f9" => return Some(Class::Tilde(20)),
        "f10" => return Some(Class::Tilde(21)),
        "f11" => return Some(Class::Tilde(23)),
        "f12" => return Some(Class::Tilde(24)),
        "capslock" | "caps_lock" => return Some(Class::Functional(57358)),
        "scrolllock" | "scroll_lock" => return Some(Class::Functional(57359)),
        "numlock" | "num_lock" => return Some(Class::Functional(57360)),
        "printscreen" | "print_screen" => return Some(Class::Functional(57361)),
        "pause" => return Some(Class::Functional(57362)),
        "menu" => return Some(Class::Functional(57363)),
        "left_shift" => return Some(Class::Functional(57441)),
        "left_control" => return Some(Class::Functional(57442)),
        "left_alt" => return Some(Class::Functional(57443)),
        "left_super" => return Some(Class::Functional(57444)),
        "left_hyper" => return Some(Class::Functional(57445)),
        "left_meta" => return Some(Class::Functional(57446)),
        "right_shift" => return Some(Class::Functional(57447)),
        "right_control" => return Some(Class::Functional(57448)),
        "right_alt" => return Some(Class::Functional(57449)),
        "right_super" => return Some(Class::Functional(57450)),
        "right_hyper" => return Some(Class::Functional(57451)),
        "right_meta" => return Some(Class::Functional(57452)),
        "kp_begin" => return Some(Class::Letter(b'E')),
        "kp_decimal" | "kpdecimal" | "kp_point" | "kp_period" => {
            return Some(Class::Functional(57409))
        }
        "kp_divide" => return Some(Class::Functional(57410)),
        "kp_multiply" => return Some(Class::Functional(57411)),
        "kp_subtract" => return Some(Class::Functional(57412)),
        "kp_add" => return Some(Class::Functional(57413)),
        "kp_enter" => return Some(Class::Functional(57414)),
        "kp_equal" => return Some(Class::Functional(57415)),
        "kp_separator" => return Some(Class::Functional(57416)),
        "kp_left" => return Some(Class::Functional(57417)),
        "kp_right" => return Some(Class::Functional(57418)),
        "kp_up" => return Some(Class::Functional(57419)),
        "kp_down" => return Some(Class::Functional(57420)),
        "kp_pageup" => return Some(Class::Functional(57421)),
        "kp_pagedown" => return Some(Class::Functional(57422)),
        "kp_home" => return Some(Class::Functional(57423)),
        "kp_end" => return Some(Class::Functional(57424)),
        "kp_insert" => return Some(Class::Functional(57425)),
        "kp_delete" => return Some(Class::Functional(57426)),
        "media_play" => return Some(Class::Functional(57428)),
        "media_pause" => return Some(Class::Functional(57429)),
        "media_play_pause" => return Some(Class::Functional(57430)),
        "media_reverse" => return Some(Class::Functional(57431)),
        "media_stop" => return Some(Class::Functional(57432)),
        "media_fast_forward" => return Some(Class::Functional(57433)),
        "media_rewind" => return Some(Class::Functional(57434)),
        "media_track_next" => return Some(Class::Functional(57435)),
        "media_track_previous" => return Some(Class::Functional(57436)),
        "media_record" => return Some(Class::Functional(57437)),
        "lower_volume" | "volume_down" | "lowervolume" => return Some(Class::Functional(57438)),
        "raise_volume" | "volume_up" | "raisevolume" => return Some(Class::Functional(57439)),
        "mute_volume" | "mutevolume" | "mute" => return Some(Class::Functional(57440)),
        _ => {}
    }
    if let Some(rest) = key.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (13..=35).contains(&n) {
                return Some(Class::Functional(57376 + (n - 13)));
            }
        }
    }
    if let Some(rest) = key.strip_prefix("kp_") {
        if let Ok(n) = rest.parse::<u32>() {
            if n <= 9 {
                return Some(Class::Functional(57399 + n));
            }
        }
    }
    if key.chars().count() != 1 {
        return None;
    }
    let c = key.chars().next()?;
    let (base, shifted_key) = text_base_and_shifted(c, shift);
    let text = match shifted_key {
        Some(s) if shift => s,
        _ if shift && c.is_ascii_lowercase() => c.to_ascii_uppercase(),
        _ => c,
    };
    Some(Class::Text {
        base,
        shifted: shifted_key,
        text,
    })
}

/// The unshifted (base) character for a text key and its shifted form under
/// the US layout. Keystroke keys arriving from the platform are usually
/// already the shifted character when shift is held (`A`, `$`), sometimes
/// the unshifted one (`a`/`4` with shift set); handle both directions.
fn text_base_and_shifted(c: char, shift: bool) -> (char, Option<char>) {
    if c.is_ascii_uppercase() {
        return (c.to_ascii_lowercase(), Some(c));
    }
    if shift {
        if let Some(base) = unshifted_char(c) {
            return (base, Some(c));
        }
        if let Some(shifted) = shifted_char(c) {
            return (c, Some(shifted));
        }
    }
    if c.is_ascii_lowercase() {
        return (c, Some(c.to_ascii_uppercase()));
    }
    (c, shifted_char(c))
}

fn shifted_char(c: char) -> Option<char> {
    Some(match c {
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        '`' => '~',
        _ => return None,
    })
}

fn unshifted_char(c: char) -> Option<char> {
    Some(match c {
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '+' => '=',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        ':' => ';',
        '"' => '\'',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        '~' => '`',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(key: &str) -> Keystroke {
        Keystroke {
            caps_lock: false,
            key: key.to_string(),
            ctrl: false,
            alt: false,
            shift: false,
            cmd: false,
            meta: false,
        }
    }

    fn mode_with_flags(flags: u8) -> TermMode {
        let mut mode = TermMode::DEFAULT;
        if flags & 1 != 0 {
            mode.insert(TermMode::KEYBOARD_DISAMBIGUATE_ESCAPE);
        }
        if flags & 2 != 0 {
            mode.insert(TermMode::KEYBOARD_REPORT_EVENT_TYPES);
        }
        if flags & 4 != 0 {
            mode.insert(TermMode::KEYBOARD_REPORT_ALTERNATE_KEYS);
        }
        if flags & 8 != 0 {
            mode.insert(TermMode::KEYBOARD_REPORT_ALL_AS_ESCAPE);
        }
        if flags & 16 != 0 {
            mode.insert(TermMode::KEYBOARD_REPORT_ASSOCIATED_TEXT);
        }
        if flags != 0 {
            mode.insert(TermMode::KITTY_KEYBOARD);
        }
        mode
    }

    fn encoded(keystroke: &Keystroke, flags: u8, info: &KittyKeyInfo) -> Option<Vec<u8>> {
        match encode(keystroke, mode_with_flags(flags), info) {
            KittyOutcome::Encoded(bytes) => Some(bytes),
            KittyOutcome::Legacy => None,
        }
    }

    fn press(keystroke: &Keystroke, flags: u8) -> Option<Vec<u8>> {
        encoded(keystroke, flags, &KittyKeyInfo::default())
    }

    #[test]
    fn flag1_disambiguates_escape_and_modified_text_keys() {
        // Plain Escape and the ambiguous ctrl/alt combinations become CSI u;
        // plain and shift-only text keys stay legacy text.
        assert_eq!(press(&ks("escape"), 1), Some(b"\x1b[27u".to_vec()));
        let mut k = ks("c");
        k.ctrl = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[99;5u".to_vec()));
        let mut k = ks("a");
        k.alt = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[97;3u".to_vec()));
        let mut k = ks("a");
        k.ctrl = true;
        k.alt = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[97;7u".to_vec()));
        let mut k = ks("a");
        k.shift = true;
        k.alt = true;
        k.key = "A".to_string();
        assert_eq!(press(&k, 1), Some(b"\x1b[97;4u".to_vec()));
        assert_eq!(press(&ks("a"), 1), None);
        let mut k = ks("A");
        k.shift = true;
        assert_eq!(press(&k, 1), None);
        // Ctrl+Shift is disambiguated by the ctrl bit (spec: 105;6 for i).
        let mut k = ks("I");
        k.ctrl = true;
        k.shift = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[105;6u".to_vec()));
    }

    #[test]
    fn flag1_keeps_plain_enter_tab_backspace_but_encodes_modified() {
        assert_eq!(press(&ks("enter"), 1), None);
        assert_eq!(press(&ks("tab"), 1), None);
        assert_eq!(press(&ks("backspace"), 1), None);
        let mut k = ks("enter");
        k.shift = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[13;2u".to_vec()));
        let mut k = ks("enter");
        k.ctrl = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[13;5u".to_vec()));
        let mut k = ks("tab");
        k.shift = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[9;2u".to_vec()));
        let mut k = ks("tab");
        k.ctrl = true;
        k.shift = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[9;6u".to_vec()));
        let mut k = ks("backspace");
        k.ctrl = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[127;5u".to_vec()));
    }

    #[test]
    fn flag8_reports_all_keys_as_escape_codes() {
        assert_eq!(press(&ks("a"), 8), Some(b"\x1b[97u".to_vec()));
        assert_eq!(press(&ks("enter"), 8), Some(b"\x1b[13u".to_vec()));
        assert_eq!(press(&ks("tab"), 8), Some(b"\x1b[9u".to_vec()));
        assert_eq!(press(&ks("backspace"), 8), Some(b"\x1b[127u".to_vec()));
        assert_eq!(press(&ks("space"), 8), Some(b"\x1b[32u".to_vec()));
        let mut k = ks("A");
        k.shift = true;
        assert_eq!(press(&k, 8), Some(b"\x1b[97;2u".to_vec()));
    }

    #[test]
    fn associated_text_only_with_flags_8_and_16() {
        let mut k = ks("A");
        k.shift = true;
        assert_eq!(press(&k, 8 | 16), Some(b"\x1b[97;2;65u".to_vec()));
        assert_eq!(press(&ks("a"), 8 | 16), Some(b"\x1b[97;1;97u".to_vec()));
        // 16 without 8 is undefined by the spec: text stays plain text.
        assert_eq!(press(&ks("a"), 16), None);
        // Enter produces no associated text (control code).
        assert_eq!(press(&ks("enter"), 8 | 16), Some(b"\x1b[13u".to_vec()));
        // An explicit multi-codepoint text report.
        let info = KittyKeyInfo {
            associated_text: Some("é".to_string()),
            ..Default::default()
        };
        assert_eq!(
            encoded(&ks("a"), 8 | 16, &info),
            Some(b"\x1b[97;1;233u".to_vec())
        );
    }

    #[test]
    fn flag4_reports_shifted_alternate_key() {
        let mut k = ks("A");
        k.shift = true;
        k.ctrl = true;
        assert_eq!(press(&k, 1 | 4), Some(b"\x1b[97:65;6u".to_vec()));
        let mut k = ks("$");
        k.shift = true;
        assert_eq!(press(&k, 8 | 4), Some(b"\x1b[52:36;2u".to_vec()));
        // Without shift there is no shifted alternate to report.
        assert_eq!(press(&ks("a"), 8 | 4), Some(b"\x1b[97u".to_vec()));
        // Alternate keys only ride on events already encoded as escapes.
        assert_eq!(press(&ks("a"), 4), None);
    }

    #[test]
    fn flag2_reports_event_types() {
        let mut k = ks("a");
        k.ctrl = true;
        assert_eq!(press(&k, 1 | 2), Some(b"\x1b[97;5:1u".to_vec()));
        let repeat = KittyKeyInfo {
            event_type: KittyEventType::Repeat,
            ..Default::default()
        };
        assert_eq!(encoded(&k, 1 | 2, &repeat), Some(b"\x1b[97;5:2u".to_vec()));
        let release = KittyKeyInfo {
            event_type: KittyEventType::Release,
            ..Default::default()
        };
        assert_eq!(encoded(&k, 1 | 2, &release), Some(b"\x1b[97;5:3u".to_vec()));
        // Functional keys carry the event sub-field too.
        assert_eq!(press(&ks("up"), 1 | 2), Some(b"\x1b[1;1:1A".to_vec()));
        assert_eq!(
            encoded(&ks("up"), 2, &release),
            Some(b"\x1b[1;1:3A".to_vec())
        );
        assert_eq!(
            encoded(&ks("f5"), 2, &release),
            Some(b"\x1b[15;1:3~".to_vec())
        );
        // Flag 2 alone leaves text keys as plain text on press.
        assert_eq!(press(&ks("a"), 2), None);
    }

    #[test]
    fn super_hyper_meta_and_locks_encode_in_modifier_value() {
        // Cmd is super (8): value 9.
        let mut k = ks("a");
        k.cmd = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[97;9u".to_vec()));
        // Meta (32): value 33.
        let mut k = ks("a");
        k.meta = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[97;33u".to_vec()));
        // Hyper (16) via info, combined with ctrl (4): value 21.
        let mut k = ks("a");
        k.ctrl = true;
        let info = KittyKeyInfo {
            hyper: true,
            ..Default::default()
        };
        assert_eq!(encoded(&k, 1, &info), Some(b"\x1b[97;21u".to_vec()));
        // Caps lock (64) on a text key under flag 8: value 65.
        let mut k = ks("a");
        k.caps_lock = true;
        assert_eq!(press(&k, 8), Some(b"\x1b[97;65u".to_vec()));
        // Num lock (128) via info: value 129.
        let info = KittyKeyInfo {
            num_lock: true,
            ..Default::default()
        };
        assert_eq!(encoded(&ks("a"), 8, &info), Some(b"\x1b[97;129u".to_vec()));
        // Under flag 1 (no report-all) lock bits are not reported for text
        // keys: ctrl+caps+a encodes as plain ctrl+a.
        let mut k = ks("a");
        k.ctrl = true;
        k.caps_lock = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[97;5u".to_vec()));
    }

    #[test]
    fn functional_keys_use_letter_tilde_and_pua_forms() {
        // Letter forms drop the SS3/app-cursor form under kitty flags.
        assert_eq!(press(&ks("up"), 1), Some(b"\x1b[A".to_vec()));
        let mut k = ks("up");
        k.ctrl = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[1;5A".to_vec()));
        assert_eq!(press(&ks("f1"), 1), Some(b"\x1b[P".to_vec()));
        assert_eq!(press(&ks("f3"), 1), Some(b"\x1b[13~".to_vec()));
        assert_eq!(press(&ks("delete"), 1), Some(b"\x1b[3~".to_vec()));
        let mut k = ks("f5");
        k.ctrl = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[15;5~".to_vec()));
        // F13..F35 are PUA CSI u codes (F13 = 57376).
        assert_eq!(press(&ks("f13"), 1), Some(b"\x1b[57376u".to_vec()));
        assert_eq!(press(&ks("f35"), 1), Some(b"\x1b[57398u".to_vec()));
        let mut k = ks("f13");
        k.shift = true;
        assert_eq!(press(&k, 1), Some(b"\x1b[57376;2u".to_vec()));
        // Keypad and media keys where the platform supplies them.
        assert_eq!(press(&ks("kp_5"), 1), Some(b"\x1b[57404u".to_vec()));
        assert_eq!(press(&ks("kp_begin"), 1), Some(b"\x1b[E".to_vec()));
        assert_eq!(press(&ks("media_play"), 1), Some(b"\x1b[57428u".to_vec()));
        assert_eq!(press(&ks("menu"), 1), Some(b"\x1b[57363u".to_vec()));
        // With only the alternate-keys flag, legacy functional forms stand.
        assert_eq!(press(&ks("up"), 4), None);
    }

    #[test]
    fn no_flags_never_encodes() {
        let mut k = ks("a");
        k.ctrl = true;
        assert_eq!(press(&k, 0), None);
    }
}
