//! When the people of the forms are free, and the places used before: what is asked for, and what is told of it.
//!
//! **Asked is only for a form that is open and has people**, and only where the account can ask. What was heard is kept as long as a form is
//! open, and asked for again after a while. One question for each account is on its way at a time: whoever is added meanwhile is in the next one.
//! A server that doesn't answer says nothing of anybody: they are "not known", and never free.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{
    AccountId, Answer, Day, EmailAddress, Invitee, OccurrenceTime, Timestamp, address_key,
};
use my_mail_provider::calendar::{BusyTime, PersonsTime, Span};
use my_mail_store::{StoreError, ViewSpan};

use super::super::days::{WorkHours, WorkWeek};
use super::super::form::moments;
use super::super::free::{
    FreeTimes, PersonsTimes, Taken, of_answer, of_row, of_server, suggestions,
};
use super::super::view::{CalendarEvent, Key};
use super::{Answered, Clock, Desktop, Here, Hub, Mailbox};

/// The days that are asked for: some before the one the event is on, for "Previous day", and those in which a time is suggested.
const BEFORE: i32 = 3;
const AFTER: i32 = 14;
/// What was heard is asked for again after this long, and sooner when nothing was heard.
const FRESH: i64 = 5 * 60_000;
const NOT_HEARD: i64 = 60_000;
/// So many people are asked for at once, which is what a provider takes.
const AT_ONCE: usize = 200;

/// What was heard of somebody.
struct Known {
    span: Span,
    /// `None`: nothing is known.
    busy: Option<Vec<BusyTime>>,
    asked_at: Timestamp,
    /// Nobody answered at all.
    is_unheard: bool,
}

impl Known {
    fn covers(&self, span: Span) -> bool {
        self.span.from <= span.from && span.until <= self.span.until
    }

    fn is_fresh(&self, now: Timestamp) -> bool {
        let age = now
            .unix_millis()
            .saturating_sub(self.asked_at.unix_millis())
            .abs();
        age < if self.is_unheard { NOT_HEARD } else { FRESH }
    }
}

/// The time of the user's own that was read for a form.
struct Own {
    span: Span,
    /// The event that is written to, which is not in it.
    key: Option<Key>,
    taken: Option<Vec<Taken>>,
}

/// The length of the event, the half hour it was when times were suggested for it, and the user's week and hours.
type Basis = (i64, i64, WorkWeek, WorkHours);

/// What is found out for one form.
#[derive(Default)]
struct Finding {
    /// The day the event was on, and the first one a time is suggested on: that stays while the event moves between them.
    is_on: Option<Day>,
    first: Option<Day>,
    own: Option<Own>,
    /// What the suggestions were worked out for, beside the people and the days.
    suggested_for: Option<Basis>,
    told: Option<FreeTimes>,
    /// The account whose places were told.
    places_of: Option<AccountId>,
}

/// An answer, or none.
pub(super) struct Heard {
    account: AccountId,
    asked: Vec<EmailAddress>,
    span: Span,
    at: Timestamp,
    found: Option<Vec<PersonsTime>>,
}

/// All of it.
#[derive(Default)]
pub(super) struct Free {
    forms: BTreeMap<u64, Finding>,
    known: BTreeMap<(AccountId, String), Known>,
    asking: BTreeSet<AccountId>,
    /// Something in the user's calendars is different.
    pub(super) reads_again: bool,
}

impl Free {
    /// The user looks at another day. Those that are known stay when it is one of them.
    pub(super) fn look_at(&mut self, form: u64, day: Day) {
        if let Some(finding) = self.forms.get_mut(&form)
            && finding.first.is_none_or(|first| !is_in(first, day))
        {
            finding.first = Some(day);
        }
    }

    /// An answer came, or none.
    pub(super) fn hears(&mut self, heard: Heard) {
        self.asking.remove(&heard.account);
        let is_unheard = heard.found.is_none();
        let mut found = heard.found.unwrap_or_default().into_iter();
        for who in heard.asked {
            let busy = found.next().and_then(|one| one.busy);
            let known = Known {
                span: heard.span,
                busy,
                asked_at: heard.at,
                is_unheard,
            };
            let key = (heard.account, address_key(who.as_str()));
            // What was known a moment ago is better than nothing.
            let is_kept = is_unheard
                && self
                    .known
                    .get(&key)
                    .is_some_and(|old| old.busy.is_some() && old.covers(heard.span));
            if is_kept {
                if let Some(old) = self.known.get_mut(&key) {
                    old.asked_at = heard.at;
                }
            } else {
                self.known.insert(key, known);
            }
        }
    }

    fn of(&self, account: AccountId, who: &EmailAddress, span: Span) -> Option<&Known> {
        let known = self.known.get(&(account, address_key(who.as_str())))?;
        known.covers(span).then_some(known)
    }
}

fn is_in(first: Day, day: Day) -> bool {
    first.plus(-BEFORE) <= day && day < first.plus(AFTER)
}

/// What a form is about, for the free times.
struct About {
    account: AccountId,
    key: Option<Key>,
    /// The day it begins on.
    day: Day,
    /// How long it is, in millis; nothing for whole days.
    length: i64,
    people: Vec<Invitee>,
    /// When it is as the server has it, and what everybody in it said to it: they can be busy with it then.
    before: Option<Before>,
}

/// From when until when, and what everybody said to it.
type Before = ((Timestamp, Timestamp), Vec<(EmailAddress, Answer)>);

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    /// Follows what the forms are about, asks for what is not known, and tells what is not as it was told last.
    pub(super) async fn look_at_free_times(&mut self, here: &Here) {
        let open = &self.forms.open;
        self.free.forms.retain(|form, _| open.contains_key(form));
        if open.is_empty() {
            self.free.known.clear();
            return;
        }
        if std::mem::take(&mut self.free.reads_again) {
            for finding in self.free.forms.values_mut() {
                finding.own = None;
            }
        }
        let forms: Vec<u64> = open.keys().copied().collect();
        for form in forms {
            if let Err(error) = self.look_at_times_of(form, here).await {
                tracing::warn!(%error, "the days of an event that is written cannot be read");
            }
        }
    }

    fn about(&self, form: u64, here: &Here) -> Option<About> {
        let form = self.forms.open.get(&form)?;
        let writing = &form.writing;
        let wall = &here.wall;
        let (day, length) = match moments(&writing.now.time, wall) {
            OccurrenceTime::Timed(from, until) => (
                wall.day_of(from),
                until.unix_millis().saturating_sub(from.unix_millis()),
            ),
            // A whole day is at no time of it.
            OccurrenceTime::AllDay(first, _) => (first, 0),
        };
        let at_server = form.at_server.as_ref();
        let before = at_server.and_then(|(time, answers)| match moments(time, wall) {
            OccurrenceTime::Timed(from, until) => Some(((from, until), answers.clone())),
            OccurrenceTime::AllDay(..) => None,
        });
        Some(About {
            account: form.account,
            key: form.key(),
            day,
            length,
            people: writing.now.people.clone(),
            before,
        })
    }

    async fn look_at_times_of(&mut self, form: u64, here: &Here) -> Result<(), StoreError> {
        let Some(about) = self.about(form, here) else {
            return Ok(());
        };
        let finding = self.free.forms.entry(form).or_default();
        if finding.is_on != Some(about.day) {
            finding.is_on = Some(about.day);
            if finding.first.is_none_or(|first| !is_in(first, about.day)) {
                finding.first = Some(about.day);
            }
        }
        let first = finding.first.unwrap_or(about.day);
        let (begins, ends) = (first.plus(-BEFORE), first.plus(AFTER));
        let span = Span {
            from: here.wall.start_of(begins),
            until: here.wall.start_of(ends),
        };
        let has_places = finding.places_of == Some(about.account);
        let has_own = finding
            .own
            .as_ref()
            .is_some_and(|own| own.span == span && own.key == about.key);
        if !has_places {
            let places = self.store.used_places(about.account).await?;
            if let Some(finding) = self.free.forms.get_mut(&form) {
                finding.places_of = Some(about.account);
            }
            self.emit(CalendarEvent::Places { form, places });
        }
        if !has_own {
            let taken = self.own_time(span, (begins, ends), &about, here).await?;
            if let Some(finding) = self.free.forms.get_mut(&form) {
                finding.own = Some(Own {
                    span,
                    key: about.key.clone(),
                    taken,
                });
                finding.suggested_for = None;
            }
        }
        self.ask_who_is_free(&about, span, here.now);
        self.tell_free_times(form, &about, span, (first, begins, ends), here);
        Ok(())
    }

    /// When the user is not free, without the event itself; `None` where not all of their calendars are here.
    async fn own_time(
        &self,
        span: Span,
        (first, end): (Day, Day),
        about: &About,
        here: &Here,
    ) -> Result<Option<Vec<Taken>>, StoreError> {
        let view = self.store.calendar_view(ViewSpan {
            from: span.from,
            until: span.until,
            first,
            end,
        });
        let view = view.await?;
        let is_here = view.not_here.is_empty() && view.from_agenda.is_empty() && !view.is_cut_off;
        let others = view.rows.iter().filter(|row| {
            let own = Key::Stored {
                event: row.event,
                occurrence: row.key,
            };
            about.key.as_ref() != Some(&own)
        });
        let mut taken: Vec<Taken> = others.filter_map(|row| of_row(row, here)).collect();
        taken.sort_by_key(|one| (one.from, one.until));
        Ok(is_here.then_some(taken))
    }

    fn can_ask(&self, account: AccountId) -> Option<bool> {
        let can = self.abilities.get(&account)?.as_ref()?;
        Some(can.free_busy)
    }

    /// Asks for whoever is not known for these days, or was asked for long ago.
    fn ask_who_is_free(&mut self, about: &About, span: Span, now: Timestamp) {
        let account = about.account;
        if self.can_ask(account) != Some(true) || self.free.asking.contains(&account) {
            return;
        }
        let is_wanted = |who: &EmailAddress| {
            let known = self.free.of(account, who, span);
            !known.is_some_and(|known| known.is_fresh(now))
        };
        let people = about.people.iter().map(|one| &one.address);
        let asked: Vec<EmailAddress> = people
            .filter(|who| is_wanted(who))
            .take(AT_ONCE)
            .cloned()
            .collect();
        if asked.is_empty() {
            return;
        }
        let Some(client) = self.client_of(account) else {
            return;
        };
        self.free.asking.insert(account);
        let answers = self.answers.clone();
        tokio::spawn(async move {
            let found = match client.busy(&asked, span).await {
                Ok(found) => Some(found),
                Err(error) => {
                    tracing::debug!(%error, "nobody says when others are free");
                    None
                }
            };
            let _ = answers.send(Answered::Free(Heard {
                account,
                asked,
                span,
                at: now,
                found,
            }));
        });
    }

    fn tell_free_times(
        &mut self,
        form: u64,
        about: &About,
        span: Span,
        (first, begins, ends): (Day, Day, Day),
        here: &Here,
    ) {
        let can_ask = self.can_ask(about.account);
        let known = |who: &EmailAddress| self.free.of(about.account, who, span);
        let asked = about.people.iter().filter(|_| can_ask != Some(false));
        let people: Vec<PersonsTimes> = asked
            .map(|one| {
                let itself = about.before.as_ref().and_then(|(time, answers)| {
                    let own = answers.iter().find(|(who, _)| *who == one.address);
                    of_answer(own?.1, *time)
                });
                let busy = known(&one.address).and_then(|known| known.busy.as_ref());
                PersonsTimes {
                    who: one.address.clone(),
                    name: one.name.clone(),
                    kind: one.kind,
                    taken: busy.map(|busy| of_server(busy, itself)),
                }
            })
            .collect();
        // Who is signed out can't be asked, and nobody waits for that.
        let is_asking = self.free.asking.contains(&about.account)
            && about.people.iter().any(|one| known(&one.address).is_none());
        let Some(finding) = self.free.forms.get_mut(&form) else {
            return;
        };
        let mine = finding.own.as_ref().and_then(|own| own.taken.clone());
        let half_hour = here.now.unix_millis().div_euclid(30 * 60_000);
        let told = finding.told.as_ref();
        let basis = (about.length, half_hour, here.week, here.work);
        let is_same = finding.suggested_for == Some(basis)
            && told.is_some_and(|told| {
                told.people == people && told.is_asking == is_asking && told.end == ends
            });
        let suggestions = match told {
            Some(told) if is_same => told.suggestions.clone(),
            // Somebody more may change all of it in a moment.
            _ if is_asking => Vec::new(),
            _ => {
                let days: Vec<Day> = (0..AFTER).map(|ahead| first.plus(ahead)).collect();
                suggestions(&days, about.length, mine.as_deref(), &people, here)
            }
        };
        finding.suggested_for = Some(basis);
        let times = FreeTimes {
            can_ask,
            is_asking,
            first: begins,
            end: ends,
            mine,
            people,
            suggestions,
            work: here.work,
        };
        if finding.told.as_ref() != Some(&times) {
            finding.told = Some(times.clone());
            let times = Box::new(times);
            self.emit(CalendarEvent::FreeTimes { form, times });
        }
    }
}
