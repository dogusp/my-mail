//! The calendar's calls against the whole fake mailbox: what one call changes, the next one sees, and Exchange's
//! mails are counted.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::io::Cursor;
use std::sync::Arc;

use common::fake::{FakeGraph, FakeTokens, Trouble};
use my_mail_graph::{
    AttachmentUpload, AttendeeKind, BodyContent, CalendarColor, CalendarDate, CalendarPlace,
    ChangeOutcome, ErrorKind, EventChange, EventChanges, EventDeletion, EventDelta, EventDraft,
    EventId, EventKind, EventProblem, EventRecord, EventTime, GraphClient, GraphError, Invitee,
    Mailbox, MeetingAnswer, MeetingReply, MeetingWish, NewAttachment, Recurrence, RecurrenceEnd,
    RecurrencePattern, ResponseState, SeriesCut, SeriesRule, ShowAs, TimeSpan, TransactionId,
    Weekday, Zone,
};
use my_mail_model::Timestamp;
use serde_json::{Value, json};

const MAIN: CalendarPlace = CalendarPlace::Main;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

type Client = GraphClient<Arc<FakeTokens>>;

async fn start() -> (FakeGraph, Client) {
    let fake = FakeGraph::start().await;
    fake.mailbox().calendar();
    let client = GraphClient::new(fake.config(), Arc::new(FakeTokens::default())).unwrap();
    (fake, client)
}

fn berlin() -> Zone {
    Zone::named("Europe/Berlin").unwrap()
}

fn date(month: u8, day: u8) -> CalendarDate {
    CalendarDate::new(2027, month, day).unwrap()
}

/// `hour` on a day's clock in Berlin, for one hour.
fn at(day: CalendarDate, hour: i64) -> TimeSpan {
    let start = berlin().midnight(day).unix_millis() + hour * HOUR;
    span(start, start + HOUR)
}

fn span(start: i64, end: i64) -> TimeSpan {
    TimeSpan::new(
        Timestamp::from_unix_millis(start),
        Timestamp::from_unix_millis(end),
    )
    .unwrap()
}

fn days(from: CalendarDate, count: i64) -> TimeSpan {
    let start = from.utc_midnight().unix_millis();
    span(start, start + count * DAY)
}

fn person(name: &str) -> Invitee {
    Invitee {
        mailbox: Mailbox {
            name: name.to_owned(),
            address: format!("{name}@example.com"),
        },
        kind: AttendeeKind::Required,
    }
}

fn draft(subject: &str, day: CalendarDate, people: &[&str]) -> EventDraft {
    let time = EventTime::timed(at(day, 9), &berlin()).unwrap();
    let mut draft = EventDraft::new(subject.to_owned(), time);
    draft.people = people.iter().map(|name| person(name)).collect();
    draft
}

/// Every Monday and Wednesday, ten times, over the change to summer time (28 March 2027).
fn standup(people: &[&str]) -> EventDraft {
    let mut series = draft("Stand-up", date(3, 15), people);
    let recurrence = Recurrence {
        pattern: RecurrencePattern::Weekly {
            days: vec![Weekday::Monday, Weekday::Wednesday],
        },
        interval: 1,
        starts: date(3, 15),
        ends: RecurrenceEnd::After(10),
    };
    series.rule = Some(SeriesRule::new(recurrence, Weekday::Monday));
    series
}

async fn create(client: &Client, draft: &EventDraft) -> EventRecord {
    let transaction = TransactionId::random().unwrap();
    client
        .create_event(&MAIN, draft, &transaction)
        .await
        .unwrap()
}

async fn meetings(client: &Client, series: &EventRecord) -> Vec<EventRecord> {
    let found = client
        .meetings_of_series(&MAIN, &series.event.id, days(date(3, 1), 120))
        .await
        .unwrap();
    assert_eq!(found.unreadable, 0);
    found.events
}

fn renamed(to: &str) -> EventChanges {
    EventChanges {
        subject: Some(to.to_owned()),
        ..EventChanges::default()
    }
}

#[tokio::test]
async fn an_invitation_whose_answer_is_lost_reaches_everybody_once() {
    let (fake, client) = start().await;
    fake.mailbox()
        .write_fails("POST /me/calendar/events", 1, Trouble::DoneButFailed);
    let transaction = TransactionId::random().unwrap();
    let draft = draft("Design review", date(3, 16), &["jonas", "lena"]);
    let error = client
        .create_event(&MAIN, &draft, &transaction)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let found = client
        .settle_new_event(&MAIN, &draft, &transaction)
        .await
        .unwrap();
    assert_eq!(found.unwrap().event.subject, "Design review");
    // Even a second attempt with the same name invites nobody again.
    client
        .create_event(&MAIN, &draft, &transaction)
        .await
        .unwrap();
    let mut mailbox = fake.mailbox();
    let book = mailbox.calendar();
    assert_eq!(
        book.mailed("invitation"),
        ["jonas@example.com", "lena@example.com"]
    );
    assert_eq!(book.subjects("c-main"), ["Design review"]);
}

#[tokio::test]
async fn an_invitation_that_never_arrived_is_not_there() {
    let (fake, client) = start().await;
    fake.mailbox()
        .write_fails("POST", 1, Trouble::Refused(503, "ErrorServerBusy"));
    let transaction = TransactionId::random().unwrap();
    let draft = standup(&["jonas"]);
    let error = client
        .create_event(&MAIN, &draft, &transaction)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let found = client
        .settle_new_event(&MAIN, &draft, &transaction)
        .await
        .unwrap();
    assert_eq!(found, None);
    client
        .create_event(&MAIN, &draft, &transaction)
        .await
        .unwrap();
    let found = client
        .settle_new_event(&MAIN, &draft, &transaction)
        .await
        .unwrap();
    assert_eq!(found.unwrap().event.kind, EventKind::Series);
    assert_eq!(fake.mailbox().calendar().mailed("invitation").len(), 1);
}

#[tokio::test]
async fn a_series_keeps_its_clock_over_summer_time() {
    let (_fake, client) = start().await;
    let draft = standup(&[]);
    let series = create(&client, &draft).await;
    let meetings = meetings(&client, &series).await;
    let expected: Vec<_> = draft
        .rule
        .as_ref()
        .unwrap()
        .dates()
        .map(|day| at(day, 9))
        .collect();
    assert_eq!(expected.len(), 10);
    let found: Vec<_> = meetings
        .iter()
        .map(|meeting| meeting.event.time.span(CalendarDate::utc_midnight))
        .collect();
    assert_eq!(found, expected);
    for (meeting, day) in meetings.iter().zip(draft.rule.as_ref().unwrap().dates()) {
        assert_eq!(meeting.day_in(&series), Some(day));
    }
}

#[tokio::test]
async fn one_meeting_is_moved_and_one_cancelled_and_the_series_says_so() {
    let (fake, client) = start().await;
    let series = create(&client, &standup(&["jonas"])).await;
    let all = meetings(&client, &series).await;
    // A day later is still before the next one; two days later is not.
    let to = |day| EventChanges::moved(&all[2], at(day, 11)).unwrap();
    let error = client
        .change_event(&MAIN, &all[2], &to(date(3, 24)))
        .await
        .unwrap_err();
    assert_eq!(error.event_problem(), Some(EventProblem::MeetsNeighbour));
    let outcome = client
        .change_event(&MAIN, &all[2], &to(date(3, 23)))
        .await
        .unwrap();
    let ChangeOutcome::Changed(moved) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(moved.event.kind, EventKind::Exception);
    assert_eq!(moved.day_in(&series), Some(date(3, 22)));
    client.cancel_event(&MAIN, &all[4], "Away").await.unwrap();
    let apart = client
        .series_exceptions(&MAIN, &series.event.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(apart.cancelled, [date(3, 29)]);
    assert_eq!(apart.changed.len(), 1);
    assert_eq!(meetings(&client, &series).await.len(), 9);
    let mut mailbox = fake.mailbox();
    let mails = &mailbox.calendar().mails;
    let kinds: Vec<_> = mails.iter().map(|mail| mail.kind.as_str()).collect();
    assert_eq!(kinds, ["invitation", "update", "cancellation"]);
    assert_eq!(mails[2].comment, "Away");
}

#[tokio::test]
async fn this_and_all_later_ones_become_a_series_of_their_own() {
    let (fake, client) = start().await;
    let series = create(&client, &standup(&["jonas"])).await;
    let mut cut = SeriesCut::new(
        series.clone(),
        date(3, 31),
        TransactionId::random().unwrap(),
    )
    .unwrap();
    cut.following.subject = "Stand-up, new".to_owned();
    // The answer of the first step is lost.
    fake.mailbox()
        .write_fails("POST", 1, Trouble::DoneButFailed);
    let error = client.split_series(&MAIN, &mut cut).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let outcome = client.split_series(&MAIN, &mut cut).await.unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)));
    let found = client.events_in(&MAIN, days(date(3, 1), 90)).await.unwrap();
    let subjects: Vec<_> = found
        .events
        .iter()
        .map(|meeting| meeting.event.subject.as_str())
        .collect();
    assert_eq!(subjects, [["Stand-up"; 5], ["Stand-up, new"; 5]].concat());
    assert_eq!(fake.mailbox().calendar().mailed("invitation").len(), 2);
}

#[tokio::test]
async fn files_go_out_with_the_invitation() {
    let (fake, client) = start().await;
    let draft = draft("Design review", date(3, 16), &["jonas"]);
    let event = create(&client, &draft.without_people()).await;
    assert_eq!(fake.mailbox().calendar().mails.len(), 0);
    for size in [5_usize, 3_500_000] {
        let file = NewAttachment {
            name: format!("{size}.bin"),
            media_type: None,
            size: size as u64,
            content_id: None,
        };
        let mut upload = AttachmentUpload::for_event(event.event.id.clone(), file).unwrap();
        let mut source = Cursor::new(vec![1_u8; size]);
        client
            .attach(&mut upload, &mut source, |_| {}, std::future::pending())
            .await
            .unwrap();
    }
    let known = client
        .whole_event(&MAIN, &event.event.id)
        .await
        .unwrap()
        .unwrap();
    assert!(known.has_attachments);
    let invite = EventChanges {
        people: Some(draft.people),
        ..EventChanges::default()
    };
    client.change_event(&MAIN, &known, &invite).await.unwrap();
    assert_eq!(
        fake.mailbox().calendar().mailed("invitation"),
        ["jonas@example.com"]
    );
    let files = client
        .event_attachments(&MAIN, &event.event.id)
        .await
        .unwrap();
    assert_eq!(files.len(), 2);
    client
        .remove_event_attachment(&event.event.id, &files[0].id)
        .await
        .unwrap();
    let mut content = Vec::new();
    client
        .download_event_attachment(
            &MAIN,
            &event.event.id,
            &files[1].id,
            &mut content,
            4_000_000,
            |_| {},
        )
        .await
        .unwrap();
    assert_eq!(content.len(), 3_500_000);
}

#[tokio::test]
async fn an_answer_does_not_stop_a_change_and_a_change_does() {
    let (fake, client) = start().await;
    let known = create(&client, &draft("Design review", date(3, 16), &["jonas"])).await;
    let id = known.event.id.as_str();
    fake.mailbox()
        .calendar()
        .answered(id, "jonas@example.com", "accepted");
    let outcome = client
        .change_event(&MAIN, &known, &renamed("Review"))
        .await
        .unwrap();
    let ChangeOutcome::Changed(known) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(known.people[0].answer, ResponseState::Accepted);
    fake.mailbox()
        .calendar()
        .change_elsewhere(id, &json!({"location": {"displayName": "Room 4"}}));
    let outcome = client
        .change_event(&MAIN, &known, &renamed("Mine"))
        .await
        .unwrap();
    assert!(
        matches!(&outcome, ChangeOutcome::ChangedElsewhere(now) if now.event.location == "Room 4")
    );
    assert_eq!(fake.mailbox().calendar().subjects("c-main"), ["Review"]);
}

fn upserts(changes: &[EventChange]) -> Vec<&EventRecord> {
    changes
        .iter()
        .filter_map(|change| match change {
            EventChange::Upsert(record) if record.event.kind != EventKind::Series => {
                Some(&**record)
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn rounds_of_changes_say_what_a_plain_reading_says() {
    let (fake, client) = start().await;
    let series = create(&client, &standup(&["jonas"])).await;
    let single = create(&client, &draft("Design review", date(3, 16), &[])).await;
    let span = days(date(3, 1), 60);
    let start = EventDelta::Start {
        calendar: &MAIN,
        span,
    };
    let first = client.event_round(&MAIN, start).await.unwrap();
    let plain = client.events_in(&MAIN, span).await.unwrap();
    let ids = |records: Vec<&EventRecord>| {
        let mut ids: Vec<_> = records
            .iter()
            .map(|record| {
                (
                    record.event.id.clone(),
                    record.event.subject.clone(),
                    record.event.time,
                )
            })
            .collect();
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        ids
    };
    assert_eq!(
        ids(upserts(&first.changes)),
        ids(plain.events.iter().collect())
    );

    // Nothing happened: nothing is said.
    let resume = EventDelta::Resume(&first.delta_link);
    let quiet = client.event_round(&MAIN, resume).await.unwrap();
    assert_eq!(quiet.changes.len(), 0);

    client.delete_event(&MAIN, &single.event.id).await.unwrap();
    create(&client, &draft("Far away", date(9, 1), &[])).await;
    client
        .change_event(&MAIN, &series, &renamed("Daily"))
        .await
        .unwrap();
    let second = client.event_round(&MAIN, resume).await.unwrap();
    let changed = upserts(&second.changes);
    assert_eq!(changed.len(), 10);
    assert!(changed.iter().all(|record| record.event.subject == "Daily"));
    // The one deleted, and one that never was in the span.
    let removed = second
        .changes
        .iter()
        .filter(|change| matches!(change, EventChange::Removed { .. }));
    assert_eq!(removed.count(), 2);

    fake.mailbox().calendar().expire();
    let error = client
        .event_round(&MAIN, EventDelta::Resume(&second.delta_link))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::DeltaExpired);
}

fn invitation(allows_proposals: bool) -> Value {
    json!({
        "subject": "Q1 planning", "isOrganizer": false, "allowNewTimeProposals": allows_proposals,
        "start": {"dateTime": "2027-03-16T13:00:00", "timeZone": "UTC"},
        "end": {"dateTime": "2027-03-16T14:00:00", "timeZone": "UTC"},
        "organizer": {"emailAddress": {"name": "Priya", "address": "priya@example.com"}},
        "attendees": [{"type": "required", "emailAddress": {"address": "me@example.com"}}],
        "responseStatus": {"response": "notResponded"}, "isReminderOn": true
    })
}

#[tokio::test]
async fn somebody_elses_invitation_is_answered_and_its_reminder_ones_own() {
    let (fake, client) = start().await;
    let id = fake.mailbox().calendar().put("c-main", &invitation(true));
    let id = EventId::from_stored(&id).unwrap();
    let whole = || async { client.whole_event(&MAIN, &id).await.unwrap().unwrap() };
    let meeting = whole().await;
    assert!(!meeting.is_own());
    let own = EventChanges {
        reminder: Some(Some(30)),
        show_as: Some(ShowAs::Tentative),
        ..EventChanges::default()
    };
    client.change_event(&MAIN, &meeting, &own).await.unwrap();
    let answer = |reply| MeetingAnswer {
        reply,
        comment: "Fine".to_owned(),
        tell_organizer: true,
    };
    client
        .answer_meeting(&id, &answer(MeetingReply::Accept))
        .await
        .unwrap();
    assert_eq!(whole().await.event.response, ResponseState::Accepted);

    let around = days(date(3, 16), 1);
    let start = at(date(3, 16), 14).start().unix_millis();
    let due = client.reminders(around).await.unwrap();
    assert_eq!(due.reminders[0].at.unix_millis(), start - 30 * 60_000);
    let later = Timestamp::from_unix_millis(start - 5 * 60_000);
    client.snooze_reminder(&id, later).await.unwrap();
    let due = client.reminders(around).await.unwrap();
    assert_eq!(due.reminders[0].at, later);
    client.dismiss_reminder(&id).await.unwrap();
    assert_eq!(client.reminders(around).await.unwrap().reminders.len(), 0);

    client
        .answer_meeting(&id, &answer(MeetingReply::Decline { propose: None }))
        .await
        .unwrap();
    assert_eq!(client.whole_event(&MAIN, &id).await.unwrap(), None);
    let mut mailbox = fake.mailbox();
    let kinds: Vec<_> = mailbox
        .calendar()
        .mails
        .iter()
        .map(|mail| mail.kind.clone())
        .collect();
    assert_eq!(kinds, ["accepted", "declined"]);
}

#[tokio::test]
async fn calendars_and_colleagues_have_their_rights() {
    let (fake, client) = start().await;
    let team = client
        .create_calendar(None, "Team events", CalendarColor::Teal)
        .await
        .unwrap();
    fake.mailbox()
        .calendar()
        .add_colleague("priya@example.com", false);
    let place = CalendarPlace::One(team.id.clone());
    let transaction = TransactionId::random().unwrap();
    let event = draft("Offsite", date(3, 16), &[]);
    client
        .create_event(&place, &event, &transaction)
        .await
        .unwrap();
    assert_eq!(client.calendars().await.unwrap().len(), 2);
    assert_eq!(
        client
            .events_in(&place, days(date(3, 1), 60))
            .await
            .unwrap()
            .events
            .len(),
        1
    );
    assert_eq!(
        client
            .events_in(&MAIN, days(date(3, 1), 60))
            .await
            .unwrap()
            .events
            .len(),
        0
    );

    let priya = CalendarPlace::Colleague("priya@example.com".parse().unwrap());
    let theirs = client.calendar(&priya).await.unwrap().unwrap();
    assert!(!theirs.rights.edit);
    let error = client
        .create_event(&priya, &event, &transaction)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    let nobody = CalendarPlace::Colleague("jonas@example.com".parse().unwrap());
    let error = client
        .events_in(&nobody, days(date(3, 1), 1))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);

    client.delete_calendar(&team.id).await.unwrap();
    assert_eq!(client.calendars().await.unwrap().len(), 1);
}

#[tokio::test]
async fn others_are_busy_or_not_known() {
    let (fake, client) = start().await;
    let busy = at(date(3, 16), 9);
    fake.mailbox().calendar().busy.insert(
        "jonas@example.com".to_owned(),
        vec![(
            busy.start().unix_millis(),
            busy.end().unix_millis(),
            "oof".to_owned(),
        )],
    );
    create(&client, &draft("Design review", date(3, 16), &[])).await;
    let people =
        ["jonas", "me", "nobody"].map(|name| format!("{name}@example.com").parse().unwrap());
    let known = client
        .free_busy(&people, days(date(3, 16), 1))
        .await
        .unwrap();
    let of = |at: usize| {
        known[at]
            .busy
            .as_ref()
            .map(|busy: &Vec<_>| (busy[0].time, busy[0].show_as))
    };
    assert_eq!(of(0), Some((busy, ShowAs::OutOfOffice)));
    assert_eq!(of(1), Some((busy, ShowAs::Busy)));
    assert_eq!(of(2), None);
    let hours = client.working_hours().await.unwrap().unwrap();
    assert_eq!(
        hours.on(date(3, 16)).unwrap().start(),
        at(date(3, 16), 8).start()
    );
    let wish = MeetingWish {
        people: Vec::new(),
        within: vec![days(date(3, 16), 1)],
        any_hour: false,
        without_me: false,
        most: 5,
        minutes: 30,
    };
    let error = client.suggested_times(&wish).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
}

#[tokio::test]
async fn an_event_somebody_was_invited_to_meanwhile_is_not_deleted() {
    let (fake, client) = start().await;
    let event = create(&client, &draft("Review", date(3, 16), &[])).await;
    let jonas = json!({"attendees": [{"type": "required", "emailAddress": {"address": "jonas@example.com"}}]});
    fake.mailbox()
        .calendar()
        .change_elsewhere(event.event.id.as_str(), &jonas);
    let kept = client.delete_event(&MAIN, &event.event.id).await.unwrap();
    assert!(matches!(kept, EventDeletion::HasPeople(meetings) if meetings.len() == 1));
    assert_eq!(fake.mailbox().calendar().subjects("c-main"), ["Review"]);
    assert_eq!(fake.mailbox().calendar().mailed("cancellation").len(), 0);
}

#[tokio::test]
async fn a_series_with_people_in_one_meeting_is_deleted_after_that_is_cancelled() {
    let (fake, client) = start().await;
    let series = create(&client, &standup(&[])).await;
    let all = meetings(&client, &series).await;
    let invited = EventChanges {
        people: Some(vec![person("jonas")]),
        ..EventChanges::default()
    };
    client.change_event(&MAIN, &all[1], &invited).await.unwrap();
    let id = &series.event.id;
    let kept = client.delete_event(&MAIN, id).await.unwrap();
    let EventDeletion::HasPeople(with_people) = kept else {
        panic!("{kept:?}")
    };
    assert_eq!(with_people.len(), 1);
    assert_eq!(fake.mailbox().calendar().mailed("cancellation").len(), 0);
    client
        .cancel_event(&MAIN, &with_people[0], "")
        .await
        .unwrap();
    let deleted = client.delete_event(&MAIN, id).await.unwrap();
    assert_eq!(deleted, EventDeletion::Deleted);
    assert_eq!(fake.mailbox().calendar().subjects("c-main").len(), 0);
    let told = fake.mailbox().calendar().mailed("cancellation").len();
    assert_eq!(told, 1);
}

async fn cut(client: &Client) -> (EventRecord, SeriesCut) {
    let series = create(client, &standup(&["jonas"])).await;
    let name = TransactionId::random().unwrap();
    let cut = SeriesCut::new(series.clone(), date(3, 31), name).unwrap();
    (series, cut)
}

async fn count(client: &Client) -> usize {
    let found = client.events_in(&MAIN, days(date(3, 1), 90)).await;
    found.unwrap().events.len()
}

#[tokio::test]
async fn a_cut_whose_last_answer_is_lost_is_finished_when_asked_for_again() {
    for trouble in [
        Trouble::DoneButFailed,
        Trouble::Refused(400, "ErrorInvalidRequest"),
    ] {
        let (fake, client) = start().await;
        let (_, mut cut) = cut(&client).await;
        fake.mailbox().write_fails("PATCH", 1, trouble);
        client.split_series(&MAIN, &mut cut).await.unwrap_err();
        for _ in 0..2 {
            let again = client.split_series(&MAIN, &mut cut).await.unwrap();
            assert!(matches!(again, ChangeOutcome::Changed(_)), "{again:?}");
        }
        assert_eq!(count(&client).await, 10);
        assert_eq!(fake.mailbox().calendar().mailed("invitation").len(), 2);
    }
}

#[tokio::test]
async fn a_cut_ends_a_series_changed_elsewhere_by_its_own_rule() {
    let (fake, client) = start().await;
    let (series, mut cut) = cut(&client).await;
    let mondays = json!({"recurrence": {
        "pattern": {"type": "weekly", "interval": 1, "daysOfWeek": ["monday"], "firstDayOfWeek": "monday"},
        "range": {"type": "numbered", "startDate": "2027-03-15", "numberOfOccurrences": 10}}});
    fake.mailbox()
        .calendar()
        .change_elsewhere(series.event.id.as_str(), &mondays);
    let outcome = client.split_series(&MAIN, &mut cut).await.unwrap();
    let ChangeOutcome::ChangedElsewhere(now) = outcome else {
        panic!("{outcome:?}")
    };
    // The way back: the second one goes, the first is as somebody wanted it.
    let mut given_up = cut.clone();
    given_up.series = (*now).clone();
    cut.series = *now;
    let outcome = client.split_series(&MAIN, &mut cut).await.unwrap();
    let ChangeOutcome::Changed(first) = outcome else {
        panic!("{outcome:?}")
    };
    let rule = first.rule.unwrap();
    let days: Vec<_> = rule.dates().collect();
    assert_eq!(days, [date(3, 15), date(3, 22), date(3, 29)]);
    assert_eq!(cut.created, given_up.created);
}

#[tokio::test]
async fn a_cut_can_be_given_up_right_after_it_was_said_to_be_in_the_way() {
    let (fake, client) = start().await;
    let (series, mut cut) = cut(&client).await;
    fake.mailbox()
        .calendar()
        .change_elsewhere(series.event.id.as_str(), &json!({"subject": "Theirs"}));
    let outcome = client.split_series(&MAIN, &mut cut).await.unwrap();
    assert!(matches!(outcome, ChangeOutcome::ChangedElsewhere(_)));
    let second = cut.created.unwrap();
    client.cancel_event(&MAIN, &second, "").await.unwrap();
    assert_eq!(count(&client).await, 10);
    assert_eq!(fake.mailbox().calendar().subjects("c-main"), ["Theirs"]);
}

#[tokio::test]
async fn a_newer_description_of_a_listed_event_is_not_written_over() {
    let (fake, client) = start().await;
    let made = create(&client, &draft("Review", date(3, 16), &[])).await;
    let listed = client.events_in(&MAIN, days(date(3, 1), 60)).await.unwrap();
    let listed = &listed.events[0];
    assert_eq!(listed.body, None);
    let theirs = json!({"body": {"contentType": "text", "content": "Theirs"}});
    fake.mailbox()
        .calendar()
        .change_elsewhere(made.event.id.as_str(), &theirs);
    let mine = EventChanges {
        body: Some(BodyContent::Text("Mine".to_owned())),
        ..EventChanges::default()
    };
    let refused = client.change_event(&MAIN, listed, &mine).await.unwrap_err();
    assert!(matches!(refused, GraphError::InvalidInput(_)));
    let outcome = client.change_event(&MAIN, &made, &mine).await.unwrap();
    assert!(matches!(outcome, ChangeOutcome::ChangedElsewhere(_)));
}
