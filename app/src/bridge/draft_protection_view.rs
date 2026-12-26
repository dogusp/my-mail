//! What a writing window says of encryption (ARCHITECTURE §9.13; DESIGN §3.40): the switch, the bar under the tools, who can read it,
//! and what stands above the quote of an encrypted message. Plain Rust, tested without Qt; what is so is the core's
//! ([`WritingProtection`]), and is kept with the mail (`writing_desk.rs`).

use my_mail_core::keys::KeyOver;
use my_mail_core::writing::{
    MailProtection, NewKey, OwnKeyTrouble, ProtectionBar, QuoteNotice, Recipient, WritingProtection,
};

use super::keys_text::{NOT_HERE, PASSPHRASE_GONE, near_day};
use super::message_text::first_name;
use super::protection_text::WRONG_PASSPHRASE;
use super::reading_text::clean;
use super::when::Calendar;
use super::writing_text::mailbox;

/// So many are named; of more it is said how many they are.
const NAMED: usize = 3;

/// What a button does. The words are the names QML knows them by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Encrypt,
    /// "Don't encrypt this message".
    DontOffer,
    /// Without encryption, or without signing.
    Readable,
    RemoveQuote,
    KeepQuote,
    /// Looks for the key of this person.
    Find,
    /// Compares it.
    Compare,
    NewKeys,
    /// The focus goes to the files.
    Files,
    UnlockKeyring,
    Again,
    Settings,
}

impl Act {
    pub(super) const ALL: [Self; 12] = [
        Self::Encrypt,
        Self::DontOffer,
        Self::Readable,
        Self::RemoveQuote,
        Self::KeepQuote,
        Self::Find,
        Self::Compare,
        Self::NewKeys,
        Self::Files,
        Self::UnlockKeyring,
        Self::Again,
        Self::Settings,
    ];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Encrypt => "encrypt",
            Self::DontOffer => "dont-offer",
            Self::Readable => "readable",
            Self::RemoveQuote => "remove-quote",
            Self::KeepQuote => "keep-quote",
            Self::Find => "find",
            Self::Compare => "compare",
            Self::NewKeys => "new-keys",
            Self::Files => "files",
            Self::UnlockKeyring => "unlock-keyring",
            Self::Again => "again",
            Self::Settings => "settings",
        }
    }

    pub(crate) fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|act| act.name() == name)
    }
}

/// The names of the three ways a mail can go.
pub(crate) const fn mode(protection: MailProtection) -> &'static str {
    match protection {
        MailProtection::None => "none",
        MailProtection::Signed => "signed",
        MailProtection::Encrypted => "encrypted",
    }
}

pub(crate) fn mode_of(name: &str) -> Option<MailProtection> {
    [
        MailProtection::None,
        MailProtection::Signed,
        MailProtection::Encrypted,
    ]
    .into_iter()
    .find(|one| mode(*one) == name)
}

/// The bar under the tools, or a notice above the quote. Without words there is none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Said {
    /// "lock", "warning" or "info".
    pub(crate) icon: &'static str,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) actions: Vec<(Act, &'static str)>,
    /// The × at its end, and what it means.
    pub(crate) dismiss: &'static str,
    /// It asks for the passphrase of our key.
    pub(crate) asks: bool,
    pub(crate) busy: bool,
    /// Another one once a passphrase was used, so that nothing typed stays in its field.
    pub(crate) piece: String,
    /// Why the passphrase didn't open it.
    pub(crate) problem: &'static str,
}

fn said(icon: &'static str, text: impl Into<String>, actions: &[(Act, &'static str)]) -> Said {
    Said {
        icon,
        text: text.into(),
        actions: actions.to_vec(),
        ..Said::default()
    }
}

/// What stands around a mail.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Around<'a> {
    /// Who has its drafts: "Microsoft", "iCloud", "the mail server".
    pub(crate) place: &'a str,
    /// What Microsoft takes is known (DESIGN §3.40).
    pub(crate) is_microsoft: bool,
    pub(crate) unlocking: Unlocking,
    /// How often our key was to be opened for this mail.
    pub(crate) attempts: u32,
}

/// How far opening our own key is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Unlocking {
    #[default]
    Nothing,
    /// It was asked for.
    Waits,
    /// The passphrase was another one, or the keyring stayed locked.
    Refused,
}

/// Everything `DraftProtection` shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(crate) struct Face {
    pub(crate) can: bool,
    pub(crate) mode: &'static str,
    /// It is signed without anybody having chosen that.
    pub(crate) signs: bool,
    pub(crate) always: bool,
    pub(crate) can_always: bool,
    pub(crate) bar: Said,
    pub(crate) quote: Said,
}

/// The keys nobody compared that the bar names.
pub(crate) fn new_keys(bar: &ProtectionBar) -> Vec<String> {
    match bar {
        ProtectionBar::AskFirst(new) => new.iter().map(|one| one.key.clone()).collect(),
        _ => Vec::new(),
    }
}

/// Whom the buttons of the bar are about: the first who is named.
pub(crate) fn about(bar: &ProtectionBar) -> Option<&Recipient> {
    match bar {
        ProtectionBar::Missing(who) => who.first(),
        ProtectionBar::AskFirst(new) => new.first().map(|one| &one.person),
        ProtectionBar::NoCommonWay { certificate, key } => {
            fewer(certificate, key).first().or_else(|| {
                // It is the account that has the other.
                certificate.first().or_else(|| key.first())
            })
        }
        _ => None,
    }
}

/// The side the user can do something about: the one with fewer people.
fn fewer<'a>(certificate: &'a [Recipient], key: &'a [Recipient]) -> &'a [Recipient] {
    if certificate.len() <= key.len() {
        certificate
    } else {
        key
    }
}

/// First names, where they tell these people apart.
pub(crate) fn first_names(who: &[Recipient]) -> Vec<String> {
    let first: Vec<String> = who
        .iter()
        .map(|one| clean(first_name(&mailbox(one))))
        .collect();
    let is_shared = |name: &String| first.iter().filter(|other| *other == name).count() > 1;
    first
        .iter()
        .zip(who)
        .map(|(name, one)| {
            if is_shared(name) {
                full_name(one)
            } else {
                name.clone()
            }
        })
        .collect()
}

fn full_name(who: &Recipient) -> String {
    clean(who.label())
}

/// "Priya, Lena and you".
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "Priya, Lena and 4 more".
pub(crate) fn some(names: &[String]) -> String {
    if names.len() <= NAMED {
        return joined(names);
    }
    let shown = names[..NAMED - 1].join(", ");
    format!("{shown} and {} more", names.len() + 1 - NAMED)
}

fn everybody(readers: &[Recipient], separate: &[Recipient], is_subject_readable: bool) -> Said {
    let all: Vec<Recipient> = readers.iter().chain(separate).cloned().collect();
    let mut text = if all.len() <= NAMED {
        let mut names = first_names(&all);
        names.push("you".to_owned());
        format!("Only {} can read the text and files.", joined(&names))
    } else {
        format!("All {} can read it.", all.len())
    };
    if is_subject_readable {
        text.push_str(" The subject stays readable on the way.");
    }
    match first_names(separate).as_slice() {
        [] => {}
        [one] => {
            text += " ";
            text += one;
            text += " gets a separate copy, so nobody sees that ";
            text += one;
            text += " got it.";
        }
        several => {
            text += " ";
            text += &some(several);
            text += " get separate copies, so nobody sees that they got it.";
        }
    }
    said("lock", text, &[])
}

fn offer(who: &[Recipient]) -> Said {
    let names = first_names(who);
    let text = match names.len() {
        1 => format!("{} can read encrypted mail.", names[0]),
        2 => format!("{} can both read encrypted mail.", joined(&names)),
        NAMED => format!("{} can all read encrypted mail.", joined(&names)),
        count => format!("All {count} can read encrypted mail."),
    };
    Said {
        dismiss: "Don't encrypt this message",
        ..said("lock", text, &[(Act::Encrypt, "Encrypt")])
    }
}

const FIND: (Act, &str) = (Act::Find, "Find a key…");
const READABLE: (Act, &str) = (Act::Readable, "Send without encryption");
const UNSIGNED: (Act, &str) = (Act::Readable, "Send without signing");
const SETTINGS: (Act, &str) = (Act::Settings, "Encryption settings…");
const AGAIN: (Act, &str) = (Act::Again, "Try again");

fn missing(who: &[Recipient]) -> Said {
    let names: Vec<String> = who.iter().map(full_name).collect();
    let them = match who {
        [one] if !one.name().is_empty() => first_names(who).remove(0),
        _ => "they".to_owned(),
    };
    let text = format!(
        "my-mail has no key for {}, so {them} couldn't read this.",
        some(&names)
    );
    said("warning", text, &[FIND, READABLE])
}

fn ask_first(new: &[NewKey]) -> Said {
    let who: Vec<_> = new.iter().map(|one| one.person.clone()).collect();
    let names = first_names(&who);
    let text = match names.as_slice() {
        [one] => format!(
            "{one} has a new key that nobody has compared. If it isn't {one}'s, somebody else could read this."
        ),
        several => format!(
            "{} have new keys that nobody has compared. If one isn't theirs, somebody else could read this.",
            some(several)
        ),
    };
    let anyway = if who.len() == 1 {
        "Encrypt with it anyway"
    } else {
        "Encrypt with them anyway"
    };
    let actions = [(Act::Compare, "Compare the key…"), (Act::NewKeys, anyway)];
    said("warning", text, &actions)
}

/// "Priya has a certificate", "Mateo and Nadia have keys".
fn have(who: &[Recipient], one: &str, several: &str) -> String {
    let names = first_names(who);
    if names.len() == 1 {
        format!("{} has {one}", names[0])
    } else {
        format!("{} have {several}", some(&names))
    }
}

fn no_common_way(certificate: &[Recipient], key: &[Recipient]) -> Said {
    let certificates = have(certificate, "a certificate", "certificates");
    let keys = have(key, "a key", "keys");
    let text = match (certificate, key) {
        (_, []) => format!(
            "{certificates}, and your account has a key. One message can't be encrypted for both."
        ),
        ([], _) => format!(
            "{keys}, and your account has a certificate. One message can't be encrypted for both."
        ),
        _ => {
            let both = match (certificate, key) {
                ([_], [_]) => format!("{certificates} and {} a key", first_names(key)[0]),
                _ => format!("{certificates}, {keys}"),
            };
            let who = some(&first_names(fewer(certificate, key)));
            format!(
                "{both}. One message can't be encrypted for both, so write to them separately, or find a key for {who}."
            )
        }
    };
    said("warning", text, &[FIND, READABLE])
}

fn own_key(
    why: OwnKeyTrouble,
    is_signed_only: bool,
    around: &Around<'_>,
    calendar: &Calendar,
) -> Said {
    let (to, done, without) = if is_signed_only {
        ("sign", "signed", UNSIGNED)
    } else {
        ("encrypt", "encrypted", READABLE)
    };
    let to = format!("To {to}, ");
    let busy = around.unlocking == Unlocking::Waits;
    match why {
        OwnKeyTrouble::StoreLocked => Said {
            busy,
            ..said(
                "warning",
                format!("{to}my-mail needs your system's keyring, and it is locked."),
                &[(Act::UnlockKeyring, "Unlock…"), without],
            )
        },
        OwnKeyTrouble::NoStore => Said {
            busy,
            ..said(
                "warning",
                format!("{to}my-mail needs your system's keyring, and none is running."),
                &[AGAIN, without],
            )
        },
        OwnKeyTrouble::Ask(_) => Said {
            asks: true,
            busy,
            piece: around.attempts.to_string(),
            problem: if around.unlocking == Unlocking::Refused {
                WRONG_PASSPHRASE
            } else {
                ""
            },
            ..said("warning", format!("{to}unlock your key."), &[without])
        },
        OwnKeyTrouble::None => said(
            "warning",
            format!("This account has no key, so this can't be {done}."),
            &[SETTINGS, without],
        ),
        OwnKeyTrouble::Broken => said("warning", PASSPHRASE_GONE, &[SETTINGS, without]),
        OwnKeyTrouble::Over {
            over,
            is_certificate,
        } => {
            let key = if is_certificate { "certificate" } else { "key" };
            let what = match over {
                KeyOver::Ended(at) => format!("ended on {}", near_day(calendar, at)),
                KeyOver::Withdrawn {
                    when: Some(at),
                    is_unchecked: false,
                    ..
                } => format!("was withdrawn on {}", near_day(calendar, at)),
                KeyOver::Withdrawn {
                    is_unchecked: false,
                    ..
                } => "was withdrawn".to_owned(),
                KeyOver::Withdrawn { .. } => "may have been withdrawn".to_owned(),
                KeyOver::NotForMail => "isn't for mail".to_owned(),
            };
            let text = format!("Your {key} {what}, so this can't be {done}.");
            said("warning", text, &[SETTINGS, without])
        }
    }
}

fn bar(shown: &WritingProtection, around: &Around<'_>, calendar: &Calendar) -> Said {
    let is_signed_only = shown.wanted == MailProtection::Signed;
    match &shown.bar {
        ProtectionBar::Nothing => Said::default(),
        ProtectionBar::Everybody {
            readers,
            separate,
            is_subject_readable,
        } => everybody(readers, separate, *is_subject_readable),
        ProtectionBar::Offer(who) => offer(who),
        ProtectionBar::AnswerGoesReadable => said(
            "warning",
            "The message you answer was encrypted. Its text is below yours and would now go out readable.",
            &[
                (Act::Encrypt, "Encrypt"),
                (Act::RemoveQuote, "Remove the quote"),
            ],
        ),
        ProtectionBar::Missing(who) => missing(who),
        ProtectionBar::AskFirst(who) => ask_first(who),
        ProtectionBar::NoCommonWay { certificate, key } => no_common_way(certificate, key),
        ProtectionBar::OwnKey(why) => own_key(*why, is_signed_only, around, calendar),
        ProtectionBar::NotHere if is_signed_only => said(
            "warning",
            format!("{NOT_HERE}, so this can't be signed."),
            &[SETTINGS, UNSIGNED],
        ),
        ProtectionBar::NotHere => said(
            "warning",
            format!("{NOT_HERE}, so this can't be encrypted."),
            &[SETTINGS, READABLE],
        ),
        ProtectionBar::TooLarge => {
            let text = if around.is_microsoft {
                "Too large to encrypt: Microsoft takes about 2 MB of files in an encrypted message."
            } else {
                "Too large to encrypt."
            };
            said("warning", text, &[(Act::Files, "Remove a file"), READABLE])
        }
        ProtectionBar::KeysSilent => said(
            "warning",
            "my-mail can't look at your keys now, so this can't be signed.",
            &[AGAIN, UNSIGNED],
        ),
        ProtectionBar::NotSaved => said(
            "warning",
            "Your latest changes aren't saved: my-mail can't encrypt this draft now, and doesn't save it readable. They are only in \
             this window, so keep it open.",
            &[AGAIN],
        ),
        ProtectionBar::ReadableStillThere => said(
            "warning",
            format!(
                "An earlier version of this draft, not encrypted, is still in Drafts at {}. my-mail removes it as soon as it can.",
                around.place
            ),
            &[],
        ),
    }
}

/// `first`: who wrote the message that is answered, if that is known.
fn quote(notice: QuoteNotice, first: Option<&str>) -> Said {
    const OUT: &str = "The encrypted text was left out of your answer.";
    let who = first.unwrap_or("the sender");
    match notice {
        QuoteNotice::Nothing => Said::default(),
        QuoteNotice::IsItFrom => Said {
            title: format!("Is this from {who}?"),
            ..said(
                "warning",
                format!(
                    "Nobody signed this message, so it isn't certain that {who} wrote it. Your answer shows its text to whoever sent \
                     it. If you aren't sure, leave out the quote."
                ),
                &[
                    (Act::RemoveQuote, "Leave out the quote"),
                    (Act::KeepQuote, "Keep it"),
                ],
            )
        },
        QuoteNotice::LeftOutUncertain => said(
            "info",
            format!(
                "{OUT} It isn't certain that {who} wrote it, and the answer could show it to somebody it wasn't written for."
            ),
            &[],
        ),
        QuoteNotice::LeftOutNoKey => said(
            "info",
            "The encrypted text was left out, because this answer goes out readable.",
            &[],
        ),
        QuoteNotice::LeftOutClosed => said("info", OUT, &[]),
    }
}

/// `wanted` is what the user pressed last; `sender` whom an answer goes to.
pub(crate) fn face(
    shown: &WritingProtection,
    wanted: MailProtection,
    sender: Option<&Recipient>,
    around: &Around<'_>,
    calendar: &Calendar,
) -> Face {
    let sender = sender.map(|one| first_names(std::slice::from_ref(one)).remove(0));
    Face {
        can: shown.can,
        mode: mode(wanted),
        signs: shown.signs,
        always: shown.always,
        // It belongs to people who can read it.
        can_always: shown.always
            || (!shown.people.is_empty() && shown.people.iter().all(|(_, can)| *can)),
        // What the core said of before is not said of what was pressed since.
        bar: if wanted == shown.wanted {
            bar(shown, around, calendar)
        } else {
            Said::default()
        },
        quote: quote(shown.quote, sender.as_deref()),
    }
}

/// The sign on the chip of a person: a lock, a warning, or nothing while that isn't known or doesn't matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Mark {
    #[default]
    None,
    CanRead,
    CanNot,
    /// The account's server doesn't send to such an address.
    NoServer,
}

impl Mark {
    pub(crate) fn of(shown: &WritingProtection, who: Option<&Recipient>) -> Self {
        let Some(who) = who.filter(|_| shown.wanted == MailProtection::Encrypted) else {
            return Self::None;
        };
        let address = who.address().as_str();
        let known = shown
            .people
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(address));
        match known {
            None => Self::None,
            Some((_, true)) => Self::CanRead,
            Some((_, false)) => Self::CanNot,
        }
    }

    /// Of a chip that is several people: that one of them can't read it is what matters, and that all of them can.
    pub(crate) fn of_all(shown: &WritingProtection, people: &[Recipient]) -> Self {
        let marks: Vec<Self> = people
            .iter()
            .map(|who| Self::of(shown, Some(who)))
            .collect();
        if marks.contains(&Self::CanNot) {
            Self::CanNot
        } else if marks.is_empty() || marks.contains(&Self::None) {
            Self::None
        } else {
            Self::CanRead
        }
    }

    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::None => "",
            Self::CanRead => "lock",
            Self::CanNot | Self::NoServer => "warning",
        }
    }

    /// What is said after the name.
    pub(crate) const fn spoken_of_all(self) -> &'static str {
        match self {
            Self::None => "",
            Self::CanRead => ", everybody can read this encrypted",
            Self::CanNot => ", somebody has no key and can't read this encrypted",
            Self::NoServer => ", your mail server can't send to somebody in it",
        }
    }

    /// The same of one person.
    pub(crate) const fn spoken(self) -> &'static str {
        match self {
            Self::None => "",
            Self::CanRead => ", can read this encrypted",
            Self::CanNot => ", no key, can't read this encrypted",
            Self::NoServer => ", your mail server can't send to this address",
        }
    }
}

#[cfg(test)]
#[path = "draft_protection_view_tests.rs"]
mod tests;
