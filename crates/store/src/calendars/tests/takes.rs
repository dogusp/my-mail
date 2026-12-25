//! What comes in by mail about a meeting, and the answer that is sent once the calendar has it: both or neither, once, and never for a
//! meeting the user did not answer.

use my_mail_model::{
    Answer, CameByMail, EventCall, EventDraft, EventNews, EventOutcome, EventSaved, EventSeen,
    EventWish, EventWork, ItemChangeId, Reply, TakenBy, Telling, Timestamp, Told,
};

use super::world::{Item, Kind, World, id, moment, saved, time};
use crate::calendars::{FATE_UNKNOWN, ItemEnd, ItemOutcome, ItemState, ItemsAdded, NewItemChange};
use crate::{
    CHANGED_ELSEWHERE, GONE, InvitationAnswer, ItemCall, MeetingReply, MeetingTake, MeetingTaken,
    NewMeetingOrder, NewMeetingReply, NewMeetingTake, Store, Waits,
};

const UID: &str = "q1-planning@example.org";

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn given(answer: Answer) -> InvitationAnswer {
    match answer {
        Answer::Accepted => InvitationAnswer::Accepted,
        Answer::Tentative => InvitationAnswer::Tentative,
        _ => InvitationAnswer::Declined,
    }
}

/// What the user pressed, or `None` for what my-mail takes by itself.
fn take(name: &str, stamped_at: i64, answer: Option<Answer>) -> NewMeetingTake {
    let order = answer.map(|answer| NewMeetingOrder {
        account: my_mail_model::AccountId::random(),
        key: name.to_owned(),
        fields: "{}".to_owned(),
        order: format!("the mail {name}"),
        reply: Some(NewMeetingReply {
            uid: UID.to_owned(),
            occurrence: String::new(),
            about: "thursday".to_owned(),
            answer: given(answer),
            propose: None,
            stamped_at: at(stamped_at),
        }),
        state: "queued".to_owned(),
        queued_at: at(stamped_at),
    });
    NewMeetingTake {
        uid: UID.to_owned(),
        occurrence: String::new(),
        about: "thursday".to_owned(),
        order,
        server_tells: false,
    }
}

struct Bench {
    world: World,
}

impl Bench {
    async fn new() -> Self {
        Self {
            world: World::new(Kind::Files).await,
        }
    }

    fn change(&mut self, seen: Option<&str>, answer: Option<Answer>) -> NewItemChange {
        let shown = seen.is_none().then(|| {
            Box::new(EventDraft {
                time: time(48),
                says: EventWish {
                    title: Some("Q1 planning".to_owned()),
                    ..EventWish::default()
                },
            })
        });
        let work = EventWork::Take {
            seen: seen.map(|name| EventSeen {
                id: id(name),
                occurrence: None,
            }),
            key: self.world.key(),
            came: Box::new(CameByMail {
                text: "BEGIN:VCALENDAR".to_owned(),
                delegates: Vec::new(),
            }),
            from: "priya@example.org".parse().unwrap(),
            is_checked: true,
            by: if answer.is_some() {
                TakenBy::User
            } else {
                TakenBy::Itself
            },
            answer: answer.map(Reply::new),
            shown,
        };
        NewItemChange {
            account: self.world.account,
            call: ItemCall::Event(EventCall {
                calendar: id("main"),
                work,
                telling: Telling::People,
                at: self.world.tick(),
            }),
            kept: None,
        }
    }

    /// The change is stored; its number.
    async fn takes(
        &mut self,
        seen: Option<&str>,
        name: &str,
        answer: Option<Answer>,
        due_at: Option<Timestamp>,
    ) -> ItemChangeId {
        let added = self.tries(seen, name, answer, due_at).await;
        let MeetingTaken::Added(ItemsAdded::Step(step)) = added else {
            panic!("{added:?}");
        };
        ItemChangeId::from_raw(step).unwrap()
    }

    async fn tries(
        &mut self,
        seen: Option<&str>,
        name: &str,
        answer: Option<Answer>,
        due_at: Option<Timestamp>,
    ) -> MeetingTaken {
        let change = self.change(seen, answer);
        let mut take = take(name, change_at(&change), answer);
        if let Some(order) = &mut take.order {
            order.account = self.world.account;
        }
        self.store()
            .take_meeting(change, take, due_at)
            .await
            .unwrap()
    }

    /// The calendar has the meeting; the name of its event there.
    async fn has_it(&mut self) -> String {
        let item = Item::new(0, "Q1 planning", 48, None);
        let name = self.world.server.create(item);
        self.world.sync().await;
        name
    }

    const fn store(&self) -> &Store {
        &self.world.store
    }

    async fn asks(&mut self, change: ItemChangeId) {
        let now = self.world.tick();
        let asked = self.store().ask_item_change(change, now).await.unwrap();
        assert!(asked.is_some());
    }

    async fn ends(&mut self, change: ItemChangeId, outcome: EventOutcome) -> ItemEnd {
        self.asks(change).await;
        self.answers(change, outcome).await
    }

    async fn answers(&mut self, change: ItemChangeId, outcome: EventOutcome) -> ItemEnd {
        let now = self.world.tick();
        let done = self
            .store()
            .item_change_done(change, ItemOutcome::Event(outcome), None, now);
        done.await.unwrap()
    }

    async fn there(&self) -> Vec<MeetingTake> {
        let takes = self
            .store()
            .meeting_takes(self.world.account, UID.to_owned());
        takes.await.unwrap()
    }

    /// The mails in the outbox, by what they say.
    async fn mails(&self) -> Vec<String> {
        let mut mails = Vec::new();
        for id in self.store().meeting_orders().await.unwrap() {
            mails.extend(self.store().draft(id).await.unwrap().unwrap().meeting);
        }
        mails
    }

    async fn replies(&self) -> Vec<MeetingReply> {
        let replies = self
            .store()
            .meeting_replies(self.world.account, UID.to_owned());
        replies.await.unwrap()
    }
}

fn change_at(change: &NewItemChange) -> i64 {
    match &change.call {
        ItemCall::Event(call) => call.at.unix_millis(),
        other => panic!("{other:?}"),
    }
}

fn done(told: Told) -> EventOutcome {
    EventOutcome::Done(EventSaved {
        told,
        ..saved(Vec::new())
    })
}

#[tokio::test]
async fn the_answer_is_in_the_outbox_once_the_calendar_has_the_meeting() {
    let mut bench = Bench::new().await;
    let change = bench.takes(None, "one", Some(Answer::Accepted), None).await;
    assert_eq!(bench.mails().await, [] as [String; 0]);
    let there = bench.there().await;
    assert_eq!(there.len(), 1);
    assert_eq!(there[0].state, ItemState::Ready);
    assert!(!there[0].is_mail_queued && !there[0].is_by_itself);
    let answer = there[0].reply.as_ref().unwrap();
    assert_eq!(
        (answer.answer, answer.on_its_way),
        (InvitationAnswer::Accepted, None)
    );
    // The calendar shows it from the click on.
    let screen = bench.world.screen().await;
    assert_eq!(screen, [(0, "Q1 planning".to_owned(), 48)]);

    bench.asks(change).await;
    assert_eq!(bench.mails().await, [] as [String; 0]);
    assert_eq!(
        bench.answers(change, done(Told::ByMail)).await,
        ItemEnd::Over
    );
    assert_eq!(bench.mails().await, ["the mail one"]);
    assert_eq!(
        bench.there().await,
        [] as [crate::meeting_orders::takes::MeetingTake; 0]
    );
    let replies = bench.replies().await;
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].about, "thursday");
    assert!(replies[0].on_its_way.is_some());
    // The answer came twice: nothing is left that could be sent again.
    assert_eq!(
        bench.answers(change, done(Told::ByMail)).await,
        ItemEnd::Unknown
    );
    assert_eq!(bench.mails().await.len(), 1);
}

#[tokio::test]
async fn who_was_told_decides_whether_a_mail_goes() {
    let priya = || "priya@example.org".parse().unwrap();
    let all = Told::ByServer {
        not_reached: Vec::new(),
    };
    let not_her = Told::ByServer {
        not_reached: vec![priya()],
    };
    for (told, mails) in [
        (Told::ByMail, 1),
        (not_her, 1),
        (all, 0),
        (Told::Nobody, 0),
        (Told::Unknown, 0),
    ] {
        let mut bench = Bench::new().await;
        let change = bench
            .takes(None, "one", Some(Answer::Tentative), None)
            .await;
        let end = bench.ends(change, done(told.clone())).await;
        assert_eq!(end, ItemEnd::Over);
        assert_eq!(bench.mails().await.len(), mails, "{told:?}");
        assert_eq!(
            bench.there().await,
            [] as [crate::meeting_orders::takes::MeetingTake; 0]
        );
    }
}

#[tokio::test]
async fn nothing_is_sent_for_another_time_than_the_one_that_was_answered() {
    let mut bench = Bench::new().await;
    let name = bench.has_it().await;
    let elsewhere = EventOutcome::ChangedElsewhere(Vec::new());
    for (outcome, state, problem) in [
        (elsewhere, ItemState::Question, CHANGED_ELSEWHERE),
        (EventOutcome::Gone, ItemState::Failed, GONE),
    ] {
        let change = bench
            .takes(Some(&name), "one", Some(Answer::Accepted), None)
            .await;
        bench.ends(change, outcome).await;
        let there = bench.there().await;
        // The one before made room.
        assert_eq!(there.len(), 1);
        assert_eq!(there[0].state, state);
        assert_eq!(there[0].problem.as_deref(), Some(problem));
        assert!(!there[0].is_mail_queued);
        assert_eq!(bench.mails().await, [] as [String; 0]);
    }
    // The user lets it go: the answer was never given.
    let change = bench.there().await[0].id;
    assert!(bench.store().let_item_change_go(change).await.unwrap());
    assert!(bench.there().await.is_empty() && bench.mails().await.is_empty());
    assert_eq!(
        bench.replies().await,
        [] as [crate::meeting_orders::MeetingReply; 0]
    );
}

/// Another answer, given while the first is on its way, was given knowing all there is.
#[tokio::test]
async fn an_answer_behind_one_that_is_on_its_way_asks_nothing() {
    let mut bench = Bench::new().await;
    let name = bench.has_it().await;
    let answer = bench
        .takes(Some(&name), "one", Some(Answer::Accepted), None)
        .await;
    bench.asks(answer).await;
    let later = bench
        .takes(Some(&name), "two", Some(Answer::Declined), None)
        .await;
    bench.answers(answer, done(Told::ByMail)).await;
    let there = bench.store().waiting_items().await.unwrap();
    assert!(there.iter().all(|one| one.state != ItemState::Question));
    bench.asks(later).await;
}

#[tokio::test]
async fn a_calendar_that_refuses_it_for_good_keeps_nobody_waiting() {
    let mut bench = Bench::new().await;
    let change = bench.takes(None, "one", Some(Answer::Accepted), None).await;
    bench.asks(change).await;
    let refused = bench
        .store()
        .item_change_failed(change, "AccessDenied: no".to_owned());
    refused.await.unwrap();
    assert_eq!(bench.mails().await, ["the mail one"]);
    let there = bench.there().await;
    assert_eq!(there[0].state, ItemState::Failed);
    assert!(there[0].is_mail_queued);
    // Trying again is about the calendar alone.
    bench.store().retry_item_change(change).await.unwrap();
    let end = bench.ends(change, done(Told::ByMail)).await;
    assert_eq!(end, ItemEnd::Over);
    assert_eq!(bench.mails().await, ["the mail one"]);
    assert_eq!(
        bench.there().await,
        [] as [crate::meeting_orders::takes::MeetingTake; 0]
    );
}

impl Bench {
    /// The user's answer where the server judges the mail itself; `telling` is what it is asked for.
    async fn answers_there(&mut self, telling: Telling) -> ItemChangeId {
        let name = self.has_it().await;
        let mut change = self.change(None, Some(Answer::Tentative));
        let mut take = take("one", change_at(&change), Some(Answer::Tentative));
        take.order.as_mut().unwrap().account = self.world.account;
        take.server_tells = telling.is_wanted();
        let ItemCall::Event(call) = &mut change.call else {
            unreachable!();
        };
        call.telling = telling;
        call.work = EventWork::Answer {
            seen: EventSeen {
                id: id(&name),
                occurrence: None,
            },
            reply: Reply {
                note: "See you.".to_owned(),
                ..Reply::new(Answer::Tentative)
            },
        };
        change.kept = Some(my_mail_model::Kept::new("as it was".to_owned()));
        let taken = self.store().take_meeting(change, take, None).await;
        let MeetingTaken::Added(ItemsAdded::Step(step)) = taken.unwrap() else {
            panic!("it is not stored");
        };
        ItemChangeId::from_raw(step).unwrap()
    }
}

/// At Google the calendar's own answer tells the organiser. The mail is for what that can't say.
#[tokio::test]
async fn an_answer_the_server_delivers_has_a_mail_only_for_what_it_cannot_say() {
    let all = || Told::ByServer {
        not_reached: Vec::new(),
    };
    for (telling, told, mails) in [
        (Telling::People, all(), 0),
        // Another time goes with it, so the server was asked to be silent.
        (Telling::Nobody, Told::Nobody, 1),
        // These are said by the calendar, as for every answer given there.
        (Telling::People, Told::Unknown, 0),
        (Telling::People, Told::ByMail, 0),
        (Telling::People, Told::Nobody, 0),
    ] {
        let mut bench = Bench::new().await;
        let change = bench.answers_there(telling).await;
        let there = bench.there().await;
        let given = there[0].reply.as_ref().unwrap().answer;
        assert_eq!(given, InvitationAnswer::Tentative);
        assert!(!there[0].is_by_itself);
        let end = bench.ends(change, done(told.clone())).await;
        assert_eq!(end, ItemEnd::Over);
        assert_eq!(bench.mails().await.len(), mails, "{telling:?} {told:?}");
        assert_eq!(
            bench.there().await,
            [] as [crate::meeting_orders::takes::MeetingTake; 0]
        );
    }
}

#[tokio::test]
async fn an_answer_the_server_refuses_reaches_the_organiser_by_mail() {
    let mut bench = Bench::new().await;
    let change = bench.answers_there(Telling::People).await;
    bench.asks(change).await;
    let failed = bench
        .store()
        .item_change_failed(change, "NotInvited".to_owned());
    failed.await.unwrap();
    assert_eq!(bench.mails().await, ["the mail one"]);
    assert!(bench.there().await[0].is_mail_queued);
}

#[tokio::test]
async fn after_the_last_try_only_a_refusal_sends_the_answer() {
    for is_about_it in [true, false] {
        let mut bench = Bench::new().await;
        let change = bench.takes(None, "one", Some(Answer::Accepted), None).await;
        for tries in 1..=crate::MOST_TRIES {
            let now = bench.world.tick();
            let asked = bench.store().ask_item_change(change, now).await.unwrap();
            assert!(asked.is_some());
            let again = bench.store().item_change_again(
                change,
                now,
                Some("QuotaExceeded: full".to_owned()),
                is_about_it,
            );
            let state = again.await.unwrap();
            let is_over = is_about_it && tries == crate::MOST_TRIES;
            assert_eq!(state == Some(ItemState::Failed), is_over);
            assert_eq!(bench.mails().await.len(), usize::from(is_over));
        }
    }
}

impl Bench {
    /// The user's answer to a meeting that the server put into the calendar itself, so that it tells the organiser.
    async fn answers_the_servers(&mut self) -> ItemChangeId {
        let name = self.has_it().await;
        let change = self.change(Some(&name), Some(Answer::Accepted));
        let mut take = take("one", change_at(&change), Some(Answer::Accepted));
        take.order.as_mut().unwrap().account = self.world.account;
        take.server_tells = true;
        let taken = self.store().take_meeting(change, take, None).await;
        let MeetingTaken::Added(ItemsAdded::Step(step)) = taken.unwrap() else {
            panic!("it is not stored");
        };
        ItemChangeId::from_raw(step).unwrap()
    }

    /// The server refuses it once.
    async fn refuses(&mut self, change: ItemChangeId) -> Option<ItemState> {
        self.asks(change).await;
        let now = self.world.tick();
        let why = Some("QuotaExceeded: full".to_owned());
        let again = self.store().item_change_again(change, now, why, true);
        again.await.unwrap()
    }

    /// Nobody knows what became of one try.
    async fn is_unsure(&mut self, change: ItemChangeId) {
        self.asks(change).await;
        let now = self.world.tick();
        let why = Some("OutcomeUnknown: ?".to_owned());
        let doubted = self.store().item_change_doubted(change, now, why, false);
        assert_eq!(doubted.await.unwrap(), Some(ItemState::Ready));
    }

    async fn call(&self) -> EventCall {
        match super::cases::only(&self.world).await.call {
            ItemCall::Event(call) => call,
            other => panic!("{other:?}"),
        }
    }

    /// The user answers by mail alone.
    async fn mails_alone(&self, name: &str, stamped_at: i64, answer: Answer) {
        let mut order = take(name, stamped_at, Some(answer)).order.unwrap();
        order.account = self.world.account;
        self.store().queue_meeting(order, None).await.unwrap();
    }
}

/// The mail has told the organiser, so whatever is tried after it tells nobody.
#[tokio::test]
async fn after_the_mail_trying_again_is_silent() {
    let mut bench = Bench::new().await;
    let change = bench.answers_there(Telling::People).await;
    for _ in 1..crate::MOST_TRIES {
        assert_eq!(bench.refuses(change).await, Some(ItemState::Ready));
        assert_eq!(bench.call().await.telling, Telling::People);
    }
    assert_eq!(bench.refuses(change).await, Some(ItemState::Failed));
    assert_eq!(bench.mails().await, ["the mail one"]);
    let there = bench.there().await;
    assert!(there[0].is_mail_queued && there[0].can_try_again);
    let call = bench.call().await;
    assert_eq!(call.telling, Telling::Nobody);
    let EventWork::Answer { reply, .. } = call.work else {
        panic!("it is another change");
    };
    // Google sends the words to the organiser, and there are none.
    assert_eq!((reply.answer, reply.note.as_str()), (Answer::Tentative, ""));
    bench.store().retry_item_change(change).await.unwrap();
    let end = bench.ends(change, done(Told::Nobody)).await;
    assert_eq!(end, ItemEnd::Over);
    assert_eq!(bench.mails().await, ["the mail one"]);
    assert_eq!(
        bench.there().await,
        [] as [crate::meeting_orders::takes::MeetingTake; 0]
    );
}

/// A server that put the meeting there itself tells the organiser of whatever is written.
#[tokio::test]
async fn after_the_mail_a_server_that_cannot_be_silent_is_not_asked_again() {
    let mut bench = Bench::new().await;
    let change = bench.answers_the_servers().await;
    assert!(!bench.there().await[0].can_try_again);
    for _ in 0..crate::MOST_TRIES {
        bench.refuses(change).await;
    }
    assert_eq!(bench.mails().await, ["the mail one"]);
    let there = bench.there().await;
    assert_eq!(there[0].state, ItemState::Failed);
    assert!(there[0].is_mail_queued && !there[0].can_try_again);
    assert!(super::cases::only(&bench.world).await.is_mailed_instead);
    bench.store().retry_item_change(change).await.unwrap();
    assert_eq!(bench.there().await, there);
    let now = bench.world.tick();
    let asked = bench.store().ask_item_change(change, now).await.unwrap();
    assert!(asked.is_none());
    // It can be let go, and the mail stays.
    assert!(bench.store().let_item_change_go(change).await.unwrap());
    assert_eq!(bench.mails().await, ["the mail one"]);
}

/// The first try may have told the organiser. Whatever the server refuses after that, no mail says it a second time.
#[tokio::test]
async fn after_an_unknown_end_a_refusal_sends_no_mail() {
    for is_google in [true, false] {
        let mut bench = Bench::new().await;
        let change = if is_google {
            bench.answers_there(Telling::People).await
        } else {
            bench.answers_the_servers().await
        };
        bench.is_unsure(change).await;
        for _ in 1..crate::MOST_TRIES {
            assert_eq!(bench.refuses(change).await, Some(ItemState::Ready));
        }
        assert_eq!(bench.refuses(change).await, Some(ItemState::Question));
        let there = bench.there().await;
        assert_eq!(there[0].state, ItemState::Question);
        assert_eq!(there[0].problem.as_deref(), Some(FATE_UNKNOWN));
        assert!(!there[0].is_mail_queued);
        assert!(bench.mails().await.is_empty(), "google: {is_google}");
        assert!(!super::cases::only(&bench.world).await.is_mailed_instead);
        // The user has it tried once more. Refused at once this time, it is still a question.
        let call = ItemCall::Event(bench.call().await);
        let replaced = bench.store().replace_item_change(change, call, None);
        assert!(replaced.await.unwrap());
        bench.asks(change).await;
        let refused = bench
            .store()
            .item_change_failed(change, "NotInvited".to_owned());
        refused.await.unwrap();
        assert_eq!(bench.there().await[0].state, ItemState::Question);
        assert_eq!(bench.mails().await, [] as [String; 0]);
    }
}

/// my-mail ended while the server was asked: it may have told the organiser, too.
#[tokio::test]
async fn a_try_that_was_cut_off_counts_as_unknown() {
    let mut bench = Bench::new().await;
    let change = bench.answers_there(Telling::People).await;
    bench.asks(change).await;
    let account = bench.world.account;
    let open = bench.store().item_changes_after_start(account).await;
    assert_eq!(open.unwrap(), 1);
    for _ in 0..crate::MOST_TRIES {
        bench.refuses(change).await;
    }
    assert_eq!(bench.there().await[0].state, ItemState::Question);
    assert_eq!(bench.mails().await, [] as [String; 0]);
}

/// Where my-mail alone tells the organiser, nobody else can have.
#[tokio::test]
async fn an_answer_that_only_the_mail_tells_goes_after_an_unknown_end() {
    let mut bench = Bench::new().await;
    let change = bench.takes(None, "one", Some(Answer::Accepted), None).await;
    bench.is_unsure(change).await;
    for _ in 0..crate::MOST_TRIES {
        bench.refuses(change).await;
    }
    let there = bench.there().await;
    assert_eq!(there[0].state, ItemState::Failed);
    assert!(there[0].is_mail_queued && there[0].can_try_again);
    assert_eq!(bench.mails().await, ["the mail one"]);
}

/// An answer by mail alone is the last word: nothing that stopped hides it, or goes out after it.
#[tokio::test]
async fn an_answer_by_mail_takes_the_place_of_one_that_stopped() {
    let elsewhere = EventOutcome::ChangedElsewhere(Vec::new());
    for outcome in [Some(EventOutcome::Gone), Some(elsewhere), None] {
        let mut bench = Bench::new().await;
        let name = bench.has_it().await;
        let change = bench
            .takes(Some(&name), "one", Some(Answer::Accepted), None)
            .await;
        if let Some(outcome) = outcome {
            bench.ends(change, outcome).await;
        }
        assert_eq!(bench.there().await.len(), 1);
        bench.mails_alone("two", 9_000, Answer::Declined).await;
        assert_eq!(
            bench.there().await,
            [] as [crate::meeting_orders::takes::MeetingTake; 0]
        );
        assert_eq!(
            bench.store().waiting_items().await.unwrap(),
            [] as [crate::calendars::changes::WaitingItem; 0]
        );
        assert_eq!(bench.mails().await, ["the mail two"]);
        let replies = bench.replies().await;
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].answer, InvitationAnswer::Declined);
    }
}

#[tokio::test]
async fn an_answer_by_mail_leaves_what_is_on_its_way_or_of_another_meeting() {
    let mut bench = Bench::new().await;
    let change = bench.takes(None, "one", Some(Answer::Accepted), None).await;
    // Of another meeting, and of one day of this one.
    for (name, uid, occurrence) in [
        ("two", "other@example.org", ""),
        ("day", UID, "20261210T130000Z"),
    ] {
        let mut order = take(name, 9_000, Some(Answer::Declined)).order.unwrap();
        order.account = bench.world.account;
        let reply = order.reply.as_mut().unwrap();
        reply.uid = uid.to_owned();
        reply.occurrence = occurrence.to_owned();
        bench.store().queue_meeting(order, None).await.unwrap();
        assert_eq!(bench.there().await.len(), 1, "{uid} {occurrence}");
    }
    bench.asks(change).await;
    bench.mails_alone("three", 9_000, Answer::Declined).await;
    assert_eq!(bench.there().await[0].state, ItemState::Asked);
}

#[tokio::test]
async fn undo_leaves_nothing_of_it() {
    let mut bench = Bench::new().await;
    let until = Some(moment(1));
    let change = bench
        .takes(None, "one", Some(Answer::Accepted), until)
        .await;
    let there = bench.there().await;
    assert_eq!((there[0].state, there[0].due_at), (ItemState::Held, until));
    assert_eq!(there[0].step, change.raw());
    assert!(bench.store().undo_item_step(there[0].step).await.unwrap());
    assert!(bench.there().await.is_empty() && bench.mails().await.is_empty());
    assert_eq!(bench.world.screen().await, [] as [(usize, String, i64); 0]);
}

#[tokio::test]
async fn a_second_answer_takes_the_place_of_one_nobody_was_asked_for() {
    let mut bench = Bench::new().await;
    let first = bench.takes(None, "one", Some(Answer::Accepted), None).await;
    let second = bench.takes(None, "two", Some(Answer::Declined), None).await;
    let ids = |takes: Vec<MeetingTake>| takes.iter().map(|one| one.id).collect::<Vec<_>>();
    assert_eq!(ids(bench.there().await), [second]);
    // On its way: it stays, and the next one follows.
    bench.asks(second).await;
    let third = bench
        .takes(None, "three", Some(Answer::Tentative), None)
        .await;
    assert_eq!(ids(bench.there().await), [third, second]);
    bench.answers(second, done(Told::ByMail)).await;
    bench.ends(third, done(Told::ByMail)).await;
    assert_eq!(bench.mails().await, ["the mail two", "the mail three"]);
    let replies = bench.replies().await;
    assert_eq!(replies[0].answer, InvitationAnswer::Tentative);
    assert_ne!(first, second);
}

#[tokio::test]
async fn an_answer_that_may_have_been_written_is_not_taken_away() {
    let mut bench = Bench::new().await;
    let first = bench.takes(None, "one", Some(Answer::Accepted), None).await;
    bench.asks(first).await;
    let now = bench.world.tick();
    let again =
        bench
            .store()
            .item_change_again(first, now, Some("OutcomeUnknown: ?".to_owned()), false);
    again.await.unwrap();
    bench.takes(None, "two", Some(Answer::Declined), None).await;
    assert_eq!(bench.there().await.len(), 2);
}

#[tokio::test]
async fn nothing_is_taken_by_itself_while_something_waits() {
    let mut bench = Bench::new().await;
    let name = bench.has_it().await;
    let change = bench.takes(Some(&name), "", None, None).await;
    assert!(bench.there().await[0].is_by_itself);
    let again = bench.tries(Some(&name), "", None, None).await;
    assert_eq!(again, MeetingTaken::Waits);
    // It can't be done: nobody hears of it, and nothing of it stays.
    let news = EventOutcome::ChangedElsewhere(Vec::<EventNews>::new());
    bench.ends(change, news).await;
    assert_eq!(bench.store().let_takes_go().await.unwrap(), 1);
    assert_eq!(
        bench.there().await,
        [] as [crate::meeting_orders::takes::MeetingTake; 0]
    );
    // What the user pressed waits for the user.
    let pressed = bench
        .takes(Some(&name), "one", Some(Answer::Accepted), None)
        .await;
    bench.ends(pressed, EventOutcome::Gone).await;
    assert_eq!(bench.store().let_takes_go().await.unwrap(), 0);
    assert_eq!(bench.there().await.len(), 1);
}

#[tokio::test]
async fn an_event_that_is_answered_by_mail_shows_the_answer_at_once() {
    let mut bench = Bench::new().await;
    let name = bench.has_it().await;
    bench
        .takes(Some(&name), "one", Some(Answer::Accepted), None)
        .await;
    let row = bench.world.view().await[0].clone();
    let open = bench.store().open_event(row.event, None).await.unwrap();
    let open = open.unwrap();
    assert_eq!(open.event.answer, Some(Answer::Accepted));
    assert_eq!(open.waits, Waits::ToBeSaved);
}

#[tokio::test]
async fn only_what_came_by_mail_is_stored_this_way() {
    let mut bench = Bench::new().await;
    let mut change = bench.change(None, Some(Answer::Accepted));
    let nameless = NewMeetingTake {
        uid: String::new(),
        ..take("one", 1, None)
    };
    let refused = bench.store().take_meeting(change.clone(), nameless, None);
    assert!(refused.await.is_err());
    let ItemCall::Event(call) = &mut change.call else {
        unreachable!();
    };
    call.work = EventWork::Answer {
        seen: EventSeen {
            id: id("one"),
            occurrence: None,
        },
        reply: Reply::new(Answer::Accepted),
    };
    // Such an answer is the calendar's own.
    let without_mail = bench
        .store()
        .take_meeting(change.clone(), take("one", 1, None), None);
    assert!(without_mail.await.is_err());
    let ItemCall::Event(call) = &mut change.call else {
        unreachable!();
    };
    call.work = EventWork::Create {
        key: bench.world.key(),
        draft: Box::new(EventDraft {
            time: time(48),
            says: EventWish::default(),
        }),
    };
    let refused = bench
        .store()
        .take_meeting(change, take("one", 1, None), None);
    assert!(refused.await.is_err());
    assert_eq!(
        bench.there().await,
        [] as [crate::meeting_orders::takes::MeetingTake; 0]
    );
    assert_eq!(
        bench.store().waiting_items().await.unwrap(),
        [] as [crate::calendars::changes::WaitingItem; 0]
    );
}

#[tokio::test]
async fn nothing_of_a_meeting_is_in_a_log() {
    let mut bench = Bench::new().await;
    bench.takes(None, "one", Some(Answer::Accepted), None).await;
    let shown = format!(
        "{:?} {:?}",
        take("one", 1, Some(Answer::Accepted)),
        bench.there().await
    );
    for word in [UID, "thursday", "the mail"] {
        assert!(!shown.contains(word), "{shown}");
    }
}
