//! The form of a contact and the two panels of the groups, told as the core tells them.

use my_mail_core::AccountId;
use my_mail_core::contacts::{
    ContactCard, ContactField, ContactLabel, ContactLimits, ContactsCommand, ContactsEvent, Deed,
    Did, Form, FormCard, FormPlace, FormState, FormTrouble, GroupChoice, NotDone,
};

use super::super::contact_details_view::tests::{card, email, phone, place};
use super::super::contact_groups_view::GroupsView;
use super::super::contacts_doing::{Does, NewContact};
use super::super::contacts_view::tests::{abilities, contact, group, person, two_accounts};
use super::super::group_people_view::PeopleView;
use super::super::when::tests::{NOW, calendar};
use super::{Choice, ClosedForm, Face, FormView};

struct Bench {
    view: FormView,
    work: AccountId,
    private: AccountId,
}

impl Bench {
    fn new() -> Self {
        let (data, work, private) = two_accounts();
        let mut view = FormView::default();
        view.set_data(&data);
        Self {
            view,
            work,
            private,
        }
    }

    /// Work keeps three addresses and one mobile number, as Microsoft does; Personal any.
    fn form(&self, number: u64, card: &ContactCard) -> Form {
        let mut limited = abilities();
        limited.limits = Some(ContactLimits {
            emails: 3,
            chats: 1,
            addresses: 1,
            home_phones: 2,
            work_phones: 2,
            mobile_phones: 1,
            pages: 1,
        });
        limited.birthday_without_year = false;
        Form {
            form: number,
            version: 1,
            state: FormState::Ready,
            contact: None,
            card: FormCard::from(card),
            places: vec![
                FormPlace {
                    place: place(1, self.work),
                    can: limited,
                },
                FormPlace {
                    place: place(2, self.private),
                    can: abilities(),
                },
            ],
            place: Some(place(1, self.work).id),
            groups: vec![
                (group(1, self.work, "Board", 7), false),
                (group(2, self.private, "Family", 2), false),
            ],
            locked: Vec::new(),
        }
    }

    fn tell(&mut self, form: Form) {
        self.view.apply(&ContactsEvent::Form(Box::new(form)));
    }

    fn started(card: &ContactCard) -> Self {
        let mut bench = Self::new();
        bench.view.start_new(NewContact {
            card: card.clone(),
            account: None,
        });
        let form = bench.form(1, card);
        bench.tell(form);
        bench.view.take_effects();
        bench
    }

    /// The form of somebody who is there.
    fn editing(card: &ContactCard, places: std::ops::Range<usize>) -> Self {
        let mut bench = Self::new();
        bench.view.edit(contact(1), "email");
        assert_eq!(
            bench.view.take_effects(),
            [Does::Send(ContactsCommand::Edit {
                form: 1,
                contact: contact(1)
            })]
        );
        let form = bench.edited(1, card, places);
        bench.tell(form);
        bench
    }

    fn edited(&self, version: u64, card: &ContactCard, places: std::ops::Range<usize>) -> Form {
        let mut form = self.form(1, card);
        form.places = form.places.drain(places).collect();
        (form.version, form.contact, form.place) = (version, Some(contact(1)), None);
        form
    }

    /// The number of the form that was opened last.
    fn number(&self) -> u64 {
        self.view.number
    }

    /// Somebody who is there, with the lines counted as the core does it.
    fn edited_as(&self, number: u64, card: &ContactCard) -> Form {
        let mut form = self.edited(1, card, 0..1);
        form.form = number;
        for (id, entry) in (1..).zip(&mut form.card.emails) {
            entry.id = id;
        }
        form
    }

    fn face(&self) -> Face {
        self.view.face(&calendar(NOW))
    }

    fn write(&mut self, id: &str, text: &str) {
        self.view.set_text(id, text, &calendar(NOW));
    }

    fn save(&mut self) -> Vec<Does> {
        self.view.save(&calendar(NOW));
        self.view.take_effects()
    }
}

fn chosen(choices: &[Choice]) -> Vec<&str> {
    choices
        .iter()
        .filter(|one| one.chosen)
        .map(|one| &*one.text)
        .collect()
}

#[test]
#[allow(clippy::too_many_lines)] // One form from its opening to the answer.
fn a_new_contact_is_typed_and_saved() {
    let mut bench = Bench::new();
    assert_eq!(bench.face().state, "loading");
    bench.view.start_new(NewContact::default());
    let new = ContactsCommand::New {
        form: 1,
        card: Box::default(),
        account: None,
    };
    assert_eq!(bench.view.take_effects(), [Does::Send(new)]);
    let form = bench.form(1, &ContactCard::default());
    bench.tell(form);
    let face = bench.face();
    assert_eq!(
        (face.state, &*face.window_title, &*face.keep_in),
        ("ready", "New contact", "Work · Contacts")
    );
    assert_eq!(
        (
            face.emails.len(),
            face.phones.len(),
            face.changed,
            face.can_save
        ),
        (1, 1, false, true)
    );
    let chips: Vec<&str> = face.chips.iter().map(|chip| chip.text).collect();
    assert_eq!(
        chips,
        [
            "Postal address",
            "Birthday",
            "Nickname",
            "Website",
            "Notes",
            "Group"
        ]
    );
    for (id, text) in [
        ("given", "Lena"),
        ("family", "Fischer"),
        ("company", "Example Ltd"),
        ("job", "Lead"),
        ("shoe", "38"),
    ] {
        bench.write(id, text);
    }
    bench
        .view
        .set_entry("email", &face.emails[0].id, "lena@example.com");
    for chip in [
        "nickname", "notes", "group", "website", "postal", "nickname",
    ] {
        bench.view.add_field(chip);
    }
    bench.write("nickname", "Leni");
    bench.write("notes", "Prefers mornings.");
    let face = bench.face();
    assert_eq!(
        (
            &*face.shown.0.join(" "),
            face.websites.len(),
            face.postals.len()
        ),
        ("nickname notes group", 1, 1)
    );
    let labels: Vec<&str> = face.postals[0].parts.iter().map(|part| part.1).collect();
    assert_eq!(labels, ["Street", "Postcode", "City", "Region", "Country"]);
    for (part, text) in [
        ("street", "Main Street 1"),
        ("code", "12345"),
        ("city", "Springfield"),
        ("region", "North"),
        ("country", "Nowhere"),
        ("moon", "x"),
    ] {
        bench.view.set_postal(&face.postals[0].id, part, text);
    }
    bench
        .view
        .set_entry("website", &face.websites[0].id, "https://example.com");
    bench.view.set_group(0, true);
    assert_eq!(bench.face().groups_text, "Board");
    assert!(bench.face().changed);

    let effects = bench.save();
    let [
        Does::Send(ContactsCommand::Save {
            form: 1,
            version: 1,
            place: Some(_),
            card,
            groups,
        }),
    ] = &effects[..]
    else {
        panic!("{effects:?}")
    };
    assert!(
        card.emails[0].id == 0 && card.addresses[0].id == 0,
        "the core numbers them"
    );
    assert_eq!(
        (
            &*card.emails[0].value.address,
            &*card.addresses[0].value.city
        ),
        ("lena@example.com", "Springfield")
    );
    assert_eq!(groups, &[group(1, bench.work, "", 0).id]);
    assert_eq!(
        (bench.face().state, bench.save()),
        ("saving", vec![]),
        "once"
    );
    bench.view.close();
    assert_eq!(bench.view.take_effects(), [], "it is being saved");
    bench.view.apply(&ContactsEvent::Saved {
        form: 1,
        contact: Some(contact(9)),
    });
    assert_eq!(
        bench.view.take_effects(),
        [Does::Finished, Does::Person(contact(9))]
    );
}

#[test]
fn what_there_is_no_room_for_is_said_before_saving() {
    let mut bench = Bench::started(&ContactCard::default());
    for _ in 0..5 {
        bench.view.add_entry("email");
    }
    let face = bench.face();
    let addresses = ["a@example.com", "b@example.com", "c@example.com"];
    for (typed, address) in face.emails.iter().zip(addresses) {
        bench.view.set_entry("email", &typed.id, address);
    }
    bench.view.add_entry("email");
    let face = bench.face();
    assert_eq!(
        (face.emails.len(), face.can_add_email, &*face.email_note),
        (3, false, "Microsoft keeps three addresses for a person.")
    );

    let first = face.phones[0].id.clone();
    bench.view.set_kind("phone", &first, "mobile");
    bench.view.set_entry("phone", &first, "+49 30 5550 0142");
    bench.view.add_entry("phone");
    let second = bench.face().phones[1].id.clone();
    bench.view.set_entry("phone", &second, "+49 30 5550 0143");
    bench.view.set_kind("phone", &second, "mobile");
    let face = bench.face();
    assert_eq!(chosen(&face.phones[1].kinds), ["Mobile"]);
    assert_eq!(
        face.phones[1].problem,
        "Microsoft keeps one mobile number for a person."
    );
    assert_eq!(
        (face.problem_field, &face.problem_id, face.can_save),
        ("phone", &second, false)
    );
    assert_eq!(bench.save(), [Does::Raise]);
    // Somewhere else there is room.
    bench.view.set_place(1);
    let face = bench.face();
    assert_eq!(
        (
            &*face.keep_in,
            face.can_save,
            face.can_add_email,
            &*face.phones[1].problem
        ),
        ("Personal · Contacts", true, true, "")
    );
    bench.view.set_place(7);
    assert_eq!(bench.face().keep_in, "Personal · Contacts");
    bench.view.set_place(0);
    bench.view.remove_entry("phone", &second);
    assert!(bench.face().can_save);
}

#[test]
fn numbers_can_be_added_until_there_is_no_room() {
    let mut bench = Bench::started(&ContactCard::default());
    while bench.face().can_add_phone {
        let before = bench.face().phones.len();
        bench.view.add_entry("phone");
        assert_eq!(bench.face().phones.len(), before + 1);
    }
    // One mobile, two at work, two at home.
    let face = bench.face();
    assert_eq!(
        (face.phones.len(), &*face.phone_note),
        (5, "Microsoft has no room for another number.")
    );
    bench.view.add_entry("phone");
    assert_eq!(bench.face().phones.len(), 5);
    bench.view.set_place(1);
    assert!(bench.face().can_add_phone && bench.face().phone_note.is_empty());
}

#[test]
fn groups_are_of_the_account_somebody_is_kept_in() {
    let mut bench = Bench::started(&ContactCard::default());
    bench.view.set_group(0, true);
    bench.view.set_group(5, true);
    assert_eq!(chosen(&bench.face().groups), ["Board"]);
    bench.view.set_place(1);
    let face = bench.face();
    assert_eq!(
        (face.groups.len(), &*face.groups[0].text, &*face.groups_text),
        (1, "Family", "")
    );
}

#[test]
fn what_is_wrong_stands_beside_it_until_it_is_typed_again() {
    let mut bench = Bench::started(&ContactCard::default());
    let first = bench.face().emails[0].id.clone();
    let refused = |bench: &mut Bench, trouble| {
        bench.save();
        bench.view.apply(&ContactsEvent::NotSaved {
            form: 1,
            troubles: vec![trouble],
        });
        assert_eq!(bench.view.take_effects(), [Does::Raise]);
        bench.face()
    };
    let face = refused(&mut bench, FormTrouble::Nobody);
    assert_eq!(
        (&*face.name_problem, face.problem_field, face.state),
        ("Give the contact a name or an address.", "name", "ready")
    );
    bench.write("given", "Lena");
    assert_eq!(bench.face().name_problem, "");
    for (typed, text) in [
        (
            "lena@example",
            "The end is missing: it looks like name@example.com.",
        ),
        (
            "lena",
            "This is no email address: it looks like name@example.com.",
        ),
        (
            "@example.com",
            "This is no email address: it looks like name@example.com.",
        ),
    ] {
        bench.view.set_entry("email", &first, typed);
        let face = refused(&mut bench, FormTrouble::NotAnAddress { line: 0 });
        assert_eq!(
            (
                &*face.emails[0].problem,
                face.problem_field,
                &face.problem_id
            ),
            (text, "email", &first)
        );
    }
    bench.view.set_entry("email", &first, "lena@example.com");
    assert_eq!(bench.face().emails[0].problem, "");
    let face = refused(&mut bench, FormTrouble::NeedsYear);
    assert_eq!(
        (&*face.birthday_problem, face.problem_field),
        ("Microsoft keeps no birthday without its year.", "birthday")
    );
    // An answer to a form that was closed is none to this one.
    bench.view.apply(&ContactsEvent::NotSaved {
        form: 7,
        troubles: vec![FormTrouble::Nobody],
    });
    assert_eq!(bench.view.take_effects(), []);
}

#[test]
fn a_birthday_is_read_as_it_is_written() {
    let mut bench = Bench::started(&ContactCard::default());
    bench.view.add_field("birthday");
    bench.write("birthday", "soon");
    assert_eq!(bench.save(), [Does::Raise]);
    let face = bench.face();
    assert_eq!(
        (&*face.birthday, &*face.birthday_problem),
        ("soon", "Write the day like 2 February or 2 February 1990.")
    );
    bench.write("birthday", "2 Feb 1990");
    assert_eq!(
        (&*bench.face().birthday, &*bench.face().birthday_problem),
        ("2 Feb 1990", "")
    );
    let effects = bench.save();
    let [Does::Send(ContactsCommand::Save { card, .. })] = &effects[..] else {
        panic!("{effects:?}")
    };
    let my_mail_core::contacts::ContactDay::Day(day) = &card.birthday else {
        panic!("{:?}", card.birthday)
    };
    assert_eq!((day.year(), day.month(), day.day()), (Some(1990), 2, 2));
}

/// The form that a toast can bring back.
fn discarded(does: &[Does]) -> ClosedForm {
    let mut closed = does.iter().filter_map(|does| match does {
        Does::Discarded(closed) => Some((**closed).clone()),
        _ => None,
    });
    let first = closed.next().expect("the toast tells it");
    assert!(closed.next().is_none(), "one at a time");
    first
}

fn is_nothing_discarded(does: &[Does]) -> bool {
    !does.iter().any(|does| matches!(does, Does::Discarded(_)))
}

#[test]
fn closing_keeps_what_was_typed_for_undo() {
    let mut bench = Bench::started(&ContactCard::default());
    bench.view.add_entry("phone");
    assert!(!bench.face().changed, "an empty line says nothing");
    bench.view.close();
    assert_eq!(
        bench.view.take_effects(),
        [Does::Send(ContactsCommand::CloseForm)]
    );

    let mut bench = Bench::started(&ContactCard::default());
    bench.write("given", "Lena");
    bench.view.add_field("nickname");
    bench.write("nickname", "Leni");
    bench.view.close();
    let does = bench.view.take_effects();
    assert_eq!(does.last(), Some(&Does::Send(ContactsCommand::CloseForm)));
    let closed = discarded(&does);
    assert_eq!(format!("{closed:?}"), "ClosedForm { .. }", "no log says it");
    assert_eq!(bench.face().given, "");

    // Another form was opened since, with nothing typed in it.
    bench.view.edit(contact(5), "");
    let number = bench.number();
    let other = bench.edited_as(number, &card("Mateo", "Ortiz", &[]));
    bench.tell(other);
    bench.view.take_effects();
    bench.view.again(closed);
    let does = bench.view.take_effects();
    assert!(is_nothing_discarded(&does));
    assert!(matches!(
        &does[..],
        [Does::Send(ContactsCommand::New { form, .. })] if *form == number + 1
    ));
    assert!(
        !bench.face().can_save,
        "the core has to say where it can be kept"
    );
    let form = bench.form(number + 1, &ContactCard::default());
    bench.tell(form);
    let face = bench.face();
    assert_eq!(
        (
            &*face.window_title,
            &*face.given,
            &*face.nickname,
            face.can_save
        ),
        ("New contact", "Lena", "Leni", true)
    );
    assert!(face.changed);
}

#[test]
fn undo_loses_neither_of_two_forms() {
    let mut bench = Bench::editing(&card("Mateo", "Ortiz", &["mateo@example.net"]), 0..1);
    bench.write("family", "Ortiz Vega");
    bench.view.close();
    let first = discarded(&bench.view.take_effects());

    // The one that is open now has something typed in it too: it goes into the toast in its turn.
    bench.view.start_new(NewContact::default());
    let number = bench.number();
    let form = bench.form(number, &ContactCard::default());
    bench.tell(form);
    bench.write("given", "Lena");
    bench.view.take_effects();
    bench.view.again(first.clone());
    let does = bench.view.take_effects();
    let second = discarded(&does);
    assert!(does.contains(&Does::Send(ContactsCommand::Edit {
        form: number + 1,
        contact: contact(1)
    })));
    assert_eq!(bench.face().family, "Ortiz Vega");
    // Before the core has answered as well.
    bench.view.again(second);
    assert!(discarded(&bench.view.take_effects()).origin == first.origin);
    assert_eq!(bench.face().given, "Lena");
}

#[test]
fn a_form_that_makes_room_for_another_is_not_lost() {
    // "Edit" in a message's own window, while the form is open in the main one.
    let mut bench = Bench::started(&ContactCard::default());
    bench.write("given", "Lena");
    bench.view.edit(contact(5), "");
    discarded(&bench.view.take_effects());

    // While it is being saved it is lost only if that comes to nothing.
    for is_saved in [true, false] {
        let mut bench = Bench::started(&ContactCard::default());
        bench.write("given", "Lena");
        let number = bench.number();
        bench.save();
        bench.view.edit(contact(5), "");
        assert!(is_nothing_discarded(&bench.view.take_effects()));
        let answer = if is_saved {
            ContactsEvent::Saved {
                form: number,
                contact: None,
            }
        } else {
            ContactsEvent::NotSaved {
                form: number,
                troubles: vec![FormTrouble::NoPlace],
            }
        };
        bench.view.apply(&answer);
        let does = bench.view.take_effects();
        assert_eq!(is_nothing_discarded(&does), is_saved, "{does:?}");
        assert!(!does.contains(&Does::Finished), "the other form stays open");
    }
}

#[test]
fn a_form_that_comes_back_has_what_changed_meanwhile() {
    let before = card(
        "Mateo",
        "Ortiz",
        &["mateo@example.net", "ortiz@example.com"],
    );
    let mut bench = Bench::new();
    bench.view.edit(contact(1), "");
    let form = bench.edited_as(1, &before);
    bench.tell(form);
    let id = bench.face().emails[1].id.clone();
    bench
        .view
        .set_entry("email", &id, "mateo.ortiz@example.com");
    bench.view.add_entry("phone");
    bench.view.close();
    let closed = discarded(&bench.view.take_effects());

    // The core counts the lines anew: another address stands in the first place now.
    let mut now = card(
        "Mateo",
        "Ortiz",
        &["new@example.net", "mateo@example.net", "ortiz@example.com"],
    );
    now.company = "Example Ltd".to_owned();
    bench.view.again(closed);
    let form = bench.edited_as(bench.number(), &now);
    bench.tell(form);
    let face = bench.face();
    let emails: Vec<&str> = face.emails.iter().map(|line| &*line.value).collect();
    assert_eq!(
        emails,
        [
            "new@example.net",
            "mateo@example.net",
            "mateo.ortiz@example.com"
        ]
    );
    assert_eq!((&*face.company, &*face.notice.text), ("Example Ltd", ""));
}

#[test]
fn a_change_from_elsewhere_goes_under_what_was_typed() {
    let mut before = card("Mateo", "Ortiz", &["mateo@example.net"]);
    before.phones = vec![phone("1", ContactLabel::Mobile)];
    let mut bench = Bench::editing(&before, 0..1);
    let face = bench.face();
    assert_eq!(
        (
            &*face.window_title,
            face.starts_at,
            &*face.keep_in,
            face.places.len()
        ),
        ("Edit Mateo Ortiz", "email", "", 0)
    );
    bench.write("family", "Ortiz Vega");
    bench.view.set_entry("phone", &face.phones[0].id, "2");
    bench.view.add_entry("email");
    let added = bench.face().emails[1].id.clone();
    bench.view.set_entry("email", &added, "m@example.org");

    let mut now = before.clone();
    now.company = "Ortiz Workshops".to_owned();
    now.phones = vec![phone("3", ContactLabel::Mobile)];
    let form = bench.edited(2, &now, 0..1);
    bench.tell(form);
    let face = bench.face();
    assert_eq!(
        (&*face.family, &*face.company, &*face.phones[0].value),
        ("Ortiz Vega", "Ortiz Workshops", "2")
    );
    assert_eq!(face.emails[1].id, added, "the keyboard stays where it is");
    assert_eq!(
        face.notice.text,
        "Changed somewhere else meanwhile: the mobile number is now 3."
    );
    bench.view.notice_acted("take");
    let face = bench.face();
    assert_eq!(
        (&*face.phones[0].value, &*face.family, &*face.notice.id),
        ("3", "Ortiz Vega", "")
    );
    let effects = bench.save();
    assert!(matches!(
        &effects[..],
        [Does::Send(ContactsCommand::Save { version: 2, .. })]
    ));
    // It changed while it was saved: it can be pressed again.
    let form = bench.edited(3, &now, 0..1);
    bench.tell(form);
    assert_eq!(bench.face().state, "ready");
    let mut gone = bench.edited(4, &now, 0..1);
    gone.state = FormState::Gone;
    bench.tell(gone);
    assert_eq!((bench.face().state, bench.save()), ("gone", vec![]));
}

#[test]
fn keeping_mine_leaves_what_was_typed() {
    let mut before = card("Mateo", "Ortiz", &[]);
    before.notes = "one".to_owned();
    let mut bench = Bench::editing(&before, 0..1);
    bench.write("notes", "mine");
    let now = ContactCard {
        notes: "theirs".to_owned(),
        ..before
    };
    let form = bench.edited(2, &now, 0..1);
    bench.tell(form);
    assert_eq!(bench.face().notice.actions.len(), 2);
    bench.view.notice_acted("keep");
    assert_eq!(
        (&*bench.face().notes, &*bench.face().notice.id),
        ("mine", "")
    );
    bench.view.notice_acted("take");
    assert_eq!(bench.face().notes, "mine", "the question is answered");
}

#[test]
fn somebody_in_two_accounts_is_changed_in_both() {
    let bench = Bench::editing(&card("Lena", "Fischer", &["lena@example.com"]), 0..2);
    let face = bench.face();
    let text = "This person is in Work and in Personal. Changes go to both; an address or number stays where it is.";
    assert_eq!(face.shared_text, text);
    let groups: Vec<&str> = face.groups.iter().map(|one| &*one.text).collect();
    assert_eq!(groups, ["Board · Work", "Family · Personal"]);
}

#[test]
fn what_came_only_in_part_is_locked() {
    let mut before = card("Lena", "Fischer", &["lena@example.com"]);
    before.notes = "The beginning".to_owned();
    let mut bench = Bench::editing(&before, 0..1);
    let mut form = bench.edited(2, &before, 0..1);
    form.locked = vec![
        ContactField::Notes,
        ContactField::Emails,
        ContactField::Phones,
    ];
    bench.tell(form);
    let id = bench.face().emails[0].id.clone();
    bench.write("notes", "gone");
    bench.view.set_entry("email", &id, "other@example.com");
    bench.view.set_kind("email", &id, "home");
    bench.view.remove_entry("email", &id);
    let face = bench.face();
    assert_eq!(
        (&*face.notes, &*face.emails[0].value, face.emails[0].locked),
        ("The beginning", "lena@example.com", true)
    );
    assert_eq!(
        face.locked_note,
        "Microsoft sent only a part of this, so it can't be changed here."
    );
    assert!(!face.can_add_email && !face.can_add_phone && !face.changed);
    assert_eq!((&*face.email_note, &*face.phone_note), ("", ""));
}

#[test]
fn an_own_word_for_a_kind_stays_a_choice() {
    let mut before = card("Lena", "Fischer", &[]);
    before.emails = vec![email(
        "lena@example.com",
        ContactLabel::Custom("Choir".to_owned()),
    )];
    let bench = Bench::editing(&before, 1..2);
    assert_eq!(chosen(&bench.face().emails[0].kinds), ["Choir"]);
}

#[test]
fn without_an_account_that_keeps_contacts_nothing_is_saved() {
    let mut bench = Bench::new();
    bench.view.start_new(NewContact::default());
    let mut form = bench.form(1, &ContactCard::default());
    (form.places, form.place) = (Vec::new(), None);
    bench.tell(form);
    bench.view.take_effects();
    let face = bench.face();
    assert_eq!(
        (&*face.place_problem, face.can_save),
        ("None of your accounts keeps contacts.", false)
    );
    assert_eq!(bench.save(), []);
}

// ----- "Groups…" -----

fn choices(work: AccountId, private: AccountId) -> Vec<GroupChoice> {
    let choice = |id, account, name, people, inside, of, ends_when_empty| GroupChoice {
        group: group(id, account, name, people),
        inside,
        of,
        ends_when_empty,
    };
    vec![
        choice(1, work, "Board", 7, 0, 2, false),
        choice(2, work, "Platform team", 2, 2, 2, true),
        choice(3, private, "Family", 4, 1, 2, false),
    ]
}

fn groups_panel() -> (GroupsView, AccountId, AccountId) {
    let (mut view, work, private) = groups_panel_before();
    known_groups(&mut view, work, private);
    (view, work, private)
}

/// The panel is open, and the core has not answered yet.
fn groups_panel_before() -> (GroupsView, AccountId, AccountId) {
    let (data, work, private) = two_accounts();
    let mut view = GroupsView::default();
    view.set_data(&data);
    let contacts = vec![contact(1), contact(2)];
    view.open(contacts.clone());
    assert_eq!(
        view.take_effects(),
        [Does::Send(ContactsCommand::Groups {
            request: 1,
            contacts
        })]
    );
    (view, work, private)
}

fn known_groups(view: &mut GroupsView, work: AccountId, private: AccountId) {
    let (groups, accounts) = (choices(work, private), vec![work, private]);
    view.apply(&ContactsEvent::Groups {
        request: 1,
        groups,
        accounts,
    });
}

/// A slow computer: what is typed, and Enter, come before the core has said which groups there are.
#[test]
fn enter_before_the_groups_are_known_counts_once_they_are() {
    // What was typed, what is done after, the page, and what is marked.
    for (words, joins, page, marked) in [
        ("Offsite", None, "create", "New group"),
        ("board", Some(1), "list", "Board, chosen"),
        // Everybody is in it: nobody is taken out unseen.
        (
            "Platform team",
            None,
            "list",
            "Platform team, chosen, The group goes with the last person in it.",
        ),
        // Not the whole name.
        ("boa", None, "list", "Board, not chosen"),
        ("", None, "list", "Board, not chosen"),
    ] {
        let (mut view, work, private) = groups_panel_before();
        view.search(words);
        view.start_create();
        assert_eq!(view.face().page, "list", "{words}");
        known_groups(&mut view, work, private);
        let face = view.face();
        assert_eq!((face.page, &*face.marked_text), (page, marked), "{words}");
        let expected = joins.map(|id| {
            Does::Send(ContactsCommand::Do(Deed::Members {
                group: my_mail_core::contacts::ContactGroupId::from_raw(id).expect("an id"),
                join: vec![contact(1), contact(2)],
                leave: Vec::new(),
            }))
        });
        assert_eq!(view.take_effects(), Vec::from_iter(expected), "{words}");
        if page == "create" {
            assert_eq!(view.face().new_name, words);
        }
    }
    // What is typed or marked after it takes it back.
    let after: [fn(&mut GroupsView); 2] = [
        |view: &mut GroupsView| view.search("Offsites"),
        |view: &mut GroupsView| view.move_mark(1),
    ];
    for takes_back in after {
        let (mut view, work, private) = groups_panel_before();
        view.search("Offsite");
        view.start_create();
        takes_back(&mut view);
        known_groups(&mut view, work, private);
        assert_eq!(view.face().page, "list");
    }
}

#[test]
fn a_box_puts_people_into_a_group_and_takes_them_out() {
    let (mut view, _, _) = groups_panel();
    let lines = view.lines();
    let shown: Vec<(&str, &str, &str)> = lines
        .iter()
        .map(|line| (line.kind, &*line.name, line.state))
        .collect();
    assert_eq!(
        shown,
        [
            ("account", "Work", "off"),
            ("group", "Board", "off"),
            ("group", "Platform team", "on"),
            ("account", "Personal", "off"),
            ("group", "Family", "some"),
        ]
    );
    assert_eq!(lines[2].note, "The group goes with the last person in it.");
    assert_eq!(lines[4].spoken_name, "Family, chosen for some of them");
    view.toggle(4);
    view.toggle(2);
    view.toggle(0);
    let both = || vec![contact(1), contact(2)];
    let members = |id: i64, join, leave| {
        let group = my_mail_core::contacts::ContactGroupId::from_raw(id).expect("an id");
        Does::Send(ContactsCommand::Do(Deed::Members { group, join, leave }))
    };
    assert_eq!(
        view.take_effects(),
        [members(3, both(), vec![]), members(2, vec![], both())]
    );
    assert_eq!(
        (view.lines()[4].state, view.lines()[2].state),
        ("on", "off"),
        "at once"
    );
    // It could not be done: the core says how it is.
    view.apply(&ContactsEvent::NotDone(NotDone::NoRoom));
    assert!(matches!(
        &view.take_effects()[..],
        [Does::Send(ContactsCommand::Groups { request: 2, .. })]
    ));
}

#[test]
fn the_keys_reach_every_group_and_the_new_one() {
    let (mut view, _, _) = groups_panel();
    assert_eq!(view.face().marked_row, 1);
    view.move_mark(1);
    view.move_mark(1);
    assert_eq!(
        (view.face().marked_row, &*view.face().marked_text),
        (4, "Family, chosen for some of them")
    );
    view.move_mark(5);
    assert_eq!(
        (view.face().marked_row, &*view.face().marked_text),
        (5, "New group")
    );
    view.move_mark(-1);
    assert_eq!(view.face().marked_row, 4);
    view.search("pla");
    assert_eq!(
        (
            view.lines().len(),
            view.face().marked_row,
            &*view.lines()[1].marks
        ),
        (2, 1, "0+3")
    );
    view.search("zz");
    assert_eq!(view.face().empty_text, "No group matches “zz”");
}

#[test]
fn a_new_group_is_made_with_the_people_in_it() {
    let (mut view, work, private) = groups_panel();
    view.search("Fam");
    view.start_create();
    assert_eq!(
        (view.face().page, &*view.face().new_name),
        ("create", "Fam")
    );
    view.create(" ");
    assert_eq!(view.face().problem, "Give the group a name.");
    view.create("family");
    assert_eq!(
        view.face().problem,
        "There is already a group called Family here."
    );
    view.create("Hiking  club");
    let made = |account| {
        Does::Send(ContactsCommand::Do(Deed::MakeGroup {
            account,
            name: "Hiking club".to_owned(),
            contacts: vec![contact(1), contact(2)],
        }))
    };
    assert_eq!(view.take_effects(), [made(private)]);
    view.create("Hiking club");
    assert_eq!(view.take_effects(), [], "once");
    view.apply(&ContactsEvent::NotDone(NotDone::NameTaken));
    assert_ne!(view.face().problem, "");
    view.back();
    view.search("");
    view.start_create();
    view.take_effects();
    view.create("Hiking club");
    assert_eq!(view.take_effects(), [made(work)]);
    let what = Did::MadeGroup {
        group: None,
        name: "Hiking club".to_owned(),
        people: 2,
    };
    view.apply(&ContactsEvent::Did { did: Some(1), what });
    assert_eq!(view.take_effects(), [Does::Finished]);

    let contacts = vec![contact(1)];
    view.open(contacts);
    let Some(Does::Send(ContactsCommand::Groups { request, .. })) = view.take_effects().pop()
    else {
        panic!("it asks")
    };
    view.apply(&ContactsEvent::Groups {
        request,
        groups: Vec::new(),
        accounts: Vec::new(),
    });
    let face = view.face();
    assert_eq!(
        (&*face.empty_text, &*face.create_text),
        ("This account has no groups.", "")
    );
    view.start_create();
    assert_eq!(view.face().page, "list");
}

// ----- "Add people…" -----

#[test]
fn people_are_ticked_and_added_to_a_group() {
    let mut view = PeopleView::default();
    let seven = group(7, two_accounts().1, "", 0).id;
    view.open(seven, "Platform team".to_owned());
    let asks = |request, words: &str| {
        Does::Send(ContactsCommand::Beside {
            request,
            group: seven,
            words: words.to_owned(),
        })
    };
    assert_eq!(view.take_effects(), [asks(1, "")]);
    let told = |request, people| ContactsEvent::Beside {
        request,
        group: seven,
        people,
        is_cut: false,
    };
    view.apply(&told(
        1,
        vec![person(1, "Anna Berg"), person(2, "Lena Fischer")],
    ));
    assert_eq!((view.face().marked_row, &*view.face().act_text), (0, ""));
    view.act();
    assert_eq!(view.take_effects(), [], "nobody is ticked");
    view.move_mark(3);
    view.toggle(view.face().marked_row);
    assert_eq!(
        (&*view.face().act_text, view.lines()[1].state),
        ("Add 1 person", "on")
    );
    view.search("ann");
    view.search(" ann ");
    assert_eq!(view.take_effects(), [asks(2, "ann")]);
    view.apply(&told(1, Vec::new()));
    assert_eq!(view.lines().len(), 2, "an answer to what was typed before");
    view.apply(&told(2, vec![person(1, "Anna Berg")]));
    assert_eq!(view.lines()[0].marks, "0+3");
    view.toggle(0);
    view.toggle(9);
    let join = vec![contact(2), contact(1)];
    view.act();
    let deed = Deed::Members {
        group: seven,
        join,
        leave: Vec::new(),
    };
    assert_eq!(
        view.take_effects(),
        [Does::Send(ContactsCommand::Do(deed)), Does::Finished]
    );

    view.open(seven, "Platform team".to_owned());
    assert_eq!(view.face().marked_row, -1);
    view.apply(&told(3, Vec::new()));
    assert_eq!(
        (view.face().marked_row, &*view.face().empty_text),
        (-1, "Everybody is in this group already.")
    );
}

/// Until the core has answered, the panel still shows whom it showed before what was typed: Enter must not tick one of those.
#[test]
fn enter_before_the_answer_ticks_nobody_else() {
    let seven = group(7, two_accounts().1, "", 0).id;
    let told = |request, people| ContactsEvent::Beside {
        request,
        group: seven,
        people,
        is_cut: false,
    };
    // Who comes, and whom Enter ticked.
    for (found, ticked) in [
        (vec![person(2, "Lena Fischer")], vec![contact(2)]),
        (
            vec![person(2, "Lena Fischer"), person(3, "Lena Holm")],
            vec![],
        ),
        (vec![], vec![]),
    ] {
        let mut view = PeopleView::default();
        view.open(seven, "Platform team".to_owned());
        view.apply(&told(1, vec![person(1, "Anna Berg")]));
        assert_eq!(view.face().marked_row, 0);
        view.search("lena");
        let face = view.face();
        assert_eq!((face.marked_row, &*face.marked_text), (-1, ""));
        view.toggle(-1);
        assert_eq!(view.face().act_text, "");
        view.apply(&told(2, found.clone()));
        view.take_effects();
        view.act();
        let deed = |join| {
            let (group, leave) = (seven, Vec::new());
            Does::Send(ContactsCommand::Do(Deed::Members { group, join, leave }))
        };
        let expected = match &ticked[..] {
            [] => Vec::new(),
            _ => vec![deed(ticked.clone()), Does::Finished],
        };
        assert_eq!(view.take_effects(), expected, "{} found", found.len());
    }
    // More was typed after it, and with nothing on its way it means nothing.
    let mut view = PeopleView::default();
    view.open(seven, "Platform team".to_owned());
    view.apply(&told(1, vec![person(1, "Anna Berg")]));
    view.toggle(-1);
    view.search("le");
    view.toggle(-1);
    view.search("lena");
    view.apply(&told(3, vec![person(2, "Lena Fischer")]));
    assert_eq!(view.face().act_text, "");
}
