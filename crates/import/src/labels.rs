//! Gmail's labels, as Google Takeout writes them into each message (`X-Gmail-Labels`), and the folder they mean.
//!
//! The words Gmail uses for its own labels are in the language of the account, nothing in the file says which one that
//! is, and Google does not document them. So there are three kinds of words here:
//!
//! - **proven**: seen in what Takeout wrote, or used by a program that reads such files. They are believed.
//! - **guessed**: Google's words in Gmail and its help, or a list somebody else guessed. They are used, and
//!   the caller is told that they are a guess ([`Question`]).
//! - **not known**: where the language of a message is not known, or not all of it, every label it has is asked about.
//!
//! The language is found for each message alone, so that a look and a later reading always agree. Only what is asked
//! depends on the whole file.
//!
//! Where the words are from (read on 2026-12-23):
//!
//! - German, Spanish, Catalan: `github.com/rgladwell/imap-upload`, `imap_upload.py`.
//! - French: `github.com/ldidry/gmail-mbox-to-imap`; `Archivés` and `Envoyé` by a real export according to
//!   `github.com/rustmailer/bichon`, `crates/cli/src/mbox/gmail.rs`.
//! - Swedish: a real header, `github.com/retupmoca/p6-Email-MIME`, `t/test-mails/multiline-encoded`.
//! - The guesses: `support.google.com/mail/answer/7401`, `1366858` and `5904` with `hl=` each language, and the list in
//!   bichon, which calls itself a best effort (its Swedish word for "Opened" is not the one of the real header).

use std::collections::{HashMap, HashSet};

use crate::found::{AskedLabel, Labels, Means, Question, Role, State};

/// Labels of one message that are looked at.
const MAX_LABELS: usize = 1000;
/// Bytes of the labels that are asked about.
const MAX_ASKED: usize = 1024 * 1024;
/// Bytes of the labels that are folders.
const MAX_KEPT: usize = 8 * 1024 * 1024;

/// The words of one language.
struct Language {
    proven: &'static [(&'static str, Means)],
    guessed: &'static [(&'static str, Means)],
    /// What Gmail's own sorting begins with: `Category Updates`.
    category: Option<&'static str>,
    /// Deleted, junk and unread are proven: a label that is not known is then one of the person's own.
    is_sure: bool,
}

use Means::{Deleted, Drafts, Folder, Junk, Nothing, Sent, Starred, Unread};

/// At most 32: see [`Set`].
const LANGUAGES: [Language; 17] = [
    // English
    Language {
        proven: &[
            ("Inbox", Folder),
            ("Trash", Deleted),
            ("Spam", Junk),
            ("Sent", Sent),
            ("Drafts", Drafts),
            ("Draft", Drafts),
            ("Unread", Unread),
            ("Starred", Starred),
            ("Opened", Nothing),
            ("Important", Nothing),
            ("Archived", Nothing),
        ],
        // In Britain.
        guessed: &[("Bin", Deleted)],
        category: Some("Category"),
        is_sure: true,
    },
    // German
    Language {
        proven: &[
            ("Posteingang", Folder),
            ("Papierkorb", Deleted),
            ("Spam", Junk),
            ("Gesendet", Sent),
            ("Entwürfe", Drafts),
            ("Ungelesen", Unread),
            ("Geöffnet", Nothing),
            ("Wichtig", Nothing),
        ],
        guessed: &[("Markiert", Starred), ("Archiviert", Nothing)],
        category: Some("Kategorie"),
        is_sure: true,
    },
    // Spanish
    Language {
        proven: &[
            ("Recibidos", Folder),
            ("Papelera", Deleted),
            ("Spam", Junk),
            ("Enviados", Sent),
            ("Borradores", Drafts),
            ("No leídos", Unread),
            ("Abierto", Nothing),
            ("Importante", Nothing),
        ],
        guessed: &[
            ("Destacados", Starred),
            ("Abiertos", Nothing),
            ("Archivados", Nothing),
        ],
        category: Some("Categoría"),
        is_sure: true,
    },
    // Catalan
    Language {
        proven: &[
            ("Safata d'entrada", Folder),
            ("Paperera", Deleted),
            ("Enviats", Sent),
            ("Esborranys", Drafts),
            ("No llegits", Unread),
            ("Oberts", Nothing),
            ("Importants", Nothing),
        ],
        guessed: &[
            ("Correu brossa", Junk),
            ("Spam", Junk),
            ("Destacats", Starred),
        ],
        category: Some("Categoria"),
        is_sure: false,
    },
    // French
    Language {
        proven: &[
            ("Boîte de réception", Folder),
            ("Spam", Junk),
            ("Messages envoyés", Sent),
            ("Envoyé", Sent),
            ("Brouillons", Drafts),
            ("Non lus", Unread),
            ("Important", Nothing),
            ("Archivés", Nothing),
        ],
        guessed: &[
            ("Corbeille", Deleted),
            ("Messages suivis", Starred),
            ("Ouverts", Nothing),
        ],
        category: None,
        is_sure: false,
    },
    // Swedish
    Language {
        proven: &[
            ("Öppnat", Nothing),
            ("Viktigt", Nothing),
            ("Arkiverat", Nothing),
        ],
        guessed: &[
            ("Inkorg", Folder),
            ("Inkorgen", Folder),
            ("Papperskorgen", Deleted),
            ("Skräppost", Junk),
            ("Skickade", Sent),
            ("Olästa", Unread),
            ("Stjärnmärkt", Starred),
        ],
        category: Some("Kategorin"),
        is_sure: false,
    },
    // Turkish
    guessed(&[
        ("Gelen Kutusu", Folder),
        ("Çöp Kutusu", Deleted),
        ("Spam", Junk),
        ("Gönderilmiş", Sent),
        ("Okunmamış", Unread),
        ("Yıldızlı", Starred),
        ("Açıldı", Nothing),
        ("Arşivlendi", Nothing),
    ]),
    // Italian
    guessed(&[
        ("Posta in arrivo", Folder),
        ("Cestino", Deleted),
        ("Spam", Junk),
        ("Inviati", Sent),
        ("Non letti", Unread),
        ("Speciali", Starred),
        ("Aperti", Nothing),
        ("Archiviati", Nothing),
    ]),
    // Portuguese
    guessed(&[
        ("Caixa de entrada", Folder),
        ("Lixeira", Deleted),
        ("Spam", Junk),
        ("Enviados", Sent),
        ("Não lidos", Unread),
        ("Com estrela", Starred),
        ("Abertos", Nothing),
        ("Arquivados", Nothing),
    ]),
    // Dutch
    guessed(&[
        ("Inbox", Folder),
        ("Postvak IN", Folder),
        ("Prullenbak", Deleted),
        ("Spam", Junk),
        ("Verzonden items", Sent),
        ("Ongelezen", Unread),
        ("Met ster", Starred),
        ("Geopend", Nothing),
        ("Gearchiveerd", Nothing),
    ]),
    // Danish
    guessed(&[
        ("Indbakke", Folder),
        ("Papirkurv", Deleted),
        ("Spam", Junk),
        ("Sendt", Sent),
        ("Ulæst", Unread),
        ("Stjernemarkeret", Starred),
        ("Åbnet", Nothing),
        ("Arkiveret", Nothing),
    ]),
    // Norwegian
    guessed(&[
        ("Innboks", Folder),
        ("Papirkurv", Deleted),
        ("Søppelpost", Junk),
        ("Sendt", Sent),
        ("Ulest", Unread),
        ("Stjernemerket", Starred),
        ("Åpnet", Nothing),
        ("Arkivert", Nothing),
    ]),
    // Finnish
    guessed(&[
        ("Postilaatikko", Folder),
        ("Saapuneet", Folder),
        ("Roskakori", Deleted),
        ("Roskasisältö", Junk),
        ("Lähetetyt", Sent),
        ("Lukemattomat", Unread),
        ("Tähdelliset", Starred),
        ("Avatut", Nothing),
        ("Arkistoidut", Nothing),
    ]),
    // Polish
    guessed(&[
        ("Odebrane", Folder),
        ("Kosz", Deleted),
        ("Spam", Junk),
        ("Wysłane", Sent),
        ("Nieprzeczytane", Unread),
        ("Oznaczone gwiazdką", Starred),
        ("Otworzone", Nothing),
        ("Zarchiwizowane", Nothing),
    ]),
    // Czech
    guessed(&[
        ("Doručená pošta", Folder),
        ("Koš", Deleted),
        ("Spam", Junk),
        ("Odeslané", Sent),
        ("Nepřečtené", Unread),
        ("S hvězdičkou", Starred),
        ("S\u{a0}hvězdičkou", Starred),
        ("Otevřené", Nothing),
        ("Archivováno", Nothing),
    ]),
    // Russian
    guessed(&[
        ("Входящие", Folder),
        ("Корзина", Deleted),
        ("Спам", Junk),
        ("Отправленные", Sent),
        ("Непрочитанные", Unread),
        ("Помеченные", Starred),
        ("Открытые", Nothing),
        ("В архиве", Nothing),
    ]),
    // Ukrainian
    guessed(&[
        ("Вхідні", Folder),
        ("Кошик", Deleted),
        ("Спам", Junk),
        ("Надіслані", Sent),
        ("Непрочитані", Unread),
        ("Із зірочкою", Starred),
        ("Відкриті", Nothing),
        ("В архіві", Nothing),
    ]),
];

const fn guessed(words: &'static [(&'static str, Means)]) -> Language {
    Language {
        proven: &[],
        guessed: words,
        category: None,
        is_sure: false,
    }
}

impl Language {
    /// What a label means, and whether that is proven.
    fn means(&self, label: &str) -> Option<(Means, bool)> {
        let of = |words: &[(&str, Means)]| {
            let word = words.iter().find(|(word, _)| *word == label);
            word.map(|(_, means)| *means)
        };
        let is_category = || {
            let rest = self
                .category
                .and_then(|category| label.strip_prefix(category));
            // Programs that read such files have seen all three.
            rest.is_some_and(|rest| rest.starts_with([' ', '_', ':']))
        };
        of(self.proven)
            .or_else(|| is_category().then_some(Nothing))
            .map(|means| (means, true))
            .or_else(|| of(self.guessed).map(|means| (means, false)))
    }
}

/// What a folder with this name is, if it is one of Gmail's own in any language, whatever its case; and whether that is
/// proven.
pub(crate) fn means_of_name(name: &str) -> Option<(Means, bool)> {
    let name = name.to_lowercase();
    let find = |words: fn(&Language) -> &'static [(&'static str, Means)]| {
        let mut all = LANGUAGES.iter().flat_map(words);
        let word = all.find(|(word, _)| word.to_lowercase() == name);
        word.map(|(_, means)| *means)
    };
    let proven = find(|language| language.proven).map(|means| (means, true));
    proven.or_else(|| find(|language| language.guessed).map(|means| (means, false)))
}

pub(crate) const fn role_of(means: Means) -> Option<Role> {
    match means {
        Deleted => Some(Role::Deleted),
        Junk => Some(Role::Junk),
        Sent => Some(Role::Sent),
        Drafts => Some(Role::Drafts),
        Unread | Starred | Nothing | Folder => None,
    }
}

/// Languages, one bit for each.
type Set = u32;

const ALL: Set = (1 << LANGUAGES.len()) - 1;

fn languages(set: Set) -> impl Iterator<Item = &'static Language> {
    let is_in = move |(index, _): &(usize, _)| set & (1 << index) != 0;
    LANGUAGES
        .iter()
        .enumerate()
        .filter(is_in)
        .map(|(_, language)| language)
}

/// The languages most labels of a message are in; all of them if none of the words is known.
fn languages_of(labels: &[String]) -> Set {
    let known = |language: &Language| {
        let known = labels
            .iter()
            .filter(|label| language.means(label).is_some());
        known.count()
    };
    let counts = LANGUAGES.each_ref().map(known);
    let most = counts.iter().max();
    counts
        .iter()
        .enumerate()
        .filter(|(_, count)| Some(*count) == most)
        .fold(0, |set, (index, _)| set | 1 << index)
}

/// What a label means where the language is one of `set`, and whether that is certain: one of them proves it, and it
/// is a word of Gmail's in all of them.
fn means(label: &str, set: Set, answers: &Labels) -> Option<(Means, bool)> {
    if let Some(means) = answers.get(label) {
        return Some((means, true));
    }
    let all = || languages(set).map(|language| language.means(label));
    let proven = all().flatten().find(|(_, is_proven)| *is_proven);
    let (means, is_proven) = proven.or_else(|| all().flatten().next())?;
    Some((means, is_proven && all().all(|means| means.is_some())))
}

/// Takes the value of the field apart: labels between commas, one with a comma in quotes.
#[must_use]
pub fn split(value: &str) -> Vec<String> {
    let mut labels = Vec::new();
    let mut label = String::new();
    let mut is_quoted = false;
    for character in value.chars().chain([',']) {
        match character {
            '"' => is_quoted = !is_quoted,
            ',' if !is_quoted => {
                let whole = label.trim();
                if !whole.is_empty() {
                    labels.push(whole.to_owned());
                }
                label.clear();
                if labels.len() == MAX_LABELS {
                    return labels;
                }
            }
            other => label.push(other),
        }
    }
    // A quote that never ends.
    if !label.trim_end_matches(',').trim().is_empty() {
        labels.push(label.trim_end_matches(',').trim().to_owned());
    }
    labels
}

/// What the labels of a message say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sense {
    /// The label that is its folder, by its place.
    pub(crate) folder: Option<usize>,
    /// The others that are folders, by their places.
    others: Vec<usize>,
    pub(crate) state: State,
    set: Set,
    /// What is not certain, by its place.
    unsure: Vec<(usize, Option<Means>)>,
}

/// Finds out what the labels of a message mean. The folder is that of deleted mail or junk if it has it, so that such
/// mail is never taken for something else, otherwise the first that is one.
pub(crate) fn understand(labels: &[String], answers: &Labels) -> Sense {
    let set = languages_of(labels);
    let all: Vec<_> = labels
        .iter()
        .map(|label| means(label, set, answers))
        .collect();
    let has = |means| all.iter().flatten().any(|(own, _)| *own == means);
    let is_sure = languages(set).all(|language| language.is_sure);
    let known = || {
        all.iter()
            .map(|means| means.map(|(means, _)| means))
            .enumerate()
    };
    let folders =
        || known().filter(|(_, means)| !matches!(means, Some(Unread | Starred | Nothing)));
    let folder = known()
        .find(|(_, means)| matches!(means, Some(Deleted | Junk)))
        .or_else(|| folders().next())
        .map(|(index, _)| index);
    let others = folders().map(|(index, _)| index);
    let unsure = all.iter().enumerate().filter_map(|(index, own)| match own {
        None => (!is_sure).then_some((index, None)),
        Some((means, false)) => Some((index, Some(*means))),
        Some((_, true)) => None,
    });
    Sense {
        folder,
        others: others.filter(|index| Some(*index) != folder).collect(),
        state: State {
            is_read: !has(Unread),
            is_flagged: has(Starred),
            is_answered: false,
            is_draft: has(Drafts),
        },
        set,
        unsure: unsure.collect(),
    }
}

impl Sense {
    /// The labels that are folders too, beside the one it is filed under.
    pub(crate) fn others<'a>(&self, labels: &'a [String]) -> impl Iterator<Item = &'a String> {
        let others = labels.iter().enumerate();
        others
            .filter(|(index, _)| self.others.contains(index))
            .map(|(_, label)| label)
    }

    /// What the folder of a label of this message is used for.
    pub(crate) fn role(&self, label: &str, answers: &Labels) -> Option<Role> {
        role_of(means(label, self.set, answers)?.0)
    }
}

/// Collects what has to be asked about a file.
#[derive(Default)]
pub(crate) struct Doubts {
    /// How often each label is not certain, where the language is one of these.
    labels: HashMap<String, HashMap<Set, (u64, Option<Means>)>>,
    bytes: usize,
    are_some_missing: bool,
    /// How often each label is the folder of a message, by the languages of the message and what it means there.
    folders: HashMap<String, HashMap<(Set, Option<Role>), u64>>,
    kept: usize,
    /// Messages in one language alone or in none that is known. Others say nothing: `Spam` is a word in many.
    telling: u64,
    of_language: [u64; LANGUAGES.len()],
}

impl Doubts {
    pub(crate) fn add(&mut self, labels: &[String], sense: &Sense, answers: &Labels) {
        if labels.is_empty() {
            return;
        }
        self.telling += u64::from(sense.set.is_power_of_two() || sense.set == ALL);
        if sense.set.is_power_of_two()
            && let Some(count) = self
                .of_language
                .get_mut(sense.set.trailing_zeros() as usize)
        {
            *count += 1;
        }
        if let Some(label) = sense.folder.and_then(|index| labels.get(index))
            && answers.get(label).is_none()
        {
            self.add_folder(label, sense, answers);
        }
        for (index, guess) in &sense.unsure {
            let Some(label) = labels.get(*index) else {
                continue;
            };
            if !self.labels.contains_key(label) {
                if self.bytes + label.len() > MAX_ASKED {
                    self.are_some_missing = true;
                    continue;
                }
                self.bytes += label.len();
            }
            let own = self.labels.entry(label.clone()).or_default();
            own.entry(sense.set).or_insert((0, *guess)).0 += 1;
        }
    }

    fn add_folder(&mut self, label: &str, sense: &Sense, answers: &Labels) {
        if !self.folders.contains_key(label) {
            if self.kept + label.len() > MAX_KEPT {
                self.are_some_missing = true;
                return;
            }
            self.kept += label.len();
        }
        let own = self.folders.entry(label.to_owned()).or_default();
        *own.entry((sense.set, sense.role(label, answers)))
            .or_insert(0) += 1;
    }

    /// What is to be asked, the most frequent label first. If most of the file is in one language that is known well,
    /// messages with too few words of it are taken to be in it too.
    pub(crate) fn question(self) -> Option<Question> {
        let main = self
            .of_language
            .iter()
            .zip(&LANGUAGES)
            .position(|(count, language)| language.is_sure && *count > self.telling / 2);
        let main = main.map(|index| 1 << index);
        let is_settled = |label: &str, set: Set, guess: Option<Means>| {
            let own = main.filter(|main| set & main != 0);
            own.is_some_and(|main| match means(label, main, &Labels::default()) {
                // One of the person's own, if it isn't a word of Gmail's in another language.
                None => guess.is_none(),
                Some((means, is_certain)) => is_certain && Some(means) == guess,
            })
        };
        let mut labels: Vec<AskedLabel> = Vec::new();
        for (label, sets) in self.labels {
            let open = sets
                .into_iter()
                .filter(|(set, (_, guess))| !is_settled(&label, *set, *guess));
            let (mut count, mut guess) = (0, None);
            for (_, (own, means)) in open {
                count += own;
                guess = guess.max(means);
            }
            if count > 0 {
                labels.push(AskedLabel {
                    label,
                    count,
                    guess,
                });
            }
        }
        // Every message can have a label of its own, so nobody goes through the list for each of them.
        let asked: HashSet<String> = labels.iter().map(|own| own.label.clone()).collect();
        // One that is deleted mail in some messages and not in others, or only in a language the file is not in:
        // `Papierkorb` where everything else is English.
        for (label, kinds) in self.folders {
            let roles = kinds.keys().map(|(_, role)| *role);
            let guess = roles.clone().find_map(|role| match role {
                Some(Role::Deleted) => Some(Deleted),
                Some(Role::Junk) => Some(Junk),
                _ => None,
            });
            let is_mixed = roles.collect::<HashSet<_>>().len() > 1;
            let is_foreign = main.is_some_and(|main| kinds.keys().all(|(set, _)| set & main == 0));
            if guess.is_some() && (is_mixed || is_foreign) && !asked.contains(&label) {
                labels.push(AskedLabel {
                    label,
                    count: kinds.values().sum(),
                    guess,
                });
            }
        }
        labels.sort_by(|a, b| (b.count, &a.label).cmp(&(a.count, &b.label)));
        (!labels.is_empty() || self.are_some_missing).then_some(Question {
            labels,
            are_all: !self.are_some_missing,
        })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn sense(value: &str) -> (Vec<String>, Sense) {
        let labels = split(value);
        let sense = understand(&labels, &Labels::default());
        (labels, sense)
    }

    fn folder_of(value: &str) -> Option<(String, Option<Role>)> {
        let (labels, sense) = sense(value);
        let label = &labels[sense.folder?];
        Some((label.clone(), sense.role(label, &Labels::default())))
    }

    fn asked_with(values: &[&str], answers: &Labels) -> Vec<(String, u64, Option<Means>)> {
        let mut doubts = Doubts::default();
        for value in values {
            let labels = split(value);
            doubts.add(&labels, &understand(&labels, answers), answers);
        }
        let question = doubts.question();
        assert!(question.as_ref().is_none_or(|question| question.are_all));
        let labels = question.map(|question| question.labels).unwrap_or_default();
        let labels = labels.into_iter();
        labels
            .map(|asked| (asked.label, asked.count, asked.guess))
            .collect()
    }

    fn asked(values: &[&str]) -> Vec<(String, u64, Option<Means>)> {
        asked_with(values, &Labels::default())
    }

    #[test]
    fn labels_are_taken_apart() {
        assert_eq!(
            split("Inbox,Work/Travel, Opened"),
            ["Inbox", "Work/Travel", "Opened"]
        );
        assert_eq!(split("\"Rome, May\",Inbox"), ["Rome, May", "Inbox"]);
        assert_eq!(split(" , ,"), [""; 0]);
        assert_eq!(split("Inbox,\"Rome, May"), ["Inbox", "Rome, May"]);
        assert_eq!(split(&"a,".repeat(2000)).len(), 1000);
    }

    #[test]
    fn the_folder_of_a_message() {
        for (value, expected, role) in [
            ("Important,Opened,Work,Inbox", Some("Work"), None),
            ("Inbox,Work,Unread", Some("Inbox"), None),
            ("Category Updates,Archived", None, None),
            ("Work,Trash", Some("Trash"), Some(Role::Deleted)),
            ("Work,Spam", Some("Spam"), Some(Role::Junk)),
            ("Sent,Opened", Some("Sent"), Some(Role::Sent)),
            (
                "Rechnung,Papierkorb,Geöffnet",
                Some("Papierkorb"),
                Some(Role::Deleted),
            ),
            ("Kategorie_Werbung,Archiviert,Geöffnet", None, None),
            ("Categoría: Social,Abierto", None, None),
            ("Papelera,No leídos", Some("Papelera"), Some(Role::Deleted)),
            ("Paperera", Some("Paperera"), Some(Role::Deleted)),
            (
                "Messages envoyés,Archivés",
                Some("Messages envoyés"),
                Some(Role::Sent),
            ),
            (
                "Fatura,Çöp Kutusu,Açıldı",
                Some("Çöp Kutusu"),
                Some(Role::Deleted),
            ),
            ("ゴミ箱,未読", Some("ゴミ箱"), None),
            ("", None, None),
        ] {
            let expected = expected.map(|name| (name.to_owned(), role));
            assert_eq!(folder_of(value), expected, "{value}");
        }
    }

    #[test]
    fn labels_say_how_a_message_is() {
        let of = |value| sense(value).1.state;
        assert!(!of("Inbox,Unread").is_read);
        assert!(!of("Posteingang,Ungelesen").is_read);
        assert!(!of("Gelen Kutusu,Okunmamış").is_read);
        let read = of("Inbox,Starred");
        assert!(read.is_read && read.is_flagged && !read.is_draft);
        assert!(of("Drafts").is_draft && of("Entwürfe,Geöffnet").is_draft);
    }

    /// The header of p6-Email-MIME, in which Swedish was seen.
    #[test]
    fn swedish_as_it_was_seen() {
        let value = "Arkiverat,Viktigt,Öppnat,Kategorin Personligt,mina/listor";
        assert_eq!(folder_of(value), Some(("mina/listor".to_owned(), None)));
        assert_eq!(asked(&[value]), [("mina/listor".to_owned(), 1, None)]);
    }

    #[test]
    fn nothing_is_asked_in_a_language_that_is_known_well() {
        for values in [
            &["Inbox,Work,Unread", "Trash", "Work,Spam", "Work", "Spam"][..],
            &[
                "Posteingang,Rechnung,Ungelesen",
                "Papierkorb",
                "Spam,Rechnung",
            ],
            &["Recibidos,Facturas,Abierto", "Papelera,No leídos"],
            &[""],
            &[],
        ] {
            assert_eq!(asked(values), [], "{values:?}");
        }
    }

    #[test]
    fn a_guess_is_asked_about() {
        let turkish = [
            "Fatura,Çöp Kutusu,Açıldı",
            "Gelen Kutusu,Açıldı",
            "Çöp Kutusu",
        ];
        let own = |label: &str, count, guess| (label.to_owned(), count, guess);
        assert_eq!(
            asked(&turkish),
            [
                own("Açıldı", 2, Some(Nothing)),
                own("Çöp Kutusu", 2, Some(Deleted)),
                own("Fatura", 1, None),
                own("Gelen Kutusu", 1, Some(Folder)),
            ]
        );
        // What the person says holds, and is not asked again.
        let mut answers = Labels::default();
        for (label, means) in [
            ("Açıldı", Nothing),
            ("Çöp Kutusu", Folder),
            ("Fatura", Junk),
            ("Gelen Kutusu", Folder),
        ] {
            answers.insert(label.to_owned(), means);
        }
        assert_eq!(asked_with(&turkish, &answers), []);
        let labels = split(turkish[0]);
        let sense = understand(&labels, &answers);
        assert_eq!(sense.folder, Some(0));
        assert_eq!(sense.role("Fatura", &answers), Some(Role::Junk));
        assert_eq!(sense.role("Çöp Kutusu", &answers), None);
    }

    #[test]
    fn every_label_of_an_unknown_language_is_asked_about() {
        let own = |label: &str, count| (label.to_owned(), count, None);
        assert_eq!(
            asked(&["ゴミ箱,開封済み", "受信トレイ,未読", "ゴミ箱"]),
            [
                own("ゴミ箱", 2),
                own("受信トレイ", 1),
                own("未読", 1),
                own("開封済み", 1)
            ]
        );
        // Not even a word of a language that is known well makes the file one of it.
        let asked = asked(&["ゴミ箱", "受信トレイ", "Important,Inbox"]);
        assert_eq!(asked.len(), 2);
    }

    #[test]
    fn a_word_that_is_deleted_mail_elsewhere_is_asked_about() {
        let english = ["Inbox,Opened", "Sent,Opened", "Inbox,Unread"];
        for (value, label) in [("Archived,Papelera", "Papelera"), ("Bin,Opened", "Bin")] {
            let mut values = english.to_vec();
            values.push(value);
            assert_eq!(asked(&values), [(label.to_owned(), 1, Some(Deleted))]);
        }
        // Where the message is clearly English, it is a label of the person's own.
        assert_eq!(asked(&["Inbox,Opened,Papelera"]), []);
        assert_eq!(
            folder_of("Inbox,Opened,Papelera"),
            Some(("Inbox".to_owned(), None))
        );
    }

    #[test]
    fn a_label_that_is_deleted_mail_only_in_some_messages_is_asked_about() {
        let own = |label: &str, count, guess| vec![(label.to_owned(), count, guess)];
        let mixed = ["Opened,Archived,Papierkorb", "Papierkorb", "Papierkorb"];
        assert_eq!(asked(&mixed), own("Papierkorb", 3, Some(Deleted)));
        let mut answers = Labels::default();
        answers.insert("Papierkorb".to_owned(), Folder);
        assert_eq!(asked_with(&mixed, &answers), []);
        // Everything else is English, so it can hardly be Gmail's.
        let english = ["Inbox,Opened", "Sent,Opened", "Inbox,Unread"];
        let with = |value| [&english[..], &[value]].concat();
        assert_eq!(
            asked(&with("Papierkorb")),
            own("Papierkorb", 1, Some(Deleted))
        );
        for means in [Deleted, Folder] {
            answers.insert("Papierkorb".to_owned(), means);
            assert_eq!(asked_with(&with("Papierkorb"), &answers), []);
        }
        assert_eq!(asked(&with("Gesendet")), []);
        assert_eq!(asked(&with("Trash")), []);
        // A label that is not known, in a message that is not English either.
        let words = asked(&with("Fatura,Çöp Kutusu,Açıldı"));
        assert!(words.contains(&("Fatura".to_owned(), 1, None)));
    }

    #[test]
    fn too_many_labels_are_said_to_be_too_many() {
        let mut doubts = Doubts::default();
        for letter in ["ä", "ö", "ü"] {
            let labels = [letter.repeat(MAX_ASKED / 5)];
            let answers = Labels::default();
            doubts.add(&labels, &understand(&labels, &answers), &answers);
            let answers = Labels::default();
            doubts.add(&labels, &understand(&labels, &answers), &answers);
        }
        let question = doubts.question().unwrap();
        assert!(!question.are_all);
        let counts = question.labels.iter().map(|asked| asked.count);
        assert_eq!(counts.collect::<Vec<_>>(), [2, 2]);
        assert!(!format!("{question:?}").contains('ä'));
    }

    /// Each message has a label of its own, and all of them are both asked about and folders.
    #[test]
    fn many_labels_are_not_gone_through_for_each_other() {
        let count = 120_000;
        let since = std::time::Instant::now();
        let mut doubts = Doubts::default();
        for at in 0..count {
            let labels = [format!("{at:06}")];
            let answers = Labels::default();
            doubts.add(&labels, &understand(&labels, &answers), &answers);
        }
        let question = doubts.question().unwrap();
        assert!(question.are_all && question.labels.len() == count);
        assert!(since.elapsed().as_secs() < 30, "{:?}", since.elapsed());
    }

    #[test]
    fn a_word_has_one_meaning_in_a_language() {
        for language in &LANGUAGES {
            let words = language.proven.iter().chain(language.guessed);
            let all: Vec<_> = words.map(|(word, _)| *word).collect();
            let different: std::collections::HashSet<_> = all.iter().collect();
            assert_eq!(all.len(), different.len(), "{all:?}");
            for needed in [Deleted, Junk, Unread] {
                let has = |words: &[(&str, Means)]| words.iter().any(|(_, means)| *means == needed);
                assert!(has(language.proven) || has(language.guessed));
                assert!(!language.is_sure || has(language.proven));
            }
        }
    }

    proptest! {
        #[test]
        fn no_label_is_empty_or_has_space_around_it(value in "[a, \"é]{0,40}") {
            for label in split(&value) {
                prop_assert!(!label.is_empty() && label.trim() == label);
            }
        }

        #[test]
        fn a_message_of_known_words_alone_always_has_a_language(value in "(Inbox|Spam|Papelera|Kosz|x|,){0,8}") {
            let (labels, sense) = sense(&value);
            prop_assert!(sense.set != 0);
            prop_assert!(sense.folder.is_none_or(|index| index < labels.len()));
        }
    }
}
