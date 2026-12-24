//! The words the user added, and those to pass over until my-mail is closed.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

use my_mail_system::replace;
use tempfile::NamedTempFile;

use crate::text::plain;

/// The most a file of words has; past it no word is added.
const LARGEST_FILE: usize = 1 << 20;

/// Why the words cannot be kept.
#[derive(Debug, thiserror::Error)]
pub enum WordsError {
    /// The file cannot be read or written.
    #[error("the file of added words cannot be used")]
    File(#[from] io::Error),
    /// It has no room for more.
    #[error("the file of added words is full")]
    Full,
}

/// The user's own words, in a text file with one word on each line, which can be edited by hand.
#[derive(Debug, Default)]
pub struct PersonalWords {
    file: Option<PathBuf>,
    lists: RwLock<Lists>,
}

#[derive(Debug, Default)]
struct Lists {
    added: HashSet<String>,
    ignored: HashSet<String>,
}

impl PersonalWords {
    /// Words that are kept in `file`; with none, they last until my-mail is closed. A file that is
    /// not there yet is empty.
    #[must_use]
    pub fn new(file: Option<PathBuf>) -> Self {
        Self {
            file,
            lists: RwLock::default(),
        }
    }

    /// Reads the file.
    ///
    /// # Errors
    ///
    /// When it cannot be read; the words are then as they were.
    pub fn read(&self) -> Result<(), WordsError> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let added = read(file)?.into_iter().collect();
        self.change(|lists| lists.added = added);
        Ok(())
    }

    /// Whether the user added the word, or passes over it. A name is known with what follows its
    /// apostrophe, and a word also at the start of a sentence.
    #[must_use]
    pub fn know(&self, word: &str) -> bool {
        let lists = self.lists.read().unwrap_or_else(PoisonError::into_inner);
        lists.added_as(word).is_some() || forms(word).any(|form| lists.ignored.contains(&form))
    }

    /// The added word that makes `word` right.
    #[must_use]
    pub fn added(&self, word: &str) -> Option<String> {
        let lists = self.lists.read().unwrap_or_else(PoisonError::into_inner);
        lists.added_as(word)
    }

    /// Passes over a word until my-mail is closed.
    pub fn ignore(&self, word: &str) {
        self.change(|lists| lists.ignored.insert(plain(word).into_owned()));
    }

    /// Adds a word and keeps it.
    ///
    /// # Errors
    ///
    /// When it cannot be kept. It is right until my-mail is closed all the same.
    pub fn add(&self, word: &str) -> Result<(), WordsError> {
        let word = plain(word).into_owned();
        self.change(|lists| lists.added.insert(word.clone()));
        self.rewrite(|words| {
            if !words.contains(&word) {
                words.push(word);
            }
        })
    }

    /// Takes a word away again.
    ///
    /// # Errors
    ///
    /// When that cannot be kept.
    pub fn remove(&self, word: &str) -> Result<(), WordsError> {
        let word = plain(word).into_owned();
        self.change(|lists| lists.added.remove(&word));
        self.rewrite(|words| words.retain(|known| *known != word))
    }

    fn change<R>(&self, change: impl FnOnce(&mut Lists) -> R) -> R {
        change(&mut self.lists.write().unwrap_or_else(PoisonError::into_inner))
    }

    /// Writes the file anew from what it says now, so that nothing added by hand meanwhile is lost.
    fn rewrite(&self, change: impl FnOnce(&mut Vec<String>)) -> Result<(), WordsError> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let mut words = read(file)?;
        change(&mut words);
        let mut text = words.join("\n");
        text.push('\n');
        if text.len() > LARGEST_FILE {
            return Err(WordsError::Full);
        }
        let folder = file.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(folder)?;
        let mut new = NamedTempFile::new_in(folder)?;
        new.write_all(text.as_bytes())?;
        new.as_file().sync_all()?;
        let mut new = Some(new);
        replace::while_held(file, || match new.take().map(|new| new.persist(file)) {
            Some(Err(error)) => {
                new = Some(error.file);
                Err(error.error)
            }
            _ => Ok(()),
        })?;
        Ok(())
    }
}

impl Lists {
    fn added_as(&self, word: &str) -> Option<String> {
        forms(word).find(|form| self.added.contains(form))
    }
}

/// How a word can stand in the lists: as it is, without a capital, and both without its suffix.
fn forms(word: &str) -> impl Iterator<Item = String> {
    let word = plain(word);
    let stem = word.split('\'').next().map(str::to_owned);
    let stem = stem.filter(|stem| stem.chars().count() > 1 && stem.len() < word.len());
    [Some(word.into_owned()), stem]
        .into_iter()
        .flatten()
        .flat_map(|word| {
            let mut forms = vec![word];
            let mut rest = forms[0].chars();
            let first = rest.next();
            // Whichever i its language has.
            let lower = match first {
                Some('I') => vec!["i", "ı"],
                Some('İ') => vec!["i"],
                _ => Vec::new(),
            };
            let mut others: Vec<String> = lower
                .into_iter()
                .map(|letter| format!("{letter}{}", rest.as_str()))
                .collect();
            if let Some(first) = first.filter(|c| c.is_uppercase() && others.is_empty()) {
                others.push(first.to_lowercase().chain(rest).collect());
            }
            forms.append(&mut others);
            forms
        })
}

fn read(file: &Path) -> io::Result<Vec<String>> {
    let mut bytes = Vec::new();
    match File::open(file) {
        Ok(open) => open.take(2 * LARGEST_FILE as u64).read_to_end(&mut bytes)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error),
    };
    // Not ours to replace: it holds something else.
    let text = String::from_utf8(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.utf8_error()))?;
    Ok(text
        .lines()
        .map(|line| plain(line.trim()).into_owned())
        .filter(|line| !line.is_empty())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_words_are_kept_and_taken_away() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("spelling/words.txt");
        let words = PersonalWords::new(Some(file.clone()));
        words.read().unwrap();
        assert!(!words.know("Kubernetes"));
        words.add("Kubernetes").unwrap();
        words.add("standup").unwrap();
        words.add("standup").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "Kubernetes\nstandup\n");

        let again = PersonalWords::new(Some(file.clone()));
        again.read().unwrap();
        assert!(again.know("Kubernetes") && again.know("Standup"));
        assert!(!again.know("kubernetes"), "a name has its capital");
        assert_eq!(again.added("Standup").as_deref(), Some("standup"));

        // Added by hand while my-mail runs.
        fs::write(&file, "\u{20}s\u{327}ey \n\nstandup\n").unwrap();
        again.remove("standup").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "şey\n");
        assert!(!again.know("standup"));
    }

    #[test]
    fn a_name_is_known_with_its_suffixes() {
        let words = PersonalWords::default();
        words.add("Doruk").unwrap();
        words.add("ırgat").unwrap();
        for word in ["Doruk", "Doruk'un", "Doruk\u{2019}s", "Irgat"] {
            assert!(words.know(word), "{word}");
        }
        assert_eq!(words.added("Doruk'un").as_deref(), Some("Doruk"));
        for word in ["Doruklar", "İrgat", "irgat", "D'oruk", ""] {
            assert!(!words.know(word), "{word}");
        }
    }

    #[test]
    fn passed_over_words_are_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("words.txt");
        let words = PersonalWords::new(Some(file.clone()));
        words.ignore("teh");
        assert!(words.know("teh") && words.know("Teh"));
        assert_eq!(words.added("teh"), None);
        assert!(!file.exists());
        PersonalWords::default().read().unwrap();
    }

    #[test]
    fn a_file_that_is_something_else_is_left_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("words.txt");
        fs::write(&file, b"\xff\xfe\x00").unwrap();
        let words = PersonalWords::new(Some(file.clone()));
        assert!(matches!(words.read(), Err(WordsError::File(_))));
        assert!(matches!(words.add("teh"), Err(WordsError::File(_))));
        assert!(words.know("teh"), "until my-mail is closed");
        assert_eq!(fs::read(&file).unwrap(), b"\xff\xfe\x00");

        let full = "a".repeat(LARGEST_FILE - 2);
        fs::write(&file, &full).unwrap();
        assert!(matches!(words.add("teh"), Err(WordsError::Full)));
        assert_eq!(fs::read_to_string(&file).unwrap(), full);
    }
}
