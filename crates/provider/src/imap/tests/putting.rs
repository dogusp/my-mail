//! Old mail from an import: there once, with its date and its marks, and taken out again without touching anybody else's.

use std::io::Cursor;

use my_mail_model::{CategoryName, FolderName, InternetId, Timestamp};
use sha2::{Digest as _, Sha256};

use super::common::{ALL_MAIL, BARE, EVERYTHING, PLAIN, State, Trick, mail};
use super::*;
use crate::error::ErrorKind;
use crate::imap::ids::message_id;
use crate::putting::{
    FolderMade, Found, Look, OldMessage, Permission, PutEnd, PutFolder, PutLoss, PutRefusal,
    Putting, Removed, Sha,
};

/// 15 June 2009, 08:30:00 UTC.
const LONG_AGO: Timestamp = Timestamp::from_unix_millis(1_245_054_600_000);
const AS_SENT: &str = "15-Jun-2009 08:30:00 +0000";

/// A message of an import.
struct Old {
    raw: Vec<u8>,
    name: InternetId,
    sha: Sha,
    labels: Vec<CategoryName>,
    flagged: bool,
    came_in: Option<Timestamp>,
}

impl Old {
    fn of(raw: Vec<u8>, name: &str) -> Self {
        Self {
            sha: Sha256::digest(&raw).into(),
            name: InternetId::new(name).unwrap(),
            labels: Vec::new(),
            flagged: false,
            came_in: None,
            raw,
        }
    }

    fn new(id: u32) -> Self {
        Self::of(mail(id), &format!("m{id}@example.org"))
    }

    fn marked(id: u32, labels: &[&str]) -> Self {
        let labels = labels.iter().map(|name| CategoryName::new(name).unwrap());
        Self {
            labels: labels.collect(),
            flagged: true,
            ..Self::new(id)
        }
    }

    fn message(&self) -> OldMessage<'_> {
        OldMessage {
            internet_id: &self.name,
            date: LONG_AGO,
            size: self.raw.len() as u64,
            sha256: &self.sha,
            read: true,
            flagged: self.flagged,
            answered: self.flagged,
            labels: &self.labels,
            came_in: self.came_in,
        }
    }

    async fn put(&self, putting: &Putting, to: &PutFolder) -> Result<PutEnd, ProviderError> {
        let mut file = Cursor::new(self.raw.clone());
        putting.put(to, self.message(), &mut file).await
    }

    /// Puts it in and says where the server says it is.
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

/// An import into the archive, which the store knows.
async fn import(fake: &Fake) -> (Putting, PutFolder) {
    let (mailbox, holder, _) = ready(fake).await;
    if mailbox.is_labelled() {
        // There a folder of the user's is a label, which the list of folders doesn't have.
        let putting = Putting::imap(mailbox);
        let name = my_mail_model::FolderName::new("Archive");
        let folder = putting.find_folder(None, &name).await.unwrap();
        return (putting, folder.unwrap());
    }
    let folder = PutFolder {
        server_id: holder.token("Archive"),
        path: None,
    };
    (Putting::imap(mailbox), folder)
}

fn mails(fake: &Fake) -> Vec<super::common::Mail> {
    fake.folder("Archive", |folder| folder.mails.clone())
}

fn stranger(fake: &Fake, raw: &[u8], received: &str) -> u32 {
    fake.folder("Archive", |folder| {
        let uid = folder.add(raw);
        folder.mails.last_mut().unwrap().received = received.to_owned();
        uid
    })
}

fn made(made: FolderMade) -> PutFolder {
    match made {
        FolderMade::Made(folder) => folder,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_message_comes_with_its_date_and_its_marks() {
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = Old::marked(1, &["Travel"]);
    let id = old.id(&putting, &folder).await;
    let there = mails(&fake);
    assert_eq!(there.len(), 1);
    assert_eq!(there[0].raw, old.raw);
    assert_eq!(there[0].received, AS_SENT);
    let flags: Vec<&str> = there[0].flags.iter().map(String::as_str).collect();
    assert_eq!(flags, ["Travel", "\\Answered", "\\Flagged", "\\Seen"]);
    let looks = putting.look(&folder, &[(id, old.message())]).await.unwrap();
    assert_eq!(looks, [Look::There(Vec::new())]);
    assert_eq!(putting.count(&folder).await.unwrap(), 1);
}

#[tokio::test(start_paused = true)]
async fn what_a_server_did_not_keep_is_seen_in_the_look() {
    let fake = Fake::new(EVERYTHING);
    // The folder takes no words of ours. A keyword it does not keep would have the message refused.
    fake.trick("EXAMINE", Trick::Swap(" \\*)", ")"));
    fake.trick("SELECT", Trick::Swap(" \\*)", ")"));
    let (putting, folder) = import(&fake).await;
    let old = Old::marked(1, &["Travel"]);
    let id = old.id(&putting, &folder).await;
    fake.folder("Archive", |folder| {
        let mail = &mut folder.mails[0];
        mail.received = super::common::RECEIVED.to_owned();
        mail.flags.remove("\\Seen");
        mail.flags.remove("\\Flagged");
        assert!(!mail.flags.contains("Travel"));
    });
    let other = Old::new(2);
    let gone = other.id(&putting, &folder).await;
    fake.folder("Archive", |folder| folder.remove(2));
    let looks = putting
        .look(
            &folder,
            &[
                (id.clone(), old.message()),
                (gone, other.message()),
                // Another message lies where this one was said to be.
                (id, other.message()),
                ("nothing".parse().unwrap(), other.message()),
            ],
        )
        .await
        .unwrap();
    let today = Timestamp::from_unix_millis(1_772_359_200_000);
    assert_eq!(
        looks,
        [
            Look::There(vec![
                PutLoss::Date(Some(today)),
                PutLoss::Read,
                PutLoss::Flag,
                PutLoss::Labels(old.labels.clone()),
            ]),
            Look::Gone,
            Look::CannotTell,
            Look::CannotTell,
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn after_a_cut_a_message_is_found_or_certainly_not_there() {
    for capabilities in [EVERYTHING, PLAIN, BARE] {
        for (trick, is_there) in [(Trick::DoAndCut, true), (Trick::Cut, false)] {
            let fake = Fake::new(capabilities);
            let (putting, folder) = import(&fake).await;
            let old = Old::new(1);
            fake.trick("APPEND", trick);
            let error = old.put(&putting, &folder).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{capabilities}");
            assert_eq!(mails(&fake).len(), usize::from(is_there));
            match old.find(&putting, &folder).await {
                Found::There(ids) => {
                    assert!(is_there);
                    assert_eq!(ids.len(), 1);
                    let looked = [(ids[0].clone(), old.message())];
                    let looks = putting.look(&folder, &looked).await.unwrap();
                    assert_eq!(looks, [Look::There(Vec::new())]);
                }
                Found::Nothing => assert!(!is_there),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_that_does_not_say_where_is_asked() {
    let fake = Fake::new(BARE);
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
    // Its search does not know it yet.
    let hidden = [("Archive".to_owned(), [1].into())];
    fake.state().not_searchable = hidden.into();
    assert!(matches!(old.find(&putting, &folder).await, Found::There(ids) if ids.len() == 1));
}

#[tokio::test(start_paused = true)]
async fn a_strangers_twin_is_never_taken_for_ours() {
    let old = Old::new(1);
    let mut longer = old.raw.clone();
    longer.extend_from_slice(b"Pay here\r\n");
    let same_size = String::from_utf8(old.raw.clone())
        .unwrap()
        .replace("Hello", "Pay  ")
        .into_bytes();
    for (raw, received) in [(&longer, AS_SENT), (&same_size, super::common::RECEIVED)] {
        let fake = Fake::new(EVERYTHING);
        let (putting, folder) = import(&fake).await;
        let twin = stranger(&fake, raw, received);
        assert_eq!(old.find(&putting, &folder).await, Found::Unsure);
        // Beside ours it is told apart by its bytes, wherever it lies.
        let ours = old.id(&putting, &folder).await;
        stranger(&fake, raw, received);
        assert_eq!(
            old.find(&putting, &folder).await,
            Found::There(vec![ours.clone()])
        );
        // One that was told before is no candidate; nothing else is said to be ours for that.
        let known = [ours];
        let found = putting.find(&folder, old.message(), &known).await.unwrap();
        assert_eq!(found, Found::Unsure);
        assert_eq!(fake.count("EXPUNGE"), 0);
        assert!(mails(&fake).iter().any(|mail| mail.uid == twin));
    }

    // The very same date and size, and ours is not there: it is not called ours for that.
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    stranger(&fake, &same_size, AS_SENT);
    fake.trick("APPEND", Trick::Cut);
    old.put(&putting, &folder).await.unwrap_err();
    assert_eq!(old.find(&putting, &folder).await, Found::Unsure);

    // The very same date and size, and both are there: only the bytes tell.
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    stranger(&fake, &same_size, AS_SENT);
    let ours = old.id(&putting, &folder).await;
    assert_eq!(old.find(&putting, &folder).await, Found::There(vec![ours]));
}

#[tokio::test(start_paused = true)]
async fn a_message_the_server_changed_is_unsure_and_never_put_in_twice() {
    let fake = Fake::new(BARE);
    fake.state().adds = b"X-Server: seen\r\n".to_vec();
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
    assert_eq!(old.find(&putting, &folder).await, Found::Unsure);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_is_about_the_message_or_about_all() {
    let of_it = [
        ("{tag} NO [TOOBIG] too big\r\n", PutRefusal::TooLarge),
        ("{tag} NO not this one\r\n", PutRefusal::NotTaken),
        ("{tag} NO [SERVERBUG] oh\r\n", PutRefusal::Failing),
    ];
    for (answer, why) in of_it {
        let fake = Fake::new(PLAIN);
        let (putting, folder) = import(&fake).await;
        fake.trick("APPEND", Trick::Say(answer.to_owned()));
        let end = Old::new(1).put(&putting, &folder).await.unwrap();
        assert!(
            matches!(&end, PutEnd::Refused(is, Some(_)) if *is == why),
            "{end:?}"
        );
    }
    let of_all = [
        ("{tag} NO [OVERQUOTA] full\r\n", ErrorKind::QuotaExceeded),
        (
            "{tag} NO [TRYCREATE] no such folder\r\n",
            ErrorKind::NotFound,
        ),
    ];
    for (answer, kind) in of_all {
        let fake = Fake::new(PLAIN);
        let (putting, folder) = import(&fake).await;
        fake.trick("APPEND", Trick::Say(answer.to_owned()));
        let error = Old::new(1).put(&putting, &folder).await.unwrap_err();
        assert_eq!(error.kind(), kind);
    }

    // What IMAP cannot carry, or the server said it does not take, is not sent as a whole.
    let fake = Fake::new("IMAP4rev1 UIDPLUS APPENDLIMIT=2000");
    let (putting, folder) = import(&fake).await;
    let facts = putting.facts(Some(&folder)).await.unwrap();
    assert_eq!(facts.largest, Some(2000));
    let mut zero = mail(1);
    zero.extend_from_slice(b"\0\r\n");
    let mut long = mail(1);
    long.extend_from_slice(&[b'x'; 2000]);
    for (raw, why) in [(zero, PutRefusal::NotTaken), (long, PutRefusal::TooLarge)] {
        let old = Old::of(raw, "m1@example.org");
        let end = old.put(&putting, &folder).await.unwrap();
        assert!(
            matches!(&end, PutEnd::Refused(is, _) if *is == why),
            "{end:?}"
        );
        assert!(mails(&fake).is_empty());
    }
    // And the next one goes on.
    Old::new(1).id(&putting, &folder).await;

    fake.folder("Archive", |folder| folder.read_only = true);
    let (putting, folder) = import(&fake).await;
    assert!(Old::new(2).put(&putting, &folder).await.is_err());
    assert_eq!(mails(&fake).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_file_is_read_from_its_start_every_time() {
    let fake = Fake::new(PLAIN);
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    let mut file = Cursor::new(old.raw.clone());
    file.set_position(17);
    putting
        .put(&folder, old.message(), &mut file)
        .await
        .unwrap();
    putting
        .put(&folder, old.message(), &mut file)
        .await
        .unwrap();
    assert!(mails(&fake).iter().all(|mail| mail.raw == old.raw));
    // Two of them, the same in every byte, one of them known.
    let found = old.find(&putting, &folder).await;
    let Found::There(ids) = found else {
        panic!("{found:?}");
    };
    assert_eq!(ids.len(), 2);
    let found = putting
        .find(&folder, old.message(), &ids[..1])
        .await
        .unwrap();
    assert_eq!(found, Found::There(vec![ids[1].clone()]));
}

#[tokio::test(start_paused = true)]
async fn folders_are_made_found_again_and_removed_when_they_are_empty() {
    let fake = Fake::new(EVERYTHING);
    let (putting, _) = import(&fake).await;
    let name = FolderName::new;
    let top = made(putting.make_folder(None, &name("Old mail")).await.unwrap());
    let below = putting.make_folder(Some(&top), &name("Plans")).await;
    let below = made(below.unwrap());
    assert!(fake.state().folders.contains_key("Old mail/Plans"));
    let path = below.path.as_deref();
    assert!(path.is_some_and(|path| path.ends_with("Old mail/Plans")));
    assert!(!format!("{below:?}").contains("Plans"));

    // The same under another name of the store's is no other folder.
    let again = putting.make_folder(None, &name("Old mail")).await.unwrap();
    assert!(matches!(&again, FolderMade::WasThere(folder) if folder.path == top.path));

    // A new start: the store has not seen them yet, and only the import knows where they are.
    let putting = Putting::imap(mailbox(&fake).await);
    let found = putting.find_folder(Some(&top), &name("Plans")).await;
    assert_eq!(found.unwrap().unwrap().path, below.path);
    let found = putting.find_folder(Some(&top), &name("Other")).await;
    assert_eq!(found.unwrap(), None);
    let inbox = putting.find_folder(None, &name("inbox")).await.unwrap();
    let path = inbox.unwrap().path;
    assert!(path.is_some_and(|path| path.ends_with("INBOX")));

    let old = Old::new(1);
    let id = old.id(&putting, &below).await;
    assert!(!putting.remove_folder_if_empty(&top).await.unwrap());
    assert!(!putting.remove_folder_if_empty(&below).await.unwrap());
    let removed = putting.remove(&below, &[(id, old.message())], None).await;
    assert_eq!(removed.unwrap(), [Removed::Gone]);
    assert!(putting.remove_folder_if_empty(&below).await.unwrap());
    assert!(putting.remove_folder_if_empty(&top).await.unwrap());
    assert!(!fake.state().folders.contains_key("Old mail"));
    // Gone already.
    assert!(putting.remove_folder_if_empty(&top).await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn only_what_the_import_put_there_is_removed() {
    let old = [Old::new(1), Old::new(2), Old::new(3)];
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let mut put = Vec::new();
    for old in &old {
        put.push((old.id(&putting, &folder).await, old.message()));
    }
    let own = stranger(&fake, &mail(1), AS_SENT);
    fake.folder("Archive", |folder| folder.remove(2));
    // The user marked one of theirs; that is no reason to remove it.
    fake.folder("Archive", |folder| folder.flag(own, "\\Deleted", true));
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Gone; 3]);
    let left = fake.folder("Archive", |folder| folder.uids());
    assert_eq!(left, [own]);

    // Numbered anew: nobody can say any more which are ours, though every byte is the same, so all of them stay.
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let mut put = Vec::new();
    for old in &old {
        put.push((old.id(&putting, &folder).await, old.message()));
    }
    fake.folder("Archive", |folder| {
        let mails = std::mem::take(&mut folder.mails);
        folder.validity += 1;
        folder.next = 1;
        for raw in [&mails[2].raw, &mails[1].raw, &mails[0].raw] {
            folder.add(raw);
            folder.mails.last_mut().unwrap().received = AS_SENT.to_owned();
        }
    });
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Left; 3]);
    assert_eq!(fake.folder("Archive", |folder| folder.uids()), [1, 2, 3]);
    assert_eq!(fake.count("EXPUNGE"), 0);
}

/// The message, with the same name, date and size, and other words.
fn twin_of(old: &Old) -> Vec<u8> {
    let text = String::from_utf8(old.raw.clone()).unwrap();
    text.replace("Hello", "Mine!").into_bytes()
}

fn renumber(fake: &Fake) {
    fake.folder("Archive", |folder| folder.validity += 1);
}

#[tokio::test(start_paused = true)]
async fn a_strangers_twin_is_never_removed() {
    let old = Old::new(1);
    // The user took ours away. What lies there has its name, date and size, by an old number or a new one.
    for is_renumbered in [true, false] {
        let fake = Fake::new(EVERYTHING);
        let (putting, folder) = import(&fake).await;
        let id = old.id(&putting, &folder).await;
        fake.folder("Archive", |folder| folder.mails[0].raw = twin_of(&old));
        if is_renumbered {
            renumber(&fake);
        }
        let put = [(id, old.message())];
        let removed = putting.remove(&folder, &put, None).await.unwrap();
        assert_eq!(removed, [Removed::Left]);
        assert_eq!(mails(&fake).len(), 1);
        assert_eq!(fake.count("EXPUNGE"), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_server_changed_is_never_removed() {
    for is_renumbered in [true, false] {
        let fake = Fake::new(EVERYTHING);
        fake.state().adds = b"X-Server: seen\r\n".to_vec();
        let (putting, folder) = import(&fake).await;
        let old = Old::new(1);
        let id = old.id(&putting, &folder).await;
        if is_renumbered {
            renumber(&fake);
        }
        let put = [(id, old.message())];
        let removed = putting.remove(&folder, &put, None).await.unwrap();
        assert_eq!(removed, [Removed::Left]);
        assert_eq!(mails(&fake).len(), 1);
    }
}

/// A connection that breaks while a message is read to compare it says nothing about the message: neither that it is another one, nor
/// that it is not there. Too many bytes do.
#[tokio::test(start_paused = true)]
async fn a_message_that_was_not_read_to_its_end_is_no_other_one() {
    // A look reads only one whose name is written in another way.
    let other = Old::of(foreign("Hello").raw, "gru\u{308}n@example.org");
    for (old, is_read) in [(Old::new(1), false), (other, true)] {
        for is_renumbered in [true, false] {
            let fake = Fake::new(EVERYTHING);
            let (putting, folder) = import(&fake).await;
            let id = old.id(&putting, &folder).await;
            let put = [(id, old.message())];
            let cut = || fake.trick("BODY.PEEK[]", Trick::Cut);
            cut();
            let found = putting.find(&folder, old.message(), &[]).await;
            let error = found.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Offline);
            if is_read {
                cut();
                putting.look(&folder, &put).await.unwrap_err();
            }
            if is_renumbered {
                renumber(&fake);
            }
            let expected = if is_renumbered {
                // It is not even read.
                Removed::Left
            } else {
                cut();
                putting.remove(&folder, &put, None).await.unwrap_err();
                assert_eq!(mails(&fake).len(), 1);
                Removed::Gone
            };
            let removed = putting.remove(&folder, &put, None).await.unwrap();
            assert_eq!(removed, [expected]);
        }
    }
    let fake = Fake::new(EVERYTHING);
    fake.state().adds = b"X-Server: seen, and a good deal more\r\n".repeat(4096);
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    let put = [(old.id(&putting, &folder).await, old.message())];
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Left]);
    assert_eq!(mails(&fake).len(), 1);
}

/// A message whose name has letters beyond ASCII, as raw as it came.
fn foreign(text: &str) -> Old {
    let name = "gr\u{fc}n@example.org";
    let raw = format!(
        "Message-ID: <{name}>\r\nSubject: Old\r\nFrom: Bo <bo@example.com>\r\n\r\n{text}\r\n"
    );
    Old::of(raw.into_bytes(), name)
}

#[tokio::test(start_paused = true)]
async fn a_name_no_search_can_carry_is_looked_for_in_the_whole_folder() {
    let old = foreign("Hello");
    for capabilities in [EVERYTHING, BARE] {
        for is_there in [true, false] {
            let fake = Fake::new(capabilities);
            let (putting, folder) = import(&fake).await;
            // Others of the same day and the same length do not disturb.
            stranger(&fake, &mail(7), AS_SENT);
            let trick = if is_there {
                Trick::DoAndCut
            } else {
                Trick::Cut
            };
            fake.trick("APPEND", trick);
            old.put(&putting, &folder).await.unwrap_err();
            // Not among the newest any more.
            for id in 100..700 {
                stranger(&fake, &mail(id), super::common::RECEIVED);
            }
            match old.find(&putting, &folder).await {
                Found::There(ids) => {
                    assert!(is_there);
                    let looked = [(ids[0].clone(), old.message())];
                    let looks = putting.look(&folder, &looked).await.unwrap();
                    assert_eq!(looks, [Look::There(Vec::new())]);
                }
                Found::Nothing => assert!(!is_there),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn such_a_name_is_as_little_a_proof_as_any() {
    let old = foreign("Hello");
    // The same name, in letters of an older time that nobody can read any more.
    let text = String::from_utf8(old.raw.clone()).unwrap();
    let unreadable = text.replace('\u{fc}', "\u{fffd}").into_bytes();
    for (raw, is_named) in [
        (foreign("Mine!").raw, true),
        (foreign("Longer").raw, true),
        (unreadable, false),
    ] {
        let fake = Fake::new(EVERYTHING);
        let (putting, folder) = import(&fake).await;
        let twin = stranger(&fake, &raw, AS_SENT);
        assert_eq!(old.find(&putting, &folder).await, Found::Unsure);
        // Where the server told us that it is, its name is enough for a look; without one it is read.
        let validity = my_mail_imap::UidValidity::new(7).unwrap();
        let uid = my_mail_imap::Uid::new(twin).unwrap();
        let id = message_id(&folder.server_id, validity, uid);
        let looks = putting.look(&folder, &[(id, old.message())]).await;
        let is_there = matches!(looks.unwrap().as_slice(), [Look::There(_)]);
        assert_eq!(is_there, is_named);
    }
    // One without a name that has our size by chance is read, and is another.
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let mut nameless = b"Subject: x\r\n\r\n".to_vec();
    nameless.resize(old.raw.len(), b'x');
    stranger(&fake, &nameless, super::common::RECEIVED);
    assert_eq!(old.find(&putting, &folder).await, Found::Nothing);
    // One that the server doesn't describe can be ours.
    let secret = stranger(&fake, &mail(9), super::common::RECEIVED);
    fake.state().refused_with = Some(secret);
    assert_eq!(old.find(&putting, &folder).await, Found::Unsure);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_removed_after_the_folder_was_numbered_anew() {
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = [foreign("Hello"), Old::new(2), Old::new(3)];
    let mut put = Vec::new();
    for old in &old {
        put.push((old.id(&putting, &folder).await, old.message()));
    }
    renumber(&fake);
    // Each is there once and the same in every byte. It can be a copy of the user's all the same, who threw ours away.
    fake.state().commands.clear();
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Left; 3]);
    assert_eq!(mails(&fake).len(), 3);
    // Nothing is looked for.
    let commands = fake.state().commands.clone();
    let mut looked = commands
        .iter()
        .filter(|command| command.contains("FETCH") || command.contains("SEARCH"));
    assert_eq!(looked.next(), None);
}

/// The letters of a name can be written in two ways: what the import read and what the server gives are compared by the bytes of the mail.
#[tokio::test(start_paused = true)]
async fn a_name_written_in_another_way_is_no_other_message() {
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = Old::of(foreign("Hello").raw, "gru\u{308}n@example.org");
    let put = [(old.id(&putting, &folder).await, old.message())];
    let looks = putting.look(&folder, &put).await.unwrap();
    assert_eq!(looks, [Look::There(Vec::new())]);
    // The same place, another text.
    fake.folder("Archive", |folder| {
        folder.mails[0].raw = foreign("Mine!").raw;
    });
    let looks = putting.look(&folder, &put).await.unwrap();
    assert_eq!(looks, [Look::CannotTell]);
}

#[tokio::test(start_paused = true)]
async fn what_the_server_does_not_describe_is_not_said_to_be_removed() {
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    let put = [(old.id(&putting, &folder).await, old.message())];
    fake.state().refused_with = Some(1);
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Failed]);
    assert_eq!(mails(&fake).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn at_gmail_mail_goes_into_the_bin_and_not_only_out_of_the_folder() {
    let fake = Fake::gmail();
    let (putting, folder) = import(&fake).await;
    assert!(!putting.facts(Some(&folder)).await.unwrap().can_delete);
    let old = Old::new(1);
    let put = [(old.id(&putting, &folder).await, old.message())];
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Gone]);
    assert!(mails(&fake).is_empty());
    assert_eq!(fake.folder("Trash", |bin| bin.mails.len()), 1);
    assert_eq!(fake.count("EXPUNGE"), 0);

    // The user hides the bin from IMAP: it stays, and that is said.
    let fake = Fake::gmail();
    let (putting, folder) = import(&fake).await;
    let put = [(old.id(&putting, &folder).await, old.message())];
    fake.state().folders.remove("Trash");
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Left]);
    assert_eq!(mails(&fake).len(), 1);
    assert_eq!(fake.count("EXPUNGE"), 0);
}

#[tokio::test(start_paused = true)]
async fn numbers_of_another_folder_or_another_time_say_nothing() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, inbox) = ready(&fake).await;
    let folder = PutFolder {
        server_id: holder.token("Archive"),
        path: None,
    };
    let putting = Putting::imap(mailbox);
    let old = Old::new(1);
    let ours = old.id(&putting, &folder).await;
    let at = MessageAt::read(&ours).unwrap();
    // The same number in the inbox.
    let elsewhere = message_id(&inbox, at.validity, at.uid);
    let put = [(elsewhere.clone(), old.message())];
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Left]);
    let looks = putting.look(&folder, &put).await.unwrap();
    assert_eq!(looks, [Look::CannotTell]);
    let found = putting.find(&folder, old.message(), &[elsewhere]).await;
    assert_eq!(found.unwrap(), Found::There(vec![ours.clone()]));
    // The same number in an older numbering was another message.
    renumber(&fake);
    let found = putting.find(&folder, old.message(), &[ours]).await.unwrap();
    assert!(
        matches!(&found, Found::There(ids) if ids.len() == 1),
        "{found:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_look_says_only_what_the_server_said() {
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    let put = [(old.id(&putting, &folder).await, old.message())];
    // Busy is not "gone".
    let busy = "{tag} NO [UNAVAILABLE] later\r\n";
    fake.trick("UID FETCH", Trick::Say(busy.to_owned()));
    let error = putting.look(&folder, &put).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    let looks = putting.look(&folder, &put).await.unwrap();
    assert_eq!(looks, [Look::There(Vec::new())]);
    // Also when it described some of them before.
    let mut two = Vec::from(put);
    let second = Old::new(2);
    two.push((second.id(&putting, &folder).await, second.message()));
    let one = format!(
        "* 2 FETCH (UID 2 FLAGS (\\Seen) RFC822.SIZE {} INTERNALDATE \"{AS_SENT}\" BODY[HEADER.FIELDS (SUBJECT)] {{0}}\r\n)\r\n",
        second.raw.len()
    );
    fake.trick("UID FETCH", Trick::Say(format!("{one}{busy}")));
    let error = putting.look(&folder, &two).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    let put = [two.swap_remove(0)];
    // Marked to be deleted, it is gone for the user.
    fake.folder("Archive", |folder| folder.flag(1, "\\Deleted", true));
    let looks = putting.look(&folder, &put).await.unwrap();
    assert_eq!(looks, [Look::Gone]);
}

#[tokio::test(start_paused = true)]
async fn among_too_many_of_one_name_nobody_looks() {
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    for _ in 0..19 {
        stranger(&fake, &twin_of(&old), AS_SENT);
    }
    let ours = old.id(&putting, &folder).await;
    let found = old.find(&putting, &folder).await;
    assert_eq!(found, Found::There(vec![ours]));
    stranger(&fake, &twin_of(&old), AS_SENT);
    assert_eq!(old.find(&putting, &folder).await, Found::Unsure);
}

#[tokio::test(start_paused = true)]
async fn the_inbox_is_never_removed() {
    let fake = Fake::new(EVERYTHING);
    let (putting, _) = import(&fake).await;
    let name = FolderName::new("Inbox");
    let inbox = putting.find_folder(None, &name).await.unwrap().unwrap();
    assert_eq!(putting.count(&inbox).await.unwrap(), 0);
    assert!(!putting.remove_folder_if_empty(&inbox).await.unwrap());
    assert_eq!(fake.count("DELETE"), 0);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_cannot_delete_one_message_needs_a_bin() {
    let fake = Fake::new("IMAP4rev1 MOVE");
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = PutFolder {
        server_id: holder.token("Archive"),
        path: None,
    };
    let bin = holder.token("Trash");
    let putting = Putting::imap(mailbox);
    let facts = putting.facts(None).await.unwrap();
    // The answer to what is put in names nothing, so an import can take nothing out here.
    assert!(!facts.can_delete && !facts.names_messages);
    let old = Old::new(1);
    old.put(&putting, &folder).await.unwrap();
    let Found::There(ids) = old.find(&putting, &folder).await else {
        panic!("it is there");
    };
    let put = [(ids[0].clone(), old.message())];
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Left]);
    // The folder itself is no bin, and a refusal is no success.
    let itself = Some(&folder.server_id);
    let removed = putting.remove(&folder, &put, itself).await.unwrap();
    assert_eq!(removed, [Removed::Left]);
    fake.trick("UID MOVE", Trick::Say("{tag} NO not now\r\n".to_owned()));
    let removed = putting.remove(&folder, &put, Some(&bin)).await.unwrap();
    assert_eq!(removed, [Removed::Failed]);
    assert_eq!(mails(&fake).len(), 1);
    let removed = putting.remove(&folder, &put, Some(&bin)).await.unwrap();
    assert_eq!(removed, [Removed::Gone]);
    assert!(mails(&fake).is_empty());
    assert_eq!(fake.folder("Trash", |bin| bin.mails.len()), 1);
}

#[tokio::test(start_paused = true)]
async fn a_folder_is_listed_a_part_at_a_time() {
    let fake = Fake::new(EVERYTHING);
    fake.folder("Archive", |folder| {
        for id in 1..=1_100 {
            folder.add(&mail(id));
        }
        folder.remove(3);
        folder.flag(4, "\\Deleted", true);
    });
    let (putting, folder) = import(&fake).await;
    let mut all = Vec::new();
    let mut after = None;
    loop {
        let page = putting.list(&folder, after.as_deref()).await.unwrap();
        assert!(page.messages.len() <= 500);
        all.extend(page.messages);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(all.len(), 1_098);
    assert_eq!(all[0].internet_id, Some(Old::new(1).name));
    assert_eq!(all[0].date.unix_millis(), 1_772_359_200_000);
    assert_eq!(all[0].size, Some(mail(1).len() as u64));

    // Numbered anew in between, or a mark nobody gave: from the beginning.
    let page = putting.list(&folder, None).await.unwrap();
    fake.folder("Archive", |folder| folder.validity += 1);
    for mark in [page.next.as_deref().unwrap(), "x", "8.x"] {
        let error = putting.list(&folder, Some(mark)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::CursorExpired, "{mark}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_that_lets_nobody_in_is_no_error() {
    let fake = Fake::new(EVERYTHING);
    let own = Putting::imap(mailbox(&fake).await);
    let beside = Putting::beside_graph(mailbox(&fake).await);
    assert_eq!(own.permission().await.unwrap(), Permission::Granted);
    assert_eq!(beside.permission().await.unwrap(), Permission::Granted);
    assert_eq!(beside.facts(None).await.unwrap().senders, 2);
    assert_eq!(own.facts(None).await.unwrap().senders, 1);

    // It signs in, and then does nothing: for good, or for now.
    for (no, is_for_now) in [
        ("{tag} NO not for you\r\n", false),
        (
            "{tag} NO User is authenticated but not connected.\r\n",
            true,
        ),
    ] {
        let beside = Putting::beside_graph(mailbox(&fake).await);
        fake.trick("SELECT", Trick::Say(no.to_owned()));
        match beside.permission().await {
            Ok(Permission::Refused(_)) => assert!(!is_for_now),
            Err(error) => {
                assert!(is_for_now, "{error:?}");
                assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
            }
            other => panic!("{other:?}"),
        }
    }

    // For an ordinary account a password that is refused is one that has to be asked for.
    fake.state().password = "another".to_owned();
    let own = Putting::imap(mailbox(&fake).await);
    let error = own.permission().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    let beside = Putting::beside_graph(mailbox(&fake).await);
    let said = beside.permission().await.unwrap();
    assert!(matches!(&said, Permission::Refused(_)), "{said:?}");
}

#[tokio::test(start_paused = true)]
async fn with_one_connection_the_user_has_a_turn_between_two_messages() {
    let fake = Fake::new(EVERYTHING);
    fake.folder("Archive", |folder| {
        folder.add(&mail(100));
    });
    fake.state().most_connections = 1;
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = PutFolder {
        server_id: holder.token("Archive"),
        path: None,
    };
    let putting = Putting::imap(mailbox.clone());
    // Each takes the server four seconds.
    for _ in 0..5 {
        fake.trick("APPEND", Trick::Late(std::time::Duration::from_secs(4)));
    }
    let import = async {
        for id in 1..=5 {
            Old::new(id).id(&putting, &folder).await;
        }
    };
    let user = async {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let page = mailbox.message_page(&folder.server_id, None).await;
        page.unwrap();
        // Not after all five.
        mails(&fake).len()
    };
    let ((), at) = tokio::join!(import, user);
    assert!(at <= 3, "the user waited for {at}");
    assert_eq!(mails(&fake).len(), 6);
}

#[tokio::test(start_paused = true)]
async fn a_whole_message_comes_out_as_it_is() {
    let fake = Fake::with_mails(EVERYTHING, 1);
    let (mailbox, _, inbox) = ready(&fake).await;
    let page = mailbox.message_page(&inbox, None).await.unwrap();
    let id = page.news.iter().find_map(|news| match news {
        MessageNews::Whole(placed) => Some(placed.message.server_id.clone()),
        _ => None,
    });
    let client: crate::Client<crate::putting::tests::NoTokens> = crate::Client::Imap(mailbox);
    let mut file = Vec::new();
    let source = client
        .source(&id.unwrap(), &mut file, 10_000)
        .await
        .unwrap();
    assert_eq!(file, mail(1));
    assert_eq!(source.size, file.len() as u64);
    assert_eq!(source.sha256, Old::new(1).sha);
    assert!(source.is_original);
}

/// A real server keeps what an import gives it, says nothing wrong of it, and gives it up again.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn servers_keep_an_old_message() {
    let putting = Putting::imap(super::servers::mailbox().await);
    assert_eq!(putting.permission().await.unwrap(), Permission::Granted);
    let facts = putting.facts(None).await.unwrap();
    let name = FolderName::new;
    let top = made(putting.make_folder(None, &name("Alte Post")).await.unwrap());
    let below = putting.make_folder(Some(&top), &name("Entwürfe")).await;
    let below = made(below.unwrap());
    let again = putting.make_folder(Some(&top), &name("Entwürfe")).await;
    assert!(matches!(again.unwrap(), FolderMade::WasThere(folder) if folder == below));

    let old: Vec<Old> = (1..=30).map(|id| Old::marked(id, &["Travel"])).collect();
    for old in &old {
        let end = old.put(&putting, &below).await.unwrap();
        assert!(matches!(end, PutEnd::Put(_)), "{end:?}");
    }
    assert_eq!(putting.count(&below).await.unwrap(), 30);
    // Found by a new start, as after a cut.
    let putting = Putting::imap(super::servers::mailbox().await);
    let mut put = Vec::new();
    for old in &old {
        let Found::There(ids) = old.find(&putting, &below).await else {
            panic!("it is there");
        };
        assert_eq!(ids.len(), 1);
        put.push((ids[0].clone(), old.message()));
    }
    let nobody = Old::new(31).find(&putting, &below).await;
    assert_eq!(nobody, Found::Nothing);
    let kept: Vec<PutLoss> = if facts.keeps_labels {
        Vec::new()
    } else {
        vec![PutLoss::Labels(old[0].labels.clone())]
    };
    let looks = putting.look(&below, &put).await.unwrap();
    assert!(
        looks.iter().all(|look| *look == Look::There(kept.clone())),
        "{looks:?}"
    );
    let listed = putting.list(&below, None).await.unwrap();
    assert_eq!(listed.messages.len(), 30);
    assert!(listed.next.is_none());
    assert!(listed.messages.iter().all(|one| one.date == LONG_AGO));

    let expected = if facts.can_delete {
        Removed::Gone
    } else {
        Removed::Left
    };
    let removed = putting.remove(&below, &put, None).await.unwrap();
    assert_eq!(removed, [expected; 30]);
    assert!(!putting.remove_folder_if_empty(&top).await.unwrap());
    let is_empty = putting.remove_folder_if_empty(&below).await.unwrap();
    assert_eq!(is_empty, facts.can_delete);
    if is_empty {
        assert!(putting.remove_folder_if_empty(&top).await.unwrap());
    }
}

/// The user has the very same message. Whether Gmail makes one of the two, nobody knows: then the number it answers with is the user's own.
#[tokio::test(start_paused = true)]
async fn at_gmail_only_a_message_that_was_not_there_is_the_imports() {
    let old = Old::new(1);
    for own in [
        None,
        Some("INBOX"),
        Some(ALL_MAIL),
        Some("Trash"),
        Some("[Gmail]/Spam"),
    ] {
        for puts_together in [false, true] {
            let fake = Fake::gmail();
            let (putting, folder) = import(&fake).await;
            {
                let mut state = fake.state();
                state.puts_together = puts_together;
                // Something else, so that the numbers of the folders are not the same by chance.
                let other = state.folders.get_mut("INBOX").unwrap().add(&mail(2));
                state.keep_as_gmail("INBOX", other);
                if let Some(own) = own {
                    let uid = state.folders.get_mut(own).unwrap().add(&old.raw);
                    state.keep_as_gmail(own, uid);
                }
            }
            let end = old.put(&putting, &folder).await.unwrap();
            let PutEnd::Put(id) = end else {
                panic!("{end:?}");
            };
            let is_new = own.is_none() || !puts_together;
            assert_eq!(id.is_some(), is_new, "{own:?} {puts_together}");
            assert_eq!(mails(&fake).len(), 1);
        }
    }
}

/// What can't be asked is not told as new, and the message came in all the same.
#[tokio::test(start_paused = true)]
async fn at_gmail_a_message_nobody_can_say_is_new_is_only_there() {
    let old = Old::new(1);
    for hidden in [ALL_MAIL, "Trash", "[Gmail]/Spam"] {
        let fake = Fake::gmail();
        fake.state().folders.remove(hidden);
        let (putting, folder) = import(&fake).await;
        assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
        assert_eq!(mails(&fake).len(), 1, "{hidden}");
        assert!(matches!(old.find(&putting, &folder).await, Found::There(_)));
    }
    // Hidden after it was known.
    let fake = Fake::gmail();
    let (putting, folder) = import(&fake).await;
    old.id(&putting, &folder).await;
    let bin = fake.state().folders.remove("Trash").unwrap();
    assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
    fake.state().folders.insert("Trash".to_owned(), bin);
    old.id(&putting, &folder).await;
    // The answers to the questions afterwards are lost.
    for question in ["(ALL) UID ", "X-GM-MSGID"] {
        fake.trick(question, Trick::Cut);
        assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
    }
    let before = mails(&fake).len();
    // Something went out of the bin meanwhile: it can have been this one.
    fake.folder("Trash", |bin| bin.add(&mail(3)));
    let empties = |state: &mut State| state.folders.get_mut("Trash").unwrap().mails.clear();
    fake.trick("APPEND", Trick::Meanwhile(empties));
    assert_eq!(old.put(&putting, &folder).await.unwrap(), PutEnd::Put(None));
    assert_eq!(mails(&fake).len(), before + 1);
}

/// Somebody did something with one since it came in: it is theirs.
#[tokio::test(start_paused = true)]
async fn what_the_user_did_something_with_stays() {
    for (flag, is_theirs) in [
        ("\\Flagged", true),
        ("\\Answered", true),
        ("$Forwarded", true),
        ("Travel", true),
        ("$label1", true),
        // Marks of programs.
        ("$NotJunk", false),
        ("NonJunk", false),
    ] {
        let fake = Fake::new(EVERYTHING);
        let (putting, folder) = import(&fake).await;
        let (one, other) = (Old::new(1), Old::new(2));
        let put = [
            (one.id(&putting, &folder).await, one.message()),
            (other.id(&putting, &folder).await, other.message()),
        ];
        fake.folder("Archive", |folder| folder.flag(1, flag, true));
        let removed = putting.remove(&folder, &put, None).await.unwrap();
        let first = if is_theirs {
            Removed::Changed
        } else {
            Removed::Gone
        };
        assert_eq!(removed, [first, Removed::Gone], "{flag}");
        assert_eq!(mails(&fake).len(), usize::from(is_theirs));
    }
    // What it came with is no doing of the user's, and what is unread now is nobody's yet.
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = Old::marked(1, &["Plans"]);
    let put = [(old.id(&putting, &folder).await, old.message())];
    let flags = mails(&fake)[0].flags.clone();
    assert!(
        flags.contains("\\Answered") && flags.contains("Plans"),
        "{flags:?}"
    );
    fake.folder("Archive", |folder| folder.flag(1, "\\Seen", false));
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Gone]);
}

/// The user sets a flag while the messages are being read, right before they would go.
#[tokio::test(start_paused = true)]
async fn a_flag_that_comes_at_the_last_moment_counts() {
    let fake = Fake::new(EVERYTHING);
    let (putting, folder) = import(&fake).await;
    let old = Old::new(1);
    let put = [(old.id(&putting, &folder).await, old.message())];
    let flags = |state: &mut State| {
        let folder = state.folders.get_mut("Archive").unwrap();
        folder.flag(1, "\\Flagged", true);
    };
    fake.trick("BODY.PEEK[]", Trick::Meanwhile(flags));
    let removed = putting.remove(&folder, &put, None).await.unwrap();
    assert_eq!(removed, [Removed::Changed]);
    assert_eq!(mails(&fake).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn at_gmail_labels_and_answers_show_what_the_user_did() {
    let day = |text: &str| format!("{text} 10:00:00 +0000");
    for (labels, sent, expected) in [
        ("", None, Removed::Gone),
        // Gmail's own doing, and the label of the folder itself.
        ("\\Important \\Sent Archive", None, Removed::Gone),
        ("\\Inbox", None, Removed::Changed),
        ("\"Trips &- more\"", None, Removed::Changed),
        // Answered after it came in, on 1 March; before that nobody can have answered this one.
        ("", Some("02-Mar-2026"), Removed::Changed),
        ("", Some("20-Feb-2026"), Removed::Gone),
    ] {
        let fake = Fake::gmail();
        let (putting, folder) = import(&fake).await;
        let old = Old {
            came_in: Some(Timestamp::from_unix_millis(1_772_359_200_000)),
            ..Old::new(1)
        };
        let put = [(old.id(&putting, &folder).await, old.message())];
        let (_, thread) = fake.folder("Archive", |folder| {
            folder.mails[0].labels = labels.to_owned();
            folder.mails[0].gmail.unwrap()
        });
        if let Some(date) = sent {
            fake.folder("[Gmail]/Sent Mail", |folder| {
                folder.add(&mail(9));
                folder.mails[0].gmail = Some((77, thread));
                folder.mails[0].received = day(date);
            });
        }
        let removed = putting.remove(&folder, &put, None).await.unwrap();
        assert_eq!(removed, [expected], "{labels} {sent:?}");
        // Without a moment to count from, every answer counts.
        if sent.is_some() && expected == Removed::Gone {
            let fresh = Old::new(2);
            let put = [(fresh.id(&putting, &folder).await, fresh.message())];
            let uid = MessageAt::read(&put[0].0).unwrap().uid.get();
            fake.folder("Archive", |folder| {
                let mails = folder.mails.iter_mut();
                mails
                    .filter(|mail| mail.uid == uid)
                    .for_each(|mail| mail.gmail = Some((78, thread)));
            });
            let removed = putting.remove(&folder, &put, None).await.unwrap();
            assert_eq!(removed, [Removed::Changed]);
        }
    }
    // Sent is hidden from IMAP, or Gmail doesn't say its numbers: nobody can tell.
    for hides in [true, false] {
        let fake = Fake::gmail();
        let (putting, folder) = import(&fake).await;
        let old = Old::new(1);
        let put = [(old.id(&putting, &folder).await, old.message())];
        if hides {
            fake.state().folders.remove("[Gmail]/Sent Mail");
        } else {
            fake.folder("Archive", |folder| folder.mails[0].gmail = None);
        }
        let removed = putting.remove(&folder, &put, None).await.unwrap();
        assert_eq!(removed, [Removed::Left]);
        assert_eq!(mails(&fake).len(), 1);
    }
}
