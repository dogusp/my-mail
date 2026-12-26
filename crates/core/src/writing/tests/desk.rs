//! The user at the desk: plays the editor and the buttons, notes what was typed, shown and agreed to, and says in the end
//! whether every promise held ([`Desk::verify`]). It knows nothing of the provider; what is particular to one is
//! in its [`World`].

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use my_mail_compose::{FailureReason, UndoWindow};
use my_mail_model::{DraftId, MessageId};
use my_mail_sync::Connectivity;

use super::super::*;
use super::office::Office;
use super::stories::{End, Step};
use super::support::{Act, Bench, Mail, PATIENCE, Refusal};
use super::world::{Moment, World, Wrong};
use crate::Event as CoreEvent;

/// How long everything may take to come to rest in the end, on a busy machine too.
const REST: Duration = Duration::from_secs(40);

/// A pause that is longer than this is not waited for.
const LONG_PAUSE: Duration = Duration::from_secs(20);

/// How long the last step of closing takes at most, on a busy machine: what is typed in it is not heard. It is
/// far more than that takes; what is typed long after Send is for the tests of `meanwhile.rs`.
const LAST_MOMENT: Duration = Duration::from_secs(2);

/// What the user does this long before something is heard may have reached my-mail after it was said.
const CROSSING: Duration = Duration::from_millis(100);

/// How long what is slow on purpose takes: longer than all there is to do before a message goes.
const LONG_LOOK: Duration = Duration::from_millis(400);

/// The tables of files and the outbox, and what may be refused in each.
const FULL: [(&str, &str); 6] = [
    ("draft_files", "INSERT"),
    ("draft_files", "UPDATE"),
    ("draft_files", "DELETE"),
    ("outbox", "INSERT"),
    ("outbox", "UPDATE"),
    ("outbox", "DELETE"),
];

/// One mail the user writes, from the first word until it is sent or thrown away.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
struct Letter {
    /// The words the user typed, in order. The first names it.
    words: Vec<String>,
    /// To whom it goes, but for the first, who gets each.
    to: Vec<String>,
    draft: Option<DraftId>,
    /// The user threw it away and did not take that back.
    is_discarded: bool,
    /// Undo was pressed after that, and nothing is heard of it yet. Both are right until then: a draft again, or thrown away.
    is_wanted_back: bool,
    /// What may go along although it came in the moment in which the window went.
    late: BTreeSet<String>,
    sendings: Vec<Sending>,
    /// It was taken out of the outbox since.
    is_taken_back: bool,
    /// The user was told that another device has a draft of its own of it, which may be sent beside this one.
    are_two: bool,
    /// It was to be sent again although it may have gone.
    is_doubled: bool,
    account: Option<AccountId>,
    /// It was deleted from the outbox: how many messages had gone then.
    deleted: Option<usize>,
    /// The core said that it is: what is pressed after that is too late, and that not.
    is_deleted: bool,
}

/// Whether each can have one of those that fit it for itself.
fn are_apart(fits: &[Vec<usize>], taken: &mut Vec<usize>) -> bool {
    let Some((first, rest)) = fits.split_first() else {
        return true;
    };
    first.iter().any(|one| {
        if taken.contains(one) {
            return false;
        }
        taken.push(*one);
        let is_so = are_apart(rest, taken);
        taken.pop();
        is_so
    })
}

/// What the user saw when Send was pressed, or agreed to since.
#[derive(Debug, Clone)]
struct Sending {
    files: BTreeSet<String>,
    /// Those it was to go with before it was to go without some, until that is known to be heard.
    before: Option<BTreeSet<String>>,
    /// How many messages had gone then.
    gone: usize,
    account: Option<AccountId>,
}

/// The window of a mail.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
struct Open {
    compose: ComposeId,
    letter: usize,
    text: String,
    /// How many of the letter's words there were when a button was pressed after which the window goes, and
    /// nothing was said since; and when each word after that was typed.
    pressed: Option<usize>,
    typed: Vec<tokio::time::Instant>,
    /// Who was added since it is open, and when, once a button was pressed.
    to: Vec<(String, Option<tokio::time::Instant>)>,
    files: Vec<(i64, String)>,
    /// Send was pressed and nothing was said yet: how many messages had gone then.
    is_sending: Option<usize>,
    /// When it was pressed last.
    sent_at: Option<tokio::time::Instant>,
    /// How often it was pressed since the last answer to that.
    presses: usize,
    /// As `is_sending`, when only the first of several presses was answered.
    crossed: Option<usize>,
    /// Close was pressed before.
    wants_close: bool,
    /// It was stopped, and only goes out when Send is pressed again.
    is_stopped: bool,
    /// Its account went since, or the user wants it thrown away: it may stay a draft.
    may_stay: bool,
    /// Close was pressed in the end and nothing was said that the user has to know first.
    is_closing: bool,
}

#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(super) struct Desk<W: World> {
    bench: Bench,
    /// The servers, and what another device does there.
    world: W,
    first: AccountId,
    second: AccountId,
    letters: Vec<Letter>,
    window: Option<Open>,
    /// The window of another mail, which the user has not turned to.
    aside: Option<Open>,
    is_mute: bool,
    /// The disk takes nothing about files and the outbox.
    is_full: bool,
    /// What it takes no more of how a sending goes.
    refused: Vec<Refusal>,
    /// The next mail answers a message; the second: it forwards it.
    answers: Option<bool>,
    /// The message that is answered or forwarded, once there was one.
    received: Option<MessageId>,
    /// The outbox as it is shown.
    shown: BTreeMap<DraftId, OutboxState>,
    /// When my-mail started last.
    started: my_mail_model::Timestamp,
    /// Those of which it was said that they may have gone: my-mail may have ended after it had written down that
    /// one is being sent and before it asked for that.
    unsure: BTreeSet<DraftId>,
    /// A file was refused: it stays where it is.
    was_refused: bool,
    /// The first account was away: a file of the answered mail could not be fetched from it then, and waits for the
    /// user.
    was_away: bool,
    /// The message that was asked for last waited in the outbox: opening it takes it out, unless it is another one.
    takes_back: bool,
    /// When my-mail began to end, while it does.
    ended_at: Option<tokio::time::Instant>,
    /// What is being opened, and of which letter.
    coming: Vec<(ComposeId, usize)>,
    words: usize,
    /// What another device wrote and the user saw, or threw away knowing of it.
    seen: BTreeSet<String>,
    /// my-mail ended, or a mail was thrown away and taken back: a file whose copy was not done by then has to be
    /// attached again, and says so.
    was_cut_off: bool,
    /// Some was said of what another device did; it went out with a change of its; it is sent.
    of_others: usize,
    of_changes: usize,
    told_sent: Vec<DraftId>,
    /// The drafts of which it was said that another device changed them.
    told_changed: BTreeSet<DraftId>,
    /// A request arrived late, or an account was away: then a mail may have a second draft of ours.
    may_double: bool,
    /// Something went wrong or my-mail ended: what only a look afterwards can tell may stay unsaid.
    is_rough: bool,
    /// How many requests are in the log.
    noted: usize,
    log: Vec<String>,
}

/// What happened, when it went wrong.
impl<W: World> Drop for Desk<W> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.note_requests();
            eprintln!("{}", self.log.join("\n"));
        }
    }
}

fn letters_of(text: &str, what: &str) -> BTreeSet<String> {
    text.split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter(|word| word.starts_with(what))
        .map(str::to_owned)
        .collect()
}

/// Whether the server said no and a pause longer than this test goes on. It is kept for the next start and
/// shown in the outbox as "later".
fn is_put_off(state: &str) -> bool {
    let until = state.strip_prefix("queued:").and_then(|at| at.parse().ok());
    until.is_some_and(|at: i64| {
        at > my_mail_model::Timestamp::now().unix_millis()
            + i64::try_from(LONG_PAUSE.as_millis()).unwrap()
    })
}

/// The files of a message by what they say: for one of ours that is its name.
fn files_of(mail: &Mail) -> BTreeSet<String> {
    mail.files
        .iter()
        .map(super::support::Attached::text)
        .collect()
}

/// What another device wrote into a message: words, people and files.
pub(super) fn theirs_in(mail: &Mail) -> BTreeSet<String> {
    let mut all = letters_of(&mail.html, "theirs");
    all.extend(letters_of(&mail.to.join(" "), "theirs"));
    let files = files_of(mail);
    all.extend(files.iter().flat_map(|text| letters_of(text, "theirs")));
    all
}

/// Whether it was made for the letter that begins with `name`. The server may have it before its first words, and
/// an answer before its subject, too.
fn is_of(mail: &Mail, name: &str) -> bool {
    mail.subject == name || mail.answers.is_some() || letters_of(&mail.html, "mine").contains(name)
}

/// Whether the files of `mail` are the ones that were `shown`, but for those that are `known` to be another
/// device's. One of those may have the name of one of ours, and be shown under it.
fn are_shown(mail: &Mail, shown: &BTreeSet<String>, known: impl Fn(&str) -> bool) -> bool {
    let is_known = |text: &str| letters_of(text, "theirs").iter().any(|what| known(what));
    let sent = files_of(mail);
    let has_name = |name: &String| {
        let mut files = mail.files.iter();
        files.any(|file| file.name == *name && is_known(&file.text()))
    };
    sent.iter()
        .all(|text| shown.contains(text) || is_known(text) || known(text))
        && shown
            .iter()
            .all(|name| sent.contains(name) || has_name(name) || known(name))
}

impl<W: World> Desk<W> {
    pub(super) async fn new() -> Self {
        let (world, mut bench) = W::open().await;
        // The editor of this test always answers, however late it is its turn.
        bench.stop().await;
        bench.config.text_patience = REST;
        // A moment, as long as 5 seconds are for the user.
        bench.config.undo_second = Duration::from_millis(30);
        let first = bench.account();
        let second = world.second_account(&bench).await;
        // Neither finds what the other has.
        let mailboxes = vec![(first, world.mailbox(1)), (second, world.mailbox(2))];
        bench.mailboxes.send_replace(mailboxes);
        bench.start();
        world.folders(&bench).await;
        Self {
            bench,
            world,
            first,
            second,
            letters: Vec::new(),
            window: None,
            aside: None,
            is_mute: false,
            is_full: false,
            refused: Vec::new(),
            answers: None,
            received: None,
            shown: BTreeMap::new(),
            started: my_mail_model::Timestamp::now(),
            unsure: BTreeSet::new(),
            was_refused: false,
            was_away: false,
            takes_back: false,
            ended_at: None,
            coming: Vec::new(),
            words: 0,
            seen: BTreeSet::new(),
            was_cut_off: false,
            of_others: 0,
            of_changes: 0,
            told_sent: Vec::new(),
            told_changed: BTreeSet::new(),
            may_double: false,
            is_rough: false,
            noted: 0,
            log: Vec::new(),
        }
    }

    /// my-mail ends in the end, too.
    pub(super) async fn leave(mut self) {
        self.bench.stop().await;
    }

    fn word(&mut self, what: &str) -> String {
        self.words += 1;
        // All as long as each other: a file of another device may look like one of ours.
        format!("{what}{:04}", self.words)
    }

    /// Writes down what the server was asked for since the last time, and what another device did.
    fn note_requests(&mut self) {
        let asked = self.world.log();
        let new = asked.iter().skip(self.noted);
        self.log.extend(new.map(|line| format!("    {line}")));
        self.noted = asked.len();
    }

    fn send(&mut self, command: WritingCommand) {
        self.log.push(format!("> {command:?}"));
        self.bench.send(command);
    }

    fn pressed(&mut self) {
        if let Some(open) = self.window.as_mut().filter(|open| open.pressed.is_none()) {
            open.pressed = Some(self.letters[open.letter].words.len());
            open.typed.clear();
        }
    }

    fn give(&mut self) {
        if let Some(open) = &self.window {
            let command = WritingCommand::Content {
                compose: open.compose,
                body: open.text.clone(),
                signature: None,
                quote: None,
            };
            self.send(command);
        }
    }

    /// Hears what was said within `wait`.
    async fn hear(&mut self, wait: Duration) {
        let end = tokio::time::Instant::now() + wait;
        while let Ok(Some(event)) = tokio::time::timeout_at(end, self.bench.events.recv()).await {
            let CoreEvent::Writing(event) = event else {
                panic!("{event:?}");
            };
            self.note_requests();
            self.log.push(format!("< {event:?}"));
            self.heard(event);
        }
    }

    /// The user turns to the other window.
    fn turn(&mut self) {
        std::mem::swap(&mut self.window, &mut self.aside);
    }

    fn is_open(&self, compose: ComposeId) -> bool {
        self.window
            .as_ref()
            .is_some_and(|open| open.compose == compose)
    }

    /// Hears it as the window it is about.
    fn heard(&mut self, event: WritingEvent) {
        let about = match &event {
            WritingEvent::ContentWanted { compose }
            | WritingEvent::Blocked { compose, .. }
            | WritingEvent::Asked { compose, .. }
            | WritingEvent::CannotKeep { compose, .. }
            | WritingEvent::Closed { compose, .. } => Some(*compose),
            WritingEvent::State(state) => Some(state.compose),
            _ => None,
        };
        let is_aside = self.aside.as_ref().map(|open| open.compose) == about && about.is_some();
        if is_aside {
            self.turn();
        }
        self.heard_here(event);
        if is_aside {
            self.turn();
        }
    }

    #[allow(clippy::too_many_lines, reason = "one event after the other")]
    fn heard_here(&mut self, event: WritingEvent) {
        match event {
            WritingEvent::Opened(content) => {
                let at = self
                    .coming
                    .iter()
                    .position(|(id, _)| *id == content.compose);
                let (_, letter) = self.coming.remove(at.expect("it was asked for"));
                let there = letters_of(&content.body, "mine");
                let known = &mut self.letters[letter];
                // The other way to it leads to another device's version since the user was told of that. Whether
                // it really is another draft, its state says.
                let is_beside = self.window.is_some();
                assert!(!is_beside || known.are_two, "one draft has two windows");
                let is_other = is_beside
                    || known.are_two && known.words.iter().any(|word| !there.contains(word));
                let letter = if is_other {
                    // It was asked for by its message, which is another device's version by now.
                    // One that was taken out of the outbox before stays so.
                    known.is_taken_back &= !self.takes_back;
                    let words = known.words.iter().filter(|word| there.contains(*word));
                    let other = Letter {
                        words: words.cloned().collect(),
                        are_two: true,
                        ..Letter::default()
                    };
                    self.letters.push(other);
                    self.letters.len() - 1
                } else {
                    letter
                };
                self.seen.extend(letters_of(&content.body, "theirs"));
                // Whose content a file has that is called as one of ours is not shown.
                let mails = self.world.mails();
                let files = mails.iter().flat_map(files_of);
                self.seen
                    .extend(files.flat_map(|text| letters_of(&text, "theirs")));
                self.letters[letter].is_discarded = false;
                self.letters[letter].is_wanted_back = false;
                if is_beside && self.aside.is_some() {
                    // The user looks at two, and closes the third as it is.
                    let compose = content.compose;
                    self.send(WritingCommand::Close {
                        compose,
                        lose: true,
                    });
                    return;
                }
                if is_beside {
                    self.aside = self.window.take();
                }
                self.window = Some(Open {
                    compose: content.compose,
                    letter,
                    text: content.body.clone(),
                    pressed: None,
                    typed: Vec::new(),
                    to: Vec::new(),
                    files: Vec::new(),
                    is_sending: None,
                    sent_at: None,
                    presses: 0,
                    crossed: None,
                    wants_close: false,
                    is_stopped: false,
                    may_stay: false,
                    is_closing: false,
                });
            }
            WritingEvent::NotOpened { compose, problem } => {
                // One that was taken back stays a draft: the user is told that it did not open.
                if let Some((_, letter)) = self.coming.iter().find(|(id, _)| *id == compose) {
                    self.letters[*letter].is_wanted_back = false;
                }
                self.coming.retain(|(id, _)| *id != compose);
                assert!(!problem.details.contains("UNIQUE"), "{problem:?}");
            }
            WritingEvent::Raise { compose, .. } => self.coming.retain(|(id, _)| *id != compose),
            WritingEvent::ContentWanted { compose } if self.is_open(compose) && !self.is_mute => {
                self.give();
            }
            WritingEvent::State(state) => {
                for open in [&self.window, &self.aside].into_iter().flatten() {
                    let draft = self.letters[open.letter].draft;
                    assert!(
                        open.compose == state.compose || draft.is_none() || draft != state.draft,
                        "one draft has two windows"
                    );
                }
                if let Some(open) = &mut self.window
                    && open.compose == state.compose
                {
                    open.files = state
                        .files
                        .iter()
                        .map(|file| (file.id, file.name.as_str().to_owned()))
                        .collect();
                    let names = state.files.iter().map(|file| file.name.as_str().to_owned());
                    self.seen
                        .extend(names.flat_map(|name| letters_of(&name, "theirs")));
                    for one in state.to.recipients() {
                        self.seen
                            .extend(letters_of(one.address().as_str(), "theirs"));
                    }
                    let letter = &mut self.letters[open.letter];
                    letter.draft = state.draft.or(letter.draft);
                    letter.account = Some(state.account);
                }
            }
            WritingEvent::Blocked { compose, .. }
            | WritingEvent::Asked { compose, .. }
            | WritingEvent::CannotKeep { compose, .. } => {
                if let Some(open) = &mut self.window
                    && open.compose == compose
                {
                    // Send pressed once more in the meantime is not answered by that, and may still be.
                    let is_answered = std::mem::take(&mut open.presses) < 2;
                    let sending = open.is_sending.take();
                    open.crossed = sending.filter(|_| !is_answered);
                    open.is_closing = false;
                    open.pressed = None;
                }
            }
            WritingEvent::Notice(Notice::ChangedElsewhere {
                draft, still_draft, ..
            }) => {
                self.of_others += 1;
                self.told_changed.insert(draft);
                assert!(
                    self.may_double || self.was_touched(draft),
                    "nobody but us changed it"
                );
                // Where nobody can say what became of the other one, it may still be a draft.
                let may_be_draft = still_draft || !W::SAVES_PAST_STORE;
                for letter in &mut self.letters {
                    letter.are_two |= may_be_draft && letter.draft == Some(draft);
                }
                for open in [&mut self.window, &mut self.aside].into_iter().flatten() {
                    let letter = &mut self.letters[open.letter];
                    if letter.draft != Some(draft) {
                        continue;
                    }
                    open.may_stay = true;
                    // One that was sent elsewhere is not sent again unasked; anything else goes on.
                    if still_draft || open.is_sending.is_none() {
                        continue;
                    }
                    // Also when Send was pressed just as this was said: nobody knew.
                    open.is_stopped = true;
                    open.is_closing = false;
                    open.pressed = None;
                }
            }
            WritingEvent::Notice(Notice::EarlierGone { draft, .. }) => {
                self.of_others += 1;
                self.told_changed.insert(draft);
                for letter in &mut self.letters {
                    letter.are_two |= letter.draft == Some(draft);
                }
            }
            WritingEvent::Notice(Notice::AlreadySent { .. } | Notice::DeletedElsewhere { .. }) => {
                self.of_others += 1;
            }
            WritingEvent::Notice(
                Notice::OtherKept {
                    subject, was_sent, ..
                }
                | Notice::CopyKept {
                    subject, was_sent, ..
                },
            ) => {
                self.of_others += 1;
                for letter in &mut self.letters {
                    // The other one is a draft there. Whoever sends the one that is here after that knows of it, and that it may be sent,
                    // too, at any time.
                    letter.are_two |= !was_sent && letter.words.first() == Some(&subject);
                }
                for open in [&mut self.window, &mut self.aside].into_iter().flatten() {
                    let letter = &self.letters[open.letter];
                    if was_sent
                        && letter.words.first() == Some(&subject)
                        && open.is_sending.is_some()
                    {
                        // It was sent there, and does not go from here before Send is pressed once more.
                        open.may_stay = true;
                        open.is_stopped = true;
                        open.is_closing = false;
                        open.pressed = None;
                    }
                }
            }
            WritingEvent::Notice(Notice::Failed {
                draft,
                reason: FailureReason::GoneFromServer,
                ..
            }) => {
                assert!(
                    self.may_double || self.was_touched(draft),
                    "nobody but us took it away"
                );
                for letter in &mut self.letters {
                    letter.are_two |= letter.draft == Some(draft);
                }
            }
            WritingEvent::Notice(Notice::Failed { draft, .. }) if self.is_full => {
                // The files could not be left out, and it does not go at all. That they are not to go holds.
                let mut letters = self.letters.iter_mut();
                let letter = letters.find(|one| one.draft == Some(draft));
                if let Some(last) = letter.and_then(|letter| letter.sendings.last_mut()) {
                    last.before = None;
                }
            }
            WritingEvent::Notice(Notice::SentChanged { .. }) => self.of_changes += 1,
            WritingEvent::Notice(Notice::Sent { draft }) => self.told_sent.push(draft),
            WritingEvent::Notice(Notice::TooLate { draft }) => {
                let letter = self.letters.iter_mut().find(|one| one.draft == Some(draft));
                let letter = letter.expect("it was sent");
                letter.is_taken_back = false;
                if !letter.is_deleted && letter.deleted.take().is_some() {
                    letter.is_discarded = false;
                }
                if let Some(last) = letter.sendings.last_mut()
                    && let Some(before) = last.before.take()
                {
                    last.files = before;
                }
                // No window comes for it any more.
                let letters = &self.letters;
                self.coming
                    .retain(|(_, of)| letters[*of].draft != Some(draft));
            }
            WritingEvent::Answered {
                draft,
                to: OutboxTask::UndoDiscard,
                result: Ok(()),
            } => {
                let mut letters = self.letters.iter_mut();
                let letter = letters.find(|one| one.draft == Some(draft));
                let letter = letter.expect("it was deleted");
                (letter.is_discarded, letter.deleted) = (false, None);
                letter.is_deleted = false;
            }
            WritingEvent::Answered {
                draft,
                to: OutboxTask::SendWithoutFiles,
                result: Ok(()),
            } => {
                // What is too late after this is something else.
                let mut letters = self.letters.iter_mut();
                let letter = letters.find(|one| one.draft == Some(draft));
                if let Some(last) = letter.and_then(|letter| letter.sendings.last_mut()) {
                    last.before = None;
                }
            }
            WritingEvent::Answered {
                draft,
                to: OutboxTask::SendWithoutFiles,
                result: Err(_),
            } => {
                // It could not be written down, and it does not go. That they are not to go holds.
                let mut letters = self.letters.iter_mut();
                let letter = letters.find(|one| one.draft == Some(draft));
                if let Some(last) = letter.and_then(|letter| letter.sendings.last_mut()) {
                    last.before = None;
                }
            }
            WritingEvent::Answered {
                draft,
                to: OutboxTask::DeleteUnsent,
                result,
            } => {
                assert_eq!(result, Ok(()));
                let mut letters = self.letters.iter_mut();
                let letter = letters.find(|one| one.draft == Some(draft));
                letter.expect("it was deleted").is_deleted = true;
            }
            WritingEvent::Outbox(messages) => {
                let rows = messages.into_iter().map(|one| (one.draft, one.state));
                self.shown = rows.collect();
                let unsure = self.shown.iter().filter(|(_, state)| {
                    matches!(state, OutboxState::Checking | OutboxState::Unsure)
                });
                self.unsure.extend(unsure.map(|(draft, _)| *draft));
            }
            WritingEvent::Closed { compose, how } if self.is_open(compose) => self.closed(how),
            _ => {}
        }
    }

    /// Whether another device did something to what the server has of `draft`.
    fn was_touched(&self, draft: DraftId) -> bool {
        let letter = self.letters.iter().find(|one| one.draft == Some(draft));
        let Some(name) = letter.and_then(|letter| letter.words.first()) else {
            return true;
        };
        let mut mails = self.world.mails();
        if mails.iter().any(|mail| is_of(mail, name)) {
            // A copy without any word of ours may be this one's, too: one with a file alone, made before the first.
            let is_wordless = |mail: &Mail| letters_of(&mail.html, "mine").is_empty();
            mails.retain(|mail| is_of(mail, name) || is_wordless(mail));
        }
        // Otherwise the server has it without a word yet, and it cannot be told from the others.
        mails
            .iter()
            .any(|mail| !mail.is_draft || mail.is_deleted || !theirs_in(mail).is_empty())
    }

    fn closed(&mut self, how: Closed) {
        let Some(open) = self.window.take() else {
            return;
        };
        let now = self.ended_at.unwrap_or_else(tokio::time::Instant::now);
        let is_heard = |at: tokio::time::Instant| now.saturating_duration_since(at) >= LAST_MOMENT;
        let letter = &mut self.letters[open.letter];
        // What was typed before the button was pressed goes along. So does what was typed after it, but for the
        // moment in which the window went, when nobody could hear it any more.
        let heard = open.typed.iter().filter(|at| is_heard(**at));
        let heard = open
            .pressed
            .unwrap_or(usize::MAX)
            .saturating_add(heard.count());
        let late = letter
            .words
            .split_off(heard.min(letter.words.len()))
            .into_iter();
        letter.late.extend(late);
        let was_pressed = open.pressed.is_some();
        for (one, at) in open.to {
            if !was_pressed || at.is_none_or(is_heard) {
                letter.to.push(one);
            } else {
                letter.late.insert(one);
            }
        }
        match how {
            Closed::Sending(draft) => {
                letter.draft = Some(draft);
                let files = open.files.into_iter().map(|(_, name)| name).collect();
                letter.sendings.push(Sending {
                    files,
                    before: None,
                    gone: open.is_sending.or(open.crossed).expect("Send was pressed"),
                    account: letter.account,
                });
                (letter.deleted, letter.is_deleted) = (None, false);
                letter.is_taken_back = false;
            }
            Closed::Kept { draft, .. } => letter.draft = draft.or(letter.draft),
            Closed::Discarded(draft) => {
                letter.draft = Some(draft);
                letter.is_discarded = true;
            }
            // It was thrown away, and this computer never had it.
            Closed::Lost => letter.is_discarded = true,
            Closed::Nothing | Closed::NoAccount => {}
        }
        // It was closing, and Send came as it went.
        let has_crossed =
            open.wants_close && open.sent_at.is_some_and(|at| at.elapsed() < CROSSING);
        assert!(
            open.is_sending.is_none()
                || open.may_stay
                || has_crossed
                || !matches!(how, Closed::Kept { .. }),
            "it was to be sent"
        );
    }

    async fn open_new(&mut self) {
        let start = match self.answers.take() {
            None => Start::New { account: None },
            Some(is_forward) => {
                let kind = if is_forward {
                    AnswerKind::Forward
                } else {
                    AnswerKind::Reply
                };
                let message = match self.received {
                    Some(message) => message,
                    None => self.receive().await,
                };
                Start::Answer { message, kind }
            }
        };
        let compose = self.bench.next_compose();
        self.letters.push(Letter::default());
        self.coming.push((compose, self.letters.len() - 1));
        self.send(WritingCommand::Open { compose, start });
    }

    /// A message with a file comes in.
    async fn receive(&mut self) -> MessageId {
        let files: &[(&str, &[u8])] = &[("given.txt", b"given.txt")];
        let id = self.world.put("<p>Shall we?</p>", files);
        let known = self.world.known(&self.bench, self.first, &id, false);
        let message = known.await;
        self.received = Some(message);
        message
    }

    /// The letter the user goes on with: the last one that is not sent or thrown away.
    fn last(&self) -> Option<usize> {
        let last = self.letters.len().checked_sub(1)?;
        let is_aside = self.aside.as_ref().is_some_and(|open| open.letter == last);
        self.letters[last].draft.filter(|_| !is_aside).map(|_| last)
    }

    #[allow(clippy::too_many_lines)]
    pub(super) async fn step(&mut self, step: Step) {
        self.note_requests();
        self.log.push(format!("{step:?}"));
        self.is_rough |= matches!(
            step,
            Step::Trouble(..)
                | Step::TroubleAfter(..)
                | Step::Offline
                | Step::AccountGoes
                | Step::Quit
                | Step::Kill
                | Step::WithoutFilesFull(..)
        );
        match step {
            Step::Type => {
                if self.window.is_none() {
                    if self.coming.is_empty() {
                        self.open_new().await;
                    }
                    self.hear(Duration::from_millis(5)).await;
                }
                let word = self.word("mine");
                let Some(open) = &mut self.window else {
                    return;
                };
                let compose = open.compose;
                open.text += &["<p>", &word, "</p>"].concat();
                open.typed.push(tokio::time::Instant::now());
                let letter = &mut self.letters[open.letter];
                letter.words.push(word.clone());
                if letter.words.len() == 1 {
                    self.bench.address(compose, "sam@example.com");
                    self.bench.subject(compose, &word);
                }
                self.send(WritingCommand::Edited { compose });
            }
            Step::Give => {
                self.is_mute = false;
                self.give();
            }
            Step::Address => {
                let word = self.word("mineto");
                let Some(open) = &mut self.window else {
                    return;
                };
                if !self.letters[open.letter].words.is_empty() {
                    let compose = open.compose;
                    let late = open.pressed.map(|_| tokio::time::Instant::now());
                    open.to.push((word.clone(), late));
                    self.log.push(format!("to {word}"));
                    self.bench.address(compose, &(word + "@example.com"));
                }
            }
            Step::Mute => self.is_mute = true,
            Step::Turn => {
                self.hear(Duration::from_millis(5)).await;
                if self.coming.is_empty() {
                    self.turn();
                }
            }
            Step::Answer(is_forward) => self.answers = Some(is_forward),
            Step::Attach => {
                let name = self.word("mfiles") + ".txt";
                if let Some(open) = &self.window {
                    let compose = open.compose;
                    let file = self.bench.file(&name, name.as_bytes());
                    self.send(WritingCommand::AttachFiles {
                        compose,
                        files: vec![file],
                        in_text: false,
                    });
                }
            }
            Step::RemoveFile(which) => {
                let Some(open) = &self.window else {
                    return;
                };
                if !open.files.is_empty() {
                    let file = open.files[usize::from(which) % open.files.len()].0;
                    let compose = open.compose;
                    self.send(WritingCommand::RemoveFile { compose, file });
                }
            }
            Step::Send => {
                // Nothing is sent from an empty window, so what is typed next is not typed after it.
                let window = self.window.as_ref();
                if window.is_none_or(|open| self.letters[open.letter].words.is_empty()) {
                    return;
                }
                self.pressed();
                let Some(open) = self.window.as_mut() else {
                    return;
                };
                if std::mem::take(&mut open.is_stopped) {
                    open.is_sending = None;
                }
                open.is_sending
                    .get_or_insert(self.world.record().went.len());
                open.sent_at = Some(tokio::time::Instant::now());
                open.presses += 1;
                let compose = open.compose;
                self.send(WritingCommand::Send {
                    compose,
                    anyway: true,
                });
            }
            Step::Close => {
                self.pressed();
                if let Some(open) = &mut self.window {
                    open.wants_close = true;
                    let compose = open.compose;
                    self.send(WritingCommand::Close {
                        compose,
                        lose: false,
                    });
                }
            }
            Step::Discard => {
                self.pressed();
                if let Some(open) = &mut self.window {
                    open.may_stay = true;
                    let compose = open.compose;
                    self.send(WritingCommand::Discard { compose });
                }
            }
            Step::UndoUnheard(is_killed) => {
                self.bench.hold_opening();
                Box::pin(self.step(Step::UndoDiscard)).await;
                self.bench.opening_is_held().await;
                if is_killed {
                    self.kill().await;
                } else {
                    self.quit().await;
                }
                let is_draft = |letter: &Letter| !letter.is_discarded;
                assert!(
                    self.letters.last().is_some_and(is_draft),
                    "it was taken back"
                );
            }
            Step::UndoDiscard => {
                let Some(letter) = self.last().filter(|_| self.window.is_none()) else {
                    return;
                };
                if self.letters[letter].deleted.is_some() {
                    self.undelete(letter).await;
                } else if self.letters[letter].is_discarded && self.coming.is_empty() {
                    let compose = self.bench.next_compose();
                    self.coming.push((compose, letter));
                    self.was_cut_off = true;
                    self.letters[letter].is_wanted_back = true;
                    let draft = self.letters[letter].draft.unwrap();
                    self.send(WritingCommand::UndoDiscard {
                        draft,
                        compose: Some(compose),
                    });
                }
            }
            Step::Open(how) => self.open(how).await,
            Step::TakeBack => {
                let Some(letter) = self.last().filter(|_| self.window.is_none()) else {
                    return;
                };
                if !self.letters[letter].sendings.is_empty() && self.coming.is_empty() {
                    let compose = self.bench.next_compose();
                    self.coming.push((compose, letter));
                    self.letters[letter].is_taken_back = true;
                    let draft = self.letters[letter].draft.unwrap();
                    self.send(WritingCommand::TakeBack { draft, compose });
                }
            }
            Step::SendWithoutFiles => self.without_files(),
            Step::SendAgain => {
                if let Some((letter, state)) = self.waiting()
                    && matches!(
                        state,
                        OutboxState::Failed { .. }
                            | OutboxState::Unsure
                            | OutboxState::NotSentAgain { .. }
                            | OutboxState::DeletedElsewhere
                            | OutboxState::GoneFromServer
                    )
                {
                    let letter = &mut self.letters[letter];
                    if matches!(
                        state,
                        OutboxState::Unsure
                            | OutboxState::NotSentAgain { .. }
                            | OutboxState::GoneFromServer
                    ) {
                        // It says that the recipients may have it twice.
                        letter.is_doubled = true;
                        letter.sendings.extend(letter.sendings.last().cloned());
                    }
                    let draft = letter.draft.unwrap();
                    self.send(WritingCommand::SendAgain { draft });
                }
            }
            Step::DeleteUnsent => {
                if let Some((letter, _)) = self.waiting() {
                    let gone = self.world.record().went.len();
                    let letter = &mut self.letters[letter];
                    (letter.is_discarded, letter.deleted) = (true, Some(gone));
                    let draft = letter.draft.unwrap();
                    self.send(WritingCommand::DeleteUnsent { draft });
                }
            }
            Step::SetAccount => {
                if let Some(open) = &self.window {
                    let compose = open.compose;
                    let is_first = self.letters[open.letter].account == Some(self.first);
                    let account = if is_first { self.second } else { self.first };
                    self.send(WritingCommand::SetAccount { compose, account });
                }
            }
            Step::KeepThis => {
                if let Some(letter) = self.last()
                    && let Some(draft) = self.letters[letter].draft
                {
                    // The user knows of the versions there are.
                    let mails = self.world.mails();
                    for mail in mails.into_iter().filter(|mail| mail.is_draft) {
                        self.seen.extend(theirs_in(&mail));
                    }
                    self.send(WritingCommand::DropOtherVersion { draft });
                }
            }
            Step::There(act, which) => {
                let drafts = self.world.drafts();
                if !drafts.is_empty() {
                    let id = &drafts[usize::from(which) % drafts.len()].id;
                    let word = self.word("theirs");
                    self.world.act(id, act, &word);
                }
            }
            Step::Around(what, is_after, act) => {
                let word = self.word("theirs");
                self.world.act_around(what, is_after, act, word);
            }
            Step::Offline => {
                self.bench.network.send_replace(Connectivity::Offline);
            }
            Step::Online => {
                self.bench.network.send_replace(Connectivity::Online);
            }
            Step::AccountGoes => {
                self.may_double = true;
                self.was_away = true;
                let first = self.first;
                self.bench
                    .mailboxes
                    .send_modify(|all| all.retain(|(id, _)| *id != first));
                self.world.account_left();
                for open in [&mut self.window, &mut self.aside].into_iter().flatten() {
                    open.may_stay = true;
                }
            }
            Step::AccountIsBack => self.account_is_back(),
            Step::Trouble(what, how) => {
                self.may_double |= how == Wrong::Late;
                self.was_refused |= how == Wrong::Refused;
                self.world.fail(what, how);
            }
            Step::TroubleAfter(first, what, how) => {
                self.may_double |= how == Wrong::Late;
                self.world.fail_after(first, what, how);
            }
            Step::Slow(what) => self.world.slow(what, Duration::from_millis(40)),
            Step::SlowTokens => self.slow_tokens(Duration::from_millis(15)),
            Step::UndoTime(is_long) => {
                let undo = if is_long {
                    UndoWindow::Seconds5
                } else {
                    UndoWindow::Off
                };
                self.bench.settings.send_modify(|all| all.undo_send = undo);
            }
            Step::Saved => {
                self.hear(Duration::from_millis(5)).await;
                let end = tokio::time::Instant::now() + REST;
                let has_words = |desk: &Self| {
                    let open = desk.window.as_ref();
                    open.is_some_and(|open| !desk.letters[open.letter].words.is_empty())
                };
                while has_words(self) && self.world.drafts().is_empty() {
                    assert!(tokio::time::Instant::now() < end, "it is not saved");
                    self.hear(Duration::from_millis(5)).await;
                }
            }
            Step::Quit => {
                self.is_mute = false;
                self.give();
                self.turn();
                self.give();
                self.turn();
                self.quit().await;
            }
            Step::Kill => self.kill().await,
            Step::WithoutFilesFull(end, has_room) => self.without_files_full(end, has_room).await,
            Step::SlowCopy => {
                let open = self.window.as_ref();
                let draft = open.and_then(|open| self.letters[open.letter].draft);
                if let Some(draft) = draft
                    && let Some(row) = self.bench.store.draft(draft).await.unwrap()
                    && let Some(copy) = row.server
                {
                    self.world.slow_draft(&copy.id, LONG_LOOK);
                }
            }
            Step::PastStore(act, is_discarded) => self.past_store(act, is_discarded).await,
            Step::SlowOutbox => self.bench.slow_outbox(2, LAST_MOMENT + LAST_MOMENT / 2),
            Step::Cut(at) => self.world.cut(at),
            Step::Keeps(how) => self.world.keeps(how),
            Step::Full(what) => {
                let all = [
                    Refusal::Begin,
                    Refusal::Mark,
                    Refusal::Settle,
                    Refusal::SetCopy,
                ];
                let what = all[usize::from(what) % all.len()];
                if !self.refused.contains(&what) {
                    self.bench.refuse(what);
                    self.refused.push(what);
                }
            }
            Step::Room => self.allow_all(),
            Step::UntilOpened => {
                if self.window.is_none() && self.coming.is_empty() {
                    self.open_new().await;
                }
                self.until("a mail is open", |desk| desk.window.is_some())
                    .await;
            }
            Step::UntilKept => {
                let is_kept = |desk: &Self| {
                    let letter = desk.last().map(|letter| &desk.letters[letter]);
                    letter.is_some_and(|letter| letter.draft.is_some())
                };
                self.until("there is a draft", is_kept).await;
            }
            Step::UntilClosed => {
                self.until("the window is closed", |desk| desk.window.is_none())
                    .await;
            }
            Step::Run(millis) => self.hear(Duration::from_millis(millis.into())).await,
        }
        self.hear(Duration::from_millis(1)).await;
    }

    /// Goes on until this is so.
    async fn until(&mut self, what: &str, is_so: impl Fn(&Self) -> bool) {
        let end = tokio::time::Instant::now() + PATIENCE;
        while !is_so(self) {
            assert!(tokio::time::Instant::now() < end, "never: {what}");
            self.hear(Duration::from_millis(5)).await;
        }
    }

    fn allow_all(&mut self) {
        for what in self.refused.drain(..) {
            self.bench.allow(what);
        }
    }

    /// The letter that waits in the outbox, and how it is shown there.
    fn waiting(&self) -> Option<(usize, OutboxState)> {
        let letter = self.last().filter(|_| self.window.is_none())?;
        let shown = self.shown.get(&self.letters[letter].draft?)?;
        let is_there = !self.letters[letter].is_taken_back && self.coming.is_empty();
        is_there.then(|| (letter, shown.clone()))
    }

    /// "Send without the files": all of them while they go up, and otherwise the ones that are named.
    fn without_files(&mut self) {
        let Some((letter, state)) = self.waiting() else {
            return;
        };
        if !matches!(
            state,
            OutboxState::Files { .. } | OutboxState::Failed { .. }
        ) {
            return;
        }
        let files = state.named_files().to_vec();
        let named: BTreeSet<_> = files.iter().map(|name| name.as_str().to_owned()).collect();
        let letter = &mut self.letters[letter];
        let Some(sending) = letter.sendings.last_mut() else {
            return;
        };
        let before = sending.files.clone();
        sending
            .files
            .retain(|name| !named.is_empty() && !named.contains(name));
        sending.before = Some(before);
        let draft = letter.draft.unwrap();
        self.send(WritingCommand::SendWithoutFiles { draft, files });
    }

    async fn without_files_full(&mut self, end: Option<End>, has_room: bool) {
        if self.waiting().is_none() || self.aside.is_some() {
            return;
        }
        for (table, what) in FULL {
            self.bench.execute(&format!(
                "CREATE TRIGGER full_{table}_{what} BEFORE {what} ON {table} \
                 BEGIN SELECT RAISE(FAIL, 'full'); END;"
            ));
        }
        self.is_full = true;
        self.without_files();
        self.hear(CROSSING).await;
        if has_room {
            self.has_room();
        }
        match end {
            Some(End::Quit) => self.quit().await,
            Some(End::Kill) => self.kill().await,
            None => {}
        }
        if !has_room {
            self.has_room();
        }
    }

    fn has_room(&mut self) {
        for (table, what) in FULL {
            self.bench
                .execute(&format!("DROP TRIGGER full_{table}_{what};"));
        }
        self.is_full = false;
    }

    /// Only for the first mail: nothing else can be read meanwhile either.
    async fn past_store(&mut self, act: Act, is_discarded: bool) {
        if !W::SAVES_PAST_STORE || !self.letters.is_empty() || !self.coming.is_empty() {
            return;
        }
        self.open_new().await;
        let end = tokio::time::Instant::now() + REST;
        while self.window.is_none() {
            assert!(tokio::time::Instant::now() < end, "it does not open");
            self.hear(Duration::from_millis(5)).await;
        }
        self.bench.rename("drafts", "fields", "elsewhere");
        Box::pin(self.step(Step::Type)).await;
        self.world.slow(Moment::Make, CROSSING);
        Box::pin(self.step(Step::Close)).await;
        while self.world.drafts().is_empty() {
            assert!(tokio::time::Instant::now() < end, "it is not kept");
            self.hear(Duration::from_millis(5)).await;
        }
        // It stays open, for there is more to keep, which the editor does not give yet.
        self.is_mute = true;
        Box::pin(self.step(Step::Type)).await;
        self.hear(CROSSING * 3).await;
        self.world.slow_no_more();
        Box::pin(self.step(Step::There(act, 0))).await;
        if is_discarded {
            Box::pin(self.step(Step::Discard)).await;
            Box::pin(self.step(Step::Give)).await;
            self.hear(CROSSING * 3).await;
        }
        self.bench.rename("drafts", "elsewhere", "fields");
        Box::pin(self.step(Step::Give)).await;
        self.hear(CROSSING).await;
    }

    /// "Undo" after it was deleted from the outbox: it waits there again, unless it is gone for good.
    async fn undelete(&mut self, letter: usize) {
        let draft = self.letters[letter].draft.unwrap();
        self.send(WritingCommand::UndoDiscard {
            draft,
            compose: None,
        });
        self.was_cut_off = true;
        self.hear(CROSSING).await;
    }

    fn account_is_back(&self) {
        let first = self.first;
        self.bench.mailboxes.send_if_modified(|all| {
            let is_gone = all.iter().all(|(id, _)| *id != first);
            if is_gone {
                all.insert(0, (first, self.world.mailbox(1)));
            }
            is_gone
        });
    }

    fn slow_tokens(&self, wait: Duration) {
        for (_, tokens) in self.bench.mailboxes.borrow().iter() {
            *tokens.wait.lock().unwrap() = wait;
        }
    }

    async fn open(&mut self, how: u8) {
        let Some(letter) = self.last().filter(|_| self.window.is_none()) else {
            return;
        };
        let (Some(draft), true) = (self.letters[letter].draft, self.coming.is_empty()) else {
            return;
        };
        if self.letters[letter].is_discarded {
            return;
        }
        let row = self.bench.store.draft(draft).await.unwrap();
        let Some(row) = row else {
            return;
        };
        let mut starts = Vec::new();
        if how.is_multiple_of(2) && row.outbox.is_none() {
            starts.push(Start::Draft(draft));
        }
        if !how.is_multiple_of(3)
            && row.account == self.first
            && let Some(copy) = &row.server
        {
            let known = self
                .world
                .known(&self.bench, self.first, copy.id.as_str(), true);
            starts.push(Start::Message(known.await));
            self.takes_back = row.outbox.is_some();
            self.letters[letter].is_taken_back |= self.takes_back;
        }
        for start in starts {
            let compose = self.bench.next_compose();
            self.coming.push((compose, letter));
            self.send(WritingCommand::Open { compose, start });
        }
    }

    /// my-mail is closed and started again.
    async fn quit(&mut self) {
        // The end may wait for the server, and what is heard after it was said long before.
        self.ended_at = Some(tokio::time::Instant::now());
        self.bench.stop().await;
        self.world.ended(false);
        self.hear_the_end();
        let rows = self.bench.store.drafts().await.unwrap();
        self.taken_back_unheard(&rows);
        self.ended_at = None;
        // Only now is all heard that was said before the end, such as why it is not sent.
        for open in [self.window.take(), self.aside.take()]
            .into_iter()
            .flatten()
        {
            let was_sending = open.is_sending.is_some() && !open.may_stay;
            assert!(!was_sending, "nobody says that it was not sent");
            let to = open.to.into_iter().map(|(one, _)| one);
            self.letters[open.letter].to.extend(to);
        }
        self.coming.clear();
        self.was_cut_off = true;
        self.started = my_mail_model::Timestamp::now();
        self.bench.start();
        self.shown.clear();
    }

    /// my-mail ended before it said what became of Undo: what is stored tells it, and nothing but Undo makes a draft of what was thrown
    /// away.
    fn taken_back_unheard(&mut self, rows: &[my_mail_store::DraftRow]) {
        for letter in &mut self.letters {
            let row = rows.iter().find(|row| Some(row.id) == letter.draft);
            let is_draft = row.is_some_and(|row| !row.dropped);
            letter.is_discarded &= !(std::mem::take(&mut letter.is_wanted_back) && is_draft);
        }
    }

    /// What was said before my-mail ended. What it asks for is not answered any more.
    fn hear_the_end(&mut self) {
        while let Some(CoreEvent::Writing(event)) = self.bench.events.try_recv() {
            self.log.push(format!("<< {event:?}"));
            if !matches!(event, WritingEvent::ContentWanted { .. }) {
                self.heard(event);
            }
        }
    }

    /// my-mail is killed. What was typed a moment ago may be lost; what is stored may not be, from here on.
    async fn kill(&mut self) {
        self.bench.kill().await;
        self.world.ended(true);
        self.hear_the_end();
        let asked: Vec<usize> = self.coming.drain(..).map(|(_, letter)| letter).collect();
        self.was_cut_off = true;
        self.is_mute = false;
        let rows = self.bench.store.drafts().await.unwrap();
        self.taken_back_unheard(&rows);
        // That another device's version became a draft of its own was written down, and may not have been said.
        let mails = self.world.mails();
        for letter in &mut self.letters {
            let Some(row) = rows.iter().find(|row| Some(row.id) == letter.draft) else {
                continue;
            };
            let own = row.server.as_ref().map(|copy| copy.id.as_str());
            letter.are_two |= mails.iter().any(|mail| {
                Some(mail.id.as_str()) != own
                    && !self.world.was_made_for(mail, row)
                    && letter.words.first().is_some_and(|name| is_of(mail, name))
            });
        }
        // A button of the outbox may not have been heard any more.
        for (number, letter) in self.letters.iter_mut().enumerate() {
            let row = rows.iter().find(|row| Some(row.id) == letter.draft);
            letter.is_taken_back &=
                !(asked.contains(&number) && row.is_some_and(|row| row.outbox.is_some()));
            if let Some(row) = row.filter(|row| !row.dropped)
                && letter.deleted.take().is_some()
            {
                letter.is_discarded = row.outbox.is_none() && letter.sendings.is_empty();
            }
            if let Some(last) = letter.sendings.last_mut()
                && let Some(before) = last.before.take()
                && let Some(row) = row
            {
                let mut files = row.files.iter().filter(|file| !file.dropped);
                if files.any(|file| !last.files.contains(file.name.as_str())) {
                    last.files = before;
                }
            }
        }
        for open in [self.window.take(), self.aside.take()]
            .into_iter()
            .flatten()
        {
            let (stored, to) = self.stored(open.letter).await;
            let letter = &mut self.letters[open.letter];
            letter.words.retain(|word| stored.contains(word));
            let all = open.to.into_iter().map(|(one, _)| one);
            letter.to.extend(all.filter(|one| to.contains(one)));
            // Send was pressed, and all that did not come any more is that the window went. The same for
            // Discard, without which no draft is hidden.
            let row = rows.iter().find(|row| Some(row.id) == letter.draft);
            letter.is_discarded = open.pressed.is_some() && row.is_some_and(|row| row.dropped);
            if let Some(gone) = open.is_sending
                && row.is_some_and(|row| row.outbox.is_some())
            {
                let files = open.files.into_iter().map(|(_, name)| name).collect();
                letter.sendings.push(Sending {
                    files,
                    before: None,
                    gone,
                    account: letter.account,
                });
                (letter.is_taken_back, letter.deleted) = (false, None);
                letter.is_deleted = false;
            }
        }
        self.started = my_mail_model::Timestamp::now();
        self.bench.start();
        self.shown.clear();
    }

    /// The words of a letter in its draft here, and to whom it goes.
    async fn stored(&self, letter: usize) -> (BTreeSet<String>, BTreeSet<String>) {
        let Some(draft) = self.letters[letter].draft else {
            return Default::default();
        };
        let Some((row, body)) = self.bench.store.whole_draft(draft).await.unwrap() else {
            return Default::default();
        };
        (letters_of(&body, "mine"), letters_of(&row.fields, "mineto"))
    }

    /// Nothing goes wrong any more; everything comes to rest.
    pub(super) async fn rest(&mut self) {
        self.log.push("rest".to_owned());
        self.world.heal();
        self.allow_all();
        self.bench.network.send_replace(Connectivity::Online);
        self.account_is_back();
        self.slow_tokens(Duration::ZERO);
        if self.is_mute {
            self.is_mute = false;
            for _ in 0..2 {
                self.give();
                self.turn();
            }
        }
        self.hear(Duration::from_millis(100)).await;
        let begun = tokio::time::Instant::now();
        let end = begun + REST;
        let mut is_restarted = false;
        loop {
            for _ in 0..2 {
                self.turn();
                if self.window.as_ref().is_some_and(|open| !open.is_closing) {
                    self.pressed();
                }
                if let Some(open) = self.window.as_mut().filter(|open| !open.is_closing) {
                    open.is_closing = true;
                    let compose = open.compose;
                    self.send(WritingCommand::Close {
                        compose,
                        lose: false,
                    });
                }
            }
            self.hear(Duration::from_millis(30)).await;
            let rows = self.bench.store.drafts().await.unwrap();
            let is_at_rest = |row: &my_mail_store::DraftRow| {
                let waits = row.outbox.as_ref().is_some_and(|item| {
                    let is_over =
                        item.state.starts_with("failed") || item.state.starts_with("unknown");
                    // What is stored may be older than what is done: a pause can be over before its time.
                    let is_later =
                        matches!(self.shown.get(&row.id), Some(OutboxState::Later { .. }));
                    !(is_over || is_later && is_put_off(&item.state))
                });
                let is_saved = row.outbox.is_some()
                    || (row.saved_revision == row.revision
                        && row.files.iter().all(|file| {
                            !file.dropped
                                && (W::has(file)
                                    || self.was_refused
                                    || ((self.was_cut_off || self.was_away)
                                        && file.stored.is_none()))
                        }));
                // That a version was gone is written down first, and said after that.
                let is_said =
                    !row.was_gone || row.outbox.is_some() || self.told_changed.contains(&row.id);
                !row.dropped && !waits && is_saved && is_said
            };
            let is_closed = self.window.is_none() && self.aside.is_none();
            if is_closed
                && self.coming.is_empty()
                && rows.iter().all(is_at_rest)
                && self.world.is_tidy(&rows)
            {
                // What was written down a moment ago is said after that, and what slipped in only when that was looked for.
                self.hear(Duration::from_millis(30)).await;
                while self.is_untold() && tokio::time::Instant::now() < end {
                    self.hear(Duration::from_millis(30)).await;
                }
                return;
            }
            // One that was thrown away and refused is tried again after a minute, or at the next start.
            if is_closed
                && !is_restarted
                && begun.elapsed() > REST / 4
                && rows.iter().all(|row| row.dropped || is_at_rest(row))
            {
                is_restarted = true;
                self.quit().await;
                continue;
            }
            assert!(
                tokio::time::Instant::now() < end,
                "it does not come to rest: {rows:#?}; on the server: {:#?}",
                self.world.mails()
            );
        }
    }

    /// What is not as the user saw it in a message that went for `letter`.
    fn differs(
        &self,
        letter: &Letter,
        sending: &Sending,
        mail: &Mail,
        is_known: impl Fn(&str) -> bool,
    ) -> Option<String> {
        let is_shown =
            |what: &String, all: &[String]| all.contains(what) || letter.late.contains(what);
        let words = letters_of(&mail.html, "mine");
        if !letter.words.iter().all(|word| words.contains(word)) {
            return Some("an older text went".to_owned());
        }
        if !words.iter().all(|word| is_shown(word, &letter.words)) {
            let shown = &letter.words;
            return Some(format!("{words:?} went and {shown:?} was shown"));
        }
        let to = letters_of(&mail.to.join(" "), "mineto");
        if !letter.to.iter().all(|one| to.contains(one))
            || !to.iter().all(|one| is_shown(one, &letter.to))
        {
            let exactly = &letter.to;
            return Some(format!("it went to {to:?} and not to exactly {exactly:?}"));
        }
        let owner = if sending.account == Some(self.first) {
            1
        } else {
            2
        };
        if mail.owner != owner {
            return Some(format!("it went from another account: {}", mail.owner));
        }
        let files = &sending.files;
        (!are_shown(mail, files, is_known))
            .then(|| format!("{:?} went and {files:?} was shown", mail.files))
    }

    /// Of the versions `twins` of one mail, each message that went since the last order for `letter` is one, and no two
    /// are the same one: another text, its recipients or its files are told by none of the counts.
    fn each_is_a_version(
        &self,
        letter: &Letter,
        twins: &[&Letter],
        went: &[(bool, Mail)],
        is_known: impl Fn(&str) -> bool + Copy,
    ) {
        let (Some(name), Some(last)) = (letter.words.first(), letter.sendings.last()) else {
            return;
        };
        let versions: Vec<(&Letter, &Sending, bool)> = twins
            .iter()
            .flat_map(|twin| {
                let count = twin.sendings.len();
                let all = twin.sendings.iter().enumerate();
                all.map(move |(at, one)| (*twin, one, at + 1 == count))
            })
            .collect();
        let ours = went.iter().enumerate().skip(last.gone);
        let ours = ours.filter(|(_, (is_ours, mail))| {
            *is_ours && letters_of(&mail.html, "mine").contains(name)
        });
        let fits: Vec<Vec<usize>> = ours
            .map(|(at, (_, mail))| {
                let fits = versions.iter().enumerate().filter(|(_, version)| {
                    let (twin, sending, is_last) = version;
                    // What an earlier order was for is not known any more once it was taken back and changed.
                    at >= sending.gone
                        && (!is_last || self.differs(twin, sending, mail, is_known).is_none())
                });
                fits.map(|(version, _)| version).collect()
            })
            .collect();
        assert!(
            are_apart(&fits, &mut Vec::new()),
            "of {versions:#?} these went: {went:#?}"
        );
    }

    /// Something of another device went along that the user did not see, and nobody has said so yet.
    fn is_untold(&self) -> bool {
        let mut went = self.world.record().went.into_iter();
        !self.is_rough
            && self.of_changes + self.of_others == 0
            && went.any(|(is_ours, mail)| {
                is_ours
                    && theirs_in(&mail)
                        .iter()
                        .any(|what| !self.seen.contains(what))
            })
    }

    #[allow(clippy::too_many_lines, reason = "one promise after the other")]
    pub(super) async fn verify(&self) {
        let record = self.world.record();
        let mails = self.world.mails();
        let is_excused = |what: &str| record.excused.iter().any(|excused| excused.contains(what));
        let mut here = Vec::new();
        for row in self.bench.store.drafts().await.unwrap() {
            let (row, body) = self.bench.store.whole_draft(row.id).await.unwrap().unwrap();
            here.push((row, letters_of(&body, "mine")));
        }

        for letter in &self.letters {
            let Some(name) = letter.words.first() else {
                continue;
            };
            // What was typed is somewhere the user finds it.
            let has_all =
                |words: &BTreeSet<String>| letter.words.iter().all(|word| words.contains(word));
            let is_on_server = mails.iter().any(|mail| {
                has_all(&letters_of(&mail.html, "mine")) && !record.moved.contains(&mail.id)
            });
            let is_kept = here.iter().any(|(_, words)| has_all(words));
            assert!(
                letter.is_discarded || is_on_server || is_kept,
                "{letter:?} is lost; on the server: {mails:#?}; here: {here:#?}"
            );
            // The versions of one mail that the user has as two, this one among them, have words in common.
            let twins = self.letters.iter().filter(|other| {
                std::ptr::eq(*other, letter)
                    || other.words.iter().any(|word| letter.words.contains(word))
            });
            let twins: Vec<_> = twins.collect();
            let has_twin = twins.len() > 1;
            if has_twin && !self.may_double && !twins.iter().any(|twin| twin.is_doubled) {
                let is_known = |what: &str| self.seen.contains(what) || is_excused(what);
                self.each_is_a_version(letter, &twins, &record.went, is_known);
            }
            // Send was pressed: it is sent, or the outbox says that it is not.
            if let (Some(sending), false) = (letter.sendings.last(), letter.is_taken_back) {
                let (files, before) = (&sending.files, &sending.gone);
                let ours: Vec<_> = record
                    .went
                    .iter()
                    .enumerate()
                    .filter(|(_, (is_ours, mail))| {
                        *is_ours && letters_of(&mail.html, "mine").contains(name)
                    })
                    .collect();
                let waits = here
                    .iter()
                    .any(|(row, _)| Some(row.id) == letter.draft && row.outbox.is_some());
                let is_known = |what: &str| self.seen.contains(what) || is_excused(what);
                // Of two versions that both went, each is one of them.
                let its_own = ours.iter().rev().find(|(at, (_, mail))| {
                    at >= before && self.differs(letter, sending, mail, is_known).is_none()
                });
                let last = ours.last().filter(|(at, _)| at >= before);
                let went = match its_own {
                    Some(its_own) if has_twin => Some(its_own),
                    None if has_twin && waits => None,
                    _ => last,
                };
                // An attempt without an answer was not done, and another device sent just this message.
                let is_out = record.went[*before..].iter().any(|(is_ours, mail)| {
                    !is_ours
                        && has_all(&letters_of(&mail.html, "mine"))
                        && are_shown(mail, files, |_| false)
                });
                assert!(
                    letter.is_discarded || went.is_some() || is_out || waits,
                    "{letter:?} was to be sent"
                );
                if let Some((at, (_, mail))) = went {
                    let what = self.differs(letter, sending, mail, is_known);
                    assert!(what.is_none(), "{}", what.unwrap_or_default());
                    let elsewhere = record.went[*before..*at].iter().any(|(is_ours, mail)| {
                        // One that was sent between the last look at it and the request after that cannot be known.
                        !is_ours
                            && !is_excused(&mail.id)
                            && has_all(&letters_of(&mail.html, "mine"))
                    });
                    assert!(
                        !elsewhere || letter.are_two || letter.is_doubled || self.may_double,
                        "it went from another device and then from here"
                    );
                }
            }
            // Once it was deleted from the outbox it does not go any more.
            let after = record
                .went
                .iter()
                .skip(letter.deleted.unwrap_or(usize::MAX));
            let after = after.filter(|(_, mail)| letters_of(&mail.html, "mine").contains(name));
            let others = twins.iter().filter(|other| !std::ptr::eq(**other, letter));
            let of_others: usize = others.map(|other| other.sendings.len()).sum();
            assert!(
                self.may_double || after.filter(|(is_ours, _)| *is_ours).count() <= of_others,
                "{letter:?} went though it was deleted"
            );
            let went_from_here = || {
                let went = record.went.iter();
                went.filter(|(is_ours, mail)| {
                    *is_ours && letters_of(&mail.html, "mine").contains(name)
                })
                .count()
            };
            assert!(
                went_from_here() <= letter.sendings.len() + of_others,
                "{letter:?} went twice"
            );
            // An attempt nobody heard of, whose draft is somebody else's or gone, may still arrive: after it one goes only when the user
            // says so.
            let orphaned = record.orphaned.iter();
            let orphaned = orphaned.filter(|mail| letters_of(&mail.html, "mine").contains(name));
            let went = went_from_here() + orphaned.count();
            assert!(
                went_from_here() == 0 || went <= letter.sendings.len() + of_others,
                "{letter:?} went though nobody was asked again"
            );
            // Nor is it there twice, in Drafts or sent from here, unless the user was told of two.
            let copies = mails.iter().filter(|mail| {
                let is_draft = mail.is_draft && !mail.is_deleted && !mail.is_gone;
                let is_sent = || {
                    let mut went = record.went.iter();
                    went.any(|(is_ours, one)| *is_ours && one.id == mail.id)
                };
                (is_draft || is_sent())
                    && letters_of(&mail.html, "mine").contains(name)
                    && !record.apart.contains(&mail.id)
                    // What others made of a mail that was thrown away here is theirs.
                    && (!letter.is_discarded || theirs_in(mail).is_empty())
            });
            let was_told = letter.are_two || letter.is_doubled;
            assert!(
                copies.count() <= 1 || was_told || self.may_double || self.of_others > 0,
                "{letter:?} is there twice: {mails:#?}"
            );
            // It is said to be sent only when it was: by us, or by an attempt that had no answer, and then what went
            // is what is here.
            let is_told = letter
                .draft
                .is_some_and(|draft| self.told_sent.contains(&draft));
            let is_so = record.went.iter().any(|(is_ours, mail)| {
                let has_name = letters_of(&mail.html, "mine").contains(name);
                let is_as_here = || {
                    let theirs = theirs_in(mail);
                    let is_unsure = letter
                        .draft
                        .is_some_and(|draft| self.unsure.contains(&draft));
                    (record.unanswered > 0 || is_unsure || record.sent_unheard.contains(&mail.id))
                        && has_all(&letters_of(&mail.html, "mine"))
                        && theirs
                            .iter()
                            .all(|what| self.seen.contains(what) || is_excused(what))
                };
                has_name && (*is_ours || is_as_here())
            });
            assert!(!is_told || is_so, "{letter:?} is said to be sent");
        }

        self.world
            .check(self.letters.iter().any(|letter| letter.is_doubled));

        for (is_ours, mail) in &record.went {
            // Sent Items says what was sent.
            let now = self.world.copy_of(mail);
            let Some(now) = now else {
                // Of what nobody could know there is none, and the user had to say what became of it.
                let was_unsure = self.letters.iter().any(|letter| {
                    let words = letters_of(&mail.html, "mine");
                    letter
                        .words
                        .first()
                        .is_some_and(|word| words.contains(word))
                        && letter
                            .draft
                            .is_some_and(|draft| self.unsure.contains(&draft))
                });
                assert!(*is_ours && was_unsure, "Sent has no copy of {mail:?}");
                continue;
            };
            assert!(
                (&now.html, &now.to, files_of(&now)) == (&mail.html, &mail.to, files_of(mail))
                    || is_excused(&mail.id),
                "{now:?} was sent as {mail:?}"
            );
            assert!(!record.moved.contains(&mail.id) || is_excused(&mail.id));
            // Nothing of another device goes out from here that the user did not see. What slipped in right
            // before it went is told afterwards.
            for what in theirs_in(mail) {
                let is_seen = !is_ours || self.seen.contains(&what);
                assert!(is_seen || is_excused(&what), "{what} went unseen");
                assert!(
                    is_seen || self.of_changes + self.of_others > 0 || self.is_rough,
                    "{what} went along and nobody says so"
                );
            }
        }

        // What another device wrote is where it was, unless the user saw it before it went.
        let has_word = |act: &Act| !matches!(act, Act::Sent | Act::Deleted);
        for (_, what) in record.acts.iter().filter(|(act, _)| has_word(act)) {
            let is_on_server = mails
                .iter()
                .any(|mail| theirs_in(mail).contains(what) && !record.moved.contains(&mail.id));
            assert!(
                is_on_server || self.seen.contains(what) || is_excused(what),
                "{what} is lost"
            );
        }
    }
}

/// Without a connection: what the hub makes for the outgoing server, and that it does nothing else.
impl Desk<Office<false>> {
    /// Everything that can be done here is done.
    pub(super) async fn rest_here(&mut self) {
        self.log.push("rest here".to_owned());
        self.is_mute = false;
        for _ in 0..2 {
            self.give();
            self.turn();
        }
        self.hear(Duration::from_millis(100)).await;
        let end = tokio::time::Instant::now() + REST;
        loop {
            for _ in 0..2 {
                self.turn();
                if self.window.as_ref().is_some_and(|open| !open.is_closing) {
                    self.pressed();
                }
                if let Some(open) = self.window.as_mut().filter(|open| !open.is_closing) {
                    open.is_closing = true;
                    let compose = open.compose;
                    self.send(WritingCommand::Close {
                        compose,
                        lose: false,
                    });
                }
            }
            self.hear(Duration::from_millis(30)).await;
            let rows = self.bench.store.drafts().await.unwrap();
            let is_at_rest = |row: &my_mail_store::DraftRow| {
                let is_made = row.outbox.as_ref().is_none_or(|item| {
                    // A start ends the time to undo of all that waited then, and has no need to write that down.
                    let is_over = item.state.starts_with("held") && item.queued_at < self.started;
                    item.state.starts_with("failed")
                        || (is_over || item.state.starts_with("queued"))
                            && !row.parcels.is_empty()
                            && row.parcels.iter().all(|one| one.made_of == item.agreed)
                });
                !row.dropped && is_made
            };
            if self.window.is_none()
                && self.aside.is_none()
                && self.coming.is_empty()
                && rows.iter().all(is_at_rest)
            {
                self.hear(Duration::from_millis(30)).await;
                return;
            }
            assert!(
                tokio::time::Instant::now() < end,
                "it does not come to rest: {rows:#?}; on the server: {:#?}",
                self.world.mails()
            );
        }
    }

    /// What is sealed is what was agreed to; nothing is lost, nothing went, and nothing is left over.
    pub(super) async fn verify_here(&mut self) {
        let folder = self.bench.data().join("drafts");
        // What nobody needs any more is swept at a start.
        self.bench.stop().await;
        self.bench
            .store
            .tidy_drafts(my_mail_model::Timestamp::from_unix_millis(0), Vec::new())
            .await
            .unwrap();
        let rows = self.bench.store.drafts().await.unwrap();
        for letter in &self.letters {
            let row = rows.iter().find(|row| Some(row.id) == letter.draft);
            if letter.words.is_empty() || letter.is_discarded {
                assert!(
                    !letter.is_discarded || row.is_none(),
                    "{letter:?} was thrown away"
                );
                continue;
            }
            let row = row.unwrap_or_else(|| panic!("{letter:?} is lost"));
            let (_, body) = self.bench.store.whole_draft(row.id).await.unwrap().unwrap();
            let words = letters_of(&body, "mine");
            assert!(
                letter.words.iter().all(|word| words.contains(word)),
                "{letter:?} lost a word: {words:?}"
            );
            let waits = letter.sendings.last().filter(|_| !letter.is_taken_back);
            assert_eq!(
                row.outbox.is_some(),
                waits.is_some(),
                "{letter:?}: {row:#?}"
            );
            let (Some(sending), Some(item)) = (waits, &row.outbox) else {
                assert!(row.parcels.is_empty(), "a draft has no parcel");
                continue;
            };
            if item.state.starts_with("failed") {
                assert!(self.was_cut_off, "{letter:?}: {row:#?}");
                continue;
            }
            assert_eq!(row.parcels.len(), 1);
            let parcel = &row.parcels[0];
            assert!(parcel.is_certainly_here());
            let mut mail =
                super::office::read(&std::fs::read(folder.join(&parcel.bytes.file)).unwrap());
            mail.owner = if parcel.made_of.account == self.first {
                1
            } else {
                2
            };
            let what = self.differs(letter, sending, &mail, |_| false);
            assert!(what.is_none(), "{}", what.unwrap_or_default());
            let envelope: BTreeSet<_> = parcel
                .recipients
                .iter()
                .map(my_mail_model::EmailAddress::as_str)
                .collect();
            assert_eq!(envelope, mail.to.iter().map(String::as_str).collect());
        }

        // Neither server heard anything of it.
        for owner in [1, 2] {
            assert_eq!(self.world.post(owner).taken().len(), 0);
        }
        assert!(self.world.drafts().is_empty() && self.world.record().went.is_empty());
        let files = rows.iter().flat_map(|row| &row.files);
        let files = files.filter_map(|file| file.stored.clone());
        let parcels = rows.iter().flat_map(|row| &row.parcels);
        let wanted: BTreeSet<_> = files
            .chain(parcels.map(|one| one.bytes.file.clone()))
            .collect();
        let there: BTreeSet<_> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .map(|one| one.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(there, wanted, "each file on the disk belongs to a mail");
        self.bench.start();
    }
}
