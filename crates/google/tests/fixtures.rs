//! The answers of `tests/fixtures`, through the clients: their shapes are those of Google's documentation and
//! discovery documents, written by hand. The live run has to replace them by recorded ones, with everything
//! private taken out.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{at, berlin, id, limited, own, quick};
use my_mail_google::fake::{FakeGoogle, FakeTokens};
use my_mail_google::{
    CalendarClient, ChangeOutcome, ContactChange, ContactOutcome, ContactsClient, Cursor,
    ErrorKind, EventChange, EventChanges, EventKind, FreeBusy, GoogleError, Online, Role,
    ServiceConfig, Special, Tell,
};
use my_mail_ical::{Answer, AttendeeKind, Class, Label, MeetingService};
use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("fixtures/", $name))
    };
}

struct Server {
    google: MockServer,
    /// Only for its tokens.
    fake: FakeGoogle,
}

fn answer(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json; charset=UTF-8")
}

impl Server {
    async fn start() -> Self {
        Self {
            google: MockServer::start().await,
            fake: FakeGoogle::start().await,
        }
    }

    fn at(&self, config: ServiceConfig) -> ServiceConfig {
        quick(config.at(format!("{}/", self.google.uri()).parse().unwrap()))
    }

    fn calendar(&self) -> CalendarClient<FakeTokens> {
        CalendarClient::new(self.at(ServiceConfig::calendar()), self.fake.tokens()).unwrap()
    }

    fn contacts(&self) -> ContactsClient<FakeTokens> {
        ContactsClient::new(self.at(ServiceConfig::contacts()), self.fake.tokens()).unwrap()
    }

    async fn gives(&self, verb: &str, at: &str, status: u16, body: &str) {
        let mock = Mock::given(method(verb)).and(path(at.to_owned()));
        mock.respond_with(answer(status, body))
            .mount(&self.google)
            .await;
    }
}

const EVENTS: &str = "/calendars/ada@example.com/events";

#[tokio::test]
async fn the_list_of_calendars() {
    limited(async {
        let server = Server::start().await;
        server
            .gives(
                "GET",
                "/users/me/calendarList",
                200,
                fixture!("calendar-list.json"),
            )
            .await;
        let found = server.calendar().calendars().await.unwrap();
        assert_eq!((found.all.len(), found.unreadable), (3, 0));
        let [own, team, holidays] = &found.all[..] else {
            panic!("three");
        };
        assert!(own.is_primary && own.has_meet && !own.rights().can_delete);
        assert_eq!(own.reminders.len(), 2);
        assert_eq!(
            (team.name.as_str(), team.role, team.is_shown),
            ("Team", Role::Writes, false)
        );
        assert_eq!(
            (team.owner.as_deref(), team.zone.as_str()),
            (Some("jonas@example.com"), "America/New_York")
        );
        assert!(!holidays.rights().can_change && holidays.rights().can_leave);
    })
    .await;
}

#[tokio::test]
async fn a_round_of_events() {
    limited(async {
        let server = Server::start().await;
        server
            .gives("GET", EVENTS, 200, fixture!("events.json"))
            .await;
        let round = server
            .calendar()
            .event_round(&own(), None, None)
            .await
            .unwrap();
        let [
            EventChange::Upsert(series),
            EventChange::LeftOut { original, .. },
            EventChange::Removed { id: gone },
            EventChange::Upsert(away),
        ] = &round.changes[..]
        else {
            panic!("{:?}", round.changes);
        };
        assert_eq!(series.kind, EventKind::Series);
        assert_eq!(series.start, berlin("20261215T130000"));
        assert_eq!(series.place, "Room 4, Hafenplatz 4, 10963 Berlin");
        assert_eq!(series.people.len(), 3);
        assert_eq!(
            (series.people[1].answer, series.people[1].comment.as_str()),
            (Answer::Tentative, "May be late")
        );
        assert_eq!(series.people[2].kind, AttendeeKind::Resource);
        assert_eq!(series.answer, Some(Answer::Accepted));
        assert!(!series.guests.can_invite && series.guests.can_see_others);
        let Online::Link { url, service } = &series.online else {
            panic!("a Meet");
        };
        assert_eq!(
            (url.as_str(), *service),
            (
                "https://meet.google.com/abc-defg-hij",
                Some(MeetingService::GoogleMeet)
            )
        );
        assert_eq!((series.reminders.own.len(), series.files.len()), (2, 1));
        assert!(series.repeats.as_ref().unwrap().rule().is_some());
        assert_eq!(series.moments().unwrap().0, at("2026-12-15T12:00:00Z"));
        assert_eq!((original, gone), (&berlin("20261222T130000"), &id("7gone")));
        assert_eq!((away.special, away.class), (Special::Away, Class::Private));
        assert_eq!(
            (&away.start, &away.end),
            (&berlin("20261224"), &berlin("20261227"))
        );
        assert_eq!(round.cursor.as_str(), "CKi4lvWDx70CEKi4lvWDx70CGAU=");
    })
    .await;
}

#[tokio::test]
async fn what_an_expired_token_is_answered() {
    limited(async {
        let server = Server::start().await;
        server
            .gives("GET", EVENTS, 410, fixture!("error-sync-gone.json"))
            .await;
        server
            .gives(
                "GET",
                "/people/me/connections",
                400,
                fixture!("error-expired-sync-token.json"),
            )
            .await;
        let cursor = Cursor::new("old").unwrap();
        let error = server
            .calendar()
            .event_round(&own(), Some(&cursor), None)
            .await
            .unwrap_err();
        assert!(
            matches!(error, GoogleError::CursorExpired { .. }),
            "{error:?}"
        );
        let error = server
            .contacts()
            .contact_round(Some(&cursor))
            .await
            .unwrap_err();
        assert!(
            matches!(error, GoogleError::CursorExpired { .. }),
            "{error:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn free_times() {
    limited(async {
        let server = Server::start().await;
        server
            .gives("POST", "/freeBusy", 200, fixture!("free-busy.json"))
            .await;
        let people = ["jonas@example.com", "mira@example.com"].map(|who| who.parse().unwrap());
        let found = server
            .calendar()
            .free_busy(
                &people,
                at("2026-12-15T00:00:00Z"),
                at("2026-12-16T00:00:00Z"),
            )
            .await
            .unwrap();
        assert!(matches!(&found[0], FreeBusy::Known(busy) if busy.len() == 1));
        assert_eq!(found[1], FreeBusy::NotKnown);
    })
    .await;
}

fn single(etag: &str) -> String {
    let events: serde_json::Value = serde_json::from_str(fixture!("events.json")).unwrap();
    let mut event = events["items"][0].clone();
    event["etag"] = etag.into();
    event.to_string()
}

#[tokio::test]
async fn a_version_that_is_gone_and_a_limit() {
    limited(async {
        let server = Server::start().await;
        let at_event = format!("{EVENTS}/6qv1c2hm74o3gb9k6ks3gb9k70");
        let get = |body: String| {
            Mock::given(method("GET"))
                .and(path(at_event.clone()))
                .respond_with(answer(200, &body))
        };
        get(single("\"1\""))
            .up_to_n_times(2)
            .mount(&server.google)
            .await;
        get(single("\"2\"")).mount(&server.google).await;
        let patch = |version| {
            Mock::given(method("PATCH"))
                .and(path(at_event.clone()))
                .and(header("if-match", version))
        };
        patch("\"1\"")
            .respond_with(answer(412, fixture!("error-precondition.json")))
            .expect(1)
            .mount(&server.google)
            .await;
        patch("\"2\"")
            .respond_with(answer(200, &single("\"3\"")))
            .expect(1)
            .mount(&server.google)
            .await;
        let client = server.calendar();
        let seen = client
            .event(&own(), &id("6qv1c2hm74o3gb9k6ks3gb9k70"), "UTC")
            .await
            .unwrap()
            .unwrap();
        let changes = EventChanges {
            title: Some("New".to_owned()),
            ..EventChanges::default()
        };
        let outcome = client
            .change_event(&own(), &seen, &changes, Tell::Everybody)
            .await
            .unwrap();
        assert!(matches!(outcome, ChangeOutcome::Changed(event) if event.version == "\"3\""));

        server
            .gives("DELETE", &at_event, 403, fixture!("error-guest-limit.json"))
            .await;
        let error = client
            .delete_event(&own(), &seen, Tell::Everybody)
            .await
            .unwrap_err();
        assert_eq!(
            error.kind(),
            ErrorKind::Throttled,
            "too many invitations: nothing was done"
        );
    })
    .await;
}

#[tokio::test]
async fn people_and_groups() {
    limited(async {
        let server = Server::start().await;
        Mock::given(method("GET"))
            .and(path("/people/me/connections"))
            .and(query_param("requestSyncToken", "true"))
            .and(query_param("sources", "READ_SOURCE_TYPE_CONTACT"))
            .and(query_param_is_missing("syncToken"))
            .respond_with(answer(200, fixture!("connections.json")))
            .mount(&server.google)
            .await;
        server
            .gives(
                "GET",
                "/contactGroups",
                200,
                fixture!("contact-groups.json"),
            )
            .await;
        server
            .gives(
                "GET",
                "/people:searchDirectoryPeople",
                200,
                fixture!("directory.json"),
            )
            .await;
        let client = server.contacts();
        let round = client.contact_round(None).await.unwrap();
        let [ContactChange::Upsert(lena), ContactChange::Removed(gone)] = &round.changes[..] else {
            panic!("{:?}", round.changes);
        };
        assert_eq!(
            (lena.version.as_str(), gone.as_str()),
            ("#made/up1=", "people/c1000000000000000003")
        );
        assert!(lena.is_starred() && lena.card.emails[0].is_preferred);
        assert_eq!(lena.card.emails[1].label, Label::Custom("Boat".to_owned()));
        assert_eq!(lena.card.birthday.unwrap().month_day(), Some((2, 29)));
        let groups = client.groups().await.unwrap();
        assert_eq!(
            (groups.all.len(), groups.all[0].count, groups.unreadable),
            (1, 1, 0)
        );
        let found = client.search_directory("jonas").await.unwrap();
        assert_eq!(
            (
                found.people[0].name.as_str(),
                found.people[0].department.as_str()
            ),
            ("Jonas Weber", "Platform")
        );
    })
    .await;
}

#[tokio::test]
async fn a_contact_that_changed_since() {
    limited(async {
        let server = Server::start().await;
        let connections: serde_json::Value = serde_json::from_str(fixture!("connections.json")).unwrap();
        let mut person = connections["connections"][0].clone();
        let at_person = "/people/c1000000000000000001";
        server.gives("PATCH", &format!("{at_person}:updateContact"), 400, fixture!("error-stale-contact.json")).await;
        let get = |body: String| Mock::given(method("GET")).and(path(at_person)).respond_with(answer(200, &body));
        get(person.to_string()).up_to_n_times(2).mount(&server.google).await;
        person["metadata"]["sources"][0]["etag"] = "#newer".into();
        person["names"][0]["givenName"] = "Helena".into();
        get(person.to_string()).mount(&server.google).await;
        let client = server.contacts();
        let seen = client.contact(&my_mail_google::ContactId::new("people/c1000000000000000001").unwrap()).await.unwrap().unwrap();
        let mut wanted = seen.card.clone();
        wanted.name.given = "Magdalena".to_owned();
        let outcome = client.change_contact(&seen, &wanted).await.unwrap();
        assert!(matches!(outcome, ContactOutcome::ChangedElsewhere { now, .. } if now.card.name.given == "Helena"));
    })
    .await;
}
