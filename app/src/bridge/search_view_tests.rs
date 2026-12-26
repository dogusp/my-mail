use my_mail_core::{
    AccountKind, AccountSummary, Classification, FolderName, FolderOfResults, FoundMessage,
    MessageSummary, Problem, Subject, Timestamp,
};
use my_mail_model::{Folder, Preview, RemoteMessage};

use super::super::mail_data::tests::{
    account, activity as activity_of, folder, folder_id, sync as sync_of, tree,
};
use super::super::message_text::tests::{message, who};
use super::super::when::tests::{NOW, american, calendar};
use super::*;

const DAY: i64 = 86_400_000;

/// The view, with the rows Qt would have.
struct Run {
    view: SearchView,
    rows: Rows<Item>,
    calendar: Calendar,
    work: AccountSummary,
    home: AccountSummary,
}

impl Run {
    fn new() -> Self {
        let calendar = calendar(NOW);
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let mut run = Self {
            view: SearchView::new(&calendar, 0),
            rows: Rows::default(),
            calendar,
            work,
            home,
        };
        let accounts = vec![run.work.clone(), run.home.clone()];
        run.tell(&Event::Accounts(accounts));
        for (account, first) in [(run.work.clone(), 1), (run.home.clone(), 21)] {
            let rows = vec![
                folder(first, "Inbox", FolderRole::Inbox, 1),
                folder(
                    first + 1,
                    &format!("Projects {first}"),
                    FolderRole::Regular,
                    0,
                ),
            ];
            run.tell(&tree(&account, rows));
        }
        run.view.set_behind(ListScope::Folder(folder_id(1)));
        assert_eq!(
            run.effects(),
            [Effect::Send(SearchCommand::QueryRecents)],
            "asked for once, at the start"
        );
        run
    }

    fn tell(&mut self, event: &Event) {
        self.with(|view, calendar| view.apply(event, calendar));
    }

    fn with(&mut self, call: impl FnOnce(&mut SearchView, &Calendar)) {
        call(&mut self.view, &self.calendar);
        for edit in self.view.take_edits() {
            self.rows.apply(&edit);
        }
        assert!(self.view.same_rows(&self.rows));
    }

    fn effects(&mut self) -> Vec<Effect> {
        self.view.take_effects()
    }

    fn face(&self) -> Face {
        self.view.face(&self.calendar)
    }

    fn type_text(&mut self, text: &str) {
        self.with(|view, calendar| view.set_text(text, calendar));
    }

    fn id(&self) -> SearchId {
        self.view.id()
    }

    fn search(&mut self, event: SearchEvent) {
        self.tell(&Event::Search(event));
    }

    fn results(&self, here: u32) -> SearchResults {
        SearchResults {
            search: self.id(),
            revision: 0,
            here,
            more_here: false,
            on_server: 0,
            people: Vec::new(),
            back_to: Some(Timestamp::from_unix_millis(NOW - 93 * DAY)),
            waiting: 0,
            server: ServerSearch::Ready,
        }
    }

    fn summary(&self, id: u32) -> MessageSummary {
        MessageSummary {
            subject: Subject::new(&format!("Budget {id}")),
            ..message(i64::from(id) + 1, self.work.id, i64::from(id) * DAY)
        }
    }

    fn found(&self, id: u32) -> ResultRow {
        ResultRow::Stored(Box::new(FoundMessage {
            message: self.summary(id),
            folder: FolderName::new("Inbox"),
            role: FolderRole::Inbox,
            conversation_count: 1,
            snippet: None,
        }))
    }

    fn on_server(&self, id: u32) -> ResultRow {
        let summary = self.summary(id);
        ResultRow::OnServer(Box::new(ServerMessage {
            account: self.work.id,
            message: remote(&summary),
            folder: Some((FolderName::new("Archive"), FolderRole::Archive)),
            snippet: None,
        }))
    }

    /// Tells rows of the results with this revision; those `from` on are the server's.
    fn rows(&mut self, revision: u64, range: std::ops::Range<u32>, from: u32) {
        let first = range.start;
        let rows = range
            .map(|id| {
                if id < from {
                    self.found(id)
                } else {
                    self.on_server(id)
                }
            })
            .collect();
        self.search(SearchEvent::Rows {
            search: self.id(),
            revision,
            first,
            rows,
        });
    }

    /// `text` finds that many messages here.
    fn finds(&mut self, text: &str, here: u32) {
        self.finds_loudly(text, here);
        self.effects();
    }

    fn finds_loudly(&mut self, text: &str, here: u32) {
        self.type_text(text);
        let results = self.results(here);
        self.search(SearchEvent::Results(results));
        self.rows(0, 0..here.min(FIRST), u32::MAX);
    }

    fn texts(&self) -> Vec<&str> {
        self.rows
            .held()
            .iter()
            .map(|item| {
                if item.person() {
                    item.shown.sender.as_str()
                } else {
                    item.shown.subject.as_str()
                }
            })
            .collect()
    }
}

fn remote(summary: &MessageSummary) -> RemoteMessage {
    RemoteMessage {
        server_id: summary.server_id.clone(),
        conversation: None,
        from: summary.from.clone(),
        sender: None,
        to: summary.to.clone(),
        cc: Vec::new(),
        subject: summary.subject.clone(),
        preview: Preview::new("On the server"),
        received_at: summary.received_at,
        sent_at: None,
        read: false,
        draft: false,
        flag: FlagStatus::Flagged,
        flag_dates: None,
        categories: Vec::new(),
        importance: Importance::High,
        has_attachments: true,
        meeting: None,
        classification: Classification::Focused,
        size: None,
        protection: None,
    }
}

fn person(name: &str, address: &str) -> FoundPerson {
    FoundPerson {
        mailbox: who(name, address),
        messages: 3,
    }
}

fn problem(reason: ProblemReason) -> Problem {
    Problem {
        reason,
        details: String::new(),
    }
}

fn sent(effects: &[Effect]) -> Vec<&SearchCommand> {
    let commands = effects.iter().filter_map(|effect| match effect {
        Effect::Send(command) => Some(command),
        _ => None,
    });
    commands.collect()
}

#[test]
fn typing_asks_and_the_list_stays_until_the_rows_are_there() {
    let mut run = Run::new();
    run.type_text("budget");
    let effects = run.effects();
    let [
        SearchCommand::Search(request),
        SearchCommand::RequestRows {
            first: 0, count, ..
        },
    ] = sent(&effects)[..]
    else {
        panic!("{effects:?}");
    };
    assert_eq!((request.text.as_str(), *count), ("budget", FIRST));
    assert_eq!(request.order, SearchOrder::Newest);
    assert_eq!(request.date_order, DateOrder::DayFirst);
    assert!(!run.face().active);
    assert_eq!(run.face().text, "budget");

    let results = run.results(5);
    run.search(SearchEvent::Results(results));
    assert!(!run.face().active, "without a row there is nothing to show");
    run.rows(0, 0..5, u32::MAX);
    let face = run.face();
    assert!(face.active);
    assert_eq!((face.state, face.count_text.as_str()), ("rows", "5"));
    assert_eq!(face.title, "Results for “budget”");
    assert_eq!(
        face.foot_text,
        "Searched the mail on this computer, back to 15 September."
    );
    assert_eq!(face.server_text, "Search on the server");
    let status = ("5 results for “budget”", "Esc goes back to Inbox");
    assert_eq!(face.status, Some((status.0.into(), status.1.into())));
    assert_eq!(
        run.effects(),
        [
            Effect::Reveal(None),
            Effect::Announce("5 results for “budget”".to_owned())
        ]
    );
    // The same text again, as with Enter, is no other search.
    run.type_text("budget");
    assert_eq!(run.effects(), [] as [Effect; 0]);
}

#[test]
fn an_older_search_says_nothing_any_more() {
    let mut run = Run::new();
    run.finds("bud", 3);
    let old = run.id();
    run.type_text("budget");
    assert_eq!(run.texts().len(), 3, "they stay until the next are there");
    assert_eq!(run.face().title, "Results for “bud”");
    let mut results = run.results(9);
    results.search = old;
    results.revision = 1;
    run.search(SearchEvent::Results(results));
    run.search(SearchEvent::Rows {
        search: old,
        revision: 1,
        first: 0,
        rows: vec![run.found(7)],
    });
    run.search(SearchEvent::Failed {
        search: old,
        problem: problem(ProblemReason::Storage),
    });
    assert_eq!(run.texts().len(), 3);
    // What is on screen is the old search's: the core is not asked for rows of the new one by it.
    run.effects();
    run.with(|view, _| view.show_rows(1, 2));
    assert_eq!(run.effects(), [] as [Effect; 0]);
    // Of the new one too, rows without results are dropped.
    run.rows(4, 0..1, u32::MAX);
    assert_eq!(run.texts().len(), 3);
    let results = run.results(1);
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..1, u32::MAX);
    assert_eq!(run.texts(), ["Budget 0"]);
    assert_eq!(run.face().title, "Results for “budget”");
}

#[test]
fn nothing_searched_for_is_the_folder_again() {
    let mut run = Run::new();
    for text in ["  ", "from:", "\""] {
        run.type_text(text);
        assert!(sent(&run.effects()).is_empty(), "{text}");
        assert_eq!(run.face().text, text);
    }
    run.finds("budget", 2);
    let search = run.id();
    run.with(|view, _| view.select(1));
    run.effects();
    run.type_text("");
    assert!(!run.face().active);
    assert_eq!((run.rows.len(), run.view.current()), (0, None));
    assert_eq!(run.face().status, None);
    assert_eq!(
        run.effects(),
        [
            Effect::Send(SearchCommand::Close { search }),
            Effect::GiveBack
        ]
    );
    // Closing what is closed does nothing.
    run.with(|view, _| view.close());
    assert_eq!(run.effects(), [] as [Effect; 0]);
    // One whose results never came is closed too, and gives nothing back.
    run.type_text("offer");
    run.effects();
    run.with(|view, _| view.close());
    let search = run.id();
    assert_eq!(
        run.effects(),
        [Effect::Send(SearchCommand::Close { search })]
    );
    assert_eq!(run.face().text, "");
}

#[test]
fn people_stand_above_the_messages_and_the_servers_below() {
    let mut run = Run::new();
    run.type_text("mara");
    let mut results = run.results(2);
    results.on_server = 12;
    results.people = vec![
        person("Mara Lindqvist", "mara.lindqvist@example.com"),
        person("", "tamara@example.com"),
    ];
    results.server = ServerSearch::Done {
        asked: Vec::new(),
        cut: Vec::new(),
        failed: Vec::new(),
        left_out: Vec::new(),
    };
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..14, 2);
    let headings: Vec<(usize, &str)> = run
        .rows
        .held()
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.heading.is_empty())
        .map(|(at, item)| (at, item.heading.as_str()))
        .collect();
    assert_eq!(
        headings,
        [(0, "People"), (2, "Messages"), (4, "On the server · 12")]
    );
    let mara = run.rows.get(0).unwrap();
    assert_eq!(mara.shown.sender, "Mara Lindqvist");
    assert_eq!(
        (mara.sender_marks.as_str(), mara.address_marks.as_str()),
        ("0+4", "0+4")
    );
    assert_eq!(mara.action, "Mail from Mara");
    assert_eq!(
        mara.shown.spoken_name,
        "Mara Lindqvist, mara.lindqvist@example.com"
    );
    let unnamed = run.rows.get(1).unwrap();
    assert_eq!(
        (unnamed.shown.sender.as_str(), unnamed.address.as_str()),
        ("tamara@example.com", "")
    );
    assert_eq!(unnamed.shown.spoken_name, "tamara@example.com");
    let there = &run.rows.get(4).unwrap().shown;
    assert_eq!(there.time, "Tue · Archive");
    assert_eq!(there.preview, "On the server");
    assert!(there.unread && there.flagged && there.importance && there.attachments);
    assert!(
        there.spoken_name.contains("Tue in Archive."),
        "{}",
        there.spoken_name
    );
    let face = run.face();
    assert_eq!(face.count_text, "14", "people are not counted");
    assert_eq!(
        face.foot_text,
        "Searched the mail on this computer and on the server."
    );
    assert_eq!(face.server_text, "");
}

#[test]
fn a_row_shows_what_was_found_in_it() {
    let mut run = Run::new();
    run.type_text("budget from:priya");
    let mut summary = run.summary(8);
    summary.subject = Subject::new("Re: \u{1F4B6} Budget");
    let snippet = Snippet {
        text: "within the budget we agreed".to_owned(),
        matches: std::iter::once(11..17).collect(),
        cut_start: true,
        cut_end: true,
    };
    let mut sent = run.summary(9);
    sent.subject = Subject::new("");
    let rows = [
        (summary, FolderRole::Regular, Some(snippet)),
        (sent, FolderRole::SentItems, None),
    ]
    .map(|(message, role, snippet)| {
        ResultRow::Stored(Box::new(FoundMessage {
            message,
            folder: FolderName::new("Projects"),
            role,
            conversation_count: 3,
            snippet,
        }))
    });
    let results = run.results(2);
    run.search(SearchEvent::Results(results));
    run.search(SearchEvent::Rows {
        search: run.id(),
        revision: 0,
        first: 0,
        rows: rows.to_vec(),
    });
    let row = run.rows.get(0).unwrap();
    assert_eq!(row.shown.time, "9 Dec · Projects");
    // Counted as Qt counts: the picture is two.
    assert_eq!(row.subject_marks, "7+6");
    assert_eq!(row.shown.preview, "…within the budget we agreed…");
    assert_eq!(row.preview_marks, "12+6");
    assert_eq!(row.sender_marks, "0+5");
    assert_eq!(row.shown.count, 3);
    assert!(
        row.shown
            .spoken_name
            .contains("9 Dec in Projects. 3 messages.")
    );
    let row = run.rows.get(1).unwrap();
    assert_eq!(row.shown.sender, "To: Alex Morgan");
    assert_eq!(
        (row.sender_marks.as_str(), row.shown.subject.as_str()),
        ("", "(No subject)")
    );
    // Only the words are named, not the filter.
    assert_eq!(run.face().title, "Results for “budget”");
}

#[test]
fn the_match_is_in_sight_in_one_line() {
    let marked = |text: &str| {
        let start = text.find("budget").unwrap();
        part(&Snippet {
            text: text.to_owned(),
            matches: std::iter::once(start..start + 6).collect(),
            cut_start: false,
            cut_end: false,
        })
    };
    assert_eq!(
        marked("The budget is there"),
        ("The budget is there".to_owned(), "4+6".to_owned())
    );
    assert_eq!(
        marked("Please read it before Thursday. I would like to settle the budget"),
        ("…like to settle the budget".to_owned(), "20+6".to_owned())
    );
    // One long word, and letters of more than a byte.
    let long = format!("{}budget", "é".repeat(60));
    assert_eq!(
        marked(&long),
        (format!("…{}budget", "é".repeat(25)), "26+6".to_owned())
    );
}

#[test]
fn only_filters_have_no_words_to_name() {
    let mut run = Run::new();
    run.finds("is:unread", 1);
    let face = run.face();
    assert_eq!(face.title, "Results");
    assert_eq!(face.status.unwrap().0, "1 result");
    run.type_text("is:flagged");
    let results = run.results(0);
    run.search(SearchEvent::Results(results));
    assert_eq!(run.face().empty_title, "No results");
}

#[test]
fn nothing_found_says_what_can_be_done() {
    let mut run = Run::new();
    run.type_text("bugdet");
    let mut results = run.results(0);
    run.search(SearchEvent::Results(results.clone()));
    let face = run.face();
    assert_eq!((face.active, face.state), (true, "empty"));
    assert_eq!(face.empty_title, "No results for “bugdet”");
    assert_eq!(
        face.empty_note,
        "Check the spelling, try fewer words, or look further back."
    );
    assert_eq!(face.count_text, "");
    assert_eq!(face.server_text, "Search on the server");
    assert!(
        run.effects()
            .contains(&Effect::Announce("No results for “bugdet”".to_owned()))
    );
    // The page has no foot: what is so about the server is its note.
    for (server, note, offer) in [
        (
            ServerSearch::Offline,
            "You're offline, so only the mail on this computer was searched.",
            "",
        ),
        (
            ServerSearch::Searching {
                accounts: vec![run.work.id],
            },
            "Searching Microsoft…",
            "",
        ),
        (
            ServerSearch::Done {
                asked: Vec::new(),
                cut: Vec::new(),
                failed: vec![(run.work.id, problem(ProblemReason::NoAnswer))],
                left_out: Vec::new(),
            },
            "Couldn't search the server of Work.",
            "Try again",
        ),
        (
            ServerSearch::Unavailable,
            "Check the spelling, try fewer words, or look further back.",
            "",
        ),
    ] {
        results.server = server;
        run.search(SearchEvent::Results(results.clone()));
        let face = run.face();
        assert_eq!(
            (face.empty_note.as_str(), face.server_text.as_str()),
            (note, offer)
        );
    }
    results.waiting = 3200;
    run.search(SearchEvent::Results(results));
    assert!(
        run.face()
            .empty_note
            .ends_with("3,200 messages are still being made ready for searching.")
    );
}

fn searching(accounts: Vec<AccountId>) -> ServerSearch {
    ServerSearch::Searching { accounts }
}

fn done(asked: Vec<AccountId>) -> ServerSearch {
    ServerSearch::Done {
        asked,
        cut: Vec::new(),
        failed: Vec::new(),
        left_out: Vec::new(),
    }
}

fn gave_a_part(cut: Vec<AccountId>) -> ServerSearch {
    ServerSearch::Done {
        asked: cut.clone(),
        cut,
        failed: Vec::new(),
        left_out: Vec::new(),
    }
}

#[test]
fn the_foot_tells_how_the_servers_search_went() {
    let mut run = Run::new();
    run.finds("budget", 1);
    run.with(|view, _| view.search_server());
    let search = run.id();
    assert_eq!(
        run.effects(),
        [Effect::Send(SearchCommand::SearchServer { search })]
    );
    let (work, home) = (run.work.id, run.home.id);
    let failed = |who: Vec<AccountId>, reason| ServerSearch::Done {
        asked: Vec::new(),
        cut: Vec::new(),
        failed: who.into_iter().map(|id| (id, problem(reason))).collect(),
        left_out: Vec::new(),
    };
    for (server, foot) in [
        (searching(vec![work, home]), "Searching Microsoft…"),
        (
            failed(vec![work, home], ProblemReason::Busy),
            "Couldn't search the servers of Work and Personal.",
        ),
        (
            failed(vec![work], ProblemReason::SignInAgain),
            "Work needs you to sign in again before its server is searched.",
        ),
        (
            failed(vec![work, home], ProblemReason::SignInAgain),
            "Work and Personal need you to sign in again before their servers are searched.",
        ),
        (
            failed(vec![AccountId::random()], ProblemReason::Busy),
            "Couldn't search on the server.",
        ),
        (
            done(vec![work]),
            "Searched the mail on this computer and on the server.",
        ),
        (
            done(vec![work, home]),
            "Searched the mail on this computer and on the servers.",
        ),
        (
            gave_a_part(vec![work]),
            "Work gave only a part of what it found. Another word or a filter narrows it down.",
        ),
        (
            gave_a_part(vec![work, home]),
            "Work and Personal gave only a part of what they found. Another word or a filter narrows it down.",
        ),
    ] {
        let results = SearchResults {
            server,
            ..run.results(1)
        };
        run.search(SearchEvent::Results(results));
        assert_eq!(run.face().foot_text, foot);
    }
    let results = SearchResults {
        back_to: None,
        ..run.results(1)
    };
    run.search(SearchEvent::Results(results));
    assert_eq!(run.face().foot_text, "Searched the mail on this computer.");
}

/// Of an account whose server does not know a filter it is said that only what is here was searched, and nothing is offered: asking
/// again changes nothing.
#[test]
fn an_account_that_was_not_asked_is_named() {
    let mut run = Run::new();
    run.finds("is:unread", 1);
    let done = |failed: Vec<(AccountId, Problem)>, left_out| ServerSearch::Done {
        asked: Vec::new(),
        cut: Vec::new(),
        failed,
        left_out,
    };
    let (work, home) = (run.work.id, run.home.id);
    let signed_out = || (home, problem(ProblemReason::SignInAgain));
    for (server, foot, button) in [
        (
            done(Vec::new(), vec![work]),
            "The server of Work can't search for this. Only its mail on this computer was searched.",
            "",
        ),
        (
            done(vec![signed_out()], vec![work]),
            "Personal needs you to sign in again before its server is searched. The server of Work can't search for \
             this. Only its mail on this computer was searched.",
            "Try again",
        ),
    ] {
        let results = SearchResults {
            server,
            ..run.results(1)
        };
        run.search(SearchEvent::Results(results));
        let face = run.face();
        assert_eq!(
            (face.foot_text.as_str(), face.server_text.as_str()),
            (foot, button)
        );
    }
    // With nothing found it is said in the place of the advice.
    let results = SearchResults {
        server: done(Vec::new(), vec![work]),
        revision: 1,
        ..run.results(0)
    };
    run.search(SearchEvent::Results(results));
    assert_eq!(
        run.face().empty_note,
        "The server of Work can't search for this. Only its mail on this computer was searched."
    );
}

/// Each thing that is so has its sentence, in one order, with the names of its accounts.
#[test]
fn everything_that_is_so_is_said_at_once() {
    let mut run = Run::new();
    let accounts: Vec<AccountSummary> = [
        (AccountKind::WorkOrSchool, "a@example.org"),
        (AccountKind::Personal, "b@example.org"),
        (AccountKind::Gmail, "c@example.org"),
        (AccountKind::Gmail, "d@example.org"),
    ]
    .map(|(kind, address)| account(kind, address))
    .to_vec();
    let ids: Vec<AccountId> = accounts.iter().map(|account| account.id).collect();
    run.tell(&Event::Accounts(accounts));
    run.finds("budget", 0);
    let sentences = |run: &mut Run, server: ServerSearch| {
        let results = SearchResults {
            server,
            ..run.results(0)
        };
        run.search(SearchEvent::Results(results));
        let face = run.face();
        (face.empty_note, face.server_text)
    };
    let all = ServerSearch::Done {
        asked: ids[..3].to_vec(),
        cut: vec![ids[0]],
        failed: vec![
            (ids[2], problem(ProblemReason::SignInAgain)),
            (ids[1], problem(ProblemReason::Busy)),
        ],
        left_out: vec![ids[3]],
    };
    assert_eq!(
        sentences(&mut run, all),
        (
            "Couldn't search the server of b@example.org. c@example.org needs you to sign in again before its server is \
             searched. The server of d@example.org can't search for this. Only its mail on this computer was searched. \
             Work gave only a part of what it found. Another word or a filter narrows it down."
                .to_owned(),
            "Try again".to_owned()
        )
    );
    // From three on their number is said.
    for (server, says) in [
        (searching(ids[..3].to_vec()), "Searching 3 accounts…"),
        (searching(ids[..1].to_vec()), "Searching Microsoft…"),
        (searching(ids[2..].to_vec()), "Searching Google…"),
        (
            searching(vec![ids[0], ids[2]]),
            "Searching Work and c@example.org…",
        ),
        (
            gave_a_part(ids[..3].to_vec()),
            "3 accounts gave only a part of what they found. Another word or a filter narrows it down.",
        ),
        (
            done(ids.clone()),
            "Check the spelling, try fewer words, or look further back.",
        ),
    ] {
        assert_eq!(sentences(&mut run, server).0, says);
    }
}

#[test]
fn what_the_server_has_comes_after_what_is_shown() {
    let mut run = Run::new();
    run.finds("budget", 3);
    run.with(|view, _| view.select(1));
    let mut results = run.results(3);
    results.server = searching(vec![run.work.id]);
    run.search(SearchEvent::Results(results.clone()));
    run.effects();
    results.server = ServerSearch::Done {
        asked: Vec::new(),
        cut: Vec::new(),
        failed: Vec::new(),
        left_out: Vec::new(),
    };
    results.on_server = 2;
    results.revision = 1;
    run.search(SearchEvent::Results(results));
    assert_eq!(run.rows.len(), 3, "until their rows are there");
    let search = run.id();
    let rows: Vec<ResultRow> = (0..5)
        .map(|id| {
            if id < 3 {
                run.found(id)
            } else {
                run.on_server(id)
            }
        })
        .collect();
    run.with(|view, calendar| {
        view.apply(
            &Event::Search(SearchEvent::Rows {
                search,
                revision: 1,
                first: 0,
                rows,
            }),
            calendar,
        );
    });
    assert_eq!(run.rows.len(), 5);
    assert_eq!(run.view.current(), Some(1), "the chosen one stays");
    assert_eq!(
        run.effects(),
        [Effect::Announce("5 results for “budget”".to_owned())]
    );
}

#[test]
fn a_long_list_is_read_where_it_is_looked_at() {
    let mut run = Run::new();
    run.finds("budget", 5000);
    assert_eq!(
        (run.rows.len(), run.rows.held().len()),
        (5000, FIRST as usize)
    );
    run.with(|view, _| view.show_rows(0, 12));
    assert!(run.effects().is_empty(), "they are there");
    // Near the end of what is held.
    run.with(|view, _| view.show_rows(55, 67));
    let search = run.id();
    let ask = |first, count| {
        Effect::Send(SearchCommand::RequestRows {
            search,
            first,
            count,
        })
    };
    assert_eq!(run.effects(), [ask(0, 128)]);
    run.with(|view, _| view.show_rows(56, 68));
    assert!(run.effects().is_empty(), "they are asked for already");
    run.rows(0, 0..128, u32::MAX);
    assert_eq!((run.rows.before(), run.rows.held().len()), (0, 128));
    // On, overlapping what is held.
    run.with(|view, _| view.show_rows(110, 122));
    assert_eq!(run.effects(), [ask(50, 133)]);
    run.rows(0, 50..183, u32::MAX);
    assert_eq!((run.rows.before(), run.rows.held().len()), (50, 133));
    assert_eq!(run.rows.get(50).unwrap().shown.subject, "Budget 50");
    assert_eq!(run.rows.get(182).unwrap().shown.subject, "Budget 182");
    // Far away, as with End.
    run.with(|view, _| view.show_rows(4988, 4999));
    assert_eq!(run.effects(), [ask(4928, 132)]);
    run.rows(0, 4928..5000, u32::MAX);
    assert_eq!((run.rows.len(), run.rows.before()), (5000, 4928));
    // And back up a little.
    run.with(|view, _| view.show_rows(4930, 4942));
    run.effects();
    run.rows(0, 4870..5000, u32::MAX);
    assert_eq!((run.rows.before(), run.rows.held().len()), (4870, 130));
    assert_eq!(run.rows.get(4870).unwrap().shown.subject, "Budget 4870");
    // More than the core reads at once is asked for in parts.
    run.with(|view, _| view.show_rows(1000, 1400));
    assert_eq!(run.effects(), [ask(940, MAX_ROWS)]);
}

#[test]
fn people_are_counted_when_rows_are_read() {
    let mut run = Run::new();
    run.type_text("mara");
    let mut results = run.results(500);
    results.people = vec![person("Mara Lindqvist", "mara@example.com")];
    run.search(SearchEvent::Results(results.clone()));
    run.rows(0, 0..80, u32::MAX);
    assert_eq!((run.rows.len(), run.rows.held().len()), (501, 81));
    run.rows(0, 40..160, u32::MAX);
    assert_eq!((run.rows.before(), run.rows.held().len()), (41, 120));
    assert_eq!(run.rows.get(41).unwrap().shown.subject, "Budget 40");
    run.rows(0, 0..100, u32::MAX);
    assert_eq!((run.rows.before(), run.rows.held().len()), (0, 101));
    assert!(run.rows.get(0).unwrap().person());
    // Somebody else is found; the messages are the same.
    results
        .people
        .insert(0, person("Tamara Okafor", "tamara@example.com"));
    run.search(SearchEvent::Results(results));
    assert_eq!(run.rows.len(), 502);
    assert_eq!(
        run.texts()[..3],
        ["Tamara Okafor", "Mara Lindqvist", "Budget 0"]
    );
}

#[test]
fn fewer_results_than_are_looked_at_are_asked_for_again() {
    let mut run = Run::new();
    run.finds("budget", 500);
    run.with(|view, _| view.show_rows(400, 412));
    run.rows(0, 340..473, u32::MAX);
    run.effects();
    let mut results = run.results(100);
    results.revision = 1;
    run.search(SearchEvent::Results(results));
    run.rows(1, 340..340, u32::MAX);
    let search = run.id();
    assert_eq!(
        run.effects(),
        [Effect::Send(SearchCommand::RequestRows {
            search,
            first: 20,
            count: FIRST
        })]
    );
    run.rows(1, 20..100, u32::MAX);
    assert_eq!((run.rows.len(), run.rows.before()), (100, 20));
}

#[test]
fn a_draft_of_this_computer_is_written_on_and_not_read() {
    let mut run = Run::new();
    run.finds("budget", 3);
    let draft = DraftId::from_raw(4).expect("an id");
    let mut row = run.found(1);
    if let ResultRow::Stored(found) = &mut row {
        found.message.draft = true;
        found.message.server_id = my_mail_model::ServerId::of_draft(draft);
    }
    let rows = vec![run.found(0), row, run.found(2)];
    run.search(SearchEvent::Rows {
        search: run.id(),
        revision: 0,
        first: 0,
        rows,
    });
    assert!(
        run.view
            .rows
            .rows()
            .get(1)
            .is_some_and(|row| row.shown.here)
    );
    assert_eq!(run.view.draft_here_at(1), Some(draft));
    assert_eq!(run.view.draft_here_at(0), None);
    run.effects();
    run.with(|view, _| view.select(1));
    let draft_id = run.summary(1).id;
    let [Effect::Read(nothing), Effect::Act(acted, known)] = &run.effects()[..] else {
        panic!("what was read before goes, and nothing is asked for");
    };
    assert_eq!((nothing, *acted), (&Selection::default(), draft_id));
    assert_eq!((known.messages, &known.drafts_here[..]), (0, &[draft][..]));
    // It is not fetched ahead of its turn either.
    run.with(|view, _| view.select(0));
    run.effects();
    let (result, message) = (run.found(0).key(), run.summary(0).id);
    run.search(SearchEvent::Opened {
        search: run.id(),
        result,
        message,
    });
    let [Effect::Read(read)] = &run.effects()[..] else {
        panic!("it is read");
    };
    assert_eq!(read.ahead, [run.summary(2).id]);
}

/// Results of which the second is a draft that only this computer has.
fn with_a_draft(run: &mut Run, revision: u64, is_here: bool) {
    let draft = DraftId::from_raw(4).expect("an id");
    let mut row = run.found(1);
    if let ResultRow::Stored(found) = &mut row {
        found.message.draft = true;
        if is_here {
            found.message.server_id = my_mail_model::ServerId::of_draft(draft);
        }
    }
    let mut results = run.results(3);
    results.revision = revision;
    run.search(SearchEvent::Results(results));
    let rows = vec![run.found(0), row, run.found(2)];
    run.search(SearchEvent::Rows {
        search: run.id(),
        revision,
        first: 0,
        rows,
    });
}

fn acts_on(effects: &[Effect]) -> Vec<MessageId> {
    let acted = effects.iter().filter_map(|effect| match effect {
        Effect::Act(message, _) => Some(*message),
        _ => None,
    });
    acted.collect()
}

fn reads_nothing(effects: &[Effect]) -> bool {
    effects.contains(&Effect::Read(Selection::default()))
}

#[test]
fn a_chosen_draft_of_this_computer_is_followed() {
    let mut run = Run::new();
    run.type_text("budget");
    with_a_draft(&mut run, 0, true);
    run.effects();
    run.with(|view, _| view.select(1));
    run.effects();
    let id = run.summary(1).id;
    // Chosen again: it may be back after an undo.
    run.with(|view, _| view.select(1));
    assert_eq!(acts_on(&run.effects()), [id]);
    // The results are told again: it is asked about again, and stays chosen.
    with_a_draft(&mut run, 1, true);
    assert_eq!(acts_on(&run.effects()), [id]);
    assert_eq!(run.view.current(), Some(1));
    // The server has it now: it is read, where it is.
    with_a_draft(&mut run, 2, false);
    let effects = run.effects();
    assert_eq!(run.view.current(), Some(1));
    assert_eq!(
        sent(&effects),
        [&SearchCommand::Open {
            search: run.id(),
            result: ResultKey::Stored(id),
        }]
    );
}

#[test]
fn commands_are_not_about_a_draft_that_is_not_chosen_any_more() {
    // Thrown away: its row goes.
    let mut run = Run::new();
    run.type_text("budget");
    with_a_draft(&mut run, 0, true);
    run.with(|view, _| view.select(1));
    run.effects();
    let mut results = run.results(2);
    results.revision = 1;
    run.search(SearchEvent::Results(results));
    let rows = vec![run.found(0), run.found(2)];
    run.search(SearchEvent::Rows {
        search: run.id(),
        revision: 1,
        first: 0,
        rows,
    });
    let effects = run.effects();
    assert_eq!(run.view.current(), None);
    assert!(reads_nothing(&effects) && acts_on(&effects).is_empty());
    // Another search.
    let mut run = Run::new();
    run.type_text("budget");
    with_a_draft(&mut run, 0, true);
    run.with(|view, _| view.select(1));
    run.effects();
    run.finds_loudly("budgets", 2);
    assert!(reads_nothing(&run.effects()));
    // Somebody is chosen.
    let mut run = Run::new();
    run.type_text("budget");
    let mut results = run.results(2);
    results.people = vec![person("Mara Lindqvist", "mara@example.com")];
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..2, u32::MAX);
    run.with(|view, _| view.select(1));
    run.effects();
    run.with(|view, _| view.select(0));
    assert!(
        reads_nothing(&run.effects()),
        "the message before was not read yet"
    );
}

#[test]
fn the_menu_waits_for_what_it_is_about() {
    let menu = |run: &mut Run| run.effects().contains(&Effect::Menu(1));
    let mut run = Run::new();
    run.type_text("budget");
    with_a_draft(&mut run, 0, true);
    run.effects();
    // Of a draft and of a stored message it comes at once, after what commands are about.
    run.with(|view, _| view.open_menu(1));
    assert_eq!(run.effects().last(), Some(&Effect::Menu(1)));
    run.with(|view, _| view.open_menu(0));
    assert_eq!(run.effects().last(), Some(&Effect::Menu(0)));
    // A row that is not there has none.
    run.with(|view, _| view.open_menu(9));
    assert_eq!(run.effects(), [] as [Effect; 0]);

    // Of a message that only the server has, when it was fetched.
    let mut run = Run::new();
    run.type_text("budget");
    let mut results = run.results(1);
    results.on_server = 2;
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..3, 1);
    run.effects();
    run.with(|view, _| view.open_menu(1));
    assert!(!menu(&mut run));
    let opened = |run: &mut Run, id: u32| {
        let (result, message) = (run.on_server(id).key(), run.summary(id).id);
        run.search(SearchEvent::Opened {
            search: run.id(),
            result,
            message,
        });
    };
    opened(&mut run, 1);
    assert!(menu(&mut run));
    run.with(|view, _| view.open_menu(1));
    assert!(menu(&mut run), "it is there now");
    // Another row was chosen meanwhile, or it could not be fetched: no menu comes.
    run.with(|view, _| view.open_menu(2));
    run.with(|view, _| view.select(1));
    opened(&mut run, 1);
    assert!(!run.effects().iter().any(|e| matches!(e, Effect::Menu(_))));
    run.with(|view, _| view.open_menu(2));
    let result = run.on_server(2).key();
    run.search(SearchEvent::OpenFailed {
        search: run.id(),
        result,
        problem: problem(ProblemReason::Offline),
    });
    opened(&mut run, 2);
    assert!(!run.effects().iter().any(|e| matches!(e, Effect::Menu(_))));
}

#[test]
fn a_chosen_message_is_read_and_a_person_is_not() {
    let mut run = Run::new();
    run.type_text("mara");
    let mut results = run.results(6);
    results.people = vec![person("Mara Lindqvist", "mara@example.com")];
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..6, u32::MAX);
    run.effects();
    run.with(|view, _| view.select(0));
    assert_eq!(run.view.current(), Some(0));
    assert_eq!(run.effects(), [] as [Effect; 0]);
    run.with(|view, _| view.select(1));
    let result = run.found(0).key();
    let search = run.id();
    let open = SearchCommand::Open {
        search,
        result: result.clone(),
    };
    // Commands are about it before the core has answered, by what its row says.
    let effects = run.effects();
    let [Effect::Act(acted, known), Effect::Send(asked)] = &effects[..] else {
        panic!("it is acted on, then opened");
    };
    assert_eq!((*acted, asked), (run.summary(0).id, &open));
    assert_eq!((known.messages, known.folder), (1, Some(folder_id(1))));
    run.with(|view, _| view.select(1));
    assert!(run.effects().is_empty(), "once");
    let ids: Vec<MessageId> = (0..6).map(|id| run.summary(id).id).collect();
    run.search(SearchEvent::Opened {
        search,
        result,
        message: ids[0],
    });
    let read = Selection {
        target: Some(ReadingTarget::Message(ids[0])),
        ahead: ids[1..=MAX_AHEAD].to_vec(),
        fetching: None,
    };
    assert_eq!(run.effects(), [Effect::Read(read)]);
    // The answer about one that is not chosen any more says nothing.
    run.with(|view, _| view.select(3));
    run.effects();
    run.search(SearchEvent::Opened {
        search,
        result: run.found(0).key(),
        message: ids[0],
    });
    assert_eq!(run.effects(), [] as [Effect; 0]);
    run.with(|view, _| view.select(99));
    assert_eq!(run.view.current(), Some(3));
}

#[test]
fn going_down_before_the_answer_goes_to_its_first_result() {
    let mut run = Run::new();
    run.finds("budge", 5);
    run.type_text("budget");
    run.with(|view, _| view.select(0));
    run.with(|view, _| view.select(1));
    run.effects();
    let results = run.results(3);
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..3, u32::MAX);
    assert_eq!(run.view.current(), Some(0));
    let (search, result) = (run.id(), run.found(0).key());
    assert!(
        run.effects()
            .contains(&Effect::Send(SearchCommand::Open { search, result }))
    );
    // Only then: the next search starts without one.
    run.finds("offer", 3);
    assert_eq!(run.view.current(), None);
    run.type_text("nothing");
    run.with(|view, _| view.select(0));
    let results = run.results(0);
    run.search(SearchEvent::Results(results));
    assert_eq!(run.view.current(), None);
}

#[test]
fn a_row_that_is_not_there_yet_opens_when_it_is() {
    let mut run = Run::new();
    run.finds("budget", 500);
    run.with(|view, _| view.select(499));
    assert_eq!(run.view.current(), Some(499));
    assert_eq!(run.effects(), [] as [Effect; 0]);
    run.rows(0, 420..500, u32::MAX);
    let search = run.id();
    let result = run.found(499).key();
    let effects = run.effects();
    assert_eq!(sent(&effects), [&SearchCommand::Open { search, result }]);
    assert_eq!(acts_on(&effects), [run.summary(499).id]);
}

#[test]
fn a_message_of_the_server_is_fetched_and_keeps_its_place() {
    let mut run = Run::new();
    run.type_text("budget");
    let mut results = run.results(1);
    results.on_server = 2;
    run.search(SearchEvent::Results(results.clone()));
    run.rows(0, 0..3, 1);
    run.effects();
    run.with(|view, _| view.select(2));
    let search = run.id();
    let result = run.on_server(2).key();
    let effects = run.effects();
    let open = SearchCommand::Open {
        search,
        result: result.clone(),
    };
    let [Effect::Read(selection), Effect::Send(asked)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(*asked, open);
    // What was read before is not taken for this one: its own header is shown, and that its text comes.
    let fetching = selection.fetching.as_ref().unwrap();
    assert_eq!(selection.target, None);
    assert_eq!(fetching.message.message.subject, run.summary(2).subject);
    assert_eq!(fetching.body, BodyState::Loading);
    let message = run.summary(2).id;
    run.search(SearchEvent::Opened {
        search,
        result,
        message,
    });
    assert_eq!(run.effects().len(), 1);
    // It is stored now, and found here: another row, elsewhere, but the chosen one.
    results.here = 2;
    results.on_server = 1;
    results.revision = 1;
    run.search(SearchEvent::Results(results));
    let rows = vec![run.found(0), run.found(2), run.on_server(1)];
    run.search(SearchEvent::Rows {
        search,
        revision: 1,
        first: 0,
        rows,
    });
    assert_eq!(run.view.current(), Some(1));
}

/// A search that found one message, on the server only, which is chosen.
fn one_on_the_server(run: &mut Run) -> ResultKey {
    run.type_text("budget");
    let mut results = run.results(0);
    results.on_server = 1;
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..1, 0);
    run.effects();
    run.with(|view, _| view.open(0));
    run.on_server(0).key()
}

fn not_opened(run: &mut Run, result: &ResultKey, reason: ProblemReason) {
    let failed = SearchEvent::OpenFailed {
        search: run.id(),
        result: result.clone(),
        problem: problem(reason),
    };
    run.search(failed);
}

/// What stands in place of the text of the message that is fetched, if one is.
fn fetching(run: &mut Run) -> Option<BodyState> {
    let selection = asked_to_read(run)?;
    assert_eq!(selection.target, None);
    let fetching = selection.fetching?;
    assert_eq!(fetching.message.message.subject, run.summary(0).subject);
    Some(fetching.body)
}

const REASONS: [(ProblemReason, &str); 5] = [
    (
        ProblemReason::Offline,
        "You're offline, and this message is only on the server.",
    ),
    (
        ProblemReason::NotFound,
        "This message isn't there any more.",
    ),
    (
        ProblemReason::SignInAgain,
        "Work needs you to sign in again.",
    ),
    (
        ProblemReason::NoAnswer,
        "Couldn't get this message: Microsoft didn't answer.",
    ),
    (ProblemReason::Storage, "Couldn't open this message."),
];

#[test]
fn what_cannot_be_opened_says_why() {
    let chosen = Room::new(false);
    for (reason, words) in REASONS {
        let mut run = Run::new();
        // It is only chosen: no message is read anywhere that could say it.
        run.view.set_room(chosen.clone());
        let result = one_on_the_server(&mut run);
        run.effects();
        not_opened(&mut run, &result, reason);
        let effects = run.effects();
        let [Effect::Read(_), Effect::Tell(notice)] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        assert_eq!((notice.text.as_str(), notice.error), (words, true));
    }
}

#[test]
fn the_server_that_did_not_answer_is_the_accounts_own() {
    for (kind, name) in [
        (AccountKind::Gmail, "Google"),
        (AccountKind::MailServer, "the server"),
    ] {
        let mut run = Run::new();
        run.view.set_room(Room::new(false));
        let result = one_on_the_server(&mut run);
        let accounts = [&run.work, &run.home].map(|one| AccountSummary {
            kind,
            ..one.clone()
        });
        run.tell(&Event::Accounts(accounts.to_vec()));
        run.effects();
        not_opened(&mut run, &result, ProblemReason::NoAnswer);
        let effects = run.effects();
        let notice = effects.iter().find_map(|effect| match effect {
            Effect::Tell(notice) => Some(notice.text.as_str()),
            _ => None,
        });
        let words = format!("Couldn't get this message: {name} didn't answer.");
        assert_eq!(notice, Some(words.as_str()));
    }
}

#[test]
fn a_message_that_cannot_be_fetched_says_why_in_its_place() {
    let mut opened = Room::new(false);
    opened.set_results(true);
    opened.open();
    for room in [Room::new(true), opened] {
        for (reason, _) in REASONS {
            let mut run = Run::new();
            run.view.set_room(room.clone());
            let result = one_on_the_server(&mut run);
            assert_eq!(fetching(&mut run), Some(BodyState::Loading));
            not_opened(&mut run, &result, reason);
            let effects = run.effects();
            let [Effect::Read(selection)] = effects.as_slice() else {
                panic!("nothing but the page says it: {effects:?}");
            };
            let body = &selection.fetching.as_ref().unwrap().body;
            assert_eq!(
                *body,
                match reason {
                    ProblemReason::Offline => BodyState::Offline,
                    ProblemReason::NotFound => BodyState::Gone,
                    _ => BodyState::Error(problem(reason)),
                }
            );

            // "Try again", or the row once more: it loads again, and is asked for once.
            for again in [SearchView::fetch_again, |view: &mut SearchView| {
                view.open(0);
            }] {
                run.with(|view, _| again(view));
                let effects = run.effects();
                let search = run.id();
                let open = SearchCommand::Open {
                    search,
                    result: result.clone(),
                };
                assert_eq!(sent(&effects), [&open]);
                run.with(|view, _| again(view));
                assert_eq!(run.effects(), [] as [Effect; 0], "it is on its way");
                not_opened(&mut run, &result, reason);
                run.effects();
            }

            // It is there now.
            run.with(|view, _| view.fetch_again());
            run.effects();
            let message = run.summary(0).id;
            run.search(SearchEvent::Opened {
                search: run.id(),
                result: result.clone(),
                message,
            });
            let read = asked_to_read(&mut run).unwrap();
            assert_eq!(
                (read.target, read.fetching),
                (Some(ReadingTarget::Message(message)), None)
            );
            run.with(|view, _| view.fetch_again());
            assert_eq!(run.effects(), [] as [Effect; 0]);
        }
    }
}

#[test]
fn a_message_that_waits_for_a_connection_is_fetched_when_there_is_one() {
    let mut run = Run::new();
    let result = one_on_the_server(&mut run);
    not_opened(&mut run, &result, ProblemReason::Offline);
    run.effects();
    let sync = |run: &mut Run, account: AccountSummary, activity: Activity| {
        let status = activity_of(activity);
        run.tell(&sync_of(&account, status));
        sent(&run.effects()).len()
    };
    let (work, home) = (run.work.clone(), run.home.clone());
    assert_eq!(
        sync(&mut run, work.clone(), Activity::Offline { retry_at: None }),
        0
    );
    assert_eq!(
        sync(&mut run, home, Activity::UpToDate),
        0,
        "another account"
    );
    assert_eq!(sync(&mut run, work.clone(), Activity::UpToDate), 1);
    assert_eq!(
        sync(&mut run, work.clone(), Activity::UpToDate),
        0,
        "it is on its way"
    );
    // Another reason doesn't go away with that.
    not_opened(&mut run, &result, ProblemReason::NoAnswer);
    run.effects();
    assert_eq!(sync(&mut run, work.clone(), Activity::UpToDate), 0);
}

#[test]
fn what_could_not_be_fetched_leaves_with_its_results() {
    let mut opened = Room::new(false);
    opened.set_results(true);
    opened.open();
    for room in [Room::new(true), opened] {
        let mut run = Run::new();
        run.view.set_room(room);
        let result = one_on_the_server(&mut run);
        not_opened(&mut run, &result, ProblemReason::Offline);
        run.effects();
        run.finds("offer", 2);
        run.type_text("offers");
        let results = run.results(2);
        run.search(SearchEvent::Results(results));
        run.rows(0, 0..2, u32::MAX);
        assert!(run.view.fetching.is_none());
        run.with(|view, _| view.fetch_again());
        assert!(
            sent(&run.effects())
                .iter()
                .all(|command| !matches!(command, SearchCommand::Open { .. }))
        );
    }
}

/// Without the reading pane, or beside it: a message is opened while the results of the next search are still on
/// their way.
fn opened_too_early(room: &Room, row: usize) -> Run {
    let mut run = Run::new();
    run.view.set_room(room.clone());
    run.finds("budge", 5);
    run.type_text("budget");
    run.with(|view, _| view.open(row));
    let mut opened = room.clone();
    opened.open();
    run.view.set_room(opened);
    let (search, id) = (run.id(), u32::try_from(row).unwrap());
    let (result, message) = (run.found(id).key(), run.summary(id).id);
    run.search(SearchEvent::Opened {
        search,
        result,
        message,
    });
    run.effects();
    run
}

#[test]
fn late_results_leave_what_was_opened_meanwhile_open() {
    let mut hidden = Room::new(false);
    hidden.set_results(true);
    for (row, at) in [(0, Some(0)), (3, Some(3)), (4, None)] {
        // Four of the five are found again.
        let mut run = opened_too_early(&hidden, row);
        let results = run.results(4);
        run.search(SearchEvent::Results(results));
        run.rows(0, 0..4, u32::MAX);
        assert_eq!(asked_to_read(&mut run), None, "it isn't closed");
        assert_eq!(run.view.current(), at, "row {row}");
    }

    // The first row stood for the first result, whichever that is now.
    let mut run = opened_too_early(&hidden, 0);
    let mut results = run.results(2);
    results.people = vec![person("Mara Lindqvist", "mara@example.com")];
    run.search(SearchEvent::Results(results));
    let rows = vec![run.found(7), run.found(8)];
    let search = run.id();
    run.search(SearchEvent::Rows {
        search,
        revision: 0,
        first: 0,
        rows,
    });
    assert_eq!(run.view.current(), Some(1), "a message, not somebody");
    let (search, result) = (run.id(), run.found(7).key());
    let effects = run.effects();
    assert_eq!(sent(&effects), [&SearchCommand::Open { search, result }]);
    assert!(!effects.contains(&Effect::Read(Selection::default())));

    // There is none, or the search failed: there is nothing to go to.
    let mut run = opened_too_early(&hidden, 0);
    let results = run.results(0);
    run.search(SearchEvent::Results(results));
    assert_eq!(asked_to_read(&mut run), Some(Selection::default()));
    let mut run = opened_too_early(&hidden, 2);
    let search = run.id();
    run.search(SearchEvent::Failed {
        search,
        problem: problem(ProblemReason::Storage),
    });
    assert_eq!(asked_to_read(&mut run), None);
    // Back to the list, and then another search: that has the place again.
    run.view.set_room(hidden.clone());
    run.finds("offer", 2);
    assert_eq!(run.view.current(), None);
}

#[test]
fn the_keys_go_from_result_to_result() {
    let mut run = Run::new();
    run.with(|view, _| view.step(1));
    assert!(run.effects().is_empty(), "there is nothing");
    run.finds("budget", 3);
    for (step, row) in [(1, 0), (1, 1), (1, 2), (1, 2), (-1, 1)] {
        run.with(|view, _| view.step(step));
        assert_eq!(run.view.current(), Some(row));
        assert!(run.effects().contains(&Effect::Reveal(Some(row))));
    }
}

#[test]
fn a_deleted_message_is_not_chosen_any_more() {
    let mut run = Run::new();
    run.finds("budget", 4);
    run.with(|view, _| view.select(2));
    let mut results = run.results(3);
    results.revision = 1;
    run.search(SearchEvent::Results(results));
    let rows = [0, 1, 3].map(|id| run.found(id)).to_vec();
    run.search(SearchEvent::Rows {
        search: run.id(),
        revision: 1,
        first: 0,
        rows,
    });
    assert_eq!(run.texts(), ["Budget 0", "Budget 1", "Budget 3"]);
    assert_eq!(run.view.current(), None);
}

#[test]
fn filters_are_read_from_the_text_and_written_into_it() {
    let mut run = Run::new();
    assert_eq!(
        filter_ids(),
        ["from", "date", "folder", "unread", "flagged", "files"]
    );
    assert_eq!(
        run.face().filter_texts,
        ["From", "Date", "Folder", "Unread", "Flagged", "Has files"]
    );
    run.finds("budget", 2);
    run.with(|view, calendar| view.set_filter("unread", calendar));
    assert_eq!(run.face().text, "budget is:unread");
    assert_eq!(run.face().filters_set, ["unread"]);
    run.with(|view, calendar| view.set_filter("files", calendar));
    run.with(|view, calendar| view.set_filter("flagged", calendar));
    assert_eq!(run.face().filters_set, ["unread", "flagged", "files"]);
    run.with(|view, calendar| view.clear_filter("unread", calendar));
    assert_eq!(run.face().filters_set, ["flagged", "files"]);
    // These have choices, and this is no filter.
    let text = run.face().text;
    for id in ["from", "date", "nothing"] {
        run.with(|view, calendar| view.set_filter(id, calendar));
    }
    run.with(|view, calendar| view.clear_filter("nothing", calendar));
    assert_eq!(run.face().text, text);
    // Typed, they are set just as well, in words.
    for (typed, id, shown) in [
        ("in:projects", "folder", "Projects"),
        ("before:2024", "date", "Before 2024"),
        ("on:today", "date", "Today"),
        ("from:priya@example.com", "from", "From Priya Raman"),
        ("from:nadia", "from", "From nadia"),
    ] {
        run.type_text(typed);
        let face = run.face();
        assert_eq!(face.filters_set, [id]);
        let at = filter_ids().iter().position(|other| *other == id).unwrap();
        assert_eq!(face.filter_texts[at], shown);
    }
}

#[test]
fn dates_have_choices_of_their_own() {
    let mut run = Run::new();
    run.finds("budget", 2);
    run.with(|view, _| view.open_filter("date"));
    assert_eq!(
        run.face().choice_texts,
        ["Today", "Last 7 days", "Last 30 days", "This year"]
    );
    assert!(run.effects().is_empty(), "nobody has to be asked");
    run.with(|view, calendar| view.choose("from", 1, calendar));
    run.with(|view, calendar| view.choose("date", 9, calendar));
    assert_eq!(run.face().filters_set, Vec::<&str>::new());
    run.with(|view, calendar| view.choose("date", 2, calendar));
    assert_eq!(
        run.face().choice_texts.len(),
        4,
        "their menu is still closing"
    );
    assert_eq!(run.face().filter_texts[1], "Last 30 days");
    assert_eq!(run.face().dates, None);
    let day = |month, date| Day::new(2026, month, date).unwrap();
    run.with(|view, calendar| view.set_dates(day(12, 3), day(12, 10), calendar));
    let face = run.face();
    assert_eq!(face.filter_texts[1], "3 Dec to 10 Dec");
    assert_eq!(face.dates, Some((day(12, 3), day(12, 10))));
    run.with(|view, calendar| view.set_dates(day(12, 3), day(12, 3), calendar));
    assert_eq!(run.face().filter_texts[1], "3 Dec");
    assert_eq!(run.view.face(&american(NOW)).filter_texts[1], "Dec 3");
    assert!(run.face().text.starts_with("budget "));
}

#[test]
fn people_and_folders_to_choose_from_come_from_the_results() {
    let mut run = Run::new();
    run.finds("budget", 2);
    run.with(|view, _| view.open_filter("from"));
    let search = run.id();
    let of = |of| Effect::Send(SearchCommand::RequestChoices { search, of });
    assert_eq!(run.effects(), [of(ChoicesOf::From)]);
    assert_eq!(run.face().choice_texts, [] as [String; 0]);
    let from = Choices::From(vec![
        person("Nadia Torres", "nadia.torres@example.com"),
        person("", "news@example.org"),
    ]);
    // Another filter was opened meanwhile.
    run.with(|view, _| view.open_filter("folder"));
    assert_eq!(run.effects(), [of(ChoicesOf::Folder)]);
    let choices = |choices| SearchEvent::Choices { search, choices };
    run.search(choices(from.clone()));
    assert_eq!(run.face().choice_texts, [] as [String; 0]);
    let found = |id, account: &AccountSummary, name: &str| FolderOfResults {
        folder: Folder {
            id: folder_id(id),
            account: account.id,
            server_id: format!("folder-{id}").parse().unwrap(),
            parent: None,
            name: FolderName::new(name),
            role: FolderRole::Regular,
            unread: 0,
            total: 1,
            hidden: false,
        },
        messages: 1,
    };
    let folders = Choices::Folder(vec![
        found(1, &run.work, "Inbox"),
        found(2, &run.work, "Projects 1"),
    ]);
    run.search(choices(folders.clone()));
    assert_eq!(run.face().choice_texts, ["Inbox", "Projects 1"]);
    assert_eq!(run.face().choice_notes, ["Work", "Work"]);
    run.with(|view, calendar| view.choose("folder", 1, calendar));
    assert_eq!(run.face().text, "budget in:\"Projects 1\"");
    assert_eq!(run.face().filter_texts[2], "Projects 1");
    // Both accounts have an Inbox: whose it is stands beside it.
    run.with(|view, _| view.open_filter("folder"));
    let search = run.id();
    run.search(SearchEvent::Choices {
        search,
        choices: folders,
    });
    run.with(|view, calendar| view.choose("folder", 0, calendar));
    assert!(run.face().text.contains("alex.morgan@example.com"));
    assert_eq!(run.face().filter_texts[2], "Inbox · Work");

    run.with(|view, _| view.open_filter("from"));
    let search = run.id();
    run.search(SearchEvent::Choices {
        search,
        choices: from,
    });
    assert_eq!(
        run.face().choice_texts,
        ["Nadia Torres", "news@example.org"]
    );
    assert_eq!(run.face().choice_notes, ["nadia.torres@example.com", ""]);
    run.with(|view, calendar| view.choose("from", 0, calendar));
    assert_eq!(run.face().filter_texts[0], "From Nadia Torres");
}

#[test]
fn mail_from_somebody_takes_the_place_of_the_words() {
    let mut run = Run::new();
    run.type_text("mara is:unread");
    let mut results = run.results(1);
    results.people = vec![person("Mara Lindqvist", "mara@example.com")];
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..1, u32::MAX);
    run.with(|view, calendar| view.mail_from(1, calendar));
    assert_eq!(run.face().text, "mara is:unread", "that is a message");
    run.with(|view, calendar| view.mail_from(0, calendar));
    let face = run.face();
    assert_eq!(face.filters_set, ["from", "unread"]);
    assert_eq!(face.filter_texts[0], "From Mara Lindqvist");
    assert!(!face.text.starts_with("mara "));
}

#[test]
fn a_name_is_found_however_its_address_is_written() {
    let mut run = Run::new();
    run.type_text("mara");
    let mut results = run.results(1);
    results.people = vec![person("Mara Lindqvist", "mara@m\u{fc}nchen.example")];
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..1, u32::MAX);
    run.with(|view, calendar| view.mail_from(0, calendar));
    assert_eq!(run.face().filter_texts[0], "From Mara Lindqvist");
    run.type_text("from:Mara@xn--mnchen-3ya.example");
    assert_eq!(run.face().filter_texts[0], "From Mara Lindqvist");
    run.type_text("from:mara@munchen.example");
    assert_eq!(run.face().filter_texts[0], "From mara@munchen.example");
}

#[test]
fn the_best_match_first_is_another_search() {
    let mut run = Run::new();
    run.with(|view, calendar| view.set_best_first(true, calendar));
    assert!(run.effects().is_empty(), "nothing is searched for");
    run.type_text("budget");
    let effects = run.effects();
    let [SearchCommand::Search(request), _] = sent(&effects)[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(request.order, SearchOrder::Best);
    let before = request.id;
    run.with(|view, calendar| view.set_best_first(false, calendar));
    let effects = run.effects();
    let [SearchCommand::Search(request), _] = sent(&effects)[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(request.order, SearchOrder::Newest);
    assert!(request.id > before);
    run.with(|view, calendar| view.set_best_first(false, calendar));
    assert_eq!(run.effects(), [] as [Effect; 0]);
}

#[test]
fn recent_searches_are_used_and_forgotten() {
    let mut run = Run::new();
    let recents = ["budget", "from:nadia has:attachment", "offer"].map(str::to_owned);
    run.search(SearchEvent::Recents(recents.to_vec()));
    assert_eq!(run.face().recents, recents);
    run.with(|view, _| view.remove_recent(1));
    assert_eq!(run.face().recents, ["budget", "offer"]);
    assert_eq!(
        run.effects(),
        [Effect::Send(SearchCommand::ForgetRecent(
            recents[1].clone()
        ))]
    );
    run.with(|view, _| view.remove_recent(7));
    assert_eq!(run.effects(), [] as [Effect; 0]);
    run.with(|view, calendar| view.use_recent(1, calendar));
    assert_eq!(run.face().text, "offer");
    run.with(|view, calendar| view.use_recent(7, calendar));
    assert_eq!(run.face().text, "offer");
    run.effects();
    run.with(|view, _| view.clear_recents());
    assert_eq!(run.face().recents, [] as [String; 0]);
    assert_eq!(run.effects(), [Effect::Send(SearchCommand::ClearRecents)]);
}

#[test]
fn an_open_message_is_marked_while_the_search_is_there() {
    let mut run = Run::new();
    assert_eq!(run.view.marks_of("body", "the budget"), "");
    let before = run.face().marking;
    run.finds("budget", 1);
    let found = run.face().marking;
    assert_ne!(found, before);
    assert_eq!(
        run.view.marks_of("subject", "Budget and budgets"),
        "0+6 11+7",
        "a word that begins with it is marked whole"
    );
    assert_eq!(run.view.marks_of("body", "the budget"), "4+6");
    assert_eq!(run.view.marks_of("sender", "budget"), "");
    // More of the same search are the same marks.
    let mut results = run.results(2);
    results.revision = 1;
    run.search(SearchEvent::Results(results));
    run.rows(1, 0..2, u32::MAX);
    assert_eq!(run.face().marking, found);
    run.with(|view, _| view.close());
    assert_ne!(run.face().marking, found);
    assert_eq!(run.view.marks_of("body", "the budget"), "");
}

#[test]
fn a_disk_that_cannot_be_read_is_said() {
    let mut run = Run::new();
    run.type_text("budget");
    let failed = |search| SearchEvent::Failed {
        search,
        problem: problem(ProblemReason::Storage),
    };
    let event = failed(run.id());
    run.search(event);
    let face = run.face();
    assert_eq!((face.active, face.state), (true, "empty"));
    assert_eq!(
        face.empty_title,
        "Couldn't search the mail on this computer"
    );
    assert_eq!(
        (face.server_text.as_str(), face.foot_text.as_str()),
        ("", "")
    );
    // What is shown is not taken away when only a later look fails.
    run.finds("offer", 2);
    let event = failed(run.id());
    run.search(event);
    assert_eq!(run.texts().len(), 2);
}

#[test]
fn an_account_that_leaves_takes_its_results_along() {
    let mut run = Run::new();
    run.finds("budget", 4);
    run.with(|view, _| view.select(0));
    let mut results = run.results(0);
    results.revision = 1;
    let home = run.home.clone();
    run.tell(&Event::Accounts(vec![home]));
    run.search(SearchEvent::Results(results));
    assert_eq!(run.face().state, "empty");
    assert_eq!(run.view.current(), None);
    // With the last one there is nothing to search.
    run.effects();
    run.tell(&Event::Accounts(Vec::new()));
    assert!(!run.face().active);
    assert_eq!(run.face().text, "");
    assert!(run.effects().contains(&Effect::GiveBack));
}

#[test]
fn a_new_day_writes_the_times_again() {
    let mut run = Run::new();
    run.finds("budget", 1);
    assert_eq!(run.rows.get(0).unwrap().shown.time, "10:00 · Inbox");
    run.with(SearchView::tick);
    run.calendar = calendar(NOW + DAY);
    run.with(SearchView::tick);
    assert_eq!(run.rows.get(0).unwrap().shown.time, "Thu · Inbox");
}

#[test]
fn many_results_are_said_as_such() {
    let mut run = Run::new();
    run.type_text("e");
    let mut results = run.results(10_000);
    results.more_here = true;
    run.search(SearchEvent::Results(results));
    run.rows(0, 0..80, u32::MAX);
    let face = run.face();
    assert_eq!(face.count_text, "10,000+");
    assert_eq!(face.status.unwrap().0, "10,000 or more results for “e”");
    for (number, text) in [
        (0, "0"),
        (999, "999"),
        (1000, "1,000"),
        (1_234_567, "1,234,567"),
    ] {
        assert_eq!(thousands(number), text);
    }
}

#[test]
fn the_way_back_is_named() {
    let mut run = Run::new();
    run.finds("budget", 1);
    let way = |run: &Run| run.face().status.unwrap().1;
    for (scope, words) in [
        (ListScope::AllInboxes, "Esc goes back to All inboxes"),
        (ListScope::Flagged, "Esc goes back to Flagged"),
        (ListScope::Drafts, "Esc goes back to Drafts"),
        (
            ListScope::Folder(folder_id(2)),
            "Esc goes back to Projects 1",
        ),
        (ListScope::Folder(folder_id(99)), "Esc goes back"),
    ] {
        run.view.set_behind(scope);
        assert_eq!(way(&run), words);
    }
    run.view.set_over_agenda(true);
    assert_eq!(way(&run), "Esc goes back to Agenda");
}

/// Two results of `text`, of which the first is read.
fn reading_the_first(run: &mut Run, room: &Room) {
    run.view.set_room(room.clone());
    run.finds("budget", 2);
    run.with(|view, _| view.select(0));
    let (search, result) = (run.id(), run.found(0).key());
    let message = run.summary(0).id;
    run.search(SearchEvent::Opened {
        search,
        result,
        message,
    });
    run.effects();
}

/// What the view asks to be read, `None` when what is read stays.
fn asked_to_read(run: &mut Run) -> Option<Selection> {
    run.effects().into_iter().find_map(|effect| match effect {
        Effect::Read(selection) => Some(selection),
        _ => None,
    })
}

#[test]
fn other_results_take_the_place_of_the_one_that_covers_them() {
    let mut over = Room::new(false);
    over.set_results(true);
    over.open();
    let mut chosen = Room::new(false);
    chosen.set_results(true);
    for (room, stays) in [(Room::new(true), true), (over, false), (chosen, false)] {
        let expected = (!stays).then(Selection::default);
        let mut run = Run::new();
        reading_the_first(&mut run, &room);
        run.type_text("offer");
        assert_eq!(asked_to_read(&mut run), None, "nothing is known yet");
        let results = run.results(2);
        run.search(SearchEvent::Results(results));
        run.rows(0, 0..2, u32::MAX);
        assert_eq!(asked_to_read(&mut run), expected, "{room:?}");

        // A search that fails leaves no results, and says so in their place.
        let mut run = Run::new();
        reading_the_first(&mut run, &room);
        run.type_text("offer");
        run.effects();
        let search = run.id();
        run.search(SearchEvent::Failed {
            search,
            problem: problem(ProblemReason::Storage),
        });
        assert_eq!(asked_to_read(&mut run), expected, "{room:?}");
    }
}
