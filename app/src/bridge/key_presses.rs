//! What a pressed key does in the calendar, among the contacts and on a rule (DESIGN §4.4 to §4.7): the core's table
//! (`my_mail_core::commands::PLACE_KEYS`) against the numbers Qt gives a press. Plain Rust, tested without Qt.

use my_mail_core::commands::{KeyPlace, Keyboard, place_keys};

const SHIFT: i32 = 0x0200_0000;
const CONTROL: i32 = 0x0400_0000;
const ALT: i32 = 0x0800_0000;
const META: i32 = 0x1000_0000;
/// The keys of the number block say so; they do the same, and the arrows of a Mac always say it.
const HELD: i32 = SHIFT | CONTROL | ALT | META;

const RETURN: i32 = 0x0100_0004;
const ENTER: i32 = 0x0100_0005;

/// Qt's number of a key as the table names it.
fn number(name: &str) -> Option<i32> {
    Some(match name {
        "Backspace" => 0x0100_0003,
        "Enter" => RETURN,
        "Delete" => 0x0100_0007,
        "Home" => 0x0100_0010,
        "Left" => 0x0100_0012,
        "Up" => 0x0100_0013,
        "Right" => 0x0100_0014,
        "Down" => 0x0100_0015,
        "PgUp" => 0x0100_0016,
        "PgDown" => 0x0100_0017,
        "F2" => 0x0100_0031,
        "Space" => 0x20,
        // Letters, digits and signs have the number of the sign.
        name => match name.as_bytes() {
            [sign] if sign.is_ascii_graphic() => i32::from(sign.to_ascii_uppercase()),
            _ => return None,
        },
    })
}

/// The key and what is held with it.
fn press(keys: &str) -> Option<(i32, i32)> {
    let (mut held, mut key) = (0, keys);
    // The key itself can be a plus.
    while let Some((modifier, rest)) = key.split_once('+').filter(|(_, rest)| !rest.is_empty()) {
        held |= match modifier {
            "Shift" => SHIFT,
            "Ctrl" => CONTROL,
            "Alt" => ALT,
            "Meta" => META,
            _ => return None,
        };
        key = rest;
    }
    Some((number(key)?, held))
}

/// What the key does in `place`; "" for none of its keys. What only a form hears is its form's.
pub(crate) fn action(place: &str, key: i32, modifiers: i32, keyboard: Keyboard) -> &'static str {
    let key = if key == ENTER { RETURN } else { key };
    let pressed = Some((key, modifiers & HELD));
    KeyPlace::named(place)
        .into_iter()
        .flat_map(place_keys)
        .filter(|one| !one.in_form)
        .find(|one| {
            one.keys_on(keyboard)
                .iter()
                .any(|keys| press(keys) == pressed)
        })
        .map_or("", |one| one.id)
}

#[cfg(test)]
mod tests {
    use my_mail_core::commands::{Keyboard::*, PLACE_KEYS};

    use super::*;

    const KEYPAD: i32 = 0x2000_0000;

    #[test]
    fn every_key_of_the_table_is_understood_and_does_its_thing() {
        for keyboard in [Linux, Windows, Mac] {
            for one in PLACE_KEYS {
                for keys in one.keys_on(keyboard) {
                    let (key, held) = press(keys).unwrap_or_else(|| panic!("{keys}"));
                    let does = action(one.place.id(), key, held, keyboard);
                    let wanted = if one.in_form { "" } else { one.id };
                    assert_eq!(does, wanted, "{keys} on {keyboard:?}");
                }
            }
        }
    }

    #[test]
    fn a_key_means_what_its_place_and_its_system_say() {
        let t = i32::from(b'T');
        assert_eq!(action("calendar", t, CONTROL, Linux), "today");
        assert_eq!(action("calendar", t, CONTROL | SHIFT, Linux), "");
        assert_eq!(action("calendar", t, CONTROL | SHIFT, Mac), "go-to-date");
        assert_eq!(action("contacts", t, CONTROL, Linux), "");
        assert_eq!(action("mail", t, CONTROL, Linux), "");
        assert_eq!(action("calendar", t, 0, Linux), "");
        let left = 0x0100_0012;
        assert_eq!(action("calendar", left, CONTROL, Linux), "earlier");
        // There it goes to another desktop, or to the start of a line.
        assert_eq!(action("calendar", left, CONTROL, Mac), "");
        assert_eq!(action("calendar", left, META, Mac), "");
        assert_eq!(
            action("calendar", left, CONTROL | ALT | KEYPAD, Mac),
            "earlier"
        );
        let backspace = 0x0100_0003;
        assert_eq!(action("rules", backspace, 0, Linux), "");
        assert_eq!(action("rules", backspace, 0, Mac), "delete");
        // The second Enter is that of the number block.
        assert_eq!(action("rules", ENTER, KEYPAD, Linux), "edit");
        assert_eq!(action("calendar", RETURN, CONTROL, Linux), "", "the form's");
        // On many keyboards plus is the equals sign with Shift.
        let equals = i32::from(b'=');
        for held in [CONTROL, CONTROL | SHIFT] {
            assert_eq!(action("calendar", equals, held, Linux), "taller");
        }
    }

    #[test]
    fn what_is_no_key_is_none() {
        for keys in ["", "Hyper+A", "Ctrl+", "Ctrl+Nonsense", "é"] {
            assert_eq!(press(keys), None, "{keys}");
        }
        assert_eq!(press("Ctrl++"), Some((i32::from(b'+'), CONTROL)));
        assert_eq!(press("+"), Some((i32::from(b'+'), 0)));
    }
}
