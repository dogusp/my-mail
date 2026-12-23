//! Nothing private in a log, an error or a `Debug` output. A test program of its own: what is
//! logged is decided once for a whole process.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::mailbox;
use my_mail_gmail::fake::Fault;
use my_mail_gmail::{ListQuery, RetryPolicy};

#[tokio::test]
async fn nothing_private_is_logged_or_shown() {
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
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let (gmail, client) = mailbox().await;
    let policy = RetryPolicy::new(1, Duration::from_millis(1), Duration::from_secs(1));
    let mut shown = vec![format!("{client:?}")];
    let id = gmail.deliver_text("bob@example.com", "Secret subject", "Secret text");
    gmail.fail("GET messages", 1, Fault::throttled(0));
    let query = ListQuery::all().matching("Secret");
    let page = client.message_page(&query, None).await.unwrap();
    shown.push(format!("{query:?} {page:?} {policy:?}"));
    shown.push(format!(
        "{:?}",
        client.message_summaries(&[id]).await.unwrap()
    ));
    gmail.fail("GET messages", 9, Fault::LostRequest);
    let error = client.message_page(&query, None).await.unwrap_err();
    shown.push(format!("{error} {error:?}"));
    let mut source: Option<&dyn std::error::Error> = Some(&error);
    while let Some(error) = source {
        shown.push(error.to_string());
        source = error.source();
    }
    shown.push(String::from_utf8(log.0.lock().unwrap().clone()).unwrap());
    let shown = shown.concat();
    assert!(shown.contains("Google will be asked again later"));
    for private in ["Secret", "example.com", "made-up"] {
        assert!(!shown.contains(private), "{private} in {shown}");
    }
}
