//! What the hub does to open a colleague's calendar.
//!
//! One is opened at a time, and the calendar goes on meanwhile. The request goes out with the sign-in the account has **now**: when the
//! account signs in anew while somebody waits, as it does to give the permission, the server is asked once more, since the old sign-in
//! would only hear that nothing is shared.

use std::time::Duration;

use my_mail_model::{Account, AccountId, CalendarId, CalendarRecord, EmailAddress};
use my_mail_provider::calendar::{CalendarError, Opened, whose};
use my_mail_store::{ShownCalendar, StoreError};
use tokio::task::{AbortHandle, JoinSet};

use super::{Answered, Hub};
use crate::accounts::manager::permission;
use crate::accounts::{Permission, PermissionState};
use crate::agenda::Trouble;
use crate::agenda::clock::Clock;
use crate::calendar::pane::{ListAnswer, ListCannot};
use crate::calendar::shared::{
    OpenedCalendar, SharedAct, SharedAnswer, SharedCannot, SharingAccount, is_same, named, offers,
};
use crate::calendar::view::CalendarEvent;
use crate::mail::Mailbox;
use crate::reading::Desktop;

/// Nobody waits longer for a calendar.
const WAITS: Duration = Duration::from_mins(1);

/// What is known of colleagues' calendars beside those in the list.
#[derive(Default)]
pub(super) struct Shared {
    opening: Option<Opening>,
    /// The last number given to an opening or a question.
    last: u64,
    /// The calendars that took the place of another: which, and of which.
    replaced: Vec<(CalendarId, CalendarId)>,
}

/// A calendar the user waits for. What is on its way for it ends with it.
struct Opening {
    number: u64,
    request: u64,
    account: AccountId,
    who: EmailAddress,
    name: String,
    only_busy: bool,
    /// The question that counts; an answer to an earlier one doesn't.
    question: u64,
    asking: Option<AbortHandle>,
    /// The question, and what ends the waiting.
    tasks: JoinSet<()>,
}

/// The answer, when the store could do its part.
fn answer(done: Result<SharedAnswer, StoreError>) -> SharedAnswer {
    done.unwrap_or_else(|error| {
        SharedAnswer::Cannot(match error {
            // The account went a moment ago.
            StoreError::NotFound { .. } => SharedCannot::Gone,
            error => {
                tracing::warn!(%error, "a colleague's calendar cannot be stored");
                SharedCannot::NotWritten
            }
        })
    })
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    /// Does what the user wants of colleagues' calendars.
    pub(super) async fn share(&mut self, request: u64, act: &SharedAct) {
        if self.mailboxes.has_changed().unwrap_or(false) {
            // An account may have come, or signed in anew, just before this.
            self.follow_accounts();
        }
        let done = match act {
            SharedAct::Offered => self.sharing().await.map(Some),
            SharedAct::Open {
                account,
                who,
                name,
                only_busy,
            } => {
                let opening = Opening {
                    number: 0,
                    request,
                    account: *account,
                    who: who.clone(),
                    name: name.clone(),
                    only_busy: *only_busy,
                    question: 0,
                    asking: None,
                    tasks: JoinSet::new(),
                };
                self.open_shared(opening).await
            }
            SharedAct::Stop => {
                self.shared.opening = None;
                Ok(None)
            }
            SharedAct::TakeBack { calendar } => self.take_back(*calendar).await.map(Some),
        };
        if let Some(done) = done.transpose() {
            self.tell_shared(request, answer(done));
        }
    }

    fn tell_shared(&mut self, request: u64, answer: SharedAnswer) {
        if matches!(
            answer,
            SharedAnswer::InList(_) | SharedAnswer::Opened(_) | SharedAnswer::TakenBack
        ) {
            self.look_at_store();
        }
        self.emit(CalendarEvent::Shared { request, answer });
    }

    /// The accounts at which one can be opened.
    async fn sharing(&self) -> Result<SharedAnswer, StoreError> {
        let mut found = Vec::new();
        for account in self.store.accounts().await? {
            if !self.order.contains(&account.id) || !offers(&account) {
                continue;
            }
            match self.needs_permission(&account).await {
                Ok(needs_permission) => found.push(SharingAccount {
                    account: account.id,
                    needs_permission,
                }),
                // It went a moment ago.
                Err(StoreError::NotFound { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(SharedAnswer::Accounts(found))
    }

    async fn needs_permission(&self, account: &Account) -> Result<bool, StoreError> {
        let granted = self.store.permissions(account.id).await?;
        let state = permission::state(account, &granted, Permission::SharedCalendars);
        Ok(state != PermissionState::Allowed)
    }

    async fn account(&self, id: AccountId) -> Result<Option<Account>, StoreError> {
        let all = self.store.accounts().await?;
        Ok(all.into_iter().find(|account| account.id == id))
    }

    /// The calendar that was opened of `who` in this account.
    fn opened_of(&self, account: AccountId, who: &EmailAddress) -> Option<&ShownCalendar> {
        let mut own = self.records.iter().filter(|one| one.account == account);
        own.find(|one| {
            let theirs = one.is_opened.then(|| whose(&one.record.calendar.id));
            theirs
                .flatten()
                .is_some_and(|theirs| is_same(&theirs.who, who))
        })
    }

    /// Whether a colleague's calendar can't be read any more.
    pub(super) fn is_closed(&self, account: AccountId, calendar: CalendarId) -> bool {
        let state = self.states.get(&account);
        state.is_some_and(|state| state.closed.contains(&calendar))
    }

    /// Begins to open one. `None`: the answer comes later.
    async fn open_shared(&mut self, opening: Opening) -> Result<Option<SharedAnswer>, StoreError> {
        let cannot = |why| Ok(Some(SharedAnswer::Cannot(why)));
        // Whoever waited for another one waits for this now.
        self.shared.opening = None;
        let (id, who) = (opening.account, &opening.who);
        if !self.order.contains(&id) {
            return cannot(SharedCannot::Gone);
        }
        let Some(account) = self.account(id).await? else {
            return cannot(SharedCannot::Gone);
        };
        if !offers(&account) {
            return cannot(SharedCannot::NotOffered);
        }
        // Also while the calendar is not on the screen.
        self.list().await?;
        if is_same(&account.address, who) {
            let mut own = self.records.iter().filter(|one| one.account == id);
            let main = own.find(|one| one.record.calendar.is_main);
            if let Some(main) = main.map(|main| main.id) {
                return self.bring_up(main).await.map(Some);
            }
        }
        if let Some(there) = self.opened_of(id, who) {
            let only_busy = whose(&there.record.calendar.id).is_some_and(|theirs| theirs.only_busy);
            let there = there.id;
            // Of one with only the busy times there can be more by now, and one that was closed can be open again.
            if !only_busy && !self.is_closed(id, there) {
                return self.bring_up(there).await.map(Some);
            }
        }
        if self.needs_permission(&account).await? {
            return Ok(Some(SharedAnswer::NeedsPermission));
        }
        if self.engines.is_offline() {
            return cannot(SharedCannot::Offline);
        }
        self.wait_for(opening);
        Ok(None)
    }

    /// Shows a calendar that is in the list.
    async fn bring_up(&self, calendar: CalendarId) -> Result<SharedAnswer, StoreError> {
        let is_there = self.store.show_calendar(calendar, true).await?;
        self.engines.listed_anew();
        Ok(if is_there {
            SharedAnswer::InList(calendar)
        } else {
            SharedAnswer::Cannot(SharedCannot::Gone)
        })
    }

    fn wait_for(&mut self, mut opening: Opening) {
        self.shared.last += 1;
        let number = self.shared.last;
        opening.number = number;
        let answers = self.answers.clone();
        opening.tasks.spawn(async move {
            tokio::time::sleep(WAITS).await;
            let _ = answers.send(Answered::OpensLate(number));
        });
        self.shared.opening = Some(opening);
        self.ask_shared();
    }

    /// Asks the server what is shared, with the sign-in the account has now.
    fn ask_shared(&mut self) {
        let account = self.shared.opening.as_ref().map(|opening| opening.account);
        let client = account.and_then(|account| self.client_of(account));
        let shared = &mut self.shared;
        let Some(opening) = &mut shared.opening else {
            return;
        };
        shared.last += 1;
        let question = shared.last;
        opening.question = question;
        if let Some(earlier) = opening.asking.take() {
            earlier.abort();
        }
        let Some(client) = client else {
            // Its engine says when there is one, or why there is none.
            self.engines.refresh_account(opening.account);
            return;
        };
        let (who, answers) = (opening.who.clone(), self.answers.clone());
        opening.asking = Some(opening.tasks.spawn(async move {
            let opened = client.open(&who).await;
            let _ = answers.send(Answered::Opened(question, opened));
        }));
    }

    /// The account signs in anew, or can be asked again.
    pub(super) fn ask_shared_again(&mut self, account: AccountId) {
        let opening = self.shared.opening.as_ref();
        if opening.is_some_and(|opening| opening.account == account) {
            self.ask_shared();
        }
    }

    /// Nobody can look into the calendars of this account.
    pub(super) fn shared_is_away(&mut self, account: AccountId, trouble: Option<Trouble>) {
        let is_it = |opening: &mut Opening| opening.account == account;
        if let Some(opening) = self.shared.opening.take_if(is_it) {
            let why = SharedCannot::of_trouble(trouble);
            self.tell_shared(opening.request, SharedAnswer::Cannot(why));
        }
    }

    /// The accounts are others now.
    pub(super) fn shared_follows(&mut self) {
        let order = &self.order;
        let is_left = |opening: &mut Opening| !order.contains(&opening.account);
        if let Some(opening) = self.shared.opening.take_if(is_left) {
            let gone = SharedAnswer::Cannot(SharedCannot::Gone);
            self.tell_shared(opening.request, gone);
        }
    }

    /// Nobody answered in time.
    pub(super) fn opens_late(&mut self, number: u64) {
        let is_it = |opening: &mut Opening| opening.number == number;
        if let Some(opening) = self.shared.opening.take_if(is_it) {
            tracing::debug!("a colleague's calendar was not opened in time");
            let late = SharedAnswer::Cannot(SharedCannot::NoAnswer);
            self.tell_shared(opening.request, late);
        }
    }

    /// The server said what is shared, or didn't.
    pub(super) async fn shared_came(
        &mut self,
        question: u64,
        opened: Result<Opened, CalendarError>,
    ) {
        let is_it = |opening: &mut Opening| opening.question == question;
        let Some(opening) = self.shared.opening.take_if(is_it) else {
            return;
        };
        let done = match opened {
            Ok(opened) => self.put_in(&opening, opened).await,
            Err(error) => {
                tracing::debug!(%error, "a colleague's calendar cannot be opened");
                Ok(SharedAnswer::Cannot(SharedCannot::of(&error)))
            }
        };
        self.tell_shared(opening.request, answer(done));
    }

    async fn put_in(
        &mut self,
        opening: &Opening,
        opened: Opened,
    ) -> Result<SharedAnswer, StoreError> {
        let account = opening.account;
        self.list().await?;
        let there = self.opened_of(account, &opening.who).cloned();
        let theirs = there
            .as_ref()
            .and_then(|there| whose(&there.record.calendar.id));
        let (record, is_same_kind) = match opened {
            Opened::No => return self.not_shared(account).await,
            Opened::OnlyBusy(record) => {
                let is_there = theirs.is_some_and(|theirs| theirs.only_busy);
                if !is_there && !opening.only_busy {
                    return Ok(SharedAnswer::OnlyBusy);
                }
                (*record, is_there)
            }
            Opened::Calendar(record) => (*record, theirs.is_some_and(|theirs| !theirs.only_busy)),
        };
        let before = there
            .as_ref()
            .map(|there| there.record.calendar.name.as_str());
        let mut record = named(record, &opening.who, &opening.name, before);
        if let Some(there) = there.as_ref().filter(|_| is_same_kind) {
            // It has the id it was given first, however the address was typed now.
            record.calendar.id = there.record.calendar.id.clone();
            let id = self.store.open_calendar(account, record).await?;
            // It waits after having failed.
            self.engines.refresh_account(account);
            return Ok(SharedAnswer::InList(id));
        }
        self.add_shared(account, record, there).await
    }

    /// Puts a calendar into the list, in the place of the one `there` is of the same person.
    async fn add_shared(
        &mut self,
        account: AccountId,
        record: CalendarRecord,
        there: Option<ShownCalendar>,
    ) -> Result<SharedAnswer, StoreError> {
        let rights = record.calendar.rights;
        let name = record.calendar.name.clone();
        let replaces = there.is_some();
        let calendar = match there {
            Some(there) => {
                let before = there.id;
                let Some(calendar) = self.exchange(there, record).await? else {
                    return Ok(SharedAnswer::Cannot(SharedCannot::HasChanges));
                };
                self.shared.replaced.push((calendar, before));
                calendar
            }
            None => self.store.open_calendar(account, record).await?,
        };
        self.engines.listed_anew();
        Ok(SharedAnswer::Opened(OpenedCalendar {
            calendar,
            name,
            can_change: rights.add || rights.change,
            replaces,
        }))
    }

    /// The server showed nothing. It says the same when the permission was taken back meanwhile.
    async fn not_shared(&self, account: AccountId) -> Result<SharedAnswer, StoreError> {
        let Some(account) = self.account(account).await? else {
            return Ok(SharedAnswer::Cannot(SharedCannot::Gone));
        };
        Ok(if self.needs_permission(&account).await? {
            SharedAnswer::NeedsPermission
        } else {
            SharedAnswer::NotShared
        })
    }

    async fn take_back(&mut self, calendar: CalendarId) -> Result<SharedAnswer, StoreError> {
        self.list().await?;
        let there = self.records.iter().find(|one| one.id == calendar).cloned();
        let Some(there) = there else {
            return Ok(SharedAnswer::Cannot(SharedCannot::Gone));
        };
        match self.take_out(there).await? {
            ListAnswer::TakenOut => {}
            ListAnswer::Cannot(ListCannot::HasChanges(_)) => {
                return Ok(SharedAnswer::Cannot(SharedCannot::HasChanges));
            }
            // It was not opened by an address.
            _ => return Ok(SharedAnswer::Cannot(SharedCannot::NotOffered)),
        }
        let mut replaced = self.shared.replaced.iter();
        if let Some(place) = replaced.position(|(now, _)| *now == calendar) {
            let (_, before) = self.shared.replaced.remove(place);
            self.bring_back(before).await?;
        }
        Ok(SharedAnswer::TakenBack)
    }
}
