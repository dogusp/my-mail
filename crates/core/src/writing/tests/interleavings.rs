//! Whatever the user, another device, the network and my-mail's end do to a mail, in whatever order and at
//! whatever moment: what was typed is sent or kept, nothing goes twice, nothing of another device is lost or
//! sent unseen, and Sent Items says what was sent.
//!
//! One mail after the other is written, with a word of its own for each time something is typed, here or
//! elsewhere. The editor is played by [`Desk`], which gives its text when it is asked, as the interface does.

use std::collections::BTreeSet;
use std::time::Duration;

use my_mail_model::DraftId;
use my_mail_sync::Connectivity;
use proptest::prelude::*;
use proptest::test_runner::Config;

use super::super::*;
use super::support::{Attached, Bench, Fault, Mail, Tokens};
use crate::Event as CoreEvent;

/// How long everything may take to come to rest in the end, on a busy machine too.
const REST: Duration = Duration::from_secs(40);

/// A pause that is longer than this is not waited for.
const LONG_PAUSE: Duration = Duration::from_secs(20);

/// How long the last step of closing takes at most, on a busy machine: what is typed in it is not heard. It is
/// far more than that takes; what is typed long after Send is for the tests of `meanwhile.rs`.
const LAST_MOMENT: Duration = Duration::from_secs(2);

/// Something that happens. The numbers pick among what there is.
#[derive(Debug, Clone)]
enum Step {
    /// The user types a word; the editor says so and gives it when it is asked.
    Type,
    /// The clock asks for the text, or the interface gives it by itself.
    Give,
    Attach,
    RemoveFile(u8),
    Send,
    Close,
    Discard,
    UndoDiscard,
    /// The mail is opened again: from this computer, from the list, or both at once.
    Open(u8),
    TakeBack,
    /// The other version is thrown away.
    KeepThis,
    /// Another device does something to one of the drafts there.
    Changed(u8),
    FileAdded(u8),
    SentThere(u8),
    DeletedThere(u8),
    Offline,
    Online,
    /// The first account is removed, or is back.
    AccountGoes,
    AccountIsBack,
    /// The next such request goes wrong.
    Trouble(u8, u8),
    /// The requests like this take long.
    Slow(u8),
    Quit,
    Kill,
    /// This many milliseconds pass.
    Run(u8),
}

fn step() -> impl Strategy<Value = Step> {
    let n = any::<u8>;
    prop_oneof![
        8 => Just(Step::Type),
        2 => Just(Step::Give),
        3 => Just(Step::Attach),
        1 => n().prop_map(Step::RemoveFile),
        6 => Just(Step::Send),
        3 => Just(Step::Close),
        2 => Just(Step::Discard),
        1 => Just(Step::UndoDiscard),
        5 => n().prop_map(Step::Open),
        2 => Just(Step::TakeBack),
        1 => Just(Step::KeepThis),
        4 => n().prop_map(Step::Changed),
        2 => n().prop_map(Step::FileAdded),
        2 => n().prop_map(Step::SentThere),
        1 => n().prop_map(Step::DeletedThere),
        1 => Just(Step::Offline),
        2 => Just(Step::Online),
        1 => Just(Step::AccountGoes),
        2 => Just(Step::AccountIsBack),
        3 => (n(), n()).prop_map(|(what, how)| Step::Trouble(what, how)),
        2 => n().prop_map(Step::Slow),
        1 => Just(Step::Quit),
        1 => Just(Step::Kill),
        9 => (0_u8..60).prop_map(Step::Run),
    ]
}

/// One mail the user writes, from the first word until it is sent or thrown away.
#[derive(Debug, Default)]
struct Letter {
    /// The words the user typed, in order. The first names it.
    words: Vec<String>,
    draft: Option<DraftId>,
    /// The user threw it away and did not take that back.
    is_discarded: bool,
    /// The files as they were shown when it was sent, and how many messages had gone then.
    sendings: Vec<(BTreeSet<String>, usize)>,
    /// It was taken out of the outbox since.
    is_taken_back: bool,
    /// The user was told that another device has a draft of its own of it, which may be sent beside this one. Or
    /// it moved to another account, and the old one may still have a copy.
    are_two: bool,
    account: Option<AccountId>,
}

/// The window of a mail.
#[derive(Debug)]
struct Open {
    compose: ComposeId,
    letter: usize,
    text: String,
    /// How many of the letter's words there were when a button was pressed after which the window goes, and
    /// nothing was said since; and when each word after that was typed.
    pressed: Option<usize>,
    typed: Vec<tokio::time::Instant>,
    files: Vec<(i64, String)>,
    /// Send was pressed and nothing was said yet: how many messages had gone then.
    is_sending: Option<usize>,
    /// Its account went since, or the user wants it thrown away: it may stay a draft.
    may_stay: bool,
    /// Close was pressed in the end and nothing was said that the user has to know first.
    is_closing: bool,
}

struct Desk {
    bench: Bench,
    first: AccountId,
    letters: Vec<Letter>,
    window: Option<Open>,
    /// What is being opened, and of which letter.
    coming: Vec<(ComposeId, usize)>,
    words: usize,
    /// What another device wrote and the user saw, or threw away knowing of it.
    seen: BTreeSet<String>,
    /// my-mail ended at least once, so a file whose copy was not done has to be attached again.
    has_ended: bool,
    /// The words and files another device added.
    theirs: Vec<String>,
    log: Vec<String>,
}

/// What happened, when it went wrong.
impl Drop for Desk {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let asked = self.bench.graph.asked();
            eprintln!("{}\n{}", self.log.join("\n"), asked.join("\n"));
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

fn names(mail: &Mail) -> BTreeSet<String> {
    mail.files.iter().map(|file| file.name.clone()).collect()
}

impl Desk {
    async fn new() -> Self {
        let mut bench = Bench::new().await;
        // The editor of this test always answers, however late it is its turn.
        bench.stop().await;
        bench.config.text_patience = REST;
        bench.start();
        let first = bench.account();
        bench.folders().await;
        bench.second_account().await;
        Self {
            bench,
            first,
            letters: Vec::new(),
            window: None,
            coming: Vec::new(),
            words: 0,
            seen: BTreeSet::new(),
            has_ended: false,
            theirs: Vec::new(),
            log: Vec::new(),
        }
    }

    fn word(&mut self, what: &str) -> String {
        self.words += 1;
        format!("{what}{}", self.words)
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
            self.log.push(format!("< {event:?}"));
            self.heard(event);
        }
    }

    fn is_open(&self, compose: ComposeId) -> bool {
        self.window
            .as_ref()
            .is_some_and(|open| open.compose == compose)
    }

    fn heard(&mut self, event: WritingEvent) {
        match event {
            WritingEvent::Opened(content) => {
                let at = self
                    .coming
                    .iter()
                    .position(|(id, _)| *id == content.compose);
                let (_, letter) = self.coming.remove(at.expect("it was asked for"));
                assert!(self.window.is_none(), "one draft has two windows");
                self.seen.extend(letters_of(&content.body, "theirs"));
                self.letters[letter].is_discarded = false;
                self.window = Some(Open {
                    compose: content.compose,
                    letter,
                    text: content.body.clone(),
                    pressed: None,
                    typed: Vec::new(),
                    files: Vec::new(),
                    is_sending: None,
                    may_stay: false,
                    is_closing: false,
                });
            }
            WritingEvent::NotOpened { compose, problem } => {
                // One that was taken back stays a draft: the user is told that it did not open.
                self.coming.retain(|(id, _)| *id != compose);
                assert!(!problem.details.contains("UNIQUE"), "{problem:?}");
            }
            WritingEvent::Raise { compose, .. } => self.coming.retain(|(id, _)| *id != compose),
            WritingEvent::ContentWanted { compose } if self.is_open(compose) => self.give(),
            WritingEvent::State(state) => {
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
                        .extend(names.filter(|name| name.starts_with("theirs")));
                    let letter = &mut self.letters[open.letter];
                    letter.draft = state.draft.or(letter.draft);
                    let before = letter.account.replace(state.account);
                    letter.are_two |= before.is_some_and(|before| before != state.account);
                }
            }
            WritingEvent::Blocked { compose, .. } | WritingEvent::Asked { compose, .. } => {
                if let Some(open) = &mut self.window
                    && open.compose == compose
                {
                    open.is_sending = None;
                    open.is_closing = false;
                    open.pressed = None;
                }
            }
            WritingEvent::Notice(Notice::ChangedElsewhere {
                draft, still_draft, ..
            }) => {
                for letter in &mut self.letters {
                    letter.are_two |= still_draft && letter.draft == Some(draft);
                }
                if let Some(open) = &mut self.window {
                    open.may_stay = true;
                    open.is_closing = false;
                    open.pressed = None;
                }
            }
            WritingEvent::Notice(Notice::TooLate { draft }) => {
                let letter = self.letters.iter_mut().find(|one| one.draft == Some(draft));
                letter.expect("it was sent").is_taken_back = false;
            }
            WritingEvent::Closed { compose, how } if self.is_open(compose) => self.closed(how),
            _ => {}
        }
    }

    fn closed(&mut self, how: Closed) {
        let Some(open) = self.window.take() else {
            return;
        };
        let letter = &mut self.letters[open.letter];
        // What was typed before the button was pressed goes along. So does what was typed after it, but for the
        // moment in which the window went, when nobody could hear it any more.
        let heard = open.typed.iter().filter(|at| at.elapsed() >= LAST_MOMENT);
        letter.words.truncate(
            open.pressed
                .unwrap_or(usize::MAX)
                .saturating_add(heard.count()),
        );
        match how {
            Closed::Sending(draft) => {
                letter.draft = Some(draft);
                let files = open.files.into_iter().map(|(_, name)| name).collect();
                let gone = open.is_sending.expect("Send was pressed");
                letter.sendings.push((files, gone));
                letter.is_taken_back = false;
            }
            Closed::Kept { draft, .. } => letter.draft = draft.or(letter.draft),
            Closed::Discarded(draft) => {
                letter.draft = Some(draft);
                letter.is_discarded = true;
            }
            Closed::Nothing | Closed::Lost | Closed::NoAccount => {}
        }
        assert!(
            open.is_sending.is_none() || open.may_stay || !matches!(how, Closed::Kept { .. }),
            "it was to be sent"
        );
    }

    fn open_new(&mut self) {
        let compose = self.bench.next_compose();
        self.letters.push(Letter::default());
        self.coming.push((compose, self.letters.len() - 1));
        self.send(WritingCommand::Open {
            compose,
            start: Start::New { account: None },
        });
    }

    /// The letter the user goes on with: the last one that is not sent or thrown away.
    fn last(&self) -> Option<usize> {
        let last = self.letters.len().checked_sub(1)?;
        self.letters[last].draft.map(|_| last)
    }

    #[allow(clippy::too_many_lines)]
    async fn step(&mut self, step: Step) {
        self.log.push(format!("{step:?}"));
        match step {
            Step::Type => {
                if self.window.is_none() {
                    if self.coming.is_empty() {
                        self.open_new();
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
            Step::Give => self.give(),
            Step::Attach => {
                let name = self.word("file") + ".txt";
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
                self.pressed();
                let Some(open) = self.window.as_mut() else {
                    return;
                };
                if self.letters[open.letter].words.is_empty() {
                    return;
                }
                open.is_sending
                    .get_or_insert(self.bench.graph.record().went.len());
                let compose = open.compose;
                self.send(WritingCommand::Send {
                    compose,
                    anyway: true,
                });
            }
            Step::Close => {
                self.pressed();
                if let Some(open) = &self.window {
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
            Step::UndoDiscard => {
                let Some(letter) = self.last().filter(|_| self.window.is_none()) else {
                    return;
                };
                if self.letters[letter].is_discarded && self.coming.is_empty() {
                    let compose = self.bench.next_compose();
                    self.coming.push((compose, letter));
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
            Step::KeepThis => {
                if let Some(letter) = self.last()
                    && let Some(draft) = self.letters[letter].draft
                {
                    // The user knows of the versions there are.
                    for mail in self.bench.graph.drafts() {
                        self.seen.extend(letters_of(&mail.html, "theirs"));
                        self.seen.extend(names(&mail));
                    }
                    self.send(WritingCommand::DropOtherVersion { draft });
                }
            }
            Step::Changed(which) => {
                let word = self.word("theirs");
                let is_done = self.elsewhere(which, |mail| {
                    mail.html += &["<p>", &word, "</p>"].concat();
                });
                self.theirs.extend(is_done.then_some(word));
            }
            Step::FileAdded(which) => {
                let name = self.word("theirs") + ".txt";
                let is_done = self.elsewhere(which, |mail| {
                    mail.files.push(Attached {
                        id: format!("other-{name}"),
                        bytes: name.clone().into_bytes(),
                        name: name.clone(),
                        content_id: None,
                    });
                });
                self.theirs.extend(is_done.then_some(name));
            }
            Step::SentThere(which) => {
                self.elsewhere(which, |mail| mail.is_draft = false);
            }
            Step::DeletedThere(which) => {
                self.elsewhere(which, |mail| mail.is_deleted = true);
            }
            Step::Offline => {
                self.bench.network.send_replace(Connectivity::Offline);
            }
            Step::Online => {
                self.bench.network.send_replace(Connectivity::Online);
            }
            Step::AccountGoes => {
                let first = self.first;
                self.bench
                    .mailboxes
                    .send_modify(|all| all.retain(|(id, _)| *id != first));
                if let Some(open) = &mut self.window {
                    open.may_stay = true;
                }
            }
            Step::AccountIsBack => self.account_is_back(),
            Step::Trouble(what, how) => {
                let what = [
                    "PATCH",
                    "POST /messages",
                    "/send",
                    "/move",
                    "/attachments",
                    "GET /messages",
                ][usize::from(what) % 6];
                let how = [
                    Fault::Lost,
                    Fault::NotDone,
                    Fault::Refused(429, "TooManyRequests"),
                    Fault::Refused(409, "ErrorIrresolvableConflict"),
                ][usize::from(how) % 4];
                self.bench.graph.fail(what, how);
            }
            Step::Slow(which) => {
                let what = ["PATCH", "/attachments", "/send", "GET /messages"];
                let what = what[usize::from(which) % what.len()];
                self.bench.graph.slow(what, Duration::from_millis(40));
            }
            Step::Quit => {
                self.give();
                self.quit().await;
            }
            Step::Kill => self.kill().await,
            Step::Run(millis) => self.hear(Duration::from_millis(millis.into())).await,
        }
        self.hear(Duration::from_millis(1)).await;
    }

    fn account_is_back(&self) {
        let first = self.first;
        self.bench.mailboxes.send_if_modified(|all| {
            let is_gone = all.iter().all(|(id, _)| *id != first);
            if is_gone {
                all.insert(0, (first, Tokens::default()));
            }
            is_gone
        });
    }

    fn elsewhere(&mut self, which: u8, change: impl FnOnce(&mut Mail)) -> bool {
        let drafts = self.bench.graph.drafts();
        if drafts.is_empty() {
            return false;
        }
        let id = drafts[usize::from(which) % drafts.len()].id.clone();
        self.bench.graph.elsewhere(|mails| {
            if let Some(mail) = mails.get_mut(&id) {
                change(mail);
            }
        });
        true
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
                .bench
                .known_of(self.first, copy.id.as_str(), true, |known| {
                    known.draft = true;
                });
            starts.push(Start::Message(known.await));
            if row.outbox.is_some() {
                self.letters[letter].is_taken_back = true;
            }
        }
        for start in starts {
            let compose = self.bench.next_compose();
            self.coming.push((compose, letter));
            self.send(WritingCommand::Open { compose, start });
        }
    }

    /// my-mail is closed and started again.
    async fn quit(&mut self) {
        self.bench.stop().await;
        self.hear_the_end();
        // Only now is all heard that was said before the end, such as why it is not sent.
        let was_sending = self
            .window
            .as_ref()
            .is_some_and(|open| open.is_sending.is_some() && !open.may_stay);
        assert!(!was_sending, "nobody says that it was not sent");
        self.window = None;
        self.coming.clear();
        self.has_ended = true;
        self.bench.start();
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
        self.hear_the_end();
        let open = self.window.take();
        self.coming.clear();
        self.has_ended = true;
        if let Some(last) = self.letters.len().checked_sub(1) {
            let stored = self.stored(last).await;
            // One that was closed was kept whole.
            if let Some(open) = open.filter(|open| open.letter == last) {
                self.letters[last]
                    .words
                    .retain(|word| stored.contains(word));
                // Send was pressed, and all that did not come any more is that the window went.
                let rows = self.bench.store.drafts().await.unwrap();
                let letter = &mut self.letters[last];
                let is_queued = |row: &my_mail_store::DraftRow| {
                    Some(row.id) == letter.draft && row.outbox.is_some()
                };
                // The same for Discard, without which no draft is hidden.
                let is_hidden =
                    |row: &my_mail_store::DraftRow| Some(row.id) == letter.draft && row.dropped;
                letter.is_discarded = open.pressed.is_some() && rows.iter().any(is_hidden);
                if let Some(gone) = open.is_sending
                    && rows.iter().any(is_queued)
                {
                    let files = open.files.into_iter().map(|(_, name)| name).collect();
                    letter.sendings.push((files, gone));
                    letter.is_taken_back = false;
                }
            }
        }
        self.bench.start();
    }

    /// The words of a letter in its draft here.
    async fn stored(&self, letter: usize) -> BTreeSet<String> {
        let mut words = BTreeSet::new();
        if let Some(draft) = self.letters[letter].draft
            && let Some((_, body)) = self.bench.store.whole_draft(draft).await.unwrap()
        {
            words = letters_of(&body, "mine");
        }
        words
    }

    /// Nothing goes wrong any more; everything comes to rest.
    async fn rest(&mut self) {
        self.log.push("rest".to_owned());
        self.bench.graph.heal();
        self.bench.network.send_replace(Connectivity::Online);
        self.account_is_back();
        self.hear(Duration::from_millis(100)).await;
        let end = tokio::time::Instant::now() + REST;
        loop {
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
            self.hear(Duration::from_millis(30)).await;
            let rows = self.bench.store.drafts().await.unwrap();
            let is_at_rest = |row: &my_mail_store::DraftRow| {
                let waits = row.outbox.as_ref().is_some_and(|item| {
                    let is_over =
                        item.state.starts_with("failed") || item.state.starts_with("unknown");
                    !is_over && !is_put_off(&item.state)
                });
                let is_saved = row.outbox.is_some()
                    || (row.saved_revision == row.revision
                        && row.files.iter().all(|file| {
                            !file.dropped
                                && (file.server_id.is_some()
                                    || (self.has_ended && file.stored.is_none()))
                        }));
                !row.dropped && !waits && is_saved
            };
            if self.window.is_none() && self.coming.is_empty() && rows.iter().all(is_at_rest) {
                return;
            }
            assert!(
                tokio::time::Instant::now() < end,
                "it does not come to rest: {rows:#?}"
            );
        }
    }

    #[allow(clippy::too_many_lines, reason = "one promise after the other")]
    async fn verify(&self) {
        let record = self.bench.graph.record();
        let mails = self.bench.graph.mails();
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
            // Send was pressed: it is sent, or the outbox says that it is not.
            if let (Some((files, before)), false) = (letter.sendings.last(), letter.is_taken_back) {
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
                let went = ours.last().is_some_and(|(at, _)| at >= before);
                // An attempt without an answer was not done, and another device sent just this message.
                let is_out = record.went[*before..].iter().any(|(is_ours, mail)| {
                    !is_ours && has_all(&letters_of(&mail.html, "mine")) && names(mail) == *files
                });
                assert!(
                    letter.is_discarded || went || is_out || waits,
                    "{letter:?} was to be sent"
                );
                if went {
                    let (at, (_, mail)) = ours.last().unwrap();
                    assert!(
                        has_all(&letters_of(&mail.html, "mine")),
                        "an older text went"
                    );
                    let sent = names(mail);
                    assert!(
                        sent == *files || sent.iter().chain(files).any(|name| is_excused(name)),
                        "{sent:?} went and {files:?} was shown"
                    );
                    let elsewhere = record.went[*before..*at].iter().any(|(is_ours, mail)| {
                        !is_ours && has_all(&letters_of(&mail.html, "mine"))
                    });
                    assert!(
                        !elsewhere || letter.are_two,
                        "it went from another device and then from here"
                    );
                }
            }
            let went = record.went.iter().filter(|(is_ours, mail)| {
                *is_ours && letters_of(&mail.html, "mine").contains(name)
            });
            assert!(
                went.count() <= letter.sendings.len(),
                "{letter:?} went twice"
            );
        }

        for (is_ours, mail) in &record.went {
            // Sent Items says what was sent.
            let now = mails.iter().find(|now| now.id == mail.id).unwrap();
            assert!(
                (&now.html, names(now)) == (&mail.html, names(mail)) || is_excused(&mail.id),
                "{now:?} was sent as {mail:?}"
            );
            assert!(!record.moved.contains(&mail.id) || is_excused(&mail.id));
            // Nothing of another device goes out from here that the user did not see.
            let theirs = letters_of(&mail.html, "theirs").into_iter();
            for what in theirs.chain(names(mail)) {
                assert!(
                    !is_ours
                        || !what.starts_with("theirs")
                        || self.seen.contains(&what)
                        || is_excused(&what),
                    "{what} went unseen"
                );
            }
        }

        // What another device wrote is where it was, unless the user saw it before it went.
        for what in &self.theirs {
            let is_on_server = mails.iter().any(|mail| {
                let mut there = letters_of(&mail.html, "theirs");
                there.extend(names(mail));
                there.contains(what) && !record.moved.contains(&mail.id)
            });
            assert!(
                is_on_server || self.seen.contains(what) || is_excused(what),
                "{what} is lost"
            );
        }
    }
}

async fn run(steps: Vec<Step>) {
    let mut desk = Desk::new().await;
    for step in steps {
        desk.step(step).await;
    }
    desk.rest().await;
    desk.verify().await;
    desk.bench.stop().await;
}

/// As many as the machine that waits for it can bear; `PROPTEST_CASES` asks for more.
fn config() -> Config {
    let asked = std::env::var_os("PROPTEST_CASES").is_some();
    let default = Config::default();
    Config {
        cases: if asked { default.cases } else { 64 },
        max_shrink_iters: 200,
        ..default
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn nothing_is_lost_or_sent_twice_whatever_happens(
        steps in proptest::collection::vec(step(), 1..30),
    ) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run(steps));
    }
}
