//! Guests whose calendar server tells nobody get a mail from my-mail, each one, and nobody is told twice unless the user says so.

use my_mail_compose::{OutboxItem, UndoWindow};
use my_mail_model::{
    AttendeeKind, CutSince, DraftId, EmailAddress, EventCall, EventId, EventSeen, EventTime,
    EventWish, EventWork, Invitee, Kept, OccurrenceKey, Reply, SinceCut, Telling, Timestamp, Told,
};
use my_mail_store::{InvitationAnswer, ItemCall};
use my_mail_sync::Afterwards;

use super::acting::{Answer, between, daily, delete, key, later, meeting, moved, only, titled};
use super::details::{invitation, yes};
use super::*;
use crate::calendar::{Act, After, Agreed, Marked, Pull, Question, Shift, Step, WallTime, Which};
use crate::reading::Problem;
use crate::writing::{self, MeetingTask, NotQueued, order_of};

/// The room of the meetings here gets the same mails, which says nothing more.
const ROOM: &str = "room@example.org";

/// A mail in the outbox: its account, its subject, and to whom it goes.
pub(super) type Sent = (AccountId, String, Vec<String>);

/// What the user does with a meeting.
type Does = Box<dyn Fn(Key) -> Act>;

struct Mail {
    sent: Sent,
    text: String,
}

async fn mails(store: &Store) -> Vec<Mail> {
    let mut mails = Vec::new();
    for draft in store.drafts().await.unwrap() {
        let Some(order) = draft.meeting else {
            continue;
        };
        let order: serde_json::Value = serde_json::from_str(&order).unwrap();
        let people = order["to"].as_array().unwrap().iter();
        let people = people.map(|who| who["address"].as_str().unwrap().to_owned());
        let people: Vec<_> = people.filter(|who| who != ROOM).collect();
        if !people.is_empty() {
            mails.push(Mail {
                sent: (
                    draft.account,
                    order["subject"].as_str().unwrap().to_owned(),
                    people,
                ),
                text: order["text"].as_str().unwrap().to_owned(),
            });
        }
    }
    mails.sort_by(|one, other| (&one.sent.2, &one.sent.1).cmp(&(&other.sent.2, &other.sent.1)));
    mails
}

impl Bench {
    /// The time for Undo is over, and the server has it. The mails are there from the same moment on.
    pub(super) async fn goes(&self) {
        self.waits_out();
        let waiting = async {
            while !self.store.waiting_items().await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let in_time = tokio::time::timeout(PATIENCE, waiting).await;
        in_time.expect("the server has it");
    }

    pub(super) async fn sent(&self) -> Vec<Sent> {
        let mails = mails(&self.store).await;
        mails.into_iter().map(|mail| mail.sent).collect()
    }

    fn one_from_first(&self, subject: &str, people: &[&str]) -> Sent {
        let people = people.iter().map(|who| (*who).to_owned()).collect();
        (self.account(0), subject.to_owned(), people)
    }

    /// Of the review nobody knows whether its guests were told that it is called something else now.
    async fn is_in_doubt(&mut self, fake: &FakeDav) -> EventId {
        let view = self.has(&["review"]).await;
        let Key::Stored { event, .. } = key(&view, "review") else {
            panic!("it is stored")
        };
        let before = self.store.open_event(event, None).await.unwrap().unwrap();
        fake.put(
            "work",
            "review.ics",
            meeting().replace("SUMMARY:review", "SUMMARY:offsite"),
        );
        self.send(CalendarCommand::Refresh);
        self.has(&["offsite"]).await;
        let seen = EventSeen {
            id: before.event.id.clone(),
            occurrence: None,
        };
        self.leaves(event, seen, before.kept);
        self.view(|view| view.rows[0].is_untold).await;
        event
    }

    /// Writes down what is left to say after a change of `event`.
    fn leaves(&self, event: EventId, seen: EventSeen, before: Option<Kept>) {
        let left = Afterwards {
            call: ItemCall::Event(EventCall {
                calendar: "work".parse().unwrap(),
                work: EventWork::Change {
                    seen,
                    wish: Box::default(),
                    loses: Box::default(),
                },
                telling: Telling::People,
                at: Timestamp::now(),
            }),
            told: Told::Unknown,
            told_there: Told::Nobody,
            is_as_wished: true,
            since: CutSince::Nothing,
            before,
            me: vec!["mailto:me1@example.com".to_owned()],
            me_there: Vec::new(),
            no_address: 0,
            held: None,
        };
        let database = self.database();
        let notice = "INSERT INTO item_notices (account_id, event_id, what, at) SELECT id, ?1, ?2, 0 FROM accounts";
        let what = left.to_stored().unwrap();
        database
            .execute(notice, rusqlite::params![event.raw(), what])
            .unwrap();
        let doubt = "UPDATE events SET told_unknown = 1 WHERE id = ?1";
        assert_eq!(database.execute(doubt, [event.raw()]).unwrap(), 1);
        self.inputs.send(Input::Mailed).unwrap();
    }

    pub(super) fn database(&self) -> rusqlite::Connection {
        let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        database.busy_timeout(PATIENCE).unwrap();
        database
    }

    async fn after(&mut self, wanted: impl Fn(&[After]) -> bool) -> Vec<After> {
        self.hears(|event| match event {
            CalendarEvent::After(all) if wanted(&all) => Some(all),
            _ => None,
        })
        .await
    }

    /// Where the writing hub would hear.
    fn writer(&self) -> mpsc::UnboundedReceiver<writing::Input> {
        let (inputs, hears) = mpsc::unbounded_channel();
        self.inputs.send(Input::Writer(inputs)).unwrap();
        hears
    }

    /// Does with "Send it by mail" what the writing hub does; the mails that are in the outbox then.
    async fn queues(&self, hears: &mut mpsc::UnboundedReceiver<writing::Input>) -> Vec<DraftId> {
        let (letters, notices, _, done) = tells(hears).await;
        let now = Timestamp::now();
        let item = OutboxItem::new(now, UndoWindow::default(), false);
        let orders = letters.into_iter().map(|one| order_of(one, &item, now));
        let orders: Option<Vec<_>> = orders.collect();
        let queued = self.store.queue_for_notices(orders.unwrap(), notices).await;
        done.send(Ok(())).unwrap();
        self.inputs.send(Input::Mailed).unwrap();
        queued.unwrap()
    }
}

type Tell = (
    Vec<writing::MeetingLetter>,
    Vec<i64>,
    Option<Marked>,
    oneshot::Sender<Result<(), NotQueued>>,
);

async fn tells(hears: &mut mpsc::UnboundedReceiver<writing::Input>) -> Tell {
    // That mails were stored with a change is told on the way.
    let asked = async {
        loop {
            match hears.recv().await.unwrap() {
                writing::Input::Meeting(MeetingTask::Queued | MeetingTask::Stored(_)) => {}
                other => return other,
            }
        }
    };
    match tokio::time::timeout(PATIENCE, asked).await.unwrap() {
        writing::Input::Meeting(MeetingTask::Tell {
            letters,
            notices,
            agreed,
            done,
        }) => (letters, notices, agreed, done),
        _ => panic!("another task"),
    }
}

fn person(address: &str) -> Invitee {
    Invitee {
        address: address.parse::<EmailAddress>().unwrap(),
        name: String::new(),
        kind: AttendeeKind::Required,
    }
}

async fn with(text: String, title: &str) -> (FakeDav, Bench, Key) {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "it.ics", text);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let key = key(&bench.has(&[title]).await, title);
    (fake, bench, key)
}

const CANCELS: Agreed = Agreed {
    which: None,
    cancels: true,
    losses: false,
    tells: None,
    knows: ToldGuests {
        invited: false,
        called_off: false,
    },
    goes_with: false,
};

// ----- By itself -----

#[tokio::test]
async fn each_guest_hears_once_of_what_is_done_with_a_meeting() {
    let (mara, sam, lena) = ("mara@example.org", "sam@example.org", "lena@example.org");
    let people = move |key: Key| Act::Change {
        key,
        wish: Box::new(EventWish {
            people: Some(vec![person(mara), person(lena)]),
            ..EventWish::default()
        }),
    };
    #[allow(clippy::type_complexity, reason = "a table of cases")]
    let cases: [(Does, &[(&str, &[&str])]); 4] = [
        (Box::new(later), &[("Changed: review", &[mara, sam])]),
        (
            Box::new(|key| titled(key, "offsite")),
            &[("Changed: offsite", &[mara, sam])],
        ),
        (
            Box::new(people),
            &[
                ("Invitation: review", &[lena]),
                ("No longer invited: review", &[sam]),
            ],
        ),
        (Box::new(delete), &[("Cancelled: review", &[mara, sam])]),
    ];
    for (does, wanted) in cases {
        let (_fake, mut bench, key) = with(meeting(), "review").await;
        bench.does(&does(key), CANCELS).await;
        assert_eq!(bench.sent().await, [], "it can still be undone");
        bench.goes().await;
        let wanted: Vec<_> = wanted
            .iter()
            .map(|(subject, people)| bench.one_from_first(subject, people))
            .collect();
        assert_eq!(bench.sent().await, wanted);
        // It is known who was told, so there is nothing left to say.
        assert_eq!(bench.store.item_notices().await.unwrap(), []);
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_new_meeting_invites_and_one_without_guests_writes_to_nobody() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    let calendar = bench.store.calendars().await.unwrap()[0].id;
    for (people, wanted) in [(Vec::new(), 0), (vec![person("mara@example.org")], 1)] {
        let act = Act::Make {
            calendar,
            draft: Box::new(my_mail_model::EventDraft {
                time: my_mail_model::EventTime::AllDay {
                    first: tuesday(),
                    until: tuesday().plus(1),
                },
                says: EventWish {
                    title: Some("Lunch".to_owned()),
                    people: Some(people),
                    ..EventWish::default()
                },
            }),
        };
        bench.does(&act, Agreed::default()).await;
        bench.goes().await;
        assert_eq!(bench.sent().await.len(), wanted);
    }
    let invited = bench.one_from_first("Invitation: Lunch", &["mara@example.org"]);
    assert_eq!(bench.sent().await, [invited]);
    bench.stop().await;
}

#[tokio::test]
async fn what_the_user_writes_to_a_cancellation_is_in_it() {
    let (_fake, mut bench, key) = with(meeting(), "review").await;
    let act = Act::Delete {
        key,
        note: "I'm ill.".to_owned(),
    };
    bench.does(&act, CANCELS).await;
    bench.goes().await;
    let mails = mails(&bench.store).await;
    assert_eq!(mails.len(), 1);
    assert!(mails[0].text.contains("I'm ill."), "{}", mails[0].text);
    bench.stop().await;
}

#[tokio::test]
async fn who_has_no_mail_address_is_left_to_say_and_the_others_hear_of_it() {
    let text = meeting().replace(
        "ATTENDEE:mailto:sam@example.org",
        "ATTENDEE;CN=Sam:urn:uuid:5c0f2a1e",
    );
    let (_fake, mut bench, key) = with(text, "review").await;
    bench.does(&titled(key, "offsite"), Agreed::default()).await;
    bench.goes().await;
    let changed = bench.one_from_first("Changed: offsite", &["mara@example.org"]);
    assert_eq!(bench.sent().await, [changed]);
    let all = details_left(&bench).await;
    let [left] = &all[..] else { panic!("{all:?}") };
    assert_eq!((left.no_address, left.not_reached), (1, 0));
    assert!(!left.is_doubtful() && !left.told_nobody());
    assert_eq!(left.title, "offsite");
    bench.after(|all| all.len() == 1).await;
    // Whoever comes late hears it too.
    bench.settle().await;
    bench.send(CalendarCommand::TellAfter);
    assert_eq!(bench.after(|_| true).await, all);
    // The user knows it now.
    bench.send(CalendarCommand::Seen { id: left.id });
    bench.after(<[_]>::is_empty).await;
    assert_eq!(
        bench.store.item_notices().await.unwrap(),
        [] as [my_mail_store::ItemNotice; 0]
    );
    // Nothing is left, and nothing is said.
    bench.send(CalendarCommand::TellAfter);
    let quiet = bench.settle().await;
    let is_after = |event: &CalendarEvent| matches!(event, CalendarEvent::After(_));
    assert!(!quiet.iter().any(is_after), "{quiet:?}");
    bench.stop().await;
}

/// The server told Mara and not the others, and nobody can write to them: the same person at two servers is one.
#[tokio::test]
async fn whom_the_server_did_not_reach_is_counted_once() {
    let fake = dav().await;
    let bench = Bench::new(vec![at_dav(&fake).await]).await;
    let missed = |people: &[&str]| Told::ByServer {
        not_reached: people.iter().map(|who| who.parse().unwrap()).collect(),
    };
    let left = Afterwards {
        call: ItemCall::Event(EventCall {
            calendar: "work".parse().unwrap(),
            work: EventWork::Delete {
                seen: EventSeen {
                    id: "review.ics".parse().unwrap(),
                    occurrence: None,
                },
                note: String::new(),
            },
            telling: Telling::People,
            at: Timestamp::now(),
        }),
        told: missed(&["sam@example.org", "lena@example.org"]),
        told_there: missed(&["sam@example.org"]),
        is_as_wished: true,
        since: CutSince::Nothing,
        before: None,
        me: Vec::new(),
        me_there: Vec::new(),
        no_address: 0,
        held: None,
    };
    let notice = "INSERT INTO item_notices (account_id, what, at) SELECT id, ?1, 0 FROM accounts";
    let what = left.to_stored().unwrap();
    bench.database().execute(notice, [what]).unwrap();
    let all = details_left(&bench).await;
    assert_eq!((all.len(), all[0].not_reached), (1, 2));
    assert!(!all[0].is_doubtful() && !all[0].told_nobody());
    bench.stop().await;
}

#[tokio::test]
async fn whoever_chose_to_tell_nobody_tells_nobody() {
    let (_fake, mut bench, key) = with(meeting(), "review").await;
    let nobody = Some(my_mail_model::TellingChoice::Nobody);
    let kept = bench.store.set_telling_choice(bench.account(0), nobody);
    kept.await.unwrap();
    bench.does(&later(key), Agreed::default()).await;
    bench.goes().await;
    assert_eq!(bench.sent().await, []);
    bench.stop().await;
}

/// The guest of every day of the series.
fn daily_with_mara() -> String {
    let people = "ORGANIZER:mailto:me1@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:me1@example.com\r\n\
                  ATTENDEE;PARTSTAT=ACCEPTED:mailto:mara@example.org\r\n";
    daily().replace("RRULE", &format!("{people}RRULE"))
}

#[tokio::test]
async fn one_day_and_all_later_ones_are_told_as_what_they_are() {
    let mara = &["mara@example.org"];
    let (_fake, mut bench, key) = with(daily_with_mara(), "daily").await;
    let one = Agreed {
        which: Some(Which::OnlyThis),
        ..CANCELS
    };
    bench.does(&delete(key), one).await;
    bench.goes().await;
    let cancelled = bench.one_from_first("Cancelled: daily", mara);
    assert_eq!(bench.sent().await, [cancelled]);
    let text = mails(&bench.store).await.remove(0).text;
    assert!(text.contains("The other days stay."), "{text}");
    bench.stop().await;

    // The series ends before that day: for the guests it is a change.
    let (_fake, mut bench, key) = with(daily_with_mara(), "daily").await;
    let rest = Agreed {
        which: Some(Which::ThisAndLater),
        ..CANCELS
    };
    bench.does(&delete(key), rest).await;
    bench.goes().await;
    let changed = bench.one_from_first("Changed: daily", mara);
    assert_eq!(bench.sent().await, [changed]);
    bench.stop().await;

    // It ends before that day, and another one begins.
    let (_fake, mut bench, key) = with(daily_with_mara(), "daily").await;
    // At another time their answers start over, which is asked first.
    let agreed = Agreed {
        losses: true,
        ..only(Which::ThisAndLater)
    };
    assert!(matches!(
        bench
            .acts(&later(key.clone()), only(Which::ThisAndLater))
            .await,
        Answer::Asks(Question::LaterLose(_), _)
    ));
    bench.does(&later(key), agreed).await;
    bench.goes().await;
    let wanted = [
        bench.one_from_first("Changed: daily", mara),
        bench.one_from_first("Invitation: daily", mara),
    ];
    assert_eq!(bench.sent().await, wanted);
    bench.stop().await;
}

#[tokio::test]
async fn a_meeting_that_goes_to_another_account_is_called_off_by_one_and_made_by_the_other() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    let (mut bench, key, to) = between(&first, &second).await;
    let (asked, _) = moved(&mut bench, key, to).await;
    assert_eq!(
        asked,
        [],
        "both servers tell nobody, which needs no question"
    );
    bench.goes().await;
    let people = &["mara@example.org", "sam@example.org"];
    let gone = bench.one_from_first("Cancelled: review", people);
    let mut made = bench.one_from_first("Invitation: review", people);
    made.0 = bench.account(1);
    assert_eq!(bench.sent().await, [gone, made]);
    bench.stop().await;
}

#[tokio::test]
async fn an_answer_goes_to_whoever_holds_the_meeting_and_is_remembered() {
    let (_fake, mut bench, key) = with(invitation("plan", ""), "plan").await;
    bench.does(&yes(key.clone()), Agreed::default()).await;
    bench.goes().await;
    let accepted = bench.one_from_first("Accepted: plan", &["mara@example.org"]);
    assert_eq!(bench.sent().await, std::slice::from_ref(&accepted));
    let uid = || "plan@example.org".to_owned();
    let given = bench.store.meeting_replies(bench.account(0), uid()).await;
    let given = given.unwrap();
    assert_eq!(given.len(), 1);
    assert_eq!(given[0].answer, InvitationAnswer::Accepted);
    // Another answer is the later one, however soon it comes.
    let act = Act::Answer {
        key,
        reply: Reply::new(my_mail_model::Answer::Declined),
    };
    bench.does(&act, Agreed::default()).await;
    bench.goes().await;
    let declined = bench.one_from_first("Declined: plan", &["mara@example.org"]);
    assert_eq!(bench.sent().await, [accepted, declined]);
    let given = bench.store.meeting_replies(bench.account(0), uid()).await;
    let given = given.unwrap();
    assert_eq!(given[0].answer, InvitationAnswer::Declined);
    assert!(given[0].stamped_at > given[1].stamped_at);
    bench.stop().await;
}

#[tokio::test]
async fn the_writing_hub_hears_of_mails_that_were_stored_before_it_was_there() {
    let (_fake, mut bench, key) = with(meeting(), "review").await;
    bench.does(&later(key), Agreed::default()).await;
    bench.goes().await;
    let drafts = bench.store.drafts().await.unwrap();
    let ids: Vec<_> = drafts.iter().map(|draft| draft.id).collect();
    assert_eq!(ids.len(), 1);
    let mut hears = bench.writer();
    let stored = tokio::time::timeout(PATIENCE, hears.recv()).await.unwrap();
    match stored.unwrap() {
        writing::Input::Meeting(MeetingTask::Stored(stored)) => assert_eq!(stored, ids),
        _ => panic!("another task"),
    }
    bench.stop().await;
    assert!(hears.recv().await.is_none(), "it is said once");
}

// ----- On the user's word -----

#[tokio::test]
async fn nobody_knows_who_was_told_until_the_user_has_it_mailed() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let mut hears = bench.writer();
    let event = bench.is_in_doubt(&fake).await;
    let asks = |all: &[After]| !all.is_empty();
    let all = details_left(&bench).await;
    let [left] = &all[..] else { panic!("{all:?}") };
    assert_eq!((left.title.as_str(), left.guests), ("offsite", 2));
    assert!(left.is_doubtful() && left.can_mail && !left.told_nobody());
    assert_eq!(left.event, Some(event));
    assert_eq!(left.key.as_ref().map(|(_, day)| *day), Some(tuesday()));
    assert_eq!(bench.sent().await, [], "nothing goes by itself");

    bench.send(CalendarCommand::TellByMail { id: left.id });
    let queued = bench.queues(&mut hears).await;
    let changed =
        bench.one_from_first("Changed: offsite", &["mara@example.org", "sam@example.org"]);
    assert_eq!(bench.sent().await, [changed]);
    bench.after(<[_]>::is_empty).await;
    bench.view(|view| !view.rows[0].is_untold).await;

    // Undo brings the question back, with its sign.
    bench.store.take_meeting_back(queued[0]).await.unwrap();
    bench.inputs.send(Input::Mailed).unwrap();
    let again = bench.after(asks).await;
    assert_eq!(again[0].id, left.id);
    bench.view(|view| view.rows[0].is_untold).await;
    assert_eq!(bench.sent().await, []);
    bench.stop().await;
}

/// What is left as the hub reads it.
async fn details_left(bench: &Bench) -> Vec<After> {
    let wall = Wall::new(zone("Europe/Berlin"));
    let left = super::super::super::details::left_to_say(&bench.store, &wall).await;
    left.unwrap()
}

/// What was wished: from this day of December on, two hours later.
fn two_hours_later(date: u8) -> EventWish {
    let at = |hour, minute| {
        let shown = my_mail_model::LocalTime::new(day(2026, 12, date), hour, minute, 0);
        (shown.unwrap(), my_mail_model::Clock::Utc)
    };
    EventWish {
        time: Some(EventTime::Timed {
            start: at(10, 30),
            end: at(11, 0),
        }),
        ..EventWish::default()
    }
}

/// The daily series goes on two hours later from Tuesday on, and this happened to the old one meanwhile.
async fn cut_since(since: SinceCut, wish: EventWish) -> (FakeDav, Bench) {
    let (fake, mut bench, key) = with(daily(), "daily").await;
    let Key::Stored { event: old, .. } = key else {
        panic!("it is stored")
    };
    let open = bench.store.open_event(old, None).await.unwrap().unwrap();
    let calendars = bench.store.calendars().await.unwrap();
    let calendar = calendars.into_iter().find(|one| one.id == open.calendar);
    let calendar = calendar.unwrap().record.calendar.id;
    bench.does(&later(key), only(Which::ThisAndLater)).await;
    bench.goes().await;
    let database = bench.database();
    let new: i64 = database
        .query_row(
            "SELECT id FROM events WHERE kind = 1 AND id <> ?1",
            [old.raw()],
            |row| row.get(0),
        )
        .unwrap();
    let left = Afterwards {
        call: ItemCall::Event(EventCall {
            calendar,
            work: EventWork::Cut {
                seen: EventSeen {
                    id: open.event.id,
                    occurrence: Some(half_past_eight(22)),
                },
                wish: Box::new(wish),
                key: my_mail_model::NewItemKey::random(Timestamp::now()),
            },
            telling: Telling::People,
            at: Timestamp::now(),
        }),
        told: Told::Nobody,
        told_there: Told::Nobody,
        is_as_wished: true,
        since: CutSince::These(Box::new(since)),
        before: None,
        me: Vec::new(),
        me_there: Vec::new(),
        no_address: 0,
        held: None,
    };
    let notice = "INSERT INTO item_notices (account_id, event_id, what, at) SELECT id, ?1, ?2, 0 FROM accounts";
    let what = left.to_stored().unwrap();
    database
        .execute(notice, rusqlite::params![new, what])
        .unwrap();
    bench.inputs.send(Input::Mailed).unwrap();
    (fake, bench)
}

/// The meeting of the old series on this day of December.
fn half_past_eight(day: u8) -> OccurrenceKey {
    format!("202612{day}T083000Z").parse().unwrap()
}

#[tokio::test]
async fn what_is_named_after_a_cut_is_found_in_the_series_it_is_in() {
    let named = |day| my_mail_model::LostChange {
        key: half_past_eight(day),
        parts: vec![my_mail_model::CutPart::Title],
        invited: Vec::new(),
        answers: 0,
        other: Vec::new(),
    };
    let since = SinceCut {
        called_off: vec![half_past_eight(24)],
        perhaps_called_off: vec![half_past_eight(25)],
        changed: vec![named(28)],
        put_back: vec![named(21)],
        // The old series is over by then: nothing is there to be opened.
        came_back: vec![half_past_eight(31)],
        ..SinceCut::default()
    };
    let (_fake, mut bench) = cut_since(since.clone(), two_hours_later(22)).await;
    // The new series is counted out a moment later, its first meeting too.
    let first: OccurrenceKey = "20261222T103000Z".parse().unwrap();
    let is_found = |all: &[After]| {
        let after = all.first();
        let cut = after.and_then(|one| one.cut.as_ref());
        let is_counted = after.is_some_and(|one| {
            matches!(&one.key, Some((Key::Stored { occurrence, .. }, _)) if *occurrence == Some(first))
        });
        is_counted && cut.is_some_and(|cut| cut.meetings.len() == 4)
    };
    let left = bench.after(is_found).await;
    let after = &left[0];
    assert_eq!(after.since, CutSince::These(Box::new(since)));
    let cut = after.cut.as_ref().unwrap();
    let day = |date: u8| Day::new(2026, 12, date).unwrap();
    assert_eq!((cut.title.as_str(), cut.on), ("daily", Some(day(22))));
    let days: Vec<_> = cut
        .meetings
        .iter()
        .map(|one| (one.named, one.day))
        .collect();
    assert_eq!(
        days,
        [
            (half_past_eight(24), day(24)),
            (half_past_eight(25), day(25)),
            (half_past_eight(28), day(28)),
            (half_past_eight(21), day(21)),
        ]
    );
    // The hour is another one, and still it is clear which one is meant: only one was planned for each day.
    assert!(cut.meetings.iter().all(|one| one.is_certain));
    // The new series is two hours later, and the old one is as it was.
    let (
        Some((Key::Stored { event: new, .. }, first)),
        Key::Stored {
            event: old,
            occurrence,
        },
    ) = (&after.key, &cut.meetings[3].key)
    else {
        panic!("{after:?}")
    };
    assert_eq!(*first, day(22));
    assert_ne!(new, old);
    assert_eq!(*occurrence, Some(half_past_eight(21)));
    assert_eq!(
        cut.meetings[0].key,
        Key::Stored {
            event: *new,
            occurrence: Some("20261224T103000Z".parse().unwrap()),
        }
    );
    assert!(!format!("{cut:?}").contains("daily"));

    // Whoever knows who was told has not seen this yet.
    bench.send(CalendarCommand::Seen { id: after.id });
    bench.send(CalendarCommand::TellAfter);
    let still = bench.after(|_| true).await;
    assert_eq!(still, left);
    assert_eq!(bench.store.item_notices().await.unwrap().len(), 1);
    bench.send(CalendarCommand::SeenCut { id: after.id });
    bench.after(<[_]>::is_empty).await;
    assert_eq!(bench.store.item_notices().await.unwrap(), []);
    bench.stop().await;
}

/// A server leaves out what it has no use for. The user is told of what they can see, and of nothing else.
#[tokio::test]
async fn only_what_can_be_seen_to_be_otherwise_is_said() {
    let nobody_sees = vec!["X-ALT-DESC".to_owned(), "TRANSP".to_owned()];
    for (drops, title_room, wanted) in [
        (nobody_sees, usize::MAX, None),
        (Vec::new(), 10, Some(false)),
        (
            vec!["DESCRIPTION".to_owned(), "X-ALT-DESC".to_owned()],
            usize::MAX,
            Some(false),
        ),
    ] {
        let fake = FakeDav::start(Manner {
            drops: drops.clone(),
            title_room,
            ..Manner::default()
        })
        .await;
        let said = "DESCRIPTION:Bring notes\r\nX-ALT-DESC;FMTTYPE=text/html:<p>Bring notes</p>\r\n\
                    TRANSP:OPAQUE\r\nRRULE";
        fake.put("work", "it.ics", daily().replace("RRULE", said));
        let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
        bench.show(View::Day, Goal::Today);
        let key = key(&bench.has(&["daily"]).await, "daily");
        let act = Act::Change {
            key,
            wish: Box::new(EventWish {
                title: Some("daily, with the whole team".to_owned()),
                ..EventWish::default()
            }),
        };
        bench.does(&act, only(Which::OnlyThis)).await;
        bench.goes().await;
        let left = details_left(&bench).await;
        let said = left.first().map(|one| one.is_as_wished);
        assert_eq!(said, wanted, "{drops:?}");
        bench.stop().await;
    }
}

/// The meetings that are named, and whether each is found for certain.
fn certain(all: &[After]) -> Vec<(OccurrenceKey, bool)> {
    let cut = all.first().and_then(|one| one.cut.as_ref());
    let meetings = cut.map(|cut| cut.meetings.as_slice()).unwrap_or_default();
    let found = meetings.iter().map(|one| (one.named, one.is_certain));
    found.collect()
}

/// After the one that is named was cancelled, "Show what" is pressed again: whichever stands on that day now is another meeting.
#[tokio::test]
async fn a_neighbour_that_was_moved_there_is_not_the_meeting_that_was_named() {
    let since = SinceCut {
        called_off: vec![half_past_eight(24)],
        ..SinceCut::default()
    };
    let (_fake, mut bench) = cut_since(since, two_hours_later(22)).await;
    let named = half_past_eight(24);
    let left = bench.after(|all| certain(all) == [(named, true)]).await;
    let its_key = left[0].cut.as_ref().unwrap().meetings[0].key.clone();
    let Key::Stored { event, .. } = its_key else {
        panic!("it is stored")
    };
    bench.does(&delete(its_key), only(Which::OnlyThis)).await;
    bench.after(|all| certain(all).is_empty()).await;
    bench.goes().await;

    let neighbour = Key::Stored {
        event,
        occurrence: Some("20261223T103000Z".parse().unwrap()),
    };
    let at = |day| WallTime { day, minute: 690 };
    let to_the_next_day = Act::Shift {
        key: neighbour.clone(),
        by: Shift::Pulled(Pull {
            is_end: false,
            from: at(day(2026, 12, 23)),
            to: at(day(2026, 12, 24)),
            step: Step::Quarter,
        }),
    };
    let agreed = only(Which::OnlyThis);
    bench.does(&to_the_next_day, agreed).await;
    let left = bench.after(|all| certain(all) == [(named, false)]).await;
    let meeting = &left[0].cut.as_ref().unwrap().meetings[0];
    // It can still be opened: a meeting that is unlike its series has a row of its own.
    let Key::Stored { event, occurrence } = meeting.key else {
        panic!("it is stored")
    };
    let open = bench.store.open_event(event, occurrence).await.unwrap();
    assert!(open.is_some());
    let named_so = |key: &Key| matches!(key, Key::Stored { occurrence: Some(of), .. } if Some(*of) == occurrence);
    assert!(named_so(&neighbour), "{occurrence:?}");
    assert_eq!(meeting.day, day(2026, 12, 24));
    bench.stop().await;
}

/// The old series had two on that day and the new one has one: it can't be both.
#[tokio::test]
async fn one_meeting_is_not_taken_for_two_that_are_named() {
    let twice = [half_past_eight(24), "20261224T150000Z".parse().unwrap()];
    let since = SinceCut {
        called_off: twice.to_vec(),
        perhaps_called_off: vec![half_past_eight(25)],
        ..SinceCut::default()
    };
    let (_fake, mut bench) = cut_since(since, two_hours_later(22)).await;
    let wanted = [
        (twice[0], false),
        (twice[1], false),
        (half_past_eight(25), true),
    ];
    bench.after(|all| certain(all) == wanted).await;
    bench.stop().await;
}

/// The new series begins a day later than the old one had its meeting: the days don't belong together any more.
#[tokio::test]
async fn in_a_series_that_moved_to_other_days_no_meeting_is_found_by_its_day_for_certain() {
    let since = SinceCut {
        called_off: vec![half_past_eight(24)],
        ..SinceCut::default()
    };
    let (_fake, mut bench) = cut_since(since, two_hours_later(23)).await;
    let wanted = [(half_past_eight(24), false)];
    bench.after(|all| certain(all) == wanted).await;
    bench.stop().await;
}

/// The time was left as it was, so the meeting that is named has the key it had. It is cancelled already, and what else is planned for
/// that day is the other one of two.
#[tokio::test]
async fn where_the_time_was_not_changed_another_meeting_of_the_day_is_not_the_one_that_was_named() {
    let its_own: OccurrenceKey = "20261225T103000Z".parse().unwrap();
    let since = SinceCut {
        called_off: vec![half_past_eight(24), its_own],
        ..SinceCut::default()
    };
    let wish = EventWish {
        title: Some("daily".to_owned()),
        ..EventWish::default()
    };
    let (_fake, mut bench) = cut_since(since, wish).await;
    let wanted = [(half_past_eight(24), false), (its_own, true)];
    let left = bench.after(|all| certain(all) == wanted).await;
    // The day is still shown.
    let meetings = &left[0].cut.as_ref().unwrap().meetings;
    assert_eq!(meetings[0].day, day(2026, 12, 24));
    bench.stop().await;
}

#[tokio::test]
async fn what_the_user_leaves_is_not_asked_again_and_nothing_goes() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let event = bench.is_in_doubt(&fake).await;
    let id = details_left(&bench).await[0].id;
    bench.send(CalendarCommand::Seen { id });
    bench.view(|view| !view.rows[0].is_untold).await;
    assert_eq!(bench.store.item_notices().await.unwrap(), []);
    // Where nobody knows what the change was there is no notice.
    let doubt = "UPDATE events SET told_unknown = 1 WHERE id = ?1";
    bench.database().execute(doubt, [event.raw()]).unwrap();
    bench.inputs.send(Input::Mailed).unwrap();
    bench.view(|view| view.rows[0].is_untold).await;
    bench.send(CalendarCommand::LeaveUntold { event });
    bench.view(|view| !view.rows[0].is_untold).await;
    assert_eq!(bench.sent().await, []);
    bench.stop().await;
}

#[tokio::test]
async fn a_mail_that_cannot_be_queued_is_said_and_the_question_stays() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.is_in_doubt(&fake).await;
    let id = details_left(&bench).await[0].id;
    let failed = |event| match event {
        CalendarEvent::NotMailed { id } => Some(id),
        _ => None,
    };
    // Nobody is there to send it.
    bench.send(CalendarCommand::TellByMail { id });
    assert_eq!(bench.hears(failed).await, id);
    // The disk is full.
    let mut hears = bench.writer();
    bench.send(CalendarCommand::TellByMail { id });
    let (_, _, _, done) = tells(&mut hears).await;
    done.send(Err(Problem::no_account().into())).unwrap();
    assert_eq!(bench.hears(failed).await, id);
    assert_eq!(details_left(&bench).await.len(), 1);
    // One that is over is no failure.
    bench.send(CalendarCommand::Seen { id });
    bench.view(|view| !view.rows[0].is_untold).await;
    bench.send(CalendarCommand::TellByMail { id });
    let quiet = bench.settle().await;
    let is_failure = |event: &CalendarEvent| matches!(event, CalendarEvent::NotMailed { .. });
    assert!(!quiet.iter().any(is_failure), "{quiet:?}");
    bench.stop().await;
}

/// Two changes one after the other, and nobody knows of either: one mail tells what came of both.
#[tokio::test]
async fn several_questions_about_one_event_are_one() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let mut hears = bench.writer();
    let event = bench.is_in_doubt(&fake).await;
    let open = bench.store.open_event(event, None).await.unwrap().unwrap();
    let seen = EventSeen {
        id: open.event.id.clone(),
        occurrence: None,
    };
    bench.leaves(event, seen, open.kept);
    let all = details_left(&bench).await;
    assert_eq!(all.len(), 2);
    // Whichever of them it is pressed at.
    bench.send(CalendarCommand::TellByMail { id: all[1].id });
    let queued = bench.queues(&mut hears).await;
    assert_eq!(queued.len(), 1);
    assert_eq!(bench.sent().await[0].1, "Changed: offsite");
    assert_eq!(
        details_left(&bench).await,
        [] as [crate::calendar::details::After; 0]
    );
    bench.stop().await;
}

// ----- To somebody the user always encrypts to -----

const MARA: &str = "mara@example.org";
const SAM: &str = "sam@example.org";

/// The addresses of those a mail was held back from.
fn held(after: &After) -> Vec<&str> {
    let people = after.held.iter().flat_map(|held| &held.people);
    people.map(|one| one.address.as_str()).collect()
}

/// "Send anyway" on what is left to say of them.
fn send_anyway(after: &After) -> CalendarCommand {
    CalendarCommand::TellReadably {
        id: after.id,
        agreed: after.held.clone().unwrap(),
    }
}

/// The others hear of it as always. Whoever is marked gets nothing, not at the next start either, until the user says so; then it is one
/// mail, and to them alone.
#[tokio::test]
async fn whoever_is_always_encrypted_to_gets_no_mail_by_itself() {
    let (_fake, mut bench, key) = with(meeting(), "review").await;
    bench.marks.are(&[SAM]);
    bench.does(&titled(key, "offsite"), Agreed::default()).await;
    bench.goes().await;
    let to_mara = bench.one_from_first("Changed: offsite", &[MARA]);
    assert_eq!(bench.sent().await, slice(&to_mara));
    let all = bench.after(|all| !all.is_empty()).await;
    let [left] = &all[..] else { panic!("{all:?}") };
    assert_eq!((held(left), left.title.as_str()), (vec![SAM], "offsite"));
    assert!(left.held.as_ref().unwrap().is_certain && left.can_mail);
    assert!(!left.is_doubtful() && !left.told_nobody());

    bench.starts_again().await;
    bench.show(View::Day, Goal::Today);
    let again = bench.after(|all| !all.is_empty()).await;
    assert_eq!(held(&again[0]), [SAM]);
    assert_eq!(bench.sent().await, slice(&to_mara));

    let mut hears = bench.writer();
    bench.send(send_anyway(&again[0]));
    let queued = bench.queues(&mut hears).await;
    assert_eq!(queued.len(), 1);
    let to_sam = bench.one_from_first("Changed: offsite", &[SAM]);
    assert_eq!(bench.sent().await, [to_mara.clone(), to_sam]);
    bench.after(<[_]>::is_empty).await;

    // Undo brings the question back, and the mail is gone.
    bench.store.take_meeting_back(queued[0]).await.unwrap();
    bench.inputs.send(Input::Mailed).unwrap();
    let back = bench.after(|all| !all.is_empty()).await;
    assert_eq!((back[0].id, held(&back[0])), (left.id, vec![SAM]));
    assert_eq!(bench.sent().await, slice(&to_mara));

    // The user leaves it at that.
    bench.send(CalendarCommand::Seen { id: left.id });
    bench.after(<[_]>::is_empty).await;
    assert_eq!(bench.store.item_notices().await.unwrap(), []);
    assert_eq!(bench.sent().await, [to_mara]);
    bench.stop().await;
}

fn slice(one: &Sent) -> &[Sent] {
    std::slice::from_ref(one)
}

/// Not knowing it is not a no.
#[tokio::test]
async fn nobody_gets_one_while_nobody_can_say_who_is_marked() {
    let (_fake, mut bench, key) = with(meeting(), "review").await;
    bench.marks.are_unknown();
    bench.does(&titled(key, "offsite"), Agreed::default()).await;
    bench.goes().await;
    assert_eq!(bench.sent().await, []);
    let all = details_left(&bench).await;
    let [left] = &all[..] else { panic!("{all:?}") };
    assert!(!left.held.as_ref().unwrap().is_certain);
    let named = held(left);
    assert!(named.contains(&MARA) && named.contains(&SAM), "{named:?}");
    bench.stop().await;
}

/// It comes back as a question that names them; the notice stays, and the second time it says whom the user agreed to.
#[tokio::test]
async fn send_it_by_mail_asks_first_where_somebody_is_marked() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.is_in_doubt(&fake).await;
    let id = details_left(&bench).await[0].id;
    let mut hears = bench.writer();
    bench.send(CalendarCommand::TellByMail { id });
    let (_, _, agreed, done) = tells(&mut hears).await;
    assert_eq!(agreed, None);
    let sam = Marked {
        people: vec![my_mail_model::Mailbox {
            name: DisplayName::new("Sam"),
            address: my_mail_model::ClaimedAddress::new(SAM),
        }],
        is_certain: true,
    };
    done.send(Err(NotQueued::Marked(sam.clone()))).unwrap();
    let asked = bench
        .hears(|event| match event {
            CalendarEvent::TellingAsks { id, marked } => Some((id, marked)),
            CalendarEvent::NotMailed { .. } => panic!("it did not fail"),
            _ => None,
        })
        .await;
    assert_eq!(asked, (id, sam.clone()));
    assert_eq!(bench.sent().await, []);
    assert_eq!(details_left(&bench).await.len(), 1, "it is still open");

    let agreed = sam.clone();
    bench.send(CalendarCommand::TellReadably { id, agreed });
    let (letters, notices, agreed, done) = tells(&mut hears).await;
    assert_eq!((notices, agreed), (vec![id], Some(sam)));
    let to: usize = letters.iter().map(|letter| letter.mail.to.len()).sum();
    assert!(to >= 2, "everybody it is about, not only Sam");
    done.send(Ok(())).unwrap();
    bench.stop().await;
}

/// Each account tells its half, and so it is when the user has it sent.
#[tokio::test]
async fn a_move_to_another_account_is_held_back_at_both_ends() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    let (mut bench, key, to) = between(&first, &second).await;
    bench.marks.are(&[SAM]);
    moved(&mut bench, key, to).await;
    bench.goes().await;
    let both = |bench: &Bench, who: &str| {
        let gone = bench.one_from_first("Cancelled: review", &[who]);
        let mut made = bench.one_from_first("Invitation: review", &[who]);
        made.0 = bench.account(1);
        [gone, made]
    };
    let to_mara = both(&bench, MARA);
    assert_eq!(bench.sent().await, to_mara);
    let all = details_left(&bench).await;
    let [left] = &all[..] else { panic!("{all:?}") };
    assert_eq!(held(left), [SAM], "once, though two mails wait for him");
    let mut hears = bench.writer();
    bench.send(send_anyway(left));
    assert_eq!(bench.queues(&mut hears).await.len(), 2);
    let wanted: Vec<Sent> = to_mara.into_iter().chain(both(&bench, SAM)).collect();
    assert_eq!(bench.sent().await, wanted);
    bench.stop().await;
}

/// The calendar has it, and whoever holds the meeting doesn't hear of it until the user says so.
#[tokio::test]
async fn an_answer_to_somebody_marked_waits_for_the_user() {
    let (_fake, mut bench, key) = with(invitation("plan", ""), "plan").await;
    bench.marks.are(&[MARA]);
    bench.does(&yes(key), Agreed::default()).await;
    bench.goes().await;
    assert_eq!(bench.sent().await, []);
    let uid = || "plan@example.org".to_owned();
    let given = bench.store.meeting_replies(bench.account(0), uid()).await;
    assert!(given.unwrap().is_empty(), "nobody was given an answer");
    let all = details_left(&bench).await;
    let [left] = &all[..] else { panic!("{all:?}") };
    assert_eq!(held(left), [MARA]);
    let mut hears = bench.writer();
    bench.send(send_anyway(left));
    assert_eq!(bench.queues(&mut hears).await.len(), 1);
    let accepted = bench.one_from_first("Accepted: plan", &[MARA]);
    assert_eq!(bench.sent().await, [accepted]);
    let given = bench.store.meeting_replies(bench.account(0), uid()).await;
    assert_eq!(given.unwrap()[0].answer, InvitationAnswer::Accepted);
    bench.stop().await;
}

/// One notice and one mail, which says what came of both.
#[tokio::test]
async fn two_changes_that_were_held_back_are_one_question() {
    let (_fake, mut bench, key) = with(meeting(), "review").await;
    bench.marks.are(&[SAM]);
    for title in ["offsite", "retreat"] {
        bench
            .does(&titled(key.clone(), title), Agreed::default())
            .await;
        bench.goes().await;
    }
    assert_eq!(bench.store.item_notices().await.unwrap().len(), 2);
    let all = details_left(&bench).await;
    let [left] = &all[..] else { panic!("{all:?}") };
    assert_eq!((held(left), left.title.as_str()), (vec![SAM], "retreat"));
    let mut hears = bench.writer();
    bench.send(send_anyway(left));
    assert_eq!(bench.queues(&mut hears).await.len(), 1);
    let to_sam = bench.one_from_first("Changed: retreat", &[SAM]);
    assert!(bench.sent().await.contains(&to_sam));
    assert_eq!(
        details_left(&bench).await,
        [] as [crate::calendar::details::After; 0]
    );
    bench.stop().await;
}

/// Leaving it at that says nothing about whether the server told the others.
#[tokio::test]
async fn leaving_somebody_untold_answers_no_other_question() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.is_in_doubt(&fake).await;
    let notices = bench.store.item_notices().await.unwrap();
    let doubt = Afterwards::from_stored(&notices[0].what).unwrap();
    let waits = Afterwards {
        told: Told::Nobody,
        held: Some(my_mail_sync::HeldBack {
            here: vec![my_mail_model::Mailbox {
                name: DisplayName::new("Sam"),
                address: my_mail_model::ClaimedAddress::new(SAM),
            }],
            there: Vec::new(),
            is_certain: true,
        }),
        ..doubt
    };
    let notice = "INSERT INTO item_notices (account_id, event_id, what, at) SELECT account_id, event_id, ?1, 1 FROM item_notices";
    let what = waits.to_stored().unwrap();
    bench.database().execute(notice, [what]).unwrap();
    bench.inputs.send(Input::Mailed).unwrap();
    let all = bench.after(|all| all.len() == 2).await;
    let [doubt, waits] = &all[..] else {
        panic!("{all:?}")
    };
    assert!(doubt.is_doubtful() && doubt.held.is_none());
    assert!(!waits.is_doubtful());
    bench.send(CalendarCommand::Seen { id: waits.id });
    let left = bench.after(|all| all.len() == 1).await;
    assert_eq!(left[0].id, doubt.id);
    let event = doubt.event.unwrap();
    let open = bench.store.open_event(event, None).await.unwrap().unwrap();
    assert!(open.told_unknown, "its sign stays, too");
    bench.stop().await;
}

/// A meeting that is gone before anybody marked heard of it is nothing to tell them, nor is that it is gone.
#[tokio::test]
async fn what_was_made_and_deleted_again_needs_no_word_about_its_beginning() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.marks.are(&[MARA]);
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    let act = Act::Make {
        calendar: bench.store.calendars().await.unwrap()[0].id,
        draft: Box::new(my_mail_model::EventDraft {
            time: my_mail_model::EventTime::AllDay {
                first: tuesday(),
                until: tuesday().plus(1),
            },
            says: EventWish {
                title: Some("Lunch".to_owned()),
                people: Some(vec![person(MARA)]),
                ..EventWish::default()
            },
        }),
    };
    bench.does(&act, Agreed::default()).await;
    bench.goes().await;
    let made = details_left(&bench).await;
    assert_eq!((made.len(), held(&made[0])), (1, vec![MARA]));
    let view = bench
        .view(|view| view.known == Known::Current && names(view) == ["Lunch"])
        .await;
    bench.does(&delete(key(&view, "Lunch")), CANCELS).await;
    bench.goes().await;
    assert_eq!(bench.sent().await, []);
    let left = details_left(&bench).await;
    let is_made = |after: &After| matches!(&after.call, ItemCall::Event(call) if matches!(call.work, EventWork::Create { .. }));
    assert!(!left.iter().any(is_made), "{left:?}");
    bench.stop().await;
}
