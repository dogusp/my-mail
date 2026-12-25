//! Pages of a whole mailbox, from what a server says into a real store.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use my_mail_imap::ImapError;
use my_mail_model::{
    AppRegistration, CategoryName, Classification, DisplayName, FlagStatus, Folder, FolderName,
    FolderRole, Grouping, IdentityKey, Importance, ListScope, ListView, Marks, MessagePatch,
    NewAccount, Places, Preview, References, RemoteFolder, RemoteMessage, Subject, Whereabouts,
};
use my_mail_store::{Answer, FolderChange, FolderPage, WindowStart, Work};
use tempfile::TempDir;

use super::*;
use crate::config::Backoff;

/// What the server does when it is asked for one message.
#[derive(Clone)]
enum Whole {
    There(&'static str),
    /// It is there, and the server does not say where.
    Placeless,
    Fails,
    Offline,
}

/// A server that says what it is told to say.
#[derive(Default)]
struct Script {
    pages: Mutex<VecDeque<Result<NewsPage, ProviderError>>>,
    messages: Mutex<BTreeMap<String, Whole>>,
    /// The messages asked for, and the cursors the pages were asked for with.
    asked: Mutex<Vec<String>>,
}

fn open<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Source for Script {
    fn server_name(&self) -> &'static str {
        "the script"
    }

    fn page(
        &self,
        cursor: Option<&DeltaCursor>,
    ) -> impl Future<Output = Result<NewsPage, ProviderError>> + Send {
        let from = match cursor {
            None => "start".to_owned(),
            Some(DeltaCursor::Next(link)) => format!("next {}", link.as_str()),
            Some(DeltaCursor::Done(link)) => format!("done {}", link.as_str()),
        };
        open(&self.asked).push(from);
        std::future::ready(open(&self.pages).pop_front().unwrap())
    }

    fn message(
        &self,
        id: &ServerId,
    ) -> impl Future<Output = Result<Option<Placed>, NewsError>> + Send {
        open(&self.asked).push(id.to_string());
        let there = open(&self.messages).get(id.as_str()).cloned();
        std::future::ready(match there {
            None => Ok(None),
            Some(Whole::There(folder)) => Ok(Some(placed(id.as_str(), folder, "whole"))),
            Some(Whole::Placeless) => Ok(Some(Placed {
                place: None,
                ..placed(id.as_str(), "in", "whole")
            })),
            Some(Whole::Fails) => Err(NewsError::Item(ProviderError::WrongScope("the script"))),
            Some(Whole::Offline) => Err(NewsError::Mailbox(ImapError::StartOver.into())),
        })
    }
}

fn id(text: &str) -> ServerId {
    text.parse().unwrap()
}

fn placed(server_id: &str, folder: &str, subject: &str) -> Placed {
    Placed {
        message: RemoteMessage {
            server_id: id(server_id),
            conversation: None,
            from: None,
            sender: None,
            to: Vec::new(),
            cc: Vec::new(),
            subject: Subject::new(subject),
            preview: Preview::new(""),
            received_at: Timestamp::from_unix_millis(0),
            sent_at: None,
            read: false,
            draft: false,
            flag: FlagStatus::NotFlagged,
            flag_dates: None,
            categories: Vec::new(),
            importance: Importance::Normal,
            has_attachments: false,
            meeting: None,
            classification: Classification::Focused,
            size: None,
            protection: None,
        },
        place: Some(Whereabouts::Folder(id(folder))),
        internet_id: None,
        references: References::default(),
    }
}

fn whole(server_id: &str, folder: &str) -> MessageNews {
    MessageNews::Whole(Box::new(placed(server_id, folder, "whole")))
}

fn part(server_id: &str, subject: &str, folder: Option<&str>) -> MessageNews {
    MessageNews::Part {
        id: id(server_id),
        patch: Box::new(MessagePatch {
            subject: Some(Subject::new(subject)),
            ..MessagePatch::default()
        }),
        place: folder.map(|folder| Whereabouts::Folder(id(folder))),
    }
}

fn marks() -> Marks {
    Marks {
        places: Places::default(),
        unread: true,
        flagged: false,
        categories: vec![CategoryName::new("Trip").unwrap()],
    }
}

fn next(link: &str) -> DeltaCursor {
    DeltaCursor::Next(link.parse().unwrap())
}

fn done(link: &str) -> DeltaCursor {
    DeltaCursor::Done(link.parse().unwrap())
}

struct Bench {
    script: Script,
    store: Store,
    account: AccountId,
    folders: Vec<Folder>,
    _dir: TempDir,
}

const NOW: Trying = Trying {
    leave_out: false,
    backoff: Backoff {
        first: Duration::ZERO,
        longest: Duration::ZERO,
    },
};

/// Goes on without what the server fails to give.
const LAST: Trying = Trying {
    leave_out: true,
    ..NOW
};

impl Bench {
    /// An account with the folders "in" and "work".
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let account = store
            .add_account(NewAccount::microsoft(
                IdentityKey {
                    tenant_id: "00000000-0000-4000-8000-0000000000aa".parse().unwrap(),
                    object_id: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
                },
                "me@example.com".parse().unwrap(),
                DisplayName::new("Test Person"),
                AppRegistration::MyMail,
            ))
            .await
            .unwrap()
            .id;
        let folder = |name: &str, role| {
            FolderChange::Upsert(RemoteFolder {
                server_id: id(name),
                parent: None,
                name: FolderName::new(name),
                role,
                hidden: false,
                unread: 0,
                total: 0,
            })
        };
        let page = FolderPage {
            changes: vec![
                folder("in", FolderRole::Inbox),
                folder("work", FolderRole::Regular),
            ],
            cursor: done("folders"),
        };
        store.apply_folder_page(account, page).await.unwrap();
        Self {
            script: Script::default(),
            folders: store.folders(account).await.unwrap(),
            store,
            account,
            _dir: dir,
        }
    }

    /// The server says this next.
    fn says(&self, news: Vec<MessageNews>, cursor: DeltaCursor) {
        open(&self.script.pages).push_back(Ok(NewsPage {
            news,
            cursor,
            is_live: false,
        }));
    }

    fn has(&self, server_id: &str, whole: Option<Whole>) {
        let mut messages = open(&self.script.messages);
        match whole {
            Some(whole) => messages.insert(server_id.to_owned(), whole),
            None => messages.remove(server_id),
        };
    }

    async fn try_read(&self, trying: Trying) -> Result<PageRead<MailboxApplied>, StepError> {
        let storing = AtomicBool::new(false);
        let read = read(&self.script, &self.store, self.account, &storing, trying).await;
        let stored = matches!(read, Ok(PageRead::Stored { .. }));
        assert_eq!(storing.load(Ordering::SeqCst), stored);
        read
    }

    /// Reads a page, and gives what became of it with the link of the next one.
    async fn read(&self, trying: Trying) -> (MailboxApplied, Option<String>) {
        match self.try_read(trying).await.unwrap() {
            PageRead::Stored { applied, next } => (applied, next),
            PageRead::Restarted => panic!("nobody asked to start over"),
        }
    }

    /// What was asked for since the last time, in order of the names.
    fn asked(&self) -> Vec<String> {
        let mut asked = std::mem::take(&mut *open(&self.script.asked));
        asked.sort();
        asked
    }

    /// What is stored, as "folder/message subject".
    async fn stored(&self) -> Vec<String> {
        let mut all = Vec::new();
        for folder in &self.folders {
            let mut view = ListView::new(ListScope::Folder(folder.id));
            view.grouping = Grouping::Messages;
            let window = self
                .store
                .list_window(view, WindowStart::Offset(0), 100)
                .await;
            for row in window.unwrap().rows {
                let message = row.message;
                all.push(format!(
                    "{}/{} {}",
                    folder.name.as_str(),
                    message.server_id,
                    message.subject.as_str()
                ));
            }
        }
        all.sort();
        all
    }
}

#[tokio::test]
async fn what_is_not_stored_is_fetched_and_what_is_takes_the_part() {
    let bench = Bench::new().await;
    for (id, folder) in [("listed", "in"), ("marked", "work"), ("part", "in")] {
        bench.has(id, Some(Whole::There(folder)));
    }
    bench.says(
        vec![
            whole("whole", "in"),
            MessageNews::Listed {
                id: id("listed"),
                marks: marks(),
            },
            MessageNews::Marked {
                id: id("marked"),
                on: marks(),
                off: Marks::default(),
            },
            part("part", "older than the answer", None),
            // Said twice, asked for once; and for a message the page has whole, never.
            part("part", "older than the answer, too", None),
            part("whole", "changed", Some("work")),
            part("gone", "never seen", None),
        ],
        next("2"),
    );
    let (applied, link) = bench.read(NOW).await;
    assert_eq!(link.as_deref(), Some("2"));
    assert!(applied.in_full_pass && !applied.completed_full_pass);
    assert_eq!((applied.added.len(), applied.skipped), (4, 0));
    assert_eq!(bench.asked(), ["gone", "listed", "marked", "part", "start"]);
    let stored = [
        "in/listed whole",
        "in/part whole",
        "work/marked whole",
        "work/whole changed",
    ];
    assert_eq!(bench.stored().await, stored);

    // From here on they are known, in whatever folder.
    bench.says(
        vec![
            part("marked", "moved", Some("in")),
            part("listed", "changed", None),
            MessageNews::Removed(id("part")),
            // Gone, and spoken of again: only the server can say.
            part("part", "again", None),
        ],
        done("3"),
    );
    bench.has("part", None);
    let (applied, link) = bench.read(NOW).await;
    assert_eq!(link, None);
    assert!(applied.completed_full_pass);
    assert_eq!((applied.changed.len(), applied.removed.len()), (2, 1));
    assert_eq!(bench.asked(), ["next 2", "part"]);
    assert_eq!(
        bench.stored().await,
        ["in/listed changed", "in/marked moved", "work/whole changed"]
    );
}

#[tokio::test]
async fn an_expired_history_starts_over_and_removes_nothing_on_its_own_word() {
    let bench = Bench::new().await;
    bench.says(vec![whole("a", "in"), whole("b", "in")], done("1"));
    bench.read(NOW).await;
    bench.says(vec![whole("c", "work")], next("2"));
    bench.read(NOW).await;

    // In the middle of a round, too.
    let expired = || Err(ImapError::StartOver.into());
    open(&bench.script.pages).push_back(expired());
    assert!(matches!(bench.try_read(NOW).await, Ok(PageRead::Restarted)));
    bench.asked();
    // It names one of the three.
    bench.says(vec![whole("a", "in")], done("3"));
    let (applied, _) = bench.read(NOW).await;
    assert_eq!(bench.asked(), ["start"]);
    assert!(applied.completed_full_pass && applied.asks);
    assert_eq!(applied.removed, []);
    assert_eq!(bench.stored().await.len(), 3);
    let work = bench.store.next_work(bench.account, Timestamp::now()).await;
    let Some(Work::Check(mut doubtful)) = work.unwrap() else {
        panic!("what the pass did not name is asked about");
    };
    doubtful.sort_by(|one, other| one.as_str().cmp(other.as_str()));
    assert_eq!(doubtful, [id("b"), id("c")]);
    for one in doubtful {
        let now = Timestamp::now();
        let learned = bench.store.learn(bench.account, one, Answer::Gone, now);
        assert_eq!(learned.await.unwrap().removed.len(), 1);
    }
    assert_eq!(bench.stored().await, ["in/a whole"]);

    // "Start over", said to who starts, leads nowhere.
    open(&bench.script.pages).push_back(expired());
    assert!(matches!(bench.try_read(NOW).await, Ok(PageRead::Restarted)));
    open(&bench.script.pages).push_back(expired());
    let error = bench.try_read(NOW).await.unwrap_err();
    assert!(matches!(error, StepError::NoStart("the script")));
}

#[tokio::test]
async fn a_message_the_server_fails_to_give_is_asked_for_again() {
    let bench = Bench::new().await;
    bench.has("bad", Some(Whole::Fails));
    let page = || vec![part("bad", "", None), whole("good", "in")];
    // First the whole page fails, and nothing of it is stored.
    bench.says(page(), done("1"));
    let error = bench.try_read(NOW).await.unwrap_err();
    assert!(matches!(error, StepError::Item(_)));
    assert_eq!(bench.stored().await, [""; 0]);
    // In the end it is stored without the message.
    bench.says(page(), done("1"));
    let (applied, _) = bench.read(LAST).await;
    assert!(applied.completed_full_pass);
    assert_eq!(bench.stored().await, ["in/good whole"]);

    // The next rounds ask again: it still fails, which keeps nothing back, …
    bench.asked();
    for _ in 0..2 {
        bench.says(Vec::new(), done("2"));
        bench.read(NOW).await;
    }
    assert_eq!(bench.asked(), ["bad", "bad", "done 1", "done 2"]);
    // … a page that goes on does not, …
    bench.says(Vec::new(), next("3"));
    bench.read(NOW).await;
    assert_eq!(bench.asked(), ["done 2"]);
    // … nor one that speaks of it itself more than once, …
    bench.has("bad", Some(Whole::There("work")));
    bench.says(vec![part("bad", "", None)], done("4"));
    bench.read(NOW).await;
    assert_eq!(bench.asked(), ["bad", "next 3"]);
    assert_eq!(bench.stored().await, ["in/good whole", "work/bad whole"]);
    // … and once it is here nobody asks any more.
    bench.says(Vec::new(), done("5"));
    bench.read(NOW).await;
    assert_eq!(bench.asked(), ["done 4"]);
}

#[tokio::test]
async fn half_an_answer_is_never_stored() {
    let bench = Bench::new().await;
    // Where it is was not said: neither by the page, nor when it was asked for.
    bench.has("lost", Some(Whole::Placeless));
    let lost = Placed {
        place: None,
        ..placed("lost", "in", "whole")
    };
    bench.says(vec![MessageNews::Whole(Box::new(lost))], done("1"));
    let (applied, _) = bench.read(NOW).await;
    assert_eq!(
        applied,
        MailboxApplied {
            in_full_pass: true,
            completed_full_pass: true,
            ..MailboxApplied::default()
        }
    );
    bench.has("lost", Some(Whole::There("in")));
    bench.says(Vec::new(), done("2"));
    let (applied, _) = bench.read(NOW).await;
    assert_eq!(applied.added.len(), 1);

    // What is wrong with the mailbox is not taken for a message's trouble, on the last try either.
    bench.has("new", Some(Whole::Offline));
    bench.says(vec![part("new", "", None)], done("3"));
    let error = bench.try_read(LAST).await.unwrap_err();
    assert!(matches!(error, StepError::Provider(_)));
    let state = bench.store.mailbox_sync_state(bench.account).await.unwrap();
    assert_eq!(state.cursor, Some(done("2")), "the page is read again");
}
