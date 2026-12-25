//! Conversations by the ids messages carry.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use my_mail_model::{AccountId, DeltaCursor, FolderRole, RemoteMessage, Subject, Timestamp};
use proptest::prelude::*;
use rusqlite::Connection;

use super::*;
use crate::actions::transaction;
use crate::messages::{self, MessageChange, MessagePage, MessagesApplied};
use crate::testing::{add_account, add_folders, database, remote_folder, remote_message};

const NOW: Timestamp = Timestamp::from_unix_millis(1_000_000);

struct Bench {
    connection: Connection,
    account: AccountId,
    inbox: FolderId,
    sent: FolderId,
}

/// A mail: its number at the server, its `Message-ID`, those it names, and its subject.
#[derive(Debug, Clone)]
struct Mail {
    server_id: String,
    internet_id: Option<String>,
    references: Vec<String>,
    subject: String,
}

fn mail(name: &str, references: &[&str], subject: &str) -> Mail {
    Mail {
        server_id: format!("in.1.{name}"),
        internet_id: Some(name.to_owned()),
        references: references.iter().map(|&name| name.to_owned()).collect(),
        subject: subject.to_owned(),
    }
}

impl Mail {
    fn change(&self) -> MessageChange {
        let message = RemoteMessage {
            conversation: None,
            subject: Subject::new(&self.subject),
            ..remote_message(&self.server_id, 1)
        };
        let id = |name: &String| InternetId::new(&format!("{name}@example.com")).unwrap();
        MessageChange::UpsertNamed(
            message,
            MailNames {
                internet_id: self.internet_id.as_ref().map(id),
                references: References::of(self.references.iter().map(id)),
            },
        )
    }
}

impl Bench {
    fn new() -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let folders = vec![
            remote_folder("in", FolderRole::Inbox),
            remote_folder("sent", FolderRole::SentItems),
        ];
        let ids = add_folders(&mut connection, account, folders);
        Self {
            connection,
            account,
            inbox: ids[0],
            sent: ids[1],
        }
    }

    fn page(&mut self, folder: FolderId, changes: Vec<MessageChange>) -> MessagesApplied {
        let page = MessagePage {
            changes,
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        messages::apply(
            &mut self.connection,
            Path::new("mail.db"),
            folder,
            page,
            NOW,
        )
        .unwrap()
    }

    fn comes(&mut self, mail: &Mail) -> MessagesApplied {
        self.page(self.inbox, vec![mail.change()])
    }

    fn all(&self, sql: &str) -> Vec<(String, Option<String>)> {
        let mut statement = self.connection.prepare(sql).unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        rows.unwrap().collect::<Result<_, _>>().unwrap()
    }

    fn of(&self, name: &str) -> Option<String> {
        let all = self.all("SELECT server_id, conversation_id FROM messages");
        let found = all
            .into_iter()
            .find(|(id, _)| *id == format!("in.1.{name}"));
        found.expect("the message is there").1
    }

    /// The messages by their conversations.
    fn talks(&self) -> BTreeSet<BTreeSet<String>> {
        let mut talks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (id, talk) in self.all("SELECT server_id, conversation_id FROM messages") {
            let talk = talk.unwrap_or_else(|| id.clone());
            talks.entry(talk).or_default().insert(id);
        }
        talks.into_values().collect()
    }

    fn ids(&self) -> usize {
        self.all("SELECT internet_id, conversation_id FROM thread_ids")
            .len()
    }
}

#[test]
fn an_answer_is_in_the_conversation_of_what_it_answers() {
    let mut bench = Bench::new();
    bench.comes(&mail("a", &[], "Plans"));
    bench.comes(&mail("b", &["a"], "Re: Plans"));
    // It only names the last one, and calls itself something else.
    bench.comes(&mail("c", &["b"], "Lunch"));
    bench.comes(&mail("d", &[], "Plans"));
    assert!(bench.of("a").is_some_and(|one| one.starts_with("my-mail:")));
    assert_eq!(bench.of("a"), bench.of("b"));
    assert_eq!(bench.of("a"), bench.of("c"));
    // The same subject alone means nothing.
    assert_ne!(bench.of("a"), bench.of("d"));
}

#[test]
fn answers_to_a_mail_that_nobody_has_are_together() {
    let mut bench = Bench::new();
    bench.comes(&mail("b", &["a"], "Re: Plans"));
    bench.comes(&mail("c", &["a"], "Re: Plans"));
    assert_eq!(bench.of("b"), bench.of("c"));
    // And it comes after all.
    bench.comes(&mail("a", &[], "Plans"));
    assert_eq!(bench.of("a"), bench.of("b"));
}

/// Somebody in Bcc got the mail under an id that no copy of it has. What they answer belongs to the mail in Sent.
#[test]
fn an_answer_from_somebody_in_bcc_is_with_the_mail_they_got() {
    let mut bench = Bench::new();
    let account = bench.account.to_string();
    bench
        .connection
        .execute(
            "INSERT INTO parcel_ids VALUES ('bcc@example.com', ?1, 'a@example.com', 5)",
            [&account],
        )
        .unwrap();
    bench.comes(&mail("a", &[], "Plans"));
    bench.comes(&mail("b", &["bcc"], "Re: Plans"));
    assert_eq!(bench.of("a"), bench.of("b"));
    // Also when the copy comes after the answer.
    bench.comes(&mail("d", &["bcc", "b"], "Re: Plans"));
    assert_eq!(bench.talks().len(), 1);
}

#[test]
fn a_mail_of_two_conversations_makes_them_one_when_all_have_its_subject() {
    let mut bench = Bench::new();
    bench.comes(&mail("b", &["x"], "Re: Plans"));
    let mut other = mail("c", &["y"], "AW: plans");
    other.server_id = "sent.1.c".to_owned();
    bench.page(bench.sent, vec![other.change()]);
    assert_eq!(bench.talks().len(), 2);
    let applied = bench.comes(&mail("d", &["y", "x"], "Fwd: Plans"));
    assert_eq!(bench.talks().len(), 1);
    // The other folder's list shows another row now.
    assert_eq!(applied.moved_from, [bench.sent]);
    // What is still to come goes there too.
    bench.comes(&mail("e", &["y"], "Else"));
    assert_eq!(bench.talks().len(), 1);
}

/// Whoever knows ids of two conversations can put a mail of theirs into one of them, and that is all, whatever comes first: a mailbox is
/// read from the newest mail to the oldest.
#[test]
fn a_stranger_ties_no_conversations_together() {
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for subject in ["Plans", "Lunch", "Else", ""] {
        for order in ORDERS {
            let mut bench = Bench::new();
            let mails = [
                mail("a", &[], "Plans"),
                mail("b", &[], "Lunch"),
                mail("evil", &["a", "b"], subject),
            ];
            for at in order {
                bench.comes(&mails[at]);
            }
            assert_ne!(bench.of("a"), bench.of("b"), "{subject} {order:?}");
            // What is read again stays where it is, and an answer finds its place.
            let before = bench.talks();
            for at in order {
                bench.comes(&mails[at]);
            }
            assert_eq!(bench.talks(), before, "{subject} {order:?}");
            for (name, to) in [("c", "a"), ("d", "b")] {
                bench.comes(&mail(name, &[to], "Changed"));
                assert_eq!(bench.of(name), bench.of(to), "{subject} {order:?}");
            }
        }
    }
}

/// An answer with another subject is in the conversation all the same, whether it comes before what it answers or after.
#[test]
fn an_answer_that_changed_the_subject_stays() {
    let mails = [
        mail("a", &[], "Plans"),
        mail("b", &["a"], "Re: Plans"),
        mail("c", &["a", "b"], "Lunch"),
    ];
    let mut turned = mails.clone();
    turned.reverse();
    for order in [mails, turned] {
        let mut bench = Bench::new();
        for mail in &order {
            bench.comes(mail);
        }
        assert_eq!(bench.talks().len(), 1);
    }
}

/// The same mail in two folders is in one conversation, also where somebody changed the subject.
#[test]
fn copies_are_together() {
    let mut bench = Bench::new();
    bench.comes(&mail("a", &[], "Plans"));
    bench.comes(&mail("b", &["a"], "Lunch"));
    let mut copy = mail("a", &[], "Plans");
    copy.server_id = "sent.1.a".to_owned();
    bench.page(bench.sent, vec![copy.change()]);
    assert_eq!(bench.talks().len(), 1);
}

/// Another mail has the id of one that is here already, by mistake or on purpose. It begins its own conversation, and answers to the first go on
/// coming to that one.
#[test]
fn an_id_that_is_used_twice_stays_with_the_first() {
    let mut bench = Bench::new();
    bench.comes(&mail("a", &[], "Plans"));
    bench.comes(&mail("b", &["a"], "Re: Plans"));
    bench.comes(&mail("c", &["b"], "Re: Plans"));
    let mut other = mail("other", &[], "Lunch");
    other.internet_id = Some("a".to_owned());
    for _ in 0..2 {
        bench.comes(&other);
        assert_ne!(bench.of("other"), bench.of("a"));
        bench.comes(&mail("d", &["a"], "Re: Plans"));
        for one in ["b", "c", "d"] {
            assert_eq!(bench.of(one), bench.of("a"));
        }
        bench.comes(&mail("a", &[], "Plans"));
    }
}

/// Past [`MOST_ASKED`] nobody is asked any more.
#[test]
fn a_very_long_conversation_is_not_asked_through() {
    for (many, together) in [(MOST_ASKED, 1), (MOST_ASKED + 1, 2)] {
        let mut bench = Bench::new();
        let answers = (0..many).map(|number| mail(&number.to_string(), &["a"], "Lunch").change());
        let answers = answers.collect();
        bench.page(bench.inbox, answers);
        bench.comes(&mail("a", &[], "Plans"));
        assert_eq!(bench.talks().len(), together, "{many}");
    }
}

/// The long one keeps its name, so that a mail does not write all of it again.
#[test]
fn the_smaller_conversation_becomes_some_of_the_larger() {
    let mut bench = Bench::new();
    bench.comes(&mail("a", &[], "Plans"));
    bench.comes(&mail("b", &["a"], "Plans"));
    bench.comes(&mail("x", &[], "Plans"));
    let large = bench.of("a");
    bench.comes(&mail("m", &["a", "x"], "Plans"));
    assert_eq!(bench.of("x"), large);
    assert_eq!(bench.of("m"), large);
}

#[test]
fn what_the_server_says_holds() {
    let mut bench = Bench::new();
    let with = |id: &str, talk: Option<&str>, references: &[&str]| {
        let MessageChange::UpsertNamed(message, names) = mail(id, references, "Plans").change()
        else {
            panic!("it has names");
        };
        let conversation = talk.map(|talk| talk.parse().unwrap());
        MessageChange::UpsertNamed(
            RemoteMessage {
                conversation,
                ..message
            },
            names,
        )
    };
    bench.page(
        bench.inbox,
        vec![with("a", Some("t1"), &[]), with("b", Some("t2"), &["a"])],
    );
    assert_eq!(bench.of("b").as_deref(), Some("t2"));
    assert_eq!(bench.ids(), 0);
    // Without a name and without references it is one of its own.
    let nameless = Mail {
        internet_id: None,
        ..mail("c", &[], "Plans")
    };
    bench.comes(&nameless);
    assert_eq!(bench.of("c"), None);
}

/// A page that has a message again, whole or in part, with its names or without, changes nothing in its conversation.
#[test]
fn a_conversation_stays_when_a_message_is_written_again() {
    let mut bench = Bench::new();
    bench.comes(&mail("b", &["a"], "Re: Plans"));
    bench.comes(&mail("c", &["b"], "Re: Plans"));
    let before = bench.of("c");
    let again = mail("c", &["b"], "Re: Plans");
    bench.comes(&again);
    let MessageChange::UpsertNamed(message, _) = again.change() else {
        panic!("it has names");
    };
    bench.page(bench.inbox, vec![MessageChange::Upsert(message.clone())]);
    bench.page(
        bench.inbox,
        vec![MessageChange::Update {
            server_id: message.server_id,
            patch: my_mail_model::MessagePatch {
                read: Some(true),
                ..Default::default()
            },
        }],
    );
    assert_eq!(bench.of("c"), before);
    assert_eq!(bench.of("b"), before);
    let refs = bench.all("SELECT refs, NULL FROM message_refs ORDER BY message_id");
    assert_eq!(refs[1].0, "<b@example.com>");
}

#[test]
fn ids_go_with_the_last_message_of_their_conversation() {
    let mut bench = Bench::new();
    bench.comes(&mail("a", &["x"], "Plans"));
    bench.comes(&mail("b", &["y"], "Lunch"));
    assert_eq!(bench.ids(), 4);
    let gone = MessageChange::Remove("in.1.a".parse().unwrap());
    bench.page(bench.inbox, vec![gone]);
    // Not at once: it may only have moved to a folder that is read next.
    assert_eq!(bench.ids(), 4);
    let (inbox, sent) = (bench.inbox, bench.sent);
    for folder in [inbox, sent] {
        messages::restart_sync(&mut bench.connection, Path::new("mail.db"), folder).unwrap();
    }
    // Not while the other folder is still read either.
    bench.comes(&mail("b", &["y"], "Lunch"));
    assert_eq!(bench.ids(), 4);
    bench.page(sent, Vec::new());
    let left = bench.all("SELECT internet_id, NULL FROM thread_ids ORDER BY 1");
    let left: Vec<&str> = left.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(left, ["b@example.com", "y@example.com"]);
}

#[test]
fn the_index_of_conversations_is_used() {
    let bench = Bench::new();
    let plan = |sql: &str| -> String {
        let mut statement = bench
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let lines = statement
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap();
        lines.collect::<Result<Vec<_>, _>>().unwrap().join("; ")
    };
    let of = format!(
        "SELECT 1 FROM messages WHERE account_id = 'a' AND conversation_id = 'my-mail:1' AND {MADE_HERE}"
    );
    assert!(plan(&of).contains("messages_by_talk"), "{}", plan(&of));
}

/// The references as a new start reads them, and that they go with the message.
#[tokio::test]
async fn an_answer_gets_the_references() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let folder = store
        .call(|connection, _| {
            let account = add_account(connection, 1).id;
            let folders = vec![remote_folder("in", FolderRole::Inbox)];
            Ok(add_folders(connection, account, folders)[0])
        })
        .await
        .unwrap();
    let page = MessagePage {
        changes: vec![
            mail("a", &["x", "y"], "Plans").change(),
            mail("b", &[], "Plans").change(),
        ],
        cursor: DeltaCursor::Done("link".parse().unwrap()),
    };
    let added = store.apply_message_page(folder, page).await.unwrap().added;
    let line = |references: References| references.to_line();
    let of = store.references(added[0]).await.unwrap();
    assert_eq!(line(of), "<x@example.com> <y@example.com>");
    assert!(store.references(added[1]).await.unwrap().is_empty());
}

/// The mails that are joined by ids they name, whatever comes first: the connected parts of a graph.
fn joined(mails: &[Mail]) -> BTreeSet<BTreeSet<String>> {
    let mut parts: Vec<(BTreeSet<String>, BTreeSet<String>)> = Vec::new();
    for mail in mails {
        let mut names: BTreeSet<String> = mail.references.iter().cloned().collect();
        names.extend(mail.internet_id.clone());
        let mut members = BTreeSet::from([mail.server_id.clone()]);
        parts.retain(|(others, theirs)| {
            let is_apart = names.is_disjoint(others);
            if !is_apart {
                names.extend(others.iter().cloned());
                members.extend(theirs.iter().cloned());
            }
            is_apart
        });
        parts.push((names, members));
    }
    parts.into_iter().map(|(_, members)| members).collect()
}

fn mails() -> impl Strategy<Value = Vec<Mail>> {
    let one = (
        any::<bool>(),
        prop::collection::vec(0_u8..14, 0..4),
        0_u8..3,
    );
    prop::collection::vec(one, 1..12).prop_map(|all| {
        all.into_iter()
            .enumerate()
            .map(|(number, (is_named, references, subject))| Mail {
                server_id: format!("in.1.{number}"),
                internet_id: is_named.then(|| number.to_string()),
                references: references.iter().map(ToString::to_string).collect(),
                subject: format!("Subject {subject}"),
            })
            .collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// With one subject the order makes no difference, nor does a mail that comes again.
    #[test]
    fn the_order_makes_no_difference(
        mails in mails(),
        order in prop::collection::vec(any::<prop::sample::Index>(), 0..30),
    ) {
        let mails: Vec<Mail> = mails
            .into_iter()
            .map(|mail| Mail { subject: "Re: Plans".to_owned(), ..mail })
            .collect();
        let mut bench = Bench::new();
        for at in order {
            bench.comes(at.get(&mails));
        }
        for mail in &mails {
            bench.comes(mail);
        }
        prop_assert_eq!(bench.talks(), joined(&mails));
    }

    /// Whatever the subjects, nobody is with somebody that no ids lead to.
    #[test]
    fn nobody_is_with_strangers(mails in mails()) {
        let mut bench = Bench::new();
        for mail in &mails {
            bench.comes(mail);
        }
        let joined = joined(&mails);
        for talk in bench.talks() {
            prop_assert!(joined.iter().any(|part| talk.is_subset(part)));
        }
        let ids = bench.ids();
        let inbox = bench.inbox;
        bench.db(|db, account| sweep(db, account, inbox));
        prop_assert_eq!(bench.ids(), ids);
    }
}

impl Bench {
    fn db<T>(&mut self, work: impl FnOnce(Db<'_>, &str) -> Result<T, StoreError>) -> T {
        let account = self.account.to_string();
        transaction(&mut self.connection, Path::new("mail.db"), |db| {
            work(db, &account)
        })
        .unwrap()
    }
}
