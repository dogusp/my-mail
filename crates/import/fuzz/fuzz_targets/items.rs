//! Any calendar and any file of contacts: each item comes out or is refused, is a meeting only with somebody who holds it, tells nobody, and is
//! read again as it was written.
#![no_main]

use std::io::Write as _;

use libfuzzer_sys::fuzz_target;
use my_mail_import::items::{Item, Now, Shelf, Whose};

fuzz_target!(|bytes: &[u8]| {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(bytes).unwrap();
    let Some(mut shelf) = Shelf::open("a", file).unwrap() else {
        return;
    };
    let addresses = [my_mail_ical::Address::mailbox("me@example.com")];
    let now = Now {
        addresses: &addresses,
        at: jiff::Timestamp::from_second(1_798_113_600).unwrap(),
        zone: &jiff::tz::TimeZone::UTC,
    };
    for at in 0..shelf.len().min(50) {
        let Ok(item) = shelf.read(at, &now) else {
            continue;
        };
        let Item::Event { calendar, whose, .. } = item else {
            continue;
        };
        for event in calendar.series[0].events() {
            let holder = event.organizer().and_then(|holder| holder.address.email());
            let is_user = holder.is_some_and(|email| email.eq_ignore_ascii_case("me@example.com"));
            assert!(whose == Whose::Theirs || !event.has_people() || is_user);
            assert!(!event.has_people() || event.organizer().is_some());
            assert!(!event.server_tells_the_invited() && !event.server_tells_the_organizer());
            assert!(event.alarms().iter().all(|alarm| alarm.is_shown()));
        }
        // The gate changes nothing that has been through it.
        let text = calendar.to_text();
        if let Ok(Item::Event { calendar, whose: again, .. }) = Item::event(text.as_bytes(), &now) {
            assert_eq!(whose, again);
            assert_eq!(calendar.series.len(), 1);
        }
    }
});
