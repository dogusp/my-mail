//! The events and contacts of an import: into a calendar, or a group of contacts, made for them, and out again.
//!
//! What is made of each is a waiting change like the user's own ([`Homes`](super::homes::Homes)), stored together with how far the thing is
//! (`my_mail_store`, `imports/things.rs`). A run feeds the engines a few at a time and waits for what became of them: it can be cut off
//! anywhere, and the next one goes on from the store.
//!
//! - **Nobody is invited.** Every call says that nobody is to hear of it, and where a server would write all the same the guests stand in
//!   the description (`my_mail_provider::calendar::bring_event`).
//! - **A series comes in by steps**: itself, then each time of it that was called off or is different. The same file gives the same steps,
//!   so a run that comes later knows which one is next.
//! - **Events and contacts hold up neither each other nor the mail.**

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_import::items::Item;
use my_mail_import::{GivenItem, ItemNow, Loss, ReadError};
use my_mail_model::{
    CalendarCall, CalendarWork, ContactCall, ContactCard, ContactGroups, ContactWork, EventCall,
    EventDraft, EventSeen, EventWish, EventWork, GroupKey, Kept, NewItemKey, OccurrenceKey,
    RemoteId, Telling, Timestamp,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{BroughtInto, bring_event};
use my_mail_provider::contacts::bring_contact;
use my_mail_store::{
    FileText, ImportKind, ImportTarget, ImportThing, ItemCall, LossToAdd, MadeThing, NewItemChange,
    StoreError, TargetState, ThingSent, ThingStep,
};
use tokio::sync::Mutex;

use super::choice::{self, Rules};
use super::homes::{CalendarHome, ContactHome, Takes};
use super::look::{self, Files, Opened};
use super::losses::{self, ImportLossKind};
use super::run::{Run, Stop};
use super::wait::{Hold, ImportReason, quarter};
use super::way::Way;

/// So many changes are on their way at once.
const MOST: u64 = 8;

/// So long is waited for what the engines do, at first and at most.
const REST: Duration = Duration::from_millis(250);
const LONGEST_REST: Duration = Duration::from_secs(5);

/// After so long without anything new the account is asked whether it is there at all, in milliseconds.
const QUIET: i64 = 60_000;

/// After so many of those the server does not do its part, whatever it says.
const MOST_QUIET: u32 = 4;

/// The most letters of a title or a name in the list of what is missing.
const TITLE: usize = 200;

/// What the name of a calendar or a group can be.
const RULES: Rules = Rules {
    separator: None,
    levels: 1,
    bytes: 200,
};

/// After so many in a row that a server was asked for and did not make, it is not one of them that is wrong.
const MOST_REFUSED: u64 = 8;

pub(super) const KINDS: [ImportKind; 2] = [ImportKind::Calendar, ImportKind::Contacts];

/// The word for what does not come in at all.
const fn not_in(kind: ImportKind) -> ImportLossKind {
    match kind {
        ImportKind::Contacts => ImportLossKind::Contacts,
        _ => ImportLossKind::Calendar,
    }
}

/// An account, as far as one kind of thing is concerned.
enum Home {
    Events(Arc<CalendarHome>),
    People(Arc<ContactHome>),
}

/// Where in it.
enum Into {
    Calendar(Arc<CalendarHome>, RemoteId),
    Contacts(Arc<ContactHome>, Option<GroupKey>),
}

/// One step of what is made of a thing.
#[derive(Debug, Clone)]
enum Act {
    Event(Box<EventDraft>),
    /// This time of it does not take place.
    Off(OccurrenceKey),
    /// This time of it is different.
    Apart(OccurrenceKey, Box<EventWish>),
    Contact(Box<ContactCard>),
}

/// What is made of a thing: each step with the part of it that it is about, and what is lost.
#[derive(Debug, Clone, Default)]
struct Recipe {
    acts: Vec<(u32, Act)>,
    lost: Vec<LossToAdd>,
}

/// What is told of a thing.
#[derive(Clone)]
struct About {
    thing: ImportThing,
    title: Option<String>,
    date: Option<Timestamp>,
}

impl About {
    fn loss(&self, kind: ImportLossKind, count: u64, name: Option<String>) -> LossToAdd {
        let title = self.title.as_ref().map(|title| {
            let title: String = title.trim().chars().take(TITLE).collect();
            FileText::new(title)
        });
        let title = title.filter(|title| !title.as_str().is_empty());
        // A stranger's word can be as long as the file.
        let name = name.map(|name| name.chars().take(TITLE).collect());
        losses::of_thing(&self.thing, (title, self.date), kind, count, name)
    }
}

/// How long nothing has happened.
struct Quiet {
    since: Timestamp,
    seen: Option<(u64, u64)>,
    rest: Duration,
    /// How often the account was asked.
    times: u32,
}

impl Quiet {
    const fn new(now: Timestamp) -> Self {
        Self {
            since: now,
            seen: None,
            rest: REST,
            times: 0,
        }
    }

    fn begin_again(&mut self, now: Timestamp) {
        (self.since, self.rest, self.times) = (now, REST, 0);
    }
}

/// What the file of a thing gives, as steps for one account.
fn recipe(
    given: GivenItem,
    mut about: About,
    home: &Into,
    now: &ItemNow,
) -> Result<Recipe, Box<LossToAdd>> {
    let (item, more) = given.take();
    let is_not_in = |about: &About| Box::new(about.loss(not_in(about.thing.kind), 1, None));
    let mut lost: Vec<(ImportLossKind, u64, Option<String>)> = Vec::new();
    let mut acts = Vec::new();
    match (item, home) {
        (
            Item::Event {
                calendar, losses, ..
            },
            Into::Calendar(home, _),
        ) => {
            lost.extend(losses.into_iter().map(losses::of_item));
            let into = BroughtInto {
                can: &home.can,
                habits: home.habits,
                addresses: &now.addresses,
                zone: &now.zone,
            };
            let mut parts = 0;
            for series in &calendar.series {
                let event = series.any();
                about.title = event.map(my_mail_ical::Event::summary);
                let bounds = series.bounds(&now.zone);
                about.date =
                    bounds.map(|(start, _)| Timestamp::from_unix_millis(start.as_millisecond()));
                let (brought, missing) = bring_event(series, &into).map_err(|error| {
                    tracing::debug!(%error, "an event cannot be brought in");
                    is_not_in(&about)
                })?;
                lost.extend(missing.into_iter().map(losses::of_event));
                for event in brought {
                    let part = parts;
                    parts += 1;
                    acts.push((part, Act::Event(event.draft)));
                    acts.extend(event.off.into_iter().map(|key| (part, Act::Off(key))));
                    let apart = event.apart.into_iter();
                    acts.extend(apart.map(|(key, wish)| (part, Act::Apart(key, Box::new(wish)))));
                }
            }
        }
        (Item::Contact { contact, losses }, Into::Contacts(home, _)) => {
            lost.extend(losses.into_iter().map(losses::of_item));
            about.title = Some(contact.full_name());
            let (card, is_less) = bring_contact(&contact, &home.can);
            // A group of the source is none of its people, who come in by themselves.
            if !contact.is_group() && !card.is_nobody() {
                about.title = Some(card.shown_name());
                acts.push((0, Act::Contact(Box::new(card))));
            }
            if is_less {
                lost.push((ImportLossKind::Something, 1, None));
            }
        }
        _ => {}
    }
    if acts.is_empty() {
        return Err(is_not_in(&about));
    }
    let more = more.into_iter();
    lost.extend(more.map(|Loss { what, name }| (what.into(), 1, name)));
    // The reader and the way into the account can say the same.
    let mut said = HashSet::new();
    lost.retain(|own| said.insert(own.clone()));
    let lost = lost.into_iter();
    let lost = lost.map(|(kind, count, name)| about.loss(kind, count, name));
    Ok(Recipe {
        acts,
        lost: lost.collect(),
    })
}

/// What stands in the list for a thing that could not be read; an error when it is about more than this one.
fn unread(error: &ReadError) -> Result<ImportLossKind, ImportReason> {
    Ok(match error {
        ReadError::Source(error) => return Err(look::reason(error)),
        ReadError::Output(_) => return Err(ImportReason::Disk),
        ReadError::Stopped => ImportLossKind::Stopped,
        ReadError::TooLarge => ImportLossKind::TooLarge,
        ReadError::TotalReached => ImportLossKind::TooMuch,
        _ => ImportLossKind::Damaged,
    })
}

impl<W: Way, F: Files> Run<W, F> {
    async fn thing_target(&self, kind: ImportKind) -> Result<Option<ImportTarget>, StoreError> {
        let targets = self.job.store.import_targets(self.id).await?;
        Ok(targets.into_iter().find(|target| target.kind == kind))
    }

    /// The account, as far as this kind is concerned; `None` when it has no place for it.
    async fn home(&mut self, kind: ImportKind) -> Result<Option<Home>, Stop> {
        let homes = Arc::clone(&self.job.homes);
        let account = self.job.account;
        let fault = match kind {
            ImportKind::Contacts => match homes.contacts(account).await {
                Takes::Yes(home) => return Ok(Some(Home::People(Arc::new(home)))),
                Takes::Never => return Ok(None),
                Takes::Permission => ErrorKind::PermissionMissing.into(),
                Takes::NotNow(fault) => fault,
            },
            _ => match homes.calendars(account).await {
                Takes::Yes(home) => return Ok(Some(Home::Events(Arc::new(home)))),
                Takes::Never => return Ok(None),
                Takes::Permission => ErrorKind::PermissionMissing.into(),
                Takes::NotNow(fault) => fault,
            },
        };
        Err(self.fault(fault))
    }

    /// Waits a moment for the engines. When nothing at all happens for long, the account is asked why.
    async fn rest(
        &mut self,
        kind: ImportKind,
        quiet: &mut Quiet,
        seen: (u64, u64),
    ) -> Result<(), Stop> {
        if quiet.seen != Some(seen) {
            quiet.seen = Some(seen);
            quiet.begin_again(self.now());
        }
        self.sleep(quiet.rest).await?;
        quiet.rest = (quiet.rest * 2).min(LONGEST_REST);
        if self.now().unix_millis() - quiet.since.unix_millis() >= QUIET {
            if self.home(kind).await?.is_none() {
                return Err(self.fault(ErrorKind::PermissionMissing.into()));
            }
            quiet.times += 1;
            if quiet.times >= MOST_QUIET {
                return Err(self.fault(ErrorKind::ServiceUnavailable.into()));
            }
            // It is there: what they go into may be gone, or the word was lost.
            self.job.homes.look_again(kind);
            self.job.homes.changed(self.job.account, kind);
            quiet.since = self.now();
        }
        Ok(())
    }

    fn change(&self, call: ItemCall, kept: Option<Kept>) -> NewItemChange {
        NewItemChange {
            account: self.job.account,
            call,
            kept,
        }
    }

    // ----- In -----

    /// Counts what became of the events and contacts, and tells when that is something new.
    pub(super) async fn count_things(&mut self) -> Result<(), Stop> {
        let targets = self.job.store.import_targets(self.id).await?;
        let (mut done, mut all) = (0, 0);
        for target in targets {
            all += target.chosen;
            done += target
                .chosen
                .saturating_sub(target.sums.waiting + target.sums.asked);
        }
        let before = std::mem::replace(&mut self.things, (done, all));
        if before == self.things {
            return Ok(());
        }
        let result = &self.result;
        let mail = result.there + result.already + result.failed + result.unsure;
        if before.1 == all
            && let Some(quarter) = quarter(mail + before.0, mail + done, self.messages + all)
        {
            self.quarter = Some(quarter);
        }
        self.has_new_things = true;
        self.tell();
        Ok(())
    }

    /// Brings in what waits of both kinds. One that has to wait does not hold up the other, and is told at the end.
    pub(super) async fn bring_things(&mut self, source: &Mutex<F::Open>) -> Result<(), Stop> {
        let mut first = None;
        for kind in KINDS {
            match self.bring_kind(kind, source).await {
                Ok(()) => {}
                Err(Stop::Hold(hold)) => {
                    first.get_or_insert(hold);
                }
                Err(stop) => return Err(stop),
            }
        }
        first.map_or(Ok(()), |hold| Err(Stop::Hold(hold)))
    }

    async fn bring_kind(&mut self, kind: ImportKind, source: &Mutex<F::Open>) -> Result<(), Stop> {
        let store = self.job.store.clone();
        store.settle_import_things(self.id).await?;
        let Some(target) = self.thing_target(kind).await? else {
            return Ok(());
        };
        if target.sums.waiting + target.sums.asked == 0 {
            return self.count_things().await;
        }
        let into = if let Some(home) = self.home(kind).await? {
            Some(self.make_target(kind, home).await?)
        } else {
            self.none_comes_in(kind).await?;
            None
        };
        let addresses = store.account_addresses(self.job.account).await?;
        let addresses = addresses.iter();
        let now = ItemNow {
            addresses: addresses
                .map(|own| my_mail_ical::Address::mailbox(own))
                .collect(),
            // Not the time of this run: every run makes the same of a file.
            at: jiff::Timestamp::from_millisecond(self.job.import.created_at.unix_millis())
                .unwrap_or_default(),
            zone: TimeZone::system(),
        };
        let mut known = HashMap::new();
        let mut quiet = Quiet::new(self.now());
        let mut refused = (target.sums.there, target.sums.unsure);
        loop {
            if self.is_leaving() {
                return Err(Stop::Left);
            }
            store.settle_import_things(self.id).await?;
            self.count_things().await?;
            let Some(target) = self.thing_target(kind).await? else {
                return Ok(());
            };
            let (waiting, asked) = (target.sums.waiting, target.sums.asked);
            if target.sums.there != refused.0 {
                refused = (target.sums.there, target.sums.unsure);
            }
            if waiting > 0 && target.sums.unsure >= refused.1 + MOST_REFUSED {
                self.refuses_everything(kind, &target).await?;
                refused.1 = target.sums.unsure;
                continue;
            }
            if waiting + asked == 0 {
                return Ok(());
            }
            let free = u32::try_from(MOST.saturating_sub(asked)).unwrap_or(0);
            let mut has_sent = false;
            if let Some(into) = into.as_ref().filter(|_| free > 0) {
                let next = store.waiting_import_things(self.id, kind, free).await?;
                for thing in next {
                    has_sent |= self
                        .send_thing(thing, into, source, &now, &mut known)
                        .await?;
                }
            }
            if has_sent {
                self.job.misses = 0;
                self.job.homes.changed(self.job.account, kind);
                quiet.begin_again(self.now());
            } else if asked == 0 && into.is_some() {
                // Those could not come in: the next ones need not wait.
                continue;
            }
            self.rest(kind, &mut quiet, (waiting, asked)).await?;
        }
    }

    /// The server makes none of them. Either what they go into is gone, and with it the wish for them, or it has to be looked into.
    async fn refuses_everything(
        &mut self,
        kind: ImportKind,
        target: &ImportTarget,
    ) -> Result<(), Stop> {
        let calendar = target.remote_id.as_deref().and_then(|id| id.parse().ok());
        if let (ImportKind::Calendar, Some(calendar)) = (kind, calendar) {
            let homes = Arc::clone(&self.job.homes);
            match homes.is_empty(self.job.account, &calendar).await {
                Err(fault) if fault.kind == ErrorKind::NotFound => {
                    tracing::info!("the calendar of an import is gone");
                    homes.look_again(kind);
                    return self.none_comes_in(kind).await;
                }
                Err(fault) => return Err(self.fault(fault)),
                Ok(_) => {}
            }
        }
        tracing::info!("a server refuses one after the other; the import waits");
        Err(Stop::Hold(Hold {
            reason: ImportReason::Refusing,
            until: None,
        }))
    }

    /// Nothing of this kind that still waits comes in, as there is no place for it.
    async fn none_comes_in(&mut self, kind: ImportKind) -> Result<(), Stop> {
        let word = not_in(kind).code().to_owned();
        let store = &self.job.store;
        store.fail_import_things(self.id, kind, word).await?;
        Ok(())
    }

    /// Makes the calendar or the group, once, and waits until it is there.
    async fn make_target(&mut self, kind: ImportKind, home: Home) -> Result<Into, Stop> {
        let store = self.job.store.clone();
        let mut has_tried = false;
        let mut quiet = Quiet::new(self.now());
        loop {
            if self.is_leaving() {
                return Err(Stop::Left);
            }
            store.settle_import_things(self.id).await?;
            let target = self.thing_target(kind).await?.ok_or(Stop::Left)?;
            match target.state {
                TargetState::There => {
                    self.has_new_things = true;
                    return into(home, &target).ok_or(Stop::Left);
                }
                TargetState::Removed => return Err(Stop::Left),
                TargetState::Wanted if has_tried => return Err(Stop::Left),
                TargetState::Asked => {}
                TargetState::Refused if has_tried => {
                    return Err(Stop::Hold(Hold {
                        reason: ImportReason::Refusing,
                        until: None,
                    }));
                }
                TargetState::Wanted | TargetState::Refused => {
                    has_tried = true;
                    match self.ask_for_target(&home, &target).await? {
                        ThingSent::Go => {
                            self.job.homes.changed(self.job.account, kind);
                            quiet.begin_again(self.now());
                        }
                        // A group that is only a name is there already.
                        ThingSent::Gone => continue,
                        ThingSent::NotNow => return Err(Stop::Left),
                    }
                }
            }
            self.rest(kind, &mut quiet, (0, 0)).await?;
        }
    }

    /// Has it made, under a name nothing else has. [`ThingSent::Gone`]: nobody had to be asked.
    async fn ask_for_target(&self, home: &Home, target: &ImportTarget) -> Result<ThingSent, Stop> {
        let store = &self.job.store;
        let at = self.now();
        let key = NewItemKey::random(at);
        match home {
            Home::Events(home) => {
                let taken = home.calendars.iter().map(|(_, name)| name.as_str());
                let name = choice::free_name(target.name.as_str(), taken, &RULES);
                let work = CalendarWork::Create {
                    key,
                    name: name.clone(),
                    colour: None,
                    known: home.calendars.iter().map(|(id, _)| id.clone()).collect(),
                };
                let call = ItemCall::Calendar(CalendarCall { work, at });
                let (kind, name) = (ImportKind::Calendar, FileText::new(name));
                let sent = store
                    .make_import_target(self.id, kind, name, self.change(call, None))
                    .await?;
                // An account whose calendars were never read has none to put it beside.
                Ok(match sent {
                    ThingSent::Gone => ThingSent::NotNow,
                    sent => sent,
                })
            }
            Home::People(home) => {
                let groups = store.contact_groups().await?;
                let own = groups
                    .iter()
                    .filter(|group| group.account == self.job.account);
                let taken = own.map(|group| group.name.as_str());
                let name = choice::free_name(target.name.as_str(), taken, &RULES);
                let place = home.place.clone();
                match home.can.groups {
                    ContactGroups::Names | ContactGroups::None => {
                        // Without groups they go into the address book as they are.
                        let has_groups = home.can.groups == ContactGroups::Names;
                        let name = if has_groups { name } else { String::new() };
                        let named = store.name_import_group(self.id, FileText::new(name), place);
                        named.await?;
                        Ok(ThingSent::Gone)
                    }
                    ContactGroups::Items | ContactGroups::Either => {
                        let work = ContactWork::CreateGroup {
                            key,
                            name: name.clone(),
                            members: Vec::new(),
                        };
                        let call = ItemCall::Contact(ContactCall { place, work, at });
                        let (kind, name) = (ImportKind::Contacts, FileText::new(name));
                        let sent = store
                            .make_import_target(self.id, kind, name, self.change(call, None))
                            .await?;
                        Ok(match sent {
                            ThingSent::Gone => ThingSent::NotNow,
                            sent => sent,
                        })
                    }
                }
            }
        }
    }

    /// Reads a thing and says what is to be made of it, or why nothing is.
    async fn read_thing(
        &mut self,
        thing: ImportThing,
        into: &Into,
        source: &Mutex<F::Open>,
        now: &ItemNow,
    ) -> Result<Result<Recipe, Box<LossToAdd>>, Stop> {
        let given = source
            .lock()
            .await
            .read_item(thing.shelf, thing.at, now)
            .await;
        let about = About {
            thing,
            title: None,
            date: None,
        };
        let given = match given {
            Ok(given) => given,
            Err(error) => {
                return match unread(&error) {
                    Ok(kind) => Ok(Err(Box::new(about.loss(kind, 1, None)))),
                    Err(reason) => Err(Stop::Hold(self.on_files(reason))),
                };
            }
        };
        let (into, now) = (into.clone(), now.clone());
        let broken = about.clone();
        let made = tokio::task::spawn_blocking(move || recipe(given, about, &into, &now)).await;
        // One that ended the work on it is as good as damaged, and the others come in.
        let damaged = || Err(Box::new(broken.loss(ImportLossKind::Damaged, 1, None)));
        Ok(made.unwrap_or_else(|_| damaged()))
    }

    /// Stores the next step of a thing. Says whether an engine has something to do by it.
    async fn send_thing(
        &mut self,
        thing: ImportThing,
        into: &Into,
        source: &Mutex<F::Open>,
        now: &ItemNow,
        known: &mut HashMap<i64, Recipe>,
    ) -> Result<bool, Stop> {
        let store = self.job.store.clone();
        let recipe = match known.remove(&thing.id) {
            Some(recipe) => recipe,
            None => match self.read_thing(thing, into, source, now).await? {
                Ok(recipe) => recipe,
                Err(loss) if thing.step == 0 => {
                    store.fail_import_thing(self.id, thing.id, *loss).await?;
                    return Ok(false);
                }
                // It is in, as far as it came.
                Err(_) => {
                    let steps = thing.step.saturating_add(1);
                    store.skip_import_step(self.id, thing.id, steps).await?;
                    return Ok(false);
                }
            },
        };
        let steps = u32::try_from(recipe.acts.len()).unwrap_or(u32::MAX);
        let act = recipe.acts.get(thing.step as usize).cloned();
        let change = match act {
            Some((part, act)) => {
                let change = self.change_for(thing.id, part, act, into).await?;
                change.map(|change| (part, change))
            }
            None => None,
        };
        let Some((part, change)) = change else {
            store.skip_import_step(self.id, thing.id, steps).await?;
            return Ok(false);
        };
        let step = ThingStep {
            thing: thing.id,
            step: thing.step,
            steps,
            part,
            change,
            lost: if thing.step == 0 {
                recipe.lost.clone()
            } else {
                Vec::new()
            },
        };
        match store.send_import_thing(self.id, step).await? {
            ThingSent::Go => {
                if thing.step.saturating_add(1) < steps {
                    known.insert(thing.id, recipe);
                }
                Ok(true)
            }
            ThingSent::NotNow => Err(Stop::Left),
            // The calendar or the address book is gone: whoever deleted it does not want the rest in it.
            ThingSent::Gone if thing.step == 0 => {
                self.none_comes_in(thing.kind).await?;
                Ok(false)
            }
            ThingSent::Gone => {
                store.skip_import_step(self.id, thing.id, steps).await?;
                Ok(false)
            }
        }
    }

    /// The change for one step; `None` when what it is about never came in.
    async fn change_for(
        &self,
        thing: i64,
        part: u32,
        act: Act,
        into: &Into,
    ) -> Result<Option<NewItemChange>, StoreError> {
        let at = self.now();
        let key = NewItemKey::random(at);
        let (seen, work) = match (act, into) {
            (Act::Contact(card), Into::Contacts(home, group)) => {
                let work = ContactWork::Create {
                    key,
                    card,
                    groups: group.iter().cloned().collect(),
                };
                let place = home.place.clone();
                let call = ItemCall::Contact(ContactCall { place, work, at });
                return Ok(Some(self.change(call, None)));
            }
            (Act::Event(draft), Into::Calendar(_, calendar)) => {
                let work = EventWork::Create { key, draft };
                return Ok(Some(self.change(event_call(calendar, work, at), None)));
            }
            (Act::Off(occurrence), Into::Calendar(..)) => (occurrence, None),
            (Act::Apart(occurrence, wish), Into::Calendar(..)) => (occurrence, Some(wish)),
            _ => return Ok(None),
        };
        let Into::Calendar(_, calendar) = into else {
            return Ok(None);
        };
        let made = self.job.store.import_part(self.id, thing, part).await?;
        let Some((id, kept)) = made else {
            return Ok(None);
        };
        let seen = EventSeen {
            id,
            occurrence: Some(seen),
        };
        let work = match work {
            // One time of a series that was made just now: a change of it takes nothing from the others.
            Some(wish) => EventWork::Change {
                seen,
                wish,
                loses: Box::default(),
            },
            None => EventWork::Delete {
                seen,
                note: String::new(),
            },
        };
        Ok(Some(self.change(event_call(calendar, work, at), kept)))
    }

    // ----- Stopping -----

    /// Takes back what no server was asked for, and waits for the rest: the number that is told would be wrong without it. When only the user
    /// could let it go on, it stays with the account as any change that waits, and the import doesn't know what becomes of it.
    pub(super) async fn withdraw_things(&mut self) -> Result<(), Stop> {
        let mut quiet = Quiet::new(self.now());
        loop {
            let left = self.job.store.withdraw_import_things(self.id).await?;
            if left == 0 {
                return self.count_things().await;
            }
            let kind = self.kind_on_its_way().await?;
            match self.rest(kind, &mut quiet, (left, 0)).await {
                Ok(()) => {}
                Err(Stop::Hold(hold)) if hold.needs_the_user() => {
                    let store = self.job.store.clone();
                    store.leave_import_things(self.id, kind).await?;
                }
                Err(stop) => return Err(stop),
            }
        }
    }

    /// Waits for changes of either kind.
    async fn wait_for_calls(&mut self, quiet: &mut Quiet, left: u64) -> Result<(), Stop> {
        let kind = self.kind_on_its_way().await?;
        self.rest(kind, quiet, (left, 0)).await
    }

    /// Which kind is on its way: events before contacts.
    async fn kind_on_its_way(&self) -> Result<ImportKind, StoreError> {
        let targets = self.job.store.import_targets(self.id).await?;
        let on_its_way = KINDS.into_iter().find(|kind| {
            targets.iter().any(|target| {
                target.kind == *kind
                    && (target.sums.asked > 0 || target.state == TargetState::Asked)
            })
        });
        let first = || targets.first().map_or(ImportKind::Calendar, |own| own.kind);
        Ok(on_its_way.unwrap_or_else(first))
    }

    // ----- Out again -----

    /// Takes out what came in as the server gave it, and the calendar or the group when nothing else is in it. What somebody changed since
    /// stays, and is counted.
    pub(super) async fn take_things_out(&mut self) -> Result<(), Stop> {
        let targets = self.job.store.import_targets(self.id).await?;
        if targets.is_empty() {
            return Ok(());
        }
        self.take_out_all(&targets).await?;
        for target in self.job.store.import_targets(self.id).await? {
            if target.state != TargetState::There {
                continue;
            }
            let store = self.job.store.clone();
            let is_in_use = match self.way_out(&target).await? {
                WayOut::Deletion(change) => {
                    let sent = store.remove_import_target(self.id, target.kind, *change);
                    if sent.await? {
                        self.job.homes.changed(self.job.account, target.kind);
                    }
                    continue;
                }
                WayOut::Nothing => continue,
                WayOut::InUse => true,
                WayOut::Gone => false,
            };
            let noted = store.note_import_target(self.id, target.kind, is_in_use);
            noted.await?;
        }
        self.wait_for_all().await?;
        self.has_new_things = true;
        self.tell();
        Ok(())
    }

    async fn take_out_all(&mut self, targets: &[ImportTarget]) -> Result<(), Stop> {
        let store = self.job.store.clone();
        let mut quiet = Quiet::new(self.now());
        loop {
            if self.is_leaving() {
                return Err(Stop::Left);
            }
            store.settle_import_things(self.id).await?;
            let asked = store.import_calls(self.id).await?;
            let free = u32::try_from(MOST.saturating_sub(asked)).unwrap_or(0);
            let made = store.import_things_to_remove(self.id, free.max(1)).await?;
            if made.is_empty() && asked == 0 {
                return Ok(());
            }
            let mut kinds = Vec::new();
            for own in made.into_iter().take(free as usize) {
                let kind = own.kind;
                let target = targets.iter().find(|target| target.kind == kind);
                let change = target.and_then(|target| self.deletion(&own, target));
                if change.is_some() && !kinds.contains(&kind) {
                    kinds.push(kind);
                }
                store.remove_import_thing(self.id, own, change).await?;
            }
            self.has_new_things = true;
            self.tell();
            if kinds.is_empty() && asked == 0 {
                continue;
            }
            for kind in &kinds {
                self.job.homes.changed(self.job.account, *kind);
            }
            if !kinds.is_empty() {
                quiet.begin_again(self.now());
            }
            self.wait_for_calls(&mut quiet, asked).await?;
        }
    }

    async fn wait_for_all(&mut self) -> Result<(), Stop> {
        let mut quiet = Quiet::new(self.now());
        loop {
            self.job.store.settle_import_things(self.id).await?;
            let left = self.job.store.import_calls(self.id).await?;
            if left == 0 {
                return Ok(());
            }
            self.wait_for_calls(&mut quiet, left).await?;
        }
    }

    /// How a thing goes again; `None` when nobody knows what it is at the server, or what it was when it came in: whether somebody changed it
    /// since could not be told, so it stays. What is known goes with the deletion, and right before that the provider holds the server's
    /// version against it.
    fn deletion(&self, own: &MadeThing, target: &ImportTarget) -> Option<NewItemChange> {
        let (id, kept) = (own.remote_id.clone()?, own.kept.clone()?);
        let at = self.now();
        let call = if own.kind == ImportKind::Contacts {
            ItemCall::Contact(ContactCall {
                place: target.place.clone()?,
                work: ContactWork::Delete { id },
                at,
            })
        } else {
            let calendar: RemoteId = target.remote_id.as_deref()?.parse().ok()?;
            let seen = EventSeen {
                id,
                occurrence: None,
            };
            let note = String::new();
            event_call(&calendar, EventWork::Delete { seen, note }, at)
        };
        Some(self.change(call, Some(kept)))
    }

    /// How the calendar or the group goes again. The server only knows what arrived there: what the user has on its way is for the store to
    /// see, in the step that stores this ([`Store::remove_import_target`]).
    ///
    /// [`Store::remove_import_target`]: my_mail_store::Store::remove_import_target
    async fn way_out(&mut self, target: &ImportTarget) -> Result<WayOut, Stop> {
        let id: Option<RemoteId> = target.remote_id.as_deref().and_then(|id| id.parse().ok());
        let Some(id) = id.filter(|_| !target.is_only_named) else {
            return Ok(WayOut::Nothing);
        };
        let (account, at) = (self.job.account, self.now());
        if target.kind == ImportKind::Contacts {
            let (key, store) = (GroupKey::Item(id), &self.job.store);
            for group in store.contact_groups().await? {
                if group.account != account {
                    continue;
                }
                let open = store.open_contact_group(group.id).await?;
                let Some(open) = open.filter(|open| open.key == key) else {
                    continue;
                };
                if group.people > 0 || !open.members.is_empty() {
                    return Ok(WayOut::InUse);
                }
                let Some(place) = target.place.clone() else {
                    return Ok(WayOut::Nothing);
                };
                let work = ContactWork::DeleteGroup {
                    group: key,
                    members: Vec::new(),
                };
                let call = ItemCall::Contact(ContactCall { place, work, at });
                return Ok(WayOut::Deletion(Box::new(self.change(call, None))));
            }
            return Ok(WayOut::Gone);
        }
        let homes = Arc::clone(&self.job.homes);
        match homes.is_empty(account, &id).await {
            Ok(true) => {
                let work = CalendarWork::Delete { calendar: id };
                let call = ItemCall::Calendar(CalendarCall { work, at });
                Ok(WayOut::Deletion(Box::new(self.change(call, None))))
            }
            Ok(false) => Ok(WayOut::InUse),
            Err(fault) if fault.kind == ErrorKind::NotFound => Ok(WayOut::Gone),
            Err(fault) => Err(self.fault(fault)),
        }
    }
}

/// What becomes of the calendar or the group of an import when what came in is out again.
enum WayOut {
    /// This deletes it.
    Deletion(Box<NewItemChange>),
    /// Something is in it.
    InUse,
    /// Somebody deleted it already.
    Gone,
    /// It is a group that is only a name on its contacts, or nobody knows where it is.
    Nothing,
}

impl Clone for Into {
    fn clone(&self) -> Self {
        match self {
            Self::Calendar(home, id) => Self::Calendar(Arc::clone(home), id.clone()),
            Self::Contacts(home, group) => Self::Contacts(Arc::clone(home), group.clone()),
        }
    }
}

/// Where everything goes, once it is there.
fn into(home: Home, target: &ImportTarget) -> Option<Into> {
    match home {
        Home::Events(home) => {
            let id = target.remote_id.as_deref()?.parse().ok()?;
            Some(Into::Calendar(home, id))
        }
        Home::People(home) => {
            let name = target.remote_id.clone()?;
            let group = match (target.is_only_named, name.as_str()) {
                (true, "") => None,
                (true, _) => Some(GroupKey::Name(name)),
                (false, _) => Some(GroupKey::Item(name.parse().ok()?)),
            };
            // The address book it was made in, whatever is the main one by now.
            let place = target.place.clone().unwrap_or_else(|| home.place.clone());
            let home = ContactHome {
                place,
                can: home.can,
            };
            Some(Into::Contacts(Arc::new(home), group))
        }
    }
}

/// A call nobody hears of.
fn event_call(calendar: &RemoteId, work: EventWork, at: Timestamp) -> ItemCall {
    ItemCall::Event(EventCall {
        calendar: calendar.clone(),
        work,
        telling: Telling::Nobody,
        at,
    })
}
