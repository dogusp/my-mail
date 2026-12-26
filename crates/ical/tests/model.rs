//! An organiser, two guests and a stranger, and a post that loses mails, doubles them and brings them in any order, while each of them closes
//! their program and opens it again. Everybody takes by themselves only what is trusted. Whatever happens on the way:
//!
//! - the stranger changes nothing in anybody's calendar;
//! - no message does anything twice;
//! - once the organiser's last word has arrived the guests have what she has, and nothing older changes that;
//! - she has the last answer of each guest, and nothing older changes that.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{at, berlin, times};
use jiff::{Timestamp, ToSpan as _};
use my_mail_ical::{
    Address, Answer, Attendee, Calendar, CalendarTime, Event, InstanceId, Message, Method,
    Organizer, Parties, Rule, Series, Status, Verdict,
};
use proptest::prelude::*;

/// The organiser, her two guests, and the stranger, who has no calendar here.
const PEOPLE: [&str; 4] = [
    "mara@example.com",
    "jonas@example.com",
    "sam@example.com",
    "stranger@example.net",
];
const MARA: usize = 0;
const GUESTS: [usize; 2] = [1, 2];
const STRANGER: usize = 3;
/// In everything the stranger writes.
const STOLEN: &str = "Stolen";

fn mailbox(who: usize) -> Address {
    Address::mailbox(PEOPLE[who])
}

fn local(day: u8, hour: u8) -> CalendarTime {
    let text = format!("202612{day:02}T{hour:02}0000");
    CalendarTime::parse(&text, Some("Europe/Berlin")).unwrap()
}

/// Every Tuesday, four times.
fn meeting() -> Series {
    let start = at("2026-12-01T08:00:00Z");
    let mut event = Event::new("m1", &local(15, 13), &local(15, 14), start);
    event.set_summary("Review");
    event.set_rule(Some(&Rule::parse("FREQ=WEEKLY;COUNT=4").unwrap()));
    event.set_organizer(Some(&Organizer::new(mailbox(MARA), "Mara")));
    event.set_attendees(&[
        Attendee::new(mailbox(1), "Jonas"),
        Attendee::new(mailbox(2), "Sam"),
    ]);
    Series::new(event)
}

/// What the stranger tries.
#[derive(Debug, Clone, Copy)]
enum Forged {
    /// A newer version in her name, at another time.
    Request,
    /// It is off.
    Cancellation,
    /// A guest says no.
    Answer(usize),
}

#[derive(Debug, Clone, Copy)]
enum Step {
    /// The organiser moves the series to another hour, and asks everybody again.
    Move(u8),
    /// She gives it another title, which asks nobody.
    Rename(u8),
    /// She moves its second day alone.
    MoveOne(u8),
    /// A guest answers what is in their calendar.
    Answers(usize, Answer),
    Forges(Forged),
    /// One of the mails on their way arrives,
    Arrives(prop::sample::Index),
    /// is lost,
    Lost(prop::sample::Index),
    /// or goes twice.
    Doubled(prop::sample::Index),
    /// Somebody closes their program and opens it again.
    Restarts(usize),
}

#[derive(Debug, Clone)]
struct Mail {
    number: usize,
    from: usize,
    to: usize,
    text: String,
}

struct World {
    now: Timestamp,
    /// What each of them has in their calendar.
    calendars: [Option<Series>; 3],
    post: Vec<Mail>,
    /// Every mail that ever changed something, by its number.
    done: Vec<usize>,
    count: usize,
    /// What each guest answered last.
    given: [Option<Answer>; 3],
    /// The last one stays beside a time that is the same again: nothing else was asked.
    last_given: [Option<Answer>; 3],
    /// The cancellation came to a guest before any invitation. A calendar that never had the meeting can't keep that it is off, and the
    /// invitation is new when it comes after all: the user sees both mails, and nothing is put into a calendar without them.
    is_off_unseen: [bool; 3],
}

impl World {
    fn new() -> Self {
        let mut world = Self {
            now: at("2026-12-10T08:00:00Z"),
            calendars: [Some(meeting()), None, None],
            post: Vec::new(),
            done: Vec::new(),
            count: 0,
            given: [None; 3],
            last_given: [None; 3],
            is_off_unseen: [false; 3],
        };
        world.invites();
        world
    }

    /// A minute later: no two things are said at once.
    fn later(&mut self) -> Timestamp {
        self.now = self.now.checked_add(1.minutes()).unwrap();
        self.now
    }

    fn sends(&mut self, from: usize, to: usize, calendar: &Calendar) {
        self.count += 1;
        self.post.push(Mail {
            number: self.count,
            from,
            to,
            text: calendar.to_text(),
        });
    }

    fn hers(&mut self) -> &mut Series {
        self.calendars[MARA].as_mut().unwrap()
    }

    fn invites(&mut self) {
        let now = self.now;
        let request = self.hers().to_request(now);
        for guest in GUESTS {
            self.sends(MARA, guest, &request);
        }
    }

    fn moves(&mut self, hour: u8) {
        let now = self.later();
        let hers = self.hers();
        hers.move_to(&local(15, hour), &local(15, hour + 1), &berlin());
        let event = hers.master_mut().unwrap();
        event.touch(now, true);
        event.ask_again();
        self.invites();
        self.given = [None; 3];
    }

    /// The second one, wherever the series is by now.
    fn second(&mut self) -> Option<InstanceId> {
        let start = self.hers().master().unwrap().start()?;
        let hour: u8 = start.value()[9..11].parse().unwrap();
        self.hers().id_of(&local(22, hour), &berlin())
    }

    fn calls_off(&mut self) {
        let now = self.later();
        let off = self
            .hers()
            .to_cancellation(None, &[], "Ill", now, &berlin());
        for guest in GUESTS {
            self.sends(MARA, guest, off.as_ref().unwrap());
        }
        let event = self.hers().master_mut().unwrap();
        event.set_status(Status::Cancelled);
        event.touch(now, true);
    }

    /// What a guest answers, if there is something to answer.
    fn answers(&mut self, who: usize, answer: Answer) {
        let now = self.later();
        let Some(series) = &mut self.calendars[who] else {
            return;
        };
        if series.master().unwrap().status() == Status::Cancelled {
            return;
        }
        let me = mailbox(who);
        assert!(series.master_mut().unwrap().set_answer(&me, answer));
        let reply = series.to_answer(None, &me, answer, "", now, &berlin());
        self.sends(who, MARA, &reply.unwrap());
        self.given[who] = Some(answer);
        self.last_given[who] = Some(answer);
    }

    fn forges(&mut self, what: Forged) {
        let now = self.later().checked_add(48.hours()).unwrap();
        let mut series = self.hers().clone();
        let event = series.master_mut().unwrap();
        event.set_summary(STOLEN);
        event.set_location(STOLEN);
        event.set_time(&local(15, 3), &local(15, 4));
        for _ in 0..5 {
            event.touch(now, true);
        }
        match what {
            Forged::Request => {
                let request = series.to_request(now);
                for guest in GUESTS {
                    self.sends(STRANGER, guest, &request);
                }
            }
            Forged::Cancellation => {
                let off = series.to_cancellation(None, &[], STOLEN, now, &berlin());
                for guest in GUESTS {
                    self.sends(STRANGER, guest, off.as_ref().unwrap());
                }
            }
            Forged::Answer(guest) => {
                let who = mailbox(guest);
                let no = series.to_answer(None, &who, Answer::Declined, STOLEN, now, &berlin());
                self.sends(STRANGER, MARA, &no.unwrap());
            }
        }
    }

    /// A mail arrives, and what is trusted of it is done.
    fn arrives(&mut self, mail: &Mail) {
        let message = Message::read(mail.text.as_bytes()).unwrap().unwrap();
        let (me, from) = ([mailbox(mail.to)], mailbox(mail.from));
        let parties = Parties {
            me: &me,
            from: &from,
            zone: &berlin(),
        };
        let held = self.calendars[mail.to].clone();
        self.is_off_unseen[mail.to] |=
            held.is_none() && mail.from == MARA && message.method == Method::Cancel;
        let verdicts: Vec<Verdict> = message
            .judge(parties, |uid| held.clone().filter(|held| held.uid() == uid))
            .collect();
        assert_eq!(verdicts.len(), 1);
        for verdict in verdicts.into_iter().filter(Verdict::is_trusted) {
            let series = match verdict {
                Verdict::Update(update) => update.series,
                Verdict::Answered { series, .. } => *series,
                other => panic!("nobody sent this: {other:?}"),
            };
            assert_ne!(mail.from, STRANGER, "the stranger changed something");
            assert!(
                !self.done.contains(&mail.number),
                "{mail:?} did something twice"
            );
            self.done.push(mail.number);
            self.calendars[mail.to] = Some(series);
        }
    }

    /// All that is still on its way arrives, in the order `order` gives.
    fn all_arrive(&mut self, order: &[prop::sample::Index]) {
        let mut order = order.iter().cycle();
        while !self.post.is_empty() {
            let next = order.next().unwrap().index(self.post.len());
            let mail = self.post.remove(next);
            self.arrives(&mail);
        }
    }

    /// What is kept is written and read again.
    fn restarts(&mut self, who: usize) {
        if let Some(series) = &mut self.calendars[who] {
            let text = series.to_calendar().to_text();
            let mut calendar = Calendar::read(text.as_bytes()).unwrap();
            assert_eq!(calendar.series.len(), 1);
            *series = calendar.series.remove(0);
        }
    }

    fn does(&mut self, step: Step) {
        match step {
            Step::Move(hour) => self.moves(hour),
            Step::Rename(number) => {
                let now = self.later();
                let event = self.hers().master_mut().unwrap();
                event.set_summary(&format!("Review {number}"));
                event.touch(now, false);
                self.invites();
            }
            Step::MoveOne(hour) => {
                let now = self.later();
                let Some(id) = self.second() else { return };
                let one = self.hers().change(id, &berlin()).unwrap();
                one.set_time(&local(23, hour), &local(23, hour + 1));
                one.touch(now, true);
                self.invites();
            }
            Step::Answers(who, answer) => self.answers(who, answer),
            Step::Forges(what) => self.forges(what),
            Step::Arrives(which) if !self.post.is_empty() => {
                let mail = self.post.remove(which.index(self.post.len()));
                self.arrives(&mail);
            }
            Step::Lost(which) if !self.post.is_empty() => {
                self.post.remove(which.index(self.post.len()));
            }
            Step::Doubled(which) if !self.post.is_empty() => {
                let again = self.post[which.index(self.post.len())].clone();
                self.post.push(again);
            }
            Step::Arrives(_) | Step::Lost(_) | Step::Doubled(_) => {}
            Step::Restarts(who) => self.restarts(who),
        }
    }
}

fn answer() -> impl Strategy<Value = Answer> {
    prop::sample::select(vec![Answer::Accepted, Answer::Tentative, Answer::Declined])
}

fn step() -> impl Strategy<Value = Step> {
    let which = any::<prop::sample::Index>;
    let forged = prop_oneof![
        Just(Forged::Request),
        Just(Forged::Cancellation),
        (1..=2_usize).prop_map(Forged::Answer),
    ];
    prop_oneof![
        2 => (8..20_u8).prop_map(Step::Move),
        1 => any::<u8>().prop_map(Step::Rename),
        1 => (8..20_u8).prop_map(Step::MoveOne),
        3 => (1..=2_usize, answer()).prop_map(|(who, answer)| Step::Answers(who, answer)),
        1 => forged.prop_map(Step::Forges),
        6 => which().prop_map(Step::Arrives),
        1 => which().prop_map(Step::Lost),
        1 => which().prop_map(Step::Doubled),
        1 => (0..=2_usize).prop_map(Step::Restarts),
    ]
}

/// The answer that stands beside the name of a guest.
fn said(series: &Series, who: usize) -> Answer {
    let people = series.master().unwrap().attendees();
    let person = people
        .iter()
        .find(|person| person.address.is_same(&mailbox(who)));
    person.unwrap().answer
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_last_word_stands_whatever_the_post_does(
        steps in prop::collection::vec(step(), 0..40),
        order in prop::collection::vec(any::<prop::sample::Index>(), 1..12),
        is_called_off in any::<bool>(),
        (hour, last) in (8..20_u8, [answer(), answer()]),
    ) {
        let mut world = World::new();
        for step in steps {
            world.does(step);
        }
        // Her last word arrives, somewhere among all that is still on its way.
        if is_called_off {
            world.calls_off();
        } else {
            world.moves(hour);
        }
        world.all_arrive(&order);
        let hers = world.hers().clone();
        for guest in GUESTS {
            let Some(theirs) = world.calendars[guest].clone() else {
                // All they ever got is that it is off.
                prop_assert!(is_called_off);
                continue;
            };
            prop_assert!(!theirs.to_calendar().to_text().contains(STOLEN));
            let (mine, own) = (hers.master().unwrap(), theirs.master().unwrap());
            prop_assert!(own.status() == mine.status() || world.is_off_unseen[guest]);
            if is_called_off {
                continue;
            }
            prop_assert_eq!(own.summary(), mine.summary());
            let all = |series: &Series| times(series, "2026-12-01", "2027-02-01");
            prop_assert_eq!(all(&theirs), all(&hers));
            let answer = said(&theirs, guest);
            prop_assert!(answer == Answer::NeedsAction || Some(answer) == world.last_given[guest]);
        }
        prop_assert!(!hers.to_calendar().to_text().contains(STOLEN));
        if is_called_off {
            return Ok(());
        }

        // Both answer, change their mind, and she closes her program in between.
        for (guest, answer) in GUESTS.into_iter().zip(last) {
            world.answers(guest, Answer::Tentative);
            world.answers(guest, answer);
        }
        world.restarts(MARA);
        world.all_arrive(&order);
        for guest in GUESTS {
            let given = world.given[guest].unwrap();
            prop_assert_eq!(said(world.hers(), guest), given);
        }
    }
}
