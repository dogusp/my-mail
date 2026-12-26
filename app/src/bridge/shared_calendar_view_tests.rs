//! Opening a colleague's calendar, step by step.

use my_mail_core::contacts::{
    ContactCard, ContactEmail, ContactGroupId, ContactLabel, DirectoryPerson, Pane,
};
use my_mail_core::writing::{Candidate, RecipientGroup, SuggestedGroup, Whom};
use my_mail_core::{AccountKind, Trouble};

use super::super::contacts_view::tests::known;
use super::super::mail_data::tests::account;
use super::*;

const MARA: &str = "mara.lindqvist@example.com";

/// A personal account and "Work" are there; `other` is a second work account for whoever needs one.
struct Run {
    view: SharedCalendarView,
    work: AccountSummary,
    other: AccountSummary,
    home: AccountSummary,
}

impl Run {
    fn new() -> Self {
        let mut run = Self {
            view: SharedCalendarView::default(),
            work: account(AccountKind::WorkOrSchool, "alex@example.com"),
            other: account(AccountKind::WorkOrSchool, "alex@example.org"),
            home: account(AccountKind::Personal, "alex@example.net"),
        };
        run.have(&[run.home.clone(), run.work.clone()]);
        run
    }

    /// The dialog, open for the only work account, with nothing asked yet.
    fn open() -> Self {
        let mut run = Self::new();
        run.view.begin(None, true);
        run.directory(false);
        run.view.take_effects();
        run
    }

    /// A question to the server that is not answered yet.
    fn asking(typed: &str) -> Self {
        let mut run = Self::open();
        run.view.set_address(typed);
        run.view.take_effects();
        run.view.open();
        run
    }

    /// The browser is asked for the permission, and has not said anything.
    fn allowing() -> (Self, SignInAttempt) {
        let mut run = Self::asking(MARA);
        run.view.take_effects();
        run.answers(SharedAnswer::NeedsPermission);
        let attempt = run.allows(Permission::SharedCalendars);
        (run, attempt)
    }

    fn have(&mut self, accounts: &[AccountSummary]) {
        self.view.apply(&Event::Accounts(accounts.to_vec()));
    }

    fn offers(&mut self, needs_permission: bool) {
        let account = self.work.id;
        let offered = vec![SharingAccount {
            account,
            needs_permission,
        }];
        self.told(0, SharedAnswer::Accounts(offered));
    }

    /// The directory of "Work" is there.
    fn directory(&mut self, needs_permission: bool) {
        let pane = Pane {
            all: 0,
            favourites: 0,
            unsaved: 0,
            accounts: vec![my_mail_core::contacts::PaneAccount {
                directory: Directory::Here {
                    name: "Example Ltd".to_owned(),
                    needs_permission,
                },
                ..known(self.work.id)
            }],
        };
        self.view
            .apply(&Event::Contacts(ContactsEvent::Pane(Box::new(pane))));
    }

    fn told(&mut self, request: u64, answer: SharedAnswer) {
        self.view
            .apply(&Event::Calendar(CalendarEvent::Shared { request, answer }));
    }

    /// The server answers what is waited for.
    fn answers(&mut self, answer: SharedAnswer) {
        let request = self.view.asked.expect("something is asked");
        self.told(request, answer);
    }

    fn found(&mut self, found: Found) {
        let Looking::Asked(request) = self.view.looking else {
            panic!("nobody asked the directory");
        };
        self.view.apply(&Event::Contacts(ContactsEvent::Directory {
            request,
            account: self.work.id,
            found,
        }));
    }

    fn suggests(&mut self, people: &[(&str, &str)]) {
        let request = self.view.people_asked.expect("people are looked for");
        let people = people.iter().map(|(name, address)| {
            Candidate::Person(Suggestion {
                person: Recipient::new(name, address.parse().expect("an address")),
                name_marks: vec![(0, 2)],
                address_marks: Vec::new(),
            })
        });
        // A group has no calendar.
        let id = ContactGroupId::from_raw(1).expect("a number");
        let max = Recipient::new("Max", "max@example.com".parse().expect("an address"));
        let team = Candidate::Group(SuggestedGroup {
            group: RecipientGroup::new(id, "Marketing", [max], []),
            account: self.work.id,
            name_marks: Vec::new(),
        });
        let whom = Whom {
            candidates: [team].into_iter().chain(people).collect(),
            directories: Vec::new(),
        };
        self.view
            .apply(&Event::Writing(WritingEvent::PeopleFound { request, whom }));
    }

    fn signs(&mut self, attempt: SignInAttempt, state: SignInState) {
        self.view.apply(&Event::SignIn { attempt, state });
    }

    fn permitted(&mut self, state: PermissionState) {
        let told = AccountPermissions::new(self.work.id, |_| state);
        self.view.apply(&Event::Permissions(told));
    }

    /// What went to the calendar.
    fn shared(&mut self) -> Vec<SharedAct> {
        let effects = self.view.take_effects().into_iter();
        effects
            .filter_map(|effect| match effect {
                Effect::Send(Command::Calendar(CalendarCommand::Shared { act, .. })) => Some(act),
                _ => None,
            })
            .collect()
    }

    /// The browser was asked for this, and nothing else happened.
    fn allows(&mut self, wanted: Permission) -> SignInAttempt {
        match self.view.take_effects().as_slice() {
            [Effect::Allow(attempt, account, permission)] => {
                assert_eq!((*account, *permission), (self.work.id, wanted));
                *attempt
            }
            other => panic!("{other:?}"),
        }
    }

    fn state(&self) -> &'static str {
        self.view.face().state
    }

    fn rows(&self) -> Vec<(&'static str, String)> {
        let lines = self.view.lines().into_iter();
        lines.map(|line| (line.kind, line.name)).collect()
    }

    fn wants(&self, only_busy: bool, name: &str) -> SharedAct {
        SharedAct::Open {
            account: self.work.id,
            who: MARA.parse().expect("an address"),
            name: name.to_owned(),
            only_busy,
        }
    }
}

fn in_browser() -> SignInState {
    SignInState::WaitingForBrowser {
        url: "https://login.example.com/".to_owned(),
    }
}

fn person(name: &str, addresses: &[&str]) -> DirectoryPerson {
    let emails = addresses.iter().map(|address| ContactEmail {
        address: (*address).to_owned(),
        label: ContactLabel::Work,
        is_preferred: false,
    });
    DirectoryPerson {
        name: name.to_owned(),
        card: ContactCard {
            emails: emails.collect(),
            ..ContactCard::default()
        },
    }
}

fn mara_s(can_change: bool) -> SharedAnswer {
    SharedAnswer::Opened(OpenedCalendar {
        calendar: CalendarId::from_raw(9).expect("a calendar"),
        name: "Mara Lindqvist".to_owned(),
        can_change,
        replaces: false,
    })
}

#[test]
fn it_asks_whose_calendar_at_a_work_account() {
    let mut run = Run::new();
    assert_eq!(run.shared(), [SharedAct::Offered], "the accounts came");
    assert_eq!(run.view.face().state, "");
    run.view.begin(Some(run.home.id), false);
    let face = run.view.face();
    assert_eq!((face.state, face.by_keyboard), ("form", false));
    assert_eq!(face.accounts, ["Work · alex@example.com"]);
    assert_eq!(face.account, 0);
    assert!(!face.can_open && face.permission_text.is_empty());
    let effects = run.view.take_effects();
    assert!(effects.contains(&Effect::Send(Command::Contacts(ContactsCommand::Pane))));
    run.offers(true);
    assert_eq!(run.view.face().permission_text, words::PERMISSION);
    run.offers(false);
    assert_eq!(run.view.face().permission_text, "");
    // It is there already.
    run.view.begin(None, true);
    assert!(!run.view.face().by_keyboard);
    run.view.close();
    assert_eq!(run.state(), "");
}

#[test]
fn no_account_has_it() {
    let mut run = Run::new();
    run.view.take_effects();
    run.have(&[run.home.clone()]);
    run.view.begin(None, true);
    assert_eq!(run.state(), "");
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn the_accounts_come_and_go_under_it() {
    let mut run = Run::new();
    run.have(&[run.work.clone(), run.other.clone()]);
    run.view.begin(Some(run.other.id), true);
    let face = run.view.face();
    assert_eq!(face.accounts, ["alex@example.com", "alex@example.org"]);
    assert_eq!(face.account, 1);
    run.view.set_account(0);
    assert_eq!(run.view.face().account, 0);
    for nothing in [0, 2, -1] {
        run.view.set_account(nothing);
        assert_eq!(run.view.face().account, 0);
    }
    run.view.set_address(MARA);
    run.view.open();
    run.view.take_effects();
    // The one it is asked by goes: nobody waits for its answer.
    run.have(&[run.other.clone()]);
    assert_eq!(run.shared(), [SharedAct::Offered, SharedAct::Stop]);
    let face = run.view.face();
    assert_eq!((face.state, face.accounts.len()), ("form", 1));
    assert_eq!(face.address, MARA);
    run.have(&[run.home.clone()]);
    assert_eq!(run.state(), "", "there is none any more");
}

#[test]
fn an_address_needs_its_end() {
    for typed in ["mara", "mara@", "a@example.com, b@example.com"] {
        let mut run = Run::asking(typed);
        assert_eq!(run.view.face().problem, words::NO_END, "{typed}");
        let heard = Effect::Announce(words::NO_END.to_owned());
        assert_eq!(run.view.take_effects(), std::slice::from_ref(&heard));
        // The same once more is heard once more.
        run.view.open();
        assert_eq!(run.view.take_effects(), [heard]);
        run.view.set_address("mara.l");
        assert_eq!(run.view.face().problem, "");
    }
    let mut run = Run::asking("  ");
    assert!(!run.view.face().can_open);
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn a_calendar_is_opened_and_can_be_taken_out_again() {
    let mut run = Run::asking(MARA);
    assert_eq!(run.shared(), [run.wants(false, "")]);
    let face = run.view.face();
    assert_eq!((face.state, face.waiting_text), ("form", words::WAITING));
    // One question at a time.
    run.view.open();
    assert_eq!(run.view.take_effects(), []);
    run.answers(mara_s(false));
    assert_eq!(run.state(), "");
    assert_eq!(run.view.face().waiting_text, "");
    let effects = run.view.take_effects();
    let [Effect::Tell(notice)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(
        notice.text,
        "Mara Lindqvist's calendar is in your list. You can only read it."
    );
    assert!(notice.undoable && !notice.error);
    let Some((
        "Undo",
        Offer::Send(Command::Calendar(CalendarCommand::Shared {
            request,
            act: SharedAct::TakeBack { calendar },
        })),
    )) = notice.offer
    else {
        panic!("{:?}", notice.offer);
    };
    assert_eq!(calendar.to_string(), "9");
    run.told(request, SharedAnswer::Cannot(SharedCannot::HasChanges));
    let effects = run.view.take_effects();
    let [Effect::Tell(notice)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert!(notice.error && notice.text.starts_with("Changes in Mara's calendar"));
    // It is answered once.
    run.told(request, SharedAnswer::Cannot(SharedCannot::HasChanges));
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn a_calendar_that_is_taken_back_says_nothing() {
    let mut run = Run::asking(MARA);
    run.answers(mara_s(true));
    let request = *run.view.undone.keys().next().expect("a way back");
    run.view.take_effects();
    run.told(request, SharedAnswer::TakenBack);
    assert_eq!(run.view.take_effects(), []);
    assert!(run.view.undone.is_empty());
}

#[test]
fn one_that_is_there_gets_the_keyboard() {
    let mut run = Run::asking(MARA);
    run.view.take_effects();
    let there = CalendarId::from_raw(4).expect("a calendar");
    run.answers(SharedAnswer::InList(there));
    assert_eq!(run.state(), "");
    assert_eq!(run.view.take_effects(), [Effect::GoTo(there)]);
}

#[test]
fn what_is_in_the_way_stands_under_the_field() {
    let mut run = Run::asking(MARA);
    run.view.take_effects();
    run.answers(SharedAnswer::Cannot(SharedCannot::SignInAgain));
    let face = run.view.face();
    assert_eq!(
        (face.state, face.problem.as_str(), face.address.as_str()),
        ("form", "Work has to be signed in again first.", MARA)
    );
    let heard = Effect::Announce(face.problem);
    assert_eq!(run.view.take_effects(), [heard]);
    run.view.open();
    assert_eq!(run.view.face().problem, "");
    run.view.take_effects();
    run.answers(SharedAnswer::Cannot(SharedCannot::Gone));
    assert!(run.view.face().problem.starts_with("Couldn't save"));
    assert_eq!(run.shared(), [SharedAct::Offered]);
}

#[test]
fn an_answer_counts_only_for_what_is_waited_for() {
    let mut run = Run::asking(MARA);
    let late = run.view.asked.expect("something is asked");
    run.view.take_effects();
    // Another address is typed.
    run.view.set_address("mara");
    assert_eq!(run.shared(), [SharedAct::Stop]);
    run.told(late, mara_s(false));
    assert_eq!((run.state(), run.view.take_effects()), ("form", vec![]));
    run.view.set_address(MARA);
    run.view.open();
    run.view.take_effects();
    run.view.close();
    assert_eq!(run.shared(), [SharedAct::Stop]);
    run.view.close();
    assert_eq!(run.view.take_effects(), [], "there is nothing to stop");
}

#[test]
fn only_busy_times_are_opened_when_the_user_wants_them() {
    let mut run = Run::open();
    run.view.set_address("ma");
    run.suggests(&[("Lindqvist, Mara", MARA)]);
    run.view.accept(0);
    run.view.take_effects();
    run.view.open();
    assert_eq!(run.shared(), [run.wants(false, "Lindqvist, Mara")]);
    run.answers(SharedAnswer::OnlyBusy);
    let face = run.view.face();
    assert_eq!((face.state, face.title), ("busy", words::ONLY_BUSY));
    assert!(face.words.starts_with("Mara shares only"));
    assert_eq!(face.person_name, "Lindqvist, Mara");
    assert_eq!(face.person_address, MARA);
    assert_ne!(face.person_initials, "");
    let actions: Vec<_> = face.actions.iter().map(|one| one.text.as_str()).collect();
    assert_eq!(actions, ["Show that", "Ask Mara for more…"]);
    run.view.act("show");
    assert_eq!(run.shared(), [run.wants(true, "Lindqvist, Mara")]);
    let face = run.view.face();
    assert_eq!((face.state, face.waiting_text), ("busy", words::WAITING));
    // The buttons rest while the server is asked.
    run.view.act("ask");
    assert_eq!((run.state(), run.view.take_effects()), ("busy", vec![]));
    run.answers(mara_s(false));
    assert_eq!(run.state(), "");
}

#[test]
fn a_person_without_a_name_goes_by_the_address() {
    let mut run = Run::asking(MARA);
    run.answers(SharedAnswer::OnlyBusy);
    let face = run.view.face();
    assert_eq!(face.person_name, MARA);
    assert_eq!(face.person_address, "");
    assert!(face.words.starts_with("They share only"));
}

#[test]
fn a_no_leaves_two_ways() {
    let mut run = Run::asking("Mara Lindqvist <mara.lindqvist@example.com>");
    assert_eq!(run.shared(), [run.wants(false, "Mara Lindqvist")]);
    run.answers(SharedAnswer::NotShared);
    let face = run.view.face();
    assert_eq!((face.state, face.title), ("refused", words::NOT_OPENED));
    assert_eq!(face.person_name, "");
    run.view.act("change");
    assert_eq!(run.state(), "form");
    assert!(
        run.view
            .face()
            .address
            .ends_with("<mara.lindqvist@example.com>")
    );
    run.view.open();
    run.view.take_effects();
    run.answers(SharedAnswer::NotShared);
    // What this step doesn't have does nothing.
    run.view.act("show");
    assert_eq!(run.state(), "refused");
    run.view.act("ask");
    assert_eq!(run.state(), "");
    let effects = run.view.take_effects();
    let [Effect::Write(letter)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(letter.account, run.work.id);
    assert!(letter.text.starts_with("Hi Mara, "));
    run.view.act("ask");
    assert_eq!(run.view.take_effects(), [], "it is closed");
}

#[test]
fn the_permission_is_asked_for_in_the_browser() {
    let (mut run, attempt) = Run::allowing();
    let face = run.view.face();
    assert_eq!((face.state, face.title), ("waiting", words::IN_BROWSER.0));
    assert_eq!(face.waiting_text, words::WAITING);
    for state in [in_browser(), SignInState::Finishing] {
        run.signs(attempt, state);
        assert_eq!(run.state(), "waiting");
    }
    run.view.act("again");
    assert_eq!(run.view.take_effects(), [Effect::OpenPage]);
    // Told just before the end, which is what counts.
    run.permitted(PermissionState::Allowed);
    assert_eq!(run.shared(), [SharedAct::Offered]);
    let account = run.work.clone();
    // Of another sign-in.
    run.signs(
        SignInAttempt::next(),
        SignInState::SignedIn {
            account: account.clone(),
        },
    );
    assert_eq!(run.state(), "waiting");
    run.signs(attempt, SignInState::SignedIn { account });
    assert_eq!(run.shared(), [run.wants(false, "")]);
    let face = run.view.face();
    assert_eq!((face.state, face.waiting_text), ("form", words::WAITING));
    run.answers(mara_s(false));
    assert_eq!(run.state(), "");
}

#[test]
fn a_permission_that_was_given_already_opens_no_browser() {
    let (mut run, _) = Run::allowing();
    run.permitted(PermissionState::Needed);
    assert_eq!(run.state(), "waiting");
    run.view.take_effects();
    run.permitted(PermissionState::Allowed);
    assert_eq!(run.shared(), [SharedAct::Offered, run.wants(false, "")]);
}

#[test]
fn a_no_in_the_browser_leads_back_to_what_was_typed() {
    for state in [
        SignInState::Idle,
        SignInState::Failed(SignInFailure::Cancelled),
    ] {
        let (mut run, attempt) = Run::allowing();
        run.signs(attempt, in_browser());
        run.signs(attempt, state);
        let face = run.view.face();
        assert_eq!((face.state, face.address.as_str()), ("form", MARA));
        assert_eq!((face.problem.as_str(), face.waiting_text), ("", ""));
        assert_eq!(run.view.take_effects(), []);
    }
}

#[test]
fn cancel_ends_the_sign_in() {
    let (mut run, attempt) = Run::allowing();
    run.view.act("cancel");
    assert_eq!(run.state(), "");
    let cancelled = Effect::Send(Command::CancelSignIn { attempt });
    assert_eq!(run.view.take_effects(), [cancelled]);
    // What the core says of that comes late.
    run.signs(attempt, SignInState::Idle);
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn offline_in_the_browser_is_said_under_the_field() {
    let (mut run, attempt) = Run::allowing();
    run.signs(
        attempt,
        SignInState::Failed(SignInFailure::Offline {
            retries_when_online: true,
        }),
    );
    let face = run.view.face();
    assert_eq!(
        (face.state, face.problem.as_str()),
        ("form", words::OFFLINE)
    );
    // The browser must not open by itself later.
    let cancelled = Effect::Send(Command::CancelSignIn { attempt });
    let heard = Effect::Announce(words::OFFLINE.to_owned());
    assert_eq!(run.view.take_effects(), [cancelled, heard]);
}

#[test]
fn what_needs_a_card_of_its_own_is_handed_over() {
    for state in [
        SignInState::Failed(SignInFailure::AdminApprovalNeeded {
            client_id: "c".to_owned(),
            details: "AADSTS65001".to_owned(),
        }),
        SignInState::BrowserNotOpened {
            url: "https://login.example.com/".to_owned(),
        },
        SignInState::KeyringLocked,
        SignInState::NoKeyring,
    ] {
        let (mut run, attempt) = Run::allowing();
        run.signs(attempt, state.clone());
        assert_eq!(run.state(), "");
        let handed = Effect::HandOver(Box::new(Handed {
            attempt,
            account: run.work.clone(),
            permission: Permission::SharedCalendars,
            state,
        }));
        assert_eq!(run.view.take_effects(), [handed]);
        run.signs(attempt, SignInState::Idle);
        assert_eq!(run.view.take_effects(), []);
    }
}

#[test]
fn people_are_suggested_for_what_is_typed() {
    let mut run = Run::open();
    run.view.set_address("ma");
    let request = run.view.people_asked.expect("people are looked for");
    assert_eq!(
        run.view.take_effects(),
        [Effect::Send(Command::Writing(WritingCommand::FindPeople {
            request,
            text: "ma".to_owned(),
            there: Vec::new(),
        }))]
    );
    // An answer to other letters.
    run.view.apply(&Event::Writing(WritingEvent::PeopleFound {
        request: request + 1,
        whom: Whom::default(),
    }));
    assert!(run.view.people_asked.is_some());
    run.suggests(&[("Mara Lindqvist", MARA), ("", "max@example.com")]);
    let search = ("ask-directory", "Search Example Ltd for “ma”".to_owned());
    assert_eq!(
        run.rows(),
        [
            ("person", "Mara Lindqvist".to_owned()),
            ("person", "max@example.com".to_owned()),
            search,
        ]
    );
    let line = &run.view.lines()[0];
    assert_eq!(line.name_marks, "0+2");
    assert_eq!(run.view.lines()[1].name_marks, "");
    run.view.accept(0);
    assert_eq!(run.view.face().address, MARA);
    assert_eq!(run.rows(), []);
    // Somebody's address stands there in full: Enter must not take another.
    run.view.set_address("Max@example.com");
    run.suggests(&[("", "climax@example.com"), ("", "max@example.com")]);
    assert_eq!(run.rows().len(), 1);
    run.view.no_people();
    assert_eq!(run.rows(), []);
    run.view.set_address("");
    assert_eq!(run.rows(), []);
}

#[test]
fn the_name_of_a_whole_address_is_known_from_the_suggestions() {
    let mut run = Run::open();
    run.view.set_address(MARA);
    run.suggests(&[("Mara Lindqvist", MARA)]);
    run.view.take_effects();
    run.view.open();
    assert_eq!(run.shared(), [run.wants(false, "Mara Lindqvist")]);
}

#[test]
fn the_directory_is_asked_only_when_its_line_is_chosen() {
    let mut run = Run::open();
    run.view.set_address("ma");
    run.suggests(&[("Mara Lindqvist", MARA)]);
    run.view.take_effects();
    run.view.accept(1);
    let Looking::Asked(request) = run.view.looking else {
        panic!("it is not asked");
    };
    assert_eq!(
        run.view.take_effects(),
        [Effect::Send(Command::Contacts(
            ContactsCommand::AskDirectory {
                request,
                account: run.work.id,
                words: "ma".to_owned(),
            }
        ))]
    );
    assert_eq!(
        run.rows()[1],
        ("searching", "Searching Example Ltd…".to_owned())
    );
    run.found(Found::People {
        people: vec![
            person("Mara Lindqvist", &[MARA]),
            person("Marek Novak", &["no address", "marek@example.com"]),
            person("Nobody", &[]),
        ],
        is_cut: true,
    });
    assert_eq!(
        run.rows(),
        [
            ("person", "Mara Lindqvist".to_owned()),
            ("person", "Marek Novak".to_owned()),
            (
                "nobody",
                "There are more. Type more of the name.".to_owned()
            ),
        ]
    );
    let heard = Effect::Announce("2 people found".to_owned());
    assert_eq!(run.view.take_effects(), [heard]);
    // A line that is only read does nothing.
    run.view.accept(2);
    run.view.accept(9);
    run.view.accept(-1);
    assert_eq!(run.view.take_effects(), []);
    run.view.accept(1);
    assert_eq!(run.view.face().address, "marek@example.com");
}

#[test]
fn the_directory_says_why_nobody_is_there() {
    let nobody = Found::People {
        people: Vec::new(),
        is_cut: false,
    };
    for (found, kind, text, trailing) in [
        (nobody, "nobody", "Nobody at Example Ltd matches", ""),
        (
            Found::Closed,
            "nobody",
            "Example Ltd doesn't let its directory be searched.",
            "",
        ),
        (
            Found::NotAllowed,
            "ask-directory",
            "my-mail may not search Example Ltd yet.",
            "Try again",
        ),
        (
            Found::Trouble(Trouble::Offline),
            "ask-directory",
            "You're offline",
            "Try again",
        ),
        (
            Found::Trouble(Trouble::NoAnswer),
            "ask-directory",
            "Example Ltd's directory didn't answer.",
            "Try again",
        ),
    ] {
        let mut run = Run::open();
        run.view.set_address("ma");
        run.view.accept(0);
        run.view.take_effects();
        run.found(found);
        let line = run.view.lines().pop().expect("a line");
        assert_eq!(
            (line.kind, line.name.as_str(), line.trailing.as_str()),
            (kind, text, trailing)
        );
        assert_eq!(run.view.take_effects(), [Effect::Announce(text.to_owned())]);
        // Other letters: it can be asked again.
        run.view.set_address("mar");
        assert_eq!(run.rows()[0].1, "Search Example Ltd for “mar”");
    }
}

#[test]
fn the_directory_s_permission_is_asked_for_then_too() {
    let mut run = Run::open();
    run.directory(true);
    run.view.set_address("ma");
    run.view.take_effects();
    run.view.accept(0);
    let attempt = run.allows(Permission::Directory);
    assert_eq!((run.state(), run.rows()[0].0), ("form", "searching"));
    run.signs(attempt, in_browser());
    let account = run.work.clone();
    run.signs(attempt, SignInState::SignedIn { account });
    let effects = run.view.take_effects();
    let [Effect::Send(Command::Contacts(ContactsCommand::AskDirectory { words, .. }))] =
        effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(words, "ma");
}

#[test]
fn what_is_typed_while_the_permission_is_asked_goes_to_no_directory() {
    let mut run = Run::open();
    run.directory(true);
    run.view.set_address("ma");
    run.view.take_effects();
    run.view.accept(0);
    let attempt = run.allows(Permission::Directory);
    run.signs(attempt, in_browser());
    run.view.set_address("mar");
    run.view.take_effects();
    assert_eq!(run.rows()[0].0, "searching");
    let account = run.work.clone();
    run.signs(attempt, SignInState::SignedIn { account });
    assert_eq!(run.view.take_effects(), []);
    assert_eq!(
        run.rows(),
        [("ask-directory", "Search Example Ltd for “mar”".to_owned())]
    );
}

#[test]
fn without_the_directory_s_permission_the_question_stays() {
    let ask = || {
        let mut run = Run::open();
        run.directory(true);
        run.view.set_address("ma");
        run.view.take_effects();
        run.view.accept(0);
        let attempt = run.allows(Permission::Directory);
        (run, attempt)
    };
    let (mut run, attempt) = ask();
    run.signs(attempt, SignInState::Failed(SignInFailure::Cancelled));
    assert_eq!(run.state(), "form");
    assert_eq!(
        run.rows(),
        [(
            "ask-directory",
            "my-mail may not search Example Ltd yet.".to_owned()
        )]
    );
    // Esc puts the rows away, and the browser is not waited for behind them.
    let (mut run, attempt) = ask();
    run.view.no_people();
    let cancelled = Effect::Send(Command::CancelSignIn { attempt });
    assert_eq!(run.view.take_effects(), [cancelled]);
    // So does "Open", which may ask for a permission of its own.
    let (mut run, attempt) = ask();
    run.view.set_address(MARA);
    run.view.take_effects();
    run.view.open();
    let effects = run.view.take_effects();
    assert_eq!(effects.len(), 2);
    assert_eq!(effects[0], Effect::Send(Command::CancelSignIn { attempt }));
}
