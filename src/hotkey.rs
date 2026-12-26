//! Global hotkey labels, as shown in the settings and written to the config file.

use crate::win;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};

pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+D";

/// Hotkey label: the held modifiers followed by `key` ("Ctrl+Alt+D").
pub fn hotkey_label(m: &win::Modifiers, key: &str) -> String {
    let mut parts = Vec::new();
    for (held, name) in [
        (m.ctrl, "Ctrl"),
        (m.alt, "Alt"),
        (m.shift, "Shift"),
        (m.win, "Win"),
    ] {
        if held {
            parts.push(name);
        }
    }
    parts.push(key);
    parts.join("+")
}

/// "Ctrl+Alt+D" -> HotKey.
/// Also accepts the French labels ("Maj", "Espace") written by older versions.
pub fn parse_hotkey(s: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut code = None;
    for part in s.split('+').map(str::trim) {
        let modifier = match part.to_ascii_lowercase().as_str() {
            "ctrl" => Some(Modifiers::CONTROL),
            "alt" => Some(Modifiers::ALT),
            "maj" | "shift" => Some(Modifiers::SHIFT),
            "win" => Some(Modifiers::META),
            _ => None,
        };
        if let Some(m) = modifier {
            mods |= m;
            continue;
        }
        // A hotkey has a single key besides the modifiers.
        if code.is_some() {
            return None;
        }
        code = Some(match part.to_ascii_uppercase().as_str() {
            "ESPACE" | "SPACE" => Code::Space,
            "A" => Code::KeyA,
            "B" => Code::KeyB,
            "C" => Code::KeyC,
            "D" => Code::KeyD,
            "E" => Code::KeyE,
            "F" => Code::KeyF,
            "G" => Code::KeyG,
            "H" => Code::KeyH,
            "I" => Code::KeyI,
            "J" => Code::KeyJ,
            "K" => Code::KeyK,
            "L" => Code::KeyL,
            "M" => Code::KeyM,
            "N" => Code::KeyN,
            "O" => Code::KeyO,
            "P" => Code::KeyP,
            "Q" => Code::KeyQ,
            "R" => Code::KeyR,
            "S" => Code::KeyS,
            "T" => Code::KeyT,
            "U" => Code::KeyU,
            "V" => Code::KeyV,
            "W" => Code::KeyW,
            "X" => Code::KeyX,
            "Y" => Code::KeyY,
            "Z" => Code::KeyZ,
            "0" => Code::Digit0,
            "1" => Code::Digit1,
            "2" => Code::Digit2,
            "3" => Code::Digit3,
            "4" => Code::Digit4,
            "5" => Code::Digit5,
            "6" => Code::Digit6,
            "7" => Code::Digit7,
            "8" => Code::Digit8,
            "9" => Code::Digit9,
            "F1" => Code::F1,
            "F2" => Code::F2,
            "F3" => Code::F3,
            "F4" => Code::F4,
            "F5" => Code::F5,
            "F6" => Code::F6,
            "F7" => Code::F7,
            "F8" => Code::F8,
            "F9" => Code::F9,
            "F10" => Code::F10,
            "F11" => Code::F11,
            "F12" => Code::F12,
            _ => return None,
        });
    }
    let code = code?;
    let is_fkey = matches!(
        code,
        Code::F1
            | Code::F2
            | Code::F3
            | Code::F4
            | Code::F5
            | Code::F6
            | Code::F7
            | Code::F8
            | Code::F9
            | Code::F10
            | Code::F11
            | Code::F12
    );
    // A letter alone or with Shift only would type text: require Ctrl, Alt or Win.
    if !is_fkey && (mods - Modifiers::SHIFT).is_empty() {
        return None;
    }
    Some(HotKey::new(
        if mods.is_empty() { None } else { Some(mods) },
        code,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modifiers(ctrl: bool, alt: bool, shift: bool, win: bool) -> win::Modifiers {
        win::Modifiers {
            ctrl,
            alt,
            shift,
            win,
        }
    }

    #[test]
    fn the_default_hotkey_is_valid() {
        assert_eq!(
            parse_hotkey(DEFAULT_HOTKEY),
            Some(HotKey::new(
                Some(Modifiers::CONTROL | Modifiers::ALT),
                Code::KeyD
            ))
        );
    }

    #[test]
    fn labels_list_the_modifiers_in_order() {
        assert_eq!(
            hotkey_label(&modifiers(true, true, true, true), "D"),
            "Ctrl+Alt+Shift+Win+D"
        );
        assert_eq!(
            hotkey_label(&modifiers(false, false, false, false), "F5"),
            "F5"
        );
    }

    #[test]
    fn every_key_that_can_be_recorded_can_be_registered() {
        let keys = ('A'..='Z')
            .chain('0'..='9')
            .map(String::from)
            .chain((1..=12).map(|n| format!("F{n}")))
            .chain(["Space".to_string()]);
        let mut seen = Vec::new();
        for key in keys {
            let label = hotkey_label(&modifiers(true, false, false, false), &key);
            let hotkey = parse_hotkey(&label).unwrap_or_else(|| panic!("{label} is refused"));
            assert!(!seen.contains(&hotkey), "{label} is another hotkey too");
            seen.push(hotkey);
        }
    }

    #[test]
    fn keys_that_type_text_need_a_modifier() {
        assert!(parse_hotkey("D").is_none());
        assert!(parse_hotkey("Shift+D").is_none());
        assert!(parse_hotkey("Shift+Space").is_none());
        assert!(parse_hotkey("F5").is_some());
        assert!(parse_hotkey("Win+D").is_some());
    }

    #[test]
    fn french_labels_of_older_versions_still_work() {
        assert_eq!(
            parse_hotkey("Ctrl+Maj+Espace"),
            parse_hotkey("Ctrl+Shift+Space")
        );
        assert!(parse_hotkey("Ctrl+Maj+Espace").is_some());
    }

    #[test]
    fn incomplete_or_unknown_hotkeys_are_refused() {
        for label in ["", "Ctrl", "Ctrl+", "Ctrl+F13", "Ctrl+€"] {
            assert!(parse_hotkey(label).is_none(), "{label:?} is accepted");
        }
    }

    #[test]
    fn hotkeys_with_several_keys_are_refused() {
        for label in [
            "Ctrl+A+B",
            "Ctrl+Space+A",
            "A+Ctrl+Space",
            "F1+F2",
            "Ctrl+A+A",
        ] {
            assert!(parse_hotkey(label).is_none(), "{label:?} is accepted");
        }
    }
}
