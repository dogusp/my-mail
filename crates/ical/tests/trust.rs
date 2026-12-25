//! Who may change what by a mail. Each fault a second review found, and then random messages against a small model that knows
//! nothing of how the crate decides.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::berlin;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use my_mail_ical::{
    Address, Answer, Attendee, Calendar, Claim, Delegate, Event, Ignored, Known, Message, Parties,
    SentBy, Series, Update, Verdict,
};
use proptest::prelude::*;

const ME: &str = "me@example.org";
const BOSS: &str = "boss@example.org";
const BOB: &str = "bob@example.org";
const ALICE: &str = "alice@example.org";
const EVIL: &str = "evil@example.net";

fn series(body: &str) -> Series {
    let text = format!("BEGIN:VCALENDAR\n{body}\nEND:VCALENDAR");
    Calendar::read(text.as_bytes()).unwrap().series.remove(0)
}

fn judge(method: &str, body: &str, from: &str, held: Option<Series>) -> Verdict {
    judge_known(method, body, from, held.map(Known::from).as_ref())
}

fn judge_known(method: &str, body: &str, from: &str, held: Option<&Known>) -> Verdict {
    let text = format!("BEGIN:VCALENDAR\nMETHOD:{method}\n{body}\nEND:VCALENDAR");
    let message = Message::read(text.as_bytes()).unwrap().unwrap();
    let me = [Address::mailbox(ME)];
    let from = Address::mailbox(from);
    let zone = berlin();
    let parties = Parties {
        me: &me,
        from: &from,
        zone: &zone,
    };
    message.judge(parties, |_| held.cloned()).next().unwrap()
}

fn daily(organizer: &str, invited: &[&str]) -> String {
    let people: Vec<String> = invited
        .iter()
        .map(|who| format!("ATTENDEE:mailto:{who}\n"))
        .collect();
    let people = people.concat();
    format!(
        "BEGIN:VEVENT\nUID:1\nDTSTAMP:20261201T000000Z\nDTSTART:20261215T100000Z\nDTEND:20261215T110000Z\n\
         RRULE:FREQ=DAILY;COUNT=9\nORGANIZER:mailto:{organizer}\n{people}END:VEVENT"
    )
}

fn part(lines: &str) -> String {
    format!("BEGIN:VEVENT\nUID:1\nSEQUENCE:0\nDTSTAMP:20261202T000000Z\n{lines}\nEND:VEVENT\n")
}

fn one(day: u8, lines: &str) -> String {
    part(&format!(
        "RECURRENCE-ID:202612{day}T100000Z\nDTSTART:202612{day}T100000Z\n{lines}"
    ))
}

/// Everybody's answer in every part of a series.
fn answers(series: &Series) -> Vec<(String, Answer)> {
    let mut all: Vec<_> = series
        .events()
        .flat_map(my_mail_ical::Event::attendees)
        .map(|person| (person.address.email().unwrap(), person.answer))
        .collect();
    all.sort_by_key(|(who, answer)| (who.clone(), *answer as u8));
    all.dedup();
    all
}

/// Bob's own answer does not carry one for Alice, and lets nobody in.
#[test]
fn an_answer_is_about_its_sender_only() {
    let mine = series(&daily(ME, &[BOB, ALICE]));
    let bob = format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{BOB}");
    for (whose, other) in [
        (ALICE, format!("ATTENDEE;PARTSTAT=DECLINED:mailto:{ALICE}")),
        (EVIL, format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{EVIL}")),
    ] {
        for (body, is_apart) in [
            (one(16, &other) + &one(17, &bob), true),
            (one(17, &bob) + &one(16, &other), true),
            // Some programs name everybody in every answer.
            (one(17, &format!("{bob}\n{other}")), false),
        ] {
            let verdict = judge("REPLY", &body, BOB, Some(mine.clone()));
            assert_eq!(verdict.is_trusted(), !is_apart);
            let Verdict::Answered {
                series,
                answers: said,
            } = verdict
            else {
                panic!("{verdict:?}")
            };
            let claim = Claim::AnswersToo(Address::mailbox(whose));
            assert_eq!(said[0].claims.contains(&claim), is_apart);
            let after = answers(&series);
            assert!(
                !after.contains(&(ALICE.into(), Answer::Declined)),
                "{after:?}"
            );
            assert!(after.iter().all(|(who, _)| who != EVIL), "{after:?}");
            assert!(after.contains(&(BOB.into(), Answer::Accepted)));
        }
    }
}

/// "Yes, but not on the 16th" is one mail, with one time for both.
#[test]
fn an_answer_for_all_and_another_for_one() {
    let mine = series(&daily(ME, &[BOB]));
    let line = |answer: &str| format!("ATTENDEE;PARTSTAT={answer}:mailto:{BOB}");
    let body = part(&line("ACCEPTED")) + &one(16, &line("DECLINED"));
    let verdict = judge("REPLY", &body, BOB, Some(mine));
    assert!(verdict.is_trusted());
    let Verdict::Answered {
        answers: said,
        series,
    } = verdict
    else {
        panic!("{verdict:?}")
    };
    assert_eq!(said.len(), 2);
    let said = [Answer::Accepted, Answer::Declined].map(|answer| (BOB.to_owned(), answer));
    assert_eq!(answers(&series), said);
    // The same mail again, and an older one about a day nothing was said of: no occurrence of its own is made for it.
    let again = judge("REPLY", &body, BOB, Some((*series).clone()));
    assert_eq!(again, Verdict::Ignore(Ignored::Known));
    let old = one(17, &line("DECLINED")).replace("20261202", "20261130");
    let new = one(16, &line("TENTATIVE")).replace("20261202", "20261203");
    let Verdict::Answered { series, .. } = judge("REPLY", &(old + &new), BOB, Some(*series)) else {
        panic!("one of them is new")
    };
    assert_eq!(series.changed().len(), 1);
}

/// What Bob said himself is not undone by who answers in his name.
#[test]
fn who_comes_instead_stays_until_they_say_otherwise() {
    let mut held = series(&daily(ME, &[BOB]));
    let sent = format!("ATTENDEE;PARTSTAT=DELEGATED;DELEGATED-TO=\"mailto:{ALICE}\":mailto:{BOB}");
    let comes = format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{BOB}");
    let steps = [
        (BOB, &sent, Some(ALICE)),
        (EVIL, &comes, Some(ALICE)),
        (BOB, &comes, None),
    ];
    for (day, (from, line, instead)) in (2..).zip(steps) {
        let body = part(line).replace("20261202", &format!("2026120{day}"));
        let Verdict::Answered { series, .. } = judge("REPLY", &body, from, Some(held)) else {
            panic!("an answer")
        };
        let bob = people(series.any().unwrap()).remove(BOB).unwrap();
        assert_eq!(bob.delegated_to.as_ref().map(email).as_deref(), instead);
        held = *series;
    }
}

/// Whatever line a stranger puts it in: once the user took it, it still proves nothing.
#[test]
fn an_accepted_claim_is_no_proof_later() {
    let boss_cancels = part(&format!(
        "SEQUENCE:3\nORGANIZER:mailto:{BOSS}\nDTSTART:20261215T100000Z"
    ));
    let evil = format!("SENT-BY=\"mailto:{EVIL}\"");
    for lines in [
        format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}\nATTENDEE;{evil}:mailto:{BOSS}"),
        format!("ORGANIZER;{evil}:mailto:{BOSS}\nATTENDEE:mailto:{ME}"),
        format!("ORGANIZER:mailto:{BOSS}\nORGANIZER;{evil}:mailto:{BOSS}\nATTENDEE:mailto:{ME}"),
    ] {
        for held in [None, Some(series(&daily(BOSS, &[ME])))] {
            let body = part(&format!("DTSTART:20261216T100000Z\n{lines}"));
            let verdict = judge("REQUEST", &body, EVIL, held);
            assert!(!verdict.is_trusted());
            let Verdict::Update(update) = verdict else {
                panic!("{verdict:?}")
            };
            assert!(!update.claims.is_empty(), "nothing is shown of it: {lines}");
            let next = judge("CANCEL", &boss_cancels, EVIL, Some(update.series));
            assert!(!next.is_trusted(), "{lines}");
        }
    }
}

/// The same where the event itself has it, whoever put it there: a server that takes invitations by itself, for one.
#[test]
fn what_stands_in_an_event_is_no_proof() {
    let held = daily(BOSS, &[ME]).replace(
        "ORGANIZER:",
        &format!("ORGANIZER;SENT-BY=\"mailto:{EVIL}\":"),
    );
    let body = part(&format!(
        "ORGANIZER:mailto:{BOSS}\nDTSTART:20261215T100000Z"
    ));
    assert!(!judge("CANCEL", &body, EVIL, Some(series(&held))).is_trusted());
}

/// Whoever the organiser named speaks for them about everybody, except about who else may.
#[test]
fn whom_the_organizer_named_may_invite() {
    let named = daily(BOSS, &[ME]).replace(
        "ORGANIZER:",
        &format!("ORGANIZER;SENT-BY=\"mailto:{DESK}\":"),
    );
    let Verdict::Update(update) = judge("REQUEST", &named, BOSS, None) else {
        panic!("an invitation")
    };
    let known = Known {
        series: update.series,
        delegates: update.delegates,
    };
    let body = part(&format!(
        "DTSTART:20261215T100000Z\nORGANIZER;SENT-BY=\"mailto:{DESK}\":mailto:{BOSS}\nATTENDEE:mailto:{ME}\n\
         ATTENDEE:mailto:{ALICE}\nATTENDEE;PARTSTAT=DELEGATED;DELEGATED-TO=\"mailto:{EVIL}\":mailto:{BOB}"
    ));
    let verdict = judge_known("REQUEST", &body, DESK, Some(&known));
    assert!(verdict.is_trusted(), "{verdict:?}");
    let Verdict::Update(update) = verdict else {
        panic!("a change")
    };
    assert_eq!(update.sent_by, SentBy::TheirDelegate);
    let bob = people(update.series.any().unwrap()).remove(BOB).unwrap();
    assert_eq!(bob.delegated_to.as_ref().map(email).as_deref(), Some(EVIL));
}

/// Whoever may send for somebody may do so for them alone, and until the organiser says otherwise.
#[test]
fn a_delegate_is_one_for_somebody() {
    let desk_for = |them: &str, series: Series| Known {
        series,
        delegates: vec![Delegate {
            who: Address::mailbox(DESK),
            them: Address::mailbox(them),
        }],
    };
    let answer = part(&format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{BOB}"));
    for (them, is_trusted) in [(ALICE, false), (BOB, true)] {
        let mine = desk_for(them, series(&daily(ME, &[BOB, ALICE])));
        let verdict = judge_known("REPLY", &answer, DESK, Some(&mine));
        assert_eq!(verdict.is_trusted(), is_trusted, "{them}");
    }

    let change = |organizer: &str| {
        part(&format!(
            "DTSTART:20261216T100000Z\n{organizer}:mailto:{BOSS}\nATTENDEE:mailto:{ME}"
        ))
    };
    let named = change(&format!("ORGANIZER;SENT-BY=\"mailto:{DESK}\""));
    let update = |body: &str, from: &str, known: &Known| match judge_known(
        "REQUEST",
        body,
        from,
        Some(known),
    ) {
        Verdict::Update(update) => update,
        other => panic!("{other:?}"),
    };
    let held = || series(&daily(BOSS, &[ME]));
    // It is for Bob that Desk may send: a stranger who names them as sending for the boss says something new.
    let claim = Claim::ActsFor {
        who: Address::mailbox(DESK),
        them: Address::mailbox(BOSS),
    };
    assert!(
        update(&named, EVIL, &desk_for(BOB, held()))
            .claims
            .contains(&claim)
    );
    let known = desk_for(BOSS, held());
    assert!(!update(&named, EVIL, &known).claims.contains(&claim));
    // Not named in a mail of their own, they still may; not named in one of the boss, no more.
    let plain = change("ORGANIZER");
    assert_eq!(update(&plain, DESK, &known).delegates, known.delegates);
    assert_eq!(update(&plain, BOSS, &known).delegates, []);
}

/// Everything a stranger says is named, and none of it is in what is to be kept.
#[test]
fn what_is_only_said_is_named() {
    let body = part(&format!(
        "DTSTART:20261216T100000Z\nORGANIZER:mailto:{BOSS}\nORGANIZER:mailto:{EVIL}\nATTENDEE:mailto:{ME}\n\
         ATTENDEE:mailto:{ALICE}"
    ));
    let held = series(&daily(BOSS, &[ME]));
    let Verdict::Update(update) = judge("REQUEST", &body, EVIL, Some(held)) else {
        panic!("a change")
    };
    let claims = [
        Claim::AnotherOrganizer(Address::mailbox(EVIL)),
        Claim::Invites(Address::mailbox(ALICE)),
    ];
    assert_eq!(update.claims, claims);

    let mine = series(&daily(ME, &[BOB]));
    let body = part(&format!(
        "ATTENDEE;PARTSTAT=ACCEPTED;SENT-BY=\"mailto:{EVIL}\":mailto:{BOB}"
    ));
    let Verdict::Answered { answers, .. } = judge("REPLY", &body, EVIL, Some(mine)) else {
        panic!("an answer")
    };
    assert_eq!(answers[0].who.sent_by, None);
    let claim = Claim::ActsFor {
        who: Address::mailbox(EVIL),
        them: Address::mailbox(BOB),
    };
    assert_eq!(answers[0].claims, [claim]);
}

/// The organiser writes without naming themselves: what stands in the event is not their word for it.
#[test]
fn what_is_filled_in_from_an_event_is_no_proof() {
    let held = daily(BOSS, &[ME]).replace(
        "ORGANIZER:",
        &format!("ORGANIZER;SENT-BY=\"mailto:{EVIL}\":"),
    );
    let body = part("DTSTART:20261216T100000Z");
    let Verdict::Update(update) = judge("REQUEST", &body, BOSS, Some(series(&held))) else {
        panic!("it is theirs")
    };
    assert_eq!(update.delegates, []);
}

/// Somebody answers as Bob that Evil comes instead, and the user takes it. Evil is still nobody Bob sent.
#[test]
fn an_accepted_answer_lets_nobody_in() {
    let mine = series(&daily(ME, &[BOB]));
    let body = part(&format!(
        "ATTENDEE;PARTSTAT=DELEGATED;DELEGATED-TO=\"mailto:{EVIL}\":mailto:{BOB}"
    ));
    let Verdict::Answered { series, .. } = judge("REPLY", &body, EVIL, Some(mine)) else {
        panic!("no answer")
    };
    let body = part(&format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{EVIL}"));
    assert!(!judge("REPLY", &body, EVIL, Some(*series)).is_trusted());
}

#[test]
fn a_proposal_by_false_rules_says_so() {
    let mine = series(&daily(ME, &[BOB]));
    let zone = "BEGIN:VTIMEZONE\nTZID:Europe/Berlin\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:-0800\n\
        TZOFFSETTO:-0800\nEND:STANDARD\nEND:VTIMEZONE\n";
    let body = zone.to_owned()
        + &part(&format!(
            "DTSTART;TZID=Europe/Berlin:20261215T120000\nDTEND;TZID=Europe/Berlin:20261215T130000\n\
             ATTENDEE:mailto:{BOB}"
        ));
    let verdict = judge("COUNTER", &body, BOB, Some(mine));
    assert!(matches!(verdict, Verdict::Proposed { .. }));
    assert!(!verdict.is_trusted());
}

/// Two that have no address are not the same one.
#[test]
fn no_address_proves_nothing() {
    for nobody in ["", "mailto:", "invalid:nomail"] {
        let held = series(&daily(BOSS, &[ME]).replace(&format!("mailto:{BOSS}"), nobody));
        let body = part(&format!("ORGANIZER:{nobody}\nDTSTART:20261215T100000Z"));
        assert!(!judge("CANCEL", &body, "", Some(held.clone())).is_trusted());
        assert!(!judge("CANCEL", &body, "invalid:nomail", Some(held)).is_trusted());
    }
}

/// Bob is not invited from the 17th on: what is said of all later ones is what counts for the 19th.
#[test]
fn an_answer_is_judged_by_the_occurrence_it_is_about() {
    let later = one(
        17,
        &format!("ORGANIZER:mailto:{ME}\nATTENDEE:mailto:{ALICE}"),
    )
    .replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:");
    let mine = series(&(daily(ME, &[BOB]) + "\n" + &later));
    for method in ["REPLY", "COUNTER", "REFRESH"] {
        for (who, day, is_invited) in [
            (BOB, 16, true),
            (BOB, 17, false),
            (BOB, 19, false),
            (ALICE, 16, false),
            (ALICE, 17, true),
            (ALICE, 19, true),
        ] {
            let lines =
                format!("DTEND:202612{day}T120000Z\nATTENDEE;PARTSTAT=ACCEPTED:mailto:{who}");
            for body in [
                one(day, &lines),
                one(day, &lines).replace(
                    &format!("RECURRENCE-ID:202612{day}T100000Z"),
                    &format!("RECURRENCE-ID;VALUE=DATE:202612{day}"),
                ),
            ] {
                let verdict = judge(method, &body, who, Some(mine.clone()));
                assert_eq!(
                    verdict.is_trusted(),
                    is_invited,
                    "{method} {who} {day} {verdict:?}"
                );
            }
        }
        // There is none on the 30th, and a day nobody can read is none either. It is not about all of them then.
        for body in [
            // The last second there is.
            one(16, &format!("ATTENDEE:mailto:{BOB}")).replace(
                "RECURRENCE-ID:20261216T100000Z",
                "RECURRENCE-ID:99991231T235959Z",
            ),
            one(30, &format!("ATTENDEE:mailto:{BOB}")),
            one(16, &format!("ATTENDEE:mailto:{BOB}"))
                .replace("RECURRENCE-ID:2026", "RECURRENCE-ID:x"),
        ] {
            let verdict = judge(method, &body, BOB, Some(mine.clone()));
            assert!(
                matches!(verdict, Verdict::Ignore(_)),
                "{method} {verdict:?}"
            );
        }
    }
}

/// `SEQUENCE` and `DTSTAMP` as large as they get, from somebody else, and the user takes it. What the organiser sends
/// afterwards is still newer than what they sent before.
#[test]
fn a_forged_version_does_not_keep_the_organizer_out() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE;RSVP=TRUE:mailto:{ME}");
    let whole = format!(
        "DTSTART:20261215T100000Z\nDTEND:20261215T113000Z\nRRULE:FREQ=DAILY;COUNT=9\n{line}"
    );
    let forge = |body: &str| {
        body.replace("SEQUENCE:0", "SEQUENCE:2147483647")
            .replace("DTSTAMP:2026", "DTSTAMP:9998")
    };
    let honest = |body: &str| {
        body.replace("SEQUENCE:0", "SEQUENCE:1")
            .replace("DTSTAMP:20261202", "DTSTAMP:20261203")
    };
    let later = |body: String| body.replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:");
    let forged = [
        ("REQUEST", part(&whole)),
        ("REQUEST", one(17, &line)),
        ("REQUEST", later(one(16, &line))),
        ("CANCEL", part(&whole)),
        ("CANCEL", one(17, &line)),
        ("CANCEL", later(one(16, &line))),
        ("ADD", part(&format!("DTSTART:20270115T100000Z\n{line}"))),
    ];
    let boss = series(&daily(BOSS, &[ME]));
    for (method, body) in &forged {
        for held in [Some(boss.clone()), None] {
            let is_new = held.is_none();
            let Verdict::Update(taken) = judge(method, &forge(body), EVIL, held) else {
                assert!(is_new, "{method} {body}");
                continue;
            };
            let known = Known {
                series: taken.series,
                delegates: taken.delegates,
            };
            // A second one of theirs changes nothing about what the organiser sent.
            let again = judge_known(
                "REQUEST",
                &forge(&part(&whole))
                    .replace("9998", "9999")
                    .replace("99991202", "99990101"),
                EVIL,
                Some(&known),
            );
            let twice = match again {
                Verdict::Update(taken) => Known {
                    series: taken.series,
                    delegates: taken.delegates,
                },
                _ => known.clone(),
            };
            for known in [known, twice] {
                for (method, body) in [
                    ("REQUEST", part(&whole)),
                    ("REQUEST", one(17, &line)),
                    ("CANCEL", part(&whole)),
                    ("CANCEL", one(17, &line)),
                    ("CANCEL", later(one(17, &line))),
                ] {
                    let body = honest(&body);
                    let verdict = judge_known(method, &body, BOSS, Some(&known));
                    let Verdict::Update(update) = &verdict else {
                        // It is cancelled already, or is not there.
                        assert_eq!(method, "CANCEL");
                        let is_there = verdict != Verdict::Ignore(Ignored::NotInCalendar);
                        assert!(is_there || is_new, "{body}");
                        assert_ne!(verdict, Verdict::Ignore(Ignored::Older), "{body}");
                        continue;
                    };
                    assert!(verdict.is_trusted());
                    // And theirs counts from then on, the next one too.
                    let next = body.replace("SEQUENCE:1", "SEQUENCE:2");
                    let known = Known::from(update.series.clone());
                    let next = judge_known("REQUEST", &next, BOSS, Some(&known));
                    assert!(next.is_trusted(), "{method} {next:?}");
                }
                if !is_new {
                    // What they sent before is no newer for that.
                    let old = part(&whole).replace("DTSTAMP:20261202", "DTSTAMP:20261130");
                    let old = judge_known("REQUEST", &old, BOSS, Some(&known));
                    assert_eq!(old, Verdict::Ignore(Ignored::Older));
                }
            }
        }
    }
}

/// The same with an answer in Bob's name.
#[test]
fn a_forged_answer_does_not_keep_the_attendee_out() {
    let answer = |answer: &str, stamp: &str| {
        part(&format!("ATTENDEE;PARTSTAT={answer}:mailto:{BOB}")).replace("20261202", stamp)
    };
    let mut held = series(&daily(ME, &[BOB]));
    for (from, said, stamp, is_taken) in [
        (BOB, "TENTATIVE", "20261202", true),
        (EVIL, "ACCEPTED", "99980101", true),
        (EVIL, "DECLINED", "99980102", true),
        // One of theirs again, and an older one of Bob's.
        (EVIL, "DECLINED", "99980102", false),
        (EVIL, "ACCEPTED", "99980101", false),
        (BOB, "ACCEPTED", "20261201", false),
        (BOB, "ACCEPTED", "20261204", true),
        (BOB, "ACCEPTED", "20261204", false),
        (BOB, "TENTATIVE", "20261203", false),
    ] {
        match judge("REPLY", &answer(said, stamp), from, Some(held.clone())) {
            Verdict::Answered { series, .. } => {
                assert!(is_taken, "{from} {said}");
                held = *series;
            }
            other => assert!(!is_taken, "{from} {said} {other:?}"),
        }
    }
    assert_eq!(answers(&held), [(BOB.to_owned(), Answer::Accepted)]);
    let sent = held
        .to_request("2026-12-05T00:00:00Z".parse().unwrap())
        .to_text();
    assert!(!sent.contains("X-MY-MAIL"), "{sent}");
}

/// One occurrence and all from it on are two things: the later word on the one leaves the other.
#[test]
fn a_change_of_the_first_leaves_the_later_ones() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}");
    let later = one(17, &format!("SUMMARY:Later\n{line}"))
        .replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:")
        .replace("SEQUENCE:0", "SEQUENCE:3")
        .replace("20261202", "20261205");
    let held = series(&(daily(BOSS, &[ME]) + "\n" + &later));
    let first = one(17, &format!("SUMMARY:First\n{line}"))
        .replace("SEQUENCE:0", "SEQUENCE:4")
        .replace("20261202", "20261206");
    let Verdict::Update(update) = judge("REQUEST", &first, BOSS, Some(held.clone())) else {
        panic!("a change")
    };
    let title = |day: u8| {
        let time =
            my_mail_ical::CalendarTime::Utc(format!("2026-12-{day}T10:00:00").parse().unwrap());
        let id = update.series.id_of(&time, &berlin()).unwrap();
        let instance = update.series.instance(id, &berlin()).unwrap();
        update.series.event_of(instance.source).unwrap().summary()
    };
    assert_eq!([17, 18].map(title), ["First", "Later"]);
    // One that was sent before them does not come after them, also when it is newer than the series.
    let old = one(18, &line)
        .replace("SEQUENCE:0", "SEQUENCE:1")
        .replace("20261202", "20261203");
    assert_eq!(
        judge("REQUEST", &old, BOSS, Some(held)),
        Verdict::Ignore(Ignored::Older)
    );
}

/// However an address is written, it is the same one, and one that only looks the same is not.
#[test]
fn an_address_in_other_letters() {
    let answer = |line: &str| format!("ATTENDEE;PARTSTAT=ACCEPTED:{line}");
    let held = |who: &str| {
        series(&daily(ME, &[]).replace("END:VEVENT", &format!("ATTENDEE:{who}\nEND:VEVENT")))
    };
    for (invited, line, from, is_same) in [
        (
            "mailto:kim@example.org",
            "MAILTO:Kim@Example.ORG",
            "KIM@example.org",
            true,
        ),
        (
            "mailto:k%69m@example.org",
            "mailto:kim@example.org?subject=x",
            "kim@example.org",
            true,
        ),
        (
            "mailto:J\u{d6}RG@example.org",
            "mailto:j\u{f6}rg@example.org",
            "j\u{f6}rg@example.org",
            true,
        ),
        (
            "mailto:j%C3%B6rg@example.org",
            "mailto:J\u{d6}RG@example.org",
            "j\u{f6}rg@example.org",
            true,
        ),
        (
            "mailto:kim@m\u{fc}nchen.example",
            "mailto:Kim@xn--mnchen-3ya.example",
            "kim@M\u{dc}NCHEN.example",
            true,
        ),
        (
            "mailto:kim@munchen.example",
            "mailto:kim@munchen.example",
            "kim@m\u{fc}nchen.example",
            false,
        ),
        // The Kelvin sign.
        (
            "mailto:kim@example.org",
            "mailto:\u{212a}im@example.org",
            "\u{212a}im@example.org",
            false,
        ),
        (
            "mailto:kim@example.org",
            "mailto:kim@example.org",
            "\u{212a}im@example.org",
            false,
        ),
        (
            "mailto:kim@example.org",
            "mailto:kim@example.org%2Eexample.net",
            "kim@example.org.example.net",
            false,
        ),
    ] {
        let verdict = judge("REPLY", &part(&answer(line)), from, Some(held(invited)));
        assert_eq!(verdict.is_trusted(), is_same, "{line} {from}");
    }
}

const DESK: &str = "desk@example.org";
const PEOPLE: [&str; 6] = [ME, BOSS, BOB, ALICE, DESK, EVIL];

/// Somebody's line in a random message.
#[derive(Debug, Clone)]
struct Line {
    who: &'static str,
    answer: &'static str,
    sent_by: Option<&'static str>,
    to: Option<&'static str>,
    from: Option<&'static str>,
}

/// One event of it: about the whole, or about the one of a day.
#[derive(Debug, Clone)]
struct Part {
    day: Option<u8>,
    /// All later ones too.
    is_later: bool,
    organizer: Option<(&'static str, Option<&'static str>)>,
    lines: Vec<Line>,
}

#[derive(Debug, Clone)]
struct Mail {
    from: &'static str,
    method: &'static str,
    parts: Vec<Part>,
    /// How its addresses are written.
    form: usize,
    /// The user takes it when they are asked.
    is_taken: bool,
    /// The series begins when it always did, and its days are the ones that changes are about.
    is_on_time: bool,
}

fn someone() -> impl Strategy<Value = &'static str> {
    prop::sample::select(&PEOPLE[..])
}

fn maybe() -> impl Strategy<Value = Option<&'static str>> {
    prop_oneof![5 => Just(None), 1 => someone().prop_map(Some)]
}

fn line() -> impl Strategy<Value = Line> {
    let answer = prop::sample::select(vec!["NEEDS-ACTION", "ACCEPTED", "DECLINED", "DELEGATED"]);
    (someone(), answer, maybe(), maybe(), maybe()).prop_map(|(who, answer, sent_by, to, from)| {
        Line {
            who,
            answer,
            sent_by,
            to,
            from,
        }
    })
}

fn mail(holder: &'static str, days: &'static [u8]) -> impl Strategy<Value = Mail> {
    let organizer = prop_oneof![
        8 => maybe().prop_map(move |by| Some((holder, by))),
        1 => Just(None),
        1 => (someone(), maybe()).prop_map(Some),
    ];
    let day = prop_oneof![Just(None), prop::sample::select(days).prop_map(Some)];
    let part = (
        day,
        any::<bool>(),
        organizer,
        prop::collection::vec(line(), 0..4),
    )
        .prop_map(|(day, is_later, organizer, lines)| Part {
            day,
            is_later: is_later && day.is_some(),
            organizer,
            lines,
        });
    let methods = vec![
        "REQUEST",
        "REQUEST",
        "PUBLISH",
        "ADD",
        "CANCEL",
        "DECLINECOUNTER",
        "REPLY",
        "REPLY",
        "COUNTER",
        "REFRESH",
    ];
    (
        someone(),
        prop::sample::select(methods),
        prop::collection::vec(part, 1..4),
        any::<bool>(),
        0_usize..4,
    )
        .prop_map(|(from, method, mut parts, is_taken, form)| {
            // Of two about the same one a file has only one.
            let mut days = BTreeSet::new();
            parts.retain(|part| days.insert((part.day, part.is_later)));
            Mail {
                from,
                method,
                parts,
                form,
                is_taken,
                is_on_time: false,
            }
        })
}

impl Mail {
    /// As it is written, the `number`th of its kind: each is newer than the one before. A forged one says that it is newer
    /// than anything.
    fn write(&self, number: usize, is_forged: bool) -> String {
        let (sequence, year) = if is_forged {
            (2_147_483_000 + number, 9998)
        } else {
            (number, 2026)
        };
        let mut text = Vec::new();
        for part in &self.parts {
            let (day, id) = match part.day {
                Some(day) => {
                    let range = if part.is_later {
                        ";RANGE=THISANDFUTURE"
                    } else {
                        ""
                    };
                    (day, format!("RECURRENCE-ID{range}:202612{day}T100000Z\n"))
                }
                None => (15, String::new()),
            };
            let (start, end) = if part.day.is_none() && self.is_on_time && self.method != "ADD" {
                ("00".to_owned(), format!("1{number}"))
            } else {
                (format!("{number}0"), "20".to_owned())
            };
            text.push(format!(
                "BEGIN:VEVENT\nUID:1\nSEQUENCE:{sequence}\nDTSTAMP:{year}12{:02}T000000Z\n{id}\
                 DTSTART:202612{day}T1{start}000Z\nDTEND:202612{day}T{end}0000Z\nSUMMARY:Mail {number}\n",
                number + 1
            ));
            if part.day.is_none() && self.method != "ADD" {
                text.push("RRULE:FREQ=DAILY;COUNT=9\n".to_owned());
            }
            let by = |name: &str, who: Option<&str>| {
                who.map_or(String::new(), |who| {
                    format!(";{name}=\"{}\"", written(who, self.form))
                })
            };
            if let Some((who, sent_by)) = part.organizer {
                text.push(format!(
                    "ORGANIZER{}:{}\n",
                    by("SENT-BY", sent_by),
                    written(who, self.form + 1)
                ));
            }
            for (at, line) in part.lines.iter().enumerate() {
                text.push(format!(
                    "ATTENDEE;PARTSTAT={}{}{}{}:{}\n",
                    line.answer,
                    by("SENT-BY", line.sent_by),
                    by("DELEGATED-TO", line.to),
                    by("DELEGATED-FROM", line.from),
                    written(line.who, self.form + at)
                ));
            }
            text.push("END:VEVENT\n".to_owned());
        }
        text.concat()
    }
}

/// The same address, written in one of four ways.
fn written(who: &str, form: usize) -> String {
    match form % 4 {
        0 => format!("mailto:{who}"),
        1 => format!("MAILTO:{}", who.to_uppercase()),
        2 => format!("mailto:%{:02x}{}", who.as_bytes()[0], &who[1..]),
        _ => format!("mailto:{who}?subject=x"),
    }
}

/// An address as the model knows it.
fn email(address: &Address) -> String {
    address.email().unwrap().to_ascii_lowercase()
}

/// Everybody at one event, by address.
fn people(event: &Event) -> BTreeMap<String, Attendee> {
    let people = event.attendees().into_iter().rev();
    people
        .map(|person| (email(&person.address), person))
        .collect()
}

/// What somebody may do, who, and for whom or whose.
type Right = (&'static str, String, String);

/// Every right that stands in a series: which kind, whose line, and who gets it.
fn rights(series: &Series) -> BTreeSet<Right> {
    let mut all = BTreeSet::new();
    for event in series.events() {
        if let Some(organizer) = event.organizer()
            && let Some(by) = &organizer.sent_by
        {
            all.insert(("for", email(&organizer.address), email(by)));
        }
        for person in event.attendees() {
            let who = email(&person.address);
            for (kind, other) in [
                ("for", &person.sent_by),
                ("to", &person.delegated_to),
                ("from", &person.delegated_from),
            ] {
                all.extend(
                    other
                        .as_ref()
                        .map(|other| (kind, who.clone(), email(other))),
                );
            }
        }
    }
    all
}

/// What says who is invited on a day: what is said of the day, of all from an earlier one on, or of the whole.
type Said<T> = BTreeMap<(u8, bool), T>;

/// The whole, as if it were said of all from the first day on.
const WHOLE: (u8, bool) = (0, true);

fn said_of<T>(said: &Said<T>, (day, is_later): (u8, bool)) -> &T {
    let itself = said.get(&(day, is_later));
    let before = said.iter().rev();
    let mut before = before.filter(|((first, is_later), _)| *is_later && *first <= day);
    itself.or_else(|| Some(before.next()?.1)).unwrap()
}

fn key_of(event: &Event) -> (u8, bool) {
    event.occurrence().map_or(WHOLE, |which| {
        (which.original.clock().day().unsigned_abs(), which.and_later)
    })
}

fn events_of(series: &Series) -> Said<&Event> {
    series
        .events()
        .map(|event| (key_of(event), event))
        .collect()
}

/// The user holds the meeting. The model: who is invited to what, or was let in by the user.
fn answers_keep_to_their_sender(mails: &[Mail]) {
    // From the 18th on it is without Bob.
    let later = one(
        18,
        &format!("ORGANIZER:mailto:{ME}\nATTENDEE:mailto:{ALICE}"),
    )
    .replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:")
    .replace("20261202", "20261201");
    let mut held = series(&(daily(ME, &[BOB, ALICE]) + "\n" + &later));
    let mut invited: Said<BTreeSet<&str>> =
        [(WHOLE, [BOB, ALICE].into()), ((18, true), [ALICE].into())].into();
    for (at, mail) in mails.iter().enumerate() {
        // What is said of a day is about that one, however many are meant.
        let day = |part: &Part| part.day.map_or(WHOLE, |day| (day, false));
        let own: Vec<_> = {
            let has_own = |part: &&Part| part.lines.iter().any(|line| line.who == mail.from);
            mail.parts.iter().filter(has_own).collect()
        };
        let is_invited = |part: &&Part| said_of(&invited, day(part)).contains(mail.from);
        let is_guest = !own.is_empty() && own.iter().all(is_invited);
        let from = written(mail.from, mail.form + 1);
        let from = Address::parse(&from).unwrap().email().unwrap();
        let body = mail.write(at + 1, own.is_empty());
        let verdict = judge(mail.method, &body, &from, Some(held.clone()));
        let is_trusted = verdict.is_trusted();
        assert!(!is_trusted || own.iter().any(is_invited), "{mail:?}");
        let Verdict::Answered { answers, series } = verdict else {
            assert!(!matches!(verdict, Verdict::Update(_)), "the user holds it");
            assert!(
                !is_guest || mail.method != "REPLY",
                "it is newer: {mail:?} {verdict:?}"
            );
            continue;
        };
        assert!(!is_trusted || is_guest, "{mail:?}");
        // One person speaks: the sender, if a line is theirs.
        let who = email(&answers[0].who.address);
        assert!(answers.iter().all(|one| email(&one.who.address) == who));
        assert_eq!(!own.is_empty(), who == mail.from);
        let days: BTreeSet<_> = own.iter().map(|part| day(part)).collect();
        assert!(
            !is_guest || answers.len() == days.len(),
            "each of them counts: {mail:?}"
        );
        if is_guest && own.len() == mail.parts.len() {
            assert!(is_trusted, "nothing is wrong with it: {mail:?}");
        }
        // Nothing but their own line is another one.
        let before = events_of(&held);
        for (key, event) in events_of(&series) {
            let before = said_of(&before, key);
            let (mut was, mut is) = (people(before), people(event));
            assert_eq!(event.organizer(), before.organizer());
            assert_eq!(event.summary(), before.summary());
            let (own_before, own) = (was.remove(&who), is.remove(&who));
            assert_eq!(was, is, "somebody else's line: {mail:?}");
            if let Some(own) = own.filter(|_| who != mail.from) {
                // What they said of it themselves stays.
                let rights = |person: Attendee| (person.sent_by, person.delegated_to);
                let known = own_before.map(rights).unwrap_or_default();
                assert_eq!(rights(own), known, "{mail:?}");
            }
        }
        if is_trusted || mail.is_taken {
            let who = *PEOPLE.iter().find(|known| **known == who).unwrap();
            for part in &mail.parts {
                // Somebody else's answer is only one where nobody else is named.
                let is_meant = who == mail.from || part.lines.len() == 1;
                if is_meant && part.lines.iter().any(|line| line.who == who) {
                    let mut now = said_of(&invited, day(part)).clone();
                    now.insert(who);
                    invited.insert(day(part), now);
                }
            }
            held = *series;
            // The model has the same people everywhere.
            for (key, event) in events_of(&held) {
                let there: BTreeSet<_> = people(event).into_keys().collect();
                let model = said_of(&invited, key).iter().map(|who| (*who).to_owned());
                assert_eq!(there, model.collect(), "{key:?} {mail:?}");
            }
        }
    }
}

/// The user is told of all that somebody else said, and nobody has more by it than `before`.
fn gives_nothing(update: &Update, before: &BTreeSet<Right>, mail: &Mail, is_known: bool) {
    // Whatever is said gives nobody anything, and all of it is shown.
    let after = rights(&update.series);
    assert!(after.is_subset(before), "{after:?} {mail:?}");
    if ["REQUEST", "PUBLISH"].contains(&mail.method) && !is_known {
        let all = mail.parts.iter().flat_map(|part| &part.lines);
        for (who, by) in all.filter_map(|line| Some((line.who, line.sent_by?))) {
            let is_it = |claim: &Claim| matches!(claim, Claim::ActsFor { who: one, them } if email(one) == by && email(them) == who);
            let is_there = before.contains(&("for", who.into(), by.into()));
            assert!(
                is_there || update.claims.iter().any(is_it),
                "{by} for {who} {mail:?}"
            );
        }
    }
}

/// Somebody else holds it. The model: who that is, and whom they named in the last mail about the whole that was theirs.
fn the_organizer_alone_gives_rights(mails: &[Mail], is_known: bool) {
    let mut holder = is_known.then(|| BOSS.to_owned());
    let mut named: BTreeSet<&str> = BTreeSet::new();
    let mut held = is_known.then(|| Known::from(series(&daily(BOSS, &[ME, BOB]))));
    for (at, mail) in mails.iter().enumerate() {
        let of_whom = |part: &Part| part.organizer.map(|(who, _)| who);
        let is_theirs = |who: &str| holder.as_deref() == Some(who) || named.contains(who);
        let is_forged = !is_theirs(mail.from)
            && (held.is_some()
                || mail
                    .parts
                    .iter()
                    .all(|part| of_whom(part) != Some(mail.from)));
        let body = mail.write(at + 1, is_forged);
        let verdict = judge_known(mail.method, &body, mail.from, held.as_ref());
        let is_trusted = verdict.is_trusted();
        // Whatever was forged and taken before: what the organiser says next is newer.
        if holder.as_deref() == Some(mail.from) {
            let is_whole = ["REQUEST", "PUBLISH"].contains(&mail.method)
                && mail
                    .parts
                    .iter()
                    .all(|part| of_whom(part) == Some(mail.from));
            assert!(
                !is_whole || matches!(verdict, Verdict::Update(_)),
                "{mail:?} {verdict:?}"
            );
            assert_ne!(verdict, Verdict::Ignore(Ignored::Older), "{mail:?}");
        }
        if let Some(holder) = &holder {
            let may = holder == mail.from || named.contains(mail.from);
            assert!(may || !is_trusted, "{mail:?}");
        }
        let Verdict::Update(update) = verdict else {
            assert!(
                !matches!(verdict, Verdict::Answered { .. }),
                "the user holds nothing"
            );
            continue;
        };
        let organizer = update.series.any().unwrap().organizer();
        let now = organizer.map(|organizer| email(&organizer.address));
        assert_eq!(update.is_new, held.is_none());
        if held.is_some() {
            assert_eq!(now, holder, "a meeting keeps its organiser");
            assert_eq!(update.first_from, None);
        } else {
            assert_eq!(update.first_from.as_ref().map(email), now);
            assert!(!is_trusted || now.as_deref() == Some(mail.from));
        }
        let is_theirs = now.as_deref() == Some(mail.from);
        assert_eq!(is_theirs, update.sent_by == SentBy::Themselves);
        // Only the user says what the user answers.
        for event in update.series.events() {
            let mine = people(event).remove(ME);
            assert!(mine.is_none_or(|mine| mine.answer == Answer::NeedsAction));
        }
        let mut before = held
            .as_ref()
            .map(|held| rights(&held.series))
            .unwrap_or_default();
        // Whom the organiser named may do it already, also where the event that said so is gone.
        let known = named.iter().zip(holder.iter().cycle());
        before.extend(known.map(|(who, holder)| ("for", holder.clone(), (*who).to_owned())));
        if update.sent_by == SentBy::SomebodyElse {
            gives_nothing(&update, &before, mail, is_known);
        }
        if !(is_trusted || mail.is_taken) {
            continue;
        }
        // The model's own word on who is named now.
        let speaks = is_theirs && ["REQUEST", "PUBLISH"].contains(&mail.method);
        if speaks {
            if mail.parts.iter().any(|part| part.day.is_none()) {
                named.clear();
            }
            let lines = mail.parts.iter().filter_map(|part| part.organizer);
            named.extend(
                lines
                    .filter(|(who, _)| *who == mail.from)
                    .filter_map(|(_, by)| by),
            );
        }
        let delegates: BTreeSet<String> =
            update.delegates.iter().map(|one| email(&one.who)).collect();
        assert_eq!(
            delegates,
            named.iter().map(|who| (*who).to_owned()).collect(),
            "{mail:?}"
        );
        holder = now;
        if holder.is_none() {
            // Nobody holds it: from here on it is the user's own.
            return;
        }
        held = Some(Known {
            series: update.series,
            delegates: update.delegates,
        });
    }
}

/// A mail that comes, or one of the earlier ones once more.
#[derive(Debug, Clone)]
enum Step {
    New(Mail),
    /// By its number, counted round.
    Again(usize),
}

fn step() -> impl Strategy<Value = Step> {
    // The last day is none of the series: one can be added there.
    let mail = mail(BOSS, &[16, 17, 18, 25]).prop_map(|mut mail| {
        // More often the two who fight about it than anybody.
        if [ALICE, BOB, DESK].contains(&mail.from) {
            mail.from = BOSS;
        } else if mail.from == ME {
            mail.from = EVIL;
        }
        if ["REPLY", "COUNTER", "REFRESH", "DECLINECOUNTER"].contains(&mail.method) {
            mail.method = if mail.parts.len() > 1 {
                "CANCEL"
            } else {
                "REQUEST"
            };
        }
        for part in &mut mail.parts {
            part.organizer = Some((BOSS, None));
            part.lines.clear();
        }
        mail.is_on_time = true;
        Step::New(mail)
    });
    prop_oneof![3 => mail, 2 => any::<usize>().prop_map(Step::Again)]
}

/// What an occurrence is, for the user: whether it takes place, its title and its time.
fn shown(series: &Series, day: u8) -> [String; 3] {
    let time = format!("2026-12-{day}T10:00:00").parse().unwrap();
    let time = my_mail_ical::CalendarTime::Utc(time);
    let id = series.id_of(&time, &berlin());
    let found = id.and_then(|id| series.instance(id, &berlin()));
    let event = found
        .as_ref()
        .and_then(|found| series.event_of(found.source));
    match (found, event) {
        (Some(found), Some(event)) if event.status() != my_mail_ical::Status::Cancelled => [
            "on".to_owned(),
            event.summary(),
            format!("{:?}", found.time),
        ],
        _ => ["off".to_owned(), String::new(), String::new()],
    }
}

/// The user takes everything, forged or not, and old mail comes again at any time. The model: the same meeting where only
/// the organiser's own mails came, each once.
fn old_mail_changes_nothing(steps: &[Step], is_known: bool) {
    let first = || Known::from(series(&daily(BOSS, &[ME, BOB])));
    let mut held = is_known.then(first);
    let mut truth = is_known.then(first);
    let mut sent: Vec<(&Mail, String)> = Vec::new();
    // Cancellations of what was not there when they came. They can be news later, and say what the organiser said last.
    let mut early: BTreeSet<String> = BTreeSet::new();
    // To be read when it fails.
    let mut story = String::new();
    let take = |verdict: Verdict| match verdict {
        Verdict::Update(update) => Some(Known {
            series: update.series,
            delegates: update.delegates,
        }),
        _ => None,
    };
    for step in steps {
        let (mail, body, is_again) = match step {
            Step::New(mail) => {
                let body = mail.write(sent.len() + 1, mail.from != BOSS);
                sent.push((mail, body.clone()));
                (mail, body, false)
            }
            Step::Again(which) if !sent.is_empty() => {
                let (mail, body) = &sent[which % sent.len()];
                (*mail, body.clone(), true)
            }
            Step::Again(_) => continue,
        };
        let number = body.split("Mail ").nth(1).unwrap();
        let number = number.lines().next().unwrap();
        let parts = mail.parts.iter().map(|part| (part.day, part.is_later));
        let parts: Vec<_> = parts.collect();
        writeln!(story, "{number} {} {} {parts:?}", mail.from, mail.method).unwrap();
        let now = take(judge_known(mail.method, &body, mail.from, held.as_ref()));
        if mail.from == BOSS && !is_again {
            let verdict = judge_known(mail.method, &body, mail.from, truth.as_ref());
            if verdict == Verdict::Ignore(Ignored::NotInCalendar) {
                early.insert(body.clone());
            }
            let new = take(verdict);
            if let (Some(before), Some(new)) = (&truth, &new) {
                let after = now.as_ref().or(held.as_ref()).unwrap();
                for day in mail.parts.iter().filter_map(|part| part.day) {
                    let [was, right, is] =
                        [before, new, after].map(|known| shown(&known.series, day));
                    // What they say of a day is so for the user too, whatever was forged before.
                    assert!(
                        was == right || is == right,
                        "{day}: {is:?}, and they say {right:?}:\n{story}"
                    );
                }
            }
            truth = new.or(truth);
        }
        let Some(now) = now else {
            continue;
        };
        if mail.from == BOSS
            && is_again
            && !early.contains(&body)
            && let (Some(held), Some(truth)) = (&held, &truth)
        {
            for day in 15..=26 {
                let [was, is, right] =
                    [&held.series, &now.series, &truth.series].map(|series| shown(series, day));
                for at in 0..3 {
                    assert!(
                        is[at] == was[at] || is[at] == right[at],
                        "{day}: {was:?} {is:?}, and they said {right:?}:\n{story}"
                    );
                }
            }
        }
        held = Some(now);
    }
}

/// Whoever leaves out who holds the meeting is believed only when it is their own, and it stays theirs.
#[test]
fn a_change_without_an_organizer() {
    let held = series(&daily(BOSS, &[ME]));
    let body = part("DTSTART:20261216T100000Z");
    let from = |who| judge("REQUEST", &body, who, Some(held.clone()));
    assert_eq!(from(EVIL), Verdict::Ignore(Ignored::NotTheOrganizer));
    let Verdict::Update(update) = from(BOSS) else {
        panic!("it is theirs")
    };
    let organizer = update.series.any().unwrap().organizer().unwrap();
    assert_eq!(email(&organizer.address), BOSS);
}

/// Bob sends somebody in his place, and then Alice answers in his name. RFC 5546 lets only Bob say who comes instead of him
/// (3.2.3), so what he said stays until he says otherwise, also when the user takes the answer: they see it with both.
#[test]
fn an_answer_in_somebodys_name_leaves_whom_they_sent() {
    let line = |to| Line {
        who: BOB,
        answer: "NEEDS-ACTION",
        sent_by: None,
        to,
        from: None,
    };
    let part = |day, lines| Part {
        day,
        is_later: false,
        organizer: Some((ME, None)),
        lines,
    };
    let mail = |from, parts| Mail {
        from,
        method: "REPLY",
        parts,
        form: 0,
        is_taken: true,
        is_on_time: false,
    };
    for day in [None, Some(16)] {
        let sends = vec![part(None, vec![]), part(Some(16), vec![line(Some(ME))])];
        let mails = [
            mail(BOB, sends),
            mail(ALICE, vec![part(day, vec![line(None)])]),
        ];
        answers_keep_to_their_sender(&mails);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn whoever_answers_changes_their_own_line(mails in prop::collection::vec(mail(ME, &[16, 17, 18]), 1..5)) {
        answers_keep_to_their_sender(&mails);
    }

    #[test]
    fn whoever_does_not_hold_it_gives_no_rights(
        mails in prop::collection::vec(mail(BOSS, &[16, 17, 18]), 1..5),
        is_known in any::<bool>(),
    ) {
        the_organizer_alone_gives_rights(&mails, is_known);
    }

    #[test]
    fn what_the_organizer_said_last_holds(
        steps in prop::collection::vec(step(), 2..9),
        is_known in any::<bool>(),
    ) {
        old_mail_changes_nothing(&steps, is_known);
    }
}

/// What `steps` leave in the calendar, each a version, its method, its sender and what it says; every one is taken, but the
/// last is an old mail of the organiser and is no news. The calendar is written and read again in between.
fn an_old_mail_after(steps: &[(u8, &str, &str, String)]) -> Series {
    let mut held: Option<Known> = None;
    for (at, (version, method, from, body)) in steps.iter().enumerate() {
        let version = format!("SEQUENCE:{version}\nDTSTAMP:2026120{version}T000000Z");
        let body = body
            .replace("SEQUENCE:0\nDTSTAMP:20261202T000000Z", &version)
            .replace("DTSTAMP:20261201T000000Z", &version);
        let verdict = judge_known(method, &body, from, held.as_ref());
        if at + 1 == steps.len() {
            assert_eq!(verdict, Verdict::Ignore(Ignored::Older), "{body}");
            break;
        }
        let Verdict::Update(update) = verdict else {
            panic!("{at}: {verdict:?}")
        };
        let text = update.series.to_calendar().to_text();
        let series = Calendar::read(text.as_bytes()).unwrap().series.remove(0);
        held = Some(Known {
            series,
            delegates: update.delegates,
        });
    }
    held.unwrap().series
}

/// The user took a forged mail. What the organiser said before that is still no news when it comes once more.
#[test]
fn an_old_mail_stays_old_after_a_forged_one() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}");
    let whole = daily(BOSS, &[ME]);
    let one = one(17, &line);
    let later = one.replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:");
    let say = |version, method, from, body: &String| (version, method, from, body.clone());
    // A forged series takes the place of a change.
    an_old_mail_after(&[
        say(1, "REQUEST", BOSS, &whole),
        say(5, "REQUEST", BOSS, &one),
        say(9, "REQUEST", EVIL, &whole),
        say(2, "REQUEST", BOSS, &one),
    ]);
    // A forged change where there was none.
    an_old_mail_after(&[
        say(5, "REQUEST", BOSS, &whole),
        say(9, "REQUEST", EVIL, &one),
        say(2, "REQUEST", BOSS, &one),
    ]);
    // A forged range takes the place of a day that was called off; a second forged one changes nothing about it.
    let held = an_old_mail_after(&[
        say(1, "REQUEST", BOSS, &whole),
        say(5, "CANCEL", BOSS, &one),
        say(8, "REQUEST", EVIL, &later),
        say(9, "REQUEST", EVIL, &whole),
        say(2, "REQUEST", BOSS, &one),
    ]);
    // Nobody is told what we remember.
    let sent = held.to_request("2026-12-10T00:00:00Z".parse().unwrap());
    assert!(!sent.to_text().contains("X-MY-MAIL"));
    // And nobody can say it for the organiser.
    let mark = "X-MY-MAIL-PROVED:20261217T100000Z/99/99980101T000000Z\nX-MY-MAIL-PROVED:-/99/99980101T000000Z";
    let forged = whole.replace("BEGIN:VEVENT", &format!("BEGIN:VEVENT\n{mark}"));
    let Verdict::Update(update) = judge("REQUEST", &forged, EVIL, None) else {
        panic!("an invitation")
    };
    let known = Known {
        series: update.series,
        delegates: update.delegates,
    };
    let verdict = judge_known("REQUEST", &one, BOSS, Some(&known));
    assert!(matches!(verdict, Verdict::Update(_)), "{verdict:?}");
}

/// All later ones are called off together: also where they were changed together from the same day on. What was said since of
/// the first one alone stays.
#[test]
fn a_cancelled_range_is_cancelled_whole() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}");
    let one = |version: u8| {
        one(17, &format!("SUMMARY:Mail {version}\n{line}"))
            .replace("SEQUENCE:0", &format!("SEQUENCE:{version}"))
            .replace("20261202", &format!("2026120{version}"))
    };
    let later =
        |version| one(version).replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:");
    let whole = daily(BOSS, &[ME]);
    for (there, days) in [
        (vec![], ["on", "off", "off"]),
        (vec![later(3)], ["on", "off", "off"]),
        (vec![one(3)], ["on", "off", "off"]),
        (vec![one(3), later(4)], ["on", "off", "off"]),
        (vec![one(6)], ["on", "on", "off"]),
        (vec![one(6), later(4)], ["on", "on", "off"]),
    ] {
        let held = series(&format!("{whole}\n{}", there.join("\n")));
        let verdict = judge("CANCEL", &later(5), BOSS, Some(held));
        let Verdict::Update(update) = verdict else {
            panic!("{there:?} {verdict:?}")
        };
        let is = [16, 17, 18].map(|day| shown(&update.series, day)[0].clone());
        assert_eq!(is, days, "{there:?}");
    }
}

/// All from the 16th on are called off, and there is none on the 16th: the user was invited to the 17th alone, or the series
/// leaves the 16th out. The later ones don't take place all the same, and an invitation to one that comes late is no news.
#[test]
fn a_range_is_called_off_from_a_day_that_is_not_there() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}");
    let one = |day, version: u8| {
        one(day, &format!("SUMMARY:Mail {version}\n{line}"))
            .replace("SEQUENCE:0", &format!("SEQUENCE:{version}"))
            .replace("20261202", &format!("2026120{version}"))
            + "\n"
    };
    let off = one(16, 5).replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:");
    let whole = daily(BOSS, &[ME]);
    let without =
        |days: &str| whole.replace("DTSTART:", &format!("EXDATE:{days}\nDTSTART:")) + "\n";
    let gap = without("20261216T100000Z");
    for (there, days) in [
        (one(17, 1), ["off", "off", "off"]),
        (one(17, 1) + &one(18, 1), ["off", "off", "off"]),
        // They said it after the cancellation.
        (one(17, 6), ["off", "on", "off"]),
        (one(17, 6) + &one(18, 1), ["off", "on", "off"]),
        // The 15th alone is before all of it.
        (gap.clone(), ["off", "off", "off"]),
        (gap.clone() + &one(17, 1), ["off", "off", "off"]),
        (gap.clone() + &one(17, 6), ["off", "on", "off"]),
        (gap + &one(18, 6), ["off", "off", "on"]),
        (
            without("20261216T100000Z,20261217T100000Z") + &one(18, 1),
            ["off", "off", "off"],
        ),
    ] {
        let had_first = there.contains("RRULE");
        let verdict = judge("CANCEL", &off, BOSS, Some(series(&there)));
        let Verdict::Update(update) = verdict else {
            panic!("{there} {verdict:?}")
        };
        let is = |series: &Series| [16, 17, 18].map(|day| shown(series, day)[0].clone());
        assert_eq!(is(&update.series), days, "{there}");
        let first = if had_first { "on" } else { "off" };
        assert_eq!(shown(&update.series, 15)[0], first, "{there}");
        // Said once more it changes nothing, and what was sent before it is late.
        let held = update.series;
        for (method, body) in [
            ("CANCEL", off.clone()),
            ("REQUEST", one(18, 2)),
            ("REQUEST", one(20, 2)),
        ] {
            let after = match judge(method, &body, BOSS, Some(held.clone())) {
                Verdict::Update(update) => update.series,
                _ => held.clone(),
            };
            assert_eq!(is(&after), days, "{there} {body}");
            assert_eq!(shown(&after, 20)[0], "off", "{there} {body}");
        }
    }
    // Where nothing is later, nothing is there.
    for held in [
        one(15, 1),
        without("20261216T100000Z").replace("COUNT=9", "COUNT=2"),
    ] {
        let verdict = judge("CANCEL", &off, BOSS, Some(series(&held)));
        assert_eq!(verdict, Verdict::Ignore(Ignored::NotInCalendar), "{held}");
    }
}

/// As a random run found it on 24 December 2026: the user was invited to the 17th alone, then all from the 16th on were called
/// off, and that was taken for no news. Only when a forged series had come and the cancellation came once more was the 17th off.
#[test]
fn a_cancelled_range_that_was_no_news_until_a_forged_series_came() {
    let part = |day, is_later| Part {
        day,
        is_later,
        organizer: Some((BOSS, None)),
        lines: vec![],
    };
    let mail = |from, method, parts| {
        Step::New(Mail {
            from,
            method,
            parts,
            form: 0,
            is_taken: false,
            is_on_time: true,
        })
    };
    let (single, all_from) = (|day| part(Some(day), false), |day| part(Some(day), true));
    let forged = || mail(EVIL, "REQUEST", vec![part(None, false)]);
    let steps = [
        mail(BOSS, "REQUEST", vec![single(17), single(25)]),
        mail(BOSS, "CANCEL", vec![single(25), all_from(16)]),
        forged(),
        Step::Again(1),
    ];
    old_mail_changes_nothing(&steps, false);
    // What the run had before it was made short.
    let steps = [
        mail(BOSS, "PUBLISH", vec![all_from(25), single(17), single(25)]),
        forged(),
        mail(BOSS, "CANCEL", vec![all_from(25), all_from(16)]),
        Step::Again(2),
        forged(),
        Step::Again(2),
    ];
    old_mail_changes_nothing(&steps, false);
}

/// Whom the organiser named stays named when a forged series takes the place of where it was said.
#[test]
fn who_was_named_stays_named_after_a_forged_series() {
    let part = |day, by| Part {
        day,
        is_later: false,
        organizer: Some((BOSS, by)),
        lines: vec![],
    };
    let mail = |from, part| Mail {
        from,
        method: "REQUEST",
        parts: vec![part],
        form: 0,
        is_taken: true,
        is_on_time: false,
    };
    let mails = [
        mail(BOSS, part(Some(16), Some(ALICE))),
        mail(BOB, part(None, None)),
        mail(BOB, part(None, Some(ALICE))),
    ];
    the_organizer_alone_gives_rights(&mails, true);
}

/// The organiser's mail about the series brings along a day they changed before, and their program counts anew after it.
#[test]
fn a_day_that_comes_along_stays_and_numbers_can_begin_anew() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}");
    let numbered = |body: String, sequence: u8, day: u8| {
        body.replace("SEQUENCE:0", &format!("SEQUENCE:{sequence}"))
            .replace("20261202", &format!("202612{day:02}"))
    };
    let whole = |sequence, day| {
        let lines = format!(
            "DTSTART:20261215T100000Z\nDTEND:20261215T110000Z\nRRULE:FREQ=DAILY;COUNT=9\n{line}"
        );
        numbered(part(&lines), sequence, day)
    };
    let one = |name: &str, sequence, day| {
        numbered(one(17, &format!("SUMMARY:{name}\n{line}")), sequence, day)
    };
    let mut held = Known::from(series(&(whole(1, 1) + &one("First", 2, 2))));
    for (body, is_news, title) in [
        (whole(5, 5) + &one("First", 2, 2), true, "First"),
        (one("Third", 0, 9), true, "Third"),
        // Sent before that one, and late.
        (one("Second", 0, 8), false, "Third"),
        (one("Fourth", 1, 10), true, "Fourth"),
    ] {
        match judge_known("REQUEST", &body, BOSS, Some(&held)) {
            Verdict::Update(update) => {
                assert!(is_news, "{body}");
                held = Known::from(update.series);
            }
            verdict => assert_eq!((is_news, verdict), (false, Verdict::Ignore(Ignored::Older))),
        }
        assert_eq!(shown(&held.series, 17)[1], title);
    }
}

/// A forged day stands in a range the organiser changed last. Their older cancellation does not call the day off.
#[test]
fn an_old_cancellation_stays_old_in_a_later_range() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}");
    let whole = part(&format!(
        "DTSTART:20261215T100000Z\nDTEND:20261215T110000Z\nRRULE:FREQ=DAILY;COUNT=9\n{line}"
    ));
    let later =
        |day| one(day, &line).replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:");
    let cancel = (3, "CANCEL", BOSS, whole.clone());
    for steps in [
        vec![
            (1, "REQUEST", EVIL, whole.clone()),
            cancel.clone(),
            (4, "REQUEST", BOSS, later(17)),
            (9, "REQUEST", EVIL, one(18, &line) + &whole),
        ],
        // The nearest range is not the last word.
        vec![
            (1, "REQUEST", EVIL, whole.clone()),
            (2, "REQUEST", EVIL, later(18)),
            cancel.clone(),
            (4, "REQUEST", BOSS, later(16)),
            (9, "REQUEST", EVIL, one(18, &line)),
        ],
    ] {
        let mut held: Option<Known> = None;
        for (version, method, from, body) in steps.iter().chain([&cancel]) {
            let version = format!("SEQUENCE:{version}\nDTSTAMP:2026120{version}T000000Z");
            let body = body.replace("SEQUENCE:0\nDTSTAMP:20261202T000000Z", &version);
            let before = held.as_ref().map(|known| shown(&known.series, 18));
            let is_again = before.is_some()
                && *from == BOSS
                && held.as_ref().is_some_and(|known| {
                    known.series.to_calendar().to_text().contains("SEQUENCE:9")
                });
            if let Verdict::Update(update) = judge_known(method, &body, from, held.as_ref()) {
                held = Some(Known {
                    series: update.series,
                    delegates: update.delegates,
                });
            }
            if is_again {
                let now = held.as_ref().map(|known| shown(&known.series, 18));
                assert_eq!(now, before);
                assert_eq!(now.unwrap()[0], "on");
            }
        }
    }
}

/// What an event no longer shows is remembered: a day that was added, one called off in a range, numbers from before.
#[test]
fn what_no_event_shows_is_not_forgotten() {
    let line = format!("ORGANIZER:mailto:{BOSS}\nATTENDEE:mailto:{ME}");
    let whole = part(&format!(
        "DTSTART:20261215T100000Z\nDTEND:20261215T110000Z\nRRULE:FREQ=DAILY;COUNT=9\n{line}"
    ));
    let one = one(17, &line);
    let later = one.replace("RECURRENCE-ID:", "RECURRENCE-ID;RANGE=THISANDFUTURE:");
    let added = part(&format!("DTSTART:20270115T100000Z\n{line}"));
    for (steps, (method, sequence, stamp, body)) in [
        // The added day is gone with a forged series.
        (
            vec![("ADD", BOSS, 3, 3, &added), ("REQUEST", EVIL, 9, 9, &whole)],
            ("ADD", 3, 3, &added),
        ),
        // Called off alone when everything was, and then on again with the others.
        (
            vec![
                ("CANCEL", EVIL, 1, 2, &one),
                ("CANCEL", BOSS, 2, 3, &whole),
                ("CANCEL", BOSS, 3, 4, &one),
                ("REQUEST", BOSS, 4, 5, &later),
            ],
            ("CANCEL", 3, 4, &one),
        ),
        // The series has a lower number than the day had.
        (
            vec![
                ("REQUEST", BOSS, 8, 3, &one),
                ("REQUEST", BOSS, 3, 5, &whole),
            ],
            ("REQUEST", 8, 3, &one),
        ),
    ] {
        let write = |body: &str, sequence: i32, stamp: i32| {
            body.replace("SEQUENCE:0", &format!("SEQUENCE:{sequence}"))
                .replace("DTSTAMP:20261202", &format!("DTSTAMP:2026120{stamp}"))
        };
        let mut held = Known::from(series(&daily(BOSS, &[ME])));
        for (method, from, sequence, stamp, body) in steps {
            let body = write(body, sequence, stamp);
            if let Verdict::Update(update) = judge_known(method, &body, from, Some(&held)) {
                held = Known {
                    series: update.series,
                    delegates: update.delegates,
                };
            }
        }
        let body = write(body, sequence, stamp);
        let verdict = judge_known(method, &body, BOSS, Some(&held));
        assert!(matches!(verdict, Verdict::Ignore(_)), "{body} {verdict:?}");
    }
}
