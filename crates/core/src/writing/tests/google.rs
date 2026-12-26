//! Gmail behind its own API, as a [`World`]: a fake Gmail for each account ([`my_mail_gmail::fake`]), whose requests are heard one by one,
//! so that whatever goes wrong or happens elsewhere happens at the moment a story names.
//!
//! - A sealed mail lies in a draft there until that draft is sent. Every version of a draft is another message, and another device that
//!   writes one anew gives it a `Message-ID` of its own.
//! - What Gmail sends it puts into Sent by itself, with our `Message-ID` or one of its own.
//! - An upload that comes late is known again by its session, so it makes no second draft.

use std::collections::{BTreeMap, BTreeSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use my_mail_auth::AccessToken;
use my_mail_gmail::fake::{FakeGmail, FakeMessage, FakeTokens, Fault, Listener};
use my_mail_gmail::{
    AccessTokens, DraftId as Place, GmailConfig, QuotaBudget, RetryPolicy, TokenProblem,
    TokenUnavailable,
};
use my_mail_model::{
    AccountId, Capabilities, ConfirmedFolders, DeltaCursor, DisplayName, FolderName, FolderRole,
    Identity, MessageId, NewAccess, NewAccount, Permissions, RemoteFolder, ServerId,
};
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{DraftFile, DraftRow, FolderChange, FolderPage, Store};

use super::office::{read, written};
use super::support::{Act, Attached, Bench, Gate, Mail, Record, Tokens};
use super::world::{Moment, World, Wrong};

pub(super) const INBOX: &str = "INBOX";
pub(super) const DRAFT: &str = "DRAFT";
pub(super) const SENT: &str = "SENT";
const TRASH: &str = "TRASH";
/// How long after its connection ended a late request is done.
const LATE: Duration = Duration::from_millis(40);

/// The beginnings of what is asked for, as the fake has the lines.
const UPLOAD: &str = "upload/gmail/v1/users/me/drafts";
const BATCH: &str = "POST /batch/";
const PIECE: &str = "PUT /upload/gmail/v1/sessions/";
const DRAFTS: &str = "/gmail/v1/users/me/drafts/";
const SEND: &str = "POST /gmail/v1/users/me/drafts/send ";

enum Happening {
    Goes(Wrong),
    Act {
        is_after: bool,
        act: Act,
        word: String,
    },
    Hold {
        is_after: bool,
        gate: Arc<Gate>,
    },
}

struct Rule {
    at: Moment,
    what: Happening,
}

/// What another device did that my-mail has not looked at since.
struct Unseen {
    side: usize,
    word: String,
    /// The message that was sent by it.
    sent: Option<String>,
}

/// What is planned and what happened, at both accounts.
#[derive(Default)]
struct Book {
    rules: Vec<Rule>,
    /// Once there was the first, the next of the second goes wrong.
    after: Option<(Moment, Moment, Wrong)>,
    slow: Option<(Slow, Duration)>,
    log: Vec<String>,
    record: Record,
    /// The draft the request that is looked at is about, of each account.
    about: [Option<String>; 2],
    /// The uploads that were cut off. The client asks after one by itself, and hears nothing more of it either.
    cut: BTreeSet<String>,
    /// The `Message-ID`s of what my-mail put there.
    ours: BTreeSet<String>,
    /// The drafts and what was sent, as they were at the last look.
    drafts: BTreeMap<String, Mail>,
    sent: BTreeSet<String>,
    gone: Vec<Mail>,
    unseen: Vec<Unseen>,
    /// A request to send that had no answer may come through until then, and sends what is in its draft at that moment. No look before it
    /// shows that.
    late_until: Option<Instant>,
    /// The drafts with a sending that was not done and had no answer, and what was to be sent.
    tried: Vec<((usize, Place), Mail)>,
    /// How many messages other devices wrote.
    theirs: usize,
    /// The drafts my-mail made and had no answer about, until it looks through them; and those that were written anew elsewhere before that.
    unheard: Vec<(usize, Place)>,
    apart: Vec<(usize, Place)>,
    /// The mailboxes in which a draft can still be made by an upload nobody waits for any more.
    late_makes: BTreeSet<usize>,
    /// How much was in the log when my-mail was last killed.
    killed: Option<usize>,
    /// The first account left my-mail at some time.
    has_left: bool,
    /// The drafts a request that had no answer can still write anew.
    late_writes: Vec<(usize, Place)>,
}

struct Inner {
    sides: [FakeGmail; 2],
    book: Mutex<Book>,
}

/// Gmail, with two accounts. Cheap to clone; every clone is the same one.
#[derive(Clone)]
pub(super) struct Google(Arc<Inner>);

/// What an account there signs in with: as fast and as well as a test says of its tokens.
struct Keys(Tokens, FakeTokens);

impl AccessTokens for Keys {
    async fn access_token(&self) -> Result<AccessToken, TokenUnavailable> {
        let wait = *self.0.wait.lock().unwrap();
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        let problem = *self.0.problem.lock().unwrap();
        if let Some(problem) = problem {
            return Err(TokenUnavailable::bare(match problem {
                my_mail_graph::TokenProblem::SignInAgain => TokenProblem::SignInAgain,
                _ => TokenProblem::Other,
            }));
        }
        self.1.access_token().await
    }

    async fn reject(&self, refused: &AccessToken) {
        *self.0.refused.lock().unwrap() += 1;
        self.1.reject(refused).await;
    }
}

/// Hears the requests of one account. It does not keep the fake alive.
struct Ear {
    inner: Weak<Inner>,
    side: usize,
}

/// The two begin to count at the same number.
fn name(side: usize, id: &str) -> String {
    if side == 0 {
        id.to_owned()
    } else {
        format!("{side}:{id}")
    }
}

fn place(id: &str) -> (usize, &str) {
    id.strip_prefix("1:").map_or((0, id), |id| (1, id))
}

fn mail_of(side: usize, message: &FakeMessage) -> Mail {
    Mail {
        id: name(side, message.id.as_str()),
        is_draft: message.labels.contains(DRAFT),
        is_deleted: message.labels.contains(TRASH),
        owner: u8::try_from(side + 1).unwrap(),
        ..read(&message.raw)
    }
}

fn fault(at: Moment, how: Wrong) -> Fault {
    match how {
        Wrong::Lost => Fault::LostAnswer,
        Wrong::NotDone => Fault::LostRequest,
        Wrong::Late => Fault::Late(LATE),
        Wrong::Busy => Fault::status(429, "rateLimitExceeded"),
        Wrong::Conflict => Fault::status(503, "backendError"),
        Wrong::Refused if at == Moment::Send => Fault::status(400, "invalidArgument"),
        Wrong::Refused => Fault::status(403, "insufficientPermissions"),
    }
}

impl Inner {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap()
    }

    fn all(&self) -> Vec<Mail> {
        let sides = self.sides.iter().enumerate();
        sides
            .flat_map(|(side, gmail)| {
                let messages = gmail.messages();
                messages.into_iter().map(move |one| mail_of(side, &one))
            })
            .collect()
    }

    /// Brings the record up to date with what came and went since the last look, by my-mail (`is_ours`) or by another device.
    fn look_around(&self, book: &mut Book, is_ours: bool) {
        let mut went = Vec::new();
        let mut drafts = BTreeMap::new();
        for mail in self.all() {
            if mail.is_draft {
                drafts.insert(mail.id.clone(), mail);
            } else if mail.internet_id.as_deref() != Some("received@example.com")
                && book.sent.insert(mail.id.clone())
            {
                went.push(mail);
            }
        }
        let new = drafts
            .iter()
            .filter(|(id, _)| !book.drafts.contains_key(*id));
        let new: Vec<_> = new
            .filter_map(|(_, mail)| mail.internet_id.clone())
            .collect();
        if is_ours {
            book.ours.extend(new);
        }
        for (id, mail) in std::mem::replace(&mut book.drafts, drafts) {
            let is_sent = went.iter().any(|sent| {
                (sent.owner, &sent.subject, &sent.html) == (mail.owner, &mail.subject, &mail.html)
            });
            if book.drafts.contains_key(&id) || is_sent || !is_ours {
                continue;
            }
            // What came after the last look at it cannot be known.
            let side = usize::from(mail.owner) - 1;
            for unseen in book.unseen.extract_if(.., |one| one.side == side) {
                book.record.excused.push(unseen.word);
            }
            book.record.moved.push(id);
            book.gone.push(Mail {
                is_gone: true,
                is_deleted: true,
                ..mail
            });
        }
        for mail in went {
            if is_ours {
                let side = usize::from(mail.owner) - 1;
                for unseen in book.unseen.extract_if(.., |one| one.side == side) {
                    book.record.excused.push(unseen.word);
                    book.record.excused.extend(unseen.sent);
                }
            } else if let Some(unseen) = book.unseen.last_mut() {
                unseen.sent = Some(mail.id.clone());
            }
            book.record.went.push((is_ours, mail));
        }
    }

    /// The same at any other time than the end of a request. What my-mail made meanwhile came from an upload it hears nothing more of.
    fn look_between(&self, book: &mut Book) {
        let before: BTreeSet<String> = book.drafts.keys().cloned().collect();
        self.look_around(book, true);
        for side in book.late_makes.clone() {
            let made = self.new_drafts(book, side, &before);
            book.unheard.extend(made);
        }
    }

    /// The drafts that are there now and were not before.
    fn new_drafts(
        &self,
        book: &Book,
        side: usize,
        before: &BTreeSet<String>,
    ) -> Vec<(usize, Place)> {
        let drafts = self.sides[side].drafts().into_iter();
        let made = drafts.filter(|(_, message)| {
            let name = name(side, message.as_str());
            book.drafts.contains_key(&name) && !before.contains(&name)
        });
        made.map(|(id, _)| (side, id)).collect()
    }

    /// Whether the last thing this mailbox was asked for is an upload whose answer my-mail didn't live to hear.
    fn was_cut_by_the_end(book: &Book, side: usize) -> bool {
        let name = format!("{}: ", side + 1);
        let of_side = |line: &&String| line.starts_with(&name);
        let is_piece = |line: &String| line.contains(&format!(": {PIECE}"));
        if side == 0 && book.has_left && book.log.iter().rev().find(of_side).is_some_and(is_piece) {
            // An account that leaves ends what is on its way, and requests go out until my-mail comes to that: when it did is not known.
            return true;
        }
        let Some(killed) = book.killed else {
            return false;
        };
        let (before, after) = book.log.split_at(killed.min(book.log.len()));
        let mut after = after.iter().filter(of_side).peekable();
        if after.peek().is_some() {
            // Whatever a new start asks for first is something else.
            return after.all(is_piece);
        }
        before.iter().rev().find(of_side).is_some_and(is_piece)
    }

    /// The draft another device is at: this one, or the newest.
    fn draft_of(&self, side: usize, about: Option<&str>) -> Option<Place> {
        let drafts = self.sides[side].drafts();
        let named = drafts.iter().find(|(id, _)| Some(id.as_str()) == about);
        let newest = || {
            drafts
                .iter()
                .max_by_key(|(_, message)| message.as_str().to_owned())
        };
        named.or_else(newest).map(|(id, _)| id.clone())
    }

    /// Another device does something to a draft. Whether it could.
    fn act(&self, book: &mut Book, side: usize, draft: &Place, act: Act, word: &str) -> bool {
        self.look_between(book);
        let gmail = &self.sides[side];
        let drafts = gmail.drafts();
        let Some((_, message)) = drafts.iter().find(|(id, _)| id == draft) else {
            return false;
        };
        let mut mail = read(&gmail.message(message).unwrap().raw);
        let alike = mail.files.last().map(|file| file.name.clone());
        if act == Act::Alike && alike.is_none() {
            return false;
        }
        let own_name = format!("{word}.txt");
        let file = |name: String| Attached {
            id: String::new(),
            name,
            content_id: None,
            bytes: own_name.clone().into_bytes(),
        };
        match act {
            Act::Text | Act::TextAndSent => mail.html += &["<p>", word, "</p>"].concat(),
            Act::Person => mail.to.push(format!("{word}@example.com")),
            Act::File => mail.files.push(file(own_name.clone())),
            Act::Alike => mail.files.push(file(alike.unwrap())),
            Act::Sent | Act::Deleted => {}
        }
        book.log.push(format!(
            "another device: {act:?} {word} in {}",
            name(side, message.as_str())
        ));
        book.record.acts.push((act, word.to_owned()));
        if book.late_writes.contains(&(side, draft.clone())) {
            // What is written over it was on its way before, and Gmail takes no condition along.
            book.record.excused.push(word.to_owned());
        }
        if Self::was_cut_by_the_end(book, side) && !book.unheard.contains(&(side, draft.clone())) {
            book.unheard.push((side, draft.clone()));
        }
        let tried = book
            .tried
            .extract_if(.., |((at, place), _)| *at == side && place == draft);
        let tried: Vec<_> = tried.map(|(_, mail)| mail).collect();
        if act != Act::Sent && act != Act::TextAndSent {
            book.record.orphaned.extend(tried);
        }
        book.unseen.push(Unseen {
            side,
            word: word.to_owned(),
            sent: None,
        });
        if !matches!(act, Act::Sent | Act::Deleted) {
            book.theirs += 1;
            mail.internet_id = Some(format!("elsewhere-{}@mail.example.com", book.theirs));
            assert!(gmail.rewrite_draft(draft, &written(&mail)).is_some());
            let place = (side, draft.clone());
            if book.unheard.contains(&place) {
                book.apart.push(place.clone());
            }
            if book.apart.contains(&place) {
                let drafts = gmail.drafts();
                let now = drafts.iter().filter(|(id, _)| id == draft);
                let now = now.map(|(_, message)| name(side, message.as_str()));
                book.record.apart.extend(now);
            }
        }
        if matches!(act, Act::Sent | Act::TextAndSent) {
            assert!(gmail.send_draft(draft).is_some());
        }
        if act == Act::Deleted {
            gmail.delete(message);
            // Its server keeps nothing of it, unlike others. Whoever deletes it knows what is in it.
            book.gone.push(Mail {
                id: name(side, message.as_str()),
                is_gone: true,
                is_deleted: true,
                ..mail
            });
        }
        self.look_around(book, false);
        if matches!(act, Act::Sent | Act::TextAndSent)
            && book.apart.contains(&(side, draft.clone()))
            && let Some((_, mail)) = book.record.went.last()
        {
            // my-mail never heard of the draft, and now it has another name and another text: nobody can know it again.
            book.record.excused.push(mail.id.clone());
        }
        if act == Act::Sent
            && book.unheard.contains(&(side, draft.clone()))
            && let Some((_, mail)) = book.record.went.last()
        {
            book.record.sent_unheard.push(mail.id.clone());
        }
        true
    }

    /// This sending is not done, and nobody hears that.
    fn tried(&self, book: &mut Book, side: usize) {
        let about = book.about[side].clone();
        let draft = self.draft_of(side, about.as_deref());
        let drafts = self.sides[side].drafts();
        let draft = drafts
            .into_iter()
            .find(|(id, _)| Some(id) == draft.as_ref());
        if let Some((id, message)) = draft
            && !book
                .tried
                .iter()
                .any(|(tried, _)| *tried == (side, id.clone()))
            && let Some(message) = self.sides[side].message(&message)
        {
            book.tried.push(((side, id), mail_of(side, &message)));
        }
    }

    /// What was planned for this moment. What is only once is taken out of the plan.
    fn due(&self, book: &mut Book, side: usize, at: Moment, is_after: bool) -> Due {
        let mut due = Due::default();
        let about = book.about[side].clone();
        let draft = self.draft_of(side, about.as_deref());
        for rule in std::mem::take(&mut book.rules) {
            let is_now = rule.at == at
                && match &rule.what {
                    Happening::Goes(_) => !is_after && due.wrong.is_none(),
                    // The next one may be about a draft.
                    Happening::Act { is_after: when, .. } => {
                        *when == is_after && due.act.is_none() && draft.is_some()
                    }
                    Happening::Hold { is_after: when, .. } => *when == is_after,
                };
            match rule.what {
                Happening::Goes(wrong) if is_now => due.wrong = Some(wrong),
                Happening::Hold { gate, .. } if is_now => due.holds.push(gate),
                Happening::Act { act, word, .. } if is_now => {
                    due.act = draft.clone().map(|draft| (draft, act, word));
                }
                what => book.rules.push(Rule { at: rule.at, what }),
            }
        }
        due
    }
}

/// What takes long.
enum Slow {
    /// Every such moment.
    At(Moment),
    /// Whatever is about this draft of this mailbox.
    Draft(usize, Place),
}

/// What happens at one moment.
#[derive(Default)]
struct Due {
    wrong: Option<Wrong>,
    holds: Vec<Arc<Gate>>,
    act: Option<(Place, Act, String)>,
}

impl Ear {
    /// Which moment this request is. It is noted which draft it is about.
    fn moment(&self, book: &mut Book, request: &str) -> Option<Moment> {
        let about = &mut book.about[self.side];
        if let Some(id) = request.strip_prefix(SEND) {
            *about = Some(id.to_owned());
            return Some(Moment::Send);
        }
        if let Some(rest) = request.strip_prefix(PIECE) {
            let (_, goes_to) = rest.split_once(' ')?;
            let id = goes_to.strip_prefix("drafts/");
            *about = id.map(str::to_owned);
            return Some(if id.is_some() {
                Moment::Write
            } else {
                Moment::Make
            });
        }
        if request.contains(UPLOAD) {
            // It only opens the upload.
            return None;
        }
        let (method, id) = request.split_once(DRAFTS)?;
        *about = Some(id.to_owned());
        match method.trim() {
            "GET" => Some(Moment::Look),
            "DELETE" => Some(Moment::Bin),
            _ => None,
        }
    }

    async fn heard(&self, request: &str) -> Option<Fault> {
        let (at, due, wait) = {
            let inner = self.inner.upgrade()?;
            let mut book = inner.book();
            inner.look_between(&mut book);
            let line = format!("{}: {request}", self.side + 1);
            book.log.push(line);
            if book.cut.contains(request) {
                return Some(Fault::status(503, "backendError"));
            }
            let at = self.moment(&mut book, request)?;
            if at == Moment::Send {
                // A draft goes once, whichever attempt it was.
                let about = inner.draft_of(self.side, book.about[self.side].as_deref());
                book.tried.retain(|((side, tried), _)| {
                    (*side, Some(tried)) != (self.side, about.as_ref())
                });
            }
            let is_slow = match &book.slow {
                Some((Slow::At(what), _)) => *what == at,
                Some((Slow::Draft(side, draft), _)) => {
                    *side == self.side && book.about[*side].as_deref() == Some(draft.as_str())
                }
                None => false,
            };
            let wait = book
                .slow
                .as_ref()
                .filter(|_| is_slow)
                .map(|(_, wait)| *wait);
            let due = inner.due(&mut book, self.side, at, false);
            (at, due, wait)
        };
        for gate in &due.holds {
            gate.pass().await;
        }
        if let Some(wait) = wait {
            tokio::time::sleep(wait).await;
        }
        let inner = self.inner.upgrade()?;
        let mut book = inner.book();
        // Another request can have come while this one was held.
        self.moment(&mut book, request);
        if let Some((draft, act, word)) = due.act {
            let is_done = inner.act(&mut book, self.side, &draft, act, &word);
            if is_done
                && at == Moment::Bin
                && matches!(act, Act::Sent | Act::TextAndSent)
                && let Some(id) = book.record.went.last().map(|(_, mail)| mail.id.clone())
            {
                // Between the last look at it and its deletion, when the mail goes from another account by now.
                book.record.excused.push(id);
            }
        }
        let is_late = book.late_until.is_some_and(|until| Instant::now() < until);
        if at == Moment::Look && due.wrong.is_none() && !is_late {
            book.unseen.retain(|one| one.side != self.side);
        }
        let is_unanswered = matches!(due.wrong, Some(Wrong::Lost | Wrong::NotDone | Wrong::Late));
        if at == Moment::Send && is_unanswered {
            book.record.unanswered += 1;
        }
        if request.starts_with(PIECE) && is_unanswered {
            book.cut.insert(request.to_owned());
        }
        if at == Moment::Write
            && matches!(due.wrong, Some(Wrong::Late))
            && let Some(draft) = inner.draft_of(self.side, book.about[self.side].as_deref())
        {
            book.late_writes.push((self.side, draft));
        }
        if at == Moment::Make && matches!(due.wrong, Some(Wrong::Late)) {
            book.late_makes.insert(self.side);
        }
        if at == Moment::Send && matches!(due.wrong, Some(Wrong::NotDone)) {
            inner.tried(&mut book, self.side);
        }
        if at == Moment::Send && matches!(due.wrong, Some(Wrong::Late)) {
            // It is on its way for some time after that.
            book.late_until = Some(Instant::now() + 10 * LATE);
        }
        due.wrong.map(|wrong| fault(at, wrong))
    }

    async fn over(&self, request: &str) {
        let due = {
            let Some(inner) = self.inner.upgrade() else {
                return;
            };
            let mut book = inner.book();
            let before: BTreeSet<String> = book.drafts.keys().cloned().collect();
            inner.look_around(&mut book, true);
            if request.starts_with(BATCH) {
                // The drafts that are looked through are known by their `Message-ID`.
                book.unheard.retain(|(side, _)| *side != self.side);
            }
            let at = self.moment(&mut book, request);
            if at != Some(Moment::Make) && book.late_makes.contains(&self.side) {
                // Made by an earlier request that came too late, while this one was answered.
                let made = inner.new_drafts(&book, self.side, &before);
                book.unheard.extend(made);
            }
            let Some(at) = at else {
                return;
            };
            if at == Moment::Make && book.cut.contains(request) {
                let made = inner.new_drafts(&book, self.side, &before);
                book.unheard.extend(made);
            }
            if let Some((_, at, how)) = book.after.take_if(|(first, ..)| *first == at) {
                // The client may ask a second time by itself. An upload that is cut off stays so.
                let times = if matches!(at, Moment::Make | Moment::Write) {
                    1
                } else {
                    2
                };
                for _ in 0..times {
                    let what = Happening::Goes(how);
                    book.rules.push(Rule { at, what });
                }
            }
            let due = inner.due(&mut book, self.side, at, true);
            if let Some((draft, act, word)) = &due.act {
                inner.act(&mut book, self.side, draft, *act, word);
            }
            due
        };
        for gate in &due.holds {
            gate.pass().await;
        }
    }
}

impl Listener for Ear {
    fn comes<'a>(
        &'a self,
        request: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<Fault>> + Send + 'a>> {
        Box::pin(self.heard(request))
    }

    fn goes<'a>(&'a self, request: &'a str) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(self.over(request))
    }
}

impl Google {
    async fn add_account(&self, store: &Store, owner: u8) -> AccountId {
        let new = NewAccount {
            identity: Identity::Google(format!("10000000000000000000{owner}").parse().unwrap()),
            address: format!("ann{owner}@example.org").parse().unwrap(),
            display_name: DisplayName::new("Test Person"),
            registration: my_mail_model::AppRegistration::MyMail,
            access: NewAccess::Gmail,
            capabilities: Some(Capabilities::GMAIL),
            permissions: Permissions::default(),
            folders: ConfirmedFolders::default(),
        };
        let account = store.add_account(new).await.unwrap().id;
        let folder = |id: &str, role| {
            FolderChange::Upsert(RemoteFolder {
                server_id: id.parse().unwrap(),
                parent: None,
                name: FolderName::new(id),
                role,
                unread: 0,
                total: 0,
                hidden: false,
            })
        };
        let page = FolderPage {
            changes: vec![
                folder(INBOX, FolderRole::Inbox),
                folder(DRAFT, FolderRole::Drafts),
                folder(SENT, FolderRole::SentItems),
                folder(TRASH, FolderRole::DeletedItems),
            ],
            cursor: DeltaCursor::Next("folders".parse().unwrap()),
        };
        store.apply_folder_page(account, page).await.unwrap();
        account
    }

    /// The mailbox of `owner`, for what only it can do.
    pub(super) fn gmail(&self, owner: u8) -> &FakeGmail {
        &self.0.sides[usize::from(owner) - 1]
    }

    /// Holds the next request of this kind: before it is done, or before its answer is told.
    pub(super) fn hold(&self, at: Moment, is_after: bool) -> Arc<Gate> {
        let gate = Arc::<Gate>::default();
        let what = Happening::Hold {
            is_after,
            gate: Arc::clone(&gate),
        };
        self.0.book().rules.push(Rule { at, what });
        gate
    }

    /// How many requests to the first account had this in them.
    pub(super) fn asked(&self, what: &str) -> usize {
        let log = self.log();
        log.iter().filter(|line| line.contains(what)).count()
    }

    /// What was sent, by my-mail or by another device.
    pub(super) fn went(&self) -> Vec<(bool, Mail)> {
        self.record().went
    }
}

impl World for Google {
    /// Step 8 of the plan for parcels saves them.
    const SAVES_PAST_STORE: bool = false;

    async fn open() -> (Self, Bench) {
        let sides = [FakeGmail::start().await, FakeGmail::start().await];
        let google = Self(Arc::new(Inner {
            sides,
            book: Mutex::default(),
        }));
        for (side, gmail) in google.0.sides.iter().enumerate() {
            gmail.listen(Arc::new(Ear {
                inner: Arc::downgrade(&google.0),
                side,
            }));
        }
        let mut bench = Bench::new().await;
        // The account the bench began with is at Microsoft, and nothing was asked of it yet.
        bench.stop().await;
        let account = google.add_account(&bench.store, 1).await;
        let mailboxes = vec![(account, google.mailbox(1))];
        bench.mailboxes.send_replace(mailboxes);
        bench.start();
        (google, bench)
    }

    fn mailbox(&self, owner: u8) -> Tokens {
        let gmail = self.gmail(owner);
        let mut config = GmailConfig::default()
            .with_endpoint(gmail.endpoint())
            .with_timeouts(Duration::from_secs(5), Duration::from_secs(5))
            .with_budget(QuotaBudget::new(u32::MAX, 0));
        let (first, longest) = (Duration::from_millis(1), Duration::from_millis(5));
        config = config.with_retry(RetryPolicy::new(1, first, longest));
        let tokens = gmail.tokens();
        Tokens::of(owner).at_gmail(config, |own| AnyTokens::new(Keys(own, tokens)))
    }

    async fn second_account(&self, bench: &Bench) -> AccountId {
        self.add_account(&bench.store, 2).await
    }

    /// They are there from the beginning.
    async fn folders(&self, _: &Bench) {}

    async fn known(
        &self,
        bench: &Bench,
        account: AccountId,
        id: &str,
        is_draft: bool,
    ) -> MessageId {
        let role = if is_draft {
            FolderRole::Drafts
        } else {
            FolderRole::Inbox
        };
        let folders = bench.store.folders(account).await.unwrap();
        let folder = folders.iter().find(|one| one.role == role).unwrap().id;
        let (side, id) = place(id);
        let there = self.0.sides[side].message(&my_mail_gmail::MessageId::new(id).unwrap());
        let known = bench.known_in(folder, id, true, |known| {
            known.draft = is_draft;
            known.conversation = there.map(|there| there.thread.parse().unwrap());
        });
        known.await
    }

    fn has(file: &DraftFile) -> bool {
        file.stored.is_some()
    }

    fn was_made_for(&self, mail: &Mail, row: &DraftRow) -> bool {
        let is_ours = |id: &String| self.0.book().ours.contains(id);
        mail.internet_id.as_ref().is_some_and(is_ours)
            && row.fields.contains(&format!("\"{}\"", mail.subject))
    }

    fn copy_of(&self, went: &Mail) -> Option<Mail> {
        self.mails().into_iter().find(|mail| mail.id == went.id)
    }

    fn account_left(&self) {
        self.0.book().has_left = true;
    }

    fn ended(&self, is_killed: bool) {
        if !is_killed {
            return;
        }
        let mut book = self.0.book();
        let book = &mut *book;
        book.killed = Some(book.log.len());
        // Another device can have sent it before that was written down, while my-mail was ending already.
        let of_others = |line: &&String| line.starts_with("another device: ");
        let since = book.log.iter().rev().take_while(of_others).count();
        let is_sent = |line: &String| line.starts_with("another device: Sent ");
        let (before, after) = book.log.split_at(book.log.len() - since);
        if after.iter().any(is_sent)
            && before
                .last()
                .is_some_and(|line| line.contains(&format!(": {PIECE}")))
            && let Some((false, mail)) = book.record.went.last()
        {
            book.record.sent_unheard.push(mail.id.clone());
        }
    }

    fn keeps(&self, how: u8) {
        for gmail in &self.0.sides {
            gmail.keep_message_ids(how.is_multiple_of(2));
        }
    }

    /// The draft of a row may lie there, and that of a mail that waits, or of which nobody knows. Every other one was taken away.
    fn is_tidy(&self, rows: &[DraftRow]) -> bool {
        let notes = rows.iter().flat_map(|row| &row.parcels);
        let notes = notes.filter_map(|one| one.remote.as_deref());
        let copies = rows.iter().flat_map(|row| &row.copies);
        let copies = copies.filter_map(|one| one.remote.as_deref());
        let notes: Vec<&str> = notes.chain(copies).collect();
        let book = self.0.book();
        let mut places = self.0.sides.iter().enumerate().flat_map(|(side, gmail)| {
            let drafts = gmail.drafts();
            // One that came when nobody waited for it any more is known to nobody.
            let drafts = drafts
                .into_iter()
                .filter(|(_, message)| !gmail.came_late(message));
            drafts.map(move |(id, message)| (id, name(side, message.as_str())))
        });
        places.all(|(id, message)| {
            let is_ours = book.drafts.get(&message).is_some_and(|mail| {
                mail.internet_id
                    .as_ref()
                    .is_some_and(|id| book.ours.contains(id))
            });
            let is_named = |note: &&str| note.contains(&format!("\"{}\"", id.as_str()));
            !is_ours || notes.iter().any(is_named)
        })
    }

    fn check(&self, is_doubled: bool) {
        let mut names = BTreeSet::new();
        for (_, mail) in self.went().iter().filter(|(is_ours, _)| *is_ours) {
            // Each mailbox numbers its own.
            let is_new = names.insert((mail.owner, mail.internet_id.clone()));
            assert!(is_new || is_doubled, "{mail:?} was sent twice");
        }
    }

    fn put(&self, html: &str, files: &[(&str, &[u8])]) -> String {
        let files = files.iter().map(|(name, bytes)| Attached {
            id: String::new(),
            name: (*name).to_owned(),
            content_id: None,
            bytes: bytes.to_vec(),
        });
        let mail = Mail {
            subject: "Plans".to_owned(),
            html: html.to_owned(),
            to: vec!["ann1@example.org".to_owned()],
            internet_id: Some("received@example.com".to_owned()),
            files: files.collect(),
            ..Mail::default()
        };
        let id = self.gmail(1).deliver(&written(&mail), &[INBOX, "UNREAD"]);
        id.as_str().to_owned()
    }

    fn mails(&self) -> Vec<Mail> {
        let mut book = self.0.book();
        self.0.look_around(&mut book, true);
        let mut all = book.gone.clone();
        all.extend(self.0.all());
        all
    }

    fn drafts(&self) -> Vec<Mail> {
        let mut all = self.0.all();
        all.retain(|mail| mail.is_draft);
        all
    }

    fn record(&self) -> Record {
        let mut book = self.0.book();
        self.0.look_around(&mut book, true);
        book.record.clone()
    }

    fn log(&self) -> Vec<String> {
        self.0.book().log.clone()
    }

    fn act(&self, id: &str, act: Act, word: &str) {
        let (side, id) = place(id);
        let drafts = self.0.sides[side].drafts();
        if let Some((draft, _)) = drafts.iter().find(|(_, message)| message.as_str() == id) {
            self.0.act(&mut self.0.book(), side, draft, act, word);
        }
    }

    fn act_around(&self, at: Moment, is_after: bool, act: Act, word: String) {
        let what = Happening::Act {
            is_after,
            act,
            word,
        };
        self.0.book().rules.push(Rule { at, what });
    }

    fn fail(&self, at: Moment, how: Wrong) {
        let what = Happening::Goes(how);
        self.0.book().rules.push(Rule { at, what });
    }

    fn cut(&self, at: u8) {
        let steps = [
            "drafts?uploadType",
            "/sessions/",
            "GET profile",
            "GET drafts/",
        ];
        for gmail in &self.0.sides {
            gmail.fail(steps[usize::from(at) % steps.len()], 1, Fault::LostRequest);
        }
    }

    fn fail_after(&self, first: Moment, what: Moment, how: Wrong) {
        self.0.book().after = Some((first, what, how));
    }

    fn slow(&self, what: Moment, wait: Duration) {
        self.0.book().slow = Some((Slow::At(what), wait));
    }

    /// No draft is saved there yet.
    fn slow_draft(&self, id: &ServerId, wait: Duration) {
        let (side, id) = place(id.as_str());
        let drafts = self.0.sides[side].drafts();
        let draft = drafts
            .into_iter()
            .find(|(_, message)| message.as_str() == id);
        self.0.book().slow = draft.map(|(draft, _)| (Slow::Draft(side, draft), wait));
    }

    fn slow_no_more(&self) {
        self.0.book().slow = None;
    }

    fn heal(&self) {
        let mut book = self.0.book();
        let rules = std::mem::take(&mut book.rules);
        (book.slow, book.after) = (None, None);
        drop(book);
        for rule in rules {
            if let Happening::Hold { gate, .. } = rule.what {
                gate.open();
            }
        }
        for gmail in &self.0.sides {
            gmail.work_again();
        }
    }
}
