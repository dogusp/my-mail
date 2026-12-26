//! Passphrases that anybody tries first. Only these are looked for: nobody can measure how good one is.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The fewest characters beside what is easy to guess.
const BESIDE: usize = 12;
/// The shortest piece that counts as said before. Shorter ones come twice by chance.
const PIECE: usize = 4;
/// The shortest way along the keys, and how many characters may stand beside such ways.
const WAY: usize = 3;
const BESIDE_WAYS: usize = 3;
/// From this length on a name is looked for inside of words too. A shorter one is in many by chance.
const NAME: usize = 5;
/// The shortest name that is looked for.
const SHORT: usize = 3;
/// The fewest digits of a passphrase that has nothing else: with fewer, all of them can be tried on a file that somebody has, and
/// they are often a phone number or a date, which is found much sooner.
const DIGITS: usize = 20;
/// What stands between the digits of phone numbers, dates and cards, beside spaces.
const BETWEEN_DIGITS: &str = "+-./(),:_";
/// The rows of keyboards from above, each a little to the right of the one before: English, German, French and Turkish.
/// Alphabets are found by their numbers.
const KEYBOARDS: [[&str; 4]; 4] = [
    ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"],
    ["1234567890", "qwertzuiopü", "asdfghjklöä", "yxcvbnm"],
    ["1234567890", "azertyuiop", "qsdfghjklm", "wxcvbn"],
    ["1234567890", "qwertyuıopğü", "asdfghjklşi", "zxcvbnmöç"],
];
/// What most people take who take a word: the head of every published list of such passphrases, some of the same in other
/// languages, and what stands on the screen. Only with nothing but digits and signs around them, so a short list is enough:
/// more words make a passphrase good.
const COMMON: &str = "\
    password passwort passwd passphrase motdepasse contraseña contrasena senha parola sifre şifre wachtwoord hasło \
    welcome willkommen bienvenue hello hallo letmein login admin administrator root user guest test testing \
    changeme default secret geheim master access trustno iloveyou lovely love loveme teamo ichliebedich \
    princess prinzessin sunshine flower butterfly rainbow summer winter spring autumn sommer monday friday january \
    dragon monkey tiger eagle falcon phoenix panther shadow ninja samurai killer hunter ranger warrior \
    superman batman spiderman pokemon starwars matrix pikachu minecraft \
    football baseball basketball hockey soccer fussball liverpool chelsea arsenal barcelona \
    michael jordan jennifer jessica ashley daniel charlie thomas andrew michelle nicole \
    computer internet google samsung apple microsoft windows linux freedom whatever cheese chocolate cookie \
    pepper ginger banana orange summertime mustang ferrari mercedes harley corvette \
    qwerty qwertz azerty asdf zxcv family friends forever jesus blessed angel \
    mymail my mail email outlook encrypt encrypted encryption openpgp smime privatekey key backup mailbox";

/// Why a passphrase is easy to guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum Easy {
    /// The same characters again and again, or the same piece, with fewer than 12 others: `aaaaaaaaaaaa`, `tulip1tulip2`.
    #[error("it repeats the same characters")]
    Repeated,
    /// Nothing but plain runs: `123456789012`, `abcdefghijkl`, a way along the keys of a keyboard, `1q2w3e4r5t6y`.
    #[error("it is a plain run")]
    Run,
    /// A word that many use, or several, with nothing but a few digits or signs beside them: `password1234`.
    #[error("it is a word that many use")]
    Common,
    /// The address or the name of the key's owner, with fewer than 12 characters beside it.
    #[error("it is the owner's name or address")]
    Own,
    /// Digits alone, as in a phone number, and fewer than 20: `905 327 481 962`.
    #[error("it is only a number")]
    Number,
}

/// Looks whether a passphrase is easy to guess, for one that is **chosen**: what was chosen before still opens its key. An
/// empty one is not, as it is none. `names` are those of the key's owner, `Mara Vogel <mara@example.org>` or a part of that.
///
/// Every way to give a key a passphrase does this by itself; here it is for the field where one is typed.
///
/// # Errors
/// Why it is.
pub fn check(passphrase: &str, names: &[String]) -> Result<(), Easy> {
    let mut text = Zeroizing::new(Vec::with_capacity(3 * passphrase.len()));
    text.extend(passphrase.chars().flat_map(char::to_lowercase));
    if is_own(&text, names) {
        return Err(Easy::Own);
    }
    if is_common(&text) {
        return Err(Easy::Common);
    }
    if is_repeated(&text) {
        return Err(Easy::Repeated);
    }
    if is_run(&text) {
        return Err(Easy::Run);
    }
    if is_number(&text) {
        return Err(Easy::Number);
    }
    Ok(())
}

/// Whether it is digits and what people write between them, and too few.
fn is_number(text: &[char]) -> bool {
    let is_between = |one: char| one.is_whitespace() || BETWEEN_DIGITS.contains(one);
    let digits = text.iter().filter(|one| one.is_numeric()).count();
    (1..DIGITS).contains(&digits) && text.iter().all(|&one| one.is_numeric() || is_between(one))
}

fn is_repeated(text: &[char]) -> bool {
    let mut different = Zeroizing::new(Vec::with_capacity(3));
    for one in text {
        if !different.contains(one) {
            different.push(*one);
        }
        if different.len() == 3 {
            break;
        }
    }
    let is_of_two = (1..3).contains(&different.len()) && text.len() > different.len();
    // The whole is one piece, over and over; the last may break off.
    let comes_again = |length: usize| text[length..] == text[..text.len() - length];
    if is_of_two || (1..=text.len() / 2).any(comes_again) {
        return true;
    }
    // Whoever tries pieces twice has to guess only what was not there before.
    let (mut at, mut new) = (0, 0);
    while at < text.len() && new < BESIDE {
        let same = |from: usize| {
            let pairs = text[from..].iter().zip(&text[at..]);
            pairs.take_while(|(one, next)| one == next).count()
        };
        let again = (0..at).map(same).max().unwrap_or(0);
        if again >= PIECE {
            at += again;
        } else {
            at += 1;
            new += 1;
        }
    }
    at == text.len() && new < text.len() && new < BESIDE
}

fn is_run(text: &[char]) -> bool {
    let turns = |first: usize| {
        let mut half = Zeroizing::new(Vec::with_capacity(text.len()));
        half.extend(text.iter().skip(first).step_by(2));
        half
    };
    let is_by_turns = || beside_ways(&turns(0)) + beside_ways(&turns(1)) <= BESIDE_WAYS;
    // Less than this is not a way with something beside it, but something.
    text.len() > 2 * BESIDE_WAYS && (beside_ways(text) <= BESIDE_WAYS || is_by_turns())
        || (text.len() >= WAY && beside_ways(text) == 0)
}

/// How many characters are not on a way through the alphabet or along the keys.
fn beside_ways(text: &[char]) -> usize {
    let (mut at, mut beside) = (0, 0);
    while at < text.len() {
        let length = way(&text[at..]);
        if length < WAY {
            beside += 1;
            at += 1;
        } else {
            at += length;
        }
    }
    beside
}

/// How long the way at the beginning is. One character is always one.
fn way(text: &[char]) -> usize {
    let along = |is_next: &dyn Fn(char, char) -> bool| {
        let pairs = text.windows(2);
        pairs.take_while(|pair| is_next(pair[0], pair[1])).count() + 1
    };
    let is_after = |one: char, next: char| {
        one.is_alphanumeric()
            && next.is_alphanumeric()
            && u32::from(one).checked_add(1) == Some(next.into())
    };
    let up = along(&is_after);
    let down = along(&|one, next| is_after(next, one));
    let on = |keys: &[&str; 4]| along(&|one, next| are_neighbours(keys, one, next));
    let longest = KEYBOARDS.iter().map(on).max();
    up.max(down).max(longest.unwrap_or(0))
}

/// Whether two keys touch.
fn are_neighbours(keys: &[&str; 4], one: char, next: char) -> bool {
    let place = |wanted: char| {
        let mut rows = keys.iter().enumerate();
        rows.find_map(|(row, keys)| Some((row, keys.chars().position(|key| key == wanted)?)))
    };
    let (Some(one), Some(next)) = (place(one), place(next)) else {
        return false;
    };
    let (above, below) = if one.0 <= next.0 {
        (one, next)
    } else {
        (next, one)
    };
    match below.0 - above.0 {
        0 => above.1.abs_diff(below.1) == 1,
        1 => above.1 == below.1 || above.1 == below.1 + 1,
        _ => false,
    }
}

/// Whether nothing but digits and signs stands beside words that many use, and not many of these.
fn is_common(text: &[char]) -> bool {
    let words = COMMON.split_whitespace();
    let mut words: Vec<Vec<char>> = words.map(|word| word.chars().collect()).collect();
    words.sort_by_key(|word| std::cmp::Reverse(word.len()));
    let mut is_with_letters = false;
    let beside = beside_words(
        text,
        &words,
        |place, word| is_word(text.get(place), word),
        |other| is_with_letters |= other.is_alphabetic(),
    );
    beside.is_some_and(|beside| beside < BESIDE) && !is_with_letters
}

/// How many characters stand beside these words, the first that fits at each place. `None` if there is none of them.
fn beside_words(
    text: &[char],
    words: &[Vec<char>],
    is_there: impl Fn(Range<usize>, &[char]) -> bool,
    mut other: impl FnMut(char),
) -> Option<usize> {
    let (mut at, mut beside, mut is_any) = (0, 0, false);
    while at < text.len() {
        let mut words = words.iter();
        if let Some(word) = words.find(|word| is_there(at..at + word.len(), word)) {
            is_any = true;
            at += word.len();
        } else {
            other(text[at]);
            beside += 1;
            at += 1;
        }
    }
    is_any.then_some(beside)
}

/// Whether this is the word, also with the digits and signs that people put for letters.
fn is_word(text: Option<&[char]>, word: &[char]) -> bool {
    let is_letter = |(one, letter): (&char, &char)| {
        one == letter
            || matches!(
                (one, letter),
                ('0', 'o')
                    | ('1' | '!', 'i' | 'l')
                    | ('3', 'e')
                    | ('4' | '@', 'a')
                    | ('5' | '$', 's')
                    | ('7', 't')
            )
    };
    text.is_some_and(|text| text.iter().zip(word).all(is_letter))
}

fn is_own(text: &[char], names: &[String]) -> bool {
    let is_there = |place: Range<usize>, word: &[char]| stands(text, place, word);
    let beside = beside_words(text, &own_words(names), is_there, |_| ());
    beside.is_some_and(|beside| beside < BESIDE)
}

/// Whether a word is at this place: a short one only if it stands alone.
fn stands(text: &[char], place: Range<usize>, word: &[char]) -> bool {
    let is_letter = |at: Option<usize>| {
        at.and_then(|at| text.get(at))
            .is_some_and(|one| one.is_alphabetic())
    };
    is_word(text.get(place.clone()), word)
        && (word.len() >= NAME
            || !(is_letter(place.start.checked_sub(1)) || is_letter(Some(place.end))))
}

/// The addresses, what stands before the `@`, the names, and their words alone and together, the longest first.
fn own_words(names: &[String]) -> Vec<Vec<char>> {
    let mut found: Vec<Vec<char>> = Vec::new();
    for name in names {
        let parts = name.split(['<', '>', '"']).flat_map(|part| {
            let part = part.trim();
            [part, part.split_once('@').map_or(part, |(local, _)| local)]
        });
        for part in parts {
            let part: String = part.chars().flat_map(char::to_lowercase).collect();
            found.push(part.chars().collect());
            if part.contains('@') {
                continue;
            }
            let words = part.split(|one: char| !one.is_alphanumeric());
            let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
            found.push(words.concat().chars().collect());
            found.push(words.iter().rev().flat_map(|word| word.chars()).collect());
            found.extend(words.iter().map(|word| word.chars().collect()));
        }
    }
    found.retain(|word| word.len() >= SHORT);
    found.sort_by_key(|word| std::cmp::Reverse(word.len()));
    found
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn mara(passphrase: &str) -> Result<(), Easy> {
        check(passphrase, &["Mara Vogel <m.vogel@example.org>".to_owned()])
    }

    #[test]
    fn what_anybody_tries_first_is_easy() {
        for (easy, all) in [
            (
                Easy::Repeated,
                &[
                    "aaaaaaaaaaaa",
                    "AaAaaAAaaaaa",
                    "aabbabababba",
                    "abcabcabcabc",
                    "abcabcabcab",
                    // No piece of it comes twice, and there are only two characters.
                    "aaaabaabbababbbb",
                    "paul12paul12paul12",
                    "            ",
                    "çççççççççççç",
                    // A piece of any length, with a little beside it or from further back.
                    "MaraMaraMara12",
                    "tulip7tulip7",
                    "7-tulip-tulip-9",
                    "tulip12tulip34tulip",
                    "correct-horse-7correct-horse-7",
                    "aaaaaaaaaabc",
                    "ha1ha1ha1ha1x",
                ][..],
            ),
            (
                Easy::Run,
                &[
                    "123456789012",
                    "123456",
                    "qwert",
                    "abcdefghijkl",
                    "ABCDEFGHIJKL",
                    "zyxwvutsrqpo",
                    "987654321098",
                    "901234567890",
                    "210987654321",
                    "qwertyuiopas",
                    "asdfghjklzxcvbnm",
                    "qwertzuiopü",
                    "poiuytrewq",
                    "qwertyuıopğü",
                    "1234567890qwertyuiop",
                    "абвгдежзийкл",
                    // Across the rows, straight or by turns, and nearly nothing else.
                    "1q2w3e4r5t6y",
                    "1Q2W3E4R5T6Y!",
                    "1qaz2wsx3edc",
                    "zaq12wsxcde3",
                    "qweasdzxcrty",
                    "!!qwertyuiop1",
                    "yxcvfdsaqwer",
                    "a1b2c3d4e5f6",
                    "1a2s3d4f5g6h",
                ],
            ),
            (
                Easy::Common,
                &[
                    "password1234",
                    "Password-2024!",
                    "2024!password",
                    "P4ssw0rd2024!",
                    "p@$$w0rd12345",
                    "passwordmonkey",
                    "iloveyou2024!!",
                    "Passwort12345",
                    "my-mail-2026!",
                    "mymailmymail1",
                    "letmein.2026!",
                    "qwerty-2024-!",
                ],
            ),
            (
                Easy::Own,
                &[
                    "m.vogel@example.org",
                    "M.Vogel@Example.org2024!",
                    "maravogel1985",
                    "Mara Vogel 1985",
                    "VogelMara1985",
                    "vogelvogel99",
                    "mara-1985-x7",
                    "xxvogel12345678",
                    "M4r4V0g3l2024",
                ],
            ),
            (
                Easy::Number,
                &[
                    "905327481962",
                    "+90 532 748 19 62",
                    "(0532) 748-19.62",
                    "14/03/1985, 07:25",
                    "٩٠٥٣٢٧٤٨١٩٦٢",
                    // One digit less than what is enough.
                    "9053274819627405813",
                ],
            ),
        ] {
            for one in all {
                assert_eq!(mara(one), Err(easy), "{one}");
            }
        }
    }

    #[test]
    fn anything_else_is_not_judged() {
        for one in [
            "",
            "ab",
            "correct horse battery",
            "twelve or more characters",
            // Short names inside of other words, and a name with enough beside it.
            "tamarack-elk-7",
            "vogel tulip organ 1912",
            // A run, and more than that.
            "abcdefgh+tulip",
            "power-student-first",
            "example.org-tulip",
            // A word that many use, and others beside it.
            "passwordless-elk",
            "the-dragon-of-7",
            "summer-tulip-organ",
            "password 837465019283",
            // Digits alone, and enough of them; and a few with more than what stands in a number.
            "90532748196274058136",
            "9053 2748 1962 7405 8136",
            "905327481962 elk",
            "9053#2748!19",
            // Something comes twice, and there is enough besides.
            "banana-organ",
            "tulip organ, tulip and elk",
            "were-deer-in-a-tree",
        ] {
            assert_eq!(mara(one), Ok(()), "{one}");
        }
        assert_eq!(check("maravogel1985", &[]), Ok(()));
        assert_eq!(check("li-1985-tulip", &["Li <l@x.y>".into()]), Ok(()));
    }

    proptest! {
        #[test]
        fn nothing_breaks_it(text in "\\PC{0,40}", name in "\\PC{0,20}") {
            let _ = check(&text, &[name.clone(), format!("{name} <{text}>")]);
            let more = format!("{name}{text}{name}");
            let _ = check(&more, &[name]);
        }

        #[test]
        fn random_ones_pass(text in "[A-Za-z0-9_-]{43}") {
            prop_assert_eq!(mara(&text), Ok(()));
        }
    }
}
