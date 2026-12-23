#![no_main]
//! A card somebody sent: read, changed and written, in both versions.

use libfuzzer_sys::fuzz_target;
use my_mail_ical::{CardVersion, Contact, Label};

fuzz_target!(|bytes: &[u8]| {
    let Ok(cards) = Contact::read_all(bytes) else {
        return;
    };
    for mut card in cards.into_iter().take(4) {
        let text = card.to_text();
        assert!(text.split("\r\n").all(|line| line.len() <= 75 && !line.contains('\n')));
        let read = Contact::read_all(text.as_bytes()).expect("what we write is readable");
        assert_eq!(read[0].to_text(), text);
        let _ = (card.birthday(), card.anniversary(), card.modified(), card.display_name(), card.categories());
        let _ = card.picture().map(|picture| (picture.bytes(), picture.link()));
        for version in [CardVersion::V3, CardVersion::V4] {
            let other = card.to_version(version);
            assert_eq!(other.version(), version);
            assert_eq!(other.name(), card.name());
            assert_eq!(other.emails().len(), card.emails().len());
        }

        let before = card.clone();
        card.set_emails(&before.emails());
        card.set_phones(&before.phones());
        card.set_addresses(&before.addresses());
        card.set_pages(&before.pages());
        card.set_members(&before.members());
        assert_eq!(card.emails(), before.emails());
        let mut phones = before.phones();
        phones.reverse();
        for phone in &mut phones {
            phone.label = Label::Custom("a\nb".to_owned());
        }
        card.set_phones(&phones);
        assert_eq!(card.phones(), phones);
        assert_eq!(card.emails().len(), before.emails().len());
    }
});
