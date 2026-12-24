//! What the tests share: a server, a signed-in account, and events to write.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::panic,
    reason = "helpers of the tests; not every test uses all of them"
)]

use my_mail_dav::fake::{FakeDav, Manner};
use my_mail_dav::{Collection, Dav, Entry, Homes, Item, Kind, Known, Outcome, Saved, name_for};
use my_mail_ical::{Calendar, Event};

pub struct Account {
    pub fake: FakeDav,
    pub dav: Dav,
    pub homes: Homes,
    pub at: Collection,
}

pub async fn account(kind: Kind, manner: Manner) -> Account {
    let fake = FakeDav::start(manner).await;
    let dav = fake.client(kind).await;
    let homes = dav.homes().await.unwrap();
    let at = dav.collections(&homes, &[]).await.unwrap().list.remove(0);
    fake.clear_requests();
    Account {
        fake,
        dav,
        homes,
        at,
    }
}

pub async fn calendars(manner: Manner) -> Account {
    account(Kind::Calendars, manner).await
}

impl Account {
    /// Everything there, as a first round reads it.
    pub async fn read(&self) -> Vec<Item<Calendar>> {
        let changes = self
            .dav
            .changes(&self.at, None, &Known::new())
            .await
            .unwrap();
        let fetched = self
            .dav
            .fetch(&self.at, &changes.changed, &[], jiff::Timestamp::now())
            .await
            .unwrap();
        assert_eq!(fetched.unreadable, []);
        fetched.items
    }

    /// The only one there.
    pub async fn only(&self) -> Item<Calendar> {
        let mut items = self.read().await;
        assert_eq!(items.len(), 1);
        self.fake.clear_requests();
        items.remove(0)
    }

    /// The same as it is there now.
    pub async fn again(&self, item: &Item<Calendar>) -> Item<Calendar> {
        let entry = Entry {
            href: item.href.clone(),
            listed: None,
        };
        let mut fetched = self
            .dav
            .fetch(&self.at, &[entry], &[], jiff::Timestamp::now())
            .await
            .unwrap();
        fetched.items.remove(0)
    }
}

pub fn text(uid: &str, lines: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
         DTSTAMP:20261201T000000Z\r\nDTSTART:20261215T090000Z\r\nDTEND:20261215T100000Z\r\n{lines}END:VEVENT\r\n\
         END:VCALENDAR\r\n"
    )
}

pub fn event(uid: &str, lines: &str) -> Calendar {
    Calendar::read(text(uid, lines).as_bytes()).unwrap()
}

/// People the user invited.
pub const MINE: &str = "ORGANIZER:mailto:ann@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:ann@example.org\r\n\
    ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:ben@example.com\r\n";
/// An invitation.
pub const THEIRS: &str = "ORGANIZER:mailto:ben@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:ben@example.com\r\n\
    ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:ann@example.org\r\n";

pub fn master(calendar: &mut Calendar) -> &mut Event {
    calendar.series[0].master_mut().unwrap()
}

/// A changed copy.
pub fn with(item: &Item<Calendar>, change: impl FnOnce(&mut Event)) -> Calendar {
    let mut file = item.file.clone();
    change(master(&mut file));
    file
}

pub fn summary(calendar: &Calendar) -> String {
    calendar.series[0].any().unwrap().summary()
}

pub fn name(id: &str) -> String {
    name_for::<Calendar>(id)
}

pub fn saved<F: std::fmt::Debug>(outcome: Outcome<F>) -> Saved<F> {
    match outcome {
        Outcome::Saved(saved) => *saved,
        other => panic!("not saved: {other:?}"),
    }
}

pub fn elsewhere<F: std::fmt::Debug>(outcome: Outcome<F>) -> Item<F> {
    match outcome {
        Outcome::ChangedElsewhere(item) => *item,
        other => panic!("not changed elsewhere: {other:?}"),
    }
}

/// What is known after storing these.
pub fn known(items: &[Item<Calendar>]) -> Known {
    items
        .iter()
        .map(|item| (item.href.clone(), item.listed().map(str::to_owned)))
        .collect()
}
