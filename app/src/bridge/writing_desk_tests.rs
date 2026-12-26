use my_mail_core::contacts::SuggestedDirectory;
use my_mail_core::writing::{
    AboutMeeting, AccountSignatures, Candidate, FailureReason, FileFault, FileProgress, HiddenFate,
    HiddenPeople, MailTask, MeetingMailKind, SignatureRow, SuggestedGroup, Suggestion, Whom,
};
use my_mail_core::{
    AccountKind, AccountSummary, ClaimedAddress, DisplayName, InvitationAnswer, Mailbox, Picture,
    SafeFileName,
};

use super::super::mail_data::tests::account;
use super::super::part_missing::SENTENCE;
use super::super::when::tests::calendar;
use super::*;

const NOW: i64 = 1_797_325_200_000;

fn message(id: i64) -> MessageId {
    MessageId::from_raw(id).expect("a message's id")
}

fn draft(id: i64) -> DraftId {
    DraftId::from_raw(id).expect("a draft's id")
}

fn list(text: &str) -> RecipientList {
    let mut list = RecipientList::new();
    list.add_text(text);
    list
}

fn problem(reason: ProblemReason) -> Problem {
    Problem {
        reason,
        details: String::new(),
    }
}

fn picture() -> Picture {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend(4_u32.to_be_bytes());
    bytes.extend(3_u32.to_be_bytes());
    Picture::read(bytes).expect("a small picture")
}

fn file(id: i64, name: &str, progress: FileProgress) -> FileRow {
    FileRow {
        id,
        name: SafeFileName::new(name),
        size: 1 << 20,
        progress,
        hidden: None,
    }
}

/// A desk with two accounts and two signatures, and what it did.
struct Bench {
    desk: Desk,
    work: AccountSummary,
    home: AccountSummary,
    /// Of which texts of the next mail a part is missing.
    missing: Missing,
}

impl Bench {
    fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let mut desk = Desk::default();
        desk.apply(&Event::Accounts(vec![work.clone(), home.clone()]));
        let mut bench = Self {
            desk,
            work,
            home,
            missing: Missing::default(),
        };
        bench.hear(WritingEvent::Signatures(Signatures {
            all: [(1, "Work"), (2, "Short")]
                .map(|(id, name)| SignatureRow {
                    id: SignatureId(id),
                    name: name.to_owned(),
                    html: String::new(),
                    is_missing: false,
                })
                .to_vec(),
            choices: vec![AccountSignatures {
                account: bench.work.id,
                for_new: Some(SignatureId(1)),
                for_replies: Some(SignatureId(2)),
            }],
        }));
        bench
    }

    fn hear(&mut self, event: WritingEvent) {
        self.desk.apply(&Event::Writing(event));
    }

    /// What it sends, but nothing else it does.
    fn sent(&mut self) -> Vec<WritingCommand> {
        let effects = self.desk.take_effects().into_iter();
        effects
            .filter_map(|effect| match effect {
                Effect::Send(Command::Writing(command)) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn told(&mut self) -> Told {
        let told: Vec<Told> = (self.desk.take_effects().into_iter())
            .filter_map(|effect| match effect {
                Effect::Tell(told) => Some(told),
                _ => None,
            })
            .collect();
        assert_eq!(told.len(), 1, "one toast");
        told.into_iter().next().expect("a toast")
    }

    /// The number of the mail the desk asks to open now.
    fn opening(&mut self) -> (ComposeId, Start) {
        let sent = self.sent();
        let opened = sent.into_iter().find_map(|command| match command {
            WritingCommand::Open { compose, start } => Some((compose, start)),
            _ => None,
        });
        opened.expect("something opens")
    }

    fn state(&self, compose: ComposeId, kind: DraftKind) -> DraftState {
        DraftState {
            compose,
            draft: None,
            kind,
            account: self.work.id,
            subject: String::new(),
            to: RecipientList::new(),
            cc: RecipientList::new(),
            bcc: RecipientList::new(),
            signature: ShownSignature::Kept(SignatureId(1)),
            has_quote: kind != DraftKind::New,
            files: Vec::new(),
            copying: Vec::new(),
            save: SaveState::Nothing,
            audience: None,
            is_ascii_only: false,
            protection: WritingProtection::default(),
        }
    }

    fn arrives(&mut self, state: DraftState) {
        self.hear(WritingEvent::Opened(Box::new(Content {
            compose: state.compose,
            kind: state.kind,
            body: "<p>Hello</p>".to_owned(),
            signature: "<p>Alex</p>".to_owned(),
            quote: "<p>Before</p>".to_owned(),
            quote_from: "Tom Becker".to_owned(),
            quote_at: Some(Timestamp::from_unix_millis(NOW)),
            is_copy: self.missing.text,
            missing: self.missing,
        })));
        self.hear(WritingEvent::State(Box::new(state)));
    }

    /// A new mail in its window.
    fn new_mail(&mut self) -> ComposeId {
        self.desk.write(None);
        let (id, start) = self.opening();
        assert_eq!(start, Start::New { account: None });
        self.arrives(self.state(id, DraftKind::New));
        self.desk.take_effects();
        id
    }

    /// An answer to `at`, above it.
    fn reply(&mut self, at: i64) -> ComposeId {
        self.desk.read(Some(ReadingTarget::Message(message(at))));
        self.desk.answer(message(at), AnswerKind::Reply, None);
        let (id, _) = self.opening();
        self.arrives(self.state(id, DraftKind::Reply));
        self.desk.take_effects();
        id
    }

    fn face(&self, id: ComposeId) -> Face {
        self.desk.face(id, &calendar(NOW)).expect("an open mail")
    }

    fn closed(&mut self, compose: ComposeId, how: Closed) {
        self.hear(WritingEvent::Closed { compose, how });
    }
}

#[test]
fn a_new_mail_gets_a_window_when_the_core_has_it() {
    let mut bench = Bench::new();
    bench.desk.write(Some(bench.home.id));
    let (id, start) = bench.opening();
    let account = Some(bench.home.id);
    assert_eq!(start, Start::New { account });
    assert!(bench.desk.windows().is_empty(), "nothing to show yet");
    bench.arrives(bench.state(id, DraftKind::New));
    assert_eq!(bench.desk.windows(), [id]);
    assert_eq!(bench.desk.inline(), None);
    let face = bench.face(id);
    assert_eq!(face.kind, "new");
    assert_eq!(
        face.account_names,
        ["Work · Microsoft 365", "Personal · Outlook.com"]
    );
    assert_eq!((face.account, face.signature), (0, 0));
    assert_eq!(face.signature_names, ["Work", "Short"]);
    assert!(face.has_signature && !face.has_quote && !face.cc_shown && !face.bcc_shown);
}

#[test]
fn an_answer_is_written_above_what_is_read_and_a_forward_in_a_window() {
    let mut bench = Bench::new();
    let reply = bench.reply(7);
    assert_eq!(bench.desk.inline(), Some(reply));
    assert_eq!(bench.desk.windows(), [] as [ComposeId; 0]);
    assert_eq!(
        bench.face(reply).quote_intro,
        "On Tuesday 15 December 2026, 09:00, Tom Becker wrote:"
    );
    bench.desk.answer(message(7), AnswerKind::Forward, None);
    let (forward, _) = bench.opening();
    bench.arrives(bench.state(forward, DraftKind::Forward));
    assert_eq!(bench.desk.windows(), [forward]);
    assert_eq!(bench.desk.inline(), Some(reply));
    bench.desk.pop_out(reply);
    assert_eq!(bench.desk.inline(), None);
    assert_eq!(bench.desk.windows(), [reply, forward]);
}

#[test]
fn the_same_answer_twice_is_one_and_another_kind_replaces_an_empty_one() {
    let mut bench = Bench::new();
    bench.desk.read(Some(ReadingTarget::Message(message(7))));
    bench.desk.answer(message(7), AnswerKind::Reply, None);
    let (id, _) = bench.opening();
    bench.desk.answer(message(7), AnswerKind::Reply, None);
    assert_eq!(bench.desk.take_effects(), [], "it is on its way");
    bench.arrives(bench.state(id, DraftKind::Reply));
    assert_eq!(bench.desk.take_effects(), [Effect::Raise(id)]);
    bench.desk.answer(message(7), AnswerKind::Reply, None);
    assert_eq!(bench.desk.take_effects(), [Effect::Raise(id)]);

    bench.desk.answer(message(7), AnswerKind::ReplyAll, None);
    let sent = bench.sent();
    assert_eq!(
        sent[0],
        WritingCommand::Close {
            compose: id,
            lose: false
        }
    );
    let WritingCommand::Open { compose: all, .. } = sent[1] else {
        panic!("the other answer opens");
    };
    bench.closed(id, Closed::Nothing);
    bench.arrives(bench.state(all, DraftKind::ReplyAll));
    assert_eq!(bench.desk.inline(), Some(all));

    // Something is written in it: it stays, and the other one gets a window.
    bench.desk.edited(all, Part::Body);
    bench.desk.take_effects();
    bench.desk.answer(message(7), AnswerKind::Reply, None);
    let (third, _) = bench.opening();
    bench.arrives(bench.state(third, DraftKind::Reply));
    assert_eq!(bench.desk.inline(), Some(all));
    assert_eq!(bench.desk.windows(), [third]);
}

#[test]
fn a_written_answer_waits_where_it_was_and_an_empty_one_goes() {
    let mut bench = Bench::new();
    let id = bench.reply(7);
    bench.desk.edited(id, Part::Body);
    bench.desk.take_effects();
    bench.desk.read(Some(ReadingTarget::Message(message(8))));
    assert_eq!(
        bench.desk.take_effects(),
        [Effect::Settle(id), Effect::Then(Later::Left, id)],
        "its text is asked for before it leaves"
    );
    bench.desk.then(Later::Left, id);
    assert_eq!(bench.desk.take_effects(), [], "it is not closed");
    assert_eq!(bench.desk.inline(), None);
    bench.desk.read(Some(ReadingTarget::Message(message(7))));
    assert_eq!(bench.desk.inline(), Some(id), "it is there again");

    let mut bench = Bench::new();
    let id = bench.reply(7);
    bench.desk.read(None);
    bench.desk.take_effects();
    bench.desk.then(Later::Left, id);
    let close = WritingCommand::Close {
        compose: id,
        lose: false,
    };
    assert_eq!(bench.sent(), [close]);
}

#[test]
fn an_answer_that_comes_after_its_message_left_is_not_shown() {
    let mut bench = Bench::new();
    bench.desk.read(Some(ReadingTarget::Message(message(7))));
    bench.desk.answer(message(7), AnswerKind::Reply, None);
    let (id, _) = bench.opening();
    bench.desk.read(Some(ReadingTarget::Message(message(8))));
    assert_eq!(
        bench.sent(),
        [WritingCommand::Close {
            compose: id,
            lose: false
        }]
    );
    bench.arrives(bench.state(id, DraftKind::Reply));
    assert_eq!(bench.desk.inline(), None);
    assert_eq!(bench.desk.windows(), [] as [ComposeId; 0]);
}

#[test]
fn what_was_not_opened_is_said_and_what_is_open_already_comes_forward() {
    let mut bench = Bench::new();
    bench.desk.go_on(message(3));
    let (id, start) = bench.opening();
    assert_eq!(start, Start::Message(message(3)));
    bench.hear(WritingEvent::NotOpened {
        compose: id,
        problem: problem(ProblemReason::Offline),
    });
    let told = bench.told();
    assert!(told.error);
    assert_eq!(
        told.text,
        "Couldn't open the draft. You're offline. Try again when you're back online."
    );

    let open = bench.new_mail();
    bench.desk.go_on(message(3));
    let (compose, _) = bench.opening();
    bench.hear(WritingEvent::Raise { compose, open });
    assert_eq!(bench.desk.take_effects(), [Effect::Raise(open)]);
    // An answer that waits above another message gets a window to come forward in.
    let reply = bench.reply(7);
    bench.desk.edited(reply, Part::Body);
    bench.desk.read(None);
    bench.desk.take_effects();
    bench.hear(WritingEvent::Raise {
        compose,
        open: reply,
    });
    assert_eq!(bench.desk.windows(), [open, reply]);
}

#[test]
fn the_texts_are_given_once_and_only_those_that_changed() {
    let mut bench = Bench::new();
    let id = bench.reply(7);
    let texts = || ["<p>New</p>", "<p>Sig</p>", "<p>Old</p>"].map(str::to_owned);
    bench.desk.content(id, texts());
    assert_eq!(bench.sent(), [], "nothing changed: opening is not writing");
    bench.desk.edited(id, Part::Body);
    assert_eq!(bench.sent(), [WritingCommand::Edited { compose: id }]);
    bench.desk.content(id, texts());
    assert_eq!(
        bench.sent(),
        [WritingCommand::Content {
            compose: id,
            body: "<p>New</p>".to_owned(),
            signature: None,
            quote: None,
        }]
    );
    bench.desk.content(id, texts());
    assert_eq!(bench.sent(), []);
    // The core asks: it gets them, and the signature too now that it was changed.
    bench.desk.edited(id, Part::Signature);
    bench.sent();
    bench.hear(WritingEvent::ContentWanted { compose: id });
    assert_eq!(
        bench.desk.take_effects(),
        [Effect::Signal(id, Signal::Wanted)]
    );
    bench.desk.content(id, texts());
    let sent = bench.sent();
    let [
        WritingCommand::Content {
            signature, quote, ..
        },
    ] = &sent[..]
    else {
        panic!("the texts");
    };
    assert_eq!(signature.as_deref(), Some("<p>Sig</p>"));
    assert_eq!(*quote, None);
    // A window of its own is a new editor: it starts with what was written, not with what was opened.
    bench.desk.pop_out(id);
    assert!(bench.desk.html(id, Part::Body).contains("New"));
    assert_eq!(bench.desk.html(id, Part::Quote), "<p>Before</p>");
}

#[test]
fn what_is_typed_counts_at_once_and_an_old_answer_does_not_undo_it() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.set_subject(id, "R".to_owned());
    bench.desk.set_subject(id, "Re".to_owned());
    bench.desk.set_subject(id, "Rep ".to_owned());
    let mut state = bench.state(id, DraftKind::New);
    state.subject = "R".to_owned();
    bench.hear(WritingEvent::State(Box::new(state.clone())));
    assert_eq!(bench.face(id).subject, "Rep ");
    state.subject = "Rep".to_owned();
    bench.hear(WritingEvent::State(Box::new(state.clone())));
    assert_eq!(bench.face(id).subject, "Rep ", "the space may go on");
    // It changed elsewhere.
    state.subject = "Another".to_owned();
    bench.hear(WritingEvent::State(Box::new(state)));
    assert_eq!(bench.face(id).subject, "Another");
}

#[test]
fn recipients_are_taken_as_they_end_and_come_back_as_text() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    assert_eq!(bench.desk.typed(id, Field::To, "sam@exa"), "sam@exa");
    assert_eq!(bench.sent(), []);
    let rest = bench
        .desk
        .typed(id, Field::To, "Sam Lee <sam@example.com>, ai");
    assert_eq!(rest, "ai");
    assert_eq!(bench.sent().len(), 1);
    bench.desk.add(id, Field::To, "not an address");
    bench.desk.add(id, Field::To, "  ");
    let entries = bench.desk.entries(id, Field::To).expect("the field");
    assert_eq!(entries.len(), 2);
    bench.sent();
    let text = bench.desk.remove(id, Field::To, 0);
    assert_eq!(text, "Sam Lee <sam@example.com>");
    assert_eq!(bench.desk.remove(id, Field::To, 9), "");
    assert_eq!(bench.sent().len(), 1);
    bench.desk.show_field(id, Field::Bcc);
    assert!(bench.face(id).bcc_shown);
    // A state from before these changes takes nothing back.
    let before = bench.state(id, DraftKind::New);
    bench.hear(WritingEvent::State(Box::new(before)));
    assert_eq!(
        bench.desk.entries(id, Field::To).map(|all| all.len()),
        Some(1)
    );
}

#[test]
fn suggestions_are_for_what_is_typed_now() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let person = Candidate::Person(Suggestion {
        person: list("Priya Nair <priya@example.com>")
            .recipients()
            .next()
            .cloned()
            .expect("a person"),
        name_marks: vec![(0, 2)],
        address_marks: Vec::new(),
    });
    let answer = |text: &str| WritingEvent::Suggestions {
        compose: id,
        field: Field::Cc,
        text: text.to_owned(),
        whom: Whom {
            candidates: vec![person.clone()],
            directories: Vec::new(),
        },
    };
    let count = |bench: &Bench| bench.desk.suggestions(id).map(|all| all.len());
    assert!(!bench.desk.is_asked(id));
    bench.desk.suggest(id, Field::Cc, "p");
    bench.desk.suggest(id, Field::Cc, "pr");
    assert!(bench.desk.is_asked(id));
    bench.hear(answer("p"));
    assert_eq!(count(&bench), Some(0));
    bench.hear(answer("pr"));
    assert_eq!(count(&bench), Some(1));
    bench.sent();
    bench.desk.accept(id, 99);
    assert_eq!(bench.sent(), []);
    bench.desk.accept(id, 0);
    assert_eq!(bench.sent().len(), 1);
    assert_eq!(
        bench.desk.entries(id, Field::Cc).map(|all| all.len()),
        Some(1)
    );
    assert_eq!(count(&bench), Some(0));
    bench.desk.suggest(id, Field::Cc, " ");
    assert_eq!(bench.sent(), []);
    // Nobody is left for another field.
    bench.desk.suggest(id, Field::Cc, "pr");
    bench.hear(answer("pr"));
    bench.desk.suggest(id, Field::Bcc, "pr");
    assert_eq!(count(&bench), Some(0));
}

/// A group of the contacts with these in it.
fn team(people: &str) -> RecipientGroup {
    let id = ContactGroupId::from_raw(4).expect("a number");
    let people: Vec<Recipient> = list(people).recipients().cloned().collect();
    RecipientGroup::new(id, "Platform team", people, Vec::new())
}

/// What is suggested for "pl": the group, and the directory of "Work".
fn suggest_team(bench: &mut Bench, id: ComposeId, group: &RecipientGroup) {
    bench.desk.suggest(id, Field::To, "pl");
    let account = bench.work.id;
    bench.hear(WritingEvent::Suggestions {
        compose: id,
        field: Field::To,
        text: "pl".to_owned(),
        whom: Whom {
            candidates: vec![Candidate::Group(SuggestedGroup {
                group: group.clone(),
                account,
                name_marks: Vec::new(),
            })],
            directories: vec![SuggestedDirectory {
                account,
                name: "Example Ltd".to_owned(),
                needs_permission: true,
            }],
        },
    });
    bench.desk.take_effects();
}

#[test]
fn a_group_is_one_entry_that_somebody_can_be_left_out_of() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let group = team("ann@example.com, ben@example.com");
    suggest_team(&mut bench, id, &group);
    bench.desk.accept(id, 0);
    let entries = |bench: &Bench| {
        let entries = bench.desk.entries(id, Field::To).expect("an open mail");
        entries
            .into_iter()
            .map(|(entry, _)| entry)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        bench.sent(),
        [WritingCommand::AddGroup {
            compose: id,
            field: Field::To,
            group: group.clone(),
        }]
    );
    assert_eq!(entries(&bench), [RecipientEntry::Group(group.clone())]);
    // The same one again is no second chip.
    suggest_team(&mut bench, id, &group);
    bench.desk.accept(id, 0);
    assert_eq!(bench.sent(), []);

    let (chosen, menu) = bench.desk.group_menu(id, Field::To, 0).expect("a menu");
    assert_eq!((chosen, menu.len()), (group.id(), 4));
    assert!(bench.desk.group_menu(id, Field::To, 1).is_none());
    assert!(!bench.desk.run_group(id, Field::Cc, chosen, "show-people"));
    assert!(!bench.desk.run_group(id, Field::To, chosen, "archive"));
    assert!(bench.desk.run_group(id, Field::To, chosen, "show-people"));
    assert!(!bench.desk.leave_out(id), "they are only shown");
    assert!(bench.desk.run_group(id, Field::To, chosen, "leave-out"));
    bench.desk.change_chip_people(id, |view| view.toggle(1));
    assert!(bench.desk.leave_out(id));
    assert!(bench.desk.chip_people(id).is_none());
    assert_eq!(
        bench.sent(),
        [WritingCommand::LeaveOut {
            compose: id,
            field: Field::To,
            group: chosen,
            left_out: vec!["ben@example.com".parse().expect("an address")],
        }]
    );
    let left = entries(&bench);
    let [RecipientEntry::Group(left)] = left.as_slice() else {
        panic!("{left:?}");
    };
    assert_eq!((left.people().len(), left.left_out().len()), (1, 1));

    assert!(!bench.desk.run_group(id, Field::To, chosen, "open-group"));
    assert_eq!(bench.desk.take_effects(), [Effect::Group(chosen)]);
    bench.desk.run_group(id, Field::To, chosen, "show-people");
    bench.desk.close_chip_people(id);
    assert!(bench.desk.chip_people(id).is_none());
    assert!(!bench.desk.run_group(id, Field::To, chosen, "remove"));
    assert_eq!(entries(&bench), []);
    assert_eq!(bench.sent().len(), 1);
    // Its chip has gone since the menu opened.
    assert!(!bench.desk.run_group(id, Field::To, chosen, "show-people"));
}

#[test]
fn a_directory_is_asked_from_the_mail_and_not_after_it() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    suggest_team(&mut bench, id, &team("ann@example.com"));
    bench.desk.accept(id, 1);
    let effects = bench.desk.take_effects();
    let [Effect::Allow(attempt, account)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(*account, bench.work.id);
    let lines = bench.desk.suggestions(id).expect("an open mail");
    assert_eq!(lines[1].kind, "searching", "the list stays");
    let cancelled = Effect::Send(Command::CancelSignIn { attempt: *attempt });
    // The browser is not waited for once the mail is closed.
    bench.closed(id, Closed::Nothing);
    assert!(bench.desk.take_effects().contains(&cancelled));
}

#[test]
fn what_stops_the_sending_is_said_where_it_is() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.send_mail(id, false);
    let send = WritingCommand::Send {
        compose: id,
        anyway: false,
    };
    assert_eq!(bench.sent(), [send]);
    bench.hear(WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::NoRecipient,
    });
    let face = bench.face(id);
    assert_eq!(face.problem_field, "to");
    assert_eq!(face.problem_text, "Add at least one recipient.");
    assert_eq!(face.ask_kind, "");
    bench.desk.add(id, Field::Bcc, "nobody");
    assert_eq!(bench.face(id).problem_text, "", "it is being put right");
    bench.hear(WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::InvalidRecipient {
            field: Field::Bcc,
            index: 0,
        },
    });
    let face = bench.face(id);
    assert_eq!(face.problem_field, "bcc");
    assert_eq!(
        face.problem_text,
        "Fix or remove “nobody”. It isn't a full address."
    );
    bench.hear(WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::TooLong,
    });
    let face = bench.face(id);
    assert_eq!((face.ask_kind, &*face.ask_action), ("stopped", ""));
    bench.hear(WritingEvent::PictureRefused { compose: id });
    assert_eq!(
        bench.face(id).ask_text,
        "This picture can't be shown in a message."
    );
}

#[test]
fn a_file_that_failed_can_be_removed_from_the_question() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let mut state = bench.state(id, DraftKind::New);
    let failed = FileProgress::Failed(FileFault::Unreadable);
    state.files = vec![
        file(4, "notes.txt", FileProgress::Ready),
        file(5, "plan.pdf", failed),
    ];
    bench.hear(WritingEvent::State(Box::new(state)));
    let blocked = WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::File { file: 5 },
    };
    bench.hear(blocked.clone());
    let face = bench.face(id);
    assert_eq!(
        (face.ask_kind, &*face.ask_action),
        ("file", "Remove the file")
    );
    assert!(face.ask_text.starts_with("plan.pdf "));
    // Writing on does not answer it.
    bench.desk.set_subject(id, "Plan".to_owned());
    bench.sent();
    assert_eq!(bench.face(id).ask_kind, "file");
    assert!(!bench.desk.answer_ask(id, false));
    let remove = WritingCommand::RemoveFile {
        compose: id,
        file: 5,
    };
    assert_eq!(bench.sent(), [remove]);
    assert_eq!(bench.face(id).ask_kind, "");
    bench.hear(blocked);
    bench.desk.try_file_again(id, 1);
    let again = WritingCommand::TryFileAgain {
        compose: id,
        file: 5,
    };
    assert_eq!(bench.sent(), [again]);
    assert_eq!(bench.face(id).ask_kind, "");
}

fn naming(id: i64, fate: HiddenFate) -> FileRow {
    FileRow {
        hidden: Some(HiddenPeople { count: 2, fate }),
        ..file(id, "offer.eml", FileProgress::Ready)
    }
}

/// A mail with these files.
fn with_files(bench: &mut Bench, files: Vec<FileRow>) -> ComposeId {
    let id = bench.new_mail();
    let mut state = bench.state(id, DraftKind::New);
    state.files = files;
    bench.hear(WritingEvent::State(Box::new(state)));
    bench.desk.take_effects();
    id
}

#[test]
fn people_in_the_bcc_of_a_file_are_asked_about_at_once() {
    let mut bench = Bench::new();
    let id = with_files(&mut bench, vec![naming(4, HiddenFate::Asks)]);
    let bar = bench.face(id).hidden_bar;
    assert_eq!((bar.lead, bar.take), ("", "Take them out"));
    bench.desk.act_on_hidden(id, HiddenAct::Take);
    let take = WritingCommand::TakeHiddenOut {
        compose: id,
        send: false,
    };
    assert_eq!(bench.sent(), [take]);
    assert!(!bench.face(id).held, "writing goes on");
    bench.desk.act_on_hidden(id, HiddenAct::Leave);
    let leave = WritingCommand::LeaveHiddenIn {
        compose: id,
        send: false,
    };
    assert_eq!(bench.sent(), [leave]);

    let mut state = bench.state(id, DraftKind::New);
    state.files = vec![naming(5, HiddenFate::TakenOut)];
    bench.hear(WritingEvent::State(Box::new(state)));
    bench.hear(WritingEvent::HiddenTakenOut {
        compose: id,
        files: 1,
    });
    let told = bench.told();
    assert!(!told.error && told.text.starts_with("Took Bcc out of the copy"));
    assert_eq!(bench.face(id).hidden_bar, HiddenBar::default());
    // The button of a bar that is gone does nothing.
    for act in ["take", "leave", "remove", "show"] {
        bench.desk.act_on_hidden(id, HiddenAct::of(act).unwrap());
    }
    assert_eq!(bench.sent(), []);
    assert_eq!(HiddenAct::of("send"), None);
}

/// A mail to these at a server that is known not to take letters outside ASCII before the `@`.
fn at_an_old_server(bench: &mut Bench, to: RecipientList) -> ComposeId {
    let id = bench.new_mail();
    let mut state = bench.state(id, DraftKind::New);
    (state.to, state.is_ascii_only) = (to, true);
    bench.hear(WritingEvent::State(Box::new(state)));
    bench.desk.take_effects();
    id
}

#[test]
fn an_address_the_server_cannot_take_is_said_while_writing_and_send_stops_there() {
    let mut bench = Bench::new();
    let mut to = RecipientList::new();
    to.add_text("ann@example.com, jörg@example.net, zoë@example.org");
    let id = at_an_old_server(&mut bench, to);
    let face = bench.face(id);
    assert_eq!(
        (face.ask_kind, &*face.ask_action),
        ("address", "Remove the address")
    );
    assert!(
        face.ask_text.ends_with(
            " can't send to jörg@example.net: it doesn't take the letter “ö” in an address."
        ),
        "{}",
        face.ask_text
    );
    let marks = |bench: &Bench| {
        let entries = bench.desk.entries(id, Field::To).expect("the field");
        entries
            .iter()
            .map(|(_, mark)| mark.icon())
            .collect::<Vec<_>>()
    };
    assert_eq!(marks(&bench), ["", "warning", "warning"]);
    // Send stops there, and the bar gets the keyboard.
    bench.desk.send_mail(id, false);
    bench.desk.take_effects();
    bench.hear(WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::International,
    });
    assert_eq!(
        bench.desk.take_effects(),
        [Effect::Signal(id, Signal::Address)]
    );
    let face = bench.face(id);
    assert_eq!((face.ask_kind, face.held), ("address", false));
    // There is no way round it; its button takes the chip out, and the next one is told of.
    assert!(!bench.desk.answer_ask(id, true));
    assert_eq!(bench.sent(), []);
    for (gone, next) in [("jörg", "address"), ("zoë", "")] {
        assert!(!bench.desk.answer_ask(id, false));
        let removed = WritingCommand::RemoveRecipient {
            compose: id,
            field: Field::To,
            index: 1,
        };
        assert_eq!(bench.sent(), [removed], "{gone}");
        assert_eq!(bench.face(id).ask_kind, next, "{gone}");
    }
    assert_eq!(marks(&bench), [""]);
}

#[test]
fn of_a_group_only_whom_the_server_cannot_reach_is_left_out() {
    let person = |address: &str| Recipient::new("", address.parse().expect("an address"));
    let group = |people: &[&str]| {
        let id = ContactGroupId::from_raw(3).expect("a group's id");
        let people: Vec<_> = people.iter().map(|one| person(one)).collect();
        let mut to = RecipientList::new();
        to.push(RecipientGroup::new(id, "Team", people, Vec::new()));
        (id, to)
    };
    let mut bench = Bench::new();
    let (team, to) = group(&["ann@example.com", "jörg@example.net"]);
    let id = at_an_old_server(&mut bench, to);
    assert!(!bench.desk.answer_ask(id, false));
    let left = WritingCommand::LeaveOut {
        compose: id,
        field: Field::To,
        group: team,
        left_out: vec!["jörg@example.net".parse().expect("an address")],
    };
    assert_eq!(bench.sent(), [left]);
    assert_eq!(bench.face(id).ask_kind, "");
    // With nobody else in it the group goes.
    let (_, to) = group(&["jörg@example.net"]);
    let id = at_an_old_server(&mut bench, to);
    assert!(!bench.desk.answer_ask(id, false));
    let removed = WritingCommand::RemoveRecipient {
        compose: id,
        field: Field::To,
        index: 0,
    };
    assert_eq!(bench.sent(), [removed]);
}

#[test]
fn once_send_was_stopped_the_answer_sends_the_mail() {
    let mut bench = Bench::new();
    let id = with_files(&mut bench, vec![naming(4, HiddenFate::Asks)]);
    let blocked = WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::Hidden,
    };
    for (act, answer) in [
        (
            HiddenAct::Take,
            WritingCommand::TakeHiddenOut {
                compose: id,
                send: true,
            },
        ),
        (
            HiddenAct::Leave,
            WritingCommand::LeaveHiddenIn {
                compose: id,
                send: true,
            },
        ),
    ] {
        bench.desk.send_mail(id, false);
        bench.desk.take_effects();
        bench.hear(blocked.clone());
        assert_eq!(
            bench.desk.take_effects(),
            [Effect::Signal(id, Signal::Hidden)],
            "the bar gets the keyboard"
        );
        let face = bench.face(id);
        assert_eq!((face.hidden_bar.lead, face.held), ("Not sent yet.", false));
        assert_eq!(face.ask_kind, "", "it is asked in one place");
        bench.desk.act_on_hidden(id, act);
        assert_eq!(bench.sent(), [answer]);
        assert!(bench.face(id).held, "it goes in a moment");
    }
    // It could not be done: the mail is there to be written on, and still asks.
    bench.hear(WritingEvent::NotDone {
        compose: id,
        task: MailTask::LeaveHiddenIn,
        problem: problem(ProblemReason::Storage),
    });
    let face = bench.face(id);
    assert!(!face.held);
    assert_eq!(face.ask_kind, "stopped");
    assert_eq!(face.hidden_bar.leave, "Send as it is");
    // Answered, a file that comes later is asked about as the first one was.
    let mut state = bench.state(id, DraftKind::New);
    state.files = vec![naming(4, HiddenFate::LeftIn)];
    bench.hear(WritingEvent::State(Box::new(state.clone())));
    state.files.push(naming(5, HiddenFate::Asks));
    bench.hear(WritingEvent::State(Box::new(state)));
    assert_eq!(bench.face(id).hidden_bar.lead, "");
}

#[test]
fn signed_files_can_be_removed_from_the_bar() {
    let mut bench = Bench::new();
    let files = vec![
        naming(4, HiddenFate::AsksSigned),
        file(5, "plan.pdf", FileProgress::Ready),
        naming(6, HiddenFate::AsksSigned),
    ];
    let id = with_files(&mut bench, files);
    bench.desk.act_on_hidden(id, HiddenAct::Remove);
    let remove = |file| WritingCommand::RemoveFile { compose: id, file };
    assert_eq!(bench.sent(), [remove(4), remove(6)]);
}

#[test]
fn who_is_in_bcc_is_shown_when_it_is_asked() {
    let mut bench = Bench::new();
    let id = with_files(&mut bench, vec![naming(4, HiddenFate::Asks)]);
    bench.desk.act_on_hidden(id, HiddenAct::Show);
    assert_eq!(bench.sent(), [WritingCommand::ShowHidden { compose: id }]);
    let hidden = |files| WritingEvent::Hidden { compose: id, files };
    let ben = Mailbox {
        name: DisplayName::new("Ben Ito"),
        address: ClaimedAddress::new("ben@example.org"),
    };
    bench.hear(hidden(vec![HiddenIn {
        name: SafeFileName::new("offer.eml"),
        people: vec![ben],
    }]));
    assert_eq!(
        bench.desk.take_effects(),
        [Effect::Signal(id, Signal::HiddenPeople)]
    );
    let people = vec![("Ben Ito".to_owned(), "ben@example.org".to_owned())];
    let shown = HiddenNames(vec![("In the Bcc of offer.eml".to_owned(), people)]);
    assert_eq!(bench.face(id).hidden_people, shown);
    // They were answered meanwhile: there is nothing to open.
    bench.hear(hidden(Vec::new()));
    assert_eq!(bench.desk.take_effects(), []);
}

#[test]
fn questions_are_answered_once() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let ask = |question| WritingEvent::Asked {
        compose: id,
        question,
    };
    bench.hear(ask(Question::Files));
    assert_eq!(bench.face(id).ask_kind, "files");
    assert!(bench.desk.answer_ask(id, false), "a file is chosen");
    assert_eq!(bench.sent(), []);
    bench.hear(ask(Question::Subject));
    assert!(!bench.desk.answer_ask(id, false));
    assert_eq!(bench.sent(), []);
    bench.hear(ask(Question::Both));
    assert!(!bench.desk.answer_ask(id, true));
    let send = WritingCommand::Send {
        compose: id,
        anyway: true,
    };
    assert_eq!(bench.sent(), [send]);
    // Nothing is asked any more: pressed twice, it is not sent twice.
    assert!(!bench.desk.answer_ask(id, true));
    assert_eq!(bench.sent(), []);
    // A subject is an answer too.
    bench.hear(ask(Question::Subject));
    bench.desk.set_subject(id, "Hello".to_owned());
    assert_eq!(bench.face(id).ask_kind, "");
}

#[test]
fn an_answer_to_many_says_so_once() {
    let mut bench = Bench::new();
    bench.desk.read(Some(ReadingTarget::Message(message(7))));
    bench.desk.answer(message(7), AnswerKind::ReplyAll, None);
    let (id, _) = bench.opening();
    let mut state = bench.state(id, DraftKind::ReplyAll);
    state.to = list("Priya Nair <priya@example.com>");
    state.audience = Some(24);
    bench.arrives(state);
    let face = bench.face(id);
    assert_eq!(face.ask_kind, "people");
    assert_eq!(face.ask_text, "This goes to 24 people.");
    assert_eq!(face.ask_action, "Reply only to Priya");
    bench.desk.take_effects();
    bench.desk.answer_ask(id, false);
    let only = WritingCommand::ReplyToSenderOnly { compose: id };
    assert_eq!(bench.sent(), [only]);
    assert_eq!(bench.face(id).ask_kind, "");
}

#[test]
fn files_are_chosen_for_the_mail_that_asked() {
    let mut bench = Bench::new();
    let (first, second) = (bench.new_mail(), bench.new_mail());
    bench.desk.choose(first, false, ParentWindow::none());
    bench.desk.choose(second, true, ParentWindow::none());
    let requests: Vec<u64> = (bench.desk.take_effects().into_iter())
        .filter_map(|effect| match effect {
            Effect::Send(Command::ChooseFile { request, .. }) => Some(request),
            _ => None,
        })
        .collect();
    let chosen = |request, chosen| Event::FileChosen { request, chosen };
    let files = vec![PathBuf::from("/tmp/a.txt")];
    // Another object's.
    bench.desk.apply(&chosen(1, Chosen::Files(files.clone())));
    assert_eq!(bench.sent(), []);
    bench
        .desk
        .apply(&chosen(requests[1], Chosen::Files(files.clone())));
    bench
        .desk
        .apply(&chosen(requests[0], Chosen::Path(files[0].clone())));
    let attach = |compose, in_text| WritingCommand::AttachFiles {
        compose,
        files: files.clone(),
        in_text,
    };
    assert_eq!(bench.sent(), [attach(second, true), attach(first, false)]);
    bench
        .desk
        .apply(&chosen(requests[0], Chosen::Files(files.clone())));
    assert_eq!(bench.sent(), [], "answered already");
    for (answer, kind) in [(Chosen::Cancelled, ""), (Chosen::Failed, "stopped")] {
        bench.desk.choose(first, false, ParentWindow::none());
        bench.desk.take_effects();
        let request = FIRST_REQUEST + bench.desk.requests;
        bench.desk.apply(&chosen(request, answer));
        assert_eq!(bench.face(first).ask_kind, kind);
    }
}

#[test]
fn pictures_belong_to_their_mail() {
    let mut bench = Bench::new();
    let (id, other) = (bench.new_mail(), bench.new_mail());
    bench.hear(WritingEvent::Picture {
        compose: id,
        content_id: "one".to_owned(),
        picture: picture(),
        place: true,
    });
    let effects = bench.desk.take_effects();
    let [Effect::Signal(_, Signal::Picture(name, _, true))] = &effects[..] else {
        panic!("the picture");
    };
    let name = name.clone();
    bench.desk.picture_as_file(other, &name);
    assert_eq!(bench.sent(), []);
    bench.desk.picture_as_file(id, &name);
    let as_file = WritingCommand::PictureAsFile {
        compose: id,
        content_id: "one".to_owned(),
    };
    assert_eq!(bench.sent(), [as_file]);
    // A new view gets the pictures, and the words that speak of a file.
    bench.hear(WritingEvent::Mention {
        compose: id,
        words: Some("attached".to_owned()),
    });
    bench.desk.take_effects();
    bench.desk.greet(id);
    assert_eq!(bench.desk.take_effects().len(), 2);
    bench.hear(WritingEvent::SignatureReplaced {
        compose: id,
        html: "<p>S</p>".to_owned(),
    });
    let effects = bench.desk.take_effects();
    assert_eq!(
        effects[0],
        Effect::Signal(id, Signal::Replaced(Part::Signature))
    );
    assert_eq!(bench.desk.html(id, Part::Signature), "<p>S</p>");
}

#[test]
fn a_changed_signature_keeps_its_name() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.set_signature(id, Some(1));
    bench.desk.set_signature(id, Some(9));
    bench.desk.set_signature(id, None);
    assert_eq!(bench.sent().len(), 2);
    let mut state = bench.state(id, DraftKind::New);
    state.signature = ShownSignature::Kept(SignatureId(2));
    bench.hear(WritingEvent::State(Box::new(state.clone())));
    assert_eq!(bench.face(id).signature, 1);
    state.signature = ShownSignature::Changed;
    bench.hear(WritingEvent::State(Box::new(state.clone())));
    assert_eq!(bench.face(id).signature, 1);
    state.signature = ShownSignature::None;
    bench.hear(WritingEvent::State(Box::new(state)));
    let face = bench.face(id);
    assert_eq!((face.signature, face.has_signature), (-1, false));
}

#[test]
fn two_windows_do_not_touch_each_other() {
    let mut bench = Bench::new();
    let (first, second) = (bench.new_mail(), bench.new_mail());
    bench.desk.set_subject(first, "One".to_owned());
    bench.desk.add(second, Field::To, "sam@example.com");
    bench.hear(WritingEvent::Asked {
        compose: second,
        question: Question::Subject,
    });
    assert_eq!(bench.face(first).subject, "One");
    assert_eq!(bench.face(second).subject, "");
    assert_eq!(bench.face(first).ask_kind, "");
    assert_eq!(
        bench.desk.entries(first, Field::To).map(|all| all.len()),
        Some(0)
    );
    bench.closed(first, Closed::Nothing);
    assert_eq!(bench.desk.windows(), [second]);
    assert_eq!(bench.desk.face(first, &calendar(NOW)), None);
    // What is still asked of the closed one is asked of nobody.
    bench.desk.take_effects();
    bench.desk.edited(first, Part::Body);
    bench.desk.send_mail(first, false);
    bench.desk.close(first, true);
    bench.desk.save(first);
    bench.desk.discard(first);
    assert_eq!(bench.sent(), []);
}

#[test]
fn an_account_removed_meanwhile_leaves_the_mail_open() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.set_subject(id, "Kept".to_owned());
    bench.desk.edited(id, Part::Body);
    bench.desk.apply(&Event::Accounts(vec![bench.home.clone()]));
    let face = bench.face(id);
    assert_eq!((face.account, &*face.subject), (-1, "Kept"));
    // The core gives it to the account that is left.
    let mut state = bench.state(id, DraftKind::New);
    state.account = bench.home.id;
    bench.hear(WritingEvent::State(Box::new(state)));
    let face = bench.face(id);
    assert_eq!((face.account, &*face.subject), (0, "Kept"));
    bench.desk.set_account(id, 7);
    bench.desk.set_account(id, 0);
    bench.desk.take_effects();
    // And when none is left, it closes.
    bench.closed(id, Closed::NoAccount);
    assert_eq!(bench.desk.take_effects(), []);
    assert_eq!(bench.desk.windows(), [] as [ComposeId; 0]);
}

#[test]
fn closing_says_what_became_of_the_mail_and_can_be_undone() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let kept = |online| Closed::Kept {
        draft: Some(draft(5)),
        online,
    };
    bench.closed(id, kept(true));
    let told = bench.told();
    assert_eq!(told.text, "Draft kept in Drafts");
    let Some(("Open", Offered::Write(WritingCommand::Open { compose, start }))) = told.offer else {
        panic!("it opens again");
    };
    assert_eq!(start, Start::Draft(draft(5)));
    bench.arrives(bench.state(compose, DraftKind::New));
    assert_eq!(bench.desk.windows(), [compose]);
    bench.closed(compose, kept(false));
    assert_eq!(bench.told().text, "Draft kept on this computer");

    let id = bench.new_mail();
    bench.closed(id, Closed::Discarded(draft(6)));
    let told = bench.told();
    assert!(told.undo);
    assert_eq!(told.text, "Draft discarded");
    assert!(matches!(
        told.offer,
        Some(("Undo", Offered::Write(WritingCommand::UndoDiscard { .. })))
    ));
    for how in [Closed::Nothing, Closed::Lost, Closed::NoAccount] {
        let id = bench.new_mail();
        bench.closed(id, how);
        assert_eq!(bench.desk.take_effects(), []);
    }
    // Where nothing can be opened or brought back, what became of it is said all the same.
    let id = bench.new_mail();
    let how = Closed::Kept {
        draft: None,
        online: true,
    };
    bench.closed(id, how);
    let told = bench.told();
    assert_eq!(
        (told.text.as_str(), told.offer),
        ("Draft kept in Drafts", None)
    );
    let id = bench.new_mail();
    bench.desk.discard(id);
    bench.sent();
    bench.closed(id, Closed::Lost);
    let told = bench.told();
    assert_eq!((told.text.as_str(), told.offer), ("Draft discarded", None));
}

#[test]
fn a_mail_that_can_be_kept_nowhere_asks_in_a_window() {
    let mut bench = Bench::new();
    let id = bench.reply(7);
    bench.desk.close(id, false);
    bench.desk.take_effects();
    bench.hear(WritingEvent::CannotKeep {
        compose: id,
        problem: problem(ProblemReason::Storage),
    });
    assert_eq!(bench.desk.take_effects(), [Effect::Settle(id)]);
    assert_eq!(bench.desk.windows(), [id]);
    assert!(
        bench
            .face(id)
            .close_question
            .ends_with("closing now loses the text.")
    );
    bench.desk.keep_writing(id);
    assert_eq!(bench.face(id).close_question, "");
    bench.desk.close(id, true);
    let close = WritingCommand::Close {
        compose: id,
        lose: true,
    };
    assert_eq!(bench.sent(), [close]);
}

/// Of a mail that is open its own account's server is named; without one, what all accounts have in common.
#[test]
fn whoever_does_not_answer_is_named() {
    let mut bench = Bench::new();
    let club = AccountSummary {
        id: bench.work.id,
        server: Some("mail.example.org".to_owned()),
        ..account(AccountKind::MailServer, "club@example.org")
    };
    let google = account(AccountKind::Gmail, "alex@example.net");
    let not_opened = |bench: &mut Bench| {
        bench.desk.go_on(message(3));
        let (compose, _) = bench.opening();
        bench.hear(WritingEvent::NotOpened {
            compose,
            problem: problem(ProblemReason::NoAnswer),
        });
        bench.told().text
    };
    let because = |whose| {
        format!(
            "Couldn't open the draft. {whose} didn't answer as expected. Trying again usually helps."
        )
    };
    assert_eq!(not_opened(&mut bench), because("Microsoft"));
    bench.desk.apply(&Event::Accounts(vec![club, google]));
    bench.desk.take_effects();
    assert_eq!(not_opened(&mut bench), because("The server"));

    let id = bench.reply(7);
    bench.desk.close(id, false);
    bench.desk.take_effects();
    bench.hear(WritingEvent::CannotKeep {
        compose: id,
        problem: problem(ProblemReason::Offline),
    });
    assert_eq!(
        bench.face(id).close_question,
        "This computer can't store it and mail.example.org can't be reached, so closing now loses the text."
    );
}

#[test]
fn closing_while_a_save_runs_waits_for_the_core() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.edited(id, Part::Body);
    let mut state = bench.state(id, DraftKind::New);
    state.save = SaveState::Saving;
    bench.hear(WritingEvent::State(Box::new(state.clone())));
    assert_eq!(bench.face(id).save_state, "saving");
    bench.desk.close(id, false);
    assert_eq!(bench.desk.windows(), [id], "it is there until all is kept");
    state.draft = Some(draft(5));
    state.save = SaveState::Local {
        at: Timestamp::from_unix_millis(NOW),
    };
    bench.hear(WritingEvent::State(Box::new(state)));
    assert_eq!(bench.desk.windows(), [id]);
    bench.closed(
        id,
        Closed::Kept {
            draft: Some(draft(5)),
            online: false,
        },
    );
    assert_eq!(bench.desk.windows(), [] as [ComposeId; 0]);
}

#[test]
fn the_main_window_waits_for_the_answers_in_it() {
    let mut bench = Bench::new();
    let window = bench.new_mail();
    assert!(bench.desk.leave(), "windows of their own stay");
    let (hidden, shown) = (bench.reply(7), bench.reply(8));
    bench.desk.edited(hidden, Part::Body);
    bench.desk.take_effects();
    assert!(!bench.desk.leave());
    let effects = bench.desk.take_effects();
    assert_eq!(
        effects,
        [
            Effect::Settle(hidden),
            Effect::Then(Later::Close, hidden),
            Effect::Settle(shown),
            Effect::Then(Later::Close, shown),
        ]
    );
    bench.desk.then(Later::Close, hidden);
    bench.desk.then(Later::Close, shown);
    assert_eq!(bench.sent().len(), 2);
    bench.closed(shown, Closed::Nothing);
    assert_eq!(bench.desk.take_effects(), []);
    bench.closed(
        hidden,
        Closed::Kept {
            draft: Some(draft(5)),
            online: true,
        },
    );
    assert_eq!(bench.desk.take_effects(), [Effect::Left]);
    assert_eq!(bench.desk.windows(), [window]);
    assert!(bench.desk.leave());
}

#[test]
fn the_toast_follows_a_message_until_it_is_sent() {
    let mut bench = Bench::new();
    let id = bench.reply(7);
    bench.closed(id, Closed::Sending(draft(5)));
    assert_eq!(bench.desk.take_effects(), []);
    let sending = |left| {
        WritingEvent::Notice(Notice::Sending {
            draft: draft(5),
            subject: "Plan".to_owned(),
            left,
        })
    };
    bench.hear(sending(10));
    let first = bench.told();
    assert_eq!(first.text, "Sending “Plan” in 10 s");
    assert_eq!(first.spoken, "Sending “Plan”. Undo with Control Z.");
    assert!(first.starts && first.held && first.undo && !first.ends);
    bench.hear(sending(9));
    let second = bench.told();
    assert!(!second.starts);
    assert_eq!(first.offer, second.offer, "one undo, not one each second");
    bench.hear(sending(0));
    let last = bench.told();
    assert_eq!((last.offer, last.undo), (None, false), "it is too late now");
    bench.hear(WritingEvent::Notice(Notice::Sent { draft: draft(5) }));
    let sent = bench.told();
    assert_eq!(
        (&*sent.text, sent.kind, sent.ends),
        ("Sent", "success", true)
    );
}

#[test]
fn an_undone_answer_opens_where_it_was_written() {
    let mut bench = Bench::new();
    let id = bench.reply(7);
    bench.closed(id, Closed::Sending(draft(5)));
    bench.hear(WritingEvent::Notice(Notice::Sending {
        draft: draft(5),
        subject: String::new(),
        left: 10,
    }));
    let Some((_, Offered::Write(WritingCommand::TakeBack { compose, .. }))) = bench.told().offer
    else {
        panic!("it can be taken back");
    };
    bench.arrives(bench.state(compose, DraftKind::Reply));
    assert_eq!(bench.desk.inline(), Some(compose));
    // Something else is read when it is undone: a window.
    bench.closed(compose, Closed::Sending(draft(5)));
    bench.hear(WritingEvent::Notice(Notice::WaitsForConnection {
        draft: draft(5),
    }));
    let told = bench.told();
    assert_eq!((told.kind, told.undo, told.held), ("offline", true, false));
    let Some((_, Offered::Write(WritingCommand::TakeBack { compose, .. }))) = told.offer else {
        panic!("it can be taken back");
    };
    bench.desk.read(None);
    bench.arrives(bench.state(compose, DraftKind::Reply));
    assert_eq!(bench.desk.windows(), [compose]);
}

#[test]
fn a_message_that_was_held_back_when_my_mail_ended_opens_from_its_toast() {
    let mut bench = Bench::new();
    for (subject, text) in [
        (
            "Lunch",
            "“Lunch” wasn't sent: my-mail was closed before it knew whether to encrypt it. It is in Drafts.",
        ),
        (
            "  ",
            "A message wasn't sent: my-mail was closed before it knew whether to encrypt it. It is in Drafts.",
        ),
    ] {
        bench.hear(WritingEvent::Notice(Notice::HeldBack {
            draft: draft(5),
            subject: subject.to_owned(),
        }));
        let told = bench.told();
        assert_eq!(told.text, text);
        // It is said only once, so it does not go by itself.
        assert!(told.held && !told.error && !told.undo && told.kind == "warning");
        let Some(("Open", Offered::Write(WritingCommand::Open { start, .. }))) = told.offer else {
            panic!("it opens");
        };
        assert_eq!(start, Start::Draft(draft(5)));
    }
}

#[test]
fn who_did_not_get_it_is_said_and_the_outbox_has_the_rest() {
    let mut bench = Bench::new();
    let paul = "paul@example.com".parse().expect("an address");
    bench.hear(WritingEvent::Notice(Notice::Failed {
        draft: draft(5),
        subject: "Plan".to_owned(),
        account: bench.work.id,
        reason: FailureReason::RecipientRefused,
        files: Vec::new(),
        missed: vec![Recipient::new("Paul Novak", paul)],
    }));
    let told = bench.told();
    assert_eq!(
        told.text,
        "Paul didn't get “Plan”: Microsoft refused the address."
    );
    // Somebody has it, so it can't be opened as a draft.
    assert_eq!(told.offer, Some(("Show", Offered::Outbox(draft(5)))));
    assert!(told.error);
}

#[test]
fn trouble_with_a_message_is_said_with_what_can_be_done() {
    let mut bench = Bench::new();
    bench.hear(WritingEvent::Notice(Notice::Failed {
        draft: draft(5),
        subject: "Plan".to_owned(),
        account: bench.work.id,
        reason: FailureReason::TooLarge,
        files: Vec::new(),
        missed: Vec::new(),
    }));
    let told = bench.told();
    assert_eq!(told.text, "Couldn't send “Plan”: it is too large for Work.");
    assert!(told.error && matches!(told.offer, Some(("Open draft", _))));
    assert_eq!(told.in_turn, Some(draft(5)), "it takes no undo away");
    bench.hear(WritingEvent::Notice(Notice::Unsure {
        draft: draft(5),
        subject: "Plan".to_owned(),
    }));
    let told = bench.told();
    assert_eq!(told.offer, Some(("Show", Offered::Outbox(draft(5)))));
    assert!(told.held);
    // What another device did meanwhile needs an answer too.
    bench.hear(WritingEvent::Notice(Notice::AlreadySent {
        draft: draft(6),
        subject: "Plan".to_owned(),
    }));
    let told = bench.told();
    assert_eq!(told.text, "“Plan” was already sent from another device.");
    assert_eq!(told.offer, Some(("Show", Offered::Outbox(draft(6)))));
    assert!(told.held && told.kind == "warning");
    bench.hear(WritingEvent::Notice(Notice::DeletedElsewhere {
        draft: draft(7),
        subject: String::new(),
    }));
    let told = bench.told();
    assert_eq!(
        told.text,
        "Your message was deleted on another device, so it wasn't sent."
    );
    assert_eq!(told.offer, Some(("Show", Offered::Outbox(draft(7)))));
    bench.hear(WritingEvent::Notice(Notice::WaitsForFiles {
        draft: draft(5),
        files: vec![SafeFileName::new("photos.zip")],
    }));
    assert_eq!(bench.told().text, "Will send when photos.zip is uploaded");
    bench.hear(WritingEvent::Notice(Notice::ChangedElsewhere {
        draft: draft(5),
        subject: "Plan".to_owned(),
        still_draft: true,
        changed_at: None,
    }));
    assert_eq!(bench.told().kind, "info");

    // Too late to take it back: said once, not again for the window that did not open.
    bench.desk.take_back(draft(5));
    let effects = bench.desk.take_effects();
    let Effect::Send(Command::Writing(WritingCommand::TakeBack { compose, .. })) = effects[0]
    else {
        panic!("it is taken back");
    };
    assert_eq!(effects[1], Effect::SendingOver(draft(5)));
    bench.hear(WritingEvent::Notice(Notice::TooLate { draft: draft(5) }));
    assert_eq!(bench.told().text, "Too late: the message is on its way.");
    assert!(!bench.desk.coming.contains_key(&compose));
}

fn about(kind: MeetingMailKind, title: &str) -> AboutMeeting {
    let person = |name, address| Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    };
    let mut to = vec![person("Priya Raman", "priya@example.com")];
    if !matches!(kind, MeetingMailKind::Answer(_)) {
        to.push(person("Sam Lee", "sam@example.net"));
    }
    AboutMeeting {
        kind,
        title: title.to_owned(),
        to,
    }
}

#[test]
fn a_mail_about_a_meeting_counts_down_and_is_taken_back_without_a_window() {
    let mut bench = Bench::new();
    let answer = MeetingMailKind::Answer;
    for (kind, words) in [
        (
            answer(InvitationAnswer::Accepted),
            "Accepted “Q1 planning”. Priya Raman is told",
        ),
        (
            answer(InvitationAnswer::Tentative),
            "Maybe “Q1 planning”. Priya Raman is told",
        ),
        (
            answer(InvitationAnswer::Declined),
            "Declined “Q1 planning”. Priya Raman is told",
        ),
        (
            MeetingMailKind::Invitation,
            "Sending “Q1 planning” to 2 people",
        ),
        (MeetingMailKind::Change, "Telling 2 people about the change"),
        (
            MeetingMailKind::Cancellation,
            "Cancelling “Q1 planning”: 2 people are told",
        ),
    ] {
        let sending = |left| {
            WritingEvent::Notice(Notice::MeetingSending {
                draft: draft(5),
                about: about(kind, "Q1 planning"),
                left,
            })
        };
        bench.hear(sending(10));
        let told = bench.told();
        assert_eq!(told.text, format!("{words} in 10 s"));
        assert!(told.held && told.undo && told.starts);
        assert_eq!(told.follows, Some(draft(5)));
        let undo = Offered::Write(WritingCommand::TakeMeetingBack { draft: draft(5) });
        assert_eq!(told.offer, Some(("Undo", undo)));
        bench.hear(sending(0));
        let told = bench.told();
        assert_eq!(told.text, words);
        assert!(told.held && told.offer.is_none() && !told.starts);
        // Its card says that it was sent: the toast only goes.
        bench.hear(WritingEvent::Notice(Notice::MeetingOver {
            draft: draft(5),
        }));
        assert_eq!(bench.desk.take_effects(), [Effect::SendingOver(draft(5))]);
    }
    bench.hear(WritingEvent::Notice(Notice::MeetingWaits {
        draft: draft(6),
    }));
    let told = bench.told();
    assert_eq!(told.text, "Will send when you're back online");
    assert_eq!((told.kind, told.undo, told.held), ("offline", true, false));
}

#[test]
fn trouble_with_a_mail_about_a_meeting_leads_to_the_outbox() {
    let mut bench = Bench::new();
    let answer = MeetingMailKind::Answer(InvitationAnswer::Accepted);
    let show = Some(("Show", Offered::Outbox(draft(5))));
    for (kind, title, words) in [
        (answer, "Q1 planning", "your answer “Q1 planning”"),
        (answer, "", "your answer"),
        (MeetingMailKind::Invitation, "Offsite", "“Offsite”"),
    ] {
        bench.hear(WritingEvent::Notice(Notice::MeetingFailed {
            draft: draft(5),
            about: about(kind, title),
            account: bench.work.id,
            reason: FailureReason::RecipientRefused,
        }));
        let told = bench.told();
        let expected = format!("Couldn't send {words}: one of its addresses was refused.");
        assert_eq!(told.text, expected);
        assert!(told.error);
        assert_eq!(told.in_turn, Some(draft(5)), "it takes no undo away");
        assert_eq!(told.offer, show);
    }
    for (kind, title, words) in [
        (answer, "Offsite", "your answer to “Offsite”"),
        (answer, "", "your answer"),
        (
            MeetingMailKind::Invitation,
            "Offsite",
            "the invitation “Offsite”",
        ),
        (
            MeetingMailKind::Change,
            "Offsite",
            "the change to “Offsite”",
        ),
        (MeetingMailKind::Cancellation, "Offsite", "“Offsite”"),
    ] {
        bench.hear(WritingEvent::Notice(Notice::MeetingUnsure {
            draft: draft(5),
            about: about(kind, title),
        }));
        let told = bench.told();
        assert_eq!(told.text, format!("my-mail isn't sure {words} was sent."));
        assert!(told.held && told.kind == "warning");
        assert_eq!(told.offer, show);
    }
}

#[test]
fn a_link_that_opens_nothing_is_said() {
    let mut bench = Bench::new();
    bench.desk.apply(&Event::App(AppEvent::LinkFailed));
    let told = bench.told();
    assert_eq!(told.text, "Couldn't open the link.");
    assert!(told.error);
}

fn answered(id: i64, to: OutboxTask, result: Result<(), ProblemReason>) -> WritingEvent {
    WritingEvent::Answered {
        draft: draft(id),
        to,
        result: result.map_err(problem),
    }
}

/// Deletes a message of the outbox, which works.
fn deletes(bench: &mut Bench, id: i64) -> Told {
    bench.desk.delete_unsent(draft(id));
    bench.desk.take_effects();
    bench.hear(answered(id, OutboxTask::DeleteUnsent, Ok(())));
    bench.told()
}

#[test]
fn a_message_is_said_to_be_deleted_when_it_is() {
    let mut bench = Bench::new();
    bench.desk.delete_unsent(draft(5));
    let wanted = WritingCommand::DeleteUnsent { draft: draft(5) };
    assert_eq!(
        bench.desk.take_effects(),
        [command(wanted), Effect::SendingOver(draft(5))],
        "nobody knows yet"
    );
    bench.hear(answered(5, OutboxTask::DeleteUnsent, Ok(())));
    let told = bench.told();
    assert_eq!((told.text.as_str(), told.undo), ("Message deleted", true));
    let undo = WritingCommand::UndoDiscard {
        draft: draft(5),
        compose: None,
    };
    assert_eq!(told.offer, Some(("Undo", Offered::Write(undo))));
    // The outbox shows what else was done.
    for to in [
        OutboxTask::UndoDiscard,
        OutboxTask::SendAgain,
        OutboxTask::WasSent,
    ] {
        bench.hear(answered(5, to, Ok(())));
        assert_eq!(bench.desk.take_effects(), []);
    }
}

#[test]
fn a_message_that_was_not_deleted_is_not_said_to_be() {
    let mut bench = Bench::new();
    bench.desk.delete_unsent(draft(5));
    bench.desk.take_effects();
    let failed = Err(ProblemReason::Storage);
    bench.hear(answered(5, OutboxTask::DeleteUnsent, failed));
    let told = bench.told();
    assert_eq!(
        told.text,
        "Couldn't delete the message: the disk may be full. It is still in the Outbox."
    );
    assert!(told.error && told.offer.is_none());
}

#[test]
fn what_undo_did_not_bring_back_is_named() {
    let mut bench = Bench::new();
    let gone = || answered(5, OutboxTask::UndoDiscard, Err(ProblemReason::NotFound));
    bench.hear(gone());
    let text = "Couldn't bring back the draft. It stays discarded.";
    assert_eq!(bench.told().text, text);
    deletes(&mut bench, 5);
    bench.hear(gone());
    let told = bench.told();
    assert_eq!(
        told.text,
        "Couldn't bring back the message. It stays deleted."
    );
    assert!(told.error);
}

#[test]
fn a_deleted_message_that_was_sent_is_said_to_be() {
    let mut bench = Bench::new();
    let sent = |id| WritingEvent::Notice(Notice::Sent { draft: draft(id) });
    deletes(&mut bench, 5);
    bench.hear(sent(5));
    let told = bench.told();
    assert_eq!(
        told.text,
        "The message you deleted had been sent already. It is in Sent Items."
    );
    // It takes the place of whatever is shown, and with it of an Undo that brings nothing back.
    assert!(!told.ends && !told.undo && told.offer.is_none());
    // One that was brought back is sent as any other.
    deletes(&mut bench, 6);
    bench.hear(answered(6, OutboxTask::UndoDiscard, Ok(())));
    bench.hear(sent(6));
    let told = bench.told();
    assert_eq!((told.text.as_str(), told.ends), ("Sent", true));
}

#[test]
fn too_late_ends_only_the_opening_of_that_message() {
    let mut bench = Bench::new();
    let not_opened = |compose| WritingEvent::NotOpened {
        compose,
        problem: problem(ProblemReason::NotFound),
    };
    let too_late = |id| WritingEvent::Notice(Notice::TooLate { draft: draft(id) });
    let said = "Couldn't open the message. It isn't in the mailbox any more.";
    // It answers a deletion here; no window waits for it.
    bench.desk.delete_unsent(draft(5));
    bench.desk.take_effects();
    bench.hear(too_late(5));
    let told = bench.told();
    assert_eq!(told.text, "Too late: the message is on its way.");
    bench.desk.take_back(draft(6));
    let taken = bench.desk.last;
    bench.desk.take_effects();
    bench.hear(too_late(7));
    bench.told();
    bench.hear(not_opened(ComposeId(taken)));
    assert_eq!(bench.told().text, said);
}

#[test]
fn a_draft_of_another_program_that_is_encrypted_says_why_it_stays_closed() {
    let mut bench = Bench::new();
    bench.desk.go_on(message(3));
    let (compose, _) = bench.opening();
    bench.hear(WritingEvent::NotOpened {
        compose,
        problem: problem(ProblemReason::EncryptedElsewhere),
    });
    let told = bench.told();
    assert!(told.error);
    assert_eq!(
        told.text,
        "This draft was encrypted by another program, so my-mail can't open it for writing."
    );
}

#[test]
fn what_was_not_done_in_a_mail_is_said_over_its_text() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.take_effects();
    let not_done = |compose| WritingEvent::NotDone {
        compose,
        task: MailTask::RemoveFile,
        problem: problem(ProblemReason::Storage),
    };
    let text = "Couldn't remove the file: the disk may be full. It is still attached.";
    bench.hear(not_done(id));
    // The mail's state, which follows, leaves it.
    bench.hear(WritingEvent::State(Box::new(
        bench.state(id, DraftKind::New),
    )));
    let face = bench.face(id);
    assert_eq!((face.ask_kind, face.ask_text.as_str()), ("stopped", text));
    assert_eq!(bench.desk.take_effects(), []);
    // It has closed since.
    bench.hear(not_done(ComposeId(99)));
    let told = bench.told();
    assert!(told.error && told.text == text);
}

/// The commands of the toast's Undo.
fn undoes(told: &Told) -> &[Command] {
    match &told.offer {
        Some(("Undo", Offered::All(commands))) => commands,
        other => panic!("no undo: {other:?}"),
    }
}

fn brings_back(id: i64) -> Command {
    Command::Writing(WritingCommand::UndoDiscard {
        draft: draft(id),
        compose: None,
    })
}

#[test]
fn drafts_thrown_away_from_the_list_have_one_toast() {
    let mut bench = Bench::new();
    bench.desk.go_on_here(draft(4));
    let (_, start) = bench.opening();
    assert_eq!(start, Start::Draft(draft(4)));

    bench.desk.throw_away(vec![draft(5)], false);
    let wanted = WritingCommand::DiscardDraft { draft: draft(5) };
    assert_eq!(bench.sent(), [wanted]);
    bench.hear(WritingEvent::DraftDiscarded { draft: draft(5) });
    let told = bench.told();
    assert_eq!((told.text.as_str(), told.undo), ("Draft discarded", true));
    assert_eq!(undoes(&told), [brings_back(5)]);

    // Several, one of them asked for twice; nothing is said before all is known.
    bench.desk.throw_away(vec![draft(6), draft(7)], false);
    bench.desk.throw_away(vec![draft(7)], false);
    assert_eq!(bench.sent().len(), 2);
    bench.hear(WritingEvent::DraftDiscarded { draft: draft(6) });
    assert_eq!(bench.desk.take_effects(), []);
    bench.hear(WritingEvent::DraftDiscarded { draft: draft(7) });
    let told = bench.told();
    assert_eq!(told.text, "2 drafts discarded");
    assert_eq!(undoes(&told), [brings_back(6), brings_back(7)]);

    // One is still open: its window closes, and the same toast tells of it.
    let id = bench.new_mail();
    bench.desk.throw_away(vec![draft(8)], false);
    bench.closed(id, Closed::Discarded(draft(8)));
    assert_eq!(undoes(&bench.told()), [brings_back(8)]);
    assert_eq!(bench.desk.windows(), [] as [ComposeId; 0]);
}

#[test]
fn a_draft_that_cannot_be_thrown_away_is_said() {
    let mut bench = Bench::new();
    let fails = |id| WritingEvent::DraftNotDiscarded {
        draft: draft(id),
        problem: problem(ProblemReason::NotFound),
    };
    bench.hear(fails(1));
    assert_eq!(bench.desk.take_effects(), [], "nobody asked");
    bench.desk.throw_away(vec![draft(5)], false);
    bench.hear(fails(5));
    let told = bench.told();
    assert_eq!(
        told.text,
        "Couldn't discard the draft. It isn't a draft any more."
    );
    assert!(told.error && !told.undo && told.offer.is_none());
    bench.desk.throw_away(vec![draft(5), draft(6)], false);
    bench.hear(fails(5));
    bench.hear(WritingEvent::DraftDiscarded { draft: draft(6) });
    let told = bench.told();
    assert_eq!(told.text, "Draft discarded · Couldn't discard all of them.");
    assert_eq!(undoes(&told), [brings_back(6)]);
}

#[test]
fn a_draft_thrown_away_from_the_list_while_it_is_open_takes_no_more_keys() {
    let mut bench = Bench::new();
    let open = |bench: &mut Bench, own| {
        let id = bench.new_mail();
        bench.hear(WritingEvent::State(Box::new(DraftState {
            draft: Some(draft(own)),
            ..bench.state(id, DraftKind::New)
        })));
        id
    };
    let id = open(&mut bench, 5);
    bench.desk.throw_away(vec![draft(5)], false);
    assert!(bench.face(id).held);
    bench.sent();
    // It cannot be: its window asks, and no toast speaks beside it.
    bench.hear(WritingEvent::CannotKeep {
        compose: id,
        problem: problem(ProblemReason::Storage),
    });
    assert!(!bench.face(id).held && !bench.face(id).close_question.is_empty());
    assert_eq!(bench.desk.take_effects(), []);
    // The next one is told of all the same.
    bench.desk.throw_away(vec![draft(6)], false);
    bench.sent();
    bench.hear(WritingEvent::DraftDiscarded { draft: draft(6) });
    assert_eq!(undoes(&bench.told()), [brings_back(6)]);
    // It is gone for good: one toast for both, and its Undo is about the other.
    bench.desk.throw_away(vec![draft(5), draft(7)], false);
    bench.hear(WritingEvent::DraftDiscarded { draft: draft(7) });
    bench.sent();
    bench.closed(id, Closed::Lost);
    let told = bench.told();
    assert_eq!(told.text, "2 drafts discarded");
    assert_eq!(undoes(&told), [brings_back(7)]);
    // Closed in another way while it was asked for: the window's own toast says it.
    let id = open(&mut bench, 8);
    bench.desk.throw_away(vec![draft(8)], false);
    bench.sent();
    bench.closed(
        id,
        Closed::Kept {
            draft: Some(draft(8)),
            online: false,
        },
    );
    assert_eq!(bench.told().text, "Draft kept on this computer");
}

#[test]
fn messages_deleted_with_drafts_share_their_toast() {
    let mut bench = Bench::new();
    let undo = Command::QueryAccounts;
    let moved = || {
        Some((
            "Moved 2 messages to Deleted Items".to_owned(),
            Some(undo.clone()),
        ))
    };
    assert!(!bench.desk.messages_deleted(moved()), "no drafts went");
    // Whichever is heard first.
    for messages_first in [true, false] {
        bench.desk.throw_away(vec![draft(5)], true);
        if messages_first {
            assert!(bench.desk.messages_deleted(moved()));
        }
        bench.hear(WritingEvent::DraftDiscarded { draft: draft(5) });
        if !messages_first {
            assert_eq!(bench.sent().len(), 1, "it waits");
            assert!(bench.desk.messages_deleted(moved()));
        }
        let told = bench.told();
        assert_eq!(
            told.text,
            "Moved 2 messages to Deleted Items · 1 draft discarded"
        );
        assert_eq!(undoes(&told), [undo.clone(), brings_back(5)]);
    }
    // The messages were not: the draft is told of alone.
    bench.desk.throw_away(vec![draft(5)], true);
    bench.hear(WritingEvent::DraftDiscarded { draft: draft(5) });
    assert!(!bench.desk.messages_deleted(None));
    assert_eq!(bench.told().text, "Draft discarded");
}

/// The answer above a message in its own window (DESIGN §3.26): it is that window's, whatever the
/// reading pane shows.
#[test]
fn an_answer_in_a_messages_own_window_stays_there() {
    let mut bench = Bench::new();
    bench.desk.message_windows(vec![message(7), message(9)]);
    bench.desk.read(Some(ReadingTarget::Message(message(7))));
    bench
        .desk
        .answer(message(7), AnswerKind::Reply, Some(message(7)));
    let (id, _) = bench.opening();
    bench
        .desk
        .answer(message(7), AnswerKind::Reply, Some(message(7)));
    assert_eq!(bench.desk.take_effects(), [], "it is on its way");
    bench.arrives(bench.state(id, DraftKind::Reply));
    assert_eq!(bench.desk.take_effects(), [Effect::Raise(id)]);
    assert_eq!(bench.desk.over(message(7)), Some(id));
    assert_eq!(bench.desk.over(message(9)), None);
    assert_eq!(bench.desk.inline(), None);
    assert_eq!(bench.desk.windows(), [] as [ComposeId; 0]);
    // The reading pane has an answer of its own to the same message.
    let inline = bench.reply(7);
    assert_eq!(bench.desk.inline(), Some(inline));
    bench.desk.read(None);
    bench.desk.take_effects();
    assert_eq!(bench.desk.over(message(7)), Some(id));
    // The main window waits only for its own.
    bench.desk.then(Later::Left, inline);
    bench.closed(inline, Closed::Nothing);
    bench.desk.take_effects();
    assert!(bench.desk.leave());
}

#[test]
fn an_answer_leaves_the_screen_with_the_window_of_its_message() {
    for used in [false, true] {
        let mut bench = Bench::new();
        bench.desk.message_windows(vec![message(7)]);
        bench
            .desk
            .answer(message(7), AnswerKind::ReplyAll, Some(message(7)));
        let (id, _) = bench.opening();
        bench.arrives(bench.state(id, DraftKind::ReplyAll));
        if used {
            bench.desk.edited(id, Part::Body);
        }
        bench.desk.take_effects();
        bench.desk.message_windows(Vec::new());
        assert_eq!(
            bench.desk.take_effects(),
            [Effect::Settle(id), Effect::Then(Later::Left, id)]
        );
        assert_eq!(bench.desk.over(message(7)), Some(id));
        bench.desk.then(Later::Left, id);
        let close = WritingCommand::Close {
            compose: id,
            lose: false,
        };
        let expected = if used { Vec::new() } else { vec![close] };
        assert_eq!(bench.sent(), expected);
        // Asked for in Drafts, what is hidden gets a window.
        if used {
            bench.hear(WritingEvent::Raise {
                compose: ComposeId(99),
                open: id,
            });
            assert_eq!(bench.desk.windows(), [id]);
        }
    }
}

#[test]
fn an_answer_whose_window_went_before_it_came_is_not_shown() {
    let mut bench = Bench::new();
    bench.desk.message_windows(vec![message(7)]);
    bench
        .desk
        .answer(message(7), AnswerKind::Reply, Some(message(7)));
    let (id, _) = bench.opening();
    bench.desk.message_windows(Vec::new());
    let close = WritingCommand::Close {
        compose: id,
        lose: false,
    };
    assert_eq!(bench.sent(), [close]);
    bench.arrives(bench.state(id, DraftKind::Reply));
    assert_eq!(bench.desk.over(message(7)), None);
    // The window went before the command came: the answer gets one of its own.
    bench
        .desk
        .answer(message(7), AnswerKind::Reply, Some(message(7)));
    let (id, _) = bench.opening();
    bench.arrives(bench.state(id, DraftKind::Reply));
    assert_eq!(bench.desk.windows(), [id]);
}

#[test]
fn a_mail_to_the_people_of_a_meeting_is_from_its_account() {
    let mut bench = Bench::new();
    let account = "0198c6de-0000-7000-8000-000000000001"
        .parse()
        .expect("an account's id");
    let mara = Recipient::new("Mara", "mara@example.com".parse().expect("an address"));
    bench
        .desk
        .write_to_people(account, vec![mara.clone()], &Subject::new("Stand-up"));
    let (id, start) = bench.opening();
    let Start::Filled {
        account: from,
        to,
        cc,
        bcc,
        subject,
        text,
    } = start
    else {
        panic!("filled in from the meeting: {start:?}");
    };
    assert_eq!((from, to), (Some(account), vec![mara]));
    assert_eq!((cc, bcc), (Vec::new(), Vec::new()));
    assert_eq!((subject.as_str(), text.as_str()), ("Stand-up", ""));
    bench.arrives(bench.state(id, DraftKind::New));
    assert_eq!(bench.desk.windows(), [id]);
}

#[test]
fn a_mail_to_one_person_can_begin_with_its_words() {
    let mut bench = Bench::new();
    let account = "0198c6de-0000-7000-8000-000000000001"
        .parse()
        .expect("an account's id");
    let mara = Recipient::new("Mara", "mara@example.com".parse().expect("an address"));
    bench.desk.write_to_one(
        account,
        Some(mara.clone()),
        "Could you?".to_owned(),
        "Hi Mara".to_owned(),
    );
    let (_, start) = bench.opening();
    let filled = Start::Filled {
        account: Some(account),
        to: vec![mara],
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: "Could you?".to_owned(),
        text: "Hi Mara".to_owned(),
    };
    assert_eq!(start, filled);
}

#[test]
fn a_mail_link_is_written_on_in_a_window_and_says_that_it_wanted_a_file() {
    for wanted_file in [false, true] {
        let mut bench = Bench::new();
        let link = MailLink {
            subject: "Hello".to_owned(),
            wanted_file,
            ..MailLink::default()
        };
        bench.desk.write_to(link);
        let (id, start) = bench.opening();
        let Start::Filled {
            account: None,
            subject,
            ..
        } = start
        else {
            panic!("filled in from the link: {start:?}");
        };
        assert_eq!(subject, "Hello");
        bench.arrives(bench.state(id, DraftKind::New));
        assert_eq!(bench.desk.windows(), [id]);
        assert_eq!(bench.desk.notes(id).link, wanted_file);
        bench.desk.change_notes(id, |notes| notes.link = false);
        assert_eq!(bench.desk.notes(id), Notes::default());
    }
}

#[test]
fn drafts_that_were_open_come_back_and_say_from_when_they_are() {
    let mut bench = Bench::new();
    let at = Timestamp::from_unix_millis(NOW);
    bench.desk.open_again(vec![draft(3), draft(4)], at);
    let opened: Vec<(ComposeId, Start)> = bench
        .sent()
        .into_iter()
        .filter_map(|command| match command {
            WritingCommand::Open { compose, start } => Some((compose, start)),
            _ => None,
        })
        .collect();
    let starts: Vec<Start> = opened.iter().map(|(_, start)| start.clone()).collect();
    assert_eq!(starts, [Start::Draft(draft(3)), Start::Draft(draft(4))]);
    let (first, second) = (opened[0].0, opened[1].0);
    assert_eq!(bench.desk.notes(first).recovered, Some(at));
    bench.arrives(DraftState {
        draft: Some(draft(3)),
        ..bench.state(first, DraftKind::New)
    });
    assert_eq!(bench.desk.drafts(), [draft(3)]);
    // One that cannot be opened leaves nothing behind.
    bench.hear(WritingEvent::NotOpened {
        compose: second,
        problem: problem(ProblemReason::NotFound),
    });
    assert_eq!(bench.desk.notes(second), Notes::default());
    // Neither does one that is closed.
    bench.closed(
        first,
        Closed::Kept {
            draft: Some(draft(3)),
            online: true,
        },
    );
    assert_eq!(bench.desk.notes(first), Notes::default());
}

#[test]
fn a_draft_changed_elsewhere_can_be_looked_at_or_kept() {
    let changed = |still_draft| {
        WritingEvent::Notice(Notice::ChangedElsewhere {
            draft: draft(3),
            subject: "Hello".to_owned(),
            still_draft,
            changed_at: None,
        })
    };
    let open = |bench: &mut Bench| {
        let id = bench.new_mail();
        bench.hear(WritingEvent::State(Box::new(DraftState {
            draft: Some(draft(3)),
            ..bench.state(id, DraftKind::New)
        })));
        id
    };
    let mut bench = Bench::new();
    let id = open(&mut bench);
    // Nothing to answer yet: nothing happens.
    bench.desk.show_other_version(id);
    bench.desk.keep_this_version(id);
    assert_eq!(bench.desk.take_effects(), []);

    bench.hear(changed(true));
    assert_eq!(bench.desk.take_effects(), [], "said over its text");
    assert_eq!(bench.desk.notes(id).other, Some(Changed(None)));
    bench.desk.show_other_version(id);
    let (_, start) = bench.opening();
    assert_eq!(start, Start::OtherVersion(draft(3)));
    assert_eq!(bench.desk.notes(id).other, None);

    bench.hear(changed(true));
    bench.desk.keep_this_version(id);
    let drop = WritingCommand::DropOtherVersion { draft: draft(3) };
    assert_eq!(bench.sent(), [drop]);
    assert_eq!(bench.desk.notes(id).other, None);
    // It was changed there once more before it could be deleted.
    bench.hear(changed(true));
    assert_eq!(bench.desk.notes(id).other, Some(Changed(None)));
    bench.desk.keep_this_version(id);
    assert_eq!(bench.sent().len(), 1);

    // Sent or deleted there, or its window is closed: a toast says it.
    bench.hear(changed(false));
    bench.told();
    bench.closed(
        id,
        Closed::Kept {
            draft: Some(draft(3)),
            online: true,
        },
    );
    bench.desk.take_effects();
    bench.hear(changed(true));
    bench.told();
}

fn changed_elsewhere(still_draft: bool) -> WritingEvent {
    WritingEvent::Notice(Notice::ChangedElsewhere {
        draft: draft(3),
        subject: "Plan".to_owned(),
        still_draft,
        changed_at: None,
    })
}

/// A new mail that is the draft of [`changed_elsewhere`].
fn open_draft(bench: &mut Bench) -> ComposeId {
    let id = bench.new_mail();
    bench.hear(WritingEvent::State(Box::new(DraftState {
        draft: Some(draft(3)),
        ..bench.state(id, DraftKind::New)
    })));
    id
}

#[test]
fn a_mail_that_was_sent_elsewhere_stays_with_no_more_than_the_toast() {
    let mut bench = Bench::new();
    let id = open_draft(&mut bench);
    bench.desk.send_mail(id, false);
    bench.hear(changed_elsewhere(false));
    bench.told();
    bench.hear(WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::SentElsewhere,
    });
    let face = bench.face(id);
    assert!(!face.held);
    assert_eq!((face.ask_kind, face.problem_text.as_str()), ("", ""));
}

#[test]
fn a_mail_that_is_sent_goes_on_when_another_version_is_a_draft_too() {
    let mut bench = Bench::new();
    let id = open_draft(&mut bench);
    bench.desk.send_mail(id, false);
    assert!(bench.face(id).held);
    bench.hear(changed_elsewhere(true));
    assert!(bench.face(id).held);
}

#[test]
fn a_mail_that_another_device_sent_can_be_written_in_again() {
    let mut bench = Bench::new();
    let id = open_draft(&mut bench);
    bench.desk.send_mail(id, false);
    bench.hear(changed_elsewhere(false));
    assert!(!bench.face(id).held);
    assert_eq!(bench.told().kind, "info");
}

#[test]
fn closing_and_discarding_go_on_whatever_another_device_did() {
    let mut bench = Bench::new();
    let id = open_draft(&mut bench);
    for discards in [false, true] {
        if discards {
            bench.desk.discard(id);
        } else {
            bench.desk.close(id, false);
        }
        for still_draft in [true, false] {
            bench.hear(changed_elsewhere(still_draft));
            assert!(bench.face(id).held, "{discards} {still_draft}");
        }
    }
}

#[test]
fn what_another_device_did_to_a_mail_closed_meanwhile_is_said_and_touches_no_other() {
    let mut bench = Bench::new();
    let id = open_draft(&mut bench);
    bench.desk.send_mail(id, false);
    let other = bench.new_mail();
    bench.desk.send_mail(other, false);
    bench.closed(id, Closed::Nothing);
    bench.desk.take_effects();
    for still_draft in [true, false] {
        bench.hear(changed_elsewhere(still_draft));
        assert_eq!(bench.told().kind, "info");
        assert!(bench.face(other).held);
    }
}

#[test]
fn a_mail_that_goes_takes_nothing_more_unless_it_waits() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let name = SafeFileName::new("photos.zip");
    let state = |bench: &Bench, copying: bool, save| DraftState {
        copying: copying.then(|| name.clone()).into_iter().collect(),
        save,
        ..bench.state(id, DraftKind::New)
    };
    let shows = |bench: &Bench| {
        let face = bench.face(id);
        (face.held, face.save_text)
    };
    let wait = "photos.zip is attached";
    assert!(!bench.face(id).held);
    bench.desk.send_mail(id, false);
    assert!(bench.face(id).held);

    // A file is still being copied: the mail can be written on, and it is said why it is still there.
    let copying = state(&bench, true, SaveState::Saving);
    bench.hear(WritingEvent::State(Box::new(copying.clone())));
    assert_eq!(shows(&bench), (false, format!("Will send when {wait}")));
    // Closing does not take the sending back.
    bench.desk.close(id, false);
    assert_eq!(shows(&bench), (false, format!("Will send when {wait}")));
    let ready = state(&bench, false, SaveState::Saving);
    bench.hear(WritingEvent::State(Box::new(ready.clone())));
    assert_eq!(shows(&bench), (true, "Saving\u{2026}".to_owned()));

    // Whatever says that it stays gives it back.
    let stays = [
        WritingEvent::Blocked {
            compose: id,
            blocker: SendBlocker::NoRecipient,
        },
        WritingEvent::Asked {
            compose: id,
            question: Question::Subject,
        },
        WritingEvent::CannotKeep {
            compose: id,
            problem: problem(ProblemReason::Storage),
        },
        WritingEvent::State(Box::new(state(
            &bench,
            false,
            SaveState::Error(problem(ProblemReason::Storage)),
        ))),
    ];
    for event in stays {
        bench.desk.send_mail(id, false);
        assert!(bench.face(id).held);
        bench.hear(event);
        assert!(!bench.face(id).held);
    }

    bench.hear(WritingEvent::State(Box::new(copying)));
    bench.desk.close(id, false);
    assert_eq!(shows(&bench), (false, format!("Will close when {wait}")));
    // Throwing it away waits for nothing.
    bench.desk.discard(id);
    assert!(bench.face(id).held);
}

#[test]
fn somebody_half_typed_is_asked_for_before_the_mail_goes() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    assert_eq!(bench.desk.typed(id, Field::To, "tom"), "tom");
    assert_eq!(bench.sent(), [], "the core has whole entries only");
    bench.desk.send_mail(id, false);
    bench.sent();
    bench.desk.typed(id, Field::To, "tom@");
    let edited = [WritingCommand::Edited { compose: id }];
    assert_eq!(bench.sent(), edited);
    let texts = || ["<p>New</p>", "", ""].map(str::to_owned);
    // It is asked for while it waits: there is still more to come.
    bench.desk.content(id, texts());
    let sent = bench.sent();
    assert!(matches!(sent[0], WritingCommand::Content { .. }));
    assert_eq!(sent[1..], edited);
    bench.desk.add(id, Field::To, "tom@example.com");
    bench.sent();
    bench.desk.content(id, texts());
    let sent = bench.sent();
    assert!(matches!(sent[..], [WritingCommand::Content { .. }]));
}

#[test]
fn a_copy_that_another_device_sent_is_said() {
    let mut bench = Bench::new();
    bench.hear(WritingEvent::Notice(Notice::OtherKept {
        draft: draft(3),
        subject: "Site plan".to_owned(),
        was_sent: true,
        changed_at: None,
    }));
    let told = bench.told();
    assert_eq!(
        told.text,
        "\u{201c}Site plan\u{201d} was sent from another device. It is in Sent Items."
    );
    assert!(told.offer.is_none() && !told.error);
}

#[test]
fn a_version_of_another_device_that_was_kept_is_said() {
    let mut bench = Bench::new();
    bench.hear(WritingEvent::Notice(Notice::OtherKept {
        draft: draft(3),
        subject: "Site plan".to_owned(),
        was_sent: false,
        changed_at: None,
    }));
    let told = bench.told();
    assert_eq!(
        told.text,
        "\u{201c}Site plan\u{201d} was changed on another device too. That version is still in Drafts."
    );
    assert!(told.offer.is_none() && !told.error);
}

#[test]
fn an_earlier_version_that_is_gone_is_said() {
    let mut bench = Bench::new();
    for (subject, text) in [
        (
            "Lunch",
            "An earlier version of \u{201c}Lunch\u{201d} was sent or changed on another device. It may still be in Drafts.",
        ),
        (
            "",
            "An earlier version of your message was sent or changed on another device. It may still be in Drafts.",
        ),
    ] {
        bench.hear(WritingEvent::Notice(Notice::EarlierGone {
            draft: draft(3),
            subject: subject.to_owned(),
        }));
        let told = bench.told();
        assert_eq!((told.text.as_str(), told.kind), (text, "info"));
        assert!(told.offer.is_none() && !told.error);
    }
}

#[test]
fn a_copy_kept_on_the_server_alone_is_said() {
    let mut bench = Bench::new();
    for (was_sent, text) in [
        (
            false,
            "“Lunch” was changed on another device too. That version is still in Drafts.",
        ),
        (
            true,
            "“Lunch” was sent from another device. It is in Sent Items.",
        ),
    ] {
        bench.hear(WritingEvent::Notice(Notice::CopyKept {
            subject: "Lunch".to_owned(),
            was_sent,
            changed_at: None,
        }));
        let told = bench.told();
        assert_eq!((told.text.as_str(), told.kind), (text, "info"));
        assert!(told.offer.is_none() && !told.error);
    }
}

/// What stands above the text and above the quote of a mail.
fn missing_of(bench: &Bench, id: ComposeId) -> [&'static str; 2] {
    let face = bench.desk.face(id, &calendar(NOW)).expect("a mail");
    [face.text_missing, face.quote_missing]
}

#[test]
fn a_copy_and_a_quote_say_that_a_part_is_missing() {
    // Folded, shown, and folded again after it was changed.
    for (missing, folded, shown, changed) in [
        ([false; 3], ["", ""], ["", ""], ["", ""]),
        (
            [true, false, false],
            [SENTENCE, ""],
            [SENTENCE, ""],
            [SENTENCE, ""],
        ),
        // The editor alone has it shortened; it goes out whole until it is changed.
        (
            [false, true, false],
            ["", ""],
            ["", SENTENCE],
            ["", SENTENCE],
        ),
        (
            [false, true, true],
            ["", SENTENCE],
            ["", SENTENCE],
            ["", SENTENCE],
        ),
    ] {
        let mut bench = Bench::new();
        let [text, quote, sent_quote] = missing;
        bench.missing = Missing {
            text,
            quote,
            sent_quote,
        };
        let id = bench.new_mail();
        assert_eq!(missing_of(&bench, id), folded);
        bench.desk.show_quote(id, true);
        assert_eq!(missing_of(&bench, id), shown);
        bench.desk.edited(id, Part::Body);
        bench.desk.show_quote(id, false);
        assert_eq!(missing_of(&bench, id), folded, "the text is not the quote");
        bench.desk.edited(id, Part::Quote);
        assert_eq!(missing_of(&bench, id), changed);
    }
}

#[test]
fn what_was_pasted_as_words_is_said_where_it_is() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.pasted_in_part(id, Part::Quote);
    assert_eq!(missing_of(&bench, id), ["", SENTENCE]);
    bench.desk.pasted_in_part(id, Part::Signature);
    assert_eq!(missing_of(&bench, id), [SENTENCE; 2]);
}

// --- Encryption (DESIGN §3.40) ------------------------------------------------------------------

/// The core says this of the mail's encryption.
fn protects(bench: &mut Bench, id: ComposeId, protection: WritingProtection) {
    let state = DraftState {
        protection,
        ..bench.state(id, DraftKind::New)
    };
    bench.hear(WritingEvent::State(Box::new(state)));
}

fn encrypted(bar: my_mail_core::writing::ProtectionBar) -> WritingProtection {
    WritingProtection {
        can: true,
        wanted: MailProtection::Encrypted,
        bar,
        ..WritingProtection::default()
    }
}

fn protection(bench: &Bench, id: ComposeId) -> protecting::Face {
    bench.desk.protection(id, &calendar(NOW)).expect("a mail")
}

fn paul() -> Recipient {
    let list = list("Paul Novak <paul.novak@example.com>");
    let paul = list.recipients().next().cloned();
    paul.expect("a person")
}

#[test]
fn the_switch_moves_when_it_is_pressed() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    assert!(!protection(&bench, id).can);
    let bar = my_mail_core::writing::ProtectionBar::Nothing;
    let none = WritingProtection {
        wanted: MailProtection::None,
        ..encrypted(bar.clone())
    };
    protects(&mut bench, id, none.clone());
    assert_eq!(protection(&bench, id).mode, "none");
    bench.desk.protect(id, MailProtection::Encrypted);
    assert_eq!(protection(&bench, id).mode, "encrypted");
    let asked = WritingCommand::SetProtection {
        compose: id,
        protection: MailProtection::Encrypted,
    };
    assert_eq!(bench.sent(), [asked]);
    // What the core said before it heard of it doesn't turn it back.
    protects(&mut bench, id, none);
    assert_eq!(protection(&bench, id).mode, "encrypted");
    bench.desk.protect(id, MailProtection::Encrypted);
    assert_eq!(bench.sent(), [], "it is on already");
    protects(&mut bench, id, encrypted(bar));
    assert_eq!(protection(&bench, id).mode, "encrypted");
}

#[test]
fn every_button_of_the_bar_does_its_work() {
    use my_mail_core::writing::ProtectionBar;
    let mut bench = Bench::new();
    let id = bench.new_mail();
    protects(
        &mut bench,
        id,
        encrypted(ProtectionBar::Missing(vec![paul()])),
    );
    let help = |key: Option<&str>| {
        Some(Help {
            person: paul(),
            key: key.map(str::to_owned),
        })
    };
    assert_eq!(bench.desk.act(id, Act::Find), help(None));
    let new = my_mail_core::writing::NewKey {
        person: paul(),
        key: "a1b2".to_owned(),
    };
    protects(
        &mut bench,
        id,
        encrypted(ProtectionBar::AskFirst(vec![new])),
    );
    assert_eq!(bench.desk.act(id, Act::Compare), help(Some("a1b2")));
    for act in [Act::Files, Act::Settings, Act::Encrypt] {
        assert_eq!(bench.desk.act(id, act), None);
    }
    assert_eq!(bench.sent(), [], "nothing for the core");
    let compose = id;
    for (act, command) in [
        (Act::RemoveQuote, WritingCommand::RemoveQuote { compose }),
        (Act::KeepQuote, WritingCommand::KeepQuote { compose }),
        (
            Act::NewKeys,
            // Those the bar shows, and no other.
            WritingCommand::UseNewKeys {
                compose,
                keys: vec!["a1b2".to_owned()],
            },
        ),
        (Act::DontOffer, WritingCommand::DontOffer { compose }),
        (Act::Again, WritingCommand::TryProtectionAgain { compose }),
        (
            Act::UnlockKeyring,
            WritingCommand::UnlockForWriting {
                compose,
                words: None,
            },
        ),
        (Act::Readable, WritingCommand::SendReadable { compose }),
    ] {
        assert_eq!(bench.desk.act(id, act), None);
        assert_eq!(bench.sent(), [command]);
    }
    assert_eq!(protection(&bench, id).mode, "none");
    bench.desk.always_encrypt(id, true);
    let always = WritingCommand::AlwaysEncrypt {
        compose,
        is_on: true,
    };
    assert_eq!(bench.sent(), [always]);

    // Nothing is asked for a mail that is gone.
    bench.closed(id, Closed::Nothing);
    bench.desk.take_effects();
    for act in Act::ALL {
        assert_eq!(bench.desk.act(id, act), None);
    }
    bench.desk.always_encrypt(id, true);
    assert_eq!(bench.sent(), []);
    assert_eq!(bench.desk.protection(id, &calendar(NOW)), None);
}

/// "Sign every message": "Send without encryption" leaves the signature, and the switch says so at once.
#[test]
fn without_encryption_it_is_still_signed() {
    use my_mail_core::writing::ProtectionBar;
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let signs = WritingProtection {
        signs: true,
        ..encrypted(ProtectionBar::Missing(vec![paul()]))
    };
    protects(&mut bench, id, signs.clone());
    bench.desk.act(id, Act::Readable);
    assert_eq!(protection(&bench, id).mode, "signed");
    assert_eq!(bench.sent(), [WritingCommand::SendReadable { compose: id }]);
    // Without signing is without anything.
    let signed = WritingProtection {
        wanted: MailProtection::Signed,
        bar: ProtectionBar::KeysSilent,
        ..signs
    };
    protects(&mut bench, id, signed);
    bench.desk.act(id, Act::Readable);
    assert_eq!(protection(&bench, id).mode, "none");
}

#[test]
fn send_that_stops_leads_to_the_bar() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.hear(WritingEvent::Blocked {
        compose: id,
        blocker: SendBlocker::Protection,
    });
    let effects = bench.desk.take_effects();
    let to_the_bar =
        |effect: &Effect| matches!(effect, Effect::Signal(which, Signal::Bar) if *which == id);
    assert_eq!(effects.iter().filter(|one| to_the_bar(one)).count(), 1);
    assert_eq!(bench.face(id).ask_kind, "");
}

#[test]
fn a_passphrase_is_tried_once_at_a_time() {
    use my_mail_core::writing::{OwnKeyTrouble, ProtectionBar};
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let key = my_mail_core::keys::OwnKeyId::from_bytes([1; 16]);
    let ask = encrypted(ProtectionBar::OwnKey(OwnKeyTrouble::Ask(key)));
    protects(&mut bench, id, ask.clone());
    let before = protection(&bench, id).bar;
    assert!(before.asks && !before.busy);
    bench.desk.unlock(id, None);
    bench.desk.unlock(id, None);
    assert_eq!(bench.sent().len(), 1);
    let waits = protection(&bench, id).bar;
    assert!(waits.busy && waits.piece != before.piece);
    // Other news of the mail don't end the waiting.
    protects(&mut bench, id, ask);
    assert!(protection(&bench, id).bar.busy);
    let answer = |is_done| WritingEvent::Unlocked {
        compose: id,
        is_done,
    };
    bench.hear(answer(false));
    let refused = protection(&bench, id).bar;
    assert!(!refused.busy && !refused.problem.is_empty());
    bench.desk.unlock(id, None);
    bench.hear(answer(true));
    let done = protection(&bench, id).bar;
    assert!(!done.busy && done.problem.is_empty());
}

#[test]
fn the_chips_say_who_can_read_it() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    bench.desk.add(
        id,
        Field::To,
        "Paul Novak <paul.novak@example.com>, nonsense",
    );
    let marks = |bench: &Bench| -> Vec<&str> {
        let entries = bench.desk.entries(id, Field::To).expect("the field");
        entries.iter().map(|(_, mark)| mark.icon()).collect()
    };
    assert_eq!(marks(&bench), ["", ""]);
    let bar = my_mail_core::writing::ProtectionBar::Nothing;
    let to = list("Paul Novak <paul.novak@example.com>, nonsense");
    let state = DraftState {
        to,
        protection: WritingProtection {
            people: vec![("paul.novak@example.com".to_owned(), false)],
            ..encrypted(bar)
        },
        ..bench.state(id, DraftKind::New)
    };
    bench.hear(WritingEvent::State(Box::new(state)));
    assert_eq!(marks(&bench), ["warning", ""]);
}

/// It is never taken to the server, so nothing promises that it will be.
#[test]
fn a_draft_that_is_encrypted_is_said_to_be_here_alone() {
    let mut bench = Bench::new();
    let id = bench.new_mail();
    let says = |bench: &mut Bench, wanted| {
        let state = DraftState {
            save: SaveState::Local {
                at: Timestamp::from_unix_millis(NOW),
            },
            protection: WritingProtection {
                wanted,
                ..encrypted(my_mail_core::writing::ProtectionBar::Nothing)
            },
            ..bench.state(id, DraftKind::New)
        };
        bench.hear(WritingEvent::State(Box::new(state)));
        bench.face(id).save_text
    };
    assert!(says(&mut bench, MailProtection::None).contains("back online"));
    assert_eq!(
        says(&mut bench, MailProtection::Encrypted),
        "Saved on this computer"
    );
}
