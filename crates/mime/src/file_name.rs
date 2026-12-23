//! The names of the files of one message, side by side in one folder.
//!
//! [`SafeFileName`] makes one name safe on every system. Two names of a message can still be the same to a
//! file system that does not tell `A` from `a`, as those of Windows and macOS.

use std::collections::HashMap;

use icu_normalizer::ComposingNormalizerBorrowed;
use my_mail_model::{MAX_FILE_NAME_LEN, SafeFileName};

/// Names under which files can be saved side by side in one folder, in the same order: where a name was
/// there before, in upper or lower case, it gets a number (`plan (2).pdf`). That the folder holds other
/// files already is for whoever saves to see.
#[must_use]
pub fn distinct_names<'a>(names: impl IntoIterator<Item = &'a SafeFileName>) -> Vec<SafeFileName> {
    // The names in use, each with the number the next one like it gets.
    let mut used: HashMap<String, u32> = HashMap::new();
    names
        .into_iter()
        .map(|name| {
            let first = key(name);
            let mut number = match used.get(&first) {
                None => {
                    used.insert(first, 2);
                    return name.clone();
                }
                Some(number) => *number,
            };
            loop {
                let next = numbered(name, number);
                number += 1;
                let own = key(&next);
                if !used.contains_key(&own) {
                    used.insert(own, 2);
                    used.insert(first, number);
                    return next;
                }
            }
        })
        .collect()
}

/// What two names have in common that a file system can take for the same.
fn key(name: &SafeFileName) -> String {
    let folded = name.as_str().to_uppercase().to_lowercase();
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(&folded)
        .into_owned()
}

fn numbered(name: &SafeFileName, number: u32) -> SafeFileName {
    let name_text = name.as_str();
    let extension = name.extension().map_or(0, |extension| extension.len() + 1);
    let (stem, extension) = name_text.split_at(name_text.len() - extension);
    let end = format!(" ({number}){extension}");
    let room = MAX_FILE_NAME_LEN.saturating_sub(end.len());
    let stem = &stem[..stem.floor_char_boundary(room)];
    SafeFileName::new(&format!("{stem}{end}"))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn distinct(names: &[&str]) -> Vec<String> {
        let names = names.iter().map(|name| SafeFileName::new(name));
        distinct_names(&names.collect::<Vec<_>>())
            .iter()
            .map(|name| name.as_str().to_owned())
            .collect()
    }

    #[test]
    fn two_files_do_not_have_one_name() {
        assert_eq!(
            distinct(&[
                "a.pdf",
                "A.PDF",
                "b",
                "a.pdf",
                "a (2).pdf",
                "B",
                "caf\u{e9}",
                "CAFE\u{301}"
            ]),
            [
                "a.pdf",
                "A (2).PDF",
                "b",
                "a (3).pdf",
                "a (2) (2).pdf",
                "B (2)",
                "caf\u{e9}",
                "CAF\u{c9} (2)"
            ]
        );
        let long = format!("{}.pdf", "é".repeat(300));
        let names = distinct(&[&long, &long]);
        assert!(names[1].ends_with("é (2).pdf") && names[1].len() <= MAX_FILE_NAME_LEN);
        // Thousands of the same name are quick.
        let many = distinct(&vec!["a.pdf"; 10_000]);
        assert_eq!(many[9_999], "a (10000).pdf");
    }

    proptest! {
        #[test]
        fn any_names_are_distinct(names in prop::collection::vec("[aAé.( )2]{0,6}|com¹|\\PC{0,8}", 0..12)) {
            let names = names.iter().map(|name| SafeFileName::new(name)).collect::<Vec<_>>();
            let distinct = distinct_names(&names);
            prop_assert_eq!(distinct.len(), names.len());
            let keys = distinct.iter().map(key).collect::<std::collections::HashSet<_>>();
            prop_assert_eq!(keys.len(), names.len());
            for name in &distinct {
                prop_assert_eq!(&SafeFileName::new(name.as_str()), name);
            }
        }
    }
}
