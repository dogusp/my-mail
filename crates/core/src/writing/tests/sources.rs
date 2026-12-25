//! A file of a mail can be in a message at another provider: a mail from there is forwarded, and goes out from Microsoft.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use my_mail_imap::MailboxName;
use my_mail_model::{Capabilities, ServerId};
use my_mail_provider::Client;
use my_mail_provider::imap::{AnyCredentials, ImapMailbox};
use my_mail_store::{DraftFile, NewDraft, NewDraftFile, Origin};

use super::super::courier::{Courier, Errand};
use super::super::fetching::Sources;
use super::super::open::{self, PictureAt};
use super::super::server_draft::{self, End, Leave, TextEnd, Trouble};
use super::super::*;
use super::post_office::imap::{Fake, PASSWORD, PLAIN, Parts, Passwords};
use super::support::{Bench, PNG, Tokens};

/// A mail server with one message, whose second part is `content`, and that part as an origin.
async fn message_with(account: AccountId, content: &[u8]) -> (Fake, Client<Tokens>, Origin) {
    let fake = Fake::new(PLAIN);
    let (uid, validity) = fake.inbox(|inbox| {
        let uid = inbox.add(b"Subject: Plans\r\n\r\nin parts\r\n");
        let content = BASE64_STANDARD.encode(content);
        let structure = format!(
            "((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 5 1 NIL NIL NIL NIL)\
             (\"IMAGE\" \"PNG\" (\"NAME\" \"a.png\") NIL NIL \"BASE64\" {} NIL \
             (\"ATTACHMENT\" (\"FILENAME\" \"a.png\")) NIL NIL) \"MIXED\" NIL NIL NIL NIL)",
            content.len()
        );
        let sections = [("1", b"Words".to_vec()), ("2", content.into_bytes())];
        inbox.mails.last_mut().unwrap().parts = Some(Parts {
            structure,
            sections: BTreeMap::from(sections.map(|(name, bytes)| (name.to_owned(), bytes))),
        });
        (uid, inbox.validity)
    });
    let credentials = AnyCredentials::new(Passwords::new(&[PASSWORD]));
    let mailbox = ImapMailbox::new(fake.client_with(credentials).await, Capabilities::IMAP);
    let folder: ServerId = "f-1".parse().unwrap();
    let path = format!("m2f:{}", MailboxName::new("INBOX").unwrap().address());
    mailbox.paths().renew(HashMap::from([(folder, path)]));
    let origin = Origin {
        account,
        message: format!("f-1.{validity}.{uid}").parse().unwrap(),
        attachment: "2".parse().unwrap(),
    };
    (fake, mailbox.into(), origin)
}

/// A draft at Microsoft with a file that only `origin` has. The hub is ended first: one that is slow to begin would find the draft in
/// the store and save it, too, and then there would be two at the server.
async fn draft_with(bench: &mut Bench, origin: Origin) -> (DraftId, DraftFile) {
    bench.kill().await;
    let draft = bench
        .store
        .add_draft(NewDraft {
            account: bench.account(),
            key: server_draft::new_key(),
            fields: "{}".to_owned(),
            body: "<p>See this</p>".to_owned(),
            server: None,
        })
        .await
        .unwrap();
    let file = NewDraftFile {
        name: my_mail_model::SafeFileName::new("a.png"),
        media_type: "image/png".to_owned(),
        size: PNG.len() as u64,
        content_id: None,
        sealed_for: None,
        copy: None,
        server_id: None,
        origin: Some(origin),
        hidden: None,
    };
    bench.store.add_draft_file(draft, file).await.unwrap();
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    (draft, row.files[0].clone())
}

fn courier(
    bench: &Bench,
    draft: DraftId,
    sources: BTreeMap<AccountId, Client<Tokens>>,
) -> Courier<Tokens> {
    Courier::ServerDraft(server_draft::Courier {
        store: bench.store.clone(),
        client: bench.graph_client(),
        sources: Sources {
            store: bench.store.clone(),
            clients: sources,
            closer: None,
        },
        draft,
        account: bench.account(),
        patience: Duration::from_millis(100),
        look_holds: my_mail_graph::CHECK_HOLDS,
        save_gate: std::sync::Arc::default(),
    })
}

/// Saves the draft, then brings its file there.
async fn bring(
    bench: &Bench,
    (draft, file): (DraftId, DraftFile),
    sources: &BTreeMap<AccountId, Client<Tokens>>,
) -> Result<(), Trouble> {
    let row = async || bench.store.draft(draft).await.unwrap().unwrap();
    let saved = courier(bench, draft, sources.clone()).run(Errand::Text(Leave::ALL), row().await);
    assert!(matches!(saved.await, End::Text(Ok(TextEnd::Saved))));
    let courier = courier(bench, draft, sources.clone());
    let end = courier.file(row().await, file, None, |_| {}, std::future::pending());
    match end.await {
        End::File { result, .. } => result,
        _ => panic!("another end than that of a file"),
    }
}

#[tokio::test]
async fn a_file_from_a_mail_server_goes_along_from_microsoft() {
    let mut bench = Bench::new().await;
    let other = bench.second_account().await;
    let (_fake, client, origin) = message_with(other, PNG).await;
    let file = draft_with(&mut bench, origin).await;
    let sources = BTreeMap::from([(other, client)]);
    bring(&bench, file, &sources).await.unwrap();
    let drafts = bench.graph.drafts();
    let [draft] = drafts.as_slice() else {
        panic!("one draft, not {drafts:?}");
    };
    assert_eq!(draft.files.len(), 1);
    assert_eq!(draft.files[0].bytes, PNG);
}

/// What the user hears: attach it again.
#[tokio::test]
async fn a_file_whose_message_is_gone_there_is_gone() {
    let mut bench = Bench::new().await;
    let other = bench.second_account().await;
    let (fake, client, origin) = message_with(other, PNG).await;
    fake.inbox(|inbox| inbox.mails.clear());
    let file = draft_with(&mut bench, origin).await;
    let sources = BTreeMap::from([(other, client)]);
    let end = bring(&bench, file, &sources).await;
    assert!(
        matches!(end, Err(Trouble::File(FileFault::Gone))),
        "{end:?}"
    );
    assert!(bench.graph.drafts()[0].files.is_empty());
}

#[tokio::test]
async fn a_picture_from_a_mail_server_is_shown() {
    let bench = Bench::new().await;
    let other = bench.second_account().await;
    let (fake, client, origin) = message_with(other, PNG).await;
    let picture = |client| {
        let at = PictureAt::Server(origin.clone());
        open::picture(bench.store.clone(), client, None, at)
    };
    assert!(picture(Some(client.clone())).await.is_some());
    // Its account is away.
    assert!(picture(None::<Client<Tokens>>).await.is_none());
    fake.inbox(|inbox| inbox.mails.clear());
    assert!(picture(Some(client)).await.is_none());
}
