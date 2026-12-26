//! The calendars, as the invitations need them that my-mail judges itself (`docs/ARCHITECTURE.md` §9.8): the mail is judged against what
//! is there, and what it says is stored as a change of the calendar, with the user's answer beside it.
//!
//! - **Nothing goes to a server from here** but the question whether a meeting is there, when this computer can't say it. The changes are
//!   rows like any other, and the calendar's own hub sends them.
//! - **An answer to somebody the user always encrypts to** is asked about before anything is stored: its mail can't be encrypted.
//! - **By itself** something is taken once for a mail while my-mail runs, and only from a proven sender. When it can't be done nobody is
//!   told: the mail is still there, and its card has the button.
//! - **Google judges such mails itself**, with a copy of its own: only the user's answer goes there. What it has can be older here than there,
//!   so where the mail says something else it is asked first, and the card waits for that.
//! - **No calendar**: then what the organiser's mails said is remembered, so that an old invitation is told from a new one.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_compose::{OutboxItem, UndoWindow};
use my_mail_ical::{Calendar, Known};
use my_mail_meeting_mail::MeetingMail;
use my_mail_model::{
    AccountId, ActsFor, Answer, CameByMail, EmailAddress, EventCall, EventDraft, EventId,
    EventSeen, EventWork, ItemChangeId, Kept, MAX_CAME, MessageId, NewItemKey, OccurrenceKey,
    RemoteId, Reply, TakenBy, Telling, Timestamp,
};
use my_mail_provider::calendar::is_answered_by_mail;
use my_mail_store::{
    CHANGED_ELSEWHERE, FATE_UNKNOWN, GONE, InvitationAnswer, ItemCall, ItemState, ItemsAdded,
    KeptBody, MeetingByMail, MeetingTake, MeetingTaken, NewItemChange, NewMeetingReply,
    NewMeetingTake, Store, StoreError,
};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::log;
use super::meeting::Meeting;
use super::meeting::by_mail::{
    ByMail, Delegate, Found, Held, Learned, MeetingKey, Offers, Reading,
};
use super::view::{
    AnswerProgress, Availability, BusyTime, CalendarOffer, CalendarProgress, CalendarTrouble,
    EventThere, InvitationCalendar, Problem,
};
use crate::Settings;
use crate::calendar;
use crate::calendar::by_mail::{self, Here, Looked, There};
use crate::calendar::clients::CalendarClients;
use crate::mail::Mailbox;
use crate::protection::{Marked, Protects, not_agreed};
use crate::writing::{MeetingLetter, MeetingMailKind, NotQueued, order_of};

/// A server that said a meeting isn't there is not asked for it again before this is over: news comes in bursts.
const ASKED_FOR: Duration = Duration::from_mins(1);

/// What nobody else hears of can be taken back this long, as in the calendar.
const UNDO: Duration = Duration::from_secs(10);

type Meetings = HashMap<(AccountId, String), Instant>;

/// The calendars of all accounts.
pub(crate) struct Calendars<M> {
    store: Store,
    clients: CalendarClients<M>,
    /// Sends the changes.
    hub: mpsc::UnboundedSender<calendar::Input>,
    settings: watch::Receiver<Settings>,
    /// Knows to whom the user always encrypts; only tests are without it.
    protects: Option<Arc<dyn Protects>>,
    /// Meetings of which a server said a moment ago that it doesn't have them.
    not_there: Arc<Mutex<Meetings>>,
    /// The mails that were taken by themselves since the start.
    taken: Arc<Mutex<HashSet<MessageId>>>,
    /// The mails for which the calendars were read out of turn since the start.
    awaited: Arc<Mutex<HashSet<MessageId>>>,
}

impl<M> Clone for Calendars<M> {
    fn clone(&self) -> Self {
        Self {
            store: self.store.clone(),
            clients: CalendarClients {
                mail: self.clients.mail.clone(),
                store: self.store.clone(),
            },
            hub: self.hub.clone(),
            settings: self.settings.clone(),
            protects: self.protects.clone(),
            not_there: Arc::clone(&self.not_there),
            taken: Arc::clone(&self.taken),
            awaited: Arc::clone(&self.awaited),
        }
    }
}

/// What a mail about a meeting came to.
pub(super) struct Judged {
    pub(super) found: Found,
    pub(super) key: Option<MeetingKey>,
    pub(super) side: Side,
}

/// The calendar's side of a card.
#[derive(Clone)]
pub(super) struct Side {
    offers: Offers,
    /// The meeting there.
    there: Option<Arc<There>>,
    /// How the mail is written into the calendar; `None` where it can't be.
    into: Option<Taking>,
    pub(super) availability: Availability,
}

impl Side {
    /// Where nobody can look.
    pub(super) const fn without() -> Self {
        Self {
            offers: Offers::NONE,
            there: None,
            into: None,
            availability: Availability::Unknown,
        }
    }
}

/// A mail, or the answer to one, on its way into a calendar.
#[derive(Clone)]
pub(super) struct Taking {
    account: AccountId,
    calendar: RemoteId,
    seen: Option<EventSeen>,
    way: Way,
}

/// Who judges the mail when it is written.
#[derive(Clone)]
enum Way {
    /// my-mail: the calendar is one of files.
    File(Box<ToFile>),
    /// The server, with a copy of its own (Google). Only the user's answer goes there, with this.
    Server(Option<Kept>),
}

#[derive(Clone)]
struct ToFile {
    came: CameByMail,
    from: EmailAddress,
    is_checked: bool,
    /// How it is shown until its server has it.
    draft: Option<EventDraft>,
    /// The server put the meeting there, so it can tell the organiser too.
    is_the_servers: bool,
}

/// What the user answered, and the mail with it.
pub(super) struct Given {
    pub(super) account: AccountId,
    pub(super) mail: MeetingMail,
    pub(super) title: String,
    pub(super) reply: NewMeetingReply,
    pub(super) note: String,
    /// To whom the mail may go readable.
    pub(super) agreed: Option<Marked>,
}

/// The mail as it is judged.
struct Asked {
    mail: ByMail,
    reading: Reading,
    key: Option<MeetingKey>,
}

/// Runs what takes time in proportion to a mail. `None` when it failed, which is logged.
async fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let done = tokio::task::spawn_blocking(work).await;
    done.inspect_err(|error| tracing::error!(%error, "an invitation could not be judged"))
        .ok()
}

/// What earlier mail said of a meeting.
struct Remembered {
    series: Option<String>,
    delegates: Vec<my_mail_ical::Delegate>,
}

impl Remembered {
    fn known(&self) -> Option<Known> {
        let calendar = Calendar::read(self.series.as_ref()?.as_bytes()).ok()?;
        Some(Known {
            series: calendar.series.into_iter().next()?,
            delegates: self.delegates.clone(),
        })
    }
}

impl<M: Mailbox> Calendars<M> {
    pub(crate) fn new(
        store: Store,
        clients: crate::mail::clients::Clients<M>,
        hub: mpsc::UnboundedSender<calendar::Input>,
        settings: watch::Receiver<Settings>,
        protects: Option<Arc<dyn Protects>>,
    ) -> Self {
        Self {
            clients: CalendarClients {
                mail: clients,
                store: store.clone(),
            },
            store,
            hub,
            settings,
            protects,
            not_there: Arc::default(),
            taken: Arc::default(),
            awaited: Arc::default(),
        }
    }

    /// Judges the mail in `body`, and takes over what needs nobody's word. `mailbox` signs in where the server has to be asked; without
    /// one it is not. `None` when there is nothing to judge.
    pub(super) async fn judge(
        &self,
        (account, message): (AccountId, MessageId),
        reading: Reading,
        body: Arc<KeptBody>,
        mailbox: Option<&M>,
    ) -> Option<Judged> {
        let asked = aside(move || {
            let mail = ByMail::read(body.meeting.as_deref()?)?;
            let key = mail.key(&reading);
            Some(Asked { mail, reading, key })
        });
        let asked = asked.await??;
        let uid = asked.key.as_ref().map(|key| key.uid.clone());
        let (looked, remembered) = match &asked.key {
            Some(key) => (
                self.look(account, key, mailbox).await,
                self.remembered(account, &key.uid).await,
            ),
            // It has no name to look for.
            None => (Looked::NoCalendar, None),
        };
        let has_calendar = !matches!(looked, Looked::NoCalendar);
        let (asked, looked) = self
            .unless_behind((account, mailbox), asked, looked)
            .await?;
        if matches!(looked, Looked::Unsure) && mailbox.is_some() {
            self.is_about_to_come(account, message);
        }
        let judged = aside(move || judge(account, &asked, looked, remembered.as_ref()));
        let (mut judged, learned) = judged.await?;
        if let Some(uid) = uid {
            if let Some(learned) = learned {
                self.learn(account, uid.clone(), learned, has_calendar)
                    .await;
            }
            if judged.side.offers.is_proposal_declined
                && let Some(key) = &judged.key
                && let Err(error) = self
                    .store
                    .forget_proposal(account, uid, key.occurrence.clone())
                    .await
            {
                log(&error, "that a time was not taken could not be kept");
            }
        }
        self.take_by_itself(message, &judged).await;
        if let Found::Card(card) = &judged.found {
            judged.side.availability = self.availability(card, &judged.side).await;
        }
        Some(judged)
    }

    /// What was found, unless its server judges the mail itself, the mail says something else, and the server has more by now, or can't be
    /// asked: then nobody can say yet. The change is read in a moment, and the mail is judged again.
    async fn unless_behind(
        &self,
        (account, mailbox): (AccountId, Option<&M>),
        asked: Asked,
        looked: Looked,
    ) -> Option<(Asked, Looked)> {
        let there = match looked {
            Looked::There(there) if there.served.is_some() => there,
            looked => return Some((asked, looked)),
        };
        let checked = aside(move || {
            let known = Known::from(there.series.clone());
            let is_ahead = asked.mail.is_ahead_of(&asked.reading, &known);
            (asked, there, is_ahead)
        });
        let (asked, there, is_ahead) = checked.await?;
        let is_there = !is_ahead || self.is_as_there(account, mailbox, &asked, &there).await;
        let looked = if is_there {
            Looked::There(there)
        } else {
            Looked::Unsure
        };
        Some((asked, looked))
    }

    async fn is_as_there(
        &self,
        account: AccountId,
        mailbox: Option<&M>,
        asked: &Asked,
        there: &There,
    ) -> bool {
        let known = mailbox.zip(asked.key.as_ref()).zip(there.served.as_ref());
        let Some(((mailbox, key), served)) = known else {
            return false;
        };
        let what = (&there.calendar, served);
        by_mail::is_as_there(&self.clients, (account, mailbox), &key.uid, what).await
    }

    /// The server may have something of a meeting that isn't here: its calendars are read soon. Once for each mail, as every look at the
    /// calendars has the mails in view judged again.
    fn is_about_to_come(&self, account: AccountId, message: MessageId) {
        // Nothing panics while it is held.
        let mut awaited = self.awaited.lock().unwrap_or_else(PoisonError::into_inner);
        if awaited.insert(message) {
            // It ends only with the core.
            let _ = self.hub.send(calendar::Input::MeetingMail(account));
        }
    }

    async fn look(&self, account: AccountId, key: &MeetingKey, mailbox: Option<&M>) -> Looked {
        let uid = key.uid.as_str();
        let days = key.days().unwrap_or_default();
        let asked = match by_mail::look(&self.store, account, (uid, &days)).await {
            Ok(Here::Looked(looked)) => return looked,
            Ok(Here::Ask(asked)) => asked,
            Err(error) => {
                log(&error, "whether a meeting is there could not be read");
                return Looked::Unsure;
            }
        };
        let meeting = (account, uid.to_owned());
        if self.is_known_not_there(&meeting) {
            return Looked::NotThere(asked.place);
        }
        let Some(mailbox) = mailbox else {
            return Looked::Unsure;
        };
        let looked = by_mail::ask(&self.clients, (account, mailbox), uid, asked).await;
        if matches!(looked, Looked::NotThere(_)) {
            let mut known = self
                .not_there
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            known.insert(meeting, Instant::now());
        }
        looked
    }

    fn is_known_not_there(&self, meeting: &(AccountId, String)) -> bool {
        // Nothing panics while it is held.
        let mut known = self
            .not_there
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        known.retain(|_, asked_at| asked_at.elapsed() < ASKED_FOR);
        known.contains_key(meeting)
    }

    async fn remembered(&self, account: AccountId, uid: &str) -> Option<Remembered> {
        let kept = self.store.meeting_by_mail(account, uid.to_owned()).await;
        let kept = kept.unwrap_or_else(|error| {
            log(&error, "what is remembered of a meeting could not be read");
            None
        })?;
        let delegates = kept.is_checked.then_some(kept.delegates);
        let delegates = delegates.and_then(|kept| serde_json::from_str(&kept).ok());
        let delegates: Vec<Delegate> = delegates.unwrap_or_default();
        Some(Remembered {
            series: kept.series,
            delegates: delegates.iter().map(Delegate::read).collect(),
        })
    }

    async fn learn(&self, account: AccountId, uid: String, learned: Learned, has_calendar: bool) {
        if has_calendar && !learned.is_checked {
            // The calendar says what is known, and nobody proved the rest.
            return;
        }
        let meeting = MeetingByMail {
            series: (!has_calendar).then_some(learned.series),
            // Texts alone: this cannot fail, and nobody would act for anybody.
            delegates: serde_json::to_string(&learned.delegates).unwrap_or_default(),
            is_checked: learned.is_checked,
            answer: None,
            last_at: learned.last_at,
        };
        let now = Timestamp::now();
        let kept = self.store.remember_meeting(account, uid, meeting, now);
        if let Err(error) = kept.await {
            log(&error, "a meeting could not be remembered");
        }
    }

    async fn availability(&self, card: &Meeting, side: &Side) -> Availability {
        let Some((from, until)) = card.times(Timestamp::now()) else {
            return Availability::Unknown;
        };
        match self.beside((from, until), side.event()).await {
            Ok(Some(busy)) => Availability::among(&busy, from, until),
            Ok(None) | Err(_) => Availability::Unknown,
        }
    }

    /// What takes the user's time between two moments, without the meeting `but`; `None` when the calendars can't say it.
    pub(super) async fn beside(
        &self,
        span: (Timestamp, Timestamp),
        but: Option<EventId>,
    ) -> Result<Option<Vec<BusyTime>>, Problem> {
        let beside = by_mail::beside(&self.store, span, but).await;
        let beside = beside.map_err(|error| {
            log(&error, "what else is then could not be read");
            Problem::from_store(&error)
        })?;
        Ok(beside.map(|beside| beside.into_iter().map(BusyTime::from).collect()))
    }

    // ----- Taking the calendar -----

    async fn take_by_itself(&self, message: MessageId, judged: &Judged) {
        let Some((into, key)) = judged.side.into.as_ref().zip(judged.key.as_ref()) else {
            return;
        };
        if !judged.side.offers.is_by_itself || !self.is_first_try(message) {
            return;
        }
        let Some(change) = into.change(TakenBy::Itself, Telling::Nobody, None) else {
            return;
        };
        match self.store.take_meeting(change, key.take(None), None).await {
            Ok(MeetingTaken::Added(ItemsAdded::Step(_))) => self.send(into.account),
            // What is on its way is about the same meeting: the mail is judged again after it.
            Ok(MeetingTaken::Waits | MeetingTaken::Added(_)) => self.may_try_again(message),
            Err(error) => {
                self.may_try_again(message);
                log(&error, "a change of a meeting could not be taken over");
            }
        }
    }

    fn is_first_try(&self, message: MessageId) -> bool {
        // Nothing panics while it is held.
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        taken.insert(message)
    }

    fn may_try_again(&self, message: MessageId) {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        taken.remove(&message);
    }

    /// Writes the user's answer into the calendar. The mail with it goes out once it is there.
    pub(super) async fn answer(
        &self,
        into: &Taking,
        key: &MeetingKey,
        given: Given,
    ) -> Result<(), NotQueued> {
        // The mail is stored now and goes by itself later, where the server doesn't tell the organiser: so this is asked before.
        let people = &given.mail.to;
        if let Some(marked) =
            not_agreed(self.protects.as_deref(), people, given.agreed.as_ref()).await
        {
            return Err(NotQueued::Marked(marked));
        }
        let Given {
            account: _,
            mail,
            title,
            reply,
            note,
            agreed: _,
        } = given;
        let said = match reply.answer {
            InvitationAnswer::Accepted => Answer::Accepted,
            InvitationAnswer::Tentative => Answer::Tentative,
            InvitationAnswer::Declined => Answer::Declined,
        };
        // Google knows no other time: the mail says it, and the words, and the calendar is written in silence.
        let is_silent = matches!(into.way, Way::Server(_)) && reply.propose.is_some();
        let answer = if is_silent {
            Reply::new(said)
        } else {
            Reply {
                answer: said,
                note,
                proposes: reply.propose,
            }
        };
        let now = Timestamp::now();
        // Its time to undo is over when it reaches the outbox.
        let item = OutboxItem::new(now, UndoWindow::Off, false);
        let letter = MeetingLetter {
            account: into.account,
            kind: MeetingMailKind::Answer(reply.answer),
            title,
            reply: Some(reply),
            mail,
        };
        let order = order_of(letter, &item, now);
        let order = order.ok_or_else(Problem::not_mailed)?;
        let telling = if is_silent {
            Telling::Nobody
        } else {
            self.telling(into).await
        };
        let change = into.change(TakenBy::User, telling, Some(answer));
        let change = change.ok_or_else(Problem::not_found)?;
        let take = NewMeetingTake {
            server_tells: into.is_told_there(telling),
            ..key.take(Some(order))
        };
        let undo = self.settings.borrow().undo_send.duration();
        let due_at = after(now, undo);
        Ok(self.take(into.account, change, take, due_at).await?)
    }

    /// What the user said once for good, where the server doesn't say who tells the organiser.
    async fn telling(&self, into: &Taking) -> Telling {
        if !matches!(&into.way, Way::File(file) if file.is_the_servers) {
            return Telling::People;
        }
        let choices = self.store.telling_choices().await;
        let choices = choices.unwrap_or_else(|error| {
            log(&error, "what always holds for an account could not be read");
            Vec::new()
        });
        let own = choices.iter().find(|(id, _)| *id == into.account);
        own.map_or(Telling::People, |(_, choice)| Telling::Chosen(*choice))
    }

    async fn take(
        &self,
        account: AccountId,
        change: NewItemChange,
        take: NewMeetingTake,
        due_at: Option<Timestamp>,
    ) -> Result<(), Problem> {
        let taken = self.store.take_meeting(change, take, due_at).await;
        match taken.map_err(|error| stored_not(&error))? {
            MeetingTaken::Added(ItemsAdded::Step(_)) => {
                self.send(account);
                Ok(())
            }
            other => {
                tracing::debug!(?other, "a meeting could not be taken into the calendar");
                Err(Problem::not_found())
            }
        }
    }

    /// The button of the card that brings the calendar up to date, adds the meeting, or writes down what a guest answered.
    pub(super) async fn offered(&self, side: &Side, key: &MeetingKey) -> Result<(), Problem> {
        let into = side.into.as_ref().ok_or_else(Problem::not_found)?;
        let due_at = match side.offers.offer {
            // Its toast has Undo.
            Some(CalendarOffer::GuestList) => after(Timestamp::now(), UNDO),
            Some(CalendarOffer::Update | CalendarOffer::Add) => None,
            Some(CalendarOffer::Remove) | None => return Err(Problem::not_found()),
        };
        let change = into.change(TakenBy::User, Telling::Nobody, None);
        let change = change.ok_or_else(Problem::not_found)?;
        self.take(into.account, change, key.take(None), due_at)
            .await
    }

    /// Takes a cancelled meeting out of the calendar: all of it, or the days the mail is about.
    pub(super) async fn remove(
        &self,
        account: AccountId,
        side: &Side,
        key: &MeetingKey,
    ) -> Result<(), Problem> {
        let there = side.there.as_ref();
        let there = there.filter(|_| side.offers.offer == Some(CalendarOffer::Remove));
        let there = there.ok_or_else(Problem::not_found)?;
        let parts = there.parts(key).ok_or_else(Problem::not_found)?;
        let now = Timestamp::now();
        let changes = parts.into_iter().map(|(seen, kept)| NewItemChange {
            account,
            call: ItemCall::Event(EventCall {
                calendar: there.calendar.clone(),
                work: EventWork::Delete {
                    seen,
                    note: String::new(),
                },
                // Somebody else's meeting leaves in silence.
                telling: Telling::Nobody,
                at: now,
            }),
            kept,
        });
        let removed = self.store.add_item_changes(changes.collect(), None).await;
        match removed.map_err(|error| stored_not(&error))? {
            ItemsAdded::Step(_) => {
                self.send(account);
                Ok(())
            }
            ItemsAdded::StillMoving | ItemsAdded::Changed | ItemsAdded::Gone => {
                Err(Problem::not_found())
            }
        }
    }

    /// Takes back what is still held. `false` when it is too late.
    pub(super) async fn undo(&self, account: AccountId, step: i64) -> bool {
        let undone = self.store.undo_item_step(step).await;
        self.send(account);
        undone.unwrap_or_else(|error| {
            log(&error, "an answer could not be taken back");
            false
        })
    }

    /// Tries once more what the calendar refused.
    pub(super) async fn try_again(&self, account: AccountId, id: ItemChangeId) {
        if let Err(error) = self.store.retry_item_change(id).await {
            log(&error, "an answer could not be tried again");
        }
        self.send(account);
    }

    /// Something of the account's waits for its calendar, or doesn't any more.
    pub(super) fn send(&self, account: AccountId) {
        // It ends only with the core.
        let _ = self.hub.send(calendar::Input::Imported(account));
    }
}

fn stored_not(error: &StoreError) -> Problem {
    log(
        error,
        "what a mail says could not be stored for the calendar",
    );
    Problem::from_store(error)
}

/// When something is no longer held; `None` when it isn't at all.
fn after(now: Timestamp, wait: Duration) -> Option<Timestamp> {
    let millis = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
    (millis > 0).then(|| Timestamp::from_unix_millis(now.unix_millis().saturating_add(millis)))
}

/// It takes time in proportion to the mail and to what the calendar has.
fn judge(
    account: AccountId,
    asked: &Asked,
    looked: Looked,
    remembered: Option<&Remembered>,
) -> (Judged, Option<Learned>) {
    let Asked { mail, reading, key } = asked;
    let delegates = remembered.map_or_else(Vec::new, |known| known.delegates.clone());
    let known = match &looked {
        Looked::There(there) => Some(Known {
            series: there.series.clone(),
            delegates: delegates.clone(),
        }),
        Looked::NoCalendar => remembered.and_then(Remembered::known),
        Looked::Unsure | Looked::NotThere(_) => None,
    };
    let held = match (&looked, &known) {
        (Looked::There(_), Some(known)) => Held::There(known),
        (Looked::NoCalendar, Some(known)) => Held::Remembered(known),
        (Looked::NoCalendar, None) => Held::NotAsked,
        (Looked::NotThere(_), _) => Held::NotThere,
        (Looked::Unsure | Looked::There(_), _) => Held::Unsure,
    };
    let served = match &looked {
        Looked::There(there) => there.served.as_ref(),
        _ => None,
    };
    let (found, mut offers) = match (served, &known) {
        (Some(served), Some(known)) => mail.judge_beside_google(reading, known, served.is_invited),
        _ => mail.judge_all(reading, held),
    };
    let learned = offers.learned.take();
    let is_the_servers = served.is_none()
        && matches!(held, Held::There(known) if !is_answered_by_mail(&known.series));
    let found = match found {
        // Its server would send the answer without the other time.
        Found::Card(card) if is_the_servers => Found::Card(card.without_proposals()),
        found => found,
    };
    let into = taking(
        account,
        asked,
        &looked,
        &found,
        (&delegates, is_the_servers),
    );
    if into.is_none() {
        offers = offers.without_writing();
    }
    let there = match looked {
        Looked::There(there) => Some(Arc::from(there)),
        _ => None,
    };
    let side = Side {
        offers,
        there,
        into,
        availability: Availability::Unknown,
    };
    let judged = Judged {
        found,
        key: key.clone(),
        side,
    };
    (judged, learned)
}

/// How the mail, or the answer to it, goes into the calendar; `None` where it can't. `is_the_servers`: see [`ToFile`].
fn taking(
    account: AccountId,
    Asked { mail, reading, key }: &Asked,
    looked: &Looked,
    found: &Found,
    (delegates, is_the_servers): (&[my_mail_ical::Delegate], bool),
) -> Option<Taking> {
    let key = key.as_ref()?;
    if let Looked::There(there) = looked
        && let Some(served) = &there.served
    {
        let [(seen, kept)] = &served.parts[..] else {
            return None;
        };
        return Some(Taking {
            account,
            calendar: there.calendar.clone(),
            seen: Some(seen.clone()),
            way: Way::Server(kept.clone()),
        });
    }
    let (calendar, seen) = match looked {
        Looked::There(there) => (&there.calendar, Some(there.seen(key))),
        Looked::NotThere(Some(place)) => (place, None),
        Looked::NoCalendar | Looked::Unsure | Looked::NotThere(None) => return None,
    };
    let text = mail.text().filter(|text| text.len() <= MAX_CAME)?;
    let way = Way::File(Box::new(ToFile {
        came: CameByMail {
            text: text.to_owned(),
            delegates: delegates.iter().filter_map(acts_for).collect(),
        },
        from: reading.sender_address()?.parse().ok()?,
        is_checked: mail.is_checked(),
        draft: match found {
            Found::Card(card) => card.draft(),
            Found::Nothing | Found::Several(_) => None,
        },
        is_the_servers,
    }));
    Some(Taking {
        account,
        calendar: calendar.clone(),
        seen,
        way,
    })
}

fn acts_for(one: &my_mail_ical::Delegate) -> Option<ActsFor> {
    Some(ActsFor {
        who: one.who.email()?.parse().ok()?,
        them: one.them.email()?.parse().ok()?,
    })
}

impl There {
    /// What the mail is about, as a change of it names it, with what goes with that. `None` when a day can't be read.
    fn parts(&self, key: &MeetingKey) -> Option<Vec<(EventSeen, Option<Kept>)>> {
        if let Some(served) = &self.served {
            return Some(served.parts.clone());
        }
        let part = |occurrence| {
            let id = self.record.id.clone();
            (EventSeen { id, occurrence }, self.kept.clone())
        };
        let days = key.days()?;
        Some(if days.is_empty() {
            vec![part(None)]
        } else {
            days.into_iter().map(|day| part(Some(day))).collect()
        })
    }

    /// The event as the user saw it: of a series the day the mail is about, if it is about one.
    fn seen(&self, key: &MeetingKey) -> EventSeen {
        EventSeen {
            id: self.record.id.clone(),
            occurrence: match key.days().as_deref() {
                Some([day]) => Some(*day),
                _ => None,
            },
        }
    }
}

impl MeetingKey {
    /// The days of a series the mail is about; none for all of it. `None` when one can't be read.
    fn days(&self) -> Option<Vec<OccurrenceKey>> {
        let days = self.occurrence.split(',').filter(|day| !day.is_empty());
        days.map(|day| day.parse().ok()).collect()
    }

    fn take(&self, order: Option<my_mail_store::NewMeetingOrder>) -> NewMeetingTake {
        NewMeetingTake {
            uid: self.uid.clone(),
            occurrence: self.occurrence.clone(),
            about: self.about.clone(),
            order,
            server_tells: false,
        }
    }
}

impl Taking {
    /// Whether the calendar's server tells the organiser of an answer that is written with `telling`, or may do so.
    fn is_told_there(&self, telling: Telling) -> bool {
        let is_the_servers = match &self.way {
            Way::File(file) => file.is_the_servers,
            Way::Server(_) => true,
        };
        is_the_servers && telling.is_wanted()
    }

    /// What is asked of the calendar's server; `None` where it takes nothing but answers, and this is none.
    fn change(
        &self,
        by: TakenBy,
        telling: Telling,
        answer: Option<Reply>,
    ) -> Option<NewItemChange> {
        let now = Timestamp::now();
        let (work, kept) = match &self.way {
            Way::File(file) => {
                let work = EventWork::Take {
                    seen: self.seen.clone(),
                    key: NewItemKey::random(now),
                    came: Box::new(file.came.clone()),
                    from: file.from.clone(),
                    is_checked: file.is_checked,
                    by,
                    answer,
                    shown: match self.seen {
                        Some(_) => None,
                        None => file.draft.clone().map(Box::new),
                    },
                };
                (work, None)
            }
            Way::Server(kept) => {
                let work = EventWork::Answer {
                    seen: self.seen.clone()?,
                    reply: answer?,
                };
                (work, kept.clone())
            }
        };
        Some(NewItemChange {
            account: self.account,
            call: ItemCall::Event(EventCall {
                calendar: self.calendar.clone(),
                work,
                telling,
                at: now,
            }),
            kept,
        })
    }
}

// ----- What the card says -----

/// The newest answer to what the card shows that is on its way into the calendar, or didn't get there.
pub(super) fn answer_on_its_way<'a>(
    takes: &'a [MeetingTake],
    key: &MeetingKey,
) -> Option<&'a MeetingTake> {
    let mut own = takes.iter().filter(|take| take.about == key.about);
    own.find(|take| take.reply.is_some())
}

/// What a server says of a meeting that is not the one any more that the user saw: nobody got the answer to it.
fn is_other_now(take: &MeetingTake) -> Option<CalendarTrouble> {
    match (take.state, take.problem.as_deref()) {
        (ItemState::Question, Some(CHANGED_ELSEWHERE)) => Some(CalendarTrouble::OtherTime),
        (ItemState::Failed, Some(GONE)) if !take.is_mail_queued => Some(CalendarTrouble::Gone),
        _ => None,
    }
}

/// Whether nothing more becomes of it by itself.
pub(super) const fn is_stopped(take: &MeetingTake) -> bool {
    matches!(take.state, ItemState::Question | ItemState::Failed)
}

/// How an answer does on its way into the calendar, and what went wrong with it.
pub(super) fn answer_progress(
    take: &MeetingTake,
    is_offline: bool,
) -> (AnswerProgress, Option<CalendarTrouble>) {
    let given_at = take.reply.as_ref().map(|reply| reply.stamped_at);
    let waits = |delayed| AnswerProgress::Waiting {
        until: take
            .due_at
            .or(given_at)
            .unwrap_or(Timestamp::from_unix_millis(0)),
        delayed,
    };
    if let Some(trouble) = is_other_now(take) {
        return (AnswerProgress::None, Some(trouble));
    }
    match take.state {
        ItemState::Ready => (waits(is_offline || take.problem.is_some()), None),
        ItemState::Asked => (AnswerProgress::Sending, None),
        // The server may have told the organiser, or not.
        ItemState::Question if take.problem.as_deref() == Some(FATE_UNKNOWN) => {
            (AnswerProgress::Unknown, None)
        }
        // The calendar asks the user, wherever they are.
        ItemState::Held | ItemState::Question => (waits(false), None),
        // How the mail does is said by the outbox.
        ItemState::Failed if take.is_mail_queued => {
            let trouble = if take.can_try_again {
                CalendarTrouble::NotTaken
            } else {
                CalendarTrouble::NotTakenForGood
            };
            (AnswerProgress::None, Some(trouble))
        }
        ItemState::Failed => (AnswerProgress::Failed(Problem::not_saved()), None),
    }
}

impl Side {
    pub(super) fn event(&self) -> Option<EventId> {
        self.there.as_ref().map(|there| there.event)
    }

    /// How an answer goes into the calendar; `None` when it is a mail alone. A meeting that isn't there is not put there to be declined.
    pub(super) fn for_answer(&self, answer: InvitationAnswer) -> Option<&Taking> {
        let into = self.into.as_ref().filter(|_| self.offers.takes_answer)?;
        (into.seen.is_some() || answer != InvitationAnswer::Declined).then_some(into)
    }

    /// What the card says of the calendar. `pressed` is what became of its own button in this showing.
    pub(super) fn shown(
        &self,
        takes: &[MeetingTake],
        key: &MeetingKey,
        pressed: Option<&Pressed>,
    ) -> InvitationCalendar {
        let own = || takes.iter().filter(|take| take.about == key.about);
        let mut buttons = own().filter(|take| take.reply.is_none() && !take.is_by_itself);
        let progress = match (buttons.next(), pressed) {
            (Some(take), _) if is_stopped(take) => CalendarProgress::Failed(Problem::not_saved()),
            (Some(take), _) if take.state == ItemState::Asked => CalendarProgress::Saving,
            (Some(_), _) => CalendarProgress::Waiting,
            (None, Some(Pressed::Asks)) => CalendarProgress::Saving,
            (None, Some(Pressed::Failed(problem))) => CalendarProgress::Failed(problem.clone()),
            (None, Some(Pressed::Stored) | None) => CalendarProgress::None,
        };
        // What goes there by itself needs no button, unless it can't be done.
        let comes_by_itself = own().any(|take| take.is_by_itself && !is_stopped(take));
        let offer = self.offers.offer.filter(|_| !comes_by_itself);
        let is_done = matches!(pressed, Some(Pressed::Stored)) && self.there.is_some();
        InvitationCalendar {
            is_looking: self.offers.is_looking,
            event: self.there.as_ref().map(|there| EventThere {
                id: there.event,
                occurrence: there.seen(key).occurrence,
                day: there.day(),
            }),
            offer,
            is_up_to_date: is_done
                && progress == CalendarProgress::None
                && offer.is_none()
                && self.offers.guest.is_none(),
            progress,
            can_undo: own().any(|take| !take.is_by_itself && take.due_at.is_some()),
            stays: self.offers.stays,
            takes_answer: self.offers.takes_answer,
            trouble: answer_on_its_way(takes, key).and_then(|take| answer_progress(take, false).1),
            guest: self.offers.guest.clone(),
        }
    }
}

/// What became of a press on the card's own button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Pressed {
    /// It is being stored.
    Asks,
    /// It is stored; the store says how it goes on.
    Stored,
    /// It could not be stored.
    Failed(Problem),
}
