//! Contacts and groups: read as the address books of Apple, Google, Outlook and others write them, and changed without
//! touching the rest.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{at, file, files};
use my_mail_ical::{
    CardDate, CardVersion, Chat, Contact, Email, Label, Member, Name, Page, PartialDate, Phone,
    PostalAddress, ReadError,
};

fn cards(name: &str) -> Vec<Contact> {
    Contact::read_all(&file(&format!("cards/{name}"))).unwrap()
}

fn card(lines: &str) -> Contact {
    let text = format!("BEGIN:VCARD\n{lines}\nEND:VCARD");
    Contact::read_all(text.as_bytes()).unwrap().remove(0)
}

fn lines(card: &Contact) -> Vec<String> {
    let text = card.to_text();
    assert!(text.split("\r\n").all(|line| line.len() <= 75));
    text.replace("\r\n ", "")
        .split("\r\n")
        .map(str::to_owned)
        .collect()
}

/// The lines that went, and the ones that came.
fn difference(before: &Contact, after: &Contact) -> (Vec<String>, Vec<String>) {
    let (before, after) = (lines(before), lines(after));
    let without = |all: &[String], other: &[String]| {
        all.iter()
            .filter(|line| !other.contains(line))
            .cloned()
            .collect()
    };
    (without(&before, &after), without(&after, &before))
}

fn yearly(month: i8, day: i8) -> CardDate {
    CardDate::Day(PartialDate::yearly(month, day).unwrap())
}

fn full(date: &str) -> CardDate {
    CardDate::Day(PartialDate::full(date.parse().unwrap()))
}

#[test]
fn what_nobody_changed_is_written_as_it_was_read() {
    for (name, bytes) in files("cards") {
        let text = String::from_utf8_lossy(&bytes)
            .replace("\r\n", "\n")
            .replace("\n ", "");
        let cards = Contact::read_all(&bytes).unwrap();
        let written: String = cards.iter().map(Contact::to_text).collect();
        assert_eq!(
            Contact::read_all(written.as_bytes()).unwrap(),
            cards,
            "{name}"
        );
        // 2.1 becomes 3.0; everything else is the same, line for line.
        if name != "outlook-21.vcf" {
            assert_eq!(
                written.replace("\r\n ", "").replace("\r\n", "\n"),
                text,
                "{name}"
            );
        }
    }
}

#[test]
fn apple() {
    let cards = cards("apple.vcf");
    let lena = &cards[0];
    assert_eq!((lena.version(), lena.is_group()), (CardVersion::V3, false));
    let name = lena.name();
    assert_eq!(
        (
            name.given.as_str(),
            name.middle.as_str(),
            name.family.as_str(),
            name.prefix.as_str()
        ),
        ("Lena", "Maria", "Fischer", "Dr.")
    );
    assert_eq!(lena.full_name(), name.full());
    assert_eq!(
        (lena.nickname(), lena.title()),
        ("Leni".to_owned(), "Platform lead".to_owned())
    );
    assert_eq!(
        lena.company(),
        ("Example Ltd".to_owned(), "Platform".to_owned())
    );
    let email = |address: &str, label, is_preferred| Email {
        address: address.to_owned(),
        label,
        is_preferred,
    };
    assert_eq!(
        lena.emails(),
        [
            email("lena@example.com", Label::Work, true),
            email(
                "lena.f@example.org",
                Label::Custom("Choir".to_owned()),
                false
            )
        ]
    );
    let phones = lena.phones();
    assert_eq!(
        (phones[0].number.as_str(), &phones[0].label),
        ("+49 170 5550100", &Label::Mobile)
    );
    assert_eq!(phones[1].label, Label::HomeFax);
    let address = &lena.addresses()[0];
    assert_eq!(
        (
            address.street.as_str(),
            address.city.as_str(),
            address.code.as_str(),
            &address.label
        ),
        ("Bodestr. 1\nHinterhaus", "Berlin", "10178", &Label::Home)
    );
    let page = &lena.pages()[0];
    assert_eq!(
        (page.address.as_str(), &page.label),
        (
            "https://lena.example.com",
            &Label::Custom("HomePage".to_owned())
        )
    );
    assert_eq!(lena.birthday(), Some(yearly(2, 29)));
    assert_eq!(lena.anniversary(), Some(full("2015-06-20")));
    assert_eq!(
        lena.note(),
        "Met at the conference, second row.\nLikes tea."
    );
    let picture = lena.picture().unwrap();
    assert_eq!(picture.link(), None);
    assert!(picture.bytes().unwrap().starts_with(&[0xFF, 0xD8, 0xFF]));
    assert_eq!(lena.modified(), Some(at("2026-11-02T09:15:00Z")));

    let group = &cards[1];
    assert!(group.is_group());
    assert_eq!(group.display_name(), "Platform team");
    assert_eq!(group.members()[0], Member::Card(lena.uid()));
}

#[test]
fn google() {
    let jonas = &cards("google.vcf")[0];
    assert_eq!(jonas.birthday(), Some(yearly(7, 15)));
    assert_eq!(jonas.categories(), ["myContacts", "Platform team"]);
    assert_eq!(jonas.note(), "");
    let picture = jonas.picture().unwrap();
    assert_eq!(
        (picture.link(), picture.bytes()),
        (Some("https://photos.example.com/p/1"), None)
    );
    assert_eq!(
        jonas.emails()[1].label,
        Label::Custom("Sailing club".to_owned())
    );
}

#[test]
fn version_4() {
    let cards = cards("version4.vcf");
    let mateo = &cards[0];
    assert_eq!(
        (mateo.version(), mateo.uid().as_str()),
        (CardVersion::V4, "f81d4fae-7dec-11d0-a765-00a0c91e6bf6")
    );
    assert_eq!(mateo.name().middle, "Juan Luis");
    let emails = mateo.emails();
    assert_eq!(
        (emails[0].is_preferred, emails[1].is_preferred),
        (true, false)
    );
    let phones = mateo.phones();
    assert_eq!(
        (phones[0].number.as_str(), &phones[0].label),
        ("+34-555-0100;ext=5", &Label::Home)
    );
    assert_eq!(mateo.birthday(), Some(full("1985-04-12")));
    assert_eq!(mateo.anniversary(), Some(full("2009-08-08")));
    assert_eq!(
        mateo.picture().unwrap().bytes().unwrap(),
        *b"\x89PNG\r\n\x1a\n"
    );
    assert_eq!(
        cards[1].members(),
        [
            Member::Card(mateo.uid()),
            Member::Mailbox("sam@example.com".to_owned()),
            Member::Other("sip:meeting@example.com".to_owned())
        ]
    );
}

#[test]
fn outlook_2_1() {
    let joerg = &cards("outlook-21.vcf")[0];
    assert_eq!(
        (joerg.full_name(), joerg.name().family),
        ("Jörg Müller".to_owned(), "Müller".to_owned())
    );
    assert_eq!(
        joerg.company(),
        ("Example, Sons & Co".to_owned(), "Sales".to_owned())
    );
    let phones = joerg.phones();
    assert_eq!(
        (&phones[0].label, &phones[1].label, phones[1].is_preferred),
        (&Label::Work, &Label::Mobile, true)
    );
    let address = &joerg.addresses()[0];
    assert_eq!(
        (address.street.as_str(), &address.label),
        ("Kurze Straße 1\n2. Stock", &Label::Work)
    );
    assert_eq!(joerg.birthday(), Some(full("1970-01-01")));
    assert!(joerg.picture().unwrap().bytes().unwrap().len() > 20);
    let text = joerg.to_text();
    assert!(text.contains("VERSION:3.0") && text.contains("TEL;TYPE=WORK;TYPE=VOICE:"));
    for old in ["QUOTED", "CHARSET", "BASE64"] {
        assert!(!text.contains(old), "{old}");
    }
}

#[test]
fn a_change_leaves_everything_else_alone() {
    let before = cards("apple.vcf").remove(0);
    let mut after = before.clone();
    // The same again is no change.
    after.set_name(&before.name());
    after.set_emails(&before.emails());
    after.set_phones(&before.phones());
    after.set_addresses(&before.addresses());
    after.set_pages(&before.pages());
    after.set_birthday(before.birthday().as_ref());
    after.set_company("Example Ltd", "Platform");
    after.set_note(&before.note());
    after.set_title(&before.title());
    after.set_nickname("Leni");
    assert_eq!(after, before);

    let mut emails = before.emails();
    emails[1].address = "lena.new@example.org".to_owned();
    after.set_emails(&emails);
    assert_eq!(
        difference(&before, &after),
        (
            vec!["item1.EMAIL;type=INTERNET:lena.f@example.org".to_owned()],
            vec!["item1.EMAIL;type=INTERNET:lena.new@example.org".to_owned()]
        ),
        "the label stays"
    );

    // A corrected number is still the iPhone it was.
    let mut phones = before.phones();
    phones[0].number = "+49 170 1".to_owned();
    let mut corrected = before.clone();
    corrected.set_phones(&phones);
    let (_, new) = difference(&before, &corrected);
    assert_eq!(new, ["TEL;type=IPHONE;type=CELL;type=VOICE:+49 170 1"]);

    // Gone, with the label that stood beside it.
    after.set_emails(&emails[..1]);
    let (gone, new) = difference(&before, &after);
    assert_eq!((gone.len(), new.len()), (2, 0), "{gone:?}");
    assert!(gone[1].contains("X-ABLabel:Choir") || gone[0].contains("X-ABLabel:Choir"));
}

#[test]
fn labels_are_changed() {
    let before = cards("apple.vcf").remove(0);
    let mut after = before.clone();
    let mut phones = before.phones();
    phones[0].label = Label::Custom("Boat; \"Lena\"".to_owned());
    phones[1].label = Label::Work;
    phones[1].is_preferred = true;
    phones.push(Phone {
        number: "+49 30 1".to_owned(),
        label: Label::Main,
        is_preferred: false,
    });
    after.set_phones(&phones);
    assert_eq!(after.phones(), phones);
    let (gone, new) = difference(&before, &after);
    assert_eq!(gone.len(), 2);
    assert_eq!(
        new,
        [
            // What else stood there stays.
            "item6.TEL;TYPE=VOICE:+49 170 5550100",
            "TEL;TYPE=pref;TYPE=work:+49 30 5550101",
            "TEL;TYPE=main:+49 30 1",
            "item6.X-ABLabel:Boat\\; \"Lena\"",
        ]
    );
    // And back, by a word of the standard.
    let mut emails = before.emails();
    emails[1].label = Label::Home;
    after.set_emails(&emails);
    assert_eq!(after.emails(), emails);
    assert!(!after.to_text().contains("Choir"));
}

#[test]
fn an_address_that_moves_loses_what_was_true_of_the_old_one() {
    let mut mateo = cards("version4.vcf").remove(0);
    let mut addresses = mateo.addresses();
    addresses[0].street = "Calle Nueva 2, 3º; B".to_owned();
    mateo.set_addresses(&addresses);
    assert_eq!(mateo.addresses(), addresses);
    let text = lines(&mateo);
    assert!(
        text.contains(&"ADR;TYPE=work:;;Calle Nueva 2\\, 3º\\; B;Madrid;;28013;Spain".to_owned()),
        "{text:?}"
    );
}

#[test]
fn a_new_contact_in_both_versions() {
    for version in [CardVersion::V3, CardVersion::V4] {
        let mut card = Contact::new("4fbe8971-0bc3-424c-9c26-36c3e1eff6b1", version);
        let name = Name {
            given: "Sam".to_owned(),
            family: "Stone; Hill".to_owned(),
            suffix: "Jr.".to_owned(),
            ..Name::default()
        };
        card.set_name(&name);
        card.set_nickname("Sammy, S");
        card.set_company("A, B; C", "");
        card.set_title("Lead");
        card.set_note("one\r\ntwo\nEND:VCARD");
        card.set_categories(&["Friends", "A,B"]);
        let emails = [
            Email {
                address: "sam@example.com".to_owned(),
                label: Label::Home,
                is_preferred: true,
            },
            Email {
                address: "s@example.com".to_owned(),
                label: Label::Custom("Band".to_owned()),
                is_preferred: false,
            },
        ];
        card.set_emails(&emails);
        let phones: Vec<Phone> = [
            Label::Home,
            Label::Work,
            Label::Mobile,
            Label::Main,
            Label::HomeFax,
            Label::WorkFax,
            Label::OtherFax,
            Label::Pager,
            Label::Other,
        ]
        .into_iter()
        .map(|label| Phone {
            number: format!("+1 {label:?}"),
            label,
            is_preferred: false,
        })
        .collect();
        card.set_phones(&phones);
        let addresses = [PostalAddress {
            street: "Main St 1\nFlat 2".to_owned(),
            city: "Springfield".to_owned(),
            label: Label::Home,
            ..PostalAddress::default()
        }];
        card.set_addresses(&addresses);
        let pages = [Page {
            address: "https://example.com/a,b;c".to_owned(),
            label: Label::Other,
        }];
        card.set_pages(&pages);
        card.set_birthday(Some(&yearly(2, 29)));
        card.touch(at("2026-12-01T08:00:00.7Z"));

        let text = card.to_text();
        assert_eq!(text.matches("\r\nEND:VCARD\r\n").count(), 1);
        let read = Contact::read_all(text.as_bytes()).unwrap().remove(0);
        assert_eq!(read, card);
        assert_eq!(
            (read.name(), read.full_name()),
            (name, "Sam Stone; Hill Jr.".to_owned())
        );
        assert_eq!(
            (read.nickname(), read.company().0),
            ("Sammy, S".to_owned(), "A, B; C".to_owned())
        );
        assert_eq!(read.note(), "one\ntwo\nEND:VCARD");
        assert_eq!(read.categories(), ["Friends", "A,B"]);
        assert_eq!((read.emails(), read.phones()), (emails.to_vec(), phones));
        assert_eq!(
            (read.addresses(), read.pages()),
            (addresses.to_vec(), pages.to_vec())
        );
        assert_eq!(read.birthday(), Some(yearly(2, 29)));
        assert_eq!(read.modified(), Some(at("2026-12-01T08:00:00Z")));

        let empty = Name::default();
        let mut card = read;
        card.set_name(&empty);
        card.set_emails(&[]);
        card.set_phones(&[]);
        card.set_addresses(&[]);
        card.set_pages(&[]);
        card.set_birthday(None);
        card.set_company("", "");
        card.set_title("");
        card.set_note("");
        card.set_nickname("");
        card.set_categories(&[]);
        assert_eq!(card.component().properties().len(), 6, "{}", card.to_text());
    }
}

#[test]
fn anniversaries_and_chats() {
    let mut lena = cards("apple.vcf").remove(0);
    let chats = lena.chats();
    assert_eq!(chats[0].service, "Signal");
    let mut more = chats.clone();
    more.push(Chat {
        address: "xmpp:lena@example.com".to_owned(),
        service: String::new(),
        label: Label::Custom("Work chat".to_owned()),
    });
    lena.set_chats(&more);
    assert_eq!(lena.chats(), more);

    let before = lena.clone();
    lena.set_anniversary(before.anniversary().as_ref());
    assert_eq!(lena, before);
    lena.set_anniversary(Some(&yearly(6, 21)));
    assert_eq!(lena.anniversary(), Some(yearly(6, 21)));
    assert_eq!(lena.to_text().matches("Anniversary").count(), 1);
    lena.set_anniversary(None);
    assert_eq!(
        (lena.anniversary(), lena.to_text().contains("Anniversary")),
        (None, false)
    );
    assert!(lena.to_text().contains("_$!<Brother>!$_"));

    for version in [CardVersion::V3, CardVersion::V4] {
        let mut card = Contact::new("1", version);
        card.set_anniversary(Some(&full("2015-06-20")));
        let read = Contact::read_all(card.to_text().as_bytes())
            .unwrap()
            .remove(0);
        assert_eq!(read.anniversary(), Some(full("2015-06-20")));
    }
}

#[test]
fn days_in_every_form() {
    let day = |line: &str| card(&format!("VERSION:4.0\n{line}")).birthday();
    let shown = |line: &str| match day(line) {
        Some(CardDate::Day(day)) => format!("{:?} {:?}", day.year(), day.month_day()),
        Some(CardDate::Words(words)) => words,
        None => String::new(),
    };
    assert_eq!(day("BDAY:19850412"), Some(full("1985-04-12")));
    assert_eq!(day("BDAY:1985-04-12T00:00:00Z"), Some(full("1985-04-12")));
    assert_eq!(day("BDAY;VALUE=date:--04-12"), Some(yearly(4, 12)));
    assert_eq!(shown("BDAY:1985-04"), "Some(1985) None");
    assert_eq!(shown("BDAY:1985"), "Some(1985) None");
    assert_eq!(shown("BDAY:--04"), "None None");
    assert_eq!(shown("BDAY:---12"), "None None");
    assert_eq!(
        shown("BDAY;VALUE=text:circa 1800\\, May"),
        "circa 1800, May"
    );
    for odd in [
        "19851301",
        "1985-04-31",
        "x",
        "-",
        "--",
        "---",
        "--1",
        "198504",
        "+985-04-12",
        "--04123",
        "é985",
    ] {
        assert_eq!(
            day(&format!("BDAY:{odd}")),
            Some(CardDate::Words(odd.to_owned())),
            "{odd}"
        );
    }
    assert_eq!(day("BDAY: "), None);
    assert_eq!(PartialDate::yearly(4, 31), None);
}

#[test]
fn a_card_goes_to_a_server_with_another_version() {
    for (name, bytes) in files("cards") {
        for card in Contact::read_all(&bytes).unwrap() {
            let other = match card.version() {
                CardVersion::V3 => CardVersion::V4,
                CardVersion::V4 => CardVersion::V3,
            };
            let there = card.to_version(other);
            assert_eq!(
                (there.version(), card.to_version(card.version())),
                (other, card.clone())
            );
            for one in [&there, &there.to_version(card.version())] {
                let one = Contact::read_all(one.to_text().as_bytes())
                    .unwrap()
                    .remove(0);
                assert_eq!(one.uid(), card.uid(), "{name}");
                assert_eq!(
                    (one.emails(), one.phones()),
                    (card.emails(), card.phones()),
                    "{name}"
                );
                assert_eq!(
                    (one.addresses(), one.pages()),
                    (card.addresses(), card.pages()),
                    "{name}"
                );
                assert_eq!(
                    (one.birthday(), one.anniversary()),
                    (card.birthday(), card.anniversary()),
                    "{name}"
                );
                assert_eq!(
                    (one.is_group(), one.members()),
                    (card.is_group(), card.members()),
                    "{name}"
                );
                assert_eq!(
                    (one.name(), one.modified()),
                    (card.name(), card.modified()),
                    "{name}"
                );
                let bytes = |card: &Contact| card.picture().and_then(|picture| picture.bytes());
                assert_eq!(bytes(&one), bytes(&card), "{name}");
            }
        }
    }
}

#[test]
fn groups() {
    for version in [CardVersion::V3, CardVersion::V4] {
        let mut group = Contact::new("g", version);
        group.set_full_name("Board");
        group.make_group();
        let members = [
            Member::Card("a".to_owned()),
            Member::Mailbox("b@example.com".to_owned()),
        ];
        group.set_members(&members);
        assert!(group.is_group());
        assert_eq!(group.members(), members);
        assert_eq!(
            group.to_text().contains("X-ADDRESSBOOKSERVER-KIND:group"),
            version == CardVersion::V3
        );
    }
    let mut board = cards("version4.vcf").remove(1);
    let mut members = board.members();
    members.remove(0);
    members.push(Member::Card("new".to_owned()));
    board.set_members(&members);
    assert_eq!(board.members(), members);
    assert!(
        board
            .to_text()
            .contains("MEMBER;PREF=1:mailto:sam@example.com")
    );
}

/// The name of a card is text; in a group some write it escaped too.
#[test]
fn a_member_is_known_by_a_name_with_a_comma() {
    let person = card(r"UID:a\,b");
    for member in ["urn:uuid:a,b", r"urn:uuid:a\,b", r"a\,b"] {
        let group = card(&format!("X-ADDRESSBOOKSERVER-MEMBER:{member}"));
        assert_eq!(group.members(), [Member::Card(person.uid())], "{member}");
    }
}

#[test]
fn something_to_show_is_always_found() {
    let shown = |lines: &str| card(lines).display_name();
    assert_eq!(shown("FN:\nN:Stone;Sam;;;"), "Sam Stone");
    assert_eq!(shown("N:;;;;\nORG:Example Ltd"), "Example Ltd");
    assert_eq!(shown("EMAIL:sam@example.com"), "sam@example.com");
    assert_eq!(shown("TEL:+1"), "+1");
    assert_eq!(shown("NOTE:x"), "");
    assert!(
        card("VERSION:3.0\nN:Stone;Sam;;;")
            .to_text()
            .contains("FN:Sam Stone")
    );
}

#[test]
fn files_without_a_card() {
    assert_eq!(Contact::read_all(b"").unwrap_err(), ReadError::NoCard);
    assert_eq!(
        Contact::read_all(b"BEGIN:VCALENDAR\nEND:VCALENDAR").unwrap_err(),
        ReadError::NoCard
    );
}

#[test]
fn nothing_private_is_in_the_debug_output() {
    for (_, bytes) in files("cards") {
        for card in Contact::read_all(&bytes).unwrap() {
            let text = format!(
                "{card:?}{:?}{:?}{:?}{:?}{:?}{:?}",
                card.name(),
                card.emails(),
                card.phones(),
                card.addresses(),
                card.members(),
                card.picture()
            );
            for private in ["example", "Lena", "Jonas", "Mateo", "+49", "Berlin"] {
                assert!(!text.contains(private), "{private}: {text}");
            }
        }
    }
}

/// What a change of the user's own wrote is taken from the server's answer, with its label; nothing else of the answer is.
#[test]
fn only_what_is_named_is_taken_from_another_card() {
    let read = |lines: &str| card(&format!("VERSION:3.0\nUID:1\n{lines}"));
    let mut seen = read(
        "FN:Ann Lee\nitem1.TEL:+49 1\nitem1.X-ABLabel:Boat\nNOTE:mine\nitem2.EMAIL:a@example.com\nitem2.X-ABLabel:Old",
    );
    let answer = read(
        "FN:Ann Fox\nNOTE:theirs\nitem1.TEL:+49 2\nitem1.X-ABLabel:Lake\nitem3.TEL:+49 3\nEMAIL:b@example.com",
    );
    seen.take_over(&["TEL"], &answer);
    let expected = read(
        "FN:Ann Lee\nitem1.TEL:+49 2\nitem1.X-ABLabel:Lake\nitem3.TEL:+49 3\nNOTE:mine\nitem2.EMAIL:a@example.com\nitem2.X-ABLabel:Old",
    );
    assert_eq!(seen.to_text(), expected.to_text());
    // What the answer has not is gone, and what was not here comes to the end.
    seen.take_over(&["NOTE", "NICKNAME"], &read("FN:X\nNICKNAME:Annie"));
    let text = seen.to_text();
    assert!(!text.contains("NOTE"));
    assert!(text.contains("NICKNAME:Annie") && text.contains("FN:Ann Lee"));
}
