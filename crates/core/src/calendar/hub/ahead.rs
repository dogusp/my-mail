//! What is ahead, as long as my-mail runs and whether the calendar is on the screen or not: the card, the reminders, "Join". What of it
//! follows from the events and the time is in [`super::super::ahead`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use my_mail_model::{
    AccountId, CalendarId, Day, OccurrenceKey, OccurrenceTime, RemoteId, Timestamp,
};
use my_mail_provider::calendar::{CalendarError, DueReminders, Span};
use my_mail_store::{StoreError, ViewSpan};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{Hub, MINUTE};
use crate::ParentWindow;
use crate::accounts::portal::BrowserError;
use crate::agenda::clock::Clock;
use crate::agenda::{AsOf, Known, LinkText, join, kept_events};
use crate::calendar::ahead::{
    self, Card, CardContent, Coming, Held, Mark, Marks, MissedReminder, Note, RemindAct, Reminder,
    Reminding, Ring, ToMark,
};
use crate::calendar::clients::Client;
use crate::calendar::shown::{self, Here};
use crate::calendar::view::{CalendarEvent, Key};
use crate::mail::Mailbox;
use crate::reading::Desktop;

/// Four weeks is Google's longest reminder. What begins later is read too when a reminder of it comes within these days: other programs
/// know no limit.
const DAYS_AHEAD: i32 = 29;
/// So many reminders are told to the desktop within a minute, those of what begins soonest. After a sleep, or at nine in the morning when
/// everybody's birthday asks for it, there can be dozens: of the others it is only told how many there are.
const TOLD_IN_A_MINUTE: usize = 3;
/// What is ahead is read again this long after it was read, at the earliest: a first reading tells of every page.
const REST: Duration = Duration::from_millis(500);
const DAY: i64 = 86_400_000;

/// What work beside the hub came to.
pub(super) enum Told {
    /// The reminders a server keeps; `None` where it keeps none. With the ids there of the occurrences that were asked for.
    There {
        account: AccountId,
        named: Vec<(Key, RemoteId)>,
        reminders: Result<Option<DueReminders>, CalendarError>,
    },
    /// Whether a server took what the user did with one.
    Taken {
        /// Whose server it is.
        account: AccountId,
        key: Key,
        named: Option<RemoteId>,
        until: Option<Timestamp>,
        is_over: bool,
    },
    /// The browser could not be opened.
    LinkFailed(Key, Option<LinkText>),
}

/// What an event's reminder goes by at its server.
#[derive(Clone)]
enum Called {
    /// This.
    So(RemoteId),
    /// The id of an occurrence, which the server has to be asked for.
    In {
        calendar: RemoteId,
        series: RemoteId,
        key: OccurrenceKey,
    },
}

/// What is to be told to a server that keeps reminders.
struct ToSend {
    account: AccountId,
    called: Called,
    until: Option<Timestamp>,
    is_on_its_way: bool,
}

/// What is known of what is ahead.
pub(super) struct Ahead {
    events: Vec<Coming>,
    marks: Marks,
    /// What was marked since my-mail started, whether the store took it or not.
    marked: HashMap<(Key, OccurrenceTime), Mark>,
    not_here: Vec<CalendarId>,
    kept_at: BTreeMap<AccountId, Timestamp>,
    /// It was read once.
    is_read: bool,
    /// It has to be read again.
    pub(super) again: bool,
    pub(super) rests_until: Instant,
    /// The day it was read on, and the zone.
    read_on: Option<(Day, String)>,
    reminding: Reminding,
    /// The ids of occurrences at their servers, as far as they were asked for.
    occurrences: HashMap<Key, RemoteId>,
    /// The events the servers ever named among their reminders.
    named: HashMap<AccountId, HashSet<RemoteId>>,
    to_send: HashMap<Key, ToSend>,
    /// The accounts whose servers are being asked.
    asking: HashSet<AccountId>,
    told: mpsc::UnboundedSender<Told>,
    notes: mpsc::UnboundedSender<Note>,
    /// What the desktop was told of, by the number of the ringing.
    on_desktop: Vec<(u64, Key)>,
    /// When it was told of the last ones.
    told_at: Vec<Timestamp>,
    /// What rings and the desktop was only told the number of.
    left: Vec<u64>,
    card: Option<Card>,
    reminder: Option<Reminder>,
    missed: Vec<MissedReminder>,
    more: Vec<MissedReminder>,
}

impl Ahead {
    pub(super) fn new(
        told: mpsc::UnboundedSender<Told>,
        notes: mpsc::UnboundedSender<Note>,
    ) -> Self {
        Self {
            events: Vec::new(),
            marks: Marks::new(),
            marked: HashMap::new(),
            not_here: Vec::new(),
            kept_at: BTreeMap::new(),
            is_read: false,
            again: true,
            rests_until: Instant::now(),
            read_on: None,
            reminding: Reminding::default(),
            occurrences: HashMap::new(),
            named: HashMap::new(),
            to_send: HashMap::new(),
            asking: HashSet::new(),
            told,
            notes,
            on_desktop: Vec::new(),
            told_at: Vec::new(),
            left: Vec::new(),
            card: None,
            reminder: None,
            missed: Vec::new(),
            more: Vec::new(),
        }
    }
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    /// Reads what is ahead when it has to be, and tells what is different. Returns when to look again at the latest.
    pub(super) async fn look_ahead(&mut self, here: &Here, zone: &str) -> Timestamp {
        let on = (here.today(), zone.to_owned());
        self.ahead.again |= self.ahead.read_on.as_ref() != Some(&on);
        if self.ahead.again && Instant::now() >= self.ahead.rests_until {
            self.ahead.again = false;
            let rest = match self.read_ahead(here).await {
                Ok(()) => {
                    self.ahead.read_on = Some(on);
                    REST
                }
                Err(error) => {
                    tracing::warn!(%error, "what is ahead in the calendars cannot be read from the database");
                    self.ahead.again = true;
                    super::RETRY
                }
            };
            self.ahead.rests_until = Instant::now() + rest;
        }
        self.tell_ahead(here).await
    }

    async fn read_ahead(&mut self, here: &Here) -> Result<(), StoreError> {
        self.list().await?;
        let (first, end) = (here.today(), here.today().plus(DAYS_AHEAD));
        let span = ViewSpan {
            from: here.wall.start_of(first),
            until: here.wall.start_of(end),
            first,
            end,
        };
        let found = self.store.events_ahead(span).await?;
        let marks = self.store.reminder_marks().await?;
        let mut kept = if found.view.from_agenda.is_empty() {
            Vec::new()
        } else {
            self.store.agendas().await?
        };
        kept.retain(|one| {
            found.view.from_agenda.contains(&one.account) && self.order.contains(&one.account)
        });
        let own = |calendar| {
            let calendar = self.records.iter().find(|one| one.id == calendar)?;
            ahead::reminds(calendar).then_some(calendar)
        };
        let stored = found.view.rows.iter().filter_map(|stored| {
            let calendar = own(stored.calendar)?;
            let row = shown::stored_row(stored, &[], &self.listed, here)?;
            Some(Coming::stored(
                stored,
                row,
                found.names.get(&stored.event),
                !calendar.is_hidden,
                calendar.record.calendar.is_main,
            ))
        });
        let mut events: Vec<Coming> = stored.collect();
        for one in kept_events(&kept) {
            let is_own = one.entry.answer == my_mail_store::CalendarAnswer::Organiser;
            let place = self.order.iter().position(|id| *id == one.id.account);
            let look = self.listed.main_look(one.id.account, place.unwrap_or(0));
            events.push(Coming::old(shown::old_row(&one, look, here), is_own));
        }
        // Of the same meeting in two accounts that weigh the same, the first account's counts.
        events.sort_by_key(|event| self.order.iter().position(|id| *id == event.account));
        self.ahead.events = ahead::once(events);
        self.ahead.lay_names();
        self.ahead.not_here = found.view.not_here;
        self.ahead.kept_at = kept.iter().map(|one| (one.account, one.read_at)).collect();
        let marks = marks.into_iter();
        self.ahead.marks = marks
            .map(|mark| {
                let says = Mark {
                    minutes: mark.minutes,
                    until: mark.snoozed_until,
                };
                ((mark.event, mark.key), says)
            })
            .collect();
        self.ahead.lay_marks();
        self.ahead.is_read = true;
        Ok(())
    }

    /// Tells the card, the reminders and the list when they are not as they were told last.
    async fn tell_ahead(&mut self, here: &Here) -> Timestamp {
        if !self.ahead.is_read {
            return here.wall.start_of(here.today().plus(1));
        }
        let (shows_card, reminds) = {
            let settings = self.settings.borrow_and_update();
            (settings.next_meeting, settings.reminders)
        };
        let state = &mut self.ahead;
        let rang = state
            .reminding
            .look(&state.events, &state.marks, here, reminds);
        state.tell_desktop(&rang, here);
        let known = self.known(&self.ahead.not_here, &self.ahead.kept_at, here.now);
        let shows = matches!(known, Known::Current | Known::AsOf { .. });
        let (content, counted) = if shows && shows_card {
            ahead::card(&self.ahead.events, here)
        } else {
            (CardContent::Hidden, None)
        };
        let card = Card {
            as_of: match known {
                Known::AsOf { read_at, offline } if content != CardContent::Hidden => {
                    Some(AsOf { read_at, offline })
                }
                _ => None,
            },
            content,
        };
        let state = &mut self.ahead;
        let reminder = state.reminding.shown(&state.events, here);
        let missed = state.reminding.missed(&state.events, here);
        let more = state.reminding.more(&state.events, here);
        let mut next = ahead::next_change(&state.events, &state.marks, counted, here);
        if reminder.is_some() {
            // The countdown, and the times in the menu.
            let minute = here.now.unix_millis().div_euclid(MINUTE) + 1;
            next = next.min(Timestamp::from_unix_millis(minute * MINUTE));
        }
        let mut news = Vec::new();
        if state.card.as_ref() != Some(&card) {
            state.card = Some(card.clone());
            news.push(CalendarEvent::Card(card));
        }
        // "9:50" in the menu goes on with the clock, and is told with the countdown.
        if !is_same(state.reminder.as_ref(), reminder.as_ref()) {
            state.reminder.clone_from(&reminder);
            news.push(CalendarEvent::Reminder(reminder.map(Box::new)));
        }
        if state.missed != missed {
            state.missed.clone_from(&missed);
            news.push(CalendarEvent::Missed(missed));
        }
        if state.more != more {
            state.more.clone_from(&more);
            news.push(CalendarEvent::MoreReminders(more));
        }
        for event in news {
            self.emit(event);
        }
        next
    }

    /// Says all of it again.
    pub(super) fn tell_ahead_again(&mut self) {
        let state = &self.ahead;
        let card = state.card.clone().unwrap_or(Card {
            content: CardContent::Hidden,
            as_of: None,
        });
        let (reminder, missed) = (state.reminder.clone(), state.missed.clone());
        let more = state.more.clone();
        self.emit(CalendarEvent::Card(card));
        self.emit(CalendarEvent::Reminder(reminder.map(Box::new)));
        self.emit(CalendarEvent::Missed(missed));
        self.emit(CalendarEvent::MoreReminders(more));
    }

    /// Marks a reminder here, for every copy of the event. It holds at once, also when the disk is full: then it is forgotten with the end of
    /// my-mail.
    async fn mark(&mut self, one: &ToMark) {
        for key in &one.names {
            let id = (key.clone(), one.time);
            self.ahead.marked.insert(id, one.mark);
        }
        self.ahead.lay_marks();
        for mark in one.marks() {
            if let Err(error) = self.store.mark_reminder(mark, one.time).await {
                tracing::warn!(%error, "what was done with a reminder cannot be stored");
            }
        }
    }

    /// The user did something with a reminder.
    pub(super) async fn remind(&mut self, key: &Key, act: RemindAct) {
        let here = self.here().await;
        let until = match act {
            RemindAct::Done => None,
            RemindAct::Snooze(by) => {
                let event = self.ahead.reminding.event(key, &self.ahead.events);
                let until = event.and_then(|event| ahead::until(event, by, &here));
                if until.is_none() {
                    // It would come too late to be of use: it stays as it is.
                    return;
                }
                until
            }
        };
        if let Some(done) = self.ahead.reminding.end(key, until) {
            self.end_reminder(done).await;
        }
    }

    pub(super) async fn got_it(&mut self) {
        for done in self.ahead.reminding.got_it() {
            self.end_reminder(done).await;
        }
    }

    /// The user wants to see the reminders the desktop was only told the number of.
    pub(super) fn open_more(&mut self) {
        let state = &mut self.ahead;
        state.reminding.open_more(&state.left);
    }

    pub(super) async fn got_more(&mut self) {
        for done in self.ahead.reminding.got_more() {
            self.end_reminder(done).await;
        }
    }

    /// The user is done with a reminder or put it off: here, and at every server that keeps reminders for all devices and has it.
    async fn end_reminder(&mut self, done: ToMark) {
        self.mark(&done).await;
        let state = &mut self.ahead;
        let mut accounts = Vec::new();
        let events = state.events.iter().filter(|event| event.time == done.time);
        let copies = events
            .flat_map(|event| &event.held)
            .filter(|held| done.names.contains(&held.key));
        for held in copies {
            // One that is still to come there is not what the user is done with.
            let has_come = held.reminder.is_some_and(|at| at >= done.mark.minutes);
            let Some(called) = called(held).filter(|_| has_come) else {
                continue;
            };
            let send = ToSend {
                account: held.account,
                called,
                until: done.mark.until,
                is_on_its_way: false,
            };
            state.to_send.insert(held.key.clone(), send);
            if !accounts.contains(&held.account) {
                accounts.push(held.account);
            }
        }
        for account in accounts {
            self.send_reminders(account);
        }
    }

    /// Sends what an account's server doesn't know yet. What fails is sent again with the next round, as long as my-mail runs: at worst
    /// another device reminds once more.
    fn send_reminders(&mut self, account: AccountId) {
        let Some(client) = self.client_of(account) else {
            return;
        };
        let to_send = self.ahead.to_send.iter_mut();
        for (key, send) in to_send.filter(|(_, send)| send.account == account) {
            if std::mem::replace(&mut send.is_on_its_way, true) {
                continue;
            }
            let (client, told, key) = (client.clone(), self.ahead.told.clone(), key.clone());
            let (called, until) = (send.called.clone(), send.until);
            tokio::spawn(async move {
                let (named, sent) = match id_of(&client, &called).await {
                    Ok(Some(event)) => {
                        let sent = match until {
                            Some(until) => client.snooze(&event, until).await,
                            None => client.dismiss(&event).await,
                        };
                        (Some(event), sent)
                    }
                    // There is nothing to remind of there.
                    Ok(None) => (None, Ok(false)),
                    Err(error) => (None, Err(error)),
                };
                if let Err(error) = &sent {
                    tracing::debug!(%error, "a reminder was not put off or ended at the server yet");
                }
                let _ = told.send(Told::Taken {
                    account,
                    key,
                    named,
                    until,
                    is_over: sent.is_ok(),
                });
            });
        }
    }

    /// An account's calendars were read once more: what other devices did with the reminders is read with them.
    pub(super) fn after_round(&mut self, account: AccountId) {
        let state = &mut self.ahead;
        let events = &state.events;
        // What is over is no news to any device.
        state
            .to_send
            .retain(|key, _| events.iter().any(|event| event.is(key)));
        self.send_reminders(account);
        let state = &self.ahead;
        let is_open = state
            .reminding
            .is_open_in(account, &state.events, &state.marks);
        if !is_open || state.asking.contains(&account) {
            return;
        }
        let Some(client) = self.client_of(account) else {
            return;
        };
        let open = state.events.iter();
        let open = open.filter(|event| state.reminding.is_open(event, &state.marks));
        let open: Vec<&Coming> = open.collect();
        let farthest = open.iter().map(|event| about(event.time)).max();
        let unnamed: Vec<(Key, Called)> = open
            .into_iter()
            .flat_map(|event| &event.held)
            .filter(|held| {
                held.account == account && held.remote.is_none() && held.reminder.is_some()
            })
            .filter_map(|held| Some((held.key.clone(), called(held)?)))
            .collect();
        self.ahead.asking.insert(account);
        let told = self.ahead.told.clone();
        let now = self.clock.now().wall.unix_millis();
        // What the server doesn't name was dealt with elsewhere: so it is asked of all that is open, however far ahead it is.
        let until = now.saturating_add(i64::from(DAYS_AHEAD) * DAY);
        let until = until.max(farthest.map_or(0, |far| far.saturating_add(2 * DAY)));
        let span = Span {
            // Something can go on for days.
            from: Timestamp::from_unix_millis(now.saturating_sub(DAY)),
            until: Timestamp::from_unix_millis(until),
        };
        tokio::spawn(async move {
            let mut named = Vec::new();
            for (key, called) in unnamed {
                match id_of(&client, &called).await {
                    Ok(Some(id)) => named.push((key, id)),
                    Ok(None) => {}
                    // Nothing is concluded of one without a name.
                    Err(error) => {
                        tracing::debug!(%error, "an occurrence was not looked up at the server");
                    }
                }
            }
            let reminders = client.reminders(span).await;
            let _ = told.send(Told::There {
                account,
                named,
                reminders,
            });
        });
    }

    /// Work beside the hub is over.
    pub(super) async fn told_ahead(&mut self, told: Told) {
        match told {
            Told::There {
                account,
                named,
                reminders,
            } => {
                self.ahead.asking.remove(&account);
                self.ahead.occurrences.extend(named);
                self.ahead.lay_names();
                match reminders {
                    Ok(Some(there)) => self.heard_reminders(account, &there).await,
                    Ok(None) => {}
                    Err(error) => {
                        tracing::debug!(%account, %error, "the reminders of a server were not read");
                    }
                }
            }
            Told::Taken {
                account,
                key,
                named,
                until,
                is_over,
            } => {
                let mut is_another = false;
                if let Some(send) = self.ahead.to_send.get_mut(&key) {
                    send.is_on_its_way = false;
                    is_another = send.until != until;
                    if let Some(id) = &named {
                        send.called = Called::So(id.clone());
                    }
                    if is_over && !is_another {
                        self.ahead.to_send.remove(&key);
                    }
                }
                if let Some(id) = named {
                    self.ahead.occurrences.insert(key, id);
                    self.ahead.lay_names();
                }
                if is_another {
                    // The user did something else with it meanwhile.
                    self.send_reminders(account);
                }
            }
            Told::LinkFailed(key, link) => self.emit(CalendarEvent::LinkFailed { key, link }),
        }
    }

    /// The server says which reminders there are.
    async fn heard_reminders(&mut self, account: AccountId, there: &DueReminders) {
        let here = self.here().await;
        let state = &mut self.ahead;
        // What the server doesn't know yet is not what it says.
        let mut events = state.events.clone();
        for held in events.iter_mut().flat_map(|event| &mut event.held) {
            if state.to_send.contains_key(&held.key) {
                held.remote = None;
            }
        }
        let seen = state.named.entry(account).or_default();
        let changed = state
            .reminding
            .elsewhere(account, there, seen, &events, &state.marks, &here);
        for one in changed {
            self.mark(&one).await;
        }
    }

    /// Opens the link of a meeting. Whoever joins is done with being reminded of it.
    pub(super) async fn join(&mut self, key: &Key, window: ParentWindow) {
        let link = match self.link_of(key).await {
            Ok(link) => link,
            Err(error) => {
                tracing::warn!(%error, "the link of a meeting cannot be read from the database");
                None
            }
        };
        let Some(link) = link else {
            self.emit(CalendarEvent::LinkFailed {
                key: key.clone(),
                link: None,
            });
            return;
        };
        self.remind(key, RemindAct::Done).await;
        let (desktop, told, key) = (self.desktop.clone(), self.ahead.told.clone(), key.clone());
        tokio::spawn(async move {
            let opened: Result<(), BrowserError> = desktop.open_link(link.clone(), window).await;
            if let Err(error) = opened {
                tracing::info!(reason = error.kind(), "a meeting's link was not opened");
                let _ = told.send(Told::LinkFailed(key, Some(LinkText(link))));
            }
        });
    }

    /// The link to join a meeting with, checked again: it has been in the database.
    async fn link_of(&self, key: &Key) -> Result<Option<String>, StoreError> {
        Ok(match key {
            Key::Stored { event, occurrence } => {
                let open = self.store.open_event(*event, *occurrence).await?;
                open.and_then(|open| open.event.online.join_link())
                    .map(|(url, _)| url.into())
            }
            Key::Old(old) => {
                let kept = self.store.agendas().await?;
                let mut kept = kept.into_iter().filter(|one| one.account == old.account);
                let entry = kept.find_map(|one| {
                    let mut entries = one.entries.into_iter();
                    entries.find(|entry| entry.server_id == old.event)
                });
                let link = entry.and_then(|entry| entry.join_link);
                link.and_then(|link| join::stored(&link))
                    .map(|(url, _)| url.into())
            }
            Key::Draft(_) => None,
        })
    }
}

impl Ahead {
    /// Forgets the accounts that left, and reads what is ahead of the others.
    pub(super) fn follow(&mut self, order: &[AccountId]) {
        self.named.retain(|account, _| order.contains(account));
        self.to_send.retain(|_, send| order.contains(&send.account));
        self.asking.retain(|account| order.contains(account));
        self.again = true;
    }

    /// The ids of occurrences are nowhere in the store: they are kept as long as my-mail runs.
    fn lay_names(&mut self) {
        let held = self.events.iter_mut().flat_map(|event| &mut event.held);
        for held in held.filter(|held| held.series.is_some()) {
            held.remote = self.occurrences.get(&held.key).cloned();
        }
    }

    /// What the user did holds, whatever the store says.
    fn lay_marks(&mut self) {
        for event in &self.events {
            for held in &event.held {
                if let Key::Stored {
                    event: id,
                    occurrence,
                } = held.key
                    && let Some(mark) = self.marked.get(&(held.key.clone(), event.time))
                {
                    self.marks.insert((id, occurrence), *mark);
                }
            }
        }
    }

    /// Tells the desktop which reminders are over, and of those that have just begun to ring: of a few each by itself, of the others how many
    /// there are.
    fn tell_desktop(&mut self, rang: &[Ring], here: &Here) {
        let ringing = self.reminding.ringing();
        self.on_desktop.retain(|(number, key)| {
            let is_open = ringing.iter().any(|ring| ring.number == *number);
            if !is_open {
                let _ = self.notes.send(Note::Over(key.clone()));
            }
            is_open
        });
        let before = self.left.len();
        self.left
            .retain(|number| ringing.iter().any(|ring| ring.number == *number));
        let is_less = self.left.len() < before;
        let mut has_more = false;
        let minute_ago = here.now.unix_millis().saturating_sub(MINUTE);
        // The clock can have been put back since.
        self.told_at
            .retain(|at| (minute_ago + 1..=here.now.unix_millis()).contains(&at.unix_millis()));
        // The last of them begins soonest.
        for ring in rang.iter().rev() {
            let Some(event) = self.events.iter().find(|event| ring.is_of(event)) else {
                continue;
            };
            if self.told_at.len() >= TOLD_IN_A_MINUTE {
                self.left.push(ring.number);
                has_more = true;
                continue;
            }
            self.told_at.push(here.now);
            self.on_desktop.push((ring.number, ring.key.clone()));
            let ringing = ahead::ringing(event, here);
            let _ = self.notes.send(Note::Rings(Box::new(ringing)));
        }
        let left = self.left.len();
        if has_more || (is_less && left == 0) {
            let _ = self.notes.send(Note::More(left));
        } else if is_less {
            let _ = self.notes.send(Note::Fewer(left));
        }
    }
}

/// About when something begins, in milliseconds: whole days by no zone in particular.
fn about(time: OccurrenceTime) -> i64 {
    match time {
        OccurrenceTime::Timed(start, _) => start.unix_millis(),
        OccurrenceTime::AllDay(first, _) => i64::from(first.epoch_days()) * DAY,
    }
}

/// What a reminder goes by at the server of one of the event's places; `None` where that has nothing to do with it.
fn called(held: &Held) -> Option<Called> {
    if let Some(remote) = &held.remote {
        return Some(Called::So(remote.clone()));
    }
    let Key::Stored {
        occurrence: Some(key),
        ..
    } = held.key
    else {
        return None;
    };
    let (calendar, series) = held.series.clone()?;
    Some(Called::In {
        calendar,
        series,
        key,
    })
}

async fn id_of<M: Mailbox>(
    client: &Client<M>,
    called: &Called,
) -> Result<Option<RemoteId>, CalendarError> {
    match called {
        Called::So(id) => Ok(Some(id.clone())),
        Called::In {
            calendar,
            series,
            key,
        } => client.occurrence_id(calendar, series, *key).await,
    }
}

/// The same reminder, but for when it would come again: that goes on with every moment, and is only worth telling with the minute.
fn is_same(one: Option<&Reminder>, other: Option<&Reminder>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => {
            let minutes = |reminder: &Reminder| {
                let all = reminder.snoozes.iter();
                all.map(|snooze| (snooze.by, snooze.until.unix_millis().div_euclid(MINUTE)))
                    .collect::<Vec<_>>()
            };
            minutes(one) == minutes(other)
                && Reminder {
                    snoozes: Vec::new(),
                    ..one.clone()
                } == Reminder {
                    snoozes: Vec::new(),
                    ..other.clone()
                }
        }
        (None, None) => true,
        _ => false,
    }
}
