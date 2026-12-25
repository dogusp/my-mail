//! The calendar's hub: one task for the calendars of all accounts.
//!
//! **Nothing is kept for views that are not open.** The open one is read from the store, and again when an engine says that something
//! changed: at most ten times a second, as a first reading says so with every page. What is shown is worked out anew whenever something
//! can be different, and told when it is not what was told last. While a view is on the screen the hub wakes with every minute, for the
//! line of the present; otherwise it only looks now and then whether the computer is somewhere else.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{AccountId, CalendarId, Day, Timestamp};
use my_mail_provider::calendar::Span;
use my_mail_store::{MonthSpan, Store, StoreError, ViewSpan};
use my_mail_sync::{Activity, CalendarNotice, CalendarStatus, ProblemKind};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::chosen::{Chosen, Gone, Landing};
use super::clients::{CalendarClients, NoCalendars};
use super::days::{Direction, Stretch, View, Wall, WorkHours, WorkWeek};
use super::engines::{Common, Engines, Heard};
use super::shown::{self, Asked, Here, Listed, Standing, Stored};
use super::view::{By, CalendarCommand, CalendarEvent, DayList, Fits, Goal, ShownView, ViewBody};
use super::{Input, Parts};
use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::agenda::clock::{Clock, Now};
use crate::agenda::{AccountTrouble, KeptEvent, Known, Trouble, kept_events};
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::times::plus_months;

const MINUTE: i64 = 60_000;
/// Calendars that were found up to date this long ago are no longer said to be.
const STALE: i64 = 15 * MINUTE;
/// How often it is looked whether the computer is in another time zone, when nothing else is to be done.
const LOOK_AROUND: i64 = 5 * MINUTE;
/// The open view is read again this long after it was read, at the earliest.
const REST: Duration = Duration::from_millis(100);
/// After the store failed it is asked again.
const RETRY: Duration = Duration::from_secs(5);

/// How the calendars of an account stand.
#[derive(Debug, Default)]
struct State {
    trouble: Option<Trouble>,
    status: Option<CalendarStatus>,
}

/// What was read from the store for the open view.
#[derive(Default)]
struct Material {
    view: Option<Stored>,
    list: Option<(Day, Stored)>,
    /// What was kept of accounts whose calendars are not here yet, with when that was read.
    kept: Vec<KeptEvent>,
    kept_at: BTreeMap<AccountId, Timestamp>,
}

/// What was told last.
#[derive(Default)]
struct Told {
    view: Option<ShownView>,
    list: Option<DayList>,
    calendars: Option<Listed>,
}

struct Hub<M, C> {
    store: Store,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    clock: Arc<C>,
    events: EventSink,
    week: WorkWeek,
    work: WorkHours,
    engines: Engines<M>,
    states: BTreeMap<AccountId, State>,
    /// The accounts in the user's order.
    order: Vec<AccountId>,
    listed: Listed,
    /// The calendars have to be read from the store again.
    lists_again: bool,
    asked: Option<Asked>,
    /// What was shown when the calendar left the screen, for when it comes back.
    left: Option<Stretch>,
    list_day: Option<Day>,
    chosen: Option<Chosen>,
    /// The keys brought the view on: where they are is told once it is there.
    went: bool,
    material: Material,
    /// What is shown has to be read from the store again.
    reads_again: bool,
    /// Not before this.
    rests_until: Instant,
    told: Told,
    seen: Now,
}

/// Runs the hub until it is told to shut down, or nobody can tell it anything any more.
pub(super) async fn run<M: Mailbox, C: Clock>(
    parts: Parts<M, C>,
    mut inputs: mpsc::UnboundedReceiver<Input>,
) {
    let clock = Arc::new(parts.clock);
    let zone = clock.zone().await;
    let engines_clock = Arc::clone(&clock);
    let common = Common {
        clients: CalendarClients {
            mail: parts.clients,
            store: parts.store.clone(),
        },
        places: parts.places,
        store: parts.store.clone(),
        network: parts.network,
        config: parts.config,
        clock: Arc::new(move || engines_clock.now().wall),
    };
    let (engines, mut heard) = Engines::new(common, name(&zone));
    let mut hub = Hub {
        store: parts.store,
        mailboxes: parts.mailboxes,
        seen: clock.now(),
        clock,
        events: parts.events,
        week: parts.week,
        work: parts.work,
        engines,
        states: BTreeMap::new(),
        order: Vec::new(),
        listed: Listed::default(),
        lists_again: true,
        asked: None,
        left: None,
        list_day: None,
        chosen: None,
        went: false,
        material: Material::default(),
        reads_again: false,
        rests_until: Instant::now(),
        told: Told::default(),
    };
    hub.follow_accounts();
    let reply = loop {
        let wake = hub.turn().await;
        let (is_waiting, rests_until) = (hub.is_behind(), hub.rests_until);
        tokio::select! {
            biased;
            input = inputs.recv() => match input {
                Some(Input::Command(command)) => hub.command(&command).await,
                Some(Input::MeetingMail(account)) => hub.engines.meeting_mail(account),
                Some(Input::Looked) => hub.engines.look_again(),
                Some(Input::Shutdown(reply)) => break Some(reply),
                None => break None,
            },
            Ok(()) = hub.mailboxes.changed() => hub.follow_accounts(),
            Some((account, first)) = heard.recv() => {
                hub.hears(account, first);
                // A first reading tells a lot, and all of it is one look into the store.
                while let Ok((account, more)) = heard.try_recv() {
                    hub.hears(account, more);
                }
            }
            () = tokio::time::sleep_until(rests_until), if is_waiting => {}
            () = hub.clock.until(wake) => {}
        }
    };
    hub.engines.stop().await;
    if let Some(reply) = reply {
        let _ = reply.send(());
    }
}

/// The name of a zone as the engines need it. One without a name is a rule somebody set by hand.
fn name(zone: &jiff::tz::TimeZone) -> String {
    let name = zone.iana_name();
    name.unwrap_or_else(|| {
        tracing::debug!("the time zone has no name; series are counted in UTC");
        "UTC"
    })
    .to_owned()
}

impl<M: Mailbox, C: Clock> Hub<M, C> {
    // ----- Accounts and engines -----

    fn follow_accounts(&mut self) {
        let accounts = self.mailboxes.borrow_and_update().clone();
        self.order = accounts.iter().map(|(id, _)| *id).collect();
        let order = &self.order;
        self.states.retain(|id, _| order.contains(id));
        for id in order {
            self.states.entry(*id).or_default();
        }
        self.engines.follow(&accounts);
        (self.lists_again, self.reads_again) = (true, true);
    }

    fn hears(&mut self, account: AccountId, heard: Heard) {
        let Some(state) = self.states.get_mut(&account) else {
            // It left.
            return;
        };
        match heard {
            Heard::Runs => state.trouble = None,
            Heard::Away(reason) => {
                state.trouble = match reason {
                    // It is over in a moment.
                    NoCalendars::Changing => state.trouble,
                    NoCalendars::Nowhere => Some(Trouble::NoCalendar),
                    NoCalendars::KeyringLocked => Some(Trouble::KeyringLocked),
                    NoCalendars::SignInAgain => Some(Trouble::SignInAgain),
                    NoCalendars::Other(_) => Some(Trouble::NoAnswer),
                };
            }
            Heard::Notice(CalendarNotice::Status(status)) => {
                state.trouble = trouble(&status.activity);
                state.status = Some(status);
            }
            Heard::Notice(CalendarNotice::Calendars) => {
                (self.lists_again, self.reads_again) = (true, true);
            }
            Heard::Notice(CalendarNotice::Events) => self.reads_again = true,
            Heard::Notice(CalendarNotice::Change { id, end }) => {
                tracing::debug!(%account, ?id, ?end, "a change to a calendar came to an end");
                (self.lists_again, self.reads_again) = (true, true);
            }
            // The sign-in it was asked with knows of it already ([`super::engines`]).
            Heard::Notice(CalendarNotice::SignInAgain { .. }) => {
                state.trouble = Some(Trouble::SignInAgain);
            }
        }
    }

    // ----- Commands -----

    async fn command(&mut self, command: &CalendarCommand) {
        match command {
            CalendarCommand::Show {
                request,
                view,
                goal,
                fits,
            } => {
                let here = self.here().await;
                self.show(*request, *view, *goal, *fits, &here);
            }
            CalendarCommand::Hide => {
                self.left = self
                    .asked
                    .take()
                    .map(|asked| asked.stretch)
                    .or(self.left.take());
                self.list_day = None;
                self.material = Material::default();
                self.told = Told::default();
                self.engines.look(None);
            }
            CalendarCommand::ListDay { day } => {
                self.list_day = *day;
                self.told.list = None;
                self.material.list = None;
                self.reads_again |= day.is_some();
                self.rests_until = Instant::now();
            }
            CalendarCommand::Refresh => self.engines.refresh(),
            CalendarCommand::Press { press, screen } => {
                let Some((view, chosen)) = self.open_view() else {
                    return;
                };
                match chosen.pressed(view, *press, self.work, *screen) {
                    Gone::To(chosen) => self.choose(chosen),
                    Gone::Beyond(landing) => {
                        let here = self.here().await;
                        self.go_beyond(landing, &here);
                    }
                }
            }
            CalendarCommand::Stretch { longer } => {
                let chosen = self
                    .open_view()
                    .map(|(_, chosen)| chosen.stretched(*longer));
                if let Some(chosen) = chosen {
                    self.choose(chosen);
                }
            }
            CalendarCommand::Point(pointed) => {
                let chosen = self
                    .open_view()
                    .and_then(|(view, chosen)| Chosen::pointed(view, pointed, chosen.minute()));
                if let Some(chosen) = chosen {
                    self.choose(chosen);
                }
            }
        }
    }

    fn show(&mut self, request: u64, view: View, goal: Goal, fits: Fits, here: &Here) {
        let (today, week) = (here.today(), &self.week);
        let before = self.asked.as_ref().map(|asked| &asked.stretch);
        let before = before.or(self.left.as_ref());
        let day = match (goal, before) {
            (Goal::Day(day), _) => day,
            (Goal::Today, _) | (_, None) => today,
            (Goal::Here, Some(before)) => before.anchor_for(view, today),
            (Goal::Go { direction, by }, Some(before)) => {
                let sign = match direction {
                    Direction::Earlier => -1,
                    Direction::Later => 1,
                };
                match by {
                    By::View => before.next(direction, week),
                    By::Week => before.anchor.plus(sign * 7),
                    By::Month => plus_months(before.anchor, sign),
                }
            }
        };
        let stretch = Stretch::new(view, day, fits.days, week);
        self.chosen = Some(match (goal, &self.chosen) {
            (Goal::Day(day), Some(chosen)) => chosen.on_day(day),
            (Goal::Go { .. }, Some(chosen)) => chosen.beside(&stretch),
            (Goal::Here, Some(chosen)) if stretch.days.contains(&chosen.day()) => chosen.clone(),
            (Goal::Here, Some(chosen)) => chosen.on_day(day),
            // The keys begin at the present, or where work does.
            _ if day == today => Chosen::landing(today, here.wall.at(here.now).minute),
            _ => Chosen::landing(day, self.work.from),
        });
        let (first, end) = (stretch.first(), stretch.last().plus(1));
        self.engines.look(Some(Span {
            from: here.wall.start_of(first),
            until: here.wall.start_of(end),
        }));
        self.asked = Some(Asked {
            request,
            stretch,
            fits,
        });
        // What is asked for is answered at once, also when it is the same.
        self.material.view = None;
        self.told.view = None;
        self.reads_again = true;
        self.rests_until = Instant::now();
    }

    /// What the keys and the pointer work on: the view as it was told last, and what is chosen in it.
    fn open_view(&self) -> Option<(&ShownView, &Chosen)> {
        let view = self.told.view.as_ref()?;
        let is_list = matches!(view.body, ViewBody::Agenda(_));
        (!is_list).then_some((view, self.chosen.as_ref()?))
    }

    fn choose(&mut self, chosen: Chosen) {
        let cursor = chosen.cursor();
        self.chosen = Some(chosen);
        if let Some(view) = &mut self.told.view {
            view.chosen = Some(cursor);
        }
        self.emit(CalendarEvent::Chosen(cursor));
    }

    /// The keys left the days on the screen: the view goes on, and they with it.
    fn go_beyond(&mut self, landing: Landing, here: &Here) {
        let (Some(asked), Some(chosen)) = (self.asked.clone(), self.chosen.clone()) else {
            return;
        };
        let goal = Goal::Day(match landing {
            Landing::Beside(direction) => asked.stretch.next(direction, &self.week),
            Landing::On(day) => day,
        });
        self.show(asked.request, asked.stretch.view, goal, asked.fits, here);
        if let (Landing::Beside(direction), Some(asked)) = (landing, &self.asked) {
            self.chosen = Some(chosen.on_day(match direction {
                Direction::Earlier => asked.stretch.last(),
                Direction::Later => asked.stretch.first(),
            }));
        }
        self.went = true;
    }

    // ----- Telling -----

    async fn here(&self) -> Here {
        Here {
            now: self.clock.now().wall,
            wall: Wall::new(self.clock.zone().await),
            week: self.week,
            work: self.work,
        }
    }

    /// Something has to be read from the store, once the hub has rested.
    fn is_behind(&self) -> bool {
        self.asked.is_some() && (self.lists_again || self.reads_again)
    }

    /// Does what is due, tells what changed, and says when to look again at the latest.
    async fn turn(&mut self) -> Timestamp {
        let now = self.clock.now();
        let zone = self.clock.zone().await;
        let named = name(&zone);
        if now.jumped_since(self.seen) || named != self.engines.zone() {
            tracing::debug!("the computer slept, its clock was set, or it is in another time zone");
            self.engines.woke(&named);
            self.reads_again = true;
        }
        self.seen = now;
        let here = Here {
            now: now.wall,
            wall: Wall::new(zone),
            week: self.week,
            work: self.work,
        };
        if self.is_behind() && Instant::now() >= self.rests_until {
            let rest = match self.read(&here).await {
                Ok(()) => REST,
                Err(error) => {
                    tracing::warn!(%error, "the calendars cannot be read from the database");
                    (self.lists_again, self.reads_again) = (true, true);
                    RETRY
                }
            };
            self.rests_until = Instant::now() + rest;
        }
        self.tell(&here);
        let wait = if self.asked.is_some() {
            // To the next minute.
            MINUTE - now.wall.unix_millis().rem_euclid(MINUTE)
        } else {
            LOOK_AROUND
        };
        Timestamp::from_unix_millis(now.wall.unix_millis().saturating_add(wait))
    }

    /// Reads what is shown from the store.
    async fn read(&mut self, here: &Here) -> Result<(), StoreError> {
        // What is said to have changed meanwhile is read next time.
        if std::mem::take(&mut self.lists_again) {
            let mut calendars = self.store.calendars().await?;
            calendars.retain(|one| self.order.contains(&one.account));
            let (listed, new) = Listed::of(&calendars);
            for (id, look) in new {
                self.keep_look(id, look).await?;
            }
            self.listed = listed;
        }
        self.reads_again = false;
        let Some(asked) = &self.asked else {
            return Ok(());
        };
        let wall = &here.wall;
        let days = &asked.stretch.days;
        let (first, end) = (asked.stretch.first(), asked.stretch.last().plus(1));
        let span = |first: Day, end: Day| ViewSpan {
            from: wall.start_of(first),
            until: wall.start_of(end),
            first,
            end,
        };
        let (view, from_agenda) = if asked.stretch.view == View::Month {
            let month = MonthSpan {
                first,
                begins: days.iter().map(|day| wall.start_of(*day)).collect(),
                until: wall.start_of(end),
                most: shown::most(asked.fits.month),
            };
            let month = self.store.calendar_month(month).await?;
            let from_agenda = month.from_agenda.clone();
            (Stored::from(month), from_agenda)
        } else {
            let view = self.store.calendar_view(span(first, end)).await?;
            let from_agenda = view.from_agenda.clone();
            (Stored::from(view), from_agenda)
        };
        let list = match self.list_day {
            Some(day) => {
                let view = self.store.calendar_view(span(day, day.plus(1))).await?;
                Some((day, Stored::from(view)))
            }
            None => None,
        };
        let mut kept = if from_agenda.is_empty() {
            Vec::new()
        } else {
            self.store.agendas().await?
        };
        kept.retain(|one| from_agenda.contains(&one.account) && self.order.contains(&one.account));
        self.material = Material {
            view: Some(view),
            list,
            kept_at: kept.iter().map(|one| (one.account, one.read_at)).collect(),
            kept: kept_events(&kept).collect(),
        };
        Ok(())
    }

    /// Stores the look a calendar was given.
    async fn keep_look(
        &self,
        id: CalendarId,
        look: my_mail_store::CalendarLook,
    ) -> Result<(), StoreError> {
        match self.store.set_calendar_look(id, look).await {
            // It went a moment ago.
            Ok(()) | Err(StoreError::NotFound { .. }) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn emit(&self, event: CalendarEvent) {
        self.events.emit(Event::Calendar(event));
    }

    /// Tells what is not as it was told last.
    fn tell(&mut self, here: &Here) {
        let (Some(asked), Some(stored)) = (&self.asked, &self.material.view) else {
            return;
        };
        if self.told.calendars.as_ref() != Some(&self.listed) {
            self.emit(CalendarEvent::Calendars(self.listed.all.clone()));
            self.told.calendars = Some(Listed {
                all: self.listed.all.clone(),
            });
        }
        let kept = &self.material.kept;
        let standing = self.standing(stored, here.now);
        let mut shown = shown::view(
            asked,
            stored,
            kept,
            &self.order,
            &self.listed,
            standing,
            here,
        );
        let settled = self
            .chosen
            .as_ref()
            .and_then(|chosen| chosen.settled(&shown));
        if let Some(chosen) = settled {
            shown.chosen = Some(chosen.cursor());
            self.chosen = Some(chosen);
        }
        let list = self.material.list.as_ref().map(|(day, stored)| {
            shown::day_list(*day, stored, kept, &self.order, &self.listed, here)
        });
        if self.told.view.as_ref() != Some(&shown) {
            self.emit(CalendarEvent::Shown(Box::new(shown.clone())));
            self.told.view = Some(shown);
        }
        if std::mem::take(&mut self.went)
            && let Some(cursor) = self.told.view.as_ref().and_then(|view| view.chosen)
        {
            self.emit(CalendarEvent::Chosen(cursor));
        }
        if let Some(list) = list
            && self.told.list.as_ref() != Some(&list)
        {
            self.emit(CalendarEvent::DayList(Box::new(list.clone())));
            self.told.list = Some(list);
        }
    }

    /// What the view is based on, all accounts together.
    fn standing(&self, stored: &Stored, now: Timestamp) -> Standing {
        let troubles: Vec<AccountTrouble> = self
            .order
            .iter()
            .filter_map(|id| {
                let trouble = self.states.get(id)?.trouble?;
                Some(AccountTrouble {
                    account: *id,
                    trouble,
                })
            })
            .collect();
        Standing {
            known: self.known(stored, now),
            troubles,
        }
    }

    fn known(&self, stored: &Stored, now: Timestamp) -> Known {
        let states = || {
            let states = self
                .order
                .iter()
                .filter_map(|id| Some((*id, self.states.get(id)?)));
            states.filter(|(_, state)| state.trouble != Some(Trouble::NoCalendar))
        };
        let is_offline = || states().any(|(_, state)| state.trouble == Some(Trouble::Offline));
        // Something of the account is on this computer for these days.
        let is_here = |account: AccountId| {
            let mut own = self.listed.all.iter().filter(|one| one.account == account);
            // A hidden one is never named as missing.
            self.material.kept_at.contains_key(&account)
                || own.any(|one| !stored.not_here.contains(&one.id))
        };
        if states().next().is_none() {
            return Known::NoCalendar;
        }
        let here: Vec<_> = states().filter(|(id, _)| is_here(*id)).collect();
        if here.is_empty() {
            return if states().any(|(_, state)| state.trouble.is_none()) {
                Known::Loading
            } else {
                Known::Unavailable {
                    offline: is_offline(),
                }
            };
        }
        let oldest = here.into_iter().filter_map(|(id, state)| {
            // The network can go away before everything was read once.
            let synced =
                (state.status.as_ref()).and_then(|status| status.synced_at.or(status.read_at));
            let read_at = match self.material.kept_at.get(&id) {
                Some(kept) => *kept,
                None => synced?,
            };
            let age = now.unix_millis().saturating_sub(read_at.unix_millis());
            // A clock that was set back makes it as old as one that was set forward.
            let is_old = state.trouble == Some(Trouble::Offline) || age.abs() >= STALE;
            is_old.then_some(read_at)
        });
        match oldest.min() {
            Some(read_at) => Known::AsOf {
                read_at,
                offline: is_offline(),
            },
            None => Known::Current,
        }
    }
}

/// What the activity of an engine means for whoever looks at the calendar.
fn trouble(activity: &Activity) -> Option<Trouble> {
    match activity {
        Activity::Offline { .. } => Some(Trouble::Offline),
        Activity::Slow { .. } => Some(Trouble::NoAnswer),
        Activity::NeedsSignIn => Some(Trouble::SignInAgain),
        Activity::Problem { kind, .. } => Some(match kind {
            ProblemKind::KeyringLocked => Trouble::KeyringLocked,
            // The account has none, or may not read them.
            ProblemKind::MailboxUnavailable
            | ProblemKind::PermissionMissing
            | ProblemKind::ApiDisabled => Trouble::NoCalendar,
            ProblemKind::PrivateServer => Trouble::Offline,
            ProblemKind::AccessDenied => Trouble::Forbidden,
            // It is none of the user's doing, or nobody knew it when this was written.
            _ => Trouble::NoAnswer,
        }),
        // All is well, or it says nothing against the calendars.
        _ => None,
    }
}
