//! The live test against Google with a test account (the `testing` skill). `#[ignore]`d, and run only with
//! `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 \
//! MY_MAIL_LIVE_GOOGLE_CLIENT=/path/to/client_secret.json \
//! MY_MAIL_LIVE_GOOGLE_ACCOUNT=the-test-account@example.com \
//! cargo test -p my-mail-google --test live -- --ignored --nocapture
//! ```
//!
//! It prints the address of Google's sign-in page once and waits for the browser; the refresh token stays in
//! memory. It refuses every account but the named one, which must be made for tests. Everything it makes is
//! named `my-mail live test …`, lies in a calendar of its own that is deleted at the end, invites nobody, and is
//! taken away again.
//!
//! What only Google can answer it prints as `LIVE:` lines, without private content.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_auth::RefreshToken;
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_gmail::sign_in::{
    GoogleAccount, GoogleAuthenticator, GoogleClient, GoogleSession, GoogleTokenStore,
    SignInConfig, SignInRequest,
};
use my_mail_google::{
    CalendarClient, CalendarId, ChangeOutcome, ContactCard, ContactChange, ContactId, ContactName,
    ContactOutcome, ContactsClient, CutOutcome, EventChange, EventChanges, EventDraft, EventId,
    EventRecord, Feature, Online, Repeats, SeriesCut, ServiceConfig, Settled, SettledContact, Tell,
};
use my_mail_ical::{CalendarTime, Email, Frequency, Label, Rule};
use my_mail_model::Timestamp;

const PREFIX: &str = "my-mail live test";
const ZONE: &str = "Europe/Berlin";

/// The refresh token stays in memory.
struct Nowhere;

impl GoogleTokenStore for Nowhere {
    type Error = std::io::Error;

    fn save_quietly(
        &self,
        _: &GoogleAccount,
        _: &RefreshToken,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        std::future::ready(Ok(()))
    }
}

type Session = Arc<GoogleSession<Nowhere>>;

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name} (see the head of this file)"))
}

async fn signed_in() -> Session {
    let file = std::fs::read(variable("MY_MAIL_LIVE_GOOGLE_CLIENT")).expect("the client's file");
    let account = variable("MY_MAIL_LIVE_GOOGLE_ACCOUNT");
    let client = GoogleClient::from_json(&file).unwrap();
    let authenticator = GoogleAuthenticator::new(SignInConfig::default()).unwrap();
    let wanted = [
        Feature::Calendar,
        Feature::FreeTimes,
        Feature::CalendarList,
        Feature::OwnCalendars,
        Feature::CalendarSettings,
        Feature::Contacts,
    ];
    let scopes = Feature::to_ask(&wanted, &GrantedScopes::new(""));
    let request = SignInRequest::for_scopes(client.clone(), scopes, []).with_hint(&account);
    let pending = authenticator.start_sign_in(request).await.unwrap();
    eprintln!(
        "Open this in a browser and sign in:\n{}",
        pending.authorization_url()
    );
    let signed_in = tokio::time::timeout(Duration::from_mins(10), pending.finish())
        .await
        .expect("nobody signed in within ten minutes")
        .unwrap();
    let address = signed_in.account.address.as_ref();
    assert_eq!(
        address.map(|address| address.as_str().to_lowercase()),
        Some(account.to_lowercase()),
        "only the test account"
    );
    Arc::new(GoogleSession::signed_in(
        authenticator,
        client,
        signed_in,
        Nowhere,
    ))
}

fn berlin(text: &str) -> CalendarTime {
    CalendarTime::parse(text, Some(ZONE)).unwrap()
}

fn at(text: &str) -> Timestamp {
    let at: jiff::Timestamp = text.parse().unwrap();
    Timestamp::from_unix_millis(at.as_millisecond())
}

fn changed(outcome: ChangeOutcome) -> EventRecord {
    match outcome {
        ChangeOutcome::Changed(event) => *event,
        other => panic!("{other:?}"),
    }
}

async fn events(client: &CalendarClient<Session>, calendar: &CalendarId) {
    let first = client.event_round(calendar, None, None).await.unwrap();
    assert_eq!(first.changes, []);

    // An event with an id of ours and a Meet.
    let mut draft = EventDraft::new(
        format!("{PREFIX} single"),
        berlin("20300115T130000"),
        berlin("20300115T140000"),
    );
    draft.place = String::from("Room 4, Hafenplatz 4");
    draft.online = true;
    let new = EventId::random().unwrap();
    let made = client
        .create_event(calendar, &draft, &new, Tell::Nobody)
        .await
        .unwrap();
    assert_eq!(
        (made.start.clone(), made.place.as_str()),
        (draft.start.clone(), draft.place.as_str())
    );
    eprintln!("LIVE: a new Meet is at first {:?}", made.online);
    let again = client
        .create_event(calendar, &draft, &new, Tell::Nobody)
        .await
        .unwrap();
    assert_eq!(again.id, made.id, "not made twice");
    let mut online = again.online.clone();
    for _ in 0..20 {
        if online != Online::Pending {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        online = client
            .event(calendar, &new, ZONE)
            .await
            .unwrap()
            .unwrap()
            .online;
    }
    assert!(matches!(online, Online::Link { .. }), "{online:?}");

    // Changed, and not from an old record.
    let title = |title: &str| EventChanges {
        title: Some(format!("{PREFIX} {title}")),
        ..EventChanges::default()
    };
    let now = changed(
        client
            .change_event(calendar, &again, &title("renamed"), Tell::Nobody)
            .await
            .unwrap(),
    );
    let stale = client
        .change_event(calendar, &again, &title("stale"), Tell::Nobody)
        .await
        .unwrap();
    assert!(
        matches!(stale, ChangeOutcome::ChangedElsewhere(_)),
        "{stale:?}"
    );
    let day = EventChanges {
        time: Some((berlin("20300116"), berlin("20300118"))),
        ..EventChanges::default()
    };
    let now = changed(
        client
            .change_event(calendar, &now, &day, Tell::Nobody)
            .await
            .unwrap(),
    );
    assert!(now.start.is_day());

    // A series: one moved, one called off, cut in two.
    let mut weekly = EventDraft::new(
        format!("{PREFIX} weekly"),
        berlin("20300205T100000"),
        berlin("20300205T110000"),
    );
    let mut rule = Rule::every(Frequency::Weekly);
    rule.until = CalendarTime::parse("20300416", None);
    weekly.repeats = Some(Repeats::by(&rule));
    let series = EventId::random().unwrap();
    client
        .create_event(calendar, &weekly, &series, Tell::Nobody)
        .await
        .unwrap();
    let (from, until) = (at("2030-02-01T00:00:00Z"), at("2030-05-01T00:00:00Z"));
    let meetings = client
        .events_in(calendar, from, until)
        .await
        .unwrap()
        .events;
    assert_eq!(
        meetings.len(),
        11,
        "to the middle of April, across the change of the clock"
    );
    assert!(
        meetings
            .iter()
            .all(|meeting| meeting.start.value().ends_with("T100000"))
    );
    client
        .delete_event(calendar, &meetings[5], Tell::Nobody)
        .await
        .unwrap();
    let later = EventChanges {
        time: Some((berlin("20300319T150000"), berlin("20300319T160000"))),
        ..EventChanges::default()
    };
    changed(
        client
            .change_event(calendar, &meetings[6], &later, Tell::Nobody)
            .await
            .unwrap(),
    );
    let record = client
        .event(calendar, &series, ZONE)
        .await
        .unwrap()
        .unwrap();
    let exceptions = client.series_exceptions(calendar, &record).await.unwrap();
    assert_eq!(
        (exceptions.changed.len(), exceptions.left_out.len()),
        (1, 1)
    );
    let mut cut = SeriesCut::new(
        record,
        exceptions,
        berlin("20300226T100000"),
        EventId::random().unwrap(),
    )
    .unwrap();
    let losses = cut.losses();
    eprintln!("LIVE: a cut would lose {losses:?}");
    assert_eq!(losses.changed.len(), 1);
    let outcome = client
        .split_series(calendar, &mut cut, &losses, Tell::Nobody)
        .await
        .unwrap();
    let CutOutcome::Cut { since, .. } = outcome else {
        panic!("nobody else changed it: {outcome:?}");
    };
    // Does Google still list the later meetings after the end, those changed alone and those called off? Until this is
    // known `Since::CannotTell` stands for every series that had none.
    eprintln!("LIVE: nobody did anything meanwhile, and after the cut there is {since:?}");
    let listed = client
        .series_exceptions(calendar, &cut.series)
        .await
        .unwrap();
    eprintln!(
        "LIVE: of 1 changed and 1 called off, after the end Google lists {} and {}",
        listed.changed.len(),
        listed.left_out.len()
    );
    // And one that is touched only now, behind the end: is it refused, listed, or neither?
    let late = client
        .change_event(calendar, &meetings[7], &title("late"), Tell::Nobody)
        .await;
    let listed = client
        .series_exceptions(calendar, &cut.series)
        .await
        .unwrap();
    eprintln!(
        "LIVE: a meeting behind the end changes: {:?}; listed now {} and {}",
        late.map(|outcome| matches!(outcome, ChangeOutcome::Changed(_))),
        listed.changed.len(),
        listed.left_out.len()
    );
    let after = client
        .events_in(calendar, from, until)
        .await
        .unwrap()
        .events;
    let starts: Vec<String> = after.iter().map(|meeting| meeting.start.value()).collect();
    eprintln!("LIVE: after the cut (an own time behind it is kept by Google or not): {starts:?}");
    assert!(
        !starts.contains(&"20300312T100000".to_owned()),
        "what was called off is not back"
    );

    let round = client
        .event_round(calendar, Some(&first.cursor), None)
        .await
        .unwrap();
    let upserts = round
        .changes
        .iter()
        .filter(|change| matches!(change, EventChange::Upsert(_)))
        .count();
    assert!(upserts >= 3 && round.unnamed == 0, "{upserts}");

    let now = client.event(calendar, &new, ZONE).await.unwrap().unwrap();
    let gone = client
        .delete_event(calendar, &now, Tell::Nobody)
        .await
        .unwrap();
    assert_eq!(gone, ChangeOutcome::Gone);
    assert_eq!(
        client.settle_new_event(calendar, &new, ZONE).await.unwrap(),
        Settled::Gone
    );
}

/// The new contact, for whoever cleans up: it may be in no list for minutes.
#[derive(Default)]
struct Made {
    name: Option<ContactName>,
    id: Option<ContactId>,
}

type Shared = Arc<Mutex<Made>>;

async fn people(client: &ContactsClient<Session>, shared: &Shared) {
    let first = client.contact_round(None).await.unwrap();
    let mut card = ContactCard::default();
    card.name.given = String::from(PREFIX);
    card.emails = vec![Email {
        address: "lena@example.com".to_owned(),
        label: Label::Work,
        is_preferred: true,
    }];
    let name = ContactName::random().unwrap();
    shared.lock().unwrap().name = Some(name.clone());
    let made = client.create_contact(&card, &[], &name).await.unwrap();
    shared.lock().unwrap().id = Some(made.id.clone());
    assert_eq!((&made.card, made.made_as.as_ref()), (&card, Some(&name)));
    let begun = std::time::Instant::now();
    while client.settle_new_contact(&name).await.unwrap() == SettledContact::NotSeen {
        assert!(
            begun.elapsed() < Duration::from_mins(10),
            "never in the list"
        );
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
    eprintln!(
        "LIVE: a new contact is in the list after {:?}",
        begun.elapsed()
    );
    let mut wanted = made.card.clone();
    wanted.nickname = String::from("Leni");
    let ContactOutcome::Changed(now) = client.change_contact(&made, &wanted).await.unwrap() else {
        panic!("nobody else changed it");
    };
    assert_eq!(now.card, wanted);
    wanted.nickname = String::from("L");
    let stale = client.change_contact(&made, &wanted).await.unwrap();
    assert!(matches!(stale, ContactOutcome::ChangedElsewhere { .. }));

    let group = client
        .create_group(&format!("{PREFIX} group"))
        .await
        .unwrap();
    assert_eq!(client.create_group(&group.name).await.unwrap().id, group.id);
    client
        .change_members(&group.id, std::slice::from_ref(&now.id), &[])
        .await
        .unwrap();
    assert!(client.star(&now.id, true).await.unwrap());
    let there = client.contact(&now.id).await.unwrap().unwrap();
    eprintln!(
        "LIVE: a contact is said to be starred at once: {}",
        there.is_starred()
    );
    client.delete_group(&group.id).await.unwrap();
    let there = client.contact(&now.id).await.unwrap().unwrap();
    assert_eq!(
        client.delete_contact(&there).await.unwrap(),
        ContactOutcome::Gone
    );
    let round = client.contact_round(Some(&first.cursor)).await.unwrap();
    eprintln!("LIVE: the next round has {} changes", round.changes.len());
}

/// Does the work in a task of its own, so that neither a failure nor a long wait keeps anybody from cleaning up.
async fn tried(work: impl Future<Output = ()> + Send + 'static) -> Result<(), String> {
    let mut task = tokio::spawn(work);
    let result = tokio::time::timeout(Duration::from_mins(20), &mut task).await;
    if result.is_err() {
        task.abort();
        // What it was sending has arrived or not before anybody looks.
        let _ = task.await;
        return Err("it took too long".to_owned());
    }
    result
        .unwrap()
        .map_err(|failure| format!("it failed: {failure}"))
}

/// Deletes every calendar of the test, also one of an earlier run; says which are left.
async fn clean_calendars(client: &CalendarClient<Session>) -> Vec<String> {
    let calendars = match client.calendars().await {
        Ok(calendars) => calendars.all,
        Err(error) => return vec![format!("perhaps calendars named \"{PREFIX} …\": {error}")],
    };
    let mut left = Vec::new();
    for calendar in calendars {
        if calendar.is_primary || !calendar.name.starts_with(PREFIX) {
            continue;
        }
        if let Err(error) = client.delete_calendar(&calendar.id).await {
            left.push(format!("the calendar \"{}\": {error}", calendar.name));
        }
    }
    left
}

async fn delete_contact(client: &ContactsClient<Session>, id: &ContactId) -> Result<(), String> {
    for _ in 0..3 {
        let there = client
            .contact(id)
            .await
            .map_err(|error| error.to_string())?;
        let Some(there) = there else {
            return Ok(());
        };
        let outcome = client.delete_contact(&there).await;
        if outcome.map_err(|error| error.to_string())? == ContactOutcome::Gone {
            return Ok(());
        }
    }
    Err("it changed again and again".to_owned())
}

/// Deletes the contact and the groups of the test, also those of an earlier run; says what is left.
async fn clean_contacts(client: &ContactsClient<Session>, made: Made) -> Vec<String> {
    let mut left = Vec::new();
    let mut ids: Vec<ContactId> = made.id.into_iter().collect();
    if let (Some(name), true) = (made.name, ids.is_empty()) {
        // It was asked for and nobody knows whether it is there.
        let begun = std::time::Instant::now();
        while ids.is_empty() && begun.elapsed() < Duration::from_mins(10) {
            if let Ok(SettledContact::Done(contact)) = client.settle_new_contact(&name).await {
                ids.push(contact.id.clone());
            } else {
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        }
        if ids.is_empty() {
            left.push(format!(
                "perhaps a contact named \"{PREFIX}\": it is in no list yet"
            ));
        }
    }
    match client.contact_round(None).await {
        Ok(round) => ids.extend(round.changes.into_iter().filter_map(|change| match change {
            ContactChange::Upsert(contact) if contact.card.name.given == PREFIX => {
                Some(contact.id.clone())
            }
            _ => None,
        })),
        Err(error) => left.push(format!("perhaps contacts named \"{PREFIX}\": {error}")),
    }
    for id in &ids {
        if let Err(error) = delete_contact(client, id).await {
            left.push(format!("the contact \"{PREFIX}\": {error}"));
        }
    }
    match client.groups().await {
        Ok(groups) => {
            for group in groups.all {
                if group.name.starts_with(PREFIX)
                    && let Err(error) = client.delete_group(&group.id).await
                {
                    left.push(format!("the group \"{}\": {error}", group.name));
                }
            }
        }
        Err(error) => left.push(format!("perhaps groups named \"{PREFIX} …\": {error}")),
    }
    left
}

#[tokio::test]
#[ignore = "talks to Google with a test account; see the head of this file"]
async fn calendar_and_contacts_of_a_test_account() {
    assert_eq!(variable("MY_MAIL_LIVE"), "1");
    let session = signed_in().await;
    let calendars = CalendarClient::new(ServiceConfig::calendar(), session.clone()).unwrap();
    let contacts = ContactsClient::new(ServiceConfig::contacts(), session).unwrap();

    // Whatever fails, or takes too long: what was made is deleted, and what is left is said.
    let client = calendars.clone();
    let of_calendars = tried(async move {
        client.settings().await.unwrap();
        let calendars = client.calendars().await.unwrap();
        eprintln!(
            "LIVE: {} calendars, {} unreadable",
            calendars.all.len(),
            calendars.unreadable
        );
        let mut all = calendars.all.iter();
        let primary = all.find(|calendar| calendar.is_primary).unwrap();
        assert!(
            client.delete_calendar(&primary.id).await.is_err(),
            "never the main one"
        );
        let calendar = client
            .create_calendar(&format!("{PREFIX} calendar"), ZONE)
            .await
            .unwrap();
        Box::pin(events(&client, &calendar)).await;
    })
    .await;
    let mut left = clean_calendars(&calendars).await;

    let made = Shared::default();
    let (client, shared) = (contacts.clone(), made.clone());
    let of_people = tried(async move { Box::pin(people(&client, &shared)).await }).await;
    let made = std::mem::take(&mut *made.lock().unwrap());
    left.extend(clean_contacts(&contacts, made).await);

    for what in &left {
        eprintln!("LEFT BEHIND, to be deleted by hand: {what}");
    }
    assert_eq!((of_calendars, of_people), (Ok(()), Ok(())));
    assert!(left.is_empty(), "something is left in the account");
}
