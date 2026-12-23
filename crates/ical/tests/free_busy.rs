//! When others are free, asked and answered.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{at, file};
use my_mail_ical::{Address, Busy, Calendar, Organizer, free_busy, free_busy_request};

#[test]
fn an_answer() {
    let text = "BEGIN:VCALENDAR\nMETHOD:REPLY\nBEGIN:VFREEBUSY\nATTENDEE:mailto:jonas@example.com\n\
        FREEBUSY;FBTYPE=BUSY-UNAVAILABLE:20261216T150000Z/PT1H\n\
        FREEBUSY:20261215T100000Z/20261215T113000Z,20261215T080000Z/PT30M,rubbish,20261215T080000Z/20261215T070000Z\n\
        FREEBUSY;FBTYPE=BUSY-TENTATIVE:20261215T090000Z/20261215T100000Z\n\
        FREEBUSY;FBTYPE=FREE:20261217T080000Z/PT1H\nFREEBUSY;FBTYPE=X-ODD:20261218T080000Z/PT1H\n\
        END:VFREEBUSY\nEND:VCALENDAR";
    let answers = free_busy(&Calendar::read(text.as_bytes()).unwrap());
    assert_eq!(answers.len(), 1);
    let mut who = answers[0].who.iter();
    assert!(
        who.next()
            .unwrap()
            .is_same(&Address::mailbox("jonas@example.com"))
    );
    let span = |from: &str, until: &str, busy| (at(from), at(until), busy);
    assert_eq!(
        answers[0].spans,
        [
            span("2026-12-15T08:00:00Z", "2026-12-15T08:30:00Z", Busy::Busy),
            span(
                "2026-12-15T09:00:00Z",
                "2026-12-15T10:00:00Z",
                Busy::Tentative
            ),
            span("2026-12-15T10:00:00Z", "2026-12-15T11:30:00Z", Busy::Busy),
            span("2026-12-16T15:00:00Z", "2026-12-16T16:00:00Z", Busy::Away),
            span("2026-12-17T08:00:00Z", "2026-12-17T09:00:00Z", Busy::Free),
            span("2026-12-18T08:00:00Z", "2026-12-18T09:00:00Z", Busy::Busy),
        ]
    );
    let none = Calendar::read(&file("clients/nextcloud.ics")).unwrap();
    assert_eq!(free_busy(&none).len(), 0);
}

#[test]
fn a_question() {
    let mara = Organizer::new(Address::mailbox("mara@example.com"), "Mara");
    let people = [
        Address::mailbox("jonas@example.com"),
        Address::mailbox("sam@example.com"),
    ];
    let (from, until) = (at("2026-12-15T00:00:00Z"), at("2026-12-16T00:00:00Z"));
    let text = free_busy_request("u1", &mara, &people, from, until, from).to_text();
    for line in [
        "METHOD:REQUEST",
        "BEGIN:VFREEBUSY",
        "UID:u1",
        "DTSTART:20261215T000000Z",
        "DTEND:20261216T000000Z",
        "ATTENDEE:mailto:sam@example.com",
        "ORGANIZER;CN=Mara:mailto:mara@example.com",
    ] {
        assert!(text.contains(&format!("{line}\r\n")), "{line}");
    }
}
