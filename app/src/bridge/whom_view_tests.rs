//! Whom to write to, from what is typed to what a directory answers.

use my_mail_core::contacts::{
    ContactCard, ContactEmail, ContactGroupId, ContactLabel, SuggestedDirectory,
};
use my_mail_core::{AccountKind, AccountPermissions, AccountSummary};

use super::super::mail_data::tests::account;
use super::*;

const COMPANY: &str = "Example Ltd";

fn person(name: &str, address: &str) -> Recipient {
    Recipient::new(name, address.parse().expect("an address"))
}

fn known(name: &str, address: &str) -> Candidate {
    Candidate::Person(Suggestion {
        person: person(name, address),
        name_marks: vec![(0, 1)],
        address_marks: Vec::new(),
    })
}

fn colleague(name: &str, address: &str) -> DirectoryPerson {
    DirectoryPerson {
        name: name.to_owned(),
        card: ContactCard {
            emails: vec![ContactEmail {
                address: address.to_owned(),
                label: ContactLabel::Work,
                is_preferred: false,
            }],
            ..ContactCard::default()
        },
    }
}

fn found(people: Vec<DirectoryPerson>) -> Found {
    Found::People {
        people,
        is_cut: false,
    }
}

/// A search with a work account whose directory can be asked.
struct Run {
    search: Search,
    work: AccountSummary,
}

impl Run {
    fn new() -> Self {
        Self {
            search: Search::default(),
            work: account(AccountKind::WorkOrSchool, "alex@example.com"),
        }
    }

    fn directory(&self, needs_permission: bool) -> SuggestedDirectory {
        SuggestedDirectory {
            account: self.work.id,
            name: COMPANY.to_owned(),
            needs_permission,
        }
    }

    fn typed(&mut self, text: &str) {
        self.search.look_for(text, std::iter::empty());
    }

    fn answered(&mut self, candidates: Vec<Candidate>, needs_permission: bool) {
        let directories = vec![self.directory(needs_permission)];
        self.search.found(&Whom {
            candidates,
            directories,
        });
    }

    /// "p" is typed, and there is only the line of the directory.
    fn with_line(needs_permission: bool) -> Self {
        let mut run = Self::new();
        run.typed("p");
        run.answered(Vec::new(), needs_permission);
        run
    }

    fn lines(&self) -> Vec<Line> {
        self.search.lines(&|_| "Work".to_owned())
    }

    fn names(&self) -> Vec<String> {
        self.lines().into_iter().map(|line| line.name).collect()
    }

    /// Chooses a row that asks the directory, and gives the number of the question.
    fn asks(&mut self, row: usize) -> u64 {
        assert_eq!(self.search.choose(row), None);
        self.question()
    }

    fn question(&mut self) -> u64 {
        let acts = self.search.take_acts();
        let [Act::Send(Command::Contacts(ContactsCommand::AskDirectory { request, .. }))] =
            acts.as_slice()
        else {
            panic!("{acts:?}");
        };
        *request
    }

    fn allows(&mut self, row: usize) -> SignInAttempt {
        assert_eq!(self.search.choose(row), None);
        let acts = self.search.take_acts();
        let [Act::Allow(attempt, account)] = acts.as_slice() else {
            panic!("{acts:?}");
        };
        assert_eq!(*account, self.work.id);
        *attempt
    }

    fn told(&mut self, request: u64, found: Found) -> bool {
        self.search
            .apply(&Event::Contacts(ContactsEvent::Directory {
                request,
                account: self.work.id,
                found,
            }))
    }

    fn signs(&mut self, attempt: SignInAttempt, state: SignInState) -> bool {
        self.search.apply(&Event::SignIn { attempt, state })
    }

    fn permitted(&mut self, state: PermissionState) -> bool {
        let told = AccountPermissions::new(self.work.id, |_| state);
        self.search.apply(&Event::Permissions(told))
    }
}

fn in_browser() -> SignInState {
    SignInState::WaitingForBrowser {
        url: "https://login.example.com/".to_owned(),
    }
}

#[test]
fn contacts_groups_and_the_line_of_the_directory() {
    let mut run = Run::new();
    let team = RecipientGroup::new(
        ContactGroupId::from_raw(4).expect("a number"),
        "Platform team",
        vec![
            person("Ann", "ann@example.com"),
            person("Ben", "ben@example.com"),
        ],
        Vec::new(),
    );
    run.typed("p");
    let account = run.work.id;
    run.answered(
        vec![
            known("Priya Raman", "priya@example.com"),
            Candidate::Group(SuggestedGroup {
                group: team.clone(),
                account,
                name_marks: vec![(0, 1)],
            }),
            known("", "paul@example.org"),
        ],
        false,
    );
    let lines = run.lines();
    let said: Vec<_> = lines
        .iter()
        .map(|line| (line.kind, line.name.as_str(), line.address.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("person", "Priya Raman", "priya@example.com"),
            ("group", "Platform team", "Group · 2 people · Work"),
            ("person", "paul@example.org", "paul@example.org"),
            ("ask-directory", "Search Example Ltd for “p”", ""),
        ]
    );
    assert_eq!(lines[0].name_marks, "0+1");
    assert_eq!(lines[2].name_marks, "", "the address says it already");
    assert_eq!(run.search.take_acts(), [], "typing asks nobody");
    assert_eq!(run.search.choose(1), Some(Picked::Group(team)));
    assert_eq!(
        run.search.choose(0),
        Some(Picked::Person(person("Priya Raman", "priya@example.com")))
    );
    assert_eq!(run.search.choose(9), None);
}

#[test]
fn a_directory_answers_where_its_line_was() {
    let mut run = Run::with_line(false);
    let request = run.asks(0);
    assert_eq!(run.names(), ["Searching Example Ltd…"]);
    assert_eq!(run.search.choose(0), None);
    assert_eq!(run.search.take_acts(), [], "it is only read");
    assert!(!run.told(request + 1, found(Vec::new())), "somebody else's");
    assert!(run.told(
        request,
        found(vec![colleague("Paul Novak", "paul@example.com")])
    ));
    let lines = run.lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (lines[0].kind, lines[0].trailing.as_str()),
        ("directory-person", COMPANY)
    );
    assert_eq!(
        run.search.choose(0),
        Some(Picked::Person(person("Paul Novak", "paul@example.com")))
    );
    assert!(!run.told(request, found(Vec::new())), "it was answered");
}

#[test]
fn an_answer_to_what_was_typed_before_is_not_shown() {
    let mut run = Run::with_line(false);
    let request = run.asks(0);
    run.typed("pa");
    assert_eq!(run.names(), ["Search Example Ltd for “pa”"]);
    assert!(!run.told(
        request,
        found(vec![colleague("Priya", "priya@example.com")])
    ));
    assert_eq!(run.names(), ["Search Example Ltd for “pa”"]);
    // What the core says anew of the same words leaves the answer of the directory there.
    let request = run.asks(0);
    run.told(request, found(vec![colleague("Paul", "paul@example.com")]));
    run.answered(vec![known("Pascal", "pascal@example.com")], false);
    assert_eq!(run.names(), ["Pascal", "Paul"]);
}

#[test]
fn whoever_does_not_fit_any_more_goes_at_once() {
    let mut run = Run::new();
    run.typed("p");
    run.answered(
        vec![
            known("Priya", "priya@example.com"),
            known("Paul", "paul@example.com"),
        ],
        false,
    );
    run.typed("pa");
    assert_eq!(run.names(), ["Paul", "Search Example Ltd for “pa”"]);
    run.search.clear();
    assert_eq!(run.lines(), []);
}

#[test]
fn nobody_stands_there_twice() {
    let mut run = Run::new();
    run.search.look_for("p", ["Ada@example.com"].into_iter());
    run.answered(vec![known("Paul", "paul@example.com")], false);
    let request = run.asks(1);
    run.told(
        request,
        found(vec![
            colleague("Paul N.", "PAUL@example.com"),
            colleague("Ada", "ada@example.com"),
        ]),
    );
    // One is a contact, the other is in the field; the directory had nobody else.
    assert_eq!(run.names(), ["Paul"]);
    let one = run.directory(false);
    run.search.found(&Whom {
        candidates: Vec::new(),
        directories: vec![one.clone(), one],
    });
    assert_eq!(run.names(), ["Paul N."], "two accounts of one organisation");
}

#[test]
fn what_a_directory_says_has_its_words() {
    let said = |found: Found| {
        let mut run = Run::with_line(false);
        let request = run.asks(0);
        assert!(run.told(request, found));
        let line = run.lines().remove(0);
        (line.kind, line.name, line.trailing)
    };
    let line = |kind, name: &str, trailing: &str| (kind, name.to_owned(), trailing.to_owned());
    assert_eq!(
        said(found(Vec::new())),
        line("nobody", "Nobody at Example Ltd matches", "")
    );
    assert_eq!(
        said(Found::Closed),
        line(
            "nobody",
            "Example Ltd doesn't let its directory be searched.",
            ""
        )
    );
    assert_eq!(
        said(Found::NotAllowed),
        line(
            "ask-directory",
            "my-mail may not search Example Ltd yet.",
            "Try again"
        )
    );
    assert_eq!(
        said(Found::Trouble(Trouble::Offline)),
        line("ask-directory", "You're offline", "Try again")
    );
    let mut run = Run::with_line(false);
    let request = run.asks(0);
    run.told(
        request,
        Found::People {
            people: vec![colleague("Paul", "paul@example.com")],
            is_cut: true,
        },
    );
    assert_eq!(
        run.names(),
        ["Paul", "There are more. Type more of the name."]
    );
}

#[test]
fn the_permission_is_asked_for_only_when_the_line_is_chosen() {
    let mut run = Run::with_line(true);
    assert_eq!(run.search.take_acts(), []);
    let attempt = run.allows(0);
    assert_eq!(run.names(), ["Searching Example Ltd…"]);
    assert!(run.signs(attempt, in_browser()));
    assert!(
        !run.permitted(PermissionState::Needed),
        "said while it is asked for"
    );
    let account = run.work.clone();
    assert!(run.signs(attempt, SignInState::SignedIn { account }));
    let request = run.question();
    run.told(request, found(vec![colleague("Paul", "paul@example.com")]));
    assert_eq!(run.names(), ["Paul"]);
}

/// "Search Example Ltd for “p”" was chosen, and nothing else.
#[test]
fn what_is_typed_while_the_permission_is_asked_goes_to_no_directory() {
    let mut run = Run::with_line(true);
    let attempt = run.allows(0);
    run.signs(attempt, in_browser());
    run.typed("pa");
    run.answered(Vec::new(), true);
    assert_eq!(run.names(), ["Searching Example Ltd…"]);
    let account = run.work.clone();
    assert!(run.signs(attempt, SignInState::SignedIn { account }));
    assert_eq!(run.search.take_acts(), []);
    assert_eq!(run.names(), ["Search Example Ltd for “pa”"]);
    // Now it may be asked, and only for what the line says.
    run.asks(0);
}

/// The interface keeps its mark by the key and the company of a line, so one company's never pass for another's.
#[test]
fn whom_one_company_finds_leaves_the_line_of_the_other() {
    let mut run = Run::new();
    let club = account(AccountKind::WorkOrSchool, "alex@example.org");
    let other = SuggestedDirectory {
        account: club.id,
        name: "Acme".to_owned(),
        needs_permission: false,
    };
    run.typed("p");
    run.search.found(&Whom {
        candidates: Vec::new(),
        directories: vec![other, run.directory(false)],
    });
    let keys = |run: &Run| -> Vec<_> {
        let lines = run.lines().into_iter();
        lines
            .map(|line| (line.key, line.kind, line.company))
            .collect()
    };
    let line = |key: &str, kind, company: &str| (key.to_owned(), kind, company.to_owned());
    let acme = line("directory Acme", "ask-directory", "Acme");
    assert_eq!(
        keys(&run),
        [
            acme.clone(),
            line("directory Example Ltd", "ask-directory", COMPANY)
        ]
    );
    let request = run.asks(1);
    assert_eq!(
        keys(&run)[1],
        line("directory Example Ltd", "searching", COMPANY)
    );
    assert!(run.told(
        request,
        found(vec![
            colleague("Paul", "paul@example.com"),
            colleague("Pia", "pia@example.com"),
        ])
    ));
    assert_eq!(
        keys(&run),
        [
            line("paul@example.com", "directory-person", COMPANY),
            line("pia@example.com", "directory-person", COMPANY),
            acme
        ]
    );
}

#[test]
fn a_permission_that_was_there_already_opens_no_browser() {
    let mut run = Run::with_line(true);
    run.allows(0);
    assert!(run.permitted(PermissionState::Allowed));
    run.question();
    assert!(!run.permitted(PermissionState::Allowed), "once");
}

#[test]
fn a_permission_that_was_not_given_can_be_asked_for_again() {
    for (state, words) in [
        (SignInState::Idle, "my-mail may not search Example Ltd yet."),
        (
            SignInState::Failed(SignInFailure::Offline {
                retries_when_online: true,
            }),
            "You're offline",
        ),
    ] {
        let mut run = Run::with_line(true);
        let attempt = run.allows(0);
        run.signs(attempt, in_browser());
        assert!(!run.signs(SignInAttempt::next(), SignInState::Idle));
        assert!(run.signs(attempt, state));
        assert_eq!(run.names(), [words]);
        assert_eq!(
            run.search.take_acts(),
            [Act::Send(Command::CancelSignIn { attempt })]
        );
        assert_ne!(run.allows(0), attempt);
    }
}

#[test]
fn leaving_ends_the_question_in_the_browser() {
    let mut run = Run::with_line(true);
    let attempt = run.allows(0);
    run.search.clear();
    assert_eq!(
        run.search.take_acts(),
        [Act::Send(Command::CancelSignIn { attempt })]
    );
    assert!(!run.signs(attempt, SignInState::Idle));
    // The same when its account goes.
    let mut run = Run::with_line(true);
    let attempt = run.allows(0);
    run.search.found(&Whom::default());
    assert_eq!(
        run.search.take_acts(),
        [Act::Send(Command::CancelSignIn { attempt })]
    );
}

#[test]
fn two_searches_have_numbers_of_their_own() {
    let (mut one, mut other) = (Run::with_line(false), Run::with_line(false));
    let (first, second) = (one.asks(0), other.asks(0));
    assert_ne!(first >> 32, second >> 32);
    assert!(!other.told(first, found(Vec::new())));
}
