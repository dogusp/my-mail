//! The live test against Google with a test account (the `testing` skill). `#[ignore]`d, and run
//! only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 \
//! MY_MAIL_LIVE_GOOGLE_CLIENT=/path/to/client_secret.json \
//! MY_MAIL_LIVE_GOOGLE_ACCOUNT=the-test-account@example.com \
//! cargo test -p my-mail-gmail --test live -- --ignored --nocapture
//! ```
//!
//! It prints the address of Google's sign-in page once and waits for the browser; the refresh token
//! stays in memory. It refuses every account but the named one, which must be made for tests: the
//! test writes to it and sends mail **to itself**. Everything it makes is named `my-mail live test
//! …`; messages end in the bin, labels and filters are deleted, and the automatic reply is set
//! back.
//!
//! What only Google can answer (`google.md`, §6) it prints as `LIVE:` lines, without private
//! content.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines
)]

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use my_mail_auth::RefreshToken;
use my_mail_gmail::sign_in::{
    GoogleAccount, GoogleAuthenticator, GoogleClient, GoogleSession, GoogleTokenStore,
    SignInConfig, SignInRequest, scope,
};
use my_mail_gmail::{
    ErrorKind, FilterAction, FilterCriteria, GmailClient, GmailConfig, HistoryId, Insertion,
    LabelChange, LabelColor, LabelEdit, ListQuery, Marked, MessageChange, MessageId, PartBody,
    SendAttempt, Settled, SystemLabel,
};
use my_mail_model::Timestamp;

const PREFIX: &str = "my-mail live test";

/// The refresh token stays in memory.
struct Nowhere;

impl GoogleTokenStore for Nowhere {
    type Error = std::io::Error;

    fn save_quietly(
        &self,
        _: &GoogleAccount,
        _: &RefreshToken,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        eprintln!("LIVE: Google gave a new refresh token at a refresh");
        std::future::ready(Ok(()))
    }
}

type Live = GmailClient<GoogleSession<Nowhere>>;

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name} (see the head of this file)"))
}

async fn signed_in() -> Live {
    let file = std::fs::read(variable("MY_MAIL_LIVE_GOOGLE_CLIENT")).expect("the client's file");
    let account = variable("MY_MAIL_LIVE_GOOGLE_ACCOUNT");
    let client = GoogleClient::from_json(&file).unwrap();
    let authenticator = GoogleAuthenticator::new(SignInConfig::default()).unwrap();
    let request = SignInRequest::mail(client.clone()).with_hint(&account);
    let pending = authenticator.start_sign_in(request).await.unwrap();
    eprintln!(
        "Open this in a browser and sign in:\n{}",
        pending.authorization_url()
    );
    let signed_in = tokio::time::timeout(Duration::from_mins(10), pending.finish())
        .await
        .expect("nobody signed in within ten minutes")
        .unwrap();
    let address = signed_in
        .account
        .address
        .as_ref()
        .map(|a| a.as_str().to_lowercase());
    assert_eq!(
        address,
        Some(account.to_lowercase()),
        "only the test account"
    );
    assert!(signed_in.granted.has(scope::GMAIL) && signed_in.granted.has(scope::GMAIL_SETTINGS));

    // Does the token endpoint take a desktop client without its secret?
    let bare = GoogleClient::pasted(client.id(), "").unwrap();
    let without = authenticator
        .refresh(&bare, &signed_in.account, &signed_in.refresh)
        .await;
    eprintln!(
        "LIVE: a refresh without the client's secret works: {}",
        without.is_ok()
    );
    authenticator
        .refresh(&client, &signed_in.account, &signed_in.refresh)
        .await
        .unwrap();
    let session = GoogleSession::signed_in(authenticator, client, signed_in, Nowhere);
    GmailClient::new(GmailConfig::default(), session).unwrap()
}

fn letter(to: &str, subject: &str, id: &str) -> Vec<u8> {
    format!(
        "From: {to}\r\nTo: {to}\r\nSubject: {subject}\r\nMessage-ID: {id}\r\n\
         X-My-Mail-Live-Test: kept\r\nDate: Mon, 01 Dec 2025 10:00:00 +0000\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\nTom & Ada's <plan>\r\n\
         --b\r\nContent-Type: application/octet-stream; name=\"data.bin\"\r\n\
         Content-Disposition: attachment; filename=\"data.bin\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\nAAEC/w==\r\n--b--\r\n"
    )
    .into_bytes()
}

/// Waits until `check` holds of what changed since `since`.
async fn until(
    live: &Live,
    since: HistoryId,
    check: impl Fn(&[(MessageId, MessageChange)]) -> bool,
) -> Duration {
    let start = Instant::now();
    loop {
        let changes = live.changes_since(since).await.unwrap();
        if check(&changes.messages) {
            return start.elapsed();
        }
        assert!(
            start.elapsed() < Duration::from_mins(2),
            "the history never said so"
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn clean_up(live: &Live) {
    let query = ListQuery::all().matching(&format!("subject:\"{PREFIX}\""));
    let ids: Vec<MessageId> = live
        .all_messages(&query)
        .await
        .unwrap()
        .into_iter()
        .map(|message| message.id)
        .collect();
    live.trash(&ids).await.unwrap();
    for label in live.labels().await.unwrap() {
        if !label.is_system && label.name.starts_with(PREFIX) {
            live.delete_label(&label.id).await.unwrap();
        }
    }
    for filter in live.filters().await.unwrap() {
        if filter.criteria.subject.starts_with(PREFIX) {
            live.delete_filter(&filter.id).await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "live: needs a Google test account and a browser (MY_MAIL_LIVE=1)"]
async fn everything_against_google() {
    if std::env::var("MY_MAIL_LIVE").as_deref() != Ok("1") {
        eprintln!("live tests run only with MY_MAIL_LIVE=1; skipped");
        return;
    }
    let live = signed_in().await;
    clean_up(&live).await;
    let name = format!("{PREFIX} {}", Timestamp::now().unix_millis());
    let profile = live.profile().await.unwrap();
    let me = profile.address.as_str().to_owned();

    // Labels, their colours and counts.
    let white_on_blue = LabelColor::new(0xff_ffff, 0x4a_86e8).unwrap();
    let label = live
        .create_label(&LabelEdit::new().name(&name).color(white_on_blue))
        .await
        .unwrap();
    assert_eq!(label.color, Some(white_on_blue));
    let twice = live.create_label(&LabelEdit::new().name(&name)).await;
    assert_eq!(twice.unwrap_err().kind(), ErrorKind::AlreadyExists);

    // Old mail put in keeps its date, bytes and labels.
    let mut how = Insertion::default();
    how.labels = vec![label.id.clone(), SystemLabel::Unread.id()];
    let raw = letter(&me, &format!("{name} old"), "<live-old@example.com>");
    let old = live
        .insert_message(raw.clone(), &how, &|_| {})
        .await
        .unwrap();
    let row = live
        .message_summaries(std::slice::from_ref(&old.id))
        .await
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(row.received_at.unwrap().unix_millis(), 1_764_583_200_000);
    assert!(row.has(SystemLabel::Unread));
    assert_eq!(row.snippet, "Tom & Ada's <plan>");
    let back = live.raw_message(&old.id).await.unwrap().unwrap();
    eprintln!(
        "LIVE: a message put in comes back byte for byte: {}",
        back.bytes == raw
    );
    let content = live
        .full_message(&old.id)
        .await
        .unwrap()
        .unwrap()
        .content
        .unwrap();
    let PartBody::Apart(file) = &content.parts[1].body else {
        panic!("a file is told apart")
    };
    let mut out = Vec::new();
    live.download_attachment(&old.id, file, &mut out)
        .await
        .unwrap();
    assert_eq!(out, [0, 1, 2, 255]);
    let counts = live
        .label_counts(std::slice::from_ref(&label.id))
        .await
        .unwrap();
    assert_eq!(counts[0].as_ref().unwrap().counts.unwrap().messages, 1);

    // Labels on and off, told by the history.
    let since = live.profile().await.unwrap().history_id;
    let star = live
        .change_labels(std::slice::from_ref(&old.id), &LabelChange::starred(true))
        .await
        .unwrap();
    assert!(matches!(star[0], Marked::Done));
    let took = until(&live, since, |changes| {
        changes.iter().any(|(id, change)| {
            *id == old.id
                && matches!(change, MessageChange::Labels { added, .. } if added.contains(&SystemLabel::Starred.id()))
        })
    })
    .await;
    eprintln!("LIVE: a label showed in the history after {took:?}");
    let expired = live.changes_since(HistoryId::new(1)).await.unwrap_err();
    assert_eq!(expired.kind(), ErrorKind::HistoryExpired);

    // A draft, changed, and sent to the account itself.
    let ours = "<live-sent@example.com>";
    let draft = live
        .create_draft(letter(&me, &format!("{name} first"), ours), None, &|_| {})
        .await
        .unwrap();
    let subject = format!("{name} sent");
    let changed = live
        .update_draft(&draft, letter(&me, &subject, ours), &|_| {})
        .await
        .unwrap();
    assert_eq!(changed.id, draft.id);
    assert_ne!(changed.message_id, draft.message_id);
    let attempt = SendAttempt {
        draft: changed,
        since: live.profile().await.unwrap().history_id,
        at: Timestamp::now(),
        message_id_header: Some(ours.to_owned()),
    };
    assert!(matches!(
        live.settle_send(&attempt).await.unwrap(),
        Settled::StillDraft(_)
    ));
    let sent = live.send_draft(&attempt).await.unwrap();
    let second = live.send_draft(&attempt).await.unwrap_err();
    eprintln!(
        "LIVE: sending a draft that was sent answers {:?}",
        second.kind()
    );
    until(&live, attempt.since, |changes| {
        changes.iter().any(|(id, _)| *id == sent.id)
    })
    .await;
    let settled = live.settle_send(&attempt).await.unwrap();
    eprintln!(
        "LIVE: our Message-ID survives sending: {}",
        matches!(settled, Settled::Sent(_))
    );
    match settled {
        Settled::Sent(found) => assert_eq!(found, sent),
        Settled::Gone(found) => assert!(found.iter().any(|message| message.id == sent.id)),
        Settled::StillDraft(_) => panic!("the draft is still there"),
    }
    let whole = live.full_message(&sent.id).await.unwrap().unwrap();
    let own = whole.message.headers.get("X-My-Mail-Live-Test");
    eprintln!(
        "LIVE: a header of our own survives sending: {}",
        own.is_some()
    );

    // The inventory agrees with the messages themselves.
    let inventory = live
        .inventory(std::slice::from_ref(&label.id), None)
        .await
        .unwrap();
    eprintln!(
        "LIVE: the inventory is complete: {}",
        inventory.is_complete()
    );
    let gone = MessageId::new("1").unwrap();
    let of_ours = BTreeSet::from([label.id.clone()]);
    let mut difference = inventory.compare([
        (old.id.clone(), BTreeSet::new()),
        (sent.id.clone(), of_ours.clone()),
        (gone.clone(), BTreeSet::new()),
    ]);
    assert_eq!(difference.labelled, [(old.id.clone(), of_ours)]);
    let looked = live.look_at(&mut difference.doubtful).await.unwrap();
    assert_eq!(looked.gone, [gone]);
    assert_eq!(looked.there[0].id, sent.id);
    assert!(!looked.there[0].labels.contains(&label.id));

    // The settings; the automatic reply is set back as it was.
    let before = live.vacation().await.unwrap();
    let mut away = before.clone();
    away.subject = name.clone();
    away.is_on = false;
    assert_eq!(live.set_vacation(&away).await.unwrap().subject, name);
    live.set_vacation(&before).await.unwrap();
    let mut criteria = FilterCriteria::default();
    criteria.subject = name.clone();
    let mut action = FilterAction::default();
    action.add = vec![label.id.clone()];
    let filter = live.create_filter(&criteria, &action).await.unwrap();
    assert!(live.filters().await.unwrap().contains(&filter));
    assert!(
        live.send_as()
            .await
            .unwrap()
            .iter()
            .any(|address| address.is_primary)
    );

    // The bin and back.
    live.trash(std::slice::from_ref(&old.id)).await.unwrap();
    live.untrash(std::slice::from_ref(&old.id)).await.unwrap();
    let back = live
        .message_labels(std::slice::from_ref(&old.id))
        .await
        .unwrap()
        .remove(0)
        .unwrap();
    assert!(!back.has(SystemLabel::Trash));
    clean_up(&live).await;
    let again = live.full_message(&old.id).await.unwrap().unwrap();
    assert!(again.message.has(SystemLabel::Trash));
}
