//! What Settings → Calendar shows (DESIGN §3.31, ARCHITECTURE §9.14). Plain Rust, tested without Qt.
//!
//! What the user chose is in the settings, at once; what counts where they chose nothing (the desktop's, the mailbox's) the core tells.

use my_mail_core::calendar::{
    CalendarChange, CalendarEvent, CalendarSettings, ListedCalendar, Preferences, REMINDERS,
    RepeatDay, Weekdays, WorkHours, WorkWeek, ZoneName,
};
use my_mail_core::{CalendarId, Event};

use super::calendar_settings_text as words;
use super::event_repeat_view::{DayFace, Days};
use super::event_time::read;
use super::mail_data::MailData;
use super::when::Calendar;

const DAY: u16 = 24 * 60;

/// The days a week can begin with in the list.
const STARTS: [RepeatDay; 3] = [RepeatDay::Monday, RepeatDay::Saturday, RepeatDay::Sunday];

/// The properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) week_starts: Vec<String>,
    pub(crate) week_start: i32,
    pub(crate) days: Days,
    pub(crate) from_text: String,
    pub(crate) until_text: String,
    pub(crate) hours_problem: &'static str,
    pub(crate) mailbox_text: String,
    pub(crate) week_numbers: bool,
    pub(crate) zone_text: String,
    pub(crate) calendars: Vec<String>,
    pub(crate) calendar: i32,
    pub(crate) reminders: Vec<String>,
    pub(crate) reminder: i32,
    pub(crate) online: bool,
}

/// Which end of the working hours is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HoursEnd {
    From,
    Until,
}

/// The page.
#[derive(Debug, Default)]
pub(crate) struct CalendarSettingsView {
    data: MailData,
    calendars: Vec<ListedCalendar>,
    told: Option<Preferences>,
    /// Hours that were typed and make no sense yet: the other end may still come.
    typed: Option<WorkHours>,
}

/// "Monday".
fn name(day: RepeatDay) -> &'static str {
    let number = RepeatDay::ALL.iter().position(|one| *one == day);
    let number = number.and_then(|number| u8::try_from(number).ok());
    Calendar::day_of_the_week(number.unwrap_or(0))
}

/// All seven, from the one the week begins with.
fn week(starts: RepeatDay) -> impl Iterator<Item = RepeatDay> {
    let days = RepeatDay::ALL.into_iter().cycle();
    days.skip_while(move |day| *day != starts).take(7)
}

/// The days the week can begin with: those of the list, and one that was set elsewhere.
fn starts(settings: &CalendarSettings) -> Vec<RepeatDay> {
    let other = settings.week_starts.filter(|day| !STARTS.contains(day));
    STARTS.into_iter().chain(other).collect()
}

fn row(at: Option<usize>) -> i32 {
    at.and_then(|at| i32::try_from(at).ok()).unwrap_or(-1)
}

impl CalendarSettingsView {
    /// Something was told; `false` for what this has nothing to do with.
    pub(crate) fn apply(&mut self, event: &Event) -> bool {
        match event {
            Event::Calendar(CalendarEvent::Preferences(told)) => {
                self.told = Some((**told).clone());
            }
            Event::Calendar(CalendarEvent::Calendars(listed)) => self.calendars.clone_from(listed),
            event => return self.data.apply(event),
        }
        true
    }

    /// The page opens or closes: nobody is typing.
    pub(crate) fn turned(&mut self) {
        self.typed = None;
    }

    fn week_starts(&self, settings: &CalendarSettings) -> RepeatDay {
        let told = self.told.as_ref().map(|told| told.desktop_starts);
        let desktop = told.unwrap_or(WorkWeek::default().starts);
        settings.week_starts.unwrap_or(desktop)
    }

    fn works(&self, settings: &CalendarSettings) -> Weekdays {
        let told = self.told.as_ref().map(|told| told.works);
        settings.works.or(told).unwrap_or(WorkWeek::default().works)
    }

    fn hours(&self, settings: &CalendarSettings) -> WorkHours {
        let told = self.told.as_ref().map(|told| told.hours);
        settings.hours.or(told).unwrap_or_default()
    }

    /// The calendars new events can go to.
    fn for_new(&self) -> impl Iterator<Item = &ListedCalendar> {
        let all = self.calendars.iter();
        all.filter(|one| one.rights.add && !one.is_going)
    }

    pub(crate) fn face(&self, settings: &CalendarSettings, calendar: &Calendar) -> Face {
        let desktop = self.told.as_ref().map(|told| told.desktop_starts);
        let desktop = desktop.unwrap_or(WorkWeek::default().starts);
        let starts = starts(settings);
        let works = self.works(settings);
        let hours = self.typed.unwrap_or_else(|| self.hours(settings));
        let time = |minutes: u16| {
            let part = |part: u16| u8::try_from(part).unwrap_or(0);
            calendar.hour(part(minutes % DAY / 60), part(minutes % 60))
        };
        let mailbox = self.told.as_ref().and_then(|told| told.from_mailbox);
        let mailbox = mailbox.and_then(|id| self.data.account(id));
        Face {
            week_start: settings.week_starts.map_or(0, |set| {
                row(starts.iter().position(|day| *day == set).map(|at| at + 1))
            }),
            week_starts: std::iter::once(format!("As on your desktop: {}", name(desktop)))
                .chain(starts.iter().map(|day| name(*day).to_owned()))
                .collect(),
            days: Days(
                week(self.week_starts(settings))
                    .map(|day| DayFace {
                        letter: name(day).get(..1).unwrap_or(""),
                        name: name(day),
                        on: works.has(day),
                    })
                    .collect(),
            ),
            from_text: time(hours.from),
            until_text: time(hours.until),
            hours_problem: if self.typed.is_some() {
                words::HOURS_PROBLEM
            } else {
                ""
            },
            mailbox_text: mailbox
                .map(|account| words::from_mailbox(&account.address))
                .unwrap_or_default(),
            week_numbers: settings
                .week_numbers
                .unwrap_or(desktop == RepeatDay::Monday),
            zone_text: self.zone_text(settings),
            calendars: self
                .for_new()
                .map(|one| format!("{} · {}", self.data.name(one.account), one.name))
                .collect(),
            calendar: row(self.for_new().position(|one| one.offers.is_for_new)),
            reminder: row(REMINDERS.iter().position(|one| *one == settings.reminder)),
            reminders: REMINDERS.map(words::reminder).into(),
            online: settings.online,
        }
    }

    /// "New York". The core knows the city, a moment after it was chosen.
    fn zone_text(&self, settings: &CalendarSettings) -> String {
        let told = self
            .told
            .as_ref()
            .and_then(|told| told.second_zone.as_ref());
        match (settings.second_zone, told) {
            (Some(_), Some(zone)) => zone.city.clone(),
            _ => "None".to_owned(),
        }
    }

    // ----- What a choice changes -----

    pub(crate) fn week_start(index: i32, settings: &CalendarSettings) -> Option<CalendarChange> {
        let day = match usize::try_from(index).ok()? {
            0 => None,
            at => Some(*starts(settings).get(at - 1)?),
        };
        Some(CalendarChange::WeekStarts(day))
    }

    /// One works on that day from now on, or no longer; on the last one that is left one goes on working.
    pub(crate) fn toggle_day(
        &self,
        index: i32,
        settings: &CalendarSettings,
    ) -> Option<CalendarChange> {
        let index = usize::try_from(index).ok()?;
        let day = week(self.week_starts(settings)).nth(index)?;
        let works = self.works(settings);
        let days: Weekdays = RepeatDay::ALL
            .into_iter()
            .filter(|one| works.has(*one) != (*one == day))
            .collect();
        (!days.is_empty()).then_some(CalendarChange::Works(days))
    }

    /// A time was typed. What can't be read is still being typed; an end before the start waits for the other one.
    pub(crate) fn type_hours(
        &mut self,
        end: HoursEnd,
        text: &str,
        settings: &CalendarSettings,
    ) -> Option<CalendarChange> {
        let ((hour, minute), _) = read(text)?;
        let minutes = u16::from(hour) * 60 + u16::from(minute);
        let mut hours = self.typed.unwrap_or_else(|| self.hours(settings));
        match end {
            HoursEnd::From => hours.from = minutes,
            // Midnight is the end of the day.
            HoursEnd::Until => hours.until = if minutes == 0 { DAY } else { minutes },
        }
        if hours.from < hours.until {
            self.typed = None;
            Some(CalendarChange::Hours(hours))
        } else {
            self.typed = Some(hours);
            None
        }
    }

    /// The calendar of this row, for new events.
    pub(crate) fn calendar(&self, index: i32) -> Option<CalendarId> {
        let index = usize::try_from(index).ok()?;
        self.for_new().nth(index).map(|one| one.id)
    }

    pub(crate) fn reminder(index: i32) -> Option<CalendarChange> {
        let minutes = REMINDERS.get(usize::try_from(index).ok()?)?;
        Some(CalendarChange::Reminder(*minutes))
    }

    /// A zone was chosen in the picker; none for an empty id.
    pub(crate) fn zone(id: &str) -> Option<CalendarChange> {
        if id.is_empty() {
            Some(CalendarChange::SecondZone(None))
        } else {
            let zone = ZoneName::new(id)?;
            Some(CalendarChange::SecondZone(Some(zone)))
        }
    }
}

#[cfg(test)]
#[path = "calendar_settings_tests.rs"]
pub(super) mod tests;
