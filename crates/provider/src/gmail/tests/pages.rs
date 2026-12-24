//! What is new: the first round, those after it, and the way back when the history ends.

use my_mail_model::Timestamp;
use proptest::prelude::*;

use super::*;

#[tokio::test]
async fn the_newest_come_first_and_everything_follows() {
    let gmail = FakeGmail::start().await;
    let trip = gmail.add_label("Trip");
    for number in 0..130 {
        let id = gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello");
        if number % 3 == 0 {
            gmail.relabel(&id, &["STARRED", trip.as_str()], &["INBOX", "UNREAD"]);
        }
    }
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    assert!(!holder.read(&mailbox).await.unwrap());
    // At once there are fifty to see, in the two batches that takes.
    assert_eq!(holder.held.len(), 50);
    assert_eq!(count(&gmail, "POST batch"), 2);
    // What happens while the rest is listed is told first, in a page of its own.
    let new = gmail.deliver_text("bob@example.com", "New", "Hello");
    let first = gmail.messages()[1].id.clone();
    gmail.relabel(&first, &[], &["UNREAD"]);
    assert!(!holder.read(&mailbox).await.unwrap());
    assert_eq!(holder.held.len(), 51);
    assert!(holder.held.contains_key(&server(&new)));
    assert_eq!(holder.round(&mailbox).await, 2);
    gmail.delete(&first);
    assert_eq!(holder.round(&mailbox).await, 1);
    assert!(holder.held.contains_key(&server(&new)));
    holder.assert_same(&gmail).await;

    // A round in which nothing happened asks one thing.
    let _ = gmail.take_asked();
    assert_eq!(holder.round(&mailbox).await, 1);
    assert_eq!(gmail.asked().len(), 1);
    assert_eq!(count(&gmail, "history"), 1);
}

#[tokio::test]
async fn changed_labels_ask_for_no_message() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..5)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let trip = gmail.add_label("Trip");
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    let _ = gmail.take_asked();
    gmail.relabel(&ids[0], &["STARRED"], &["UNREAD"]);
    gmail.relabel(&ids[1], &[], &["INBOX"]);
    gmail.relabel(&ids[2], &["TRASH", trip.as_str()], &["INBOX"]);
    // Nothing my-mail shows: Gmail's own guesses.
    gmail.relabel(&ids[3], &["IMPORTANT"], &[]);
    // On and off again.
    gmail.relabel(&ids[4], &["STARRED"], &[]);
    gmail.relabel(&ids[4], &[], &["STARRED"]);
    holder.round(&mailbox).await;
    assert_eq!(count(&gmail, "GET messages"), 0, "{:?}", gmail.asked());
    holder.assert_same(&gmail).await;
}

#[tokio::test]
async fn a_label_of_another_name_or_of_none_is_understood() {
    let gmail = FakeGmail::start().await;
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    // Made after the labels were read, and put on.
    let new = gmail.add_label("New");
    gmail.relabel(&id, &[new.as_str()], &[]);
    holder.round(&mailbox).await;
    holder.assert_same(&gmail).await;
    // Put on, and deleted before anybody looks.
    let short = gmail.add_label("Short");
    gmail.relabel(&id, &[short.as_str()], &[]);
    mailbox.client().delete_label(&short).await.unwrap();
    holder.round(&mailbox).await;
    holder.assert_same(&gmail).await;
}

#[tokio::test]
async fn a_long_history_is_told_in_pages_and_survives_a_new_start() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    for number in 0..250 {
        gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello");
    }
    let _ = gmail.take_asked();
    assert!(!holder.read(&mailbox).await.unwrap());
    let before = holder.cursor.clone();
    assert!(!holder.read(&mailbox).await.unwrap());
    assert_eq!(count(&gmail, "history"), 1, "it is read once");
    // The same page can be asked for again.
    holder.cursor = before;
    assert!(!holder.read(&mailbox).await.unwrap());
    assert_eq!(count(&gmail, "history"), 1);
    // A new start of my-mail knows only the cursor.
    let mailbox = super::mailbox(&gmail);
    assert_eq!(holder.round(&mailbox).await, 1);
    holder.assert_same(&gmail).await;
}

#[tokio::test]
async fn an_expired_history_takes_nothing_away() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..120)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    gmail.relabel(&ids[0], &["STARRED"], &["INBOX", "UNREAD"]);
    gmail.relabel(&ids[1], &["TRASH"], &["INBOX"]);
    gmail.delete(&ids[2]);
    gmail.deliver_text("bob@example.com", "New", "Hello");
    gmail.expire_history();
    assert!(!holder.read(&mailbox).await.unwrap());
    assert_eq!(holder.cursor, None);
    assert_eq!(holder.held.len(), 120);
    holder.round(&mailbox).await;
    holder.assert_same(&gmail).await;
}

/// Reads one page, and my-mail ends.
async fn read_and_end(holder: &mut Holder, gmail: &FakeGmail) -> bool {
    holder.read(&mailbox(gmail)).await.unwrap()
}

#[tokio::test]
async fn the_first_round_ends_however_often_my_mail_does() {
    let gmail = FakeGmail::start().await;
    let trip = gmail.add_label("Trip");
    let ids: Vec<MessageId> = (0..600)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mut holder = Holder::default();
    let mut pages = 0;
    while !read_and_end(&mut holder, &gmail).await {
        pages += 1;
        assert!(
            pages < 14,
            "every second page brings a hundred, whoever reads it"
        );
        assert!(holder.held.len() >= (pages - 1) / 2 * 100, "{pages}");
        // Meanwhile mail comes and goes, above the place and below it, and is marked.
        gmail.deliver_text("bob@example.com", &format!("New {pages}"), "Hello");
        gmail.delete(&ids[pages * 7]);
        gmail.delete(&ids[600 - pages * 7]);
        gmail.relabel(&ids[pages * 11], &["STARRED", trip.as_str()], &["INBOX"]);
        gmail.relabel(&ids[600 - pages * 11], &["TRASH"], &["INBOX", "UNREAD"]);
    }
    // The newest, and six of each kind, the last of which ends it.
    assert_eq!(pages, 12);
    assert!(holder.held.len() >= 580);
    holder.round(&mailbox(&gmail)).await;
    holder.assert_same(&gmail).await;
}

#[tokio::test]
async fn a_huge_history_ends_however_often_my_mail_does() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..700)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mut holder = Holder::default();
    holder.round(&mailbox(&gmail)).await;
    // More records than a page of the history has.
    for id in &ids {
        gmail.relabel(id, &["STARRED"], &[]);
        gmail.relabel(id, &[], &["UNREAD"]);
    }
    for number in 0..150 {
        gmail.deliver_text("bob@example.com", &format!("New {number}"), "Hello");
    }
    let mut pages = 1;
    while !read_and_end(&mut holder, &gmail).await {
        // The newest were told already, and what happens to them now is told by the next round.
        let newest = gmail.messages().last().unwrap().id.clone();
        gmail.relabel(&newest, &["TRASH"], &["INBOX"]);
        gmail.relabel(&ids[pages], &["SPAM"], &["INBOX"]);
        gmail.deliver_text("bob@example.com", &format!("Late {pages}"), "Hello");
        pages += 1;
        assert!(pages < 12, "the round does not end");
    }
    assert_eq!(pages, 9);
    holder.round(&mailbox(&gmail)).await;
    holder.assert_same(&gmail).await;
}

/// What is in memory is of one round; a cursor of another is not answered from it.
#[tokio::test]
async fn an_older_round_is_not_told_from_the_memory_of_a_newer() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    let arrive = || {
        for number in 0..150 {
            gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello");
        }
    };
    arrive();
    holder.read(&mailbox).await.unwrap();
    let old = holder.cursor.clone();
    holder.round(&mailbox).await;
    arrive();
    holder.read(&mailbox).await.unwrap();
    let _ = gmail.take_asked();
    let page = mailbox.message_page(old.as_ref()).await.unwrap();
    assert_eq!(count(&gmail, "GET history"), 1);
    assert_eq!(page.news.len(), 50);
}

/// More happened than is worth reading, or the pages of the history go round in a circle.
#[tokio::test]
async fn a_history_without_an_end_leads_to_the_lists() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..3)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    gmail.delete(&ids[0]);
    gmail.relabel(&ids[1], &["STARRED"], &[]);
    let page = r#"{"history":[],"historyId":"5","nextPageToken":"again"}"#;
    gmail.fail("GET history", 2, Fault::Body(page.to_owned()));
    assert!(!holder.read(&mailbox).await.unwrap());
    assert_eq!(holder.cursor, None);
    assert_eq!(holder.held.len(), 3);
    holder.round(&mailbox).await;
    holder.assert_same(&gmail).await;
}

/// It ends while my-mail is closed: in the middle of the lists, and in the middle of what happened.
#[tokio::test]
async fn a_history_that_ends_within_a_round_takes_nothing_away() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..350)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mut holder = Holder::default();
    assert!(!read_and_end(&mut holder, &gmail).await);
    assert!(!read_and_end(&mut holder, &gmail).await);
    gmail.delete(&ids[349]);
    gmail.relabel(&ids[348], &["STARRED"], &["INBOX"]);
    gmail.expire_history();
    // The lists go on to their end; only then it shows.
    let mut most = holder.held.len();
    while holder.cursor.is_some() {
        read_and_end(&mut holder, &gmail).await;
        assert!(holder.held.len() >= most, "nothing goes for a history");
        most = holder.held.len();
    }
    assert_eq!(most, 350);
    while !read_and_end(&mut holder, &gmail).await {}
    holder.assert_same(&gmail).await;

    for id in &ids[..300] {
        gmail.relabel(id, &["STARRED"], &[]);
    }
    assert!(!read_and_end(&mut holder, &gmail).await);
    gmail.delete(&ids[0]);
    gmail.expire_history();
    assert!(!read_and_end(&mut holder, &gmail).await);
    assert_eq!(holder.cursor, None);
    assert_eq!(holder.held.len(), 349);
    while !read_and_end(&mut holder, &gmail).await {}
    holder.assert_same(&gmail).await;
}

/// The number is taken before anything is read: what happens between the two is told by the history.
#[tokio::test]
async fn the_history_is_marked_before_anything_is_read() {
    let gmail = FakeGmail::start().await;
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let mailbox = mailbox(&gmail);
    // The Inbox is listed, and before anybody hears of it something happens.
    gmail.fail("GET messages?", 1, Fault::Slow(Duration::from_millis(300)));
    let before = gmail.history_id();
    let mut holder = Holder::default();
    let happen = async {
        while count(&gmail, "GET messages?") == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        gmail.relabel(&id, &["STARRED"], &[]);
    };
    let (read, ()) = tokio::join!(holder.read(&mailbox), happen);
    assert!(!read.unwrap());
    let cursor = holder.cursor.clone().unwrap();
    assert_eq!(cursor.link().as_str(), format!("v1:list:{before}:0"));
}

/// A list of labels may be older than the history that names one.
#[tokio::test]
async fn a_label_the_list_does_not_have_yet_is_not_lost() {
    let gmail = FakeGmail::start().await;
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    let new = gmail.add_label("New");
    gmail.relabel(&id, &[new.as_str()], &[]);
    let old = r#"{"labels":[{"id":"INBOX","name":"INBOX","type":"system"}]}"#;
    gmail.fail("GET labels", 1, Fault::Body(old.to_owned()));
    holder.round(&mailbox).await;
    assert_eq!(holder.held[&server(&id)].categories, [category("New")]);
}

/// While mail leaves the lists all the time, one may have slipped through: they are read again, though not at once, and my-mail's own
/// new start does not forget it.
#[tokio::test]
async fn lists_that_never_agree_are_due_again() {
    let gmail = FakeGmail::start().await;
    for number in 0..250 {
        gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello");
    }
    let left = r#"{"historyId":"9","history":[{"id":"9","messagesDeleted":[{"message":{"id":"18c0ffffffffffff"}}]}]}"#;
    gmail.fail("GET history", 4, Fault::Body(left.to_owned()));
    let mut holder = Holder::default();
    let first = mailbox(&gmail);
    holder.read(&first).await.unwrap();
    // The first is what happened meanwhile, the other three are of the lists.
    holder.read(&first).await.unwrap();
    let before = Timestamp::now().unix_millis();
    holder.read(&first).await.unwrap();
    let again = |holder: &Holder| -> i64 {
        let text = holder.cursor.as_ref().unwrap().link().as_str().to_owned();
        let (_, again) = text.split_once("again=").expect(&text);
        again.split(':').next().unwrap().parse().unwrap()
    };
    let due = again(&holder);
    let hour = 60 * 60 * 1000;
    assert!((before + hour..=Timestamp::now().unix_millis() + hour).contains(&due));
    // The lists agree the next time, and what the first ones hid is still missing.
    let second = mailbox(&gmail);
    holder.round(&second).await;
    assert_eq!(again(&holder), due);
    holder.round(&second).await;
    assert_eq!(again(&holder), due);

    // Those that agreed at once are not read again.
    let mut holder = Holder::default();
    holder.round(&second).await;
    let cursor = holder.cursor.unwrap();
    assert!(!cursor.link().as_str().contains("again"));
}

/// It is in the list or the history, and gone when it is read.
#[tokio::test]
async fn a_message_that_goes_within_a_page_is_taken_away() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..3)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let gone = format!("GET messages/{}", ids[1].as_str());
    let mailbox = mailbox(&gmail);
    gmail.fail(&gone, 1, Fault::status(404, "notFound"));
    let page = mailbox.message_page(None).await.unwrap();
    let removed = |news: &[MessageNews]| -> Vec<ServerId> {
        news.iter()
            .filter_map(|one| match one {
                MessageNews::Removed(id) => Some(id.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(page.news.len(), 3);
    assert_eq!(removed(&page.news), [server(&ids[1])]);

    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    let new = gmail.deliver_text("bob@example.com", "New", "Hello");
    let gone = format!("GET messages/{}", new.as_str());
    gmail.fail(&gone, 1, Fault::status(404, "notFound"));
    let page = mailbox.message_page(holder.cursor.as_ref()).await.unwrap();
    assert_eq!(page.news.len(), 1);
    assert_eq!(removed(&page.news), [server(&new)]);
}

/// What happens between two pages of the history may be told by neither.
#[tokio::test]
async fn the_next_round_begins_at_the_lowest_number_a_page_named() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    let from = gmail.history_id().to_string().parse::<u64>().unwrap();
    for (what, now, next) in [
        ("pageToken=b", from + 9, ""),
        ("GET history", from + 2, r#","nextPageToken":"b""#),
    ] {
        let page = format!(r#"{{"history":[],"historyId":"{now}"{next}}}"#);
        gmail.fail(what, 1, Fault::Body(page));
    }
    assert!(holder.read(&mailbox).await.unwrap());
    let cursor = holder.cursor.unwrap();
    assert_eq!(cursor.link().as_str(), format!("v1:rest:{}", from + 2));
}

/// One message's failure that says when to come back is the whole mailbox's.
#[tokio::test]
async fn a_message_that_says_when_to_come_back_is_not_fetched_by_itself() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let what = format!("GET messages/{}", id.as_str());
    gmail.fail(&what, 9, later(503, "backendError", 40));
    let page = mailbox.message_page(holder.cursor.as_ref()).await;
    let wait = page.unwrap_err().retry_after().unwrap();
    assert!(wait > Duration::from_secs(30), "{wait:?}");
}

#[tokio::test]
async fn foreign_cursors_and_lists_that_are_due_begin_anew() {
    let gmail = FakeGmail::start().await;
    let second = mailbox(&gmail);
    for text in ["v1:rest:x", "https://graph.example.com/delta?token=1"] {
        let cursor = DeltaCursor::Done(text.parse().unwrap());
        let error = second.message_page(Some(&cursor)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::CursorExpired);
    }
    // Lists that never agreed are due again.
    let cursor = DeltaCursor::Done(
        format!("v1:rest:{}:again=1", gmail.history_id())
            .parse()
            .unwrap(),
    );
    let error = second.message_page(Some(&cursor)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::CursorExpired);
}

#[tokio::test]
async fn one_that_gmail_fails_to_give_holds_nobody_up() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    let ids: Vec<MessageId> = (0..3)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let bad = format!("GET messages/{}", ids[1].as_str());
    gmail.fail(&bad, 99, Fault::status(500, "backendError"));
    let page = mailbox.message_page(holder.cursor.as_ref()).await.unwrap();
    assert!(page.cursor.is_done());
    let each: Vec<ServerId> = page
        .news
        .into_iter()
        .map(|news| match news {
            MessageNews::Fetch(id) => id,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(each.len(), 3);
    assert!(mailbox.message(&server(&ids[0])).await.unwrap().is_some());
    let failed = mailbox.message(&server(&ids[1])).await;
    assert!(matches!(failed, Err(NewsError::Item(_))));
}

#[tokio::test]
async fn a_busy_gmail_says_how_long_to_wait_and_the_cursor_stays() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    holder.round(&mailbox).await;
    gmail.deliver_text("bob@example.com", "New", "Hello");
    gmail.fail("GET history", 1, Fault::throttled(40));
    let cursor = holder.cursor.clone();
    let Err(NewsError::Mailbox(error)) = holder.read(&mailbox).await else {
        panic!("it has to wait");
    };
    assert_eq!(error.kind(), ErrorKind::Throttled);
    let wait = error.retry_after().unwrap();
    assert!(wait > Duration::from_secs(30), "{wait:?}");
    assert_eq!(holder.cursor, cursor);
    // Until then nothing is sent, whoever asks.
    let _ = gmail.take_asked();
    let error = mailbox.categories().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Throttled);
    assert_eq!(gmail.asked(), []);
    // A new start knows nothing of that, and Gmail takes it.
    holder.round(&super::mailbox(&gmail)).await;
    holder.assert_same(&gmail).await;
}

#[derive(Debug, Clone)]
enum Step {
    Come(u8),
    Go(usize),
    Mark(usize, u8, u8),
    Forget,
    /// A label gets another life: made, or deleted.
    Label(usize),
    Restart,
    Read,
}

const MARKS: [&str; 7] = [
    "INBOX",
    "UNREAD",
    "STARRED",
    "TRASH",
    "SPAM",
    "SENT",
    "IMPORTANT",
];

fn some(bits: u8) -> Vec<&'static str> {
    let on = |bit: usize| bits & (1 << bit) != 0;
    MARKS
        .into_iter()
        .enumerate()
        .filter_map(|(bit, label)| on(bit).then_some(label))
        .collect()
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let step = prop_oneof![
        3 => any::<u8>().prop_map(Step::Come),
        1 => any::<usize>().prop_map(Step::Go),
        5 => (any::<usize>(), any::<u8>(), any::<u8>())
            .prop_map(|(at, on, off)| Step::Mark(at, on, off)),
        1 => Just(Step::Forget),
        1 => any::<usize>().prop_map(Step::Label),
        1 => Just(Step::Restart),
        5 => Just(Step::Read),
    ];
    prop::collection::vec(step, 0..60)
}

async fn play(steps: Vec<Step>) {
    let gmail = FakeGmail::start().await;
    let mut mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    let mut labels = vec![gmail.add_label("Trip")];
    for step in steps {
        let ids: Vec<MessageId> = gmail.messages().into_iter().map(|one| one.id).collect();
        let of = |at: usize| ids.get(at.checked_rem(ids.len())?);
        match step {
            Step::Come(bits) => {
                let raw = b"From: bob@example.com\r\nSubject: Hello\r\n\r\nHello\r\n";
                gmail.deliver(raw, &some(bits));
            }
            Step::Go(at) => {
                if let Some(id) = of(at) {
                    gmail.delete(id);
                }
            }
            Step::Mark(at, on, off) => {
                if let Some(id) = of(at) {
                    let mut on = some(on);
                    let off: Vec<&str> = some(off)
                        .into_iter()
                        .filter(|label| !on.contains(label))
                        .collect();
                    if let Some(own) = labels.get(at % (labels.len() + 1)) {
                        on.push(own.as_str());
                    }
                    gmail.relabel(id, &on, &off);
                }
            }
            Step::Forget => gmail.expire_history(),
            Step::Label(at) => {
                if at % 2 == 0 || labels.is_empty() {
                    labels.push(gmail.add_label(&format!("Label {at}")));
                } else {
                    let label = labels.swap_remove(at % labels.len());
                    mailbox.client().delete_label(&label).await.unwrap();
                }
            }
            Step::Restart => mailbox = super::mailbox(&gmail),
            Step::Read => {
                holder.read(&mailbox).await.unwrap();
            }
        }
    }
    // A label that is deleted, or gets another name, is in the list of categories, and the history says nothing of it.
    gmail.expire_history();
    while holder.cursor.is_some() {
        holder.read(&mailbox).await.unwrap();
    }
    holder.round(&mailbox).await;
    holder.round(&mailbox).await;
    holder.assert_same(&gmail).await;
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn the_holder_ends_up_like_the_mailbox(steps in steps()) {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(play(steps));
    }
}

/// The lists of a very large mailbox, which take longer than anybody waits, while mail comes, is read and is deleted, the connection
/// breaks and my-mail ends: what is new is there with the next page, and everything in the end.
#[tokio::test]
async fn what_happens_during_a_long_first_load_shows_at_once() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..6_000)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let quick = || {
        let mut mailbox = mailbox(&gmail);
        mailbox.wait = Duration::from_millis(20);
        mailbox
    };
    let mut mailbox = quick();
    let mut holder = Holder::default();
    assert!(!holder.read(&mailbox).await.unwrap());
    // Twelve pages of each list, one after the other.
    gmail.fail("GET messages?", 12, Fault::Slow(Duration::from_millis(150)));

    let (mut pages, mut while_listing) = (1, 0);
    let (mut is_restarted, mut broken) = (false, 0);
    let mut cursors = std::collections::HashSet::new();
    let mut places = std::collections::HashSet::new();
    loop {
        let new = gmail.deliver_text("bob@example.com", &format!("New {pages}"), "Hello");
        let newest = gmail.messages().iter().rev().nth(3).unwrap().id.clone();
        gmail.relabel(&newest, &[], &["UNREAD"]);
        let gone = gmail.messages().iter().rev().nth(7).unwrap().id.clone();
        gmail.delete(&gone);
        // How many pages only wait depends on the computer.
        if pages < 200 {
            gmail.relabel(&ids[3_000 + pages * 11], &["STARRED"], &["UNREAD"]);
            gmail.delete(&ids[pages * 13]);
        }
        if pages % 9 == 0 {
            gmail.fail("GET history", 3, Fault::LostRequest);
        }
        if !is_restarted && pages > 40 && !is_listing(&holder) {
            // The lists are there, and lost.
            is_restarted = true;
            mailbox = quick();
        }
        // What is new comes at the latest after a page of the lists.
        let mut is_over = false;
        for _ in 0..2 {
            let was_listing = is_listing(&holder);
            is_over = loop {
                match holder.read(&mailbox).await {
                    Ok(is_over) => break is_over,
                    Err(_) => broken += 1,
                }
                assert!(broken < 100, "it is never read");
            };
            let cursor = holder.cursor.clone().unwrap();
            assert!(
                cursors.insert(cursor.link().as_str().to_owned()),
                "{cursor:?}"
            );
            pages += 1;
            if let Some((_, after)) = cursor.link().as_str().split_once("after=") {
                places.insert(after.to_owned());
            }
            while_listing += usize::from(was_listing && is_listing(&holder));
            if is_over {
                break;
            }
        }
        if is_over {
            break;
        }
        assert!(holder.held.contains_key(&server(&new)), "{pages}");
        assert!(!holder.held.contains_key(&server(&gone)), "{pages}");
        assert!(!holder.held[&server(&newest)].unread, "{pages}");
        assert!(pages < 2_000, "it never ends");
    }
    assert!(while_listing > 5, "nobody waited: {while_listing}");
    assert!(is_restarted && broken > 3, "{pages}");
    // None of the lists' pages was told twice.
    assert!((55..=62).contains(&places.len()), "{}", places.len());
    holder.round(&mailbox).await;
    holder.assert_same(&gmail).await;
}

fn is_listing(holder: &Holder) -> bool {
    let cursor = holder.cursor.as_ref().unwrap();
    cursor.link().as_str().starts_with("v1:list:")
}

/// During the first load, what comes is new and is told so. When the history has ended nobody knows what of the newest mail is new, and
/// none of it is told as if it had just come.
#[tokio::test]
async fn old_mail_is_not_told_as_new_when_the_history_ends_in_the_first_load() {
    let gmail = FakeGmail::start().await;
    for number in 0..1_100 {
        gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello");
    }
    let mut mailbox = mailbox(&gmail);
    mailbox.wait = Duration::ZERO;
    let first = mailbox.message_page(None).await.unwrap();
    assert!(!first.is_live);
    // The lists take longer than the pages asked for here, and between two pages with news there may be one without.
    gmail.fail("GET messages?", 1, Fault::Slow(Duration::from_secs(60)));
    let next = async |cursor: &my_mail_model::DeltaCursor| {
        let mut cursor = cursor.clone();
        for _ in 0..3 {
            let page = mailbox.message_page(Some(&cursor)).await.unwrap();
            assert!(page.cursor.link().as_str().starts_with("v1:list:"));
            if !page.news.is_empty() {
                return page;
            }
            cursor = page.cursor;
        }
        panic!("nothing is told");
    };
    let new = gmail.deliver_text("bob@example.com", "New", "Hello");
    let live = next(&first.cursor).await;
    assert!(live.is_live && live.news.len() == 1);
    assert!(
        matches!(&live.news[0], MessageNews::Whole(placed) if placed.message.server_id == server(&new))
    );
    gmail.expire_history();
    let after = next(&live.cursor).await;
    assert!(!after.is_live && after.news.len() > 1);
    // From there on what comes is new again.
    gmail.deliver_text("bob@example.com", "Newer", "Hello");
    let live = next(&after.cursor).await;
    assert!(live.is_live && live.news.len() == 1);
}

/// More comes in between two pages of the lists than one page has.
#[tokio::test]
async fn much_new_mail_during_the_first_load_comes_in_pages_too() {
    let gmail = FakeGmail::start().await;
    for number in 0..900 {
        gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello");
    }
    let mailbox = mailbox(&gmail);
    let mut holder = Holder::default();
    assert!(!holder.read(&mailbox).await.unwrap());
    // The lists are read by now, without what comes next.
    assert!(!holder.read(&mailbox).await.unwrap());
    assert!(!is_listing(&holder));
    let new: Vec<ServerId> = (0..250)
        .map(|number| {
            let id = gmail.deliver_text("bob@example.com", &format!("New {number}"), "Hello");
            server(&id)
        })
        .collect();
    // Three pages of them, with one of the lists after each.
    for _ in 0..6 {
        assert!(!holder.read(&mailbox).await.unwrap());
    }
    assert!(new.iter().all(|id| holder.held.contains_key(id)));
    holder.round(&mailbox).await;
    holder.round(&mailbox).await;
    holder.assert_same(&gmail).await;
}
