//! What of an account would be lost with it, the mails that are open included.

use my_mail_model::{FolderRole, MessageId};
use my_mail_store::NotOnServer;
use my_mail_sync::Connectivity;
use tokio::sync::oneshot;

use super::super::*;
use super::support::{Bench, Fault};
use crate::ProblemReason;

impl Bench {
    /// How many changes and drafts, and how many unsent mails.
    async fn lost(&self, account: AccountId) -> (usize, u32) {
        let (reply, answer) = oneshot::channel();
        let input = Input::NotOnServer { account, reply };
        self.inputs.send(input).unwrap();
        let NotOnServer {
            changes,
            drafts,
            unsent,
            ..
        } = answer.await.unwrap().unwrap();
        (drafts.len() + changes as usize, unsent)
    }
}

#[tokio::test]
async fn a_mail_counts_from_its_first_word_until_the_server_has_it() {
    let mut bench = Bench::new().await;
    let account = bench.account();
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.open_new().await;
    assert_eq!(bench.lost(account).await, (0, 0), "nothing is written");
    // The editor has more, and has not given it yet.
    bench.send(WritingCommand::Edited { compose });
    assert_eq!(bench.lost(account).await, (1, 0));
    bench.write(compose, "first");
    assert_eq!(bench.lost(account).await, (1, 0));
    bench
        .state(compose, |state| {
            matches!(state.save, SaveState::Local { .. })
        })
        .await;
    assert_eq!(bench.lost(account).await, (1, 0), "here, and once");
    bench.network.send_replace(Connectivity::Online);
    bench.saved(compose).await;
    assert_eq!(bench.lost(account).await, (0, 0));
    // Newer words over a stored draft.
    bench.send(WritingCommand::Edited { compose });
    assert_eq!(bench.lost(account).await, (1, 0));
    bench.stop().await;
}

#[tokio::test]
async fn a_draft_that_is_being_saved_counts_until_it_is() {
    let mut bench = Bench::new().await;
    let account = bench.account();
    bench.graph.fail("POST", Fault::Silent);
    let compose = bench.written("on its way").await;
    bench.graph.struck("POST").await;
    assert_eq!(bench.lost(account).await, (1, 0));
    bench.kill().await;
    // Nor is it forgotten when my-mail ends there.
    bench.network.send_replace(Connectivity::Offline);
    bench.start();
    assert_eq!(bench.lost(account).await, (1, 0), "{compose:?}");
    bench.stop().await;
}

#[tokio::test]
async fn a_message_in_the_outbox_counts_once_as_unsent() {
    let mut bench = Bench::new().await;
    let account = bench.account();
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("later").await;
    let draft = bench.sends(compose).await;
    assert_eq!(bench.lost(account).await, (0, 1));
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    bench.content(compose).await;
    assert_eq!(bench.lost(account).await, (1, 0), "it is a draft again");
    bench.stop().await;
}

#[tokio::test]
async fn what_is_open_is_not_lost_when_another_account_takes_it() {
    let mut bench = Bench::new().await;
    let account = bench.account();
    bench.network.send_replace(Connectivity::Offline);
    let closed = bench.written("closed").await;
    bench.send(WritingCommand::Close {
        compose: closed,
        lose: false,
    });
    bench.closed(closed).await;
    let open = bench.written("open").await;
    bench
        .state(open, |state| matches!(state.save, SaveState::Local { .. }))
        .await;
    let new = bench.open_new().await;
    bench.write(new, "new");
    assert_eq!(bench.lost(account).await, (3, 0));

    let other = bench.second_account().await;
    bench
        .until("the other account is known", async || {
            bench.lost(account).await == (1, 0)
        })
        .await;
    assert_eq!(bench.lost(other).await, (0, 0));
    // And so it is: both go on in the other account.
    bench
        .mailboxes
        .send_modify(|all| all.retain(|(id, _)| *id == other));
    for compose in [open, new] {
        bench.state(compose, |state| state.account == other).await;
    }
    assert_eq!(bench.lost(account).await, (1, 0));
    assert_eq!(bench.lost(other).await, (2, 0), "nobody would take them");
    bench.stop().await;
}

impl Bench {
    /// The folders the mail hub was told of next.
    async fn told_mail(&mut self) -> (AccountId, &'static [FolderRole]) {
        loop {
            if let mail::Input::Wrote { account, roles } = self.told_mail_anything().await {
                return (account, roles);
            }
        }
    }

    async fn told_mail_anything(&mut self) -> mail::Input {
        let told = tokio::time::timeout(std::time::Duration::from_secs(20), self.mail.recv());
        told.await.expect("the mail hub is told").unwrap()
    }

    /// The messages that left the lists and those that came back, as the mail hub is told next.
    async fn told_lists(&mut self) -> (Vec<MessageId>, Vec<MessageId>) {
        loop {
            if let mail::Input::Touched(touched) = self.told_mail_anything().await {
                return (touched.removed, touched.messages.into_iter().collect());
            }
        }
    }
}

#[tokio::test]
async fn the_mail_lists_hear_of_what_is_written() {
    use FolderRole::{DeletedItems, Drafts, SentItems};

    let mut bench = Bench::new().await;
    let account = bench.account();
    let compose = bench.written("words").await;
    bench.saved(compose).await;
    assert_eq!(bench.told_mail().await, (account, &[Drafts][..]));
    bench.send(WritingCommand::Discard { compose });
    while bench.told_mail().await != (account, &[Drafts, DeletedItems][..]) {}

    let compose = bench.written("to be sent").await;
    bench.sends(compose).await;
    while bench.told_mail().await != (account, &[Drafts, SentItems][..]) {}

    // What is only here is nothing the server's folders have.
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("offline").await;
    bench
        .state(compose, |state| {
            matches!(state.save, SaveState::Local { .. })
        })
        .await;
    assert!(bench.mail.try_recv().is_err());
    bench.stop().await;
}

#[tokio::test]
async fn a_discard_leaves_the_lists_at_once_and_undo_brings_it_back() {
    let mut bench = Bench::new().await;
    let compose = bench.written("words").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench.folders().await;
    let folders = bench.store.folders(bench.account()).await.unwrap();
    let drafts = folders.iter().find(|one| one.role == FolderRole::Drafts);
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    let server_id = row.server.unwrap().id.to_string();
    let listed = bench.known_in(drafts.unwrap().id, &server_id, false, |_| {});
    let listed = listed.await;

    bench.send(WritingCommand::Discard { compose });
    assert_eq!(bench.told_lists().await, (vec![listed], vec![]));
    assert!(!bench.graph.mails()[0].is_deleted, "it can still be undone");
    let compose = bench.next_compose();
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: Some(compose),
    });
    assert_eq!(bench.told_lists().await, (vec![], vec![listed]));

    // This time for good.
    bench.content(compose).await;
    bench.send(WritingCommand::Discard { compose });
    assert_eq!(bench.told_lists().await, (vec![listed], vec![]));
    assert_eq!(bench.told_lists().await, (vec![listed], vec![]));
    assert!(bench.graph.mails()[0].is_deleted);
    assert_eq!(bench.store.message(listed).await.unwrap(), None);
    bench.stop().await;
}

/// What the list hears of a draft it threw away.
async fn discarded(bench: &mut Bench, draft: DraftId) -> Result<(), ProblemReason> {
    bench.send(WritingCommand::DiscardDraft { draft });
    bench
        .find(|event| match event {
            WritingEvent::DraftDiscarded { draft: told } if *told == draft => Some(Ok(())),
            WritingEvent::DraftNotDiscarded {
                draft: told,
                problem,
            } if *told == draft => Some(Err(problem.reason)),
            _ => None,
        })
        .await
}

/// Without a window, whether the server has it or only this computer.
#[tokio::test]
async fn a_draft_is_thrown_away_from_the_list() {
    for is_there in [true, false] {
        let mut bench = Bench::new().await;
        if !is_there {
            bench.network.send_replace(Connectivity::Offline);
        }
        let compose = bench.written("words").await;
        let saved = bench
            .state(compose, |state| match state.save {
                SaveState::Saved { .. } => is_there,
                SaveState::Local { .. } => !is_there,
                _ => false,
            })
            .await;
        let draft = saved.draft.unwrap();
        bench.send(WritingCommand::Close {
            compose,
            lose: false,
        });
        bench.closed(compose).await;
        assert_eq!(discarded(&mut bench, draft).await, Ok(()));
        // It is hidden already, and one that is hidden is not thrown away twice.
        assert_eq!(
            discarded(&mut bench, draft).await,
            Err(ProblemReason::NotFound)
        );
        bench.send(WritingCommand::UndoDiscard {
            draft,
            compose: None,
        });
        bench
            .until("it is back", async || {
                !bench.store.draft(draft).await.unwrap().unwrap().dropped
            })
            .await;
        assert_eq!(discarded(&mut bench, draft).await, Ok(()));
        bench.network.send_replace(Connectivity::Online);
        bench
            .until("it is gone", async || {
                bench.store.draft(draft).await.unwrap().is_none()
            })
            .await;
        assert!(bench.graph.drafts().is_empty());
        assert_eq!(bench.graph.mails().len(), usize::from(is_there));
        assert_eq!(
            discarded(&mut bench, draft).await,
            Err(ProblemReason::NotFound)
        );
        bench.stop().await;
    }
}

/// Its window is what is thrown away, with the last words; while it opens, it does not open any more.
#[tokio::test]
async fn an_open_draft_is_thrown_away_with_its_window() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench.write(compose, "first and last");
    bench.send(WritingCommand::DiscardDraft { draft });
    assert_eq!(bench.closed(compose).await, Closed::Discarded(draft));
    let compose = bench.next_compose();
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: Some(compose),
    });
    assert!(bench.content(compose).await.body.contains("last"));
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;

    let compose = bench.next_compose();
    bench.send(WritingCommand::Open {
        compose,
        start: Start::Draft(draft),
    });
    assert_eq!(discarded(&mut bench, draft).await, Ok(()));
    let closed = bench.heard.iter().any(
        |event| matches!(event, WritingEvent::Closed { compose: one, how: Closed::Nothing } if *one == compose),
    );
    assert!(closed, "the opening is over: {:?}", bench.heard);
    bench.stop().await;
}

/// It is on its way: the outbox takes it out, or says that it is too late.
#[tokio::test]
async fn a_message_of_the_outbox_is_no_draft_to_throw_away() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("words").await;
    let draft = bench.sends(compose).await;
    assert_eq!(
        discarded(&mut bench, draft).await,
        Err(ProblemReason::NotFound)
    );
    assert!(!bench.store.draft(draft).await.unwrap().unwrap().dropped);
    bench.stop().await;
}

/// A text the server refused is not offered to it for a while. Throwing the draft away does not wait for that.
#[tokio::test]
async fn a_refused_text_does_not_put_the_discard_off() {
    let mut bench = Bench::new().await;
    let compose = bench.written("words").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench
        .graph
        .fail("PATCH", Fault::Refused(400, "ErrorInvalidRequest"));
    bench
        .graph
        .slow("GET /messages", Duration::from_millis(200));
    bench.write(compose, "words it refuses");
    let looks = bench.graph.count("GET /messages");
    bench
        .until("the text is on its way", async || {
            bench.graph.count("GET /messages") > looks
        })
        .await;
    bench.send(WritingCommand::Discard { compose });
    bench.closed(compose).await;
    bench
        .until("it is gone", async || {
            bench.store.draft(draft).await.unwrap().is_none()
        })
        .await;
    assert_eq!(bench.graph.count("PATCH"), 1, "it was refused");
    assert!(bench.graph.mails()[0].is_deleted);
    bench.stop().await;
}
