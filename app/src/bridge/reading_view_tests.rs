use my_mail_core::{
    AttachedFile, Availability, BusyTime, ConversationId, ConversationKey, Day, FileProblem,
    FlagStatus, HtmlBody, InvitationTime, Link, Problem, ProblemReason, Quote, RemoteContent,
    ServerId, TextBody, TextLink, Timestamp,
};
use my_mail_model::{ClaimedAddress, SafeFileName, Subject};
use my_mail_sanitize::{Policy, sanitize};
use std::sync::Arc;

use super::super::mail_data::tests::folder_id;
use super::super::message_text::tests::{message, who};
use super::super::when::tests::{NOW, calendar};
use super::*;

fn id(raw: i64) -> MessageId {
    MessageId::from_raw(raw).expect("an id")
}

fn one(raw: i64) -> Selection {
    Selection {
        target: Some(ReadingTarget::Message(id(raw))),
        ahead: Vec::new(),
        fetching: None,
    }
}

fn talk() -> Selection {
    Selection {
        target: Some(ReadingTarget::Conversation(ConversationKey {
            folder: folder_id(1),
            conversation: "talk".parse::<ConversationId>().expect("an id"),
        })),
        ahead: Vec::new(),
        fetching: None,
    }
}

/// An open message of plain text.
pub(crate) fn row(sender: &str, body: &str) -> Row {
    let folded = Folded {
        position: 0,
        count: 1,
        from: Timestamp::from_unix_millis(NOW),
        until: Timestamp::from_unix_millis(NOW),
        not_here: 0,
    };
    Row {
        more: String::new(),
        open: true,
        sender: sender.to_owned(),
        body_state: "text",
        body_text: body.into(),
        ..more(PaneId(1), &folded, &calendar(NOW))
    }
}

/// Priya's message, open.
fn read(raw: i64) -> ReadMessage {
    ReadMessage {
        message: message(raw, account(), 120_000),
        to: vec![who("Alex Morgan", "Alex@example.com")],
        cc: Vec::new(),
        folder_role: my_mail_core::FolderRole::Inbox,
        open: true,
        own: vec!["alex@example.com".to_owned()],
        name_claims: None,
        pictures_allowed: false,
        can_always_show_pictures: true,
    }
}

fn account() -> AccountId {
    use std::sync::OnceLock;
    static ACCOUNT: OnceLock<AccountId> = OnceLock::new();
    *ACCOUNT.get_or_init(AccountId::random)
}

fn problem(reason: ProblemReason) -> Problem {
    Problem {
        reason,
        details: "HTTP 503".to_owned(),
    }
}

/// The view with what Qt would hold, kept by the edits alone.
struct Run {
    view: ReadingView,
    held: Vec<Rc<Row>>,
    edits: Vec<Edit>,
}

impl Run {
    fn new() -> Self {
        Self {
            view: ReadingView::default(),
            held: Vec::new(),
            edits: Vec::new(),
        }
    }

    /// Replays what changed, as the object does, and gives what is to be done.
    fn settle(&mut self) -> Vec<Effect> {
        let next = self.view.rows(&calendar(NOW));
        self.edits = edits(&self.held, &next);
        replay(&mut self.held, &self.edits);
        assert_eq!(self.held, next);
        self.view.take_effects()
    }

    fn commands(&mut self) -> Vec<ReadingCommand> {
        self.settle()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Send(Command::Reading(command)) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn pane(&self) -> PaneId {
        PaneId(self.view.panes)
    }

    fn tell(&mut self, event: ReadingEvent) -> Vec<Effect> {
        self.view.apply(event);
        self.settle()
    }

    fn shown(&mut self, messages: Vec<ReadMessage>) -> Vec<Effect> {
        let shown = showing(self.pane(), messages);
        self.tell(ReadingEvent::Shown(shown))
    }

    fn body(&mut self, raw: i64, body: BodyState) -> Vec<Effect> {
        let pane = self.pane();
        self.tell(ReadingEvent::Body {
            pane,
            message: id(raw),
            body,
        })
    }

    fn files(&mut self, raw: i64, files: Vec<AttachedFile>, problem: Option<Problem>) {
        let pane = self.pane();
        self.tell(ReadingEvent::Attachments {
            pane,
            message: id(raw),
            attachments: Attachments { files, problem },
        });
    }

    /// One message, on screen.
    fn reading(message: ReadMessage) -> Self {
        let mut run = Self::new();
        run.view.select(one(message.message.id.raw()));
        run.shown(vec![message]);
        run
    }
}

/// A showing with all of its messages in view.
fn showing(pane: PaneId, messages: Vec<ReadMessage>) -> Shown {
    let count = |count: usize| u32::try_from(count).expect("a few");
    Shown {
        pane,
        total: count(messages.len()),
        unread: count(messages.iter().filter(|read| !read.message.read).count()),
        messages,
        folded: Vec::new(),
        people: Vec::new(),
        more_people: 0,
    }
}

fn replay(rows: &mut Vec<Rc<Row>>, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Remove { at, count } => {
                assert!(*count > 0);
                rows.drain(*at..at + count);
            }
            Edit::Insert { at, rows: new } => {
                assert_ne!(new.len(), 0);
                rows.splice(*at..*at, new.iter().cloned());
            }
            Edit::Change { at, row } => {
                assert_eq!(rows[*at].id, row.id, "a row changes, it is not another one");
                assert_ne!(rows[*at], *row);
                rows[*at] = Rc::clone(row);
            }
        }
    }
}

fn text(cell: &Cell) -> &str {
    match cell {
        Cell::Text(text) => text,
        other => panic!("{other:?} is no text"),
    }
}

fn texts(rows: &Cells) -> Vec<Vec<&str>> {
    rows.iter()
        .map(|row| {
            row.iter()
                .filter(|cell| matches!(cell, Cell::Text(_)))
                .map(text)
                .collect()
        })
        .collect()
}

fn notices(effects: &[Effect]) -> Vec<&Notice> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Tell(notice) => Some(notice),
            _ => None,
        })
        .collect()
}

fn plain(words: &str) -> BodyState {
    BodyState::Text(TextBody {
        text: words.to_owned(),
        quotes: Vec::new(),
        links: Vec::new(),
    })
}

fn html(markup: &str, pictures: RemotePictures) -> BodyState {
    BodyState::Html(HtmlBody {
        message: Arc::new(sanitize(markup, &Policy::default())),
        remote: RemoteContent::Block,
        parts: Arc::default(),
        pictures,
        parts_left_out: false,
    })
}

// ----- What is shown -----

#[test]
fn nothing_is_selected_at_first() {
    let mut run = Run::new();
    run.view
        .set_folder_text("214 messages, 7 unread".to_owned());
    assert_eq!(run.settle(), Vec::new());
    let face = run.view.face();
    assert_eq!(face.state, "none");
    assert_eq!(face.folder_text, "214 messages, 7 unread");
    assert_eq!(run.held, Vec::new());
}

#[test]
fn a_message_is_opened_shown_and_closed() {
    let mut run = Run::new();
    run.view.select(Selection {
        ahead: vec![id(8), id(9)],
        ..one(7)
    });
    assert_eq!(
        run.commands(),
        [
            ReadingCommand::Open {
                pane: PaneId(1),
                target: ReadingTarget::Message(id(7)),
            },
            ReadingCommand::FetchAhead {
                messages: vec![id(8), id(9)],
            },
        ]
    );
    assert_eq!(run.shown(vec![read(7)]), [Effect::Reveal]);
    let face = run.view.face();
    assert_eq!(
        (face.state, face.subject.as_str()),
        ("message", "Q1 planning")
    );
    assert_eq!(face.count_text, "");
    assert!(!face.unread && !face.flagged);
    let row = &run.held[0];
    assert!(row.open);
    assert_eq!(row.sender, "Priya Raman");
    assert_eq!(row.address, "priya@example.com");
    assert_eq!(row.initials, "PR");
    assert_eq!(row.summary, "to you · Today 09:58");
    assert_eq!(row.body_state, "loading");
    assert_eq!(row.pictures_from, "Priya");
    // The same selection again asks for nothing.
    run.view.select(Selection {
        ahead: vec![id(8), id(9)],
        ..one(7)
    });
    assert_eq!(run.settle(), Vec::new());
    run.body(7, plain("Hello"));
    assert_eq!(&*run.held[0].body_text, "Hello");
    assert_eq!(run.edits.len(), 1, "one row changes");
    run.view.select(Selection::default());
    assert_eq!(
        run.commands(),
        [
            ReadingCommand::Close { pane: PaneId(1) },
            ReadingCommand::FetchAhead {
                messages: Vec::new(),
            },
        ]
    );
    assert_eq!(run.held, Vec::new());
    assert_eq!(run.view.face().state, "none");
}

/// A result that only the server has.
fn on_its_way(raw: i64, body: BodyState) -> Selection {
    Selection {
        fetching: Some(Fetching {
            message: Box::new(read(raw)),
            body,
        }),
        ..Selection::default()
    }
}

#[test]
fn a_message_that_is_not_here_yet_shows_what_is_known_and_can_be_asked_for_again() {
    let mut run = Run::reading(read(1));
    run.view.select(on_its_way(5, BodyState::Loading));
    assert_eq!(
        run.settle(),
        [
            Effect::Send(Command::Reading(ReadingCommand::Close { pane: PaneId(1) })),
            Effect::Reveal
        ]
    );
    let face = run.view.face();
    assert_eq!(
        (face.state, face.subject.as_str(), face.only_on_server),
        ("message", "Q1 planning", true)
    );
    assert_eq!((run.held.len(), run.held[0].body_state), (1, "loading"));
    assert!(run.held[0].open);
    assert_eq!(run.view.to_answer(), None, "it can't be answered");

    // It couldn't be had: the same row says why, and asks again, not of the core's reading.
    for (body, state) in [
        (BodyState::Offline, "offline"),
        (BodyState::Error(problem(ProblemReason::NoAnswer)), "error"),
        (BodyState::Gone, "gone"),
    ] {
        run.view.select(on_its_way(5, body));
        assert_eq!(run.settle(), Vec::new());
        assert_eq!(run.edits.len(), 1, "one row changes");
        assert_eq!(run.held[0].body_state, state);
        run.view.try_again(0);
        assert_eq!(run.settle(), [Effect::FetchAgain]);
    }

    // Another one, then what is on this computer, and then one that isn't again.
    run.view.select(on_its_way(6, BodyState::Loading));
    assert_eq!(run.settle(), [Effect::Reveal]);
    run.view.select(one(6));
    let pane = run.pane();
    let target = ReadingTarget::Message(id(6));
    assert_eq!(run.commands(), [ReadingCommand::Open { pane, target }]);
    assert_eq!(run.held[0].body_state, "loading", "until the core answers");
    assert!(run.view.face().only_on_server, "nor can it be acted on");
    run.shown(vec![read(6)]);
    assert!(!run.view.face().only_on_server);
    run.view.try_again(0);
    let message = id(6);
    assert_eq!(run.commands(), [ReadingCommand::TryAgain { pane, message }]);
    run.view.select(on_its_way(5, BodyState::Offline));
    assert_eq!(run.commands(), [ReadingCommand::Close { pane }]);
    // Nothing is chosen any more.
    run.view.select(Selection::default());
    assert_eq!(run.settle(), Vec::new(), "the core never heard of it");
    assert_eq!((run.held.len(), run.view.face().state), (0, "none"));
    run.view.select(Selection::default());
    assert_eq!(run.settle(), Vec::new());
}

#[test]
fn another_message_is_another_row_and_late_answers_are_dropped() {
    let mut run = Run::reading(read(1));
    run.body(1, plain("One"));
    let first = run.pane();
    run.view.select(one(2));
    run.settle();
    assert_eq!(&*run.held[0].body_text, "One", "until the core answers");
    // What the user does with it meanwhile names its own showing.
    run.view.try_again(0);
    assert_eq!(
        run.commands(),
        [ReadingCommand::TryAgain {
            pane: first,
            message: id(1),
        }]
    );
    run.shown(vec![read(2)]);
    assert!(matches!(
        run.edits.as_slice(),
        [Edit::Remove { at: 0, count: 1 }, Edit::Insert { at: 0, .. }]
    ));
    // The first message's body comes only now, and again its header.
    for event in [
        ReadingEvent::Body {
            pane: first,
            message: id(2),
            body: plain("Late"),
        },
        ReadingEvent::Attachments {
            pane: first,
            message: id(2),
            attachments: Attachments::default(),
        },
        ReadingEvent::Shown(showing(first, vec![read(1)])),
        ReadingEvent::Gone { pane: first },
        ReadingEvent::LinkQuestion {
            pane: first,
            message: id(2),
            url: "https://example.org/".to_owned(),
            claims: None,
        },
        ReadingEvent::LinkFailed {
            pane: first,
            message: id(2),
            url: "https://example.org/".to_owned(),
        },
    ] {
        assert_eq!(run.tell(event), Vec::new());
        assert_eq!(run.edits, Vec::new());
    }
    assert_eq!(run.held[0].body_state, "loading");
    // The same message once more is another row again.
    run.view.select(one(1));
    run.shown(vec![read(1)]);
    run.view.select(one(2));
    run.settle();
    run.view.select(one(1));
    run.shown(vec![read(1)]);
    assert_eq!(run.edits.len(), 2);
    assert_eq!(run.held[0].body_state, "loading");
}

#[test]
fn running_through_a_hundred_messages_shows_the_last() {
    let mut run = Run::new();
    for raw in 1..=100 {
        run.view.select(one(raw));
        run.settle();
    }
    for raw in 1..=100 {
        let pane = PaneId(u64::try_from(raw).expect("small"));
        let effects = run.tell(ReadingEvent::Shown(showing(pane, vec![read(raw)])));
        assert_eq!(effects.is_empty(), raw < 100, "{raw}");
        run.tell(ReadingEvent::Body {
            pane,
            message: id(raw),
            body: plain(&format!("Body {raw}")),
        });
    }
    assert_eq!(run.held.len(), 1);
    assert_eq!(&*run.held[0].body_text, "Body 100");
}

#[test]
fn a_message_that_was_seen_is_marked_even_when_it_was_left() {
    let mut run = Run::reading(read(1));
    let (pane, message) = (run.pane(), id(1));
    run.view.select(one(2));
    run.settle();
    let effects = run.tell(ReadingEvent::Seen { pane, message });
    assert_eq!(effects, [Effect::Seen(None, message)]);
    assert!(run.view.unseen(), "that was the one before");
    let (pane, message) = (run.pane(), id(2));
    let effects = run.tell(ReadingEvent::Seen { pane, message });
    let read = ReadingTarget::Message(message);
    assert_eq!(effects, [Effect::Seen(Some(read), message)]);
    assert!(!run.view.unseen());
    // What a window of its own shows is that window's to tell.
    let pane = PaneId(pane.0 + 1);
    assert_eq!(run.tell(ReadingEvent::Seen { pane, message }), []);
}

#[test]
fn a_window_tells_of_its_own_message_alone() {
    let mut view = ReadingView::of_window(PaneId(70), id(1));
    view.take_effects();
    assert!(view.unseen());
    let message = id(1);
    view.apply(ReadingEvent::Seen {
        pane: PaneId(1),
        message,
    });
    assert_eq!(view.take_effects(), []);
    view.apply(ReadingEvent::Seen {
        pane: PaneId(70),
        message,
    });
    let read = ReadingTarget::Message(message);
    assert_eq!(view.take_effects(), [Effect::Seen(Some(read), message)]);
    assert!(!view.unseen());
}

#[test]
fn what_is_gone_leaves_nothing() {
    let mut run = Run::reading(read(1));
    let pane = run.pane();
    let effects = run.tell(ReadingEvent::Gone { pane });
    assert_eq!(effects, [Effect::Gone]);
    assert_eq!(run.held, Vec::new());
    assert_eq!(run.view.face().state, "none");
    // The account left while its message was loading: nothing it still says is shown.
    run.body(1, plain("Late"));
    assert_eq!(run.held, Vec::new());
}

#[test]
fn a_message_says_who_it_is_from_and_to() {
    let mut message = read(1);
    message.message.from = Some(who("", "news@example.org"));
    message.message.subject = Subject::new("");
    message.name_claims = Some("support@example.net".to_owned());
    message.can_always_show_pictures = false;
    message.to = vec![
        who("Mara Lindqvist", "mara@example.com"),
        who("Alex Morgan", "alex@example.com"),
        who("", ""),
    ];
    let run = Run::reading(message.clone());
    let row = &run.held[0];
    assert_eq!(
        (row.sender.as_str(), row.address.as_str()),
        ("news@example.org", "")
    );
    assert!(row.name_mismatch);
    // A name that is an address says nothing; the real one stands in its place, once.
    message.message.from = Some(who("support@example.net", "news@example.org"));
    let run = Run::reading(message.clone());
    let row = &run.held[0];
    assert_eq!(
        (row.sender.as_str(), row.address.as_str()),
        ("news@example.org", "")
    );
    assert_eq!(row.pictures_from, "", "not offered");
    assert_eq!(row.summary, "to you, Mara Lindqvist · Today 09:58");
    assert_eq!(run.view.face().subject, "(No subject)");

    message.message.from = None;
    message.to = (0..8)
        .map(|at| who(&format!("Person {at}"), &format!("p{at}@example.com")))
        .collect();
    let run = Run::reading(message.clone());
    assert_eq!(run.held[0].sender, "(Unknown sender)");
    assert_eq!(
        run.held[0].summary,
        "to Person 0, Person 1, Person 2, Person 3, Person 4 and 3 more · Today 09:58"
    );
    // Only in Cc; to nobody; from the user.
    message.cc = vec![who("Alex Morgan", "alex@example.com")];
    message.to.clear();
    assert_eq!(
        Run::reading(message.clone()).held[0].summary,
        "to you · Today 09:58"
    );
    message.cc.clear();
    message.message.from = Some(who("Alex Morgan", "ALEX@example.com"));
    let run = Run::reading(message);
    assert_eq!(run.held[0].summary, "Today 09:58");
    assert_eq!(run.held[0].sender, "You");
    assert_eq!(run.held[0].address, "ALEX@example.com");
}

#[test]
fn details_name_everybody_up_to_a_hundred() {
    let mut message = read(1);
    message.cc = vec![who("Sam Lee", "sam@example.org"), who("Team", "")];
    message.to.push(who("", "ops@example.com"));
    let mut run = Run::reading(message.clone());
    assert_eq!(
        texts(&run.held[0].parts[0]),
        [
            [
                "From",
                "Priya Raman <priya@example.com>",
                "priya@example.com"
            ],
            ["To", "You <Alex@example.com>", "Alex@example.com"],
            ["", "ops@example.com", "ops@example.com"],
            ["Cc", "Sam Lee <sam@example.org>", "sam@example.org"],
            ["", "Team", ""],
            ["Date", "Thursday 17 December 2026, 09:58", ""],
        ]
    );
    run.view.copy_address(0, 3);
    // Without an address, the date, and what does not exist.
    for (row, person) in [(0, 4), (0, 5), (0, 99), (1, 0)] {
        run.view.copy_address(row, person);
    }
    assert_eq!(run.settle(), [Effect::Copy("sam@example.org".to_owned())]);

    message.to = (0..300)
        .map(|at| who("", &format!("p{at}@example.com")))
        .collect();
    let run = Run::reading(message);
    let people = texts(&run.held[0].parts[0]);
    assert_eq!(people.len(), 102);
    assert_eq!(people[100], ["", "… 203 more", ""]);
    assert_eq!(people[101][0], "Date");
}

// ----- Bodies -----

#[test]
fn every_body_has_its_state() {
    let mut run = Run::reading(read(1));
    for (body, state) in [
        (plain("Text"), "text"),
        (html("<p>Hello</p>", RemotePictures::None), "html"),
        (BodyState::Offline, "offline"),
        (BodyState::Error(problem(ProblemReason::NoAnswer)), "error"),
        (BodyState::Gone, "gone"),
        (BodyState::Loading, "loading"),
    ] {
        run.body(1, body);
        let row = &run.held[0];
        assert_eq!(row.body_state, state);
        assert_eq!(row.page.is_empty(), state != "html", "{state}");
        assert_eq!(row.body_text.is_empty(), state != "text", "{state}");
        assert_eq!(row.error_reason.is_empty(), state != "error", "{state}");
    }
    run.body(1, BodyState::Error(problem(ProblemReason::NoAnswer)));
    assert_eq!(
        run.held[0].error_reason,
        "Microsoft didn't answer as expected. Trying again usually helps."
    );
    assert_eq!(run.held[0].error_details, "HTTP 503");
    run.view.copy_error_details(0);
    run.view.copy_error_details(1);
    assert_eq!(run.settle(), [Effect::Copy("HTTP 503".to_owned())]);
    // The body again: nothing changes, and a page keeps its name.
    run.body(1, html("<p>Hello</p>", RemotePictures::None));
    run.body(1, html("<p>Hello</p>", RemotePictures::None));
    assert_eq!(run.edits, Vec::new());
}

#[test]
fn every_reason_has_words() {
    use std::collections::HashSet;
    let reasons = [
        ProblemReason::Offline,
        ProblemReason::SignInAgain,
        ProblemReason::KeyringLocked,
        ProblemReason::Busy,
        ProblemReason::NoAnswer,
        ProblemReason::NotFound,
        ProblemReason::NotAllowed,
        ProblemReason::PermissionMissing,
        ProblemReason::ApiDisabled,
        ProblemReason::PrivateServer,
        ProblemReason::NotSecure,
        ProblemReason::MailboxUnavailable,
        ProblemReason::Storage,
        ProblemReason::Unexpected,
    ];
    let words: HashSet<&str> = reasons.into_iter().map(words::reason).collect();
    assert_eq!(words.len(), reasons.len());
}

#[test]
fn text_has_its_quotes_and_links() {
    let mut run = Run::reading(read(1));
    run.body(
        1,
        BodyState::Text(TextBody {
            text: "Was it?\nhttps://example.com/a".to_owned(),
            quotes: vec![Quote {
                start: 0,
                length: 7,
                depth: 2,
            }],
            links: vec![TextLink {
                start: 8,
                length: 21,
                link: Link {
                    target: "https://example.com/a".to_owned(),
                    text: "https://example.com/a".to_owned(),
                    claims: None,
                },
            }],
        }),
    );
    let number = Cell::Number;
    assert_eq!(
        run.held[0].parts[3],
        [vec![number(0), number(7), number(2)]]
    );
    assert_eq!(
        run.held[0].parts[4],
        [vec![number(8), number(21), "https://example.com/a".into()]]
    );
}

#[test]
fn blocked_pictures_are_let_in_once_or_for_good() {
    let mut message = read(1);
    let mut run = Run::reading(message.clone());
    run.body(
        1,
        html("<p style=\"color: #c33\">Sale</p>", RemotePictures::Blocked),
    );
    assert!(run.held[0].pictures_blocked);
    assert!(run.held[0].paper);
    let before = run.held[0].page.clone();
    run.view.show_pictures(0);
    run.view.show_pictures(1);
    run.view.always_show_pictures(0);
    let pane = run.pane();
    let message_id = id(1);
    assert_eq!(
        run.commands(),
        [
            ReadingCommand::ShowPictures {
                pane,
                message: message_id
            },
            ReadingCommand::AlwaysShowPictures {
                pane,
                message: message_id
            },
        ]
    );
    run.body(1, html("<p>Sale</p>", RemotePictures::Allowed));
    assert!(!run.held[0].pictures_blocked);
    assert!(!run.held[0].paper);
    assert_ne!(run.held[0].page, before, "another page");

    // From now on: the More menu names the sender, once however many messages there are.
    assert_eq!(run.view.face().allowed_senders, Vec::<String>::new());
    message.pictures_allowed = true;
    let mut second = read(2);
    second.pictures_allowed = true;
    let mut third = read(3);
    third.message.from = Some(who("Mara Lindqvist", "mara@example.com"));
    third.pictures_allowed = true;
    run.shown(vec![message, second, third]);
    assert_eq!(run.view.face().allowed_senders, ["Priya", "Mara"]);
    run.view.block_pictures(1);
    run.view.block_pictures(2);
    assert_eq!(
        run.commands(),
        [ReadingCommand::BlockPictures {
            account: account(),
            sender: ClaimedAddress::new("mara@example.com"),
        }]
    );
}

#[test]
fn pictures_of_a_sender_nobody_can_be_sure_of_are_not_let_in_for_good() {
    let mut message = read(1);
    message.can_always_show_pictures = false;
    let mut run = Run::reading(message);
    run.view.always_show_pictures(0);
    assert_eq!(run.commands(), Vec::new());
}

// ----- Conversations -----

fn conversation(run: &mut Run) {
    let mut older = read(2);
    older.open = false;
    older.message.flag = FlagStatus::Flagged;
    let mut mine = read(3);
    mine.open = false;
    mine.message.read = false;
    mine.message.from = Some(who("Alex Morgan", "alex@example.com"));
    run.view.select(talk());
    run.shown(vec![read(1), older, mine]);
}

#[test]
fn a_conversation_folds_and_unfolds() {
    let mut run = Run::new();
    conversation(&mut run);
    let face = run.view.face();
    assert_eq!(
        (face.state, face.count_text.as_str()),
        ("conversation", "3 messages")
    );
    assert!(face.unread && face.flagged, "one of them is");
    let open: Vec<bool> = run.held.iter().map(|row| row.open).collect();
    assert_eq!(open, [true, false, false]);
    assert_eq!(
        run.held[2].spoken_name,
        "Unread. You. Thursday at two. 09:58."
    );
    run.settle();
    run.view.set_open(1, true);
    let pane = run.pane();
    assert_eq!(
        run.commands(),
        [ReadingCommand::SetOpen {
            pane,
            message: id(2),
            open: true,
        }]
    );
    assert!(run.held[1].open, "at once");
    assert_eq!(run.edits.len(), 1);
    // As it is already, and a row there is not.
    run.view.set_open(1, true);
    run.view.set_open(9, true);
    assert_eq!(run.commands(), Vec::new());
    // A new message on top, told by a core that has not heard of the unfolding: it stays.
    let mut older = read(2);
    older.open = false;
    let mut mine = read(3);
    mine.open = false;
    assert_eq!(run.shown(vec![read(4), read(1), older, mine]), Vec::new());
    assert!(matches!(run.edits[0], Edit::Insert { at: 0, .. }));
    assert!(run.held[2].open);
}

#[test]
fn a_very_long_conversation_says_how_many_it_has() {
    let mut run = Run::new();
    run.view.select(talk());
    let mut shown = showing(run.pane(), (1..=200).map(read).collect());
    shown.total = 412;
    run.tell(ReadingEvent::Shown(shown));
    assert_eq!(run.view.face().count_text, "412 messages");
    assert_eq!(run.held.len(), 200);
}

/// 34 messages: the newest, 31 in place of a line of which 12 are elsewhere, and the first.
fn folded(run: &Run) -> Shown {
    const DAY: i64 = 86_400_000;
    let mut first = read(3);
    first.open = false;
    let mut shown = showing(run.pane(), vec![read(1), read(2), first]);
    shown.total = 34;
    shown.unread = 2;
    shown.folded = vec![Folded {
        position: 2,
        count: 31,
        from: Timestamp::from_unix_millis(NOW - 23 * DAY),
        until: Timestamp::from_unix_millis(NOW - 4 * DAY),
        not_here: 12,
    }];
    shown.people = ["Jonas Weber", "Mara Lindqvist", "Priya Raman"]
        .map(|name| who(name, &format!("{}@example.com", name.len())))
        .to_vec();
    shown.more_people = 5;
    shown
}

#[test]
fn folded_messages_are_a_line_that_unfolds() {
    let mut run = Run::new();
    run.view.select(talk());
    let shown = folded(&run);
    run.tell(ReadingEvent::Shown(shown.clone()));
    let face = run.view.face();
    assert_eq!(
        face.count_text,
        "34 messages · 2 unread · Jonas, Mara, Priya and 5 more"
    );
    assert!(face.unread, "of the whole conversation");
    let more: Vec<&str> = run.held.iter().map(|row| row.more.as_str()).collect();
    assert_eq!(
        more,
        [
            "",
            "",
            "Show 31 more messages, 24 November to 13 December",
            ""
        ]
    );
    assert_eq!(gist(&run.held).messages, 4);

    // Nothing can be done with the line but to unfold it, and the message after it is itself.
    run.settle();
    run.view.set_open(2, true);
    run.view.try_again(2);
    run.view.copy_address(2, 0);
    run.view.answer_invitation(2, "accepted");
    run.view.show_more(0);
    run.view.show_more(9);
    assert_eq!(run.settle(), Vec::new());
    let pane = run.pane();
    run.view.set_open(3, true);
    run.view.show_more(2);
    assert_eq!(
        run.commands(),
        [
            ReadingCommand::SetOpen {
                pane,
                message: id(3),
                open: true,
            },
            ReadingCommand::ShowMore { pane, position: 2 },
        ]
    );

    // Some of them came: the line stays, with fewer.
    let mut fewer = shown.clone();
    fewer.messages.insert(2, read(4));
    fewer.folded[0].position = 3;
    fewer.folded[0].count = 1;
    fewer.folded[0].until = fewer.folded[0].from;
    run.tell(ReadingEvent::Shown(fewer));
    assert!(
        matches!(
            run.edits[..],
            [Edit::Insert { at: 2, .. }, Edit::Change { at: 3, .. }]
        ),
        "{:?}",
        run.edits
    );
    assert_eq!(run.held[3].more, "Show 1 more message, 24 November");

    // The first message was deleted: the line is last. Then all are there.
    let mut last = shown.clone();
    last.messages.pop();
    run.tell(ReadingEvent::Shown(last));
    assert_ne!(run.held[2].more, "");
    assert_eq!(run.held.len(), 3);
    run.shown(vec![read(1), read(2)]);
    assert!(run.held.iter().all(|row| row.more.is_empty()));
}

fn order(run: &Run) -> Vec<i64> {
    let id = |row: &Rc<Row>| match row.id.1 {
        RowId::Message(id) => id.raw(),
        RowId::More(_) => 0,
    };
    run.held.iter().map(id).collect()
}

#[test]
fn a_long_conversation_is_turned_round() {
    let mut run = Run::new();
    run.view.turn_round();
    assert_eq!(run.settle(), Vec::new(), "nothing is shown");
    run.view.select(talk());
    let shown = folded(&run);
    run.tell(ReadingEvent::Shown(shown.clone()));
    assert_eq!(run.view.face().order_text, "Oldest first");
    assert_eq!(order(&run), [1, 2, 0, 3]);
    run.view.turn_round();
    assert_eq!(
        run.settle(),
        [
            Effect::Reveal,
            Effect::Announce("The oldest message is at the top.".to_owned())
        ]
    );
    assert_eq!(run.view.face().order_text, "Newest first");
    assert_eq!(order(&run), [3, 0, 2, 1]);

    // A row is what it says, and the line is still the core's.
    let pane = run.pane();
    run.view.set_open(0, true);
    run.view.show_more(1);
    let open = ReadingCommand::SetOpen {
        pane,
        message: id(3),
        open: true,
    };
    let more = ReadingCommand::ShowMore { pane, position: 2 };
    assert_eq!(run.commands(), [open, more]);
    // What comes keeps the order; an answer is to the newest whichever way they stand.
    let mut fewer = shown.clone();
    fewer.messages.insert(2, read(4));
    fewer.folded[0].position = 3;
    run.tell(ReadingEvent::Shown(fewer));
    assert_eq!(order(&run), [3, 0, 4, 2, 1]);
    assert_eq!(
        run.view.to_answer().map(|(_, message)| message),
        Some(id(1))
    );
    run.view.turn_round();
    assert_eq!(
        run.settle()[1],
        Effect::Announce("The newest message is at the top.".to_owned())
    );
    assert_eq!(order(&run), [1, 2, 4, 0, 3]);

    // The next conversation begins with its newest, and a short one is not turned.
    run.view.turn_round();
    run.view.select(one(7));
    run.view.select(talk());
    run.shown(vec![read(1), read(2)]);
    assert_eq!(run.view.face().order_text, "");
    run.view.turn_round();
    assert_eq!(run.settle(), Vec::new());
    assert_eq!(order(&run), [1, 2]);
}

#[test]
fn an_answer_is_to_the_newest_message_that_was_sent() {
    let mut run = Run::new();
    run.view.select(talk());
    assert_eq!(run.view.to_answer(), None, "not shown yet");
    let mut draft = read(1);
    draft.folder_role = FolderRole::Drafts;
    run.shown(vec![draft.clone(), read(2), read(3)]);
    assert_eq!(
        run.view.to_answer().map(|(_, message)| message),
        Some(id(2))
    );
    run.shown(vec![draft]);
    assert_eq!(run.view.to_answer(), None);

    // The same for an invitation.
    let many: Vec<_> = (1..=10).map(read).collect();
    run.shown(many);
    assert_eq!(run.view.invitation_row(), None);
    let asked = Invitation {
        can_answer: true,
        ..meeting()
    };
    invite(&mut run, 3, asked.clone());
    invite(&mut run, 6, asked);
    assert_eq!(run.view.invitation_row(), Some(2));
    run.view.turn_round();
    run.settle();
    assert_eq!(run.view.invitation_row(), Some(7));
}

#[test]
fn all_of_a_long_conversation_stands_under_date_headings() {
    const DAY: i64 = 86_400_000;
    let mut run = Run::new();
    run.view.select(talk());
    let days = [0, 1, 3, 4, 10, 11, 16, 17, 20, 340];
    let messages: Vec<_> = (1..)
        .zip(days)
        .map(|(raw, back)| {
            let mut message = read(raw);
            message.message.received_at = Timestamp::from_unix_millis(NOW - back * DAY);
            message
        })
        .collect();
    let headings =
        |run: &Run| -> Vec<String> { run.held.iter().map(|row| row.heading.clone()).collect() };
    run.shown(messages.clone());
    // The lines of this week name their day themselves.
    assert_eq!(
        headings(&run),
        [
            "",
            "",
            "",
            "Last week",
            "",
            "Earlier this month",
            "",
            "November",
            "",
            "January"
        ]
    );
    // Below an old heading they need one, or they would stand under it.
    run.view.turn_round();
    run.settle();
    assert_eq!(
        headings(&run),
        [
            "January",
            "November",
            "",
            "Earlier this month",
            "",
            "Last week",
            "",
            "Monday",
            "Yesterday",
            "Today"
        ]
    );
    // None while some are folded, and none in a short one.
    let mut shown = showing(run.pane(), messages[..9].to_vec());
    run.tell(ReadingEvent::Shown(shown.clone()));
    assert!(headings(&run).iter().all(String::is_empty));
    shown.total = 12;
    shown.folded = folded(&run).folded;
    run.tell(ReadingEvent::Shown(shown));
    assert!(headings(&run).iter().all(String::is_empty));
}

#[test]
fn what_is_not_on_this_computer_is_said_without_a_connection() {
    let mut run = Run::new();
    run.view.select(talk());
    let shown = folded(&run);
    run.tell(ReadingEvent::Shown(shown.clone()));
    assert_eq!(run.view.face().missing_text, "");
    let offline = Activity::Offline { retry_at: None };
    run.view.synced(AccountId::random(), &offline);
    assert_eq!(run.view.face().missing_text, "", "another account");
    run.view.synced(account(), &offline);
    assert_eq!(
        run.view.face().missing_text,
        "12 of them aren't on this computer yet. They load when you're back online."
    );
    let mut one = shown.clone();
    one.folded[0].not_here = 1;
    run.tell(ReadingEvent::Shown(one));
    assert_eq!(
        run.view.face().missing_text,
        "1 of them isn't on this computer yet. It loads when you're back online."
    );
    run.view.synced(account(), &Activity::UpToDate);
    assert_eq!(run.view.face().missing_text, "");
}

#[test]
fn a_long_conversation_names_who_is_in_it() {
    let people = |names: &[&str]| {
        names
            .iter()
            .map(|name| who(name, "a@example.com"))
            .collect()
    };
    for (names, more, text) in [
        (&["Jonas Weber"][..], 0, "10 messages · Jonas"),
        (
            &["Jonas Weber", "Mara L"],
            0,
            "10 messages · Jonas and Mara",
        ),
        (
            &["Jonas W", "Mara L", "Priya R"],
            0,
            "10 messages · Jonas, Mara and Priya",
        ),
        (&[], 0, "10 messages"),
    ] {
        assert_eq!(words::conversation(10, 0, &(people(names), more)), text);
    }
    assert_eq!(
        words::conversation(9, 1, &(people(&["Jonas Weber"]), 0)),
        "9 messages"
    );
}

#[test]
fn the_last_message_of_a_conversation_opens() {
    let mut run = Run::new();
    conversation(&mut run);
    run.settle();
    let mut mine = read(3);
    mine.open = false;
    let effects = run.shown(vec![mine.clone()]);
    let pane = run.pane();
    let opening = Effect::Send(Command::Reading(ReadingCommand::SetOpen {
        pane,
        message: id(3),
        open: true,
    }));
    assert_eq!(effects, [opening]);
    assert!(run.held[0].open);
    assert_eq!(run.view.face().state, "message");
    // Asked for once, and one message cannot be folded.
    assert_eq!(run.shown(vec![mine]), Vec::new());
    run.view.set_open(0, false);
    assert_eq!(run.commands(), Vec::new());
    assert!(run.held[0].open);
}

mod random {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Whatever comes, goes, moves and changes: the edits make the new rows of the old ones.
        #[test]
        fn edits_make_the_new_rows(
            old in proptest::sample::subsequence((1..=12_i64).collect::<Vec<_>>(), 0..=12).prop_shuffle(),
            new in proptest::sample::subsequence((1..=12_i64).collect::<Vec<_>>(), 0..=12).prop_shuffle(),
            changed in proptest::collection::vec(any::<bool>(), 12),
        ) {
            let mut view = ReadingView { shown: Some(PaneId(1)), ..ReadingView::default() };
            let rows = |view: &mut ReadingView, ids: &[i64], change: bool| {
                view.messages = ids
                    .iter()
                    .map(|raw| {
                        let mut read = read(*raw);
                        let place = usize::try_from(*raw - 1).expect("from 1");
                        read.message.read = !(change && changed[place]);
                        Message::new(read)
                    })
                    .collect();
                view.rows(&calendar(NOW))
            };
            let mut held = rows(&mut view, &old, false);
            let next = rows(&mut view, &new, true);
            let edits = edits(&held, &next);
            replay(&mut held, &edits);
            prop_assert_eq!(held, next);
        }
    }
}

// ----- Files -----

fn file(raw: i64, name: &str, size: u64, kind: FileKind) -> AttachedFile {
    AttachedFile {
        id: FileId {
            message: id(raw),
            attachment: name.parse::<ServerId>().expect("an id"),
        },
        name: SafeFileName::new(name),
        size,
        kind,
    }
}

fn with_files() -> Run {
    let mut run = Run::reading(read(1));
    let files = vec![
        file(1, "plan.pdf", 212 << 10, FileKind::File),
        file(1, "install.sh", 2_600, FileKind::Program),
        file(1, "shared.docx", 0, FileKind::CloudLink),
    ];
    run.files(1, files, None);
    run
}

fn notes(run: &Run) -> Vec<(String, String)> {
    texts(&run.held[0].parts[2])
        .into_iter()
        .map(|row| (row[1].to_owned(), row[2].to_owned()))
        .collect()
}

fn plan() -> FileId {
    file(1, "plan.pdf", 0, FileKind::File).id
}

fn note(run: &mut Run, state: FileState) -> (String, String) {
    run.tell(ReadingEvent::File {
        file: plan(),
        state,
    });
    notes(run).swap_remove(0)
}

#[test]
fn files_say_what_can_be_done_with_them() {
    let run = with_files();
    let expected = [
        ("212 KB", "ready"),
        ("3 KB · my-mail doesn't open programs", "program"),
        ("Link to a file", "link"),
    ];
    assert_eq!(notes(&run), expected.map(|(a, b)| (a.into(), b.into())));
}

#[test]
fn sizes_are_short() {
    for (bytes, shown) in [
        (0, "0 KB"),
        (1, "1 KB"),
        (1_535, "1 KB"),
        (1_536, "2 KB"),
        (1_048_063, "1023 KB"),
        (1_048_064, "1 MB"),
        ((184 << 20) / 10, "18.4 MB"),
        (12 << 20, "12 MB"),
        (1_073_689_395, "1023.9 MB"),
        (1_073_689_396, "1 GB"),
        (3 << 29, "1.5 GB"),
        (u64::MAX, "17179869184 GB"),
    ] {
        let mut run = Run::reading(read(1));
        run.files(1, vec![file(1, "a", bytes, FileKind::File)], None);
        assert_eq!(notes(&run)[0].0, shown, "{bytes}");
    }
}

#[test]
fn a_download_shows_how_far_it_is() {
    let mut run = with_files();
    let halfway = FileState::Downloading {
        received: (41 << 20) / 10,
        total: 12 << 20,
    };
    let (words, status) = note(&mut run, halfway.clone());
    assert_eq!(words, "Downloading… 4.1 of 12 MB");
    assert_eq!(status, "downloading");
    let Cell::Real(progress) = run.held[0].parts[2][0][3] else {
        panic!("progress is a number");
    };
    assert!((progress - 0.3416).abs() < 0.001);
    // More than was said, and nothing said: never beyond the end.
    let more = FileState::Downloading {
        received: 20,
        total: 10,
    };
    note(&mut run, more);
    assert_eq!(run.held[0].parts[2][0][3], Cell::Real(1.0));
    let nothing = FileState::Downloading {
        received: 0,
        total: 0,
    };
    note(&mut run, nothing);
    assert_eq!(run.held[0].parts[2][0][3], Cell::Real(0.0));
    // It goes on while another message is read, and shows when this one is back.
    note(&mut run, halfway);
    run.view.select(one(2));
    run.shown(vec![read(2)]);
    run.view.select(one(1));
    run.shown(vec![read(1)]);
    run.files(1, vec![file(1, "plan.pdf", 1, FileKind::File)], None);
    assert_eq!(notes(&run)[0].1, "downloading");
    assert_eq!(note(&mut run, FileState::Cancelled).1, "ready");
}

#[test]
fn every_way_a_file_fails_is_said() {
    let mut run = with_files();
    let fetch = FileProblem::Fetch(problem(ProblemReason::NoAnswer));
    for (failed, words) in [
        (fetch.clone(), "Couldn't download."),
        (
            FileProblem::TooLarge,
            "Couldn't download: it is larger than it said.",
        ),
        (FileProblem::DiskFull, "Couldn't save: the disk is full."),
        (FileProblem::NotAllowed, "Couldn't save: not allowed there."),
        (FileProblem::NoFolder, "Couldn't save: the folder is gone."),
        (FileProblem::Write("EIO".to_owned()), "Couldn't save."),
        (FileProblem::NothingToSave, "Couldn't save."),
        (FileProblem::NoApplication, "No application opened it."),
    ] {
        let (note, status) = note(&mut run, FileState::Failed(failed));
        assert_eq!((note.as_str(), status.as_str()), (words, "failed"));
    }
    let refused = FileState::Failed(FileProblem::Program);
    assert_eq!(note(&mut run, refused).1, "program");
    // A failure is not shown again when the message is opened again.
    note(&mut run, FileState::Failed(fetch.clone()));
    run.view.select(one(2));
    run.shown(vec![read(2)]);
    assert!(run.view.downloads.is_empty());
    for (problem, words) in [
        (
            fetch,
            "Microsoft didn't answer as expected. Trying again usually helps.",
        ),
        (FileProblem::DiskFull, "The disk is full."),
        (FileProblem::NotAllowed, "You may not write to that folder."),
        (FileProblem::NoFolder, "The folder is gone."),
        (
            FileProblem::TooLarge,
            "Try again, or choose another folder.",
        ),
    ] {
        let effects = run.tell(ReadingEvent::SaveAllFailed {
            message: id(1),
            problem,
        });
        let text = format!("Couldn't save the files. {words}");
        assert_eq!(notices(&effects), [&Notice::error(text)]);
    }
}

#[test]
fn files_are_opened_and_programs_are_not() {
    let mut run = with_files();
    for (row, at) in [(0, 0), (0, 1), (0, 2), (0, 3), (1, 0)] {
        run.view.open_attachment(row, at, ParentWindow::none());
    }
    let link = file(1, "shared.docx", 0, FileKind::CloudLink).id;
    let open = |file| ReadingCommand::OpenAttachment {
        file,
        window: ParentWindow::none(),
    };
    assert_eq!(run.commands(), [open(plan()), open(link)]);
    note(&mut run, FileState::Failed(FileProblem::NoApplication));
    run.view.try_attachment_again(0, 0, ParentWindow::none());
    assert_eq!(run.commands(), [open(plan())]);
    assert_eq!(note(&mut run, FileState::Opened).1, "ready");
}

/// The chooser that was asked for.
fn chooser(run: &mut Run) -> Vec<(u64, FileChoice)> {
    run.settle()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send(Command::ChooseFile {
                request, choice, ..
            }) => Some((request, choice)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_file_is_saved_where_the_user_chooses() {
    let mut run = with_files();
    run.view.save_attachment(0, 0, ParentWindow::none());
    let asked = chooser(&mut run);
    assert_eq!(
        asked,
        [(1, FileChoice::SaveAs(SafeFileName::new("plan.pdf")))]
    );
    // One chooser at a time.
    run.view.save_attachment(0, 1, ParentWindow::none());
    run.view.save_all(0, ParentWindow::none());
    assert_eq!(chooser(&mut run), Vec::new());
    let to = PathBuf::from("/home/someone/My plan.pdf");
    run.view.chosen(1, Chosen::Path(to.clone()));
    let save = ReadingCommand::SaveAttachment {
        file: plan(),
        to: to.clone(),
    };
    assert_eq!(run.commands(), std::slice::from_ref(&save));
    // An answer to no question.
    run.view.chosen(1, Chosen::Path(to.clone()));
    assert_eq!(run.commands(), Vec::new());
    note(&mut run, FileState::Failed(FileProblem::DiskFull));
    run.view.try_attachment_again(0, 0, ParentWindow::none());
    assert_eq!(run.commands(), [save], "to the same place");
    let effects = run.tell(ReadingEvent::File {
        file: plan(),
        state: FileState::Saved(to),
    });
    assert_eq!(effects, [Effect::Announce("Saved My plan.pdf".to_owned())]);

    // A program can be saved, a link cannot; not choosing saves nothing.
    run.view.save_attachment(0, 2, ParentWindow::none());
    run.view.save_attachment(0, 7, ParentWindow::none());
    assert_eq!(chooser(&mut run), Vec::new());
    run.view.save_attachment(0, 1, ParentWindow::none());
    let (request, _) = chooser(&mut run).remove(0);
    run.view.chosen(request, Chosen::Cancelled);
    assert_eq!(run.settle(), Vec::new());
    run.view.save_attachment(0, 0, ParentWindow::none());
    let (request, _) = chooser(&mut run).remove(0);
    run.view.chosen(request, Chosen::Failed);
    let effects = run.settle();
    assert!(notices(&effects)[0].error);
}

#[test]
fn the_log_is_told_states_and_nothing_that_was_written() {
    assert_eq!(gist(&[]), Gist::default());
    let mut run = with_files();
    run.body(1, plain("Words"));
    invite(&mut run, 1, meeting());
    run.view.answer_invitation(0, "declined");
    run.settle();
    assert_eq!(
        gist(&run.held),
        Gist {
            pane: 1,
            messages: 1,
            open: 1,
            body: "text",
            pictures_blocked: false,
            pictures_missing: String::new(),
            answer: "declined".to_owned(),
            files: "ready,program,link".to_owned(),
        }
    );
}

#[test]
fn all_files_are_saved_in_one_folder() {
    let mut run = with_files();
    run.view.save_all(0, ParentWindow::none());
    run.view.save_all(1, ParentWindow::none());
    assert_eq!(chooser(&mut run), [(1, FileChoice::SaveIn)]);
    run.view.chosen(1, Chosen::Path("/home/someone".into()));
    let expected = ReadingCommand::SaveAllAttachments {
        message: id(1),
        folder: "/home/someone".into(),
    };
    assert_eq!(run.commands(), [expected]);
    // One of them failed: trying again asks where it goes.
    note(&mut run, FileState::Failed(FileProblem::NoFolder));
    run.view.try_attachment_again(0, 0, ParentWindow::none());
    assert_eq!(chooser(&mut run).len(), 1);
    // Nothing to save.
    let mut run = Run::reading(read(1));
    run.view.save_all(0, ParentWindow::none());
    assert_eq!(run.settle(), Vec::new());
}

#[test]
fn files_that_are_not_known_are_asked_for_again() {
    let mut run = Run::reading(read(1));
    run.files(1, Vec::new(), Some(problem(ProblemReason::NoAnswer)));
    assert_eq!(notes(&run)[0].1, "failed");
    run.view.try_attachment_again(0, 0, ParentWindow::none());
    let pane = run.pane();
    let message = id(1);
    assert_eq!(run.commands(), [ReadingCommand::TryAgain { pane, message }]);
    run.view.try_attachment_again(0, 1, ParentWindow::none());
    assert_eq!(run.commands(), Vec::new());
}

// ----- Invitations -----

fn meeting() -> Invitation {
    let at = |minutes: i64| Timestamp::from_unix_millis(NOW + minutes * 60_000);
    Invitation {
        state: InvitationState::Open,
        title: "Q1 planning".to_owned(),
        time: Some(InvitationTime::Timed {
            start: at(240),
            end: at(300),
        }),
        repeats: false,
        location: "Room 4".to_owned(),
        can_answer: true,
        can_propose: true,
        answer: None,
        proposed: None,
        instead_of: None,
        progress: AnswerProgress::None,
        availability: Availability::Free,
        notes: Vec::new(),
    }
}

fn busy(title: &str) -> BusyTime {
    BusyTime {
        title: title.to_owned(),
        start: Timestamp::from_unix_millis(NOW),
        end: Timestamp::from_unix_millis(NOW + 1),
        all_day: false,
        tentative: false,
    }
}

fn invite(run: &mut Run, raw: i64, invitation: Invitation) -> Vec<Effect> {
    run.tell(ReadingEvent::Invitation {
        message: id(raw),
        invitation: Box::new(invitation),
    })
}

/// The card's value for a role.
fn card(run: &Run, role: &str) -> Cell {
    let at = INVITATION.iter().position(|name| *name == role);
    run.held[0].parts[1][0][at.expect("a role")].clone()
}

#[test]
#[allow(clippy::too_many_lines)] // One list of cards.
fn an_invitation_shows_its_card() {
    let mut run = Run::reading(read(1));
    assert_eq!(run.held[0].parts[1], Vec::<Vec<Cell>>::new());
    invite(&mut run, 1, meeting());
    assert_eq!(
        texts(&run.held[0].parts[1])[0],
        [
            "Q1 planning",
            "Thursday 17 December, 14:00–15:00 · Room 4",
            "DEC",
            "17",
            "Thu",
            "free",
            "You are free then",
            "",
            "",
        ]
    );
    assert_eq!(card(&run, "canAnswer"), Cell::Flag(true));
    // A row's cells are as many as its roles.
    assert_eq!(run.held[0].parts[1][0].len(), INVITATION.len());

    let day = Day::new(2026, 12, 17).expect("a day");
    for (change, role, words) in [
        (
            Invitation {
                time: Some(InvitationTime::AllDay {
                    first: day,
                    last: day,
                }),
                repeats: true,
                location: "\u{202E}Room\n4".to_owned(),
                ..meeting()
            },
            "when",
            "Thursday 17 December, all day · Repeats · Room 4",
        ),
        (
            Invitation {
                time: None,
                ..meeting()
            },
            "when",
            "Room 4",
        ),
        (
            Invitation {
                title: String::new(),
                ..meeting()
            },
            "title",
            "(No title)",
        ),
        (
            Invitation {
                availability: Availability::Conflicts(vec![busy("Stand-up")]),
                ..meeting()
            },
            "availabilityText",
            "Conflicts with Stand-up",
        ),
        (
            Invitation {
                availability: Availability::Conflicts(vec![busy(""), busy("a"), busy("b")]),
                ..meeting()
            },
            "availabilityText",
            "Conflicts with something in your calendar and 2 more",
        ),
        (
            Invitation {
                availability: Availability::Unknown,
                ..meeting()
            },
            "availability",
            "",
        ),
        (
            Invitation {
                state: InvitationState::OutOfDate,
                ..meeting()
            },
            "answerText",
            "A newer invitation replaced this one",
        ),
        (
            Invitation {
                state: InvitationState::NotInCalendar,
                ..meeting()
            },
            "answerText",
            "This meeting isn't in your calendar",
        ),
        (
            Invitation {
                state: InvitationState::Own,
                ..meeting()
            },
            "answerText",
            "",
        ),
    ] {
        invite(&mut run, 1, change);
        assert_eq!(card(&run, role), words.into());
    }
}

#[test]
fn an_answer_shows_at_once_and_can_be_undone() {
    let mut run = Run::reading(read(1));
    invite(&mut run, 1, meeting());
    for (name, given, words) in [
        ("accepted", InvitationAnswer::Accepted, "You accepted"),
        ("tentative", InvitationAnswer::Tentative, "You said maybe"),
        ("declined", InvitationAnswer::Declined, "You declined"),
    ] {
        run.view.answer_invitation(0, name);
        let effects = run.settle();
        assert_eq!(card(&run, "answer"), name.into());
        assert_eq!(card(&run, "answerText"), words.into());
        let send = |command| Command::Reading(command);
        assert_eq!(
            effects,
            [
                Effect::Send(send(ReadingCommand::AnswerInvitation {
                    message: id(1),
                    answer: given,
                    propose: None,
                    comment: String::new(),
                })),
                Effect::Tell(Notice {
                    text: format!("{words} “Q1 planning”"),
                    offer: Some((
                        "Undo",
                        Offer::Send(send(ReadingCommand::UndoAnswer { message: id(1) }))
                    )),
                    error: false,
                    undoable: true,
                }),
            ]
        );
    }
    // Undone: the core says how it is.
    invite(&mut run, 1, meeting());
    assert_eq!(card(&run, "answer"), "".into());
    // Another word, another row, and a meeting that takes no answer.
    run.view.answer_invitation(0, "perhaps");
    run.view.answer_invitation(1, "accepted");
    invite(
        &mut run,
        1,
        Invitation {
            can_answer: false,
            ..meeting()
        },
    );
    run.view.answer_invitation(0, "accepted");
    assert_eq!(run.settle(), Vec::new());
}

#[test]
fn an_answer_that_did_not_arrive_is_said_wherever_the_user_is() {
    for (progress, words) in [
        (
            AnswerProgress::Failed(problem(ProblemReason::NotAllowed)),
            "Couldn't send your answer “Q1 planning”. This account doesn't let",
        ),
        (
            AnswerProgress::Unknown,
            "my-mail isn't sure your answer “Q1 planning” was sent.",
        ),
    ] {
        let mut run = Run::reading(read(1));
        invite(&mut run, 1, meeting());
        run.view.answer_invitation(0, "accepted");
        run.view.select(one(2));
        run.shown(vec![read(2)]);
        let sending = Invitation {
            progress: AnswerProgress::Sending,
            ..meeting()
        };
        assert_eq!(invite(&mut run, 1, sending), Vec::new());
        let ended = Invitation {
            progress,
            ..meeting()
        };
        let effects = invite(&mut run, 1, ended.clone());
        let [notice] = notices(&effects)[..] else {
            panic!("one toast");
        };
        assert!(notice.text.starts_with(words), "{}", notice.text);
        assert!(notice.error);
        assert!(run.held[0].parts[1].is_empty(), "not on another message");
        assert!(invite(&mut run, 1, ended).is_empty(), "once");
    }
    // One that arrived is forgotten: nothing more is said of it.
    let mut run = Run::reading(read(1));
    invite(&mut run, 1, meeting());
    run.view.answer_invitation(0, "accepted");
    run.tell(ReadingEvent::AnswerSent {
        message: id(1),
        answer: InvitationAnswer::Accepted,
    });
    assert!(run.view.answered.is_empty());
}

/// Friday, for the meeting of Thursday from 14:00 to 15:00.
fn friday() -> (Timestamp, Timestamp) {
    let at = |minutes: i64| Timestamp::from_unix_millis(NOW + minutes * 60_000);
    (at(28 * 60), at(29 * 60))
}

fn proposal(answer: InvitationAnswer) -> Proposal {
    let (start, end) = friday();
    Proposal {
        message: id(1),
        answer,
        start,
        end,
        note: "Friday?".to_owned(),
    }
}

#[test]
fn a_proposal_is_an_answer_with_another_time() {
    let mut run = Run::reading(read(1));
    assert_eq!(run.view.to_propose(0), None, "nothing is known yet");
    invite(&mut run, 1, meeting());
    let Some(InvitationTime::Timed { start, end }) = meeting().time else {
        panic!("a time");
    };
    let message = id(1);
    let about = About {
        message,
        start,
        end,
    };
    assert_eq!(run.view.to_propose(0), Some(about));
    assert_eq!(run.view.to_propose(1), None);
    for (given, words) in [
        (InvitationAnswer::Tentative, "You said maybe"),
        (InvitationAnswer::Declined, "You declined"),
    ] {
        run.view.propose(proposal(given));
        let effects = run.settle();
        let words = format!("{words} and proposed Friday 18 December, 14:00–15:00");
        assert_eq!(card(&run, "answerText"), words.into());
        let undo = Command::Reading(ReadingCommand::UndoAnswer { message });
        assert_eq!(
            effects,
            [
                Effect::Send(Command::Reading(ReadingCommand::AnswerInvitation {
                    message,
                    answer: given,
                    propose: Some(friday()),
                    comment: "Friday?".to_owned(),
                })),
                Effect::Tell(Notice {
                    text: "Proposed a new time for “Q1 planning”".to_owned(),
                    offer: Some(("Undo", Offer::Send(undo))),
                    error: false,
                    undoable: true,
                }),
            ]
        );
    }
    // Another answer takes the time back at once.
    run.view.answer_invitation(0, "tentative");
    run.settle();
    assert_eq!(card(&run, "answerText"), "You said maybe".into());
    for no in [
        Invitation {
            can_propose: false,
            ..meeting()
        },
        Invitation {
            time: None,
            ..meeting()
        },
    ] {
        invite(&mut run, 1, no);
        assert_eq!(run.view.to_propose(0), None);
    }
    // Its message may be gone from the screen by then: it is sent all the same.
    run.view.select(one(2));
    run.shown(vec![read(2)]);
    run.view.propose(proposal(InvitationAnswer::Tentative));
    let effects = run.settle();
    assert_eq!(effects.len(), 2);
    assert_eq!(notices(&effects)[0].text, "Proposed a new time");
}

#[test]
fn a_proposal_that_could_not_be_sent_says_why() {
    for (reason, words) in [
        (
            ProblemReason::NoProposals,
            "Couldn't send your answer “Q1 planning”. The organiser takes no other time for this \
             meeting. You can still answer it.",
        ),
        (
            ProblemReason::ProposalPassed,
            "Couldn't send your answer “Q1 planning”. The time you proposed is over by now.",
        ),
    ] {
        // It was given before my-mail was started again, and its message is not open.
        let mut run = Run::reading(read(2));
        let waiting = Invitation {
            progress: AnswerProgress::Waiting {
                until: Timestamp::from_unix_millis(NOW),
                delayed: true,
            },
            ..meeting()
        };
        assert_eq!(invite(&mut run, 1, waiting), Vec::new());
        let failed = Invitation {
            progress: AnswerProgress::Failed(problem(reason)),
            ..meeting()
        };
        let effects = invite(&mut run, 1, failed.clone());
        assert_eq!(notices(&effects)[0].text, words);
        assert_eq!(invite(&mut run, 1, failed), Vec::new(), "once");
    }
}

#[test]
fn the_reading_pane_alone_says_how_an_answer_ends() {
    let mut window = ReadingView::of_window(PaneId(9), id(1));
    window.propose(proposal(InvitationAnswer::Tentative));
    assert!(window.answered.is_empty());
    let sending = Invitation {
        progress: AnswerProgress::Sending,
        ..meeting()
    };
    window.apply(ReadingEvent::Invitation {
        message: id(1),
        invitation: Box::new(sending),
    });
    assert!(window.answered.is_empty());
}

#[test]
fn the_time_somebody_proposes_is_said_with_the_one_it_replaces() {
    let mut run = Run::reading(read(1));
    let (start, end) = friday();
    let instead_of = meeting().time;
    for (answer, instead_of, words) in [
        (
            InvitationAnswer::Tentative,
            instead_of,
            "Said maybe and proposes this time instead of Thursday 17 December, 14:00–15:00",
        ),
        (
            InvitationAnswer::Declined,
            None,
            "Declined and proposes this time",
        ),
    ] {
        let proposed = Invitation {
            state: InvitationState::Proposal,
            time: Some(InvitationTime::Timed { start, end }),
            can_answer: false,
            can_propose: false,
            answer: Some(answer),
            instead_of,
            availability: Availability::Unknown,
            ..meeting()
        };
        invite(&mut run, 1, proposed);
        assert_eq!(
            card(&run, "when"),
            "Friday 18 December, 14:00–15:00 · Room 4".into()
        );
        assert_eq!(card(&run, "answerText"), words.into());
        assert_eq!(card(&run, "answer"), "".into(), "it is not the user's");
        assert_eq!(card(&run, "canAnswer"), Cell::Flag(false));
    }
}

#[test]
fn a_cancelled_meeting_is_taken_out_of_the_calendar() {
    let mut run = Run::reading(read(1));
    let cancelled = |in_calendar| Invitation {
        state: InvitationState::Cancelled { in_calendar },
        can_answer: false,
        ..meeting()
    };
    run.view.remove_from_calendar(0);
    invite(&mut run, 1, cancelled(true));
    assert_eq!(card(&run, "cancelled"), Cell::Flag(true));
    assert_eq!(card(&run, "canRemove"), Cell::Flag(true));
    run.view.remove_from_calendar(0);
    let message = id(1);
    assert_eq!(
        run.commands(),
        [ReadingCommand::RemoveFromCalendar { message }]
    );
    let effects = run.tell(ReadingEvent::RemoveFromCalendarFailed {
        message,
        problem: problem(ProblemReason::Offline),
    });
    assert!(
        notices(&effects)[0]
            .text
            .ends_with("You're offline. Try again when you're back online.")
    );
    invite(&mut run, 1, cancelled(false));
    assert_eq!(card(&run, "canRemove"), Cell::Flag(false));
    run.view.remove_from_calendar(0);
    assert_eq!(run.settle(), Vec::new());
}

// ----- Links -----

#[test]
fn a_link_is_opened_or_asked_about() {
    let mut run = Run::reading(read(1));
    let url = "https://someone@evil.example/login?x=1".to_owned();
    run.view.open_link(0, url.clone(), ParentWindow::none());
    run.view.open_link(3, url.clone(), ParentWindow::none());
    let (pane, message) = (run.pane(), id(1));
    let open = |confirmed| ReadingCommand::OpenLink {
        pane,
        message,
        url: url.clone(),
        confirmed,
        window: ParentWindow::none(),
    };
    assert_eq!(run.commands(), [open(false)]);
    let question = |claims: Option<&str>| ReadingEvent::LinkQuestion {
        pane,
        message,
        url: url.clone(),
        claims: claims.map(str::to_owned),
    };
    let effects = run.tell(question(Some("bank.example")));
    assert_eq!(
        notices(&effects),
        [&Notice {
            text: "This link says bank.example but goes to evil.example.".to_owned(),
            offer: Some(("Open anyway", Offer::Send(Command::Reading(open(true))))),
            error: true,
            undoable: false,
        }]
    );
    let effects = run.tell(question(None));
    assert_eq!(notices(&effects)[0].text, "This link goes to evil.example.");
    let effects = run.tell(ReadingEvent::LinkFailed {
        pane,
        message,
        url: url.clone(),
    });
    assert_eq!(
        notices(&effects)[0].offer,
        Some(("Copy the link", Offer::Copy(url.clone())))
    );
}

#[test]
fn the_place_of_a_link_is_its_host() {
    for (url, place) in [
        ("https://example.com", "example.com"),
        ("https://example.com:8443/a@b", "example.com:8443"),
        ("http://bank.example@evil.example/", "evil.example"),
        ("https://evil.example?bank.example", "evil.example"),
        ("https://evil.example#@bank.example", "evil.example"),
        ("mailto:sam@example.org?subject=x", "sam@example.org"),
        ("nothing", "nothing"),
    ] {
        assert_eq!(words::place(url), place, "{url}");
    }
}

// ----- For a screen reader -----

fn aloud(run: &Run) -> String {
    run.view.aloud(&run.held).text().to_owned()
}

/// What the view asks to have collected.
fn wanted(run: &mut Run) -> Vec<Wanted> {
    run.view.collect_aloud();
    let effects = run.view.take_effects();
    let wanted = effects.into_iter().filter_map(|effect| match effect {
        Effect::Collect(wanted) => Some(wanted),
        _ => None,
    });
    wanted.flatten().collect()
}

/// Collects it at once, as the thread for it does.
fn collect(run: &mut Run) {
    for one in wanted(run) {
        let aloud = one.read().expect("it is shown");
        run.view.collected(&one, aloud);
    }
}

fn between(text: &str) -> String {
    format!("Message text begins, amber.\n{text}\nMessage text ends, amber.")
}

#[test]
fn a_message_is_one_text_for_a_screen_reader() {
    let mut run = Run::reading(read(1));
    let from = format!(
        "{}, {}, {}",
        run.held[0].sender, run.held[0].address, run.held[0].summary
    );
    assert_eq!(aloud(&run), format!("{from}\nGetting this message\u{2026}"));
    run.body(1, plain("Hello\n\nBye"));
    assert_eq!(aloud(&run), format!("{from}\n{}", between("Hello\nBye")));
    run.body(1, BodyState::Error(problem(ProblemReason::NotFound)));
    assert_eq!(
        aloud(&run),
        format!("{from}\nCouldn't load this message.\nIt isn't in the mailbox any more.")
    );
    for (body, words) in [
        (
            BodyState::Offline,
            "This message isn't on this computer yet. It will load when you're back online.",
        ),
        (
            BodyState::Gone,
            "This message was moved or deleted in another app.",
        ),
    ] {
        run.body(1, body);
        assert_eq!(aloud(&run), format!("{from}\n{words}"));
    }

    // What stands above the body, and an HTML body as it is seen.
    invite(&mut run, 1, meeting());
    run.files(
        1,
        vec![
            file(1, "a.pdf", 1, FileKind::File),
            file(1, "b.sh", 1, FileKind::Program),
        ],
        None,
    );
    let markup = "<p hidden>Secret</p><ul><li>One <a href=https://example.com>link</a></ul>";
    run.body(1, html(markup, RemotePictures::Blocked));
    assert!(aloud(&run).ends_with("\nGetting this message\u{2026}"));
    collect(&mut run);
    let text = aloud(&run);
    let lines: Vec<&str> = text.lines().skip(1).collect();
    let when = "Invitation: Q1 planning. ";
    assert!(lines[0].starts_with(when) && lines[0].ends_with("You are free then"));
    assert_eq!(
        lines[1..],
        [
            "Pictures blocked to protect your privacy.",
            "2 files: a.pdf, b.sh",
            "Message text begins, amber.",
            "\u{2022} One link",
            "Message text ends, amber."
        ]
    );
    // The next body is read once it is known, and until then the one before.
    run.body(1, html("<p>Other", RemotePictures::None));
    assert!(aloud(&run).contains("One link"));
    collect(&mut run);
    assert!(aloud(&run).ends_with(&format!("\n2 files: a.pdf, b.sh\n{}", between("Other"))));
    // Not when there is none any more.
    run.body(1, BodyState::Gone);
    run.body(1, html("<p>Third", RemotePictures::None));
    assert!(aloud(&run).ends_with("\nGetting this message\u{2026}"));
}

#[test]
fn pictures_without_room_are_said_after_the_blocked_ones() {
    use base64::Engine as _;
    let mut run = Run::reading(read(1));
    let left_out = |markup: &str, pictures| {
        let BodyState::Html(mut html) = html(markup, pictures) else {
            unreachable!()
        };
        html.parts_left_out = true;
        BodyState::Html(html)
    };
    let sentence = "\nSome pictures are not shown because there are too many.";
    let missing = |run: &Run| (run.held[0].pictures_blocked, run.held[0].pictures_missing);

    // As files, and only once nothing is blocked.
    run.body(1, left_out("<p>a", RemotePictures::Blocked));
    assert_eq!(missing(&run), (true, ""));
    assert!(!aloud(&run).contains(sentence));
    run.body(1, left_out("<p>a", RemotePictures::Allowed));
    assert_eq!(missing(&run), (false, "files"));
    assert!(aloud(&run).contains(&format!("{sentence} They are among the files.\n")));

    // What the view says goes first, for as long as it is this page.
    let page = run.held[0].page.clone();
    let mut told = |page: &str, missing| {
        run.view.pictures_missing(page, missing);
        run.settle();
        run.held[0].pictures_missing
    };
    assert_eq!(told("page-of-another", Missing::Askable), "files");
    assert_eq!(told(&page, Missing::Askable), "askable");
    assert_eq!(told(&page, Missing::TooMany), "full");
    assert_eq!(told(&page, Missing::Nothing), "files");
    assert_eq!(told(&page, Missing::TooMany), "full");
    assert!(aloud(&run).contains(&format!("{sentence}\n")));
    run.body(1, html("<p>b", RemotePictures::None));
    assert_eq!(missing(&run), (false, ""));

    // Pictures inside the HTML are among no files.
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend([8000_u32.to_be_bytes(), 8000_u32.to_be_bytes()].concat());
    let picture = base64::engine::general_purpose::STANDARD.encode(bytes);
    let many = format!("<img src=\"data:image/png;base64,{picture}\">").repeat(3);
    run.body(1, left_out(&many, RemotePictures::None));
    assert_eq!(missing(&run), (false, "full"));
}

#[test]
fn what_messages_say_is_collected_once_and_only_when_it_is_asked_for() {
    let mut run = Run::reading(read(1));
    assert_eq!(wanted(&mut run), [], "there is no body yet");
    let effects = run.body(1, html("<p>Hello", RemotePictures::None));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Collect(_))),
        "without a screen reader nothing is collected"
    );
    let first = wanted(&mut run);
    assert_eq!(first.len(), 1);
    assert_eq!(wanted(&mut run), [], "asked once");
    let hello = first[0].read().expect("it is shown");
    assert_eq!(hello.text, "Hello");

    // It has another body meanwhile: the answer is late.
    run.body(1, html("<p>Other", RemotePictures::None));
    run.view.collected(&first[0], hello.clone());
    assert!(aloud(&run).ends_with("Getting this message\u{2026}"));
    let second = wanted(&mut run);
    assert_ne!(first, second);

    // Another message is open: the answer is late again, and what was not begun is not read at all.
    run.view.select(one(2));
    run.shown(vec![read(2)]);
    run.body(2, plain("Two"));
    run.view.collected(&second[0], hello);
    assert!(aloud(&run).ends_with(&between("Two")));
    assert!(!aloud(&run).contains("Hello"));
    assert_eq!(wanted(&mut run), [], "a plain text is there already");
}

#[test]
fn a_false_name_is_read_aloud() {
    let mut message = read(1);
    message.name_claims = Some("boss@example.com".to_owned());
    let run = Run::reading(message);
    assert!(aloud(&run).contains("\nThis name doesn't match the sender's address.\n"));
}

#[test]
fn a_conversation_is_read_aloud_from_top_to_bottom() {
    let mut run = Run::new();
    run.view.select(talk());
    let shown = folded(&run);
    run.tell(ReadingEvent::Shown(shown));
    run.body(1, plain("First"));
    run.body(2, plain("Second"));
    let text = run.view.aloud(&run.held);
    let place = |words: &str| text.text().find(words).expect("it is read");
    let order = [
        place("First"),
        place("Second"),
        place(&run.held[2].more),
        place(&run.held[3].spoken_name),
    ];
    assert!(order.is_sorted(), "{order:?}");
    // It is all in the letters of one byte before the line, so places are the same for Qt.
    assert_eq!(text.place(order[0]).map(|(row, _)| row), Some(0));
    assert_eq!(text.place(usize::MAX).map(|(row, _)| row), Some(3));
}

#[test]
fn a_body_of_any_length_is_read_as_far_as_there_is_room() {
    let mut run = Run::reading(read(1));
    let words = "\u{e9}".repeat(600_000);
    run.body(1, plain(&words));
    let text = aloud(&run);
    assert!(
        text.ends_with(
            "\u{e9}\nMessage text ends, amber.\nThis is too long to read here to its end."
        )
    );
    assert!(
        text.len() < 204_000 && text.len() > 199_000,
        "{}",
        text.len()
    );
    // An HTML body too.
    run.body(1, html(&words, RemotePictures::None));
    collect(&mut run);
    let text = aloud(&run);
    assert!(text.ends_with("\nThis is too long to read here to its end."));
    assert!(
        text.len() < 204_000 && text.len() > 199_000,
        "{}",
        text.len()
    );
}
