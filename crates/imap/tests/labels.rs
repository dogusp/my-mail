//! Gmail's labels: read with the flags, given, taken off and searched for, and what is known when the server says less than it did.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::{ALL_MAIL, BIN, Fake, PLAIN, Trick, at, inbox, named, next_size, uid, uids};
use my_mail_imap::{
    Condition, Feature, Flag, FolderCheck, GmailLabel, ImapError, KnownFolder, Query, SyncLevel,
    Term,
};

fn own(name: &str) -> GmailLabel {
    GmailLabel::Own(named(name))
}

fn labels(fake: &Fake, id: u32) -> Vec<String> {
    fake.whereabouts(id).unwrap().1
}

#[tokio::test]
async fn a_label_is_given_and_taken_off_and_the_message_stays_one() {
    let fake = Fake::labelled();
    for id in 1..=3 {
        fake.deliver(ALL_MAIL, id, &["\\Inbox"]);
    }
    let mut connection = fake.connect().await;
    let all = named(ALL_MAIL);
    let given = [own("Travel/K\u{f6}ln"), own("a \"b\" \\ c")];
    let acted = connection
        .change_labels(at(&all), &uids([1, 3]), &given, true)
        .await
        .unwrap();
    assert_eq!(acted.done, uids([1, 3]));
    assert!(acted.error.is_none() && acted.unknown.is_empty());
    assert_eq!(
        labels(&fake, 1),
        ["Travel/K&APY-ln", "\\Inbox", "a \"b\" \\ c"]
    );
    assert_eq!(labels(&fake, 2), ["\\Inbox"]);
    assert_eq!(
        fake.folder("Travel/K&APY-ln", |folder| folder.mails.len()),
        2
    );
    // Out of the inbox and off the label in one command. It is where it was.
    let acted = connection
        .change_labels(
            at(&all),
            &uids([1]),
            &[GmailLabel::Inbox, own("travel/k\u{d6}ln")],
            false,
        )
        .await
        .unwrap();
    // The label is spelled as the server has it, and so this one stays: what is done is what is seen.
    assert_eq!((acted.done.len(), acted.undone), (0, uids([1])));
    let acted = connection
        .change_labels(at(&all), &uids([1]), &given, false)
        .await
        .unwrap();
    assert_eq!(acted.done, uids([1]));
    assert_eq!(labels(&fake, 1), [] as [std::string::String; 0]);
    assert_eq!(fake.count_at_gmail(), 3);
    assert_eq!(
        fake.count("EXPUNGE") + fake.count("COPY") + fake.count("MOVE"),
        0
    );
}

/// `OK` alone proves nothing, and neither do flags without a word about the labels.
#[tokio::test]
async fn what_was_not_shown_is_looked_at() {
    let fake = Fake::labelled();
    for id in 1..=4 {
        fake.deliver(ALL_MAIL, id, &[]);
    }
    let mut connection = fake.connect().await;
    let all = named(ALL_MAIL);
    connection.open(&all).await.unwrap();
    let give = [own("Travel")];
    for said in ["", "* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n"] {
        fake.trick(
            "X-GM-LABELS (",
            Trick::Say(format!("{said}{{tag}} OK done\r\n")),
        );
        let acted = connection
            .change_labels(at(&all), &uids([1]), &give, true)
            .await
            .unwrap();
        assert_eq!((acted.done.len(), acted.undone), (0, uids([1])));
    }
    // It did it and shows something else.
    fake.trick("X-GM-LABELS (", Trick::Swap("Travel", "Other"));
    let acted = connection
        .change_labels(at(&all), &uids([1]), &give, true)
        .await
        .unwrap();
    assert_eq!(acted.done, uids([1]));
    // One went meanwhile.
    fake.trick(
        "X-GM-LABELS (",
        Trick::Meanwhile(|state| {
            state.move_at_gmail(2, ALL_MAIL, BIN);
        }),
    );
    let acted = connection
        .change_labels(at(&all), &uids([2, 3]), &give, true)
        .await
        .unwrap();
    assert_eq!((acted.done, acted.gone), (uids([3]), uids([2])));
    // Refused: nobody knows, and a word that it was not understood means that nothing was done.
    fake.trick(
        "X-GM-LABELS (",
        Trick::Say("{tag} NO [CANNOT] never\r\n".to_owned()),
    );
    let acted = connection
        .change_labels(at(&all), &uids([4]), &give, true)
        .await
        .unwrap();
    assert_eq!(acted.unknown, uids([4]));
    assert!(matches!(acted.error, Some(ImapError::Refused(_))));
    fake.trick("X-GM-LABELS (", Trick::Say("{tag} BAD what\r\n".to_owned()));
    let acted = connection
        .change_labels(at(&all), &uids([4]), &give, true)
        .await
        .unwrap();
    assert_eq!(acted.left, uids([4]));
    assert_eq!(labels(&fake, 4), [] as [std::string::String; 0]);
}

#[tokio::test]
async fn a_label_that_cannot_be_given_is_refused_before_anything_is_sent() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &[]);
    let mut connection = fake.connect().await;
    let all = named(ALL_MAIL);
    for wrong in [Vec::new(), vec![GmailLabel::Other], vec![own("a"); 101]] {
        let error = connection
            .change_labels(at(&all), &uids([1]), &wrong, true)
            .await
            .unwrap_err();
        assert!(matches!(error, ImapError::InvalidInput(_)), "{wrong:?}");
    }
    assert_eq!(fake.count("UID STORE"), 0);
    let elsewhere = Fake::with_mails(PLAIN, 1);
    let mut connection = elsewhere.connect().await;
    let error = connection
        .change_labels(at(&inbox()), &uids([1]), &[own("a")], true)
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::Unsupported(Feature::Gmail)));
    assert_eq!(elsewhere.count("STORE"), 0);
}

/// Wherever the connection breaks, what is said to be done is done, and what is said to be left is not.
#[tokio::test]
async fn a_change_that_was_cut_off_says_what_is_known() {
    let mut size = 0;
    loop {
        let fake = Fake::labelled();
        fake.deliver(ALL_MAIL, 1, &["\\Inbox"]);
        fake.state().cut_output = Some(next_size(&mut size));
        let Ok(mut connection) = fake.try_connect().await else {
            continue;
        };
        let all = named(ALL_MAIL);
        let (first, travel) = (uids([1]), [own("Travel")]);
        let change = connection.change_labels(at(&all), &first, &travel, true);
        let is_there = |fake: &Fake| labels(fake, 1).contains(&"Travel".to_owned());
        let Ok(acted) = change.await else {
            assert!(!is_there(&fake), "it was refused, and done");
            continue;
        };
        if acted.done.contains(uid(1)) {
            assert!(is_there(&fake));
            break;
        }
        assert!(
            acted.unknown.contains(uid(1)) || !is_there(&fake),
            "{acted:?}"
        );
    }
}

#[tokio::test]
async fn labels_come_with_the_flags() {
    let fake = Fake::labelled();
    for id in 1..=2 {
        fake.deliver(ALL_MAIL, id, &["\\Inbox", "Travel"]);
    }
    let mut connection = fake.connect().await;
    let all = named(ALL_MAIL);
    let batch = connection.flags(at(&all), &uids([1])).await.unwrap();
    let read = batch.found[0].gmail.as_ref().unwrap().read_labels();
    assert_eq!(read.unwrap(), [own("Travel"), GmailLabel::Inbox]);
    let batch = connection.messages(at(&all), &uids([1])).await.unwrap();
    let gmail = batch.found[0].gmail.as_ref().unwrap();
    assert_eq!((gmail.message_id, gmail.thread_id), (Some(1), Some(1_001)));
    assert_eq!(gmail.read_labels().unwrap().len(), 2);
    // The folder says nothing of its own label.
    let batch = connection.flags(at(&inbox()), &uids([1])).await.unwrap();
    let read = batch.found[0].gmail.as_ref().unwrap().read_labels();
    assert_eq!(read.unwrap(), [own("Travel")]);
    // Flags that came by themselves are not taken for all there is to know.
    fake.trick(
        "(UID FLAGS X-GM-LABELS)",
        Trick::First("* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n".to_owned()),
    );
    let batch = connection.flags(at(&all), &uids([1])).await.unwrap();
    assert_eq!(batch.found.len(), 1);
    assert!(!batch.found[0].flags.seen && batch.found[0].gmail.is_some());
}

/// A label that was changed elsewhere is found as a flag is.
#[tokio::test]
async fn a_changed_label_is_a_change() {
    let fake = Fake::labelled();
    for id in 1..=3 {
        fake.deliver(ALL_MAIL, id, &["\\Inbox"]);
    }
    let mut connection = fake.connect().await;
    let all = named(ALL_MAIL);
    let open = connection.open(&all).await.unwrap().clone();
    fake.state().relabel(2, "Travel", true);
    let known = uids(1..=3);
    let check = connection
        .check_folder(KnownFolder {
            name: &all,
            validity: open.validity,
            uid_next: open.uid_next,
            modseq: open.highest_modseq,
            uids: &known,
        })
        .await
        .unwrap();
    let FolderCheck::Changes(found) = check else {
        panic!("the same folder");
    };
    assert_eq!(found.level, SyncLevel::CondStore);
    assert!(found.flags_complete && found.arrived.is_empty());
    let [changed] = found.flags.as_slice() else {
        panic!("one of them: {:?}", found.flags);
    };
    assert_eq!(changed.uid, uid(2));
    let read = changed.gmail.as_ref().unwrap().read_labels().unwrap();
    assert_eq!(read, [own("Travel"), GmailLabel::Inbox]);
}

#[tokio::test]
async fn messages_are_found_by_label_and_by_gmails_number() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 11, &["\\Inbox"]);
    fake.deliver(ALL_MAIL, 12, &["\\Inbox", "Travel/K&APY-ln"]);
    fake.deliver(ALL_MAIL, 13, &[]);
    let mut connection = fake.connect().await;
    let all = named(ALL_MAIL);
    for (condition, found) in [
        (Condition::Is(Term::Label(GmailLabel::Inbox)), uids([1, 2])),
        (Condition::Not(Term::Label(GmailLabel::Inbox)), uids([3])),
        (
            Condition::Is(Term::Label(own("Travel/K\u{f6}ln"))),
            uids([2]),
        ),
        (
            Condition::AnyOf(vec![Term::GmailMessage(11), Term::GmailMessage(13)]),
            uids([1, 3]),
        ),
        (Condition::Is(Term::GmailMessage(99)), uids([])),
    ] {
        let query = Query {
            conditions: vec![condition.clone()],
            newest: None,
        };
        let there = connection.search(at(&all), &query).await.unwrap();
        assert_eq!(there, found, "{condition:?}");
    }
    let elsewhere = Fake::with_mails(PLAIN, 1);
    let mut connection = elsewhere.connect().await;
    for term in [Term::Label(GmailLabel::Inbox), Term::GmailMessage(1)] {
        let query = Query {
            conditions: vec![Condition::Is(term)],
            newest: None,
        };
        let error = connection.search(at(&inbox()), &query).await.unwrap_err();
        assert!(matches!(error, ImapError::Unsupported(Feature::Gmail)));
    }
}

/// A flag is of the message, whichever folder it was opened in, and a move out of the bin brings it back to All Mail.
#[tokio::test]
async fn one_message_is_in_the_bin_or_in_all_mail() {
    let fake = Fake::labelled();
    fake.deliver(ALL_MAIL, 1, &["\\Inbox", "Travel"]);
    let mut connection = fake.connect().await;
    let (all, bin) = (named(ALL_MAIL), named(BIN));
    connection
        .change_flags(at(&all), &uids([1]), &[Flag::Seen], true)
        .await
        .unwrap();
    assert!(fake.inbox(|inbox| inbox.mails[0].flags.contains("\\Seen")));
    let moved = connection
        .move_messages(at(&all), &uids([1]), &bin)
        .await
        .unwrap();
    let there = moved.done[0].1.unwrap().uid;
    assert_eq!(fake.whereabouts(1).unwrap().0, BIN);
    assert!(fake.inbox(|inbox| inbox.mails.is_empty()));
    let one = there.into();
    let moved = connection.move_messages(at(&bin), &one, &all).await;
    assert_eq!(moved.unwrap().done.len(), 1);
    assert_eq!(
        fake.whereabouts(1).unwrap(),
        (ALL_MAIL.to_owned(), vec!["Travel".to_owned()])
    );
}
