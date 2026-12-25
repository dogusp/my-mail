//! The same beside Google's calendar, which has the meeting from the mail before my-mail does, and judges the mail itself.

use my_mail_compose::FailureReason;
use my_mail_google::fake::{ADDRESS, FakeGoogle, Fault};
use my_mail_model::{DraftId, Permissions};
use my_mail_store::NewMeetingOrder;

use super::*;
use crate::writing::{OrderNews, OrderState};

/// The meeting's id at Google.
const HERE: &str = "planning";

/// A meeting as Google has it, with what the user answered.
fn at_google(said: &Said, answer: &str) -> Value {
    let day = jiff::civil::Date::strptime("%Y%m%d", day(said.in_days)).unwrap();
    let is_own = said.organiser == ME;
    let mut people = vec![json!({"email": ME, "self": true, "responseStatus": answer})];
    if is_own {
        people.push(json!({"email": LENA, "responseStatus": "needsAction"}));
    } else {
        people.push(
            json!({"email": said.organiser, "organizer": true, "responseStatus": "accepted"}),
        );
    }
    json!({
        "iCalUID": "m1", "summary": "Q1 planning", "location": said.room,
        "start": {"dateTime": format!("{day}T13:00:00Z"), "timeZone": "UTC"},
        "end": {"dateTime": format!("{day}T14:00:00Z"), "timeZone": "UTC"},
        "organizer": {"email": said.organiser, "self": is_own.then_some(true)},
        "attendees": people,
    })
}

/// An account whose mail is at a mail server and whose calendar is Google's, with one message in the inbox.
struct Beside {
    bench: Bench,
    google: Arc<FakeGoogle>,
    _imap: imap_server::Fake,
    id: MessageId,
    tasks: mpsc::UnboundedReceiver<writing::Input>,
}

impl Beside {
    /// `held` is in the calendar, and has been read. `raw` makes the mail, given the number of the version Google has.
    async fn new(held: Option<&Value>, raw: impl FnOnce(u32) -> Vec<u8>, undo: UndoWindow) -> Self {
        let google = Arc::new(FakeGoogle::start().await);
        let mut version = 0;
        if let Some(held) = held {
            google.put_event(ADDRESS, HERE, held);
            version = version_of(&google);
        }
        let mut bench = Bench::new().await;
        bench
            .settings
            .send_modify(|settings| settings.undo_send = undo);
        let account = bench.account();
        let granted = Permissions::new(
            "https://www.googleapis.com/auth/calendar.events \
             https://www.googleapis.com/auth/calendar.calendarlist.readonly",
        );
        bench.store.set_permissions(account, granted).await.unwrap();
        let tokens = Tokens {
            google: Some(Arc::clone(&google)),
            ..Tokens::default()
        };
        bench.mailboxes.send_modify(|boxes| boxes[0].1 = tokens);
        let (calendar, waiting) = mpsc::unbounded_channel();
        bench.calendar = Some(calendar.clone());
        let (imap, id) = bench.at_a_server(&raw(version)).await;
        let tasks = bench.run_calendars(&calendar, waiting);
        bench.has_read_the_calendar(held.is_some()).await;
        Self {
            bench,
            google,
            _imap: imap,
            id,
            tasks,
        }
    }

    fn open(&mut self) {
        let id = self.id;
        self.bench.open(id);
    }

    async fn card(
        &mut self,
        wanted: impl Fn(&Invitation, &InvitationCalendar) -> bool,
    ) -> Invitation {
        let is_it = |card: &Invitation| {
            let calendar = card.calendar.as_ref();
            calendar.is_some_and(|calendar| wanted(card, calendar))
        };
        self.bench.card(is_it).await
    }

    fn answers(&self, answer: InvitationAnswer, propose: Option<(Timestamp, Timestamp)>) {
        self.bench.send(ReadingCommand::AnswerInvitation {
            message: self.id,
            answer,
            propose,
            comment: "See you.".to_owned(),
        });
    }

    fn event(&self) -> Value {
        self.google.event(ADDRESS, HERE).unwrap()
    }

    /// What was asked of Google that changes something.
    fn changes(&self) -> Vec<String> {
        let asked = self.google.asked().into_iter().map(|asked| asked.line);
        asked.filter(|line| !line.starts_with("GET ")).collect()
    }

    async fn orders(&self) -> usize {
        self.bench.store.meeting_orders().await.unwrap().len()
    }

    /// Waits until an answer is handed to the writing hub, to go by mail alone.
    async fn hands_over(&mut self) -> InvitationAnswer {
        let handed = async {
            loop {
                if let writing::Input::Meeting(MeetingTask::Answer { reply, .. }) =
                    self.tasks.recv().await.unwrap()
                {
                    break reply.answer;
                }
            }
        };
        let handed = tokio::time::timeout(PATIENCE, handed).await;
        handed.expect("an answer")
    }

    /// Puts the answer that goes by mail alone into the outbox, as the writing hub does.
    async fn queues(&mut self) -> DraftId {
        let handed = async {
            loop {
                if let writing::Input::Meeting(MeetingTask::Answer {
                    account,
                    reply,
                    done,
                    ..
                }) = self.tasks.recv().await.unwrap()
                {
                    break (account, reply, done);
                }
            }
        };
        let handed = tokio::time::timeout(PATIENCE, handed).await;
        let (account, reply, done) = handed.expect("an answer");
        let order = NewMeetingOrder {
            account,
            key: "by mail alone".to_owned(),
            fields: "{}".to_owned(),
            order: "the mail".to_owned(),
            reply: Some(reply),
            state: "queued".to_owned(),
            queued_at: Timestamp::now(),
        };
        let draft = self.bench.store.queue_meeting(order, None).await.unwrap();
        done.send(Ok(draft)).unwrap();
        draft
    }

    async fn takes(&self) -> usize {
        let store = &self.bench.store;
        let takes = store.meeting_takes(self.bench.account(), "m1".to_owned());
        takes.await.unwrap().len()
    }

    /// Waits until Google has this answer of the user.
    async fn has_answer(&self, answer: &str) {
        let given = async {
            while own_entry(&self.event())["responseStatus"] != answer {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let given = tokio::time::timeout(PATIENCE, given).await;
        given.expect("Google has the answer");
    }

    /// Whether no answer was handed over so far.
    fn hands_nothing_over(&mut self) -> bool {
        while let Ok(input) = self.tasks.try_recv() {
            if matches!(input, writing::Input::Meeting(MeetingTask::Answer { .. })) {
                return false;
            }
        }
        true
    }

    /// Lets everything on its way arrive; whether a card was shown meanwhile.
    async fn settle(&mut self) -> bool {
        let pause = Duration::from_millis(500);
        let mut has_card = false;
        while let Ok(Some(event)) = tokio::time::timeout(pause, self.bench.events.recv()).await {
            has_card |= matches!(event, Event::Reading(ReadingEvent::Invitation { .. }));
        }
        has_card
    }
}

fn version_of(google: &FakeGoogle) -> u32 {
    let version = google.event(ADDRESS, HERE).unwrap()["sequence"].as_u64();
    version.unwrap().try_into().unwrap()
}

/// What stands beside the user on the guest list.
fn own_entry(event: &Value) -> &Value {
    let people = event["attendees"].as_array().unwrap();
    people.iter().find(|person| person["self"] == true).unwrap()
}

/// As Priya's mail brings it, with this number.
fn sent(said: &Said, method: &str, sequence: u32) -> Vec<u8> {
    let said = Said {
        sequence,
        ..said.clone()
    };
    said.mail(method, "Priya <priya@example.com>")
}

fn moved() -> Said {
    Said {
        in_days: 5,
        ..meeting()
    }
}

#[tokio::test]
async fn the_answer_goes_through_google_and_no_mail_is_written() {
    let held = at_google(&meeting(), "needsAction");
    let raw = |version| sent(&meeting(), "REQUEST", version);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    let card = beside.card(|card, _| card.can_answer).await;
    let calendar = card.calendar.unwrap();
    assert!(calendar.takes_answer && calendar.event.is_some());
    assert!(calendar.offer.is_none() && card.can_propose);
    beside.answers(InvitationAnswer::Accepted, None);
    let is_given = |card: &Invitation| {
        card.answer == Some(InvitationAnswer::Accepted) && card.progress == AnswerProgress::None
    };
    beside.card(|card, _| is_given(card)).await;
    let event = beside.event();
    assert_eq!(own_entry(&event)["responseStatus"], "accepted");
    assert_eq!(own_entry(&event)["comment"], "See you.");
    let changes = beside.changes();
    assert!(
        matches!(&changes[..], [one] if one.starts_with("PATCH ") && one.contains("sendUpdates=all")),
        "{changes:?}"
    );
    assert_eq!(beside.orders().await, 0);
    assert!(beside.hands_nothing_over());
}

/// The organiser took it out while the user looked at it. Nobody got the answer, so the user is asked again, and what they say then goes by mail.
#[tokio::test]
async fn an_answer_to_a_meeting_that_is_gone_is_asked_for_again() {
    let held = at_google(&meeting(), "needsAction");
    let raw = |version| sent(&meeting(), "REQUEST", version);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    beside.card(|card, _| card.can_answer).await;
    beside.google.delete_event(ADDRESS, HERE);
    beside.answers(InvitationAnswer::Accepted, None);
    let card = beside
        .card(|card, calendar| {
            let is_gone = calendar.trouble == Some(CalendarTrouble::Gone);
            is_gone && card.can_answer && calendar.event.is_none()
        })
        .await;
    assert_eq!(
        (card.answer, card.progress),
        (None, AnswerProgress::None),
        "it was given to nobody"
    );
    assert_eq!((beside.orders().await, beside.takes().await), (0, 1));
    assert!(beside.hands_nothing_over());

    beside.answers(InvitationAnswer::Tentative, None);
    let draft = beside.queues().await;
    let is_mailed = |card: &Invitation| {
        let mail = card.by_mail.as_ref();
        mail.is_some_and(|mail| mail.draft == Some(draft))
    };
    let card = beside.card(|card, _| is_mailed(card)).await;
    assert_eq!(card.answer, Some(InvitationAnswer::Tentative));
    assert_eq!(card.calendar.unwrap().trouble, None);
    assert_eq!(beside.takes().await, 0);
    // The mail server doesn't take it, which the card says: "Send again" is for this very mail.
    let state = OrderState::Failed(FailureReason::Refused);
    let news = OrderNews { draft, state };
    beside.bench.inputs.send(Input::Order(news)).unwrap();
    let card = beside
        .card(|card, _| matches!(card.progress, AnswerProgress::Failed(_)))
        .await;
    assert!(is_mailed(&card));
    assert_eq!(beside.orders().await, 1);
}

/// The mail told the organiser when Google refused the answer. Google is tried again without a word to anybody.
#[tokio::test]
async fn after_a_refusal_google_is_tried_again_in_silence() {
    let held = at_google(&meeting(), "needsAction");
    let raw = |version| sent(&meeting(), "REQUEST", version);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    beside.card(|card, _| card.can_answer).await;
    beside
        .google
        .fail("PATCH", 1_000, Fault::status(403, "forbidden"));
    beside.answers(InvitationAnswer::Accepted, None);
    let card = beside
        .card(|_, calendar| calendar.trouble == Some(CalendarTrouble::NotTaken))
        .await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    assert_eq!(beside.orders().await, 1);
    let asked = beside.changes();
    assert!(
        asked.iter().all(|line| line.contains("sendUpdates=all")),
        "{asked:?}"
    );
    beside.google.mend();
    let id = beside.id;
    beside
        .bench
        .send(ReadingCommand::TryCalendarAgain { message: id });
    beside.has_answer("accepted").await;
    beside.settle().await;
    let changes = beside.changes();
    let after = &changes[asked.len()..];
    assert!(
        matches!(after, [one] if one.contains("sendUpdates=none")),
        "{after:?}"
    );
    assert_ne!(own_entry(&beside.event())["comment"], "See you.");
    assert_eq!((beside.orders().await, beside.takes().await), (1, 0));
    assert!(beside.hands_nothing_over());
}

/// One try ended without an answer, so Google may have told the organiser. When it refuses after that, no mail says it again.
#[tokio::test]
async fn an_answer_that_may_have_been_told_is_not_mailed() {
    let held = at_google(&meeting(), "needsAction");
    let raw = |version| sent(&meeting(), "REQUEST", version);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    beside.card(|card, _| card.can_answer).await;
    beside.google.fail("PATCH", 1, Fault::LostRequest);
    beside
        .google
        .fail("PATCH", 1_000, Fault::status(403, "forbidden"));
    beside.answers(InvitationAnswer::Accepted, None);
    beside
        .card(|card, _| card.progress == AnswerProgress::Unknown)
        .await;
    beside.settle().await;
    assert_eq!((beside.orders().await, beside.takes().await), (0, 1));
    assert!(beside.hands_nothing_over());
}

/// Google knows no other time: the calendar has the answer in silence, and the mail says all of it.
#[tokio::test]
async fn another_time_is_a_mail_beside_the_silent_answer() {
    let held = at_google(&meeting(), "needsAction");
    let raw = |version| sent(&meeting(), "REQUEST", version);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    beside.card(|card, _| card.can_propose).await;
    let now = Timestamp::now().unix_millis();
    let at = |hours: i64| Timestamp::from_unix_millis(now + hours * 3_600_000);
    beside.answers(InvitationAnswer::Tentative, Some((at(120), at(121))));
    beside
        .card(|card, _| {
            let mail = card.by_mail.as_ref();
            mail.is_some_and(|mail| mail.draft.is_some())
        })
        .await;
    let event = beside.event();
    assert_eq!(own_entry(&event)["responseStatus"], "tentative");
    assert_ne!(own_entry(&event)["comment"], "See you.");
    let changes = beside.changes();
    assert!(
        matches!(&changes[..], [one] if one.contains("sendUpdates=none")),
        "{changes:?}"
    );
    assert_eq!(beside.orders().await, 1);
    assert!(beside.hands_nothing_over());
}

#[tokio::test]
async fn an_answer_to_google_that_is_taken_back_was_never_there() {
    let held = at_google(&meeting(), "needsAction");
    let raw = |version| sent(&meeting(), "REQUEST", version);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Seconds30).await;
    beside.open();
    beside.card(|card, _| card.can_answer).await;
    beside.answers(InvitationAnswer::Declined, None);
    beside
        .card(|card, _| card.answer == Some(InvitationAnswer::Declined))
        .await;
    beside
        .bench
        .send(ReadingCommand::UndoAnswer { message: beside.id });
    let card = beside.card(|card, _| card.answer.is_none()).await;
    assert!(card.can_answer);
    beside.settle().await;
    assert_eq!(beside.changes(), Vec::<String>::new());
    assert_eq!(beside.orders().await, 0);
}

/// What Google left out of the calendar is not put there by my-mail either.
#[tokio::test]
async fn a_meeting_google_does_not_have_is_answered_by_mail_alone() {
    let raw = |_| sent(&meeting(), "REQUEST", 0);
    let mut beside = Beside::new(None, raw, UndoWindow::Off).await;
    beside.open();
    let card = beside.card(|card, _| card.can_answer).await;
    let calendar = card.calendar.unwrap();
    assert!(!calendar.takes_answer && !calendar.is_looking);
    assert!(calendar.event.is_none() && calendar.offer.is_none());
    beside.answers(InvitationAnswer::Accepted, None);
    assert_eq!(beside.hands_over().await, InvitationAnswer::Accepted);
    assert_eq!(beside.changes(), Vec::<String>::new());
    assert_eq!(beside.google.event_ids(ADDRESS), [] as [String; 0]);
}

/// Google puts it there a moment after the mail came, and my-mail has not read that yet.
#[tokio::test]
async fn a_meeting_google_just_put_there_is_read_before_it_is_answered() {
    let raw = |_| sent(&meeting(), "REQUEST", 101);
    let mut beside = Beside::new(None, raw, UndoWindow::Off).await;
    let held = at_google(&meeting(), "needsAction");
    beside.google.put_event(ADDRESS, HERE, &held);
    assert_eq!(version_of(&beside.google), 101);
    beside.open();
    let card = beside.card(|card, _| card.can_answer).await;
    let calendar = card.calendar.unwrap();
    assert!(calendar.takes_answer && calendar.event.is_some());
}

#[tokio::test]
async fn a_change_that_is_on_its_way_is_waited_for() {
    let held = at_google(&meeting(), "accepted");
    let raw = |version| sent(&moved(), "REQUEST", version + 1);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    let now = at_google(&moved(), "needsAction");
    beside.google.put_event(ADDRESS, HERE, &now);
    beside.open();
    let card = beside.card(|_, calendar| calendar.is_looking).await;
    assert!(!card.can_answer);
    let card = beside.card(|card, _| card.can_answer).await;
    assert!(card.instead_of.is_none() && card.answer.is_none());
    assert!(card.calendar.unwrap().takes_answer);
    assert_eq!(beside.changes(), Vec::<String>::new());
}

/// Google may not believe a mail. my-mail says what differs, and writes nothing over it.
#[tokio::test]
async fn a_change_google_does_not_take_is_shown_and_answered_by_mail() {
    let held = at_google(&meeting(), "accepted");
    let raw = |version| sent(&moved(), "REQUEST", version + 1);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    let card = beside.card(|card, _| card.can_answer).await;
    assert!(card.instead_of.is_some());
    let calendar = card.calendar.unwrap();
    assert!(!calendar.takes_answer && calendar.offer.is_none());
    let before = beside.event();
    let id = beside.id;
    beside
        .bench
        .send(ReadingCommand::TakeIntoCalendar { message: id });
    beside.answers(InvitationAnswer::Accepted, None);
    assert_eq!(beside.hands_over().await, InvitationAnswer::Accepted);
    beside.settle().await;
    assert_eq!(beside.changes(), Vec::<String>::new());
    assert_eq!(beside.event(), before);
}

#[tokio::test]
async fn an_older_mail_than_google_has_is_out_of_date() {
    let held = at_google(&meeting(), "needsAction");
    let raw = |version| sent(&moved(), "REQUEST", version - 1);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    let card = beside
        .card(|card, _| card.state == InvitationState::OutOfDate)
        .await;
    assert!(!card.can_answer);
}

#[tokio::test]
async fn a_cancelled_meeting_google_still_has_goes_when_the_user_says_so() {
    let held = at_google(&meeting(), "accepted");
    let raw = |version| sent(&meeting(), "CANCEL", version + 1);
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    beside
        .card(|card, _| card.state == InvitationState::Cancelled { in_calendar: true })
        .await;
    let id = beside.id;
    beside
        .bench
        .send(ReadingCommand::RemoveFromCalendar { message: id });
    beside.card(|_, calendar| calendar.event.is_none()).await;
    let gone = async {
        while !beside.google.event_ids(ADDRESS).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let gone = tokio::time::timeout(PATIENCE, gone).await;
    gone.expect("Google has it no more");
    let changes = beside.changes();
    assert!(
        matches!(&changes[..], [one] if one.starts_with("DELETE ") && one.contains("sendUpdates=none")),
        "{changes:?}"
    );
}

/// The answer to one day is the answer to that day, and not to the series.
#[tokio::test]
async fn one_day_of_a_series_is_answered_alone() {
    let mut held = at_google(&meeting(), "needsAction");
    held["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=5"]);
    let raw = |version| {
        let one = Said {
            in_days: 4,
            ..meeting()
        };
        let raw = String::from_utf8(sent(&one, "REQUEST", version)).unwrap();
        let of = format!("RECURRENCE-ID:{}T130000Z\r\nSUMMARY:", day(4));
        raw.replace("SUMMARY:", &of).into_bytes()
    };
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    let card = beside.card(|card, _| card.can_answer).await;
    let calendar = card.calendar.unwrap();
    assert!(calendar.takes_answer && calendar.event.unwrap().occurrence.is_some());
    beside.answers(InvitationAnswer::Declined, None);
    let is_given = |card: &Invitation| {
        card.answer == Some(InvitationAnswer::Declined) && card.progress == AnswerProgress::None
    };
    beside.card(|card, _| is_given(card)).await;
    assert_eq!(
        own_entry(&beside.event())["responseStatus"],
        "needsAction",
        "the series"
    );
    let mut days = beside.google.event_ids(ADDRESS);
    days.retain(|id| id != HERE);
    assert_eq!(days.len(), 1, "{days:?}");
    let day = beside.google.event(ADDRESS, &days[0]).unwrap();
    assert_eq!(own_entry(&day)["responseStatus"], "declined");
    assert_eq!(beside.orders().await, 0);
}

/// Google writes guests' answers down itself: the mail alone is shown.
#[tokio::test]
async fn a_guests_answer_has_no_card_beside_google() {
    let held = at_google(&own(), "accepted");
    let raw = |version| {
        let said = Said {
            sequence: version,
            guest: format!("ATTENDEE;CN=Lena;PARTSTAT=TENTATIVE:mailto:{LENA}"),
            ..own()
        };
        said.mail("REPLY", "Lena <lena@example.com>")
    };
    let mut beside = Beside::new(Some(&held), raw, UndoWindow::Off).await;
    beside.open();
    assert!(!beside.settle().await);
    assert_eq!(beside.changes(), Vec::<String>::new());
}
