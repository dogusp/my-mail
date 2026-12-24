//! The thread that checks, so that nobody waits for a dictionary.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use std::{io, thread};

use crate::checker::Checker;
use crate::personal::{PersonalWords, WordsError};
use crate::source::{Found, MOST_LANGUAGES, Source, automatic};

/// Dictionaries nobody used for this long are let go; they are read again when needed.
const KEPT: Duration = Duration::from_mins(10);

/// What the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Whether anything is checked.
    pub on: bool,
    /// The dictionaries to use, by name; `None` for the desktop's languages ([`automatic`]).
    pub languages: Option<Vec<String>>,
}

/// The languages there are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Languages {
    /// Every dictionary on this computer, by name.
    pub installed: Vec<String>,
    /// Those that are chosen, in order: used while checking is on.
    pub on: Vec<String>,
    /// Those that were to be used and are damaged.
    pub damaged: Vec<String>,
}

/// Says which question an answer belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket(pub u64);

/// What the thread says.
#[derive(Debug)]
pub enum Event {
    /// Which languages there are, and which are on.
    Languages(Languages),
    /// Earlier answers are out of date: other languages, or a word was added.
    Changed,
    /// The wrong words of the paragraphs that were asked about: their places and lengths.
    Checked(Ticket, Vec<Vec<(usize, usize)>>),
    /// What may have been meant by a word.
    Suggested(Ticket, Vec<String>),
    /// A word could not be added or taken away for good.
    NotKept(WordsError),
}

#[derive(Debug)]
enum Request {
    Choose(Choice),
    LookAgain,
    Check(Ticket, Vec<String>),
    Suggest(Ticket, String, String),
    Add(String),
    Remove(String),
    /// A word is passed over.
    Changed,
}

/// Checks spelling on its own thread. The thread ends when this is dropped.
#[derive(Debug)]
pub struct Speller {
    requests: Sender<Request>,
    words: Arc<PersonalWords>,
    next: AtomicU64,
}

impl Speller {
    /// Starts it, with the dictionaries of `source`; nothing is on before
    /// [`choose`](Self::choose). `events` is called on its thread.
    ///
    /// # Errors
    ///
    /// When the system gives no thread.
    pub fn start(
        source: impl Source + 'static,
        desktop: Vec<String>,
        words: PersonalWords,
        events: impl Fn(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let words = Arc::new(words);
        let (requests, receiver) = channel();
        let known = Arc::clone(&words);
        thread::Builder::new()
            .name("spelling".to_owned())
            .spawn(move || {
                // Made here: what the system gives stays on the thread that asked for it.
                let worker = Worker {
                    source: Box::new(source),
                    desktop,
                    words: known,
                    events: Box::new(events),
                    choice: None,
                    active: false,
                    found: Vec::new(),
                    languages: Languages::default(),
                    checker: None,
                };
                worker.run(&receiver);
            })?;
        Ok(Self {
            requests,
            words,
            next: AtomicU64::new(1),
        })
    }

    /// Uses what the user chose from now on.
    pub fn choose(&self, choice: Choice) {
        self.ask(Request::Choose(choice));
    }

    /// Looks for dictionaries again: one may have been installed.
    pub fn look_again(&self) {
        self.ask(Request::LookAgain);
    }

    /// Checks paragraphs; the answer is [`Event::Checked`].
    pub fn check(&self, paragraphs: Vec<String>) -> Ticket {
        let ticket = self.ticket();
        self.ask(Request::Check(ticket, paragraphs));
        ticket
    }

    /// Looks for what was meant by `word`, which stands in `paragraph`; the answer is
    /// [`Event::Suggested`].
    pub fn suggest(&self, word: &str, paragraph: &str) -> Ticket {
        let ticket = self.ticket();
        self.ask(Request::Suggest(
            ticket,
            word.to_owned(),
            paragraph.to_owned(),
        ));
        ticket
    }

    /// The word the user added that makes this one right.
    #[must_use]
    pub fn added(&self, word: &str) -> Option<String> {
        self.words.added(word)
    }

    /// Adds a word to the user's own.
    pub fn add(&self, word: &str) {
        self.ask(Request::Add(word.to_owned()));
    }

    /// Takes a word away from them.
    pub fn remove(&self, word: &str) {
        self.ask(Request::Remove(word.to_owned()));
    }

    /// Passes over a word until my-mail is closed.
    pub fn ignore(&self, word: &str) {
        self.words.ignore(word);
        self.ask(Request::Changed);
    }

    fn ticket(&self) -> Ticket {
        Ticket(self.next.fetch_add(1, Ordering::Relaxed))
    }

    fn ask(&self, request: Request) {
        if self.requests.send(request).is_err() {
            tracing::error!("spelling is not checked any more: its thread has stopped");
        }
    }
}

struct Worker {
    source: Box<dyn Source>,
    desktop: Vec<String>,
    words: Arc<PersonalWords>,
    events: Box<dyn Fn(Event)>,
    choice: Option<Choice>,
    /// Whether the last choice checks anything.
    active: bool,
    found: Vec<Found>,
    languages: Languages,
    /// The dictionaries, once something was to be checked.
    checker: Option<Checker>,
}

impl Worker {
    fn run(mut self, requests: &Receiver<Request>) {
        if let Err(error) = self.words.read() {
            tracing::warn!(%error, "the words the user added are not known");
        }
        loop {
            match requests.recv_timeout(KEPT) {
                Ok(request) => self.answer(request),
                Err(RecvTimeoutError::Timeout) => self.checker = None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn answer(&mut self, request: Request) {
        match request {
            Request::Choose(choice) => {
                if self.choice.as_ref() != Some(&choice) {
                    self.choice = Some(choice);
                    self.look();
                }
            }
            Request::LookAgain => self.look(),
            Request::Check(ticket, paragraphs) => {
                let wrong = match self.checker() {
                    Some(checker) => paragraphs.iter().map(|text| checker.wrong(text)).collect(),
                    None => vec![Vec::new(); paragraphs.len()],
                };
                self.say(Event::Checked(ticket, wrong));
            }
            Request::Suggest(ticket, word, paragraph) => {
                let words = match self.checker() {
                    Some(checker) => checker.suggestions(&word, &paragraph),
                    None => Vec::new(),
                };
                self.say(Event::Suggested(ticket, words));
            }
            Request::Add(word) => self.keep(|words| words.add(&word)),
            Request::Remove(word) => self.keep(|words| words.remove(&word)),
            Request::Changed => self.say(Event::Changed),
        }
    }

    fn say(&self, event: Event) {
        (self.events)(event);
    }

    fn keep(&self, change: impl FnOnce(&PersonalWords) -> Result<(), WordsError>) {
        if let Err(error) = change(&self.words) {
            tracing::error!(%error, "a word of the user's is only right until my-mail is closed");
            self.say(Event::NotKept(error));
        }
        self.say(Event::Changed);
    }

    /// Finds the dictionaries and works out which are on.
    fn look(&mut self) {
        self.found = self.source.find();
        let is_there = |name: &String| self.found.iter().any(|one| one.name == *name);
        let on = match &self.choice {
            None => Vec::new(),
            Some(Choice {
                languages: Some(chosen),
                ..
            }) => chosen
                .iter()
                .filter(|name| is_there(name))
                .take(MOST_LANGUAGES)
                .cloned()
                .collect(),
            Some(Choice {
                languages: None, ..
            }) => automatic(&self.found, &self.desktop),
        };
        let languages = Languages {
            installed: self.found.iter().map(|one| one.name.clone()).collect(),
            on,
            // Tried again: it may have been mended.
            damaged: Vec::new(),
        };
        let before = std::mem::replace(&mut self.languages, languages);
        self.say(Event::Languages(self.languages.clone()));
        let active = self.choice.as_ref().is_some_and(|choice| choice.on);
        let switched = std::mem::replace(&mut self.active, active) != active;
        if switched || before.on != self.languages.on || !before.damaged.is_empty() {
            self.checker = None;
            self.say(Event::Changed);
        }
    }

    /// The dictionaries that are on, read now if they are not yet.
    fn checker(&mut self) -> Option<&mut Checker> {
        if !self.active || self.languages.on.is_empty() {
            return None;
        }
        if self.checker.is_none() {
            let mut dictionaries = Vec::new();
            let mut damaged = Vec::new();
            for name in &self.languages.on {
                let started = Instant::now();
                match self.source.read(name) {
                    Ok(dictionary) => {
                        let took = started.elapsed();
                        tracing::debug!(name, ?took, "a dictionary was read");
                        dictionaries.push(dictionary);
                    }
                    Err(error) => {
                        tracing::warn!(name, %error, "a dictionary is not used");
                        damaged.push(name.clone());
                    }
                }
            }
            self.checker = Some(Checker::new(dictionaries, Arc::clone(&self.words)));
            if damaged != self.languages.damaged {
                self.languages.damaged = damaged;
                self.say(Event::Languages(self.languages.clone()));
            }
        }
        self.checker.as_mut()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::mpsc;

    use super::*;
    use crate::find::HunspellFiles;

    struct Running {
        speller: Speller,
        events: mpsc::Receiver<Event>,
    }

    impl Running {
        fn new(folder: &Path, words: PersonalWords) -> Self {
            let (sender, events) = mpsc::channel();
            let speller = Speller::start(
                HunspellFiles::new(vec![folder.to_owned()]),
                vec!["tr_TR".into(), "en_US".into()],
                words,
                move |event| {
                    let _ = sender.send(event);
                },
            )
            .unwrap();
            Self { speller, events }
        }

        fn next(&self) -> Event {
            self.events.recv_timeout(Duration::from_secs(20)).unwrap()
        }

        fn languages(&self) -> Languages {
            match self.next() {
                Event::Languages(languages) => languages,
                other => panic!("{other:?}"),
            }
        }

        fn changed(&self) {
            assert!(matches!(self.next(), Event::Changed));
        }

        fn check(&self, text: &str) -> Vec<(usize, usize)> {
            let asked = self.speller.check(vec![text.to_owned()]);
            match self.next() {
                Event::Checked(ticket, mut wrong) if ticket == asked => wrong.remove(0),
                other => panic!("{other:?}"),
            }
        }

        fn choose(&self, on: bool, languages: Option<&[&str]>) {
            let languages = languages.map(|all| all.iter().map(|&name| name.into()).collect());
            self.speller.choose(Choice { on, languages });
        }
    }

    fn dictionaries(names: &[&str]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dictionaries");
        for name in names {
            for kind in ["aff", "dic"] {
                let file = format!("{name}.{kind}");
                fs::copy(from.join(&file), folder.path().join(&file)).unwrap();
            }
        }
        folder
    }

    #[test]
    fn it_checks_in_the_languages_that_are_on() {
        let folder = dictionaries(&["tr_TR", "en_US"]);
        let running = Running::new(folder.path(), PersonalWords::default());
        assert_eq!(running.check("teh"), [], "nothing is on yet");

        running.choose(true, None);
        let languages = running.languages();
        assert_eq!(languages.installed, ["en_US", "tr_TR"]);
        assert_eq!(languages.on, ["tr_TR", "en_US"]);
        running.changed();
        assert_eq!(running.check("yarın teh meeting"), [(6, 3)]);

        running.choose(true, Some(&["en_US", "xx_XX"]));
        assert_eq!(running.languages().on, ["en_US"]);
        running.changed();
        assert_eq!(running.check("saat teh"), [(0, 4), (5, 3)]);

        running.choose(false, None);
        assert_eq!(running.languages().on, ["tr_TR", "en_US"]);
        running.changed();
        assert_eq!(running.check("teh"), []);

        // The same again changes nothing; the check answers next.
        running.choose(false, None);
        assert_eq!(running.check("teh"), []);
    }

    #[test]
    fn it_suggests_adds_and_passes_over() {
        let folder = dictionaries(&["en_US"]);
        let kept = tempfile::tempdir().unwrap();
        let file = kept.path().join("words.txt");
        let running = Running::new(folder.path(), PersonalWords::new(Some(file.clone())));
        running.choose(true, None);
        running.languages();
        running.changed();

        let asked = running.speller.suggest("recieve", "We recieve letters");
        match running.next() {
            Event::Suggested(ticket, words) => {
                assert_eq!(ticket, asked);
                assert_eq!(words[0], "receive");
            }
            other => panic!("{other:?}"),
        }

        assert_eq!(running.check("standup teh"), [(0, 7), (8, 3)]);
        running.speller.add("standup");
        running.changed();
        assert_eq!(running.speller.added("Standup").as_deref(), Some("standup"));
        running.speller.ignore("teh");
        running.changed();
        assert_eq!(running.check("standup teh"), []);
        assert_eq!(fs::read_to_string(&file).unwrap(), "standup\n");
        running.speller.remove("standup");
        running.changed();
        assert_eq!(running.check("standup teh"), [(0, 7)]);

        fs::write(&file, b"\xff").unwrap();
        running.speller.add("standup");
        assert!(matches!(running.next(), Event::NotKept(_)));
        running.changed();
        assert_eq!(running.check("standup"), []);
    }

    #[test]
    fn no_dictionary_and_a_damaged_one_are_no_trouble() {
        let folder = tempfile::tempdir().unwrap();
        let running = Running::new(folder.path(), PersonalWords::default());
        running.choose(true, None);
        assert_eq!(running.languages(), Languages::default());
        // It was switched on.
        running.changed();
        assert_eq!(running.check("teh"), []);

        // One is installed while my-mail runs, and it is damaged.
        fs::write(folder.path().join("en_US.aff"), "SET UTF-8\n").unwrap();
        fs::write(folder.path().join("en_US.dic"), "not a number\n").unwrap();
        running.speller.look_again();
        assert_eq!(running.languages().on, ["en_US"]);
        running.changed();
        let asked = running.speller.check(vec!["teh".to_owned()]);
        assert_eq!(running.languages().damaged, ["en_US"]);
        assert!(matches!(running.next(), Event::Checked(ticket, wrong)
            if ticket == asked && wrong == [vec![]]));

        // And mended.
        fs::write(folder.path().join("en_US.dic"), "1\nthe\n").unwrap();
        running.speller.look_again();
        assert_eq!(running.languages().damaged, [""; 0]);
        running.changed();
        assert_eq!(running.check("teh"), [(0, 3)]);
    }

    #[test]
    fn the_thread_ends_with_its_owner() {
        let folder = dictionaries(&[]);
        let Running { speller, events } = Running::new(folder.path(), PersonalWords::default());
        drop(speller);
        let ended = events.recv_timeout(Duration::from_secs(20));
        assert!(matches!(ended, Err(RecvTimeoutError::Disconnected)));
    }
}
