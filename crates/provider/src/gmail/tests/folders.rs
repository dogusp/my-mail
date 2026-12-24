//! Labels as folders and as categories.

use my_mail_model::{
    CategoryColour, FailureReason, Folder, FolderId, FolderName, FolderRole, RemoteFolder,
};
use my_mail_store::{
    CategoryResult, CategoryTask, CategoryWork, FolderChange, FolderResult, SenderResult,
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
    let stored = |id: ServerId| Folder {
        id: FolderId::from_raw(1).unwrap(),
        account: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
        server_id: id,
        parent: None,
        name: FolderName::new("Old"),
        role: FolderRole::Regular,
        unread: 0,
        total: 0,
        hidden: false,
    };
    let kept = [
        stored("Label_7".parse().unwrap()),
        stored(ServerId::provisional(3)),
        stored("INBOX".parse().unwrap()),
    ];
    let changes = folder_changes(&listed, &kept, &mut roles).changes;
    assert_eq!(changes.len(), 7);
    assert_eq!(changes[0], FolderChange::Remove("Label_7".parse().unwrap()));
}

#[tokio::test]
async fn folders_and_senders_cannot_be_changed() {
    assert!(matches!(
        change_folder(),
        FolderSent::Result(FolderResult::Refused(FailureReason::NotAllowed, None))
    ));
    assert_eq!(
        change_sender(),
        SenderResult::Refused(FailureReason::NotAllowed, None)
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
