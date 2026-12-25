//! The same against a real server on this computer. Not run by default; `tests/servers.sh` starts one after another.

use my_mail_imap::{Flag, NewMessage};
use my_mail_store::{
    Answer, DeletionResult, DeletionWork, FolderTask, FolderWork, MessageWork, SeenIn, Send, Sent,
};

use super::real::{self, Fixed};
use super::*;
use crate::imap::ids::Mark;

/// A new start of my-mail at the server the script started.
pub(super) async fn mailbox() -> ImapMailbox {
    let (server, tls) = real::server().await;
    let credentials = AnyCredentials::new(Fixed::of(&real::var("MY_MAIL_IMAP_USER")));
    let client = ImapClient::new(server, tls, credentials, None);
    ImapMailbox::new(client, Capabilities::IMAP)
}

async fn add(connection: &mut Connection, folder: &MailboxName, number: u32, flags: &[Flag]) {
    let raw = format!(
        "Message-ID: <{number}@example.org>\r\nFrom: Bo <bo@example.org>\r\n\
         Subject: number {number}\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\
         Content-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n\
         <p>Hello <b>number</b> {number}, caf=C3=A9</p>\r\n--b\r\n\
         Content-Type: application/pdf; name=a.pdf\r\n\
         Content-Disposition: attachment; filename=a.pdf\r\n\r\nx\r\n--b--\r\n"
    );
    let mut source = raw.as_bytes();
    let new = NewMessage {
        source: &mut source,
        size: raw.len() as u64,
        flags,
        date: None,
    };
    connection.append(folder, new).await.unwrap();
}

fn uids(range: std::ops::RangeInclusive<u32>) -> UidSet {
    range
        .map(|uid| my_mail_imap::Uid::new(uid).unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_folder_is_read_and_followed() {
    let name = MailboxName::new("Entwürfe 7").unwrap();
    let elsewhere = mailbox().await;
    let mut other = elsewhere.connection().await.unwrap();
    other.create_folder(&name, None).await.unwrap();
    for number in 1..=130 {
        add(&mut other, &name, number, &[]).await;
    }
    let mine = mailbox().await;
    let mut holder = Holder::default();
    holder.folders(&mine).await.unwrap();
    assert_eq!(holder.role("Inbox"), FolderRole::Inbox);
    let token = holder.token("Entwürfe 7");
    assert_eq!(holder.named("Entwürfe 7").total, 130);
    assert_eq!(holder.round(&mine, &token).await.unwrap(), 2);
    holder.round(&mine, &token).await.unwrap();
    assert_eq!(holder.messages.len(), 130);
    for message in holder.messages.values() {
        assert!(message.preview.as_str().starts_with("Hello number"));
        assert!(message.preview.as_str().ends_with("café"));
        assert!(message.has_attachments && !message.read);
    }

    // Another program: read, flagged, given a category, removed, and new mail.
    let validity = other.open(&name).await.unwrap().validity;
    let at = FolderRef {
        name: &name,
        validity,
    };
    let word = my_mail_imap::Keyword::of_name("Follow up").unwrap();
    for (range, flag) in [
        (1..=3, Flag::Seen),
        (2..=2, Flag::Flagged),
        (3..=3, Flag::Keyword(word)),
    ] {
        let changed = other.change_flags(at, &uids(range), &[flag], true).await;
        changed.unwrap();
    }
    let target = MailboxName::new("Elsewhere").unwrap();
    other.create_folder(&target, None).await.unwrap();
    let moved = other.move_messages(at, &uids(10..=19), &target).await;
    assert!(moved.unwrap().error.is_none());
    add(&mut other, &name, 131, &[Flag::Seen]).await;

    // One goes on, and one starts anew with what is stored.
    let again = mailbox().await;
    again.paths().renew(holder.paths.clone());
    for mailbox in [mine, again] {
        let mut holder = holder.clone();
        holder.round(&mailbox, &token).await.unwrap();
        holder.round(&mailbox, &token).await.unwrap();
        let state = holder.state();
        assert_eq!(state.len(), 121);
        assert_eq!(state[0], (1, true, false, vec![]));
        assert_eq!(state[1], (2, true, true, vec![]));
        assert_eq!(state[2], (3, true, false, vec!["Follow up".to_owned()]));
        assert_eq!(state[3], (4, false, false, vec![]));
        assert_eq!(state[120].0, 131);
        assert!(state[120].1);
        holder.folders(&mailbox).await.unwrap();
        // Without UIDPLUS those that were moved stay behind, marked as deleted, and the server counts them.
        let total = holder.named("Entwürfe 7").total;
        let counted = if mailbox.capabilities().delete_forever {
            121
        } else {
            131
        };
        assert_eq!(total, counted);
        assert_eq!(holder.named("Elsewhere").total, 10);
    }
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn what_the_user_does_is_done() {
    let elsewhere = mailbox().await;
    let mut other = elsewhere.connection().await.unwrap();
    // The separator is the server's.
    let delimiter = other.folders().await.unwrap()[0].delimiter.unwrap();
    let names = ["Acts", "Acts/Inner", "Acts target"]
        .map(|name| MailboxName::new(&name.replace('/', &delimiter.to_string())).unwrap());
    for name in &names {
        other.create_folder(name, None).await.unwrap();
    }
    for number in 1..=4 {
        add(&mut other, &names[0], number, &[]).await;
    }
    let mine = mailbox().await;
    let mut holder = Holder::default();
    holder.folders(&mine).await.unwrap();
    let (from, target) = (holder.token("Acts"), holder.token("Acts target"));
    let inner = holder.token("Inner");
    holder.round(&mine, &from).await.unwrap();
    let ids: Vec<ServerId> = holder
        .messages
        .values()
        .map(|message| message.server_id.clone())
        .collect();
    let old = holder.messages[ids[1].as_str()].clone();
    let category = my_mail_model::CategoryName::new("Follow up").unwrap();
    let work = MessageWork {
        message: my_mail_model::MessageId::from_raw(1).unwrap(),
        server_id: ids[1].clone(),
        sends: vec![
            Send::Read(true),
            Send::Categories {
                add: vec![category.clone()],
                remove: Vec::new(),
                all: vec![category.clone()],
            },
            Send::Move {
                folder: FolderId::from_raw(1).unwrap(),
                server_id: target.clone(),
                places: None,
            },
        ],
    };
    let sent = mine.act(vec![work]).await.unwrap();
    assert!(sent.stopped.is_none());
    let [Sent::Done, Sent::Done, Sent::Moved(new)] = &sent.report[0].1[..] else {
        panic!("{sent:?}");
    };
    // As after a new start and a lost answer: the server keeps the date and the size of what it moves.
    let again = mailbox().await;
    again.paths().renew(holder.paths.clone());
    let who = Identity {
        internet_id: my_mail_model::InternetId::new("<2@example.org>").unwrap(),
        received_at: old.received_at,
        size: old.size.unwrap(),
    };
    let answers = again.ask(vec![(ids[1].clone(), Some(who))]).await.unwrap();
    let crate::changes::Told::Is(Answer::There(message, _)) = &answers[0].1 else {
        panic!("{answers:?}");
    };
    assert_eq!(message.server_id, *new);
    assert!(message.read);
    assert_eq!(message.categories, [category]);

    // Gone for good, where the server can do that to one message alone.
    let deletion = DeletionWork {
        server_id: ids[0].clone(),
        folders: vec![SeenIn {
            folder: from.clone(),
            bin: Some(from.clone()),
        }],
        facts: None,
    };
    let deleted = mine.delete_forever(vec![deletion]).await;
    if mine.capabilities().delete_forever {
        assert_eq!(deleted.results[0].1, DeletionResult::Gone);
    } else {
        assert!(matches!(deleted.results[0].1, DeletionResult::Refused(..)));
    }

    // A rename takes along what is inside.
    let rename = FolderWork {
        folder: FolderId::from_raw(1).unwrap(),
        task: FolderTask::Change {
            server_id: from.clone(),
            name: Some(my_mail_model::FolderName::new("Acted")),
            parent: None,
            to_deleted_items: false,
        },
        unsure: false,
    };
    let sent = mine.change_folder(&rename).await.unwrap();
    let crate::changes::FolderSent::At(_, paths) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(paths.len(), 2);
    holder.paths.extend(paths);
    mine.paths().renew(holder.paths.clone());
    holder.folders(&mine).await.unwrap();
    assert_eq!(holder.token("Acted"), from);
    assert_eq!(holder.token("Inner"), inner);
    assert_eq!(holder.named("Inner").parent, Some(from));
}

/// Bodies, files, search, drafts and the copy in Sent.
/// The same version of a draft, which is both the new one and the old one.
async fn saved_again_it_stays(
    mailbox: &ImapMailbox,
    folder: &ServerId,
    draft: &OwnCopy,
    at: &Kept,
) {
    for was_tried in [false, true] {
        let same = super::keeping::save(mailbox, folder, Some(draft), 2, was_tried)
            .await
            .unwrap();
        assert_eq!((&same.new, same.old), (at, OldDraft::Same));
    }
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn what_is_written_is_read_and_found() {
    let mine = mailbox().await;
    let folder = MailboxName::new("Kept").unwrap();
    let kinds = super::reading::kinds();
    {
        let mut connection = mine.client().connection().await.unwrap();
        connection.create_folder(&folder, None).await.unwrap();
        for raw in &kinds {
            let new = NewMessage {
                source: &mut raw.as_slice(),
                size: raw.len() as u64,
                flags: &[],
                date: None,
            };
            connection.append(&folder, new).await.unwrap();
        }
    }
    let mut holder = Holder::default();
    holder.folders(&mine).await.unwrap();
    let kept = holder.token("Kept");
    holder.round(&mine, &kept).await.unwrap();
    let mut ids: Vec<ServerId> = holder
        .messages
        .values()
        .map(|message| message.server_id.clone())
        .collect();
    ids.sort_by_key(|id| MessageAt::read(id).unwrap().uid);
    assert_eq!(ids.len(), kinds.len());
    for (id, raw) in ids.iter().zip(&kinds) {
        let text = String::from_utf8_lossy(raw);
        let body = mine.body(id).await.unwrap().unwrap();
        assert_eq!(
            body.content,
            super::reading::as_a_whole(raw).content,
            "{text}"
        );
        let mut whole = Vec::new();
        mine.download(id, None, &mut whole, 1_000_000, |_| ())
            .await
            .unwrap();
        assert_eq!(&whole, raw);
        let whole = my_mail_mime::Mime::read(raw.clone()).unwrap();
        for file in mine.attachments(id).await.unwrap() {
            let mut out = Vec::new();
            mine.download(id, Some(&file.server_id), &mut out, 1_000_000, |_| ())
                .await
                .unwrap();
            let part = whole
                .part(&file.server_id.as_str().parse().unwrap())
                .unwrap();
            assert_eq!(out, part.decode(), "{} of {text}", file.server_id);
            assert_eq!(part.file_name(), file.file_name);
        }
    }

    // Words of the text itself: GreenMail does not look into the header of an attached mail, as Dovecot does.
    let found = super::searching::search(&mine, "\"list's footer\"", Some(&kept))
        .await
        .unwrap();
    assert_ne!(found.messages, []);
    let found = super::searching::search(&mine, "subject:parts has:attachment", None)
        .await
        .unwrap();
    assert!(
        found
            .messages
            .iter()
            .all(|placed| placed.message.has_attachments)
    );
    assert!(!found.messages.is_empty() && !found.is_cut);
    let none = super::searching::search(&mine, "subject:parts after:2026-03-01 is:flagged", None)
        .await
        .unwrap();
    assert_eq!(none.messages, []);

    // A draft, its next version, and the same once more; then the copy of what was sent.
    let first = super::keeping::save(&mine, &kept, None, 1, false)
        .await
        .unwrap();
    let old = super::keeping::copy(&super::keeping::placed(&first.new), 1);
    let second = super::keeping::save(&mine, &kept, Some(&old), 2, false)
        .await
        .unwrap();
    assert_eq!(second.old, OldDraft::Removed);
    let again = super::keeping::save(&mine, &kept, Some(&old), 2, true)
        .await
        .unwrap();
    assert_eq!((&again.new, again.old), (&second.new, OldDraft::Gone));
    let new = super::keeping::copy(&super::keeping::placed(&second.new), 2);
    saved_again_it_stays(&mine, &kept, &new, &second.new).await;
    assert_eq!(mine.remove_draft(&new).await.unwrap(), OldDraft::Removed);
    let sent = super::keeping::file(&mine, &kept, false).await.unwrap();
    assert_eq!(
        super::keeping::file(&mine, &kept, true).await.unwrap(),
        sent
    );
    let message = mine
        .message(&super::keeping::placed(&sent))
        .await
        .unwrap()
        .unwrap();
    assert!(message.message.read && !message.message.draft);
}

/// A folder is removed and made again under its name, with the same draft in it, which has another number then. And the open folder is
/// counted.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_draft_in_a_folder_numbered_anew_is_one_message() {
    use super::keeping::{copy, draft, placed, save};
    let elsewhere = mailbox().await;
    let mut other = elsewhere.connection().await.unwrap();
    let name = MailboxName::new("Numbered anew").unwrap();
    other.create_folder(&name, None).await.unwrap();
    add(&mut other, &name, 1, &[]).await;
    let before = other.open(&name).await.unwrap().validity;
    let status = other.folder_status(&name).await.unwrap();
    assert_eq!((status.messages, status.unseen), (Some(1), Some(1)));

    let mine = mailbox().await;
    let mut holder = Holder::default();
    holder.folders(&mine).await.unwrap();
    let token = holder.token("Numbered anew");
    let first = save(&mine, &token, None, 1, false).await.unwrap();
    let old = copy(&placed(&first.new), 1);
    mine.client().reset();
    other.delete_folder(&name).await.unwrap();
    other.create_folder(&name, None).await.unwrap();
    for version in [1, 2] {
        let raw = draft(version);
        let new = NewMessage {
            source: &mut raw.as_slice(),
            size: raw.len() as u64,
            flags: &[Flag::Draft, Flag::Seen],
            date: None,
        };
        other.append(&name, new).await.unwrap();
    }
    assert_ne!(other.open(&name).await.unwrap().validity, before);

    let StillThere::There(now) = mine.is_there(&old).await.unwrap() else {
        panic!("it is there");
    };
    assert_ne!(now.server_id, old.server_id);
    let again = save(&mine, &token, Some(&old), 1, false).await.unwrap();
    assert_eq!(
        (again.new, again.old),
        (Kept::There(now.clone()), OldDraft::Same)
    );
    assert_eq!(mine.remove_old(&old, &now).await.unwrap(), OldDraft::Same);
    let second = copy(&token, 2);
    let look = mine.find_own(&token, &second.internet_id, second.size);
    let OwnLook::There(newer) = look.await.unwrap() else {
        panic!("the other version is there");
    };
    assert_eq!(
        mine.remove_old(&old, &newer).await.unwrap(),
        OldDraft::Removed
    );
    assert_eq!(mine.is_there(&now).await.unwrap(), StillThere::Gone);
    let left = mine.is_there(&newer).await.unwrap();
    assert_eq!(left, StillThere::There(newer));
}

/// Another program takes a message away while my-mail has the folder open: what the user did is not said to be done.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_change_of_a_message_that_just_went_is_not_said_to_be_done() {
    let elsewhere = mailbox().await;
    let mut other = elsewhere.connection().await.unwrap();
    let names = ["Raced", "Raced to", "Raced target"].map(|name| MailboxName::new(name).unwrap());
    for name in &names {
        other.create_folder(name, None).await.unwrap();
    }
    for number in 1..=4 {
        add(&mut other, &names[0], number, &[]).await;
    }
    let mine = mailbox().await;
    let mut holder = Holder::default();
    holder.folders(&mine).await.unwrap();
    let from = holder.token("Raced");
    holder.round(&mine, &from).await.unwrap();
    let mut messages: Vec<RemoteMessage> = holder.messages.values().cloned().collect();
    messages.sort_by_key(|message| MessageAt::read(&message.server_id).unwrap().uid);
    let to = |name: &str| Send::Move {
        folder: FolderId::from_raw(1).unwrap(),
        server_id: holder.token(name),
        places: None,
    };
    let act = async |message: &RemoteMessage, send: Send| {
        let work = MessageWork {
            message: my_mail_model::MessageId::from_raw(1).unwrap(),
            server_id: message.server_id.clone(),
            sends: vec![send],
        };
        let sent = mine.act(vec![work]).await.unwrap();
        assert!(sent.stopped.is_none());
        sent.report.into_iter().next().unwrap().1.remove(0)
    };
    // The connection has the folder open, and has seen them all.
    assert_eq!(act(&messages[0], Send::Read(true)).await, Sent::Done);
    for (message, send) in messages[1..3]
        .iter()
        .zip([Send::Read(true), to("Raced target")])
    {
        let at = MessageAt::read(&message.server_id).unwrap();
        let folder = FolderRef {
            name: &names[0],
            validity: at.validity,
        };
        let taken = other
            .move_messages(folder, &UidSet::from(at.uid), &names[1])
            .await
            .unwrap();
        assert_eq!(taken.done.len(), 1);
        if other.list_uids(folder).await.unwrap().contains(at.uid) {
            // This server can only mark it: a change of it is one of a message that is there.
            continue;
        }
        assert_eq!(act(message, send).await, Sent::Unknown);
        let number = message.subject.as_str().rsplit(' ').next().unwrap();
        let who = Identity {
            internet_id: my_mail_model::InternetId::new(&format!("<{number}@example.org>"))
                .unwrap(),
            received_at: message.received_at,
            size: message.size.unwrap(),
        };
        let asked = vec![(message.server_id.clone(), Some(who))];
        let answers = mine.ask(asked).await.unwrap();
        let crate::changes::Told::Is(Answer::There(found, _)) = &answers[0].1 else {
            panic!("{answers:?}");
        };
        let there = MessageAt::read(&found.server_id).unwrap().folder;
        assert_eq!(there, holder.token("Raced to"));
    }
}

/// At a server without `MOVE`: the copy is made, my-mail ends, and the message is marked before the next start. With what was written down the
/// question ends the move, and without it the move itself does.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn marks_go_with_a_message_whose_move_was_cut_off() {
    let first = mailbox().await;
    let mut other = first.connection().await.unwrap();
    if other.can(Feature::Move) {
        return;
    }
    let names = ["Cut off", "Cut target"].map(|name| MailboxName::new(name).unwrap());
    for name in &names {
        other.create_folder(name, None).await.unwrap();
    }
    for number in [31, 32] {
        add(&mut other, &names[0], number, &[Flag::Flagged]).await;
    }
    let mut holder = Holder::default();
    holder.folders(&first).await.unwrap();
    let (from, target) = (holder.token("Cut off"), holder.token("Cut target"));
    holder.round(&first, &from).await.unwrap();
    let old: Vec<RemoteMessage> = holder.messages.values().cloned().collect();
    let at = MessageAt::read(&old[0].server_id).unwrap();
    let folder = FolderRef {
        name: &names[0],
        validity: at.validity,
    };
    let status = other.folder_status(&names[1]).await.unwrap();
    let mark = Mark::new(status.uid_validity.unwrap(), status.uid_next.unwrap());
    let flags = my_mail_imap::Flags {
        flagged: true,
        ..Default::default()
    };
    let begun = Moving::new(target.clone(), Some(mark), Some(flags));
    let paper = super::begun::Paper::default();
    let id = &old[0].server_id;
    let text = begun.write(id);
    paper.texts.lock().unwrap().insert(id.clone(), text);

    let both = uids(1..=2);
    let copied = other.copy_messages(folder, &both, &names[1]).await.unwrap();
    assert!(copied.error.is_none(), "{copied:?}");
    let changes = [(Flag::Seen, true), (Flag::Flagged, false)];
    for (flag, set) in changes {
        let acted = other.change_flags(folder, &both, &[flag], set).await;
        assert!(acted.unwrap().error.is_none());
    }

    let again = mailbox().await.with_move_log(paper);
    again.paths().renew(holder.paths.clone());
    for (number, message) in [(31, &old[0]), (32, &old[1])] {
        let who = Identity {
            internet_id: my_mail_model::InternetId::new(&format!("<{number}@example.org>"))
                .unwrap(),
            received_at: message.received_at,
            size: message.size.unwrap(),
        };
        let id = message.server_id.clone();
        let answers = again.ask(vec![(id.clone(), Some(who))]).await.unwrap();
        let crate::changes::Told::Is(Answer::There(told, _)) = &answers[0].1 else {
            panic!("{answers:?}");
        };
        if number == 31 {
            assert!(told.server_id.as_str().starts_with(target.as_str()));
            continue;
        }
        assert_eq!(told.server_id, id);
        let work = super::acting::work(&id, vec![super::acting::to(&target)]);
        let sent = again.act(vec![work]).await.unwrap();
        assert!(matches!(sent.report[0].1[..], [Sent::Moved(_)]), "{sent:?}");
    }
    holder.cursor = None;
    holder.messages.clear();
    holder.round(&again, &target).await.unwrap();
    let marks = holder
        .messages
        .values()
        .map(|message| (message.read, message.flag));
    let is = (true, my_mail_model::FlagStatus::NotFlagged);
    assert_eq!(marks.collect::<Vec<_>>(), [is, is]);
    holder.cursor = None;
    holder.messages.clear();
    holder.round(&again, &from).await.unwrap();
    assert_eq!(holder.messages.len(), 0);
}
