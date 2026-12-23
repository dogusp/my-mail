//! Nothing private in a log, an error or a `Debug` output. A test program of its own: what is logged is decided
//! once for a whole process.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use my_mail_google::fake::{ADDRESS, Fault};
use my_mail_google::{ContactId, EventChanges, EventDraft, SeriesCut, SeriesExceptions, Tell};
use serde_json::json;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn nothing_private_is_logged_or_shown() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({
            "summary": "Secret title", "description": "Secret text", "location": "Secret place", "attendees": [{"email": "secret@example.com", "displayName": "Secret name"}],
            "recurrence": ["RRULE:FREQ=WEEKLY"], "hangoutLink": "https://meet.google.com/secret"
        })));
        google.fail("GET", 1, Fault::throttled(0));
        let mut shown = vec![format!("{client:?} {:?}", client.calendars().await.unwrap())];
        let round = client.event_round(&own(), None, None).await.unwrap();
        let event = seen(&client, "single").await;
        let changes = EventChanges {
            title: Some("Secret change".to_owned()),
            people: Some(vec![person("secret@example.com")]),
            ..EventChanges::default()
        };
        shown.push(format!("{round:?} {event:?} {changes:?} {:?}", EventDraft::copy_of(&event, Some(&SeriesExceptions::default())).unwrap()));
        google.put_event(ADDRESS, "single", &json!({"attendees": [{"email": "secret@example.com", "displayName": "Secret name", "comment": "Secret words"}]}));
        let others = seen(&client, "single").await;
        let cut = SeriesCut::new(others.clone(), SeriesExceptions::default(), berlin("20261222T130000"), id("second")).unwrap();
        assert_eq!(cut.losses().answers.len(), 1);
        shown.push(format!("{cut:?} {:?} {:?}", cut.losses(), cut.losses().answers));
        let event = others;
        google.fail("PATCH", 9, Fault::LostRequest);
        let error = client.change_event(&own(), &event, &changes, Tell::Everybody).await.unwrap_err();
        shown.push(format!("{error} {error:?}"));
        google.fail("GET", 1, Fault::status(403, "forbidden"));
        let error = client.event(&own(), &event.id, ZONE).await.unwrap_err();
        shown.push(format!("{error} {error:?}"));

        let (google, client) = contacts().await;
        google.put_person("people/c1", &json!({"names": [{"givenName": "Secret"}], "emailAddresses": [{"value": "secret@example.com"}]}));
        google.add_to_directory(&json!({"names": [{"displayName": "Secret"}], "emailAddresses": [{"value": "secret@example.com"}]}));
        let contact = client.contact(&ContactId::new("people/c1").unwrap()).await.unwrap().unwrap();
        client.create_group("Secret").await.unwrap();
        shown.push(format!(
            "{client:?} {contact:?} {:?} {:?} {:?}",
            client.contact_round(None).await.unwrap(),
            client.groups().await.unwrap(),
            client.search_directory("secret").await.unwrap()
        ));
        shown.push(String::from_utf8(log.0.lock().unwrap().clone()).unwrap());
        let shown = shown.concat();
        assert!(shown.contains("Google will be asked again later"));
        for private in ["Secret", "secret", "example.com", "made-up"] {
            assert!(!shown.contains(private), "{private} in {shown}");
        }
    })
    .await;
}
