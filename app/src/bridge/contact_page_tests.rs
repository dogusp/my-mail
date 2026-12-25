//! The page of a person or a group, the small card, the duplicates and the toasts, told as the core tells them.

use my_mail_core::contacts::{
    Birthday, ContactCard, ContactDay, ContactEmail, ContactField, ContactId, ContactLabel,
    ContactMore, ContactPhone, ContactPlaceId, ContactRights, ContactsCommand, ContactsEvent, Deed,
    Did, DirectoryPerson, GroupAddress, GroupPage, ItemChangeId, KnownCard, Lately, MessageWith,
    NotDone, Opened, Page, Pane, Part, PersonCard, PersonName, PersonPage, Place, SameBy, Star,
    Stopped, Twin, Unsaved, Waits, Wanted, Why,
};
use my_mail_core::{AccountId, Command, Event, MessageId, Subject, Timestamp};

use super::super::contact_details_view::{DetailsView, Face};
use super::super::contact_twins_view::TwinsView;
use super::super::contacts_doing::{Does, NewContact};
use super::super::contacts_told::Told;
use super::super::contacts_view::tests::{contact, group, known, two_accounts};
use super::super::mail_data::MailData;
use super::super::person_card_view::CardView;
use super::super::reading_view::Offer;
use super::super::when::tests::{NOW, calendar};

pub(crate) fn card(given: &str, family: &str, addresses: &[&str]) -> ContactCard {
    ContactCard {
        name: PersonName {
            given: given.to_owned(),
            family: family.to_owned(),
            ..PersonName::default()
        },
        emails: addresses
            .iter()
            .map(|address| email(address, ContactLabel::Work))
            .collect(),
        ..ContactCard::default()
    }
}

pub(crate) fn email(address: &str, label: ContactLabel) -> ContactEmail {
    ContactEmail {
        address: address.to_owned(),
        label,
        is_preferred: false,
    }
}

pub(crate) fn phone(number: &str, label: ContactLabel) -> ContactPhone {
    ContactPhone {
        number: number.to_owned(),
        label,
        is_preferred: false,
    }
}

pub(crate) fn place(id: i64, account: AccountId) -> Place {
    Place {
        id: ContactPlaceId::from_raw(id).expect("a place's id"),
        account,
        name: String::new(),
        is_main: true,
        rights: ContactRights {
            add: true,
            change: true,
            delete: true,
        },
    }
}

fn part(id: i64, place: Place) -> Part {
    Part {
        contact: contact(id),
        place,
        groups: Vec::new(),
        waits: Waits::Nothing,
        more: Vec::new(),
        is_loading: false,
        stuck_since: None,
    }
}

fn no_past() -> Lately {
    Lately {
        messages: Vec::new(),
        files: Vec::new(),
        meetings: Vec::new(),
        next: None,
        first_mail: None,
    }
}

fn lena(work: AccountId, private: AccountId) -> PersonPage {
    let mut card = card("Lena", "Fischer", &["lena@example.com"]);
    card.emails
        .push(email("lena@example.net", ContactLabel::Home));
    card.phones
        .push(phone("+49 30 5550 0142", ContactLabel::Mobile));
    card.job_title = "Platform lead".to_owned();
    card.company = "Example Ltd".to_owned();
    card.birthday = ContactDay::Day(Birthday::new(None, 2, 2).expect("a day"));
    card.notes = "Prefers mornings.\nAway on Fridays.".to_owned();
    PersonPage {
        contact: contact(1),
        name: "Lena Fischer".to_owned(),
        card,
        star: Star {
            is_on: true,
            is_here: false,
        },
        parts: vec![part(1, place(1, work)), part(2, place(2, private))],
        stopped: Vec::new(),
        lately: no_past(),
    }
}

fn stopped(account: AccountId, what: Wanted, why: Why) -> Stopped {
    Stopped {
        change: change(5),
        account,
        contact: Some(contact(1)),
        group: None,
        name: "Mateo Ortiz".to_owned(),
        what,
        why,
    }
}

fn change(id: i64) -> ItemChangeId {
    ItemChangeId::from_raw(id).expect("a change's id")
}

struct Bench {
    view: DetailsView,
    data: MailData,
    work: AccountId,
    private: AccountId,
}

impl Bench {
    fn new() -> Self {
        let (data, work, private) = two_accounts();
        let mut view = DetailsView::default();
        view.set_data(&data);
        let mut accounts = vec![known(work), known(private)];
        accounts[0].places = vec![place(1, work)];
        view.apply(&ContactsEvent::Pane(Box::new(Pane {
            accounts,
            ..Pane::default()
        })));
        Self {
            view,
            data,
            work,
            private,
        }
    }

    fn person(change: impl FnOnce(&mut PersonPage)) -> Self {
        let mut bench = Self::new();
        bench.view.open(Opened::Person(contact(1)));
        let mut page = lena(bench.work, bench.private);
        change(&mut page);
        bench
            .view
            .apply(&ContactsEvent::Page(Box::new(Page::Person(Box::new(page)))));
        bench.view.take_effects();
        bench
    }

    fn face(&self) -> Face {
        self.view
            .face(Timestamp::from_unix_millis(NOW), &calendar(NOW))
    }

    fn acts(&mut self, id: &str) -> Vec<Does> {
        self.view.act(id);
        self.view.take_effects()
    }
}

fn ids(actions: &[super::super::contacts_text::Action]) -> Vec<&'static str> {
    actions.iter().map(|action| action.id).collect()
}

fn deed(deed: Deed) -> Does {
    Does::Send(ContactsCommand::Do(deed))
}

#[test]
fn somebody_in_two_accounts_is_one_page() {
    let mut bench = Bench::person(|_| {});
    let face = bench.face();
    assert_eq!(
        (face.what, &*face.initials, &*face.subtitle),
        ("person", "LF", "Platform lead · Example Ltd")
    );
    assert_eq!(
        face.spoken_name,
        "Lena Fischer, Platform lead, Example Ltd, favourite"
    );
    assert_eq!(
        (face.star_text, face.star_tip),
        ("In Favourites", "Take out of Favourites")
    );
    assert_eq!(ids(&face.toolbar), ["edit", "groups", "delete", "more"]);
    let actions: Vec<&str> = face.actions.iter().map(|action| &*action.text).collect();
    assert_eq!(actions, ["Write mail", "Mail with Lena"]);
    assert_eq!(
        (&*face.foot, face.foot_action),
        (
            "Work · Contacts, and Personal · Contacts. Shown as one.",
            "Separate"
        )
    );
    let fields: Vec<(&str, &str, &str)> = face
        .fields
        .iter()
        .map(|field| (field.label, &*field.value, &*field.note))
        .collect();
    assert_eq!(
        fields,
        [
            ("Email", "lena@example.com", "Work"),
            ("", "lena@example.net", "Home"),
            ("Phone", "+49 30 5550 0142", "Mobile"),
            ("Birthday", "2 February", ""),
            ("Notes", "Prefers mornings.\nAway on Fridays.", ""),
        ]
    );
    assert_eq!(face.fields[1].spoken, "Email, lena@example.net, Home");
    assert!(face.fields[4].multiline && !face.fields[4].copies && face.fields[2].copies);

    let one = contact(1);
    let write = |address: &str| Does::Write {
        account: None,
        to: vec![("Lena Fischer".to_owned(), address.to_owned())],
    };
    assert_eq!(bench.acts("write"), [write("lena@example.com")]);
    let both = vec!["lena@example.com".to_owned(), "lena@example.net".to_owned()];
    assert_eq!(bench.acts("mail-with"), [Does::MailWith(both)]);
    assert_eq!(
        bench.acts("edit"),
        [Does::Edit {
            contact: one,
            at: ""
        }]
    );
    assert_eq!(bench.acts("groups"), [Does::Groups(vec![one])]);
    assert_eq!(
        bench.acts("delete"),
        [deed(Deed::Delete(vec![one])), Does::Finished]
    );
    bench.view.act_field(1, &calendar(NOW));
    bench.view.copy_field(2, &calendar(NOW));
    bench.view.copy_field(4, &calendar(NOW));
    bench.view.toggle_favourite();
    bench.view.separate();
    assert_eq!(
        bench.view.take_effects(),
        [
            write("lena@example.net"),
            Does::Copy("+49 30 5550 0142".to_owned()),
            deed(Deed::Star {
                contacts: vec![one],
                on: false
            }),
            deed(Deed::Separate(one)),
        ]
    );
}

#[test]
fn what_an_account_says_otherwise_stands_beside_it() {
    let bench = Bench::person(|page| {
        page.parts[1].more = vec![
            ContactMore {
                field: ContactField::Notes,
                text: "Allergic to nuts".to_owned(),
            },
            ContactMore {
                field: ContactField::Company,
                text: "Choir".to_owned(),
            },
        ];
    });
    let fields = bench.face().fields;
    let last: Vec<(&str, &str, &str)> = fields[5..]
        .iter()
        .map(|field| (field.label, &*field.value, &*field.note))
        .collect();
    assert_eq!(
        last,
        [
            ("", "Allergic to nuts", "Personal"),
            ("Company", "Choir", "Personal")
        ]
    );
}

#[test]
fn an_address_book_that_can_only_be_read_offers_a_copy() {
    let mut bench = Bench::person(|page| {
        page.parts.truncate(1);
        page.parts[0].place.rights = ContactRights {
            add: false,
            change: false,
            delete: false,
        };
        page.parts[0].place.is_main = false;
        page.parts[0].place.name = "Rowing club".to_owned();
    });
    let face = bench.face();
    assert_eq!(ids(&face.toolbar), ["copy-here", "more"]);
    assert_eq!(
        (face.locked, &*face.lock_text),
        (
            true,
            "From Work · Rowing club. This address book can only be read."
        )
    );
    assert_eq!((&*face.foot, face.foot_action), ("Work · Rowing club", ""));
    assert_eq!(
        bench.acts("copy-here"),
        [deed(Deed::Copy {
            contact: contact(1),
            to: None
        })]
    );
    assert_eq!(bench.acts("edit"), []);
    // The key is there without the button.
    assert_eq!(bench.acts("delete"), []);
    bench.view.separate();
    assert_eq!(bench.view.take_effects(), []);
}

#[test]
fn a_change_that_stopped_says_why_and_what_can_be_done() {
    let mut now = card("Mateo", "Ortiz", &[]);
    now.phones = vec![phone("+49 30 5550 0177", ContactLabel::Mobile)];
    let elsewhere = Why::ChangedElsewhere {
        fields: vec![ContactField::Phones],
        now: Some(Box::new(now)),
        wanted: Some(Box::default()),
    };
    let failed = || Why::Failed {
        details: "503".to_owned(),
    };
    for (what, why, text, buttons) in [
        (
            Wanted::Save,
            elsewhere,
            "Changed somewhere else meanwhile: the mobile number is now +49 30 5550 0177.",
            vec!["take", "keep"],
        ),
        (
            Wanted::Save,
            failed(),
            "Couldn't save Mateo Ortiz. Google didn't answer.",
            vec!["again"],
        ),
        (
            Wanted::Add,
            Why::NoRoom,
            "Couldn't add Mateo Ortiz: Personal allows no more contacts.",
            vec!["again"],
        ),
        (
            Wanted::Delete,
            Why::MayBeDone,
            "Couldn't find out if this was done: delete Mateo Ortiz. Google didn't answer.",
            vec!["again"],
        ),
        (
            Wanted::Add,
            Why::PlaceGone,
            "Couldn't add Mateo Ortiz. The address book is not there any more.",
            vec!["discard"],
        ),
    ] {
        let is_question = matches!(why, Why::ChangedElsewhere { .. });
        let mut bench = Bench::person(|page| {
            page.stopped = vec![stopped(page.parts[1].place.account, what, why)];
        });
        let notice = &bench.face().notices[0];
        assert_eq!(
            (&*notice.text, ids(&notice.actions)),
            (text, buttons.clone())
        );
        bench.view.notice_acted(&notice.id, buttons[0]);
        let change = change(5);
        let expected = match buttons[0] {
            "take" => ContactsCommand::Decide {
                change,
                theirs: true,
            },
            "again" => ContactsCommand::Again { change },
            _ => ContactsCommand::LetGo { change },
        };
        assert_eq!(bench.view.take_effects(), [Does::Send(expected)]);
        bench.view.open_menu("more");
        let lines: Vec<&str> = bench.face().menu.iter().map(|line| line.command).collect();
        let discard = if is_question {
            vec![]
        } else {
            vec!["discard-change"]
        };
        assert_eq!(
            lines,
            [vec!["find-duplicates"], discard, vec!["contact-lists"]].concat()
        );
        bench.view.run_menu("discard-change");
        let effects = bench.view.take_effects();
        assert_eq!(
            effects.is_empty(),
            is_question,
            "a question is answered, not given up"
        );
        bench.view.run_menu("find-duplicates");
        assert_eq!(bench.view.take_effects(), [Does::Twins]);
    }
}

#[test]
fn the_last_things_with_somebody_are_the_newest_first() {
    let message = |id: i64, hours: i64, subject: &str| MessageWith {
        message: MessageId::from_raw(id).expect("a message's id"),
        subject: Subject::new(subject),
        at: Timestamp::from_unix_millis(NOW - hours * 3_600_000),
        is_sent: false,
    };
    let mut bench = Bench::person(|page| {
        page.lately.messages = vec![
            message(1, 50, "Old"),
            message(2, 1, "Re: Deploy window"),
            message(3, 26, ""),
            message(4, 70, "Older"),
        ];
    });
    let face = bench.face();
    let past: Vec<(&str, &str)> = face
        .lately
        .iter()
        .map(|one| (&*one.title, &*one.time))
        .collect();
    assert_eq!(
        past,
        [
            ("Re: Deploy window", "Today 09:00"),
            ("(No subject)", "Yesterday 08:00"),
            ("Old", "Tuesday 08:00")
        ]
    );
    assert!(face.lately_known);
    assert_eq!(
        face.lately[0].spoken,
        "Message, Re: Deploy window, Today 09:00"
    );
    bench.view.open_lately(1, &calendar(NOW));
    bench.view.open_lately(7, &calendar(NOW));
    assert_eq!(
        bench.view.take_effects(),
        [Does::Message(MessageId::from_raw(3).unwrap())]
    );
}

#[test]
fn another_page_waits_until_it_is_there() {
    let mut bench = Bench::person(|_| {});
    bench
        .view
        .open(Opened::Unsaved("mateo@example.net".to_owned()));
    assert_eq!(bench.face().name, "Lena Fischer");
    // Late news of the one before are not of this one.
    let late = lena(bench.work, bench.private);
    let person = Unsaved {
        name: "Mateo Ortiz".to_owned(),
        address: "mateo@example.net".to_owned(),
    };
    bench
        .view
        .apply(&ContactsEvent::Page(Box::new(Page::Unsaved {
            person,
            lately: no_past(),
        })));
    bench
        .view
        .apply(&ContactsEvent::Page(Box::new(Page::Person(Box::new(late)))));
    bench.view.take_effects();
    let face = bench.face();
    assert_eq!(
        (face.what, &*face.name, ids(&face.actions)),
        (
            "unsaved",
            "Mateo Ortiz",
            vec!["write", "add-to-contacts", "mail-with"]
        )
    );
    let add = Deed::Add {
        name: "Mateo Ortiz".to_owned(),
        address: "mateo@example.net".to_owned(),
        account: None,
    };
    assert_eq!(bench.acts("add-to-contacts"), [deed(add)]);
    bench
        .view
        .apply(&ContactsEvent::Page(Box::new(Page::Gone(Opened::Unsaved(
            "mateo@example.net".to_owned(),
        )))));
    assert_eq!((bench.face().what, bench.acts("write")), ("gone", vec![]));
    bench.view.leave();
    bench.view.leave();
    assert_eq!(
        (bench.view.take_effects(), bench.face().what),
        (vec![Does::Send(ContactsCommand::Close)], "none")
    );
}

#[test]
fn somebody_of_a_directory_is_kept_only_when_asked_for() {
    let mut bench = Bench::new();
    let person = DirectoryPerson {
        name: "Paul Novak".to_owned(),
        card: card("Paul", "Novak", &["paul@example.com"]),
    };
    bench
        .view
        .open_directory(bench.work, "Example Ltd".to_owned(), person.clone());
    let face = bench.face();
    assert_eq!(
        (face.what, &*face.subtitle, face.toolbar.len()),
        ("directory", "Found at Example Ltd", 0)
    );
    assert!(
        face.notices[0]
            .text
            .starts_with("The company's directory gives a name and an address.")
    );
    assert_eq!(
        bench.view.take_effects(),
        [],
        "the core is asked for nothing"
    );
    let to = vec![("Paul Novak".to_owned(), "paul@example.com".to_owned())];
    let account = Some(bench.work);
    assert_eq!(bench.acts("write"), [Does::Write { account, to }]);
    assert_eq!(
        bench.acts("save-contact"),
        [Does::New(Box::new(NewContact {
            card: person.card,
            account
        }))]
    );
}

fn group_page(work: AccountId, people: u32, without: &[&str]) -> GroupPage {
    let address = |at: i64| GroupAddress {
        contact: Some(contact(at)),
        name: format!("Person {at}"),
        address: format!("p{at}@example.org"),
    };
    let reached = i64::from(people) - i64::try_from(without.len()).unwrap();
    GroupPage {
        group: group(3, work, "Platform team", people),
        addresses: (1..=reached).map(address).collect(),
        without_address: (90..)
            .zip(without)
            .map(|(id, name)| (contact(id), (*name).to_owned()))
            .collect(),
        ends_when_empty: true,
        can_change: true,
        stopped: Vec::new(),
    }
}

#[test]
fn a_group_says_whom_mail_reaches() {
    let mut bench = Bench::new();
    let id = group(3, bench.work, "", 0).id;
    bench.view.open(Opened::Group(id));
    bench.view.take_effects();
    let page = |bench: &mut Bench, people, without: &[&str]| {
        let page = group_page(bench.work, people, without);
        bench
            .view
            .apply(&ContactsEvent::Page(Box::new(Page::Group(page))));
        bench.face()
    };
    let face = page(&mut bench, 11, &[]);
    assert_eq!(
        (&*face.subtitle, &*face.spoken_name),
        ("11 people · Work", "Group, Platform team, 11 people")
    );
    assert_eq!(
        (&*face.actions[0].text, face.notices.len()),
        ("Write to all 11", 1)
    );
    let face = page(&mut bench, 11, &["Rosa Duarte"]);
    assert_eq!(face.actions[0].text, "Write to 10");
    let rosa = face.notices[1].clone();
    assert_eq!(
        rosa.text,
        "Rosa Duarte has no email address, so mail to the group doesn't reach them."
    );
    bench.view.notice_acted(&rosa.id, "add-address");
    assert_eq!(
        bench.view.take_effects(),
        [Does::Edit {
            contact: contact(90),
            at: "email"
        }]
    );
    let face = page(&mut bench, 11, &["A", "B", "C", "D"]);
    assert_eq!(
        face.notices[1].text,
        "4 people have no email address, so mail to the group doesn't reach them."
    );
    let effects = bench.acts("write");
    assert!(
        matches!(&effects[..], [Does::Write { account: Some(account), to }] if *account == bench.work && to.len() == 7)
    );
    let name = "Platform team".to_owned();
    assert_eq!(bench.acts("add-people"), [Does::People { group: id, name }]);
    assert_eq!(bench.acts("rename"), [Does::Rename(id)]);
    assert_eq!(
        bench.acts("delete-group"),
        [deed(Deed::DeleteGroup(id)), Does::Finished]
    );
    let mut fixed = group_page(bench.work, 0, &[]);
    fixed.can_change = false;
    bench
        .view
        .apply(&ContactsEvent::Page(Box::new(Page::Group(fixed))));
    let face = bench.face();
    assert_eq!(
        (ids(&face.toolbar), ids(&face.actions)),
        (vec!["more"], vec![])
    );
    assert_eq!(bench.acts("rename"), []);
}

// ----- The small card -----

fn small_card(known: Option<KnownCard>) -> PersonCard {
    PersonCard {
        address: "mateo@example.net".to_owned(),
        name: "Mateo Ortiz".to_owned(),
        known,
        first_mail: Some(Timestamp::from_unix_millis(NOW - 14 * 86_400_000)),
        next: None,
        adds_to: Some(two_accounts().1),
    }
}

#[test]
fn the_small_card_opens_when_it_is_known_who_that_is() {
    let (_, work, _) = two_accounts();
    let mut view = CardView::default();
    let face = |view: &CardView| view.face(Timestamp::from_unix_millis(NOW), &calendar(NOW));
    view.open_for("Mateo@example.net", "Mateo Ortiz", &work.to_string());
    let (address, name) = ("Mateo@example.net".to_owned(), "Mateo Ortiz".to_owned());
    assert_eq!(
        view.take_effects(),
        [Does::Send(ContactsCommand::Card {
            address,
            name,
            account: Some(work)
        })]
    );
    let told = |known| ContactsEvent::Card(Box::new(small_card(known)));
    view.apply(&told(None));
    view.apply(&told(None));
    assert_eq!(view.take_effects(), [Does::Ready]);
    let shown = face(&view);
    assert_eq!(
        (&*shown.subtitle, shown.star_text),
        ("mateo@example.net", "")
    );
    assert_eq!(
        shown.rows[0].text,
        "Not in your contacts. First mail from them: 3 December."
    );
    assert_eq!(
        (ids(&shown.actions), ids(&shown.foot)),
        (vec!["write", "add"], vec!["mail-from", "more"])
    );
    view.act("add");
    let add = Deed::Add {
        name: "Mateo Ortiz".to_owned(),
        address: "mateo@example.net".to_owned(),
        account: Some(work),
    };
    assert_eq!(view.take_effects(), [deed(add), Does::Finished]);

    let known = KnownCard {
        contact: contact(4),
        job: "Carpenter".to_owned(),
        company: "Ortiz Workshops".to_owned(),
        phones: vec![phone("+44 20 7946 0150", ContactLabel::Work)],
        star: Star {
            is_on: false,
            is_here: false,
        },
    };
    view.apply(&told(Some(known)));
    let shown = face(&view);
    let rows: Vec<&str> = shown.rows.iter().map(|row| &*row.text).collect();
    assert_eq!(rows, ["mateo@example.net", "+44 20 7946 0150"]);
    assert_eq!(
        (&*shown.subtitle, shown.star_text),
        ("Carpenter · Ortiz Workshops", "Add to Favourites")
    );
    view.act("favourite");
    assert_eq!(
        view.take_effects(),
        [deed(Deed::Star {
            contacts: vec![contact(4)],
            on: true
        })],
        "it stays open"
    );
    view.act("open-contact");
    assert_eq!(
        view.take_effects(),
        [Does::Person(contact(4)), Does::Finished]
    );
    view.open_menu("more");
    view.run_menu("copy-address");
    view.close();
    view.close();
    assert_eq!(
        view.take_effects(),
        [
            Does::Copy("mateo@example.net".to_owned()),
            Does::Send(ContactsCommand::CloseCard)
        ]
    );
    // An answer that comes after it was closed opens nothing.
    view.apply(&told(None));
    assert_eq!(view.take_effects(), []);
}

// ----- Duplicates -----

fn twin(work: AccountId, one: i64, other: i64) -> Twin {
    let mut sam = card("Sam", "Lee", &["sam@example.org"]);
    sam.phones = vec![phone("+44 20 7946 0173", ContactLabel::Work)];
    let mut short = card("Sam", "", &["sam@example.org"]);
    short.birthday = ContactDay::Day(Birthday::new(None, 5, 9).expect("a day"));
    let together = ContactCard {
        birthday: short.birthday.clone(),
        ..sam.clone()
    };
    Twin {
        account: work,
        one: (contact(one), sam),
        other: (contact(other), short),
        same: SameBy::Address,
        together,
        lost: Vec::new(),
        holds_more: Some(false),
    }
}

#[test]
fn duplicates_are_decided_one_after_the_other() {
    let (data, work, _) = two_accounts();
    let mut view = TwinsView::default();
    view.set_data(&data);
    view.open();
    assert_eq!(view.take_effects(), [Does::Send(ContactsCommand::Twins)]);
    let mut losing = twin(work, 5, 6);
    (losing.lost, losing.holds_more, losing.same) = (
        vec![ContactField::Nickname, ContactField::Notes],
        None,
        SameBy::Number,
    );
    view.apply(&ContactsEvent::Twins(vec![
        twin(work, 1, 2),
        twin(work, 2, 3),
        losing,
    ]));
    assert_eq!(view.take_effects(), [Does::ShowTwins]);
    let face = view.face(&calendar(NOW));
    assert_eq!(
        face.count_text,
        "1 of 3 · the same address, and names that match"
    );
    assert_eq!(
        (&*face.left.place, face.right.lines),
        (
            "Work · Contacts",
            vec!["sam@example.org".to_owned(), "Birthday 9 May".to_owned()]
        )
    );
    assert_eq!(
        face.together_text,
        "Together: Sam Lee, one address, one number, the birthday. Nothing is dropped."
    );
    assert_eq!(face.loss_text, "");
    view.join();
    assert_eq!(
        view.take_effects(),
        [deed(Deed::Join {
            one: contact(1),
            other: contact(2)
        })]
    );
    // The second pair had one of these two.
    let face = view.face(&calendar(NOW));
    assert_eq!(
        face.count_text,
        "2 of 2 · the same number, and names that match"
    );
    assert_eq!(
        face.together_text,
        "Together: Sam Lee, one address, one number, the birthday."
    );
    assert_eq!(
        face.loss_text,
        "There is no room for everything. The card that goes takes with it: the nickname and the note. Some details that my-mail can't show are only on \
         the card that goes. They are deleted with it."
    );
    view.keep_apart();
    assert_eq!(
        view.take_effects(),
        [
            deed(Deed::KeepApart(contact(5), contact(6))),
            Does::Finished
        ]
    );
    view.join();
    assert_eq!(view.take_effects(), []);
    view.open();
    view.apply(&ContactsEvent::Twins(Vec::new()));
    assert_eq!(view.take_effects().last(), Some(&Does::NoTwins));
}

// ----- The toasts -----

#[test]
#[allow(clippy::too_many_lines)] // Mostly the table of what is told.
fn what_was_done_is_told_with_its_undo() {
    let (data, work, private) = two_accounts();
    let mut told = Told::default();
    let mut say = |event: ContactsEvent| {
        assert!(Told::is_told(&event));
        told.apply(&event, &data, &calendar(NOW))
    };
    let oskar = || Did::Deleted {
        account: private,
        name: "Oskar Falk".to_owned(),
        people: 1,
    };
    let notice = say(ContactsEvent::Did {
        did: Some(1),
        what: oskar(),
    })
    .expect("a toast");
    let undo = Offer::Send(Command::Contacts(ContactsCommand::Undo { did: 1 }));
    assert_eq!(
        (&*notice.text, &notice.offer, notice.undoable),
        ("Deleted Oskar Falk", &Some(("Undo", undo)), true)
    );
    let notice = say(ContactsEvent::Undone {
        did: 1,
        in_time: false,
    })
    .expect("it was too late");
    assert_eq!(
        (&*notice.text, notice.error),
        ("Oskar Falk is already deleted at Google.", true)
    );
    say(ContactsEvent::Did {
        did: Some(2),
        what: oskar(),
    });
    assert_eq!(
        say(ContactsEvent::Undone {
            did: 2,
            in_time: true
        }),
        None
    );
    let name = || "Lena Fischer".to_owned();
    let team = || "Platform team".to_owned();
    let id = group(3, work, "", 0).id;
    for (what, text) in [
        (
            Did::Deleted {
                account: work,
                name: name(),
                people: 3,
            },
            "Deleted 3 people",
        ),
        (
            Did::Starred {
                name: name(),
                people: 1,
                on: true,
                is_here: true,
            },
            "Lena Fischer is in Favourites, on this computer",
        ),
        (
            Did::Starred {
                name: name(),
                people: 2,
                on: true,
                is_here: false,
            },
            "2 people are in Favourites",
        ),
        (
            Did::Starred {
                name: name(),
                people: 1,
                on: false,
                is_here: false,
            },
            "Lena Fischer is no longer in Favourites",
        ),
        (
            Did::Members {
                group: id,
                name: team(),
                joined: 3,
                left: 0,
            },
            "Added 3 people to Platform team",
        ),
        (
            Did::Members {
                group: id,
                name: team(),
                joined: 0,
                left: 1,
            },
            "Took 1 person out of Platform team",
        ),
        (
            Did::Members {
                group: id,
                name: team(),
                joined: 1,
                left: 1,
            },
            "Changed who is in Platform team",
        ),
        (
            Did::MadeGroup {
                group: Some(id),
                name: team(),
                people: 1,
            },
            "Made the group Platform team",
        ),
        (
            Did::RenamedGroup { name: team() },
            "The group is called Platform team now",
        ),
        (
            Did::DeletedGroup { name: team() },
            "Deleted the group Platform team",
        ),
        (
            Did::Separated {
                name: name(),
                people: 2,
            },
            "Lena Fischer is shown as two again",
        ),
        (
            Did::Joined { name: name() },
            "Lena Fischer is one contact now",
        ),
        (
            Did::Copied {
                contact: None,
                name: name(),
                place: place(2, private),
            },
            "Copied to Personal · Contacts",
        ),
    ] {
        assert_eq!(
            say(ContactsEvent::Did { did: Some(9), what })
                .map(|notice| notice.text)
                .as_deref(),
            Some(text)
        );
    }
    assert_eq!(
        say(ContactsEvent::Did {
            did: None,
            what: Did::KeptApart
        }),
        None
    );
    let added = Did::Added {
        contact: Some(contact(8)),
        name: "Mateo Ortiz".to_owned(),
        account: work,
    };
    let notice = say(ContactsEvent::Did {
        did: None,
        what: added,
    })
    .expect("a toast");
    assert_eq!(
        (&*notice.text, notice.offer),
        (
            "Added Mateo Ortiz to Work",
            Some(("Edit", Offer::EditContact(contact(8))))
        )
    );
    assert_eq!(say(ContactsEvent::NotDone(NotDone::Nothing)), None);
    assert!(say(ContactsEvent::NotDone(NotDone::NoRoom)).is_some_and(|notice| notice.error));
    let failed = stopped(
        private,
        Wanted::Save,
        Why::Failed {
            details: String::new(),
        },
    );
    let notice = say(ContactsEvent::Ended(Box::new(failed))).expect("a toast");
    let again = Offer::Send(Command::Contacts(ContactsCommand::Again {
        change: change(5),
    }));
    assert_eq!(
        (&*notice.text, notice.offer),
        (
            "Couldn't save Mateo Ortiz. Google didn't answer.",
            Some(("Try again", again))
        )
    );
    let question = stopped(
        private,
        Wanted::Save,
        Why::ChangedElsewhere {
            fields: Vec::new(),
            now: None,
            wanted: None,
        },
    );
    let notice = say(ContactsEvent::Ended(Box::new(question))).expect("a toast");
    assert_eq!(
        (&*notice.text, notice.error),
        ("Mateo Ortiz: changed somewhere else meanwhile.", false)
    );
    assert_eq!(notice.offer, Some(("Show", Offer::ShowContact(contact(1)))));
}

#[test]
fn a_contact_with_an_account_that_is_unknown_yet_is_shown_all_the_same() {
    let mut bench = Bench::person(|_| {});
    let mut data = MailData::default();
    data.apply(&Event::Accounts(Vec::new()));
    bench.view.set_data(&data);
    assert_eq!(bench.face().name, "Lena Fischer");
    assert_ne!(bench.data.name(bench.work), "");
    let _: ContactId = contact(1);
}
