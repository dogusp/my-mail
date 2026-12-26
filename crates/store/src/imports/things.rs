//! The events and contacts of an import. What is to be made of each is a waiting change like any other of the user's
//! (`calendars/changes.rs`), and the engines of calendars and contacts do it. Here is how far each thing is.
//!
//! - **A thing and its change are one transaction**, when the change is stored and when it is over. So however my-mail ends, nothing is asked
//!   twice and nothing is forgotten: whoever stored the change has it, and its key makes it one call.
//! - **A thing is made in steps.** An event out of a file can be a series with times that were called off or moved: each of these is a change
//!   of its own, and is stored when the one before it is over. The core counts the steps, and makes the same ones from the same file.
//! - **A change that stopped asks nobody.** It is let go, and what it was about is told as missing or as not certain ([`Store::settle_import_things`]).
//! - **What came in is known by the id its server gave it, and by the text kept of it then.** Taking it out goes by these: what the
//!   user changed since stays.
//! - **The calendar goes only when nothing of the user's is in it or on its way there** ([`Store::remove_import_target`]). They delete a
//!   calendar with what waits in it themselves, and are asked first ([`Store::delete_calendar`]); here nobody was.

use my_mail_model::{
    AccountId, CalendarCall, CalendarWork, ContactCall, ContactNews, ContactWork, EventNews,
    EventOutcome, FolderName, GroupKey, Kept, RemoteId, Timestamp,
};
use rusqlite::params;

use super::losses::{self, LossAbout, LossToAdd};
use super::{FileText, ImportId, ImportKind, ImportState, ImportSums, one, signed, unsigned};
use crate::calendars::changes::{self, ItemCall, ItemState, ItemsAdded, NewItemChange};
use crate::calendars::is_in_use;
use crate::calendars::large::{Safe, columns, from_columns};
use crate::calendars::outcomes::{
    CALENDAR_GONE, CHANGED_ELSEWHERE, FATE_UNKNOWN, GONE, ItemEnd, ItemOutcome,
};
use crate::calendars::rows::{self, ChangeRow, EventRow};
use crate::contacts::{PLACE_GONE, rows as people};
use crate::db::Db;
use crate::{Store, StoreError};

/// What stands in the list for something that isn't in as it was. The same words as the core's kinds.
const REFUSED: &str = "refused";
pub(super) const UNSURE: &str = "unsure";
const SOMETHING: &str = "something";

/// A calendar or an address book of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportShelf {
    /// The source's number for it.
    pub shelf: u32,
    /// What is in it; never mail.
    pub kind: ImportKind,
    /// Its name in the source.
    pub name: FolderName,
    /// Whether what is in it comes in.
    pub is_wanted: bool,
}

/// An event or a contact that waits, or one of its steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportThing {
    /// Its number in the import.
    pub id: i64,
    /// What it is.
    pub kind: ImportKind,
    /// The source's number of its calendar or address book.
    pub shelf: u32,
    /// Where it is in there.
    pub at: u64,
    /// How many of its steps are over.
    pub step: u32,
}

/// How far the calendar, or the group of contacts, is that everything goes into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetState {
    /// Nothing happened yet.
    Wanted,
    /// Its making is one of the waiting changes.
    Asked,
    /// It is there.
    There,
    /// It could not be made. The user can have it tried again.
    Refused,
    /// It was taken out again.
    Removed,
}

impl TargetState {
    const fn word(self) -> &'static str {
        match self {
            Self::Wanted => "wanted",
            Self::Asked => "asked",
            Self::There => "there",
            Self::Refused => "refused",
            Self::Removed => "removed",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        let all = [
            Self::Wanted,
            Self::Asked,
            Self::There,
            Self::Refused,
            Self::Removed,
        ];
        all.into_iter().find(|state| state.word() == word)
    }
}

/// The calendar all events of an import go into, or the group all its contacts do. It is made for the import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTarget {
    /// What goes into it; never mail.
    pub kind: ImportKind,
    /// What it is called.
    pub name: FileText,
    /// How far it is.
    pub state: TargetState,
    /// The address book of a group.
    pub place: Option<RemoteId>,
    /// Its id at the server; the name of a group that is only a name.
    pub remote_id: Option<String>,
    /// It is a group that is only a name on each contact.
    pub is_only_named: bool,
    /// It was to be taken out again, and stays because something is in it or on its way there.
    pub is_in_use: bool,
    /// How many events or contacts were chosen.
    pub chosen: u64,
    /// What became of them so far. Bytes are not counted.
    pub sums: ImportSums,
}

/// What came in, to be taken out again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadeThing {
    /// The number of the event or contact in the import.
    pub thing: i64,
    /// Which part of it: an event can have become several.
    pub part: u32,
    /// What it is.
    pub kind: ImportKind,
    /// Its id at the server; `None` when the server never said it.
    pub remote_id: Option<RemoteId>,
    /// What was kept of it when it came in.
    pub kept: Option<Kept>,
}

/// A step of an event or a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThingStep {
    /// The thing.
    pub thing: i64,
    /// Which step this is: [`ImportThing::step`].
    pub step: u32,
    /// How many it has.
    pub steps: u32,
    /// Which part of it is made, or changed.
    pub part: u32,
    /// What is to be done.
    pub change: NewItemChange,
    /// What of it is lost on the way, told with the first step.
    pub lost: Vec<LossToAdd>,
}

/// Whether a step is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThingSent {
    /// Its change waits, and an engine does it.
    Go,
    /// The calendar, the address book or the event is not there any more. Nothing was stored.
    Gone,
    /// Nothing may begin: the import does not run, its account is being removed, or the thing is not at this step.
    NotNow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    Target,
    Make,
    Change,
    Remove,
    RemoveTarget,
}

impl Does {
    const ALL: [Self; 5] = [
        Self::Target,
        Self::Make,
        Self::Change,
        Self::Remove,
        Self::RemoveTarget,
    ];

    const fn word(self) -> &'static str {
        match self {
            Self::Target => "target",
            Self::Make => "make",
            Self::Change => "change",
            Self::Remove => "remove",
            Self::RemoveTarget => "remove_target",
        }
    }
}

/// For what of an import a change is.
#[derive(Debug, Clone, Copy)]
struct Call {
    change: i64,
    import: ImportId,
    kind: ImportKind,
    does: Does,
    /// The thing and its part; zeros for a target.
    thing: i64,
    part: i64,
    /// It was asked for before, and nobody knows what came of that: what is there now can have been changed since.
    is_again: bool,
}

/// What a server has of a part.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Known {
    id: RemoteId,
    /// What a later change needs; `None` when nobody knows what of it is ours.
    kept: Option<Kept>,
    /// Which version that is, where the server says so.
    version: Option<String>,
}

/// How a change of an import ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CameTo {
    /// It is done, and this is what the server has by it now, as far as it said so.
    Done(Option<Known>),
    /// Nothing of it was done.
    Nothing,
    /// What it was about is not there any more.
    Gone,
    /// Somebody changed it since.
    Changed,
    /// Nobody can say.
    Unknown,
}

const CALLS: &str = "SELECT change_id, import_id, kind, does, coalesce(thing, 0), coalesce(part, 0), is_again FROM import_calls";

fn read_call(db: Db<'_>, row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Call, StoreError>> {
    let (kind, does): (String, String) = (row.get(2)?, row.get(3)?);
    let kind = ImportKind::from_word(&kind);
    let does = Does::ALL.into_iter().find(|own| own.word() == does);
    let (Some(kind), Some(does)) = (kind, does) else {
        return Ok(Err(db.invalid("import_calls", "does")));
    };
    Ok(Ok(Call {
        change: row.get(0)?,
        import: ImportId::new(row.get(1)?),
        kind,
        does,
        thing: row.get(4)?,
        part: row.get(5)?,
        is_again: row.get(6)?,
    }))
}

/// A change is asked for once more, though it may have been done.
pub(crate) fn is_asked_again(db: Db<'_>, change: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE import_calls SET is_again = 1 WHERE change_id = ?1",
        [change],
    )?;
    Ok(())
}

/// Whether a change takes out something that an import brought.
pub(crate) fn is_removal(db: Db<'_>, change: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM import_calls WHERE change_id = ?1 AND does = 'remove'",
        [change],
    )
}

/// Whether a change is one of an import. Nobody is asked about such a one.
pub(crate) fn is_of_import(db: Db<'_>, change: i64) -> Result<bool, StoreError> {
    db.exists("SELECT 1 FROM import_calls WHERE change_id = ?1", [change])
}

/// The user's account of an import that may go on in one of these states.
fn account_in(
    db: Db<'_>,
    id: ImportId,
    states: &[ImportState],
) -> Result<Option<AccountId>, StoreError> {
    let import = one(db, id)?.filter(|own| !own.is_suspended && states.contains(&own.state));
    Ok(import.and_then(|own| own.account))
}

fn note_call(db: Db<'_>, call: &Call) -> Result<(), StoreError> {
    let is_target = matches!(call.does, Does::Target | Does::RemoveTarget);
    db.run(
        "INSERT INTO import_calls (change_id, import_id, kind, does, thing, part) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            call.change,
            call.import.0,
            call.kind.word(),
            call.does.word(),
            (!is_target).then_some(call.thing),
            (!is_target).then_some(call.part),
        ],
    )?;
    Ok(())
}

/// Stores one change, and says its number; `None` when what it is about is gone.
fn add_change(db: Db<'_>, change: &NewItemChange) -> Result<Option<i64>, StoreError> {
    // Of an event nobody has looked at there is no row: calendars keep only what is near.
    if let ItemCall::Event(call) = &change.call
        && let Some(seen) = call.work.seen()
    {
        db.run(
            "INSERT INTO events (calendar_id, remote_id) SELECT c.id, ?3 FROM calendars AS c \
             WHERE c.account_id = ?1 AND c.remote_id = ?2 AND c.gone_since IS NULL \
             AND NOT EXISTS (SELECT 1 FROM events WHERE calendar_id = c.id AND remote_id = ?3)",
            params![
                change.account.to_string(),
                call.calendar.as_str(),
                seen.id.as_str()
            ],
        )?;
    }
    match changes::add(db, std::slice::from_ref(change), None)? {
        ItemsAdded::Step(step) => Ok(Some(step)),
        ItemsAdded::StillMoving | ItemsAdded::Changed | ItemsAdded::Gone => Ok(None),
    }
}

/// Whether the user has something in the calendar or the group that `change` deletes, or on its way there. Anything but such a deletion is
/// none of an import's: then nothing is deleted.
fn is_target_in_use(db: Db<'_>, change: &NewItemChange) -> Result<bool, StoreError> {
    match &change.call {
        ItemCall::Calendar(CalendarCall {
            work: CalendarWork::Delete { calendar },
            ..
        }) => is_in_use(db, change.account, calendar),
        ItemCall::Contact(ContactCall {
            place,
            work:
                ContactWork::DeleteGroup {
                    group: GroupKey::Item(group),
                    ..
                },
            ..
        }) => {
            let Some(place) = people::PlaceRow::named(db, change.account, place)? else {
                return Ok(false);
            };
            let Some(group) = people::GroupRow::named(db, place.id, group.as_str())? else {
                return Ok(false);
            };
            Ok(people::has_people(db, group.id)?
                || !ChangeRow::naming_group(db, group.id)?.is_empty())
        }
        _ => Ok(true),
    }
}

fn send(db: Db<'_>, id: ImportId, own: &ThingStep) -> Result<ThingSent, StoreError> {
    let Some(account) = account_in(db, id, &[ImportState::Running])? else {
        return Ok(ThingSent::NotNow);
    };
    let kind: Option<String> = db.first(
        "SELECT s.kind FROM import_things AS t JOIN import_shelves AS s ON s.import_id = t.import_id AND s.shelf = t.shelf \
         WHERE t.import_id = ?1 AND t.id = ?2 AND t.state = 'waiting' AND t.step = ?3",
        params![id.0, own.thing, own.step],
        |row| row.get(0),
    )?;
    let Some(kind) = kind.as_deref().and_then(ImportKind::from_word) else {
        return Ok(ThingSent::NotNow);
    };
    if account != own.change.account {
        return Ok(ThingSent::NotNow);
    }
    let Some(change) = add_change(db, &own.change)? else {
        return Ok(ThingSent::Gone);
    };
    let does = if own.change.call.key().is_some() {
        Does::Make
    } else {
        Does::Change
    };
    note_call(
        db,
        &Call {
            change,
            import: id,
            kind,
            does,
            thing: own.thing,
            part: own.part.into(),
            is_again: false,
        },
    )?;
    db.run(
        "UPDATE import_things SET state = 'asked', steps = ?3 WHERE import_id = ?1 AND id = ?2",
        params![id.0, own.thing, own.steps],
    )?;
    losses::add(db, id, &own.lost, true)?;
    Ok(ThingSent::Go)
}

/// The loss of a thing as a whole, or of something of it.
fn loss_of(
    db: Db<'_>,
    id: ImportId,
    thing: i64,
    what: &str,
    title: Option<FileText>,
) -> Result<LossToAdd, StoreError> {
    let shelf: Option<u32> = db.first(
        "SELECT shelf FROM import_things WHERE import_id = ?1 AND id = ?2",
        [id.0, thing],
        |row| row.get(0),
    )?;
    // What was told of it before says when it is and what it is called.
    let known: Option<(Option<i64>, Option<String>)> = db.first(
        "SELECT date, title FROM import_losses INDEXED BY import_losses_of_thing \
         WHERE import_id = ?1 AND thing = ?2 ORDER BY id LIMIT 1",
        [id.0, thing],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let (date, known) = known.unwrap_or_default();
    Ok(LossToAdd {
        item: None,
        folder: None,
        date: date.map(Timestamp::from_unix_millis),
        what: what.to_owned(),
        name: None,
        count: Some(1),
        size: None,
        is_loss: true,
        about: Some(LossAbout {
            thing: Some(thing),
            shelf: shelf.unwrap_or(0),
            title: title.or(known.map(FileText::new)),
        }),
    })
}

/// A thing does not come in, or nobody knows whether it did. What was to be missing in it says nothing more.
fn end_without(
    db: Db<'_>,
    id: ImportId,
    thing: i64,
    (state, loss): (&str, &LossToAdd),
) -> Result<bool, StoreError> {
    let ended = db.run(
        "UPDATE import_things SET state = ?3 WHERE import_id = ?1 AND id = ?2 AND state IN ('waiting', 'asked')",
        params![id.0, thing, state],
    )?;
    if ended > 0 {
        losses::forget_thing(db, id, thing)?;
        losses::add(db, id, std::slice::from_ref(loss), true)?;
    }
    Ok(ended > 0)
}

/// One step is over. After the last one the thing is in, if anything of it is.
fn step_over(db: Db<'_>, id: ImportId, thing: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE import_things SET step = step + 1, state = 'waiting' WHERE import_id = ?1 AND id = ?2",
        [id.0, thing],
    )?;
    let is_last = db.exists(
        "SELECT 1 FROM import_things WHERE import_id = ?1 AND id = ?2 AND step >= steps",
        [id.0, thing],
    )?;
    if is_last {
        finish(db, id, thing)
    } else {
        Ok(())
    }
}

/// Nothing more of a thing is to be done.
fn finish(db: Db<'_>, id: ImportId, thing: i64) -> Result<(), StoreError> {
    let is_in = db.exists(
        "SELECT 1 FROM import_made WHERE import_id = ?1 AND thing = ?2",
        [id.0, thing],
    )?;
    if is_in {
        db.run(
            "UPDATE import_things SET state = 'there' WHERE import_id = ?1 AND id = ?2 AND state IN ('waiting', 'asked')",
            [id.0, thing],
        )?;
        return Ok(());
    }
    let loss = loss_of(db, id, thing, REFUSED, None)?;
    end_without(db, id, thing, ("failed", &loss)).map(drop)
}

/// What the server has by a call that is done.
fn made_by(outcome: &ItemOutcome, before: Option<&RemoteId>) -> Option<Known> {
    match outcome {
        ItemOutcome::Event(EventOutcome::Done(saved)) => saved.news.iter().find_map(|news| {
            let EventNews::Event(stored) = news else {
                return None;
            };
            let is_it = stored.event.key().is_none()
                && before.is_none_or(|before| *before == stored.event.id);
            is_it.then(|| Known {
                id: stored.event.id.clone(),
                kept: stored.kept.clone(),
                version: (stored.event.version.as_ref()).map(|own| own.as_str().to_owned()),
            })
        }),
        ItemOutcome::Contact(my_mail_model::ContactOutcome::Done(saved)) => {
            saved.news.iter().find_map(|news| match news {
                ContactNews::Contact(stored) => Some(Known {
                    id: stored.contact.id.clone(),
                    kept: Some(stored.kept.clone()),
                    version: None,
                }),
                _ => None,
            })
        }
        _ => None,
    }
}

/// What is stored of the row a thing became, once its change is over.
fn stored_now(db: Db<'_>, kind: ImportKind, row: Option<i64>) -> Result<Option<Known>, StoreError> {
    let Some(row) = row else {
        return Ok(None);
    };
    let found = match kind {
        ImportKind::Contacts => match people::PersonRow::of(db, row)? {
            Some(person) => Some((person.remote, people::kept(db, row)?, None)),
            None => None,
        },
        _ => match EventRow::of(db, row)? {
            Some(event) => {
                let kept = rows::kept(db, &event)?;
                let text = rows::text(db, event.id)?;
                let version = text.and_then(|text| text.event.version);
                let version = version.map(|own| own.as_str().to_owned());
                Some((event.remote, kept, version))
            }
            None => None,
        },
    };
    // One that is still called as here has no id there.
    let found = found.filter(|(remote, ..)| !remote.starts_with("new:"));
    found
        .map(|(remote, kept, version)| {
            Ok(Known {
                id: rows::remote(db, &remote)?,
                kept,
                version,
            })
        })
        .transpose()
}

/// Whether something else is stored of a part by now than what is known to be ours: another version, or, without one, another text.
fn is_another_now(db: Db<'_>, call: &Call) -> Result<bool, StoreError> {
    type Noted = (
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<[u8; 32]>,
        Option<String>,
    );
    let made: Option<Noted> = db.first(
        "SELECT row_id, remote_id, kept, kept_file, version FROM import_made WHERE import_id = ?1 AND thing = ?2 AND part = ?3",
        params![call.import.0, call.thing, call.part],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )?;
    let Some((row, remote, text, file, version)) = made else {
        return Ok(false);
    };
    let Some(now) = stored_now(db, call.kind, row)? else {
        return Ok(false);
    };
    if remote.as_deref() != Some(now.id.as_str()) {
        return Ok(false);
    }
    // The text can differ by what my-mail keeps with it, and be of the same version.
    if version.is_some() && now.version.is_some() {
        return Ok(version != now.version);
    }
    Ok(columns(now.kept.as_ref()) != (text.as_deref(), file))
}

/// Notes what a thing is at its server. Once nobody knows what was ours in it, nothing that comes later says that.
fn note_made(
    db: Db<'_>,
    call: &Call,
    row: Option<i64>,
    made: Option<&Known>,
) -> Result<(), StoreError> {
    let (text, file) = columns(made.and_then(|made| made.kept.as_ref()));
    let version = made.filter(|made| made.kept.is_some());
    let version = version.and_then(|made| made.version.as_deref());
    db.run(
        "INSERT INTO import_made (import_id, thing, part, row_id, remote_id, kept, kept_file, version) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT DO UPDATE SET remote_id = coalesce(excluded.remote_id, remote_id), version = excluded.version, \
         kept = CASE WHEN kept IS NOT NULL OR kept_file IS NOT NULL THEN excluded.kept END, \
         kept_file = CASE WHEN kept IS NOT NULL OR kept_file IS NOT NULL THEN excluded.kept_file END \
         WHERE excluded.kept IS NOT NULL OR excluded.kept_file IS NOT NULL",
        params![
            call.import.0,
            call.thing,
            call.part,
            row,
            made.map(|made| made.id.as_str()),
            text,
            file,
            version,
        ],
    )?;
    Ok(())
}

/// What a change of an import came to, written down with it.
fn came_to(
    db: Db<'_>,
    call: &Call,
    change: Option<&ChangeRow>,
    end: &CameTo,
) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM import_calls WHERE change_id = ?1",
        [call.change],
    )?;
    let (id, thing) = (call.import, call.thing);
    match (call.does, end) {
        (Does::Target, end) => target_came_to(db, call, change, end),
        (Does::RemoveTarget, end) => {
            let is_gone = matches!(end, CameTo::Done(_) | CameTo::Gone);
            let state = if is_gone { "removed" } else { "there" };
            db.run(
                "UPDATE import_targets SET state = ?3 WHERE import_id = ?1 AND kind = ?2",
                params![id.0, call.kind.word(), state],
            )?;
            Ok(())
        }
        (Does::Make, CameTo::Done(made)) => {
            let row = change.and_then(|change| change.makes.or(change.event).or(change.contact));
            // Found by asking again, it is what is there now, and somebody can have changed it since it was made.
            let made = made.clone();
            let made = made.map(|made| Known {
                kept: made.kept.filter(|_| !call.is_again),
                ..made
            });
            note_made(db, call, row, made.as_ref())?;
            step_over(db, id, thing)
        }
        (Does::Make, CameTo::Unknown) => {
            let loss = loss_of(db, id, thing, UNSURE, None)?;
            end_without(db, id, thing, ("unsure", &loss)).map(drop)
        }
        (Does::Change, CameTo::Done(made)) => {
            if made.is_some() {
                note_made(db, call, None, made.as_ref())?;
            }
            // Nobody knows what was ours in it: the first answer was lost, or this one says only what became of the one time, and what is
            // stored of the rest came from elsewhere meanwhile.
            if call.is_again || made.is_none() && is_another_now(db, call)? {
                db.run(
                    "UPDATE import_made SET kept = NULL, kept_file = NULL WHERE import_id = ?1 AND thing = ?2 AND part = ?3",
                    params![id.0, thing, call.part],
                )?;
            }
            step_over(db, id, thing)
        }
        (Does::Make | Does::Change, _) => {
            // Without anything of it, that it is not in is all there is to say.
            let loss = loss_of(db, id, thing, SOMETHING, None)?;
            losses::add(db, id, &[loss], true)?;
            step_over(db, id, thing)
        }
        (Does::Remove, end) => {
            let state = match end {
                CameTo::Done(_) | CameTo::Gone => "removed",
                CameTo::Changed => "changed",
                CameTo::Nothing | CameTo::Unknown => "unnamed",
            };
            taken_out(db, call, state)
        }
    }
}

fn target_came_to(
    db: Db<'_>,
    call: &Call,
    change: Option<&ChangeRow>,
    end: &CameTo,
) -> Result<(), StoreError> {
    let row = change.and_then(|change| change.calendar.or(change.group));
    let table = match call.kind {
        ImportKind::Contacts => "contact_groups",
        _ => "calendars",
    };
    let remote: Option<String> = match end {
        CameTo::Done(_) => db.first(
            &format!("SELECT remote_id FROM {table} WHERE id = ?1 AND remote_id NOT LIKE 'new:%'"),
            [row],
            |row| row.get(0),
        )?,
        _ => None,
    };
    let state = if remote.is_some() {
        TargetState::There
    } else {
        TargetState::Refused
    };
    db.run(
        "UPDATE import_targets SET state = ?3, remote_id = ?4, row_id = ?5 WHERE import_id = ?1 AND kind = ?2",
        params![call.import.0, call.kind.word(), state.word(), remote, row],
    )?;
    Ok(())
}

/// A part of a thing was to be taken out. The thing is what its parts are: one of them that stays keeps it among those that do.
fn taken_out(db: Db<'_>, call: &Call, state: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE import_made SET state = ?4 WHERE import_id = ?1 AND thing = ?2 AND part = ?3",
        params![call.import.0, call.thing, call.part, state],
    )?;
    db.run(
        "UPDATE import_things SET state = (SELECT CASE WHEN sum(state = 'changed') > 0 THEN 'changed' \
           WHEN sum(state = 'unnamed') > 0 THEN 'unnamed' ELSE 'removed' END FROM import_made WHERE import_id = ?1 AND thing = ?2) \
         WHERE import_id = ?1 AND id = ?2 \
         AND NOT EXISTS (SELECT 1 FROM import_made WHERE import_id = ?1 AND thing = ?2 AND state IN ('there', 'asked'))",
        [call.import.0, call.thing],
    )?;
    Ok(())
}

/// A change is over. When it was one of an import, that is written down in the same transaction.
pub(crate) fn change_is_over(
    db: Db<'_>,
    change: &ChangeRow,
    outcome: &ItemOutcome,
    end: ItemEnd,
) -> Result<(), StoreError> {
    let call = db.first(
        &format!("{CALLS} WHERE change_id = ?1"),
        [change.id],
        |row| read_call(db, row),
    )?;
    let Some(call) = call.transpose()? else {
        return Ok(());
    };
    let is_there = ChangeRow::of(db, change.id)?.is_some();
    let came = match end {
        ItemEnd::Over => {
            let row = change.makes.or(change.event).or(change.contact);
            let before = match &change.call {
                ItemCall::Event(call) => call.work.seen().map(|seen| &seen.id),
                _ => None,
            };
            // What is stored of it goes before: it can have been written in another way since.
            let made = match made_by(outcome, before) {
                Some(made) => Some(made),
                // What is stored can be somebody else's change by now: only its name is certain.
                None if call.does == Does::Make => {
                    stored_now(db, call.kind, row)?.map(|made| Known { kept: None, ..made })
                }
                None => None,
            };
            CameTo::Done(made)
        }
        // A calendar that was made and is gone.
        ItemEnd::Failed if !is_there => CameTo::Gone,
        // What stopped is let go of by `settle`, and the others go on.
        _ => return Ok(()),
    };
    came_to(db, &call, Some(change), &came)
}

/// Looks for changes of an import that ended without an outcome: they stopped, or went with what they were about.
fn settle(db: Db<'_>, id: ImportId) -> Result<(), StoreError> {
    let calls = db.all(
        &format!("{CALLS} WHERE import_id = ?1 ORDER BY change_id"),
        [id.0],
        |row| read_call(db, row),
    )?;
    for call in calls {
        let call = call?;
        // One that was let go with another one is written down by then.
        let is_open = is_of_import(db, call.change)?;
        let Some(change) = ChangeRow::of(db, call.change)? else {
            if is_open {
                came_to(db, &call, None, &CameTo::Unknown)?;
            }
            continue;
        };
        if !matches!(change.state, ItemState::Failed | ItemState::Question) {
            continue;
        }
        let end = ended_as(db, &change)?;
        came_to(db, &call, Some(&change), &end)?;
        changes::let_go(db, change.id)?;
    }
    Ok(())
}

/// What a change that stopped came to.
fn ended_as(db: Db<'_>, change: &ChangeRow) -> Result<CameTo, StoreError> {
    let tries: Option<u32> = db.first(
        "SELECT tries FROM item_changes WHERE id = ?1",
        [change.id],
        |row| row.get(0),
    )?;
    let problem = change.problem.as_deref().unwrap_or_default();
    Ok(match problem {
        GONE | CALENDAR_GONE | PLACE_GONE => CameTo::Gone,
        changes::KEPT_LOST | FATE_UNKNOWN => CameTo::Unknown,
        problem if problem.starts_with(CHANGED_ELSEWHERE) => CameTo::Changed,
        // It was asked again and again, and each time nobody could say.
        _ if change.may_be_done && tries.is_some_and(|tries| tries >= changes::MOST_TRIES) => {
            CameTo::Unknown
        }
        _ => CameTo::Nothing,
    })
}

/// Takes back what no server was asked for yet, and says how many are still on their way.
fn withdraw(db: Db<'_>, id: ImportId) -> Result<u64, StoreError> {
    settle(db, id)?;
    let calls = db.all(
        &format!("{CALLS} WHERE import_id = ?1 AND does IN ('target', 'make', 'change') ORDER BY change_id DESC"),
        [id.0],
        |row| read_call(db, row),
    )?;
    let mut left = 0;
    for call in calls {
        let call = call?;
        let Some(change) = ChangeRow::of(db, call.change)? else {
            continue;
        };
        if change.may_be_done || !matches!(change.state, ItemState::Held | ItemState::Ready) {
            left += 1;
            continue;
        }
        db.run(
            "DELETE FROM import_calls WHERE change_id = ?1",
            [call.change],
        )?;
        changes::take_out(db, &[change.id], &ChangeRow::all(db)?)?;
        if call.does == Does::Target {
            db.run(
                "UPDATE import_targets SET state = 'wanted' WHERE import_id = ?1 AND kind = ?2",
                params![id.0, call.kind.word()],
            )?;
        } else {
            db.run(
                "UPDATE import_things SET state = 'waiting' WHERE import_id = ?1 AND id = ?2 AND state = 'asked'",
                [id.0, call.thing],
            )?;
        }
    }
    if left == 0 {
        // What is half in is in, without the rest.
        let half: Vec<i64> = db.all(
            "SELECT id FROM import_things WHERE import_id = ?1 AND state = 'waiting' AND step > 0",
            [id.0],
            |row| row.get(0),
        )?;
        for thing in half {
            let loss = loss_of(db, id, thing, SOMETHING, None)?;
            losses::add(db, id, &[loss], true)?;
            finish(db, id, thing)?;
        }
    }
    Ok(left)
}

/// Nobody can wait for the changes of `kind` a server was asked for: what became of them is not known. The changes themselves stay as any
/// others of the account and are settled when they can be: the user may have changed what they made by now.
fn leave(db: Db<'_>, id: ImportId, kind: ImportKind) -> Result<(), StoreError> {
    withdraw(db, id)?;
    let calls = db.all(
        &format!("{CALLS} WHERE import_id = ?1 AND kind = ?2 AND does IN ('target', 'make', 'change') ORDER BY change_id"),
        params![id.0, kind.word()],
        |row| read_call(db, row),
    )?;
    for call in calls {
        let call = call?;
        let change = ChangeRow::of(db, call.change)?;
        came_to(db, &call, change.as_ref(), &CameTo::Unknown)?;
    }
    // What is half in ends with that, unless something of the other kind is on its way.
    withdraw(db, id).map(drop)
}

/// What a plan says about events and contacts, stored with it.
pub(super) fn begin(
    db: Db<'_>,
    id: ImportId,
    wanted: &[u32],
    name: Option<&FileText>,
) -> Result<bool, StoreError> {
    for shelf in wanted {
        db.run(
            "UPDATE import_shelves SET is_wanted = 1 WHERE import_id = ?1 AND shelf = ?2",
            params![id.0, shelf],
        )?;
    }
    db.run(
        "INSERT INTO import_targets (import_id, kind, name, chosen) \
         SELECT s.import_id, s.kind, coalesce(?2, ''), count(*) FROM import_shelves AS s \
         JOIN import_things AS t ON t.import_id = s.import_id AND t.shelf = s.shelf \
         WHERE s.import_id = ?1 AND s.is_wanted = 1 GROUP BY s.import_id, s.kind",
        params![id.0, name.map(FileText::as_str)],
    )?;
    db.exists(
        "SELECT 1 FROM import_shelves WHERE import_id = ?1 AND is_wanted = 0",
        [id.0],
    )
}

/// The numbers of an import are kept when its things go.
pub(super) fn keep_sums(db: Db<'_>, id: ImportId) -> Result<(), StoreError> {
    for (kind, sums) in live_sums(db, id)? {
        db.run(
            "UPDATE import_targets SET there = ?3, failed = ?4, unsure = ?5, removed = ?6, unnamed = ?7, changed = ?8 \
             WHERE import_id = ?1 AND kind = ?2",
            params![
                id.0,
                kind.word(),
                signed(sums.there),
                signed(sums.failed),
                signed(sums.unsure),
                signed(sums.removed),
                signed(sums.unnamed),
                signed(sums.changed),
            ],
        )?;
    }
    Ok(())
}

fn live_sums(db: Db<'_>, id: ImportId) -> Result<Vec<(ImportKind, ImportSums)>, StoreError> {
    let found: Vec<(String, String, u64)> = db.all(
        "SELECT s.kind, t.state, count(*) FROM import_things AS t \
         JOIN import_shelves AS s ON s.import_id = t.import_id AND s.shelf = t.shelf AND s.is_wanted = 1 \
         WHERE t.import_id = ?1 GROUP BY s.kind, t.state",
        [id.0],
        |row| Ok((row.get(0)?, row.get(1)?, unsigned(row.get(2)?))),
    )?;
    let mut sums: Vec<(ImportKind, ImportSums)> = Vec::new();
    for (kind, state, count) in found {
        let kind =
            ImportKind::from_word(&kind).ok_or_else(|| db.invalid("import_shelves", "kind"))?;
        let place = sums.iter().position(|(own, _)| *own == kind);
        let place = place.unwrap_or_else(|| {
            sums.push((kind, ImportSums::default()));
            sums.len() - 1
        });
        let Some((_, own)) = sums.get_mut(place) else {
            continue;
        };
        match state.as_str() {
            "waiting" => own.waiting += count,
            "asked" => own.asked += count,
            "there" => own.there += count,
            "failed" => own.failed += count,
            "unsure" => own.unsure += count,
            "removed" => own.removed += count,
            // They stay, so they are there.
            stays => {
                own.there += count;
                if stays == "changed" {
                    own.changed += count;
                } else {
                    own.unnamed += count;
                }
            }
        }
    }
    Ok(sums)
}

fn targets(db: Db<'_>, id: ImportId) -> Result<Vec<ImportTarget>, StoreError> {
    let live = live_sums(db, id)?;
    let rows = db.all(
        "SELECT kind, name, state, place, remote_id, is_only_named, chosen, there, failed, unsure, removed, unnamed, changed, is_in_use \
         FROM import_targets WHERE import_id = ?1 ORDER BY kind",
        [id.0],
        |row| {
            let kind: String = row.get(0)?;
            let state: String = row.get(2)?;
            let place: Option<String> = row.get(3)?;
            let number = |column| row.get(column).map(unsigned);
            let kept = ImportSums {
                there: number(7)?,
                failed: number(8)?,
                unsure: number(9)?,
                removed: number(10)?,
                unnamed: number(11)?,
                changed: number(12)?,
                ..ImportSums::default()
            };
            let target = ImportTarget {
                kind: ImportKind::Calendar,
                name: FileText(row.get(1)?),
                state: TargetState::Wanted,
                place: None,
                remote_id: row.get(4)?,
                is_only_named: row.get(5)?,
                is_in_use: row.get(13)?,
                chosen: number(6)?,
                sums: kept,
            };
            Ok((kind, state, place, target))
        },
    )?;
    let rows = rows.into_iter().map(|(kind, state, place, target)| {
        let kind = ImportKind::from_word(&kind);
        let kind = kind.ok_or_else(|| db.invalid("import_targets", "kind"))?;
        let state = TargetState::from_word(&state);
        let live = live.iter().find(|(own, _)| *own == kind);
        Ok(ImportTarget {
            kind,
            state: state.ok_or_else(|| db.invalid("import_targets", "state"))?,
            place: place.map(|place| rows::remote(db, &place)).transpose()?,
            sums: live.map_or(target.sums, |(_, sums)| *sums),
            ..target
        })
    });
    rows.collect()
}

fn make_target(
    db: Db<'_>,
    id: ImportId,
    kind: ImportKind,
    name: &FileText,
    change: &NewItemChange,
) -> Result<ThingSent, StoreError> {
    let is_wanted = db.exists(
        "SELECT 1 FROM import_targets WHERE import_id = ?1 AND kind = ?2 AND state IN ('wanted', 'refused')",
        params![id.0, kind.word()],
    )?;
    let account = account_in(db, id, &[ImportState::Running])?;
    if !is_wanted || account != Some(change.account) {
        return Ok(ThingSent::NotNow);
    }
    let Some(number) = add_change(db, change)? else {
        return Ok(ThingSent::Gone);
    };
    let place = match &change.call {
        ItemCall::Contact(call) => Some(call.place.as_str()),
        _ => None,
    };
    db.run(
        "UPDATE import_targets SET state = 'asked', name = ?3, place = ?4 WHERE import_id = ?1 AND kind = ?2",
        params![id.0, kind.word(), name.0, place],
    )?;
    let call = Call {
        change: number,
        import: id,
        kind,
        does: Does::Target,
        thing: 0,
        part: 0,
        is_again: false,
    };
    note_call(db, &call)?;
    Ok(ThingSent::Go)
}

/// Whether the deletion of what an import made is on its way.
fn is_target_going(db: Db<'_>, id: ImportId, kind: ImportKind) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM import_calls WHERE import_id = ?1 AND kind = ?2 AND does = 'remove_target'",
        params![id.0, kind.word()],
    )
}

/// Notes whether what an import made has to stay because it is in use.
fn note_use(db: Db<'_>, id: ImportId, kind: ImportKind, is_in_use: bool) -> Result<(), StoreError> {
    if is_in_use {
        tracing::info!("what an import made is in use, and stays");
    }
    db.run(
        "UPDATE import_targets SET is_in_use = ?3 WHERE import_id = ?1 AND kind = ?2 AND state = 'there'",
        params![id.0, kind.word(), is_in_use],
    )?;
    Ok(())
}

fn remove(
    db: Db<'_>,
    id: ImportId,
    own: &MadeThing,
    change: &NewItemChange,
) -> Result<(), StoreError> {
    if account_in(db, id, &[ImportState::Removing])? != Some(change.account) {
        return Ok(());
    }
    let is_there = db.exists(
        "SELECT 1 FROM import_made WHERE import_id = ?1 AND thing = ?2 AND part = ?3 AND state = 'there'",
        params![id.0, own.thing, own.part],
    )?;
    if !is_there {
        return Ok(());
    }
    let mut call = Call {
        change: 0,
        import: id,
        kind: own.kind,
        does: Does::Remove,
        thing: own.thing,
        part: own.part.into(),
        is_again: false,
    };
    match add_change(db, change)? {
        Some(number) => {
            call.change = number;
            note_call(db, &call)?;
            db.run(
                "UPDATE import_made SET state = 'asked' WHERE import_id = ?1 AND thing = ?2 AND part = ?3",
                params![id.0, own.thing, own.part],
            )?;
            Ok(())
        }
        // The user deleted it, or all it was in.
        None => taken_out(db, &call, "removed"),
    }
}

fn made_there(db: Db<'_>, id: ImportId, limit: u32) -> Result<Vec<MadeThing>, StoreError> {
    let found = db.all(
        "SELECT m.thing, m.part, s.kind, m.row_id, m.remote_id, m.kept, m.kept_file \
         FROM import_made AS m INDEXED BY import_made_there \
         JOIN import_things AS t ON t.import_id = m.import_id AND t.id = m.thing \
         JOIN import_shelves AS s ON s.import_id = t.import_id AND s.shelf = t.shelf \
         WHERE m.import_id = ?1 AND m.state = 'there' ORDER BY m.thing, m.part LIMIT ?2",
        params![id.0, limit],
        |row| {
            let made = MadeThing {
                thing: row.get(0)?,
                part: row.get(1)?,
                kind: ImportKind::Calendar,
                remote_id: None,
                kept: from_columns(row.get(5)?, row.get(6)?),
            };
            Ok((
                made,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        },
    )?;
    let found = found.into_iter().map(|(made, kind, row, remote)| {
        let kind = ImportKind::from_word(&kind);
        let kind = kind.ok_or_else(|| db.invalid("import_shelves", "kind"))?;
        // A contact can have another id since; its row went with it.
        let now = match row.filter(|_| kind == ImportKind::Contacts) {
            Some(row) => people::PersonRow::of(db, row)?.map(|person| person.remote),
            None => None,
        };
        let remote = now.filter(|now| !now.starts_with("new:")).or(remote);
        Ok(MadeThing {
            kind,
            remote_id: remote.map(|id| rows::remote(db, &id)).transpose()?,
            ..made
        })
    });
    found.collect()
}

impl Store {
    /// The look found a calendar or an address book, before what is in it. `false` when the import has begun or is dropped.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_import_shelf(
        &self,
        id: ImportId,
        found: ImportShelf,
    ) -> Result<bool, StoreError> {
        let added = self.step(move |db| {
            db.run(
                "INSERT INTO import_shelves (import_id, shelf, kind, name) \
                 SELECT id, ?2, ?3, ?4 FROM imports WHERE id = ?1 AND state = 'new'",
                params![id.0, found.shelf, found.kind.word(), found.name.as_str()],
            )
        });
        Ok(added.await? > 0)
    }

    /// The look found events or contacts, at these places of the calendar or address book with this number, which it told of. `false` as with
    /// [`Store::add_import_shelf`].
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_import_things(
        &self,
        id: ImportId,
        number: u32,
        at: Vec<u64>,
    ) -> Result<bool, StoreError> {
        self.step(move |db| {
            if one(db, id)?.is_none_or(|import| import.state != ImportState::New) {
                return Ok(false);
            }
            let last: Option<i64> = db.first(
                "SELECT coalesce(max(id), 0) FROM import_things WHERE import_id = ?1",
                [id.0],
                |row| row.get(0),
            )?;
            for (thing, at) in (last.unwrap_or(0) + 1..).zip(&at) {
                db.run(
                    "INSERT INTO import_things (import_id, id, shelf, at) VALUES (?1, ?2, ?3, ?4)",
                    params![id.0, thing, number, at.cast_signed()],
                )?;
            }
            Ok(true)
        })
        .await
    }

    /// The calendars and address books of an import's source.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_shelves(&self, id: ImportId) -> Result<Vec<ImportShelf>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let rows = db.all(
                "SELECT shelf, kind, name, is_wanted FROM import_shelves WHERE import_id = ?1 ORDER BY shelf",
                [id.0],
                |row| Ok((row.get(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get(3)?)),
            )?;
            let rows = rows.into_iter().map(|(shelf, kind, name, is_wanted)| {
                let kind = ImportKind::from_word(&kind);
                Ok(ImportShelf {
                    shelf,
                    kind: kind.ok_or_else(|| db.invalid("import_shelves", "kind"))?,
                    name: FolderName::new(&name),
                    is_wanted,
                })
            });
            rows.collect()
        })
        .await
    }

    /// The calendar and the group an import goes into, as far as it brings events and contacts, with their numbers.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_targets(&self, id: ImportId) -> Result<Vec<ImportTarget>, StoreError> {
        self.call(move |connection, path| targets(Db::new(connection, path), id))
            .await
    }

    /// Has the calendar or the group of an import made, under this name, by `change`. On the disk when it is answered.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn make_import_target(
        &self,
        id: ImportId,
        kind: ImportKind,
        name: FileText,
        change: NewItemChange,
    ) -> Result<ThingSent, StoreError> {
        self.durable_step(move |db| make_target(db, id, kind, &name, &change))
            .await
    }

    /// The contacts of an import go into a group that is only a name on each of them. Nothing has to be made for it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn name_import_group(
        &self,
        id: ImportId,
        name: FileText,
        place: RemoteId,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE import_targets SET state = 'there', name = ?2, remote_id = ?2, place = ?3, is_only_named = 1 \
                 WHERE import_id = ?1 AND kind = 'contacts' AND state IN ('wanted', 'refused')",
                params![id.0, name.0, place.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    /// The next events, or the next contacts, of which something is to be done and is not on its way.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn waiting_import_things(
        &self,
        id: ImportId,
        kind: ImportKind,
        limit: u32,
    ) -> Result<Vec<ImportThing>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            db.all(
                "SELECT t.id, t.shelf, t.at, t.step FROM import_things AS t INDEXED BY import_things_open \
                 JOIN import_shelves AS s ON s.import_id = t.import_id AND s.shelf = t.shelf AND s.is_wanted = 1 AND s.kind = ?3 \
                 WHERE t.import_id = ?1 AND t.state = 'waiting' ORDER BY t.id LIMIT ?2",
                params![id.0, limit, kind.word()],
                |row| {
                    Ok(ImportThing {
                        id: row.get(0)?,
                        kind,
                        shelf: row.get(1)?,
                        at: row.get::<_, i64>(2)?.cast_unsigned(),
                        step: row.get(3)?,
                    })
                },
            )
        })
        .await
    }

    /// Stores one step of an event or a contact as a waiting change. On the disk when it is answered.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn send_import_thing(
        &self,
        id: ImportId,
        step: ThingStep,
    ) -> Result<ThingSent, StoreError> {
        self.durable_step(move |db| send(db, id, &step)).await
    }

    /// A step that can't be made: what it is about never came in. The thing goes on with the next one.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn skip_import_step(
        &self,
        id: ImportId,
        thing: i64,
        steps: u32,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            let changed = db.run(
                "UPDATE import_things SET steps = ?3 WHERE import_id = ?1 AND id = ?2 AND state = 'waiting'",
                params![id.0, thing, steps],
            )?;
            if changed > 0 {
                step_over(db, id, thing)?;
            }
            Ok(())
        })
        .await
    }

    /// An event or a contact that waits does not come in, for the reason `loss` says. `false` when it does not wait.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn fail_import_thing(
        &self,
        id: ImportId,
        thing: i64,
        loss: LossToAdd,
    ) -> Result<bool, StoreError> {
        self.step(move |db| end_without(db, id, thing, ("failed", &loss)))
            .await
    }

    /// The calendar, or the group, is gone, and with it the place for all of this kind that wait. Says how many. They are told as one
    /// number, as the core's word `what`.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn fail_import_things(
        &self,
        id: ImportId,
        kind: ImportKind,
        what: String,
    ) -> Result<u64, StoreError> {
        self.step(move |db| {
            // What is half in is in.
            let half: Vec<i64> = db.all(
                "SELECT t.id FROM import_things AS t JOIN import_shelves AS s ON s.import_id = t.import_id AND s.shelf = t.shelf \
                 WHERE t.import_id = ?1 AND s.kind = ?2 AND t.state = 'waiting' AND t.step > 0",
                params![id.0, kind.word()],
                |row| row.get(0),
            )?;
            for thing in half {
                finish(db, id, thing)?;
            }
            let failed = db.run(
                "UPDATE import_things SET state = 'failed' WHERE import_id = ?1 AND state = 'waiting' \
                 AND shelf IN (SELECT shelf FROM import_shelves WHERE import_id = ?1 AND kind = ?2 AND is_wanted = 1)",
                params![id.0, kind.word()],
            )? as u64;
            if failed > 0 {
                let loss = LossToAdd {
                    item: None,
                    folder: None,
                    date: None,
                    what: what.clone(),
                    name: None,
                    count: Some(failed),
                    size: None,
                    is_loss: true,
                    about: None,
                };
                losses::add(db, id, &[loss], true)?;
            }
            Ok(failed)
        })
        .await
    }

    /// Lets go of what stopped among the changes of an import, and writes down what became of it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn settle_import_things(&self, id: ImportId) -> Result<(), StoreError> {
        self.durable_step(move |db| settle(db, id)).await
    }

    /// The import is stopped: what no server was asked for is taken back. Says how many changes are still on their way; at 0 every event and
    /// contact has its outcome, or never began.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn withdraw_import_things(&self, id: ImportId) -> Result<u64, StoreError> {
        self.durable_step(move |db| withdraw(db, id)).await
    }

    /// The import is stopped, and only the user could let the changes of `kind` go on that a server was asked for. It has nothing to do with them
    /// any more, and tells that nobody knows what became of them. They stay with the account as every change that waits does.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn leave_import_things(
        &self,
        id: ImportId,
        kind: ImportKind,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| leave(db, id, kind)).await
    }

    /// How many changes of an import are on their way.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_calls(&self, id: ImportId) -> Result<u64, StoreError> {
        self.call(move |connection, path| {
            let count = Db::new(connection, path).first(
                "SELECT count(*) FROM import_calls WHERE import_id = ?1",
                [id.0],
                |row| row.get(0),
            )?;
            Ok(unsigned(count.unwrap_or(0)))
        })
        .await
    }

    /// What a part of a thing is at the server, for the steps after its making; `None` when it never came in, or nobody knows its id.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_part(
        &self,
        id: ImportId,
        thing: i64,
        part: u32,
    ) -> Result<Option<(RemoteId, Option<Kept>)>, StoreError> {
        let found = self
            .call(move |connection, path| {
                let db = Db::new(connection, path);
                let found = db.first(
                    "SELECT remote_id, kept, kept_file FROM import_made WHERE import_id = ?1 AND thing = ?2 AND part = ?3 \
                     AND remote_id IS NOT NULL",
                    params![id.0, thing, part],
                    |row| Ok((row.get::<_, String>(0)?, from_columns(row.get(1)?, row.get(2)?))),
                )?;
                found
                    .map(|(remote, kept)| Ok((rows::remote(db, &remote)?, kept)))
                    .transpose()
            })
            .await?;
        Ok(found)
    }

    /// The next events and contacts that came in and are to be taken out.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_things_to_remove(
        &self,
        id: ImportId,
        limit: u32,
    ) -> Result<Vec<MadeThing>, StoreError> {
        self.call(move |connection, path| made_there(Db::new(connection, path), id, limit))
            .await
    }

    /// Stores the deletion of something that came in. Without a `change`, or with one that has not with it what was kept of the thing when it
    /// came in, it stays: nobody knows what it is at the server, or whether somebody changed it since.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn remove_import_thing(
        &self,
        id: ImportId,
        made: MadeThing,
        change: Option<NewItemChange>,
    ) -> Result<(), StoreError> {
        self.durable_step(
            move |db| match change.as_ref().filter(|own| own.kept.is_some()) {
                Some(change) => remove(db, id, &made, change),
                None => taken_out(
                    db,
                    &Call {
                        change: 0,
                        import: id,
                        kind: made.kind,
                        does: Does::Remove,
                        thing: made.thing,
                        part: made.part.into(),
                        is_again: false,
                    },
                    "unnamed",
                ),
            },
        )
        .await
    }

    /// Stores the deletion of the calendar or the group an import made. Whoever asks knows from the server that nothing is in it. That can be
    /// old by now, and says nothing of what the user did here and no server has yet: when anything at all is in it, or waits for it, it stays as
    /// it is, and that is noted ([`ImportTarget::is_in_use`]). Says whether the deletion is on its way.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn remove_import_target(
        &self,
        id: ImportId,
        kind: ImportKind,
        change: NewItemChange,
    ) -> Result<bool, StoreError> {
        self.step_with(Safe::AtOnce, vec![change], move |db, change| {
            let Some(change) = change.first() else {
                return Ok(false);
            };
            let is_there = db.exists(
                "SELECT 1 FROM import_targets WHERE import_id = ?1 AND kind = ?2 AND state = 'there'",
                params![id.0, kind.word()],
            )?;
            if !is_there
                || is_target_going(db, id, kind)?
                || account_in(db, id, &[ImportState::Removing])? != Some(change.account)
            {
                return Ok(false);
            }
            // In this transaction: whatever comes later finds a calendar that is being deleted, and is refused.
            if is_target_in_use(db, change)? {
                note_use(db, id, kind, true)?;
                return Ok(false);
            }
            let Some(number) = add_change(db, change)? else {
                return Ok(false);
            };
            // It may have been in use when this was tried before my-mail ended.
            note_use(db, id, kind, false)?;
            let call = Call {
                change: number,
                import: id,
                kind,
                does: Does::RemoveTarget,
                thing: 0,
                part: 0,
                is_again: false,
            };
            note_call(db, &call)?;
            Ok(true)
        })
        .await
    }

    /// Notes why the calendar or the group of an import that is being taken out needs no deletion: something is in it, as the server says, so
    /// it stays (`is_in_use`), or somebody deleted it already. Nothing changes of one that isn't there, or that is on its way out.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn note_import_target(
        &self,
        id: ImportId,
        kind: ImportKind,
        is_in_use: bool,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            if is_target_going(db, id, kind)?
                || account_in(db, id, &[ImportState::Removing])?.is_none() {
                return Ok(());
            }
            if is_in_use {
                return note_use(db, id, kind, true);
            }
            db.run(
                "UPDATE import_targets SET state = 'removed', is_in_use = 0 WHERE import_id = ?1 AND kind = ?2 AND state = 'there'",
                params![id.0, kind.word()],
            )?;
            Ok(())
        })
        .await
    }
}
