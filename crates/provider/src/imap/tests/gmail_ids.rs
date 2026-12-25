//! What Gmail's folders and messages are called by its API.

use my_mail_model::Place as GmailPlace;
use my_mail_store::{FolderAtGmail, IdsAtGmail, OwnClientNeeds};

use super::common::{Folder as Box_, PLAIN, mail};
use super::*;
use crate::error::ErrorKind;

/// Without `MOVE`, so that it is followed folder by folder. How it is with labels is in [`super::labelled`].
const GMAIL: &str = "IMAP4rev1 AUTH=PLAIN UIDPLUS IDLE UNSELECT SPECIAL-USE LIST-EXTENDED LIST-STATUS ESEARCH \
                     NAMESPACE X-GM-EXT-1";

/// A mailbox of Gmail's in a country where it says "Google Mail", with a label for each trap.
fn gmail() -> Fake {
    let fake = Fake::new(GMAIL);
    fake.state().folders = [
        ("INBOX", ""),
        ("Sent", ""),
        ("Snoozed", ""),
        ("Travel", ""),
        ("Travel/K&APY-ln", ""),
        ("Work", "\\Noselect"),
        ("Work/Plans", ""),
        ("[Google Mail]", "\\Noselect"),
        ("[Google Mail]/All Mail", "\\All"),
        ("[Google Mail]/Chats", ""),
        ("[Google Mail]/Drafts", "\\Drafts"),
        ("[Google Mail]/Important", "\\Important"),
        ("[Google Mail]/Sent Mail", "\\Sent"),
        ("[Google Mail]/Spam", "\\Junk"),
        ("[Google Mail]/Starred", "\\Flagged"),
        ("[Google Mail]/Trash", "\\Trash"),
    ]
    .map(|(name, attributes)| (name.to_owned(), Box_::new(attributes)))
    .into();
    fake
}

/// Puts one mail into these folders.
fn deliver(fake: &Fake, id: u64, folders: &[&str]) {
    for folder in folders {
        fake.folder(folder, |folder| {
            folder.add(&mail(u32::try_from(id).unwrap()));
            folder.mails.last_mut().unwrap().gmail = Some((0x18f0_0000_0000_0000 + id, id));
        });
    }
}

/// The mailbox with its folders known.
async fn known(fake: &Fake) -> (ImapMailbox, Holder) {
    let mailbox = mailbox(fake).await;
    let mut holder = Holder::default();
    holder.folders(&mailbox).await.unwrap();
    (mailbox, holder)
}

fn token_at(holder: &Holder, path: &str) -> ServerId {
    let mut paths = holder.paths.iter();
    let found = paths.find(|(_, known)| ids::read_path(known).unwrap().name.to_text() == path);
    found.unwrap_or_else(|| panic!("no {path}")).0.clone()
}

fn label(name: &str) -> FolderAtGmail {
    FolderAtGmail::Label(my_mail_model::CategoryName::new(name).unwrap())
}

fn id(folder: &ServerId, validity: u32, uid: u32) -> ServerId {
    format!("{folder}.{validity}.{uid}").parse().unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_folder_is_what_gmail_says_and_not_what_it_is_called() {
    let fake = gmail();
    let (mailbox, holder) = known(&fake).await;
    let needs = OwnClientNeeds {
        folders: holder
            .folders
            .iter()
            .map(|one| one.server_id.clone())
            .collect(),
        messages: Vec::new(),
        snoozed: Some(token_at(&holder, "Snoozed")),
    };
    let found = mailbox.at_gmail(&needs).await.unwrap();
    assert_eq!(found.snoozed.as_deref(), Some("Snoozed"));
    assert_eq!(found.folders.len(), 16);
    for (path, at) in [
        ("INBOX", FolderAtGmail::Place(GmailPlace::Inbox)),
        // The user's own, whatever it is called.
        ("Sent", label("Sent")),
        ("Snoozed", FolderAtGmail::Place(GmailPlace::Snoozed)),
        ("Travel", label("Travel")),
        ("Travel/K\u{f6}ln", label("Travel/K\u{f6}ln")),
        // Only a level: there is no such label.
        ("Work", FolderAtGmail::Nothing),
        ("Work/Plans", label("Work/Plans")),
        ("[Google Mail]", FolderAtGmail::Nothing),
        ("[Google Mail]/All Mail", FolderAtGmail::AllMail),
        ("[Google Mail]/Chats", FolderAtGmail::Nothing),
        (
            "[Google Mail]/Drafts",
            FolderAtGmail::Place(GmailPlace::Drafts),
        ),
        ("[Google Mail]/Important", FolderAtGmail::Nothing),
        (
            "[Google Mail]/Sent Mail",
            FolderAtGmail::Place(GmailPlace::Sent),
        ),
        ("[Google Mail]/Spam", FolderAtGmail::Place(GmailPlace::Spam)),
        ("[Google Mail]/Starred", FolderAtGmail::Nothing),
        ("[Google Mail]/Trash", FolderAtGmail::Place(GmailPlace::Bin)),
    ] {
        assert_eq!(found.folders[&token_at(&holder, path)], at, "{path}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_has_one_id_wherever_it_lies() {
    let fake = gmail();
    deliver(&fake, 0xa, &["INBOX", "Travel", "[Google Mail]/All Mail"]);
    deliver(&fake, 0xb, &["INBOX", "[Google Mail]/All Mail"]);
    let (mailbox, holder) = known(&fake).await;
    let [inbox, travel, all] =
        ["INBOX", "Travel", "[Google Mail]/All Mail"].map(|path| token_at(&holder, path));
    fake.inbox(|inbox| inbox.remove(2));
    let messages = vec![
        id(&inbox, 7, 1),
        id(&inbox, 7, 2),
        id(&travel, 7, 1),
        id(&all, 7, 1),
        id(&all, 7, 2),
        "made-elsewhere".parse().unwrap(),
    ];
    let needs = OwnClientNeeds {
        messages: messages.clone(),
        ..OwnClientNeeds::default()
    };
    let found = mailbox.at_gmail(&needs).await.unwrap();
    assert_eq!(found.unsettled, []);
    let ids = |message: &str, conversation: &str| {
        Some(IdsAtGmail {
            message: message.parse().unwrap(),
            conversation: Some(conversation.parse().unwrap()),
        })
    };
    let first = ids("18f000000000000a", "a");
    let expected = [
        first.clone(),
        None,
        first.clone(),
        first,
        ids("18f000000000000b", "b"),
        None,
    ];
    for (id, expected) in messages.iter().zip(expected) {
        assert_eq!(found.messages[id], expected, "{id}");
    }
    assert_eq!((found.folders.len(), found.snoozed), (0, None));
}

/// Nobody says "gone" of what was not looked at.
#[tokio::test(start_paused = true)]
async fn what_the_sync_has_not_heard_of_yet_is_unsettled() {
    let fake = gmail();
    for folder in ["INBOX", "Travel", "Work/Plans"] {
        deliver(&fake, 1, &[folder]);
    }
    let (mailbox, holder) = known(&fake).await;
    let [inbox, travel, plans] =
        ["INBOX", "Travel", "Work/Plans"].map(|path| token_at(&holder, path));
    // Numbered anew, and renamed, by somebody else.
    fake.folder("Travel", |folder| folder.validity = 9);
    let moved = fake.state().folders.remove("Work/Plans").unwrap();
    fake.state().folders.insert("Work/Ideas".to_owned(), moved);
    let nowhere: ServerId = "f-00".parse().unwrap();
    let needs = OwnClientNeeds {
        folders: vec![
            inbox.clone(),
            travel.clone(),
            plans.clone(),
            nowhere.clone(),
        ],
        messages: [&inbox, &travel, &plans, &nowhere]
            .map(|folder| id(folder, 7, 1))
            .into(),
        snoozed: Some(plans.clone()),
    };
    let found = mailbox.at_gmail(&needs).await.unwrap();
    assert_eq!(found.snoozed, None);
    assert!(found.folders.contains_key(&inbox) && found.folders.contains_key(&travel));
    assert_eq!(found.folders.len(), 2);
    assert!(found.messages[&id(&inbox, 7, 1)].is_some());
    assert_eq!(found.messages.len(), 1);
    let mut unsettled = found.unsettled;
    unsettled.sort();
    let mut expected: Vec<_> = [&travel, &plans, &nowhere]
        .map(|folder| id(folder, 7, 1))
        .into();
    expected.sort();
    assert_eq!(unsettled, expected);
}

#[tokio::test(start_paused = true)]
async fn only_gmail_is_asked() {
    let fake = Fake::with_mails(PLAIN, 1);
    let (mailbox, holder) = known(&fake).await;
    let needs = OwnClientNeeds {
        messages: vec![id(&holder.token("Inbox"), 7, 1)],
        ..OwnClientNeeds::default()
    };
    let error = mailbox.at_gmail(&needs).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);

    // A list without an inbox is not the whole of it.
    let fake = gmail();
    let (mailbox, _) = known(&fake).await;
    fake.state().folders.remove("INBOX");
    let error = mailbox
        .at_gmail(&OwnClientNeeds::default())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
}
