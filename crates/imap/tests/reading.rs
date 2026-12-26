//! Lists of messages, their flags, previews and content.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{
    BARE, CONDSTORE, EVERYTHING, Fake, PLAIN, Trick, at, inbox, mail, named, numbers, uid, uids,
    validity,
};
use my_mail_imap::{
    Condition, Content, ErrorKind, Feature, FolderRef, ImapError, PartPath, Preview, Query, Term,
    UidSet,
};

#[tokio::test]
async fn a_folder_is_read_from_the_newest() {
    for capabilities in [EVERYTHING, CONDSTORE, PLAIN, BARE] {
        let fake = Fake::with_mails(capabilities, 30);
        fake.inbox(|inbox| {
            inbox.remove(7);
            inbox.flag(29, "\\Seen", true);
        });
        let mut connection = fake.connect().await;
        let inbox = inbox();
        let folder = connection.open(&inbox).await.unwrap();
        assert_eq!((folder.exists, folder.validity), (29, validity(7)));
        assert_eq!(folder.uid_next, Some(uid(31)));
        assert!(folder.permanent_flags.any_keyword && !folder.read_only);

        let all = connection.list_uids(at(&inbox)).await.unwrap();
        assert_eq!(all, uids((1..=30).filter(|n| *n != 7)));
        let newest = connection.newest_uids(at(&inbox), 3).await.unwrap();
        assert_eq!(numbers(&newest), [28, 29, 30]);
        assert_eq!(connection.newest_uids(at(&inbox), 99).await.unwrap(), all);
        assert!(
            connection
                .newest_uids(at(&inbox), 0)
                .await
                .unwrap()
                .is_empty()
        );

        let batch = connection
            .messages(at(&inbox), &uids([7, 29, 30]))
            .await
            .unwrap();
        assert_eq!(numbers(&batch.gone), [7]);
        assert!(batch.left.is_empty() && batch.unreadable.is_empty());
        let message = &batch.found[0];
        assert!(message.uid == uid(29) && message.flags.seen);
        assert!(
            message
                .header
                .0
                .starts_with(b"Message-ID: <m29@example.org>")
        );
        assert_eq!(message.structure.as_ref().unwrap().parts().len(), 1);
        assert_eq!(message.modseq.is_some(), connection.can(Feature::CondStore));
        assert_eq!(message.received.unwrap().unix_millis(), 1_772_359_200_000);
        // Reading marked nothing.
        assert_eq!(fake.count("BODY["), 0);
        assert!(!format!("{batch:?}").contains("Number"));
    }
}

#[tokio::test]
async fn an_empty_folder_is_not_asked_about() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    assert!(connection.list_uids(at(&inbox)).await.unwrap().is_empty());
    assert!(
        connection
            .newest_uids(at(&inbox), 5)
            .await
            .unwrap()
            .is_empty()
    );
    let none = connection.messages(at(&inbox), &uids([])).await.unwrap();
    assert_eq!(none.found, []);
    assert_eq!(fake.count("UID"), 0);
}

#[tokio::test]
async fn at_most_500_messages_at_once() {
    let fake = Fake::with_mails(PLAIN, 1_100);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let mut left = connection.list_uids(at(&inbox)).await.unwrap();
    let mut sizes = Vec::new();
    while !left.is_empty() {
        let batch = connection.messages(at(&inbox), &left).await.unwrap();
        sizes.push(batch.found.len());
        left = batch.left;
    }
    assert_eq!(sizes, [500, 500, 100]);
    let flags = connection
        .flags(at(&inbox), &uids(1..=1_101))
        .await
        .unwrap();
    assert_eq!(flags.found.len(), 1_100);
    assert_eq!(numbers(&flags.gone), [1_101]);
    assert!(flags.left.is_empty() && flags.unreadable.is_empty());
}

#[tokio::test]
async fn a_server_with_a_smaller_limit_is_obeyed() {
    let fake = Fake::with_mails(&format!("{PLAIN} MESSAGELIMIT=10"), 25);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let batch = connection
        .messages(at(&inbox), &uids(1..=25))
        .await
        .unwrap();
    assert_eq!(batch.found.len(), 10);
    assert_eq!(batch.left, uids(1..=15));

    // Learned from a result: what was not looked at is not gone.
    let fake = Fake::with_mails(PLAIN, 5);
    let mut connection = fake.connect().await;
    connection.open(&inbox).await.unwrap();
    fake.trick(
        "UID FETCH",
        Trick::Say(
            "* 5 FETCH (UID 5 BODY[HEADER.FIELDS (DATE)] {2}\r\n\r\n)\r\n{tag} OK [MESSAGELIMIT 1 5] some\r\n"
                .to_owned(),
        ),
    );
    let batch = connection.messages(at(&inbox), &uids(1..=5)).await.unwrap();
    assert_eq!((batch.found.len(), batch.left), (1, uids(1..=4)));
    assert!(batch.gone.is_empty());
    let batch = connection.messages(at(&inbox), &uids(1..=4)).await.unwrap();
    assert_eq!(batch.found.len(), 1);
}

#[tokio::test]
async fn a_monstrous_message_does_not_hide_the_others() {
    let fake = Fake::with_mails(PLAIN, 3);
    fake.inbox(|inbox| {
        let mut raw = b"References:".to_vec();
        raw.extend(b" <x@example.org>".repeat(100_000));
        raw.extend(b"\r\nSubject: big\r\n\r\nbody");
        inbox.add(&raw)
    });
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let batch = connection.messages(at(&inbox), &uids(1..=5)).await.unwrap();
    assert_eq!(batch.found.len(), 4);
    assert_eq!(numbers(&batch.gone), [5]);
    let big = &batch.found[3];
    assert!(big.header_cut && big.structure.is_err());
    assert_eq!(big.header.0.len(), 128 * 1024);
    assert!(!batch.found[0].header_cut && batch.found[0].structure.is_ok());
    assert!(connection.is_usable());
}

#[tokio::test]
async fn a_message_that_cannot_be_described_at_all_is_named() {
    let fake = Fake::with_mails(PLAIN, 2);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    connection.open(&inbox).await.unwrap();
    let flags = "x".repeat(1_100_000);
    for _ in 0..2 {
        fake.trick(
            "UID FETCH",
            Trick::First(format!("* 9 FETCH (UID 9 FLAGS ({flags}))\r\n")),
        );
        fake.trick(
            "UID SEARCH",
            Trick::Say("* SEARCH 9\r\n{tag} OK it is there\r\n".to_owned()),
        );
    }
    let batch = connection
        .messages(at(&inbox), &uids([1, 2, 9]))
        .await
        .unwrap();
    assert_eq!(batch.found.len(), 2);
    assert_eq!(numbers(&batch.unreadable), [9]);
    assert!(batch.gone.is_empty());
}

#[tokio::test]
async fn memory_is_bounded_and_the_rest_comes_later() {
    let fake = Fake::new(PLAIN);
    fake.inbox(|inbox| {
        for id in 0..40 {
            let mut raw = format!("Subject: {id}").into_bytes();
            raw.extend(vec![b'x'; 1_000_000]);
            raw.extend(b"\r\n\r\n");
            inbox.add(&raw);
        }
    });
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let mut left = uids(1..=40);
    let mut sizes = Vec::new();
    while !left.is_empty() {
        let batch = connection.messages(at(&inbox), &left).await.unwrap();
        sizes.push(batch.found.len());
        assert!(batch.gone.is_empty());
        left = batch.left;
    }
    assert_eq!(sizes.iter().sum::<usize>(), 40);
    assert!(sizes.len() > 1 && sizes[0] <= 34, "{sizes:?}");
}

#[tokio::test]
async fn a_download_comes_in_portions_and_goes_on_where_it_stopped() {
    let fake = Fake::new(PLAIN);
    let mut raw = mail(1);
    raw.extend((0..700_000_u32).map(|n| b'a' + u8::try_from(n % 26).unwrap()));
    fake.inbox(|inbox| inbox.add(&raw));
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let folder = at(&inbox);
    let mut whole = Vec::new();
    let size = connection
        .download(folder, uid(1), Content::Whole, 0, 10_000_000, &mut whole)
        .await
        .unwrap();
    assert_eq!((size, &whole), (raw.len() as u64, &raw));
    assert_eq!(fake.count("UID FETCH"), 3);

    let mut rest = Vec::new();
    let size = connection
        .download(
            folder,
            uid(1),
            Content::Whole,
            600_000,
            10_000_000,
            &mut rest,
        )
        .await
        .unwrap();
    assert_eq!((size, rest.as_slice()), (raw.len() as u64, &raw[600_000..]));

    let mut part = Vec::new();
    let path = PartPath::new("1").unwrap();
    connection
        .download(
            folder,
            uid(1),
            Content::Part(&path),
            0,
            10_000_000,
            &mut part,
        )
        .await
        .unwrap();
    assert!(raw.ends_with(&part) && part.starts_with(b"Hello"));
    let mut header = Vec::new();
    connection
        .download(folder, uid(1), Content::Headers, 0, 1_000, &mut header)
        .await
        .unwrap();
    assert!(header.ends_with(b"\r\n\r\n"));

    let mut much = Vec::new();
    let error = connection
        .download(folder, uid(1), Content::Whole, 0, 300_000, &mut much)
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ImapError::ContentTooLarge { limit: 300_000 }
    ));
    assert!(much.len() <= 300_000);
    let error = connection
        .download(folder, uid(9), Content::Whole, 0, 1_000, &mut much)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(connection.is_usable());
}

#[tokio::test]
async fn a_portion_that_was_not_asked_for_is_refused() {
    for answer in [
        "* 1 FETCH (UID 1 BODY[]<5> {3}\r\nabc)\r\n{tag} OK\r\n".to_owned(),
        format!(
            "* 1 FETCH (UID 1 BODY[] {{400000}}\r\n{})\r\n{{tag}} OK\r\n",
            "x".repeat(400_000)
        ),
    ] {
        let fake = Fake::with_mails(PLAIN, 1);
        let mut connection = fake.connect().await;
        let inbox = inbox();
        connection.open(&inbox).await.unwrap();
        fake.trick("UID FETCH", Trick::Say(answer));
        let mut target = Vec::new();
        let error = connection
            .download(
                at(&inbox),
                uid(1),
                Content::Whole,
                0,
                1_000_000,
                &mut target,
            )
            .await
            .unwrap_err();
        assert!(matches!(error, ImapError::Protocol(_)), "{error:?}");
        assert_eq!(target, [0_u8; 0]);
    }
}

#[tokio::test]
async fn previews_come_from_the_text_or_from_the_server() {
    let one = PartPath::new("1").unwrap();
    let inbox = inbox();
    let fake = Fake::with_mails(PLAIN, 3);
    let mut connection = fake.connect().await;
    let found = connection
        .previews(at(&inbox), &[(uid(1), one.clone()), (uid(3), one.clone())])
        .await
        .unwrap();
    assert_eq!(
        found[1],
        (uid(3), Preview::Raw(b"Hello number 3\r\n".to_vec()))
    );
    assert_eq!(found.len(), 2);

    let fake = Fake::with_mails(&format!("{PLAIN} PREVIEW"), 2);
    let mut connection = fake.connect().await;
    connection.open(&inbox).await.unwrap();
    fake.trick(
        "PREVIEW",
        Trick::Say(
            "* 1 FETCH (UID 1 PREVIEW \"Dear Ann\")\r\n* 2 FETCH (UID 2 PREVIEW NIL)\r\n{tag} OK\r\n"
                .to_owned(),
        ),
    );
    let found = connection
        .previews(at(&inbox), &[(uid(1), one.clone()), (uid(2), one.clone())])
        .await
        .unwrap();
    assert_eq!(found[0].1, Preview::Text("Dear Ann".to_owned()));
    assert_eq!(found[1].1, Preview::Raw(b"Hello number 2\r\n".to_vec()));
    let many = vec![(uid(1), one); 501];
    assert!(connection.previews(at(&inbox), &many).await.is_err());
}

#[tokio::test]
async fn beginnings_are_no_longer_than_asked() {
    let one = PartPath::new("1").unwrap();
    let inbox = inbox();
    // A server with previews is asked for the text all the same.
    let fake = Fake::with_mails(&format!("{PLAIN} PREVIEW"), 3);
    let mut connection = fake.connect().await;
    let parts = [3, 9, 1].map(|number| (uid(number), one.clone()));
    let found = connection.beginnings(at(&inbox), &parts, 5).await.unwrap();
    // By number, without the one that is not there.
    assert_eq!(
        found,
        [(uid(1), b"Hello".to_vec()), (uid(3), b"Hello".to_vec())]
    );
    let all = connection.beginnings(at(&inbox), &parts, 1_000).await;
    assert_eq!(all.unwrap()[1].1, b"Hello number 3\r\n");
    assert_eq!(connection.beginnings(at(&inbox), &[], 5).await.unwrap(), []);
    let many = vec![(uid(1), one); 501];
    let refused = connection.beginnings(at(&inbox), &many, 5).await;
    assert!(matches!(refused, Err(ImapError::InvalidInput(_))));
}

#[tokio::test]
async fn a_folder_numbered_anew_is_noticed_before_anything_is_read() {
    let fake = Fake::with_mails(PLAIN, 3);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    fake.inbox(|inbox| inbox.validity = 8);
    let error = connection
        .messages(at(&inbox), &uids([1]))
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::Renumbered { now } if now == validity(8)));
    assert_eq!(fake.count("UID FETCH"), 0);

    // While it is open.
    let now = FolderRef {
        name: &inbox,
        validity: validity(8),
    };
    fake.trick(
        "NOOP",
        Trick::First("* OK [UIDVALIDITY 9] anew\r\n".to_owned()),
    );
    fake.inbox(|inbox| inbox.validity = 9);
    connection.keep_alive().await.unwrap();
    assert!(connection.take_hints().everything);
    let error = connection.flags(now, &uids([1])).await.unwrap_err();
    assert!(matches!(error, ImapError::Renumbered { now } if now == validity(9)));

    // Without any numbers nothing can be kept in step.
    fake.trick(
        "SELECT",
        Trick::Say("* 3 EXISTS\r\n{tag} OK\r\n".to_owned()),
    );
    let error = connection.open(&named("Archive")).await.unwrap_err();
    assert!(matches!(error, ImapError::NoUids));
    let error = connection.open(&named("Nowhere")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn searching() {
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::with_mails(capabilities, 12);
        fake.inbox(|inbox| inbox.flag(12, "\\Seen", true));
        let mut connection = fake.connect().await;
        let inbox = inbox();
        let mut query = Query {
            conditions: vec![Condition::Is(Term::Subject("Number 1".to_owned()))],
            newest: None,
        };
        let found = connection.search(at(&inbox), &query).await.unwrap();
        assert_eq!(numbers(&found), [1, 10, 11, 12]);
        query.newest = Some(2);
        let found = connection.search(at(&inbox), &query).await.unwrap();
        assert_eq!(numbers(&found), [11, 12]);
        query.conditions = vec![Condition::Is(Term::Anywhere("Übung".to_owned()))];
        assert!(
            connection
                .search(at(&inbox), &query)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(fake.count("CHARSET UTF-8 TEXT <6>"), 1);
        query.conditions = vec![Condition::Is(Term::Gmail("has:attachment".to_owned()))];
        let error = connection.search(at(&inbox), &query).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }
}

/// The numbers of so many messages do not fit into one line of an answer.
#[tokio::test]
async fn a_large_folder_is_searched_in_portions() {
    const COUNT: u32 = 120_000;
    let fake = Fake::new(PLAIN);
    fake.inbox(|inbox| {
        inbox.next = 4_000_000_000;
        for _ in 0..COUNT {
            inbox.add(b"Subject: Hello\r\n\r\nHello\r\n");
        }
        inbox.mails[7].raw = b"Subject: Hello\r\n\r\nThe oldest\r\n".to_vec();
    });
    let first = uid(4_000_000_000);
    let last = uid(4_000_000_000 + COUNT - 1);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let mut query = Query {
        conditions: vec![Condition::Is(Term::Subject("hello".to_owned()))],
        newest: None,
    };
    let all = connection.search(at(&inbox), &query).await.unwrap();
    assert_eq!(all, UidSet::range(first, last));
    assert_eq!(fake.count("UID SEARCH"), 3);
    // Only as far as is needed.
    query.newest = Some(60_000);
    let newest = connection.search(at(&inbox), &query).await.unwrap();
    assert_eq!(newest, UidSet::range(uid(last.get() - 59_999), last));
    assert_eq!(fake.count("UID SEARCH"), 5);
    // And as far as there is something.
    query.newest = Some(1);
    query.conditions = vec![Condition::Is(Term::Anywhere("oldest".to_owned()))];
    let found = connection.search(at(&inbox), &query).await.unwrap();
    assert_eq!(numbers(&found), [4_000_000_007]);
    assert_eq!(fake.count("UID SEARCH"), 8);
    // A server that does not know the last place by its sign is told the number.
    fake.trick(
        "UID SEARCH 70001:*",
        Trick::Say("{tag} BAD what is *\r\n".to_owned()),
    );
    let found = connection.search(at(&inbox), &query).await.unwrap();
    assert_eq!(numbers(&found), [4_000_000_007]);
    assert_eq!(fake.count("UID SEARCH 70001:120000 "), 1);
}

#[tokio::test]
async fn one_message_is_found_by_its_exact_id() {
    let fake = Fake::with_mails(PLAIN, 12);
    // Contains the id of number 1 and is another one.
    fake.inbox(|inbox| inbox.add(b"Message-ID: <x>\r\nReferences: <m1@example.org>\r\n\r\n"));
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let found = connection
        .find_message(at(&inbox), "<m1@example.org>", None)
        .await
        .unwrap();
    assert_eq!(numbers(&found), [1]);
    // The server's index has not seen it yet, but it is among the new ones.
    fake.trick(
        "HEADER Message-ID",
        Trick::Say("* SEARCH\r\n{tag} OK\r\n".to_owned()),
    );
    let found = connection
        .find_message(at(&inbox), "<m12@example.org>", Some(uid(11)))
        .await
        .unwrap();
    assert_eq!(numbers(&found), [12]);
    assert!(
        connection
            .find_message(at(&inbox), "a b", None)
            .await
            .is_err()
    );
}

/// "Every number there is" is a short answer, and reading each of them would take for ever, or all of the memory.
#[tokio::test]
async fn a_server_that_names_every_number_is_not_believed() {
    let everything = "* ESEARCH (TAG \"{tag}\") UID ALL 1:4294967295\r\n{tag} OK\r\n";
    for limit in ["", " MESSAGELIMIT=1"] {
        let fake = Fake::with_mails(&format!("{EVERYTHING}{limit}"), 12);
        let mut connection = fake.connect().await;
        let inbox = inbox();
        // The index knows nothing, and the list of what came since says all.
        fake.trick(
            "HEADER Message-ID",
            Trick::Say("* ESEARCH (TAG \"{tag}\") UID\r\n{tag} OK\r\n".to_owned()),
        );
        fake.trick("RETURN (ALL) UID 11:", Trick::Say(everything.to_owned()));
        let found = connection
            .find_message(at(&inbox), "<m12@example.org>", Some(uid(11)))
            .await;
        assert!(matches!(found, Err(ImapError::Incomplete)), "{found:?}");
    }
    let fake = Fake::with_mails(EVERYTHING, 12);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    fake.trick("UID SEARCH", Trick::Say(everything.to_owned()));
    let newest = connection.newest_uids(at(&inbox), 3).await.unwrap();
    assert_eq!(newest.len(), 3);
}

#[tokio::test]
async fn the_beginning_of_a_content_is_enough() {
    let fake = Fake::with_mails(EVERYTHING, 1);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let folder = at(&inbox);
    let raw = mail(1);
    let start = connection
        .beginning(folder, uid(1), Content::Whole, 10)
        .await
        .unwrap();
    assert_eq!(start, raw[..10]);
    let all = connection
        .beginning(folder, uid(1), Content::Whole, 200_000)
        .await
        .unwrap();
    assert_eq!(all, raw);
    let error = connection
        .beginning(folder, uid(9), Content::Whole, 10)
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::NoContent), "{error:?}");
}

/// A server that describes another message than the one asked for: that one is not taken, neither for the one asked for nor as one
/// that was found.
#[tokio::test]
async fn a_description_of_another_message_is_not_taken() {
    let fake = Fake::with_mails(PLAIN, 3);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    connection.open(&inbox).await.unwrap();
    fake.trick("UID FETCH", Trick::Swap("(UID 2 ", "(UID 9 "));
    let batch = connection
        .messages(at(&inbox), &uids([1, 2]))
        .await
        .unwrap();
    // The second was asked for once more, by itself.
    let found: Vec<u32> = batch.found.iter().map(|one| one.uid.get()).collect();
    assert_eq!(found, [1, 2]);
    assert!(batch.gone.is_empty() && batch.unreadable.is_empty());
    // Another that exists, which nobody asked about.
    for _ in 0..8 {
        fake.trick("UID FETCH", Trick::Swap("(UID 2 ", "(UID 3 "));
    }
    let batch = connection.messages(at(&inbox), &uids([2])).await.unwrap();
    assert_eq!(batch.found.len(), 0, "{batch:?}");
    assert_eq!(batch.unreadable, uids([2]));
    fake.state().tricks.clear();
    for _ in 0..8 {
        fake.trick("UID FETCH", Trick::Swap("(UID 2 ", "(UID 3 "));
    }
    let batch = connection.flags(at(&inbox), &uids([2])).await.unwrap();
    assert_eq!(batch.found.len(), 0, "{batch:?}");
}

/// Gmail's ids, without anything else of the messages.
#[tokio::test]
async fn gmails_ids_come_in_a_few_commands() {
    let fake = Fake::with_mails(&format!("{PLAIN} X-GM-EXT-1"), 6_000);
    fake.inbox(|inbox| {
        for mail in &mut inbox.mails {
            let id = 0x18f0_0000_0000_0000 + u64::from(mail.uid);
            mail.gmail = Some((id, id - u64::from(mail.uid % 2)));
        }
        // The server says nothing of this one.
        inbox.mails[9].gmail = None;
        inbox.remove(20);
    });
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let batch = connection
        .gmail_ids(at(&inbox), &uids(1..=6_000))
        .await
        .unwrap();
    assert_eq!(batch.found.len(), 5_998);
    let first = batch.found[0];
    assert_eq!((first.uid, first.message), (uid(1), 0x18f0_0000_0000_0001));
    assert_eq!(first.thread, Some(0x18f0_0000_0000_0000));
    assert_eq!(numbers(&batch.gone), [20]);
    assert_eq!(numbers(&batch.unreadable), [10]);
    assert!(batch.left.is_empty() && batch.busy.is_none());
    // Two portions, and once more for each of the two that were missing in the answer.
    assert!(fake.count("UID FETCH") <= 4, "{}", fake.count("UID FETCH"));
}

#[tokio::test]
async fn gmails_ids_are_only_asked_for_at_gmail() {
    let fake = Fake::with_mails(PLAIN, 1);
    let mut connection = fake.connect().await;
    let error = connection
        .gmail_ids(at(&inbox()), &uids([1]))
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::Unsupported(Feature::Gmail)));
    assert_eq!(fake.count("FETCH"), 0);
}

#[tokio::test]
async fn gmails_ids_that_were_read_before_a_refusal_are_kept() {
    let fake = Fake::with_mails(&format!("{PLAIN} X-GM-EXT-1 MESSAGELIMIT=2"), 4);
    fake.inbox(|inbox| {
        for mail in &mut inbox.mails {
            mail.gmail = Some((u64::from(mail.uid), 1));
        }
    });
    let mut connection = fake.connect().await;
    let inbox = inbox();
    connection.open(&inbox).await.unwrap();
    fake.trick("UID FETCH", Trick::Late(std::time::Duration::ZERO));
    fake.trick(
        "UID FETCH",
        Trick::Say("{tag} NO [UNAVAILABLE] later\r\n".to_owned()),
    );
    let batch = connection
        .gmail_ids(at(&inbox), &uids(1..=4))
        .await
        .unwrap();
    assert_eq!(
        batch
            .found
            .iter()
            .map(|ids| ids.uid.get())
            .collect::<Vec<_>>(),
        [3, 4]
    );
    assert_eq!(numbers(&batch.left), [1, 2]);
    assert!(batch.busy.is_some());
}
