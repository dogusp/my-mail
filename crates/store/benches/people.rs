//! How long the store takes over contacts: 20 000 in two accounts, a quarter of the people in both, 60 groups. While one of these
//! runs the store answers nobody else.
//!
//!   cargo bench -p my-mail-store --bench people

// A benchmark reports on standard output and may stop at the first thing that fails.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    missing_docs
)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use my_mail_model::{
    AppRegistration, ContactCall, ContactCard, ContactEmail, ContactLabel, ContactNews,
    ContactOutcome, ContactPhone, ContactPlaceRecord, ContactRecord, ContactRights, ContactSaved,
    ContactWish, ContactWork, DisplayName, GroupKey, IdentityKey, Kept, NewAccount, ObjectId,
    PersonName, StoredContact, Timestamp,
};
use my_mail_store::{
    ContactOrder, ContactPage, ContactsOf, ItemCall, ItemOutcome, ItemsAdded, NewItemChange, Store,
};

const PEOPLE: usize = 10_000;
const GROUPS: usize = 30;
const PAGE: usize = 200;
/// Rows a tall window shows, and some more.
const ROWS: u32 = 60;

const GIVEN: [&str; 20] = [
    "Ada", "Bruno", "Chloé", "David", "Émile", "Fatma", "Greta", "Hugo", "Ines", "Jonas", "Karin",
    "Lena", "Mateo", "Nora", "Omar", "Petra", "Quentin", "Rosa", "Şule", "Tomás",
];
const FAMILY: [&str; 25] = [
    "Abel", "Berg", "Costa", "Dahl", "Ekin", "Fox", "Graf", "Holt", "Iversen", "Jensen", "Kaya",
    "Lund", "Moreau", "Novak", "Öztürk", "Park", "Quist", "Rossi", "Sato", "Tamm", "Urban", "Vega",
    "Weiss", "Young", "Zola",
];

fn account(number: u8) -> NewAccount {
    let mut bytes = [0x55; 16];
    bytes[15] = number;
    NewAccount::microsoft(
        IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
        DisplayName::new(&format!("User {number}")),
        AppRegistration::MyMail,
    )
}

fn moment(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn label() -> ContactLabel {
    ContactLabel::Other
}

/// The people of the second account begin where a quarter of the first one's are left, so those are in both.
fn contact(account: usize, number: usize, version: u8) -> ContactNews {
    let who = account * PEOPLE * 3 / 4 + number;
    let (given, family) = (GIVEN[who % 20], FAMILY[who / 20 % 25]);
    let card = ContactCard {
        name: PersonName {
            given: given.to_owned(),
            family: format!("{family} {}", who / 500),
            ..PersonName::default()
        },
        emails: vec![ContactEmail {
            address: format!("person{who}@example.com"),
            label: label(),
            is_preferred: true,
        }],
        phones: vec![ContactPhone {
            number: format!("+1 555 {who:07}"),
            label: label(),
            is_preferred: false,
        }],
        company: format!("Company {}", who % 300),
        job_title: "Engineer".to_owned(),
        notes: "Met at a fair, writes about things of all kinds. ".repeat(3),
        ..ContactCard::default()
    };
    ContactNews::Contact(Box::new(StoredContact {
        contact: ContactRecord {
            id: format!("contact{number}").parse().unwrap(),
            uid: None,
            shown_name: card.shown_name(),
            card,
            groups: number
                .is_multiple_of(10)
                .then(|| GroupKey::Name(format!("Group {}", number / 10 % GROUPS)))
                .into_iter()
                .collect(),
            is_favourite: false,
            in_part: Vec::new(),
            more: Vec::new(),
            written_at: None,
        },
        kept: Kept::new(format!("{version}{}", "x".repeat(1_500))),
    }))
}

struct Times(Vec<Duration>);

impl Times {
    fn say(mut self, what: &str) {
        self.0.sort_unstable();
        let all: Duration = self.0.iter().sum();
        let at = |share: usize| self.0[(self.0.len() - 1) * share / 100];
        println!(
            "{what:<62} {:>6} times  half {:>9.2?}  95 % {:>9.2?}  slowest {:>9.2?}  all {:>8.2?}",
            self.0.len(),
            at(50),
            at(95),
            at(100),
            all
        );
    }
}

async fn timed<T>(times: &mut Times, work: impl Future<Output = T>) -> T {
    let began = Instant::now();
    let done = work.await;
    times.0.push(began.elapsed());
    done
}

async fn fill(store: &Store, version: u8, what: &str) {
    let mut pages = Times(Vec::new());
    for (account, place) in (0..).zip(store.contact_places().await.unwrap()) {
        for from in (0..PEOPLE).step_by(PAGE) {
            let page = ContactPage {
                news: (from..from + PAGE)
                    .map(|number| contact(account, number, version))
                    .collect(),
                cursor: "cursor".to_owned(),
                is_full: true,
                begins: from == 0,
                unnamed: 0,
                has_more: from + PAGE < PEOPLE,
                stuck: Vec::new(),
            };
            let put = store.apply_contact_page(place.id, page, moment(1));
            assert!(timed(&mut pages, put).await.unwrap());
        }
    }
    pages.say(&format!("a page of {PAGE} contacts, {what}"));
}

async fn lists(store: &Store) {
    let account = store.accounts().await.unwrap()[1].id;
    let group = store.contact_groups().await.unwrap()[3].clone();
    for (what, of, all) in [
        ("everybody", ContactsOf::All, 17_500),
        ("an account", ContactsOf::Account(account), 10_000),
        ("a group", ContactsOf::Group(group.id), group.people),
    ] {
        for order in [ContactOrder::FirstName, ContactOrder::LastName] {
            let mut times = Times(Vec::new());
            for part in 0..40 {
                let rows = store.contact_list(of, order, all * part / 40, ROWS);
                assert_ne!(timed(&mut times, rows).await.unwrap(), []);
            }
            times.say(&format!("{ROWS} rows of {what}, {order:?}"));
        }
        let mut times = Times(Vec::new());
        for _ in 0..10 {
            let letters = store.contact_letters(of, ContactOrder::FirstName);
            timed(&mut times, letters).await.unwrap();
        }
        times.say(&format!("the letters of {what}"));
    }
    let [mut counts, mut groups] = [0; 2].map(|_| Times(Vec::new()));
    for _ in 0..10 {
        let people = timed(&mut counts, store.contact_counts()).await.unwrap();
        assert_eq!(people.all, 17_500);
        timed(&mut groups, store.contact_groups()).await.unwrap();
    }
    counts.say("how many there are");
    groups.say("the groups");
}

async fn find(store: &Store) {
    let written: HashMap<_, _> = (0..2_000)
        .map(|number| (format!("person{}@example.com", number * 7), number))
        .collect();
    let written = Arc::new(written);
    for typed in [
        "a",
        "e",
        "le",
        "lena",
        "lena f",
        "person1",
        "person123",
        "group",
        "555",
    ] {
        let [mut suggesting, mut finding] = [0; 2].map(|_| Times(Vec::new()));
        let mut found = 0;
        for _ in 0..20 {
            let suggested = store.suggest_contacts(typed.to_owned(), Arc::clone(&written), 8);
            found = timed(&mut suggesting, suggested).await.unwrap().len();
            timed(&mut finding, store.find_contacts(typed.to_owned(), 50))
                .await
                .unwrap();
        }
        suggesting.say(&format!("suggesting for \"{typed}\", {found}"));
        finding.say(&format!("searching for \"{typed}\""));
    }
    let [mut opening, mut asking] = [0; 2].map(|_| Times(Vec::new()));
    for number in (0..17_000).step_by(170) {
        let addresses = (number..number + 50)
            .map(|who| format!("person{who}@example.com"))
            .collect();
        let found = timed(&mut asking, store.contacts_with(addresses)).await;
        let contact = found.unwrap()[0].as_ref().unwrap().contact;
        let open = timed(&mut opening, store.open_person(contact)).await;
        assert_ne!(open.unwrap(), []);
    }
    opening.say("opening a person");
    asking.say("who has each of 50 addresses");
    let account = store.accounts().await.unwrap()[0].id;
    let mut times = Times(Vec::new());
    timed(&mut times, store.contact_twins(account))
        .await
        .unwrap();
    times.say("looking for duplicates in an account");
}

async fn change(store: &Store) {
    let accounts = store.accounts().await.unwrap();
    let [mut adding, mut asking, mut ending] = [0; 3].map(|_| Times(Vec::new()));
    for number in 0..200 {
        let ContactNews::Contact(stored) = contact(0, number * 40, 1) else {
            panic!()
        };
        let wish = ContactWish {
            notes: Some("other notes".to_owned()),
            ..ContactWish::default()
        };
        let change = NewItemChange {
            account: accounts[0].id,
            call: ItemCall::Contact(ContactCall {
                place: "place".parse().unwrap(),
                work: ContactWork::Change {
                    id: stored.contact.id.clone(),
                    wish: Box::new(wish),
                },
                at: moment(5),
            }),
            kept: Some(stored.kept.clone()),
        };
        let added = timed(&mut adding, store.add_item_changes(vec![change], None)).await;
        assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
    }
    adding.say("changing a contact");
    let mut whose = Times(Vec::new());
    let due = timed(&mut whose, store.contact_changes_to_ask(moment(9)))
        .await
        .unwrap();
    whose.say(&format!("whose turn it is, of {} that wait", due.len()));
    for one in due {
        let asked = timed(&mut asking, store.ask_item_change(one.id, moment(9))).await;
        let ItemCall::Contact(call) = asked.unwrap().unwrap().call else {
            panic!()
        };
        let number = call.work.seen().unwrap().as_str()[7..].parse().unwrap();
        let outcome = ContactOutcome::Done(ContactSaved {
            news: vec![contact(0, number, 2)],
            is_as_wished: true,
            missing: Vec::new(),
        });
        let done = store.item_change_done(one.id, ItemOutcome::Contact(outcome), None, moment(10));
        timed(&mut ending, done).await.unwrap();
    }
    asking.say("noting that the server is asked");
    ending.say("storing an outcome");
}

async fn remove(store: &Store) {
    let account = store.accounts().await.unwrap()[0].id;
    let mut times = Times(Vec::new());
    for is_going in [true, false, true] {
        let pending = store.set_removal_pending(account, is_going);
        timed(&mut times, pending).await.unwrap();
    }
    times.say("an account is hidden, or seen again");
    let removal = {
        let store = store.clone();
        tokio::spawn(async move { store.remove_account(account).await.unwrap() })
    };
    let (mut waits, began) = (Times(Vec::new()), Instant::now());
    while !removal.is_finished() {
        let rows = store.contact_list(ContactsOf::All, ContactOrder::FirstName, 500, ROWS);
        timed(&mut waits, rows).await.unwrap();
    }
    println!(
        "removing an account with half of them took {:.2?}",
        began.elapsed()
    );
    waits.say("a list looked at meanwhile");
}

#[tokio::main]
async fn main() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().to_owned()).await.unwrap();
    for number in 1..=2 {
        let account = store.add_account(account(number)).await.unwrap().id;
        let place = ContactPlaceRecord {
            id: "place".parse().unwrap(),
            name: "Contacts".to_owned(),
            is_main: true,
            rights: ContactRights {
                add: true,
                change: true,
                delete: true,
            },
        };
        store
            .put_contact_places(account, vec![place], 0, moment(0))
            .await
            .unwrap();
    }
    fill(&store, 1, "the first time").await;
    fill(&store, 1, "nothing new").await;
    let mut tidying = Times(Vec::new());
    while timed(&mut tidying, store.index_waiting()).await.unwrap() {}
    tidying.say("tidying the search");
    lists(&store).await;
    find(&store).await;
    change(&store).await;
    let size = std::fs::metadata(root.path().join("mail.db"))
        .unwrap()
        .len();
    println!("the database is {} MB", size / 1_000_000);
    remove(&store).await;
    store.close().await.unwrap();
}
