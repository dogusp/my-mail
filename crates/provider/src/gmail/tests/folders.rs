//! Labels as folders and as categories.

use my_mail_model::{
    CategoryColour, FailureReason, Folder, FolderId, FolderName, FolderRole, RemoteFolder, SNOOZED,
};
use my_mail_store::{
    CategoryResult, CategoryTask, CategoryWork, FolderChange, FolderResult, FolderTask, FolderWork,
    SenderResult,
};

use super::*;
use crate::changes::{CategorySent, FolderSent};
use crate::sync::Roles;

fn folders(changes: Vec<FolderChange>) -> Vec<RemoteFolder> {
    changes
        .into_iter()
        .map(|change| match change {
            FolderChange::Upsert(folder) => folder,
            other => panic!("{other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn the_six_folders_have_their_counts() {
    let gmail = FakeGmail::start().await;
    for (labels, count) in [
        (&["INBOX", "UNREAD"][..], 3),
        (&["INBOX"], 1),
        (&["SENT"], 2),
        (&["DRAFT"], 1),
        (&["SPAM", "UNREAD"], 2),
        (&["TRASH"], 1),
        (&["UNREAD"], 1),
        (&[], 4),
    ] {
        for number in 0..count {
            let raw = format!("From: ada@example.com\r\nSubject: {number}\r\n\r\nHello\r\n");
            gmail.deliver(raw.as_bytes(), labels);
        }
    }
    gmail.add_label("Trip");
    let mailbox = mailbox(&gmail);
    let (cursor, listed) = mailbox.folder_round().await.unwrap();
    assert!(cursor.is_done());
    let mut roles = Roles::default();
    let found = folders(folder_changes(&listed, &[], &mut roles).changes);
    let shown: Vec<(&str, FolderRole, u32, u32)> = found
        .iter()
        .map(|one| (one.name.as_str(), one.role, one.unread, one.total))
        .collect();
    assert_eq!(
        shown,
        [
            ("Inbox", FolderRole::Inbox, 3, 4),
            ("Drafts", FolderRole::Drafts, 0, 1),
            ("Sent", FolderRole::SentItems, 0, 2),
            ("All Mail", FolderRole::Archive, 1, 5),
            ("Spam", FolderRole::JunkEmail, 2, 2),
            ("Trash", FolderRole::DeletedItems, 0, 1),
        ]
    );
    assert!(found.iter().all(|one| one.parent.is_none() && !one.hidden));
    assert_eq!(roles.of(&found[0].server_id), FolderRole::Inbox);

    // A folder that is none of Gmail's goes; one the user is just making here does not.
    let kept = [
        stored(&"Label_7".parse().unwrap(), "Old"),
        stored(&ServerId::provisional(3), "Old"),
        stored(&"INBOX".parse().unwrap(), "Old"),
    ];
    let changes = folder_changes(&listed, &kept, &mut roles).changes;
    assert_eq!(changes.len(), 7);
    assert_eq!(changes[0], FolderChange::Remove("Label_7".parse().unwrap()));
}

fn folder_work(task: FolderTask) -> FolderWork {
    FolderWork {
        folder: FolderId::from_raw(1).unwrap(),
        task,
        unsure: false,
    }
}

fn to_make(parent: Option<ServerId>, name: &str) -> FolderWork {
    folder_work(FolderTask::Create {
        parent,
        name: FolderName::new(name),
    })
}

/// The label for snoozed messages, made.
async fn made(mailbox: &GmailMailbox) -> RemoteFolder {
    match mailbox.change_folder(&to_make(None, SNOOZED)).await {
        Ok(FolderSent::Result(FolderResult::Made(folder))) => folder,
        other => panic!("{other:?}"),
    }
}

/// As the store has it.
fn stored(id: &ServerId, name: &str) -> Folder {
    Folder {
        id: FolderId::from_raw(1).unwrap(),
        account: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
        server_id: id.clone(),
        parent: None,
        name: FolderName::new(name),
        role: FolderRole::Regular,
        unread: 0,
        total: 0,
        hidden: false,
    }
}

fn names(gmail: &FakeGmail, all: &[my_mail_gmail::Label]) -> Vec<String> {
    assert!(gmail.units() > 0);
    let own = all.iter().filter(|label| !label.is_system);
    own.map(|label| label.name.clone()).collect()
}

#[tokio::test]
async fn folders_and_senders_cannot_be_changed() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let id: ServerId = "Label_1".parse().unwrap();
    for work in [
        to_make(None, "Plans"),
        to_make(Some(id.clone()), SNOOZED),
        folder_work(FolderTask::Change {
            server_id: id.clone(),
            name: Some(FolderName::new("Plans")),
            parent: None,
            to_deleted_items: false,
        }),
        folder_work(FolderTask::DeleteForever {
            server_id: id,
            bin: None,
        }),
    ] {
        assert!(matches!(
            mailbox.change_folder(&work).await.unwrap(),
            FolderSent::Result(FolderResult::Refused(FailureReason::NotAllowed, None))
        ));
    }
    assert_eq!(gmail.asked().len(), 0);
    assert_eq!(
        change_sender(),
        SenderResult::Refused(FailureReason::NotAllowed, None)
    );
}

#[tokio::test]
async fn the_label_of_snoozed_messages_is_a_folder_and_no_category() {
    let gmail = FakeGmail::start().await;
    gmail.add_label("Trip");
    let first = mailbox(&gmail);
    let folder = made(&first).await;
    assert_eq!(
        (folder.name.as_str(), folder.role, folder.parent.clone()),
        (SNOOZED, FolderRole::Regular, None)
    );
    let label = folder.server_id.as_str();
    for labels in [&[label, "UNREAD"][..], &[label], &["INBOX"]] {
        gmail.deliver(b"Subject: Hello\r\n\r\nHello\r\n", labels);
    }

    // As after a new start: the store has noted it.
    let next = mailbox(&gmail);
    let noted = [stored(&folder.server_id, SNOOZED)];
    next.learn_folders(&noted);
    for mailbox in [&first, &next] {
        assert_eq!(mailbox.categories().await.unwrap().len(), 1);
        let (_, listed) = mailbox.folder_round().await.unwrap();
        let mut roles = Roles::default();
        let found = folders(folder_changes(&listed, &noted, &mut roles).changes);
        assert_eq!(found.len(), 7);
        let last = found.last().unwrap();
        assert_eq!(last.server_id, folder.server_id);
        assert_eq!((last.unread, last.total), (1, 2));
        // All Mail is what the others leave.
        assert_eq!(found[3].total, 0);
    }

    // Without the note it is anybody's.
    let other = mailbox(&gmail);
    other.learn_folders(&[stored(&"INBOX".parse().unwrap(), "Inbox")]);
    assert_eq!(other.categories().await.unwrap().len(), 2);
    let (_, listed) = other.folder_round().await.unwrap();
    assert_eq!(
        folder_changes(&listed, &[], &mut Roles::default())
            .changes
            .len(),
        6
    );

    // Deleted at Gmail, its folder goes.
    let id = my_mail_gmail::LabelId::new(label).unwrap();
    next.client.delete_label(&id).await.unwrap();
    let (_, listed) = next.folder_round().await.unwrap();
    let changes = folder_changes(&listed, &noted, &mut Roles::default()).changes;
    assert_eq!(changes[0], FolderChange::Remove(folder.server_id));
    assert_eq!(changes.len(), 7);
}

/// It may be the user's own, with mail in it.
#[tokio::test]
async fn a_label_of_that_name_is_left_alone() {
    let gmail = FakeGmail::start().await;
    let users = gmail.add_label("snoozed");
    gmail.add_label("Snoozed (my-mail)");
    let mailbox = mailbox(&gmail);
    let folder = made(&mailbox).await;
    assert_ne!(folder.server_id.as_str(), users.as_str());
    // Here it is called as the user knows it.
    assert_eq!(folder.name.as_str(), SNOOZED);
    let labels = mailbox.client.labels().await.unwrap();
    assert_eq!(
        names(&gmail, &labels),
        ["snoozed", "Snoozed (my-mail)", "Snoozed (my-mail 2)"]
    );
    assert_eq!(mailbox.categories().await.unwrap().len(), 2);
}

/// A name that Gmail does not give, whatever its reason, is passed over.
#[tokio::test]
async fn a_name_that_is_refused_is_not_the_last() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    gmail.fail("POST labels", 1, Fault::status(400, "invalidArgument"));
    made(&mailbox).await;
    let labels = mailbox.client.labels().await.unwrap();
    assert_eq!(names(&gmail, &labels), ["Snoozed (my-mail)"]);

    gmail.fail("POST labels", 99, Fault::status(409, "aborted"));
    let refused = mailbox.change_folder(&to_make(None, SNOOZED)).await;
    assert!(matches!(
        refused,
        Ok(FolderSent::Result(FolderResult::Refused(
            FailureReason::NameTaken,
            Some(_)
        )))
    ));
}

#[tokio::test]
async fn a_label_whose_answer_was_lost_is_ours() {
    let gmail = FakeGmail::start().await;
    gmail.add_label("Snoozed");
    let mailbox = mailbox(&gmail);
    gmail.fail("POST labels", 1, Fault::LostAnswer);
    let error = mailbox
        .change_folder(&to_make(None, SNOOZED))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let folder = made(&mailbox).await;
    let labels = mailbox.client.labels().await.unwrap();
    assert_eq!(names(&gmail, &labels), ["Snoozed", "Snoozed (my-mail)"]);
    assert_eq!(
        folder.server_id.as_str(),
        labels.last().unwrap().id.as_str()
    );
}

fn work(name: &str, task: CategoryTask) -> CategoryWork {
    CategoryWork {
        name: category(name),
        task,
    }
}

#[tokio::test]
async fn a_category_is_a_label() {
    let gmail = FakeGmail::start().await;
    gmail.add_label("Trip");
    let mailbox = mailbox(&gmail);
    let list = mailbox.categories().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, category("Trip"));
    // Without a colour of its own a label is grey.
    assert_eq!(list[0].colour.number(), Some(12));

    let blue = CategoryColour::preset(7).unwrap();
    let made = mailbox
        .change_category(&work("Work/Plans", CategoryTask::Create(blue)))
        .await
        .unwrap();
    let CategorySent::Result(CategoryResult::Now(made)) = made else {
        panic!("{made:?}");
    };
    assert_eq!((made.name.as_str(), made.colour), ("Work/Plans", blue));

    let again = mailbox
        .change_category(&work("Work/Plans", CategoryTask::Create(blue)))
        .await
        .unwrap();
    let CategorySent::List(list, Some(CategoryResult::Refused(..))) = again else {
        panic!("{again:?}");
    };
    assert_eq!(list.len(), 2);

    for colour in [CategoryColour::preset(0).unwrap(), CategoryColour::NONE] {
        let task = CategoryTask::Recolour(made.server_id.clone(), colour);
        let now = mailbox
            .change_category(&work("Work/Plans", task))
            .await
            .unwrap();
        let CategorySent::Result(CategoryResult::Now(now)) = now else {
            panic!("{now:?}");
        };
        assert_eq!(now.colour, colour);
    }

    let delete = work("Work/Plans", CategoryTask::Delete(made.server_id.clone()));
    for _ in 0..2 {
        let gone = mailbox.change_category(&delete).await.unwrap();
        assert!(matches!(gone, CategorySent::Result(CategoryResult::Gone)));
    }
    let task = CategoryTask::Recolour(made.server_id, blue);
    let gone = mailbox
        .change_category(&work("Work/Plans", task))
        .await
        .unwrap();
    assert!(matches!(gone, CategorySent::Result(CategoryResult::Gone)));
    let read = mailbox
        .change_category(&work("Trip", CategoryTask::ReadList))
        .await
        .unwrap();
    assert!(matches!(read, CategorySent::List(list, None) if list.len() == 1));
}

#[tokio::test]
async fn a_change_of_labels_can_fail() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let create = work("Trip", CategoryTask::Create(CategoryColour::NONE));
    // Nobody knows whether it was made: the list is read before it is tried again.
    gmail.fail("POST labels", 1, Fault::LostAnswer);
    let error = mailbox.change_category(&create).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(mailbox.categories().await.unwrap().len(), 1);

    let task = CategoryTask::Recolour("Label_5".parse().unwrap(), CategoryColour::NONE);
    gmail.fail("PATCH labels", 9, Fault::status(500, "backendError"));
    let failing = mailbox.change_category(&work("Trip", task)).await.unwrap();
    assert!(matches!(
        failing,
        CategorySent::Result(CategoryResult::Failing)
    ));
}

/// my-mail made it by the old way in, so it is ours by its name this once; from here on by its id.
#[tokio::test]
async fn the_label_of_the_old_way_in_is_ours() {
    let gmail = FakeGmail::start().await;
    let ours = gmail.add_label(SNOOZED);
    gmail.add_label("Trip");
    let mailbox = mailbox(&gmail);
    for _ in 0..2 {
        let found = mailbox.own_client(Some(SNOOZED)).await.unwrap();
        assert_eq!(found.places.len(), 7);
        let last = found.places.last().unwrap();
        assert_eq!(last.server_id.as_str(), ours.as_str());
        let names: Vec<_> = found
            .labels
            .iter()
            .map(|label| label.name.as_str())
            .collect();
        assert_eq!(names, ["Trip"]);
    }
    // Nothing was ever snoozed: a label of that name is the user's.
    for none in [None, Some("Not there"), Some("INBOX")] {
        let found = mailbox.own_client(none).await.unwrap();
        assert_eq!((found.places.len(), found.labels.len()), (6, 2), "{none:?}");
    }
}
