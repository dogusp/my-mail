#![no_main]
//! An invitation somebody sent (after a byte 1) to a meeting the calendar has (before it).

use jiff::Timestamp;
use libfuzzer_sys::fuzz_target;
use my_mail_ical::{Address, Answer, Calendar, InMail, Message, Parties, Verdict, zone_named};

fuzz_target!(|bytes: &[u8]| {
    let mut parts = bytes.splitn(2, |byte| *byte == 1);
    let (Some(held), Some(came)) = (parts.next(), parts.next()) else {
        return;
    };
    let (Ok(held), Ok(Some(message))) = (Calendar::read(held), Message::read(came)) else {
        return;
    };
    // Said twice it is the same, whatever it is.
    let method = message.method.name();
    let once = Message::of_mail([(method, came)]);
    assert!(once == Message::of_mail([(method, came), (method, came)]));
    if let InMail::One(one) = once {
        assert!(*one == message);
    }
    let zone = zone_named("Europe/Berlin").unwrap();
    let from = Address::mailbox("a@example.com");
    for me in [Address::mailbox("a@example.com"), Address::mailbox("b@example.com")] {
        let me = [me];
        let parties = Parties { me: &me, from: &from, zone: &zone };
        let find = |uid: &str| held.series.iter().find(|series| series.uid() == uid).cloned();
        for there in held.series.iter().take(8) {
            let _ = message.unlike(there, &zone).is_any();
            let _ = message.sent_by(&there.clone().into(), &parties);
        }
        for verdict in message.judge(parties, find).take(8) {
            let series = match verdict {
                Verdict::Update(update) => update.series,
                Verdict::Answered { series, .. } => *series,
                _ => continue,
            };
            let text = series.to_calendar().to_text();
            assert!(Calendar::read(text.as_bytes()).is_ok());
            // What the calendar has is not new to it.
            let find = |uid: &str| (series.uid() == uid).then(|| series.clone());
            for verdict in message.judge(parties, find).take(8) {
                if let Verdict::Update(update) = verdict {
                    assert_eq!(update.is_new, update.series.uid() != series.uid());
                }
            }
            let now = Timestamp::UNIX_EPOCH;
            let sent = series.to_request(now).to_text();
            // What is kept here beside an event, by this program or another one, does not leave.
            for own in ["X-MY-MAIL", "BEGIN:VALARM", "X-CALENDARSERVER"] {
                assert!(!sent.lines().any(|line| line.starts_with(own)), "{own}");
            }
            for who in &me {
                if let Some(seen) = series.seen_by(who, &zone) {
                    let _ = seen.to_request(now).to_text();
                    assert!(seen.changed().len() <= series.changed().len());
                }
            }
            let _ = series.to_answer(None, &me[0], Answer::Accepted, "x", now, &zone);
            let mut let_in = series.clone();
            if let_in.let_in(&me, &me[0], "x") {
                assert!(let_in.to_answer(None, &me[0], Answer::Accepted, "x", now, &zone).is_some());
            }
            let _ = series.to_cancellation(None, &[], "x", now, &zone);
        }
    }
});
