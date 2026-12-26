//! A Gmail account with an app password: its labels are followed, and one message is one message.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

use my_mail_imap::{GmailData, Role, ServerFolder};
use my_mail_model::{
    CategoryColour, CategoryName, FailureReason, FlagStatus, FolderName, Place, SNOOZED, SyncScope,
};
use my_mail_store::{
    Answer, CategoryResult, CategoryTask, CategoryWork, DeletionResult, DeletionWork,
    FolderAtGmail, FolderResult, FolderTask, FolderWork, MailFacts, OwnClientNeeds, SeenIn, Send,
    Sent,
};

use super::acting::{id, to, who, work};
use super::begun::Paper;
use super::common::{ALL_MAIL, BIN, DRAFTS, Folder as Box_, LABELLED, SENT, SPAM, Trick, mail};
use super::keeping::{self, copy, draft, name, placed, save};
use super::searching::search;
use super::sent::{look, ours};
use super::*;
use crate::changes::{CategorySent, FolderSent, Told};
use crate::error::ErrorKind;
use crate::imap::labelled::Labelled;

const INBOX: &str = "\\Inbox";

/// The folders my-mail shows, by the names they have in it.
const SHOWN: [&str; 6] = ["Inbox", "All Mail", "Drafts", "Sent Mail", "Spam", "Trash"];

/// What is held here of a mail: its places and its labels.
type Held = (BTreeSet<&'static str>, Vec<String>);

fn category(name: &str) -> CategoryName {
    CategoryName::new(name).unwrap()
}

fn word(place: Place) -> &'static str {
    match place {
        Place::Inbox => "inbox",
        Place::Sent => "sent",
        Place::Drafts => "drafts",
        Place::Spam => "spam",
        Place::Bin => "bin",
        Place::Snoozed => "snoozed",
    }
}

fn words(places: Places) -> BTreeSet<&'static str> {
    let all = Place::ALL.into_iter();
    all.filter(|place| places.contains(*place))
        .map(word)
        .collect()
}

fn held(places: &[&'static str], labels: &[&str]) -> Held {
    let labels = labels.iter().map(|&label| label.to_owned()).collect();
    (places.iter().copied().collect(), labels)
}

impl Holder {
    /// The mails that are here, by the number in their subjects.
    fn mails(&self) -> BTreeMap<u32, Held> {
        let mut mails = BTreeMap::new();
        for (id, message) in &self.messages {
            let mut labels: Vec<String> = message
                .categories
                .iter()
                .map(|one| one.as_str().to_owned())
                .collect();
            labels.sort();
            let number = number(message);
            let held = (words(self.places[id]), labels);
            assert!(
                mails.insert(number, held).is_none(),
                "{number} is here twice"
            );
        }
        mails
    }

    /// The folder for snoozed messages, as the store has noted it.
    fn snoozed(&self) -> Option<&ServerId> {
        let ours = self.folders.iter().find(|one| one.name.as_str() == SNOOZED);
        ours.map(|one| &one.server_id)
    }

    fn id_of(&self, mail: u32) -> ServerId {
        let mut all = self.messages.values();
        let found = all.find(|message| number(message) == mail);
        found
            .unwrap_or_else(|| panic!("no {mail}"))
            .server_id
            .clone()
    }
}

/// Every mail of the scripted server has its number in its `Message-ID`, and in its subject.
fn number(message: &RemoteMessage) -> u32 {
    let subject = message.subject.as_str();
    let digits: String = subject.chars().filter(char::is_ascii_digit).collect();
    digits.parse().unwrap_or_else(|_| panic!("{subject}"))
}

/// Every connection is new, and nothing is in memory: my-mail was started again.
async fn once_more(fake: &Fake, holder: &Holder) -> ImapMailbox {
    let passwords = Arc::new(Passwords::new(&[PASSWORD]));
    let client = fake.client_with(AnyCredentials::new(passwords)).await;
    let can = Capabilities {
        sync_scope: SyncScope::Mailbox,
        tags: Tags::Labels,
        ..Capabilities::IMAP
    };
    let mailbox = ImapMailbox::new(client, can);
    mailbox.learn_snoozed(holder.snoozed());
    mailbox.paths().renew(holder.paths.clone());
    mailbox
}

async fn only(mailbox: &ImapMailbox, server_id: &ServerId, send: Send) -> Sent {
    let acted = mailbox
        .act(vec![work(server_id, vec![send])])
        .await
        .unwrap();
    assert!(acted.stopped.is_none(), "{acted:?}");
    acted.report.into_iter().next().unwrap().1.remove(0)
}

fn labels(add: &[&str], remove: &[&str]) -> Send {
    let names = |names: &[&str]| names.iter().map(|name| category(name)).collect();
    Send::Categories {
        add: names(add),
        remove: names(remove),
        all: names(add),
    }
}

/// What the store does with the answer to a new folder.
async fn snoozed(mailbox: &ImapMailbox, holder: &mut Holder) -> ServerId {
    let made = mailbox.change_folder(&make(SNOOZED)).await.unwrap();
    is_made(holder, mailbox, made)
}

fn make(name: &str) -> FolderWork {
    FolderWork {
        folder: FolderId::from_raw(9).unwrap(),
        task: FolderTask::Create {
            parent: None,
            name: FolderName::new(name),
        },
        unsure: false,
    }
}

fn is_made(holder: &mut Holder, mailbox: &ImapMailbox, made: FolderSent) -> ServerId {
    let FolderSent::At(FolderResult::Made(folder), paths) = made else {
        panic!("{made:?}");
    };
    assert_eq!((folder.name.as_str(), &folder.parent), (SNOOZED, &None));
    holder.paths.extend(paths);
    holder.folders.push(Folder {
        id: FolderId::from_raw(9).unwrap(),
        account: AccountId::from_bytes([1; 16]).unwrap(),
        server_id: folder.server_id.clone(),
        parent: None,
        name: folder.name,
        role: folder.role,
        unread: 0,
        total: 0,
        hidden: false,
    });
    mailbox.learn_snoozed(holder.snoozed());
    mailbox.paths().renew(holder.paths.clone());
    folder.server_id
}

fn at(fake: &Fake, id: u32) -> (String, Vec<String>) {
    fake.whereabouts(id).unwrap_or_else(|| panic!("no {id}"))
}

fn is(folder: &str, labels: &[&str]) -> (String, Vec<String>) {
    let labels = labels.iter().map(|&label| label.to_owned()).collect();
    (folder.to_owned(), labels)
}

// ----- What there is -----

#[tokio::test(start_paused = true)]
async fn the_folders_are_gmails_and_the_labels_are_categories() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX, "Travel"]);
    fake.deliver(ALL_MAIL, 2, &["\\Sent"]);
    fake.deliver(ALL_MAIL, 3, &["Work/Plans"]);
    fake.deliver(ALL_MAIL, 4, &[]);
    fake.deliver(SPAM, 5, &[]);
    let (mailbox, holder, _) = ready(&fake).await;
    let can = mailbox.capabilities();
    assert_eq!(
        (can.sync_scope, can.tags),
        (SyncScope::Mailbox, Tags::Labels)
    );
    let mut names: Vec<&str> = holder.folders.iter().map(|one| one.name.as_str()).collect();
    names.sort_unstable();
    let mut shown = SHOWN;
    shown.sort_unstable();
    assert_eq!(names, shown);
    assert!(
        holder
            .folders
            .iter()
            .all(|one| one.parent.is_none() && !one.hidden)
    );
    for (name, role, total) in [
        ("Inbox", FolderRole::Inbox, 1),
        ("Sent Mail", FolderRole::SentItems, 1),
        ("Drafts", FolderRole::Drafts, 0),
        ("Spam", FolderRole::JunkEmail, 1),
        ("Trash", FolderRole::DeletedItems, 0),
        // Without what is in another place.
        ("All Mail", FolderRole::Archive, 2),
    ] {
        let folder = holder.named(name);
        assert_eq!((folder.role, folder.total), (role, total), "{name}");
    }
    let list = mailbox.categories().await.unwrap();
    let names: Vec<&str> = list.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["Travel", "Travel/K\u{f6}ln", "Work/Plans"]);
    assert!(list.iter().all(|one| one.colour == CategoryColour::NONE));
    let ids: BTreeSet<&str> = list.iter().map(|one| one.server_id.as_str()).collect();
    assert_eq!(ids.len(), 3);
}

/// A mail to oneself is in the Inbox and in Sent at once, and is taken off the archive once.
#[tokio::test(start_paused = true)]
async fn the_archive_counts_what_is_in_no_other_place() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX, "\\Sent"]);
    fake.deliver(ALL_MAIL, 2, &[INBOX, "\\Sent", "Travel"]);
    fake.deliver(ALL_MAIL, 3, &["Travel"]);
    fake.deliver(ALL_MAIL, 4, &[]);
    fake.deliver(ALL_MAIL, 5, &["\\Draft"]);
    fake.deliver(SPAM, 6, &[]);
    fake.state().flag_at_gmail(4, "\\Seen", true);
    let (mailbox, mut holder, _) = ready(&fake).await;
    let archive = |holder: &Holder| {
        let folder = holder.named("All Mail");
        (folder.unread, folder.total)
    };
    let asked = |fake: &Fake| {
        let state = fake.state();
        let searches = state.commands.iter();
        searches.filter(|one| one.starts_with("UID SEARCH")).count()
    };
    assert_eq!(archive(&holder), (1, 2));
    assert_eq!(asked(&fake), 2);

    // Nothing changed: it is not asked again.
    holder.folders(&mailbox).await.unwrap();
    assert_eq!((archive(&holder), asked(&fake)), ((1, 2), 2));

    // One is put away.
    {
        let mut state = fake.state();
        state.relabel(1, INBOX, false);
        state.relabel(1, "\\Sent", false);
    }
    holder.folders(&mailbox).await.unwrap();
    assert_eq!((archive(&holder), asked(&fake)), ((2, 3), 4));

    // What is snoozed is in a place of its own.
    let ours = snoozed(&mailbox, &mut holder).await;
    mailbox.learn_snoozed(Some(&ours));
    fake.state().relabel(3, SNOOZED, true);
    holder.folders(&mailbox).await.unwrap();
    assert_eq!(archive(&holder), (1, 2));
}

/// Gmail doesn't answer that question: the folders come all the same, and the counts of the others are taken off.
#[tokio::test(start_paused = true)]
async fn the_folders_come_without_an_answer_about_the_archive() {
    for trick in [Trick::Say("{tag} NO not now\r\n".to_owned()), Trick::Cut] {
        let fake = Fake::labelled();
        fake.deliver(ALL_MAIL, 1, &[INBOX, "\\Sent"]);
        fake.deliver(ALL_MAIL, 2, &[]);
        fake.deliver(ALL_MAIL, 3, &[]);
        fake.trick("UID SEARCH", trick);
        let (mailbox, mut holder, _) = ready(&fake).await;
        assert_eq!(holder.named("All Mail").total, 1);
        // The next round asks again.
        holder.folders(&mailbox).await.unwrap();
        assert_eq!(holder.named("All Mail").total, 2);
    }
}

/// The user can hide every folder from IMAP. Then nobody can say where a message is, and each folder is followed for itself.
#[tokio::test(start_paused = true)]
async fn without_one_of_gmails_folders_it_is_a_server_with_folders() {
    for hidden in [ALL_MAIL, SPAM, BIN, SENT, DRAFTS] {
        let fake = Fake::labelled();
        fake.state().labelled = false;
        let gone = fake.state().folders.remove(hidden).unwrap();
        let (mailbox, mut holder, inbox) = ready(&fake).await;
        assert_eq!(mailbox.capabilities().sync_scope, SyncScope::Folder);
        assert_ne!(mailbox.capabilities().tags, Tags::Labels, "{hidden}");
        assert!(
            holder
                .folders
                .iter()
                .any(|one| one.name.as_str() == "Travel")
        );
        let error = mailbox.categories().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(mailbox.mailbox_page(None).await.is_err());
        mailbox.message_page(&inbox, None).await.unwrap();

        // Shown again, the labels are no folders any more; and hidden again, they are.
        fake.state().folders.insert(hidden.to_owned(), gone);
        holder.folders(&mailbox).await.unwrap();
        assert_eq!(mailbox.capabilities().sync_scope, SyncScope::Mailbox);
        assert_eq!(holder.folders.len(), 6, "{hidden}");
        let error = mailbox.message_page(&inbox, None).await.unwrap_err();
        assert!(matches!(error, ProviderError::WrongScope(_)));
        fake.state().folders.remove(hidden);
        holder.folders(&mailbox).await.unwrap();
        let can = mailbox.capabilities();
        assert_eq!(can.sync_scope, SyncScope::Folder);
        assert_ne!(can.tags, Tags::Labels);
        assert!(holder.folders.len() > 6);
    }
    // A server that can't move in one step isn't trusted with it either.
    let fake = Fake::labelled();
    fake.state().labelled = false;
    fake.state().capabilities = LABELLED.replace(" MOVE", "");
    let (mailbox, ..) = ready(&fake).await;
    assert_eq!(mailbox.capabilities().sync_scope, SyncScope::Folder);
}

#[tokio::test(start_paused = true)]
async fn a_mail_with_several_labels_is_one_mail() {
    let fake = Fake::labelled();
    fake.deliver(
        ALL_MAIL,
        1,
        &[INBOX, "Travel", "Travel/K&APY-ln", "\\Important"],
    );
    fake.deliver(ALL_MAIL, 2, &["\\Sent", INBOX]);
    fake.deliver(ALL_MAIL, 3, &[]);
    fake.deliver(ALL_MAIL, 4, &["\\Draft"]);
    fake.deliver(SPAM, 5, &["Travel"]);
    fake.deliver(BIN, 6, &["Work/Plans"]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let expected = BTreeMap::from([
        (1, held(&["inbox"], &["Travel", "Travel/K\u{f6}ln"])),
        (2, held(&["inbox", "sent"], &[])),
        (3, held(&[], &[])),
        (4, held(&["drafts"], &[])),
        (5, held(&["spam"], &["Travel"])),
        (6, held(&["bin"], &["Work/Plans"])),
    ]);
    assert_eq!(holder.mails(), expected);
    let of = |mail: u32| &holder.messages[holder.id_of(mail).as_str()];
    // As the API writes it: 1,004.
    assert_eq!(of(4).conversation.as_ref().unwrap().as_str(), "3ec");
    assert!(of(4).draft && of(4).sent_at.is_none() && !of(1).draft);
    // Asked for alone it is the same.
    for mail in 1..=6 {
        let id = holder.id_of(mail);
        let alone = mailbox.message(&id).await.unwrap().unwrap();
        assert_eq!(alone.message.categories, of(mail).categories);
        let places = alone.place.unwrap().places().unwrap();
        assert_eq!(places, holder.places[id.as_str()]);
    }
}

#[tokio::test(start_paused = true)]
async fn what_changes_at_gmail_is_heard() {
    let fake = Fake::labelled();
    for mail in 1..=4 {
        fake.deliver(ALL_MAIL, mail, &[INBOX]);
    }
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let before = holder.id_of(1);
    {
        let mut state = fake.state();
        state.relabel(1, "Travel", true);
        state.relabel(1, INBOX, false);
        state.flag_at_gmail(2, "\\Seen", true);
        state.move_at_gmail(3, "INBOX", BIN);
        state.move_at_gmail(4, "INBOX", SPAM);
    }
    fake.deliver(ALL_MAIL, 5, &["Travel"]);
    holder.round(&mailbox, &inbox).await.unwrap();
    let mut expected = BTreeMap::from([
        (1, held(&[], &["Travel"])),
        (2, held(&["inbox"], &[])),
        (3, held(&["bin"], &[])),
        (4, held(&["spam"], &[])),
        (5, held(&[], &["Travel"])),
    ]);
    assert_eq!(holder.mails(), expected);
    assert!(holder.messages[holder.id_of(2).as_str()].read);
    assert_eq!(holder.id_of(1), before);

    // After a new start, by what the store kept.
    let mailbox = once_more(&fake, &holder).await;
    fake.state().relabel(1, INBOX, true);
    fake.state().move_at_gmail(4, SPAM, "INBOX");
    holder.round(&mailbox, &inbox).await.unwrap();
    expected.insert(1, held(&["inbox"], &["Travel"]));
    expected.insert(4, held(&["inbox"], &[]));
    assert_eq!(holder.mails(), expected);
}

/// Google promises nothing of labels and `CONDSTORE`. Where they are no change, the newest messages are compared once an hour.
#[tokio::test(start_paused = true)]
async fn a_label_that_is_no_change_is_seen_within_the_hour() {
    let fake = Fake::labelled();
    fake.state().quiet_labels = true;
    fake.deliver(ALL_MAIL, 1, &[INBOX]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    fake.state().relabel(1, "Travel", true);
    tokio::time::advance(Duration::from_mins(61)).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    assert_eq!(holder.mails()[&1], held(&["inbox"], &["Travel"]));
}

#[tokio::test(start_paused = true)]
async fn a_cursor_of_something_else_begins_anew() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let good = holder.cursor.as_ref().unwrap().link().as_str().to_owned();
    assert!(good.starts_with("gl1.0."), "{good}");
    for bad in [
        "none",
        "gl2.0...",
        "gl1.3...",
        "gl1.0..",
        "gl1.0....",
        "gl1.x...",
        "gl1.0.!..",
    ] {
        let cursor = DeltaCursor::Done(bad.parse().unwrap());
        let error = mailbox.mailbox_page(Some(&cursor)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::CursorExpired, "{bad}");
    }
    // One of its three folders was numbered anew.
    fake.folder(BIN, |bin| bin.validity = 9);
    let mut error = None;
    for _ in 0..3 {
        if let Err(fault) = holder.page(&mailbox, &inbox).await {
            error = Some(fault);
            break;
        }
    }
    assert_eq!(error.unwrap().into_error().kind(), ErrorKind::CursorExpired);
    holder.cursor = None;
    holder.round(&mailbox, &inbox).await.unwrap();
    assert_eq!(holder.mails().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn whoever_waits_hears_of_the_whole_mailbox() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let (waiting, at) = (mailbox.clone(), inbox.clone());
    let watch = tokio::spawn(async move { waiting.watch(&at, std::future::pending()).await });
    while fake.count("IDLE") == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Into a label, and not into the Inbox.
    fake.deliver(ALL_MAIL, 2, &["Travel"]);
    fake.tell("* 2 EXISTS");
    let heard = watch.await.unwrap().unwrap().unwrap();
    assert_eq!(heard.folders, [inbox]);
}

// ----- What the user does -----

#[tokio::test(start_paused = true)]
async fn a_move_changes_places_and_loses_no_label() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX, "Travel", "\\Sent"]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    let later = snoozed(&mailbox, &mut holder).await;
    let [all, spam, bin] = ["All Mail", "Spam", "Trash"].map(|name| holder.token(name));
    holder.round(&mailbox, &inbox).await.unwrap();
    let mut now = holder.id_of(1);
    for (target, folder, labels) in [
        (&all, ALL_MAIL, &["Travel", "\\Sent"][..]),
        (&inbox, ALL_MAIL, &["Travel", INBOX, "\\Sent"]),
        (&later, ALL_MAIL, &["Snoozed", "Travel", "\\Sent"]),
        (&inbox, ALL_MAIL, &["Travel", INBOX, "\\Sent"]),
        (&spam, SPAM, &["Travel", "\\Sent"]),
        (&inbox, ALL_MAIL, &["Travel", INBOX, "\\Sent"]),
        (&bin, BIN, &["Travel", "\\Sent"]),
        (&all, ALL_MAIL, &["Travel", "\\Sent"]),
        (&spam, SPAM, &["Travel", "\\Sent"]),
        (&bin, BIN, &["Travel", "\\Sent"]),
        (&later, ALL_MAIL, &["Snoozed", "Travel", "\\Sent"]),
    ] {
        let was_in = MessageAt::read(&now).unwrap().folder;
        match only(&mailbox, &now, to(target)).await {
            Sent::Done => assert_eq!(was_in, all),
            Sent::Moved(new) => {
                assert_ne!(MessageAt::read(&new).unwrap().folder, was_in);
                now = new;
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(at(&fake, 1), is(folder, labels));
        assert_eq!(fake.count_at_gmail(), 1);
        // Once more is nothing new.
        assert_eq!(only(&mailbox, &now, to(target)).await, Sent::Done);
        assert_eq!(at(&fake, 1), is(folder, labels));
    }
    assert_eq!(fake.count("EXPUNGE"), 0);
    // The next round has it as it is.
    holder.round(&mailbox, &inbox).await.unwrap();
    assert_eq!(
        holder.mails(),
        BTreeMap::from([(1, held(&["sent", "snoozed"], &["Travel"]))])
    );
}

/// An undone move puts back every place it was in, which no folder says.
#[tokio::test(start_paused = true)]
async fn a_mail_goes_back_into_all_its_places() {
    let fake = Fake::labelled();
    fake.deliver(BIN, 1, &["\\Sent"]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let back = Send::Move {
        folder: FolderId::from_raw(1).unwrap(),
        server_id: holder.token("Sent Mail"),
        places: Some([Place::Inbox, Place::Sent].into_iter().collect()),
    };
    let sent = only(&mailbox, &holder.id_of(1), back).await;
    assert!(matches!(sent, Sent::Moved(_)), "{sent:?}");
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &[INBOX, "\\Sent"]));
}

#[tokio::test(start_paused = true)]
async fn a_category_is_a_label() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX, "Travel"]);
    fake.deliver(ALL_MAIL, 2, &["Travel"]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let ids = [1, 2].map(|mail| holder.id_of(mail));
    let everything = [
        Send::Read(true),
        Send::Flag {
            status: FlagStatus::Flagged,
            dates: None,
            clear_first: false,
        },
        labels(&["Work/Plans", "travel/K\u{f6}LN"], &["Travel"]),
        to(&holder.token("All Mail")),
    ];
    let sent = mailbox
        .act(ids.iter().map(|id| work(id, everything.to_vec())).collect())
        .await
        .unwrap();
    for (_, results) in &sent.report {
        assert_eq!(results, &[Sent::Done, Sent::Done, Sent::Done, Sent::Done]);
    }
    for mail in [1, 2] {
        // The label that is there, however it is written.
        assert_eq!(
            at(&fake, mail),
            is(ALL_MAIL, &["Travel/K&APY-ln", "Work/Plans"])
        );
    }
    // Without any label a mail is in the archive, and nothing is lost.
    let bare = labels(&[], &["Travel/K\u{f6}ln", "Work/Plans", "Never there"]);
    assert_eq!(only(&mailbox, &ids[0], bare).await, Sent::Done);
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &[]));
    assert_eq!(fake.count("EXPUNGE"), 0);
    // A label nobody has yet is made by giving it.
    let new = labels(&["Garden"], &[]);
    assert_eq!(only(&mailbox, &ids[1], new).await, Sent::Done);
    assert!(at(&fake, 2).1.contains(&"Garden".to_owned()));
    // Focused and Other are not Gmail's here.
    let focus = Send::Focus(my_mail_model::Classification::Other);
    let sent = only(&mailbox, &ids[1], focus).await;
    assert!(matches!(sent, Sent::Refused(..)), "{sent:?}");
}

/// The answer is lost: nobody says that it was done, and the question says how it is.
#[tokio::test(start_paused = true)]
async fn a_change_whose_answer_was_lost_is_asked_for() {
    for (command, target) in [
        ("-X-GM-LABELS (", "All Mail"),
        ("UID MOVE", "Trash"),
        ("UID MOVE", "Spam"),
    ] {
        for trick in [Trick::Cut, Trick::DoAndCut] {
            let is_done = matches!(trick, Trick::DoAndCut);
            let fake = Fake::labelled();
            fake.deliver(ALL_MAIL, 1, &[INBOX, "Travel"]);
            let (mailbox, mut holder, inbox) = ready(&fake).await;
            holder.round(&mailbox, &inbox).await.unwrap();
            let before = holder.id_of(1);
            fake.trick(command, trick);
            let move_there = to(&holder.token(target));
            let sent = mailbox
                .act(vec![work(&before, vec![move_there])])
                .await
                .unwrap();
            assert_eq!(sent.report[0].1, [Sent::Unknown]);
            let asked = vec![(before.clone(), Some(who(1)))];
            let told = mailbox.ask(asked).await.unwrap().remove(0).1;
            let Told::Is(Answer::There(message, place)) = told else {
                panic!("{told:?}");
            };
            let expected: &[&str] = match (is_done, target) {
                (false, _) => &["inbox"],
                (true, "Trash") => &["bin"],
                (true, "Spam") => &["spam"],
                (true, _) => &[],
            };
            let expected = held(expected, &["Travel"]);
            assert_eq!(words(place.places().unwrap()), expected.0, "{target}");
            assert_eq!(message.categories, [category("Travel")]);
            assert_eq!(
                message.server_id == before,
                !is_done || target == "All Mail"
            );
        }
    }
}

/// Out of the bin a mail has another id before it has its labels. What fails then is finished by the next try, and not done twice.
#[tokio::test(start_paused = true)]
async fn a_mail_that_came_back_without_its_labels_is_found() {
    let fake = Fake::labelled();
    fake.deliver(BIN, 1, &["Travel"]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let before = holder.id_of(1);
    let later = Trick::Say("{tag} NO [UNAVAILABLE] later\r\n".to_owned());
    fake.trick("+X-GM-LABELS (", later);
    let sent = mailbox
        .act(vec![work(&before, vec![to(&inbox)])])
        .await
        .unwrap();
    assert_eq!(sent.report[0].1, [Sent::Unknown]);
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &["Travel"]));
    // Without anything to know it by, the new id is known all the same.
    let told = mailbox.ask(vec![(before, None)]).await.unwrap().remove(0).1;
    let Told::Is(Answer::There(message, place)) = told else {
        panic!("{told:?}");
    };
    assert_eq!(words(place.places().unwrap()), BTreeSet::new());
    let now = message.server_id;
    assert_eq!(only(&mailbox, &now, to(&inbox)).await, Sent::Done);
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &["Travel", INBOX]));
    assert_eq!(fake.count_at_gmail(), 1);
}

/// The account was followed folder by folder before: the ids are those of the labels' folders.
#[tokio::test(start_paused = true)]
async fn an_id_of_a_labels_folder_leads_to_the_mail() {
    let fake = Fake::labelled();
    let hidden = fake.state().folders.remove("[Gmail]/Spam").unwrap();
    fake.state().labelled = false;
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    let travel = holder.token("Travel");
    {
        let mut state = fake.state();
        state.folders.insert("[Gmail]/Spam".to_owned(), hidden);
        state.labelled = true;
    }
    for mail in 1..=3 {
        fake.deliver(ALL_MAIL, mail, &[INBOX, "Travel"]);
    }
    let mut paths = holder.paths.clone();
    holder.folders(&mailbox).await.unwrap();
    paths.extend(holder.paths.clone());
    // The engine drops the paths of folders that are no more; until then they can lead there.
    mailbox.paths().renew(paths);
    fake.state().relabel(2, INBOX, false);
    fake.state().move_at_gmail(3, "INBOX", BIN);

    let old = [id(&inbox, 1), id(&travel, 2), id(&inbox, 2), id(&inbox, 3)];
    // Nothing is done to them under these names.
    let sent = only(&mailbox, &old[0], Send::Read(true)).await;
    assert_eq!(sent, Sent::Unknown);
    assert!(!fake.folder(ALL_MAIL, |all| all.mails[0].flags.contains("\\Seen")));
    let asked = old.iter().zip([1, 2, 2, 3]);
    let asked = asked
        .map(|(id, mail)| (id.clone(), Some(who(mail))))
        .collect();
    let answers = mailbox.ask(asked).await.unwrap();
    let answers: HashMap<ServerId, Told> = answers.into_iter().collect();
    let expected: [(&str, &[&str]); 4] = [
        ("All Mail", &["inbox"]),
        ("All Mail", &[]),
        // Not in that folder any more, and found by what it is.
        ("All Mail", &[]),
        ("Trash", &["bin"]),
    ];
    for (asked, (folder, places)) in old.iter().zip(expected) {
        let told = &answers[asked];
        let Told::Is(Answer::There(message, place)) = told else {
            panic!("{asked}: {told:?}");
        };
        let now = MessageAt::read(&message.server_id).unwrap();
        assert_eq!(now.folder, holder.token(folder), "{asked}");
        assert_eq!(words(place.places().unwrap()), held(places, &[]).0);
    }

    // Its path is not known any more, and nobody says what it was: it is gone from there, and the news have it.
    mailbox.paths().renew(holder.paths.clone());
    let told = mailbox.ask(vec![(old[1].clone(), None)]).await.unwrap();
    assert_eq!(told[0].1, Told::Is(Answer::Gone));
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_is_gone_takes_nothing() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let nowhere: ServerId = "f-00".parse().unwrap();
    let sent = mailbox
        .act(vec![work(&holder.id_of(1), vec![to(&nowhere)])])
        .await
        .unwrap();
    assert!(sent.folder_gone);
    assert_eq!(
        sent.report[0].1,
        [Sent::Refused(FailureReason::FolderGone, None)]
    );
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &[INBOX]));
}

// ----- Deleting for good -----

fn delete(server_id: ServerId, folder: &ServerId, bin: Option<&ServerId>) -> DeletionWork {
    DeletionWork {
        server_id,
        folders: vec![SeenIn {
            folder: folder.clone(),
            bin: bin.cloned(),
        }],
        facts: None,
    }
}

#[tokio::test(start_paused = true)]
async fn deleted_for_good_a_mail_is_nowhere() {
    let fake = Fake::labelled();
    fake.deliver(BIN, 1, &["Travel"]);
    fake.deliver(SPAM, 2, &[]);
    fake.deliver(ALL_MAIL, 3, &[INBOX, "Travel"]);
    fake.deliver(ALL_MAIL, 4, &[]);
    fake.deliver(ALL_MAIL, 5, &[INBOX]);
    fake.deliver(BIN, 6, &[]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let [all, spam, bin] = ["All Mail", "Spam", "Trash"].map(|name| holder.token(name));
    let ids: Vec<ServerId> = (1..=6).map(|mail| holder.id_of(mail)).collect();
    // The user took this one out of the archive elsewhere, and this one is not where it was seen either.
    fake.state().relabel(4, INBOX, true);
    let work = vec![
        delete(ids[0].clone(), &bin, Some(&bin)),
        delete(ids[1].clone(), &spam, Some(&spam)),
        delete(ids[2].clone(), &inbox, None),
        delete(ids[3].clone(), &all, None),
        delete(ids[4].clone(), &bin, Some(&bin)),
        delete("nothing".parse().unwrap(), &bin, None),
    ];
    let deleted = mailbox.delete_forever(work).await;
    assert!(deleted.stopped.is_none(), "{deleted:?}");
    let results: HashMap<_, _> = deleted.results.into_iter().collect();
    for gone in &ids[..3] {
        assert_eq!(results[gone], DeletionResult::Gone);
    }
    for (stays, places) in [(&ids[3], ["inbox"]), (&ids[4], ["inbox"])] {
        let DeletionResult::MovedElsewhere(Answer::There(_, place)) = &results[stays] else {
            panic!("{:?}", results[stays]);
        };
        assert_eq!(words(place.places().unwrap()), held(&places, &[]).0);
    }
    assert_eq!(results.len(), 6);
    let left = (1..=6).filter(|mail| fake.whereabouts(*mail).is_some());
    assert_eq!(left.collect::<Vec<_>>(), [4, 5, 6]);
}

/// It came into the bin, and the rest failed: the next try ends it there, and nobody is told that it was moved by somebody else.
#[tokio::test(start_paused = true)]
async fn a_deletion_that_ended_in_the_bin_goes_on_there() {
    for trick in [Trick::Say("{tag} NO not now\r\n".to_owned()), Trick::Cut] {
        let fake = Fake::labelled();
        fake.deliver(ALL_MAIL, 1, &[INBOX]);
        fake.deliver(BIN, 2, &[]);
        let (mailbox, mut holder, inbox) = ready(&fake).await;
        holder.round(&mailbox, &inbox).await.unwrap();
        let one = delete(holder.id_of(1), &inbox, None);
        fake.trick("UID STORE", trick);
        let deleted = mailbox.delete_forever(vec![one.clone()]).await;
        assert!(
            !deleted
                .results
                .iter()
                .any(|(_, result)| *result == DeletionResult::Gone)
        );
        assert_eq!(at(&fake, 1).0, BIN);
        let deleted = mailbox.delete_forever(vec![one.clone()]).await;
        assert_eq!(deleted.results, [(one.server_id, DeletionResult::Gone)]);
        assert!(fake.whereabouts(1).is_none());
        assert!(
            fake.whereabouts(2).is_some(),
            "what else is in the bin stays"
        );
    }
}

/// By what the store knows a mail again.
fn known(mail: u32) -> MailFacts {
    let who = who(mail);
    MailFacts {
        internet_id: who.internet_id,
        received_at: who.received_at,
        size: who.size,
    }
}

/// The deletion of mail 1 out of the Inbox, cut off by `trick` at `command`, and what my-mail wrote down of it.
async fn cut_off(fake: &Fake, command: &str, trick: Trick) -> (Paper, Holder, DeletionWork) {
    fake.deliver(ALL_MAIL, 1, &[INBOX, "Travel"]);
    fake.deliver(BIN, 2, &[]);
    let (mailbox, mut holder, inbox) = ready(fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let paper = Paper::default();
    let mailbox = mailbox.with_move_log(paper.clone());
    let one = delete(holder.id_of(1), &inbox, None);
    fake.trick(command, trick);
    let deleted = mailbox.delete_forever(vec![one.clone()]).await;
    assert!(deleted.results.is_empty(), "{command}: {deleted:?}");
    assert!(deleted.stopped.is_some(), "{command}");
    (paper, holder, one)
}

/// my-mail ended between the two halves: the next start knows that the mail was on its way, and nobody says that it is gone while it lies in
/// the bin.
#[tokio::test(start_paused = true)]
async fn a_deletion_goes_on_after_a_new_start() {
    for (command, trick, is_in) in [
        ("UID MOVE", Trick::Cut, Some(ALL_MAIL)),
        ("UID MOVE", Trick::DoAndCut, Some(BIN)),
        ("UID STORE", Trick::Cut, Some(BIN)),
        ("UID EXPUNGE", Trick::Cut, Some(BIN)),
        ("UID EXPUNGE", Trick::DoAndCut, None),
    ] {
        let fake = Fake::labelled();
        let (paper, holder, one) = cut_off(&fake, command, trick).await;
        let there = fake.whereabouts(1).map(|(folder, _)| folder);
        assert_eq!(there.as_deref(), is_in, "{command}");
        let again = once_more(&fake, &holder).await.with_move_log(paper);
        let deleted = again.delete_forever(vec![one.clone()]).await;
        assert_eq!(deleted.results, [(one.server_id, DeletionResult::Gone)]);
        assert!(deleted.stopped.is_none(), "{command}");
        assert!(fake.whereabouts(1).is_none(), "{command}");
        assert_eq!(at(&fake, 2).0, BIN, "what else is in the bin stays");
    }
}

/// The user, or another program, took it out of the bin before it went on: it stays, and the user hears where it is.
#[tokio::test(start_paused = true)]
async fn a_mail_taken_out_of_the_bin_meanwhile_stays() {
    for to in ["INBOX", SPAM] {
        let fake = Fake::labelled();
        let (paper, holder, one) = cut_off(&fake, "UID MOVE", Trick::DoAndCut).await;
        fake.state().move_at_gmail(1, BIN, to);
        let again = once_more(&fake, &holder).await.with_move_log(paper);
        let deleted = again.delete_forever(vec![one]).await;
        let [(_, DeletionResult::MovedElsewhere(Answer::There(message, place)))] =
            deleted.results.as_slice()
        else {
            panic!("{deleted:?}");
        };
        let (folder, places) = if to == SPAM {
            ("Spam", ["spam"])
        } else {
            ("All Mail", ["inbox"])
        };
        let now = MessageAt::read(&message.server_id).unwrap();
        assert_eq!(now.folder, holder.token(folder));
        assert_eq!(words(place.places().unwrap()), held(&places, &[]).0);
        assert!(fake.whereabouts(1).is_some());
    }
}

/// Without a word of it written down nothing is moved: after a new start nobody would know.
#[tokio::test(start_paused = true)]
async fn a_deletion_that_cannot_be_written_down_is_not_begun() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let paper = Paper::default();
    paper.is_full.store(true, Ordering::SeqCst);
    let mailbox = mailbox.with_move_log(paper.clone());
    let one = delete(holder.id_of(1), &inbox, None);
    let deleted = mailbox.delete_forever(vec![one.clone()]).await;
    assert!(deleted.results.is_empty(), "{deleted:?}");
    assert!(deleted.stopped.is_some());
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &[INBOX]));
    assert_eq!(fake.count("UID MOVE"), 0);

    paper.is_full.store(false, Ordering::SeqCst);
    let deleted = mailbox.delete_forever(vec![one.clone()]).await;
    assert_eq!(deleted.results, [(one.server_id, DeletionResult::Gone)]);
}

/// The user hid one of Gmail's folders from IMAP meanwhile, and labels are folders again: what lies in the bin still goes, and where nobody can
/// look, nothing is said to be gone.
#[tokio::test(start_paused = true)]
async fn a_deletion_goes_on_where_labels_are_folders_again() {
    for (hidden, command) in [(SPAM, "UID MOVE"), (SPAM, "UID EXPUNGE"), (BIN, "UID MOVE")] {
        let fake = Fake::labelled();
        let (paper, mut holder, one) = cut_off(&fake, command, Trick::DoAndCut).await;
        fake.state().labelled = false;
        let gone = fake.state().folders.remove(hidden).unwrap();
        let again = once_more(&fake, &holder).await.with_move_log(paper);
        holder.folders(&again).await.unwrap();
        assert_eq!(again.capabilities().sync_scope, SyncScope::Folder);
        let deleted = again.delete_forever(vec![one]).await;
        let nobody_knows = DeletionResult::MovedElsewhere(Answer::Gone);
        let expected = if (hidden, command) == (SPAM, "UID MOVE") {
            DeletionResult::Gone
        } else {
            nobody_knows
        };
        let results: Vec<_> = deleted.results.into_iter().map(|(_, one)| one).collect();
        assert_eq!(results, [expected], "{hidden} {command}");
        if hidden == BIN {
            assert!(gone.uid_at_gmail(1).is_some());
        } else {
            assert_eq!(fake.folder(BIN, |bin| bin.uid_at_gmail(1)), None);
            assert!(fake.folder(BIN, |bin| bin.uid_at_gmail(2)).is_some());
        }
    }
}

/// A mail that isn't where it was, and nothing of ours was begun: it is looked for, in the bin too, before anybody says that it is gone.
#[tokio::test(start_paused = true)]
async fn what_is_not_where_it_was_is_looked_for() {
    let fake = Fake::labelled();
    for mail in 1..=3 {
        fake.deliver(ALL_MAIL, mail, &[INBOX]);
    }
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let ids = [1, 2, 3].map(|mail| holder.id_of(mail));
    fake.state().move_at_gmail(1, "INBOX", BIN);
    fake.folder(ALL_MAIL, |all| {
        for mail in [2, 3] {
            let uid = all.uid_at_gmail(mail).unwrap();
            all.remove(uid);
        }
    });
    fake.state().settle();
    let mut work: Vec<DeletionWork> = ids
        .iter()
        .map(|id| delete(id.clone(), &inbox, None))
        .collect();
    work[0].facts = Some(known(1));
    work[1].facts = Some(known(2));
    let deleted = mailbox.delete_forever(work).await;
    let results: HashMap<_, _> = deleted.results.into_iter().collect();
    let DeletionResult::MovedElsewhere(Answer::There(message, _)) = &results[&ids[0]] else {
        panic!("{results:?}");
    };
    let now = MessageAt::read(&message.server_id).unwrap();
    assert_eq!(now.folder, holder.token("Trash"));
    assert_eq!(at(&fake, 1).0, BIN);
    assert_eq!(results[&ids[1]], DeletionResult::Gone);
    // By nothing it could be known again.
    let nobody_knows = DeletionResult::MovedElsewhere(Answer::Gone);
    assert_eq!(results[&ids[2]], nobody_knows);
}

// ----- Folders that become labels, and labels that become folders -----

/// Which of the user's folders became labels is said by the round that turns; one that is not there any more is only gone.
#[tokio::test(start_paused = true)]
async fn a_round_says_which_folders_became_labels() {
    let fake = Fake::labelled();
    let hidden = fake.state().folders.remove(SPAM).unwrap();
    fake.state().labelled = false;
    // The user's own, whatever it is called.
    for own in [SNOOZED, "Old"] {
        fake.state().folders.insert(own.to_owned(), Box_::new(""));
    }
    let (mailbox, holder, _) = ready(&fake).await;
    let named = |name: &str| holder.token(name);
    let expected = [
        (named("Travel"), "Travel"),
        (named("K\u{f6}ln"), "Travel/K\u{f6}ln"),
        (named("Plans"), "Work/Plans"),
        (named(SNOOZED), SNOOZED),
    ];
    let gone = [
        named("Old"),
        named("Work"),
        named("Starred"),
        named("Important"),
    ];
    {
        let mut state = fake.state();
        state.folders.insert(SPAM.to_owned(), hidden);
        state.folders.remove("Old");
        state.labelled = true;
    }
    mailbox.learn_snoozed(None);
    let link = "list".parse().unwrap();
    let (_, round) = mailbox.folder_round(Some(&link)).await.unwrap();
    let mut roles = Roles::stored(&holder.folders);
    let changes = mailbox
        .folder_changes(&round, &holder.folders, &mut roles)
        .unwrap()
        .changes;
    let mut became = HashMap::new();
    let mut removed = BTreeSet::new();
    for change in changes {
        match change {
            FolderChange::BecameLabel(id, label) => {
                became.insert(id, label.as_str().to_owned());
            }
            FolderChange::Remove(id) => {
                removed.insert(id.as_str().to_owned());
            }
            _ => {}
        }
    }
    let expected: HashMap<ServerId, String> = expected
        .into_iter()
        .map(|(id, label)| (id, label.to_owned()))
        .collect();
    assert_eq!(became, expected);
    for id in &gone {
        assert!(removed.contains(id.as_str()), "{id}");
    }
}

/// A mail of a label's folder was to be deleted for good when the folder became a label: it is looked for by what it is, and stays, as nobody
/// saw it where it is now.
#[tokio::test(start_paused = true)]
async fn a_deletion_under_an_id_of_before_deletes_nothing() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &["Travel"]);
    let hidden = fake.state().folders.remove(SPAM).unwrap();
    let (mailbox, mut holder, _) = ready(&fake).await;
    let travel = holder.token("Travel");
    fake.state().folders.insert(SPAM.to_owned(), hidden);
    holder.folders(&mailbox).await.unwrap();
    assert_eq!(mailbox.capabilities().sync_scope, SyncScope::Mailbox);
    let mut one = delete(id(&travel, 1), &travel, None);
    one.facts = Some(known(1));
    let deleted = mailbox.delete_forever(vec![one.clone()]).await;
    let [(_, DeletionResult::MovedElsewhere(Answer::There(message, _)))] =
        deleted.results.as_slice()
    else {
        panic!("{deleted:?}");
    };
    let now = MessageAt::read(&message.server_id).unwrap();
    assert_eq!(now.folder, holder.token("All Mail"));
    // Nothing is known of it: that is no proof that it is gone.
    one.facts = None;
    let deleted = mailbox.delete_forever(vec![one]).await;
    let results: Vec<_> = deleted.results.into_iter().map(|(_, one)| one).collect();
    assert_eq!(results, [DeletionResult::MovedElsewhere(Answer::Gone)]);
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &["Travel"]));
}

/// "Archive" was said while a mail was one with labels, and waits when labels are folders again: it leaves the Inbox all the same.
#[tokio::test(start_paused = true)]
async fn a_mail_leaves_the_inbox_where_labels_are_folders_again() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX, "Travel"]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let one = holder.id_of(1);
    let all = holder.token("All Mail");
    fake.state().folders.remove(SPAM);
    holder.folders(&mailbox).await.unwrap();
    assert_eq!(mailbox.capabilities().sync_scope, SyncScope::Folder);
    let later = Trick::Say("{tag} NO [UNAVAILABLE] later\r\n".to_owned());
    fake.trick("-X-GM-LABELS (", later);
    let sent = mailbox.act(vec![work(&one, vec![to(&all)])]).await.unwrap();
    assert_ne!(sent.report[0].1, [Sent::Done], "{sent:?}");
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &["Travel", INBOX]));
    assert_eq!(only(&mailbox, &one, to(&all)).await, Sent::Done);
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &["Travel"]));

    // In any other folder it is there already, and nothing is asked of the server.
    let before = fake.count("X-GM-LABELS (");
    let there = id(&holder.token("Travel"), 1);
    let sent = only(&mailbox, &there, to(&holder.token("Travel"))).await;
    assert_eq!(sent, Sent::Done);
    assert_eq!(fake.count("X-GM-LABELS ("), before);
}

/// To Gmail a name that begins like this is one of its own, whatever the user meant.
#[tokio::test(start_paused = true)]
async fn a_name_that_begins_like_gmails_own_is_no_label() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    let one = holder.id_of(1);
    let sent = only(&mailbox, &one, labels(&["\\Trash"], &[])).await;
    assert_eq!(sent, Sent::Refused(FailureReason::Refused, None));
    // Taken off, it was never there; the Inbox stays on.
    let sent = only(&mailbox, &one, labels(&[], &[INBOX])).await;
    assert_eq!(sent, Sent::Done);
    assert_eq!(at(&fake, 1), is(ALL_MAIL, &[INBOX]));
    let create = CategoryTask::Create(CategoryColour::NONE);
    let sent = change(&mailbox, "\\Starred", create).await;
    let no = CategoryResult::Refused(FailureReason::Refused, None);
    assert!(matches!(sent, CategorySent::Result(result) if result == no));
    assert_eq!(fake.count("CREATE") + fake.count("X-GM-LABELS ("), 0);
}

// ----- What my-mail writes -----

#[tokio::test(start_paused = true)]
async fn a_draft_is_one_mail_through_all_its_versions() {
    let fake = Fake::labelled();
    let (mailbox, holder, _) = ready(&fake).await;
    let [drafts, all] = ["Drafts", "All Mail"].map(|name| holder.token(name));
    let first = save(&mailbox, &drafts, None, 1, false).await.unwrap();
    assert_eq!(first.old, OldDraft::None);
    let old = copy(&placed(&first.new), 1);
    // It is called as the sync calls it.
    assert_eq!(MessageAt::read(&old.server_id).unwrap().folder, all);
    let found = mailbox.message(&old.server_id).await.unwrap().unwrap();
    assert_eq!(
        words(found.place.unwrap().places().unwrap()),
        held(&["drafts"], &[]).0
    );
    // Saved again as it was, or looked for, it is the same one.
    let same = save(&mailbox, &drafts, Some(&old), 1, true).await.unwrap();
    assert_eq!(
        (same.old, placed(&same.new)),
        (OldDraft::Same, old.server_id.clone())
    );
    let size = draft(1).len() as u64;
    let looked = mailbox.find_own(&drafts, &name(1), size).await.unwrap();
    assert_eq!(looked, OwnLook::There(old.clone()));
    assert_eq!(
        mailbox.is_there(&old).await.unwrap(),
        StillThere::There(old.clone())
    );

    let second = save(&mailbox, &drafts, Some(&old), 2, false).await.unwrap();
    assert_eq!(second.old, OldDraft::Removed);
    let new = copy(&placed(&second.new), 2);
    let raws = |folder: &str| {
        fake.folder(folder, |folder| {
            let mails = folder.mails.iter();
            mails.map(|mail| mail.raw.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(raws(ALL_MAIL), [draft(2)]);
    assert_eq!(raws(DRAFTS), [draft(2)]);
    assert_eq!(raws(BIN), [] as [Vec<u8>; 0]);
    assert_eq!(mailbox.is_there(&old).await.unwrap(), StillThere::Gone);
    assert_eq!(mailbox.remove_draft(&new).await.unwrap(), OldDraft::Removed);
    assert_eq!(fake.count_at_gmail(), 0);
    assert_eq!(mailbox.remove_draft(&new).await.unwrap(), OldDraft::Gone);
}

/// It was saved before the labels were followed, so its id is one of the folder of drafts.
#[tokio::test(start_paused = true)]
async fn a_draft_of_before_is_replaced_too() {
    let fake = Fake::labelled();
    let (mailbox, holder, _) = ready(&fake).await;
    let drafts = holder.token("Drafts");
    save(&mailbox, &drafts, None, 1, false).await.unwrap();
    let uid = fake.folder(DRAFTS, |folder| folder.mails[0].uid);
    let old = copy(&id(&drafts, uid), 1);
    assert!(matches!(
        mailbox.is_there(&old).await.unwrap(),
        StillThere::There(_)
    ));
    let saved = save(&mailbox, &drafts, Some(&old), 2, false).await.unwrap();
    assert_eq!(saved.old, OldDraft::Removed);
    assert_eq!(fake.count_at_gmail(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_copy_in_sent_is_named_as_the_sync_names_it() {
    let fake = Fake::labelled();
    let (mailbox, holder, _) = ready(&fake).await;
    let [sent, all] = ["Sent Mail", "All Mail"].map(|name| holder.token(name));
    let kept = keeping::file(&mailbox, &sent, false).await.unwrap();
    assert_eq!(MessageAt::read(&placed(&kept)).unwrap().folder, all);
    assert_eq!(fake.folder(SENT, |folder| folder.mails.len()), 1);

    // One the server filed itself.
    assert_eq!(
        look(&mailbox, &sent, None).await.unwrap(),
        SentLook::Nothing
    );
    let uid = fake.put_in(ALL_MAIL, &ours(), (77, 77), &["\\Sent"]);
    let found = look(&mailbox, &sent, None).await.unwrap();
    assert_eq!(found, SentLook::Copy(id(&all, uid)));
    // All Mail is behind: that it was sent is certain, and not yet what it is called.
    fake.folder(ALL_MAIL, |folder| folder.remove(uid));
    let found = look(&mailbox, &sent, None).await.unwrap();
    assert_eq!(found, SentLook::Somewhere);
}

// ----- The list of labels -----

async fn change(mailbox: &ImapMailbox, name: &str, task: CategoryTask) -> CategorySent {
    let work = CategoryWork {
        name: category(name),
        task,
    };
    mailbox.change_category(&work).await.unwrap()
}

#[tokio::test(start_paused = true)]
async fn labels_are_made_and_deleted_and_their_mail_stays() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &["Travel"]);
    let (mailbox, ..) = ready(&fake).await;
    let blue = CategoryColour::preset(7).unwrap();
    let made = change(&mailbox, "Garden/\u{dc}bung", CategoryTask::Create(blue)).await;
    let CategorySent::Result(CategoryResult::Now(made)) = made else {
        panic!("{made:?}");
    };
    assert_eq!(
        (made.name.as_str(), made.colour),
        ("Garden/\u{dc}bung", blue)
    );
    assert!(fake.state().folders.contains_key("Garden/&ANw-bung"));
    let list = mailbox.categories().await.unwrap();
    assert!(list.iter().any(|one| one.server_id == made.server_id));
    // A colour is ours alone.
    let before = fake.state().folders.len();
    let recolour = CategoryTask::Recolour(made.server_id.clone(), CategoryColour::NONE);
    let sent = change(&mailbox, "Garden/\u{dc}bung", recolour).await;
    assert!(matches!(
        sent,
        CategorySent::Result(CategoryResult::Now(now)) if now.colour == CategoryColour::NONE
    ));
    assert_eq!(fake.state().folders.len(), before);

    // There already: the list says so.
    let sent = change(&mailbox, "Travel", CategoryTask::Create(blue)).await;
    let CategorySent::List(list, Some(CategoryResult::Refused(..))) = sent else {
        panic!("{sent:?}");
    };
    let travel = list.iter().find(|one| one.name.as_str() == "Travel");
    let travel = travel.unwrap().server_id.clone();
    let sent = change(&mailbox, "Travel", CategoryTask::ReadList).await;
    let CategorySent::List(same, None) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(same, list);

    let is_gone = |sent: &CategorySent| matches!(sent, CategorySent::Result(CategoryResult::Gone));
    for _ in 0..2 {
        let sent = change(&mailbox, "Travel", CategoryTask::Delete(travel.clone())).await;
        assert!(is_gone(&sent), "{sent:?}");
    }
    assert!(!fake.state().folders.contains_key("Travel"));
    assert_eq!(fake.count_at_gmail(), 1);
    let recolour = CategoryTask::Recolour(travel, blue);
    let sent = change(&mailbox, "Travel", recolour).await;
    assert!(is_gone(&sent), "{sent:?}");
}

#[tokio::test(start_paused = true)]
async fn folders_cannot_be_changed_where_they_are_gmails() {
    let fake = Fake::labelled();
    let (mailbox, holder, inbox) = ready(&fake).await;
    let delete = FolderWork {
        task: FolderTask::DeleteForever {
            server_id: holder.token("Drafts"),
            bin: Some(inbox),
        },
        ..make("Drafts")
    };
    for work in [make("Garden"), delete] {
        let sent = mailbox.change_folder(&work).await.unwrap();
        assert!(matches!(
            sent,
            FolderSent::Result(FolderResult::Refused(FailureReason::NotAllowed, None))
        ));
    }
    assert_eq!(fake.count("CREATE") + fake.count("DELETE"), 0);
}

/// A label of that name that was there already is the user's own, and ours has another one.
#[tokio::test(start_paused = true)]
async fn the_label_of_snoozed_mail_is_ours_alone() {
    for has_own in [false, true] {
        let fake = Fake::labelled();
        if has_own {
            fake.state()
                .folders
                .insert(SNOOZED.to_owned(), Box_::new(""));
            fake.deliver(ALL_MAIL, 2, &[SNOOZED]);
        }
        fake.deliver(ALL_MAIL, 1, &[INBOX]);
        let (mailbox, mut holder, inbox) = ready(&fake).await;
        let before = fake.state().folders.len();
        let ours = snoozed(&mailbox, &mut holder).await;
        assert_eq!(fake.state().folders.len(), before + 1);
        holder.round(&mailbox, &inbox).await.unwrap();
        let one = holder.id_of(1);
        assert_eq!(only(&mailbox, &one, to(&ours)).await, Sent::Done);
        assert!(!at(&fake, 1).1.contains(&INBOX.to_owned()));
        // It is in the list from now on, by our name, and no category; also after a new start.
        for mailbox in [mailbox.clone(), once_more(&fake, &holder).await] {
            holder.folders(&mailbox).await.unwrap();
            assert_eq!(holder.token(SNOOZED), ours);
            assert_eq!(holder.folders.len(), 7);
            holder.round(&mailbox, &inbox).await.unwrap();
            assert_eq!(holder.mails()[&1], held(&["snoozed"], &[]));
            let list = mailbox.categories().await.unwrap();
            let is_there = list.iter().any(|label| label.name.as_str() == SNOOZED);
            assert_eq!(is_there, has_own);
            if has_own {
                assert_eq!(holder.mails()[&2], held(&[], &[SNOOZED]));
            }
        }
        // For the way to one's own client it is that place, and nothing else.
        let needs = OwnClientNeeds {
            folders: vec![ours.clone()],
            messages: vec![one.clone()],
            snoozed: Some(ours.clone()),
        };
        let found = mailbox.at_gmail(&needs).await.unwrap();
        assert_eq!(found.folders[&ours], FolderAtGmail::Place(Place::Snoozed));
        let known = found.messages[&one].as_ref().unwrap();
        assert_eq!(known.message.as_str(), "1");
    }
}

#[tokio::test(start_paused = true)]
async fn a_label_for_snoozed_mail_whose_answer_was_lost_is_not_made_twice() {
    let fake = Fake::labelled();
    let (mailbox, mut holder, _) = ready(&fake).await;
    let before = fake.state().folders.len();
    fake.trick("CREATE", Trick::DoAndCut);
    assert!(mailbox.change_folder(&make(SNOOZED)).await.is_err());
    let made = mailbox.change_folder(&make(SNOOZED)).await.unwrap();
    is_made(&mut holder, &mailbox, made);
    assert_eq!(fake.state().folders.len(), before + 1);
    assert_eq!(fake.count("CREATE"), 1);
}

// ----- Searching -----

#[tokio::test(start_paused = true)]
async fn a_search_finds_each_mail_once() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[INBOX, "Travel"]);
    fake.deliver(ALL_MAIL, 2, &["\\Sent"]);
    fake.deliver(ALL_MAIL, 3, &["Travel"]);
    fake.deliver(SPAM, 4, &[]);
    fake.deliver(BIN, 5, &[]);
    let (mailbox, holder, inbox) = ready(&fake).await;
    let find = async |folder: Option<&ServerId>| {
        let found = search(&mailbox, "is:unread", folder).await.unwrap();
        assert!(!found.is_cut);
        let mut all: Vec<u32> = found
            .messages
            .iter()
            .map(|placed| {
                assert!(placed.place.as_ref().unwrap().places().is_some());
                number(&placed.message)
            })
            .collect();
        all.sort_unstable();
        all
    };
    assert_eq!(find(None).await, [1, 2, 3, 4, 5]);
    for (folder, mails) in [
        ("Sent Mail", &[2][..]),
        ("Drafts", &[]),
        ("Spam", &[4]),
        ("Trash", &[5]),
        // What is in no other place.
        ("All Mail", &[3]),
    ] {
        assert_eq!(find(Some(&holder.token(folder))).await, mails, "{folder}");
    }
    assert_eq!(find(Some(&inbox)).await, [1]);
    let nowhere = "f-00".parse().unwrap();
    let error = search(&mailbox, "is:unread", Some(&nowhere)).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::NotFound);
}

// ----- What labels say -----

fn listed(name: &str, role: Option<Role>) -> ServerFolder {
    ServerFolder {
        name: MailboxName::new(name).unwrap(),
        delimiter: Some('/'),
        role,
        selectable: true,
        can_have_children: true,
        subscribed: Some(true),
        status: None,
    }
}

#[test]
fn nothing_is_said_where_gmail_says_no_labels() {
    let all = [
        listed("INBOX", Some(Role::Inbox)),
        listed("Travel", None),
        listed("[Gmail]/All Mail", Some(Role::All)),
        listed("[Gmail]/Chats", None),
        listed("[Gmail]/Drafts", Some(Role::Drafts)),
        listed("[Gmail]/Sent Mail", Some(Role::Sent)),
        listed("[Gmail]/Spam", Some(Role::Junk)),
        listed("[Gmail]/Trash", Some(Role::Trash)),
    ];
    let token = |folder: &ServerFolder| -> Option<ServerId> {
        let at = all.iter().position(|one| one.name == folder.name)?;
        format!("f-{at}").parse().ok()
    };
    let labelled = Labelled::new(&all, token, None).unwrap();
    let read = |folder: &str, labels: Option<&[&str]>| {
        let gmail = GmailData {
            message_id: Some(1),
            thread_id: Some(1),
            labels: labels.map(|all| all.iter().map(|label| label.as_bytes().to_vec()).collect()),
        };
        labelled.read(&folder.parse().unwrap(), Some(&gmail))
    };
    let known = read(
        "f-2",
        Some(&["\\Inbox", "Travel", "travel", "[Gmail]/Chats"]),
    )
    .unwrap();
    assert_eq!(words(known.places), held(&["inbox"], &[]).0);
    assert_eq!(known.categories, [category("Travel")]);
    assert_eq!(
        words(read("f-7", Some(&[])).unwrap().places),
        held(&["bin"], &[]).0
    );
    // No labels are told, nothing of Gmail's is, and this folder holds no mail of its own.
    assert_eq!(read("f-2", None), None);
    assert_eq!(labelled.read(&"f-2".parse().unwrap(), None), None);
    assert_eq!(read("f-0", Some(&[])), None);
    // One of the six is missing, or has no token yet.
    for left_out in [0, 2, 4, 5, 6, 7] {
        let mut some = all.to_vec();
        some.remove(left_out);
        assert!(Labelled::new(&some, token, None).is_none(), "{left_out}");
    }
    assert!(Labelled::new(&all, |_| None, None).is_none());
}

/// Every mail is told of once, whatever labels it has and in however many pages it comes.
#[tokio::test(start_paused = true)]
async fn a_large_mailbox_comes_in_parts() {
    let fake = Fake::labelled();
    for mail in 1..=240 {
        let labels: &[&str] = match mail % 3 {
            0 => &[INBOX, "Travel"],
            1 => &["Travel"],
            _ => &[],
        };
        let holder = if mail % 50 == 0 { BIN } else { ALL_MAIL };
        fake.deliver(holder, mail, labels);
    }
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    let pages = holder.round(&mailbox, &inbox).await.unwrap();
    assert!(pages > 3);
    assert_eq!(holder.mails().len(), 240);
    let raw = mail(200);
    assert!(fake.folder(BIN, |bin| bin.mails.iter().any(|one| one.raw == raw)));
}
