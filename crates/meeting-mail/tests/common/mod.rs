//! What the tests share: a meeting, its people, and the way of a mail from one to the other.
#![allow(dead_code, reason = "not every test uses all of it")]

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_compose::Recipient;
use my_mail_ical::{
    Address, Answer, Attendee, CalendarTime, Event, InMail, InstanceId, Known, Message, Organizer,
    Parties, Rule, Series, Update, Verdict, zone_named,
};
use my_mail_meeting_mail::{MeetingMail, Organiser};
use my_mail_mime::{Mime, Seed, SentTime, WriteOptions};

pub(crate) const ALEX: &str = "alex@example.com";
pub(crate) const LENA: &str = "lena@example.org";
pub(crate) const JONAS: &str = "jonas@example.org";
pub(crate) const SAM: &str = "sam@example.net";
pub(crate) const EARLIER: &str = "2026-12-01T08:00:00Z";
pub(crate) const NOW: &str = "2026-12-10T08:00:00Z";

pub(crate) fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

pub(crate) fn berlin() -> TimeZone {
    zone_named("Europe/Berlin").unwrap()
}

pub(crate) fn address(text: &str) -> Address {
    Address::mailbox(text)
}

pub(crate) fn person(name: &str, address: &str) -> Recipient {
    Recipient::new(name, address.parse().unwrap())
}

pub(crate) fn local(text: &str) -> CalendarTime {
    CalendarTime::parse(text, Some("Europe/Berlin")).unwrap()
}

/// Alex's meeting with Lena and Jonas, as Alex has it.
pub(crate) fn meeting() -> Series {
    let (start, end) = (local("20261217T140000"), local("20261217T150000"));
    let mut event = Event::new("q1", &start, &end, at(EARLIER));
    event.set_summary("Q1 planning");
    event.set_location("Room 4");
    event.set_description("Bring your numbers.\nCoffee is there.");
    event.set_organizer(Some(&Organizer::new(address(ALEX), "Alex Morgan")));
    event.set_attendees(&[
        Attendee::new(address(LENA), "Lena Fischer"),
        Attendee::new(address(JONAS), "Jonas Weber"),
    ]);
    Series::new(event)
}

/// The same on four Thursdays.
pub(crate) fn weekly() -> Series {
    let mut series = meeting();
    let rule = Rule::parse("FREQ=WEEKLY;COUNT=4").unwrap();
    series.master_mut().unwrap().set_rule(Some(&rule));
    series
}

pub(crate) fn day(series: &Series, day: &str) -> InstanceId {
    series
        .id_of(&local(&format!("{day}T140000")), &berlin())
        .unwrap()
}

pub(crate) fn invite(event: &mut Event, who: &str, name: &str) {
    let mut people = event.attendees();
    people.push(Attendee::new(address(who), name));
    event.set_attendees(&people);
}

pub(crate) fn uninvite(event: &mut Event, who: &str) {
    let mut people = event.attendees();
    people.retain(|person| !person.address.is_same(&address(who)));
    event.set_attendees(&people);
}

/// Alex, who holds it.
pub(crate) fn as_alex<R>(run: impl FnOnce(Organiser<'_>) -> R) -> R {
    let (from, zone) = (person("Alex Morgan", ALEX), berlin());
    run(Organiser {
        from: &from,
        own: &[],
        now: at(NOW),
        zone: &zone,
    })
}

pub(crate) fn to(mail: &MeetingMail) -> Vec<&str> {
    let mut to: Vec<_> = mail.to.iter().map(|one| one.address().as_str()).collect();
    to.sort_unstable();
    to
}

/// Sends it, and reads what arrives.
pub(crate) fn arrived(mail: &MeetingMail) -> (String, Message) {
    let date = SentTime::new(my_mail_model::Timestamp::from_unix_millis(0), 60);
    let outgoing = mail.outgoing(date, Seed::from_bytes([7; 32]));
    let mut bytes = Vec::new();
    outgoing
        .write(&WriteOptions::default(), &mut bytes)
        .unwrap();
    let raw = String::from_utf8(bytes.clone()).unwrap();
    let mime = Mime::read(bytes).unwrap();
    let content = mime.message().content();
    let parts: Vec<_> = content
        .meetings()
        .map(|part| (part.method(), part.text()))
        .collect();
    let parts = parts
        .iter()
        .map(|(method, text)| (*method, text.as_bytes()));
    match Message::of_mail(parts) {
        InMail::One(message) => (raw, *message),
        other => panic!("{other:?}"),
    }
}

/// What the program of `me` makes of it, having `held`.
pub(crate) fn judged(mail: &MeetingMail, me: &str, held: Option<&Series>) -> Verdict {
    let (_, message) = arrived(mail);
    let (me, from, zone) = (
        [address(me)],
        address(mail.from.address().as_str()),
        berlin(),
    );
    let parties = Parties {
        me: &me,
        from: &from,
        zone: &zone,
    };
    let held = |uid: &str| {
        let held = held.filter(|held| held.uid() == uid).cloned();
        held.map(Known::from)
    };
    let mut verdicts: Vec<_> = message.judge(parties, held).collect();
    assert_eq!(verdicts.len(), 1);
    verdicts.remove(0)
}

pub(crate) fn updated(verdict: Verdict) -> Update {
    match verdict {
        Verdict::Update(update) => *update,
        other => panic!("{other:?}"),
    }
}

pub(crate) fn answer_in(event: &Event, who: &str) -> Answer {
    let people = event.attendees();
    let one = people.iter().find(|one| one.address.is_same(&address(who)));
    one.unwrap().answer
}
