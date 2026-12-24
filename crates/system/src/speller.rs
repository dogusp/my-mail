//! The system's own spell checker: Windows' `ISpellChecker` and macOS' `NSSpellChecker`. Both work on this computer
//! alone, with the languages the system has. The user's added words stay my-mail's own and are not taught to them.

#[cfg_attr(windows, path = "speller/windows.rs")]
#[cfg_attr(target_os = "macos", path = "speller/macos.rs")]
mod here;

/// Why nothing is checked.
#[derive(Debug, thiserror::Error)]
pub enum NoSpeller {
    /// The system has no spell checker, or it does not start.
    #[error("the system's spell checker does not work (code {0:#x})")]
    Failed(i32),
    /// It has none for this language.
    #[error("the system's spell checker does not have this language")]
    NoSuchLanguage,
}

/// The spell checker. It stays on the thread that opened it.
#[derive(Debug)]
pub struct Speller(here::Speller);

impl Speller {
    /// Opens it.
    ///
    /// # Errors
    ///
    /// When the system has none.
    pub fn open() -> Result<Self, NoSpeller> {
        here::Speller::open().map(Self)
    }

    /// The languages it can check, as the system writes them: `tr-TR` on Windows, `pt_BR` or `en` on macOS.
    ///
    /// # Errors
    ///
    /// When it does not answer.
    pub fn languages(&self) -> Result<Vec<String>, NoSpeller> {
        self.0.languages()
    }

    /// The words of one of its [`languages`](Self::languages).
    ///
    /// # Errors
    ///
    /// When it does not have the language, or does not answer.
    pub fn words(&self, language: &str) -> Result<Words, NoSpeller> {
        self.0.words(language).map(Words)
    }
}

/// The words of one language, on the thread that opened the spell checker.
#[derive(Debug)]
pub struct Words(here::Words);

impl Words {
    /// Whether it is a word of the language. One that the system does not judge counts as right.
    #[must_use]
    pub fn knows(&self, word: &str) -> bool {
        self.0.knows(word)
    }

    /// What may have been meant by a word that is none, the likeliest first.
    #[must_use]
    pub fn suggestions(&self, word: &str) -> Vec<String> {
        self.0.suggestions(word)
    }
}

/// The languages the user has chosen in the system, the first the dearest, then that of its dates and numbers. As the
/// system writes them: `en-GB`, `tr-TR`.
#[must_use]
pub fn preferred_languages() -> Vec<String> {
    here::preferred_languages()
}
