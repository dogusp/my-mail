//! What the tests of this crate share.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::time::Duration;

use my_mail_gmail::fake::{FakeGmail, FakeTokens};
use my_mail_gmail::{GmailClient, GmailConfig, RetryPolicy};

/// Retries that a test does not have to wait for.
pub(crate) fn quick() -> RetryPolicy {
    RetryPolicy::new(3, Duration::from_millis(1), Duration::from_secs(2))
}

/// How the tests reach the fake.
pub(crate) fn config(gmail: &FakeGmail) -> GmailConfig {
    GmailConfig::default()
        .with_endpoint(gmail.endpoint())
        .with_timeouts(Duration::from_secs(5), Duration::from_secs(5))
        .with_retry(quick())
}

/// A fake Gmail and a client of it.
pub(crate) async fn mailbox() -> (FakeGmail, GmailClient<FakeTokens>) {
    let gmail = FakeGmail::start().await;
    let client = GmailClient::new(config(&gmail), gmail.tokens()).unwrap();
    (gmail, client)
}

/// How often something was asked whose `METHOD path` contains `what`.
pub(crate) fn count(gmail: &FakeGmail, what: &str) -> usize {
    gmail
        .asked()
        .iter()
        .filter(|asked| format!("{} {}", asked.method, asked.path).contains(what))
        .count()
}

/// A message with a text, a picture inside it and a file.
pub(crate) fn with_files(subject: &str) -> Vec<u8> {
    format!(
        "From: Ada Example <ada@example.com>\r\nTo: bob@example.com\r\nSubject: {subject}\r\n\
         Date: Mon, 01 Dec 2025 10:00:00 +0000\r\nMessage-ID: <files@example.com>\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=outer\r\n\r\n\
         --outer\r\nContent-Type: multipart/alternative; boundary=inner\r\n\r\n\
         --inner\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nTom & Ada's plan\r\n\
         --inner\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Tom &amp; Ada's plan</p>\r\n--inner--\r\n\
         --outer\r\nContent-Type: application/pdf; name=\"plan.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"plan.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n\
         JVBERi0xLjcK\r\n--outer\r\nContent-Type: text/plain; name=\"empty.txt\"\r\n\
         Content-Disposition: attachment; filename=\"empty.txt\"\r\n\r\n\r\n--outer--\r\n"
    )
    .into_bytes()
}
