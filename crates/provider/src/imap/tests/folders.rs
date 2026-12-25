//! The folder list: roles, names, tokens, counts.

use super::common::{BARE, EVERYTHING, Folder as Box_, PLAIN, Trick, mail};
use super::*;
use crate::error::ErrorKind;

fn add(fake: &Fake, names: &[&str]) {
    for name in names {
        fake.state()
            .folders
            .insert((*name).to_owned(), Box_::new(""));
    }
}

#[tokio::test(start_paused = true)]
async fn the_servers_word_on_what_a_folder_is_for_comes_first() {
    let fake = Fake::new(EVERYTHING);
    add(
        &fake,
        &["Papierkorb", "Sent", "Sent Items", "Work", "Work/Sent"],
    );
    let (_, holder, _) = ready(&fake).await;
    assert_eq!(holder.role("Inbox"), FolderRole::Inbox);
    assert_eq!(holder.role("Archive"), FolderRole::Archive);
    assert_eq!(holder.role("Trash"), FolderRole::DeletedItems);
    // Known by its name, and there is one with the role already.
    assert_eq!(holder.role("Papierkorb"), FolderRole::Regular);
    assert_eq!(holder.role("Sent Items"), FolderRole::Regular);
    let sent: Vec<&Folder> = holder
        .folders
        .iter()
        .filter(|folder| folder.role == FolderRole::SentItems)
        .collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].parent, None);
    let inner = holder
        .folders
        .iter()
        .find(|folder| folder.name.as_str() == "Sent" && folder.parent.is_some())
        .unwrap();
    assert_eq!(inner.parent, Some(holder.token("Work")));
}

#[tokio::test(start_paused = true)]
async fn names_in_other_languages_have_roles() {
    let fake = Fake::new(PLAIN);
    fake.state().folders.clear();
    add(
        &fake,
        &[
            "INBOX",
            "Gesendet",
            "Entw&APw-rfe",
            "Gel&APY-scht",
            "Spam",
            "Archiv",
        ],
    );
    let (_, holder, _) = ready(&fake).await;
    for (name, role) in [
        ("Gesendet", FolderRole::SentItems),
        ("Entwürfe", FolderRole::Drafts),
        ("Gelöscht", FolderRole::DeletedItems),
        ("Spam", FolderRole::JunkEmail),
        ("Archiv", FolderRole::Archive),
    ] {
        assert_eq!(holder.role(name), role, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn folders_inside_the_inbox_are_shown_beside_it() {
    let fake = Fake::new(BARE);
    fake.state().folders.clear();
    add(
        &fake,
        &["INBOX", "INBOX/Sent", "INBOX/Work", "INBOX/Work/Deep/Er"],
    );
    let (_, holder, _) = ready(&fake).await;
    assert_eq!(holder.role("Sent"), FolderRole::SentItems);
    assert_eq!(holder.named("Work").parent, None);
    // The level between is not listed.
    assert_eq!(holder.named("Deep/Er").parent, Some(holder.token("Work")));
    // One beside it, and the inbox is a folder like any other.
    add(&fake, &["Other"]);
    let (_, holder, inbox) = ready(&fake).await;
    assert_eq!(holder.named("Work").parent, Some(inbox));
}

#[tokio::test(start_paused = true)]
async fn only_what_changed_is_told() {
    for capabilities in [EVERYTHING, PLAIN] {
        let fake = Fake::with_mails(capabilities, 3);
        let (mailbox, mut holder, inbox) = ready(&fake).await;
        assert_eq!(holder.named("Inbox").total, 3);
        assert_eq!(holder.folders(&mailbox).await.unwrap(), 0);
        fake.inbox(|inbox| inbox.add(&mail(4)));
        assert_eq!(holder.folders(&mailbox).await.unwrap(), 1);
        assert_eq!(holder.named("Inbox").total, 4);
        // A new start: what the store has is told again only where it is different.
        let mailbox = super::mailbox(&fake).await;
        mailbox.paths().renew(holder.paths.clone());
        assert_eq!(holder.folders(&mailbox).await.unwrap(), 0);
        assert_eq!(holder.token("Inbox"), inbox);
        fake.state().folders.remove("Archive");
        assert_eq!(holder.folders(&mailbox).await.unwrap(), 1);
        assert_eq!(holder.folders.len(), 3);
    }
}

#[tokio::test(start_paused = true)]
async fn counting_one_by_one_takes_turns() {
    let fake = Fake::new(PLAIN);
    let names: Vec<String> = (0..25).map(|number| format!("F{number:02}")).collect();
    add(&fake, &names.iter().map(String::as_str).collect::<Vec<_>>());
    let (mailbox, mut holder, _) = ready(&fake).await;
    let asked = fake.count("STATUS");
    assert_eq!(asked, 29);
    for name in &names {
        fake.folder(name, |folder| folder.add(&mail(1)));
    }
    holder.folders(&mailbox).await.unwrap();
    assert_eq!(fake.count("STATUS") - asked, 11);
    holder.folders(&mailbox).await.unwrap();
    holder.folders(&mailbox).await.unwrap();
    for name in &names {
        assert_eq!(holder.named(name).total, 1, "{name}");
    }
}

/// A list with a lasting id for the folder "Work", which has the name given.
fn listed(name: &str, id: &str) -> Trick {
    Trick::Say(format!(
        "* LIST () \"/\" INBOX\r\n* LIST () \"/\" {name}\r\n\
         * STATUS INBOX (MESSAGES 0 UNSEEN 0 UIDNEXT 1 UIDVALIDITY 7 MAILBOXID (Fin))\r\n\
         * STATUS {name} (MESSAGES 0 UNSEEN 0 UIDNEXT 1 UIDVALIDITY 7 MAILBOXID ({id}))\r\n\
         {{tag}} OK done\r\n"
    ))
}

#[tokio::test(start_paused = true)]
async fn a_folder_renamed_elsewhere_stays_the_same_where_it_has_a_lasting_id() {
    let fake = Fake::new(&format!("{EVERYTHING} OBJECTID"));
    fake.trick("LIST", listed("Work", "F1"));
    let (mailbox, mut holder, _) = ready(&fake).await;
    let token = holder.token("Work");
    fake.trick("LIST", listed("Play", "F1"));
    assert_eq!(holder.folders(&mailbox).await.unwrap(), 1);
    assert_eq!(holder.token("Play"), token);
    assert_eq!(holder.folders.len(), 2);
    // Removed, and another one made of that name.
    fake.trick("LIST", listed("Play", "F2"));
    holder.folders(&mailbox).await.unwrap();
    assert_ne!(holder.token("Play"), token);
    assert_eq!(holder.folders.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_taken_for_new_or_gone_before_the_paths_are_known() {
    let fake = Fake::with_mails(EVERYTHING, 1);
    let (_, holder, inbox) = ready(&fake).await;
    let mailbox = super::mailbox(&fake).await;
    let (_, round) = mailbox.folder_round(None).await.unwrap();
    let error = mailbox
        .folder_changes(&round, &holder.folders, &mut Roles::default())
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    let error = mailbox.message_page(&inbox, None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
}

#[tokio::test(start_paused = true)]
async fn a_list_without_an_inbox_removes_nothing() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, mut holder, _) = ready(&fake).await;
    fake.trick("LIST", Trick::Say("{tag} OK done\r\n".to_owned()));
    let error = holder.folders(&mailbox).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(holder.folders.len(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_level_without_messages_and_a_view_of_other_folders_are_not_read() {
    let fake = Fake::new(EVERYTHING);
    fake.state()
        .folders
        .insert("Tree".to_owned(), Box_::new("\\Noselect"));
    fake.state()
        .folders
        .insert("Everything".to_owned(), Box_::new("\\All"));
    let (mailbox, holder, _) = ready(&fake).await;
    assert!(holder.named("Everything").hidden);
    let page = mailbox
        .message_page(&holder.token("Tree"), None)
        .await
        .unwrap();
    assert!(page.news.is_empty() && page.cursor.is_done());
    assert_eq!(fake.count("SELECT Tree"), 0);
}

/// A server that keeps the user's folders in the inbox and other people's beside it: the user's are at the top, and a role goes to one of theirs.
#[tokio::test(start_paused = true)]
async fn other_peoples_folders_beside_the_inbox_move_no_folder_of_the_user() {
    let fake = Fake::new(EVERYTHING);
    {
        let mut state = fake.state();
        state.namespace = r#"(("INBOX/" "/")) NIL (("" "/"))"#.to_owned();
        state.folders.retain(|name, _| name == "INBOX");
        for name in ["Archive", "INBOX/Archive", "INBOX/Work", "INBOX/Work/Deep"] {
            state.folders.insert(name.to_owned(), Box_::new(""));
        }
    }
    let (mailbox, mut holder, _) = ready(&fake).await;
    let archive = holder
        .folders
        .iter()
        .find(|folder| folder.role == FolderRole::Archive)
        .unwrap();
    let path = &holder.paths[&archive.server_id];
    assert!(path.contains("INBOX/Archive"), "{path}");
    let work = holder.named("Work");
    assert_eq!(work.parent, None);
    assert_eq!(holder.named("Deep").parent, Some(work.server_id.clone()));
    // What is made at the top is there in the answer, in the list, and for an import that looks for it.
    let name = my_mail_model::FolderName::new("New");
    let task = my_mail_store::FolderTask::Create {
        parent: None,
        name: name.clone(),
    };
    let made = my_mail_store::FolderWork {
        folder: FolderId::from_raw(1).unwrap(),
        task,
        unsure: false,
    };
    let sent = mailbox.change_folder(&made).await.unwrap();
    let crate::changes::FolderSent::At(my_mail_store::FolderResult::Made(made), _) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(made.parent, None);
    holder.folders(&mailbox).await.unwrap();
    assert_eq!(holder.named("New").parent, None);
    assert!(fake.state().folders.contains_key("INBOX/New"));
    let found = mailbox.find_put_folder(None, &name).await.unwrap().unwrap();
    let path = found.path.unwrap();
    assert!(path.contains("INBOX/New"), "{path}");
}
