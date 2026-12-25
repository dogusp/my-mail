//! The list of folders, and making, renaming and removing them.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{BARE, CONDSTORE, EVERYTHING, Fake, PLAIN, Trick, inbox, named};
use my_mail_imap::{ErrorKind, Role, ServerFolder};

fn find<'a>(folders: &'a [ServerFolder], name: &str) -> &'a ServerFolder {
    folders
        .iter()
        .find(|folder| folder.name.to_text() == name)
        .unwrap()
}

#[tokio::test]
async fn folders_have_roles_and_counts() {
    for capabilities in [EVERYTHING, CONDSTORE, PLAIN, BARE] {
        let fake = Fake::with_mails(capabilities, 3);
        fake.state()
            .folders
            .insert("Level".to_owned(), common::Folder::new("\\Noselect"));
        let mut connection = fake.connect().await;
        let folders = connection.folders().await.unwrap();
        assert_eq!(folders.len(), 5);
        assert_eq!(find(&folders, "INBOX").role, Some(Role::Inbox));
        assert_eq!(find(&folders, "Trash").role, Some(Role::Trash));
        assert!(!find(&folders, "Level").selectable);
        let archive = find(&folders, "Archive");
        let status = match &archive.status {
            Some(status) => status.clone(),
            None => connection.folder_status(&archive.name).await.unwrap(),
        };
        assert_eq!((status.messages, status.unseen), (Some(0), Some(0)));
        assert_eq!(archive.status.is_some(), capabilities == EVERYTHING);
        assert_eq!(archive.subscribed.is_some(), capabilities == EVERYTHING);
        let error = connection
            .folder_status(&named("Nowhere"))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound);
    }
}

/// `STATUS` is never sent for the folder that is open, and its counts are the same all the same.
#[tokio::test]
async fn the_open_folder_is_counted_too() {
    for capabilities in [EVERYTHING, CONDSTORE, PLAIN, BARE] {
        for name in ["INBOX", "Archive"] {
            let fake = Fake::new(capabilities);
            fake.folder(name, |folder| {
                for number in 1..=3 {
                    folder.add(&common::mail(number));
                }
                folder.flag(2, "\\Seen", true);
            });
            let mut connection = fake.connect().await;
            let name = named(name);
            connection.open(&name).await.unwrap();
            // Another program adds one meanwhile.
            fake.folder(&name.to_text(), |folder| folder.add(&common::mail(4)));
            let status = connection.folder_status(&name).await.unwrap();
            assert_eq!((status.messages, status.unseen), (Some(4), Some(3)));
            assert_eq!(status.uid_next, Some(common::uid(5)), "{capabilities}");
            assert_eq!(status.uid_validity, Some(common::validity(7)));
        }
    }
}

#[tokio::test]
async fn an_extended_list_that_is_refused_is_asked_for_plainly() {
    let fake = Fake::new(EVERYTHING);
    fake.trick("LIST", Trick::Say("{tag} BAD what\r\n".to_owned()));
    let mut connection = fake.connect().await;
    assert_eq!(connection.folders().await.unwrap().len(), 4);
    assert_eq!(connection.folders().await.unwrap().len(), 4);
    assert_eq!(fake.count("RETURN"), 1);
}

#[tokio::test]
async fn other_peoples_folders_are_left_out() {
    let fake = Fake::new(CONDSTORE);
    {
        let mut state = fake.state();
        state.namespace =
            r#"(("INBOX/" "/")) (("user/" "/")) (("shared/" "/")("" "/"))"#.to_owned();
        for name in ["INBOX/a", "user/bo", "shared/x", "sharedness"] {
            state
                .folders
                .insert(name.to_owned(), common::Folder::new(""));
        }
    }
    let mut connection = fake.connect().await;
    let folders = connection.folders().await.unwrap();
    let names: Vec<String> = folders.iter().map(|folder| folder.name.to_text()).collect();
    assert_eq!(
        names,
        [
            "Archive",
            "Drafts",
            "INBOX",
            "INBOX/a",
            "Trash",
            "sharedness"
        ]
    );
    // New folders go where this server wants them.
    let name = connection.new_folder_name(None, "Work").await.unwrap();
    assert_eq!(name.to_text(), "INBOX/Work");
    let name = connection
        .new_folder_name(Some(find(&folders, "Archive")), "2026")
        .await
        .unwrap();
    assert_eq!(name.to_text(), "Archive/2026");
    for leaf in ["", "a/b", "a*"] {
        assert!(connection.new_folder_name(None, leaf).await.is_err());
    }
}

#[tokio::test]
async fn a_folder_is_made_renamed_and_removed() {
    let fake = Fake::new(EVERYTHING);
    let mut connection = fake.connect().await;
    connection
        .create_folder(&named("Sent"), Some(Role::Sent))
        .await
        .unwrap();
    assert_eq!(
        fake.folder("Sent", |sent| sent.attributes.clone()),
        "\\Sent"
    );
    let error = connection
        .create_folder(&named("Sent"), None)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);

    // The open folder is closed first, without removing what is marked in it.
    connection.open(&named("Sent")).await.unwrap();
    connection
        .rename_folder(&named("Sent"), &named("Gone out"))
        .await
        .unwrap();
    assert_eq!(fake.count("UNSELECT"), 1);
    connection.open(&named("Gone out")).await.unwrap();
    connection.delete_folder(&named("Gone out")).await.unwrap();
    let error = connection
        .delete_folder(&named("Gone out"))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!fake.state().folders.contains_key("Gone out"));

    for result in [
        connection.delete_folder(&inbox()).await,
        connection.rename_folder(&inbox(), &named("x")).await,
        connection.rename_folder(&named("Archive"), &inbox()).await,
    ] {
        assert!(result.is_err());
    }

    // Without UNSELECT another folder is opened instead.
    let fake = Fake::new(BARE);
    let mut connection = fake.connect().await;
    connection.open(&named("Trash")).await.unwrap();
    connection.delete_folder(&named("Trash")).await.unwrap();
    assert_eq!(connection.open_folder().unwrap().name, inbox());
}

#[tokio::test]
async fn a_folder_made_without_an_answer_is_unknown() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    fake.trick("CREATE", Trick::DoAndCut);
    let error = connection
        .create_folder(&named("New"), None)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert!(fake.state().folders.contains_key("New"));
}

#[tokio::test]
async fn the_server_says_whether_the_top_is_in_the_inbox() {
    for (namespace, is_inside) in [
        (r#"(("" "/")) NIL NIL"#, false),
        (r#"(("INBOX/" "/")) NIL (("" "/"))"#, true),
        (r#"(("inbox." ".")) NIL NIL"#, true),
        (r#"(("INBOX" NIL)) NIL NIL"#, false),
        (r#"(("Mail/" "/")) NIL NIL"#, false),
        (r#"(("INBOX/Mail/" "/")) NIL NIL"#, false),
        ("NIL NIL NIL", false),
    ] {
        let fake = Fake::new(EVERYTHING);
        namespace.clone_into(&mut fake.state().namespace);
        let mut connection = fake.connect().await;
        assert_eq!(
            connection.is_top_in_inbox().await.unwrap(),
            is_inside,
            "{namespace}"
        );
    }
    let mut connection = Fake::new("IMAP4rev1 AUTH=PLAIN").connect().await;
    assert!(!connection.is_top_in_inbox().await.unwrap());
}
