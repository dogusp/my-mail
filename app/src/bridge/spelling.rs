//! `Spelling`: the QML singleton that has what is written checked (ARCHITECTURE §9.7). The checking is
//! `my-mail-spell`'s, on its own thread; the marks are kept beside the text by a shim
//! (`app/shims/spelling.cpp`); what Settings says is worked out in `spelling_view.rs`.
//!
//! A question returns a ticket, and a signal says when its answer is there. Whoever asked fetches it;
//! an editor that was closed meanwhile does not, so only the last answers are kept.

use core::pin::Pin;
use std::collections::BTreeMap;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList};
use my_mail_core::SettingChange;
use my_mail_spell::{
    Event, Mark, PersonalWords, Speller, Ticket, desktop_languages, mark_at, moved,
    of_this_computer, word_at, written,
};

use super::hub;
use super::reading_view::Notice;
use super::spelling_view::{Face, Installer, SpellingView, choice, waves};
use super::values::{Indexes, ToQt, show_face};
use crate::context;
use crate::made::InData;

/// The answers that are kept for whoever asked.
const MOST_ANSWERS: usize = 64;

/// The user's own words, in my-mail's data directory.
const WORDS_FILE: &str = "words.txt";

/// Whether something in their folder is ours: the words, or the file they are written to before it takes the other's place
/// ([`tempfile`](https://docs.rs/tempfile) names it).
pub(crate) fn is_words(name: &str) -> bool {
    name == WORDS_FILE || name.starts_with(".tmp")
}

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's text.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of texts.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/core/qlist/qlist_i32.h");
        /// Qt's list of integers.
        type QList_i32 = cxx_qt_lib::QList<i32>;
        include!("cxx-qt-lib/core/qlist/qlist_f64.h");
        /// Qt's list of places.
        type QList_f64 = cxx_qt_lib::QList<f64>;
        include!("cxx-qt-lib/core/qlist/qlist_bool.h");
        /// Qt's list of switches.
        type QList_bool = cxx_qt_lib::QList<bool>;

        include!(<QtQuick/QQuickTextDocument>);
        /// The document behind a QML `TextEdit`.
        type QQuickTextDocument = crate::bridge::editor::qobject::QQuickTextDocument;
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/spelling.h");

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "uncheckedParagraphs"]
        unsafe fn unchecked_paragraphs(
            document: *mut QQuickTextDocument,
            paragraphs: &mut QList_i32,
        ) -> QStringList;

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "setWrongWords"]
        unsafe fn set_wrong_words(
            document: *mut QQuickTextDocument,
            paragraphs: &QList_i32,
            texts: &QStringList,
            wrong: &QList_i32,
        );

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "checkAgain"]
        unsafe fn check_again(document: *mut QQuickTextDocument);

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "wrongWordLines"]
        unsafe fn wrong_word_lines(
            document: *mut QQuickTextDocument,
            typing: i32,
            top: f64,
            bottom: f64,
        ) -> QList_f64;

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "wrongWordAt"]
        unsafe fn wrong_word_at(document: *mut QQuickTextDocument, position: i32) -> QList_i32;

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "paragraphAt"]
        unsafe fn paragraph_at(document: *mut QQuickTextDocument, position: i32) -> QString;

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "paragraphStart"]
        unsafe fn paragraph_start(document: *mut QQuickTextDocument, position: i32) -> i32;

        /// See `app/shims/spelling.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "replaceWord"]
        unsafe fn replace_word(
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            word: &QString,
        );

        /// See `app/shims/spelling.h`.
        #[cxx_name = "languageName"]
        fn language_name(name: &QString, with_region: bool) -> QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(bool, on, READ, NOTIFY)]
        #[qproperty(QStringList, languages, READ, NOTIFY)]
        #[qproperty(QList_bool, marked, READ, NOTIFY)]
        #[qproperty(QList_bool, can_choose, READ, NOTIFY)]
        #[qproperty(QString, chosen_text, READ, NOTIFY)]
        #[qproperty(QString, note, READ, NOTIFY)]
        #[qproperty(QString, warning, READ, NOTIFY)]
        type Spelling = super::SpellingRust;

        /// What was checked before is to be checked again: other languages, or another word of the user's.
        #[qsignal]
        fn outdated(self: Pin<&mut Spelling>);

        /// The answer to a question of `check` or `checkLine` is there.
        #[qsignal]
        fn checked(self: Pin<&mut Spelling>, ticket: i32);

        /// The answer to `suggest` is there.
        #[qsignal]
        fn suggested(self: Pin<&mut Spelling>, ticket: i32, words: QStringList);

        /// Turns checking on or off.
        #[qinvokable]
        fn set_on(self: &Spelling, on: bool);

        /// One of `languages` is turned on or off; the first leaves them to my-mail.
        #[qinvokable]
        fn choose(self: &Spelling, index: i32);

        /// The page is seen: a dictionary may have been installed.
        #[qinvokable]
        fn look_again(self: &Spelling);

        /// Checks what changed in a text; 0 when nothing did.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn check(self: Pin<&mut Spelling>, document: *mut QQuickTextDocument) -> i32;

        /// Marks what the check of a text found.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn mark(self: Pin<&mut Spelling>, document: *mut QQuickTextDocument, ticket: i32);

        /// Everything in a text is to be checked again.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn forget(self: &Spelling, document: *mut QQuickTextDocument);

        /// Where the lines go: x, y and width of each.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn lines(
            self: &Spelling,
            document: *mut QQuickTextDocument,
            typing: i32,
            top: f64,
            bottom: f64,
        ) -> QList_f64;

        /// The start and the end of the marked word around a place; empty for none.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn wrong_at(
            self: &Spelling,
            document: *mut QQuickTextDocument,
            position: i32,
        ) -> QList_i32;

        /// The paragraph around a place.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn paragraph(
            self: &Spelling,
            document: *mut QQuickTextDocument,
            position: i32,
        ) -> QString;

        /// Where the paragraph around a place starts.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn paragraph_start(
            self: &Spelling,
            document: *mut QQuickTextDocument,
            position: i32,
        ) -> i32;

        /// Puts another word in the place of one.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn replace(
            self: &Spelling,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            word: &QString,
        );

        /// Checks a line of plain text; 0 when it has nothing.
        #[qinvokable]
        fn check_line(self: Pin<&mut Spelling>, text: &QString) -> i32;

        /// The start and the length of each wrong word that check found.
        #[qinvokable]
        fn wrong_words(self: Pin<&mut Spelling>, ticket: i32) -> QList_i32;

        /// Those words after a line was edited.
        #[qinvokable]
        fn moved(self: &Spelling, wrong: &QList_i32, before: &QString, now: &QString) -> QList_i32;

        /// Those words without the one that ends or is entered at `typing`; -1 for none.
        #[qinvokable]
        fn written(self: &Spelling, wrong: &QList_i32, typing: i32) -> QList_i32;

        /// The start and the end of the one around a place; empty for none.
        #[qinvokable]
        fn misspelt_at(self: &Spelling, wrong: &QList_i32, position: i32) -> QList_i32;

        /// The lines as an SVG path.
        #[qinvokable]
        fn waves(self: &Spelling, lines: &QList_f64, height: f64, length: f64) -> QString;

        /// The word around a place, with nothing around it.
        #[qinvokable]
        fn word_at(self: &Spelling, text: &QString, position: i32) -> QString;

        /// Asks what was meant by a wrong word in a paragraph.
        #[qinvokable]
        fn suggest(self: Pin<&mut Spelling>, word: &QString, paragraph: &QString) -> i32;

        /// Whether a word is right because the user added it.
        #[qinvokable]
        fn is_added(self: &Spelling, word: &QString) -> bool;

        /// Adds a word to the user's own.
        #[qinvokable]
        fn add(self: &Spelling, word: &QString);

        /// Takes it away again.
        #[qinvokable]
        fn remove(self: &Spelling, word: &QString);

        /// Passes over a word until my-mail is closed.
        #[qinvokable]
        fn ignore(self: &Spelling, word: &QString);
    }

    impl cxx_qt::Threading for Spelling {}
    impl cxx_qt::Initialize for Spelling {}
}

/// A question, and its answer once it is there.
struct Asked {
    ticket: Ticket,
    paragraphs: QList<i32>,
    texts: QStringList,
    wrong: Vec<Vec<(usize, usize)>>,
}

/// The Rust side of `Spelling`.
#[derive(Default)]
pub struct SpellingRust {
    on: bool,
    languages: QStringList,
    marked: QList<bool>,
    can_choose: QList<bool>,
    chosen_text: QString,
    note: QString,
    warning: QString,
    face: Face,
    view: SpellingView,
    speller: Option<Speller>,
    asked: BTreeMap<i32, Asked>,
    suggesting: Option<(i32, Ticket)>,
    last: i32,
}

impl cxx_qt::Initialize for qobject::Spelling {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_spelling(thread.clone());
        // Without a context this is a test of the interface: it leaves the user's words alone.
        let file = context::get().and_then(|_| match my_mail_core::default_data_directory() {
            Ok(directory) => Some(InData::Spelling.below(&directory).join(WORDS_FILE)),
            Err(error) => {
                tracing::warn!(%error, "added words last until my-mail is closed");
                None
            }
        });
        let speller = Speller::start(
            of_this_computer(),
            desktop_languages(),
            PersonalWords::new(file),
            move |event| {
                // It fails only when the window is gone, and nobody waits for the answer.
                let _ = thread.queue(move |spelling| spelling.answered(event));
            },
        );
        match speller {
            Ok(speller) => self.as_mut().rust_mut().speller = Some(speller),
            Err(error) => tracing::error!(%error, "spelling is not checked"),
        }
        self.refresh_settings();
    }
}

impl qobject::Spelling {
    /// Takes in the settings as they are now.
    pub(crate) fn refresh_settings(self: Pin<&mut Self>) {
        if let Some(speller) = &self.speller {
            speller.choose(choice(&hub::settings()));
        }
        self.show();
    }

    fn show(mut self: Pin<&mut Self>) {
        let next = self.view.face(&hub::settings(), Installer::here());
        show_face!(self, next, {
            on => on_changed,
            languages => languages_changed,
            marked => marked_changed,
            can_choose => can_choose_changed,
            chosen_text => chosen_text_changed,
            note => note_changed,
            warning => warning_changed,
        });
    }

    fn answered(mut self: Pin<&mut Self>, event: Event) {
        match event {
            Event::Languages(languages) => {
                let call = |name: &str, region| {
                    qobject::language_name(&QString::from(name), region).to_string()
                };
                let desktop = desktop_languages();
                self.as_mut()
                    .rust_mut()
                    .view
                    .languages(languages, &desktop, call);
                self.show();
            }
            Event::Changed => self.outdated(),
            Event::Checked(ticket, wrong) => {
                let mut state = self.as_mut().rust_mut();
                let asked = state.asked.iter_mut().find(|(_, one)| one.ticket == ticket);
                if let Some((&number, asked)) = asked {
                    asked.wrong = wrong;
                    self.checked(number);
                }
            }
            Event::Suggested(ticket, words) => {
                if let Some((number, asked)) = self.suggesting
                    && asked == ticket
                {
                    self.suggested(number, words.to_qt());
                }
            }
            Event::NotKept(_) => hub::tell(Notice {
                text: "Couldn't keep your dictionary. The change lasts until my-mail is closed."
                    .to_owned(),
                offer: None,
                error: true,
                undoable: false,
            }),
        }
    }

    fn set_on(&self, on: bool) {
        hub::change_setting(SettingChange::Spelling(on));
    }

    fn choose(&self, index: i32) {
        if let Some(change) = self.view.choose(index) {
            hub::change_setting(change);
        }
    }

    fn look_again(&self) {
        if let Some(speller) = &self.speller {
            speller.look_again();
        }
    }

    /// The number of the next question.
    fn next(mut self: Pin<&mut Self>) -> i32 {
        let mut state = self.as_mut().rust_mut();
        state.last = state.last.checked_add(1).unwrap_or(1);
        state.last
    }

    fn ask(mut self: Pin<&mut Self>, paragraphs: QList<i32>, texts: QStringList) -> i32 {
        let Some(speller) = &self.speller else {
            return 0;
        };
        if texts.is_empty() {
            return 0;
        }
        let words = texts.iter().map(ToString::to_string).collect();
        let asked = Asked {
            ticket: speller.check(words),
            paragraphs,
            texts,
            wrong: Vec::new(),
        };
        let number = self.as_mut().next();
        let mut state = self.as_mut().rust_mut();
        state.asked.insert(number, asked);
        while state.asked.len() > MOST_ANSWERS {
            state.asked.pop_first();
        }
        number
    }

    unsafe fn check(self: Pin<&mut Self>, document: *mut qobject::QQuickTextDocument) -> i32 {
        let mut paragraphs = QList::<i32>::default();
        // SAFETY: the caller passes a living document or null, and Qt calls this on its thread.
        let texts = unsafe { qobject::unchecked_paragraphs(document, &mut paragraphs) };
        self.ask(paragraphs, texts)
    }

    unsafe fn mark(
        mut self: Pin<&mut Self>,
        document: *mut qobject::QQuickTextDocument,
        ticket: i32,
    ) {
        let Some(asked) = self.as_mut().rust_mut().asked.remove(&ticket) else {
            return;
        };
        let mut wrong = Vec::new();
        for words in &asked.wrong {
            wrong.push(units(words.len()));
            for (start, length) in words {
                wrong.extend([units(*start), units(*length)]);
            }
        }
        let wrong = Indexes(wrong).to_qt();
        // SAFETY: as in `check`.
        unsafe {
            qobject::set_wrong_words(document, &asked.paragraphs, &asked.texts, &wrong);
        }
    }

    unsafe fn forget(&self, document: *mut qobject::QQuickTextDocument) {
        // SAFETY: as in `check`.
        unsafe { qobject::check_again(document) }
    }

    unsafe fn lines(
        &self,
        document: *mut qobject::QQuickTextDocument,
        typing: i32,
        top: f64,
        bottom: f64,
    ) -> QList<f64> {
        // SAFETY: as in `check`.
        unsafe { qobject::wrong_word_lines(document, typing, top, bottom) }
    }

    unsafe fn wrong_at(
        &self,
        document: *mut qobject::QQuickTextDocument,
        position: i32,
    ) -> QList<i32> {
        // SAFETY: as in `check`.
        unsafe { qobject::wrong_word_at(document, position) }
    }

    unsafe fn paragraph(
        &self,
        document: *mut qobject::QQuickTextDocument,
        position: i32,
    ) -> QString {
        // SAFETY: as in `check`.
        unsafe { qobject::paragraph_at(document, position) }
    }

    unsafe fn paragraph_start(
        &self,
        document: *mut qobject::QQuickTextDocument,
        position: i32,
    ) -> i32 {
        // SAFETY: as in `check`.
        unsafe { qobject::paragraph_start(document, position) }
    }

    unsafe fn replace(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
        word: &QString,
    ) {
        // SAFETY: as in `check`.
        unsafe { qobject::replace_word(document, start, end, word) }
    }

    fn check_line(self: Pin<&mut Self>, text: &QString) -> i32 {
        let mut texts = QStringList::default();
        if !text.is_empty() {
            texts.append(text.clone());
        }
        self.ask(QList::default(), texts)
    }

    fn wrong_words(mut self: Pin<&mut Self>, ticket: i32) -> QList<i32> {
        let asked = self.as_mut().rust_mut().asked.remove(&ticket);
        let words = asked.map(|asked| asked.wrong).unwrap_or_default();
        flat(&words.concat())
    }

    fn moved(&self, wrong: &QList<i32>, before: &QString, now: &QString) -> QList<i32> {
        flat(&moved(&marks(wrong), &before.to_string(), &now.to_string()))
    }

    fn written(&self, wrong: &QList<i32>, typing: i32) -> QList<i32> {
        flat(&written(&marks(wrong), usize::try_from(typing).ok()))
    }

    fn misspelt_at(&self, wrong: &QList<i32>, position: i32) -> QList<i32> {
        let position = usize::try_from(position).unwrap_or_default();
        let mark = mark_at(&marks(wrong), position);
        mark.map_or_else(QList::default, |(start, length)| {
            flat(&[(start, start + length)])
        })
    }

    fn waves(&self, lines: &QList<f64>, height: f64, length: f64) -> QString {
        let lines: Vec<f64> = lines.iter().copied().collect();
        QString::from(&waves(&lines, height, length))
    }

    fn word_at(&self, text: &QString, position: i32) -> QString {
        let text = text.to_string();
        let position = usize::try_from(position).unwrap_or(usize::MAX);
        word_at(&text, position).map_or_else(QString::default, |word| QString::from(&*word.text))
    }

    fn suggest(mut self: Pin<&mut Self>, word: &QString, paragraph: &QString) -> i32 {
        let Some(speller) = &self.speller else {
            return 0;
        };
        let ticket = speller.suggest(&word.to_string(), &paragraph.to_string());
        let number = self.as_mut().next();
        self.as_mut().rust_mut().suggesting = Some((number, ticket));
        number
    }

    fn is_added(&self, word: &QString) -> bool {
        let speller = self.speller.as_ref();
        speller.is_some_and(|speller| speller.added(&word.to_string()).is_some())
    }

    fn add(&self, word: &QString) {
        if let Some(speller) = &self.speller {
            speller.add(&word.to_string());
        }
    }

    fn remove(&self, word: &QString) {
        // `Doruk'un` is right because `Doruk` was added: that is what goes.
        if let Some(speller) = &self.speller
            && let Some(added) = speller.added(&word.to_string())
        {
            speller.remove(&added);
        }
    }

    fn ignore(&self, word: &QString) {
        if let Some(speller) = &self.speller {
            speller.ignore(&word.to_string());
        }
    }
}

/// Pairs as the flat list QML has.
fn flat(pairs: &[Mark]) -> QList<i32> {
    let numbers = pairs.iter().flat_map(|(a, b)| [units(*a), units(*b)]);
    Indexes(numbers.collect()).to_qt()
}

fn marks(flat: &QList<i32>) -> Vec<Mark> {
    let numbers: Vec<usize> = flat
        .iter()
        .map(|number| usize::try_from(*number).unwrap_or_default())
        .collect();
    let (pairs, _) = numbers.as_chunks::<2>();
    pairs
        .iter()
        .map(|&[start, length]| (start, length))
        .collect()
}

/// A place in a text as Qt counts; a text has no more than Qt's `int` can count.
fn units(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}
