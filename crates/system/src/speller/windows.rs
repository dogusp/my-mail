//! `ISpellChecker`, which Windows has since version 8. It has a language once the user has added it in Windows' settings.

// COM's functions are unsafe to call.
#![allow(unsafe_code)]

use std::marker::PhantomData;
use std::rc::Rc;

use windows::System::UserProfile::GlobalizationPreferences;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Globalization::{
    CORRECTIVE_ACTION_NONE, CORRECTIVE_ACTION_REPLACE, GetUserDefaultLocaleName, ISpellChecker,
    ISpellCheckerFactory, ISpellingError, SpellCheckerFactory,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IEnumString,
};
use windows::Win32::System::SystemServices::LOCALE_NAME_MAX_LENGTH;
use windows::core::{Error, HSTRING, PWSTR, Result};

use super::NoSpeller;

/// More than any language has; an enumeration that does not end is left.
const MOST: usize = 1000;

/// More languages than anybody chooses.
const MOST_CHOSEN: u32 = 100;

/// COM on this thread, for as long as anything of it is held.
#[derive(Debug)]
struct Com {
    /// It belongs to the thread.
    _here: PhantomData<*const ()>,
}

impl Com {
    fn start() -> Result<Rc<Self>> {
        // SAFETY: the call has no conditions; one that succeeds is answered by `CoUninitialize` below, on this thread.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Rc::new(Self { _here: PhantomData }))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: it was started on this thread, which this cannot leave, and all objects are gone: they are declared
        // before their `Com`, and fields are dropped in that order.
        unsafe { CoUninitialize() }
    }
}

#[derive(Debug)]
pub(super) struct Speller {
    factory: ISpellCheckerFactory,
    com: Rc<Com>,
}

impl Speller {
    pub(super) fn open() -> std::result::Result<Self, NoSpeller> {
        let com = Com::start().map_err(|error| failed(&error))?;
        // SAFETY: COM is started on this thread; the interface is one the class has.
        let factory = unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| failed(&error))?;
        Ok(Self { factory, com })
    }

    pub(super) fn languages(&self) -> std::result::Result<Vec<String>, NoSpeller> {
        // SAFETY: the factory is a live object of this thread.
        unsafe { self.factory.SupportedLanguages() }
            .map(|all| texts(&all))
            .map_err(|error| failed(&error))
    }

    pub(super) fn words(&self, language: &str) -> std::result::Result<Words, NoSpeller> {
        let tag = HSTRING::from(language);
        // SAFETY: the factory is a live object of this thread, and the tag ends with a zero and outlives the calls.
        let checker = unsafe {
            let known = self.factory.IsSupported(&tag);
            if !known.map_err(|error| failed(&error))?.as_bool() {
                return Err(NoSpeller::NoSuchLanguage);
            }
            self.factory.CreateSpellChecker(&tag)
        }
        .map_err(|error| failed(&error))?;
        Ok(Words {
            checker,
            _com: Rc::clone(&self.com),
        })
    }
}

#[derive(Debug)]
pub(super) struct Words {
    checker: ISpellChecker,
    _com: Rc<Com>,
}

impl Words {
    pub(super) fn knows(&self, word: &str) -> bool {
        match self.mistake(word) {
            Ok(mistake) => mistake.is_none(),
            Err(error) => {
                tracing::debug!(code = error.code().0, "a word was not judged");
                true
            }
        }
    }

    pub(super) fn suggestions(&self, word: &str) -> Vec<String> {
        let mut all = match self.replacement(word) {
            Ok(replacement) => Vec::from_iter(replacement),
            Err(error) => {
                tracing::debug!(code = error.code().0, "a word was not judged");
                Vec::new()
            }
        };
        // SAFETY: the checker is a live object of this thread, and the word ends with a zero and outlives the call.
        match unsafe { self.checker.Suggest(&HSTRING::from(word)) } {
            // For a right word it answers with the word itself.
            Ok(others) => all.extend(texts(&others).into_iter().filter(|other| other != word)),
            Err(error) => {
                tracing::debug!(code = error.code().0, "nothing was suggested for a word");
            }
        }
        all
    }

    /// The first mistake in a word.
    fn mistake(&self, word: &str) -> Result<Option<ISpellingError>> {
        // SAFETY: the checker and what it answers are live objects of this thread, and the word ends with a zero and
        // outlives the call. `Next` writes one object, which is then ours, or leaves the place empty.
        unsafe {
            let mistakes = self.checker.Check(&HSTRING::from(word))?;
            for _ in 0..MOST {
                let mut one = None;
                if mistakes.Next(&raw mut one) != S_OK {
                    break;
                }
                if let Some(one) = one
                    && one.CorrectiveAction()? != CORRECTIVE_ACTION_NONE
                {
                    return Ok(Some(one));
                }
            }
        }
        Ok(None)
    }

    /// What a word is always meant to be, from the system's list of common mistakes.
    fn replacement(&self, word: &str) -> Result<Option<String>> {
        let Some(mistake) = self.mistake(word)? else {
            return Ok(None);
        };
        // SAFETY: the mistake is a live object of this thread; the text it gives is then ours.
        unsafe {
            Ok(match mistake.CorrectiveAction()? {
                CORRECTIVE_ACTION_REPLACE => Some(taken(mistake.Replacement()?)),
                _ => None,
            })
        }
    }
}

/// Every text of an enumeration.
fn texts(all: &IEnumString) -> Vec<String> {
    let mut found = Vec::new();
    while found.len() < MOST {
        let mut one = [PWSTR::null()];
        // SAFETY: the enumeration is a live object of this thread; it writes at most one text, which is then ours.
        unsafe {
            if all.Next(&mut one, None) != S_OK || one[0].is_null() {
                break;
            }
            found.push(taken(one[0]));
        }
    }
    found
}

/// A text COM gave away.
///
/// # Safety
///
/// It is null or a text that ends with a zero, from COM's allocator, and nobody else's.
unsafe fn taken(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: as above.
    unsafe {
        let own = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        own
    }
}

fn failed(error: &Error) -> NoSpeller {
    NoSpeller::Failed(error.code().0)
}

pub(super) fn preferred_languages() -> Vec<String> {
    let mut all: Vec<String> = match GlobalizationPreferences::Languages() {
        // By number, up to an end: Wine's list, asked for one after another, has none.
        Ok(list) => (0..list.Size().unwrap_or(0).min(MOST_CHOSEN))
            .filter_map(|at| Some(list.GetAt(at).ok()?.to_string_lossy()))
            .collect(),
        Err(error) => {
            tracing::debug!(code = error.code().0, "the user's languages are not known");
            Vec::new()
        }
    };
    let mut formats = [0_u16; LOCALE_NAME_MAX_LENGTH as usize];
    // SAFETY: Windows writes at most as many units as the place has.
    let length = unsafe { GetUserDefaultLocaleName(&mut formats) };
    // With the zero at its end; nothing when it failed.
    let length = usize::try_from(length).unwrap_or(0).saturating_sub(1);
    let formats = String::from_utf16_lossy(&formats[..length]);
    if !formats.is_empty() && !all.contains(&formats) {
        all.push(formats);
    }
    all
}
