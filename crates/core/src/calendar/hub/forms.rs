//! The forms in which events are written: opened, kept on the disk while they are written, sent, and brought back by Undo.
//!
//! **What was written is never only in memory for long**: it is stored a second after the last change, when the form is closed, before
//! it is sent and when my-mail ends. Sending stores the change and forgets the draft at once ([`Store::send_event_draft`]), so
//! nobody is invited twice, whatever happens in between.

use my_mail_model::{
    Answer, EmailAddress, EventId, EventRecord, EventTime, Kept, OccurrenceKey, OccurrenceTime,
    Reminder, RemoteId, StoredError,
};
use my_mail_store::{EventDraftRow, OpenEvent, ShownCalendar};

use super::super::allowed::{Allowed, Edits, Facts, Moves, allowed};
use super::super::days::Wall;
use super::super::details::{Details, Overlap, beside, not_asked};
use super::super::drag::on_own_clock;
use super::super::files::Tray;
use super::super::form::{
    Elsewhere, FormAct, FormEnd, FormFields, FormOffers, FormProblem, FormValue, Fresh, Keeping,
    ShownForm, Words, WordsStand, Writing, WrittenEvent, is_outside_work, moments,
};
use super::super::pane::{self, takes_events};
use super::files;
use super::{
    AccountId, Act, Acting, Agreed, Answered, BTreeMap, CalendarEvent, CalendarId, Calendars,
    Cannot, Clock, Duration, EventSight, Here, Hub, Instant, Key, Mailbox, RETRY, Saving,
    StoreError, Timestamp,
};
use crate::mail::At;
use crate::reading::Desktop;

/// So long after the last change it is stored.
const SOON: Duration = Duration::from_secs(1);

/// Why something with a form did not work.
#[derive(Debug, thiserror::Error)]
pub(super) enum FormError {
    /// The database.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// What was written has no text.
    #[error(transparent)]
    Text(#[from] StoredError),
}

/// How it stands with reading an event whole, for its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reading {
    /// Its server is being asked.
    Asked,
    /// Nobody could say.
    Failed,
    /// It was read, and is as whole as it gets.
    Done,
}

/// One form.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone)]
pub(super) struct Form {
    pub(super) account: AccountId,
    calendar: Option<CalendarId>,
    /// The event it changes, while that is there.
    event: Option<EventId>,
    pub(super) writing: Writing,
    /// Its files. What was done to them is in `writing` too.
    pub(super) tray: Tray,
    pub(super) edits: Edits,
    /// Where the event can be moved to.
    moves: Moves,
    unread_people: usize,
    /// When the event is at its server, and what everybody in it said to it: that is why they are not free then.
    pub(super) at_server: Option<(EventTime, Vec<(EmailAddress, Answer)>)>,
    /// What was typed about it last is longer than anything that is kept: it stands in the editor and nowhere else.
    is_too_long: bool,
    /// The event as the user was shown it.
    sight: Option<EventSight>,
    /// The event as it was looked at last.
    looked: Option<EventSight>,
    /// What the server had said of it by then.
    said: Option<Said>,
    /// What somebody else changed, and when that was seen.
    theirs: Option<(Fresh, Vec<my_mail_model::EventField>, Timestamp)>,
    is_gone: bool,
    draft: Option<i64>,
    keeping: Keeping,
    save_at: Option<Instant>,
    written_at: Option<Timestamp>,
    overlaps: Vec<Overlap>,
    /// It is being sent.
    pub(super) is_held: bool,
    pub(super) told: Option<ShownForm>,
    /// The words have to be told: they are not what the user typed.
    tells_words: bool,
    /// The account that was asked what its calendars can have. Not with every letter: a server that gives no answer is left alone.
    asked: Option<AccountId>,
}

impl Form {
    fn new(account: AccountId, calendar: Option<CalendarId>, writing: Writing) -> Self {
        Self {
            account,
            calendar,
            event: None,
            tray: Tray::of(&writing.files),
            writing,
            edits: Edits::All,
            moves: Moves::Nowhere,
            unread_people: 0,
            at_server: None,
            is_too_long: false,
            sight: None,
            looked: None,
            said: None,
            theirs: None,
            is_gone: false,
            draft: None,
            keeping: Keeping::NotYet,
            save_at: None,
            written_at: None,
            overlaps: Vec::new(),
            is_held: false,
            told: None,
            tells_words: true,
            asked: None,
        }
    }

    fn occurrence(&self) -> Option<OccurrenceKey> {
        self.writing.of.as_ref().and_then(|of| of.occurrence)
    }

    pub(super) fn key(&self) -> Option<Key> {
        Some(Key::Stored {
            event: self.event?,
            occurrence: self.occurrence(),
        })
    }

    /// Something was changed: it is stored soon.
    pub(super) fn touched(&mut self) {
        self.keeping = Keeping::NotYet;
        self.save_at = Some(Instant::now() + SOON);
    }

    /// It is stored under this number.
    pub(super) fn is_kept(&mut self, id: i64, at: Timestamp) {
        self.draft = Some(id);
        self.keeping = Keeping::Kept(at);
        self.save_at = None;
    }

    /// Whether the user may set this now.
    fn takes(&self, value: &FormValue) -> bool {
        let is_own_part = matches!(
            value,
            FormValue::ShowAs(_)
                | FormValue::Privacy(_)
                | FormValue::Categories(_)
                | FormValue::Reminder(_)
        );
        let is_open = match self.edits {
            Edits::All => true,
            Edits::OwnPart => is_own_part,
            Edits::Nothing => false,
        };
        is_open
            && !self.is_held
            && match value {
                FormValue::People(_) | FormValue::Room { .. } => self.unread_people == 0,
                FormValue::Words(_) => self.writing.words_are_open(),
                FormValue::Calendar(_) => self.writing.of.is_none(),
                _ => true,
            }
    }
}

/// All forms, and what goes with them.
#[derive(Default)]
pub(super) struct Forms {
    pub(super) open: BTreeMap<u64, Form>,
    /// What was thrown away last.
    discarded: Option<Form>,
    /// What is not sent, as it was told last.
    told: Vec<WrittenEvent>,
    /// It has to be read from the store again.
    pub(super) reads_again: bool,
    /// The events that are read for their words.
    reading: BTreeMap<EventId, (AccountId, Reading)>,
}

/// An event as it is stored now, with its series.
struct Now {
    sight: EventSight,
    open: OpenEvent,
    series: Option<EventRecord>,
    said: Said,
}

/// The texts of the server for an event and for its series: nothing the user does changes them before the server has it.
type Said = (Option<Kept>, Option<Kept>);

impl Forms {
    /// What was written and is about no event there is: it stands in the calendar by itself.
    pub(super) fn by_themselves(&self) -> Vec<WrittenEvent> {
        let told = self.told.iter();
        told.filter(|one| one.key.is_none()).cloned().collect()
    }

    /// Everything that names a copy of a file is in the store as it stands.
    pub(super) fn are_settled(&self, order: &[AccountId]) -> bool {
        let is_loose = |form: &Form| {
            let is_new = form.save_at.is_some() || form.draft.is_none();
            form.tray.has_copies() && (is_new || !order.contains(&form.account))
        };
        let discarded = self.discarded.as_ref();
        discarded.is_none_or(|form| !form.tray.has_copies()) && !self.open.values().any(is_loose)
    }

    /// None is open, and what the store has is still to be read.
    pub(super) fn new() -> Self {
        Self {
            reads_again: true,
            ..Self::default()
        }
    }
}

fn words_stand(words: &Words, reading: Option<Reading>) -> WordsStand {
    match (words, reading) {
        (Words::Whole(_), _) => WordsStand::Whole,
        (Words::InPart(_), _) => WordsStand::InPart,
        (Words::NotRead, Some(Reading::Failed | Reading::Done)) => WordsStand::CannotBeRead,
        (Words::NotRead, _) => WordsStand::Reading,
    }
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    /// When a form has to be stored next.
    pub(super) fn next_save(&self) -> Option<Instant> {
        self.forms
            .open
            .values()
            .filter_map(|form| form.save_at)
            .min()
    }

    /// Does what the user does with a form.
    pub(super) async fn form(&mut self, number: u64, act: &FormAct) {
        let here = self.here().await;
        let is_opening = matches!(
            act,
            FormAct::New { .. }
                | FormAct::Edit { .. }
                | FormAct::Resume { .. }
                | FormAct::Drop { .. }
                | FormAct::BringBack
        );
        let done = if is_opening {
            self.open_form(number, act, &here).await
        } else if self.forms.open.contains_key(&number) {
            self.in_form(number, act, &here).await
        } else {
            // It was closed or sent a moment ago.
            tracing::debug!("a form that is not open any more");
            return;
        };
        if let Err(error) = done {
            tracing::warn!(%error, "a form of the calendar cannot be read or stored");
            if is_opening {
                self.end_form(number, FormEnd::Cannot(Cannot::NotRead));
            } else if let Some(form) = self.forms.open.get_mut(&number) {
                form.keeping = Keeping::Failed;
            }
        }
        if is_opening && let Err(error) = self.follow_files().await {
            tracing::warn!(%error, "the files of an event cannot be looked for");
        }
        self.tell_form(number, &here);
    }

    fn end_form(&mut self, number: u64, end: FormEnd) {
        if let Some(mut form) = self.forms.open.remove(&number) {
            form.tray.stops();
        }
        self.files.form_ended(number);
        self.emit(CalendarEvent::FormEnded { form: number, end });
    }

    // ----- Opening -----

    async fn open_form(
        &mut self,
        number: u64,
        act: &FormAct,
        here: &Here,
    ) -> Result<(), FormError> {
        self.list().await?;
        match act {
            FormAct::New {
                calendar,
                time,
                title,
            } => {
                self.open_new(number, *calendar, *time, title.clone(), here)
                    .await
            }
            FormAct::Edit { key } => match key {
                Key::Stored { event, occurrence } => {
                    self.open_event_form(number, *event, *occurrence, here)
                        .await
                }
                Key::Draft(draft) => self.open_draft(number, *draft, here).await,
                Key::Old(_) => {
                    self.end_form(number, FormEnd::Cannot(Cannot::NotRead));
                    Ok(())
                }
            },
            FormAct::Resume { draft } => self.open_draft(number, *draft, here).await,
            FormAct::Drop { draft } => {
                self.open_draft(number, *draft, here).await?;
                // One that is open in its window is thrown away there.
                self.in_form(number, &FormAct::Discard, here).await
            }
            _ => {
                let Some(form) = self.forms.discarded.take() else {
                    self.end_form(number, FormEnd::Cannot(Cannot::Gone));
                    return Ok(());
                };
                self.forms.open.insert(number, form);
                self.meet(number, here, false).await?;
                self.save_form(number).await
            }
        }
    }

    /// The calendars of the store, those that are just being deleted left out.
    pub(super) fn record(&self, calendar: Option<CalendarId>) -> Option<&ShownCalendar> {
        let calendar = calendar?;
        self.records.iter().find(|one| one.id == calendar)
    }

    fn usual(&self, calendar: Option<CalendarId>) -> &[Reminder] {
        self.record(calendar)
            .map_or(&[], |one| &one.record.usual_reminders)
    }

    /// The reminder a new event has by itself: that of its calendar where it has some for all, else the user's for what has a time.
    fn new_reminder(&self, calendar: Option<CalendarId>, time: &EventTime) -> Option<u32> {
        let usual = self.usual(calendar);
        if !usual.is_empty() {
            return my_mail_model::Reminders::Usual.shown(usual);
        }
        let reminder = self.settings.borrow().calendar.reminder;
        reminder.filter(|_| matches!(time, EventTime::Timed { .. }))
    }

    /// The calendar a new event is in where nobody chose one for it.
    pub(super) fn first_calendar(&self) -> Option<CalendarId> {
        pane::for_new_events(&self.records, &self.order, None)
    }

    async fn open_new(
        &mut self,
        number: u64,
        calendar: Option<CalendarId>,
        time: OccurrenceTime,
        title: String,
        here: &Here,
    ) -> Result<(), FormError> {
        let chosen = self.record(calendar).filter(|one| takes_events(one));
        let calendar = chosen.map(|one| one.id).or(self.first_calendar());
        let account = self.record(calendar).map(|one| one.account);
        let (Some(account), Some(time)) = (
            account.or(self.order.first().copied()),
            on_the_wall(time, &here.wall),
        ) else {
            self.end_form(number, FormEnd::Cannot(Cannot::NotOffered));
            return Ok(());
        };
        let reminder = self.new_reminder(calendar, &time);
        let writing = Writing::new(time, reminder, title);
        let mut form = Form::new(account, calendar, writing);
        if form.writing.is_changed() {
            form.touched();
        }
        self.forms.open.insert(number, form);
        Ok(self.look_beside(number, here).await?)
    }

    async fn open_event_form(
        &mut self,
        number: u64,
        event: EventId,
        occurrence: Option<OccurrenceKey>,
        here: &Here,
    ) -> Result<(), FormError> {
        let is_same = |form: &Form| form.event == Some(event) && form.occurrence() == occurrence;
        let mut open = self.forms.open.iter();
        if let Some((other, _)) = open.find(|(_, form)| is_same(form)) {
            let end = FormEnd::IsOpen { form: *other };
            self.emit(CalendarEvent::FormEnded { form: number, end });
            return Ok(());
        }
        // What was written to it before.
        for row in self.store.event_drafts().await? {
            if row.is_change
                && row.event == Some(event)
                && let Some(writing) = written(&row)
                && writing
                    .of
                    .as_ref()
                    .is_some_and(|of| of.occurrence == occurrence)
            {
                return self.resume(number, &row, writing, here).await;
            }
        }
        self.asks_anew(event);
        let Some(now) = self.look_at_event(event, occurrence).await? else {
            self.end_form(number, FormEnd::Cannot(Cannot::Gone));
            return Ok(());
        };
        let Some(record) = self.record(Some(now.open.calendar)) else {
            self.end_form(number, FormEnd::Cannot(Cannot::Gone));
            return Ok(());
        };
        let (account, usual) = (record.account, &record.record.usual_reminders);
        let fresh = Fresh::of(&now.open.event, now.series.as_ref(), usual);
        let may = self.may(&now.open);
        if may.edits == Edits::Nothing {
            let why = may.not_now.map_or(Cannot::NotOffered, Cannot::NotNow);
            self.end_form(number, FormEnd::Cannot(why));
            return Ok(());
        }
        let writing = Writing::of(&fresh, occurrence);
        let mut form = Form::new(account, Some(now.open.calendar), writing);
        form.event = Some(event);
        (form.edits, form.moves) = (may.edits, may.moves);
        form.unread_people = fresh.unread_people;
        form.at_server = Some((fresh.fields.time, fresh.answers));
        form.sight = Some(now.sight.clone());
        form.looked = Some(now.sight);
        form.said = Some(now.said);
        self.forms.open.insert(number, form);
        self.read_whole(&now.open);
        Ok(self.look_beside(number, here).await?)
    }

    async fn open_draft(&mut self, number: u64, draft: i64, here: &Here) -> Result<(), FormError> {
        let mut open = self.forms.open.iter();
        if let Some((other, _)) = open.find(|(_, form)| form.draft == Some(draft)) {
            let end = FormEnd::IsOpen { form: *other };
            self.emit(CalendarEvent::FormEnded { form: number, end });
            return Ok(());
        }
        let rows = self.store.event_drafts().await?;
        let row = rows.iter().find(|row| row.id == Some(draft));
        match row.map(|row| (row, written(row))) {
            Some((row, Some(writing))) => self.resume(number, row, writing, here).await,
            Some((_, None)) => {
                self.end_form(number, FormEnd::Cannot(Cannot::NotRead));
                Ok(())
            }
            None => {
                self.end_form(number, FormEnd::Cannot(Cannot::Gone));
                Ok(())
            }
        }
    }

    async fn resume(
        &mut self,
        number: u64,
        row: &EventDraftRow,
        writing: Writing,
        here: &Here,
    ) -> Result<(), FormError> {
        if let Some(event) = row.event {
            self.asks_anew(event);
        }
        let calendar = self.record(row.calendar).map(|one| one.id);
        let mut form = Form::new(row.account, calendar, writing);
        form.event = row.event;
        form.draft = row.id;
        form.keeping = Keeping::Kept(row.changed_at);
        form.written_at = Some(row.changed_at);
        self.forms.open.insert(number, form);
        self.meet(number, here, false).await?;
        Ok(self.look_beside(number, here).await?)
    }

    // ----- Writing -----

    async fn in_form(&mut self, number: u64, act: &FormAct, here: &Here) -> Result<(), FormError> {
        let Some(form) = self.forms.open.get_mut(&number) else {
            return Ok(());
        };
        if form.is_held {
            // What stands there is what is being sent.
            form.told = None;
            return Ok(());
        }
        match act {
            FormAct::Set(value) => self.set(number, value.clone(), here).await,
            FormAct::LookAtDay(day) => {
                self.free.look_at(number, *day);
                Ok(())
            }
            FormAct::Send { request, agreed } => {
                self.send_form(number, *request, *agreed, here).await
            }
            FormAct::TakeTheirs | FormAct::KeepMine => {
                if let Some((fresh, fields, _)) = form.theirs.take() {
                    if *act == FormAct::TakeTheirs {
                        form.writing.takes_theirs(&fresh, &fields);
                        form.tells_words = true;
                    } else {
                        form.writing.keeps_mine(&fresh);
                    }
                    form.sight.clone_from(&form.looked);
                    form.touched();
                }
                Ok(self.look_beside(number, here).await?)
            }
            FormAct::AsNew => {
                self.becomes_new(number);
                Ok(())
            }
            FormAct::StartOver => {
                let (event, occurrence) = (form.event, form.occurrence());
                let Some(event) = event else {
                    return Ok(());
                };
                self.drop_draft(number).await?;
                if let Some(mut form) = self.forms.open.remove(&number) {
                    form.tray.stops();
                }
                self.open_event_form(number, event, occurrence, here)
                    .await?;
                Ok(self.follow_files().await?)
            }
            FormAct::Close => {
                if form.writing.is_changed() {
                    self.save_form(number).await?;
                    if let Some(draft) = self.forms.open.get(&number).and_then(|form| form.draft) {
                        self.end_form(number, FormEnd::Kept { draft });
                    }
                } else {
                    self.drop_draft(number).await?;
                    self.end_form(number, FormEnd::Unchanged);
                }
                Ok(())
            }
            FormAct::Discard => {
                self.drop_draft(number).await?;
                if let Some(mut form) = self.forms.open.remove(&number) {
                    form.tray.stops();
                    // Its own copies stay as long as it can be brought back; those of the one before it go.
                    self.files.is_untidy = true;
                    self.forms.discarded = Some(Form {
                        told: None,
                        tells_words: true,
                        ..form
                    });
                }
                self.end_form(number, FormEnd::Discarded);
                Ok(())
            }
            FormAct::Attach(files) => {
                self.attach(number, &files.0);
                Ok(())
            }
            FormAct::Detach { file } => {
                self.detach(number, *file);
                Ok(())
            }
            FormAct::TryFileAgain { file } => {
                self.try_file_again(number, *file);
                Ok(())
            }
            FormAct::New { .. }
            | FormAct::Edit { .. }
            | FormAct::Resume { .. }
            | FormAct::Drop { .. }
            | FormAct::BringBack => Ok(()),
        }
    }

    /// The event is gone, and what stands in the form becomes one of its own.
    fn becomes_new(&mut self, number: u64) {
        let form = self.forms.open.get(&number).filter(|form| form.is_gone);
        let Some(form) = form else {
            return;
        };
        let (calendar, time) = (form.calendar, form.writing.now.time.clone());
        let reminder = self.new_reminder(calendar, &time);
        if let Some(form) = self.forms.open.get_mut(&number) {
            form.writing.becomes_new(reminder);
            form.tray.becomes_new();
            form.writing.files = form.tray.work();
            (form.event, form.sight, form.looked) = (None, None, None);
            form.said = None;
            (form.is_gone, form.theirs) = (false, None);
            (form.edits, form.moves, form.unread_people) = (Edits::All, Moves::Nowhere, 0);
            form.at_server = None;
            form.tells_words = true;
            form.touched();
        }
    }

    async fn set(&mut self, number: u64, value: FormValue, here: &Here) -> Result<(), FormError> {
        let goes_in = match &value {
            FormValue::Calendar(calendar) => {
                self.record(Some(*calendar)).filter(|one| takes_events(one))
            }
            _ => None,
        };
        let goes_in = goes_in.map(|one| (one.id, one.account));
        let Some(form) = self.forms.open.get_mut(&number) else {
            return Ok(());
        };
        if !form.takes(&value) {
            // The interface shows again what is so.
            (form.told, form.tells_words) = (None, true);
            return Ok(());
        }
        let is_about_time = matches!(value, FormValue::Time(_) | FormValue::Repeats(_));
        let brings_more = matches!(
            value,
            FormValue::Time(_) | FormValue::Calendar(_) | FormValue::People(_)
        );
        match value {
            FormValue::Calendar(_) => {
                let Some((calendar, account)) = goes_in else {
                    form.told = None;
                    return Ok(());
                };
                (form.calendar, form.account) = (Some(calendar), account);
            }
            FormValue::Words(html) => {
                let words = Words::typed(&html);
                // It stays in the editor, for the user to make it shorter, and nothing is sent until then.
                form.is_too_long = words.is_none();
                let Some(words) = words else {
                    return Ok(());
                };
                form.writing.words = words;
            }
            value => form.writing.set(value),
        }
        form.touched();
        if brings_more {
            self.bring_along(number);
        }
        if is_about_time {
            self.look_beside(number, here).await?;
        }
        Ok(())
    }

    /// What a new event gets by itself with its calendar, its time and its guests.
    fn bring_along(&mut self, number: u64) {
        let Some(form) = self.forms.open.get(&number) else {
            return;
        };
        let reminder = self.new_reminder(form.calendar, &form.writing.now.time);
        let record = self.record(form.calendar);
        let gives_links = record.is_some_and(|one| one.record.makes_links.is_some());
        let is_wanted = self.settings.borrow().calendar.online;
        if let Some(form) = self.forms.open.get_mut(&number) {
            form.writing.has_usual_reminder(reminder);
            form.writing.follows_guests(gives_links, is_wanted);
        }
    }

    /// What else is at the time that stands in the form.
    async fn look_beside(&mut self, number: u64, here: &Here) -> Result<(), StoreError> {
        let Some(form) = self.forms.open.get(&number) else {
            return Ok(());
        };
        let time = moments(&form.writing.now.time, &here.wall);
        let is_right = match time {
            OccurrenceTime::Timed(from, until) => from < until,
            OccurrenceTime::AllDay(..) => false,
        };
        let key = form.key().unwrap_or(Key::Draft(0));
        let overlaps = if is_right {
            beside(&self.store, &key, time, here).await?.overlaps
        } else {
            Vec::new()
        };
        if let Some(form) = self.forms.open.get_mut(&number) {
            form.overlaps = overlaps;
        }
        Ok(())
    }

    // ----- Keeping -----

    /// Stores the forms whose time has come.
    pub(super) async fn save_due(&mut self) {
        let now = Instant::now();
        let is_due = |form: &Form| form.save_at.is_some_and(|at| at <= now);
        let due = self.forms.open.iter().filter(|(_, form)| is_due(form));
        let due: Vec<u64> = due.map(|(number, _)| *number).collect();
        self.save_all(due).await;
    }

    /// Stores every form that has something new, before my-mail ends.
    pub(super) async fn save_forms(&mut self) {
        self.saves_the_left();
        let new = |form: &Form| form.save_at.is_some();
        let new = self.forms.open.iter().filter(|(_, form)| new(form));
        let new: Vec<u64> = new.map(|(number, _)| *number).collect();
        self.save_all(new).await;
    }

    async fn save_all(&mut self, numbers: Vec<u64>) {
        let here = self.here().await;
        for number in numbers {
            if let Err(error) = self.save_form(number).await {
                tracing::warn!(%error, "an event that is being written cannot be stored");
                if let Some(form) = self.forms.open.get_mut(&number) {
                    form.keeping = Keeping::Failed;
                    form.save_at = Some(Instant::now() + RETRY);
                }
            }
            self.tell_form(number, &here);
        }
    }

    /// Stores a form as it stands; one that says nothing of its own is not kept.
    pub(super) async fn save_form(&mut self, number: u64) -> Result<(), FormError> {
        let Some(form) = self.forms.open.get(&number) else {
            return Ok(());
        };
        if !form.writing.is_changed() {
            return Ok(self.drop_draft(number).await?);
        }
        let row = self.row(form).await?;
        let at = row.changed_at;
        let id = self.keep_row(number, row).await?;
        if let Some(form) = self.forms.open.get_mut(&number) {
            form.is_kept(id, at);
        }
        self.forms.reads_again = true;
        Ok(())
    }

    /// Stores what a form is. When its account was removed for good, what is written is still the user's: another account keeps it.
    async fn keep_row(&mut self, number: u64, row: EventDraftRow) -> Result<i64, StoreError> {
        let kept = self.store.keep_event_draft(row.clone()).await;
        let another = self.order.iter().find(|id| **id != row.account).copied();
        let (Err(StoreError::NotFound { id }), Some(account)) = (&kept, another) else {
            return kept;
        };
        if *id != row.account {
            return kept;
        }
        let row = EventDraftRow {
            id: None,
            account,
            calendar: None,
            event: None,
            ..row
        };
        let kept = self.store.keep_event_draft(row).await?;
        if let Some(form) = self.forms.open.get_mut(&number) {
            (form.account, form.calendar, form.event) = (account, None, None);
        }
        Ok(kept)
    }

    /// A form of an account that is being removed is stored once more before it ends: its draft may have gone with the account.
    fn saves_the_left(&mut self) {
        for form in self.forms.open.values_mut() {
            if !self.order.contains(&form.account) {
                form.touched();
            }
        }
    }

    /// A form as it is stored.
    pub(super) async fn row(&self, form: &Form) -> Result<EventDraftRow, FormError> {
        let here = self.here().await;
        let fields = form.writing.to_stored();
        let added = form.writing.files.added.iter();
        Ok(EventDraftRow {
            id: form.draft,
            account: form.account,
            calendar: form.calendar,
            event: form.event,
            is_change: form.writing.of.is_some(),
            fields: fields?,
            time: moments(&form.writing.now.time, &here.wall),
            files: added.map(|file| file.copy.clone()).collect(),
            changed_at: here.now,
        })
    }

    async fn drop_draft(&mut self, number: u64) -> Result<(), StoreError> {
        let draft = self.forms.open.get(&number).and_then(|form| form.draft);
        if let Some(draft) = draft {
            self.store.drop_event_draft(draft).await?;
            self.forms.reads_again = true;
            self.files.is_untidy = true;
        }
        if let Some(form) = self.forms.open.get_mut(&number) {
            (form.draft, form.save_at) = (None, None);
            form.keeping = Keeping::NotYet;
        }
        Ok(())
    }

    pub(super) fn tell_written_again(&self) {
        if !self.forms.told.is_empty() {
            self.emit(CalendarEvent::Written(self.forms.told.clone()));
        }
    }

    /// Tells what was written and not sent, when it is not what was told last.
    pub(super) async fn read_written(&mut self) -> Result<(), StoreError> {
        let rows = self.store.event_drafts().await?;
        let rows = rows.iter().filter(|row| self.order.contains(&row.account));
        let all: Vec<_> = rows
            .filter_map(|row| {
                let writing = written(row)?;
                let occurrence = writing.of.as_ref().and_then(|of| of.occurrence);
                let says = writing.now;
                Some(WrittenEvent {
                    id: row.id?,
                    account: row.account,
                    calendar: row.calendar,
                    key: row.event.map(|event| Key::Stored { event, occurrence }),
                    is_change: row.is_change,
                    has_people: says.has_people(),
                    is_private: says.privacy != my_mail_model::Privacy::Normal,
                    repeats: says.repeats.is_some(),
                    is_online: says.online,
                    title: says.title,
                    place: says.place,
                    time: row.time,
                    at: row.changed_at,
                })
            })
            .collect();
        self.forms.reads_again = false;
        if all != self.forms.told {
            self.emit(CalendarEvent::Written(all.clone()));
            self.forms.told = all;
        }
        Ok(())
    }

    // ----- Sending -----

    async fn send_form(
        &mut self,
        number: u64,
        request: u64,
        agreed: Agreed,
        here: &Here,
    ) -> Result<(), FormError> {
        self.list().await?;
        self.meet(number, here, false).await?;
        let Some(form) = self.forms.open.get(&number) else {
            return Ok(());
        };
        let offers = self.offers(form);
        if let Some(problem) = problems(form, &offers, here).first() {
            let why = Cannot::Unfinished(*problem);
            self.emit(CalendarEvent::CannotBeDone { request, why });
            return Ok(());
        }
        let is_new = form.writing.of.is_none();
        if !is_new && !form.writing.is_changed() {
            self.emit(CalendarEvent::NothingToDo { request });
            self.drop_draft(number).await?;
            self.end_form(number, FormEnd::Unchanged);
            return Ok(());
        }
        let act = match (form.key(), form.calendar) {
            (Some(key), _) => Act::Change {
                key,
                wish: Box::new(form.writing.wish(&offers)),
            },
            (None, Some(calendar)) => {
                let mut draft = form.writing.draft(&offers);
                if self.usual(Some(calendar)).is_empty() {
                    // The calendar knows nothing of the reminder that stands in the form.
                    draft.says.reminder = Some(form.writing.now.reminder);
                }
                Act::Make {
                    calendar,
                    draft: Box::new(draft),
                }
            }
            (None, None) => return Ok(()),
        };
        // Before anything goes on its way it is on the disk.
        let row = self.row(form).await?;
        let kept = self.keep_row(number, row).await;
        match kept {
            Ok(id) => {
                self.forms.reads_again = true;
                if let Some(form) = self.forms.open.get_mut(&number) {
                    (form.draft, form.save_at) = (Some(id), None);
                    form.keeping = Keeping::Kept(here.now);
                    form.is_held = true;
                }
            }
            Err(error) => {
                let why = Cannot::NotWritten;
                self.emit(CalendarEvent::CannotBeDone { request, why });
                return Err(error.into());
            }
        }
        self.do_act(Acting {
            request,
            act,
            agreed,
            form: Some(number),
        })
        .await;
        Ok(())
    }

    /// What a form gives along when it is sent: its draft, and the event as the user was shown it.
    pub(super) fn sight_of(&self, form: Option<u64>) -> Option<EventSight> {
        self.forms.open.get(&form?)?.sight.clone()
    }

    pub(super) fn draft_of(&self, form: Option<u64>) -> Option<i64> {
        self.forms.open.get(&form?)?.draft
    }

    /// What was sent from a form came to this.
    pub(super) async fn form_answered(&mut self, number: u64, answer: &CalendarEvent) {
        let here = self.here().await;
        let Some(form) = self.forms.open.get_mut(&number) else {
            return;
        };
        form.is_held = false;
        let done = match answer {
            CalendarEvent::Done { step, .. } => {
                self.forms.reads_again = true;
                self.end_form(number, FormEnd::Sent { step: *step });
                Ok(())
            }
            CalendarEvent::NothingToDo { .. } => {
                let done = self.drop_draft(number).await;
                self.end_form(number, FormEnd::Unchanged);
                done
            }
            _ => self.meet(number, &here, false).await,
        };
        if let Err(error) = done {
            tracing::warn!(%error, "a form cannot be followed after it was sent");
        }
        self.tell_form(number, &here);
    }

    /// The user is about to change something, in the grid for one: what others wrote until now is not theirs. Without this a form would
    /// take it for the user's own afterwards.
    pub(super) async fn note_others(&mut self) {
        if self.forms.open.is_empty() {
            return;
        }
        let here = self.here().await;
        if let Err(error) = self.meet_all(&here, false).await {
            tracing::warn!(%error, "a form cannot be followed");
        }
    }

    /// The user changed something in another place: no form takes that for somebody else's doing.
    pub(super) async fn follow_user(&mut self) {
        if self.forms.open.is_empty() {
            return;
        }
        let here = self.here().await;
        if let Err(error) = self.meet_all(&here, true).await {
            tracing::warn!(%error, "a form cannot be followed");
        }
    }

    // ----- The event it is about -----

    async fn look_at_event(
        &self,
        event: EventId,
        occurrence: Option<OccurrenceKey>,
    ) -> Result<Option<Now>, StoreError> {
        let Some(mut sight) = self.store.event_sight(event).await? else {
            return Ok(None);
        };
        loop {
            let open = self.store.open_event(event, occurrence).await?;
            let Some(open) = open.filter(|open| open.is_there) else {
                return Ok(None);
            };
            let series = match open.series {
                Some(series) => self.store.open_event(series, None).await?,
                None => None,
            };
            let Some(now) = self.store.event_sight(event).await? else {
                return Ok(None);
            };
            if now == sight {
                let (series, of_series) = series.map(|one| (one.event, one.kept)).unzip();
                let said = (open.kept.clone(), of_series.flatten());
                return Ok(Some(Now {
                    sight,
                    open,
                    series,
                    said,
                }));
            }
            sight = now;
        }
    }

    fn may(&self, open: &OpenEvent) -> Allowed {
        let record = self.record(Some(open.calendar));
        let rights = record.map(|one| one.record.calendar.rights);
        let client = record.and_then(|one| self.client_of(one.account));
        let may = allowed(
            &Facts::of(&open.event, false),
            &rights.unwrap_or_default(),
            &not_asked(),
            matches!(client, Some(Calendars::Dav(_))),
        );
        // What is on its way stays on it.
        if self.moves().contains(&(open.id, Saving::Moving)) {
            return Allowed {
                moves: Moves::Nowhere,
                ..may
            };
        }
        may
    }

    /// Looks at every event that is written to, as something may have changed. `by_user`: they did it themselves in another place.
    pub(super) async fn meet_all(&mut self, here: &Here, by_user: bool) -> Result<(), StoreError> {
        let numbers: Vec<u64> = self.forms.open.keys().copied().collect();
        for number in numbers {
            self.meet(number, here, by_user).await?;
            self.look_beside(number, here).await?;
            self.tell_form(number, here);
        }
        Ok(())
    }

    /// Looks at the event a form is about, as it is now.
    async fn meet(&mut self, number: u64, here: &Here, by_user: bool) -> Result<(), StoreError> {
        let Some(form) = self.forms.open.get(&number) else {
            return Ok(());
        };
        if form.writing.of.is_none() {
            let there = self.record(form.calendar).is_some_and(takes_events);
            if !there && let Some(form) = self.forms.open.get_mut(&number) {
                form.calendar = None;
            }
            return Ok(());
        }
        let now = match form.event {
            Some(event) => self.look_at_event(event, form.occurrence()).await?,
            None => None,
        };
        // A calendar that is gone took it along.
        let now = now.and_then(|now| {
            let record = self.record(Some(now.open.calendar))?;
            let usual = record.record.usual_reminders.clone();
            Some((self.may(&now.open), now, usual))
        });
        let Some((may, now, usual)) = now else {
            if let Some(form) = self.forms.open.get_mut(&number) {
                (form.is_gone, form.theirs, form.looked) = (true, None, None);
                form.said = None;
            }
            return Ok(());
        };
        self.read_whole(&now.open);
        let Some(form) = self.forms.open.get_mut(&number) else {
            return Ok(());
        };
        let words_are_new = !form.writing.words_are_open() && now.open.event.description.is_some();
        (form.is_gone, form.edits, form.moves) = (false, may.edits, may.moves);
        form.calendar = Some(now.open.calendar);
        // Between two looks somebody else can have written to it as well.
        let is_own = by_user && form.said.as_ref() == Some(&now.said);
        form.said = Some(now.said);
        if form.looked.as_ref() == Some(&now.sight) && !words_are_new {
            return Ok(());
        }
        let fresh = Fresh::of(&now.open.event, now.series.as_ref(), &usual);
        form.unread_people = fresh.unread_people;
        form.at_server = Some((fresh.fields.time.clone(), fresh.answers.clone()));
        form.looked = Some(now.sight.clone());
        let words = form.writing.words.clone();
        // What the user has to decide about somebody else's change stays to be decided.
        if is_own && form.theirs.is_none() {
            form.writing.follows(&fresh);
            (form.sight, form.theirs) = (Some(now.sight), None);
        } else {
            let fields = form.writing.meets(&fresh);
            if fields.is_empty() {
                (form.sight, form.theirs) = (Some(now.sight), None);
            } else {
                form.theirs = Some((fresh, fields, here.now));
            }
        }
        form.tells_words |= words != form.writing.words;
        Ok(())
    }

    /// Has an event read whole whose words are missing or old, once: a list of events says nothing of them at some servers.
    pub(super) fn read_whole(&mut self, open: &OpenEvent) {
        if !open.has_to_be_read {
            self.forms.reading.remove(&open.id);
            return;
        }
        let Some(calendar) = self.record(Some(open.calendar)) else {
            return;
        };
        let (account, remote) = (calendar.account, calendar.record.calendar.id.clone());
        self.ask_whole(
            account,
            open.calendar,
            remote,
            open.id,
            open.event.id.clone(),
        );
    }

    /// Has an event that is looked at read whole when its words are not here.
    pub(super) fn read_words(&mut self, details: &Details) {
        let Key::Stored { event, .. } = details.key else {
            return;
        };
        if details.words.is_some() {
            self.forms.reading.remove(&event);
            return;
        }
        let Some(record) = self.record(Some(details.calendar)) else {
            return;
        };
        let remote = record.record.calendar.id.clone();
        let id = details.event.id.clone();
        self.ask_whole(details.account, details.calendar, remote, event, id);
    }

    fn ask_whole(
        &mut self,
        account: AccountId,
        calendar: CalendarId,
        remote: RemoteId,
        event: EventId,
        id: RemoteId,
    ) {
        if self.forms.reading.contains_key(&event) {
            return;
        }
        let Some(client) = self.client_of(account) else {
            // It is asked for once there is one: every new engine begins with that.
            self.forms.reading.insert(event, (account, Reading::Failed));
            return;
        };
        self.forms.reading.insert(event, (account, Reading::Asked));
        let (store, answers) = (self.store.clone(), self.answers.clone());
        tokio::spawn(async move {
            let is_read = match client.event(&remote, &id).await {
                Ok(news) => match store.put_read_event(calendar, news).await {
                    Ok(()) => true,
                    Err(error) => {
                        tracing::warn!(%error, "an event that was read whole cannot be stored");
                        false
                    }
                },
                Err(error) => {
                    tracing::debug!(%error, "an event cannot be read whole");
                    false
                }
            };
            let _ = answers.send(Answered::Read(event, is_read));
        });
    }

    /// An event was read whole, or could not be.
    pub(super) fn was_read(&mut self, event: EventId, is_read: bool) {
        if let Some((_, reading)) = self.forms.reading.get_mut(&event) {
            *reading = if is_read {
                Reading::Done
            } else {
                Reading::Failed
            };
        }
        for form in self.forms.open.values_mut() {
            form.looked = form.looked.take().filter(|_| form.event != Some(event));
        }
        self.look_at_store();
    }

    /// Whoever opens an event again wants its words: that nobody could say them before is no reason not to ask.
    pub(super) fn asks_anew(&mut self, event: EventId) {
        self.forms
            .reading
            .retain(|id, (_, reading)| *id != event || *reading == Reading::Asked);
    }

    /// The account can be asked again.
    pub(super) fn reads_again_of(&mut self, account: AccountId) {
        self.forms
            .reading
            .retain(|_, (of, reading)| *of != account || *reading == Reading::Asked);
        self.files.asks_again(account);
        for form in self.forms.open.values_mut() {
            if form.asked == Some(account) {
                form.asked = None;
            }
        }
    }

    // ----- Telling -----

    pub(super) fn offers(&self, form: &Form) -> FormOffers {
        let known = self.abilities.get(&form.account).cloned().flatten();
        let is_known = known.is_some();
        let can = known.unwrap_or_else(not_asked);
        let client = self.client_of(form.account);
        let rich_text = client.map(|client| client.habits().rich_text);
        let rich_text = rich_text.unwrap_or_else(|| {
            // Signed out for the moment. Only servers of one's own have none.
            let mailboxes = self.mailboxes.borrow();
            let mailbox = mailboxes.iter().find(|(of, _)| *of == form.account);
            mailbox.is_some_and(|(_, one)| matches!(one.at(), At::Microsoft | At::Gmail(..)))
        });
        FormOffers {
            is_known,
            online: self
                .record(form.calendar)
                .and_then(|one| one.record.makes_links),
            private: can.private,
            categories: can.categories,
            show_as: can.show_as,
            files: can.files && files::can_take(self.record(form.calendar)),
            rich_text,
            free_busy: can.free_busy,
        }
    }

    fn shown_form(&self, form: &Form, here: &Here) -> ShownForm {
        let offers = self.offers(form);
        let is_new = form.writing.of.is_none();
        // On its way it stands in the new one already, though the server has it in the other still.
        let goes_to = form.event.and_then(|event| self.on_its_way_to(event));
        let calendar = goes_to.or(form.calendar);
        let can_be_in = |one: &&super::super::view::ListedCalendar| {
            let takes = || self.record(Some(one.id)).is_some_and(takes_events);
            if is_new {
                return takes();
            }
            Some(one.id) == calendar
                || match form.moves {
                    Moves::Anywhere => takes(),
                    Moves::WithinAccount => one.account == form.account && takes(),
                    Moves::Nowhere => false,
                }
        };
        let reading = form
            .event
            .and_then(|event| self.forms.reading.get(&event))
            .map(|(_, reading)| *reading);
        let elsewhere = form.theirs.as_ref().map(|(fresh, fields, at)| Elsewhere {
            fields: fields.clone(),
            now: fresh.fields.clone(),
            at: *at,
        });
        let says: &FormFields = &form.writing.now;
        ShownForm {
            key: form.key(),
            is_change: !is_new,
            calendar,
            calendars: self.listed.all.iter().filter(can_be_in).cloned().collect(),
            is_moving: form
                .event
                .is_some_and(|event| self.moves().contains(&(event, Saving::Moving))),
            says: says.clone(),
            words: words_stand(&form.writing.words, reading),
            files: form.tray.shown(),
            edits: form.edits,
            unread_people: form.unread_people,
            were_in: form.writing.were_in(),
            sends: form.writing.sends(form.edits, form.unread_people),
            is_changed: form.writing.is_changed(),
            is_held: form.is_held,
            loses_pictures: form.writing.loses_pictures,
            problems: problems(form, &offers, here),
            not_kept: form.writing.not_kept(&offers),
            overlaps: form.overlaps.clone(),
            is_outside_work: is_outside_work(&says.time, &here.wall, here.week, here.work),
            elsewhere,
            // Not all of what stands in the form is on the disk, and it can't be.
            keeping: if form.is_too_long {
                Keeping::Failed
            } else {
                form.keeping
            },
            written_at: form.written_at,
            offers,
        }
    }

    /// Tells how a form stands, when that is not what was told last.
    pub(super) fn tell_form(&mut self, number: u64, here: &Here) {
        if let Some(form) = self.forms.open.get_mut(&number)
            && form.tells_words
        {
            // What was too long goes from the editor.
            form.is_too_long = false;
        }
        let Some(form) = self.forms.open.get(&number) else {
            return;
        };
        let account = form.account;
        let is_asked = form.asked == Some(account);
        let shown = self.shown_form(form, here);
        let is_new = form.told.as_ref() != Some(&shown);
        let words = form.tells_words.then(|| form.writing.words.shown());
        if let Some(form) = self.forms.open.get_mut(&number) {
            (form.tells_words, form.asked) = (false, Some(account));
            if is_new {
                form.told = Some(shown.clone());
            }
        }
        if is_new {
            let shown = Box::new(shown);
            self.emit(CalendarEvent::Form {
                form: number,
                shown,
            });
        }
        if let Some(words) = words {
            self.emit(CalendarEvent::FormWords {
                form: number,
                words,
            });
        }
        if !is_asked {
            let client = self.client_of(account);
            self.ask_abilities(account, client.as_ref());
        }
    }
}

/// What keeps a form from being sent, that of the event first.
fn problems(form: &Form, offers: &FormOffers, here: &Here) -> Vec<FormProblem> {
    let mut problems = Vec::new();
    if form.is_gone {
        problems.push(FormProblem::Gone);
    } else if form.theirs.is_some() {
        problems.push(FormProblem::ChangedElsewhere);
    }
    problems.extend(form.writing.problems(offers, &here.wall));
    if form.is_too_long && !problems.contains(&FormProblem::WordsTooLong) {
        problems.push(FormProblem::WordsTooLong);
    }
    if form.calendar.is_none() && !form.is_gone {
        problems.push(FormProblem::NoCalendar);
    }
    // Where no files are taken they don't go along, and that is said.
    if offers.files || !offers.is_known {
        if form.tray.lacks_one() {
            problems.push(FormProblem::File);
        } else if form.tray.is_coming() {
            problems.push(FormProblem::FilesComing);
        }
    }
    problems
}

/// What was written, as it was stored. `None` when nobody can read it: a later version wrote it, and it stays.
fn written(row: &EventDraftRow) -> Option<Writing> {
    match Writing::from_stored(&row.fields) {
        Ok(writing) => Some(writing),
        Err(error) => {
            tracing::warn!(%error, "an event that was written and not sent cannot be read");
            None
        }
    }
}

/// A time of the grid on the clock of the user's zone, which is what a new event is kept on.
fn on_the_wall(time: OccurrenceTime, wall: &Wall) -> Option<EventTime> {
    let nothing = my_mail_model::LocalTime::in_utc(Timestamp::from_unix_millis(0))?;
    let clock = match wall.zone.iana_name() {
        Some(name) => my_mail_model::Clock::Zone(name.to_owned()),
        // A rule somebody set by hand has no name anybody else would know.
        None => my_mail_model::Clock::Utc,
    };
    let kind = match time {
        OccurrenceTime::AllDay(first, until) => EventTime::AllDay { first, until },
        OccurrenceTime::Timed(..) => EventTime::Timed {
            start: (nothing, clock.clone()),
            end: (nothing, clock),
        },
    };
    on_own_clock(&kind, time, wall)
}
