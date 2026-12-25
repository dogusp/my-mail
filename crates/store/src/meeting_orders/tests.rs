use my_mail_model::{InternetId, NewAccount};
use tempfile::TempDir;

use super::*;
use crate::{CopyState, DraftRow, NewBytes, NewParcel, ParcelEnd, SentEnd};

const UID: &str = "q1-planning@example.org";

struct Bench {
    root: TempDir,
    store: Store,
    account: AccountId,
}

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn reply(answer: InvitationAnswer, stamped_at: i64) -> NewMeetingReply {
    NewMeetingReply {
        uid: UID.to_owned(),
        occurrence: String::new(),
        about: "thursday".to_owned(),
        answer,
        propose: None,
        stamped_at: at(stamped_at),
    }
}

impl Bench {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        let account = Self::add_account(&store, 1).await;
        Self {
            root,
            store,
            account,
        }
    }

    async fn add_account(store: &Store, number: u8) -> AccountId {
        let new = NewAccount::microsoft(
            my_mail_model::IdentityKey {
                tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
                object_id: my_mail_model::ObjectId::from_bytes([number; 16]).unwrap(),
            },
            format!("me{number}@example.com").parse().unwrap(),
            my_mail_model::DisplayName::new("Me"),
            my_mail_model::AppRegistration::MyMail,
        );
        store.add_account(new).await.unwrap().id
    }

    fn order(&self, key: &str, reply: Option<NewMeetingReply>) -> NewMeetingOrder {
        NewMeetingOrder {
            account: self.account,
            key: key.to_owned(),
            fields: r#"{"subject":"Accepted: Q1 planning"}"#.to_owned(),
            order: format!("the mail {key}"),
            reply,
            state: "held".to_owned(),
            queued_at: at(9),
        }
    }

    async fn answers(&self, key: &str, answer: InvitationAnswer, stamped_at: i64) -> DraftId {
        let order = self.order(key, Some(reply(answer, stamped_at)));
        self.store.queue_meeting(order, None).await.unwrap()
    }

    async fn replies(&self) -> Vec<(InvitationAnswer, Option<DraftId>)> {
        let replies = self.store.meeting_replies(self.account, UID.to_owned());
        let replies = replies.await.unwrap();
        replies
            .iter()
            .map(|one| (one.answer, one.on_its_way))
            .collect()
    }

    async fn row(&self, id: DraftId) -> Option<DraftRow> {
        self.store.draft(id).await.unwrap()
    }

    async fn says(&self, id: DraftId, state: &str) {
        let mut row = self.row(id).await.unwrap().outbox.unwrap();
        row.state = state.to_owned();
        assert!(self.store.write_outbox(id, row).await.unwrap());
    }

    /// It is sealed and marked: nobody can know any more whether it left.
    async fn may_be_out(&self, id: DraftId) {
        let row = self.row(id).await.unwrap();
        let file = self
            .store
            .copy_for_draft(&mut &b"the mail"[..], 1000, &|| true);
        let parcel = NewParcel {
            protection: Protection::None,
            internet_id: InternetId::new(&format!("{}@example.com", id.raw())).unwrap(),
            written_at: at(5000),
            offset_minutes: 0,
            sender: "me1@example.com".parse().unwrap(),
            recipients: vec!["priya@example.org".parse().unwrap()],
            bytes: NewBytes {
                file: file.unwrap(),
                sha256: [7; 32],
            },
            is_8bit: false,
            is_international: false,
            for_sent: None,
        };
        let sealed = self.store.seal(id, row.as_it_is(), vec![parcel]).await;
        assert!(sealed.unwrap());
        self.says(id, "sending:1").await;
        let row = self.row(id).await.unwrap();
        let end = SentEnd {
            folder: "sent".parse().unwrap(),
            numbers: Some((4, 19)),
        };
        let order = row.outbox.unwrap();
        let marked = self
            .store
            .mark_parcel(row.parcels[0].id, order, Some(end), None);
        assert!(marked.await.unwrap());
    }

    /// The server took it. Whether there is a copy in Sent is another matter.
    async fn is_out(&self, id: DraftId) {
        let row = self.row(id).await.unwrap();
        let mut order = row.outbox.unwrap();
        order.state = "sent".to_owned();
        let ends = vec![(row.parcels[0].id, ParcelEnd::Sent(CopyState::There))];
        assert!(self.store.settle_parcels(id, order, ends).await.unwrap());
    }

    /// The program ended, and another one opens the same database.
    async fn reopened(self) -> Self {
        let Self {
            root,
            store,
            account,
        } = self;
        store.close().await.unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        Self {
            root,
            store,
            account,
        }
    }
}

use InvitationAnswer::{Accepted, Declined, Tentative};

#[tokio::test]
async fn an_order_is_in_the_outbox_from_the_start_and_never_in_drafts() {
    let bench = Bench::new().await;
    let id = bench.answers("a", Accepted, 1000).await;
    let bench = bench.reopened().await;
    let row = bench.row(id).await.unwrap();
    assert_eq!(row.meeting.as_deref(), Some("the mail a"));
    assert!(row.server.is_none() && row.files.is_empty());
    let agreed = row.as_it_is();
    let outbox = row.outbox.unwrap();
    assert_eq!((outbox.state.as_str(), outbox.queued_at), ("held", at(9)));
    assert_eq!(outbox.agreed, agreed, "it is agreed to as it is");
    let listed = bench.store.drafts_to_list().await.unwrap();
    assert!(listed.iter().all(|one| one.written.is_none()));
    assert_eq!(bench.replies().await, [(Accepted, Some(id))]);
}

#[tokio::test]
async fn a_mail_of_the_organiser_answers_nothing() {
    let bench = Bench::new().await;
    let order = bench.order("a", None);
    let id = bench.store.queue_meeting(order, None).await.unwrap();
    assert!(bench.row(id).await.unwrap().outbox.is_some());
    assert_eq!(bench.replies().await, []);
}

#[tokio::test]
async fn what_was_proposed_and_what_was_answered_is_kept() {
    let bench = Bench::new().await;
    let new = NewMeetingReply {
        occurrence: "20261217T130000Z".to_owned(),
        propose: Some((at(7000), at(8000))),
        ..reply(Tentative, 1000)
    };
    let order = bench.order("a", Some(new.clone()));
    let id = bench.store.queue_meeting(order, None).await.unwrap();
    let known = bench
        .store
        .meeting_replies(bench.account, UID.to_owned())
        .await;
    let expected = MeetingReply {
        occurrence: new.occurrence,
        about: new.about,
        answer: Tentative,
        propose: new.propose,
        stamped_at: at(1000),
        on_its_way: Some(id),
    };
    assert_eq!(known.unwrap(), [expected]);
    let of_others = [(bench.account, "else".to_owned()), {
        let other = Bench::add_account(&bench.store, 2).await;
        (other, UID.to_owned())
    }];
    for (account, uid) in of_others {
        let known = bench.store.meeting_replies(account, uid).await.unwrap();
        assert_eq!(known, []);
    }
}

/// The answer stays; and a time that nobody could have refused yet isn't taken off.
#[tokio::test]
async fn a_time_the_organiser_does_not_take_is_forgotten() {
    let bench = Bench::new().await;
    let new = NewMeetingReply {
        propose: Some((at(7000), at(8000))),
        ..reply(Tentative, 1000)
    };
    let order = bench.order("a", Some(new));
    let id = bench.store.queue_meeting(order, None).await.unwrap();
    let forgets = async |uid: &str, occurrence: &str| {
        let (uid, occurrence) = (uid.to_owned(), occurrence.to_owned());
        let forgotten = bench.store.forget_proposal(bench.account, uid, occurrence);
        forgotten.await.unwrap();
        let replies = bench.store.meeting_replies(bench.account, UID.to_owned());
        let replies = replies.await.unwrap();
        assert_eq!((replies.len(), replies[0].answer), (1, Tentative));
        replies[0].propose.is_none()
    };
    assert!(!forgets(UID, "").await, "it is on its way");
    bench.may_be_out(id).await;
    bench.is_out(id).await;
    assert!(!forgets("else", "").await);
    assert!(!forgets(UID, "20261217T130000Z").await);
    assert!(forgets(UID, "").await);
}

/// Who knows the meeting reads it nowhere in the database but in the mail itself, which goes with its sending.
#[tokio::test]
async fn the_name_of_a_meeting_is_not_stored() {
    let bench = Bench::new().await;
    bench.answers("a", Accepted, 1000).await;
    let stored = bench.store.call(|connection, path| {
        Db::new(connection, path).all("SELECT uid FROM meeting_replies", [], |row| {
            row.get::<_, Vec<u8>>(0)
        })
    });
    let stored = stored.await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].len(), 32);
}

#[tokio::test]
async fn an_order_that_cannot_be_stored_whole_is_not_there_at_all() {
    let bench = Bench::new().await;
    let nameless = NewMeetingReply {
        uid: String::new(),
        ..reply(Accepted, 1000)
    };
    let order = bench.order("a", Some(nameless));
    assert!(bench.store.queue_meeting(order, None).await.is_err());
    assert_eq!(bench.store.drafts().await.unwrap().len(), 0);
    let nobodys = NewMeetingOrder {
        account: AccountId::random(),
        ..bench.order("b", Some(reply(Accepted, 1000)))
    };
    assert!(bench.store.queue_meeting(nobodys, None).await.is_err());
    assert_eq!(bench.store.drafts().await.unwrap().len(), 0);
}

#[tokio::test]
async fn a_second_answer_takes_the_place_of_one_that_waits() {
    let bench = Bench::new().await;
    let first = bench.answers("a", Accepted, 1000).await;
    let order = bench.order("b", Some(reply(Declined, 2000)));
    let second = bench.store.queue_meeting(order, Some(first)).await.unwrap();
    assert!(bench.row(first).await.is_none());
    assert_eq!(bench.replies().await, [(Declined, Some(second))]);
}

#[tokio::test]
async fn one_that_may_be_out_stays_and_nothing_else_is_stored() {
    let bench = Bench::new().await;
    let first = bench.answers("a", Accepted, 1000).await;
    bench.may_be_out(first).await;
    let order = bench.order("b", Some(reply(Declined, 2000)));
    let refused = bench.store.queue_meeting(order, Some(first)).await;
    assert!(matches!(refused, Err(StoreError::MayBeOut { draft }) if draft == first));
    let refused = bench.store.take_meeting_back(first).await;
    assert!(matches!(refused, Err(StoreError::MayBeOut { draft }) if draft == first));
    assert_eq!(bench.replies().await, [(Accepted, Some(first))]);
    assert_eq!(bench.store.drafts().await.unwrap().len(), 1);
    // The second follows it then, and is the later one of both.
    let second = bench.answers("c", Declined, 2000).await;
    assert_eq!(
        bench.replies().await,
        [(Declined, Some(second)), (Accepted, Some(first))]
    );
}

#[tokio::test]
async fn an_answer_that_was_taken_back_was_never_given() {
    let bench = Bench::new().await;
    let id = bench.answers("a", Accepted, 1000).await;
    bench.store.take_meeting_back(id).await.unwrap();
    assert!(bench.row(id).await.is_none());
    assert_eq!(bench.replies().await, []);
    // It is gone already.
    bench.store.take_meeting_back(id).await.unwrap();
}

#[tokio::test]
async fn a_draft_of_the_user_is_never_taken_back_as_an_order() {
    let bench = Bench::new().await;
    let new = NewDraft {
        account: bench.account,
        key: "k".to_owned(),
        fields: "{}".to_owned(),
        body: "Hello".to_owned(),
        server: None,
    };
    let id = bench.store.add_draft(new).await.unwrap();
    bench.store.take_meeting_back(id).await.unwrap();
    assert!(bench.row(id).await.is_some());
}

#[tokio::test]
async fn what_was_sent_is_the_answer_that_was_given() {
    let bench = Bench::new().await;
    let first = bench.answers("a", Accepted, 1000).await;
    bench.may_be_out(first).await;
    bench.is_out(first).await;
    // The draft goes after that, and my-mail may end between the two.
    let bench = bench.reopened().await;
    assert_eq!(bench.replies().await, [(Accepted, None)]);
    bench.store.delete_draft(first).await.unwrap();
    let bench = bench.reopened().await;
    assert_eq!(bench.replies().await, [(Accepted, None)]);
    let second = bench.answers("b", Declined, 2000).await;
    assert_eq!(
        bench.replies().await,
        [(Declined, Some(second)), (Accepted, None)]
    );
    // Taken back, the earlier one is what counts again.
    bench.store.take_meeting_back(second).await.unwrap();
    assert_eq!(bench.replies().await, [(Accepted, None)]);
    let third = bench.answers("c", Tentative, 3000).await;
    bench.store.delete_draft(third).await.unwrap();
    assert_eq!(bench.replies().await, [(Tentative, None)]);
}

/// The organiser takes the later one of two, in whichever order they come.
#[tokio::test]
async fn the_later_of_two_answers_counts_whichever_was_sent_first() {
    let bench = Bench::new().await;
    let first = bench.answers("a", Accepted, 1000).await;
    let second = bench.answers("b", Declined, 2000).await;
    bench.store.delete_draft(second).await.unwrap();
    bench.store.delete_draft(first).await.unwrap();
    assert_eq!(bench.replies().await, [(Declined, None)]);
}

#[tokio::test]
async fn each_occurrence_has_an_answer_of_its_own() {
    let bench = Bench::new().await;
    let one_day = NewMeetingReply {
        occurrence: "20261217".to_owned(),
        ..reply(Declined, 2000)
    };
    let whole = bench.answers("a", Accepted, 1000).await;
    let order = bench.order("b", Some(one_day));
    let day = bench.store.queue_meeting(order, None).await.unwrap();
    for id in [whole, day] {
        bench.store.delete_draft(id).await.unwrap();
    }
    assert_eq!(bench.replies().await, [(Declined, None), (Accepted, None)]);
}

#[tokio::test]
async fn one_that_was_thrown_away_says_nothing_until_it_is_brought_back() {
    let bench = Bench::new().await;
    let id = bench.answers("a", Accepted, 1000).await;
    bench.store.drop_draft(id, true).await.unwrap();
    assert_eq!(bench.replies().await, []);
    bench.store.drop_draft(id, false).await.unwrap();
    assert_eq!(bench.replies().await, [(Accepted, Some(id))]);
}

#[tokio::test]
async fn answers_go_with_their_account() {
    let bench = Bench::new().await;
    let given = bench.answers("a", Accepted, 1000).await;
    bench.store.delete_draft(given).await.unwrap();
    bench.answers("b", Declined, 2000).await;
    bench.store.remove_account(bench.account).await.unwrap();
    assert_eq!(bench.replies().await, []);
}

/// It names people, what they meet for, and when.
#[test]
fn nothing_of_a_meeting_is_in_a_log() {
    let new = reply(Accepted, 1000);
    let known = MeetingReply {
        occurrence: new.occurrence.clone(),
        about: new.about.clone(),
        answer: new.answer,
        propose: None,
        stamped_at: new.stamped_at,
        on_its_way: None,
    };
    let order = NewMeetingOrder {
        account: AccountId::random(),
        key: "secret key".to_owned(),
        fields: "Accepted: Q1 planning".to_owned(),
        order: "BEGIN:VCALENDAR".to_owned(),
        reply: Some(new),
        state: "held".to_owned(),
        queued_at: at(9),
    };
    let shown = format!("{order:?} {known:?}");
    for word in ["q1-planning", "Q1", "thursday", "secret", "BEGIN"] {
        assert!(!shown.contains(word), "{shown}");
    }
}
