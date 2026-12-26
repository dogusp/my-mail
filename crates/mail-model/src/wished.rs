//! What an event is to look like while a change to it waits: a wish laid over its record, a new event before any server knows
//! it, and what has to be counted out again for the calendar's views. It is only shown; a server's word takes its place.
//!
//! And the new names that waiting calls get, once the server has given an item its id.

use crate::{
    AccountId, Answer, AttendeeKind, CalendarCall, CalendarWork, Changeable, ClaimedAddress, Clock,
    ContactCall, ContactWork, Day, DisplayName, EventCall, EventDraft, EventKind, EventRecord,
    EventSeen, EventTime, EventWish, EventWork, GroupKey, Invited, Invitee, LocalTime, Mailbox,
    Member, MoveCall, NewItemKey, OccurrenceKey, Online, PlaceName, Privacy, Reminder, ReminderAt,
    Reminders, RemoteId, RepeatRule, Repeats, Reply, ShowAs, StoredEvent, Subject, Timestamp,
};

/// What has to be counted out for the calendar's views, as no days and moments are known of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Counting {
    /// It takes place once, on clocks whose zone has to be looked up.
    Once(EventTime),
    /// Something no server has yet.
    New {
        /// When it is, or its first occurrence.
        time: EventTime,
        /// How it repeats.
        rule: Option<RepeatRule>,
        /// What waits to be done with it after it was made, in order.
        waiting: Vec<WaitingWork>,
    },
    /// A series of a server.
    Series {
        /// As the server has it.
        event: Box<StoredEvent>,
        /// What waits to be done with it and touches when it takes place, in order.
        waiting: Vec<WaitingWork>,
    },
}

/// One of the things that wait to be done with a series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingWork {
    /// What.
    pub work: EventWork,
    /// Of an [`EventWork::Cut`]: what is counted is the new series it begins, and what comes after it is about that one.
    /// Otherwise the old one.
    pub is_followed: bool,
}

const DAY: i64 = 86_400_000;

/// The moments of a time that is said on the clock of UTC.
fn moments(time: &EventTime) -> Option<(Timestamp, Timestamp)> {
    match time {
        EventTime::Timed {
            start: (start, Clock::Utc),
            end: (end, Clock::Utc),
        } => Some((start.as_utc(), end.as_utc())),
        EventTime::Timed { .. } | EventTime::AllDay { .. } => None,
    }
}

fn invited(invitee: &Invitee, before: &[Invited]) -> Invited {
    let address = ClaimedAddress::new(invitee.address.as_str());
    let known = before
        .iter()
        .find(|one| one.who.address.key() == address.key());
    known.cloned().map_or_else(
        || Invited {
            who: Mailbox {
                name: DisplayName::new(&invitee.name),
                address,
            },
            kind: invitee.kind,
            answer: Answer::None,
            note: String::new(),
            proposes: None,
        },
        |known| Invited {
            kind: invitee.kind,
            ..known
        },
    )
}

/// The reminders with another one on the screen, in the place of the one that is shown.
fn reminded(now: &Reminders, usual: &[Reminder], wished: Option<u32>) -> Reminders {
    let mut own = now.all(usual).to_vec();
    match wished {
        None => own.retain(|one| one.by_mail),
        Some(minutes) => {
            let at = ReminderAt::BeforeStart(i32::try_from(minutes).unwrap_or(i32::MAX));
            let shown = now
                .shown(usual)
                .and_then(|shown| i32::try_from(shown).ok())
                .map(ReminderAt::BeforeStart);
            let place = own
                .iter()
                .position(|one| !one.by_mail && Some(one.at) == shown);
            let new = Reminder { at, by_mail: false };
            match place.and_then(|place| own.get_mut(place)) {
                Some(place) => *place = new,
                None => own.push(new),
            }
        }
    }
    Reminders::Own(own)
}

/// Where a meeting of a series that differs from it still says what the series said. Whatever it says there it has from the series.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a field of its own")]
pub struct StillSays {
    /// The title.
    pub title: bool,
    /// The words about it.
    pub description: bool,
    /// Where it is.
    pub place: bool,
    /// How the time is shown.
    pub show_as: bool,
    /// Who sees what it is.
    pub privacy: bool,
    /// The categories.
    pub categories: bool,
    /// When it comes up on the screen.
    pub reminder: bool,
    /// The link to join.
    pub online: bool,
}

impl EventWish {
    /// What of a wish for a whole series is a wish for a meeting of it that differs, where a server keeps everything of such a meeting apart
    /// (a file does): **what the meeting has of its own stays**. Its time and its files are its own, and of the people only the difference goes
    /// in, which [`carried_kind`] says of each.
    #[must_use]
    pub fn carried(&self, still: StillSays) -> Self {
        Self {
            title: self.title.clone().filter(|_| still.title),
            description: self.description.clone().filter(|_| still.description),
            place: self.place.clone().filter(|_| still.place),
            show_as: self.show_as.filter(|_| still.show_as),
            privacy: self.privacy.filter(|_| still.privacy),
            categories: self.categories.clone().filter(|_| still.categories),
            reminder: self.reminder.filter(|_| still.reminder),
            // That there is a link is no wish for one: this meeting has none, or its own.
            online: self.online.filter(|online| !online && still.online),
            ..Self::default()
        }
    }
}

/// As what somebody is invited to a meeting that differs, once the people of its series are others: `was` and `will` are what they are in the
/// series before and after, `is` what they are in the meeting. `None`: not at all. Whoever was invited to the series and not to this meeting
/// stays out of it, and whoever is only invited to this one stays.
#[must_use]
pub fn carried_kind(
    was: Option<AttendeeKind>,
    is: Option<AttendeeKind>,
    will: Option<AttendeeKind>,
) -> Option<AttendeeKind> {
    match (was, is) {
        (None, Some(is)) => Some(is),
        (None, None) => will,
        (Some(_), None) => None,
        (Some(was), Some(is)) => will.map(|will| if was == is { will } else { is }),
    }
}

impl EventRecord {
    /// This meeting of a series, which differs from it, as it will be when `wish` is granted for the series, which was `before` until then. By
    /// the same rule as it is written ([`EventWish::carried`], [`carried_kind`]).
    #[must_use]
    pub fn with_series_wish(&self, before: &Self, wish: &EventWish, usual: &[Reminder]) -> Self {
        let on_screen = |event: &Self| -> Vec<Reminder> {
            let all = event.reminders.all(usual).iter();
            all.filter(|one| !one.by_mail).copied().collect()
        };
        let still = StillSays {
            title: self.title == before.title,
            // Words nobody read are not known to be the same.
            description: self.description.is_some() && self.description == before.description,
            place: self.place == before.place,
            show_as: self.show_as == before.show_as,
            privacy: self.privacy == before.privacy,
            categories: self.categories == before.categories,
            reminder: on_screen(self) == on_screen(before),
            online: self.online == before.online,
        };
        let mut event = self.with(&wish.carried(still), usual);
        let Some(people) = &wish.people else {
            return event;
        };
        let holder = self.organizer.as_ref().map(|who| who.address.key());
        let kind_in = |all: &[Invited], key: &str| {
            let mut all = all.iter();
            all.find(|one| one.who.address.key() == key)
                .map(|one| one.kind)
        };
        let wished: Vec<_> = people
            .iter()
            .map(|who| (ClaimedAddress::new(who.address.as_str()).key(), who))
            .collect();
        let mut now = Vec::new();
        for person in &self.people {
            let key = person.who.address.key();
            let will = wished.iter().find(|(one, _)| *one == key);
            let kind = if holder.as_ref() == Some(&key) {
                Some(person.kind)
            } else {
                let was = kind_in(&before.people, &key);
                carried_kind(was, Some(person.kind), will.map(|(_, who)| who.kind))
            };
            now.extend(kind.map(|kind| Invited {
                kind,
                ..person.clone()
            }));
        }
        for (key, who) in &wished {
            let is_there = holder.as_ref() == Some(key) || kind_in(&self.people, key).is_some();
            let was = kind_in(&before.people, key);
            if !is_there
                && carried_kind(was, None, Some(who.kind)).is_some()
                && kind_in(&now, key).is_none()
            {
                now.push(invited(who, &[]));
            }
        }
        event.people = now;
        event
    }

    /// This event as it will be when `wish` is granted, to be shown until the server has said so. `usual` are the usual
    /// reminders of its calendar. Its moments are only known where they need no zone.
    #[must_use]
    pub fn with(&self, wish: &EventWish, usual: &[Reminder]) -> Self {
        let mut event = self.clone();
        if let Some(title) = &wish.title {
            event.title = Subject::new(title);
        }
        if let Some(description) = &wish.description {
            event.description = Some(description.clone());
        }
        if let Some(place) = &wish.place {
            event.place = PlaceName::new(place);
        }
        if let Some(time) = &wish.time
            && *time != event.time
        {
            event.time = time.clone();
            event.moments = moments(time);
            event.zone_is_guessed = false;
        }
        if let Some(repeats) = wish.repeats
            && !matches!(event.kind, EventKind::Occurrence { .. })
        {
            event.kind = repeats.map_or(EventKind::Single, |rule| {
                EventKind::Series(Repeats::By(rule))
            });
        }
        if let Some(people) = &wish.people {
            // Who holds it stays in the list, where the server has them there.
            let holder = event.organizer.as_ref().map(|who| who.address.key());
            let mut all: Vec<_> = event
                .people
                .iter()
                .filter(|one| Some(one.who.address.key()) == holder)
                .cloned()
                .collect();
            all.extend(
                people
                    .iter()
                    .filter(|one| Some(ClaimedAddress::new(one.address.as_str()).key()) != holder)
                    .map(|one| invited(one, &event.people)),
            );
            event.people = all;
        }
        event.show_as = wish.show_as.unwrap_or(event.show_as);
        event.privacy = wish.privacy.unwrap_or(event.privacy);
        if let Some(categories) = &wish.categories {
            event.categories.clone_from(categories);
        }
        if let Some(reminder) = wish.reminder {
            event.reminders = reminded(&event.reminders, usual, reminder);
        }
        match wish.online {
            Some(false) => event.online = Online::No,
            Some(true) if event.online == Online::No => event.online = Online::Pending,
            _ => {}
        }
        // Whether any is left when some go is only known at the server.
        event.has_files |= wish.files.as_ref().is_some_and(|wish| !wish.add.is_empty());
        event
    }

    /// This event once the user's answer has arrived.
    #[must_use]
    pub fn answered(&self, reply: &Reply) -> Self {
        Self {
            answer: Some(reply.answer),
            ..self.clone()
        }
    }

    /// One occurrence of this series, as it is until something is changed in it. Its time is as far from the series' as its name
    /// is, in days on the same clock.
    #[must_use]
    pub fn occurrence(&self, key: OccurrenceKey) -> Self {
        let first = match (&self.time, key) {
            (_, OccurrenceKey::Day(day)) => Some((day, self.time.first_day())),
            (EventTime::Timed { start, .. }, OccurrenceKey::Floating(at)) => {
                Some((at.day(), start.0.day()))
            }
            _ => None,
        };
        let days = match (first, key, self.moments) {
            (Some((there, first)), ..) => {
                Some(i64::from(there.epoch_days()) - i64::from(first.epoch_days()))
            }
            // An hour more or less, when the clocks changed in between, is no other day.
            (None, OccurrenceKey::Utc(at), Some((start, _))) => {
                let apart = at
                    .as_utc()
                    .unix_millis()
                    .saturating_sub(start.unix_millis());
                Some(apart.saturating_add(DAY / 2).div_euclid(DAY))
            }
            _ => None,
        };
        let moments = match (key, self.moments) {
            (OccurrenceKey::Utc(at), Some((start, end))) => {
                let from = at.as_utc();
                let length = end.unix_millis().saturating_sub(start.unix_millis());
                let until = from.unix_millis().saturating_add(length);
                Some((from, Timestamp::from_unix_millis(until)))
            }
            _ => None,
        };
        let time = days.and_then(|days| self.time.moved(days));
        let on_utc = || {
            let (from, until) = moments?;
            let on = |at| Some((LocalTime::in_utc(at)?, Clock::Utc));
            Some(EventTime::Timed {
                start: on(from)?,
                end: on(until)?,
            })
        };
        Self {
            kind: EventKind::Occurrence {
                series: self.id.clone(),
                key,
                differs: true,
            },
            time: time.or_else(on_utc).unwrap_or_else(|| self.time.clone()),
            moments,
            ..self.clone()
        }
    }

    /// A new event under a name of ours, as it is shown until the server has given it its own.
    #[must_use]
    pub fn of_draft(id: RemoteId, draft: &EventDraft, usual: &[Reminder]) -> Self {
        let empty = Self {
            id,
            version: None,
            uid: String::new(),
            kind: EventKind::Single,
            title: Subject::new(""),
            // It has none, which is known.
            description: Some(crate::Description::Plain(String::new())),
            place: PlaceName::default(),
            time: draft.time.clone(),
            moments: moments(&draft.time),
            zone_is_guessed: false,
            organizer: None,
            is_own: true,
            people: Vec::new(),
            unread_people: 0,
            answer: None,
            wants_answer: false,
            takes_proposals: false,
            show_as: ShowAs::Busy,
            privacy: Privacy::Normal,
            categories: Vec::new(),
            reminders: Reminders::Usual,
            online: Online::No,
            has_files: false,
            is_cancelled: false,
            is_tentative: false,
            changeable: Changeable::All,
        };
        let says = EventWish {
            time: None,
            ..draft.says.clone()
        };
        empty.with(&says, usual)
    }
}

impl NewItemKey {
    /// What an item is called on this computer until its server has given it an id. No id of a server is like it.
    #[must_use]
    pub fn as_id(&self) -> Option<RemoteId> {
        format!("new:{}", self.id()).parse().ok()
    }
}

fn change(id: &mut RemoteId, from: &RemoteId, to: &RemoteId) {
    if id == from {
        id.clone_from(to);
    }
}

fn seen_mut(work: &mut EventWork) -> Option<&mut EventSeen> {
    match work {
        EventWork::Create { .. } => None,
        EventWork::Take { seen, .. } => seen.as_mut(),
        EventWork::Change { seen, .. }
        | EventWork::Answer { seen, .. }
        | EventWork::Delete { seen, .. }
        | EventWork::Cut { seen, .. }
        | EventWork::End { seen } => Some(seen),
    }
}

impl EventCall {
    /// The same with another id wherever it says `from`, for a calendar or an event that has its id from the server now.
    /// **Only for a call that was never made**: after that it is another one.
    #[must_use]
    pub fn renamed(&self, from: &RemoteId, to: &RemoteId) -> Self {
        let mut call = self.clone();
        change(&mut call.calendar, from, to);
        if let Some(seen) = seen_mut(&mut call.work) {
            change(&mut seen.id, from, to);
        }
        call
    }

    /// The same cut, whose new series is made under another key. `None` for everything else. **Only when what was made under the old one is
    /// certainly deleted again**: otherwise the series would be there twice.
    #[must_use]
    pub fn cut_under(&self, new: NewItemKey) -> Option<Self> {
        let mut call = self.clone();
        let EventWork::Cut { key, .. } = &mut call.work else {
            return None;
        };
        *key = new;
        Some(call)
    }

    /// The same for an event that is in another calendar by now. **Only for a call that was never made.**
    #[must_use]
    pub fn in_calendar(&self, calendar: &RemoteId) -> Self {
        Self {
            calendar: calendar.clone(),
            ..self.clone()
        }
    }

    /// The same about an occurrence of this series, by what it is called now: when a series was moved, its server has other names
    /// for all of them, and other ids where they had their own. The kept text that goes with it is that of the series then.
    /// **Only for a call that was never made.**
    #[must_use]
    pub fn at_occurrence(&self, series: &RemoteId, key: OccurrenceKey) -> Self {
        let mut call = self.clone();
        if let Some(seen) = seen_mut(&mut call.work) {
            seen.id.clone_from(series);
            seen.occurrence = Some(key);
        }
        call
    }
}

impl EventTime {
    /// The day it begins on, on its own clock.
    #[must_use]
    pub const fn first_day(&self) -> Day {
        match self {
            Self::Timed { start, .. } => start.0.day(),
            Self::AllDay { first, .. } => *first,
        }
    }

    /// The same so many days later, or earlier. `None` beyond the days there are.
    #[must_use]
    pub fn moved(&self, days: i64) -> Option<Self> {
        let day = |day: Day| Day::from_epoch_days(i64::from(day.epoch_days()).checked_add(days)?);
        let clock = |(at, clock): &(LocalTime, Clock)| Some((at.on(day(at.day())?), clock.clone()));
        Some(match self {
            Self::Timed { start, end } => Self::Timed {
                start: clock(start)?,
                end: clock(end)?,
            },
            Self::AllDay { first, until } => Self::AllDay {
                first: day(*first)?,
                until: day(*until)?,
            },
        })
    }
}

impl MoveCall {
    /// As [`EventCall::renamed`].
    #[must_use]
    pub fn renamed(&self, from: &RemoteId, to: &RemoteId) -> Self {
        let mut call = self.clone();
        change(&mut call.from, from, to);
        change(&mut call.event, from, to);
        change(&mut call.to, from, to);
        call
    }

    /// The same for an event that is in the calendar `from` of the account `now` by now, and was in one of `was` when this was wished.
    /// `None` when it is where it was to go. **Only for a call that was never made.**
    #[must_use]
    pub fn starting_from(&self, from: &RemoteId, was: AccountId, now: AccountId) -> Option<Self> {
        let there = self.account.unwrap_or(was);
        if there == now && self.to == *from {
            return None;
        }
        Some(Self {
            from: from.clone(),
            account: (there != now).then_some(there),
            // Within one account there is one answer.
            called_off: self.called_off.filter(|_| there != now),
            ..self.clone()
        })
    }
}

impl CalendarCall {
    /// As [`EventCall::renamed`].
    #[must_use]
    pub fn renamed(&self, from: &RemoteId, to: &RemoteId) -> Self {
        let mut call = self.clone();
        match &mut call.work {
            CalendarWork::Create { .. } => {}
            CalendarWork::Change { calendar, .. } | CalendarWork::Delete { calendar } => {
                change(calendar, from, to);
            }
        }
        call
    }
}

fn members_mut(work: &mut ContactWork) -> Vec<&mut Vec<Member>> {
    match work {
        ContactWork::CreateGroup { members, .. }
        | ContactWork::RenameGroup { members, .. }
        | ContactWork::DeleteGroup { members, .. } => vec![members],
        ContactWork::ChangeMembers { join, leave, .. } => vec![join, leave],
        ContactWork::Create { .. }
        | ContactWork::Change { .. }
        | ContactWork::Delete { .. }
        | ContactWork::Favourite { .. } => Vec::new(),
    }
}

fn groups_mut(work: &mut ContactWork) -> &mut [GroupKey] {
    match work {
        ContactWork::Create { groups, .. } => groups,
        ContactWork::RenameGroup { group, .. }
        | ContactWork::DeleteGroup { group, .. }
        | ContactWork::ChangeMembers { group, .. } => std::slice::from_mut(group),
        ContactWork::Change { .. }
        | ContactWork::Delete { .. }
        | ContactWork::Favourite { .. }
        | ContactWork::CreateGroup { .. } => &mut [],
    }
}

/// **All of these are only for a call that was never made**: after that it is another one.
impl ContactCall {
    /// What it makes is made under this key; `None` when it makes nothing.
    #[must_use]
    pub const fn key(&self) -> Option<&NewItemKey> {
        match &self.work {
            ContactWork::Create { key, .. } | ContactWork::CreateGroup { key, .. } => Some(key),
            _ => None,
        }
    }

    /// The same about a contact that has another id now, and is known to groups by `uid`.
    #[must_use]
    pub fn renamed(&self, from: &RemoteId, to: &RemoteId, uid: Option<&str>) -> Self {
        let mut call = self.clone();
        match &mut call.work {
            ContactWork::Change { id, .. }
            | ContactWork::Delete { id }
            | ContactWork::Favourite { id, .. } => change(id, from, to),
            _ => {}
        }
        for member in members_mut(&mut call.work).into_iter().flatten() {
            if member.id == *from {
                member.id.clone_from(to);
                member.uid = uid.map(str::to_owned);
            }
        }
        call
    }

    /// The same with a contact that is in another address book now.
    #[must_use]
    pub fn in_place(&self, contact: &RemoteId, place: &RemoteId) -> Self {
        let mut call = self.clone();
        let is_about_it = match &call.work {
            ContactWork::Change { id, .. }
            | ContactWork::Delete { id }
            | ContactWork::Favourite { id, .. } => id == contact,
            _ => false,
        };
        if is_about_it {
            call.place.clone_from(place);
        }
        for member in members_mut(&mut call.work).into_iter().flatten() {
            if member.id == *contact {
                member.place.clone_from(place);
            }
        }
        call
    }

    /// The same about a group that is another one now: a name changed, or a new one has its id.
    #[must_use]
    pub fn regrouped(&self, from: &GroupKey, to: &GroupKey) -> Self {
        let mut call = self.clone();
        for group in groups_mut(&mut call.work) {
            if group == from {
                group.clone_from(to);
            }
        }
        call
    }

    /// The same without somebody who was never made, for a change of a group. `None` when nothing of it is left.
    #[must_use]
    pub fn without(&self, contact: &RemoteId) -> Option<Self> {
        let mut call = self.clone();
        let mut lists = members_mut(&mut call.work);
        for list in &mut lists {
            list.retain(|member| member.id != *contact);
        }
        let is_nothing = lists.iter().all(|list| list.is_empty());
        let had_them_only = matches!(&call.work, ContactWork::ChangeMembers { .. });
        let is_about_it = match &call.work {
            ContactWork::Change { id, .. }
            | ContactWork::Delete { id }
            | ContactWork::Favourite { id, .. } => id == contact,
            _ => false,
        };
        let is_left = !(is_about_it || had_them_only && is_nothing);
        is_left.then_some(call)
    }

    /// The same without a group that was never made. `None` when it is about that group alone.
    #[must_use]
    pub fn without_group(&self, group: &GroupKey) -> Option<Self> {
        let mut call = self.clone();
        if let ContactWork::Create { groups, .. } = &mut call.work {
            groups.retain(|one| one != group);
            return Some(call);
        }
        (!groups_mut(&mut call.work).contains(group)).then_some(call)
    }
}

impl AttendeeKind {
    /// Whether it is somebody, and no room.
    #[must_use]
    pub const fn is_person(self) -> bool {
        !matches!(self, Self::Resource)
    }
}

impl EventWork {
    /// Whether it touches when an event takes place.
    #[must_use]
    pub fn moves(&self) -> bool {
        match self {
            Self::Change { wish, .. } => wish.time.is_some() || wish.repeats.is_some(),
            Self::Cut { .. } | Self::End { .. } => true,
            // A change by mail can, and until the server has it nothing of that is shown.
            Self::Create { .. } | Self::Answer { .. } | Self::Delete { .. } | Self::Take { .. } => {
                false
            }
        }
    }

    /// Before which occurrence it ends a series.
    #[must_use]
    pub const fn ends_before(&self) -> Option<OccurrenceKey> {
        match self {
            Self::Cut { seen, .. } | Self::End { seen } => seen.occurrence,
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "wished_tests.rs"]
mod tests;
