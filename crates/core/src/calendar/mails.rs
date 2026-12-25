//! The mails about a meeting where the calendar's server tells nobody: to the guests when the user made, changed or called it off, and
//! to the organiser when they answered (`docs/ARCHITECTURE.md` §9.2, "Mails about meetings").
//!
//! - **By themselves** they follow from a change whose outcome is known, in one step with it ([`GuestMails`]): each guest gets a mail
//!   once.
//! - **On the user's word** they follow when nobody knows whether the server told the guests: "Send it by mail" ([`on_request`]).
//!   Until then nothing goes.
//! - **Never by themselves to whoever the user always encrypts to**: these mails can't be encrypted. The others get theirs, and those a
//!   mail was held back from are left to ask about ([`HeldBack`]), stored in the same step.
//!
//! What is in them is `my-mail-meeting-mail`'s, and sending them is the writing hub's ([`crate::writing`]).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::tz::TimeZone;
use my_mail_compose::{OutboxItem, Recipient, ThreadHeaders, UndoWindow};
use my_mail_ical::{
    Address, Answer as Said, AttendeeKind, CalendarTime, InstanceId, Message, Method, Series,
};
use my_mail_meeting_mail::{Answering, Mails, MeetingMailError, Organiser};
use my_mail_model::{
    AccountId, Answer, CameByMail, DraftId, EmailAddress, EventCall, EventId, EventNews,
    EventOutcome, EventWork, Kept, Mailbox, MoveOutcome, NewItemKey, OccurrenceKey, Reply, Subject,
    Timestamp, Told, address_key,
};
use my_mail_provider::calendar::meeting_in;
use my_mail_store::{
    InvitationAnswer, ItemCall, ItemOutcome, NewMeetingOrder, NewMeetingReply, Store, StoreError,
};
use my_mail_sync::{Afterwards, GuestMails, HeldBack, Writing, Written};
use tokio::sync::{mpsc, oneshot};

use super::details::{After, left_to_do};
use super::waiting;
use crate::protection::{Marked, Protects, marked_among};
use crate::reading::{given_at, times_of};
use crate::writing::{self, MeetingLetter, MeetingMailKind, MeetingTask, NotQueued, order_of};

/// Why there are no mails.
#[derive(Debug, thiserror::Error)]
pub(super) enum NoMails {
    #[error(transparent)]
    Mail(#[from] MeetingMailError),
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The account they would go from is gone.
    #[error("there is no such account")]
    NoAccount,
    /// The calendar text of the meeting is not here.
    #[error("the meeting cannot be read")]
    NotHere,
    /// The work on another thread broke off.
    #[error("the mails could not be made")]
    BrokeOff,
}

/// Writes the mails, and hands those that are stored to the writing hub.
pub(super) struct Mailer {
    store: Store,
    /// Who knows to whom the user always encrypts; only tests are without it.
    protects: Option<Arc<dyn Protects>>,
    writer: Mutex<Writer>,
}

/// What came of [`Mailer::tell`].
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Mailed {
    /// The mails are in the outbox, or there was nobody left to tell.
    Done,
    /// It could not be done. Nothing went, and the question stays.
    Failed,
    /// Nothing went either: they would go readable to these, and the user did not say yes to that.
    Asks(Marked),
}

/// Where the writing hub hears; it begins after the calendar's.
#[derive(Default)]
struct Writer {
    hears: Option<mpsc::UnboundedSender<writing::Input>>,
    /// What was queued before it could hear.
    waiting: Vec<DraftId>,
}

impl Mailer {
    pub(super) fn new(store: Store, protects: Option<Arc<dyn Protects>>) -> Self {
        Self {
            store,
            protects,
            writer: Mutex::default(),
        }
    }

    fn writer(&self) -> MutexGuard<'_, Writer> {
        // Every change of it is one step.
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The writing hub hears here from now on.
    pub(super) fn has_writer(&self, hears: mpsc::UnboundedSender<writing::Input>) {
        let waiting = {
            let mut writer = self.writer();
            writer.hears = Some(hears);
            std::mem::take(&mut writer.waiting)
        };
        if !waiting.is_empty() {
            self.queued(waiting);
        }
    }

    /// The user wants my-mail to tell the people the notice `id` is about, and `agreed` to have it go to these readable.
    pub(super) async fn tell(&self, id: i64, agreed: Option<Marked>) -> Mailed {
        let made = match on_request(&self.store, id).await {
            Ok(Some(made)) => made,
            // It is over: somebody pressed twice.
            Ok(None) => return Mailed::Done,
            Err(error) => {
                tracing::warn!(%error, "the guests of a meeting could not be written to");
                return Mailed::Failed;
            }
        };
        let (letters, notices) = made;
        let (done, queued) = oneshot::channel();
        let task = MeetingTask::Tell {
            letters,
            notices,
            agreed,
            done,
        };
        let hears = self.writer().hears.clone();
        let is_heard = hears.is_some_and(|hears| hears.send(writing::Input::Meeting(task)).is_ok());
        if !is_heard {
            return Mailed::Failed;
        }
        match queued.await {
            Ok(Ok(())) => Mailed::Done,
            Ok(Err(NotQueued::Marked(marked))) => Mailed::Asks(marked),
            // Why it was refused is in the log of who refused it.
            Ok(Err(NotQueued::Problem(_))) | Err(_) => Mailed::Failed,
        }
    }

    /// The mails without those the user always encrypts to, and who that is.
    async fn hold_back(&self, made: Made) -> (Vec<MeetingLetter>, Option<HeldBack>) {
        let Made {
            mut here,
            mut there,
        } = made;
        let people = here.iter().chain(&there);
        let people: Vec<Recipient> = people.flat_map(|one| one.mail.to.clone()).collect();
        let marked = match &self.protects {
            Some(protects) => marked_among(protects.as_ref(), &people).await,
            None => None,
        };
        let held = marked.map(|marked| {
            tracing::info!(
                people = marked.people.len(),
                "mails about a meeting are held back, as they can't be encrypted"
            );
            HeldBack {
                here: take_out(&mut here, &marked),
                there: take_out(&mut there, &marked),
                is_certain: marked.is_certain,
            }
        });
        here.append(&mut there);
        (here, held)
    }
}

/// Takes `marked` out of these mails; those of them who were in one.
fn take_out(letters: &mut Vec<MeetingLetter>, marked: &Marked) -> Vec<Mailbox> {
    let is_to = |letter: &MeetingLetter, wanted: &str| {
        let mut to = letter.mail.to.iter();
        to.any(|one| address_key(one.address().as_str()) == wanted)
    };
    let mut held = marked.people.clone();
    held.retain(|one| {
        let wanted = address_key(one.address.as_str());
        letters.iter().any(|letter| is_to(letter, &wanted))
    });
    for letter in letters.iter_mut() {
        let to = &mut letter.mail.to;
        to.retain(|one| !marked.has(one.address().as_str()));
    }
    letters.retain(|letter| !letter.mail.to.is_empty());
    held
}

impl GuestMails for Mailer {
    fn write<'a>(
        &'a self,
        account: AccountId,
        after: &'a Afterwards,
        outcome: &'a ItemOutcome,
    ) -> Writing<'a> {
        Box::pin(async move {
            let texts = Texts::of(after, outcome);
            let made = letters(&self.store, account, after.clone(), texts, Whom::Certain).await;
            let (made, no_address) = made
                .inspect_err(|error| {
                    tracing::warn!(%error, "the guests of a meeting could not be written to");
                })
                .ok()?;
            let (letters, held) = self.hold_back(made).await;
            let now = Timestamp::now();
            // The time for Undo was over before the server was asked.
            let item = OutboxItem::new(now, UndoWindow::Off, false);
            let orders: Option<Vec<NewMeetingOrder>> = letters
                .into_iter()
                .map(|letter| order_of(letter, &item, now))
                .collect();
            Some(Written {
                mails: orders?,
                no_address,
                held,
            })
        })
    }

    fn queued(&self, mails: Vec<DraftId>) {
        let mut writer = self.writer();
        match &writer.hears {
            // It ends only with my-mail, and reads what is stored at the next start.
            Some(hears) => {
                let _ = hears.send(writing::Input::Meeting(MeetingTask::Stored(mails)));
            }
            None => writer.waiting.extend(mails),
        }
    }
}

/// To whom it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Whom {
    /// Those who certainly were not told.
    Certain,
    /// Those too of whom nobody knows it. The user said so.
    Doubtful,
}

/// Which of those concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reach {
    All,
    Only(Vec<EmailAddress>),
}

impl Reach {
    /// Of the change where it was made. Those a mail was held back from get one only on the user's word.
    fn here(after: &Afterwards, whom: Whom) -> Option<Self> {
        let held = after.held.as_ref().map(|held| &held.here[..]);
        Self::of(&after.told, whom).or_else(|| Self::held(held, whom))
    }

    /// Of a move, in the calendar it went to.
    fn there(after: &Afterwards, whom: Whom) -> Option<Self> {
        let held = after.held.as_ref().map(|held| &held.there[..]);
        Self::of(&after.told_there, whom).or_else(|| Self::held(held, whom))
    }

    fn held(held: Option<&[Mailbox]>, whom: Whom) -> Option<Self> {
        let people = held.unwrap_or_default().iter();
        // Each was the address of a mail.
        let people = people.filter_map(|one| one.address.as_str().parse().ok());
        let people: Vec<EmailAddress> = people.collect();
        (whom == Whom::Doubtful && !people.is_empty()).then_some(Self::Only(people))
    }

    fn of(told: &Told, whom: Whom) -> Option<Self> {
        match told {
            Told::ByMail => Some(Self::All),
            Told::Unknown => (whom == Whom::Doubtful).then_some(Self::All),
            Told::ByServer { not_reached } if !not_reached.is_empty() => {
                Some(Self::Only(not_reached.clone()))
            }
            Told::ByServer { .. } | Told::Nobody => None,
        }
    }

    fn within(&self, mails: Mails) -> Mails {
        match self {
            Self::All => mails,
            Self::Only(people) => {
                let mut mails = mails.only_to(people);
                // They are named by their addresses.
                mails.unreachable.clear();
                mails
            }
        }
    }
}

/// What the calendar has now under the old name of the event.
enum Now<T> {
    There(T),
    /// It is not there any more.
    Gone,
    /// Nobody can say.
    NotKnown,
}

/// What is kept of the event before and after, not read yet.
struct Texts {
    before: Option<Kept>,
    /// Of a cut and a move the new event is among them.
    after: Vec<Kept>,
    is_gone: bool,
}

impl Texts {
    fn of(after: &Afterwards, outcome: &ItemOutcome) -> Self {
        let news: Vec<&EventNews> = match outcome {
            ItemOutcome::Event(EventOutcome::Done(saved) | EventOutcome::Cut { saved, .. }) => {
                saved.news.iter().collect()
            }
            ItemOutcome::Move(MoveOutcome::Done(moved)) => {
                moved.here.iter().chain(&moved.there).collect()
            }
            _ => Vec::new(),
        };
        let kept = |news: &&EventNews| match news {
            EventNews::Event(stored) => stored.kept.clone(),
            _ => None,
        };
        let after_it: Vec<_> = news.iter().filter_map(kept).collect();
        let is_gone =
            after_it.is_empty() && (news.iter()).any(|news| matches!(news, EventNews::Removed(_)));
        Self {
            before: after.before.clone(),
            after: after_it,
            is_gone,
        }
    }

    /// Reads them. It takes time in proportion to them: call it on a blocking thread.
    fn read(&self, key: Option<NewItemKey>) -> Meetings {
        let name = key.map(|key| key.id());
        let (mut now, mut made) = (None, None);
        for series in self.after.iter().filter_map(meeting_in) {
            // What my-mail makes has the name it was given.
            if name.as_deref() == Some(series.uid().as_str()) {
                made.get_or_insert(series);
            } else {
                now.get_or_insert(series);
            }
        }
        Meetings {
            before: self.before.as_ref().and_then(meeting_in),
            now: match now {
                Some(series) => Now::There(series),
                None if self.is_gone => Now::Gone,
                None => Now::NotKnown,
            },
            made,
        }
    }
}

/// The same, read.
struct Meetings {
    before: Option<Series>,
    now: Now<Series>,
    /// What was made by the change: a new event, the later part of a series, or the event where it was moved to.
    made: Option<Series>,
}

impl Meetings {
    fn before(&self) -> Result<&Series, NoMails> {
        self.before.as_ref().ok_or(NoMails::NotHere)
    }

    fn made(&self) -> Result<&Series, NoMails> {
        self.made.as_ref().ok_or(NoMails::NotHere)
    }
}

/// The name of what a change makes.
fn key_of(call: &ItemCall) -> Option<NewItemKey> {
    match call {
        ItemCall::Event(call) => match &call.work {
            EventWork::Create { key, .. } | EventWork::Cut { key, .. } => Some(*key),
            EventWork::Change { .. }
            | EventWork::End { .. }
            | EventWork::Answer { .. }
            | EventWork::Delete { .. }
            // What came by mail has the name its organiser gave it.
            | EventWork::Take { .. } => None,
        },
        ItemCall::Move(call) => Some(call.key),
        ItemCall::Calendar(_) | ItemCall::Contact(_) => None,
    }
}

/// The user in one account, as they stand in its meetings.
struct Side {
    account: AccountId,
    from: Recipient,
    own: Vec<Address>,
}

impl Side {
    async fn of(store: &Store, account: AccountId, own: &[String]) -> Result<Self, NoMails> {
        let known = store.account(account).await?.ok_or(NoMails::NoAccount)?;
        Ok(Self {
            account,
            from: Recipient::new(known.display_name.as_str(), known.address),
            own: own.iter().filter_map(|one| Address::parse(one)).collect(),
        })
    }
}

/// When something was done and where the user is.
struct Here {
    at: Timestamp,
    now: jiff::Timestamp,
    zone: TimeZone,
}

impl Here {
    fn new(at: Timestamp, zone: TimeZone) -> Option<Self> {
        let now = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
        Some(Self { at, now, zone })
    }

    fn organiser<'a>(&'a self, side: &'a Side) -> Organiser<'a> {
        Organiser {
            from: &side.from,
            own: &side.own,
            now: self.now,
            zone: &self.zone,
        }
    }
}

/// The mails of a change.
#[derive(Default)]
struct Made {
    /// From the account of the change. Of a move, that it is called off where it was.
    here: Vec<MeetingLetter>,
    /// Of a move, from the account it went to.
    there: Vec<MeetingLetter>,
}

/// The mails after a change, ready to be put into the outbox, and how many people have no address for one.
async fn letters(
    store: &Store,
    account: AccountId,
    after: Afterwards,
    texts: Texts,
    whom: Whom,
) -> Result<(Made, usize), NoMails> {
    let key = key_of(&after.call);
    let read = tokio::task::spawn_blocking(move || texts.read(key));
    let meetings = read.await.map_err(|_| NoMails::BrokeOff)?;
    let here = Side::of(store, account, &after.me).await?;
    let there = match &after.call {
        ItemCall::Move(call) => match call.account {
            Some(other) if Reach::there(&after, whom).is_some() => {
                Some(Side::of(store, other, &after.me_there).await?)
            }
            _ => None,
        },
        _ => None,
    };
    let clicked = match &after.call {
        ItemCall::Event(call) => call.at,
        ItemCall::Move(call) => call.at,
        ItemCall::Calendar(_) | ItemCall::Contact(_) => return Ok((Made::default(), 0)),
    };
    // Whoever is told on the user's word is told now, and by what may have reached them already it is the later one.
    let mut at = match whom {
        Whom::Certain => given_at(clicked, None),
        Whom::Doubtful => given_at(Timestamp::now(), Some(clicked)),
    };
    if let ItemCall::Event(call) = &after.call
        && is_answer(&after.call)
        && let Some(series) = meetings.answered()
    {
        let which = match &call.work {
            EventWork::Answer { seen, .. } => {
                let which = seen.occurrence.map(|key| key.to_string());
                Some(which.unwrap_or_default())
            }
            // It can be about several days: later than any answer is right for each.
            _ => None,
        };
        let given = store.meeting_replies(account, series.uid()).await?;
        let is_same = |one: &&my_mail_store::MeetingReply| {
            which.as_ref().is_none_or(|which| one.occurrence == *which)
        };
        let same = given.iter().filter(is_same);
        at = given_at(at, same.map(|one| one.stamped_at).max());
    }
    let made = tokio::task::spawn_blocking(move || {
        let moment = Here::new(at, TimeZone::system()).ok_or(NoMails::NotHere)?;
        let mut silent = Vec::new();
        let sides = (&here, there.as_ref());
        let letters = of_call(&after, &meetings, sides, whom, &moment, &mut silent)?;
        Ok::<_, NoMails>((letters, silent.len()))
    });
    made.await.map_err(|_| NoMails::BrokeOff)?
}

impl Meetings {
    /// The meeting an answer is about.
    const fn answered(&self) -> Option<&Series> {
        match &self.now {
            Now::There(series) => Some(series),
            Now::Gone | Now::NotKnown => self.before.as_ref(),
        }
    }
}

/// The mails of `after`. Who should get one and has no mail address is put into `silent`, each once.
fn of_call(
    after: &Afterwards,
    meetings: &Meetings,
    (here, there): (&Side, Option<&Side>),
    whom: Whom,
    at: &Here,
    silent: &mut Vec<Address>,
) -> Result<Made, NoMails> {
    let reach = Reach::here(after, whom);
    let mut all = Made::default();
    match &after.call {
        ItemCall::Event(call) => {
            let Some(reach) = reach else {
                return Ok(all);
            };
            match &call.work {
                EventWork::Answer { seen, reply } => {
                    let which = seen.occurrence.map(instance).transpose()?;
                    all.here
                        .extend(answer(meetings, here, which, reply, &reach, at)?);
                }
                // The mail with it was stored with the change, and is in the outbox where it is certain that the server told nobody.
                EventWork::Take { .. } if whom == Whom::Certain => {}
                EventWork::Take {
                    came,
                    answer: Some(reply),
                    ..
                } => {
                    let series = meetings.answered().ok_or(NoMails::NotHere)?;
                    for which in days_of(came, series, &at.zone)? {
                        all.here
                            .extend(answer(meetings, here, which, reply, &reach, at)?);
                    }
                }
                work => {
                    for (mails, before) in organised(work, meetings, &at.organiser(here))? {
                        let title = meetings.title(before);
                        let mails = reach.within(mails);
                        all.here
                            .extend(written(mails, before, &title, here, silent));
                    }
                }
            }
        }
        ItemCall::Move(_) => {
            if let Some(reach) = reach {
                let before = meetings.before()?;
                let mails = at.organiser(here).called_off(before, None, "")?;
                let title = title_of(before);
                all.here
                    .extend(written(reach.within(mails), None, &title, here, silent));
            }
            if let Some(reach) = Reach::there(after, whom) {
                let (side, made) = (there.unwrap_or(here), meetings.made()?);
                let mails = at.organiser(side).changed(None, made, "")?;
                let title = title_of(made);
                all.there
                    .extend(written(reach.within(mails), None, &title, side, silent));
            }
        }
        ItemCall::Calendar(_) | ItemCall::Contact(_) => {}
    }
    Ok(all)
}

/// The title in what is kept of an event that is not there any more.
pub(super) async fn title_in(kept: Kept) -> Option<String> {
    let read = tokio::task::spawn_blocking(move || meeting_in(&kept).as_ref().map(title_of));
    read.await.ok().flatten()
}

fn title_of(series: &Series) -> String {
    let event = series.any();
    event.map_or_else(String::new, |event| {
        Subject::new(&event.summary()).as_str().trim().to_owned()
    })
}

impl Meetings {
    /// What the mails about it say it is called: as it is now, and as it was when it is gone.
    fn title(&self, before: Option<&Series>) -> String {
        let now = match &self.now {
            Now::There(series) => Some(series),
            Now::Gone | Now::NotKnown => None,
        };
        let named = if before.is_some() {
            now.or(before)
        } else {
            self.made.as_ref()
        };
        named.map(title_of).unwrap_or_default()
    }
}

/// What the guests hear of what whoever holds the meeting did, each with what they knew before.
fn organised<'a>(
    work: &EventWork,
    meetings: &'a Meetings,
    organiser: &Organiser<'_>,
) -> Result<Vec<(Mails, Option<&'a Series>)>, NoMails> {
    let changed = || -> Result<_, NoMails> {
        let before = meetings.before()?;
        let mails = match &meetings.now {
            Now::There(now) => organiser.changed(Some(before), now, "")?,
            // Nothing was left in it, or somebody deleted it since.
            Now::Gone => organiser.called_off(before, None, "")?,
            Now::NotKnown => return Err(NoMails::NotHere),
        };
        Ok((mails, Some(before)))
    };
    let made =
        || -> Result<_, NoMails> { Ok((organiser.changed(None, meetings.made()?, "")?, None)) };
    match work {
        EventWork::Create { .. } => Ok(vec![made()?]),
        EventWork::Change { .. } | EventWork::End { .. } => Ok(vec![changed()?]),
        EventWork::Cut { .. } => Ok(vec![changed()?, made()?]),
        EventWork::Delete { seen, note } => {
            let before = meetings.before()?;
            let which = seen.occurrence.map(instance).transpose()?;
            let mails = organiser.called_off(before, which, note.trim())?;
            Ok(vec![(mails, Some(before))])
        }
        // An answer goes to whoever holds the meeting, and what came by mail everybody was told by whoever sent it.
        EventWork::Answer { .. } | EventWork::Take { .. } => Ok(Vec::new()),
    }
}

fn instance(key: OccurrenceKey) -> Result<InstanceId, NoMails> {
    key.to_string().parse().map_err(|_| NoMails::NotHere)
}

/// Which days of `series` the mail that was answered is about; `None` for all of it.
fn days_of(
    came: &CameByMail,
    series: &Series,
    zone: &TimeZone,
) -> Result<Vec<Option<InstanceId>>, NoMails> {
    let message = Message::read(came.text.as_bytes()).ok().flatten();
    let message = message.ok_or(NoMails::NotHere)?;
    let said = message.calendar.series.first().ok_or(NoMails::NotHere)?;
    if said.master().is_some() && message.method != Method::Add {
        return Ok(vec![None]);
    }
    let day = |event: &my_mail_ical::Event| {
        let which = match event.occurrence() {
            Some(which) => which.original,
            // One more date is named by when it is.
            None => event.start()?,
        };
        // What a zone is called in one file means something in that file alone.
        let moment = match which {
            CalendarTime::Zoned(..) => {
                CalendarTime::from_moment(said.zones().moment(&which, zone)?)
            }
            _ => which,
        };
        series.id_of(&moment, zone)
    };
    let days = said.events().map(|event| day(event).map(Some));
    days.collect::<Option<_>>().ok_or(NoMails::NotHere)
}

/// The mails as they go into the outbox.
fn written(
    mails: Mails,
    before: Option<&Series>,
    title: &str,
    side: &Side,
    silent: &mut Vec<Address>,
) -> Vec<MeetingLetter> {
    for guest in &mails.unreachable {
        let is_somebody = matches!(guest.kind, AttendeeKind::Person | AttendeeKind::Group);
        if is_somebody && !silent.iter().any(|one| one.is_same(&guest.address)) {
            silent.push(guest.address.clone());
        }
    }
    let knew = |mail: &my_mail_meeting_mail::MeetingMail| {
        let guests = before.into_iter().flat_map(Series::events);
        let mut guests = guests.flat_map(my_mail_ical::Event::attendees);
        let first = mail.to.first();
        let first = first.map(|one| Address::mailbox(one.address().as_str()));
        first.is_some_and(|first| guests.any(|guest| guest.address.is_same(&first)))
    };
    let letter = |mail: my_mail_meeting_mail::MeetingMail| MeetingLetter {
        account: side.account,
        kind: match mail.method {
            Method::Cancel => MeetingMailKind::Cancellation,
            _ if knew(&mail) => MeetingMailKind::Change,
            _ => MeetingMailKind::Invitation,
        },
        title: title.to_owned(),
        reply: None,
        mail,
    };
    mails.mails.into_iter().map(letter).collect()
}

/// The user's answer, to whoever holds the meeting.
fn answer(
    meetings: &Meetings,
    side: &Side,
    which: Option<InstanceId>,
    reply: &Reply,
    reach: &Reach,
    at: &Here,
) -> Result<Option<MeetingLetter>, NoMails> {
    let series = meetings.answered().ok_or(NoMails::NotHere)?;
    let (said, given) = match reply.answer {
        Answer::Accepted => (Said::Accepted, InvitationAnswer::Accepted),
        Answer::Tentative => (Said::Tentative, InvitationAnswer::Tentative),
        Answer::Declined => (Said::Declined, InvitationAnswer::Declined),
        // Nothing was answered.
        Answer::None => return Err(MeetingMailError::NoAnswer.into()),
    };
    let answering = Answering {
        series,
        which,
        answer: said,
        // Files have no room for one, so none was taken.
        other_time: None,
        note: reply.note.trim(),
        own: &side.own,
        from: &side.from,
        also_from: &[],
        thread: ThreadHeaders::default(),
        now: at.now,
        zone: &at.zone,
    };
    let mail = answering.mail()?;
    if let Reach::Only(people) = reach
        && !mail.to.iter().any(|to| people.contains(to.address()))
    {
        return Ok(None);
    }
    let about = match which {
        Some(id) => {
            let one = series.about(Some(id), &at.zone).ok_or(NoMails::NotHere)?;
            times_of(series, std::iter::once(&one), &at.zone)
        }
        None => times_of(series, series.events(), &at.zone),
    };
    Ok(Some(MeetingLetter {
        account: side.account,
        kind: MeetingMailKind::Answer(given),
        title: title_of(series),
        reply: Some(NewMeetingReply {
            uid: series.uid(),
            occurrence: which.map(|id| id.to_string()).unwrap_or_default(),
            about: about.unwrap_or_default(),
            answer: given,
            propose: None,
            stamped_at: at.at,
        }),
        mail,
    }))
}

/// Whether the user answered somebody else's meeting with it.
const fn is_answer(call: &ItemCall) -> bool {
    matches!(
        call,
        ItemCall::Event(EventCall {
            work: EventWork::Answer { .. }
                | EventWork::Take {
                    answer: Some(_),
                    ..
                },
            ..
        })
    )
}

/// What the user is asked about in one question: the notice `id`, and the others that would be answered by the same mails. Empty when it
/// is over. The oldest is the first.
pub(super) fn together(all: &[After], id: i64) -> Vec<&After> {
    let Some(asked) = all.iter().find(|one| one.id == id) else {
        return Vec::new();
    };
    let is_asked = |one: &&After| one.id == id || is_with(asked, one);
    all.iter().filter(is_asked).collect()
}

/// Whether `other` is answered with `asked`: another change of the same event, of the same kind, whose people wait for the same reason.
fn is_with(asked: &After, other: &After) -> bool {
    let kind = |one: &After| match &one.call {
        call if is_answer(call) => 2,
        ItemCall::Event(call) => match call.work {
            EventWork::Create { .. } | EventWork::Change { .. } | EventWork::End { .. } => 1,
            _ => 0,
        },
        _ => 0,
    };
    let is_as_open = if asked.held.is_some() {
        other.held.is_some()
    } else {
        other.is_doubtful()
    };
    let wanted = kind(asked);
    wanted != 0
        && asked.event.is_some()
        && other.event == asked.event
        && is_as_open
        && kind(other) == wanted
}

/// Those a mail was held back from after several changes of an event are named once. The last change gives it its number, so whoever saw
/// it after an earlier one hears of it again.
pub(super) fn held_once(all: Vec<After>) -> Vec<After> {
    let mut once: Vec<After> = Vec::with_capacity(all.len());
    for after in all {
        let same = (once.iter_mut())
            .find(|one| one.held.is_some() && after.held.is_some() && is_with(one, &after));
        let Some(same) = same else {
            once.push(after);
            continue;
        };
        if let (Some(named), Some(more)) = (&mut same.held, &after.held) {
            named.is_certain &= more.is_certain;
            add(&mut named.people, &more.people);
        }
        (same.id, same.at) = (after.id, after.at);
    }
    once
}

/// Adds those of `more` who are not among `people`.
pub(super) fn add(people: &mut Vec<Mailbox>, more: &[Mailbox]) {
    for one in more {
        let wanted = address_key(one.address.as_str());
        let mut known = people.iter();
        if !known.any(|other| address_key(other.address.as_str()) == wanted) {
            people.push(one.clone());
        }
    }
}

/// The mails that tell what the notice `id` is about, with the notices they answer; `None` when it is over. There can be none, as
/// when the event is as it was before.
pub(super) async fn on_request(
    store: &Store,
    id: i64,
) -> Result<Option<(Vec<MeetingLetter>, Vec<i64>)>, NoMails> {
    let all = left_to_do(store).await?;
    let asked = together(&all, id);
    let ids: Vec<i64> = asked.iter().map(|one| one.id).collect();
    // Of several changes the first knows what the guests have, and of several answers the last is the one that holds.
    let Some(one) = asked
        .iter()
        .rfind(|one| is_answer(&one.call))
        .or_else(|| asked.first())
    else {
        return Ok(None);
    };
    let notices = store.item_notices().await?;
    let Some(notice) = notices.iter().find(|notice| notice.id == one.id) else {
        return Ok(None);
    };
    let mut after = Afterwards::from_stored(&notice.what).map_err(|_| NoMails::NotHere)?;
    if let Some(held) = &mut after.held {
        for other in notices.iter().filter(|notice| ids.contains(&notice.id)) {
            let other = Afterwards::from_stored(&other.what).map_err(|_| NoMails::NotHere)?;
            if let Some(other) = other.held {
                add(&mut held.here, &other.here);
                add(&mut held.there, &other.there);
            }
        }
    }
    let texts = present(store, notice.account, notice.event, &after).await?;
    let is_made_and_gone = notice.event.is_none()
        && texts.after.is_empty()
        && matches!(&after.call, ItemCall::Event(call) if matches!(call.work, EventWork::Create { .. }));
    if is_made_and_gone {
        // Whoever deleted it again told what there was to tell.
        return Ok(Some((Vec::new(), ids)));
    }
    // Of those without an address the server may know more than a mail does: it is not said that they were not told.
    let (made, _) = letters(store, notice.account, after, texts, Whom::Doubtful).await?;
    let Made { mut here, there } = made;
    here.extend(there);
    Ok(Some((here, ids)))
}

/// The event as the calendars have it now.
async fn present(
    store: &Store,
    account: AccountId,
    event: Option<EventId>,
    after: &Afterwards,
) -> Result<Texts, StoreError> {
    let mut kept = Vec::new();
    // The one the notice names comes first: the same name can be in two calendars.
    if let Some(event) = event
        && let Some(open) = store.open_event(event, None).await?
    {
        kept.extend(waiting::kept(store, open, true).await?);
    }
    let into = match &after.call {
        ItemCall::Move(call) => call.account.unwrap_or(account),
        _ => account,
    };
    if let Some(key) = key_of(&after.call) {
        kept.extend(named(store, into, key.id()).await?.0);
    }
    let before = after.before.clone();
    // What cannot be read has no name, and the mails cannot be made either.
    let name = tokio::task::spawn_blocking(move || meeting_in(&before?).map(|one| one.uid()));
    let mut is_gone = false;
    if let Some(name) = name.await.ok().flatten() {
        let (there, is_all) = named(store, account, name).await?;
        is_gone = there.is_empty() && is_all;
        kept.extend(there);
    }
    Ok(Texts {
        before: after.before.clone(),
        after: kept,
        is_gone,
    })
}

/// What is kept of the events with this name, and whether there can be no others.
async fn named(
    store: &Store,
    account: AccountId,
    uid: String,
) -> Result<(Vec<Kept>, bool), StoreError> {
    let known = store.events_of_uid(account, uid).await?;
    let mut kept = Vec::new();
    for one in known.found {
        if let Some(open) = store.open_event(one.event, None).await? {
            kept.extend(waiting::kept(store, open, true).await?);
        }
    }
    Ok((kept, known.is_all))
}

#[cfg(test)]
mod tests {
    use my_mail_ical::Calendar;
    use my_mail_model::{CutSince, EventSeen, EventWish, TakenBy, Telling};

    use super::*;

    const MARA: &str = "mara@example.org";
    const SAM: &str = "sam@example.org";

    fn seen() -> EventSeen {
        EventSeen {
            id: "review.ics".parse().unwrap(),
            occurrence: None,
        }
    }

    fn change() -> EventWork {
        EventWork::Change {
            seen: seen(),
            wish: Box::new(EventWish::default()),
            loses: Box::default(),
        }
    }

    fn delete() -> EventWork {
        EventWork::Delete {
            seen: seen(),
            note: String::new(),
        }
    }

    fn call(work: EventWork) -> ItemCall {
        ItemCall::Event(EventCall {
            calendar: "work".parse().unwrap(),
            work,
            telling: Telling::People,
            at: Timestamp::from_unix_millis(0),
        })
    }

    fn left(id: i64, event: Option<i64>, work: EventWork, told: Told) -> After {
        After {
            id,
            account: AccountId::random(),
            event: event.map(|id| EventId::from_raw(id).unwrap()),
            call: call(work),
            told,
            told_there: Told::Nobody,
            is_as_wished: true,
            since: CutSince::Nothing,
            cut: None,
            at: Timestamp::from_unix_millis(0),
            can_mail: true,
            title: String::new(),
            key: None,
            guests: 0,
            not_reached: 0,
            no_address: 0,
            held: None,
        }
    }

    fn mailbox(address: &str) -> Mailbox {
        Mailbox {
            name: my_mail_model::DisplayName::default(),
            address: my_mail_model::ClaimedAddress::new(address),
        }
    }

    /// The same, where nothing is open but the mail that was held back from these.
    fn held(id: i64, event: Option<i64>, work: EventWork, people: &[&str]) -> After {
        After {
            held: Some(Marked {
                people: people.iter().map(|one| mailbox(one)).collect(),
                is_certain: true,
            }),
            ..left(id, event, work, Told::Nobody)
        }
    }

    fn ids(all: &[After], id: i64) -> Vec<i64> {
        together(all, id).iter().map(|one| one.id).collect()
    }

    fn series(title: &str, people: &[&str]) -> Series {
        let people: String = people
            .iter()
            .map(|who| {
                if who.contains('@') {
                    format!("ATTENDEE:mailto:{who}\r\n")
                } else {
                    format!("ATTENDEE;{who}\r\n")
                }
            })
            .collect();
        let text = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:review@example.org\r\n\
             DTSTAMP:20261201T080000Z\r\nDTSTART:20261222T103000Z\r\nDTEND:20261222T110000Z\r\n\
             SUMMARY:{title}\r\nORGANIZER:mailto:me@example.com\r\n{people}END:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        calendar.series.into_iter().next().unwrap()
    }

    /// Kind, subject and people of a mail.
    type Followed = (MeetingMailKind, String, Vec<String>);

    /// The mails that follow.
    fn follow(work: EventWork, told: Told, whom: Whom, meetings: &Meetings) -> Vec<Followed> {
        follow_all(work, told, whom, meetings).0
    }

    /// The same, and how many people have no mail address.
    fn follow_all(
        work: EventWork,
        told: Told,
        whom: Whom,
        meetings: &Meetings,
    ) -> (Vec<Followed>, usize) {
        let mut silent = Vec::new();
        let after = Afterwards {
            call: call(work),
            told,
            told_there: Told::Nobody,
            is_as_wished: true,
            since: CutSince::Nothing,
            before: None,
            me: Vec::new(),
            me_there: Vec::new(),
            no_address: 0,
            held: None,
        };
        let me = Side {
            account: AccountId::random(),
            from: Recipient::new("Me", "me@example.com".parse().unwrap()),
            own: vec![Address::mailbox("me@example.com")],
        };
        let at = Timestamp::from_unix_millis(1_797_000_000_000);
        let here = Here::new(at, TimeZone::UTC).unwrap();
        let made = of_call(&after, meetings, (&me, None), whom, &here, &mut silent).unwrap();
        assert!(made.there.is_empty(), "it was moved nowhere");
        let mut all: Vec<_> = made
            .here
            .into_iter()
            .map(|one| {
                let to = one.mail.to.iter();
                let to = to.map(|who| who.address().as_str().to_owned()).collect();
                (one.kind, one.mail.subject.as_str().to_owned(), to)
            })
            .collect();
        all.sort_by(|one, other| one.1.cmp(&other.1));
        (all, silent.len())
    }

    #[test]
    fn whoever_may_have_heard_of_it_is_written_to_only_on_the_users_word() {
        let sam: EmailAddress = SAM.parse().unwrap();
        let some = Told::ByServer {
            not_reached: vec![sam.clone()],
        };
        let all_reached = Told::ByServer {
            not_reached: Vec::new(),
        };
        for whom in [Whom::Certain, Whom::Doubtful] {
            assert_eq!(Reach::of(&Told::ByMail, whom), Some(Reach::All));
            assert_eq!(Reach::of(&some, whom), Some(Reach::Only(vec![sam.clone()])));
            assert_eq!(Reach::of(&all_reached, whom), None);
            assert_eq!(Reach::of(&Told::Nobody, whom), None);
        }
        assert_eq!(Reach::of(&Told::Unknown, Whom::Certain), None);
        assert_eq!(Reach::of(&Told::Unknown, Whom::Doubtful), Some(Reach::All));
    }

    #[test]
    fn only_those_the_server_did_not_reach_get_a_mail() {
        let meetings = Meetings {
            before: Some(series("review", &[MARA, SAM])),
            now: Now::There(series("offsite", &[MARA, SAM])),
            made: None,
        };
        let told = Told::ByServer {
            not_reached: vec![SAM.parse().unwrap()],
        };
        let changed = "Changed: offsite".to_owned();
        assert_eq!(
            follow(change(), told, Whom::Certain, &meetings),
            [(MeetingMailKind::Change, changed, vec![SAM.to_owned()])]
        );
        assert_eq!(
            follow(change(), Told::Unknown, Whom::Certain, &meetings),
            []
        );
    }

    /// People are counted, each once and however many mails they miss; rooms are nobody.
    #[test]
    fn who_has_no_mail_address_is_counted() {
        const JO: &str = "CN=Jo:urn:uuid:5c0f2a1e";
        const KIM: &str = "CN=Kim:tel:+490000000";
        const ROOM: &str = "CUTYPE=ROOM:urn:uuid:7d1f3b2c";
        let meetings = || Meetings {
            before: Some(series("review", &[MARA, JO, ROOM])),
            now: Now::There(series("offsite", &[MARA, JO, KIM, ROOM])),
            made: None,
        };
        let (mails, silent) = follow_all(change(), Told::ByMail, Whom::Certain, &meetings());
        assert_eq!((mails.len(), silent), (1, 2));
        assert_eq!(mails[0].2, [MARA]);
        // The server says whom it did not reach, and they have an address.
        let told = Told::ByServer {
            not_reached: vec![MARA.parse().unwrap()],
        };
        let (mails, silent) = follow_all(change(), told, Whom::Certain, &meetings());
        assert_eq!((mails.len(), silent), (1, 0));
        // Nobody has one.
        let alone = Meetings {
            before: Some(series("review", &[JO])),
            now: Now::Gone,
            made: None,
        };
        assert_eq!(
            follow_all(delete(), Told::ByMail, Whom::Certain, &alone),
            (Vec::new(), 1)
        );
        // The series ends and another one begins: Jo misses both.
        let moved = Meetings {
            before: Some(series("review", &[JO])),
            now: Now::Gone,
            made: Some(series("review", &[JO])),
        };
        let cut = EventWork::Cut {
            seen: seen(),
            wish: Box::new(EventWish::default()),
            key: NewItemKey::random(Timestamp::from_unix_millis(0)),
        };
        let (mails, silent) = follow_all(cut, Told::ByMail, Whom::Certain, &moved);
        assert_eq!((mails.len(), silent), (0, 1));
    }

    #[test]
    fn each_mail_is_called_what_it_is() {
        let meetings = Meetings {
            before: Some(series("review", &[MARA])),
            now: Now::There(series("review", &[SAM])),
            made: None,
        };
        let mail =
            |kind, subject: &str, who: &str| (kind, subject.to_owned(), vec![who.to_owned()]);
        assert_eq!(
            follow(change(), Told::ByMail, Whom::Certain, &meetings),
            [
                mail(MeetingMailKind::Invitation, "Invitation: review", SAM),
                mail(
                    MeetingMailKind::Cancellation,
                    "No longer invited: review",
                    MARA
                ),
            ]
        );
        // A change of what is gone by now calls it off.
        let gone = Meetings {
            before: Some(series("review", &[MARA])),
            now: Now::Gone,
            made: None,
        };
        for work in [change(), delete()] {
            assert_eq!(
                follow(work, Told::ByMail, Whom::Certain, &gone),
                [mail(
                    MeetingMailKind::Cancellation,
                    "Cancelled: review",
                    MARA
                )]
            );
        }
    }

    fn taken(lines: &str, reply: Option<Reply>) -> EventWork {
        EventWork::Take {
            seen: Some(seen()),
            key: NewItemKey::random(Timestamp::from_unix_millis(0)),
            came: Box::new(CameByMail {
                text: format!(
                    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\n\
                     UID:review@example.org\r\nDTSTAMP:20261201T080000Z\r\nDTSTART:20261222T103000Z\r\n\
                     ORGANIZER:mailto:{MARA}\r\n{lines}END:VEVENT\r\nEND:VCALENDAR\r\n"
                ),
                delegates: Vec::new(),
            }),
            from: MARA.parse().unwrap(),
            is_checked: true,
            by: TakenBy::User,
            answer: reply,
            shown: None,
        }
    }

    /// Mara's meeting, every day for three days, with the user among the guests.
    fn theirs() -> Meetings {
        let text = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:review@example.org\r\n\
             DTSTAMP:20261201T080000Z\r\nDTSTART:20261222T103000Z\r\nDTEND:20261222T110000Z\r\n\
             RRULE:FREQ=DAILY;COUNT=3\r\nSUMMARY:review\r\nORGANIZER:mailto:{MARA}\r\n\
             ATTENDEE:mailto:me@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        Meetings {
            before: None,
            now: Now::There(calendar.series.into_iter().next().unwrap()),
            made: None,
        }
    }

    /// The mail with it was stored with the change. Only where nobody knows whether the server told the organiser is it written anew.
    #[test]
    fn an_answer_to_a_mail_is_written_again_only_on_the_users_word() {
        let yes = || Some(Reply::new(Answer::Accepted));
        let meetings = theirs();
        for told in [Told::ByMail, Told::Unknown] {
            let work = taken("", yes());
            assert_eq!(follow(work, told, Whom::Certain, &meetings), []);
        }
        let work = taken("", yes());
        let all = follow(work, Told::Unknown, Whom::Doubtful, &meetings);
        assert_eq!(all.len(), 1, "{all:?}");
        let (kind, _, to) = &all[0];
        assert_eq!(*kind, MeetingMailKind::Answer(InvitationAnswer::Accepted));
        assert_eq!(*to, [MARA.to_owned()]);
        let work = taken("", None);
        assert_eq!(
            follow(work, Told::Unknown, Whom::Doubtful, &meetings),
            [],
            "nothing was answered"
        );
    }

    #[test]
    fn it_is_about_the_days_the_mail_was_about() {
        let meetings = theirs();
        let series = meetings.answered().unwrap();
        let days = |lines: &str| {
            let EventWork::Take { came, .. } = taken(lines, None) else {
                unreachable!()
            };
            let days = days_of(&came, series, &TimeZone::UTC);
            days.map(|days| {
                let days = days.into_iter();
                days.map(|day| day.map(|day| day.to_string()))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(days("").unwrap(), [None]);
        let one = days("RECURRENCE-ID:20261223T103000Z\r\n").unwrap();
        assert_eq!(one.len(), 1);
        assert!(one[0].is_some());
        let two = "RECURRENCE-ID:20261223T103000Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:review@example.org\r\n\
                   DTSTAMP:20261201T080000Z\r\nDTSTART:20261224T103000Z\r\nRECURRENCE-ID:20261224T103000Z\r\n";
        let two = days(two).unwrap();
        assert_eq!(two.len(), 2);
        assert!(two.contains(&one[0]) && two[0] != two[1], "{two:?}");
        let nothing = CameByMail {
            text: "nothing".to_owned(),
            delegates: Vec::new(),
        };
        let none = days_of(&nothing, series, &TimeZone::UTC);
        assert!(matches!(none, Err(NoMails::NotHere)), "{none:?}");
    }

    #[test]
    fn what_cannot_be_read_is_no_mail_and_no_silence() {
        let organiser_of = |meetings: &Meetings, work: EventWork| {
            let me = Side {
                account: AccountId::random(),
                from: Recipient::new("Me", "me@example.com".parse().unwrap()),
                own: Vec::new(),
            };
            let here = Here::new(Timestamp::from_unix_millis(0), TimeZone::UTC).unwrap();
            organised(&work, meetings, &here.organiser(&me)).map(|all| all.len())
        };
        let nothing = Meetings {
            before: None,
            now: Now::NotKnown,
            made: None,
        };
        let half = Meetings {
            before: Some(series("review", &[MARA])),
            now: Now::NotKnown,
            made: None,
        };
        for (meetings, work) in [
            (&nothing, delete()),
            (&nothing, change()),
            (&half, change()),
        ] {
            let made = organiser_of(meetings, work);
            assert!(matches!(made, Err(NoMails::NotHere)), "{made:?}");
        }
    }

    #[test]
    fn one_question_holds_all_changes_of_one_event() {
        let doubt = || Told::Unknown;
        let answer = || EventWork::Answer {
            seen: seen(),
            reply: Reply::new(Answer::Accepted),
        };
        let all = [
            left(1, Some(1), change(), doubt()),
            left(2, Some(2), change(), doubt()),
            left(3, Some(1), change(), doubt()),
            left(4, Some(1), change(), Told::ByMail),
            left(5, Some(1), answer(), doubt()),
            left(6, Some(1), delete(), doubt()),
            left(7, None, change(), doubt()),
            left(8, None, change(), doubt()),
            left(
                10,
                Some(1),
                taken("", Some(Reply::new(Answer::Declined))),
                doubt(),
            ),
        ];
        assert_eq!(ids(&all, 1), [1, 3]);
        assert_eq!(ids(&all, 3), [1, 3], "whichever is pressed");
        assert_eq!(ids(&all, 2), [2]);
        assert_eq!(ids(&all, 5), [5, 10], "an answer is another mail");
        assert_eq!(ids(&all, 6), [6]);
        assert_eq!(ids(&all, 7), [7], "nobody knows that they are one event");
        assert_eq!(ids(&all, 9), [0_i64; 0], "it is over");
    }

    /// Whether they were told and whether the user agrees are two questions, also about one event.
    #[test]
    fn those_a_mail_was_held_back_from_are_named_once_for_an_event() {
        let all = vec![
            held(1, Some(1), change(), &[SAM]),
            left(2, Some(1), change(), Told::Unknown),
            held(3, Some(1), change(), &["Sam@Example.org", MARA]),
            held(4, Some(1), delete(), &[SAM]),
            held(5, Some(2), change(), &[MARA]),
            held(6, None, change(), &[SAM]),
            held(7, None, change(), &[SAM]),
        ];
        assert_eq!(ids(&all, 1), [1, 3]);
        assert_eq!(ids(&all, 3), [1, 3], "whichever is pressed");
        assert_eq!(ids(&all, 2), [2]);
        assert_eq!(ids(&all, 4), [4]);
        let once = held_once(all);
        let named: Vec<(i64, Vec<&str>)> = once
            .iter()
            .map(|one| {
                let people = one.held.iter().flat_map(|held| &held.people);
                (one.id, people.map(|one| one.address.as_str()).collect())
            })
            .collect();
        let wanted = [
            (3, vec![SAM, MARA]),
            (2, Vec::new()),
            (4, vec![SAM]),
            (5, vec![MARA]),
            (6, vec![SAM]),
            (7, vec![SAM]),
        ];
        assert_eq!(named, wanted);
    }

    #[test]
    fn whoever_a_mail_was_held_back_from_gets_it_only_on_the_users_word() {
        let mut after = Afterwards {
            call: call(change()),
            told: Told::Nobody,
            told_there: Told::Nobody,
            is_as_wished: true,
            since: CutSince::Nothing,
            before: None,
            me: Vec::new(),
            me_there: Vec::new(),
            no_address: 0,
            held: Some(HeldBack {
                here: vec![mailbox(SAM)],
                there: vec![mailbox(MARA)],
                is_certain: true,
            }),
        };
        let only = |one: &str| Some(Reach::Only(vec![one.parse().unwrap()]));
        assert_eq!(Reach::here(&after, Whom::Certain), None);
        assert_eq!(Reach::there(&after, Whom::Certain), None);
        assert_eq!(Reach::here(&after, Whom::Doubtful), only(SAM));
        assert_eq!(Reach::there(&after, Whom::Doubtful), only(MARA));
        if let Some(held) = &mut after.held {
            held.there.clear();
        }
        assert_eq!(Reach::there(&after, Whom::Doubtful), None, "nobody there");
        after.held = None;
        assert_eq!(Reach::here(&after, Whom::Doubtful), None);
    }
}
