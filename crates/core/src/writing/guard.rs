//! How the mails that are open are to go out: signed, encrypted, or as they are (`docs/DESIGN.md` §3.40).
//!
//! - **Encrypt is on by itself in two cases only**: the answer to an encrypted message, and when everybody is marked "Always encrypt". What the
//!   user decided is never changed by either.
//! - **Only "Send without encryption" and the user's own switch take it off.** Another account, another recipient or a key that is gone leave
//!   it on, and then Send stops.
//! - What could be is asked of the keys whenever the people, the account or the keys change, and **Send waits for the answer** that belongs
//!   to what stands there now. Whoever is asked again when the mail is made ([`super::seal`]).

use std::collections::HashSet;

use my_mail_compose::{AnswerKind, Original, Recipient, RecipientList};
use my_mail_model::{DraftId, HIDDEN_SUBJECT, Subject, address_key};
use my_mail_store::{KeyKind, Protection};
use serde::{Deserialize, Serialize};
use tokio::time::{Duration, Instant};

use super::hub::{Hub, Report, Window};
use super::protecting::kind_of;
use super::view::{
    ComposeId, MailProtection, MailTask, NewKey, OwnKeyTrouble, ProtectionBar, QuoteNotice,
    TypedPassphrase, WritingCommand, WritingEvent, WritingProtection,
};
use crate::keys::{NoPassphrase, NoStore, OwnKeyId};
use crate::mail::Mailbox;
use crate::protection::{NotProtected, OwnState, Reading, Standing, Wish};
use crate::reading::{Problem, ProblemReason};

/// What is kept of it with a draft. How it is to go out stands in a column of its own.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq, Debug)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(super) struct Kept {
    /// The user decided, so nothing changes it by itself.
    pub(super) is_decided: bool,
    /// Whether everybody was marked "Always encrypt" when the user decided, or nobody knew.
    pub(super) is_marked_decided: bool,
    /// "Don't encrypt this message."
    pub(super) is_refused: bool,
    /// It quotes an encrypted message, or has files of one.
    pub(super) is_secret: bool,
    /// Those of its files that are of one.
    pub(super) secret_files: Vec<i64>,
    /// It answers an encrypted message, of which nothing is quoted.
    pub(super) left_out: Option<LeftOut>,
    /// Nobody signed what it quotes, and the user has not said that the quote stays.
    pub(super) is_unsigned: bool,
    /// It answers an encrypted message.
    pub(super) is_answer: bool,
    /// How that was encrypted: S/MIME, or else `OpenPGP`.
    pub(super) answers_smime: Option<bool>,
    /// The keys the user agreed to though nobody compared them.
    pub(super) agreed_keys: Vec<String>,
    /// It answers a message that says only inside what it is about.
    pub(super) hidden_subject: Option<HiddenSubject>,
}

/// How long after the subject was covered a key press may still belong to the text that stood there before.
const LATE_PRESS: Duration = Duration::from_secs(1);

/// `original`, saying nothing of what it is about.
pub(super) fn covered<'a>(original: &Original<'a>) -> Original<'a> {
    Original {
        subject: Subject::new(HIDDEN_SUBJECT),
        ..original.clone()
    }
}

/// The subject of an answer to a message that hides its own. **It leaves this computer only in a mail that hides it, too.**
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub(super) struct HiddenSubject {
    /// What that message is about, without "Re:".
    real: String,
    /// The answer's while it is hidden.
    inside: String,
    /// The answer's wherever others can read it.
    outside: String,
}

impl std::fmt::Debug for HiddenSubject {
    /// Without what it says.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HiddenSubject")
    }
}

fn words_in(text: &str) -> Vec<String> {
    let words = text.split(|letter: char| !letter.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

impl HiddenSubject {
    /// Of an answer to `original`, whose subject is the hidden one.
    pub(super) fn of(original: &Original<'_>, kind: AnswerKind) -> Self {
        let inside = original.answer_subject(kind).to_string();
        Self {
            real: original.subject.without_markers().to_owned(),
            inside,
            outside: covered(original).answer_subject(kind).to_string(),
        }
    }

    /// Whether `subject` gives the hidden one away, also when the user wrote more around it.
    fn is_in(&self, subject: &str) -> bool {
        let (real, words) = (words_in(&self.real), words_in(subject));
        subject == self.inside
            || !real.is_empty() && words.windows(real.len()).any(|some| some == real)
    }
}

impl Kept {
    /// `subject` as others may read it.
    pub(super) fn subject_outside<'a>(&'a self, subject: &'a str) -> &'a str {
        match &self.hidden_subject {
            Some(hidden) if hidden.is_in(subject) => &hidden.outside,
            _ => subject,
        }
    }
}

/// Why nothing, or not everything, is quoted of an encrypted message that is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum LeftOut {
    /// It isn't certain whose it is.
    Uncertain,
    /// Only a part of it was encrypted. What stood around that is quoted, as anybody could read it.
    Part,
    /// The account has no key, so the answer goes out readable.
    NoKey,
    /// It could not be opened.
    Closed,
}

/// What is asked of the keys: for whom, as of which news of theirs, and whether every mail is to be signed.
type Question = (Wish, u64, bool);
/// The same with what came of it. `bool`: whether everybody counts as marked "Always encrypt" though the rest isn't known.
pub(super) type Answer = (Question, Result<Standing, (Fault, bool)>);

/// What was done to keys while a mail was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeysChange {
    /// Our key was to be opened for this mail.
    Unlock(ComposeId),
    /// The same, for a message that waits to be sent.
    UnlockToSend(DraftId),
    /// Those this mail goes to were marked "Always encrypt", or no longer.
    Always(ComposeId),
}

#[derive(Default)]
pub(super) struct Guard {
    pub(super) kept: Kept,
    pub(super) wanted: Protection,
    asked: Option<Question>,
    known: Option<(Question, Result<Standing, Fault>)>,
    /// It is encrypted by itself only because nobody could say that it needn't be.
    is_unsure: bool,
    /// Every mail is to be signed, and the account of this one has a key, or nobody could say that it has none.
    signs: bool,
    /// Whether encrypting is offered ([`crate::Settings::offer_encryption`]).
    offers: bool,
    /// Why the newest text could not be kept encrypted.
    pub(super) not_saved: Option<Fault>,
    /// The key of ours that this needs, when it has to be opened first.
    not_saved_for: Option<OwnKeyId>,
    /// When the hidden subject was last taken out of a draft that the user saw with it.
    pub(super) covered_at: Option<Instant>,
}

/// What is said when the keys can't be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    NotHere,
    TooLarge,
    Own(OwnKeyTrouble),
    Passing,
}

const fn why_locked(key: OwnKeyId, why: NoPassphrase) -> OwnKeyTrouble {
    match why {
        NoPassphrase::Ask => OwnKeyTrouble::Ask(key),
        NoPassphrase::Store(NoStore::Locked) => OwnKeyTrouble::StoreLocked,
        NoPassphrase::Store(NoStore::Missing) => OwnKeyTrouble::NoStore,
        NoPassphrase::Gone | NoPassphrase::Store(NoStore::Unreadable) => OwnKeyTrouble::Broken,
    }
}

impl Fault {
    fn of(error: &NotProtected) -> Self {
        match error {
            NotProtected::NotHere => Self::NotHere,
            NotProtected::TooLarge => Self::TooLarge,
            NotProtected::NoKeyOfOurs => Self::Own(OwnKeyTrouble::None),
            NotProtected::Broken => Self::Own(OwnKeyTrouble::Broken),
            NotProtected::Over {
                over,
                is_certificate,
            } => Self::Own(OwnKeyTrouble::Over {
                over: *over,
                is_certificate: *is_certificate,
            }),
            NotProtected::Locked(key, why) => Self::Own(why_locked(*key, *why)),
            _ => Self::Passing,
        }
    }

    const fn bar(self) -> ProtectionBar {
        match self {
            Self::NotHere => ProtectionBar::NotHere,
            Self::TooLarge => ProtectionBar::TooLarge,
            Self::Own(why) => ProtectionBar::OwnKey(why),
            Self::Passing => ProtectionBar::NotSaved,
        }
    }
}

impl Guard {
    pub(super) fn new(kept: Kept, wanted: Protection) -> Self {
        Self {
            kept,
            wanted,
            ..Self::default()
        }
    }

    /// Whether an answer is waited for.
    pub(super) const fn is_asking(&self) -> bool {
        self.asked.is_some()
    }

    fn standing(&self) -> Option<&Standing> {
        self.known.as_ref()?.1.as_ref().ok()
    }

    /// The newest text could not be kept as it is to go.
    pub(super) fn could_not_keep(&mut self, error: &NotProtected) {
        self.not_saved = Some(Fault::of(error));
        self.not_saved_for = match error {
            NotProtected::Locked(key, _) => Some(*key),
            _ => None,
        };
    }

    /// Whether it could not be kept because a key of ours is closed.
    const fn waits_for_key(&self) -> bool {
        self.not_saved.is_some() && self.not_saved_for.is_some()
    }

    /// The key of ours that the bar is about: the one to be opened. Never just any of the account.
    fn key_to_open(&self) -> Option<OwnKeyId> {
        if self.waits_for_key() {
            return self.not_saved_for;
        }
        match self.standing()?.own {
            OwnState::Ready { key, .. } => Some(key),
            _ => None,
        }
    }

    /// Whether nobody can read on the way what the mail is about. As long as it isn't known with which keys it goes, it goes nowhere.
    pub(super) fn hides_subject(&self) -> bool {
        let reading = self.standing().map(|standing| &standing.reading);
        let is_smime = matches!(
            reading,
            Some(Reading::Everybody {
                way: KeyKind::Smime,
                ..
            })
        );
        self.wanted == Protection::Encrypted && !is_smime
    }

    /// Gives an answer to a message with a hidden subject the one that suits the way it goes now.
    pub(super) fn place_subject(&mut self, draft: &mut my_mail_compose::Draft) {
        let is_hidden = self.hides_subject();
        let Some(hidden) = &mut self.kept.hidden_subject else {
            return;
        };
        let now = draft.subject.to_string();
        if is_hidden {
            if now == hidden.outside {
                draft.subject = Subject::new(&hidden.inside);
            }
        } else if hidden.is_in(&now) {
            draft.subject = Subject::new(&hidden.outside);
            // With what the user changed in it, should it be hidden again.
            hidden.inside = now;
            self.covered_at = Some(Instant::now());
        }
    }

    /// The user changed the subject of `draft` to `subject`.
    pub(super) fn type_subject(&mut self, draft: &mut my_mail_compose::Draft, subject: Subject) {
        let is_hidden = self.hides_subject();
        let is_late = self.covered_at.is_some_and(|at| at.elapsed() < LATE_PRESS);
        if let Some(hidden) = &mut self.kept.hidden_subject
            && !is_hidden
        {
            let is_from_before = is_late && draft.subject.as_str() == hidden.outside;
            if is_from_before && hidden.is_in(subject.as_str()) {
                // It was typed before the subject was seen to change.
                subject.as_str().clone_into(&mut hidden.inside);
                return;
            }
            // Written where it can be seen that others can read it: it is the user's own.
            self.kept.hidden_subject = None;
        }
        draft.subject = subject;
    }

    /// How it goes when nobody chose anything and it need not be encrypted.
    const fn by_itself(&self) -> Protection {
        if self.signs {
            Protection::Signed
        } else {
            Protection::None
        }
    }

    fn decide(&mut self, wanted: Protection) {
        self.wanted = wanted;
        self.is_unsure = false;
        self.kept.is_decided = true;
        self.kept.is_marked_decided = self.standing().is_none_or(|standing| standing.always);
        self.not_saved = None;
    }

    /// Whether the user has to hear something before it goes.
    pub(super) fn stops(&self, people: &People, is_readable_there: bool) -> bool {
        if self.wanted != Protection::None && self.known.is_none() {
            return true;
        }
        !matches!(
            self.bar(people, is_readable_there),
            ProtectionBar::Nothing
                | ProtectionBar::Everybody { .. }
                | ProtectionBar::Offer(_)
                | ProtectionBar::ReadableStillThere
        )
    }

    fn bar(&self, people: &People, is_readable_there: bool) -> ProtectionBar {
        if let Some(fault) = self.not_saved {
            return match fault {
                // It can be opened from here, and then it is kept.
                Fault::Own(
                    why @ (OwnKeyTrouble::Ask(_)
                    | OwnKeyTrouble::StoreLocked
                    | OwnKeyTrouble::NoStore),
                ) => ProtectionBar::OwnKey(why),
                Fault::Own(_) => ProtectionBar::NotSaved,
                fault => fault.bar(),
            };
        }
        match self.wanted {
            Protection::Encrypted => {}
            _ if self.kept.is_secret && people.has_secret => {
                return ProtectionBar::AnswerGoesReadable;
            }
            Protection::Signed if matches!(self.known, Some((_, Err(Fault::Passing)))) => {
                return ProtectionBar::KeysSilent;
            }
            Protection::Signed => return self.own_bar().unwrap_or_else(|| self.offer(people)),
            Protection::None => return self.offer(people),
        }
        if let Some(bar) = self.own_bar() {
            return bar;
        }
        let Some(standing) = self.standing() else {
            return ProtectionBar::Nothing;
        };
        match &standing.reading {
            Reading::Nobody => ProtectionBar::Nothing,
            Reading::Missing(who) => ProtectionBar::Missing(people.named(who)),
            Reading::NoCommonWay { certificate, key } => ProtectionBar::NoCommonWay {
                certificate: people.named(certificate),
                key: people.named(key),
            },
            Reading::Everybody { way, ask_first } => {
                let new = ask_first.iter();
                let new = new.filter(|(_, key)| !self.kept.agreed_keys.contains(key));
                let new: Vec<_> = new
                    .flat_map(|(who, key)| {
                        let people = people.named(std::slice::from_ref(who)).into_iter();
                        people.map(|person| NewKey {
                            person,
                            key: key.clone(),
                        })
                    })
                    .collect();
                if !new.is_empty() {
                    return ProtectionBar::AskFirst(new);
                }
                if is_readable_there {
                    return ProtectionBar::ReadableStillThere;
                }
                ProtectionBar::Everybody {
                    readers: people.open.clone(),
                    separate: people.hidden.clone(),
                    is_subject_readable: *way == KeyKind::Smime,
                }
            }
        }
    }

    /// What is wrong with our own key.
    fn own_bar(&self) -> Option<ProtectionBar> {
        let (_, known) = self.known.as_ref()?;
        let standing = match known {
            Ok(standing) => standing,
            Err(fault) => return Some(fault.bar()),
        };
        let trouble = match standing.own {
            OwnState::Ready { waits: None, .. } => return None,
            OwnState::Ready {
                key,
                waits: Some(why),
            } => why_locked(key, why),
            OwnState::None => OwnKeyTrouble::None,
            OwnState::Broken => OwnKeyTrouble::Broken,
            OwnState::Over {
                over,
                is_certificate,
            } => OwnKeyTrouble::Over {
                over,
                is_certificate,
            },
        };
        Some(ProtectionBar::OwnKey(trouble))
    }

    fn offer(&self, people: &People) -> ProtectionBar {
        let is_possible = self.standing().is_some_and(|standing| {
            matches!(standing.own, OwnState::Ready { .. })
                && matches!(&standing.reading, Reading::Everybody { ask_first, .. } if ask_first.is_empty())
        });
        if self.offers && is_possible && !self.kept.is_refused && !self.kept.is_decided {
            ProtectionBar::Offer(people.all())
        } else {
            ProtectionBar::Nothing
        }
    }

    pub(super) fn view(&self, people: &People, is_readable_there: bool) -> WritingProtection {
        let standing = self.standing();
        // Whoever knows nothing yet shows nothing, unless the mail is to be protected already.
        let can = standing.is_some_and(|standing| standing.own != OwnState::None);
        let without: Option<HashSet<&String>> = match standing.map(|standing| &standing.reading) {
            _ if self.wanted != Protection::Encrypted => None,
            Some(Reading::Everybody { .. }) => Some(HashSet::new()),
            Some(Reading::Missing(who)) => Some(who.iter().collect()),
            Some(Reading::NoCommonWay { certificate, key }) => {
                let fewer = match (certificate.len(), key.len()) {
                    (0, _) => key,
                    (_, 0) => certificate,
                    (one, other) if one <= other => certificate,
                    _ => key,
                };
                Some(fewer.iter().collect())
            }
            _ => None,
        };
        let people_shown = without.map(|without| {
            let all = people.all().into_iter();
            let all = all.map(|one| one.address().to_string());
            all.map(|address| {
                let can_read = !without.contains(&address);
                (address, can_read)
            })
            .collect()
        });
        WritingProtection {
            can: can || self.wanted != Protection::None,
            wanted: match self.wanted {
                Protection::None => MailProtection::None,
                Protection::Signed => MailProtection::Signed,
                Protection::Encrypted => MailProtection::Encrypted,
            },
            signs: self.signs,
            bar: self.bar(people, is_readable_there),
            people: people_shown.unwrap_or_default(),
            always: standing.is_some_and(|standing| standing.always),
            quote: match self.kept.left_out {
                Some(LeftOut::Uncertain | LeftOut::Part) => QuoteNotice::LeftOutUncertain,
                Some(LeftOut::NoKey) => QuoteNotice::LeftOutNoKey,
                Some(LeftOut::Closed) => QuoteNotice::LeftOutClosed,
                None if self.kept.is_unsigned
                    && people.has_quote
                    && self.wanted == Protection::Encrypted =>
                {
                    QuoteNotice::IsItFrom
                }
                None => QuoteNotice::Nothing,
            },
        }
    }
}

/// Whom a mail goes to, and what else counts for what is said of it.
pub(super) struct People {
    open: Vec<Recipient>,
    hidden: Vec<Recipient>,
    /// Whether what came out of an encrypted message is still in it.
    pub(super) has_secret: bool,
    has_quote: bool,
}

impl People {
    pub(super) fn of(draft: &my_mail_compose::Draft, has_secret: bool) -> Self {
        let mut seen = HashSet::new();
        let mut list = |list: &RecipientList| -> Vec<Recipient> {
            let people = list.recipients().cloned();
            people
                .filter(|one| seen.insert(address_key(one.address().as_str())))
                .collect()
        };
        let mut open = list(&draft.to);
        open.extend(list(&draft.cc));
        Self {
            open,
            hidden: list(&draft.bcc),
            has_secret,
            has_quote: draft.quote.is_some(),
        }
    }

    fn all(&self) -> Vec<Recipient> {
        self.open.iter().chain(&self.hidden).cloned().collect()
    }

    pub(super) fn addresses(&self) -> Vec<String> {
        let all = self.open.iter().chain(&self.hidden);
        all.map(|one| one.address().to_string()).collect()
    }

    fn named(&self, who: &[String]) -> Vec<Recipient> {
        let mut all = self.all();
        all.retain(|one| who.contains(&one.address().to_string()));
        all
    }
}

fn wish_of(window: &Window) -> Wish {
    Wish {
        account: window.draft.from.address.address().to_string(),
        people: People::of(&window.draft, false).addresses(),
        answers: window.guard.kept.answers_smime.map(kind_of),
    }
}

impl<M: Mailbox> Hub<M> {
    /// Asks the keys about every mail of which something else is to be known than was asked last.
    pub(super) fn ask_of_keys(&mut self) {
        let Some(protects) = self.protects.clone() else {
            for window in self.windows.values_mut() {
                // What was to be protected stays so, and goes nowhere from here.
                if window.guard.wanted != Protection::None && window.guard.known.is_none() {
                    let nobody = Wish {
                        account: String::new(),
                        people: Vec::new(),
                        answers: None,
                    };
                    window.guard.known = Some(((nobody, 0, false), Err(Fault::NotHere)));
                }
            }
            return;
        };
        let news = self.key_news_now();
        let (signs, offers) = {
            let settings = self.settings.borrow();
            (settings.sign_mail, settings.offer_encryption)
        };
        for (compose, window) in &mut self.windows {
            let question = (wish_of(window), news, signs);
            let guard = &mut window.guard;
            guard.offers = offers;
            let is_known = guard
                .known
                .as_ref()
                .is_some_and(|(known, _)| *known == question);
            if is_known {
                guard.asked = None;
                continue;
            }
            if guard.asked.as_ref() == Some(&question) {
                continue;
            }
            guard.asked = Some(question.clone());
            let (compose, protects) = (*compose, protects.clone());
            self.tasks.spawn(async move {
                let standing = protects.standing(question.0.clone()).await;
                let standing = standing.map_err(|unsure| (Fault::of(&unsure.why), unsure.always));
                Report::Standing(compose, Box::new((question, standing)))
            });
        }
        let is_needed = self
            .windows
            .values()
            .any(|window| window.guard.wanted != Protection::None)
            || self.is_sealing_protected()
            || self.is_saving_encrypted();
        protects.needed(is_needed);
    }

    fn key_news_now(&self) -> u64 {
        self.key_news.as_ref().map_or(0, |news| *news.borrow())
    }

    /// Whether it is known how this mail goes, as it is addressed now and after all that was done to keys and settings. Until then it goes nowhere:
    /// it may be for somebody who always gets it encrypted.
    pub(super) fn is_standing_known(&self, compose: ComposeId) -> bool {
        let Some(window) = self.windows.get(&compose) else {
            return false;
        };
        let known = window.guard.known.as_ref();
        let signs = self.settings.borrow().sign_mail;
        self.protects.is_none()
            || known.is_some_and(|(question, _)| {
                *question == (wish_of(window), self.key_news_now(), signs)
            })
    }

    /// Asks once more, though nothing changed that would be seen: the credential store may be open by now.
    pub(super) fn ask_again(&mut self, compose: ComposeId) {
        if let Some(window) = self.windows.get_mut(&compose) {
            window.guard.known = None;
            window.guard.asked = None;
            window.guard.not_saved = None;
        }
    }

    /// The same for every mail that is open.
    pub(super) fn ask_all_again(&mut self) {
        for window in self.windows.values_mut() {
            window.guard.known = None;
            window.guard.asked = None;
        }
    }

    pub(super) fn stands(&mut self, compose: ComposeId, (question, standing): Answer) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let guard = &mut window.guard;
        if guard.asked.as_ref() != Some(&question) {
            // Something else is asked by now.
            return;
        }
        guard.asked = None;
        // **An error never means that it goes readable**: whoever may be marked counts as marked until that is known.
        let (is_always, is_sure) = match &standing {
            Ok(standing) => (standing.always, true),
            Err((_, always)) => (*always, false),
        };
        // Neither does it mean that a mail goes unsigned: it stops, and says why.
        let can_sign = match &standing {
            Ok(standing) => standing.own != OwnState::None,
            Err((fault, _)) => *fault != Fault::Own(OwnKeyTrouble::None),
        };
        guard.signs = question.2 && can_sign;
        guard.known = Some((question, standing.map_err(|(fault, _)| fault)));
        // He decided for other people: these are always to get it encrypted, and he hasn't said anything of them.
        let is_for_others = is_always && is_sure && !guard.kept.is_marked_decided;
        if guard.kept.is_decided && !(is_for_others && guard.wanted != Protection::Encrypted) {
            return self.settle_subject(compose);
        }
        if guard.kept.is_decided {
            guard.kept.is_decided = false;
            guard.wanted = Protection::None;
        }
        let wanted = match guard.wanted {
            Protection::Encrypted if is_sure && !is_always && guard.is_unsure => guard.by_itself(),
            Protection::Encrypted => Protection::Encrypted,
            _ if is_always => Protection::Encrypted,
            // Nobody chose it for this mail, so it goes with the setting and the account.
            _ => guard.by_itself(),
        };
        guard.is_unsure = wanted == Protection::Encrypted
            && !is_sure
            && (guard.is_unsure || wanted != guard.wanted);
        if wanted != guard.wanted {
            guard.wanted = wanted;
            guard.not_saved = None;
            if window.is_touched() {
                self.touch(compose);
            }
        }
        self.settle_subject(compose);
    }

    /// The subject goes with the way the mail goes ([`Guard::place_subject`]).
    fn settle_subject(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let before = window.draft.subject.clone();
        let is_untouched = window.draft.is_untouched(&window.created);
        window.guard.place_subject(&mut window.draft);
        if window.draft.subject == before {
            return;
        }
        if is_untouched {
            // Nobody wrote that.
            window.created.subject = window.draft.subject.clone();
        }
        if window.is_touched() {
            self.touch(compose);
        }
    }

    /// How the draft is to go from now on, if it is open: also when that isn't written down yet.
    pub(super) fn wanted_of(&self, draft: DraftId) -> Option<Protection> {
        let mut windows = self.windows.values();
        let window = windows.find(|window| window.id == Some(draft));
        window.map(|window| window.guard.wanted)
    }

    /// Whether what a mail quotes or has as files came out of an encrypted message.
    pub(super) fn has_secret(&self, compose: ComposeId) -> bool {
        self.windows.get(&compose).is_some_and(|window| {
            window.guard.kept.is_secret
                && (window.draft.quote.is_some()
                    || window
                        .draft
                        .attachments
                        .iter()
                        .any(|file| window.guard.kept.secret_files.contains(&file.id.0)))
        })
    }

    /// Whether a server still has a version of this draft that everybody there can read.
    pub(super) fn is_readable_there(&self, compose: ComposeId) -> bool {
        let draft = self.windows.get(&compose).and_then(|window| window.id);
        self.has_leftover(compose)
            || draft.is_some_and(|draft| {
                let mut parcels = self.parcels.values();
                parcels.any(|one| {
                    // Encrypted versions of it, which are messages of their own, nobody can read.
                    let copies = &one.row.copies;
                    let has_readable =
                        copies.is_empty() || copies.iter().any(|copy| copy.is_readable);
                    one.row.erase
                        && one.row.dropped
                        && one.row.left_for == Some(draft)
                        && has_readable
                })
            })
    }

    pub(super) fn protection_command(&mut self, command: WritingCommand) {
        let compose = match &command {
            WritingCommand::SetProtection { compose, .. }
            | WritingCommand::SendReadable { compose }
            | WritingCommand::DontOffer { compose }
            | WritingCommand::KeepQuote { compose }
            | WritingCommand::AlwaysEncrypt { compose, .. }
            | WritingCommand::UseNewKeys { compose, .. }
            | WritingCommand::UnlockForWriting { compose, .. }
            | WritingCommand::TryProtectionAgain { compose } => *compose,
            _ => return,
        };
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        match command {
            WritingCommand::SetProtection { protection, .. } => {
                window.guard.decide(match protection {
                    MailProtection::None => Protection::None,
                    MailProtection::Signed => Protection::Signed,
                    MailProtection::Encrypted => Protection::Encrypted,
                });
                self.settle_subject(compose);
                self.touch(compose);
            }
            WritingCommand::SendReadable { .. } => {
                // As `WritingProtection::without` has it.
                let next = match window.guard.wanted {
                    Protection::Encrypted => window.guard.by_itself(),
                    _ => Protection::None,
                };
                window.guard.decide(next);
                self.settle_subject(compose);
                self.touch(compose);
            }
            WritingCommand::KeepQuote { .. } => {
                window.guard.kept.is_unsigned = false;
                self.touch(compose);
            }
            WritingCommand::DontOffer { .. } => {
                window.guard.kept.is_refused = true;
                self.touch(compose);
            }
            // Those the user saw. One that came since is asked about.
            WritingCommand::UseNewKeys { keys, .. } => {
                let agreed = &mut window.guard.kept.agreed_keys;
                for key in keys {
                    if !agreed.contains(&key) {
                        agreed.push(key);
                    }
                }
                self.touch(compose);
            }
            WritingCommand::AlwaysEncrypt { is_on, .. } => {
                let people = People::of(&window.draft, false).addresses();
                if let Some(protects) = self.protects.clone() {
                    self.tasks.spawn(async move {
                        let done = protects.always(people, is_on).await;
                        Report::KeysChanged(KeysChange::Always(compose), done.is_ok())
                    });
                }
            }
            WritingCommand::UnlockForWriting { words, .. } => {
                let (wish, key) = (wish_of(window), window.guard.key_to_open());
                self.unlock(wish, key, words, KeysChange::Unlock(compose));
            }
            WritingCommand::TryProtectionAgain { .. } => {
                self.ask_again(compose);
                self.touch(compose);
            }
            _ => {}
        }
    }

    pub(super) fn unlock_to_send(&mut self, draft: DraftId, words: Option<TypedPassphrase>) {
        let locked = self.parcels.get(&draft).map(|parcel| parcel.locked);
        let Some(Some((_, key))) = locked else {
            // It waits for none any more: it is gone, or goes already.
            return self.keys_were_changed(KeysChange::UnlockToSend(draft), locked.is_some());
        };
        let nobody = Wish {
            account: String::new(),
            people: Vec::new(),
            answers: None,
        };
        self.unlock(nobody, Some(key), words, KeysChange::UnlockToSend(draft));
    }

    /// Has this key of ours opened. While it isn't known which one the mail needs, that is asked for the mail as it is.
    fn unlock(
        &mut self,
        wish: Wish,
        key: Option<OwnKeyId>,
        words: Option<TypedPassphrase>,
        why: KeysChange,
    ) {
        let Some(protects) = self.protects.clone() else {
            return self.keys_were_changed(why, false);
        };
        self.tasks.spawn(async move {
            let key = match key {
                Some(key) => Some(key),
                None => match protects.standing(wish).await.map(|standing| standing.own) {
                    Ok(OwnState::Ready { key, .. }) => Some(key),
                    _ => None,
                },
            };
            let is_done = match key {
                Some(key) => {
                    let words = words.map(TypedPassphrase::into_parts);
                    protects.unlock(key, words).await.is_ok()
                }
                None => false,
            };
            Report::KeysChanged(why, is_done)
        });
    }

    pub(super) fn keys_were_changed(&mut self, what: KeysChange, is_done: bool) {
        self.ask_all_again();
        // A passphrase that was not the right one opened nothing: what waits for the key goes on waiting.
        if is_done || matches!(what, KeysChange::Always(_)) {
            self.keys_changed();
        }
        let is_open =
            is_done && matches!(what, KeysChange::Unlock(_) | KeysChange::UnlockToSend(_));
        if is_open {
            let waiting = self.windows.iter_mut();
            let waiting = waiting.filter(|(_, window)| window.guard.waits_for_key());
            let waiting: Vec<_> = waiting
                .map(|(compose, window)| {
                    (window.guard.not_saved, window.guard.not_saved_for) = (None, None);
                    *compose
                })
                .collect();
            for compose in waiting {
                // What could not be kept is kept now.
                self.touch(compose);
            }
        }
        match what {
            KeysChange::Unlock(compose) => self.emit(WritingEvent::Unlocked { compose, is_done }),
            KeysChange::UnlockToSend(draft) => {
                self.emit(WritingEvent::UnlockedToSend { draft, is_done });
            }
            KeysChange::Always(compose) if !is_done => {
                let problem = Problem {
                    reason: ProblemReason::Storage,
                    details: String::new(),
                };
                self.not_done(compose, MailTask::AlwaysEncrypt, problem);
            }
            KeysChange::Always(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_compose::{Draft, DraftSignature, OriginalBody, Sender};
    use my_mail_model::AccountId;

    use super::*;

    const REAL: &str = "Offer for the takeover";

    fn original(subject: &str) -> Original<'static> {
        Original {
            from: None,
            sender: None,
            reply_to: Vec::new(),
            to: Vec::new(),
            cc: Vec::new(),
            list_post: None,
            subject: Subject::new(subject),
            sent: None,
            message_id: None,
            references: Vec::new(),
            body: OriginalBody::Text(""),
        }
    }

    fn draft(subject: &str) -> Draft {
        let from = Sender {
            account: AccountId::from_bytes([7; 16]).unwrap(),
            address: Recipient::new("Me", "me@example.com".parse().unwrap()),
        };
        let mut draft = Draft::new(from, DraftSignature::None);
        draft.subject = Subject::new(subject);
        draft
    }

    fn guard(wanted: Protection) -> Guard {
        let hidden = HiddenSubject::of(&original(REAL), AnswerKind::Reply);
        let kept = Kept {
            hidden_subject: Some(hidden),
            ..Kept::default()
        };
        Guard::new(kept, wanted)
    }

    #[test]
    fn a_subject_with_the_hidden_one_in_it_is_covered_whatever_stands_around_it() {
        let kept = guard(Protection::None).kept;
        for subject in [
            "Re: Offer for the takeover",
            "offer FOR the takeover!",
            "Question about your \"Offer for the takeover\" (2)",
        ] {
            assert_eq!(kept.subject_outside(subject), "Re: Encrypted message");
        }
        for subject in ["Lunch", "Re: Offer", "", "Re: Encrypted message"] {
            assert_eq!(kept.subject_outside(subject), subject);
        }
        // One without a word is known by the whole of it, and no other is taken for it.
        let hidden = HiddenSubject::of(&original("?!"), AnswerKind::Forward);
        let kept = Kept {
            hidden_subject: Some(hidden),
            ..Kept::default()
        };
        assert_eq!(kept.subject_outside("Fw: ?!"), "Fw: Encrypted message");
        assert_eq!(kept.subject_outside("Lunch"), "Lunch");
        assert_eq!(Kept::default().subject_outside(REAL), REAL);
    }

    #[test]
    fn it_comes_back_with_what_the_user_changed_in_it() {
        let mut guard = guard(Protection::Encrypted);
        let mut draft = draft("Re: Offer for the takeover");
        guard.place_subject(&mut draft);
        guard.type_subject(
            &mut draft,
            Subject::new("Re: Offer for the takeover, again"),
        );
        assert_eq!(draft.subject.as_str(), "Re: Offer for the takeover, again");
        guard.decide(Protection::None);
        guard.place_subject(&mut draft);
        assert_eq!(draft.subject.as_str(), "Re: Encrypted message");
        guard.decide(Protection::Encrypted);
        guard.place_subject(&mut draft);
        assert_eq!(draft.subject.as_str(), "Re: Offer for the takeover, again");
    }

    /// The last key was pressed before the window showed that the subject is covered now.
    #[test]
    fn a_key_that_comes_late_does_not_uncover_it() {
        let mut guard = guard(Protection::None);
        let mut draft = draft("Re: Offer for the takeover");
        guard.place_subject(&mut draft);
        guard.type_subject(&mut draft, Subject::new("Re: Offer for the takeover!"));
        assert_eq!(draft.subject.as_str(), "Re: Encrypted message");
        assert!(guard.kept.hidden_subject.is_some());
        // Later on whoever writes it means it.
        guard.covered_at = None;
        guard.type_subject(&mut draft, Subject::new(REAL));
        assert_eq!(draft.subject.as_str(), REAL);
        assert!(guard.kept.hidden_subject.is_none());
        guard.place_subject(&mut draft);
        assert_eq!(draft.subject.as_str(), REAL);
    }

    /// One person, written in two ways, is one: nobody is asked for a second key.
    #[test]
    fn an_address_that_is_written_in_two_ways_is_one_person() {
        let person = |address: &str| {
            my_mail_compose::RecipientEntry::from(Recipient::new("", address.parse().unwrap()))
        };
        let mut draft = draft("Lunch");
        draft.to = [person("Jo@m\u{fc}nchen.example")].into_iter().collect();
        draft.cc = [
            person("jo@xn--mnchen-3ya.example"),
            person("jo@munchen.example"),
        ]
        .into_iter()
        .collect();
        draft.bcc = [person("JO@M\u{dc}NCHEN.example")].into_iter().collect();
        let people = People::of(&draft, false);
        assert_eq!(
            people.addresses(),
            ["Jo@m\u{fc}nchen.example", "jo@munchen.example"]
        );
    }

    #[test]
    fn it_is_not_in_the_debug_output() {
        let kept = guard(Protection::None).kept;
        assert!(!format!("{kept:?}").contains("takeover"));
    }
}
