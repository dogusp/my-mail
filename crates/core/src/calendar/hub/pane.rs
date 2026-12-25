//! What the hub does for the left pane: the calendars themselves.

use my_mail_model::{
    AccountId, CalendarCall, CalendarId, CalendarRecord, CalendarWork, NewItemKey, RemoteId,
};
use my_mail_store::{
    CalendarDeletion, CalendarLook, ItemCall, ItemsAdded, NewItemChange, ShownCalendar, StoreError,
};

use super::Hub;
use crate::agenda::Trouble;
use crate::agenda::clock::Clock;
use crate::calendar::look::{Look, SHAPES, SWATCHES};
use crate::calendar::pane::{
    self, Goes, ListAct, ListAnswer, ListCannot, Offers, Removal, takes_events,
};
use crate::calendar::view::{CalendarEvent, ListedCalendar};
use crate::mail::Mailbox;
use crate::reading::Desktop;

/// What the left pane is about.
#[derive(Default)]
pub(super) struct Pane {
    /// The calendars that were taken out of the list, for their way back.
    taken_out: Vec<TakenOut>,
}

/// A calendar that was taken out of the list, as it was.
struct TakenOut {
    calendar: CalendarId,
    account: AccountId,
    record: CalendarRecord,
    look: CalendarLook,
    is_for_new: bool,
}

const GONE: ListAnswer = ListAnswer::Cannot(ListCannot::Gone);

/// Whether the store still had the calendar something was done with.
const fn done(is_there: bool) -> ListAnswer {
    if is_there { ListAnswer::Done } else { GONE }
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    /// Does what the user wants of the calendars themselves, and answers.
    pub(super) async fn manage(&mut self, request: u64, act: &ListAct) {
        let answer = match self.managed(act).await {
            Ok(answer) => answer,
            // The account went a moment ago.
            Err(StoreError::NotFound { .. }) => GONE,
            Err(error) => {
                tracing::warn!(%error, "what the user did with a calendar cannot be stored");
                ListAnswer::Cannot(ListCannot::NotWritten)
            }
        };
        if matches!(answer, ListAnswer::Done | ListAnswer::TakenOut) {
            self.look_at_store();
        }
        self.emit(CalendarEvent::ListAnswer { request, answer });
    }

    async fn managed(&mut self, act: &ListAct) -> Result<ListAnswer, StoreError> {
        // Also while the calendar is not on the screen.
        self.list().await?;
        let calendar = match act {
            ListAct::Make { account, name } => return self.make(*account, name).await,
            ListAct::BringBack { calendar } => return self.bring_back(*calendar).await,
            ListAct::Show { calendar, .. }
            | ListAct::ShowOnly { calendar }
            | ListAct::Colour { calendar, .. }
            | ListAct::UseForNew { calendar }
            | ListAct::Rename { calendar, .. }
            | ListAct::Delete { calendar, .. }
            | ListAct::TakeOut { calendar } => *calendar,
        };
        let Some(there) = self.records.iter().find(|one| one.id == calendar).cloned() else {
            return Ok(GONE);
        };
        match act {
            ListAct::Show { is_shown, .. } => {
                let is_there = self.store.show_calendar(calendar, *is_shown).await?;
                // What nobody looked at was not read for the days on the screen.
                self.engines.listed_anew();
                Ok(done(is_there))
            }
            ListAct::ShowOnly { .. } => {
                let is_there = self.store.show_only_calendar(calendar).await?;
                self.engines.listed_anew();
                Ok(done(is_there))
            }
            ListAct::Colour { swatch, .. } => {
                // There are no more than these, whatever was sent.
                let look = Look {
                    swatch: swatch % SWATCHES.len(),
                    shape: SHAPES[0],
                };
                Ok(done(
                    self.store.colour_calendar(calendar, look.rgb()).await?,
                ))
            }
            ListAct::UseForNew { .. } if !takes_events(&there) => {
                Ok(ListAnswer::Cannot(ListCannot::NotAllowed))
            }
            ListAct::UseForNew { .. } => Ok(done(self.store.use_for_new_events(calendar).await?)),
            ListAct::Rename { name, .. } => self.rename(&there, name).await,
            ListAct::Delete { knows, .. } => self.delete(&there, knows.as_ref()).await,
            ListAct::TakeOut { .. } => self.take_out(there).await,
            ListAct::Make { .. } | ListAct::BringBack { .. } => Ok(GONE),
        }
    }

    async fn rename(
        &mut self,
        there: &ShownCalendar,
        typed: &str,
    ) -> Result<ListAnswer, StoreError> {
        if !pane::can_be_renamed(there) {
            return Ok(ListAnswer::Cannot(ListCannot::NotAllowed));
        }
        let name = match pane::checked_name(typed, there.account, Some(there.id), &self.records) {
            Ok(name) => name,
            Err(why) => return Ok(ListAnswer::Cannot(why)),
        };
        if name == there.record.calendar.name {
            return Ok(ListAnswer::Done);
        }
        let work = CalendarWork::Change {
            calendar: there.record.calendar.id.clone(),
            name: Some(name),
            colour: None,
        };
        self.send_work(there.account, work).await
    }

    async fn make(&mut self, account: AccountId, typed: &str) -> Result<ListAnswer, StoreError> {
        if !self.order.contains(&account) {
            return Ok(GONE);
        }
        // Where nobody knows yet, the server says it itself.
        let can = self.abilities.get(&account).and_then(Option::as_ref);
        if can.is_some_and(|can| !can.new_calendars) {
            return Ok(ListAnswer::Cannot(ListCannot::NotAllowed));
        }
        let name = match pane::checked_name(typed, account, None, &self.records) {
            Ok(name) => name,
            Err(why) => return Ok(ListAnswer::Cannot(why)),
        };
        let own = self.records.iter().filter(|one| one.account == account);
        let known: Vec<RemoteId> = own.map(|one| one.record.calendar.id.clone()).collect();
        let work = CalendarWork::Create {
            key: NewItemKey::random(self.clock.now().wall),
            name,
            colour: None,
            known,
        };
        self.send_work(account, work).await
    }

    /// Stores a change of a calendar, which goes to the server at once: nobody else hears of it, and it can be changed back.
    async fn send_work(
        &mut self,
        account: AccountId,
        work: CalendarWork,
    ) -> Result<ListAnswer, StoreError> {
        let at = self.clock.now().wall;
        let change = NewItemChange {
            account,
            call: ItemCall::Calendar(CalendarCall { work, at }),
            kept: None,
        };
        let added = self.store.add_item_changes(vec![change], None).await?;
        self.engines.changed(account);
        Ok(done(matches!(added, ItemsAdded::Step(_))))
    }

    async fn delete(
        &mut self,
        there: &ShownCalendar,
        knows: Option<&Goes>,
    ) -> Result<ListAnswer, StoreError> {
        let cannot = |why| Ok(ListAnswer::Cannot(why));
        match pane::removal(there, self.is_offline(there.account)) {
            Removal::Yes => {}
            Removal::Main => return cannot(ListCannot::Main),
            Removal::NotAllowed | Removal::FromList => return cannot(ListCannot::NotAllowed),
            Removal::Offline => return cannot(ListCannot::Offline),
            Removal::StillMoving => return cannot(ListCannot::StillMoving),
            Removal::Going => return cannot(ListCannot::Gone),
        }
        let now = self.clock.now().wall;
        let contents = self.store.calendar_contents(there.id, now).await?;
        let is_for_new = pane::for_new_events(&self.records, &self.order, None) == Some(there.id);
        let goes = Goes {
            contents,
            new_events_go_to: is_for_new
                .then(|| pane::for_new_events(&self.records, &self.order, Some(there.id)))
                .flatten(),
        };
        if knows.is_none_or(|knows| goes.is_more_than(knows)) {
            return Ok(ListAnswer::AsksToDelete(Box::new(goes)));
        }
        match self.store.delete_calendar(there.id, now).await? {
            CalendarDeletion::Begun => {
                self.engines.changed(there.account);
                Ok(ListAnswer::Done)
            }
            CalendarDeletion::StillMoving => cannot(ListCannot::StillMoving),
            CalendarDeletion::Gone => Ok(GONE),
        }
    }

    pub(super) async fn take_out(
        &mut self,
        there: ShownCalendar,
    ) -> Result<ListAnswer, StoreError> {
        if !there.is_opened {
            return Ok(ListAnswer::Cannot(ListCannot::NotAllowed));
        }
        if !self.store.close_calendar(there.id).await? {
            let now = self.clock.now().wall;
            let contents = self.store.calendar_contents(there.id, now).await?;
            // Something is, or it would be closed; what it was may have reached the server since.
            let changes = contents.changes.max(1);
            return Ok(ListAnswer::Cannot(ListCannot::HasChanges(changes)));
        }
        // It comes back as it looks now, also where the store had not been told of that look yet.
        let look = self.listed.get(there.id).map(|one| one.look);
        let shape = look.and_then(|look| SHAPES.iter().position(|shape| *shape == look.shape));
        let has_colour = there.own_colour.or(there.record.calendar.colour).is_some();
        self.pane.taken_out.push(TakenOut {
            calendar: there.id,
            account: there.account,
            look: CalendarLook {
                is_hidden: there.is_hidden,
                own_colour: there
                    .own_colour
                    .or_else(|| look.filter(|_| !has_colour).map(|look| look.rgb())),
                own_shape: shape.and_then(|shape| shape.try_into().ok()),
            },
            is_for_new: there.is_for_new,
            record: there.record,
        });
        self.engines.listed_anew();
        Ok(ListAnswer::TakenOut)
    }

    /// Puts another calendar of the same person in the place of `there`, looking the same and shown. `None`: something in `there` is not at
    /// the server yet, and nothing was done.
    pub(super) async fn exchange(
        &mut self,
        there: ShownCalendar,
        record: CalendarRecord,
    ) -> Result<Option<CalendarId>, StoreError> {
        let (before, account) = (there.id, there.account);
        if self.take_out(there).await? != ListAnswer::TakenOut {
            return Ok(None);
        }
        let taken = self
            .pane
            .taken_out
            .iter()
            .rfind(|one| one.calendar == before);
        let (look, is_for_new) = taken.map_or_else(Default::default, |taken| {
            (taken.look, taken.is_for_new && record.calendar.rights.add)
        });
        let look = CalendarLook {
            is_hidden: false,
            ..look
        };
        match self.open_as(account, record, look, is_for_new).await {
            Ok(calendar) => Ok(Some(calendar)),
            Err(error) => {
                if let Err(error) = self.bring_back(before).await {
                    tracing::warn!(%error, "a calendar cannot be put back into the list");
                }
                Err(error)
            }
        }
    }

    async fn open_as(
        &self,
        account: AccountId,
        record: CalendarRecord,
        look: CalendarLook,
        is_for_new: bool,
    ) -> Result<CalendarId, StoreError> {
        let calendar = self.store.open_calendar(account, record).await?;
        self.store.set_calendar_look(calendar, look).await?;
        if is_for_new {
            self.store.use_for_new_events(calendar).await?;
        }
        Ok(calendar)
    }

    pub(super) async fn bring_back(
        &mut self,
        calendar: CalendarId,
    ) -> Result<ListAnswer, StoreError> {
        let is_it = |one: &TakenOut| one.calendar == calendar;
        let Some(place) = self.pane.taken_out.iter().position(is_it) else {
            return Ok(GONE);
        };
        let before = &self.pane.taken_out[place];
        let record = before.record.clone();
        self.open_as(before.account, record, before.look, before.is_for_new)
            .await?;
        self.pane.taken_out.remove(place);
        self.engines.listed_anew();
        Ok(ListAnswer::Done)
    }

    fn is_offline(&self, account: AccountId) -> bool {
        let state = self.states.get(&account);
        state.is_some_and(|state| state.trouble == Some(Trouble::Offline))
    }

    /// The calendars with what is offered for each now.
    fn offered(&self) -> Vec<ListedCalendar> {
        let for_new = pane::for_new_events(&self.records, &self.order, None);
        let all = self.listed.all.iter().zip(&self.records);
        all.map(|(listed, record)| ListedCalendar {
            offers: Offers {
                is_for_new: for_new == Some(listed.id),
                rename: pane::can_be_renamed(record),
                delete: pane::removal(record, self.is_offline(listed.account)),
            },
            is_closed: self.is_closed(listed.account, listed.id),
            ..listed.clone()
        })
        .collect()
    }

    /// Tells the calendars, when they are not as they were told last.
    pub(super) fn tell_calendars(&mut self) {
        let calendars = self.offered();
        if self.told.calendars.as_ref() != Some(&calendars) {
            self.emit(CalendarEvent::Calendars(calendars.clone()));
            self.told.calendars = Some(calendars);
        }
    }
}
