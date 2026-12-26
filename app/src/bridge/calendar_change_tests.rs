//! The conversation about a change: what goes to the core, what is asked, and what is said once it is done. Now is Thursday
//! 17 December 2026, 10:00.

use my_mail_core::calendar::{
    CalendarRights, CutLosses, CutPart, CutSince, EventCall, EventDraft, EventSeen, EventTime,
    EventWish, EventWork, FilesWish, ItemCall, ItemChangeId, Key, Look, MoveCall, NewEventFile,
    NewItemKey, NotNow, Shape, Shift, SinceCut, Telling, Told, WholeLosses,
};
use my_mail_core::{ClaimedAddress, DisplayName, Mailbox};

use super::super::calendar_rows::tests::day;
use super::super::calendar_since::tests as since_tests;
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

struct Run {
    logic: ChangeLogic,
    account: AccountId,
}

const KEY: Key = Key::Draft(7);

fn id(raw: i64) -> CalendarId {
    CalendarId::from_raw(raw).expect("a calendar")
}

fn now(after: i64) -> Timestamp {
    Timestamp::from_unix_millis(NOW + after)
}

fn delete() -> Act {
    Act::Delete {
        key: KEY,
        note: String::new(),
    }
}

fn shift() -> Act {
    Act::Shift {
        key: KEY,
        by: Shift::Nudged(Vec::new()),
    }
}

fn about(doing: Doing) -> About {
    About {
        title: "Design review".to_owned(),
        calendar: Some(id(1)),
        doing,
        day: Some(day(17)),
        dropped: None,
        row: 3,
    }
}

fn agreed(which: Which) -> Agreed {
    Agreed {
        which: Some(which),
        ..Agreed::default()
    }
}

impl Run {
    fn new() -> Self {
        let work = account(AccountKind::MailServer, "alex@example.com");
        let account = work.id;
        let listed = |raw, name: &str| ListedCalendar {
            id: id(raw),
            account,
            name: name.to_owned(),
            look: Look {
                swatch: 0,
                shape: Shape::Square,
            },
            is_hidden: false,
            is_main: raw == 1,
            is_opened: false,
            colleague: None,
            is_closed: false,
            waits: false,
            is_going: false,
            offers: my_mail_core::calendar::Offers::default(),
            rights: CalendarRights::default(),
        };
        let mut run = Self {
            logic: ChangeLogic::default(),
            account,
        };
        run.logic.apply(&Event::Accounts(vec![work]), now(0));
        run.hear(CalendarEvent::Calendars(vec![
            listed(1, "Calendar"),
            listed(2, "Team"),
        ]));
        run
    }

    fn hear(&mut self, event: CalendarEvent) -> bool {
        self.logic.apply(&Event::Calendar(event), now(0))
    }

    fn effects(&mut self) -> Vec<Effect> {
        self.logic.take_effects()
    }

    /// The one act that went to the core.
    fn asked(&mut self) -> (u64, Act, Agreed) {
        let effects = self.effects();
        let mut acts = effects.iter().filter_map(|effect| match effect {
            Effect::Send(CalendarCommand::Act {
                request,
                act,
                agreed,
            }) => Some((*request, act.clone(), *agreed)),
            _ => None,
        });
        let act = acts.next().unwrap_or_else(|| panic!("no act: {effects:?}"));
        assert_eq!(acts.next(), None);
        act
    }

    fn asks(&mut self, request: u64, question: Question) {
        assert!(self.hear(CalendarEvent::Asks {
            request,
            question: Box::new(question),
            was_changed: false,
        }));
    }

    fn asks_anew(&mut self, request: u64, question: Question) {
        assert!(self.hear(CalendarEvent::Asks {
            request,
            question: Box::new(question),
            was_changed: true,
        }));
    }

    fn who_tells(&self, guests: usize) -> Question {
        Question::WhoTells {
            guests,
            account: self.account,
        }
    }

    fn is_done(&mut self, request: u64, tells: usize, for_millis: Option<i64>) {
        assert!(self.hear(CalendarEvent::Done {
            request,
            step: 40,
            undo_until: for_millis.map(now),
            tells,
            whom: Vec::new(),
        }));
    }

    fn face(&self) -> Face {
        self.logic.face(&calendar(NOW))
    }

    fn change(&self, deed: Deed, stands: Stands) -> WaitingChange {
        WaitingChange {
            id: ItemChangeId::from_raw(9).expect("a change"),
            step: 40,
            account: self.account,
            key: Some(KEY),
            title: "Site visit".to_owned(),
            deed,
            stands,
            guests: 2,
            needed_by: Vec::new(),
            told: ToldGuests::default(),
            told_before: ToldGuests::default(),
            moved: None,
        }
    }
}

fn told(effects: &[Effect]) -> Vec<(&str, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Tell(notice) | Effect::TellInTurn(notice, _) | Effect::TellBoth(notice, _) => {
                Some((notice.text.as_str(), notice.error))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_change_is_done_and_counts_down_until_undo_is_over() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    assert_eq!(run.asked(), (1, delete(), Agreed::default()));
    run.is_done(1, 2, Some(5_000));
    let count = |effects: Vec<Effect>| match effects.as_slice() {
        [
            Effect::Count {
                step,
                notice,
                starts,
                second: None,
            },
        ] => (*step, notice.text.clone(), *starts, notice.offer.clone()),
        other => panic!("{other:?}"),
    };
    let undo = Some((
        "Undo",
        Offer::Send(Command::Calendar(CalendarCommand::Undo { step: 40 })),
    ));
    assert!(run.logic.is_counting());
    assert_eq!(
        count(run.effects()),
        (
            40,
            "Cancelling “Design review”: 2 people are told in 5 s".to_owned(),
            true,
            undo.clone()
        )
    );
    // The same second says nothing new.
    run.logic.tick(now(200));
    assert_eq!(run.effects(), []);
    run.logic.tick(now(1_100));
    assert_eq!(
        count(run.effects()),
        (
            40,
            "Cancelling “Design review”: 2 people are told in 4 s".to_owned(),
            false,
            undo
        )
    );
    run.logic.tick(now(5_000));
    assert_eq!(run.effects(), [Effect::CountOver(40)]);
    assert!(!run.logic.is_counting());
}

#[test]
fn undo_takes_the_toast_away_and_a_later_change_does_too() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    run.is_done(1, 0, Some(5_000));
    run.effects();
    run.hear(CalendarEvent::Undone {
        step: 39,
        is_done: true,
    });
    assert_eq!(run.effects(), []);
    run.hear(CalendarEvent::Undone {
        step: 40,
        is_done: true,
    });
    assert_eq!(run.effects(), [Effect::CountOver(40)]);
    run.logic.act(delete(), about(Doing::Delete));
    run.is_done(2, 0, Some(5_000));
    run.effects();
    run.logic.act(delete(), about(Doing::Delete));
    run.is_done(3, 0, None);
    let effects = run.effects();
    assert!(effects.contains(&Effect::CountOver(40)));
    assert_eq!(told(&effects), [("Deleted “Design review”", false)]);
}

#[test]
fn one_change_is_talked_about_at_a_time() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    run.logic
        .act(shift(), about(Doing::Time("Friday".to_owned())));
    assert_eq!(run.asked().0, 1);
    // An answer to something else is none to this.
    assert!(!run.hear(CalendarEvent::NothingToDo { request: 2 }));
    assert!(run.hear(CalendarEvent::NothingToDo { request: 1 }));
    assert_eq!(run.asked(), (2, shift(), Agreed::default()));
    assert!(run.hear(CalendarEvent::NothingToDo { request: 2 }));
    assert_eq!(run.effects(), [Effect::PutBack]);
}

#[test]
fn a_key_that_is_held_down_deletes_once() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    run.logic.act(delete(), about(Doing::Delete));
    run.effects();
    run.is_done(1, 0, Some(5_000));
    assert!(matches!(run.effects().as_slice(), [Effect::Count { .. }]));
}

/// Beside Undo one can write to those who are told of another time, from the account the meeting is in.
#[test]
fn a_message_can_go_with_another_time() {
    let mara = Mailbox {
        name: DisplayName::new("Mara Lindqvist"),
        address: ClaimedAddress::new("mara@example.org"),
    };
    let unread = Mailbox {
        name: DisplayName::new("Somebody"),
        address: ClaimedAddress::new("nowhere"),
    };
    let time = || Doing::Time("Fri 18 December, 09:00".to_owned());
    let done = |request, for_millis: Option<i64>, whom: &[&Mailbox]| CalendarEvent::Done {
        request,
        step: 40,
        undo_until: for_millis.map(now),
        tells: 2,
        whom: whom.iter().copied().cloned().collect(),
    };
    let mut run = Run::new();
    let write = || Offer::WriteTo {
        account: run.account,
        to: vec![recipient(&mara).expect("an address")],
        subject: Subject::new("Design review"),
    };
    let wanted = Some(("Add a message", write()));
    run.logic.act(shift(), about(time()));
    run.effects();
    run.hear(done(1, Some(10_000), &[&mara, &unread]));
    let seconds = |effects: Vec<Effect>| {
        effects.into_iter().find_map(|effect| match effect {
            Effect::Count { second, .. } => Some(second),
            _ => None,
        })
    };
    assert_eq!(seconds(run.effects()), Some(wanted.clone()));
    // Nobody who can be written to, and a change of something else.
    for (request, doing, whom) in [(2, time(), &unread), (3, Doing::Change, &mara)] {
        run.logic.act(shift(), about(doing));
        run.effects();
        run.hear(done(request, Some(10_000), &[whom]));
        assert_eq!(seconds(run.effects()), Some(None));
    }
    // Without time for Undo it is the toast's one button.
    run.logic.act(shift(), about(time()));
    run.effects();
    run.hear(done(4, None, &[&mara]));
    let told = notices(run.effects());
    let last = told.last().expect("a toast");
    assert_eq!(last.text, "Telling 2 people about the new time");
    assert_eq!(last.offer, wanted);
}

#[test]
fn a_dropped_event_lands_or_goes_back() {
    let mut run = Run::new();
    let dropped = || About {
        dropped: Some("Fri 18 December, 11:00".to_owned()),
        ..about(Doing::Time("Fri 18 December, 11:00".to_owned()))
    };
    run.logic.act(shift(), dropped());
    run.effects();
    run.is_done(1, 0, None);
    assert!(run.effects().contains(&Effect::Landed));

    run.logic.act(shift(), dropped());
    run.effects();
    let question = Question::Which {
        one: true,
        later: false,
        series: Box::new(super::super::event_details_view::tests::event()),
    };
    run.asks(2, question);
    let face = run.face();
    assert_eq!((face.kind, face.dragged, face.row), ("which", true, 3));
    assert_eq!(face.title, "Move which ones to Fri 18 December, 11:00?");
    let ids: Vec<_> = face.choices.iter().map(|choice| choice.id).collect();
    assert_eq!(ids, ["one", "all", "back"]);
    run.logic.choose("back");
    assert_eq!(run.effects(), [Effect::PutBack]);
    assert_eq!(run.face(), Face::default());
}

#[test]
fn which_ones_are_meant_goes_with_the_same_change() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    run.effects();
    let which = Question::Which {
        one: true,
        later: true,
        series: Box::new(super::super::event_details_view::tests::event()),
    };
    for (request, line, meant) in [
        (1, "one", Which::OnlyThis),
        (2, "later", Which::ThisAndLater),
        (3, "all", Which::All),
    ] {
        run.asks(request, which.clone());
        assert_eq!(run.face().title, "Which ones do you want to change?");
        run.logic.choose(line);
        assert_eq!(run.asked(), (request + 1, delete(), agreed(meant)));
    }
    // What was agreed to is kept when more is asked, and "Change only this one" begins anew.
    run.asks(
        4,
        Question::LaterLose(Box::new(CutLosses {
            files: vec!["plan.pdf".to_owned()],
            ..CutLosses::default()
        })),
    );
    let face = run.face();
    assert_eq!(
        (face.size, face.act, face.other),
        ("large", "Change them", "Change only this one")
    );
    assert_eq!(face.lines.len(), 1);
    assert!(face.words[0].starts_with("This server can't do this inside one series."));
    run.logic.act_on("");
    let both = Agreed {
        losses: true,
        ..agreed(Which::All)
    };
    assert_eq!(run.asked(), (5, delete(), both));
    run.asks(5, Question::SeriesLoses(Box::default()));
    run.logic.other();
    assert_eq!(run.asked(), (6, delete(), agreed(Which::OnlyThis)));
    run.asks(6, Question::WholeSeries);
    let ids: Vec<_> = run.face().choices.iter().map(|choice| choice.id).collect();
    assert_eq!(ids, ["all"]);
}

#[test]
fn a_meeting_is_cancelled_with_a_few_words() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    run.effects();
    run.asks(
        1,
        Question::Cancel {
            guests: 1,
            with_message: true,
        },
    );
    let face = run.face();
    assert_eq!(face.title, "Cancel “Design review”?");
    assert_eq!(
        face.words,
        ["1 person is told, and it leaves their calendars."]
    );
    assert_eq!(
        (face.act, face.back, face.tone, face.focused),
        ("Cancel the meeting", "Keep it", "negative", "message")
    );
    // Its dialog fades away with its words, and another question has only its own.
    let fading = Face::default().or_fading(&face);
    assert_eq!((fading.kind, &fading.title), ("", &face.title));
    assert_eq!((&fading.words, fading.back), (&face.words, "Keep it"));
    assert_eq!(face.clone().or_fading(&Face::default()), face);
    run.logic.act_on(" We are all away. ");
    let (_, act, agreed) = run.asked();
    assert_eq!(
        act,
        Act::Delete {
            key: KEY,
            note: "We are all away.".to_owned()
        }
    );
    assert!(agreed.cancels);

    // Asked again, with what was written still there.
    run.asks(
        2,
        Question::Cancel {
            guests: 3,
            with_message: true,
        },
    );
    let face = run.face();
    assert_eq!(
        (face.message.as_str(), face.focused),
        ("We are all away.", "back")
    );
    run.logic.act_on(&face.message);
    assert_eq!(run.asked().1, act);
    run.asks(
        3,
        Question::Cancel {
            guests: 3,
            with_message: false,
        },
    );
    assert_eq!((run.face().message_label, run.face().focused), ("", "back"));
    run.logic.back();
    assert_eq!(run.effects(), []);
}

/// Somebody else wrote to the event while the user did: it is said, begins on the way back, and what was typed goes on with the answer.
#[test]
fn what_was_typed_stays_when_somebody_else_changed_the_event() {
    let wish = EventWish {
        title: Some("Late lunch".to_owned()),
        ..EventWish::default()
    };
    let change = Act::Change {
        key: KEY,
        wish: Box::new(wish),
    };
    let mut run = Run::new();
    run.logic.act(change.clone(), about(Doing::Change));
    run.effects();
    run.asks_anew(1, run.who_tells(2));
    assert_eq!(
        (run.face().notice, run.face().focused),
        (
            "This meeting was changed meanwhile, so nothing was done yet. This is how it is now.",
            "back"
        )
    );
    run.logic.set_card("nobody");
    run.logic.act_on("");
    assert_eq!(run.asked().1, change);

    let mut run = Run::new();
    run.logic.act(change, about(Doing::Change));
    run.effects();
    run.asks_anew(1, Question::WholeSeries);
    assert!(
        run.face()
            .notice
            .starts_with("This series was changed meanwhile")
    );
    assert_eq!(run.face().focused, "back");
}

/// Moving between two accounts can ask about the other one than the event's: what is kept "always" is kept for that one.
#[test]
fn the_question_names_the_account_that_it_is_about() {
    let mut run = Run::new();
    let other = account(AccountKind::MailServer, "sam@example.org");
    let asked = other.id;
    run.logic.apply(&Event::Accounts(vec![other]), now(0));
    let to = Act::Move {
        key: KEY,
        to: id(2),
    };
    run.logic.act(to, about(Doing::Change));
    run.effects();
    run.asks(
        1,
        Question::WhoTells {
            guests: 2,
            account: asked,
        },
    );
    let face = run.face();
    assert_eq!(face.remember, "Always do this for sam@example.org");
}

#[test]
fn a_server_that_says_nothing_makes_the_user_choose() {
    let mut run = Run::new();
    run.logic
        .act(shift(), about(Doing::Time("Friday".to_owned())));
    run.effects();
    run.asks(1, run.who_tells(2));
    let face = run.face();
    assert_eq!(
        (face.can_act, face.act_note, face.card, face.focused),
        (false, "Choose one first", "", "cards")
    );
    let titles: Vec<_> = face.cards.iter().map(|card| card.title).collect();
    assert_eq!(
        titles,
        [
            "Tell them by mail from my-mail",
            "Save without telling anybody"
        ]
    );
    assert_eq!(
        face.cards[0].words,
        "2 people get a mail from alex@example.com."
    );
    // Nothing is chosen silently.
    run.logic.act_on("");
    assert_eq!(run.effects(), []);
    run.logic.set_card("nonsense");
    assert!(!run.face().can_act);
    run.logic.set_card("nobody");
    run.logic.set_remembered(true);
    assert!(run.face().can_act && run.face().remembered);
    run.logic.act_on("");
    let (request, _, agreed) = run.asked();
    assert_eq!(agreed.tells, Some((TellingChoice::Nobody, true)));
    run.is_done(request, 0, None);
    assert_eq!(
        told(&run.effects()),
        [("Saved “Design review”. my-mail told nobody.", false)]
    );

    let words = |doing, cancels| {
        let cards = run.logic.ways(run.account, 1, cancels, &doing);
        (cards[0].words.clone(), cards[1].title)
    };
    assert_eq!(
        words(Doing::Change, false),
        (
            "1 person gets a mail from alex@example.com.".to_owned(),
            "Save without telling anybody"
        )
    );
    assert_eq!(
        words(Doing::Delete, true),
        (
            "1 person gets a mail that it is cancelled.".to_owned(),
            "Cancel without telling anybody"
        )
    );
    assert_eq!(
        words(
            Doing::Answer(Answer::Accepted, "Priya Raman".to_owned()),
            false
        ),
        (
            "Priya Raman gets your answer.".to_owned(),
            "Save my answer without telling anybody"
        )
    );
}

#[test]
fn an_invitation_that_is_deleted_is_declined() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    run.effects();
    run.hear(CalendarEvent::CannotBeDone {
        request: 1,
        why: Cannot::Decline,
    });
    let reply = Reply::new(Answer::Declined);
    assert_eq!(
        run.asked(),
        (2, Act::Answer { key: KEY, reply }, Agreed::default())
    );
    run.is_done(2, 1, None);
    assert_eq!(
        told(&run.effects()),
        [("Declined “Design review”. 1 person is told", false)]
    );
}

#[test]
fn what_cant_be_done_is_said_and_goes_back() {
    let mut run = Run::new();
    let to = Act::Move {
        key: KEY,
        to: id(2),
    };
    let doing = Doing::Move {
        to: "Alex · Team".to_owned(),
        series: false,
    };
    run.logic.act(to, about(doing));
    run.effects();
    run.hear(CalendarEvent::CannotBeDone {
        request: 1,
        why: Cannot::NotNow(NotNow::KeptAsItIs),
    });
    let effects = run.effects();
    assert_eq!(
        told(&effects),
        [(
            "“Design review” can't be moved: my-mail couldn't read all of it.",
            true
        )]
    );
    assert!(effects.contains(&Effect::PutBack));
}

/// Makes this one the calendar for new events, and lets that one be read or not.
fn listed(run: &mut Run, for_new: Option<i64>, sees: bool) {
    let mut calendars = run.logic.calendars.clone();
    for one in &mut calendars {
        one.offers.is_for_new = Some(one.id) == for_new.map(id);
        one.rights.see_details = sees;
    }
    run.hear(CalendarEvent::Calendars(calendars));
}

#[test]
fn what_can_only_be_read_is_copied_to_the_users_calendar() {
    let mut run = Run::new();
    listed(&mut run, Some(2), true);
    let read_only = |request| CalendarEvent::CannotBeDone {
        request,
        why: Cannot::NotNow(NotNow::ReadOnly),
    };
    run.logic.act(delete(), about(Doing::Delete));
    run.effects();
    run.hear(read_only(1));
    let said = notices(run.effects());
    let [notice] = said.as_slice() else {
        panic!("{said:?}")
    };
    assert!(notice.error && notice.text.ends_with("can only be read."));
    let title = "Design review".to_owned();
    let offer = Offer::CopyEvent {
        key: KEY,
        title: title.clone(),
    };
    assert_eq!(notice.offer, Some(("Copy to my calendar", offer)));

    run.logic.copy(KEY, title.clone());
    let (request, act, agreed) = run.asked();
    let copy = Act::Copy {
        key: KEY,
        to: id(2),
    };
    assert_eq!((act, agreed), (copy, Agreed::default()));
    run.is_done(request, 0, Some(10_000));
    let effects = run.effects();
    let to = run.logic.name_of(Some(id(2)));
    let counted = effects.iter().find_map(|effect| match effect {
        Effect::Count { notice, .. } => Some(notice),
        _ => None,
    });
    let counted = counted.expect("a toast with Undo");
    assert_eq!(counted.text, format!("Copied “Design review” to {to}"));
    assert_eq!(
        counted.offer.as_ref().map(|(words, _)| *words),
        Some("Undo")
    );
    // Nothing of it was held in the grid or written in the small panel.
    assert!(!effects.contains(&Effect::Landed) && !effects.contains(&Effect::Made(true)));

    // It can't go there either: that is said once, and not offered again.
    run.logic.copy(KEY, title.clone());
    // A double click makes one copy.
    run.logic.copy(KEY, title.clone());
    let (request, ..) = run.asked();
    run.hear(read_only(request));
    let effects = run.effects();
    assert_eq!(
        told(&effects),
        [(format!("{to} can only be read.").as_str(), true)]
    );
    assert!(notices(effects).iter().all(|notice| notice.offer.is_none()));

    assert_eq!(run.logic.queue.len(), 0);

    // It is private, and nothing is there.
    run.logic.copy(KEY, title.clone());
    let (request, ..) = run.asked();
    run.asks(request, Question::CopyNotPrivate);
    let face = run.face();
    assert_eq!(face.title, format!("Copy “Design review” to {to}?"));
    assert_eq!(face.lines[0].title, "It isn't private there");
    assert_eq!((face.act, face.focused), ("Copy anyway", "back"));
    run.logic.act_on("");
    let (request, _, agreed) = run.asked();
    assert!(agreed.losses);
    run.is_done(request, 0, Some(10_000));
    run.effects();

    // Nothing to copy it to, or nothing to be seen of it.
    for (for_new, sees) in [(None, true), (Some(2), false)] {
        listed(&mut run, for_new, sees);
        run.logic.act(delete(), about(Doing::Delete));
        let (request, ..) = run.asked();
        run.hear(read_only(request));
        assert!(
            notices(run.effects())
                .iter()
                .all(|notice| notice.offer.is_none())
        );
    }
    listed(&mut run, None, true);
    run.logic.copy(KEY, title);
    assert_eq!(run.effects(), []);
}

#[test]
fn somebody_elses_meeting_says_whose_it_is() {
    let mut run = Run::new();
    run.logic.act(shift(), about(Doing::Change));
    run.effects();
    let theirs = |request| CalendarEvent::OnlyTheirs {
        request,
        organiser: my_mail_core::Mailbox {
            name: my_mail_core::DisplayName::new("Priya Raman"),
            address: my_mail_core::ClaimedAddress::new("priya@example.org"),
        },
    };
    assert!(!run.hear(theirs(7)), "nobody asked that");
    assert_eq!(run.effects(), []);
    assert!(run.hear(theirs(1)));
    let effects = run.effects();
    assert_eq!(
        told(&effects),
        [(
            "This is Priya Raman's meeting. Only they can change its time.",
            true
        )]
    );
    assert!(effects.contains(&Effect::PutBack));
    // The next one has its turn.
    run.logic.act(delete(), about(Doing::Delete));
    assert_eq!(run.asked().0, 2);
}

#[test]
fn somebody_elses_meeting_can_be_proposed_where_it_was_dropped() {
    let mut run = Run::new();
    let dropped = About {
        dropped: Some("Fri 18 December, 14:00".to_owned()),
        ..about(Doing::Time("Fri 18 December, 14:00".to_owned()))
    };
    run.logic.act(shift(), dropped);
    run.effects();
    let can_propose = |request, organiser| CalendarEvent::CanPropose {
        request,
        now: (now(1), now(2)),
        wanted: (now(3), now(4)),
        organiser,
    };
    assert!(!run.hear(can_propose(7, None)), "nobody asked that");
    assert_eq!(run.effects(), []);
    let priya = Mailbox {
        name: DisplayName::new("Priya Raman"),
        address: ClaimedAddress::new("priya@example.org"),
    };
    assert!(run.hear(can_propose(1, Some(priya))));
    // It goes back first; the panel stands at it.
    let opens = |who: &str| {
        Effect::Propose(Box::new(OfCalendar {
            key: KEY,
            start: now(1),
            end: now(2),
            wanted: Some((now(3), now(4))),
            change: about(Doing::Propose(who.to_owned())),
            window: None,
        }))
    };
    assert_eq!(run.effects(), [Effect::PutBack, opens("Priya Raman")]);
    // The next one has its turn, and nobody has to have a name.
    run.logic.act(shift(), about(Doing::Change));
    assert_eq!(run.asked().0, 2);
    assert!(run.hear(can_propose(2, None)));
    assert_eq!(run.effects(), [Effect::PutBack, opens("")]);
}

#[test]
fn a_proposal_is_told_with_its_undo() {
    let mut run = Run::new();
    let act = Act::Answer {
        key: KEY,
        reply: Reply {
            proposes: Some((now(3), now(4))),
            ..Reply::new(Answer::Tentative)
        },
    };
    let doing = Doing::Propose("Priya Raman".to_owned());
    run.logic.act(act.clone(), about(doing));
    assert_eq!(run.asked(), (1, act, Agreed::default()));
    run.hear(CalendarEvent::Done {
        request: 1,
        step: 4,
        undo_until: Some(now(10_000)),
        tells: 1,
        whom: Vec::new(),
    });
    let effects = run.effects();
    let Some(Effect::Count {
        step: 4, notice, ..
    }) = effects
        .iter()
        .find(|effect| matches!(effect, Effect::Count { .. }))
    else {
        panic!("{effects:?}");
    };
    assert_eq!(
        notice.text,
        "Proposed a new time for “Design review”. Priya Raman is told in 10 s"
    );
    assert!(notice.offer.is_some());
    assert!(!effects.contains(&Effect::Landed), "nothing was held");
}

#[test]
fn a_proposal_that_was_refused_can_be_taken_up_again() {
    let act = Act::Answer {
        key: KEY,
        reply: Reply {
            proposes: Some((now(3), now(4))),
            ..Reply::new(Answer::Tentative)
        },
    };
    for window in [None, Some(2)] {
        let mut run = Run::new();
        let doing = Doing::Propose("Priya Raman".to_owned());
        run.logic.act_in(act.clone(), about(doing), window);
        run.effects();
        run.hear(CalendarEvent::CannotBeDone {
            request: 1,
            why: Cannot::NotOffered,
        });
        let effects = run.effects();
        assert!(effects.contains(&Effect::ProposalStays(KEY)), "{effects:?}");
        assert_eq!(
            effects.contains(&Effect::WindowStays(2)),
            window.is_some(),
            "{effects:?}"
        );
        // An answer alone has nothing to keep.
        let doing = Doing::Answer(Answer::Tentative, String::new());
        run.logic.act_in(act.clone(), about(doing), window);
        run.effects();
        run.hear(CalendarEvent::CannotBeDone {
            request: 2,
            why: Cannot::NotOffered,
        });
        assert!(!run.effects().contains(&Effect::ProposalStays(KEY)));
    }
}

/// The time doesn't come back, so there is nothing to try again.
#[test]
fn a_proposal_whose_time_passed_is_only_said() {
    let mut run = Run::new();
    let change = run.change(Deed::Answer, Stands::Failed(WhyNot::ProposalPassed));
    run.hear(CalendarEvent::Stopped(Box::new(change)));
    let effects = run.effects();
    let [Effect::TellInTurn(notice, None)] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!(
        notice.text,
        "Couldn't save “Site visit”. The time you proposed is over by now."
    );
    assert_eq!((notice.error, &notice.offer), (true, &None));
}

#[test]
fn a_move_that_makes_it_anew_is_asked_about() {
    let mut run = Run::new();
    let to = Act::Move {
        key: KEY,
        to: id(2),
    };
    run.logic.act(
        to,
        about(Doing::Move {
            to: "Team".to_owned(),
            series: true,
        }),
    );
    run.effects();
    let question = |two, only_cancelled| Question::Move {
        is_made_anew: true,
        mails: MoveMails {
            two,
            only_cancelled,
        },
        is_silent: false,
        losses: Box::default(),
    };
    run.asks(1, question(0, 0));
    let face = run.face();
    assert!(
        face.title
            .starts_with("Move the series “Design review” to ")
            && face.title.ends_with("Team?")
    );
    assert!(
        face.words[0].starts_with("This server can't move an event from one calendar to another.")
    );
    assert_eq!((face.act, face.words.len()), ("Move", 1));
    run.logic.act_on("");
    let (request, _, agreed) = run.asked();
    assert!(agreed.losses);
    run.asks(request, question(4, 0));
    assert_eq!(
        (run.face().act, run.face().lines.len()),
        ("Move and tell them", 1)
    );
    run.logic.act_on("");
    let (request, ..) = run.asked();
    run.asks(request, question(0, 1));
    assert_eq!(run.face().act, "Move and tell them");
    let lines = run.face().lines;
    assert_eq!(lines[0].title, "1 person only gets a cancellation");
    // The user wants nobody told, which was asked before.
    run.logic.act_on("");
    let (request, ..) = run.asked();
    let mut silent = question(4, 0);
    if let Question::Move { is_silent, .. } = &mut silent {
        *is_silent = true;
    }
    run.asks(request, silent);
    assert_eq!(run.face().act, "Move");
    assert_eq!(run.face().lines[0].title, "4 people aren't told");
}

#[test]
fn what_a_server_refuses_at_once_has_its_reason() {
    let said = |act: Act, doing, agreed: Agreed, why| {
        let mut run = Run::new();
        run.logic.act(act, about(doing));
        run.effects();
        let mut request = 1;
        if agreed.which.is_some() {
            let series = Box::new(super::super::event_details_view::tests::event());
            run.asks(
                1,
                Question::Which {
                    one: true,
                    later: true,
                    series,
                },
            );
            run.logic.choose("later");
            let (anew, _, now) = run.asked();
            assert_eq!(now, agreed);
            request = anew;
        }
        run.hear(CalendarEvent::CannotBeDone { request, why });
        let effects = run.effects();
        let said = told(&effects);
        let [(words, true)] = said.as_slice() else {
            panic!("{effects:?}")
        };
        (*words).to_owned()
    };
    let one = Agreed::default();
    let refused = Cannot::Refused(WhyNot::NoRoom);
    assert_eq!(
        said(shift(), Doing::Change, one, refused),
        "Couldn't save “Design review”. There is no room left for it."
    );
    assert_eq!(
        said(delete(), Doing::Delete, one, refused),
        "Couldn't cancel “Design review”. It is still in the calendar."
    );
    assert_eq!(
        said(shift(), Doing::Change, one, Cannot::NotOffered),
        "Couldn't save “Design review”. This calendar can't do that."
    );
    assert_eq!(
        said(
            shift(),
            Doing::Change,
            agreed(Which::ThisAndLater),
            Cannot::NotOffered
        ),
        "This series can't be changed from one meeting on. Change only this one, or the whole series."
    );
}

#[test]
fn an_undo_that_comes_too_late_is_answered() {
    let too_late = CalendarEvent::Undone {
        step: 40,
        is_done: false,
    };
    let words = "Too late to take that back: “Design review” is saved.";
    // The toast still counts, or its time was just over.
    for is_over in [false, true] {
        let mut run = Run::new();
        run.logic.act(shift(), about(Doing::Change));
        run.is_done(1, 0, Some(5_000));
        run.effects();
        if is_over {
            run.logic.tick(now(5_000));
            assert_eq!(run.effects(), [Effect::CountOver(40)]);
        }
        run.hear(too_late.clone());
        let effects = run.effects();
        assert_eq!(told(&effects), [(words, false)]);
        assert_eq!(effects.contains(&Effect::CountOver(40)), !is_over);
        // It is said once.
        run.hear(too_late.clone());
        assert_eq!(run.effects(), []);
    }
    // Nothing is saved where something was deleted.
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    run.is_done(1, 0, Some(5_000));
    run.effects();
    run.hear(too_late);
    let effects = run.effects();
    let words = "Too late to take that back: “Design review” is cancelled.";
    assert_eq!(told(&effects), [(words, false)]);
}

#[test]
fn a_change_that_failed_can_be_tried_again() {
    let mut run = Run::new();
    let said = |run: &mut Run, deed, why| {
        let change = run.change(deed, Stands::Failed(why));
        run.hear(CalendarEvent::Stopped(Box::new(change)));
        let effects = run.effects();
        let [Effect::TellInTurn(notice, None)] = effects.as_slice() else {
            panic!("{effects:?}")
        };
        let id = ItemChangeId::from_raw(9).expect("a change");
        let again = Offer::Send(Command::Calendar(CalendarCommand::TryAgain { id }));
        assert_eq!(notice.offer, Some(("Try again", again)));
        notice.text.clone()
    };
    assert_eq!(
        said(&mut run, Deed::Change, WhyNot::NoAnswer),
        "Couldn't save “Site visit”. This server didn't answer."
    );
    assert_eq!(
        said(&mut run, Deed::Delete, WhyNot::Refused),
        "Couldn't cancel “Site visit”. It is still in the calendar."
    );
    assert_eq!(
        said(&mut run, Deed::DeleteLater, WhyNot::Refused),
        "Couldn't cancel “Site visit”. It is still in the calendar."
    );
    // It may be gone all the same.
    assert_eq!(
        said(&mut run, Deed::DeleteLater, WhyNot::NotSeen),
        "Nobody can say whether “Site visit” was cancelled."
    );
    assert_eq!(
        said(&mut run, Deed::ChangeLater, WhyNot::NotSupported),
        "Couldn't save “Site visit”. This calendar can't keep that."
    );
}

/// A series that goes from "Calendar" to "Team", and how it stands.
fn moving(run: &Run, stands: Stands) -> WaitingChange {
    let place = |raw, name: &str| MovePlace {
        calendar: id(raw),
        account: run.account,
        name: name.to_owned(),
    };
    WaitingChange {
        moved: Some(Moving {
            events: Vec::new(),
            is_series: true,
            from: Some(place(1, "Calendar")),
            to: Some(place(2, "Team")),
            come_back: Vec::new(),
            has_begun: true,
            is_late: false,
            is_said: false,
            begins_anew: true,
        }),
        ..run.change(Deed::Move, stands)
    }
}

#[test]
fn a_move_that_stopped_says_where_the_event_is_and_begins_anew() {
    let mut run = Run::new();
    let home = run.logic.name_of(Some(id(1)));
    let show = ("Show", Offer::EventWindow(KEY));
    for (stands, words) in [
        (
            Stands::Failed(WhyNot::Refused),
            format!("Couldn't move “Site visit”. It is still in {home}."),
        ),
        (
            Stands::Asks(Asks::ChangedElsewhere),
            "“Site visit” was changed by somebody else, so it wasn't moved.".to_owned(),
        ),
    ] {
        let change = moving(&run, stands);
        run.hear(CalendarEvent::Changes(vec![change.clone()]));
        run.hear(CalendarEvent::Stopped(Box::new(change.clone())));
        let again = Offer::GoOnWith(Box::new(change.clone()));
        let notice = Notice {
            offer: Some(("Try again", again)),
            ..Notice::error(words)
        };
        assert_eq!(run.effects(), [Effect::TellBoth(notice, show.clone())]);
        // Its button asks all of it again.
        run.logic.resolve(&change, Resolve::GoOn, None);
        let (request, act, agreed) = run.asked();
        assert_eq!(
            (act, agreed),
            (Act::GoOn { id: change.id }, Agreed::default())
        );
        run.asks(
            request,
            Question::Move {
                is_made_anew: true,
                mails: MoveMails {
                    two: 2,
                    only_cancelled: 0,
                },
                is_silent: false,
                losses: Box::default(),
            },
        );
        let (face, team) = (run.face(), run.logic.name_of(Some(id(2))));
        assert_eq!(
            face.title,
            format!("Move the series “Site visit” to {team}?")
        );
        assert_eq!(face.act, "Move and tell them");
        run.logic.back();
        run.effects();
    }
    // Where it can't be shown any more there is one button.
    let change = WaitingChange {
        key: None,
        ..moving(&run, Stands::Failed(WhyNot::Refused))
    };
    run.hear(CalendarEvent::Stopped(Box::new(change)));
    let effects = run.effects();
    assert!(matches!(
        effects.as_slice(),
        [Effect::TellInTurn(
            Notice {
                offer: Some(("Try again", _)),
                ..
            },
            None
        )]
    ));
}

#[test]
fn a_move_that_would_bring_meetings_back_is_only_shown() {
    let mut run = Run::new();
    let mut change = moving(&run, Stands::Asks(Asks::WouldComeBack));
    for (count, words) in [
        (
            0,
            "“Site visit” wasn't moved: called-off meetings would come back.",
        ),
        (
            1,
            "“Site visit” wasn't moved: 1 called-off meeting would come back.",
        ),
        (
            2,
            "“Site visit” wasn't moved: 2 called-off meetings would come back.",
        ),
    ] {
        let day = my_mail_core::calendar::OccurrenceKey::Day(day(29));
        if let Some(moved) = &mut change.moved {
            moved.come_back = vec![day; count];
        }
        run.hear(CalendarEvent::Stopped(Box::new(change.clone())));
        let notice = Notice {
            offer: Some(("Show", Offer::EventWindow(KEY))),
            ..Notice::error(words.to_owned())
        };
        assert_eq!(run.effects(), [Effect::TellInTurn(notice, None)]);
    }
}

/// Nobody can say how far it came: the same move is asked for once more, by the name what it made has.
#[test]
fn a_move_nobody_can_say_the_end_of_goes_on_as_the_same_one() {
    let mut run = Run::new();
    for stands in [
        Stands::Failed(WhyNot::NoAnswer),
        Stands::Asks(Asks::WasItDone),
    ] {
        let mut change = moving(&run, stands);
        if let Some(moved) = &mut change.moved {
            moved.begins_anew = false;
        }
        run.hear(CalendarEvent::Stopped(Box::new(change.clone())));
        let words = "“Site visit” may be in both calendars. my-mail couldn't find out how far the move came.";
        assert_eq!(told(&run.effects()), [(words, true)]);
        run.logic.resolve(&change, Resolve::GoOn, None);
        let id = change.id;
        let sent = match stands {
            Stands::Failed(_) => CalendarCommand::TryAgain { id },
            _ => CalendarCommand::Decide {
                id,
                decision: Decision::GoOn,
                knows: ToldGuests::default(),
            },
        };
        assert_eq!(run.effects(), [Effect::Send(sent)]);
    }
}

#[test]
fn a_move_of_what_somebody_deleted_is_over_once_it_is_said() {
    let mut run = Run::new();
    let mut change = moving(&run, Stands::Failed(WhyNot::Gone));
    change.told.invited = true;
    run.hear(CalendarEvent::Stopped(Box::new(change.clone())));
    let words = "“Site visit” was deleted by somebody else. There was nothing to move.";
    let notice = Notice {
        error: false,
        ..Notice::error(words.to_owned())
    };
    let over = CalendarCommand::LetGo {
        id: change.id,
        knows: change.told,
        with: Vec::new(),
    };
    assert_eq!(run.effects(), [Effect::TellInTurn(notice, Some(over))]);
}

#[test]
fn a_move_that_takes_a_day_is_said_once() {
    let mut run = Run::new();
    let mut change = moving(
        &run,
        Stands::OnItsWay {
            undo_until: None,
            retry_at: None,
        },
    );
    run.hear(CalendarEvent::Changes(vec![change.clone()]));
    assert_eq!(run.effects(), []);
    if let Some(moved) = &mut change.moved {
        moved.is_late = true;
    }
    run.hear(CalendarEvent::Changes(vec![change.clone()]));
    let words =
        "“Site visit” may be in both calendars. my-mail couldn't finish moving it yet.".to_owned();
    let notice = Notice {
        offer: Some(("Show", Offer::EventWindow(KEY))),
        ..Notice::error(words)
    };
    let said = CalendarCommand::SaidLate { id: change.id };
    assert_eq!(run.effects(), [Effect::TellInTurn(notice, Some(said))]);
    run.hear(CalendarEvent::Changes(vec![change.clone()]));
    assert_eq!(run.effects(), []);

    // After a restart it is known that it was said.
    let mut run = Run::new();
    if let Some(moved) = &mut change.moved {
        moved.is_said = true;
    }
    run.hear(CalendarEvent::Changes(vec![change]));
    assert_eq!(run.effects(), []);
}

/// Nothing over the event says what mail the guests may have: the core has that asked.
#[test]
fn a_move_nobody_can_say_the_end_of_is_not_let_go_as_if_its_mails_were_known() {
    let mut run = Run::new();
    let mut change = moving(&run, Stands::Failed(WhyNot::NotSeen));
    change.told.invited = true;
    if let Some(moved) = &mut change.moved {
        moved.begins_anew = false;
    }
    run.logic.resolve(&change, Resolve::LetGo, None);
    let sent = CalendarCommand::LetGo {
        id: change.id,
        knows: ToldGuests::default(),
        with: Vec::new(),
    };
    assert_eq!(run.effects(), [Effect::Send(sent)]);
}

/// The notice over the event said what mail the guests may have, so letting the move go asks nothing.
#[test]
fn a_move_is_let_go_by_somebody_who_knows_of_the_mails() {
    let mut run = Run::new();
    let mut change = moving(&run, Stands::Failed(WhyNot::Refused));
    (change.told.invited, change.told_before.called_off) = (true, true);
    run.logic.resolve(&change, Resolve::LetGo, Some(4));
    let sent = CalendarCommand::LetGo {
        id: change.id,
        knows: ToldGuests {
            invited: true,
            called_off: true,
        },
        with: Vec::new(),
    };
    assert_eq!(run.effects(), [Effect::Send(sent)]);
    // More was handed out in the same moment.
    run.hear(CalendarEvent::MayHaveHeard(Box::new(change)));
    assert_eq!(
        run.face().title,
        "The 2 people may have got an invitation and its cancellation. This meeting still takes place."
    );
}

#[test]
fn a_move_that_came_out_otherwise_leads_to_the_event() {
    let mut run = Run::new();
    let call = ItemCall::Move(MoveCall {
        from: "calendar-1".parse().expect("an id"),
        event: "event-1".parse().expect("an id"),
        account: None,
        to: "calendar-2".parse().expect("an id"),
        key: NewItemKey::random(now(0)),
        telling: Telling::Nobody,
        called_off: None,
        at: now(0),
    });
    let moved = After {
        call,
        is_as_wished: false,
        ..files_changed(&run, 5, FilesWish::default(), Told::Nobody)
    };
    run.hear(CalendarEvent::After(vec![moved]));
    let effects = run.effects();
    let words = "“Offsite” was moved, but something is different there. Look it over.";
    assert_eq!(told(&effects), [(words, false)]);
    let open = Some(("Open", Offer::EventWindow(KEY)));
    assert_eq!(notices(effects)[0].offer, open);
}

/// A calendar itself: nothing is asked about it but whether to go on, and nothing about guests.
#[test]
fn a_calendar_that_was_not_changed_can_be_tried_again() {
    let id = ItemChangeId::from_raw(9).expect("a change");
    let go_on = CalendarCommand::Decide {
        id,
        decision: Decision::GoOn,
        knows: ToldGuests::default(),
    };
    for (deed, stands, words, again) in [
        (
            Deed::DeleteCalendar,
            Stands::Failed(WhyNot::NoAnswer),
            "Couldn't delete “Site visit”. It is still there with its events.",
            CalendarCommand::TryAgain { id },
        ),
        (
            Deed::MakeCalendar,
            Stands::Asks(Asks::WasItDone),
            "Couldn't save “Site visit”. Nobody can say whether it was saved.",
            go_on,
        ),
    ] {
        let mut run = Run::new();
        let change = run.change(deed, stands);
        run.hear(CalendarEvent::Stopped(Box::new(change)));
        let effects = run.effects();
        let [Effect::TellInTurn(notice, None)] = effects.as_slice() else {
            panic!("{effects:?}")
        };
        assert_eq!((notice.text.as_str(), notice.error), (words, true));
        let again = Offer::Send(Command::Calendar(again));
        assert_eq!(notice.offer, Some(("Try again", again)));
    }
}

#[test]
fn a_change_that_stopped_asks_what_it_has_to() {
    let mut run = Run::new();
    let id = ItemChangeId::from_raw(9).expect("a change");
    let stops = |run: &mut Run, deed, asks| {
        let change = run.change(deed, Stands::Asks(asks));
        run.hear(CalendarEvent::Stopped(Box::new(change)));
    };
    stops(&mut run, Deed::Change, Asks::WouldTell);
    assert_eq!(
        (run.face().act, run.face().focused),
        ("Save and tell them", "back")
    );
    run.logic.act_on("");
    let decide = |decision, knows| {
        Effect::Send(CalendarCommand::Decide {
            id,
            decision,
            knows,
        })
    };
    assert_eq!(
        run.effects(),
        [decide(Decision::GoOn, ToldGuests::default())]
    );
    stops(
        &mut run,
        Deed::Delete,
        Asks::WhoTells {
            server_may_tell: true,
            account: None,
        },
    );
    run.logic.set_card("mail");
    run.logic.act_on("");
    let tell = Decision::Tell {
        choice: TellingChoice::ByMail,
        always: false,
    };
    assert_eq!(run.effects(), [decide(tell, ToldGuests::default())]);
    // The guests heard of it once: it goes again only when the user knows that.
    let mut heard = run.change(Deed::Delete, Stands::Asks(Asks::WouldTell));
    heard.told_before.invited = true;
    run.hear(CalendarEvent::MayHaveHeard(Box::new(heard.clone())));
    assert_eq!(
        run.face().title,
        "The 2 people may get a second invitation."
    );
    run.logic.act_on("");
    let knows = ToldGuests {
        invited: true,
        ..ToldGuests::default()
    };
    assert_eq!(run.effects(), [decide(tell, knows)]);
    // More of them heard until that got there: it is asked again, about the same decision.
    run.hear(CalendarEvent::MayHaveHeard(Box::new(heard.clone())));
    assert_eq!(
        run.face().title,
        "The 2 people may get a second invitation."
    );
    run.logic.back();
    // Nobody decided anything now, so this is about nothing.
    run.hear(CalendarEvent::MayHaveHeard(Box::new(heard.clone())));
    assert_eq!(run.face(), Face::default());

    run.logic.resolve(&heard, Resolve::LetGo, None);
    run.effects();
    run.hear(CalendarEvent::MayHaveHeard(Box::new(heard)));
    assert_eq!(run.face().act, "Got it");
    run.logic.back();
    assert_eq!(run.effects(), []);

    stops(&mut run, Deed::Change, Asks::LosesSomething);
    assert_eq!(run.asked().1, Act::GoOn { id });
    stops(&mut run, Deed::Change, Asks::ChangedElsewhere);
    assert_eq!((run.effects(), run.face()), (Vec::new(), Face::default()));
}

#[test]
fn what_the_notice_offers_is_done() {
    let id = ItemChangeId::from_raw(9).expect("a change");
    let sent = |stands, how| {
        let mut run = Run::new();
        let change = run.change(Deed::Change, stands);
        run.logic.resolve(&change, how, None);
        (run.effects(), run.face().title)
    };
    let knows = ToldGuests::default();
    let with = Vec::new();
    let let_go = Effect::Send(CalendarCommand::LetGo { id, knows, with });
    assert_eq!(
        sent(Stands::Failed(WhyNot::Refused), Resolve::LetGo).0,
        [let_go]
    );
    let again = Effect::Send(CalendarCommand::TryAgain { id });
    assert_eq!(
        sent(Stands::Failed(WhyNot::Refused), Resolve::GoOn).0,
        [again]
    );
    let decide = Effect::Send(CalendarCommand::Decide {
        id,
        decision: Decision::GoOn,
        knows,
    });
    assert_eq!(
        sent(Stands::Asks(Asks::ChangedElsewhere), Resolve::GoOn).0,
        [decide]
    );
    let (effects, title) = sent(
        Stands::Asks(Asks::WhoTells {
            server_may_tell: false,
            account: None,
        }),
        Resolve::GoOn,
    );
    assert_eq!(
        (effects, title.as_str()),
        (Vec::new(), "Who should tell the others?")
    );
    // It can be either of two accounts: nothing is kept for always.
    let mut run = Run::new();
    let either = Stands::Asks(Asks::WhoTells {
        server_may_tell: false,
        account: None,
    });
    let change = run.change(Deed::Change, either);
    run.logic.resolve(&change, Resolve::GoOn, None);
    run.logic.set_remembered(true);
    assert_eq!(
        (run.face().remember.as_str(), run.face().remembered),
        ("", false)
    );
    // Where another account's server leaves it open, it is that one's name.
    let mut run = Run::new();
    let other = account(AccountKind::MailServer, "sam@example.org");
    let stands = Stands::Asks(Asks::WhoTells {
        server_may_tell: false,
        account: Some(other.id),
    });
    let change = run.change(Deed::Change, stands);
    run.logic.apply(&Event::Accounts(vec![other]), now(0));
    run.logic.resolve(&change, Resolve::GoOn, None);
    assert_eq!(run.face().remember, "Always do this for sam@example.org");

    let on_its_way = Stands::OnItsWay {
        undo_until: None,
        retry_at: None,
    };
    assert_eq!(sent(on_its_way, Resolve::GoOn).0, []);
}

#[test]
fn many_rows_are_unfolded() {
    let line = |days| Line {
        days: vec![(String::new(), String::new()); days],
        ..Line::default()
    };
    assert_eq!(more_rows(&line(3)), "");
    assert_eq!(more_rows(&line(14)), "Show all 14");
}

/// What is left of `work` after the answer to it was lost.
fn after(run: &Run, id: i64, work: EventWork, at: i64) -> After {
    After {
        id,
        account: run.account,
        event: None,
        call: ItemCall::Event(EventCall {
            calendar: "1".parse().expect("an id"),
            work,
            telling: Telling::People,
            at: now(at),
        }),
        told: Told::Unknown,
        told_there: Told::Nobody,
        is_as_wished: true,
        since: CutSince::Nothing,
        cut: None,
        at: now(at),
        can_mail: true,
        title: "Offsite".to_owned(),
        key: Some((KEY, day(17))),
        guests: 4,
        not_reached: 0,
        no_address: 0,
        held: None,
    }
}

fn person(name: &str, address: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

/// People the user always encrypts to.
fn marked(names: &[&str]) -> Marked {
    let people = names.iter().map(|name| {
        let first = name.split(' ').next().unwrap_or_default().to_lowercase();
        person(name, &format!("{first}@example.org"))
    });
    Marked {
        people: people.collect(),
        is_certain: true,
    }
}

/// Whoever a mail about `work` was held back from.
fn held(run: &Run, id: i64, work: EventWork, names: &[&str]) -> After {
    After {
        told: Told::Nobody,
        held: Some(marked(names)),
        ..after(run, id, work, -10)
    }
}

fn readably(id: i64, agreed: Marked) -> CalendarCommand {
    CalendarCommand::TellReadably { id, agreed }
}

fn seen() -> EventSeen {
    EventSeen {
        id: "1".parse().expect("an id"),
        occurrence: None,
    }
}

fn changed() -> EventWork {
    EventWork::Change {
        seen: seen(),
        wish: Box::default(),
        loses: Box::default(),
    }
}

fn deleted() -> EventWork {
    EventWork::Delete {
        seen: seen(),
        note: String::new(),
    }
}

/// What is sent once the user has seen the only toast.
fn sent_once_seen(effects: &[Effect]) -> Option<&CalendarCommand> {
    match effects {
        [Effect::TellInTurn(_, seen)] => seen.as_ref(),
        _ => panic!("{effects:?}"),
    }
}

fn notices(effects: Vec<Effect>) -> Vec<Notice> {
    let tells = effects.into_iter().filter_map(|effect| match effect {
        Effect::Tell(notice) | Effect::TellInTurn(notice, _) => Some(notice),
        _ => None,
    });
    tells.collect()
}

#[test]
fn nobody_knows_whether_the_others_were_told() {
    let made = EventWork::Create {
        key: NewItemKey::random(now(0)),
        draft: Box::new(EventDraft {
            time: EventTime::AllDay {
                first: day(17),
                until: day(18),
            },
            says: EventWish::default(),
        }),
    };
    let answered = EventWork::Answer {
        seen: seen(),
        reply: Reply::new(Answer::Accepted),
    };
    let answered_by_mail = EventWork::Take {
        seen: Some(seen()),
        key: NewItemKey::random(now(0)),
        came: Box::new(my_mail_model::CameByMail {
            text: String::new(),
            delegates: Vec::new(),
        }),
        from: "mara@example.org".parse().expect("an address"),
        is_checked: true,
        by: my_mail_model::TakenBy::User,
        answer: Some(Reply::new(Answer::Accepted)),
        shown: None,
    };
    for (work, words) in [
        (made, "the invitation “Offsite”"),
        (changed(), "the change to “Offsite”"),
        (deleted(), "the cancellation of “Offsite”"),
        (
            EventWork::End { seen: seen() },
            "the cancellation of “Offsite”",
        ),
        (answered, "your answer to “Offsite”"),
        (answered_by_mail, "your answer to “Offsite”"),
    ] {
        let mut run = Run::new();
        let one = after(&run, 1, work, 10);
        assert!(run.hear(CalendarEvent::After(vec![one.clone()])));
        let told = notices(run.effects());
        let [notice] = told.as_slice() else {
            panic!("{told:?}")
        };
        assert_eq!(notice.text, format!("my-mail isn't sure {words} was sent."));
        assert_eq!(notice.offer, Some(("Show", Offer::ShowEvent(KEY, day(17)))));
        assert!(!notice.error);
        // It is said once, also when Undo brought the question back.
        run.hear(CalendarEvent::After(Vec::new()));
        run.hear(CalendarEvent::After(vec![one]));
        assert_eq!(run.effects(), []);
    }
}

#[test]
fn what_was_in_doubt_before_the_start_has_its_sign_and_no_toast() {
    let mut run = Run::new();
    let before = after(&run, 1, changed(), -10);
    run.hear(CalendarEvent::After(vec![before.clone()]));
    assert_eq!(run.effects(), []);
    // One that is gone from the calendar has no sign: this is the only place it is asked in.
    let gone = After {
        id: 2,
        key: None,
        ..before.clone()
    };
    run.hear(CalendarEvent::After(vec![before, gone.clone()]));
    let told = notices(run.effects());
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].offer, Some(("Send it by mail", tell_by_mail(2))));
    // Where my-mail can't write to them it offers nothing.
    let gone = After {
        id: 3,
        can_mail: false,
        ..gone
    };
    run.hear(CalendarEvent::After(vec![gone]));
    assert_eq!(notices(run.effects())[0].offer, None);
}

#[test]
fn mails_that_could_not_be_written_are_said_once_and_done_with() {
    let mut run = Run::new();
    let one = After {
        told: Told::ByMail,
        ..after(&run, 5, changed(), -10)
    };
    run.hear(CalendarEvent::After(vec![one.clone()]));
    let effects = run.effects();
    assert_eq!(
        told(&effects),
        [("Saved “Offsite”. my-mail told nobody.", false)]
    );
    let seen = CalendarCommand::Seen { id: 5 };
    assert_eq!(sent_once_seen(&effects), Some(&seen));
    run.hear(CalendarEvent::After(vec![one.clone()]));
    assert_eq!(run.effects(), []);
    // A meeting that was called off is in no calendar any more.
    let cancelled = After {
        told: Told::ByMail,
        key: None,
        ..after(&run, 7, deleted(), -10)
    };
    run.hear(CalendarEvent::After(vec![cancelled]));
    assert_eq!(
        told(&run.effects()),
        [("Cancelled “Offsite”. my-mail told nobody.", false)]
    );
}

/// A server that keeps less than it was given is said once, and with who wasn't told in one toast.
#[test]
fn what_a_server_keeps_in_another_way_is_said() {
    const WORDS: &str =
        "“Offsite” is saved, but the server keeps something about it in another way.";
    let mut run = Run::new();
    let one = After {
        told: Told::Nobody,
        is_as_wished: false,
        ..after(&run, 6, changed(), -10)
    };
    run.hear(CalendarEvent::After(vec![one.clone()]));
    let effects = run.effects();
    let seen = CalendarCommand::Seen { id: 6 };
    assert_eq!(sent_once_seen(&effects), Some(&seen));
    let said = notices(effects);
    assert_eq!((said[0].text.as_str(), said[0].error), (WORDS, false));
    assert_eq!(
        said[0].offer,
        Some(("Show", Offer::ShowEvent(KEY, day(17))))
    );
    run.hear(CalendarEvent::After(vec![one.clone()]));
    assert_eq!(run.effects(), []);

    let untold = After {
        id: 7,
        told: Told::ByMail,
        ..one.clone()
    };
    run.hear(CalendarEvent::After(vec![untold.clone()]));
    let effects = run.effects();
    let both = format!("Saved “Offsite”. my-mail told nobody. {WORDS}");
    assert_eq!(told(&effects), [(both.as_str(), false)]);
    run.hear(CalendarEvent::After(vec![untold]));
    assert_eq!(run.effects(), []);

    // Whether the others know comes first, as that is a question. Once it is answered, this is said too.
    let doubted = After {
        id: 8,
        told: Told::Unknown,
        at: now(10),
        key: None,
        ..one
    };
    run.hear(CalendarEvent::After(vec![doubted.clone()]));
    let effects = run.effects();
    assert_eq!(sent_once_seen(&effects), None);
    assert!(told(&effects)[0].0.starts_with("my-mail isn't sure"));
    let answered = After {
        told: Told::Nobody,
        ..doubted
    };
    run.hear(CalendarEvent::After(vec![answered]));
    let said = notices(run.effects());
    assert_eq!((said[0].text.as_str(), &said[0].offer), (WORDS, &None));
}

/// A change of the files of an event that did not come out as wished.
fn files_changed(run: &Run, id: i64, wish: FilesWish, told: Told) -> After {
    let work = EventWork::Change {
        seen: seen(),
        wish: Box::new(EventWish {
            files: Some(wish),
            ..EventWish::default()
        }),
        loses: Box::default(),
    };
    After {
        told,
        is_as_wished: false,
        ..after(run, id, work, -10)
    }
}

#[test]
fn files_that_are_not_as_wished_are_said_once_with_the_way_to_the_event() {
    let mut run = Run::new();
    let by_server = || Told::ByServer {
        not_reached: Vec::new(),
    };
    let taken_out = || FilesWish {
        remove: vec!["1".parse().expect("an id")],
        ..FilesWish::default()
    };
    let added = || FilesWish {
        add: vec![NewEventFile {
            copy: "copy-1".to_owned(),
            name: "Plan.pdf".to_owned(),
            size: 7,
            sha256: [0; 32],
        }],
        ..FilesWish::default()
    };
    let words = "Saved “Offsite”, but its files may not be as you wanted.";
    // One stayed; or it came, and the guests don't know of it.
    for (id, wish, whom) in [
        (1, taken_out(), by_server()),
        (2, taken_out(), Told::Nobody),
        (3, added(), Told::Nobody),
    ] {
        let one = files_changed(&run, id, wish, whom);
        run.hear(CalendarEvent::After(vec![one.clone()]));
        let effects = run.effects();
        assert_eq!(told(&effects), [(words, false)], "{id}");
        let seen = CalendarCommand::Seen { id };
        assert_eq!(sent_once_seen(&effects), Some(&seen));
        let show = Some(("Show", Offer::ShowEvent(KEY, day(17))));
        assert_eq!(notices(effects)[0].offer, show);
        run.hear(CalendarEvent::After(vec![one]));
        assert_eq!(run.effects(), []);
    }
    // They are there and everybody was told, or there is nobody: something else about the event is not as wished.
    let alone = After {
        guests: 0,
        ..files_changed(&run, 5, added(), Told::Nobody)
    };
    let quiet = vec![files_changed(&run, 4, added(), by_server()), alone];
    run.hear(CalendarEvent::After(quiet));
    let other = "“Offsite” is saved, but the server keeps something about it in another way.";
    assert_eq!(told(&run.effects()), [(other, false), (other, false)]);
    // In one toast with whom nobody could tell. It is gone from the calendar meanwhile.
    let both = After {
        no_address: 1,
        key: None,
        ..files_changed(&run, 6, taken_out(), by_server())
    };
    run.hear(CalendarEvent::After(vec![both]));
    let effects = run.effects();
    let words = format!("1 person has no mail address and wasn't told. {words}");
    assert_eq!(told(&effects), [(words.as_str(), false)]);
    assert_eq!(notices(effects)[0].offer, None);
}

#[test]
fn a_new_event_that_stayed_without_its_files_says_so() {
    let mut run = Run::new();
    let file = NewEventFile {
        copy: "copy-1".to_owned(),
        name: "Plan.pdf".to_owned(),
        size: 7,
        sha256: [0; 32],
    };
    let made = |files: Vec<NewEventFile>| EventWork::Create {
        key: NewItemKey::random(now(0)),
        draft: Box::new(EventDraft {
            time: EventTime::AllDay {
                first: day(17),
                until: day(18),
            },
            says: EventWish {
                files: Some(FilesWish {
                    add: files,
                    ..FilesWish::default()
                }),
                ..EventWish::default()
            },
        }),
    };
    let unsure = "my-mail isn't sure the invitation “Offsite” was sent.";
    let files = "Saved “Offsite”, but its files may not be as you wanted.";
    let other = "“Offsite” is saved, but the server keeps something about it in another way.";
    let everybody = Told::ByServer {
        not_reached: Vec::new(),
    };
    for (id, adds, whom, is_as_wished, words) in [
        (1, true, Told::Unknown, false, format!("{unsure} {files}")),
        (2, true, Told::Unknown, true, unsure.to_owned()),
        (3, false, Told::Unknown, false, unsure.to_owned()),
        (4, true, Told::Nobody, false, files.to_owned()),
        (5, true, everybody, false, other.to_owned()),
    ] {
        let work = made(if adds { vec![file.clone()] } else { Vec::new() });
        let one = After {
            told: whom,
            is_as_wished,
            ..after(&run, id, work, 10)
        };
        run.hear(CalendarEvent::After(vec![one]));
        let notices = notices(run.effects());
        let said: Vec<&str> = notices.iter().map(|notice| notice.text.as_str()).collect();
        assert_eq!(said, [words.as_str()], "{id}");
        let show = Some(("Show", Offer::ShowEvent(KEY, day(17))));
        assert!(notices.iter().all(|notice| notice.offer == show), "{id}");
    }
}

#[test]
fn whom_nobody_could_tell_is_said_once_and_done_with() {
    let mut run = Run::new();
    for (id, not_reached, no_address, words) in [
        (1, 0, 1, "1 person has no mail address and wasn't told."),
        (2, 0, 2, "2 people have no mail address and weren't told."),
        (3, 1, 0, "1 person couldn't be told of “Offsite”."),
        (4, 2, 0, "2 people couldn't be told of “Offsite”."),
        (
            5,
            2,
            1,
            "2 people couldn't be told of “Offsite”. 1 person has no mail address and wasn't told.",
        ),
    ] {
        let one = After {
            told: Told::Nobody,
            not_reached,
            no_address,
            ..after(&run, id, changed(), -10)
        };
        run.hear(CalendarEvent::After(vec![one.clone()]));
        let effects = run.effects();
        assert_eq!(told(&effects), [(words, false)]);
        let seen = CalendarCommand::Seen { id };
        assert_eq!(sent_once_seen(&effects), Some(&seen));
        run.hear(CalendarEvent::After(vec![one]));
        assert_eq!(run.effects(), []);
    }
    // Where it went nobody knows it, and the question stays: it is one toast, and it is not done with.
    let both = After {
        no_address: 1,
        ..after(&run, 6, changed(), 10)
    };
    run.hear(CalendarEvent::After(vec![both]));
    let effects = run.effects();
    assert_eq!(sent_once_seen(&effects), None);
    assert_eq!(
        told(&effects),
        [(
            "my-mail isn't sure the change to “Offsite” was sent. 1 person has no mail address and wasn't told.",
            false
        )]
    );
}

/// Several are left at one start: each is a toast in turn with its own end, and none is done with by itself.
#[test]
fn several_that_are_left_are_each_said_in_turn() {
    let mut run = Run::new();
    let left = |id| After {
        told: Told::ByMail,
        ..after(&run, id, changed(), -10)
    };
    let all = vec![left(1), left(2)];
    run.hear(CalendarEvent::After(all));
    let effects = run.effects();
    let seen: Vec<_> = effects
        .iter()
        .map(|effect| match effect {
            Effect::TellInTurn(_, Some(CalendarCommand::Seen { id })) => *id,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(seen, [1, 2]);
}

#[test]
fn a_mail_that_could_not_be_queued_can_be_tried_again() {
    let mut run = Run::new();
    let one = after(&run, 5, changed(), -10);
    run.hear(CalendarEvent::After(vec![one]));
    assert!(run.hear(CalendarEvent::NotMailed { id: 5 }));
    let told = notices(run.effects());
    assert_eq!(
        told[0].text, "Couldn't write the mail about “Offsite”.",
        "the server may have told them"
    );
    assert_eq!(told[0].offer, Some(("Try again", tell_by_mail(5))));
    assert!(told[0].error);

    // The user has said yes to a mail that isn't encrypted: that is what is tried again.
    run.logic.mail(readably(5, marked(&["Sam"])), Some(WINDOW));
    run.effects();
    run.hear(CalendarEvent::NotMailed { id: 5 });
    let again = Offer::Send(Command::Calendar(readably(5, marked(&["Sam"]))));
    assert_eq!(notices(run.effects())[0].offer, Some(("Try again", again)));

    // The same where the toast named them.
    let mut run = Run::new();
    let one = held(&run, 6, changed(), &["Sam"]);
    run.hear(CalendarEvent::After(vec![one]));
    run.effects();
    run.hear(CalendarEvent::NotMailed { id: 6 });
    let again = Offer::Send(Command::Calendar(readably(6, marked(&["Sam"]))));
    assert_eq!(notices(run.effects())[0].offer, Some(("Try again", again)));
}

#[test]
fn a_mail_that_would_go_readable_needs_a_yes_of_its_own() {
    for (people, is_certain, words) in [
        (
            &["Mateo Silva"][..],
            true,
            "You always encrypt to Mateo Silva, but mails about meetings can't be encrypted.",
        ),
        (
            &["Mateo Silva", "Lena Fischer"],
            true,
            "You always encrypt to Mateo Silva and Lena Fischer, but mails about meetings can't be encrypted.",
        ),
        (
            &["Mateo Silva", "Lena Fischer", "Paul Novak", "Priya Raman"],
            true,
            "You always encrypt to Mateo Silva, Lena Fischer and 2 more, but mails about meetings can't be encrypted.",
        ),
        (
            &["Mateo Silva"],
            false,
            "my-mail can't find out whether you always encrypt to Mateo Silva, and mails about meetings can't be encrypted.",
        ),
    ] {
        let mut run = Run::new();
        let whom = Marked {
            is_certain,
            ..marked(people)
        };
        run.logic
            .mail(CalendarCommand::TellByMail { id: 5 }, Some(WINDOW));
        assert_eq!(
            run.effects(),
            [Effect::Send(CalendarCommand::TellByMail { id: 5 })]
        );
        let asks = CalendarEvent::TellingAsks {
            id: 5,
            marked: whom.clone(),
        };
        run.hear(asks.clone());
        let face = run.face();
        assert_eq!((face.kind, face.owner.as_str()), ("dialog", "event-2"));
        assert_eq!(face.title, "Send this without encryption?");
        assert_eq!(face.words, [words]);
        assert_eq!((face.act, face.back), ("Send anyway", "Don't send"));
        assert_eq!(face.focused, "back", "Enter sends nothing");
        // Asked again meanwhile, it is one question.
        run.hear(asks.clone());
        run.logic.back();
        assert_eq!((run.face(), run.effects()), (Face::default(), Vec::new()));

        run.hear(asks);
        run.logic.act_on("");
        assert_eq!(run.effects(), [Effect::Send(readably(5, whom))]);
        assert_eq!(run.face(), Face::default());
    }
}

#[test]
fn a_question_about_a_mail_goes_with_its_window_and_with_its_notice() {
    let asks = || CalendarEvent::TellingAsks {
        id: 5,
        marked: marked(&["Sam"]),
    };
    let mut run = Run::new();
    run.logic
        .mail(CalendarCommand::TellByMail { id: 5 }, Some(WINDOW));
    run.hear(asks());
    run.effects();
    run.logic.window_closed(WINDOW);
    assert_eq!((run.face(), run.effects()), (Face::default(), Vec::new()));

    // The window closed before the answer came: the calendar asks.
    run.logic
        .mail(CalendarCommand::TellByMail { id: 5 }, Some(WINDOW));
    run.logic.window_closed(WINDOW);
    run.hear(asks());
    assert_eq!((run.face().owner.as_str(), run.face().kind), ("", "dialog"));
    run.logic.back();

    // While it waits behind another question, what it is about can be over.
    for is_there in [true, false] {
        let mut run = Run::new();
        let one = after(&run, 5, changed(), -10);
        run.logic.act(delete(), about(Doing::Delete));
        let (request, ..) = run.asked();
        run.asks(request, cancel(2));
        run.hear(asks());
        let left = is_there.then_some(one);
        run.hear(CalendarEvent::After(left.into_iter().collect()));
        run.logic.back();
        let is_asked = run.face().title == "Send this without encryption?";
        assert_eq!(is_asked, is_there);
    }
}

#[test]
fn whoever_a_mail_was_held_back_from_is_named_with_a_way_to_send_it() {
    let made = EventWork::Create {
        key: NewItemKey::random(now(0)),
        draft: Box::new(EventDraft {
            time: EventTime::AllDay {
                first: day(17),
                until: day(18),
            },
            says: EventWish::default(),
        }),
    };
    let answered = EventWork::Answer {
        seen: seen(),
        reply: Reply::new(Answer::Accepted),
    };
    let one = &["Mateo Silva"][..];
    let two = &["Mateo Silva", "Lena Fischer"][..];
    for (work, people, told) in [
        (made, one, "Mateo Silva wasn't told of “Offsite”."),
        (changed(), one, "Mateo Silva wasn't told of “Offsite”."),
        (
            changed(),
            two,
            "Mateo Silva and Lena Fischer weren't told of “Offsite”.",
        ),
        (
            deleted(),
            one,
            "Mateo Silva wasn't told that “Offsite” is cancelled.",
        ),
        (
            answered,
            one,
            "Mateo Silva wasn't told of your answer to “Offsite”.",
        ),
    ] {
        let mut run = Run::new();
        // One from before the start is said too: it has no sign in the calendar.
        let left = held(&run, 4, work, people);
        run.hear(CalendarEvent::After(vec![left.clone()]));
        let why = "You always encrypt to them, and mails about meetings can't be encrypted.";
        let offer = Offer::Send(Command::Calendar(readably(4, marked(people))));
        assert_eq!(
            run.effects(),
            [Effect::TellInTurn(
                Notice {
                    text: format!("{told} {why}"),
                    offer: Some(("Send anyway", offer)),
                    error: false,
                    undoable: false,
                },
                None
            )],
            "and it stays until the user has decided"
        );
        run.hear(CalendarEvent::After(vec![left.clone()]));
        assert_eq!(run.effects(), [], "once");

        // Nobody could say who is marked.
        let unsure = After {
            id: 8,
            held: Some(Marked {
                is_certain: false,
                ..marked(people)
            }),
            ..left
        };
        run.hear(CalendarEvent::After(vec![unsure]));
        let why = "my-mail can't find out whether you always encrypt to them, and mails about meetings can't be encrypted.";
        assert_eq!(notices(run.effects())[0].text, format!("{told} {why}"));
    }
}

/// Each is said in turn, beside what else is left, and none is done with by being seen.
#[test]
fn those_mails_were_held_back_from_are_named_for_each_event() {
    let mut run = Run::new();
    let without = After {
        told: Told::Nobody,
        no_address: 1,
        ..after(&run, 3, changed(), -10)
    };
    let left = vec![
        held(&run, 1, changed(), &["Sam"]),
        without,
        held(&run, 2, changed(), &["Mara"]),
    ];
    run.hear(CalendarEvent::After(left));
    let effects = run.effects();
    let said: Vec<_> = effects
        .iter()
        .map(|effect| match effect {
            Effect::TellInTurn(notice, seen) => (notice.text.as_str(), seen.clone()),
            other => panic!("{other:?}"),
        })
        .collect();
    let why = "You always encrypt to them, and mails about meetings can't be encrypted.";
    let (sam, mara) = (
        format!("Sam wasn't told of “Offsite”. {why}"),
        format!("Mara wasn't told of “Offsite”. {why}"),
    );
    let wanted = [
        (sam.as_str(), None),
        (
            "1 person has no mail address and wasn't told.",
            Some(CalendarCommand::Seen { id: 3 }),
        ),
        (mara.as_str(), None),
    ];
    assert_eq!(said, wanted);
}

/// Something came to it after the user had answered: what is asked now has another number, and nobody agrees to it by a second `Enter`.
#[test]
fn a_question_that_comes_again_shows_the_new_number_and_begins_at_the_way_back() {
    let lost = |count: usize| {
        let files = vec!["plan.pdf".to_owned(); count];
        CutLosses {
            files,
            ..CutLosses::default()
        }
    };
    let cancel = |guests| Question::Cancel {
        guests,
        with_message: true,
    };
    let later = |count| Question::LaterLose(Box::new(lost(count)));
    let whole = |count| {
        Question::SeriesLoses(Box::new(WholeLosses {
            called_off: vec![my_mail_core::calendar::OccurrenceKey::Day(day(29)); count],
            ..WholeLosses::default()
        }))
    };
    let moved = |two| Question::Move {
        is_made_anew: true,
        mails: MoveMails {
            two,
            only_cancelled: 0,
        },
        is_silent: false,
        losses: Box::default(),
    };
    let second = |guests| Question::SecondMail {
        told: ToldGuests {
            invited: true,
            ..ToldGuests::default()
        },
        guests,
    };
    let account = Run::new().account;
    let who = |guests| Question::WhoTells { guests, account };
    for (first, again, number) in [
        (cancel(2), cancel(3), "3 people"),
        (later(1), later(2), "2 files"),
        (whole(1), whole(2), "2 called-off"),
        (moved(4), moved(5), "5 people"),
        (second(2), second(3), "3 people"),
        (who(2), who(3), "3 people"),
    ] {
        let mut run = Run::new();
        let to = Act::Move {
            key: KEY,
            to: id(2),
        };
        run.logic.act(to, about(Doing::Change));
        run.effects();
        run.asks(1, first);
        assert_ne!(run.face().focused, "back");
        run.logic.set_card("mail");
        run.logic.act_on("");
        run.effects();
        run.asks(2, again);
        let face = run.face();
        assert_eq!(face.focused, "back", "{}", face.title);
        assert!(format!("{face:?}").contains(number), "{face:?}");
        // Going back leaves everything as it was.
        run.logic.back();
        let mut effects = run.effects();
        effects.retain(|effect| !matches!(effect, Effect::Checking(_)));
        assert_eq!(effects, [Effect::PutBack]);
    }
}

impl Run {
    /// The forms that went to the core, each with its number.
    fn sent_forms(&mut self) -> Vec<(FormId, u64, Agreed)> {
        let effects = self.effects();
        let sent = effects.into_iter().filter_map(|effect| match effect {
            Effect::Send(CalendarCommand::Form {
                form,
                act: FormAct::Send { request, agreed },
            }) => Some((form, request, agreed)),
            _ => None,
        });
        sent.collect()
    }
}

#[test]
fn a_form_is_asked_about_in_its_own_window() {
    let mut run = Run::new();
    run.logic.send_form(5, about(Doing::Change));
    run.logic.send_form(5, about(Doing::Change));
    assert_eq!(run.sent_forms(), [(5, 1, Agreed::default())], "once");
    run.asks(
        1,
        Question::Cancel {
            guests: 2,
            with_message: true,
        },
    );
    assert_eq!(run.face().owner, "5");
    run.logic.act_on("");
    let again = run.sent_forms();
    assert_eq!((again[0].0, again[0].1, again[0].2.cancels), (5, 2, true));
    run.is_done(2, 2, Some(5_000));
    assert!(run.logic.is_counting());
    // The calendar's own are asked there.
    run.logic.act(delete(), about(Doing::Delete));
    run.effects();
    run.asks(
        3,
        Question::Cancel {
            guests: 2,
            with_message: true,
        },
    );
    assert_eq!(run.face().owner, "");
}

/// A form stays open when its event goes to another calendar, and is asked about in its window.
#[test]
fn a_move_from_a_form_is_asked_in_its_window_and_leaves_it_open() {
    let mut run = Run::new();
    let act = || Act::Move {
        key: KEY,
        to: id(2),
    };
    let doing = || Doing::Move {
        to: "Work · Team".to_owned(),
        series: false,
    };
    run.logic.act_of_form(5, act(), about(doing()));
    // Once at a time.
    run.logic.act_of_form(5, act(), about(doing()));
    assert_eq!(run.asked(), (1, act(), Agreed::default()));
    let question = run.who_tells(2);
    run.asks(1, question);
    assert_eq!(run.face().owner, "5");
    run.logic.back();
    let effects = run.effects();
    assert!(effects.contains(&Effect::FormStays(5, None)), "{effects:?}");
    assert!(!effects.contains(&Effect::PutBack));

    run.logic.act_of_form(5, act(), about(doing()));
    run.effects();
    run.is_done(2, 0, Some(5_000));
    let effects = run.effects();
    assert!(effects.contains(&Effect::FormStays(5, None)), "{effects:?}");
    assert!(!effects.contains(&Effect::Landed));

    // Closed while it is asked: nothing is moved.
    run.logic.act_of_form(5, act(), about(doing()));
    run.effects();
    let question = run.who_tells(2);
    run.asks(3, question);
    run.hear(CalendarEvent::FormEnded {
        form: 5,
        end: FormEnd::Unchanged,
    });
    assert_eq!(run.face().owner, "");
    let is_sent = |effect: &Effect| matches!(effect, Effect::Send(CalendarCommand::Act { .. }));
    assert!(!run.effects().iter().any(is_sent));
}

/// The form is closed while it is still looked into what comes along: the core moves the event all the same.
#[test]
fn a_move_from_a_form_that_is_closed_keeps_its_undo_and_its_questions() {
    for asks in [false, true] {
        let mut run = Run::new();
        let act = Act::Move {
            key: KEY,
            to: id(2),
        };
        let doing = Doing::Move {
            to: "Work · Team".to_owned(),
            series: false,
        };
        run.logic.act_of_form(5, act, about(doing));
        let effects = run.effects();
        assert!(effects.contains(&Effect::Checking(true)), "{effects:?}");
        run.hear(CalendarEvent::FormEnded {
            form: 5,
            end: FormEnd::Unchanged,
        });
        let is_sent = |effect: &Effect| matches!(effect, Effect::Send(_));
        assert!(!run.effects().iter().any(is_sent), "it is asked for once");
        if asks {
            let question = run.who_tells(2);
            run.asks(1, question);
            let face = run.face();
            assert_ne!(face.kind, "");
            assert_eq!(face.owner, "", "it is asked in the calendar");
            continue;
        }
        run.is_done(1, 0, Some(5_000));
        let effects = run.effects();
        assert!(run.logic.is_counting());
        let undo = |effect: &Effect| {
            matches!(effect, Effect::Count { notice, .. }
                if notice.offer.as_ref().is_some_and(|(words, _)| *words == "Undo"))
        };
        assert!(effects.iter().any(undo), "{effects:?}");
    }
}

#[test]
fn a_form_goes_on_when_nothing_came_of_it() {
    let mut run = Run::new();
    run.logic.send_form(5, about(Doing::Change));
    run.effects();
    let question = run.who_tells(2);
    run.asks(1, question);
    run.logic.back();
    assert_eq!(run.effects(), [Effect::FormStays(5, None)]);

    let why = Cannot::Unfinished(my_mail_core::calendar::FormProblem::NoCalendar);
    run.logic.send_form(5, about(Doing::Change));
    run.effects();
    run.hear(CalendarEvent::CannotBeDone { request: 2, why });
    let effects = run.effects();
    assert_eq!(
        effects,
        [Effect::FormStays(5, Some(why))],
        "its window says it, no toast"
    );
    // Any other reason is told as with every change.
    run.logic.send_form(5, about(Doing::Change));
    run.effects();
    run.hear(CalendarEvent::CannotBeDone {
        request: 3,
        why: Cannot::Gone,
    });
    let effects = run.effects();
    assert_eq!(told(&effects).len(), 1, "{effects:?}");
    assert!(effects.contains(&Effect::FormStays(5, None)));
}

#[test]
fn nothing_is_asked_about_a_form_that_is_gone() {
    let mut run = Run::new();
    run.logic.send_form(5, about(Doing::Change));
    run.effects();
    let question = run.who_tells(2);
    run.asks(1, question);
    assert_eq!(run.face().owner, "5");
    // What was wished meanwhile has its turn then.
    run.logic.act(delete(), about(Doing::Delete));
    assert_eq!(run.effects(), []);
    run.hear(CalendarEvent::FormEnded {
        form: 5,
        end: FormEnd::Discarded,
    });
    assert_eq!(run.face(), Face::default());
    assert_eq!(run.asked().1, delete());

    // Of one that is sent the answer is still to come.
    let mut run = Run::new();
    run.logic.send_form(5, about(Doing::Change));
    run.effects();
    run.hear(CalendarEvent::FormEnded {
        form: 5,
        end: FormEnd::Sent { step: 40 },
    });
    run.is_done(1, 0, Some(5_000));
    assert!(run.logic.is_counting());
}

// ----- In an event's own window -----

const WINDOW: u64 = 2;

#[test]
fn what_is_asked_for_in_a_window_is_asked_about_there() {
    let mut run = Run::new();
    let shown = About {
        row: -1,
        ..about(Doing::Delete)
    };
    run.logic.act_in(delete(), shown, Some(WINDOW));
    let (request, ..) = run.asked();
    assert_eq!(run.face().owner, "", "nothing is asked yet");
    let cancel = || Question::Cancel {
        guests: 2,
        with_message: false,
    };
    run.asks(request, cancel());
    let face = run.face();
    assert_eq!((face.owner.as_str(), face.kind), ("event-2", "dialog"));
    run.logic.act_on("");
    let (request, ..) = run.asked();
    // It is asked again, still there.
    run.asks_anew(request, cancel());
    assert_eq!(run.face().owner, "event-2");
    run.logic.back();
    assert_eq!(run.effects(), [Effect::WindowStays(WINDOW)]);
    assert_eq!(run.face().owner, "");
    // The calendar's own is asked about in the calendar.
    run.logic.act(delete(), about(Doing::Delete));
    let (request, ..) = run.asked();
    run.asks(request, cancel());
    assert_eq!((run.face().owner.as_str(), run.face().row), ("", 3));
}

/// Something may be held in the calendar while an event is moved from its window.
#[test]
fn a_move_from_a_window_moves_nothing_in_the_grid() {
    let act = Act::Move {
        key: KEY,
        to: id(2),
    };
    let doing = Doing::Move {
        to: "Work · Team".to_owned(),
        series: false,
    };
    let mut run = Run::new();
    run.logic
        .act_in(act.clone(), about(doing.clone()), Some(WINDOW));
    let (request, ..) = run.asked();
    run.is_done(request, 0, None);
    let effects = run.effects();
    assert!(!effects.contains(&Effect::Landed), "{effects:?}");
    run.logic.act_in(act, about(doing), Some(WINDOW));
    let (request, ..) = run.asked();
    run.hear(CalendarEvent::CannotBeDone {
        request,
        why: Cannot::NotRead,
    });
    let effects = run.effects();
    assert!(!effects.contains(&Effect::PutBack), "{effects:?}");
    assert!(effects.contains(&Effect::WindowStays(WINDOW)));
    assert_eq!(told(&effects).len(), 1);
}

#[test]
fn a_question_whose_window_closes_changes_nothing() {
    let mut run = Run::new();
    run.logic
        .act_in(delete(), about(Doing::Delete), Some(WINDOW));
    let (first, ..) = run.asked();
    run.logic
        .act_in(shift(), about(Doing::Change), Some(WINDOW));
    run.asks(first, run.who_tells(2));
    run.logic.window_closed(WINDOW + 1);
    assert_eq!(run.face().owner, "event-2", "another window's");
    assert_eq!(run.effects(), []);
    run.logic.window_closed(WINDOW);
    assert_eq!(run.face(), Face::default());
    // What waited behind it goes on, and is asked about in the calendar.
    let (second, act, _) = run.asked();
    assert_eq!(act, shift());
    run.asks(second, run.who_tells(2));
    assert_eq!((run.face().owner.as_str(), run.face().kind), ("", "dialog"));
}

#[test]
fn a_change_that_stopped_is_decided_in_the_window_it_was_asked_in() {
    let who = Stands::Asks(Asks::WhoTells {
        server_may_tell: true,
        account: None,
    });
    let mut run = Run::new();
    let change = run.change(Deed::Change, who);
    run.logic.resolve(&change, Resolve::GoOn, Some(WINDOW));
    assert_eq!(run.face().owner, "event-2");
    run.logic.set_card("mail");
    run.logic.act_on("");
    assert_eq!(run.effects().len(), 1);
    // That the guests may have heard of it is asked in the same window.
    run.hear(CalendarEvent::MayHaveHeard(Box::new(change.clone())));
    assert_eq!(run.face().owner, "event-2");
    run.logic.window_closed(WINDOW);
    assert_eq!((run.face(), run.effects()), (Face::default(), Vec::new()));

    run.logic.resolve(&change, Resolve::LetGo, Some(WINDOW));
    run.effects();
    run.logic.window_closed(WINDOW);
    run.hear(CalendarEvent::MayHaveHeard(Box::new(change.clone())));
    let face = run.face();
    assert_eq!((face.owner.as_str(), face.act), ("", "Got it"));

    // What it comes to is asked first, and that is asked there too.
    let mut run = Run::new();
    let change = run.change(Deed::Change, Stands::Asks(Asks::LosesSomething));
    run.logic.resolve(&change, Resolve::GoOn, Some(WINDOW));
    let (request, ..) = run.asked();
    run.asks(request, Question::WholeSeries);
    assert_eq!(run.face().owner, "event-2");
    // What the core stops by itself belongs to no window.
    let mut run = Run::new();
    let change = run.change(Deed::Change, who);
    run.hear(CalendarEvent::Stopped(Box::new(change)));
    assert_eq!((run.face().owner.as_str(), run.face().kind), ("", "dialog"));
}

/// Whatever the logic takes in is handed to it, also what is not an answer to a question.
#[test]
fn every_event_it_takes_in_is_handed_to_it() {
    let run = Run::new();
    let change = || Box::new(run.change(Deed::Change, Stands::Asks(Asks::ChangedElsewhere)));
    let wanted = [
        CalendarEvent::Calendars(Vec::new()),
        CalendarEvent::Done {
            request: 1,
            step: 1,
            undo_until: Some(now(1)),
            tells: 0,
            whom: Vec::new(),
        },
        CalendarEvent::Asks {
            request: 1,
            question: Box::new(cancel(1)),
            was_changed: false,
        },
        CalendarEvent::CannotBeDone {
            request: 1,
            why: Cannot::Gone,
        },
        CalendarEvent::OnlyTheirs {
            request: 1,
            organiser: my_mail_core::Mailbox {
                name: my_mail_core::DisplayName::new("Priya Raman"),
                address: my_mail_core::ClaimedAddress::new("priya@example.org"),
            },
        },
        CalendarEvent::CanPropose {
            request: 1,
            now: (now(1), now(2)),
            wanted: (now(3), now(4)),
            organiser: None,
        },
        CalendarEvent::NothingToDo { request: 1 },
        CalendarEvent::FormEnded {
            form: 5,
            end: FormEnd::Discarded,
        },
        CalendarEvent::Undone {
            step: 1,
            is_done: true,
        },
        CalendarEvent::Changes(Vec::new()),
        CalendarEvent::After(Vec::new()),
        CalendarEvent::NotMailed { id: 1 },
        CalendarEvent::TellingAsks {
            id: 1,
            marked: marked(&["Sam"]),
        },
        CalendarEvent::Stopped(change()),
        CalendarEvent::MayHaveHeard(change()),
        CalendarEvent::MoreGoes(change()),
        CalendarEvent::TooLate { id: change().id },
        CalendarEvent::NotWritten { id: change().id },
    ];
    for event in wanted {
        let event = Event::Calendar(event);
        assert!(ChangeLogic::wants(&event), "{event:?}");
    }
    assert!(ChangeLogic::wants(&Event::Accounts(Vec::new())));
    for event in [
        CalendarEvent::Missed(Vec::new()),
        CalendarEvent::Recents(Vec::new()),
    ] {
        let event = Event::Calendar(event);
        assert!(!ChangeLogic::wants(&event), "{event:?}");
        // What isn't handed on is not taken in here either, so that a test can't see more than the user does.
        assert!(!ChangeLogic::default().apply(&event, now(0)));
    }
}

/// What the user decided about a change that stopped didn't hold.
#[test]
fn a_decision_that_didnt_hold_is_said() {
    let mut run = Run::new();
    let change = run.change(Deed::Change, Stands::Failed(WhyNot::Refused));
    let (id, title) = (change.id, "“Site visit”");
    run.hear(CalendarEvent::Changes(vec![change.clone()]));
    run.effects();

    for (how, words) in [
        (
            Resolve::LetGo,
            format!("Too late to take that back: {title} isn't waiting for you any more."),
        ),
        (
            Resolve::GoOn,
            format!("{title} isn't waiting for you any more, so nothing was done."),
        ),
    ] {
        run.logic.resolve(&change, how, None);
        run.effects();
        assert!(run.hear(CalendarEvent::TooLate { id }));
        assert_eq!(told(&run.effects()), [(words.as_str(), false)]);
        // It is over: nothing is left to be asked about it.
        run.hear(CalendarEvent::MayHaveHeard(Box::new(change.clone())));
        assert_eq!(run.face(), Face::default());
    }

    // Couldn't be written: the button does the same once more, as often as it takes.
    for how in [Resolve::LetGo, Resolve::GoOn] {
        run.logic.resolve(&change, how, None);
        let effects = run.effects();
        let [Effect::Send(command)] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        for _ in 0..2 {
            assert!(run.hear(CalendarEvent::NotWritten { id }));
            let expected = Effect::Tell(Notice {
                offer: Some(("Try again", Offer::Send(Command::Calendar(command.clone())))),
                ..Notice::error(format!("Couldn't save {title}."))
            });
            assert_eq!(run.effects(), [expected]);
        }
    }

    // Decided somewhere else, in the list of calendars: nobody here knows what, so nothing is offered.
    let mut run = Run::new();
    run.hear(CalendarEvent::NotWritten { id });
    let nothing = Notice::error("Couldn't save that change.".to_owned());
    assert_eq!(run.effects(), [Effect::Tell(nothing)]);
    run.hear(CalendarEvent::TooLate { id });
    assert_eq!(
        told(&run.effects()),
        [(
            "That change isn't waiting for you any more, so nothing was done.",
            false
        )]
    );
}

/// The numbers of the changes that were made after the one that stopped.
fn later(others: i64) -> Vec<ItemChangeId> {
    let numbers = (10..10 + others).map(ItemChangeId::from_raw);
    numbers.map(|id| id.expect("a change")).collect()
}

/// An event that couldn't be made, which so many later changes need.
fn needed_by(run: &Run, others: i64) -> WaitingChange {
    WaitingChange {
        needed_by: later(others),
        ..run.change(Deed::Make, Stands::Failed(WhyNot::Refused))
    }
}

/// Others that need a change go with it, which is said before anything is done.
#[test]
fn a_change_that_others_need_is_not_let_go_unasked() {
    let mut run = Run::new();
    let id = ItemChangeId::from_raw(9).expect("a change");
    let let_go = |others| {
        [Effect::Send(CalendarCommand::LetGo {
            id,
            knows: ToldGuests::default(),
            with: later(others),
        })]
    };
    let one = needed_by(&run, 1);
    run.hear(CalendarEvent::Changes(vec![one.clone()]));
    run.logic.resolve(&one, Resolve::LetGo, None);
    assert_eq!(run.effects(), []);
    let face = run.face();
    assert_eq!(
        (face.kind, face.size, face.owner.as_str()),
        ("dialog", "small", "")
    );
    assert_eq!(face.title, "Discard “Site visit”?");
    assert_eq!(
        face.words,
        ["1 later change to it goes too, as it needs this one."]
    );
    // A second press of the same key throws nothing away.
    assert_eq!(
        (face.act, face.tone, face.focused, face.back),
        ("Discard both", "negative", "back", "Go back")
    );
    run.logic.back();
    assert_eq!((run.effects(), run.face()), (Vec::new(), Face::default()));

    // One more came while the question was open, in the event's own window.
    run.logic.resolve(&one, Resolve::LetGo, Some(WINDOW));
    assert_eq!(run.face().owner, "event-2");
    let two = needed_by(&run, 2);
    run.hear(CalendarEvent::Changes(vec![two.clone()]));
    assert_eq!(run.face().act, "Discard them all");
    run.logic.act_on("");
    assert_eq!(run.effects(), let_go(2));
    // The guests may have heard of it: that is asked as ever.
    run.hear(CalendarEvent::MayHaveHeard(Box::new(two.clone())));
    assert_eq!(run.face().act, "Got it");
    run.logic.back();

    // It is settled, or its window closes, while it is asked.
    run.logic.resolve(&two, Resolve::LetGo, None);
    run.hear(CalendarEvent::Changes(Vec::new()));
    assert_eq!(run.face(), Face::default());
    run.logic.resolve(&two, Resolve::LetGo, Some(WINDOW));
    run.logic.window_closed(WINDOW);
    assert_eq!((run.effects(), run.face()), (Vec::new(), Face::default()));

    // With none it is done at once.
    run.logic.resolve(&needed_by(&run, 0), Resolve::LetGo, None);
    assert_eq!(run.effects(), let_go(0));
}

/// "This one and all later ones" is the whole series by now, and somebody changed the later part since: that goes only with a yes.
#[test]
fn what_cannot_come_along_into_the_whole_series_is_asked_about() {
    let mut run = Run::new();
    let change = run.change(Deed::Change, Stands::Asks(Asks::WholeSeries));
    let go_on = Act::GoOn { id: change.id };
    run.logic.resolve(&change, Resolve::GoOn, Some(WINDOW));
    let (request, act, _) = run.asked();
    assert_eq!(act, go_on);
    run.asks(request, Question::WholeSeries);
    run.logic.choose("all");
    let (request, _, now) = run.asked();
    assert_eq!(now, agreed(Which::All));
    run.asks(request, Question::GoesWith { others: 1 });
    let face = run.face();
    assert_eq!(
        (face.kind, face.size, face.owner.as_str(), face.notice),
        ("dialog", "small", "event-2", "")
    );
    assert_eq!(face.title, "Change the whole series?");
    assert_eq!(
        face.words,
        ["1 later change can't come along, as it was made to this one and all later ones."]
    );
    // A second press of the same key throws nothing away.
    assert_eq!(
        (face.act, face.tone, face.focused, face.back),
        ("Go on", "negative", "back", "Go back")
    );
    run.logic.act_on("");
    let all = Agreed {
        goes_with: true,
        ..agreed(Which::All)
    };
    let (request, act, now) = run.asked();
    assert_eq!((act, now), (go_on, all));

    // One more came meanwhile: it is asked again, and the way back changes nothing. The window stays.
    run.asks(request, Question::GoesWith { others: 2 });
    let face = run.face();
    assert!(
        face.words[0].starts_with("2 later changes can't"),
        "{face:?}"
    );
    assert_eq!(face.focused, "back");
    run.logic.back();
    assert_eq!(
        (run.effects(), run.face()),
        (vec![Effect::WindowStays(WINDOW)], Face::default())
    );
}

/// While "Got it" is open another change is made that needs this one. It was named nowhere, so it doesn't go either.
#[test]
fn what_came_while_the_guests_were_spoken_of_is_asked_about() {
    let mut run = Run::new();
    let mut one = needed_by(&run, 1);
    one.told.invited = true;
    let let_go = |knows, others| {
        [Effect::Send(CalendarCommand::LetGo {
            id: one.id,
            knows,
            with: later(others),
        })]
    };
    let nothing = ToldGuests::default();
    run.hear(CalendarEvent::Changes(vec![one.clone()]));
    run.logic.resolve(&one, Resolve::LetGo, Some(WINDOW));
    run.logic.act_on("");
    assert_eq!(run.effects(), let_go(nothing, 1));
    run.hear(CalendarEvent::MayHaveHeard(Box::new(one.clone())));
    let two = WaitingChange {
        guests: 3,
        needed_by: later(2),
        ..one.clone()
    };
    run.hear(CalendarEvent::Changes(vec![two.clone()]));
    let face = run.face();
    assert_eq!(face.act, "Got it");
    assert!(face.title.starts_with("The 3 people may"), "{face:?}");
    run.logic.act_on("");
    // Still only the one that was named.
    assert_eq!(run.effects(), let_go(one.told, 1));

    // The core did nothing, and says how it is now: the question comes again, in the same window.
    assert!(run.hear(CalendarEvent::MoreGoes(Box::new(two.clone()))));
    assert_eq!(run.effects(), []);
    let face = run.face();
    assert_eq!((face.owner.as_str(), face.focused), ("event-2", "back"));
    assert_eq!(
        face.words,
        ["2 later changes to it go too, as they need this one."]
    );
    // What was said of the guests is not said again.
    run.logic.act_on("");
    assert_eq!(run.effects(), let_go(one.told, 2));

    // It is settled while "Got it" is open: nothing is left to be said.
    run.hear(CalendarEvent::MayHaveHeard(Box::new(two)));
    assert_eq!(run.face().act, "Got it");
    run.hear(CalendarEvent::Changes(Vec::new()));
    assert_eq!((run.effects(), run.face()), (Vec::new(), Face::default()));
}

/// It couldn't be written, and until "Try again" one more came: the button does what it did before, and the core asks.
#[test]
fn what_came_before_it_was_tried_again_is_asked_about() {
    let mut run = Run::new();
    let one = needed_by(&run, 1);
    run.hear(CalendarEvent::Changes(vec![one.clone()]));
    run.logic.resolve(&one, Resolve::LetGo, None);
    run.logic.act_on("");
    run.effects();
    let two = needed_by(&run, 2);
    run.hear(CalendarEvent::NotWritten { id: one.id });
    run.hear(CalendarEvent::Changes(vec![two.clone()]));
    let effects = run.effects();
    let [Effect::Tell(notice)] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let same = CalendarCommand::LetGo {
        id: one.id,
        knows: ToldGuests::default(),
        with: later(1),
    };
    let again = Offer::Send(Command::Calendar(same));
    assert_eq!(notice.offer, Some(("Try again", again)));
    run.hear(CalendarEvent::MoreGoes(Box::new(two)));
    assert_eq!(run.face().act, "Discard them all");
    run.logic.act_on("");
    let effects = run.effects();
    let [Effect::Send(CalendarCommand::LetGo { with, .. })] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!(with, &later(2));
}

/// Let go in the list of calendars, where nothing went with it then.
#[test]
fn what_goes_with_a_calendar_that_was_let_go_elsewhere_is_asked_too() {
    let mut run = Run::new();
    let change = needed_by(&run, 1);
    run.hear(CalendarEvent::Changes(vec![change.clone()]));
    assert!(run.hear(CalendarEvent::MoreGoes(Box::new(change))));
    let face = run.face();
    assert_eq!((face.owner.as_str(), face.act), ("", "Discard both"));
}

/// The status bar says it from the wish until the answer, and again while what was answered is looked into.
#[test]
fn what_comes_along_with_a_move_is_being_checked() {
    let checks = |run: &mut Run| {
        let effects = run.effects();
        let mut all = effects.iter().filter_map(|effect| match effect {
            Effect::Checking(checks) => Some(*checks),
            _ => None,
        });
        let first = all.next();
        assert_eq!(all.next(), None);
        first
    };
    let to = || Act::Move {
        key: KEY,
        to: id(2),
    };
    let anew = || Question::Move {
        is_made_anew: true,
        mails: MoveMails {
            two: 0,
            only_cancelled: 0,
        },
        is_silent: false,
        losses: Box::default(),
    };
    // One that stopped is looked into anew, and no other change that goes on.
    let mut run = Run::new();
    let stopped = moving(&run, Stands::Failed(WhyNot::Refused));
    run.logic.resolve(&stopped, Resolve::GoOn, None);
    assert_eq!(checks(&mut run), Some(true));
    let mut run = Run::new();
    let go_on = Act::GoOn { id: stopped.id };
    run.logic.act(go_on, about(Doing::Change));
    assert_eq!(checks(&mut run), None);

    let mut run = Run::new();
    run.logic.act(shift(), about(Doing::Change));
    assert_eq!(checks(&mut run), None, "nothing else is looked into");
    // It waits for its turn.
    run.logic.act(to(), about(Doing::Change));
    assert_eq!(checks(&mut run), None);
    run.is_done(1, 0, None);
    assert_eq!(checks(&mut run), Some(true));
    run.asks(2, anew());
    assert_eq!(checks(&mut run), Some(false));
    // What was agreed to is only stored.
    run.logic.act_on("");
    assert_eq!(checks(&mut run), None);
    run.is_done(3, 0, None);
    assert_eq!(checks(&mut run), None);

    // The server moves it as it is: nothing is asked.
    run.logic.act(to(), about(Doing::Change));
    assert_eq!(checks(&mut run), Some(true));
    run.is_done(4, 0, None);
    assert_eq!(checks(&mut run), Some(false));
    run.logic.act(to(), about(Doing::Change));
    assert_eq!(checks(&mut run), Some(true));
    run.hear(CalendarEvent::CannotBeDone {
        request: 5,
        why: Cannot::Offline,
    });
    assert_eq!(checks(&mut run), Some(false));

    // Its question waits behind another one: it is the user's turn all the same.
    run.logic.act(to(), about(Doing::Change));
    assert_eq!(checks(&mut run), Some(true));
    let change = run.change(Deed::Change, Stands::Asks(Asks::WouldTell));
    run.hear(CalendarEvent::Stopped(Box::new(change)));
    assert_eq!(checks(&mut run), None);
    run.asks(6, anew());
    assert_eq!(checks(&mut run), Some(false));
}

/// "Design review" was cut, and somebody called two meetings off in the same moment.
fn cut(run: &Run, since: SinceCut) -> After {
    After {
        account: run.account,
        ..since_tests::after(4, since_tests::these(since))
    }
}

fn called_off() -> SinceCut {
    SinceCut {
        called_off: vec![since_tests::on(22), since_tests::on(29)],
        ..SinceCut::default()
    }
}

#[test]
fn what_happened_while_a_series_was_cut_is_shown_and_read() {
    let seen = || Effect::Send(CalendarCommand::SeenCut { id: 4 });
    let mut run = Run::new();
    let one = cut(&run, called_off());
    run.hear(CalendarEvent::After(vec![one.clone()]));
    // It has a bar in the calendar, and no toast.
    assert_eq!((run.effects(), run.face()), (Vec::new(), Face::default()));
    run.logic.show_since(5);
    assert_eq!(run.face(), Face::default());
    run.logic.show_since(4);
    let face = run.face();
    assert_eq!(face.title, "Changed while the series was split");
    assert_eq!((face.act, face.back), ("Show the new series", "Got it"));
    run.logic.act_on("");
    let shown = Effect::Show(Some(since_tests::meeting_of(2, 15)), day(15));
    assert_eq!(run.effects(), [shown, seen()]);
    run.logic.show_since(4);
    run.logic.back();
    assert_eq!((run.effects(), run.face().kind), (vec![seen()], ""));

    // A day leads to its meeting, and the bar stays.
    run.logic.show_since(4);
    for (line, day) in [(0, 2), (1, 0), (-1, 0), (0, -1)] {
        run.logic.open_day(line, day);
        assert_eq!(run.effects(), []);
    }
    assert_eq!(run.face().kind, "dialog");
    run.logic.open_day(0, 1);
    let shown = Effect::Show(Some(since_tests::meeting_of(2, 29)), day(29));
    assert_eq!((run.effects(), run.face().kind), (vec![shown], ""));
    run.logic.open_day(0, 1);
    assert_eq!(run.effects(), [], "nothing is open");

    // One of them can't be found any more while the dialog is open: its day is shown.
    run.logic.show_since(4);
    let serial = run.logic.serial;
    let mut less = one.clone();
    let named = less.cut.as_mut().expect("it was cut");
    named.meetings.remove(1);
    run.hear(CalendarEvent::After(vec![less]));
    assert_eq!(run.logic.serial, serial, "it is the same question");
    assert_eq!(run.face().lines[0].act, "");
    run.logic.open_day(0, 1);
    assert_eq!(run.effects(), [Effect::Show(None, day(29))]);
    // It was read elsewhere.
    run.logic.show_since(4);
    run.hear(CalendarEvent::After(Vec::new()));
    assert_eq!((run.effects(), run.face()), (Vec::new(), Face::default()));
}

/// Each is asked about with its day, one after the other, and only that one meeting is meant.
#[test]
fn the_meetings_that_were_called_off_can_be_cancelled_there() {
    let mut run = Run::new();
    let one = cut(&run, called_off());
    run.hear(CalendarEvent::After(vec![one]));
    run.logic.show_since(4);
    for line in [-1, 1] {
        run.logic.act_line(line);
        assert_eq!(run.effects(), []);
    }
    run.logic.act_line(0);
    let cancel = |date| Act::Delete {
        key: since_tests::meeting_of(2, date),
        note: String::new(),
    };
    let (first, act, now) = run.asked();
    assert_eq!((act, now), (cancel(22), agreed(Which::OnlyThis)));
    let question = || Question::Cancel {
        guests: 2,
        with_message: true,
    };
    run.asks(first, question());
    let face = run.face();
    assert_eq!(face.title, "Cancel “Design review” on Tue 22 December?");
    assert_eq!((face.act, face.back), ("Cancel the meeting", "Keep it"));
    // The first is kept, and the second is asked about all the same.
    run.logic.back();
    let (second, act, _) = run.asked();
    assert_eq!(act, cancel(29));
    run.asks(second, question());
    run.logic.act_on(" Too late ");
    let (last, act, now) = run.asked();
    assert!(now.cancels && now.which == Some(Which::OnlyThis));
    assert!(matches!(act, Act::Delete { note, .. } if note == "Too late"));
    run.is_done(last, 2, Some(5_000));
    assert_eq!(
        run.logic.take_effects().len(),
        1,
        "its toast counts, and the bar is still there"
    );
}

/// The dialog can be opened once more while the first of them is asked about.
#[test]
fn a_meeting_is_asked_about_once_however_often_the_button_is_pressed() {
    let mut run = Run::new();
    let one = cut(&run, called_off());
    run.hear(CalendarEvent::After(vec![one]));
    let cancel = |date| Act::Delete {
        key: since_tests::meeting_of(2, date),
        note: String::new(),
    };
    run.logic.show_since(4);
    run.logic.act_line(0);
    let (first, act, _) = run.asked();
    assert_eq!(act, cancel(22));
    run.logic.show_since(4);
    run.logic.act_line(0);
    assert_eq!(run.effects(), []);
    run.is_done(first, 1, None);
    let (second, act, _) = run.asked();
    assert_eq!(act, cancel(29));
    run.is_done(second, 2, None);
    let effects = run.effects();
    let is_act = |effect: &Effect| matches!(effect, Effect::Send(CalendarCommand::Act { .. }));
    assert!(!effects.iter().any(is_act), "{effects:?}");
}

/// That somebody answered, without who, has no line: nobody could read it, so it isn't kept.
#[test]
fn what_has_nothing_to_show_after_a_cut_is_not_kept() {
    let seen = || Effect::Send(CalendarCommand::SeenCut { id: 4 });
    for (series, wanted) in [
        (vec![CutPart::Answers], vec![seen()]),
        (Vec::new(), vec![seen()]),
        (vec![CutPart::Title], Vec::new()),
    ] {
        let mut run = Run::new();
        let one = cut(
            &run,
            SinceCut {
                series,
                ..SinceCut::default()
            },
        );
        run.hear(CalendarEvent::After(vec![one.clone()]));
        assert_eq!(run.effects(), wanted);
        run.hear(CalendarEvent::After(vec![one]));
        assert_eq!(run.effects(), [], "once is enough");
    }
    let mut run = Run::new();
    let nothing = After {
        account: run.account,
        ..since_tests::after(4, CutSince::Nothing)
    };
    run.hear(CalendarEvent::After(vec![nothing]));
    assert_eq!(run.effects(), []);
}

#[test]
fn what_nobody_can_tell_after_a_cut_is_said_once() {
    let mut run = Run::new();
    let one = After {
        account: run.account,
        ..since_tests::after(4, CutSince::CannotTell)
    };
    run.hear(CalendarEvent::After(vec![one.clone()]));
    assert_eq!(run.effects(), [Effect::LookOver(Box::new(one.clone()))]);
    run.hear(CalendarEvent::After(vec![one.clone()]));
    assert_eq!(run.effects(), []);
    run.logic.show_since(4);
    assert_eq!(run.face(), Face::default(), "there is nothing to show");
    // Who was told is another matter, and both are said.
    let mut run = Run::new();
    let both = After {
        told: Told::ByMail,
        ..one
    };
    run.hear(CalendarEvent::After(vec![both.clone()]));
    let effects = run.effects();
    let [Effect::TellInTurn(notice, seen), Effect::LookOver(_)] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!(notice.text, "Saved “Design review”. my-mail told nobody.");
    assert_eq!(seen, &Some(CalendarCommand::Seen { id: 4 }));
}

/// A question that somebody waits for isn't taken away, and "Show what" comes after it.
#[test]
fn what_happened_waits_behind_an_open_question() {
    let mut run = Run::new();
    let one = cut(&run, called_off());
    run.hear(CalendarEvent::After(vec![one.clone()]));
    run.logic.act(delete(), about(Doing::Delete));
    run.effects();
    run.asks(1, run.who_tells(2));
    run.logic.show_since(4);
    run.logic.show_since(4);
    assert_eq!(run.face().title, "Who should tell the others?");
    run.logic.back();
    assert_eq!(run.face().title, "Changed while the series was split");
    run.logic.back();
    assert_eq!(run.face(), Face::default(), "it was asked for once");
    // It was read while it waited.
    run.logic.act(delete(), about(Doing::Delete));
    let (request, ..) = run.asked();
    run.asks(request, run.who_tells(2));
    run.logic.show_since(4);
    run.hear(CalendarEvent::After(Vec::new()));
    run.logic.back();
    assert_eq!(run.face(), Face::default());
}

/// Two changes that stopped are decided about before the core answers: each question is about its own.
#[test]
fn what_was_decided_belongs_to_its_change() {
    let mut run = Run::new();
    let numbered = |run: &Run, id| WaitingChange {
        id: ItemChangeId::from_raw(id).expect("a change"),
        ..run.change(Deed::Change, Stands::Asks(Asks::ChangedElsewhere))
    };
    let (first, second) = (numbered(&run, 9), numbered(&run, 10));
    run.logic.resolve(&first, Resolve::LetGo, Some(WINDOW));
    run.logic.resolve(&second, Resolve::GoOn, None);
    assert_eq!(run.effects().len(), 2);
    run.hear(CalendarEvent::MayHaveHeard(Box::new(first.clone())));
    let face = run.face();
    assert_eq!((face.owner.as_str(), face.act), ("event-2", "Got it"));
    run.hear(CalendarEvent::MayHaveHeard(Box::new(second.clone())));
    run.logic.act_on("");
    let effects = run.effects();
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Send(CalendarCommand::LetGo { id, .. })] if *id == first.id
        ),
        "{effects:?}"
    );
    let face = run.face();
    assert_eq!((face.owner.as_str(), face.act), ("", "Go on"));
    run.logic.act_on("");
    let effects = run.effects();
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Send(CalendarCommand::Decide { id, decision: Decision::GoOn, .. })] if *id == second.id
        ),
        "{effects:?}"
    );
    // Somebody else may have heard until it got there: it is asked again, and the answer is that of its change.
    run.hear(CalendarEvent::MayHaveHeard(Box::new(first.clone())));
    let face = run.face();
    assert_eq!((face.owner.as_str(), face.act), ("event-2", "Got it"));
    run.logic.back();
    run.effects();
    // One that is settled is forgotten, and the other is not.
    run.logic.resolve(&first, Resolve::LetGo, None);
    run.logic.resolve(&second, Resolve::LetGo, None);
    run.effects();
    run.hear(CalendarEvent::Changes(vec![second.clone()]));
    run.hear(CalendarEvent::MayHaveHeard(Box::new(first)));
    assert_eq!(run.face(), Face::default());
    run.hear(CalendarEvent::MayHaveHeard(Box::new(second)));
    assert_eq!(run.face().act, "Got it");
}

// ----- Two questions at once -----

/// A change that waits to hear who tells the others.
fn who_tells_whom(run: &Run) -> WaitingChange {
    let who = Asks::WhoTells {
        server_may_tell: true,
        account: None,
    };
    run.change(Deed::Change, Stands::Asks(who))
}

fn cancel(guests: usize) -> Question {
    Question::Cancel {
        guests,
        with_message: false,
    }
}

const WHO: &str = "Who should tell the others?";

/// Whoever asks about a change that stopped while another question is open: that one keeps its place and its answer, or everything behind it
/// would wait for good.
#[test]
fn a_question_that_is_open_is_answered_before_a_change_that_stopped_is_asked_about() {
    let mut run = Run::new();
    run.logic.act(delete(), about(Doing::Delete));
    let (first, ..) = run.asked();
    run.asks(first, cancel(2));
    run.logic.act(shift(), about(Doing::Change));
    let (asked, serial) = (run.face(), run.logic.serial);
    let change = who_tells_whom(&run);
    run.logic.resolve(&change, Resolve::GoOn, None);
    run.logic.resolve(&change, Resolve::GoOn, None);
    assert_eq!((run.face(), run.logic.serial), (asked, serial));
    assert_eq!(run.effects(), []);
    // The answer goes on with the change it was given to.
    run.logic.act_on("");
    let (second, act, agreed) = run.asked();
    assert_eq!((act, agreed.cancels), (delete(), true));
    assert_eq!(run.face(), Face::default(), "it isn't over yet");
    run.is_done(second, 2, None);
    assert_eq!(run.face().title, WHO);
    assert_eq!(run.asked().1, shift(), "what waited behind it goes on");
    // It was asked for twice, and is asked once.
    run.logic.back();
    assert_eq!(run.face(), Face::default());
}

#[test]
fn what_the_guests_may_have_heard_waits_for_the_question_that_is_open() {
    let mut run = Run::new();
    let change = run.change(Deed::Change, Stands::Failed(WhyNot::Refused));
    run.logic.resolve(&change, Resolve::LetGo, None);
    run.effects();
    // A form is asked about just then.
    run.logic.send_form(5, about(Doing::Change));
    let (_, request, _) = run.sent_forms()[0];
    run.asks(request, cancel(2));
    run.logic.act(delete(), about(Doing::Delete));
    run.hear(CalendarEvent::MayHaveHeard(Box::new(change)));
    assert_eq!(run.face().owner, "5");
    // The way back: the form can be written on, and the queue too.
    run.logic.back();
    let effects = run.effects();
    assert!(effects.contains(&Effect::FormStays(5, None)), "{effects:?}");
    let goes_on = |effect: &Effect| matches!(effect, Effect::Send(CalendarCommand::Act { act, .. }) if *act == delete());
    assert!(effects.iter().any(goes_on), "{effects:?}");
    assert_eq!((run.face().owner.as_str(), run.face().act), ("", "Got it"));
    run.logic.act_on("");
    let effects = run.effects();
    let id = ItemChangeId::from_raw(9).expect("a change");
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Send(CalendarCommand::LetGo { id: of, .. })] if *of == id
        ),
        "{effects:?}"
    );
    assert_eq!(run.face(), Face::default());
}

#[test]
fn a_question_of_the_core_waits_for_one_about_a_change_that_stopped() {
    for goes_back in [true, false] {
        let mut run = Run::new();
        let change = who_tells_whom(&run);
        run.logic.act(delete(), about(Doing::Delete));
        let (request, ..) = run.asked();
        run.logic.resolve(&change, Resolve::GoOn, None);
        run.logic.set_card("mail");
        run.asks(request, cancel(2));
        assert_eq!((run.face().title.as_str(), run.face().card), (WHO, "mail"));
        if goes_back {
            run.logic.back();
        } else {
            run.logic.act_on("");
        }
        assert_eq!(run.effects().len(), usize::from(!goes_back));
        assert_eq!(run.face().row, 3, "the one that waited");
        run.logic.act_on("");
        assert!(run.asked().2.cancels);
    }
}

#[test]
fn what_waits_to_be_asked_goes_with_its_form_its_window_and_its_change() {
    // The form is gone before its question was shown.
    let mut run = Run::new();
    let change = who_tells_whom(&run);
    run.logic.send_form(5, about(Doing::Change));
    let (_, request, _) = run.sent_forms()[0];
    run.logic.resolve(&change, Resolve::GoOn, None);
    run.asks(request, cancel(2));
    run.logic.act(delete(), about(Doing::Delete));
    run.hear(CalendarEvent::FormEnded {
        form: 5,
        end: FormEnd::Discarded,
    });
    assert_eq!(run.asked().1, delete());
    assert_eq!(run.face().title, WHO);
    run.logic.back();
    assert_eq!(run.face(), Face::default());

    // The window of a question closes: what the core waits for is asked in the calendar, the other is let go.
    let mut run = Run::new();
    let change = who_tells_whom(&run);
    run.logic.resolve(&change, Resolve::GoOn, None);
    run.logic
        .act_in(delete(), about(Doing::Delete), Some(WINDOW));
    let (request, ..) = run.asked();
    run.asks(request, cancel(2));
    run.logic.window_closed(WINDOW);
    run.logic.back();
    assert_eq!((run.face().owner.as_str(), run.face().row), ("", 3));
    run.logic.resolve(&change, Resolve::GoOn, Some(WINDOW));
    run.logic.window_closed(WINDOW);
    run.logic.back();
    assert_eq!(run.face(), Face::default());

    // The change was settled elsewhere meanwhile.
    for is_there in [true, false] {
        let mut run = Run::new();
        let change = who_tells_whom(&run);
        run.logic.act(delete(), about(Doing::Delete));
        let (request, ..) = run.asked();
        run.asks(request, cancel(2));
        run.logic.resolve(&change, Resolve::GoOn, None);
        let waiting = is_there.then_some(change);
        run.hear(CalendarEvent::Changes(waiting.into_iter().collect()));
        run.logic.back();
        assert_eq!(run.face().title == WHO, is_there);
    }
}

/// Whoever wrote a new event says that it couldn't be saved: only there it is known whether its panel is still open.
#[test]
fn a_new_event_that_is_not_saved_is_said_by_its_panel() {
    let mut run = Run::new();
    let make = Act::Make {
        calendar: id(1),
        draft: Box::new(my_mail_core::calendar::EventDraft {
            time: my_mail_core::calendar::EventTime::AllDay {
                first: day(17),
                until: day(18),
            },
            says: EventWish::default(),
        }),
    };
    let doing = || about(Doing::Make("Thu 17 December".to_owned()));
    run.logic.act(make.clone(), doing());
    let (request, ..) = run.asked();
    run.hear(CalendarEvent::CannotBeDone {
        request,
        why: Cannot::NotOffered,
    });
    let effects = run.effects();
    let why = "Couldn't save “Design review”. This calendar can't do that.".to_owned();
    assert_eq!(effects, [Effect::NotMade(why)]);
    // "Go back" at its question has no reason.
    run.logic.act(make, doing());
    let (request, ..) = run.asked();
    let question = run.who_tells(2);
    run.asks(request, question);
    run.logic.back();
    assert_eq!(run.effects(), [Effect::Made(false)]);
}
