//! `NSSpellChecker`. `AppKit` says of none of its methods that another thread may call it, so each question is asked on the
//! main one, in turns of a word each: the interface goes on in between. The caller waits, and must not be waited for by
//! the main thread.

use dispatch2::run_on_main;
use objc2::rc::Retained;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSArray, NSLocale, NSRange, NSString};

use super::NoSpeller;

#[derive(Debug)]
pub(super) struct Speller;

impl Speller {
    // The other system's can fail.
    #[allow(clippy::unnecessary_wraps)]
    pub(super) fn open() -> Result<Self, NoSpeller> {
        Ok(Self)
    }

    #[allow(clippy::unnecessary_wraps, clippy::unused_self)]
    pub(super) fn languages(&self) -> Result<Vec<String>, NoSpeller> {
        Ok(run_on_main(|_| {
            texts(&NSSpellChecker::sharedSpellChecker().availableLanguages())
        }))
    }

    pub(super) fn words(&self, language: &str) -> Result<Words, NoSpeller> {
        if self.languages()?.iter().any(|one| one == language) {
            Ok(Words {
                language: language.to_owned(),
            })
        } else {
            Err(NoSpeller::NoSuchLanguage)
        }
    }
}

#[derive(Debug)]
pub(super) struct Words {
    language: String,
}

impl Words {
    pub(super) fn knows(&self, word: &str) -> bool {
        run_on_main(|_| {
            // SAFETY: the place for the number of words may be null.
            #[allow(unsafe_code)]
            let wrong = unsafe {
                NSSpellChecker::sharedSpellChecker()
                    .checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                        &NSString::from_str(word),
                        0,
                        Some(&NSString::from_str(&self.language)),
                        false,
                        0,
                        std::ptr::null_mut(),
                    )
            };
            wrong.length == 0
        })
    }

    pub(super) fn suggestions(&self, word: &str) -> Vec<String> {
        run_on_main(|_| {
            let word = NSString::from_str(word);
            NSSpellChecker::sharedSpellChecker()
                .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                    NSRange::new(0, word.length()),
                    &word,
                    Some(&NSString::from_str(&self.language)),
                    0,
                )
                .map(|all| texts(&all))
                .unwrap_or_default()
        })
    }
}

fn texts(all: &Retained<NSArray<NSString>>) -> Vec<String> {
    all.iter().map(|one| one.to_string()).collect()
}

pub(super) fn preferred_languages() -> Vec<String> {
    // Each with the region of the user's formats: `en-TR`.
    texts(&NSLocale::preferredLanguages())
}
