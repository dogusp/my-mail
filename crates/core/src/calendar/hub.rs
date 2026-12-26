//! The calendar's hub: one task for the calendars of all accounts.
//!
//! **Nothing is kept for views that are not open.** The open one is read from the store, and again when an engine says that something
//! changed: at most ten times a second, as a first reading says so with every page. What is shown is worked out anew whenever something
//! can be different, and told when it is not what was told last. While a view is on the screen the hub wakes with every minute, for the
//! line of the present; otherwise it only looks now and then whether the computer is somewhere else.

mod ahead;
mod files;
mod forms;
mod free;
mod pane;
mod preferences;
mod search;
mod shared;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{
    AccountId, AttendeeKind, CalendarAbilities, CalendarId, ClaimedAddress, CutSince, Day,
    DisplayName, EventId, EventWork, Invitations, ItemChangeId, TellingChoice, Timestamp,
    WorkTimes,
};
use my_mail_provider::calendar::{CalendarError, Calendars, Opened, Span};
use my_mail_store::{
    EventSight, Exchanged, ItemCall, ItemEnd, ItemsAdded, LateTold, LetGone, MonthSpan,
    NewItemChange, SeriesInPart, ShownCalendar, Store, StoreError, ToldGuests, ViewSpan,
};
use my_mail_sync::{Activity, CalendarNotice, CalendarStatus, ProblemKind};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use self::ahead::Ahead;
use self::files::{FileNews, Files};
use self::forms::Forms;
use self::free::{Free, Heard as HeardFree};
use self::pane::Pane;
use self::preferences::Page;
use self::search::{Finding, INDEX_REST};
use self::shared::Shared;
use super::acting::{self, Act, Agreed, Cannot, Desk, Instead, Prepared, Ready, Terms};
use super::ahead::Note;
use super::by_mail;
use super::chosen::{Chosen, Gone, Landing};
use super::clients::{CalendarClients, Client, NoCalendars};
use super::days::{Direction, Stretch, View};
use super::details::{self, After, Around, Looked, Said};
use super::engines::{Common, Engines, Heard};
use super::mails::{self, Mailed, Mailer};
use super::preferences::Preferences;
use super::shown::{self, Asked, Here, Listed, Standing, Stored};
use super::view::{
    AccountStatus, By, CalendarCommand, CalendarEvent, CalendarsStatus, DayList, Fits, Goal, Key,
    ListedCalendar, Saving, ShownView, ViewBody,
};
use super::waiting::{self, Asks, Decision, Stands, Waiting, WaitingChange};
use super::{Input, Parts};
use crate::accounts::tokens::Mailboxes;
use crate::agenda::clock::{Clock, Now};
use crate::agenda::{AccountTrouble, KeptEvent, Known, Trouble, kept_events};
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::protection::Marked;
use crate::reading::BusyTime;
use crate::reading::{self, Desktop};
use crate::times::plus_months;
use crate::writing::{self, MeetingTask};
use crate::{Event, Settings};

/// What nobody else hears of can be taken back this long.
const UNDO: Duration = Duration::from_secs(10);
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
    /// The colleagues' calendars that can't be read any more.
    closed: BTreeSet<CalendarId>,
}

/// Something the user did that is not stored yet.
#[derive(Clone)]
struct Acting {
    request: u64,
    act: Act,
    agreed: Agreed,
    /// The form it is sent from.
    form: Option<u64>,
}

/// What the user wants of a change that failed or asks something.
enum Wish {
    Retry,
    LetGo {
        knows: ToldGuests,
        with: Vec<ItemChangeId>,
    },
    Decide {
        decision: Decision,
        knows: ToldGuests,
    },
}

/// What came of it.
enum Done {
    /// It is stored, in this account.
    Yes(AccountId),
    /// The user has to know first what the guests may have got.
    MayHaveHeard(Box<WaitingChange>),
    /// The user has to know first what else goes.
    MoreGoes(Box<WaitingChange>),
    /// It is on its way, over, or asks something else now.
    TooLate,
}

/// The answer to something that was asked for beside everything else.
enum Answered {
    /// What an account can do; `None` when nobody could say it.
    Can(AccountId, Option<CalendarAbilities>),
    /// An event was read whole, or could not be.
    Read(EventId, bool),
    /// When the user works, by a mailbox.
    Times(AccountId, Result<Option<WorkTimes>, CalendarError>),
    /// What a colleague shares, by the number of the question.
    Opened(u64, Result<Opened, CalendarError>),
    /// The user waited long enough for a colleague's calendar, by its number.
    OpensLate(u64),
    /// When the people of a form are free.
    Free(HeardFree),
    /// How it goes with a file.
    Files(FileNews),
}

/// What was read from the store for the open view.
#[derive(Default)]
struct Material {
    view: Option<Stored>,
    list: Option<(Day, Stored)>,
    /// What was kept of accounts whose calendars are not here yet, with when that was read.
    kept: Vec<KeptEvent>,
    kept_at: BTreeMap<AccountId, Timestamp>,
    /// The series that are not shown in full.
    in_part: Vec<SeriesInPart>,
}

/// What was told last.
#[derive(Default)]
struct Told {
    view: Option<ShownView>,
    list: Option<DayList>,
    calendars: Option<Vec<ListedCalendar>>,
    preferences: Option<Preferences>,
    status: Option<CalendarsStatus>,
}

/// What the user saw when they were asked something.
#[derive(Default)]
struct Shown {
    /// What they agree to.
    terms: Option<Terms>,
    /// The event as it was then.
    seen: Option<EventSight>,
    /// The later changes that go with it.
    with: Vec<ItemChangeId>,
}

/// Who sends an account's invitations, as its server says and as the user said once and for all.
type Sends = (Option<Invitations>, Option<TellingChoice>);

#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
struct Hub<M, D, C> {
    store: Store,
    /// What writes to guests in place of a server.
    mailer: Arc<Mailer>,
    settings: watch::Receiver<Settings>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    clock: Arc<C>,
    events: EventSink,
    engines: Engines<M>,
    states: BTreeMap<AccountId, State>,
    /// The accounts in the user's order.
    order: Vec<AccountId>,
    listed: Listed,
    /// The same as the store has them.
    records: Vec<ShownCalendar>,
    /// The calendars have to be read from the store again.
    lists_again: bool,
    asked: Option<Asked>,
    /// What was shown when the calendar left the screen, for when it comes back.
    left: Option<Stretch>,
    list_day: Option<Day>,
    pane: Pane,
    page: Page,
    finding: Finding,
    /// Opening colleagues' calendars.
    shared: Shared,
    /// The user's changes that the server doesn't have yet, as they were told last.
    waiting: Vec<Waiting>,
    /// They have to be read from the store again.
    waits_again: bool,
    /// The account whose page shows who sends its invitations, and what was told of that last.
    telling: Option<(AccountId, Option<Sends>)>,
    /// It has to be looked at again.
    telling_again: bool,
    /// These have just come to an end that is no good one: told once they are read.
    stopped: Vec<ItemChangeId>,
    /// Who shows and who sends what mails say of meetings.
    mails: Option<(
        mpsc::UnboundedSender<reading::Input>,
        mpsc::UnboundedSender<writing::Input>,
    )>,
    /// What the user did and what is not stored yet, in order. The first is being looked into.
    acts: VecDeque<Acting>,
    prepared: mpsc::UnboundedSender<Result<Prepared, StoreError>>,
    /// What the user was asked last, and what goes with it when they agree.
    asked_about: Option<(Act, Shown)>,
    /// The events that are looked at, with what was told of them last.
    looks: BTreeMap<u64, (Key, Option<Looked>)>,
    /// What the accounts can do; `None` while somebody is asking.
    abilities: BTreeMap<AccountId, Option<CalendarAbilities>>,
    answers: mpsc::UnboundedSender<Answered>,
    forms: Forms,
    /// The files of the events that are open.
    files: Files,
    /// When the people of the forms are free.
    free: Free,
    /// The next meeting and the reminders.
    ahead: Ahead,
    desktop: Arc<D>,
    /// What is left to say or do after changes, as it was told last.
    after: Vec<After>,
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
    /// The day the old meetings that came by mail were forgotten last.
    forgot_on: Option<Day>,
}

/// Runs the hub until it is told to shut down, or nobody can tell it anything any more.
#[allow(clippy::too_many_lines, reason = "one loop over all that can happen")]
pub(super) async fn run<M: Mailbox, D: Desktop, C: Clock>(
    parts: Parts<M, D, C>,
    notes: mpsc::UnboundedSender<Note>,
    mut inputs: mpsc::UnboundedReceiver<Input>,
) {
    let clock = Arc::new(parts.clock);
    let zone = clock.zone().await;
    let engines_clock = Arc::clone(&clock);
    let mailer = Arc::new(Mailer::new(parts.store.clone(), parts.protects));
    let common = Common {
        clients: CalendarClients {
            mail: parts.clients,
            store: parts.store.clone(),
        },
        places: parts.places,
        store: parts.store.clone(),
        mailer: Arc::clone(&mailer),
        network: parts.network,
        config: parts.config,
        clock: Arc::new(move || engines_clock.now().wall),
    };
    let (engines, mut heard) = Engines::new(common, name(&zone));
    let (prepared, mut ready) = mpsc::unbounded_channel();
    let (answers, mut answered) = mpsc::unbounded_channel();
    let (told, mut told_ahead) = mpsc::unbounded_channel();
    let mut hub = Hub {
        store: parts.store,
        mailer,
        settings: parts.settings,
        acts: VecDeque::new(),
        prepared,
        asked_about: None,
        looks: BTreeMap::new(),
        abilities: BTreeMap::new(),
        answers,
        forms: Forms::new(),
        files: Files::new(parts.cache),
        free: Free::default(),
        ahead: Ahead::new(told, notes),
        desktop: Arc::new(parts.desktop),
        after: Vec::new(),
        mailboxes: parts.mailboxes,
        seen: clock.now(),
        clock,
        events: parts.events,
        engines,
        states: BTreeMap::new(),
        order: Vec::new(),
        listed: Listed::default(),
        records: Vec::new(),
        lists_again: true,
        asked: None,
        left: None,
        list_day: None,
        pane: Pane::default(),
        page: Page::default(),
        finding: Finding::default(),
        shared: Shared::default(),
        waiting: Vec::new(),
        waits_again: true,
        telling: None,
        telling_again: false,
        stopped: Vec::new(),
        mails: None,
        chosen: None,
        went: false,
        material: Material::default(),
        reads_again: false,
        rests_until: Instant::now(),
        told: Told::default(),
        forgot_on: None,
    };
    hub.follow_accounts();
    let reply = loop {
        let wake = hub.turn().await;
        let (is_waiting, rests_until) = (hub.is_behind(), hub.rests_until);
        let save_at = hub.next_save();
        let (is_ahead_waiting, ahead_at) = (hub.ahead.again, hub.ahead.rests_until);
        tokio::select! {
            biased;
            input = inputs.recv() => match input {
                Some(Input::Command(command)) => hub.command(&command).await,
                Some(Input::MeetingMail(account)) => hub.engines.meeting_mail(account),
                Some(Input::Imported(account)) => hub.engines.changed(account),
                Some(Input::Mails { reading, writing }) => hub.mails = Some((reading, writing)),
                Some(Input::Looked) => hub.engines.look_again(),
                Some(Input::Writer(writer)) => hub.mailer.has_writer(writer),
                Some(Input::Mailed) => hub.look_at_store(),
                Some(Input::Shutdown(reply)) => break Some(reply),
                None => break None,
            },
            Some(prepared) = ready.recv() => hub.acted(prepared).await,
            Some(answer) = answered.recv() => hub.answered(answer).await,
            Some(told) = told_ahead.recv() => hub.told_ahead(told).await,
            Ok(()) = hub.mailboxes.changed() => hub.follow_accounts(),
            Ok(()) = hub.settings.changed() => {}
            Some((account, first)) = heard.recv() => hub.hears_all(account, first, &mut heard),
            () = tokio::time::sleep_until(save_at.unwrap_or(rests_until)), if save_at.is_some() => {
                hub.save_due().await;
            }
            () = tokio::time::sleep_until(rests_until), if is_waiting => {}
            () = tokio::time::sleep_until(ahead_at), if is_ahead_waiting => {}
            () = hub.clock.until(wake) => {}
        }
    };
    // What is written stays, whatever comes.
    hub.save_forms().await;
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

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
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
        self.ahead.follow(&self.order);
        self.files.follow(&self.order);
        self.page.accounts_changed();
        self.shared_follows();
        (self.lists_again, self.reads_again, self.waits_again) = (true, true, true);
    }

    /// A first reading tells a lot, and all of it is one look into the store.
    fn hears_all(
        &mut self,
        account: AccountId,
        first: Heard,
        heard: &mut mpsc::UnboundedReceiver<(AccountId, Heard)>,
    ) {
        self.hears(account, first);
        while let Ok((account, more)) = heard.try_recv() {
            self.hears(account, more);
        }
    }

    fn hears(&mut self, account: AccountId, heard: Heard) {
        let Some(state) = self.states.get_mut(&account) else {
            // It left.
            return;
        };
        match heard {
            Heard::Runs => {
                state.trouble = None;
                // Its engine finds out anew.
                state.closed.clear();
                // It can be another server now.
                self.abilities.remove(&account);
                if self.telling.as_ref().is_some_and(|(of, _)| *of == account) {
                    self.telling_again = true;
                    self.ask_abilities_anew(account);
                }
                self.reads_again_of(account);
                self.reads_again |= self.follows_events();
                self.ask_times(account);
                self.ask_shared_again(account);
            }
            Heard::Away(reason) => {
                let is_changing = matches!(reason, NoCalendars::Changing);
                state.trouble = match reason {
                    // It is over in a moment.
                    NoCalendars::Changing => state.trouble,
                    NoCalendars::Nowhere => Some(Trouble::NoCalendar),
                    NoCalendars::KeyringLocked => Some(Trouble::KeyringLocked),
                    NoCalendars::SignInAgain => Some(Trouble::SignInAgain),
                    NoCalendars::Other(_) => Some(Trouble::NoAnswer),
                };
                let trouble = state.trouble;
                if !is_changing {
                    self.shared_is_away(account, trouble);
                }
            }
            Heard::Notice(CalendarNotice::Status(status)) => {
                let was_in_trouble = state.trouble.is_some();
                state.trouble = trouble(&status.activity);
                let is_well_again = was_in_trouble && state.trouble.is_none();
                // One more, one less: it is asked for, or it is through.
                let before = state.status.as_ref().map_or(0, |status| status.waiting);
                self.waits_again |= before != status.waiting;
                let is_round_over = status.synced_at.is_some()
                    && before_at(state.status.as_ref()) != status.synced_at;
                state.status = Some(status);
                if is_round_over {
                    // What wasn't here may be now.
                    self.tell_the_cards();
                    self.after_round(account);
                }
                if is_well_again {
                    self.reads_again_of(account);
                    self.reads_again |= self.follows_events();
                }
            }
            Heard::Notice(CalendarNotice::Closed(closed)) => {
                state.closed = closed.into_iter().collect();
            }
            Heard::Notice(CalendarNotice::Calendars) => {
                (self.lists_again, self.reads_again, self.ahead.again) = (true, true, true);
                self.tell_the_cards();
            }
            Heard::Notice(CalendarNotice::Events) => {
                (self.reads_again, self.ahead.again) = (true, true);
                // What somebody changed is what the user decides about, and what is left to say names events that are counted by now.
                self.waits_again |= !self.waiting.is_empty() || !self.after.is_empty();
                self.tell_the_cards();
            }
            Heard::Notice(CalendarNotice::Change { id, end }) => {
                tracing::debug!(%account, ?id, ?end, "a change to a calendar came to an end");
                (self.lists_again, self.reads_again, self.waits_again) = (true, true, true);
                self.ahead.again = true;
                // What it took along is at its server now, or is with it still.
                self.files.is_untidy = true;
                self.tell_the_cards();
                if let Some((_, writing)) = &self.mails {
                    // Its answer may be in the outbox now.
                    let _ = writing.send(writing::Input::Meeting(MeetingTask::Queued));
                }
                if matches!(end, ItemEnd::Question | ItemEnd::Failed) {
                    self.stopped.push(id);
                }
            }
            // The sign-in it was asked with knows of it already ([`super::engines`]).
            Heard::Notice(CalendarNotice::SignInAgain { .. }) => {
                state.trouble = Some(Trouble::SignInAgain);
            }
        }
    }

    // ----- Commands -----

    #[allow(clippy::too_many_lines, reason = "a table of commands")]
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
            CalendarCommand::List { request, act } => self.manage(*request, act).await,
            CalendarCommand::Shared { request, act } => self.share(*request, act).await,
            CalendarCommand::Preferences { is_shown } => self.show_page(*is_shown),
            CalendarCommand::Desktop { week_starts } => self.desktop_changed(*week_starts),
            CalendarCommand::FindZone { text } => self.find_zone(text).await,
            CalendarCommand::Search { request, search } => self.search(*request, search),
            CalendarCommand::EndSearch => self.end_search().await,
            CalendarCommand::Recents(act) => self.recents(act).await,
            CalendarCommand::Refresh => {
                self.waits_again = true;
                self.engines.refresh();
            }
            CalendarCommand::LookAt { look, key } => {
                self.looks.remove(look);
                self.files.looks_elsewhere(*look);
                if let Some(key) = key {
                    if let Key::Stored { event, .. } = key {
                        self.asks_anew(*event);
                    }
                    self.looks.insert(*look, (key.clone(), None));
                    self.reads_again = true;
                    self.rests_until = Instant::now();
                }
            }
            CalendarCommand::QueryBusy {
                request,
                key,
                from,
                until,
            } => {
                let busy = self.busy(key, (*from, *until)).await;
                self.emit(CalendarEvent::Busy {
                    request: *request,
                    busy,
                });
            }
            CalendarCommand::Files { look, act } => self.file(*look, act),
            CalendarCommand::Form { form, act } => self.form(*form, act).await,
            CalendarCommand::Seen { id } => {
                if let Err(error) = self.leave(*id).await {
                    tracing::warn!(%error, "what was said after a change will be said again");
                }
                self.look_at_store();
            }
            CalendarCommand::SeenCut { id } => {
                if let Err(error) = details::said(&self.store, *id, Said::Cut).await {
                    tracing::warn!(%error, "what happened to a series will be said again");
                }
                self.look_at_store();
            }
            CalendarCommand::Telling { account } => {
                self.telling = account.map(|account| (account, None));
                self.telling_again = account.is_some();
                self.rests_until = Instant::now();
                if let Some(account) = account {
                    // Its server may not have been asked yet, or not have answered.
                    self.ask_abilities_anew(*account);
                }
            }
            CalendarCommand::SetTelling { account, choice } => {
                match self.store.set_telling_choice(*account, *choice).await {
                    Ok(()) | Err(StoreError::NotFound { .. }) => {}
                    Err(error) => {
                        tracing::warn!(%error, "who tells people cannot be stored");
                    }
                }
                // The page shows what is so, whatever came of it.
                if let Some((_, told)) = &mut self.telling {
                    *told = None;
                }
                self.telling_again = self.telling.is_some();
                self.rests_until = Instant::now();
            }
            CalendarCommand::SeenLate { id } => {
                if let Err(error) = self.store.note_late(*id, LateTold::Known).await {
                    tracing::warn!(%error, "that the user knows of a late move cannot be stored");
                    self.emit(CalendarEvent::NotWritten { id: *id });
                }
                self.look_at_store();
            }
            CalendarCommand::SaidLate { id } => {
                if let Err(error) = self.store.note_late(*id, LateTold::Said).await {
                    // At worst it is said once more after a restart.
                    tracing::warn!(%error, "that a late move was said cannot be stored");
                }
                self.look_at_store();
            }
            CalendarCommand::TellByMail { id } => self.tell_by_mail(*id, None),
            CalendarCommand::TellReadably { id, agreed } => {
                self.tell_by_mail(*id, Some(agreed.clone()));
            }
            CalendarCommand::LeaveUntold { event } => {
                if let Err(error) = self.store.leave_notices(Some(*event), Vec::new()).await {
                    tracing::warn!(%error, "what the user decided about an event will be asked again");
                }
                self.look_at_store();
            }
            CalendarCommand::TellAhead => self.tell_ahead_again(),
            CalendarCommand::TellAfter => self.tell_left_again(),
            CalendarCommand::Join { key, window } => self.join(key, window.clone()).await,
            CalendarCommand::Remind { key, act } => self.remind(key, *act).await,
            CalendarCommand::GotIt => self.got_it().await,
            CalendarCommand::OpenMore => self.open_more(),
            CalendarCommand::GotMore => self.got_more().await,
            CalendarCommand::Press { .. }
            | CalendarCommand::Stretch { .. }
            | CalendarCommand::Point(_) => self.go(command).await,
            CalendarCommand::Act { .. }
            | CalendarCommand::Undo { .. }
            | CalendarCommand::TryAgain { .. }
            | CalendarCommand::LetGo { .. }
            | CalendarCommand::Decide { .. } => self.change(command).await,
        }
    }

    /// The user knows it. Where nobody knew whether people were told, it stays as it is, with all that was asked in the same question.
    async fn leave(&self, id: i64) -> Result<(), StoreError> {
        let all = details::left_to_do(&self.store).await?;
        let asked = mails::together(&all, id);
        if asked.first().is_some_and(|one| one.held.is_some()) {
            // Whether others were told is another question.
            for one in asked {
                self.store.item_notice_seen(one.id).await?;
            }
            return Ok(());
        }
        let Some(one) = asked.first().filter(|one| one.is_doubtful()) else {
            return details::said(&self.store, id, Said::Telling).await;
        };
        // What happened to a series while it was cut is another matter.
        let (cut, others): (Vec<&&After>, Vec<&&After>) =
            asked.iter().partition(|one| one.since != CutSince::Nothing);
        for one in cut {
            details::said(&self.store, one.id, Said::Telling).await?;
        }
        let ids = others.into_iter().map(|one| one.id).collect();
        self.store.leave_notices(one.event, ids).await
    }

    /// Has the mails written and put into the outbox, readable to those the user `agreed` to. The calendar goes on meanwhile.
    fn tell_by_mail(&self, id: i64, agreed: Option<Marked>) {
        let (mailer, events) = (Arc::clone(&self.mailer), self.events.clone());
        tokio::spawn(async move {
            // What it did is told by the outbox, and the question is read again when it says so.
            let event = match mailer.tell(id, agreed).await {
                Mailed::Done => return,
                Mailed::Failed => CalendarEvent::NotMailed { id },
                Mailed::Asks(marked) => CalendarEvent::TellingAsks { id, marked },
            };
            events.emit(Event::Calendar(event));
        });
    }

    /// The commands that choose something in the open view. Every other one is none of these.
    async fn go(&mut self, command: &CalendarCommand) {
        match command {
            CalendarCommand::Press { press, screen } => {
                let Some((view, chosen)) = self.open_view() else {
                    return;
                };
                match chosen.pressed(view, *press, view.work, *screen) {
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
            _ => {}
        }
    }

    /// The commands that change something, and those about what waits. Every other one is none of these.
    async fn change(&mut self, command: &CalendarCommand) {
        match command {
            CalendarCommand::Act {
                request,
                act,
                agreed,
            } => {
                self.do_act(Acting {
                    request: *request,
                    act: act.clone(),
                    agreed: *agreed,
                    form: None,
                })
                .await;
            }
            CalendarCommand::Undo { step } => self.undo(*step).await,
            CalendarCommand::TryAgain { id } => self.decide(*id, Wish::Retry).await,
            CalendarCommand::LetGo { id, knows, with } => {
                let (knows, with) = (*knows, with.clone());
                self.decide(*id, Wish::LetGo { knows, with }).await;
            }
            CalendarCommand::Decide {
                id,
                decision,
                knows,
            } => {
                let wish = Wish::Decide {
                    decision: *decision,
                    knows: *knows,
                };
                self.decide(*id, wish).await;
            }
            _ => {}
        }
    }

    // ----- What the user does -----

    /// Puts something the user did behind what waits already.
    async fn do_act(&mut self, acting: Acting) {
        self.acts.push_back(acting);
        if self.acts.len() == 1 {
            self.begin_act().await;
        }
    }

    /// Looks into the first thing that waits. A server may have to be asked, and the calendar goes on meanwhile.
    async fn begin_act(&mut self) {
        let Some(Acting {
            act, agreed, form, ..
        }) = self.acts.front().cloned()
        else {
            return;
        };
        let here = self.here().await;
        let is_first_only = act.key().is_some_and(|key| {
            let rows = self.told.view.iter().flat_map(|view| &view.rows);
            let mut rows = rows.chain(self.told.list.iter().flat_map(|list| &list.rows));
            rows.any(|row| row.key == *key && row.is_first_only)
        });
        let asked = self.asked_about.take().filter(|(about, ..)| *about == act);
        let Shown { terms, seen, with } = asked.map(|(_, shown)| shown).unwrap_or_default();
        let desk = Desk {
            store: self.store.clone(),
            clients: self.engines.clients(),
            wall: here.wall,
            now: here.now,
            terms,
            // What was written in a form is about the event as the form showed it.
            seen: seen.or_else(|| self.sight_of(form)),
            with,
            agreed,
            is_first_only,
            reminder: self.settings.borrow().calendar.reminder,
        };
        let prepared = self.prepared.clone();
        tokio::spawn(async move {
            let _ = prepared.send(desk.prepare(&act).await);
        });
    }

    /// The first thing that waited was looked into.
    async fn acted(&mut self, prepared: Result<Prepared, StoreError>) {
        let Some(Acting {
            request, act, form, ..
        }) = self.acts.pop_front()
        else {
            return;
        };
        let done = match prepared {
            Ok(Prepared::Ready(ready)) => self.keep(request, ready, form).await,
            Ok(Prepared::Asks(asking)) => {
                let (terms, seen, with) = (asking.terms, asking.seen, asking.with);
                self.asked_about = Some((act, Shown { terms, seen, with }));
                Ok(CalendarEvent::Asks {
                    request,
                    question: Box::new(asking.question),
                    was_changed: asking.was_changed,
                })
            }
            Ok(Prepared::Cannot(why)) => Ok(self.refused(request, &act, why).await),
            Ok(Prepared::Nothing) => Ok(CalendarEvent::NothingToDo { request }),
            Err(error) => Err(error),
        };
        let answer = done.unwrap_or_else(|error| {
            tracing::warn!(%error, "what the user did in the calendar cannot be stored");
            CalendarEvent::CannotBeDone {
                request,
                why: Cannot::NotWritten,
            }
        });
        self.emit(answer.clone());
        if let Some(form) = form {
            self.form_answered(form, &answer).await;
        }
        if matches!(answer, CalendarEvent::Done { .. }) {
            self.follow_user().await;
        }
        self.look_at_store();
        self.begin_act().await;
    }

    /// What else takes the user's time then, beside this meeting; `None` when nobody can say.
    async fn busy(&self, key: &Key, span: (Timestamp, Timestamp)) -> Option<Vec<BusyTime>> {
        let Key::Stored { event, .. } = key else {
            return None;
        };
        match by_mail::beside(&self.store, span, Some(*event)).await {
            Ok(beside) => beside.map(|all| all.into_iter().map(BusyTime::from).collect()),
            Err(error) => {
                tracing::warn!(%error, "what else is then cannot be read");
                None
            }
        }
    }

    /// Why nothing was done. Another time for somebody else's meeting is theirs to say: the user can propose it where the organiser takes
    /// that, and else hears whose it is.
    async fn refused(&self, request: u64, act: &Act, why: Cannot) -> CalendarEvent {
        if let (
            Cannot::Propose | Cannot::NotOffered,
            Act::Shift {
                key: Key::Stored { event, occurrence },
                by,
            },
        ) = (why, act)
        {
            match self.store.open_event(*event, *occurrence).await {
                Ok(Some(open)) if !open.event.is_own => {
                    let wall = self.here().await.wall;
                    let times = acting::proposed(by, &open.event, &wall);
                    if times.is_some_and(|(now, wanted)| now == wanted) {
                        // Its keys took it there and back.
                        return CalendarEvent::NothingToDo { request };
                    }
                    let organiser = open.event.organizer;
                    if let (Cannot::Propose, Some((now, wanted))) = (why, times) {
                        return CalendarEvent::CanPropose {
                            request,
                            now,
                            wanted,
                            organiser,
                        };
                    }
                    if let Some(organiser) = organiser.filter(|who| !who.label().is_empty()) {
                        return CalendarEvent::OnlyTheirs { request, organiser };
                    }
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "whose meeting it is cannot be read"),
            }
        }
        CalendarEvent::CannotBeDone { request, why }
    }

    /// Stores what the user did. What people hear of waits as long as a mail does before it is sent.
    async fn keep(
        &mut self,
        request: u64,
        ready: Ready,
        form: Option<u64>,
    ) -> Result<CalendarEvent, StoreError> {
        let account = ready.change.account;
        let undo = if ready.tells > 0 {
            self.settings.borrow().undo_send.duration()
        } else {
            UNDO
        };
        let undo_until = (!undo.is_zero()).then(|| {
            let millis = i64::try_from(undo.as_millis()).unwrap_or(i64::MAX);
            let now = self.clock.now().wall.unix_millis();
            Timestamp::from_unix_millis(now.saturating_add(millis))
        });
        let too_late = CalendarEvent::CannotBeDone {
            request,
            why: Cannot::TooLate,
        };
        let whom = self.whom(&ready).await?;
        // One that goes on after a question had its time for Undo.
        let undo_until = undo_until.filter(|_| ready.instead.is_none());
        self.note_others().await;
        let stored = match ready.instead {
            None => {
                if let Some(draft) = self.draft_of(form) {
                    let sent =
                        self.store
                            .send_event_draft(draft, ready.change, ready.seen, undo_until);
                    sent.await?
                } else if let Some((event, sight)) = ready.seen {
                    let stored = self
                        .store
                        .add_seen_change(ready.change, event, sight, undo_until);
                    stored.await?
                } else {
                    let stored = self.store.add_item_changes(vec![ready.change], undo_until);
                    stored.await?
                }
            }
            Some(Instead::Agreed(id)) => {
                let NewItemChange { call, kept, .. } = ready.change;
                let step = self.waiting.iter().find(|one| one.told.id == id);
                let step = step.map(|one| one.told.step);
                let is_done = self.store.replace_item_change(id, call, kept).await?;
                match step.filter(|_| is_done) {
                    Some(step) => ItemsAdded::Step(step),
                    None => return Ok(too_late),
                }
            }
            Some(Instead::Another(id, with)) => {
                let exchanged = self.store.exchange_item_change(id, ready.change, with);
                match exchanged.await? {
                    Exchanged::Added(stored) => stored,
                    // Whoever goes on with it again is asked about what came in between.
                    Exchanged::TooLate | Exchanged::MoreGoes => return Ok(too_late),
                }
            }
        };
        let step = match stored {
            ItemsAdded::Step(step) => step,
            ItemsAdded::StillMoving => {
                let why = Cannot::StillMoving;
                return Ok(CalendarEvent::CannotBeDone { request, why });
            }
            ItemsAdded::Changed => {
                let why = Cannot::Changed;
                return Ok(CalendarEvent::CannotBeDone { request, why });
            }
            ItemsAdded::Gone => {
                let why = Cannot::Gone;
                return Ok(CalendarEvent::CannotBeDone { request, why });
            }
        };
        if let Some((account, choice)) = ready.always {
            // The change is stored: at worst the question comes again next time.
            let kept = self.store.set_telling_choice(account, Some(choice));
            if let Err(error) = kept.await {
                tracing::warn!(%error, "what always holds for an account cannot be stored");
            }
            self.telling_again = self.telling.is_some();
        }
        self.engines.changed(account);
        Ok(CalendarEvent::Done {
            request,
            step,
            undo_until,
            tells: ready.tells,
            whom,
        })
    }

    /// Who hears that a meeting takes place at another time.
    async fn whom(&self, ready: &Ready) -> Result<Vec<my_mail_model::Mailbox>, StoreError> {
        let ItemCall::Event(call) = &ready.change.call else {
            return Ok(Vec::new());
        };
        let (EventWork::Change { wish, .. } | EventWork::Cut { wish, .. }) = &call.work else {
            return Ok(Vec::new());
        };
        if ready.tells == 0 || wish.time.is_none() {
            return Ok(Vec::new());
        }
        if let Some(people) = &wish.people {
            let guests = people
                .iter()
                .filter(|one| one.kind != AttendeeKind::Resource);
            let guests = guests.map(|one| my_mail_model::Mailbox {
                name: DisplayName::new(&one.name),
                address: ClaimedAddress::new(one.address.as_str()),
            });
            return Ok(guests.collect());
        }
        let Some((event, _)) = ready.seen else {
            return Ok(Vec::new());
        };
        let open = self.store.open_event(event, None).await?;
        Ok(open.map_or_else(Vec::new, |open| {
            waiting::named(&open.event).cloned().collect()
        }))
    }

    async fn undo(&mut self, step: i64) {
        let accounts: BTreeSet<AccountId> = {
            let waiting = self.waiting.iter().filter(|one| one.told.step == step);
            waiting.map(|one| one.told.account).collect()
        };
        self.note_others().await;
        let (is_done, draft) = match self.store.undo_sent_draft(step).await {
            Ok(undone) => undone,
            Err(error) => {
                tracing::warn!(%error, "a change of a calendar cannot be taken back");
                (false, None)
            }
        };
        self.emit(CalendarEvent::Undone { step, is_done });
        if let Some(draft) = draft {
            self.forms.reads_again = true;
            self.emit(CalendarEvent::CameBack { step, draft });
        }
        if is_done {
            self.follow_user().await;
        }
        let all = accounts.is_empty().then(|| self.order.clone());
        for account in accounts.into_iter().chain(all.into_iter().flatten()) {
            self.engines.changed(account);
        }
        self.look_at_store();
    }

    /// Something was written: what is shown is read again at once.
    fn look_at_store(&mut self) {
        (self.lists_again, self.reads_again, self.waits_again) = (true, true, true);
        self.rests_until = Instant::now();
        (self.ahead.again, self.ahead.rests_until) = (true, Instant::now());
        self.tell_the_cards();
    }

    /// The invitations in mail may say something else now.
    fn tell_the_cards(&self) {
        if let Some((reading, _)) = &self.mails {
            // It ends only with the core.
            let _ = reading.send(reading::Input::Calendars);
        }
    }

    /// The user decided what becomes of a change that failed or asks something.
    async fn decide(&mut self, id: ItemChangeId, wish: Wish) {
        match self.done(id, wish).await {
            Ok(Done::Yes(account)) => self.engines.changed(account),
            Ok(Done::MayHaveHeard(change)) => self.emit(CalendarEvent::MayHaveHeard(change)),
            Ok(Done::MoreGoes(change)) => self.emit(CalendarEvent::MoreGoes(change)),
            Ok(Done::TooLate) => self.emit(CalendarEvent::TooLate { id }),
            Err(error) => {
                tracing::warn!(%error, "what the user decided about a change cannot be stored");
                self.emit(CalendarEvent::NotWritten { id });
            }
        }
        // Who tells people may have been answered once and for all.
        self.telling_again = self.telling.is_some();
        self.look_at_store();
    }

    async fn done(&self, id: ItemChangeId, wish: Wish) -> Result<Done, StoreError> {
        // What the guests may have got can be more than when the change was told.
        let now = waiting::read(&self.store, &self.order).await?;
        let Some(now) = now.into_iter().find(|one| one.told.id == id) else {
            return Ok(Done::TooLate);
        };
        let account = now.told.account;
        let is_done = match wish {
            Wish::Retry => {
                let is_failed = matches!(now.told.stands, Stands::Failed(_));
                if is_failed {
                    self.store.retry_item_change(id).await?;
                }
                is_failed
            }
            Wish::LetGo { knows, with } => {
                if waiting::is_news(now.told.told, knows) {
                    return Ok(Done::MayHaveHeard(Box::new(now.told)));
                }
                match self.store.let_item_change_go_with(id, with).await? {
                    LetGone::Gone => true,
                    LetGone::OnItsWay => false,
                    LetGone::MoreGoes => {
                        let now = waiting::read(&self.store, &self.order).await?;
                        let now = now.into_iter().find(|one| one.told.id == id);
                        return Ok(
                            now.map_or(Done::TooLate, |now| Done::MoreGoes(Box::new(now.told)))
                        );
                    }
                }
            }
            Wish::Decide { decision, knows } => {
                let Stands::Asks(asks) = now.told.stands else {
                    return Ok(Done::TooLate);
                };
                // The question the user saw, with the event as it was then.
                let seen = self.waiting.iter().find(|one| one.told.id == id);
                let Some(seen) = seen.filter(|seen| seen.told.stands == now.told.stands) else {
                    return Ok(Done::TooLate);
                };
                let always = self.store.telling_choices().await?;
                let call = waiting::decided(&now.call, account, asks, decision, &always);
                let Some(call) = call else {
                    return Ok(Done::TooLate);
                };
                let told = waiting::both(now.told.told, now.told.told_before);
                if waiting::is_news(told, knows) {
                    return Ok(Done::MayHaveHeard(Box::new(now.told)));
                }
                if let Decision::Tell {
                    choice,
                    always: true,
                } = decision
                    && let Asks::WhoTells {
                        account: Some(account),
                        ..
                    } = asks
                {
                    self.store.set_telling_choice(account, Some(choice)).await?;
                }
                let kept = seen.kept.clone();
                self.store.replace_item_change(id, call, kept).await?
            }
        };
        Ok(if is_done {
            Done::Yes(account)
        } else {
            Done::TooLate
        })
    }

    fn show(&mut self, request: u64, view: View, goal: Goal, fits: Fits, here: &Here) {
        let (today, week) = (here.today(), &here.week);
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
            _ => Chosen::landing(day, here.work.from),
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
            Landing::Beside(direction) => asked.stretch.next(direction, &here.week),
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

    /// Something has to be read from the store, once the hub has rested.
    fn is_behind(&self) -> bool {
        let is_looked_at = self.asked.is_some() || self.follows_events();
        self.waits_again
            || self.telling_again
            || self.forms.reads_again
            || (is_looked_at && (self.lists_again || self.reads_again))
            || (self.page.is_shown() && self.lists_again)
    }

    /// An event is looked at or written to by itself, or some are looked for.
    fn follows_events(&self) -> bool {
        !self.looks.is_empty() || !self.forms.open.is_empty() || self.finding.is_open()
    }

    /// What is remembered of meetings that came by mail goes a year after they ended: looked at once a day.
    async fn forget_old_meetings(&mut self, now: Timestamp, today: Day) {
        if self.forgot_on == Some(today) {
            return;
        }
        self.forgot_on = Some(today);
        match self.store.forget_old_meetings(now).await {
            Ok(0) => {}
            Ok(count) => tracing::debug!(count, "old meetings that came by mail are forgotten"),
            Err(error) => {
                tracing::warn!(%error, "old meetings that came by mail are forgotten another day");
            }
        }
    }

    /// Does what is due, tells what changed, and says when to look again at the latest.
    async fn turn(&mut self) -> Timestamp {
        let now = self.clock.now();
        let zone = self.clock.zone().await;
        let named = name(&zone);
        if now.jumped_since(self.seen) || named != self.engines.zone() {
            tracing::debug!("the computer slept, its clock was set, or it is in another time zone");
            self.engines.woke(&named);
            (self.reads_again, self.ahead.again) = (true, true);
        }
        let minute = |now: Now| now.wall.unix_millis().div_euclid(MINUTE);
        // "In 12 min", and whether one can join.
        self.reads_again |= self.follows_events() && minute(now) != minute(self.seen);
        self.reads_again |= self.finding.is_due();
        // A day is over since a move began.
        self.waits_again |= self.waiting.iter().any(|one| {
            let is_told = one.told.moved.as_ref().is_some_and(|moved| moved.is_late);
            !is_told && one.is_late(now.wall)
        });
        self.seen = now;
        self.read_times().await;
        let here = self.here_at(now.wall, zone);
        self.forget_old_meetings(now.wall, here.today()).await;
        self.follow_week(&here);
        if self.is_behind() && Instant::now() >= self.rests_until {
            let rest = match self.read(&here).await {
                Ok(()) => REST,
                Err(error) => {
                    tracing::warn!(%error, "the calendars cannot be read from the database");
                    (self.lists_again, self.reads_again, self.waits_again) = (true, true, true);
                    RETRY
                }
            };
            self.rests_until = Instant::now() + rest;
        }
        self.look_at_free_times(&here).await;
        let change = self.look_ahead(&here, &named).await;
        self.tell_page(&here);
        self.tell_found(&here);
        self.tell(&here);
        let wait = if self.finding.waits() {
            i64::try_from(INDEX_REST.as_millis()).unwrap_or(MINUTE)
        } else if self.asked.is_some() || self.follows_events() {
            // To the next minute.
            MINUTE - now.wall.unix_millis().rem_euclid(MINUTE)
        } else {
            LOOK_AROUND
        };
        change.min(Timestamp::from_unix_millis(
            now.wall.unix_millis().saturating_add(wait),
        ))
    }

    /// Reads the calendars from the store when something about them changed.
    async fn list(&mut self) -> Result<(), StoreError> {
        if !self.lists_again {
            return Ok(());
        }
        let mut calendars = self.store.calendars().await?;
        calendars.retain(|one| self.order.contains(&one.account));
        let (listed, new) = Listed::of(&calendars);
        for (id, look) in new {
            self.keep_look(id, look).await?;
        }
        (self.listed, self.records) = (listed, calendars);
        self.lists_again = false;
        Ok(())
    }

    /// Reads what is shown from the store.
    async fn read(&mut self, here: &Here) -> Result<(), StoreError> {
        if !self.stopped.is_empty() {
            // What was taken over from a mail by itself is nothing to decide about: the mail still says it, and its card has the button.
            self.store.let_takes_go().await?;
        }
        // What is said to have changed meanwhile is read next time.
        if std::mem::take(&mut self.waits_again) {
            let mut waiting = waiting::read(&self.store, &self.order).await?;
            for one in &mut waiting {
                let is_late = one.is_late(here.now);
                if let Some(moved) = &mut one.told.moved {
                    moved.is_late = is_late;
                }
            }
            self.tell_waiting(waiting);
            let after = details::left_to_say(&self.store, &here.wall).await?;
            if after != self.after {
                self.emit(CalendarEvent::After(after.clone()));
                self.after = after;
            }
        }
        if self.telling_again {
            self.tell_telling().await?;
        }
        if self.forms.reads_again {
            self.read_written().await?;
        }
        self.tidy_files().await;
        let is_looked_at = self.asked.is_some() || self.follows_events();
        if is_looked_at || self.page.is_shown() {
            self.list().await?;
        }
        if !is_looked_at {
            return Ok(());
        }
        self.reads_again = false;
        self.free.reads_again = true;
        self.find_events(here).await?;
        self.look_at_events(here).await?;
        self.follow_files().await?;
        self.meet_all(here, false).await?;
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
        let (mut view, from_agenda) = if asked.stretch.view == View::Month {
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
        let in_part = if view.is_cut_off {
            self.store.series_in_part().await?
        } else {
            Vec::new()
        };
        let mut list = match self.list_day {
            Some(day) => {
                let view = self.store.calendar_view(span(day, day.plus(1))).await?;
                Some((day, Stored::from(view)))
            }
            None => None,
        };
        view.written = self.forms.by_themselves();
        view.moves = self.moves();
        if let Some((_, list)) = &mut list {
            list.written.clone_from(&view.written);
            list.moves.clone_from(&view.moves);
        }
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
            in_part,
        };
        Ok(())
    }

    /// Reads the events that are looked at, and tells those that are not as they were told last.
    async fn look_at_events(&mut self, here: &Here) -> Result<(), StoreError> {
        let clients: BTreeMap<_, _> = self.engines.clients().into_iter().collect();
        let known = &self.abilities;
        let abilities = |account| {
            let moves_files = matches!(clients.get(&account), Some(Calendars::Dav(_)));
            (known.get(&account).cloned().flatten(), moves_files)
        };
        let takes_copies = self.first_calendar().is_some();
        let moves = self.moves();
        let to = |&(event, _): &(EventId, Saving)| Some((event, self.on_its_way_to(event)?));
        let goes_to: Vec<_> = moves.iter().filter_map(to).collect();
        let mut found = Vec::new();
        for (look, (key, before)) in &self.looks {
            let around = Around {
                listed: &self.listed,
                here,
                after: &self.after,
                abilities: &abilities,
                takes_copies,
                moves: &moves,
                goes_to: &goes_to,
            };
            let looked = details::look(&self.store, key, &around).await?;
            if before.as_ref() != Some(&looked) {
                found.push((*look, looked));
            }
        }
        for (look, looked) in found {
            if let Looked::At(details) = &looked {
                self.ask_abilities(details.account, clients.get(&details.account));
                self.read_words(details);
            }
            if let Some((_, told)) = self.looks.get_mut(&look) {
                *told = Some(looked.clone());
            }
            self.emit(CalendarEvent::Looked { look, looked });
        }
        Ok(())
    }

    /// The calendars of an account, when it can be asked now. Whatever is asked beside the hub comes back as an [`Answered`].
    fn client_of(&self, account: AccountId) -> Option<Client<M>> {
        let mut clients = self.engines.clients().into_iter();
        clients
            .find(|(id, _)| *id == account)
            .map(|(_, client)| client)
    }

    /// Who sends the invitations of the account whose page is open.
    async fn tell_telling(&mut self) -> Result<(), StoreError> {
        let Some((account, told)) = self.telling else {
            self.telling_again = false;
            return Ok(());
        };
        let choices = self.store.telling_choices().await?;
        self.telling_again = false;
        let choice = choices.iter().find(|(of, _)| *of == account);
        let choice = choice.map(|(_, choice)| *choice);
        let can = self.abilities.get(&account).and_then(Option::as_ref);
        let server = can.map(|can| can.invitations);
        if told != Some((server, choice)) {
            self.telling = Some((account, Some((server, choice))));
            self.emit(CalendarEvent::Telling {
                account,
                server,
                choice,
            });
        }
        Ok(())
    }

    /// Asks what an account can do, though it is known: it can be something else by now. What is known holds until then.
    fn ask_abilities_anew(&mut self, account: AccountId) {
        if let Some(client) = self.client_of(account) {
            self.ask_can(account, &client);
        }
    }

    /// Finds out what an account can do, once: a server of one's own has to be asked.
    fn ask_abilities(&mut self, account: AccountId, client: Option<&Client<M>>) {
        let Some(client) = client.filter(|_| !self.abilities.contains_key(&account)) else {
            return;
        };
        self.abilities.insert(account, None);
        self.ask_can(account, client);
    }

    fn ask_can(&self, account: AccountId, client: &Client<M>) {
        let (client, answers) = (client.clone(), self.answers.clone());
        tokio::spawn(async move {
            let can = client.abilities().await.ok();
            let _ = answers.send(Answered::Can(account, can));
        });
    }

    fn can(&mut self, account: AccountId, can: Option<CalendarAbilities>) {
        self.telling_again |= self.telling.is_some();
        if can.is_some() {
            self.abilities.insert(account, can);
            self.reads_again |= self.follows_events();
        } else if self.abilities.get(&account).is_some_and(Option::is_none) {
            // It is asked again when somebody looks at another event, or the account runs anew.
            self.abilities.remove(&account);
        }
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

    /// Tells the changes that wait, when they are not as they were told last.
    fn tell_waiting(&mut self, waiting: Vec<Waiting>) {
        let told = |all: &[Waiting]| all.iter().map(|one| one.told.clone()).collect::<Vec<_>>();
        let (before, now) = (told(&self.waiting), told(&waiting));
        let moves = self.moves();
        self.waiting = waiting;
        // What is shown says of an event that it is on its way.
        self.reads_again |= moves != self.moves();
        if before != now {
            self.emit(CalendarEvent::Changes(now.clone()));
        }
        let stopped = std::mem::take(&mut self.stopped);
        for change in now {
            let is_at_rest = !matches!(change.stands, Stands::OnItsWay { .. });
            if is_at_rest && stopped.contains(&change.id) {
                self.emit(CalendarEvent::Stopped(Box::new(change)));
            }
        }
    }

    /// The events that are on their way to another calendar, or didn't get there.
    fn moves(&self) -> Vec<(EventId, Saving)> {
        let told = self.waiting.iter().map(|one| &one.told);
        let all = told.filter_map(|one| Some((one.moved.as_ref()?, one.stands)));
        all.flat_map(|(moved, stands)| {
            let saving = match stands {
                Stands::OnItsWay { .. } => Saving::Moving,
                Stands::Asks(_) | Stands::Failed(_) => Saving::NotMoved,
            };
            moved.events.iter().map(move |event| (*event, saving))
        })
        .collect()
    }

    /// The calendar an event is on its way to: it stands there already.
    fn on_its_way_to(&self, event: EventId) -> Option<CalendarId> {
        self.waiting.iter().find_map(|one| {
            let moved = one.told.moved.as_ref()?;
            let is_it =
                matches!(one.told.stands, Stands::OnItsWay { .. }) && moved.events.contains(&event);
            moved
                .to
                .as_ref()
                .filter(|_| is_it)
                .map(|place| place.calendar)
        })
    }

    /// Tells whoever came later what waits, what is left after changes, and what was written and not sent. What isn't read yet is told once
    /// it is.
    fn tell_left_again(&self) {
        if !self.waiting.is_empty() {
            let all = self.waiting.iter().map(|one| one.told.clone());
            self.emit(CalendarEvent::Changes(all.collect()));
        }
        if !self.after.is_empty() {
            self.emit(CalendarEvent::After(self.after.clone()));
        }
        self.tell_written_again();
    }

    /// So many changes of an account go to the server by themselves.
    fn on_their_way(&self, account: AccountId) -> usize {
        let is_one = |one: &&Waiting| {
            one.told.account == account && matches!(one.told.stands, Stands::OnItsWay { .. })
        };
        self.waiting.iter().filter(is_one).count()
    }

    /// How it stands with the calendars of all accounts that have some.
    fn status(&self) -> CalendarsStatus {
        let accounts = self.order.iter().filter_map(|id| {
            let state = self.states.get(id)?;
            let status = state.status.as_ref();
            Some(AccountStatus {
                account: *id,
                trouble: state.trouble,
                is_reading: status.is_some_and(|status| status.activity == Activity::Syncing),
                is_first_load: status.is_some_and(|status| status.is_first_load),
                synced_at: status.and_then(|status| status.synced_at),
                // By the store, which knows of one that was made a moment ago without a network too.
                waiting: self.on_their_way(*id),
            })
        });
        CalendarsStatus {
            accounts: accounts
                .filter(|one| one.trouble != Some(Trouble::NoCalendar))
                .collect(),
            in_part: self.material.in_part.clone(),
        }
    }

    /// Tells what is not as it was told last.
    fn tell(&mut self, here: &Here) {
        if self.asked.is_none() || self.material.view.is_none() {
            return;
        }
        self.tell_calendars();
        let status = self.status();
        if self.told.status.as_ref() != Some(&status) {
            self.emit(CalendarEvent::Status(status.clone()));
            self.told.status = Some(status);
        }
        let (Some(asked), Some(stored)) = (&self.asked, &self.material.view) else {
            return;
        };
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
            known: self.known(&stored.not_here, &self.material.kept_at, now),
            troubles,
        }
    }

    /// What is known of the days that are shown: `not_here` are the calendars that are missing in them, and `kept_at` the accounts of which only
    /// what the agenda had kept is there.
    fn known(
        &self,
        not_here: &[CalendarId],
        kept_at: &BTreeMap<AccountId, Timestamp>,
        now: Timestamp,
    ) -> Known {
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
            kept_at.contains_key(&account) || own.any(|one| !not_here.contains(&one.id))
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
            let read_at = match kept_at.get(&id) {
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

/// When the calendars of an account were read last, as it was said before.
fn before_at(status: Option<&CalendarStatus>) -> Option<Timestamp> {
    status.and_then(|status| status.synced_at)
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
