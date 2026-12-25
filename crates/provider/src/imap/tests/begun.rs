//! Moves by copying that my-mail did not live to finish: the next start knows of them, or finds out.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_model::FlagStatus;
use my_mail_store::{Answer, MessageWork, Send, Sent};

use super::acting::{everything, id, there, to, who, work};
use super::common::{BARE, Trick, mail};
use super::*;
use crate::changes::Told;

/// Servers without `MOVE`.
const COPYING: [&str; 2] = ["IMAP4rev1 UIDPLUS", BARE];

/// What the store does for it. It never lets go of anything, which is the worst it can do.
#[derive(Clone, Default)]
pub(super) struct Paper {
    pub(super) texts: Arc<Mutex<HashMap<ServerId, String>>>,
    /// It can't be written, or not read.
    pub(super) is_full: Arc<AtomicBool>,
    is_torn: Arc<AtomicBool>,
}

impl MoveLog for Paper {
    fn begin(&self, moves: Vec<(ServerId, String)>) -> Waiting<'_, Result<(), MoveLogUnavailable>> {
        Box::pin(async move {
            if self.is_full.load(Ordering::SeqCst) {
                return Err(MoveLogUnavailable);
            }
            self.texts.lock().unwrap().extend(moves);
            Ok(())
        })
    }

    fn begun(
        &self,
        messages: Vec<ServerId>,
    ) -> Waiting<'_, Result<HashMap<ServerId, String>, MoveLogUnavailable>> {
        Box::pin(async move {
            if self.is_torn.load(Ordering::SeqCst) {
                return Err(MoveLogUnavailable);
            }
            let texts = self.texts.lock().unwrap();
            let known = |id: ServerId| texts.get(&id).cloned().map(|text| (id, text));
            Ok(messages.into_iter().filter_map(known).collect())
        })
    }
}

struct Bench {
    fake: Fake,
    paper: Option<Paper>,
    holder: Holder,
    inbox: ServerId,
    archive: ServerId,
}

impl Bench {
    async fn new(capabilities: &str, has_paper: bool) -> Self {
        let fake = Fake::with_mails(capabilities, 1);
        let (_, holder, inbox) = ready(&fake).await;
        let archive = holder.token("Archive");
        Self {
            fake,
            paper: has_paper.then(Paper::default),
            holder,
            inbox,
            archive,
        }
    }

    /// A new start of my-mail.
    async fn start(&self) -> ImapMailbox {
        let mailbox = mailbox(&self.fake).await;
        mailbox.paths().renew(self.holder.paths.clone());
        match &self.paper {
            Some(paper) => mailbox.with_move_log(paper.clone()),
            None => mailbox,
        }
    }

    /// The copy is made, its answer is lost, and my-mail ends.
    async fn is_cut_off(&self) {
        let first = self.start().await;
        self.fake.trick("UID COPY", Trick::DoAndCut);
        let sent = first.act(vec![self.wish(to(&self.archive))]).await.unwrap();
        assert_eq!(sent.report[0].1, [Sent::Unknown]);
    }

    fn wish(&self, send: Send) -> MessageWork {
        work(&id(&self.inbox, 1), vec![send])
    }

    async fn asks(&self, mailbox: &ImapMailbox) -> Told {
        let asked = vec![(id(&self.inbox, 1), Some(who(1)))];
        mailbox.ask(asked).await.unwrap().remove(0).1
    }

    /// The flags of each copy of the message in the archive, by number.
    fn archived(&self) -> Vec<(u32, Vec<String>)> {
        self.fake.folder("Archive", |folder| {
            let mails = folder.mails.iter();
            mails
                .map(|mail| (mail.uid, mail.flags.iter().cloned().collect()))
                .collect()
        })
    }
}

fn is_at(told: &Told, place: &ServerId) -> bool {
    matches!(told, Told::Is(Answer::There(message, _)) if message.server_id == *place)
}

fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|word| (*word).to_owned()).collect()
}

/// Whether what was begun is known or has to be found out, a message is once in its new folder, marked as it was marked last.
#[tokio::test(start_paused = true)]
async fn marks_given_between_the_copy_and_its_end_are_not_lost() {
    for capabilities in COPYING {
        for has_paper in [true, false] {
            for asks in [true, false] {
                let bench = Bench::new(capabilities, has_paper).await;
                bench.fake.inbox(|inbox| inbox.flag(1, "\\Answered", true));
                bench.is_cut_off().await;
                // By another program, before my-mail starts again.
                bench.fake.inbox(|inbox| {
                    inbox.flag(1, "\\Seen", true);
                    inbox.flag(1, "Travel", true);
                    inbox.flag(1, "\\Answered", false);
                });

                let again = bench.start().await;
                if asks {
                    let told = bench.asks(&again).await;
                    assert_eq!(is_at(&told, &id(&bench.archive, 1)), has_paper);
                }
                if !(asks && has_paper) {
                    let results = again.act(vec![bench.wish(to(&bench.archive))]).await;
                    let moved = Sent::Moved(id(&bench.archive, 1));
                    assert_eq!(results.unwrap().report[0].1, [moved]);
                }
                let context = format!("{capabilities} {has_paper} {asks}");
                let flags = words(&["Travel", "\\Seen"]);
                assert_eq!(bench.archived(), [(1, flags)], "{context}");
                assert_eq!(there(&bench.fake, "INBOX").len(), 0, "{context}");
                assert_eq!(bench.fake.count("UID COPY"), 1, "{context}");
            }
        }
    }
}

/// What another device did to the copy stays, beside what was done to the original.
#[tokio::test(start_paused = true)]
async fn marks_on_both_are_brought_together() {
    let bench = Bench::new(BARE, true).await;
    bench.fake.inbox(|inbox| inbox.flag(1, "\\Answered", true));
    bench.is_cut_off().await;
    bench.fake.inbox(|inbox| inbox.flag(1, "\\Seen", true));
    bench.fake.folder("Archive", |folder| {
        folder.flag(1, "\\Flagged", true);
        folder.flag(1, "\\Answered", false);
    });
    let again = bench.start().await;
    let told = bench.asks(&again).await;
    assert!(is_at(&told, &id(&bench.archive, 1)), "{told:?}");
    let Told::Is(Answer::There(message, _)) = told else {
        unreachable!()
    };
    // The answer says how it is now.
    assert!(message.read);
    assert_eq!(message.flag, FlagStatus::Flagged);
    let flags = words(&["\\Flagged", "\\Seen"]);
    assert_eq!(bench.archived(), [(1, flags)]);
}

/// The copy could not be marked: the original stays, and with it what the user did.
#[tokio::test(start_paused = true)]
async fn an_original_stays_until_its_marks_are_on_the_copy() {
    for asks in [true, false] {
        let bench = Bench::new(BARE, asks).await;
        bench.is_cut_off().await;
        bench.fake.inbox(|inbox| inbox.flag(1, "\\Seen", true));
        let again = bench.start().await;
        let wish = || vec![bench.wish(to(&bench.archive))];
        // An `OK`, and nothing was done.
        let trick = Trick::Say("{tag} OK\r\n".to_owned());
        bench.fake.trick("UID STORE 1 +FLAGS", trick);
        if asks {
            let told = bench.asks(&again).await;
            assert_eq!(told, Told::Nothing);
        } else {
            let sent = again.act(wish()).await.unwrap();
            assert_eq!(sent.report[0].1, [Sent::Failing]);
        }
        assert_eq!(there(&bench.fake, "INBOX"), [1]);
        let sent = again.act(wish()).await.unwrap();
        let moved = Sent::Moved(id(&bench.archive, 1));
        assert_eq!(sent.report[0].1, [moved]);
        assert_eq!(bench.archived(), [(1, words(&["\\Seen"]))]);
        assert_eq!(there(&bench.fake, "INBOX").len(), 0);
    }
}

/// The user wants it somewhere else by the time my-mail starts again: the message is asked for first, the first move is finished, and the
/// next begins at the copy.
#[tokio::test(start_paused = true)]
async fn another_wish_begins_at_the_copy() {
    for capabilities in COPYING {
        let bench = Bench::new(capabilities, true).await;
        bench.is_cut_off().await;
        let again = bench.start().await;
        let copy = id(&bench.archive, 1);
        assert!(is_at(&bench.asks(&again).await, &copy));
        for (from, folder) in [
            (copy, "Trash"),
            (id(&bench.holder.token("Trash"), 1), "Inbox"),
        ] {
            let target = bench.holder.token(folder);
            let sent = again.act(vec![work(&from, vec![to(&target)])]).await;
            let [Sent::Moved(_)] = sent.unwrap().report[0].1[..] else {
                panic!("{folder}");
            };
        }
        assert_eq!(there(&bench.fake, "INBOX"), [1]);
        for folder in ["Archive", "Trash"] {
            assert_eq!(there(&bench.fake, folder).len(), 0, "{folder}");
        }
    }
}

/// The same where the folders were numbered anew in between: the question under the old number finishes the move as well.
#[tokio::test(start_paused = true)]
async fn another_wish_begins_at_the_copy_in_folders_numbered_anew() {
    for capabilities in COPYING {
        for numbered in [&["INBOX"][..], &["Archive"], &["INBOX", "Archive"]] {
            let bench = Bench::new(capabilities, true).await;
            bench.is_cut_off().await;
            bench.fake.inbox(|inbox| inbox.flag(1, "\\Seen", true));
            for name in numbered {
                bench.fake.folder(name, |folder| {
                    folder.validity += 1;
                    folder.mails[0].uid = 5;
                    folder.next = 6;
                });
            }
            let again = bench.start().await;
            let told = bench.asks(&again).await;
            let copy = if numbered.contains(&"Archive") {
                format!("{}.8.5", bench.archive)
            } else {
                format!("{}.7.1", bench.archive)
            };
            assert!(
                is_at(&told, &copy.parse().unwrap()),
                "{numbered:?} {told:?}"
            );
            assert_eq!(bench.archived()[0].1, words(&["\\Seen"]));
            assert_eq!(there(&bench.fake, "INBOX").len(), 0, "{numbered:?}");
        }
    }
}

/// A copy the user made long ago is not the one that was begun: it stays as it is, and only the new one is marked.
#[tokio::test(start_paused = true)]
async fn an_older_copy_is_not_the_one_that_was_begun() {
    for asks in [true, false] {
        let bench = Bench::new(BARE, true).await;
        bench.fake.folder("Archive", |folder| {
            folder.add(&mail(1));
            // It was moved there twice, so that it is certain that the first try finds more than one.
            folder.add(&mail(1));
        });
        bench.is_cut_off().await;
        bench.fake.inbox(|inbox| inbox.flag(1, "\\Seen", true));
        let again = bench.start().await;
        if asks {
            assert!(is_at(&bench.asks(&again).await, &id(&bench.archive, 3)));
        } else {
            let sent = again.act(vec![bench.wish(to(&bench.archive))]).await;
            let moved = Sent::Moved(id(&bench.archive, 3));
            assert_eq!(sent.unwrap().report[0].1, [moved]);
        }
        let expected = [(1, vec![]), (2, vec![]), (3, words(&["\\Seen"]))];
        assert_eq!(bench.archived(), expected);
        assert_eq!(there(&bench.fake, "INBOX").len(), 0);
    }
}

/// The copy never came to be: the message is where it was, and nothing goes.
#[tokio::test(start_paused = true)]
async fn what_was_written_down_and_not_copied_is_harmless() {
    let bench = Bench::new(BARE, true).await;
    let first = bench.start().await;
    bench.fake.trick("UID COPY", Trick::Cut);
    first
        .act(vec![bench.wish(to(&bench.archive))])
        .await
        .unwrap();
    let again = bench.start().await;
    assert!(is_at(&bench.asks(&again).await, &id(&bench.inbox, 1)));
    let bin = bench.holder.token("Trash");
    let sent = again.act(vec![bench.wish(to(&bin))]).await.unwrap();
    assert_eq!(sent.report[0].1, [Sent::Moved(id(&bin, 1))]);
    assert_eq!(bench.archived().len(), 0);
}

/// What was written down outlives the move, and the message has it with it wherever it goes: its "copy" would be the message itself, and
/// there is only one.
#[tokio::test(start_paused = true)]
async fn what_was_kept_for_too_long_never_takes_the_message_itself() {
    for capabilities in COPYING {
        for is_renumbered in [false, true] {
            let bench = Bench::new(capabilities, true).await;
            bench.is_cut_off().await;
            let mut at = id(&bench.archive, 1);
            assert!(is_at(&bench.asks(&bench.start().await).await, &at));
            let paper = bench.paper.as_ref().unwrap();
            let text = paper.texts.lock().unwrap()[&id(&bench.inbox, 1)].clone();
            let mut here = "Archive";
            for back in [false, true] {
                if back {
                    // Another program copies it, so that there is something to be taken for its copy.
                    let sent = bench.start().await;
                    let sent = sent.act(vec![work(&at, vec![to(&bench.inbox)])]).await;
                    let [Sent::Moved(new)] = &sent.unwrap().report[0].1[..] else {
                        panic!("it was not moved");
                    };
                    at = new.clone();
                    here = "INBOX";
                    bench.fake.folder("Archive", |folder| folder.add(&mail(1)));
                }
                if is_renumbered && !back {
                    bench.fake.folder(here, |folder| folder.validity += 1);
                    at = at.as_str().replace(".7.", ".8.").parse().unwrap();
                }
                paper.texts.lock().unwrap().insert(at.clone(), text.clone());
                let before = everything(&bench.fake);
                let asked = vec![(at.clone(), Some(who(1)))];
                let told = bench.start().await.ask(asked).await.unwrap();
                assert!(is_at(&told[0].1, &at), "{here}: {told:?}");
                assert_eq!(everything(&bench.fake), before, "{here}");
            }
        }
    }
}

/// Nothing is begun that could not be written down, and nothing is said of a message whose move nobody can look up.
#[tokio::test(start_paused = true)]
async fn nothing_is_copied_that_is_not_written_down() {
    let bench = Bench::new(BARE, true).await;
    let paper = bench.paper.as_ref().unwrap();
    let mailbox = bench.start().await;
    let wish = || vec![bench.wish(to(&bench.archive))];
    for trouble in [&paper.is_full, &paper.is_torn] {
        trouble.store(true, Ordering::SeqCst);
        let sent = mailbox.act(wish()).await.unwrap();
        assert_eq!(sent.report[0].1, [Sent::Unknown]);
        assert!(matches!(sent.stopped, Some(ProviderError::Interrupted)));
        assert_eq!(bench.fake.count("UID COPY"), 0);
        if paper.is_torn.load(Ordering::SeqCst) {
            let asked = vec![(id(&bench.inbox, 1), Some(who(1)))];
            mailbox.ask(asked).await.unwrap_err();
        }
        trouble.store(false, Ordering::SeqCst);
    }
    let sent = mailbox.act(wish()).await.unwrap();
    assert_eq!(sent.report[0].1, [Sent::Moved(id(&bench.archive, 1))]);
    // A server that moves by itself needs no paper.
    let bench = Bench::new("IMAP4rev1 MOVE UIDPLUS", true).await;
    let paper = bench.paper.as_ref().unwrap();
    paper.is_full.store(true, Ordering::SeqCst);
    let mailbox = bench.start().await;
    let sent = mailbox.act(vec![bench.wish(to(&bench.archive))]);
    let moved = Sent::Moved(id(&bench.archive, 1));
    assert_eq!(sent.await.unwrap().report[0].1, [moved]);
}
