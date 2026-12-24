//! Nothing of what goes through the channel is in the log or in debug output.
//!
//! One test in a file of its own: `tracing` remembers for the whole process who listens, and other tests at the same
//! time would make it forget this one.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#![allow(clippy::unwrap_used)] // In what the tests call, too.

mod common;

use std::fmt::Write as _;

use common::{Do, Say, all, prisoner, within};
use tokio::io::empty;

/// A log that can be read.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn nothing_that_was_said_or_given_is_in_the_log_or_in_debug_output() {
    /// Content whose reading fails with a text of its own.
    struct Bad;
    impl tokio::io::AsyncRead for Bad {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            _: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::other("secret.pdf")))
        }
    }
    within(20, || async {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        let guard = tracing::subscriber::set_default(subscriber);
        let secret = || Do::Repeat(b"secret".to_vec());

        let mut helper = prisoner().await;
        let mut job = helper.job::<Say, _, _>(&secret(), &b"secret"[..]).unwrap();
        let mut shown = format!("{job:?}");
        while let Some(event) = job.next().await.unwrap() {
            write!(shown, "{event:?}").unwrap();
        }
        drop(job);
        write!(shown, "{helper:?}").unwrap();
        assert!(
            !shown.contains("secret") && !shown.contains("115, 101"),
            "{shown}"
        );

        let _ = all(&mut helper, &Do::Panic("secret".to_owned()), empty()).await;
        let mut helper = prisoner().await;
        let _ = all(&mut helper, &Do::Echo, Bad).await;
        drop(guard);
        let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert_eq!(log.matches("WARN").count(), 2, "{log}");
        assert!(!log.contains("secret"), "{log}");
    });
}
