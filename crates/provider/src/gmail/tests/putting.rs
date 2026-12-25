//! Old mail from an import.

use std::io::Cursor;

use my_mail_model::{FolderName, InternetId, Timestamp};
use sha2::{Digest as _, Sha256};

use super::*;
use crate::putting::{
    FolderMade, Found, Look, OldMessage, Permission, PutEnd, PutFolder, PutLoss, PutRefusal,
    Putting, Removed, Sha,
};

/// 15 June 2009, 08:30:00 UTC.
const LONG_AGO: Timestamp = Timestamp::from_unix_millis(1_245_054_600_000);

struct Old {
    raw: Vec<u8>,
    name: InternetId,
    sha: Sha,
    labels: Vec<CategoryName>,
    read: bool,
    came_in: Option<Timestamp>,
}

impl Old {
    fn of(raw: String, name: &str) -> Self {
        Self {
            sha: Sha256::digest(&raw).into(),
            name: InternetId::new(name).unwrap(),
            labels: Vec::new(),
            read: true,
            came_in: None,
            raw: raw.into_bytes(),
        }
    }

    fn new(id: &str) -> Self {
        let raw = format!(
            "Date: Mon, 15 Jun 2009 10:30:00 +0200\r\nMessage-ID: <{id}>\r\nSubject: Old\r\n\
             From: Bo <bo@example.com>\r\n\r\nHello\r\n"
        );
        Self::of(raw, id)
    }

    fn message(&self) -> OldMessage<'_> {
        OldMessage {
            internet_id: &self.name,
            date: LONG_AGO,
            size: self.raw.len() as u64,
            sha256: &self.sha,
            read: self.read,
            flagged: !self.labels.is_empty(),
            answered: false,
            labels: &self.labels,
            came_in: self.came_in,
        }
    }

    async fn put(&self, putting: &Putting, to: &PutFolder) -> Result<PutEnd, ProviderError> {
        let mut file = Cursor::new(self.raw.clone());
        putting.put(to, self.message(), &mut file).await
    }

    async fn id(&self, putting: &Putting, to: &PutFolder) -> ServerId {
        match self.put(putting, to).await.unwrap() {
            PutEnd::Put(Some(id)) => id,
            other => panic!("{other:?}"),
        }
    }

    async fn find(&self, putting: &Putting, to: &PutFolder) -> Found {
        putting.find(to, self.message(), &[]).await.unwrap()
    }
}

fn folder(id: &str) -> PutFolder {
    PutFolder {
        server_id: id.parse().unwrap(),
        path: None,
    }
}

fn import(gmail: &FakeGmail) -> (Putting, PutFolder) {
    let label = gmail.add_label("Old mail");
    (Putting::gmail(&mailbox(gmail)), folder(label.as_str()))
}

fn labels(gmail: &FakeGmail, id: &ServerId) -> Vec<String> {
    let id = MessageId::new(id.as_str()).unwrap();
    gmail.message(&id).unwrap().labels.into_iter().collect()
}

#[tokio::test]
async fn an_old_message_comes_with_its_date_and_its_labels() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let mut old = Old::new("a@example.com");
    // The labels were read before this one was made.
    old.id(&putting, &folder).await;
    let trip = gmail.add_label("Trip");
    old.labels = vec![category("Trip")];
    old.read = false;
    let id = old.id(&putting, &folder).await;
    let label = folder.server_id.as_str().to_owned();
    assert_eq!(
        labels(&gmail, &id),
        [
            label,
            trip.as_str().to_owned(),
            "STARRED".to_owned(),
            "UNREAD".to_owned()
        ]
    );
    let looks = putting.look(&folder, &[(id.clone(), old.message())]).await;
    assert_eq!(looks.unwrap(), [Look::There(Vec::new())]);
    // Nothing looks at it as if it had just arrived, and nothing is sent.
    assert_eq!(count(&gmail, "messages/import"), 0);
    assert_eq!(count(&gmail, "send"), 0);

    // A label that is not there is left out, and seen.
    old.labels.push(category("Nowhere"));
    let id = old.id(&putting, &folder).await;
    let looks = putting.look(&folder, &[(id, old.message())]).await.unwrap();
    let nowhere = PutLoss::Labels(vec![category("Nowhere")]);
    assert_eq!(looks, [Look::There(vec![nowhere])]);
}

#[tokio::test]
async fn a_message_is_looked_at_as_it_is_now() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let mut other_date = Old::new("a@example.com");
    let raw = String::from_utf8(other_date.raw.clone()).unwrap();
    other_date = Old::of(raw.replace("2009", "2010"), "a@example.com");
    let old = Old::new("b@example.com");
    let mut put = vec![(other_date.id(&putting, &folder).await, other_date.message())];
    for _ in 0..3 {
        put.push((old.id(&putting, &folder).await, old.message()));
    }
    let id = |at: usize| MessageId::new(put[at].0.as_str()).unwrap();
    gmail.relabel(&id(1), &["UNREAD"], &[]);
    gmail.relabel(&id(2), &["TRASH"], &[]);
    gmail.delete(&id(3));
    let looks = putting.look(&folder, &put).await.unwrap();
    let year = Timestamp::from_unix_millis(LONG_AGO.unix_millis() + 365 * 86_400_000);
    assert_eq!(
        looks,
        [
            Look::There(vec![PutLoss::Date(Some(year))]),
            Look::There(vec![PutLoss::Read]),
            Look::Gone,
            Look::Gone,
        ]
    );
    // One Gmail fails at does not keep the others from being told.
    let one = format!("messages/{}", put[0].0.as_str());
    gmail.fail(&one, 2, Fault::status(400, "failedPrecondition"));
    let looks = putting.look(&folder, &put).await.unwrap();
    assert_eq!(looks[0], Look::CannotTell);
    assert_eq!(looks[1], Look::There(vec![PutLoss::Read]));
}

#[tokio::test]
async fn after_a_lost_answer_a_message_is_found_by_its_bytes() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    // Signs that mean something to a search are not given to it.
    for name in ["a@example.com", "{a\"b}@example.com"] {
        let old = Old::new(name);
        // That nothing is found is no proof.
        assert_eq!(old.find(&putting, &folder).await, Found::NotYet);
        let id = old.id(&putting, &folder).await;
        assert_eq!(
            old.find(&putting, &folder).await,
            Found::There(vec![id.clone()])
        );
        let found = putting.find(&folder, old.message(), &[id]).await.unwrap();
        assert_eq!(found, Found::NotYet);
    }

    // A header has such letters in more than one way, so the search is for the day.
    let old = Old::new("gr\u{fc}n@example.com");
    let id = old.id(&putting, &folder).await;
    gmail.take_asked();
    assert_eq!(old.find(&putting, &folder).await, Found::There(vec![id]));
    assert_eq!(count(&gmail, "rfc822msgid"), 0);

    // A stranger's twin, and the user's own copy in another place.
    let old = Old::new("c@example.com");
    let raw = String::from_utf8(old.raw.clone()).unwrap();
    let twin = raw.replace("Hello", "Pay  ");
    gmail.deliver(twin.as_bytes(), &[folder.server_id.as_str()]);
    gmail.deliver(raw.as_bytes(), &["INBOX"]);
    assert_eq!(old.find(&putting, &folder).await, Found::Unsure);
    let id = old.id(&putting, &folder).await;
    assert_eq!(old.find(&putting, &folder).await, Found::There(vec![id]));
}

#[tokio::test]
async fn an_answer_that_is_lost_leaves_it_open() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let old = Old::new("a@example.com");
    // Every answer from then on: the session cannot be asked either.
    gmail.fail("PUT upload/gmail/v1/sessions", 9, Fault::LostAnswer);
    let error = old.put(&putting, &folder).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert!(matches!(old.find(&putting, &folder).await, Found::There(_)));

    // An answer that says nothing of what came of it.
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        1,
        Fault::Body("{}".to_owned()),
    );
    let error = old.put(&putting, &folder).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
}

#[tokio::test]
async fn a_refusal_is_about_the_message_or_about_all() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let old = Old::new("a@example.com");
    let no = || Fault::status(400, "invalidArgument");
    gmail.fail("POST upload/", 1, no());
    let end = old.put(&putting, &folder).await.unwrap();
    assert!(matches!(
        end,
        PutEnd::Refused(PutRefusal::NotTaken, Some(_))
    ));
    gmail.fail("POST upload/", 1, Fault::status(413, "uploadTooLarge"));
    let end = old.put(&putting, &folder).await.unwrap();
    assert!(matches!(
        end,
        PutEnd::Refused(PutRefusal::TooLarge, Some(_))
    ));
    // The label is gone, and Gmail says no more than that the request is wrong.
    let nowhere = self::folder("Label_999999");
    gmail.fail("POST upload/", 1, no());
    let error = old.put(&putting, &nowhere).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    // Everything in there is a draft.
    let drafts = self::folder("DRAFT");
    let error = old.put(&putting, &drafts).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(gmail.messages().is_empty());

    assert_eq!(putting.permission().await.unwrap(), Permission::Granted);
    gmail.fail("profile", 1, Fault::status(403, "domainPolicy"));
    let said = putting.permission().await.unwrap();
    assert!(matches!(said, Permission::Refused(_)));
    gmail.fail("profile", 1, Fault::status(403, "insufficientPermissions"));
    assert_eq!(putting.permission().await.unwrap(), Permission::Missing);
}

#[tokio::test]
async fn folders_are_labels_with_the_whole_name() {
    let gmail = FakeGmail::start().await;
    let (putting, top) = import(&gmail);
    let name = FolderName::new;
    let made = putting.make_folder(Some(&top), &name("Plans")).await;
    let FolderMade::Made(plans) = made.unwrap() else {
        panic!("it is new");
    };
    assert_eq!(plans.path.as_deref(), Some("Old mail/Plans"));
    let again = putting.make_folder(Some(&top), &name("Plans")).await;
    assert_eq!(again.unwrap(), FolderMade::WasThere(plans.clone()));
    let found = putting.find_folder(Some(&top), &name("plans")).await;
    assert_eq!(found.unwrap(), Some(plans.clone()));
    let found = putting.find_folder(None, &name("Plans")).await;
    assert_eq!(found.unwrap(), None);
    let inbox = putting.find_folder(None, &name("Inbox")).await.unwrap();
    let inbox = inbox.unwrap();
    assert_eq!(inbox.server_id.as_str(), "INBOX");
    // Gmail's own have none in them.
    let refused = putting.make_folder(Some(&inbox), &name("Plans")).await;
    assert_eq!(refused.unwrap(), FolderMade::Refused(None));

    let old = Old::new("a@example.com");
    let id = old.id(&putting, &plans).await;
    assert_eq!(putting.count(&plans).await.unwrap(), 1);
    assert!(!putting.remove_folder_if_empty(&plans).await.unwrap());
    assert!(!putting.remove_folder_if_empty(&top).await.unwrap());
    assert!(!putting.remove_folder_if_empty(&inbox).await.unwrap());
    let removed = putting.remove(&plans, &[(id, old.message())], None).await;
    assert_eq!(removed.unwrap(), [Removed::Gone]);
    assert!(putting.remove_folder_if_empty(&plans).await.unwrap());
    assert!(putting.remove_folder_if_empty(&plans).await.unwrap());
    let error = putting.count(&plans).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(putting.remove_folder_if_empty(&top).await.unwrap());
}

#[tokio::test]
async fn only_what_is_still_in_the_folder_is_removed() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let old = Old::new("a@example.com");
    let mut put = Vec::new();
    for _ in 0..4 {
        put.push((old.id(&putting, &folder).await, old.message()));
    }
    let id = |at: usize| MessageId::new(put[at].0.as_str()).unwrap();
    // Moved by the user, gone, and in the bin.
    gmail.relabel(&id(1), &["INBOX"], &[folder.server_id.as_str()]);
    gmail.delete(&id(2));
    gmail.relabel(&id(3), &["TRASH"], &[]);
    let own = gmail.deliver(&old.raw, &[folder.server_id.as_str()]);
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(
        removed,
        [Removed::Gone, Removed::Moved, Removed::Gone, Removed::Gone]
    );
    assert!(labels(&gmail, &put[0].0).contains(&"TRASH".to_owned()));
    assert_eq!(labels(&gmail, &put[1].0), ["INBOX"]);
    assert_eq!(labels(&gmail, &server(&own)), [folder.server_id.as_str()]);
    assert_eq!(putting.count(&folder).await.unwrap(), 1);
}

#[tokio::test]
async fn what_is_in_a_folder_is_listed_with_names_and_dates() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let mut names = Vec::new();
    for at in 0..5 {
        let old = Old::new(&format!("m{at}@example.com"));
        old.id(&putting, &folder).await;
        names.push(old.name);
    }
    gmail.deliver(&Old::new("other@example.com").raw, &["INBOX"]);
    gmail.page_size(2);
    let (mut all, mut after) = (Vec::new(), None);
    loop {
        let page = putting.list(&folder, after.as_deref()).await.unwrap();
        all.extend(page.messages);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    let mut listed: Vec<InternetId> = all
        .iter()
        .filter_map(|one| one.internet_id.clone())
        .collect();
    listed.sort();
    assert_eq!(listed, names);
    assert!(all.iter().all(|one| one.date == LONG_AGO));
}

#[tokio::test]
async fn a_whole_message_comes_out_as_it_is() {
    let gmail = FakeGmail::start().await;
    let old = Old::new("a@example.com");
    let id = gmail.deliver(&old.raw, &["INBOX"]);
    let client: crate::Client<crate::putting::tests::NoTokens> =
        crate::Client::Gmail(mailbox(&gmail));
    let mut file = Vec::new();
    let source = client
        .source(&server(&id), &mut file, 10_000)
        .await
        .unwrap();
    assert_eq!(file, old.raw);
    assert_eq!((source.size, source.sha256), (file.len() as u64, old.sha));
    assert!(client.source(&server(&id), &mut file, 10).await.is_err());
}

#[tokio::test]
async fn a_bin_that_refuses_is_no_success() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let old = Old::new("a@example.com");
    let put = [
        (old.id(&putting, &folder).await, old.message()),
        (old.id(&putting, &folder).await, old.message()),
    ];
    gmail.fail("/trash", 1, Fault::status(403, "forbidden"));
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Failed, Removed::Gone]);
    assert_eq!(putting.count(&folder).await.unwrap(), 1);
}

#[tokio::test]
async fn among_too_many_of_one_name_nobody_looks() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let old = Old::new("a@example.com");
    let label = folder.server_id.as_str();
    let twin = String::from_utf8(old.raw.clone()).unwrap();
    let twin = twin.replace("Hello", "Mine!").into_bytes();
    for _ in 0..19 {
        gmail.deliver(&twin, &[label]);
    }
    let ours = old.id(&putting, &folder).await;
    let found = old.find(&putting, &folder).await;
    assert_eq!(found, Found::There(vec![ours]));
    gmail.deliver(&twin, &[label]);
    assert_eq!(old.find(&putting, &folder).await, Found::Unsure);
}

#[tokio::test]
async fn an_import_leaves_the_users_part_of_the_budget() {
    let gmail = FakeGmail::start().await;
    let label = gmail.add_label("Old mail");
    let config = GmailConfig::default()
        .with_endpoint(gmail.endpoint())
        // All of it is the user's.
        .with_budget(QuotaBudget::new(1_000, 1_000));
    let client = GmailClient::new(config, AnyTokens::new(gmail.tokens())).unwrap();
    let mailbox = GmailMailbox::new(client);
    let putting = Putting::gmail(&mailbox);
    let folder = folder(label.as_str());
    let wait = Duration::from_millis(300);
    let import = tokio::time::timeout(wait, putting.count(&folder)).await;
    assert!(import.is_err(), "it waits");
    assert_eq!(count(&gmail, "messages"), 0);
    mailbox.client.labels().await.unwrap();
}

/// The user has the very same message, and Gmail makes one of the two: its answer names the user's own.
#[tokio::test]
async fn an_id_of_a_message_that_was_there_is_not_the_imports() {
    for at in ["INBOX", "TRASH", "SPAM"] {
        let gmail = FakeGmail::start().await;
        let (putting, folder) = import(&gmail);
        gmail.puts_together(true);
        let old = Old::new("a@example.com");
        let own = gmail.deliver(&old.raw, &[at]);
        assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
        assert_eq!(gmail.messages().len(), 1);
        assert!(labels(&gmail, &server(&own)).contains(&folder.server_id.as_str().to_owned()));
        // A message nobody had is the import's, also while others come in.
        let new = Old::new("b@example.com");
        assert_eq!(
            new.id(&putting, &folder).await,
            server(&gmail.messages()[1].id)
        );
    }
}

#[tokio::test]
async fn what_the_history_does_not_say_is_only_there() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let silent = Fault::Body(r#"{"historyId":"99999"}"#.to_owned());
    // It is behind for a moment, and then for longer.
    let old = Old::new("a@example.com");
    gmail.fail("GET history", 1, silent.clone());
    old.id(&putting, &folder).await;
    gmail.fail("GET history", 2, silent);
    assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
    gmail.fail("GET history", 1, Fault::status(404, "notFound"));
    assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
    assert_eq!(gmail.messages().len(), 3);
    // Nothing is put in when the account can't be asked before.
    gmail.fail(
        "GET profile",
        1,
        Fault::status(403, "insufficientPermissions"),
    );
    old.put(&putting, &folder).await.unwrap_err();
    assert_eq!(gmail.messages().len(), 3);
}

/// The user did something with a message since it came in: it is theirs.
#[tokio::test]
async fn what_the_user_did_something_with_stays() {
    let gmail = FakeGmail::start().await;
    let (putting, folder) = import(&gmail);
    let travel = gmail.add_label("Travel");
    let came_in = Some(Timestamp::from_unix_millis(1_700_000_000_000));
    let olds: Vec<Old> = (0..8)
        .map(|at| Old {
            came_in,
            ..Old::new(&format!("m{at}@example.com"))
        })
        .collect();
    let mut put = Vec::new();
    for old in &olds {
        put.push((old.id(&putting, &folder).await, old.message()));
    }
    let id = |at: usize| MessageId::new(put[at].0.as_str()).unwrap();
    gmail.relabel(&id(0), &["STARRED"], &[]);
    gmail.relabel(&id(1), &["INBOX"], &[]);
    gmail.relabel(&id(2), &[travel.as_str()], &[]);
    // An answer sent now, and one from long before the import.
    gmail.deliver_answer(&id(3), &Old::new("answer@example.com").raw, &["SENT"]);
    let old_answer = gmail.deliver_answer(&id(4), &Old::new("before@example.com").raw, &["SENT"]);
    gmail.date(&old_answer, LONG_AGO);
    // Somebody else's answer, and what Gmail does by itself.
    gmail.deliver_answer(&id(5), &Old::new("theirs@example.com").raw, &["INBOX"]);
    gmail.relabel(&id(6), &["IMPORTANT", "SENT"], &[]);
    gmail.relabel(&id(7), &["UNREAD"], &[]);
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    let theirs = [Removed::Changed; 4];
    assert_eq!(removed[..4], theirs);
    assert_eq!(removed[4..], [Removed::Gone; 4]);
    for (id, _) in &put[..4] {
        assert!(!labels(&gmail, id).contains(&"TRASH".to_owned()), "{id:?}");
    }

    // What it was given is no doing of the user's.
    let given = Old {
        labels: vec![category("Travel")],
        ..Old::new("given@example.com")
    };
    let put = [(given.id(&putting, &folder).await, given.message())];
    assert!(labels(&gmail, &put[0].0).contains(&"STARRED".to_owned()));
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Gone]);
}
