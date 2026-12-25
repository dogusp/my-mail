use my_mail_model::{Birthday, ContactGroups};
use proptest::prelude::*;

use super::*;

const LIMITS: ContactLimits = ContactLimits {
    emails: 3,
    chats: 3,
    work_phones: 2,
    home_phones: 2,
    mobile_phones: 1,
    addresses: 1,
    pages: 1,
};

/// As at Microsoft.
const FEW: ContactAbilities = ContactAbilities {
    groups: ContactGroups::Names,
    favourites: false,
    directory: true,
    kinds_of_email: false,
    birthday_without_year: false,
    limits: Some(LIMITS),
};

/// As everywhere else.
const MANY: ContactAbilities = ContactAbilities {
    groups: ContactGroups::Items,
    favourites: true,
    directory: false,
    kinds_of_email: true,
    birthday_without_year: true,
    limits: None,
};

fn email(address: &str, label: ContactLabel) -> ContactEmail {
    ContactEmail {
        address: address.to_owned(),
        label,
        is_preferred: false,
    }
}

fn phone(number: &str, label: ContactLabel) -> ContactPhone {
    ContactPhone {
        number: number.to_owned(),
        label,
        is_preferred: false,
    }
}

fn page(address: &str, label: ContactLabel) -> ContactPage {
    ContactPage {
        address: address.to_owned(),
        label,
    }
}

fn chat(address: &str, service: &str) -> ContactChat {
    ContactChat {
        address: address.to_owned(),
        service: service.to_owned(),
        label: ContactLabel::Other,
    }
}

fn name(given: &str, family: &str) -> PersonName {
    PersonName {
        given: given.to_owned(),
        family: family.to_owned(),
        ..PersonName::default()
    }
}

fn lena(emails: &[&str], can: ContactAbilities) -> Own {
    let label = if can.kinds_of_email {
        ContactLabel::Work
    } else {
        ContactLabel::Other
    };
    let emails = emails.iter().map(|one| email(one, label.clone()));
    let mut own = Own::new(can);
    own.contact = ContactId::from_raw(if can.limits.is_some() { 1 } else { 2 });
    own.card.name = name("Lena", "Fischer");
    own.card.emails = emails.collect();
    own
}

fn new<T>(value: T) -> Entry<T> {
    Entry { id: 0, value }
}

fn both() -> Base {
    let mut work = lena(&["Lena@example.com", "l@example.com"], FEW);
    work.card.name.middle = "Marie".to_owned();
    work.card.company = "Example Ltd".to_owned();
    let private = lena(&["home@example.org", "lena@example.com"], MANY);
    Base::new(vec![work, private], None)
}

#[test]
fn what_both_say_stands_there_once() {
    let base = both();
    let shown: Vec<_> = base
        .card
        .emails
        .iter()
        .map(|one| one.value.address.as_str())
        .collect();
    assert_eq!(
        shown,
        ["Lena@example.com", "l@example.com", "home@example.org"]
    );
    let ids: Vec<_> = base.card.emails.iter().map(|one| one.id).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(
        (base.card.company.as_str(), base.card.name.middle.as_str()),
        ("Example Ltd", "Marie")
    );
    let mut one = lena(&["lena@m\u{fc}nchen.example"], FEW);
    one.card.company = "Example Ltd".to_owned();
    let two = lena(
        &["Lena@xn--mnchen-3ya.example", "lena@munchen.example"],
        MANY,
    );
    let addresses = Base::new(vec![one, two], None).card.emails;
    assert_eq!(addresses.len(), 2, "however it is written");
    // Twice in one contact it is two lines.
    let twice = Base::new(vec![lena(&["a@example.com", "A@example.com"], MANY)], None);
    assert_eq!(twice.card.emails.len(), 2);
    assert_eq!(Base::new(Vec::new(), None).card, FormCard::default());
}

#[test]
fn nothing_typed_writes_nothing() {
    let base = both();
    let plan = base.plan(&base.card).unwrap();
    assert!(plan.wishes.iter().all(ContactWish::is_empty));
}

#[test]
fn a_changed_name_goes_to_both_and_each_keeps_what_was_not_typed() {
    let base = both();
    let mut typed = base.card.clone();
    typed.name.family = " Fox ".to_owned();
    typed.job_title = "Lead".to_owned();
    let wishes = base.plan(&typed).unwrap().wishes;
    let names: Vec<_> = wishes
        .iter()
        .map(|wish| wish.name.clone().unwrap())
        .collect();
    assert_eq!(
        (names[0].middle.as_str(), names[0].family.as_str()),
        ("Marie", "Fox")
    );
    assert_eq!(
        (names[1].middle.as_str(), names[1].family.as_str()),
        ("", "Fox")
    );
    for wish in &wishes {
        assert_eq!(wish.fields(), [ContactField::Name, ContactField::JobTitle]);
    }
}

#[test]
fn a_line_is_changed_and_taken_out_where_it_stands() {
    let base = both();
    let mut typed = base.card.clone();
    typed.emails[1].value.address = "fischer@example.com".to_owned();
    typed.emails.remove(2);
    let wishes = base.plan(&typed).unwrap().wishes;
    let addresses = |wish: &ContactWish| -> Vec<String> {
        let emails = wish.emails.clone().unwrap();
        emails.into_iter().map(|one| one.address).collect()
    };
    assert_eq!(
        addresses(&wishes[0]),
        ["Lena@example.com", "fischer@example.com"]
    );
    assert_eq!(addresses(&wishes[1]), ["lena@example.com"]);
    // A line that was emptied is taken out too; the kind goes where kinds are kept.
    let mut typed = base.card.clone();
    typed.emails[0].value.address = " ".to_owned();
    let wishes = base.plan(&typed).unwrap().wishes;
    assert_eq!(addresses(&wishes[0]), ["l@example.com"]);
    assert_eq!(addresses(&wishes[1]), ["home@example.org"]);
    let mut typed = base.card.clone();
    typed.emails[0].value.label = ContactLabel::Home;
    let wishes = base.plan(&typed).unwrap().wishes;
    assert!(wishes[0].is_empty());
    assert_eq!(
        wishes[1].emails.as_ref().unwrap()[1].label,
        ContactLabel::Home
    );
}

#[test]
fn a_new_line_goes_wherever_there_is_room() {
    let base = both();
    let mut typed = base.card.clone();
    typed
        .emails
        .push(new(email("third@example.com", ContactLabel::Work)));
    typed
        .emails
        .push(new(email("fourth@example.com", ContactLabel::Home)));
    typed.phones.push(new(phone("+1 23", ContactLabel::Pager)));
    // An empty line is none.
    typed.phones.push(new(phone("", ContactLabel::Work)));
    typed.birthday = ContactDay::Day(Birthday::new(None, 5, 1).unwrap());
    let wishes = base.plan(&typed).unwrap().wishes;
    let work = wishes[0].emails.as_ref().unwrap();
    assert_eq!((work.len(), &work[2].label), (3, &ContactLabel::Other));
    assert_eq!(wishes[1].emails.as_ref().unwrap().len(), 4);
    assert_eq!((&wishes[0].phones, &wishes[0].birthday), (&None, &None));
    assert_eq!(wishes[1].phones.as_ref().unwrap().len(), 1);
    assert!(wishes[1].birthday.is_some());
}

#[test]
fn what_no_account_can_keep_is_said_at_its_line() {
    let base = Base::new(vec![lena(&["a@example.com", "b@example.com"], FEW)], None);
    let mut typed = base.card.clone();
    typed
        .emails
        .push(new(email("c@example.com", ContactLabel::Other)));
    typed
        .emails
        .push(new(email("d@example.com", ContactLabel::Other)));
    typed
        .emails
        .push(new(email("e@example", ContactLabel::Other)));
    typed.emails.push(new(email("e@", ContactLabel::Other)));
    typed.phones.push(new(phone("1", ContactLabel::Mobile)));
    typed.phones.push(new(phone("2", ContactLabel::Mobile)));
    typed.phones.push(new(phone("3", ContactLabel::Main)));
    typed.chats.push(new(chat("lena", "matrix")));
    typed.birthday = ContactDay::Day(Birthday::new(None, 5, 1).unwrap());
    let found = base.plan(&typed).unwrap_err();
    let expected = [
        Trouble::NoRoom {
            field: ContactField::Emails,
            line: 3,
            most: 3,
        },
        Trouble::NoRoom {
            field: ContactField::Emails,
            line: 4,
            most: 3,
        },
        Trouble::NotAnAddress { line: 5 },
        Trouble::NoRoom {
            field: ContactField::Phones,
            line: 1,
            most: 1,
        },
        Trouble::NoSuchKind {
            field: ContactField::Phones,
            line: 2,
        },
        Trouble::NoSuchKind {
            field: ContactField::Chats,
            line: 0,
        },
        Trouble::NeedsYear,
    ];
    assert_eq!(found, expected);
    // A wrong address that was there already stops nobody.
    let odd = Base::new(vec![lena(&["no address"], MANY)], None);
    let mut typed = odd.card.clone();
    typed.notes = "x".to_owned();
    assert!(odd.plan(&typed).is_ok());
}

#[test]
fn a_line_that_becomes_another_kind_needs_room_as_well() {
    let mut own = lena(&["a@example.com"], FEW);
    own.card.phones = vec![
        phone("1", ContactLabel::Mobile),
        phone("2", ContactLabel::Work),
    ];
    let base = Base::new(vec![own], None);
    let mut typed = base.card.clone();
    typed.phones[1].value.label = ContactLabel::Mobile;
    let field = ContactField::Phones;
    assert_eq!(
        base.plan(&typed),
        Err(vec![Trouble::NoRoom {
            field,
            line: 1,
            most: 1
        }])
    );
    typed.phones[1].value.label = ContactLabel::Pager;
    assert_eq!(
        base.plan(&typed),
        Err(vec![Trouble::NoSuchKind { field, line: 1 }])
    );
    typed.phones[1].value.label = ContactLabel::Mobile;
    typed.phones[0].value.label = ContactLabel::Home;
    assert!(base.plan(&typed).is_ok());
}

#[test]
fn nobody_without_a_name_and_an_address_is_kept() {
    let mut typed = FormCard {
        notes: "x".to_owned(),
        ..FormCard::default()
    };
    assert_eq!(troubles(&MANY, &typed), [Trouble::Nobody]);
    typed
        .emails
        .push(new(email("a@example.com", ContactLabel::Work)));
    assert_eq!(troubles(&FEW, &typed), []);
    assert_eq!(Base::default().plan(&typed), Err(vec![Trouble::NoPlace]));
    let base = Base::new(vec![lena(&[], MANY)], None);
    let mut typed = base.card.clone();
    typed.name = PersonName::default();
    assert_eq!(base.plan(&typed), Err(vec![Trouble::Nobody]));
}

#[test]
fn what_is_not_all_here_stays_as_it_is() {
    let mut own = lena(&["a@example.com"], MANY);
    own.locked = vec![ContactField::Emails, ContactField::Notes];
    let base = Base::new(vec![own], None);
    let mut typed = base.card.clone();
    typed.company = "Example Ltd".to_owned();
    assert!(base.plan(&typed).is_ok());
    typed
        .emails
        .push(new(email("b@example.com", ContactLabel::Work)));
    assert_eq!(
        base.plan(&typed),
        Err(vec![Trouble::Locked(ContactField::Emails)])
    );
    typed.emails.truncate(1);
    typed.emails[0].value.address = "c@example.com".to_owned();
    typed.notes = "x".to_owned();
    let locked = [ContactField::Notes, ContactField::Emails].map(Trouble::Locked);
    assert_eq!(base.plan(&typed), Err(locked.to_vec()));
}

#[test]
fn room_and_kinds_are_known_while_typing() {
    let mut card = FormCard::from(&lena(&["a@example.com", "b@example.com"], FEW).card);
    let has =
        |card: &FormCard, can: &[ContactAbilities], field, kind| has_room(can, card, field, &kind);
    assert!(has(
        &card,
        &[FEW],
        ContactField::Emails,
        ContactLabel::Other
    ));
    card.emails
        .push(new(email("c@example.com", ContactLabel::Work)));
    assert!(!has(
        &card,
        &[FEW],
        ContactField::Emails,
        ContactLabel::Work
    ));
    assert!(has(
        &card,
        &[FEW, MANY],
        ContactField::Emails,
        ContactLabel::Work
    ));
    card.phones.push(new(phone("1", ContactLabel::Mobile)));
    assert!(!has(
        &card,
        &[FEW],
        ContactField::Phones,
        ContactLabel::Mobile
    ));
    assert!(has(&card, &[FEW], ContactField::Phones, ContactLabel::Work));
    assert!(!has(
        &card,
        &[FEW],
        ContactField::Phones,
        ContactLabel::Pager
    ));
    assert!(has(
        &card,
        &[FEW],
        ContactField::Addresses,
        ContactLabel::Work
    ));
    assert!(has(&card, &[FEW], ContactField::Pages, ContactLabel::Home));
    assert!(has(&card, &[FEW], ContactField::Chats, ContactLabel::Other));
    assert!(has(&card, &[FEW], ContactField::Notes, ContactLabel::Other));
    assert_eq!(kinds(&FEW, ContactField::Emails), []);
    assert_eq!(kinds(&FEW, ContactField::Phones).len(), 3);
    assert_eq!(kinds(&FEW, ContactField::Pages), []);
    for (can, field) in [
        (MANY, ContactField::Emails),
        (MANY, ContactField::Phones),
        (MANY, ContactField::Pages),
        (FEW, ContactField::Addresses),
    ] {
        assert!(kinds(&can, field).len() >= 3);
    }
}

#[test]
fn a_new_version_keeps_the_numbers_of_its_lines() {
    let before = both();
    let mut own = before.own.clone();
    own[0].card.emails[1].address = "other@example.com".to_owned();
    own[1]
        .card
        .emails
        .insert(0, email("new@example.org", ContactLabel::Home));
    let now = Base::new(own, Some(&before));
    let ids: Vec<_> = now
        .card
        .emails
        .iter()
        .map(|one| (one.id, one.value.address.as_str()))
        .collect();
    assert_eq!(
        ids,
        [
            (1, "Lena@example.com"),
            (2, "other@example.com"),
            (4, "new@example.org"),
            (3, "home@example.org")
        ]
    );
}

#[test]
fn a_form_opened_again_finds_its_lines_by_what_they_say() {
    let of = |addresses: &[&str]| Base::new(vec![lena(addresses, MANY)], None).card;
    let said = |card: &FormCard| -> Vec<String> {
        let address = |one: &Entry<ContactEmail>| one.value.address.clone();
        card.emails.iter().map(address).collect()
    };
    let seen = of(&["a@example.com", "b@example.com"]);
    let mut typed = seen.clone();
    typed.emails[1].value.address = "mine@example.com".to_owned();
    typed
        .emails
        .push(new(email("c@example.com", ContactLabel::Work)));

    // Somebody else put one in front: every line has another number now.
    let now = of(&["new@example.com", "a@example.com", "b@example.com"]);
    let free = merged_again(&seen, &typed, &now);
    assert_eq!(free.conflicts, []);
    assert_eq!(
        said(&free.card),
        [
            "new@example.com",
            "a@example.com",
            "mine@example.com",
            "c@example.com"
        ]
    );
    // The changed one says something else by now: both stand there, and the user is asked.
    let now = of(&["a@example.com", "theirs@example.com"]);
    let met = merged_again(&seen, &typed, &now);
    assert_eq!(met.conflicts, [ContactField::Emails]);
    assert_eq!(
        said(&met.card),
        [
            "a@example.com",
            "theirs@example.com",
            "mine@example.com",
            "c@example.com"
        ]
    );
    // One that was left alone and is gone stays gone.
    let now = of(&["b@example.com"]);
    let gone = merged_again(&seen, &typed, &now);
    assert_eq!(gone.conflicts, []);
    assert_eq!(said(&gone.card), ["mine@example.com", "c@example.com"]);
}

#[test]
fn what_changed_elsewhere_and_what_was_typed_come_together() {
    let before = both();
    let mut own = before.own.clone();
    own[0].card.emails[1].address = "other@example.com".to_owned();
    own[1].card.emails.remove(0);
    own[0].card.job_title = "Lead".to_owned();
    own[0].card.company = "Third".to_owned();
    let now = Base::new(own, Some(&before));

    let mut typed = before.card.clone();
    typed.notes = "x".to_owned();
    typed
        .emails
        .push(new(email("fourth@example.com", ContactLabel::Work)));
    let free = merged(&before.card, &typed, &now.card);
    assert_eq!(free.conflicts, []);
    assert_eq!(
        (free.card.job_title.as_str(), free.card.notes.as_str()),
        ("Lead", "x")
    );
    let addresses: Vec<_> = free
        .card
        .emails
        .iter()
        .map(|one| one.value.address.as_str())
        .collect();
    assert_eq!(
        addresses,
        [
            "Lena@example.com",
            "other@example.com",
            "fourth@example.com"
        ]
    );

    typed.company = "Mine".to_owned();
    typed.emails[1].value.address = "mine@example.com".to_owned();
    let mut met = merged(&before.card, &typed, &now.card);
    assert_eq!(met.conflicts, [ContactField::Company, ContactField::Emails]);
    assert_eq!(
        (
            met.card.company.as_str(),
            met.card.emails[1].value.address.as_str()
        ),
        ("Mine", "mine@example.com")
    );
    for field in met.conflicts.clone() {
        met.card.take(field, &now.card);
    }
    assert_eq!(
        (met.card.company.as_str(), &met.card.emails),
        ("Third", &now.card.emails)
    );

    // The same said by both is no conflict; what somebody else took out and the user changed is.
    typed.company = "Third".to_owned();
    typed.emails[1].value.address = "other@example.com".to_owned();
    assert_eq!(merged(&before.card, &typed, &now.card).conflicts, []);
    typed.emails[2].value.address = "mine@example.org".to_owned();
    let met = merged(&before.card, &typed, &now.card);
    assert_eq!(met.conflicts, [ContactField::Emails]);
    assert!(
        met.card
            .emails
            .iter()
            .any(|one| one.id == 0 && one.value.address == "mine@example.org")
    );
}

#[test]
fn two_contacts_become_one_and_what_is_lost_is_said() {
    let mut one = lena(&["a@example.com"], FEW);
    one.card.company = "Example Ltd".to_owned();
    let mut other = lena(&["A@example.com", "b@example.com"], FEW).card;
    other.name.middle = "Marie".to_owned();
    other.company = "example  ltd".to_owned();
    other.phones = vec![phone("1", ContactLabel::Mobile)];
    other.birthday = ContactDay::Day(Birthday::new(Some(1990), 5, 1).unwrap());
    other.pages = vec![page("https://example.com", ContactLabel::Work)];
    let made = united(&one, &other);
    assert_eq!(made.lost, []);
    assert_eq!(made.card.name.middle, "Marie");
    let addresses: Vec<_> = made
        .card
        .emails
        .iter()
        .map(|one| one.address.as_str())
        .collect();
    assert_eq!(addresses, ["a@example.com", "b@example.com"]);
    assert_eq!((made.card.phones.len(), made.card.pages.len()), (1, 1));
    assert!(made.card.birthday != ContactDay::Unsaid && made.wish.company.is_none());

    one.card.phones = vec![phone("2", ContactLabel::Mobile)];
    one.card.birthday = ContactDay::Day(Birthday::new(Some(1991), 5, 1).unwrap());
    other.company = "Third".to_owned();
    other.name.family = "Fox".to_owned();
    one.locked = vec![ContactField::Pages];
    let made = united(&one, &other);
    let lost = [
        ContactField::Name,
        ContactField::Company,
        ContactField::Phones,
        ContactField::Pages,
        ContactField::Birthday,
    ];
    assert_eq!(made.lost, lost);
    assert_eq!(made.wish.fields(), [ContactField::Emails]);
    let nothing = united(&one, &one.card.clone());
    assert!(nothing.wish.is_empty() && nothing.lost.is_empty());
}

fn label() -> impl Strategy<Value = ContactLabel> {
    proptest::sample::select(vec![
        ContactLabel::Work,
        ContactLabel::Home,
        ContactLabel::Mobile,
        ContactLabel::Pager,
        ContactLabel::Other,
    ])
}

fn own() -> impl Strategy<Value = Own> {
    let emails = proptest::collection::btree_set(0_u8..6, 0..4);
    let phones = proptest::collection::btree_map(0_u8..6, label(), 0..4);
    (any::<bool>(), emails, phones, "[ab]{0,1}", "[ab]{0,1}").prop_map(
        |(is_few, emails, phones, family, company)| {
            let can = if is_few { FEW } else { MANY };
            let mut own = Own::new(can);
            own.contact = ContactId::from_raw(1);
            own.card.name = name("Lena", &family);
            own.card.company = company;
            let kind = if is_few {
                ContactLabel::Other
            } else {
                ContactLabel::Work
            };
            own.card.emails = emails
                .iter()
                .map(|one| email(&format!("{one}@example.com"), kind.clone()))
                .collect();
            // More than there is room for can be there already.
            let phones = phones
                .iter()
                .map(|(number, label)| phone(&number.to_string(), label.clone()));
            own.card.phones = phones.filter_map(|one| one.fitted(&can)).collect();
            own
        },
    )
}

#[derive(Debug, Clone)]
enum Typed {
    Family(String),
    Email(u8),
    Phone(u8, ContactLabel),
    ChangeEmail(usize, u8),
    ChangePhone(usize, ContactLabel),
    DropEmail(usize),
    DropPhone(usize),
}

fn typed() -> impl Strategy<Value = Typed> {
    prop_oneof![
        "[ab]{0,1}".prop_map(Typed::Family),
        (0_u8..9).prop_map(Typed::Email),
        ((0_u8..9), label()).prop_map(|(number, label)| Typed::Phone(number, label)),
        ((0_usize..4), (6_u8..9)).prop_map(|(line, address)| Typed::ChangeEmail(line, address)),
        ((0_usize..4), label()).prop_map(|(line, label)| Typed::ChangePhone(line, label)),
        (0_usize..4).prop_map(Typed::DropEmail),
        (0_usize..4).prop_map(Typed::DropPhone),
    ]
}

fn typing(card: &mut FormCard, what: Vec<Typed>) {
    for one in what {
        match one {
            Typed::Family(text) => card.name.family = text,
            Typed::Email(address) => card.emails.push(new(email(
                &format!("{address}@example.com"),
                ContactLabel::Work,
            ))),
            Typed::Phone(number, label) => card.phones.push(new(phone(&number.to_string(), label))),
            Typed::ChangeEmail(line, address) => {
                if let Some(entry) = card.emails.get_mut(line) {
                    entry.value.address = format!("{address}@example.com");
                }
            }
            Typed::ChangePhone(line, label) => {
                if let Some(entry) = card.phones.get_mut(line) {
                    entry.value.label = label;
                }
            }
            Typed::DropEmail(line) if line < card.emails.len() => drop(card.emails.remove(line)),
            Typed::DropPhone(line) if line < card.phones.len() => drop(card.phones.remove(line)),
            Typed::DropEmail(_) | Typed::DropPhone(_) => {}
        }
    }
}

proptest! {
    /// Whatever is typed: it is refused, or it stands in at least one contact, what was taken out stands in none, no contact holds more
    /// than it can, and what was left alone is as it was.
    #[test]
    fn a_saved_form_says_what_was_typed(own in proptest::collection::vec(own(), 1..4), what in proptest::collection::vec(typed(), 0..6)) {
        let base = Base::new(own.clone(), None);
        let mut card = base.card.clone();
        typing(&mut card, what);
        let Ok(plan) = base.plan(&card) else {
            return Ok(());
        };
        prop_assert_eq!(plan.wishes.len(), own.len());
        let after: Vec<Own> = own.iter().zip(&plan.wishes).map(|(own, wish)| {
            Own { card: own.card.with(wish), ..own.clone() }
        }).collect();
        for (own, after) in own.iter().zip(&after) {
            if let Some(limits) = &own.can.limits {
                for one in &after.card.phones {
                    let count = |list: &[ContactPhone]| list.iter().filter(|other| other.label == one.label).count();
                    prop_assert!(count(&after.card.phones) <= one.slot(limits).1.max(count(&own.card.phones)));
                }
                prop_assert!(after.card.emails.len() <= limits.emails.max(own.card.emails.len()));
            }
            prop_assert_eq!(&after.card.company, &own.card.company);
            // Another last name than the one that was shown was seen by nobody.
            let is_unseen = !own.card.name.family.is_empty() && own.card.name.family != base.card.name.family;
            prop_assert!(!is_unseen || after.card.name == own.card.name);
            for one in &own.card.phones {
                let is_there = card.phones.iter().any(|entry| entry.id != 0 && entry.value == *one);
                prop_assert!(!is_there || after.card.phones.contains(one));
            }
        }
        let now = Base::new(after, Some(&base)).card;
        let keys = |card: &FormCard| {
            let emails = card.emails.iter().map(|one| one.value.key());
            let phones = card.phones.iter().map(|one| one.value.key());
            emails.chain(phones).collect::<std::collections::BTreeSet<_>>()
        };
        prop_assert_eq!(keys(&now), keys(&card));
        if card.name != base.card.name {
            prop_assert_eq!(&now.name.family, &card.name.family);
        }
    }

    #[test]
    fn merging_loses_nothing(
        own in proptest::collection::vec(own(), 1..3),
        mine in proptest::collection::vec(typed(), 0..5),
        theirs in proptest::collection::vec(typed(), 0..5),
    ) {
        let seen = Base::new(own, None).card;
        let (mut typed, mut now) = (seen.clone(), seen.clone());
        typing(&mut typed, mine);
        typing(&mut now, theirs);
        // Whoever changed it elsewhere has numbers of their own.
        let next = 100;
        for (number, entry) in (next..).zip(now.emails.iter_mut().filter(|entry| entry.id == 0)) {
            entry.id = number;
        }
        for (number, entry) in (next * 2..).zip(now.phones.iter_mut().filter(|entry| entry.id == 0)) {
            entry.id = number;
        }
        prop_assert_eq!(&merged(&seen, &seen, &now).card, &now);
        let both = merged(&seen, &typed, &now);
        prop_assert_eq!(&both.card.name, if typed.name == seen.name { &now.name } else { &typed.name });
        for entry in &typed.emails {
            let is_mine = !seen.emails.contains(entry);
            prop_assert!(!is_mine || both.card.emails.iter().any(|there| there.value.key() == entry.value.key()));
        }
        for entry in &now.emails {
            let is_theirs = !seen.emails.iter().any(|before| before.id == entry.id);
            prop_assert!(!is_theirs || both.card.emails.contains(entry));
        }
    }
}

/// Where two accounts say different things the form shows one of them, and the other one is not written over.
#[test]
fn what_another_account_says_otherwise_is_never_written_over_unseen() {
    let day = |month| ContactDay::Day(Birthday::new(Some(1990), month, 2).unwrap());
    let mut work = lena(&["lena@example.com"], FEW);
    work.card.nickname = "Leni".to_owned();
    work.card.notes = "Budget owner".to_owned();
    work.card.company = "Example Ltd".to_owned();
    work.card.department = "Platform".to_owned();
    work.card.job_title = "Lead".to_owned();
    work.card.birthday = day(2);
    let mut private = lena(&["lena@example.com"], MANY);
    private.card.name.family = "Fischer-Braun".to_owned();
    private.card.nickname = "Lenchen".to_owned();
    private.card.notes = "Allergic to nuts".to_owned();
    private.card.company = "Choir".to_owned();
    private.card.department = "Alto".to_owned();
    private.card.job_title = "Treasurer".to_owned();
    private.card.birthday = day(3);
    let base = Base::new(vec![work.clone(), private.clone()], None);
    let mut typed = base.card.clone();
    typed.name.family = "Fox".to_owned();
    typed.name.middle = "Marie".to_owned();
    typed.nickname = "Lee".to_owned();
    typed.notes = "Budget owner until May".to_owned();
    typed.company = "Example Org".to_owned();
    typed.department = String::new();
    typed.job_title = "Head".to_owned();
    typed.birthday = day(4);
    let wishes = base.plan(&typed).unwrap().wishes;
    assert_eq!(wishes[0].fields().len(), 7);
    assert!(wishes[1].is_empty(), "{:?}", wishes[1].fields());

    // Who says the same, or nothing, follows.
    private.card = work.card.clone();
    private.card.notes = String::new();
    private.card.name = PersonName::default();
    let base = Base::new(vec![work, private], None);
    typed.emails.clone_from(&base.card.emails);
    let wishes = base.plan(&typed).unwrap().wishes;
    assert_eq!(wishes[1].fields(), wishes[0].fields());
    assert_eq!(wishes[1].notes, wishes[0].notes);
}

/// The same number, written in another way and of another kind: one line, of which each keeps what the form didn't show.
#[test]
fn a_line_that_is_changed_keeps_what_another_account_says_of_it() {
    let mut work = lena(&["lena@example.com"], FEW);
    work.card.phones = vec![phone("+49 30 1", ContactLabel::Work)];
    let mut private = lena(&["LENA@example.com"], MANY);
    private.card.phones = vec![phone("+49301", ContactLabel::Home)];
    let base = Base::new(vec![work.clone(), private.clone()], None);
    // Microsoft keeps no kinds of addresses; what the other one says is shown.
    assert_eq!(base.card.emails[0].value.label, ContactLabel::Work);
    let after = |change: &dyn Fn(&mut FormCard)| {
        let mut typed = base.card.clone();
        change(&mut typed);
        base.plan(&typed).unwrap().wishes
    };
    let wishes = after(&|card| card.phones[0].value.label = ContactLabel::Mobile);
    assert_eq!(
        wishes[0].phones,
        Some(vec![phone("+49 30 1", ContactLabel::Mobile)])
    );
    assert_eq!(wishes[1].phones, None);
    let wishes = after(&|card| card.phones[0].value.number = "+49 30 2".to_owned());
    assert_eq!(
        wishes[1].phones,
        Some(vec![phone("+49 30 2", ContactLabel::Home)])
    );
    let wishes = after(&|card| card.emails[0].value.label = ContactLabel::Home);
    assert!(wishes[0].is_empty());
    assert_eq!(
        wishes[1].emails,
        Some(vec![email("LENA@example.com", ContactLabel::Home)])
    );

    let street = |street: &str, po_box: &str, label| ContactPostal {
        street: street.to_owned(),
        po_box: po_box.to_owned(),
        label,
        ..no_address(ContactLabel::Other)
    };
    work.card.addresses = vec![street("Hafenplatz 4", "", ContactLabel::Work)];
    private.card.addresses = vec![street("hafenplatz  4", "", ContactLabel::Home)];
    let base = Base::new(vec![work, private], None);
    let mut typed = base.card.clone();
    typed.addresses[0].value.code = "10963".to_owned();
    let wishes = base.plan(&typed).unwrap().wishes;
    let private = &wishes[1].addresses.as_ref().unwrap()[0];
    assert_eq!(
        (&*private.street, &*private.code),
        ("hafenplatz  4", "10963")
    );
    assert_eq!(private.label, ContactLabel::Home);
}

/// The same address, written otherwise in the other account; she moved.
#[test]
fn an_address_that_is_changed_is_whole_in_every_account() {
    let place = |street: &str, code: &str, city: &str| ContactPostal {
        street: street.to_owned(),
        code: code.to_owned(),
        city: city.to_owned(),
        ..no_address(ContactLabel::Home)
    };
    let mut work = lena(&["lena@example.com"], FEW);
    work.card.addresses = vec![place("Hafenplatz 4", "10963", "Berlin")];
    let mut private = lena(&["lena@example.com"], MANY);
    private.card.addresses = vec![place("Hafenplatz 4", "10963", "BERLIN")];
    let base = Base::new(vec![work, private], None);
    assert_eq!(base.card.addresses.len(), 1, "one line is shown");
    let mut typed = base.card.clone();
    typed.addresses[0].value = place("Domstrasse 9", "50668", "Cologne");
    let wishes = base.plan(&typed).unwrap().wishes;
    assert_eq!(
        wishes[1].addresses, wishes[0].addresses,
        "neither the old nor the new address"
    );
}

/// A chat of the same service, written otherwise.
#[test]
fn a_chat_that_is_changed() {
    let mut work = lena(&["lena@example.com"], MANY);
    work.card.chats = vec![chat("lena", "Matrix")];
    let mut private = lena(&["lena@example.com"], MANY);
    private.card.chats = vec![chat("lena", "matrix")];
    let base = Base::new(vec![work, private], None);
    assert_eq!(base.card.chats.len(), 1);
    let mut typed = base.card.clone();
    typed.chats[0].value = chat("lena.f", "Signal");
    let wishes = base.plan(&typed).unwrap().wishes;
    assert_eq!(wishes[1].chats, wishes[0].chats);
}

/// What is cleared, and what only the second says.
#[test]
fn cleared_and_second_only() {
    let mut work = lena(&["lena@example.com"], FEW);
    work.card.notes = "A".to_owned();
    let mut private = lena(&["lena@example.com"], MANY);
    private.card.notes = "B".to_owned();
    private.card.company = "Choir".to_owned();
    let base = Base::new(vec![work, private], None);
    let mut typed = base.card.clone();
    typed.notes = String::new();
    typed.company = String::new();
    let wishes = base.plan(&typed).unwrap().wishes;
    assert_eq!(
        (wishes[0].notes.as_deref(), wishes[1].notes.as_deref()),
        (Some(""), None)
    );
    assert_eq!(
        (wishes[0].company.as_deref(), wishes[1].company.as_deref()),
        (None, Some(""))
    );
}

/// Only the street is another one now: the city is saved as it is seen, in both.
#[test]
fn an_address_is_saved_as_it_is_seen() {
    let place = |street: &str, city: &str| ContactPostal {
        street: street.to_owned(),
        city: city.to_owned(),
        ..no_address(ContactLabel::Home)
    };
    let mut work = lena(&["lena@example.com"], FEW);
    work.card.addresses = vec![place("Main Street 1", "Springfield")];
    let mut private = lena(&["lena@example.com"], MANY);
    private.card.addresses = vec![place("Main  Street 1", "SPRINGFIELD")];
    let base = Base::new(vec![work, private], None);
    let mut typed = base.card.clone();
    typed.addresses[0].value.street = "Main Street 9".to_owned();
    let wishes = base.plan(&typed).unwrap().wishes;
    let seen = Some(vec![place("Main Street 9", "Springfield")]);
    assert_eq!((&wishes[0].addresses, &wishes[1].addresses), (&seen, &seen));
}
