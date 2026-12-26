//! What counts for the user's week, what new events have by themselves, and the search: the page, the desktop and the mailboxes.

use my_mail_model::{AttendeeKind, EventTime, Invitee, OccurrenceTime, Weekday, Weekdays};

use super::*;
use crate::calendar::{
    CalendarChange, EventDates, EventSearch, EventsFound, FormAct, FormValue, Preferences,
    RecentsAct, ShownForm, ZoneName,
};
use crate::search::indexer::Pace;

impl Bench {
    /// The next thing told that `wanted` takes something of.
    async fn told<T>(&mut self, wanted: impl Fn(CalendarEvent) -> Option<T>) -> T {
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let Some(found) = wanted(self.event().await) {
                    return found;
                }
            }
        });
        found.await.expect("it is told")
    }

    async fn page(&mut self, wanted: impl Fn(&Preferences) -> bool) -> Preferences {
        self.told(|event| match event {
            CalendarEvent::Preferences(page) if wanted(&page) => Some(*page),
            _ => None,
        })
        .await
    }

    fn change(&self, change: CalendarChange) {
        self.settings
            .send_modify(|settings| settings.calendar = settings.calendar.after(change));
    }

    pub(super) fn finds(&mut self, text: &str, dates: EventDates) -> u64 {
        self.request += 1;
        self.send(CalendarCommand::Search {
            request: self.request,
            search: EventSearch {
                text: text.to_owned(),
                calendar: None,
                dates,
            },
        });
        self.request
    }

    pub(super) async fn found(&mut self, wanted: impl Fn(&EventsFound) -> bool) -> EventsFound {
        self.told(|event| match event {
            CalendarEvent::Found(found) if wanted(&found) => Some(*found),
            _ => None,
        })
        .await
    }

    async fn recents(&mut self) -> Vec<String> {
        self.told(|event| match event {
            CalendarEvent::Recents(all) => Some(all),
            _ => None,
        })
        .await
    }

    async fn written_as(&mut self, wanted: impl Fn(&ShownForm) -> bool) -> ShownForm {
        self.told(|event| match event {
            CalendarEvent::Form { shown, .. } if wanted(&shown) => Some(*shown),
            _ => None,
        })
        .await
    }
}

fn days(days: &[Weekday]) -> Weekdays {
    days.iter().copied().collect()
}

fn titles(rows: &[crate::calendar::FoundRow]) -> Vec<&str> {
    rows.iter().map(|one| one.row.title.as_str()).collect()
}

#[tokio::test]
async fn the_page_says_what_counts_while_it_is_open() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.send(CalendarCommand::Preferences { is_shown: true });
    let page = bench.page(|_| true).await;
    let expected = Preferences {
        week_starts: Weekday::Monday,
        desktop_starts: Weekday::Monday,
        works: WorkWeek::default().works,
        hours: WorkHours::default(),
        from_mailbox: None,
        week_numbers: true,
        second_zone: None,
        reminder: Some(15),
        online: true,
    };
    assert_eq!(page, expected);
    // The calendars for "New events go to" come with it, though no view is open.
    let listed = |event| match event {
        CalendarEvent::Calendars(all) if !all.is_empty() => Some(all),
        _ => None,
    };
    let all = bench.told(listed).await;
    assert!(all[0].offers.is_for_new);

    bench.send(CalendarCommand::Desktop {
        week_starts: Weekday::Sunday,
    });
    let page = bench.page(|_| true).await;
    let starts = (page.week_starts, page.desktop_starts);
    assert_eq!(starts, (Weekday::Sunday, Weekday::Sunday));
    assert!(!page.week_numbers, "elsewhere nobody counts the weeks");
    bench.change(CalendarChange::WeekStarts(Some(Weekday::Saturday)));
    let page = bench.page(|_| true).await;
    let starts = (page.week_starts, page.desktop_starts);
    assert_eq!(starts, (Weekday::Saturday, Weekday::Sunday));
    bench.change(CalendarChange::SecondZone(ZoneName::new("Europe/Berlin")));
    let page = bench.page(|page| page.second_zone.is_some()).await;
    assert!(page.second_zone.unwrap().is_computers);

    bench.send(CalendarCommand::Preferences { is_shown: false });
    bench.change(CalendarChange::Reminder(None));
    let heard = bench.settle().await;
    let is_page = |event: &CalendarEvent| matches!(event, CalendarEvent::Preferences(_));
    assert!(!heard.iter().any(is_page), "{heard:?}");
    // Once it opens again everything is told, whatever was told before.
    bench.send(CalendarCommand::Preferences { is_shown: true });
    assert_eq!(bench.page(|_| true).await.reminder, None);
    bench.told(listed).await;
    bench.stop().await;
}

#[tokio::test]
async fn the_open_view_goes_by_the_settings() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::WorkWeek, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    assert_eq!((view.days.len(), view.week), (5, Some(52)));
    assert!(view.week_numbers && view.second_clock.is_none());

    // Whoever works on other days sees those.
    let works = days(&[Weekday::Tuesday, Weekday::Wednesday, Weekday::Saturday]);
    bench.change(CalendarChange::Works(works));
    let view = bench.view(|view| view.days.len() == 3).await;
    let shown: Vec<Day> = view.days.iter().map(|day| day.day).collect();
    let expected = [22, 23, 26].map(|date| day(2026, 12, date));
    assert_eq!(shown, expected);
    assert_eq!(view.request, bench.request, "it is the same request");
    bench.show(View::Week, Goal::Here);
    bench
        .view(|view| view.days[0].day == day(2026, 12, 21))
        .await;
    bench.change(CalendarChange::WeekStarts(Some(Weekday::Sunday)));
    bench
        .view(|view| view.days[0].day == day(2026, 12, 20))
        .await;

    let hours = WorkHours {
        from: 600,
        until: 900,
    };
    bench.change(CalendarChange::Hours(hours));
    bench.view(|view| view.work == hours).await;
    bench.change(CalendarChange::WeekNumbers(false));
    let view = bench.view(|view| !view.week_numbers).await;
    assert_eq!(view.week, None);
    bench.change(CalendarChange::SecondZone(ZoneName::new(
        "America/New_York",
    )));
    let view = bench.view(|view| view.second_clock.is_some()).await;
    let second = view.second_clock.unwrap();
    let names = (second.here.as_str(), second.there.as_str());
    assert_eq!(names, ("Europe/Berlin", "America/New_York"));
    assert_eq!((second.hours.len(), second.hours[6].minute), (24, 0));
    // A month has no hours, and this computer's own zone is there already.
    bench.show(View::Month, Goal::Here);
    let view = bench.view(|view| view.view == View::Month).await;
    assert_eq!(view.second_clock, None);
    bench.show(View::Day, Goal::Today);
    bench.view(|view| view.second_clock.is_some()).await;
    bench.change(CalendarChange::SecondZone(ZoneName::new("Europe/Berlin")));
    bench.view(|view| view.second_clock.is_none()).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_mailbox_says_when_the_user_works_until_they_say_it_themselves() {
    let google = Arc::new(FakeGoogle::start().await);
    let time = |day: &str| json!({"dayOfWeek": day, "periodStart": 540, "periodEnd": 900});
    google.describe_calendar(
        ADDRESS,
        &json!({"workingHours": {
            "workingHoursEnabled": true, "availableTimes": [time("monday"), time("tuesday")]
        }}),
    );
    let mut bench = Bench::new(vec![Where::Google(Arc::clone(&google))]).await;
    let account = bench.account(0);
    bench.show(View::WorkWeek, Goal::Today);
    let page = bench.page(|page| page.from_mailbox.is_some()).await;
    assert_eq!(page.from_mailbox, Some(account));
    let monday_and_tuesday = days(&[Weekday::Monday, Weekday::Tuesday]);
    assert_eq!(page.works, monday_and_tuesday);
    assert_eq!((page.hours.from, page.hours.until), (540, 900));
    bench.view(|view| view.days.len() == 2).await;
    // It is kept for the next start, also without a network.
    let kept = bench.store.work_times().await.unwrap();
    assert_eq!((kept[0].0, kept[0].1.days), (account, monday_and_tuesday));

    // Only what the user did not set is the mailbox's.
    bench.change(CalendarChange::Works(days(&[Weekday::Friday])));
    let page = bench
        .page(|page| page.works == days(&[Weekday::Friday]))
        .await;
    assert_eq!((page.from_mailbox, page.hours.from), (Some(account), 540));
    let hours = WorkHours {
        from: 420,
        until: 660,
    };
    bench.change(CalendarChange::Hours(hours));
    let page = bench.page(|page| page.hours == hours).await;
    assert_eq!(page.from_mailbox, None);
    bench.stop().await;
}

#[tokio::test]
async fn a_zone_is_found_by_its_city() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.send(CalendarCommand::FindZone {
        text: "lisb".to_owned(),
    });
    let zones = bench
        .told(|event| match event {
            CalendarEvent::Zones(zones) => Some(zones),
            _ => None,
        })
        .await;
    let ids: Vec<&str> = zones.iter().map(|zone| zone.id.as_str()).collect();
    assert_eq!(ids, ["Europe/Berlin", "Europe/Lisbon"]);
    assert!(zones[0].is_computers);
    bench.stop().await;
}

#[tokio::test]
async fn events_are_found_and_followed_though_no_view_is_open() {
    let fake = dav().await;
    fake.put(
        "work",
        "planning.ics",
        at_half_past_eleven("Planning", "20261223"),
    );
    fake.put(
        "work",
        "before.ics",
        at_half_past_eleven("Planning before", "20261221"),
    );
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Week, Goal::Today);
    bench.view(|view| view.rows.len() == 3).await;
    bench.send(CalendarCommand::Hide);
    // Nothing is in the index yet, and no mail waits for it either.
    assert_eq!(bench.store.waiting_to_be_indexed().await.unwrap(), 0);
    let request = bench.finds("plann", EventDates::Any);
    let found = bench.found(|_| true).await;
    assert!(found.coming.is_empty() && found.earlier.is_empty());
    let indexer = crate::search::indexer::run(bench.store.clone(), Pace::default());
    let indexer = tokio::spawn(indexer);
    let is_all = |found: &EventsFound| (found.coming.len(), found.earlier.len()) == (1, 1);
    let found = bench.found(is_all).await;
    assert_eq!((found.request, found.is_cut_off), (request, false));
    assert_eq!(titles(&found.coming), ["Planning"]);
    assert_eq!(titles(&found.earlier), ["Planning before"]);
    assert_eq!(found.coming[0].title_marks, "0+8");
    assert_eq!(found.coming[0].place_marks, "");
    assert!(!format!("{found:?}").contains("lanning"));

    // It goes on with what happens to the events, also with one that comes while nothing else is written.
    let another = at_half_past_eleven("Planning again", "20261224");
    fake.put("work", "again.ics", another);
    bench.send(CalendarCommand::Refresh);
    let found = bench.found(|found| found.coming.len() == 2).await;
    assert_eq!(titles(&found.coming), ["Planning", "Planning again"]);
    fake.remove("work", "again.ics");
    fake.remove("work", "planning.ics");
    bench.send(CalendarCommand::Refresh);
    let found = bench.found(|found| found.coming.is_empty()).await;
    assert_eq!((found.request, found.earlier.len()), (request, 1));

    bench.finds("plann", EventDates::Ahead(7));
    let found = bench.found(|_| true).await;
    assert!(found.coming.is_empty() && found.earlier.is_empty());
    // One that found nothing is not offered again.
    bench.send(CalendarCommand::EndSearch);
    bench.send(CalendarCommand::Recents(RecentsAct::Tell));
    assert_eq!(bench.recents().await, [] as [String; 0]);
    bench.finds(" plann ", EventDates::Any);
    bench.found(|_| true).await;
    bench.send(CalendarCommand::EndSearch);
    assert_eq!(bench.recents().await, ["plann"]);
    // It is over: nothing more is told of it.
    fake.remove("work", "before.ics");
    bench.send(CalendarCommand::Refresh);
    let heard = bench.settle().await;
    let is_found = |event: &CalendarEvent| matches!(event, CalendarEvent::Found(_));
    assert!(!heard.iter().any(is_found), "{heard:?}");

    let forget = RecentsAct::Forget("plann".to_owned());
    bench.send(CalendarCommand::Recents(forget));
    assert_eq!(bench.recents().await, [] as [String; 0]);
    bench.send(CalendarCommand::Recents(RecentsAct::Clear));
    assert_eq!(bench.recents().await, [] as [String; 0]);
    indexer.abort();
    bench.stop().await;
}

/// A server of one's own knows nothing of the reminder, so it is sent along.
#[tokio::test]
async fn a_new_event_has_the_reminder_of_the_settings_while_it_has_a_time() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.change(CalendarChange::Reminder(Some(30)));
    let new = FormAct::New {
        calendar: None,
        time: OccurrenceTime::Timed(local("2026-12-22T14:00"), local("2026-12-22T15:00")),
        title: "Lunch".to_owned(),
    };
    let form = |act| CalendarCommand::Form { form: 1, act };
    let sets = |value| form(FormAct::Set(value));
    bench.send(form(new));
    let shown = bench.written_as(|_| true).await;
    assert_eq!(shown.says.reminder, Some(30));
    let with_time = shown.says.time;
    let whole = EventTime::AllDay {
        first: tuesday(),
        until: tuesday().plus(1),
    };
    bench.send(sets(FormValue::Time(whole.clone())));
    let shown = bench.written_as(|shown| shown.says.time == whole).await;
    assert_eq!(shown.says.reminder, None, "nobody is woken for a holiday");
    bench.send(sets(FormValue::Time(with_time.clone())));
    let shown = bench.written_as(|shown| shown.says.time == with_time).await;
    assert_eq!(shown.says.reminder, Some(30));

    let agreed = crate::calendar::Agreed::default();
    bench.send(form(FormAct::Send { request: 9, agreed }));
    bench
        .told(|event| matches!(event, CalendarEvent::Done { request: 9, .. }).then_some(()))
        .await;
    bench.waits_out();
    bench.view(|view| view.rows.len() == 2).await;
    let sent = async {
        loop {
            let texts = fake.names("work").into_iter();
            let mut texts = texts.filter_map(|name| fake.text("work", &name));
            if texts.any(|text| text.contains("Lunch") && text.contains("TRIGGER:-PT30M")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let sent = tokio::time::timeout(PATIENCE, sent).await;
    sent.expect("the reminder is at the server");
    bench.stop().await;
}

/// Google's calendar has reminders of its own, and links for meetings.
#[tokio::test]
async fn a_calendar_keeps_its_own_reminders_and_a_guest_brings_the_link() {
    let google = Arc::new(FakeGoogle::start().await);
    let mut bench = Bench::new(vec![Where::Google(google)]).await;
    bench.show(View::Day, Goal::Today);
    bench.view(|view| view.known == Known::Current).await;
    let form = |act| CalendarCommand::Form { form: 1, act };
    bench.send(form(FormAct::New {
        calendar: None,
        time: OccurrenceTime::Timed(local("2026-12-22T14:00"), local("2026-12-22T15:00")),
        title: "Lunch".to_owned(),
    }));
    let shown = bench.written_as(|_| true).await;
    assert_eq!((shown.says.reminder, shown.says.online), (Some(10), false));
    let guest = Invitee {
        address: "mara@example.org".parse().unwrap(),
        name: String::new(),
        kind: AttendeeKind::Required,
    };
    let sets = |value| form(FormAct::Set(value));
    bench.send(sets(FormValue::People(vec![guest.clone()])));
    let shown = bench
        .written_as(|shown| !shown.says.people.is_empty())
        .await;
    assert!(shown.says.online);
    bench.send(sets(FormValue::People(Vec::new())));
    let shown = bench.written_as(|shown| shown.says.people.is_empty()).await;
    assert!(!shown.says.online);
    bench.change(CalendarChange::Online(false));
    bench.send(sets(FormValue::People(vec![guest])));
    let shown = bench
        .written_as(|shown| !shown.says.people.is_empty())
        .await;
    assert!(!shown.says.online);
    bench.stop().await;
}
