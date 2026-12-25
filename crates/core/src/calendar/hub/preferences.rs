//! What the hub does for the settings' page, and how it knows the user's week and working hours.

use std::collections::BTreeSet;

use jiff::tz::TimeZone;
use my_mail_model::{AccountId, Timestamp, Weekday, WorkTimes};
use my_mail_provider::calendar::CalendarError;

use super::{Answered, Hub, name};
use crate::Event;
use crate::agenda::clock::Clock;
use crate::calendar::days::{Wall, WorkWeek};
use crate::calendar::preferences::{Habits, Second, preferences};
use crate::calendar::shown::Here;
use crate::calendar::view::{CalendarEvent, Goal};
use crate::mail::Mailbox;
use crate::reading::Desktop;
use crate::replies::zones;

/// What is known of the user's habits beside their settings, and the page itself.
pub(super) struct Page {
    /// The settings' page is open.
    is_shown: bool,
    /// The day the week begins with on the desktop.
    desktop_starts: Weekday,
    /// When the user works, by their mailboxes.
    times: Vec<(AccountId, WorkTimes)>,
    /// They have to be read from the store.
    reads_times: bool,
    /// The mailboxes that are just being asked.
    asked: BTreeSet<AccountId>,
    /// The week by which the open view was put together.
    week: Option<WorkWeek>,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            is_shown: false,
            desktop_starts: WorkWeek::default().starts,
            times: Vec::new(),
            reads_times: true,
            asked: BTreeSet::new(),
            week: None,
        }
    }
}

impl Page {
    pub(super) const fn is_shown(&self) -> bool {
        self.is_shown
    }

    /// The accounts are others now.
    pub(super) const fn accounts_changed(&mut self) {
        self.reads_times = true;
    }
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    pub(super) async fn here(&self) -> Here {
        self.here_at(self.clock.now().wall, self.clock.zone().await)
    }

    /// Where and when the user is, and how their week is.
    pub(super) fn here_at(&self, now: Timestamp, zone: TimeZone) -> Here {
        let second_zone = self.settings.borrow().calendar.second_zone;
        let habits = self.habits();
        Here {
            now,
            week: habits.week,
            work: habits.hours,
            has_week_numbers: habits.week_numbers,
            second: Second::new(second_zone, &zone, &name(&zone)),
            wall: Wall::new(zone),
        }
    }

    fn habits(&self) -> Habits {
        let mailbox = self.of_mailbox(|_| true);
        let settings = self.settings.borrow().calendar;
        Habits::new(&settings, self.page.desktop_starts, mailbox)
    }

    /// The first account, in the user's order, whose mailbox says such times.
    fn of_mailbox(&self, is_it: impl Fn(&WorkTimes) -> bool) -> Option<&(AccountId, WorkTimes)> {
        let of = |id: &AccountId| self.page.times.iter().find(|(of, _)| of == id);
        let mut all = self.order.iter().filter_map(of);
        all.find(|(_, times)| is_it(times))
    }

    /// The time zone of the first mailbox that names one.
    fn mailbox_zone(&self) -> Option<String> {
        let (_, times) = self.of_mailbox(|times| times.zone.is_some())?;
        times.zone.clone()
    }

    /// The page opened, or was closed.
    pub(super) fn show_page(&mut self, is_shown: bool) {
        self.page.is_shown = is_shown;
        if is_shown {
            // Both are told, whatever was told before.
            (self.told.preferences, self.told.calendars) = (None, None);
            for account in self.order.clone() {
                self.ask_times(account);
            }
        }
    }

    /// The desktop's weeks begin with another day.
    pub(super) fn desktop_changed(&mut self, week_starts: Weekday) {
        self.page.desktop_starts = week_starts;
    }

    /// Asks a mailbox when the user works. Where nobody answers, what was known stays.
    pub(super) fn ask_times(&mut self, account: AccountId) {
        let Some(client) = self.client_of(account) else {
            // Its engine begins with it.
            return;
        };
        if !self.page.asked.insert(account) {
            return;
        }
        let answers = self.answers.clone();
        tokio::spawn(async move {
            let times = client.work_times().await;
            let _ = answers.send(Answered::Times(account, times));
        });
    }

    /// A mailbox answered, or could not be asked.
    async fn times_came(
        &mut self,
        account: AccountId,
        times: Result<Option<WorkTimes>, CalendarError>,
    ) {
        self.page.asked.remove(&account);
        let times = match times {
            Ok(times) => times,
            Err(error) => {
                tracing::debug!(%error, "a mailbox does not say when the user works");
                return;
            }
        };
        let mut known = self.page.times.iter();
        if known.find(|(of, _)| *of == account).map(|(_, known)| known) == times.as_ref() {
            return;
        }
        if let Err(error) = self.store.keep_work_times(account, times).await {
            tracing::warn!(%error, "when the user works cannot be kept");
        }
        self.page.reads_times = true;
    }

    /// Something that was asked for beside everything else is answered.
    pub(super) async fn answered(&mut self, answered: Answered) {
        match answered {
            Answered::Can(account, can) => self.can(account, can),
            Answered::Read(event, is_read) => self.was_read(event, is_read),
            Answered::Times(account, times) => self.times_came(account, times).await,
            Answered::Opened(question, opened) => self.shared_came(question, opened).await,
            Answered::OpensLate(number) => self.opens_late(number),
            Answered::Free(heard) => self.free.hears(heard),
            Answered::Files(news) => self.file_news(news).await,
        }
    }

    /// Reads what the mailboxes said, when that may be something else.
    pub(super) async fn read_times(&mut self) {
        if !self.page.reads_times {
            return;
        }
        match self.store.work_times().await {
            Ok(times) => (self.page.times, self.page.reads_times) = (times, false),
            Err(error) => tracing::warn!(%error, "when the user works cannot be read"),
        }
    }

    /// The open view is put together anew when the week is another one than before.
    pub(super) fn follow_week(&mut self, here: &Here) {
        let before = self.page.week.replace(here.week);
        if before.is_none_or(|before| before == here.week) {
            return;
        }
        if let Some(asked) = self.asked.clone() {
            self.show(
                asked.request,
                asked.stretch.view,
                Goal::Here,
                asked.fits,
                here,
            );
        }
    }

    /// Tells what counts, when it is not as it was told last.
    pub(super) fn tell_page(&mut self, here: &Here) {
        if !self.page.is_shown && self.asked.is_none() {
            return;
        }
        let settings = self.settings.borrow().calendar;
        let (home, mailboxes) = (name(&here.wall.zone), self.mailbox_zone());
        let page = preferences(
            &settings,
            &self.habits(),
            self.page.desktop_starts,
            here.now,
            (&home, mailboxes.as_deref()),
        );
        if self.told.preferences.as_ref() != Some(&page) {
            self.emit(CalendarEvent::Preferences(Box::new(page.clone())));
            self.told.preferences = Some(page);
        }
        if self.page.is_shown && !self.lists_again {
            self.tell_calendars();
        }
    }

    /// Finds zones for the second column of hours.
    pub(super) async fn find_zone(&self, text: &str) {
        let home = name(&self.clock.zone().await);
        let (now, mailboxes) = (self.clock.now().wall, self.mailbox_zone());
        let (text, events) = (text.to_owned(), self.events.clone());
        // The database is on the disk the first time.
        tokio::task::spawn_blocking(move || {
            let (home, mailboxes) = (Some(home.as_str()), mailboxes.as_deref());
            let found = zones::find(jiff::tz::db(), &text, now, home, mailboxes);
            events.emit(Event::Calendar(CalendarEvent::Zones(found)));
        });
    }
}
