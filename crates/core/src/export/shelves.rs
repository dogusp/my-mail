//! The calendars and contacts of an export that runs, after its mail: each becomes one file.
//!
//! - A file is written under a name of my-mail's own, read again and counted, and only then it gets its name. So a file that was cut off
//!   never looks like a whole one, wherever my-mail ends.
//! - One that is cut off is begun again: a calendar is small beside a mailbox.
//! - **Nothing is left out in silence**: what a file can't hold is counted and named, and so is what the server does not have yet.

use std::io::{self, ErrorKind as Io};
use std::path::{Path, PathBuf};
use std::time::Duration;

use my_mail_import::items::{SaveError, Saving};
use my_mail_model::{AccountId, CalendarId, RemoteId, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::SaveLoss;
use my_mail_provider::contacts::ContactLoss;
use my_mail_store::{
    ExportShelf, ExportShelfState, FileText, ItemCall, MAX_SHELF_LOSSES, SavedShelf, ShelfLoss,
    WaitingItem,
};

use super::disk::{self, blocking};
use super::names;
use super::run::{Leave, PAUSE, Run, SLOW_TRIES, SPARE, Stop, TRIES, told};
use super::source::Source;
use super::things::{Portion, Reading, Thing, Unread};
use super::view::{ExportLoss, ExportReason, ExportThingLoss};
use crate::import::wait;

/// So often a server that has no time, or is not reached, is asked again for the same portion. Then the export waits, and the file is begun
/// again.
const MISSES: u32 = 6;

/// Why there is no file of a shelf.
enum Miss {
    /// It is named.
    Lost(ExportLoss),
    /// It is about everything.
    Stop(Stop),
}

impl From<Stop> for Miss {
    fn from(stop: Stop) -> Self {
        Self::Stop(stop)
    }
}

impl From<my_mail_store::StoreError> for Miss {
    fn from(error: my_mail_store::StoreError) -> Self {
        Self::Stop(error.into())
    }
}

/// What goes into one file.
struct Contents {
    things: Vec<Thing>,
    /// What is known to be missing before anything is read.
    losses: Vec<ShelfLoss>,
}

/// What is not in a file so far.
#[derive(Default)]
struct Lost {
    unreadable: u64,
    count: u64,
    named: Vec<ShelfLoss>,
}

impl Lost {
    fn add(&mut self, loss: ShelfLoss) {
        self.count += 1;
        if self.named.len() < MAX_SHELF_LOSSES {
            self.named.push(loss);
        }
    }

    /// Takes what is not in `portion`.
    fn take(&mut self, portion: &mut Portion) {
        let mut unreadable = 0;
        match portion {
            Portion::Events(events) => {
                unreadable += events.unreadable;
                for event in &mut events.events {
                    for loss in std::mem::take(&mut event.losses) {
                        self.add(of_event(&event.title, loss));
                    }
                }
            }
            Portion::Contacts(contacts) => {
                unreadable += contacts.unreadable;
                for contact in &mut contacts.contacts {
                    for loss in std::mem::take(&mut contact.losses) {
                        self.add(of_contacts(Some(&contact.name), loss));
                    }
                }
                for loss in std::mem::take(&mut contacts.losses) {
                    self.add(of_contacts(None, loss));
                }
            }
        }
        self.unreadable += unreadable as u64;
    }
}

fn loss(title: Option<&str>, what: ExportThingLoss) -> ShelfLoss {
    ShelfLoss {
        title: title.map(|title| FileText::new(title.to_owned())),
        what: what.code().to_owned(),
        name: None,
        count: None,
    }
}

fn of_event(title: &str, own: SaveLoss) -> ShelfLoss {
    let (what, name, count) = match own {
        SaveLoss::File(name) => (ExportThingLoss::File, Some(name), None),
        SaveLoss::MailReminder => (ExportThingLoss::MailReminder, None, None),
        SaveLoss::People(count) => (ExportThingLoss::People, None, Some(count as u64)),
        SaveLoss::Answer => (ExportThingLoss::Answer, None, None),
        SaveLoss::Zone => (ExportThingLoss::Zone, None, None),
        SaveLoss::Repeats => (ExportThingLoss::Repeats, None, None),
        SaveLoss::CalledOff(count) => (ExportThingLoss::CalledOff, None, Some(count as u64)),
        SaveLoss::Detail(name) => (ExportThingLoss::Detail, Some(name), None),
        _ => (ExportThingLoss::Something, None, None),
    };
    ShelfLoss {
        name: name.map(FileText::new),
        count,
        ..loss(Some(title), what)
    }
}

fn of_contacts(title: Option<&str>, own: ContactLoss) -> ShelfLoss {
    let (what, name) = match own {
        ContactLoss::Pictures => (ExportThingLoss::Pictures, None),
        ContactLoss::EmptyGroup(name) => (ExportThingLoss::EmptyGroup, Some(name)),
        ContactLoss::OwnField(name) => (ExportThingLoss::OwnField, Some(name)),
        ContactLoss::Detail(name) => (ExportThingLoss::Detail, Some(name)),
        _ => (ExportThingLoss::Something, None),
    };
    ShelfLoss {
        name: name.map(FileText::new),
        ..loss(title, what)
    }
}

/// The names a shelf's file has until it is whole: that of the events, and that of the whole file. Contacts need the second one alone.
fn parts(root: &Path, shelf: i64) -> [PathBuf; 2] {
    ["-events", ""].map(|which| root.join(format!(".my-mail-shelf-{shelf}{which}{}", names::PART)))
}

/// What a shelf's file is called, without and with what it ends with.
fn name_of(shelf: &ExportShelf) -> (String, &'static str) {
    match shelf.calendar {
        Some(_) => (names::thing(shelf.name.as_str(), "Calendar"), ".ics"),
        None => (names::thing("", "Contacts"), ".vcf"),
    }
}

/// Gives the whole file `part` of `bytes` its name. `false` when it is not there any more, under no name.
fn place(part: &Path, root: &Path, shelf: &ExportShelf, is_first: bool) -> io::Result<bool> {
    if !root.is_dir() {
        // The disk was taken away.
        return Err(Io::NotFound.into());
    }
    let (stem, ending) = name_of(shelf);
    let stems = [stem.as_str(), names::shorter(&stem)];
    let is_whole = |path: &Path| {
        path.metadata()
            .is_ok_and(|own| own.is_file() && own.len() == shelf.bytes)
    };
    if !is_whole(part) {
        // Where a file can't have two names it was moved, and my-mail ended before that was written down.
        return Ok(stems
            .iter()
            .any(|stem| disk::named(root, stem, ending).any(|path| is_whole(&path))));
    }
    if !is_first {
        for stem in stems {
            if disk::is_put(part, root, stem, ending)? {
                return Ok(true);
            }
        }
    }
    match disk::put(part, root, stems[0], ending) {
        // Some disks take less.
        Err(error) if error.kind() == Io::InvalidFilename => {
            disk::put(part, root, stems[1], ending)?;
        }
        put => {
            put?;
        }
    }
    Ok(true)
}

/// How often in a row a portion could not be had.
#[derive(Default)]
struct Tries {
    misses: u32,
    slow: u32,
    other: u32,
}

impl<S: Source> Run<S> {
    /// Saves what is not saved yet. A shelf that cannot be is named, and the others go on.
    pub(super) async fn save_shelves(&mut self) -> Result<(), Stop> {
        let shelves = self.job.store.export_shelves(self.job.export.id).await?;
        for mut wanted in shelves {
            if wanted.state == ExportShelfState::Ready {
                if self.place_shelf(&wanted, false).await? {
                    continue;
                }
                let (store, id) = (&self.job.store, self.job.export.id);
                store.redo_export_shelf(id, wanted.id).await?;
                wanted.state = ExportShelfState::Waiting;
            }
            if wanted.state == ExportShelfState::Waiting {
                self.save_shelf(wanted).await?;
            }
        }
        Ok(())
    }

    /// Those that are whole get their names, and what is left of the others goes. Nothing is read.
    pub(super) async fn finish_shelves(&mut self) -> Result<(), Stop> {
        for wanted in self.job.store.export_shelves(self.job.export.id).await? {
            match wanted.state {
                ExportShelfState::Ready => {
                    self.place_shelf(&wanted, false).await?;
                }
                ExportShelfState::Waiting => self.clear(wanted.id).await,
                ExportShelfState::Whole | ExportShelfState::Failed => {}
            }
        }
        Ok(())
    }

    async fn save_shelf(&mut self, mut wanted: ExportShelf) -> Result<(), Stop> {
        let (store, id) = (self.job.store.clone(), self.job.export.id);
        let written = self.write_shelf(&wanted).await;
        if !matches!(written, Ok(Some(_))) {
            // Also where the disk is full: what is there is of no use.
            self.clear(wanted.id).await;
        }
        match written {
            Ok(Some(saved)) => {
                wanted.bytes = saved.bytes;
                if !store.export_shelf_ready(id, wanted.id, saved).await? {
                    // It was stopped meanwhile.
                    self.clear(wanted.id).await;
                    return Err(Stop::Left(Leave::Pause));
                }
                if !self.place_shelf(&wanted, true).await? {
                    // Somebody was quicker and took it away.
                    store.redo_export_shelf(id, wanted.id).await?;
                    return Err(self.hold(ExportReason::PlaceClosed));
                }
                self.job.misses = 0;
            }
            Ok(None) => {
                let gone = ExportLoss::Gone.code().to_owned();
                store.export_shelf_failed(id, wanted.id, gone).await?;
            }
            Err(Miss::Lost(why)) => {
                let why = why.code().to_owned();
                store.export_shelf_failed(id, wanted.id, why).await?;
            }
            Err(Miss::Stop(stop)) => return Err(stop),
        }
        self.tell_shelf();
        Ok(())
    }

    async fn place_shelf(&mut self, wanted: &ExportShelf, is_first: bool) -> Result<bool, Stop> {
        let ([_, part], root, own) = (
            parts(&self.root, wanted.id),
            self.root.clone(),
            wanted.clone(),
        );
        let placed = blocking(move || place(&part, &root, &own, is_first)).await;
        if !placed.map_err(|error| self.held_by(&error))? {
            return Ok(false);
        }
        let store = &self.job.store;
        store
            .export_shelf_whole(self.job.export.id, wanted.id)
            .await?;
        self.clear(wanted.id).await;
        Ok(true)
    }

    /// Removes what is under my-mail's own names.
    async fn clear(&self, wanted: i64) {
        let parts = parts(&self.root, wanted);
        let removed = blocking(move || parts.iter().try_for_each(|part| disk::remove(part)));
        if let Err(error) = removed.await {
            tracing::debug!(kind = ?error.kind(), "a part of an export could not be cleared away");
        }
    }

    // ----- What is in it -----

    /// `None` when it is gone.
    async fn contents(&self, wanted: &ExportShelf) -> Result<Option<Contents>, Miss> {
        let (store, account) = (&self.job.store, self.job.export.account);
        let waiting = store.waiting_items().await?;
        let mut losses = Vec::new();
        let mut unsent = |count: usize| {
            if count > 0 {
                losses.push(ShelfLoss {
                    count: Some(count as u64),
                    ..loss(None, ExportThingLoss::Unsent)
                });
            }
        };
        let things = if let Some(calendar) = wanted.calendar {
            let Some((id, is_own)) = self.calendar(calendar).await? else {
                return Ok(None);
            };
            if id.as_str().starts_with("new:") {
                return Err(Miss::Lost(ExportLoss::NotSent));
            }
            // Two servers can call their calendars the same.
            let is_it = |of: AccountId, calendar: &RemoteId| of == account && *calendar == id;
            let is_here = |own: &&WaitingItem| match &own.call {
                ItemCall::Event(call) => is_it(own.account, &call.calendar),
                // It can come from another account, where it waits, or go to one.
                ItemCall::Move(call) => {
                    is_it(own.account, &call.from)
                        || is_it(call.account.unwrap_or(own.account), &call.to)
                }
                ItemCall::Calendar(_) | ItemCall::Contact(_) => false,
            };
            unsent(waiting.iter().filter(is_here).count());
            vec![Thing::Calendar { id, is_own }]
        } else {
            let places = store.contact_places().await?.into_iter();
            let places = places.filter(|own| own.account == account);
            let places: Vec<_> = places.map(|own| Thing::Contacts(own.record.id)).collect();
            if places.is_empty() {
                return Ok(None);
            }
            let is_here = |own: &&WaitingItem| {
                own.account == account && matches!(own.call, ItemCall::Contact(_))
            };
            unsent(waiting.iter().filter(is_here).count());
            if places.len() > 1 {
                // Nothing in a card says in which address book it was.
                losses.push(ShelfLoss {
                    count: Some(places.len() as u64),
                    ..loss(None, ExportThingLoss::Books)
                });
            }
            places
        };
        Ok(Some(Contents { things, losses }))
    }

    /// Its id at the server now, and whether it is the user's own.
    async fn calendar(&self, calendar: CalendarId) -> Result<Option<(RemoteId, bool)>, Miss> {
        let all = self.job.store.calendars().await?;
        let own = all.into_iter().find(|own| own.id == calendar);
        Ok(own.map(|own| (own.record.calendar.id, !own.is_opened)))
    }

    // ----- Writing -----

    /// Everything of a shelf into its file, which is whole and on the disk then. `None` when it is gone.
    async fn write_shelf(&mut self, wanted: &ExportShelf) -> Result<Option<SavedShelf>, Miss> {
        let Some(contents) = self.contents(wanted).await? else {
            return Ok(None);
        };
        let mut lost = Lost::default();
        contents.losses.into_iter().for_each(|loss| lost.add(loss));
        self.look_for_shelf_room(0)?;
        let [events, whole] = parts(&self.root, wanted.id);
        let name = wanted.calendar.map(|_| wanted.name.as_str().to_owned());
        let part = whole.clone();
        let mut saving = self
            .on_disk(move || {
                Ok(match name {
                    Some(name) => Saving::calendar(&name, disk::new_part(&events)?),
                    None => Saving::contacts(disk::new_part(&part)?),
                })
            })
            .await?;
        let count = contents.things.len();
        let mut gone = 0;
        for thing in contents.things {
            let (still, is_there) = self.write_thing(saving, thing, &mut lost).await?;
            saving = still;
            if !is_there {
                gone += 1;
                lost.add(loss(None, ExportThingLoss::BookGone));
            }
        }
        if gone == count {
            return Ok(None);
        }
        let saved = self
            .on_disk(move || saving.finish(|| disk::new_part(&whole)))
            .await?;
        Ok(Some(SavedShelf {
            bytes: saved.bytes,
            items: saved.items,
            unreadable: lost.unreadable,
            losses: lost.count,
            named: lost.named,
        }))
    }

    /// Adds a calendar or an address book. Whether it is there to its end.
    async fn write_thing(
        &mut self,
        mut saving: Saving,
        thing: Thing,
        lost: &mut Lost,
    ) -> Result<(Saving, bool), Miss> {
        let mut reading: Option<Box<dyn Reading>> = None;
        let mut tries = Tries::default();
        loop {
            let next = self.next(&mut reading, &thing).await?;
            let mut portion = match next {
                Ok(Some(portion)) => portion,
                Ok(None) => return Ok((saving, true)),
                Err(Unread {
                    kind: ErrorKind::NotFound,
                    ..
                }) => return Ok((saving, false)),
                Err(why) => {
                    let pause = self.after(why, &mut tries)?;
                    self.rest(pause).await?;
                    continue;
                }
            };
            tries = Tries::default();
            lost.take(&mut portion);
            // A calendar is put together from its events, so there are two of it for a moment.
            self.look_for_shelf_room(saving.bytes())?;
            saving = self.on_disk(move || add(saving, &portion)).await?;
        }
    }

    /// The next portion, from the beginning where nothing was read yet.
    async fn next(
        &mut self,
        reading: &mut Option<Box<dyn Reading>>,
        thing: &Thing,
    ) -> Result<Result<Option<Portion>, Unread>, Stop> {
        let (Some(things), account) = (self.job.things.clone(), self.job.export.account) else {
            return Err(Stop::Left(Leave::Pause));
        };
        let next = async {
            if reading.is_none() {
                *reading = Some(things.read(account, thing.clone()).await?);
            }
            match reading {
                Some(reading) => reading.next().await,
                None => Ok(None),
            }
        };
        tokio::select! {
            biased;
            leave = told(&mut self.job.leave) => Err(Stop::Left(leave)),
            next = next => Ok(next),
        }
    }

    /// How long to wait until the same portion is asked for again; or that it is not.
    fn after(&mut self, why: Unread, tries: &mut Tries) -> Result<Duration, Miss> {
        let Unread { kind, after } = why;
        match ExportReason::of(kind) {
            // The mail may well be let in; this is about the calendar.
            Some(ExportReason::Blocked) => Err(Miss::Lost(ExportLoss::Refused)),
            Some(ExportReason::Busy | ExportReason::Offline) if tries.misses < MISSES => {
                let now = self.job.clock.now();
                let until = wait::Hold::busy(after, tries.misses, now).until;
                tries.misses += 1;
                let millis = |at: Timestamp| at.unix_millis().saturating_sub(now.unix_millis());
                let pause = until.and_then(|until| u64::try_from(millis(until)).ok());
                let pause = Duration::from_millis(pause.unwrap_or(0));
                // A quota that comes back tomorrow is waited for in the row, where the user sees it.
                if pause > LONGEST_REST {
                    return Err(self.held_by_server(kind, after).into());
                }
                Ok(pause)
            }
            Some(_) => Err(self.held_by_server(kind, after).into()),
            None if kind == ErrorKind::TooSlow => {
                tries.slow += 1;
                match tries.slow {
                    SLOW_TRIES.. => Err(Miss::Lost(ExportLoss::TooSlow)),
                    _ => Ok(PAUSE),
                }
            }
            None => {
                tries.other += 1;
                match tries.other {
                    TRIES.. => Err(Miss::Lost(ExportLoss::Refused)),
                    _ => Ok(PAUSE),
                }
            }
        }
    }

    async fn rest(&mut self, pause: Duration) -> Result<(), Stop> {
        let clock = self.job.clock;
        tokio::select! {
            biased;
            leave = told(&mut self.job.leave) => Err(Stop::Left(leave)),
            () = clock.sleep(pause) => Ok(()),
        }
    }

    fn look_for_shelf_room(&self, bytes: u64) -> Result<(), Stop> {
        let free = (self.job.free_space)(&self.root);
        if free.is_some_and(|free| free < bytes.saturating_add(SPARE)) {
            return Err(self.hold(ExportReason::PlaceFull));
        }
        Ok(())
    }

    async fn on_disk<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T, SaveError> + Send + 'static,
    ) -> Result<T, Miss> {
        let done = blocking(move || Ok(work())).await;
        match done.unwrap_or_else(|error| Err(error.into())) {
            Ok(done) => Ok(done),
            Err(SaveError::Write(error)) if error.kind() == Io::FileTooLarge => {
                Err(Miss::Lost(ExportLoss::TooLarge))
            }
            Err(SaveError::Write(error)) => Err(self.held_by(&error).into()),
            Err(_) => Err(Miss::Lost(ExportLoss::Something)),
        }
    }
}

/// Longer than that nobody waits in the middle of a file.
const LONGEST_REST: Duration = Duration::from_mins(5);

fn add(mut saving: Saving, portion: &Portion) -> Result<Saving, SaveError> {
    match portion {
        Portion::Events(events) => {
            for event in &events.events {
                saving.event(&event.calendar)?;
            }
        }
        Portion::Contacts(contacts) => {
            for contact in &contacts.contacts {
                saving.contact(&contact.card)?;
            }
        }
    }
    Ok(saving)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meetings_that_seem_to_take_place_are_counted() {
        let row = of_event("Stand-up", SaveLoss::CalledOff(2));
        assert_eq!(
            ExportThingLoss::from_code(&row.what),
            ExportThingLoss::CalledOff
        );
        assert_eq!(row.title.unwrap().as_str(), "Stand-up");
        assert_eq!((row.name.is_none(), row.count), (true, Some(2)));
    }
}
