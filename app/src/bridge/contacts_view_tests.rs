//! The list of contacts and the left pane, told as the core tells them.

use my_mail_core::contacts::{
    Access, ContactAbilities, ContactGroups, ContactId, ContactRow, ContactsCommand, ContactsEvent,
    Deed, Directory, DirectoryPerson, Found, Listed, Listing, Opened, Pane, PaneAccount, Row,
    ShownGroup, Unsaved, Waits,
};
use my_mail_core::{
    AccountId, AccountKind, ContactSort, Event, Permission, SettingChange, Trouble,
};

use super::super::contacts_doing::{Does, NewContact};
use super::super::contacts_pane_view::PaneView;
use super::super::contacts_rows::Rows;
use super::super::contacts_view::{ContactsView, Line, Spot};
use super::super::mail_data::MailData;
use super::super::mail_data::tests::account;

pub(crate) fn contact(id: i64) -> ContactId {
    ContactId::from_raw(id).expect("a contact's id")
}

pub(crate) fn abilities() -> ContactAbilities {
    ContactAbilities {
        groups: ContactGroups::Items,
        favourites: true,
        directory: false,
        kinds_of_email: true,
        birthday_without_year: true,
        limits: None,
    }
}

pub(crate) fn known(account: AccountId) -> PaneAccount {
    PaneAccount {
        account,
        access: Access::Here,
        is_asked_later: false,
        is_shown: true,
        people: 3,
        groups: Vec::new(),
        places: Vec::new(),
        can: Some(abilities()),
        directory: Directory::None,
        is_loading: false,
        trouble: None,
        waiting: 0,
    }
}

pub(crate) fn group(id: i64, account: AccountId, name: &str, people: u32) -> ShownGroup {
    ShownGroup {
        id: my_mail_core::contacts::ContactGroupId::from_raw(id).expect("a group's id"),
        account,
        name: name.to_owned(),
        people,
        waits: Waits::Nothing,
    }
}

/// An account at Microsoft called Work, and a private one at Google.
pub(crate) fn two_accounts() -> (MailData, AccountId, AccountId) {
    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    let private = account(AccountKind::Gmail, "alex@example.org");
    let ids = (work.id, private.id);
    let mut data = MailData::default();
    data.apply(&Event::Accounts(vec![work, private]));
    (data, ids.0, ids.1)
}

pub(crate) fn person(id: i64, name: &str) -> ContactRow {
    ContactRow {
        contact: contact(id),
        name: name.to_owned(),
        job: String::new(),
        company: String::new(),
        address: format!(
            "{}@example.net",
            name.split(' ').next().unwrap_or_default().to_lowercase()
        ),
        is_favourite: false,
        is_star_here: false,
        waits: Waits::Nothing,
    }
}

/// The list, with what it asked for last answered from `people`.
struct Bench {
    view: ContactsView,
    data: MailData,
    work: AccountId,
    private: AccountId,
    people: Vec<ContactRow>,
}

impl Bench {
    fn new(names: &[&str]) -> Self {
        let (data, work, private) = two_accounts();
        let mut bench = Self {
            view: ContactsView::default(),
            data,
            work,
            private,
            people: (1..)
                .zip(names)
                .map(|(id, name)| person(id, name))
                .collect(),
        };
        bench.pane(|_| {});
        bench.view.set_shown(true);
        bench.answer();
        bench
    }

    fn pane(&mut self, change: impl FnOnce(&mut Pane)) {
        let mut pane = Pane {
            accounts: vec![known(self.work), known(self.private)],
            ..Pane::default()
        };
        change(&mut pane);
        self.view.apply(&ContactsEvent::Pane(Box::new(pane)));
    }

    fn letters(&self) -> Vec<(Option<char>, u32)> {
        let mut letters: Vec<(Option<char>, u32)> = Vec::new();
        for one in &self.people {
            // In lower case, as the store sorts them.
            let first = one.name.to_lowercase().chars().next();
            let letter = first.filter(|sign| sign.is_alphabetic());
            match letters.last_mut() {
                Some((last, count)) if *last == letter => *count += 1,
                _ => letters.push((letter, 1)),
            }
        }
        letters
    }

    /// Does what the view asks of the core, and gives back everything else.
    fn answer(&mut self) -> Vec<Does> {
        let mut others = Vec::new();
        loop {
            let effects = self.view.take_effects();
            if effects.is_empty() {
                return others;
            }
            for does in effects {
                match does {
                    Does::Send(ContactsCommand::Show {
                        request,
                        of,
                        from,
                        most,
                    }) => self.tell(request, of, from, most),
                    Does::Send(ContactsCommand::Rows { from, most }) => {
                        let (request, of) = self.last();
                        self.tell(request, of, from, most);
                    }
                    Does::Send(ContactsCommand::Where { contact }) => {
                        let row = self.people.iter().position(|one| one.contact == contact);
                        let row = row.map(|row| u32::try_from(row).unwrap());
                        self.view.apply(&ContactsEvent::At { contact, row });
                    }
                    other => others.push(other),
                }
            }
        }
    }

    fn last(&self) -> (u64, Listing) {
        // The number is counted up with every list: the one that is asked for is the highest.
        (self.view.last_request(), Listing::Everybody)
    }

    fn tell(&mut self, request: u64, of: Listing, from: u32, most: u32) {
        let rows = self
            .people
            .iter()
            .skip(from as usize)
            .take(most as usize)
            .cloned()
            .map(Row::Person)
            .collect();
        let is_search = matches!(of, Listing::Found(_));
        self.view.apply(&ContactsEvent::Listed(Box::new(Listed {
            request,
            of,
            total: u32::try_from(self.people.len()).unwrap(),
            letters: if is_search {
                Vec::new()
            } else {
                self.letters()
            },
            from,
            rows,
            groups: Vec::new(),
            is_cut: false,
        })));
    }

    /// Something in it is different.
    fn change(&mut self, change: impl FnOnce(&mut Vec<ContactRow>)) -> Vec<Does> {
        change(&mut self.people);
        let (request, of) = self.last();
        self.tell(request, of, 0, 200);
        self.answer()
    }

    fn rows(&self) -> Rows {
        self.view.rows(&self.data)
    }

    fn lines(&self) -> Vec<Line> {
        let rows = self.rows();
        (0..rows.count())
            .map(|row| rows.read(row, Clone::clone).unwrap())
            .collect()
    }

    fn names(&self) -> Vec<String> {
        let line = |line: Line| {
            if line.piece == "letter" {
                line.letter
            } else {
                line.name
            }
        };
        self.lines().into_iter().map(line).collect()
    }

    fn face(&self) -> super::super::contacts_view::Face {
        self.view.face(&self.data, ContactSort::FirstName)
    }

    /// The name of the row that is chosen.
    fn chosen(&self) -> String {
        let row = usize::try_from(self.face().current_row).ok();
        row.map(|row| self.lines()[row].name.clone())
            .unwrap_or_default()
    }

    fn ticked(&self) -> Vec<String> {
        self.lines()
            .into_iter()
            .filter(|line| line.marked)
            .map(|line| line.name)
            .collect()
    }
}

const FOUR: [&str; 4] = ["Anna Berg", "Lena Fischer", "Lukas Braun", "Oskar Falk"];

#[test]
fn people_stand_under_their_letters() {
    let bench = Bench::new(&FOUR);
    assert_eq!(
        bench.names(),
        [
            "A",
            "Anna Berg",
            "L",
            "Lena Fischer",
            "Lukas Braun",
            "O",
            "Oskar Falk"
        ]
    );
    let face = bench.face();
    assert_eq!(
        (
            face.state,
            &*face.title,
            &*face.count_text,
            face.current_row
        ),
        ("ready", "All contacts", "4", -1)
    );
    let lena = &bench.lines()[3];
    assert_eq!((&*lena.initials, &*lena.second), ("LF", "lena@example.net"));
    assert_eq!(lena.spoken, "Lena Fischer, lena@example.net, 2 of 4");
}

#[test]
fn the_keys_pass_over_letters_and_open_the_page() {
    let mut bench = Bench::new(&FOUR);
    bench.view.step(1);
    assert_eq!(bench.chosen(), "Anna Berg");
    assert_eq!(
        bench.answer(),
        [Does::Open(Opened::Person(contact(1))), Does::Reveal(1)]
    );
    bench.view.step(1);
    assert_eq!(bench.chosen(), "Lena Fischer");
    bench.view.step(10);
    assert_eq!(bench.chosen(), "Oskar Falk");
    bench.view.step_to("first");
    assert_eq!(bench.chosen(), "Anna Berg");
    bench.answer();
    // A press on a letter is none on a person.
    bench.view.choose(2);
    assert_eq!(bench.chosen(), "Anna Berg");
    assert_eq!(bench.answer(), []);
    assert!(bench.view.go_to_letter("l"));
    assert_eq!(bench.chosen(), "Lena Fischer");
    assert!(
        bench.view.go_to_letter("x"),
        "a letter, though nobody is under it"
    );
    assert!(
        !bench.view.go_to_letter(" ")
            && !bench.view.go_to_letter("ab")
            && !bench.view.go_to_letter("7")
    );
}

#[test]
fn whoever_is_chosen_stays_chosen_when_others_come_and_go() {
    let mut bench = Bench::new(&FOUR);
    bench.view.choose(3);
    bench.answer();
    let new = person(9, "Berta Alt");
    let does = bench.change(|people| people.insert(1, new));
    assert_eq!((bench.chosen(), does), ("Lena Fischer".to_owned(), vec![]));
    // Gone: the next one takes the place, and is opened.
    let does = bench.change(|people| people.retain(|one| one.name != "Lena Fischer"));
    assert_eq!(bench.chosen(), "Lukas Braun");
    assert_eq!(does, [Does::Open(Opened::Person(contact(3)))]);
    bench.view.step_to("last");
    bench.answer();
    let does = bench.change(|people| people.truncate(1));
    assert_eq!((&*bench.chosen(), does.len()), ("Anna Berg", 1));
    assert_eq!(bench.change(Vec::clear), [Does::Nobody]);
    assert_eq!(
        (bench.face().current_row, bench.face().state),
        (-1, "empty")
    );
}

#[test]
fn a_long_list_is_read_where_it_is_seen() {
    let names: Vec<String> = (0..20_000).map(|at| format!("Person {at:05}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut bench = Bench::new(&names);
    let lines = bench.lines();
    assert_eq!(lines.len(), 20_001);
    assert!(lines[200].is_here && !lines[201].is_here);
    assert_eq!(bench.face().count_text, "20,000");
    bench.view.wants(150, 170);
    assert_eq!(bench.view.take_effects(), [], "they are there");
    bench.view.wants(10_001, 10_020);
    assert_eq!(
        bench.view.take_effects(),
        [Does::Send(ContactsCommand::Rows {
            from: 9_900,
            most: 220
        })]
    );
    bench.view.wants(10_002, 10_021);
    assert_eq!(bench.view.take_effects(), [], "they are on their way");
    let (request, of) = bench.last();
    bench.tell(request, of, 9_900, 220);
    assert_eq!(bench.lines()[10_001].name, "Person 10000");
    // The last one is chosen before anybody knows who that is.
    bench.view.step_to("last");
    assert_eq!(bench.view.take_effects(), [Does::Reveal(20_000)]);
    bench.view.wants(19_990, 20_000);
    assert_eq!(
        bench.answer(),
        [Does::Open(Opened::Person(contact(20_000)))]
    );
    // A list that was asked for before is not this one.
    let before = bench.last().0;
    bench.view.go_to(Spot::Favourites);
    bench.tell(before, Listing::Everybody, 0, 3);
    assert_eq!(bench.face().state, "loading");
}

#[test]
fn several_are_ticked_with_the_keys_and_by_range() {
    let mut bench = Bench::new(&FOUR);
    bench.view.choose(1);
    bench.view.extend(1);
    bench.view.extend(1);
    assert_eq!(bench.ticked(), ["Anna Berg", "Lena Fischer", "Lukas Braun"]);
    bench.view.extend(-1);
    assert_eq!(
        bench.ticked(),
        ["Anna Berg", "Lena Fischer"],
        "the range is as long as the way"
    );
    assert_eq!(bench.face().marked_text, "2 selected");
    assert_eq!(bench.face().select_all_text, "Select all 4");
    bench.view.toggle_all();
    let face = bench.face();
    assert!(face.everything && face.select_all_text.is_empty() && face.marked_count == 4);
    bench.view.toggle_all();
    assert_eq!(bench.ticked(), <[&str; 0]>::default());
    bench.view.toggle(6);
    bench.view.toggle_to(3);
    assert_eq!(
        bench.ticked(),
        ["Lena Fischer", "Lukas Braun", "Oskar Falk"]
    );
    bench.view.toggle(4);
    bench.answer();
    bench.view.delete_chosen();
    let deed = Deed::Delete(vec![contact(2), contact(4)]);
    assert_eq!(bench.answer(), [Does::Send(ContactsCommand::Do(deed))]);
    assert!(!bench.face().selecting);
}

#[test]
fn everybody_of_a_long_list_is_ticked_before_anything_is_done_with_them() {
    let names: Vec<String> = (0..1_200).map(|at| format!("Person {at:05}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut bench = Bench::new(&names);
    bench.view.toggle_all();
    bench.view.open_menu(-1);
    bench.view.run_menu("write");
    let does = bench.answer();
    let [Does::Write { account: None, to }] = &does[..] else {
        panic!("{does:?}")
    };
    assert_eq!(to.len(), 1_200);
    // To the end of a range whose middle nobody has seen.
    bench.view.set_selecting(false);
    bench.view.go_to(Spot::Everybody);
    bench.answer();
    bench.view.step_to("first");
    bench.view.toggle_to(900);
    bench.answer();
    assert_eq!(bench.face().marked_count, 900);
}

#[test]
fn a_search_ends_where_it_began() {
    let mut bench = Bench::new(&FOUR);
    bench.view.choose(3);
    bench.answer();
    bench.view.search(" fal ");
    let all = std::mem::take(&mut bench.people);
    bench.people = vec![all[3].clone()];
    bench.answer();
    let face = bench.face();
    assert_eq!(
        (&*face.title, &*face.count_text, face.sorts.len()),
        ("Results", "1", 0)
    );
    assert_eq!(bench.lines()[0].name_marks, "6+3");
    bench.people.clear();
    bench.view.search("zz");
    bench.answer();
    assert_eq!(
        (bench.face().state, &*bench.face().page_title),
        ("nothing", "No contact matches “zz”")
    );
    bench.people = all;
    bench.view.search("");
    bench.answer();
    assert_eq!(bench.chosen(), "Lena Fischer");
}

#[test]
fn groups_stand_before_the_people_a_search_found() {
    let mut bench = Bench::new(&FOUR);
    bench.view.search("l");
    let request = bench.last().0;
    bench.view.take_effects();
    let found = Listed {
        request,
        of: Listing::Found("l".to_owned()),
        total: 1,
        letters: Vec::new(),
        from: 0,
        rows: vec![Row::Person(person(2, "Lena Fischer"))],
        groups: vec![group(7, bench.work, "Platform team", 11)],
        is_cut: true,
    };
    bench.view.apply(&ContactsEvent::Listed(Box::new(found)));
    let lines = bench.lines();
    assert_eq!(lines[0].second, "Group · 11 people · Work");
    assert_eq!(lines[0].spoken, "Group, Platform team, 11 people, Work");
    assert_eq!(
        (lines[2].piece, &*lines[2].notice),
        ("notice", "There are more. Type more of the name.")
    );
    assert_eq!(bench.face().count_text, "1+");
    bench.view.step(1);
    let seven = group(7, bench.work, "", 0).id;
    assert_eq!(
        bench.view.take_effects(),
        [Does::Open(Opened::Group(seven)), Does::Reveal(0)]
    );
    bench.view.step(1);
    assert_eq!(bench.chosen(), "Lena Fischer");
    bench.view.open_menu(0);
    bench.view.run_menu("delete-group");
    let effects = bench.view.take_effects();
    assert_eq!(
        effects.last(),
        Some(&Does::Send(ContactsCommand::Do(Deed::DeleteGroup(seven))))
    );
}

#[test]
fn the_menu_of_a_row_is_about_whoever_stands_there() {
    let mut bench = Bench::new(&FOUR);
    bench.view.open_menu(3);
    let texts: Vec<String> = bench
        .face()
        .menu
        .into_iter()
        .map(|line| line.text)
        .collect();
    assert_eq!(
        texts,
        [
            "Write mail",
            "Copy the address",
            "Edit",
            "Add to Favourites",
            "Groups…",
            "Delete"
        ]
    );
    for (command, does) in [
        (
            "write",
            Does::Write {
                account: None,
                to: vec![("Lena Fischer".to_owned(), "lena@example.net".to_owned())],
            },
        ),
        ("copy-address", Does::Copy("lena@example.net".to_owned())),
        (
            "edit",
            Does::Edit {
                contact: contact(2),
                at: "",
            },
        ),
        ("groups", Does::Groups(vec![contact(2)])),
        (
            "favourite",
            Does::Send(ContactsCommand::Do(Deed::Star {
                contacts: vec![contact(2)],
                on: true,
            })),
        ),
        (
            "delete",
            Does::Send(ContactsCommand::Do(Deed::Delete(vec![contact(2)]))),
        ),
    ] {
        bench.view.run_menu(command);
        assert_eq!(bench.view.take_effects(), [does]);
    }
    // One of several that are ticked: about all of them.
    bench.view.toggle(3);
    bench.view.toggle(4);
    bench.view.open_menu(3);
    bench.view.run_menu("groups");
    assert_eq!(
        bench.view.take_effects(),
        [Does::Groups(vec![contact(2), contact(3)])]
    );
    bench.view.open_menu(2);
    assert_eq!(bench.face().menu, [], "a letter has none");
}

#[test]
fn those_one_wrote_to_can_be_added() {
    let mut bench = Bench::new(&[]);
    bench.view.go_to(Spot::Unsaved);
    let request = bench.last().0;
    bench.view.take_effects();
    let named = Unsaved {
        name: "Mateo Ortiz".to_owned(),
        address: "mateo@example.net".to_owned(),
    };
    let nameless = Unsaved {
        name: String::new(),
        address: "shop@example.org".to_owned(),
    };
    bench.view.apply(&ContactsEvent::Listed(Box::new(Listed {
        request,
        of: Listing::Unsaved,
        total: 2,
        letters: Vec::new(),
        from: 0,
        rows: vec![Row::Unsaved(named.clone()), Row::Unsaved(nameless)],
        groups: Vec::new(),
        is_cut: false,
    })));
    let lines = bench.lines();
    assert_eq!(
        (&*lines[1].name, &*lines[1].second),
        ("shop@example.org", "")
    );
    bench.view.choose(0);
    assert_eq!(
        bench.view.take_effects(),
        [Does::Open(Opened::Unsaved("mateo@example.net".to_owned()))]
    );
    bench.view.open_menu(0);
    bench.view.run_menu("add");
    let deed = Deed::Add {
        name: named.name,
        address: named.address,
        account: None,
    };
    assert_eq!(
        bench.view.take_effects(),
        [Does::Send(ContactsCommand::Do(deed))]
    );
    bench.view.toggle_all();
    bench.view.toggle(0);
    assert!(!bench.face().selecting, "nobody here can be ticked");
}

#[test]
fn favourites_say_where_their_stars_are() {
    let mut bench = Bench::new(&["Lena Fischer"]);
    bench.pane(|pane| pane.accounts[0].can.as_mut().unwrap().favourites = false);
    bench.view.go_to(Spot::Favourites);
    (bench.people[0].is_favourite, bench.people[0].is_star_here) = (true, true);
    bench.answer();
    let lines = bench.lines();
    assert_eq!(
        (lines[1].favourite, lines[1].star_note),
        (true, "Kept on this computer")
    );
    let text = "The stars of people in Work stay on this computer. Microsoft has no place for them, so your phone doesn't show them.";
    assert_eq!((lines[2].piece, &*lines[2].notice), ("notice", text));
    bench.view.toggle_favourite(1);
    let deed = Deed::Star {
        contacts: vec![contact(1)],
        on: false,
    };
    assert_eq!(bench.answer(), [Does::Send(ContactsCommand::Do(deed))]);
    bench.people.clear();
    bench.change(|_| {});
    assert_eq!(
        (bench.face().state, &*bench.face().page_title),
        ("nothing", "No favourites yet")
    );
}

#[test]
fn an_empty_place_says_why() {
    let mut bench = Bench::new(&[]);
    let (work, private) = (bench.work, bench.private);
    let page = |bench: &Bench| {
        let face = bench.face();
        (
            face.state,
            face.page_title,
            face.page_text,
            face.page_action,
        )
    };
    let said =
        |state, title: &str, text: &str, action| (state, title.to_owned(), text.to_owned(), action);
    let none = said(
        "empty",
        "No contacts yet",
        "Add somebody, or open a message and press the sender's name.",
        "New contact",
    );
    assert_eq!(page(&bench), none);
    bench.view.page_acted();
    assert_eq!(bench.view.take_effects(), [Does::New(Box::default())]);

    bench.pane(|pane| pane.accounts[0].is_loading = true);
    assert_eq!(
        page(&bench),
        said("loading", "", "Getting your contacts… · Work", "")
    );
    bench.pane(|pane| {
        (pane.accounts[0].is_loading, pane.accounts[0].trouble) = (true, Some(Trouble::Offline));
    });
    assert_eq!(
        page(&bench),
        said(
            "offline",
            "You're offline",
            "Your contacts come when you're back online.",
            "Try again"
        )
    );
    bench.view.page_acted();
    assert_eq!(
        bench.view.take_effects(),
        [Does::Send(ContactsCommand::Refresh)]
    );

    // Refused is not away: only the user can help there.
    bench.pane(|pane| {
        (pane.accounts[0].is_loading, pane.accounts[0].trouble) =
            (true, Some(Trouble::SignInAgain));
    });
    let words = "Sign in again to keep the contacts of Work up to date.";
    assert_eq!(page(&bench), said("offline", "", words, "Sign in"));
    assert_eq!(bench.face().banner.id, "", "said once");
    bench.view.page_acted();
    assert_eq!(bench.view.take_effects(), [Does::SignIn(work)]);

    // Another account's contacts are there: the question stands over them. Alone it is the page.
    bench.pane(|pane| pane.accounts[0].access = Access::Needed);
    let banner = bench.face().banner;
    assert_eq!(
        (&*banner.id, banner.title),
        ("permission", "Your contacts are not here yet")
    );
    let text = "my-mail needs one more permission from Microsoft to show your contacts. Your mail goes on as before.";
    assert_eq!(banner.text, text);
    bench.view.banner_acted("allow");
    bench.view.banner_acted("later");
    assert_eq!(
        bench.view.take_effects(),
        [
            Does::Allow(work, Permission::Contacts),
            Does::Send(ContactsCommand::AskLater {
                account: work,
                later: true
            }),
        ]
    );
    bench.pane(|pane| {
        (pane.accounts[0].access, pane.accounts[0].is_asked_later) = (Access::Needed, true);
    });
    assert_eq!(bench.face().banner.id, "");
    bench.pane(|pane| {
        pane.accounts[0].access = Access::None;
        pane.accounts[1].access = Access::Needed;
    });
    assert_eq!(page(&bench).3, "Allow contacts");
    bench.view.page_acted();
    assert_eq!(
        bench.view.take_effects(),
        [Does::Allow(private, Permission::Contacts)]
    );

    bench.pane(|pane| {
        for known in &mut pane.accounts {
            known.access = Access::None;
        }
    });
    assert_eq!(
        (page(&bench).0, page(&bench).3),
        ("no-account", "Add a contacts account")
    );
    bench.view.page_acted();
    assert_eq!(bench.view.take_effects(), [Does::AddAccount]);
}

/// As over the calendar: what is there stays, and it is said that it gets older.
#[test]
fn an_account_that_needs_its_sign_in_says_so_over_its_contacts() {
    let mut bench = Bench::new(&FOUR);
    let work = bench.work;
    for trouble in [Trouble::Offline, Trouble::NoAnswer, Trouble::KeyringLocked] {
        bench.pane(|pane| pane.accounts[0].trouble = Some(trouble));
        assert_eq!(bench.face().banner.id, "", "{trouble:?}");
        bench.view.banner_acted("sign-in");
        assert_eq!(bench.view.take_effects(), []);
    }
    bench.pane(|pane| pane.accounts[0].trouble = Some(Trouble::SignInAgain));
    let face = bench.face();
    assert_eq!((&*face.banner.id, face.state), ("sign-in", "ready"));
    let words = "Sign in again to keep the contacts of Work up to date.";
    assert_eq!(face.banner.text, words);
    bench.view.banner_acted("sign-in");
    assert_eq!(bench.view.take_effects(), [Does::SignIn(work)]);
}

#[test]
#[allow(clippy::too_many_lines)] // One search from its question to every answer.
fn a_directory_hears_nothing_before_enter() {
    let mut bench = Bench::new(&FOUR);
    let work = bench.work;
    let needs = |needs_permission| {
        move |pane: &mut Pane| {
            pane.accounts[0].directory = Directory::Here {
                name: "Example Ltd".to_owned(),
                needs_permission,
            };
        }
    };
    bench.pane(needs(true));
    bench.view.go_to(Spot::Directory(work));
    bench.view.search("p");
    bench.view.search("pa");
    assert_eq!(
        bench.view.take_effects(),
        [Does::Nobody],
        "typing tells nobody"
    );
    assert_eq!(
        (bench.face().state, &*bench.face().page_text),
        ("directory", "Type a name and press Enter.")
    );
    bench.view.ask_directory("pa");
    assert_eq!(
        bench.view.take_effects(),
        [Does::Allow(work, Permission::Directory)]
    );
    assert_eq!(
        (&*bench.face().page_text, bench.face().page_action),
        ("my-mail may not search Example Ltd yet.", "Try again")
    );
    // The permission came: what was typed is looked for by itself, once.
    bench.pane(needs(false));
    let ask = |request| {
        Does::Send(ContactsCommand::AskDirectory {
            request,
            account: work,
            words: "pa".to_owned(),
        })
    };
    let request = bench.last().0;
    assert_eq!(bench.view.take_effects(), [Does::Nobody, ask(request)]);
    bench.pane(needs(false));
    assert_eq!(bench.view.take_effects(), []);
    assert_eq!(bench.face().page_text, "Searching Example Ltd…");

    let paul = DirectoryPerson {
        name: "Paul Novak".to_owned(),
        card: crate::bridge::contact_details_view::tests::card(
            "Paul",
            "Novak",
            &["paul@example.com"],
        ),
    };
    let found = |found| ContactsEvent::Directory {
        request,
        account: work,
        found,
    };
    bench.view.apply(&found(Found::People {
        people: vec![paul.clone()],
        is_cut: true,
    }));
    assert_eq!(
        bench.view.take_effects(),
        [Does::Announce("1 person found".to_owned())]
    );
    let lines = bench.lines();
    assert_eq!(
        (&*lines[0].name, &*lines[0].second, lines[1].piece),
        ("Paul Novak", "paul@example.com", "notice")
    );
    bench.view.choose(0);
    let company = "Example Ltd".to_owned();
    assert_eq!(
        bench.view.take_effects(),
        [Does::Directory {
            account: work,
            company,
            person: Box::new(paul.clone())
        }]
    );
    bench.view.open_menu(0);
    bench.view.run_menu("save");
    assert_eq!(
        bench.view.take_effects(),
        [Does::New(Box::new(NewContact {
            card: paul.card,
            account: Some(work)
        }))]
    );

    for (answer, text, action) in [
        (
            Found::People {
                people: Vec::new(),
                is_cut: false,
            },
            "Nobody at Example Ltd matches",
            "",
        ),
        (
            Found::Closed,
            "Example Ltd doesn't let its directory be searched.",
            "",
        ),
        (
            Found::NotAllowed,
            "my-mail may not search Example Ltd yet.",
            "Try again",
        ),
        (
            Found::Trouble(Trouble::Offline),
            "You're offline",
            "Try again",
        ),
        (
            Found::Trouble(Trouble::KeyringLocked),
            "Example Ltd's directory didn't answer.",
            "Try again",
        ),
    ] {
        bench.view.ask_directory("pa");
        let request = bench.last().0;
        bench.view.apply(&ContactsEvent::Directory {
            request,
            account: work,
            found: answer,
        });
        assert_eq!(
            (&*bench.face().page_text, bench.face().page_action),
            (text, action)
        );
    }
    bench.view.search("");
    assert_eq!(bench.face().page_text, "Type a name and press Enter.");
}

#[test]
fn the_sort_order_is_a_setting() {
    let mut bench = Bench::new(&FOUR);
    let sorts: Vec<(&str, bool)> = bench
        .face()
        .sorts
        .iter()
        .map(|sort| (sort.text, sort.chosen))
        .collect();
    assert_eq!(
        sorts,
        [("Sort by first name", true), ("Sort by last name", false)]
    );
    bench.view.set_sort("last");
    bench.view.set_sort("shoe-size");
    assert_eq!(
        bench.view.take_effects(),
        [Does::Setting(SettingChange::ContactSort(
            ContactSort::LastName
        ))]
    );
}

#[test]
fn only_the_rows_in_sight_are_written_out() {
    let names: Vec<String> = (0..50_000).map(|at| format!("Person {at:05}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut bench = Bench::new(&names);
    // The first ones, before the list says where it stands.
    let rows = bench.rows();
    assert_eq!((rows.count(), rows.built()), (50_001, 299));
    // Twenty in sight, wherever that is, and a hundred on both sides.
    for (first, last, built) in [
        (25_000, 25_019, 220),
        (25_010, 25_029, 220),
        (49_981, 50_000, 120),
        (0, 19, 119),
    ] {
        bench.view.wants(first, last);
        bench.answer();
        let rows = bench.rows();
        assert_eq!((rows.count(), rows.built()), (50_001, built), "{first}");
        for row in [first.max(1), last] {
            let name = rows.read(row.cast_unsigned(), |line| line.name.clone());
            assert_eq!(name, Some(format!("Person {:05}", row - 1)));
        }
    }
    // Whatever is asked for, there is an end.
    bench.view.wants(i32::MIN, i32::MAX);
    assert!(bench.rows().built() < 1_000);
    // What is done in it writes out no more.
    bench.view.wants(25_000, 25_019);
    bench.view.choose(25_003);
    bench.view.set_selecting(true);
    bench.view.toggle_all();
    bench.answer();
    let rows = bench.rows();
    assert_eq!(rows.built(), 220);
    assert_eq!(rows.read(25_003, |line| line.marked), Some(true));
    assert_eq!(rows.read(40_000, |line| line.is_here), Some(false));
}

// ----- The left pane -----

fn pane_of(work: AccountId, private: AccountId) -> Pane {
    let mut first = known(work);
    first.groups = vec![
        group(1, work, "Board", 7),
        group(2, work, "Platform team", 11),
    ];
    first.directory = Directory::Here {
        name: "Example Ltd".to_owned(),
        needs_permission: true,
    };
    (first.waiting, first.trouble) = (2, Some(Trouble::Offline));
    let mut other = known(private);
    other.people = 0;
    Pane {
        all: 1_214,
        favourites: 6,
        unsaved: 38,
        accounts: vec![first, other],
    }
}

/// A sign and a number say that something can't be saved now, not that it is held back for Undo.
#[test]
fn what_waits_for_undo_alone_is_not_said_to_wait() {
    let (data, work, private) = two_accounts();
    let mut bench = Bench::new(&FOUR);
    let mut places = PaneView::default();
    places.set_data(&data);
    let mut pane = pane_of(work, private);
    pane.accounts[0].groups[0].waits = Waits::ToBeSaved;
    bench.change(|people| people[0].waits = Waits::ToBeSaved);
    for (trouble, sign, count) in [
        (Some(Trouble::Offline), "offline", 2),
        (Some(Trouble::NoAnswer), "offline", 2),
        (None, "", 0),
    ] {
        pane.accounts[0].trouble = trouble;
        let told = ContactsEvent::Pane(Box::new(pane.clone()));
        places.apply(&told);
        bench.view.apply(&told);
        let lines = places.lines();
        let of = |kind: &str| lines.iter().find(|line| line.kind == kind).unwrap();
        assert_eq!((of("account").sign, of("group").sign), (sign, sign));
        assert_eq!(bench.rows().read(1, |line| line.sign), Some(sign));
        assert_eq!(bench.view.status(&data).unwrap().1, count);
    }
}

fn pane_view() -> (PaneView, AccountId, AccountId) {
    let (data, work, private) = two_accounts();
    let mut view = PaneView::default();
    view.set_data(&data);
    view.apply(&ContactsEvent::Pane(Box::new(pane_of(work, private))));
    (view, work, private)
}

#[test]
fn the_accounts_stand_as_the_user_put_them() {
    let (data, work, private) = two_accounts();
    let mut view = PaneView::default();
    view.apply(&ContactsEvent::Pane(Box::new(pane_of(work, private))));
    let names = |view: &PaneView| -> Vec<String> {
        let lines = view.lines().into_iter();
        let accounts = lines.filter(|line| line.kind == "account");
        accounts.map(|line| line.name).collect()
    };
    view.set_data(&data);
    assert_eq!(names(&view), ["Work", "Personal"]);
    // Moved in the settings; the core has told nothing new of the contacts.
    let mut moved = data.accounts().to_vec();
    moved.reverse();
    let mut data = MailData::default();
    data.apply(&Event::Accounts(moved));
    view.set_data(&data);
    assert_eq!(names(&view), ["Personal", "Work"]);
}

#[test]
fn the_left_pane_has_every_place() {
    let (mut view, work, _) = pane_view();
    let lines = view.lines();
    let names: Vec<(&str, &str, &str)> = lines
        .iter()
        .map(|line| (line.kind, &*line.name, &*line.count))
        .collect();
    assert_eq!(
        names,
        [
            ("all", "All contacts", "1,214"),
            ("favourites", "Favourites", "6"),
            ("unsaved", "Written to, not saved", "38"),
            ("account", "Work", ""),
            ("contacts", "Contacts", "3"),
            ("group", "Board", "7"),
            ("group", "Platform team", "11"),
            ("directory", "Example Ltd", ""),
            ("account", "Personal", ""),
            ("contacts", "Contacts", "0"),
        ]
    );
    assert_eq!(
        (lines[3].sign, &*lines[3].provider),
        ("offline", "Microsoft 365")
    );
    assert_eq!(lines[6].spoken_name, "Group, Platform team, 11 people");
    assert!(lines[0].current);
    view.choose(5);
    assert_eq!(
        view.take_effects(),
        [Does::Go(Spot::Group(group(1, work, "", 0).id))]
    );
    view.new_contact();
    let new = NewContact {
        account: Some(work),
        ..NewContact::default()
    };
    assert_eq!(view.take_effects(), [Does::New(Box::new(new))]);
    view.choose(3);
    assert_eq!(
        (view.lines().len(), view.take_effects()),
        (6, vec![]),
        "an account folds"
    );
    view.set_expanded(3, true);
    assert!(view.lines()[5].current);
}

#[test]
fn a_group_that_goes_leads_back_to_everybody() {
    let (mut view, work, private) = pane_view();
    view.choose(5);
    view.rename(5);
    view.take_effects();
    let mut pane = pane_of(work, private);
    pane.accounts[0].groups.remove(0);
    view.apply(&ContactsEvent::Pane(Box::new(pane.clone())));
    assert_eq!(view.take_effects(), [Does::Go(Spot::Everybody)]);
    assert_eq!(view.face().edit_row, -1);
    view.choose(4);
    view.take_effects();
    pane.accounts[0].is_shown = false;
    view.apply(&ContactsEvent::Pane(Box::new(pane)));
    assert_eq!(view.take_effects(), [Does::Go(Spot::Everybody)]);
}

#[test]
fn a_group_gets_a_name_nobody_else_has() {
    let (mut view, work, _) = pane_view();
    view.rename(4);
    assert_eq!(
        view.face().edit_row,
        -1,
        "only a group has a name to change"
    );
    view.set_expanded(3, false);
    view.rename_group(group(2, work, "", 0).id);
    let face = view.face();
    assert_eq!((face.edit_row, &*face.edit_text), (6, "Platform team"));
    view.accept_name("  ");
    assert_eq!(view.face().edit_problem, "Give the group a name.");
    view.accept_name("board");
    assert_eq!(
        view.face().edit_problem,
        "There is already a group called Board here."
    );
    assert_eq!(view.take_effects(), []);
    view.accept_name(" Platform   people ");
    let deed = Deed::RenameGroup {
        group: group(2, work, "", 0).id,
        name: "Platform people".to_owned(),
    };
    assert_eq!(view.take_effects(), [Does::Send(ContactsCommand::Do(deed))]);
    assert_eq!(view.face().edit_row, -1);
    view.rename(6);
    view.accept_name("Platform team");
    assert_eq!(
        (view.take_effects(), view.face().edit_row),
        (vec![], -1),
        "the same name is no change"
    );
    view.open_menu(6);
    view.run_menu("delete-group");
    let deed = Deed::DeleteGroup(group(2, work, "", 0).id);
    assert_eq!(view.take_effects(), [Does::Send(ContactsCommand::Do(deed))]);
    view.delete_row(4);
    view.sign_in_again(3);
    assert_eq!(view.take_effects(), [Does::SignIn(work)]);
}
