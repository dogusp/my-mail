//! What counts for the user's calendar: what they set themselves, or else what their desktop and their mailbox say.

use jiff::tz::TimeZone;
use my_mail_model::{AccountId, Timestamp, Weekday, Weekdays, WorkTimes};

use super::days::{Wall, WorkHours, WorkWeek};
use crate::replies::{Zone, zones};
use crate::settings::{CalendarSettings, ZoneName};

/// What counts now, for the settings' page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    /// The day the week begins with.
    pub week_starts: Weekday,
    /// The one it begins with on the desktop.
    pub desktop_starts: Weekday,
    /// The days one works on.
    pub works: Weekdays,
    /// When one works.
    pub hours: WorkHours,
    /// The days or the hours are those of this mailbox, as the user set none.
    pub from_mailbox: Option<AccountId>,
    /// The numbers of the weeks are shown.
    pub week_numbers: bool,
    /// The zone of the second column of hours.
    pub second_zone: Option<Zone>,
    /// The reminder of new events with a time, in minutes before the start.
    pub reminder: Option<u32>,
    /// New events get a link for an online meeting once somebody is invited.
    pub online: bool,
}

/// How the user's week is, and where that is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Habits {
    pub(super) week: WorkWeek,
    pub(super) hours: WorkHours,
    pub(super) week_numbers: bool,
    from_mailbox: Option<AccountId>,
}

impl Habits {
    /// `mailbox` is the first of the user's that says when they work. Its hours are taken as they are on its own clock.
    pub(super) fn new(
        settings: &CalendarSettings,
        desktop_starts: Weekday,
        mailbox: Option<&(AccountId, WorkTimes)>,
    ) -> Self {
        let standard = WorkWeek::default();
        let days = settings.works.or(mailbox.map(|(_, times)| times.days));
        let hours = settings.hours.or(mailbox.map(|(_, times)| WorkHours {
            from: times.from,
            until: times.until,
        }));
        let is_all_set = settings.works.is_some() && settings.hours.is_some();
        Self {
            week: WorkWeek {
                starts: settings.week_starts.unwrap_or(desktop_starts),
                works: days.unwrap_or(standard.works),
            },
            hours: hours.unwrap_or_default(),
            week_numbers: settings
                .week_numbers
                .unwrap_or(desktop_starts == Weekday::Monday),
            from_mailbox: mailbox.filter(|_| !is_all_set).map(|(id, _)| *id),
        }
    }
}

/// The clock of the second column of hours.
#[derive(Debug, Clone)]
pub(super) struct Second {
    /// The names of both zones, that of the first column first.
    pub(super) names: (String, String),
    pub(super) wall: Wall,
}

impl Second {
    /// `None` without one, for a zone nobody knows, and where it would be the first column once more.
    pub(super) fn new(chosen: Option<ZoneName>, here: &TimeZone, here_name: &str) -> Option<Self> {
        let (name, zone) = zones::known(chosen?.as_str())?;
        let is_another = name != here_name && zone != *here;
        is_another.then(|| Self {
            names: (here_name.to_owned(), name),
            wall: Wall::new(zone),
        })
    }
}

/// Everything of the page. `home` is this computer's zone and `mailboxes` that of the mailbox.
pub(super) fn preferences(
    settings: &CalendarSettings,
    habits: &Habits,
    desktop_starts: Weekday,
    now: Timestamp,
    (home, mailboxes): (&str, Option<&str>),
) -> Preferences {
    let zone = settings.second_zone.and_then(|name| {
        let (id, _) = zones::known(name.as_str())?;
        zones::named(jiff::tz::db(), &id, now, Some(home), mailboxes)
    });
    Preferences {
        week_starts: habits.week.starts,
        desktop_starts,
        works: habits.week.works,
        hours: habits.hours,
        from_mailbox: habits.from_mailbox,
        week_numbers: habits.week_numbers,
        second_zone: zone,
        reminder: settings.reminder,
        online: settings.online,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{local, zone};
    use super::*;
    use crate::settings::CalendarChange;

    fn weekend() -> Weekdays {
        [Weekday::Saturday, Weekday::Sunday].into_iter().collect()
    }

    fn mailbox() -> (AccountId, WorkTimes) {
        let times = WorkTimes::new(weekend(), 600, 900, Some("Europe/Lisbon".to_owned()));
        (AccountId::random(), times.unwrap())
    }

    #[test]
    fn what_the_user_set_goes_before_the_mailbox_and_the_desktop() {
        let nothing = CalendarSettings::default();
        let habits = Habits::new(&nothing, Weekday::Monday, None);
        assert_eq!(habits.week, WorkWeek::default());
        assert_eq!(habits.hours, WorkHours::default());
        assert!(habits.week_numbers);
        assert_eq!(habits.from_mailbox, None);

        let mailbox = mailbox();
        let habits = Habits::new(&nothing, Weekday::Sunday, Some(&mailbox));
        assert_eq!(habits.week.starts, Weekday::Sunday);
        assert_eq!(habits.week.works, weekend());
        let hours = |from, until| WorkHours { from, until };
        assert_eq!(habits.hours, hours(600, 900));
        assert!(!habits.week_numbers);
        assert_eq!(habits.from_mailbox, Some(mailbox.0));

        // One of both is still the mailbox's.
        let friday: Weekdays = [Weekday::Friday].into_iter().collect();
        let some = nothing
            .after(CalendarChange::Works(friday))
            .after(CalendarChange::WeekStarts(Some(Weekday::Saturday)))
            .after(CalendarChange::WeekNumbers(true));
        let habits = Habits::new(&some, Weekday::Sunday, Some(&mailbox));
        assert_eq!(habits.week.starts, Weekday::Saturday);
        assert_eq!(habits.week.works, friday);
        assert_eq!(habits.hours, hours(600, 900));
        assert!(habits.week_numbers);
        assert_eq!(habits.from_mailbox, Some(mailbox.0));

        let all = some.after(CalendarChange::Hours(hours(420, 660)));
        let habits = Habits::new(&all, Weekday::Sunday, Some(&mailbox));
        assert_eq!(habits.hours, hours(420, 660));
        assert_eq!(habits.from_mailbox, None);
    }

    #[test]
    fn a_second_column_is_never_the_first_once_more() {
        let berlin = zone("Europe/Berlin");
        let second = |name| Second::new(ZoneName::new(name), &berlin, "Europe/Berlin");
        let found = second("America/New_York").unwrap();
        let names = ("Europe/Berlin", "America/New_York");
        assert_eq!((found.names.0.as_str(), found.names.1.as_str()), names);
        assert_eq!(found.wall.at(local("2026-12-22T08:00")).minute, 120);
        assert!(second("Europe/Berlin").is_none());
        assert!(second("Nowhere/At_all").is_none());
        assert!(Second::new(None, &berlin, "Europe/Berlin").is_none());
    }

    #[test]
    fn the_page_names_the_zone_as_the_picker_does() {
        let mailbox = mailbox();
        let settings = |name| {
            CalendarSettings::default().after(CalendarChange::SecondZone(ZoneName::new(name)))
        };
        let page = |settings: &CalendarSettings| {
            let habits = Habits::new(settings, Weekday::Sunday, Some(&mailbox));
            let zones = ("Europe/Berlin", mailbox.1.zone.as_deref());
            preferences(
                settings,
                &habits,
                Weekday::Sunday,
                local("2026-12-22T08:00"),
                zones,
            )
        };
        let shown = page(&settings("Europe/Lisbon"));
        let zone = shown.second_zone.unwrap();
        assert_eq!(
            (zone.id.as_str(), zone.city.as_str()),
            ("Europe/Lisbon", "Lisbon")
        );
        assert_eq!(
            (zone.offset_minutes, zone.is_mailboxes, zone.is_computers),
            (0, true, false)
        );
        assert_eq!((shown.reminder, shown.online), (Some(15), true));
        assert_eq!(shown.from_mailbox, Some(mailbox.0));
        assert_eq!(page(&settings("Nowhere/At_all")).second_zone, None);
        assert_eq!(page(&CalendarSettings::default()).second_zone, None);
    }
}
