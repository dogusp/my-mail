//! Looking back at what came in, ending an import, and taking it out again.
//!
//! A server that says yes has proven nothing. Each message is read back once, soon after it came in, while nobody has moved it yet, and at
//! the end each folder is counted.
//!
//! - **What is not found is never "there"**, whatever the reason: also what went with its folder is told as missing.
//! - **What is missing is looked for once more before that is told**: a server can show a message long after it lost its answer. When that
//!   look can't be had, nobody knows, and that is told.
//! - **A message whose answer never came is looked for once more at the end**: it can be there twice. That is told, and none of them is
//!   taken out: no server says which was put there by whom, and the user can have marked, moved or answered any of them meanwhile.
//! - **What is found is there, and is not ours.** Taken out again is only what the server's own answer to this import named, by that id. The
//!   user can have the very same message in the folder, from before or since; every byte says nothing about who put it there.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use my_mail_model::{FolderName, FolderRole, ServerId};
use my_mail_provider::ErrorKind;
use my_mail_provider::putting::{Found, Look, OldMessage, PutLoss, Removed};
use my_mail_store::{
    ImportLook, ImportResult, ImportState, ItemInAccount, LossToAdd, RemovedAs, RemovedItem,
    StoreError,
};

use super::look::Files;
use super::losses::{self, ImportLossKind};
use super::run::{Run, Stop, add_up, categories, old_message};
use super::things::KINDS;
use super::way::Way;

/// So many messages are looked at together.
const LOOK: u32 = 500;

/// So many are taken out together: at a server without better ways each is read first.
const REMOVE: u32 = 100;

/// So often taking a message out is tried before it stays.
const TRIES: u32 = 10;

/// After a count that does not fit, so long a server has to catch up.
const SETTLES: Duration = Duration::from_mins(1);

/// So long is waited each time a search did not see all that is there; after the last one nobody can say.
const LOOKS: [Duration; 3] = [SETTLES, Duration::from_mins(5), Duration::from_mins(15)];

/// Messages of an import, by the source's number of their folder.
fn by_folder(items: Vec<ItemInAccount>) -> BTreeMap<u32, Vec<ItemInAccount>> {
    let mut folders: BTreeMap<u32, Vec<ItemInAccount>> = BTreeMap::new();
    for item in items {
        folders.entry(item.folder).or_default().push(item);
    }
    folders
}

/// When messages are looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    /// While others are still sent. A folder that is gone is noticed there too, and the user asked about it.
    Sending,
    /// Everything is sent, and it is looked again.
    Between,
    /// For the last time: what cannot be seen now is told.
    Last,
}

/// What does not fit in a last look at everything.
#[derive(Default)]
struct Misfits {
    /// How many copies too many stay in the folders, by the source's number.
    doubles: HashMap<u32, u64>,
    /// How many messages the folders lack.
    missing: Vec<(u32, u64)>,
    /// Those of which there is one too many, for the list, and their numbers.
    lost: Vec<LossToAdd>,
    twice: HashSet<i64>,
}

/// What came of a look at some messages.
pub(super) struct Seen {
    /// The number of the last one; `None` when there were none.
    pub(super) last: Option<i64>,
    /// Some could not be seen, and are to be looked at again.
    is_any_left: bool,
}

fn loss_of(loss: &PutLoss) -> ImportLossKind {
    match loss {
        PutLoss::Date(_) => ImportLossKind::OtherDate,
        PutLoss::Read => ImportLossKind::NotRead,
        PutLoss::Flag => ImportLossKind::Flag,
        PutLoss::Labels(_) => ImportLossKind::Labels,
    }
}

impl<W: Way, F: Files> Run<W, F> {
    // ----- Looking back -----

    /// Looks at the next messages nobody looked at, after the one with the number `after`. Those that cannot be seen are left for later,
    /// unless this is the last time.
    pub(super) async fn look_at_some(&mut self, after: i64, when: When) -> Result<Seen, Stop> {
        let store = self.job.store.clone();
        let items = store.import_items_to_look_at(self.id, after, LOOK).await?;
        let Some(last_id) = items.last().map(|item| item.id) else {
            return Ok(Seen {
                last: None,
                is_any_left: false,
            });
        };
        let mut is_any_left = false;
        for (folder, items) in by_folder(items) {
            let count = items.len();
            let (mut looks, losses) = self.look_at_folder(folder, items, when).await?;
            if when != When::Last {
                looks.retain(|(_, look)| !matches!(look, ImportLook::Unsure(_)));
            }
            is_any_left |= looks.len() < count;
            let is_gone = looks
                .iter()
                .any(|(_, look)| !matches!(look, ImportLook::There(_)));
            // Counted here: the store would have to go through all of them each time.
            for (_, look) in &looks {
                let ended_as = match look {
                    ImportLook::There(_) => continue,
                    ImportLook::Vanished(_) => &mut self.result.failed,
                    ImportLook::Unsure(_) => &mut self.result.unsure,
                };
                *ended_as += 1;
                self.result.there = self.result.there.saturating_sub(1);
            }
            store.looked_at_import_items(self.id, looks, losses).await?;
            if is_gone {
                self.tell();
            }
        }
        Ok(Seen {
            last: Some(last_id),
            is_any_left,
        })
    }

    /// How messages of one folder are. Those that are not in the answer are to be looked at again.
    async fn look_at_folder(
        &mut self,
        folder: u32,
        mut items: Vec<ItemInAccount>,
        when: When,
    ) -> Result<(Vec<(i64, ImportLook)>, Vec<LossToAdd>), Stop> {
        let (mut looks, mut lost) = (Vec::new(), Vec::new());
        let vanished = || ImportLook::Vanished(ImportLossKind::Vanished.code().to_owned());
        let unsure = |why: ImportLossKind| ImportLook::Unsure(why.code().to_owned());
        let Some(place) = self.place(folder) else {
            let not_looked = |item: &ItemInAccount| (item.id, unsure(ImportLossKind::NotLooked));
            looks.extend(items.iter().map(not_looked));
            return Ok((looks, lost));
        };
        // Those of which there are several, one of which is ours: nobody can say which.
        let mut several = HashSet::new();
        // Once more for those the server knows by another id by now.
        for is_again in [false, true] {
            let mut unknown = Vec::new();
            let mut known = Vec::new();
            for item in items {
                let id: Option<ServerId> = item.remote_id.as_ref().and_then(|id| id.parse().ok());
                match id {
                    Some(id) => known.push((id, item)),
                    None => unknown.push(item),
                }
            }
            let answers = if known.is_empty() {
                Vec::new()
            } else {
                let labels: Vec<_> = known
                    .iter()
                    .map(|(_, item)| categories(&item.put.labels))
                    .collect();
                let asked: Vec<(ServerId, OldMessage<'_>)> = known
                    .iter()
                    .zip(&labels)
                    .map(|((id, item), labels)| (id.clone(), old_message(&item.put, labels)))
                    .collect();
                match self.job.way.look(&place, &asked).await {
                    Ok(answers) => answers,
                    // The folder is gone, and with it what was in it.
                    Err(fault) if fault.kind == ErrorKind::NotFound => {
                        if when != When::Sending {
                            let items = known.iter().map(|(_, item)| item).chain(&unknown);
                            looks.extend(items.map(|item| (item.id, vanished())));
                        }
                        return Ok((looks, lost));
                    }
                    Err(fault) => return Err(self.fault(fault)),
                }
            };
            for (index, (id, item)) in known.into_iter().enumerate() {
                match answers.get(index) {
                    Some(Look::There(missing)) => {
                        lost.extend(missing.iter().map(|loss| {
                            let kind = loss_of(loss);
                            losses::of_message(item.id, folder, item.put.date, kind, None)
                        }));
                        let id = Some(id.as_str().to_owned());
                        let id = id.filter(|_| !several.contains(&item.id));
                        looks.push((item.id, ImportLook::There(id)));
                    }
                    Some(Look::Gone) => looks.push((item.id, vanished())),
                    // It is found, and still not described: it is there, and that is all there is to know.
                    _ if is_again => looks.push((item.id, ImportLook::There(None))),
                    _ => unknown.push(item),
                }
            }
            items = Vec::new();
            for item in unknown {
                match self.find(item.id, &place, &item.put).await? {
                    Ok(Found::There(ids)) => {
                        if ids.len() > 1 {
                            several.insert(item.id);
                        }
                        // Those whose answer never came have a look of their own.
                        if ids.len() > 1 && !item.is_in_doubt {
                            let twice = ImportLossKind::Twice;
                            let date = item.put.date;
                            lost.push(losses::of_message(item.id, folder, date, twice, None));
                        }
                        let remote_id = ids.first().map(|id| id.as_str().to_owned());
                        items.push(ItemInAccount { remote_id, ..item });
                    }
                    Ok(Found::Nothing) => looks.push((item.id, vanished())),
                    Ok(Found::NotYet) => looks.push((item.id, unsure(ImportLossKind::NotShown))),
                    Ok(Found::Unsure) => looks.push((item.id, unsure(ImportLossKind::Unsure))),
                    Err(fault) if fault.kind == ErrorKind::NotFound => {
                        if when != When::Sending {
                            looks.push((item.id, vanished()));
                        }
                    }
                    Err(fault) => return Err(self.fault(fault)),
                }
            }
            if items.is_empty() {
                break;
            }
        }
        Ok((looks, lost))
    }

    /// Looks at all that is left to be looked at, and after each of the `waits` again at what was not seen.
    async fn look_at_all(&mut self, waits: &[Duration]) -> Result<(), Stop> {
        let mut waits = waits.iter();
        loop {
            let wait = waits.next();
            let when = match wait {
                Some(_) => When::Between,
                None => When::Last,
            };
            let (mut after, mut is_any_left) = (0, false);
            loop {
                let seen = self.look_at_some(after, when).await?;
                is_any_left |= seen.is_any_left;
                if self.is_leaving() {
                    return Err(Stop::Left);
                }
                let Some(last) = seen.last else {
                    break;
                };
                after = last;
            }
            // What it searches in can be behind.
            match wait.filter(|_| is_any_left) {
                Some(wait) => self.sleep(*wait).await?,
                None => return Ok(()),
            }
        }
    }

    /// Finds out how many messages each folder lacks at the server. What was in a folder that is gone is looked at once more, and then it
    /// is known to be gone too.
    async fn count_folders(
        &mut self,
        misfits: &mut Misfits,
        only: Option<&[u32]>,
    ) -> Result<(), Stop> {
        let sums = self.job.store.import_sums(self.id).await?;
        misfits.missing.clear();
        let mut is_any_gone = false;
        for (folder, sums) in sums {
            let is_asked = only.is_none_or(|only| only.contains(&folder));
            if sums.there == 0 || !is_asked {
                continue;
            }
            let is_current = self.is_current(folder);
            let count = match self.place(folder).filter(|_| is_current) {
                Some(place) => self.job.way.count(&place).await,
                None => Err(ErrorKind::NotFound.into()),
            };
            let doubles = misfits.doubles.get(&folder).copied().unwrap_or(0);
            match count.map(|count| count.saturating_sub(doubles)) {
                Ok(count) if count < sums.there => {
                    misfits.missing.push((folder, sums.there - count));
                }
                Ok(_) => {}
                Err(fault) if fault.kind == ErrorKind::NotFound => {
                    let store = &self.job.store;
                    store.look_at_import_folder_again(self.id, folder).await?;
                    is_any_gone = true;
                }
                Err(fault) => return Err(self.fault(fault)),
            }
        }
        if is_any_gone {
            self.look_at_all(&[]).await?;
        }
        Ok(())
    }

    /// Looks for what a server showed later than anybody waited: messages that are told as missing, and second copies of those whose answer
    /// never came. A search that is behind is asked again after each of the `waits`.
    async fn look_for_late_ones(
        &mut self,
        misfits: &mut Misfits,
        waits: &[Duration],
    ) -> Result<(), Stop> {
        let store = &self.job.store;
        let missing = store.missing_import_items(self.id, 0, 1).await?;
        let doubt = store.import_items_in_doubt(self.id, 0, 1).await?;
        if missing.is_empty() && doubt.is_empty() {
            return Ok(());
        }
        let facts = self.job.way.facts(None).await;
        let facts = facts.map_err(|fault| self.fault(fault))?;
        let mut waits = if facts.search_lags { waits } else { &[] }.iter();
        loop {
            let wait = waits.next();
            let when = match wait {
                Some(_) => When::Between,
                None => When::Last,
            };
            let is_any_missing = self.look_for_missing(when).await?;
            let is_any_single = self.look_for_doubles(misfits).await?;
            match wait.filter(|_| is_any_missing || is_any_single) {
                Some(wait) => self.sleep(*wait).await?,
                None => return Ok(()),
            }
        }
    }

    /// Looks for the messages that are told as missing though the server may have them. Says whether some still are. What a search did not
    /// see is only told as not certain when it is not looked for again.
    async fn look_for_missing(&mut self, when: When) -> Result<bool, Stop> {
        let store = self.job.store.clone();
        let (mut after, mut is_any_missing) = (0, false);
        loop {
            let items = store.missing_import_items(self.id, after, LOOK).await?;
            let Some(last_id) = items.last().map(|item| item.id) else {
                return Ok(is_any_missing);
            };
            after = last_id;
            for (folder, mut items) in by_folder(items) {
                if self.is_leaving() {
                    return Err(Stop::Left);
                }
                // What is in a new folder, which can have the name and the id of the old one, says nothing about what was in that.
                if !self.is_current(folder) {
                    let gone = ImportLook::Vanished(ImportLossKind::Vanished.code().to_owned());
                    let gone = items.iter().map(|item| (item.id, gone.clone())).collect();
                    let looked = store.looked_for_missing_import_items(self.id, gone, Vec::new());
                    looked.await?;
                    continue;
                }
                for item in &mut items {
                    // The one the server named is gone. Another one can be there.
                    item.remote_id = item.remote_id.take().filter(|_| !item.is_in_doubt);
                }
                let unsure = items.iter().filter(|item| item.is_unsure);
                let unsure: HashSet<i64> = unsure.map(|item| item.id).collect();
                let (mut looks, lost) = self.look_at_folder(folder, items, when).await?;
                for (item, look) in &mut looks {
                    // Its answer never came: that it is not seen proves nothing.
                    if matches!(look, ImportLook::Vanished(_)) && unsure.contains(item) {
                        *look = ImportLook::Unsure(ImportLossKind::NotShown.code().to_owned());
                    }
                }
                if when != When::Last {
                    let count = looks.len();
                    looks.retain(|(_, look)| !matches!(look, ImportLook::Unsure(_)));
                    is_any_missing |= looks.len() < count;
                }
                for (item, look) in &looks {
                    let after = match look {
                        ImportLook::There(_) => &mut self.result.there,
                        ImportLook::Unsure(_) => &mut self.result.unsure,
                        ImportLook::Vanished(_) => {
                            is_any_missing = true;
                            continue;
                        }
                    };
                    *after += 1;
                    let before = if unsure.contains(item) {
                        &mut self.result.unsure
                    } else {
                        &mut self.result.failed
                    };
                    *before = before.saturating_sub(1);
                }
                let looked = store.looked_for_missing_import_items(self.id, looks, lost);
                looked.await?;
            }
        }
    }

    /// Looks for messages that are there more than once because an answer never came, and notes them for the list. Says whether there
    /// are some of which only one was seen.
    async fn look_for_doubles(&mut self, misfits: &mut Misfits) -> Result<bool, Stop> {
        let (mut after, mut is_any_single) = (0, false);
        loop {
            let store = &self.job.store;
            let items = store.import_items_in_doubt(self.id, after, LOOK).await?;
            let Some(last) = items.last() else {
                return Ok(is_any_single);
            };
            after = last.id;
            for item in items {
                if self.is_leaving() {
                    return Err(Stop::Left);
                }
                if misfits.twice.contains(&item.id) || !self.is_current(item.folder) {
                    continue;
                }
                let too_many = self.count_doubles(&item).await?;
                if too_many == 0 {
                    // One that went out once can only be there twice at once.
                    is_any_single |= item.tries > 1;
                    continue;
                }
                misfits.twice.insert(item.id);
                *misfits.doubles.entry(item.folder).or_default() += too_many;
                let twice = ImportLossKind::Twice;
                let twice = losses::of_message(item.id, item.folder, item.put.date, twice, None);
                misfits.lost.push(twice);
            }
        }
    }

    /// How many of a message are in its folder beside the one that was to be there.
    async fn count_doubles(&mut self, item: &ItemInAccount) -> Result<u64, Stop> {
        let Some(place) = self.place(item.folder) else {
            return Ok(0);
        };
        match self.find(item.id, &place, &item.put).await? {
            Ok(Found::There(ids)) => Ok((ids.len() as u64).saturating_sub(1)),
            Ok(_) => Ok(0),
            // It is counted next.
            Err(fault) if fault.kind == ErrorKind::NotFound => Ok(0),
            Err(fault) => Err(self.fault(fault)),
        }
    }

    /// Whether a folder is the one at the server its messages went into. One that was replaced by a new one has no path any more, and the
    /// new one can have its name.
    fn is_current(&self, folder: u32) -> bool {
        let mut folders = self.folders.iter();
        folders.any(|own| own.folder == folder && own.path.is_some())
    }

    /// The last look at everything that came in.
    async fn look_at_what_came_in(
        &mut self,
        misfits: &mut Misfits,
        waits: &[Duration],
    ) -> Result<(), Stop> {
        self.look_at_all(waits).await?;
        self.look_for_late_ones(misfits, waits).await?;
        self.count_folders(misfits, None).await
    }

    /// Every message has its outcome. Says what is missing at the server, and ends the import.
    pub(super) async fn check(&mut self) -> Result<(), Stop> {
        self.read_folders().await?;
        self.count().await?;
        let mut misfits = Misfits::default();
        self.look_at_what_came_in(&mut misfits, &LOOKS).await?;
        if !misfits.missing.is_empty() {
            // A server can be behind with its numbers.
            self.sleep(SETTLES).await?;
            self.look_for_late_ones(&mut misfits, &[]).await?;
            let folders: Vec<u32> = misfits.missing.iter().map(|(folder, _)| *folder).collect();
            self.count_folders(&mut misfits, Some(&folders)).await?;
        }
        let Misfits {
            missing, mut lost, ..
        } = misfits;
        let fewer = missing.into_iter();
        lost.extend(
            fewer.map(|(folder, count)| losses::of_folder(folder, ImportLossKind::Fewer, count)),
        );
        let (result, _) = add_up(&self.job.store.import_sums(self.id).await?);
        // The second of three sums (`import-core.md` §3).
        let known = result.there + result.already + result.failed + result.unsure;
        let uncounted = self.job.import.chosen.abs_diff(known);
        if uncounted > 0 {
            tracing::error!(uncounted, "the numbers of an import do not add up");
            lost.push(LossToAdd {
                folder: None,
                ..losses::of_folder(0, ImportLossKind::NotCounted, uncounted)
            });
        }
        self.end(ImportState::Done, result, lost).await
    }

    async fn end(
        &mut self,
        state: ImportState,
        result: ImportResult,
        lost: Vec<LossToAdd>,
    ) -> Result<(), Stop> {
        let store = &self.job.store;
        let ended = store.end_import(self.id, state, result, lost, self.now());
        if ended.await? {
            tracing::info!(import = self.id.raw(), ?state, "an import ended");
            Ok(())
        } else {
            Err(Stop::Left)
        }
    }

    // ----- Stopping -----

    /// Looks for every message whose answer never came, until each has its outcome.
    async fn look_for_open_ones(&mut self) -> Result<(), Stop> {
        while let Some(at) = self.next_look().await? {
            let wait = self.job.clock.until(at);
            if !wait.is_zero() {
                self.sleep(wait).await?;
            }
            self.look_for_some(None).await?;
        }
        Ok(())
    }

    /// The user stopped it. What is on its way is settled first, or the number that is told would be wrong. A server that is busy or away is
    /// waited for. **Whatever only the user could give is not**: they are done with this import, and nobody would ever ask them for it. What
    /// was not settled then is told as not certain.
    pub(super) async fn stop(&mut self) -> Result<(), Stop> {
        let store = self.job.store.clone();
        store.begin_import_run(self.id, self.now()).await?;
        self.count().await?;
        self.withdraw_things().await?;
        self.read_folders().await?;
        match self.look_for_open_ones().await {
            Ok(()) => {}
            Err(Stop::Hold(hold)) if hold.needs_the_user() => {
                nobody_knows(&store, self.id).await?;
                self.count().await?;
            }
            Err(stop) => return Err(stop),
        }
        let mut misfits = Misfits::default();
        let looked = self.look_at_what_came_in(&mut misfits, &[SETTLES]);
        match looked.await {
            Ok(()) => {}
            // It ends all the same: what is in was accepted. Whether the rest is missing nobody knows then.
            Err(Stop::Hold(_)) => nobody_knows(&store, self.id).await?,
            Err(stop) => return Err(stop),
        }
        let (result, _) = add_up(&store.import_sums(self.id).await?);
        self.end(ImportState::Stopped, result, misfits.lost).await
    }

    // ----- Taking it out again -----

    /// The bin of the account, as this way knows it.
    async fn bin(&mut self) -> Result<Option<ServerId>, Stop> {
        let folders = self.job.store.folders(self.job.account).await?;
        let bin = folders
            .into_iter()
            .find(|folder| folder.role == FolderRole::DeletedItems);
        let Some(bin) = bin else {
            return Ok(None);
        };
        if !self.job.way.has_own_ids() {
            return Ok(Some(bin.server_id));
        }
        let name = FolderName::new(bin.name.as_str());
        let found = self.job.way.find_folder(None, &name).await;
        let found = found.map_err(|fault| self.fault(fault))?;
        Ok(found.map(|found| found.server_id))
    }

    /// Takes out what the server named when it came in, and the folders that were made for it, if nothing else is in them. What was only
    /// found stays, and is counted ([`ImportResult::unnamed`]).
    pub(super) async fn remove(&mut self) -> Result<(), Stop> {
        self.count().await?;
        self.take_things_out().await?;
        if !self.has_mail().await? {
            return self
                .end(ImportState::Removed, ImportResult::default(), Vec::new())
                .await;
        }
        self.read_folders().await?;
        let facts = self.job.way.facts(None).await;
        let facts = facts.map_err(|fault| self.fault(fault))?;
        let bin = if facts.can_delete {
            None
        } else {
            self.bin().await?
        };
        self.count().await?;
        let mut has_failed = false;
        let mut after = 0;
        loop {
            if self.is_leaving() {
                return Err(Stop::Left);
            }
            let store = self.job.store.clone();
            let items = store.import_items_to_remove(self.id, after, REMOVE).await?;
            let Some(last) = items.last() else {
                break;
            };
            after = last.id;
            for (folder, items) in by_folder(items) {
                let removed = self.remove_from(folder, items, bin.as_ref());
                has_failed |= removed.await?;
            }
            self.tell();
        }
        if has_failed {
            return Err(self.fault(ErrorKind::ServiceUnavailable.into()));
        }
        for place in self.ours() {
            match self.job.way.remove_folder_if_empty(&place).await {
                Ok(is_gone) => tracing::debug!(is_gone, "a folder of an import was to be removed"),
                Err(fault) if fault.kind == ErrorKind::NotFound => {}
                Err(fault) => return Err(self.fault(fault)),
            }
        }
        let (result, _) = add_up(&self.job.store.import_sums(self.id).await?);
        self.end(ImportState::Removed, result, Vec::new()).await
    }

    /// Takes messages out of one folder, and says whether some are to be tried again.
    async fn remove_from(
        &mut self,
        folder: u32,
        items: Vec<ItemInAccount>,
        bin: Option<&ServerId>,
    ) -> Result<bool, Stop> {
        let mut done = Vec::new();
        let mut has_failed = false;
        let mut known = Vec::new();
        let place = self.place(folder);
        for item in items {
            let id: Option<ServerId> = item.remote_id.as_ref().and_then(|id| id.parse().ok());
            match id.filter(|_| place.is_some()) {
                Some(id) => known.push((id, item)),
                // Never looked for: what would be found can be the user's.
                None => done.push(RemovedItem {
                    id: item.id,
                    end: RemovedAs::Unsure,
                }),
            }
        }
        if !done.is_empty() {
            self.job.misses = 0;
        }
        if let Some(place) = place
            && !known.is_empty()
        {
            let labels: Vec<_> = (known.iter())
                .map(|(_, item)| categories(&item.put.labels))
                .collect();
            let came_in = self.job.import.started_at;
            let asked: Vec<(ServerId, OldMessage<'_>)> = known
                .iter()
                .zip(&labels)
                .map(|((id, item), labels)| {
                    let old = OldMessage {
                        came_in,
                        ..old_message(&item.put, labels)
                    };
                    (id.clone(), old)
                })
                .collect();
            let answers = match self.job.way.remove(&place, &asked, bin).await {
                Ok(answers) => answers,
                // With its folder it is gone already.
                Err(fault) if fault.kind == ErrorKind::NotFound => {
                    vec![Removed::Gone; asked.len()]
                }
                Err(fault) => return Err(self.fault(fault)),
            };
            if (answers.iter()).any(|answer| *answer != Removed::Failed) {
                self.job.misses = 0;
            }
            let mut ended = |id, end| done.push(RemovedItem { id, end });
            for (index, (_, item)) in known.iter().enumerate() {
                match answers.get(index) {
                    // What an earlier run took out before it was cut off is not there any more, and that is gone as well.
                    Some(Removed::Gone) => ended(item.id, RemovedAs::Gone),
                    Some(Removed::Moved) => ended(item.id, RemovedAs::Moved),
                    Some(Removed::Changed) => ended(item.id, RemovedAs::Changed),
                    Some(Removed::Left) => ended(item.id, RemovedAs::Unsure),
                    // Not for ever: it stays, and that is told.
                    _ if self.job.misses >= TRIES => ended(item.id, RemovedAs::Unsure),
                    _ => has_failed = true,
                }
            }
        }
        let gone = done
            .iter()
            .filter(|item| item.end == RemovedAs::Gone)
            .count() as u64;
        self.result.there = self.result.there.saturating_sub(gone);
        self.result.removed += gone;
        self.job.store.removed_import_items(self.id, done).await?;
        Ok(has_failed)
    }
}

/// Ends an import that is being stopped, unless a message is on its way, or something came in that can be looked at: then whoever looks
/// does it.
pub(super) async fn end_stopping(
    store: &my_mail_store::Store,
    import: my_mail_store::ImportId,
    is_offline: bool,
    now: my_mail_model::Timestamp,
) -> Result<bool, StoreError> {
    if store.withdraw_import_things(import).await? > 0 {
        return Ok(false);
    }
    let (result, sums) = add_up(&store.import_sums(import).await?);
    let is_any_missing = async || {
        let missing = store.missing_import_items(import, 0, 1).await?;
        Ok::<_, StoreError>(!missing.is_empty())
    };
    if sums.asked > 0 || !is_offline && (result.there > 0 || is_any_missing().await?) {
        return Ok(false);
    }
    end_unlooked(store, import, now).await
}

/// Ends an import that is being stopped and whose server can't be asked: whatever is still open is told as not certain.
pub(super) async fn end_unlooked(
    store: &my_mail_store::Store,
    import: my_mail_store::ImportId,
    now: my_mail_model::Timestamp,
) -> Result<bool, StoreError> {
    for kind in KINDS {
        store.leave_import_things(import, kind).await?;
    }
    nobody_knows(store, import).await?;
    let (result, _) = add_up(&store.import_sums(import).await?);
    let ended = store.end_import(import, ImportState::Stopped, result, Vec::new(), now);
    ended.await
}

/// What may have come in after all could not be looked for: that is told, in place of "it isn't there". The same of what is still open.
async fn nobody_knows(
    store: &my_mail_store::Store,
    import: my_mail_store::ImportId,
) -> Result<(), StoreError> {
    let unsure = ImportLossKind::NotLooked.code().to_owned();
    store.missing_import_items_are_unsure(import, unsure).await
}
