//! Faults a review found, each as somebody would meet it: a claim taken for a fact, an occurrence at the wrong hour, a file
//! that takes for ever, a line that is lost.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use common::{at, berlin, series, times, window};
use my_mail_ical::{
    Address, Answer, Budget, Calendar, Claim, Contact, Delegate, Email, Ignored, Known, Message,
    Parties, SentBy, Series, Status, Verdict, meeting_service,
};

const ME: &str = "me@example.org";
const BOSS: &str = "boss@example.org";
const EVIL: &str = "evil@example.net";

fn message(method: &str, body: &str) -> Message {
    let text = format!("BEGIN:VCALENDAR\nMETHOD:{method}\n{body}\nEND:VCALENDAR");
    Message::read(text.as_bytes()).unwrap().unwrap()
}

fn held(body: &str) -> Series {
    let text = format!("BEGIN:VCALENDAR\n{body}\nEND:VCALENDAR");
    Calendar::read(text.as_bytes()).unwrap().series.remove(0)
}

fn judge(message: &Message, from: &str, held: Option<&Series>) -> Verdict {
    judge_known(message, from, held.cloned().map(Known::from).as_ref())
}

fn judge_known(message: &Message, from: &str, held: Option<&Known>) -> Verdict {
    let me = [Address::mailbox(ME)];
    let from = Address::mailbox(from);
    let zone = berlin();
    let parties = Parties {
        me: &me,
        from: &from,
        zone: &zone,
    };
    let mut verdicts: Vec<_> = message.judge(parties, |_| held.cloned()).collect();
    assert_eq!(verdicts.len(), 1);
    verdicts.remove(0)
}

fn acts_for(who: &str, them: &str) -> Claim {
    Claim::ActsFor {
        who: Address::mailbox(who),
        them: Address::mailbox(them),
    }
}

fn updated(verdict: Verdict) -> my_mail_ical::Update {
    match verdict {
        Verdict::Update(update) => *update,
        other => panic!("{other:?}"),
    }
}

/// Without a limit in our code these would take hours. A slow machine without optimisation takes some seconds with it.
fn soon<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let done = work();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(20), "{what} took {took:?}");
    done
}

/// The user's own meeting with Bob.
const OWN: &str = "BEGIN:VEVENT\nUID:1\nDTSTAMP:20261201T000000Z\nDTSTART:20261215T100000Z\nDTEND:20261215T110000Z\n\
    ORGANIZER:mailto:me@example.org\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:bob@example.org\nEND:VEVENT";

/// Five days at ten, held by the boss.
fn daily(sequence: u32, stamp: &str, more: &str) -> String {
    format!(
        "BEGIN:VEVENT\nUID:1\nSEQUENCE:{sequence}\nDTSTAMP:{stamp}\nDTSTART;TZID=Europe/Berlin:20261215T100000\n\
         DTEND;TZID=Europe/Berlin:20261215T110000\nRRULE:FREQ=DAILY;COUNT=5\nORGANIZER:mailto:boss@example.org\n\
         ATTENDEE;RSVP=TRUE:mailto:me@example.org\n{more}END:VEVENT\n"
    )
}

/// One of them at another hour.
fn moved(day: u8, hour: u8, sequence: u32, stamp: &str) -> String {
    format!(
        "BEGIN:VEVENT\nUID:1\nSEQUENCE:{sequence}\nDTSTAMP:{stamp}\n\
         RECURRENCE-ID;TZID=Europe/Berlin:202612{day}T100000\nDTSTART;TZID=Europe/Berlin:202612{day}T{hour:02}0000\n\
         DTEND;TZID=Europe/Berlin:202612{day}T{:02}0000\nORGANIZER:mailto:boss@example.org\n\
         ATTENDEE:mailto:me@example.org\nEND:VEVENT\n",
        hour + 1
    )
}

const FIRST: &str = "20261201T000000Z";
const SECOND: &str = "20261203T000000Z";

fn reply(attendee: &str, from: &str, held: &Series) -> (Series, my_mail_ical::FromAttendee) {
    let body = format!(
        "BEGIN:VEVENT\nUID:1\nDTSTAMP:20261202T000000Z\nORGANIZER:mailto:me@example.org\n{attendee}\nEND:VEVENT"
    );
    match judge(&message("REPLY", &body), from, Some(held)) {
        Verdict::Answered {
            mut answers,
            series,
        } => {
            assert_eq!(answers.len(), 1);
            (*series, answers.remove(0))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_answer_that_says_who_may_send_it_proves_nothing() {
    let own = held(OWN);
    let (_, answer) = reply(
        "ATTENDEE;PARTSTAT=DECLINED;SENT-BY=\"mailto:evil@example.net\":mailto:bob@example.org",
        EVIL,
        &own,
    );
    assert_eq!(answer.sent_by, SentBy::SomebodyElse);
    assert_eq!(answer.claims, [acts_for(EVIL, "bob@example.org")]);
    // What the event has is no better: whoever wrote it there, it was not proved.
    let known = held(&OWN.replace("ATTENDEE;", "ATTENDEE;SENT-BY=\"mailto:desk@example.org\";"));
    let (_, answer) = reply(
        "ATTENDEE;PARTSTAT=DECLINED:mailto:bob@example.org",
        "desk@example.org",
        &known,
    );
    assert_eq!(answer.sent_by, SentBy::SomebodyElse);
}

#[test]
fn who_says_that_they_come_for_somebody_is_still_a_stranger() {
    let own = held(OWN);
    let (after, answer) = reply(
        "ATTENDEE;PARTSTAT=ACCEPTED;DELEGATED-FROM=\"mailto:bob@example.org\":mailto:evil@example.net",
        EVIL,
        &own,
    );
    assert!(answer.is_uninvited);
    assert_eq!(
        answer.claims,
        [Claim::ComesFor {
            who: Address::mailbox(EVIL),
            them: Address::mailbox("bob@example.org")
        }]
    );
    // Nothing of what they said about themselves counts as known the next time.
    let (_, again) = reply(
        "ATTENDEE;PARTSTAT=DECLINED;SENT-BY=\"mailto:evil@example.net\":mailto:bob@example.org",
        EVIL,
        &after,
    );
    assert_eq!(again.sent_by, SentBy::SomebodyElse);
    // When Bob said it first, that is said; who comes was still never invited, and the user lets them in.
    let (after, _) = reply(
        "ATTENDEE;PARTSTAT=DELEGATED;DELEGATED-TO=\"mailto:cem@example.org\":mailto:bob@example.org",
        "bob@example.org",
        &own,
    );
    let (_, answer) = reply(
        "ATTENDEE;PARTSTAT=ACCEPTED;DELEGATED-FROM=\"mailto:bob@example.org\":mailto:cem@example.org",
        "cem@example.org",
        &after,
    );
    assert!(answer.is_uninvited);
    assert_eq!(answer.instead_of, Some(Address::mailbox("bob@example.org")));
}

#[test]
fn a_new_invitation_that_says_who_may_send_it_proves_nothing() {
    let body = daily(0, FIRST, "").replace(
        "ORGANIZER:",
        "ORGANIZER;SENT-BY=\"mailto:evil@example.net\":",
    );
    let update = updated(judge(&message("REQUEST", &body), EVIL, None));
    assert_eq!(update.sent_by, SentBy::SomebodyElse);
    assert_eq!(update.claims, [acts_for(EVIL, BOSS)]);
    // Nor is it known once the user has taken the invitation.
    let mine = update.series;
    let change = daily(1, SECOND, "SUMMARY:x\n").replace(
        "ORGANIZER:",
        "ORGANIZER;SENT-BY=\"mailto:evil@example.net\":",
    );
    let verdict = judge(&message("REQUEST", &change), EVIL, Some(&mine));
    assert!(!verdict.is_trusted());
    assert_eq!(updated(verdict).sent_by, SentBy::SomebodyElse);
    // Only the organiser says who acts for them; from then on it is known.
    let verdict = judge(&message("REQUEST", &change), BOSS, Some(&mine));
    assert!(verdict.is_trusted());
    let update = updated(verdict);
    assert_eq!(update.delegates.len(), 1);
    let next = message("REQUEST", &daily(2, SECOND, "SUMMARY:y\n"));
    let known = |delegates: Vec<Delegate>| {
        Some(Known {
            series: update.series.clone(),
            delegates,
        })
    };
    let verdict = judge_known(&next, EVIL, known(update.delegates.clone()).as_ref());
    assert!(verdict.is_trusted());
    let after = updated(verdict);
    assert_eq!(after.sent_by, SentBy::TheirDelegate);
    assert_eq!(after.delegates, update.delegates);
    // It is known from what is kept beside the event, not from the event.
    assert!(!judge_known(&next, EVIL, known(Vec::new()).as_ref()).is_trusted());
    // The organiser writes without naming anybody: from then on nobody acts for them.
    let verdict = judge_known(&next, BOSS, known(update.delegates.clone()).as_ref());
    assert_eq!(updated(verdict).delegates, []);
}

#[test]
fn only_what_is_known_is_done_without_the_user() {
    let own = held(OWN);
    let trusted = |method: &str, attendee: &str, from: &str| {
        let body = format!(
            "BEGIN:VEVENT\nUID:1\nDTSTAMP:20261202T000000Z\nDTSTART:20261215T100000Z\nDTEND:20261215T110000Z\n\
             ORGANIZER:mailto:me@example.org\n{attendee}\nEND:VEVENT"
        );
        judge(&message(method, &body), from, Some(&own)).is_trusted()
    };
    for method in ["REPLY", "COUNTER", "REFRESH"] {
        let bob = "ATTENDEE;PARTSTAT=ACCEPTED:mailto:bob@example.org";
        assert!(trusted(method, bob, "bob@example.org"), "{method}");
        assert!(!trusted(method, bob, EVIL), "{method}");
        let stranger = "ATTENDEE;PARTSTAT=ACCEPTED:mailto:evil@example.net";
        assert!(!trusted(method, stranger, EVIL), "{method}");
    }
    assert!(!Verdict::Ignore(Ignored::Known).is_trusted());
}

#[test]
fn a_changed_one_that_comes_again_unchanged_stays() {
    let mine = held(&(daily(1, FIRST, "") + &moved(16, 15, 1, FIRST)));
    let expected = [
        "12-15 10:00-11:00",
        "12-16 15:00-16:00",
        "12-17 10:00-11:00",
    ];
    assert_eq!(times(&mine, "2026-12-15", "2026-12-18"), expected);
    for sequence in [0, 1] {
        let renamed = daily(2, SECOND, "SUMMARY:renamed\n") + &moved(16, 15, sequence, FIRST);
        let update = updated(judge(&message("REQUEST", &renamed), BOSS, Some(&mine)));
        assert_eq!(times(&update.series, "2026-12-15", "2026-12-18"), expected);
        assert!(update.differences.summary);
    }
    // One that is newer in the calendar than the mail about the series stays as it is there.
    let newer = held(&(daily(1, FIRST, "") + &moved(16, 17, 3, "20261204T000000Z")));
    let late = daily(2, SECOND, "") + &moved(16, 15, 1, FIRST);
    let update = updated(judge(&message("REQUEST", &late), BOSS, Some(&newer)));
    assert_eq!(
        times(&update.series, "2026-12-16", "2026-12-17"),
        ["12-16 17:00-18:00"]
    );
}

fn office(offset: &str) -> String {
    format!(
        "BEGIN:VTIMEZONE\nTZID:Office\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:{offset}\n\
         TZOFFSETTO:{offset}\nEND:STANDARD\nEND:VTIMEZONE\n"
    )
}

#[test]
fn the_zones_of_both_sides_stay() {
    // A name of any letters, as it is written where a zone is described and beside a time.
    for (there, beside) in [
        ("Office", "Office"),
        (r"Main\, Office", r#""Main, Office""#),
        (r"Main\, Office", r"Main\, Office"),
    ] {
        both_zones_stay(there, beside);
    }
}

fn both_zones_stay(there: &str, beside: &str) {
    let office = |offset| office(offset).replace("Office", there);
    let in_office = |text: String| text.replace("Europe/Berlin", beside);
    let mine = office("-0800")
        + &in_office(daily(1, FIRST, ""))
        + &in_office(moved(16, 8, 5, "20261209T000000Z"));
    let mine = held(&mine);
    let one = ["12-16 17:00-18:00"];
    assert_eq!(times(&mine, "2026-12-16", "2026-12-17"), one);
    // The series comes in UTC now, without that zone; or with another one of the same name.
    let utc = daily(2, SECOND, "")
        .replace(";TZID=Europe/Berlin", "")
        .replace("T100000", "T180000Z")
        .replace("T110000", "T190000Z");
    let other = office("+0900") + &in_office(daily(2, SECOND, ""));
    for (came, first) in [
        (utc, "12-15 19:00-20:00"),
        (other.clone(), "12-15 02:00-03:00"),
    ] {
        let update = updated(judge(&message("REQUEST", &came), BOSS, Some(&mine)));
        let after = update.series;
        // As it is stored and read again, too.
        let text = after.to_calendar().to_text();
        let again = Calendar::read(text.as_bytes()).unwrap().series.remove(0);
        for series in [after, again] {
            // Beside that of the new series on that day, where it is at another hour now.
            assert!(
                times(&series, "2026-12-16", "2026-12-17").contains(&one[0].to_owned()),
                "{beside}"
            );
            assert_eq!(
                times(&series, "2026-12-15", "2026-12-16")[0],
                first,
                "{beside}"
            );
        }
    }
}

#[test]
fn a_date_is_added_in_the_zone_of_its_message() {
    for mine in [
        daily(1, FIRST, ""),
        office("+0900") + &daily(1, FIRST, "").replace("Europe/Berlin", "Office"),
    ] {
        let added = office("-0800")
            + "BEGIN:VEVENT\nUID:1\nSEQUENCE:2\nDTSTAMP:20261209T000000Z\nDTSTART;TZID=Office:20261221T080000\n\
               ORGANIZER:mailto:boss@example.org\nEND:VEVENT";
        let update = updated(judge(&message("ADD", &added), BOSS, Some(&held(&mine))));
        let text = update.series.to_calendar().to_text();
        let again = Calendar::read(text.as_bytes()).unwrap().series.remove(0);
        for series in [update.series, again] {
            assert_eq!(
                times(&series, "2026-12-21", "2026-12-22"),
                ["12-21 17:00-17:00"]
            );
        }
    }
    // An occurrence is meant in the zone of the message that names it.
    let mine = held(&daily(1, FIRST, ""));
    let cancelled = office("-0800")
        + "BEGIN:VEVENT\nUID:1\nSEQUENCE:1\nDTSTAMP:20261209T000000Z\nRECURRENCE-ID;TZID=Office:20261216T010000\n\
           ORGANIZER:mailto:boss@example.org\nEND:VEVENT";
    let update = updated(judge(&message("CANCEL", &cancelled), BOSS, Some(&mine)));
    assert_eq!(statuses(&update.series), [false, true, false, false, false]);
}

/// Which of the five are cancelled.
fn statuses(series: &Series) -> Vec<bool> {
    series
        .expand(&window("2026-12-15", "2026-12-21"))
        .instances
        .iter()
        .map(|one| series.event_of(one.source).unwrap().status() == Status::Cancelled)
        .collect()
}

#[test]
fn from_one_on_cancelled_is_cancelled_to_the_end() {
    let mine = held(&(daily(1, FIRST, "") + &moved(18, 15, 1, FIRST)));
    let from = |sequence: u32| {
        format!(
            "BEGIN:VEVENT\nUID:1\nSEQUENCE:{sequence}\nDTSTAMP:{SECOND}\n\
             RECURRENCE-ID;RANGE=THISANDFUTURE;TZID=Europe/Berlin:20261217T100000\nORGANIZER:mailto:boss@example.org\nEND:VEVENT"
        )
    };
    let update = updated(judge(&message("CANCEL", &from(2)), BOSS, Some(&mine)));
    assert_eq!(statuses(&update.series), [false, false, true, true, true]);
    // One that was changed after that is not meant.
    let newer = held(&(daily(1, FIRST, "") + &moved(18, 15, 3, "20261205T000000Z")));
    let update = updated(judge(&message("CANCEL", &from(2)), BOSS, Some(&newer)));
    assert_eq!(statuses(&update.series), [false, false, true, false, true]);
}

#[test]
fn an_older_cancellation_does_nothing() {
    let mine = held(&(daily(4, SECOND, "") + &moved(16, 15, 5, SECOND)));
    for body in [
        daily(3, SECOND, ""),
        daily(4, FIRST, ""),
        moved(16, 15, 4, SECOND),
        moved(16, 15, 5, FIRST),
        moved(17, 15, 3, SECOND),
    ] {
        assert_eq!(
            judge(&message("CANCEL", &body), BOSS, Some(&mine)),
            Verdict::Ignore(Ignored::Older),
            "{body}"
        );
    }
}

#[test]
fn nobody_else_writes_the_users_answer_or_reminders() {
    let alarm =
        "BEGIN:VALARM\nACTION:AUDIO\nATTACH:https://example.net/loud\nTRIGGER:-PT5M\nEND:VALARM\n";
    let answered = |sequence, stamp| {
        daily(sequence, stamp, alarm).replace("RSVP=TRUE", "RSVP=TRUE;PARTSTAT=ACCEPTED")
            + &moved(16, 15, sequence, stamp)
                .replace("ATTENDEE:", "ATTENDEE;PARTSTAT=ACCEPTED:")
                .replace("END:VEVENT", &format!("{alarm}END:VEVENT"))
    };
    let mine = held(&daily(1, FIRST, ""));
    for (sequence, stamp, mine) in [(0, FIRST, None), (2, SECOND, Some(&mine))] {
        let request = message("REQUEST", &answered(sequence, stamp));
        let update = updated(judge(&request, BOSS, mine));
        for event in update.series.events() {
            assert_eq!(event.attendees()[0].answer, Answer::NeedsAction);
            assert_eq!(event.alarms(), []);
        }
        assert!(update.asks);
        assert_eq!(update.claims, [Claim::AnsweredForTheUser(Answer::Accepted)]);
        // Her list can be behind the user's own: news of a meeting that is there waits for nobody because of that.
        assert_eq!(
            Verdict::Update(Box::new(update)).is_trusted(),
            mine.is_some()
        );
    }
}

#[test]
fn an_answer_the_calendar_knows_is_no_claim() {
    let yes = |text: String| text.replace("RSVP=TRUE", "RSVP=TRUE;PARTSTAT=ACCEPTED");
    let mine = held(&yes(daily(1, FIRST, "")));
    let request = message("REQUEST", &yes(daily(2, SECOND, "SUMMARY:x\n")));
    let update = updated(judge(&request, BOSS, Some(&mine)));
    assert_eq!(update.claims, []);
    assert!(!update.asks);
    let answer = |series: &Series| series.any().unwrap().attendees()[0].answer;
    assert_eq!(answer(&update.series), Answer::Accepted);
    // At another time it is asked again, whatever the message says.
    let later = yes(daily(2, SECOND, "")).replace("T100000", "T090000");
    let update = updated(judge(&message("REQUEST", &later), BOSS, Some(&mine)));
    assert_eq!(answer(&update.series), Answer::NeedsAction);
    assert!(update.asks);
}

#[test]
fn one_occurrence_has_no_organiser_of_its_own() {
    let body = daily(0, FIRST, "").replace(BOSS, EVIL) + &moved(16, 15, 0, FIRST);
    let update = updated(judge(&message("REQUEST", &body), EVIL, None));
    assert_eq!(
        update.claims,
        [Claim::AnotherOrganizer(Address::mailbox(BOSS))]
    );
    for event in update.series.events() {
        assert!(
            event
                .organizer()
                .unwrap()
                .address
                .is_same(&Address::mailbox(EVIL))
        );
    }
}

#[test]
fn false_rules_under_a_known_name_are_not_sent_on() {
    let text = office("-0800").replace("Office", "Europe/Berlin") + &daily(1, FIRST, "");
    let mine = held(&text);
    assert!(mine.is_time_disputed());
    let update = updated(judge(&message("REQUEST", &text), BOSS, None));
    assert_eq!(update.claims, [Claim::AnotherTime]);
    // Rules that are right, and those of a zone only the file knows, are no dispute.
    for right in ["Office", "Europe/Berlin"] {
        let text = office("+0100").replace("Office", right) + &daily(1, FIRST, "");
        assert!(!held(&text).is_time_disputed());
    }
    let answer = mine
        .to_answer(
            None,
            &Address::mailbox(ME),
            Answer::Accepted,
            "",
            at("2026-12-01T00:00:00Z"),
            &berlin(),
        )
        .unwrap()
        .to_text();
    assert!(!answer.contains("-0800"), "{answer}");
    assert!(answer.contains("TZOFFSETTO:+0100"));
    // Under a name of the file's own that says which zone it is.
    let text = office("-0800").replace("TZID:Office", "TZID:Office\nX-LIC-LOCATION:Europe/Berlin")
        + &daily(1, FIRST, "").replace("Europe/Berlin", "Office");
    let written = held(&text).to_calendar().to_text();
    assert!(!written.contains("-0800"), "{written}");
    assert!(written.contains("TZID:Office") && written.contains("TZOFFSETTO:+0100"));
}

#[test]
fn a_zone_of_a_file_is_written_whatever_stands_around_it() {
    let text = office("-0800") + &daily(1, FIRST, "").replace("Europe/Berlin", "Office");
    let mine = held(&text);
    let again = Calendar::read(mine.to_calendar().to_text().as_bytes()).unwrap();
    assert_eq!(
        times(&again.series[0], "2026-12-15", "2026-12-16"),
        ["12-15 19:00-20:00"]
    );
}

#[test]
fn a_time_that_is_proposed_is_understood_without_its_file() {
    let own = held(OWN);
    let body = office("-0800")
        + "BEGIN:VEVENT\nUID:1\nDTSTAMP:20261202T000000Z\nDTSTART;TZID=Office:20261215T100000\n\
           DTEND;TZID=Office:20261215T110000\nORGANIZER:mailto:me@example.org\nATTENDEE:mailto:bob@example.org\nEND:VEVENT";
    let Verdict::Proposed { start, end, .. } =
        judge(&message("COUNTER", &body), "bob@example.org", Some(&own))
    else {
        panic!("a proposal")
    };
    assert_eq!(start.value(), "20261215T180000Z");
    assert_eq!(end.value(), "20261215T190000Z");
}

#[test]
fn an_occurrence_the_clocks_skip_can_be_changed() {
    let lines = "DTSTART;TZID=Europe/Berlin:20260322T023000\nDTEND;TZID=Europe/Berlin:20260322T030000\nRRULE:FREQ=WEEKLY\n\
                 ORGANIZER:mailto:boss@example.org";
    let series = series(lines);
    let shown = |series: &Series| times(series, "2026-03-22", "2026-04-13");
    let all = shown(&series);
    assert_eq!(all[1], "03-29 03:30-04:00");
    let id = series.expand(&window("2026-03-22", "2026-04-13")).instances[1].id;
    assert!(series.instance(id, &berlin()).is_some());

    let mut changed = series.clone();
    changed.change(id, &berlin()).unwrap().set_summary("x");
    assert_eq!(shown(&changed), all);
    // Named as the others were: other programs look for that.
    let text = changed.to_calendar().to_text();
    assert!(text.contains("RECURRENCE-ID;TZID=Europe/Berlin:20260329T023000"));

    let mut without = series.clone();
    assert!(without.leave_out(id, &berlin()));
    let mut rest = all.clone();
    rest.remove(1);
    assert_eq!(shown(&without), rest);
    assert!(
        without
            .to_calendar()
            .to_text()
            .contains("EXDATE;TZID=Europe/Berlin:20260329T023000")
    );

    let (before, after) = series
        .split_at(id, "two", at("2026-01-01T00:00:00Z"), &berlin())
        .unwrap();
    assert_eq!(shown(&before), all[..1]);
    assert_eq!(shown(&after)[0], all[1]);

    let cancel = message(
        "CANCEL",
        "BEGIN:VEVENT\nUID:one\nSEQUENCE:1\nDTSTAMP:20260301T000000Z\n\
         RECURRENCE-ID;TZID=Europe/Berlin:20260329T023000\nORGANIZER:mailto:boss@example.org\nEND:VEVENT",
    );
    let update = updated(judge(&cancel, BOSS, Some(&series)));
    let second = update.series.instance(id, &berlin()).unwrap();
    assert_eq!(
        update.series.event_of(second.source).unwrap().status(),
        Status::Cancelled
    );
}

#[test]
fn a_day_of_a_rule_with_hours_is_found() {
    let mut series = series("DTSTART;VALUE=DATE:20261215\nRRULE:FREQ=DAILY;BYHOUR=2");
    let all = series.expand(&window("2026-12-15", "2026-12-19")).instances;
    assert_eq!(all.len(), 4);
    assert!(series.leave_out(all[2].id, &berlin()));
    assert_eq!(times(&series, "2026-12-15", "2026-12-19").len(), 3);
}

fn card(lines: &str) -> Contact {
    let text = format!("BEGIN:VCARD\n{lines}\nEND:VCARD");
    Contact::read_all(text.as_bytes()).unwrap().remove(0)
}

#[test]
fn a_card_that_ends_too_early_says_so() {
    let cards = |text: &str| Contact::read_all(text.as_bytes()).unwrap();
    let whole = "BEGIN:VCARD\nVERSION:3.0\nFN:A\nEND:VCARD\n";
    let cut = format!("{whole}BEGIN:VCARD\nVERSION:3.0\nFN:B\nTEL:1\nEMA");
    let is_cut: Vec<bool> = cards(&cut).iter().map(Contact::is_cut).collect();
    assert_eq!(is_cut, [false, true]);
    assert!(!cards(whole)[0].is_cut());
}

#[test]
fn what_shares_a_group_stays_when_an_address_goes() {
    let mut mine = card(
        "VERSION:3.0\nFN:A\nHOME.EMAIL:a@example.org\nHOME.TEL:+49 1\nHOME.ADR:;;Street;City;;;\nHOME.NOTE:n\n\
         HOME.X-ABLabel:Lake\nitem1.EMAIL:b@example.org\nitem1.X-ABLabel:Old\nitem1.X-ABADR:de",
    );
    let phones = mine.phones();
    mine.set_emails(&[]);
    assert_eq!(mine.phones(), phones);
    assert_eq!(mine.addresses().len(), 1);
    assert_eq!(mine.note(), "n");
    // What only described the address is gone with it.
    assert!(!mine.to_text().contains("item1"));

    // A new label is that of the address, not of the phone beside it.
    let mut mine =
        card("VERSION:3.0\nFN:A\nHOME.EMAIL:a@example.org\nHOME.TEL:+49 1\nHOME.X-ABLabel:Lake");
    let phones = mine.phones();
    for label in [
        my_mail_ical::Label::Custom("Boat".to_owned()),
        my_mail_ical::Label::Work,
    ] {
        let email = Email {
            address: "a@example.org".to_owned(),
            label,
            is_preferred: false,
        };
        mine.set_emails(std::slice::from_ref(&email));
        assert_eq!(mine.emails(), [email]);
        assert_eq!(mine.phones(), phones);
    }
}

#[test]
fn old_cards_are_read_in_their_own_charset() {
    let name = |charset: &str, bytes: &str| {
        card(&format!(
            "VERSION:2.1\nFN;CHARSET={charset};ENCODING=QUOTED-PRINTABLE:{bytes}"
        ))
        .full_name()
    };
    assert_eq!(
        name("ISO-8859-9", "=DEule Y=FDld=FDz =F0=DD=D0"),
        "Şule Yıldız ğİĞ"
    );
    assert_eq!(name("windows-1254", "=DEule Y=FDld=FDz"), "Şule Yıldız");
    assert_eq!(name("KOI8-R", "=E9=D7=C1=CE"), "Иван");
    assert_eq!(name("UTF-8", "=C5=9Eule"), "Şule");
    assert_eq!(name("nobody-knows", "=C4rger"), "Ärger");
    // Names of mail that the web does not have, and one the web reads nothing in.
    assert_eq!(name("cp932", "=93=FA=96{"), "日本");
    assert_eq!(name("MS949", "=C7=D1"), "한");
    assert_eq!(name("ISO-2022-KR", "=C4rger"), "Ärger");
    // The same without the encoding, as bytes.
    let mut file = b"BEGIN:VCARD\nVERSION:2.1\nFN;CHARSET=ISO-8859-9:".to_vec();
    file.extend([0xDE, b'u', b'l', b'e']);
    file.extend(b"\nEND:VCARD");
    assert_eq!(Contact::read_all(&file).unwrap()[0].full_name(), "Şule");
}

#[test]
fn a_line_does_not_swallow_the_next_when_it_is_written() {
    let text = format!(
        "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\nDTSTART:20261215T100000Z\nX-A{};ENCODING=QUOTED-PRINTABLE:a==\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:2\nDTSTART:20261215T100000Z\nEND:VEVENT\nEND:VCALENDAR",
        ";".repeat(200)
    );
    let read = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(read.series.len(), 2);
    let again = Calendar::read(read.to_text().as_bytes()).unwrap();
    assert_eq!(again.series.len(), 2);
    assert_eq!(again.to_text(), read.to_text());
}

#[test]
fn only_the_addresses_meetings_have_are_links_to_join() {
    let is_known = |text: &str| meeting_service(&url::Url::parse(text).unwrap()).is_some();
    for no in [
        "https://meet.google.com/linkredirect?dest=https://evil.example/",
        "https://meet.google.com/landing",
        "https://docs.zoom.us/doc/abc",
        "https://zoom.us/signin",
        "https://zoom.us/j/",
        "https://zoom.us/j/abc",
        "https://zoom.us/j/1/../../signin",
        "https://zoom.us/webinar/register/WN_abc",
        "https://teams.microsoft.com/dl/launcher/launcher.html?url=https%3A%2F%2Fevil.example",
        "https://teams.microsoft.com/l/channel/19%3aabc",
        "https://www.webex.com/pricing",
        "https://gotomeet.me/",
        "https://example.webex.com/example/j.php?RGID=r123",
        "https://example.webex.com/webappng/sites/example/meeting/surveyPage/abc",
        "https://zoom.us//j/1",
        "https://zoom.us/j//1",
        "https://zoom.us/my/a%2f..%2fsignin",
        "https://zoom.us/my/a%252fb",
        "https://zoom.us/my/a%5cb",
        "https://zoom.us./j/1",
    ] {
        assert!(!is_known(no), "{no}");
    }
    for yes in [
        "https://meet.google.com/abc-defg-hij",
        "https://meet.google.com/lookup/abcdefg",
        "https://us02web.zoom.us/j/81234567890?pwd=x",
        "https://example.zoom.us/w/81234567890",
        "https://example.zoom.us/my/ann.lee",
        "https://zoom.us/wc/join/81234567890",
        "https://zoom.us/wc/81234567890/join",
        "https://teams.microsoft.com/l/meetup-join/19%3ameeting_abc%40thread.v2/0?context=%7b%7d",
        "https://teams.microsoft.com/meet/2345678901234?p=abc",
        "https://teams.live.com/meet/9312345678901",
        "https://example.webex.com/meet/ann",
        "https://example.webex.com/join/ann",
        "https://example.webex.com/example/j.php?MTID=m123",
        "https://example.webex.com/webappng/sites/example/meeting/info/abc",
        "https://meet.goto.com/123456789",
        "https://global.gotomeeting.com/join/123456789",
        "https://gotomeet.me/ann",
    ] {
        assert!(is_known(yes), "{yes}");
    }
}

#[test]
fn links_that_are_no_web_pages_are_not_given() {
    let series = series(
        "DTSTART:20261215T100000Z\nCONFERENCE:http://zoom.us/j/1\nCONFERENCE:file:///etc/passwd\nCONFERENCE:javascript:x\n\
         X-GOOGLE-CONFERENCE:http://meet.google.com/abc-defg-hij\nLOCATION:file:///j/1\nURL:http://zoom.us/j/2",
    );
    assert_eq!(series.any().unwrap().meeting_links(), []);
}

#[test]
fn a_file_with_many_series_takes_no_longer_than_one() {
    for rule in [
        "DTSTART:19000101T000000Z\nRRULE:FREQ=MINUTELY;COUNT=999999999",
        "DTSTART:20260101T000000Z\nRRULE:FREQ=SECONDLY;BYSECOND=1;BYMINUTE=1;COUNT=9999999",
    ] {
        let mut text = String::from("BEGIN:VCALENDAR\n");
        for number in 0..2_000 {
            let _ = write!(text, "BEGIN:VEVENT\nUID:{number}\n{rule}\nEND:VEVENT\n");
        }
        // Those at the end are shown nevertheless.
        text += "BEGIN:VEVENT\nUID:daily\nDTSTART:20200101T100000Z\nRRULE:FREQ=DAILY\nEND:VEVENT\n\
                 BEGIN:VEVENT\nUID:counted\nDTSTART:20261201T100000Z\nRRULE:FREQ=WEEKLY;COUNT=50\nEND:VEVENT\nEND:VCALENDAR";
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        let window = window("2026-12-01", "2027-01-01");
        let found: Vec<_> = soon(rule, || {
            calendar
                .expand(&window)
                .map(|(_, expansion)| (expansion.instances.len(), expansion.is_cut))
                .collect()
        });
        assert_eq!(found[1_000], (0, true));
        assert_eq!(found[2_000..], [(31, false), (5, false)]);
        let mut budget = Budget::new();
        soon("bounds", || {
            for series in &calendar.series {
                let _ = series.bounds_within(&berlin(), &mut budget);
            }
        });
    }
}

#[test]
fn a_file_with_many_zones_takes_no_longer_than_one() {
    let mut text = String::from("BEGIN:VCALENDAR\n");
    for number in 0..3_000 {
        let _ = write!(
            text,
            "BEGIN:VTIMEZONE\nTZID:Z{number}\nBEGIN:STANDARD\nDTSTART:18000101T000000\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0200\n\
             RRULE:FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30\nEND:STANDARD\nEND:VTIMEZONE\n\
             BEGIN:VEVENT\nUID:{number}\nDTSTART;TZID=Z{number}:20261215T100000\nEND:VEVENT\n"
        );
    }
    text += "END:VCALENDAR";
    let calendar = Calendar::read(text.as_bytes()).unwrap();
    let window = window("2026-12-01", "2027-01-01");
    soon("zones", || calendar.expand(&window).count());
}

/// `count` occurrences by themselves, one each minute.
fn minutes(count: i64, more: &str) -> String {
    let first = at("2035-01-01T00:00:00Z");
    (0..count).fold(String::new(), |mut text, minute| {
        let time = first + jiff::SignedDuration::from_mins(minute);
        let time = my_mail_ical::CalendarTime::from_moment(time).value();
        let _ = write!(
            text,
            "BEGIN:VEVENT\nUID:1\n{more}RECURRENCE-ID:{time}\nDTSTART:{time}\nEND:VEVENT\n"
        );
        text
    })
}

#[test]
fn many_changes_do_not_cost_more_each() {
    // A long series against many single ones.
    let master = format!(
        "BEGIN:VEVENT\nUID:1\nORGANIZER:mailto:boss@example.org\n{}DTSTART:20200101T000000Z\nRRULE:FREQ=HOURLY;COUNT=100000\nEND:VEVENT\n",
        "X-A:1\n".repeat(10_000)
    );
    let came = master + &minutes(10_000, "ORGANIZER:mailto:boss@example.org\nSEQUENCE:1\n");
    let mine = held(&came);
    let request = message("REQUEST", &came);
    soon("the same again", || judge(&request, BOSS, Some(&mine)));
    soon("a new one", || judge(&request, BOSS, None));

    // Single ones that are named by their day.
    let days: String = (0..20_000).fold(String::new(), |mut text, day| {
        let date = jiff::civil::date(2020, 6, 1) + jiff::SignedDuration::from_hours(24 * (day % 4000));
        let date = date.strftime("%Y%m%d");
        let _ = write!(text, "BEGIN:VEVENT\nUID:1\nRECURRENCE-ID;VALUE=DATE:{date}\nDTSTART:{date}T100000Z\nEND:VEVENT\n");
        text
    });
    let mine = held(&format!(
        "BEGIN:VEVENT\nUID:1\nDTSTART:20200101T000000Z\nRRULE:FREQ=HOURLY;COUNT=100000\nEND:VEVENT\n{days}"
    ));
    let everything = my_mail_ical::Window {
        from: jiff::Timestamp::MIN,
        until: jiff::Timestamp::MAX,
        zone: berlin(),
        most: usize::MAX,
    };
    soon("by their days", || mine.expand(&everything));

    // Answers and cancellations of single ones of a series that takes long to count.
    let long = held(
        "BEGIN:VEVENT\nUID:1\nORGANIZER:mailto:boss@example.org\nDTSTART:20341001T000000Z\nRRULE:FREQ=MINUTELY;COUNT=190000\nEND:VEVENT",
    );
    let cancel = message(
        "CANCEL",
        &minutes(200, "ORGANIZER:mailto:boss@example.org\nSEQUENCE:1\n"),
    );
    soon("cancelled", || judge(&cancel, BOSS, Some(&long)));

    let text = (0..30_000).fold(String::from("VERSION:3.0\nFN:A"), |mut text, number| {
        let _ = write!(text, "\nitem{number}.X-A:1");
        text
    });
    let mut card = card(&text);
    let emails: Vec<Email> = (0..200)
        .map(|number| Email {
            address: format!("{number}@example.org"),
            label: my_mail_ical::Label::Custom("q".to_owned()),
            is_preferred: false,
        })
        .collect();
    soon("groups", || card.set_emails(&emails));
}

/// Text whose letters are written with the bytes of ASCII is read by its own marks, whether it is quoted or not.
#[test]
fn a_card_in_iso_2022_jp_as_it_is() {
    let name = b"\x1b$B;3ED\x1b(B";
    for charset in [
        ";CHARSET=ISO-2022-JP",
        ";CHARSET=iso-2022-jp-ms",
        ";CHARSET=UTF-8",
        "",
    ] {
        let mut card = format!("BEGIN:VCARD\r\nVERSION:2.1\r\nFN{charset}:").into_bytes();
        card.extend(name);
        card.extend(b"\r\nTEL:1\r\nEND:VCARD\r\n");
        let card = Contact::read_all(&card).unwrap().remove(0);
        assert_eq!(card.full_name(), "山田", "{charset}");
        assert_eq!(card.phones().len(), 1);
        assert!(!card.to_text().contains('\u{1b}'));
    }
    // The mark alone is no text, and neither is one of a charset nobody reads.
    let card = b"BEGIN:VCARD\r\nVERSION:2.1\r\nFN;CHARSET=ISO-2022-KR:a\x1bb\r\nNOTE:c\x1bd\r\n\x1b\r\nEND:VCARD\r\n";
    let card = Contact::read_all(card).unwrap().remove(0);
    assert_eq!(card.full_name(), "ab");
    assert!(!card.to_text().contains('\u{1b}'));
}
