use my_mail_core::writing::{FailureReason, OutboxState, RecipientEntry, RecipientList};
use my_mail_core::{AccountKind, AccountSummary, Recipient, Timestamp};

use super::super::mail_data::{MailData, tests::account};
use super::super::when::tests::calendar;
use super::*;

const NOW: i64 = 1_797_325_200_000;

fn draft(id: i64) -> DraftId {
    DraftId::from_raw(id).expect("a draft's id")
}

struct Bench {
    view: OutboxView,
    work: AccountSummary,
}

impl Bench {
    fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let mut view = OutboxView::default();
        view.apply(&Event::Accounts(vec![work.clone()]));
        Self { view, work }
    }

    fn message(&self, id: i64, state: OutboxState) -> OutboxMessage {
        let mut people = RecipientList::new();
        people.add_text("Sam Lee <sam@example.com>, aiko@example.com");
        OutboxMessage {
            draft: draft(id),
            account: self.work.id,
            people: people.entries().to_vec(),
            subject: format!("Mail {id}"),
            queued_at: Timestamp::from_unix_millis(NOW),
            state,
            is_about_meeting: false,
        }
    }

    fn show(&mut self, messages: Vec<OutboxMessage>) -> Vec<Effect> {
        self.view
            .apply(&Event::Writing(WritingEvent::Outbox(messages)));
        self.view.take_effects()
    }
}

fn unsure() -> OutboxState {
    OutboxState::Unsure
}

#[test]
fn rows_say_who_what_and_why() {
    let mut bench = Bench::new();
    let failed = OutboxState::Failed {
        reason: FailureReason::TooLarge,
        files: Vec::new(),
    };
    let messages = vec![
        bench.message(1, unsure()),
        bench.message(2, failed),
        bench.message(3, OutboxState::Offline),
    ];
    assert_eq!(bench.show(messages.clone()), [Effect::Counts(3, 2)]);
    assert_eq!(bench.show(messages), [], "the same is no news");
    let rows = bench.view.rows(&calendar(NOW));
    assert_eq!(rows[0].section, "Needs you");
    assert_eq!(rows[2].section, "Goes by itself");
    assert_eq!(rows[0].person, "Sam Lee, 1 more");
    assert_eq!(rows[0].initials, "SL");
    assert_eq!(rows[1].state_text, "Couldn't send: too large for Work");
    assert_eq!(
        rows[2].spoken_name,
        "Sam Lee, 1 more. Mail 3. Waiting for the connection. 09:00."
    );
    let face = bench.view.face(&calendar(NOW));
    assert_eq!((face.current_row, &*face.count_text), (-1, "3 messages"));
}

#[test]
fn the_chosen_message_is_explained_and_its_text_asked_for_once() {
    let mut bench = Bench::new();
    let messages = vec![
        bench.message(1, OutboxState::Offline),
        bench.message(2, unsure()),
    ];
    bench.show(messages);
    bench.view.opened(Some(draft(2)));
    let ask = |id| Effect::Send(WritingCommand::QueryOutboxText { draft: draft(id) });
    assert_eq!(bench.view.take_effects(), [ask(2)]);
    bench.view.opened(None);
    assert_eq!(bench.view.current(), Some(1), "it stays chosen");
    let text = |id| {
        Event::Writing(WritingEvent::OutboxText {
            draft: draft(id),
            text: "Hello".to_owned(),
        })
    };
    bench.view.apply(&text(2));
    bench.view.apply(&text(9));
    let face = bench.view.face(&calendar(NOW));
    assert_eq!(face.body_text, "Hello");
    assert_eq!(face.address, "alex.morgan@example.com");
    assert_eq!(
        face.recipients,
        "to Sam Lee, aiko@example.com · Today 09:00"
    );
    assert_eq!(face.actions, ["look", "again", "sent"]);
    bench.view.step(-1);
    bench.view.step(-1);
    assert_eq!(bench.view.take_effects(), [ask(1)]);
    bench.view.step(1);
    bench.view.step(1);
    bench.view.select(9);
    assert_eq!(bench.view.current(), Some(1));
    assert_eq!(bench.view.take_effects(), [], "its text is known");
}

#[test]
fn every_action_goes_to_the_chosen_message_and_only_while_it_is_offered() {
    let mut bench = Bench::new();
    bench.view.act("again");
    assert_eq!(bench.view.take_effects(), [], "nothing is chosen");
    bench.show(vec![bench.message(1, unsure())]);
    bench.view.opened(None);
    bench.view.take_effects();
    for action in [
        "look",
        "again",
        "sent",
        "edit",
        "delete",
        "without-file",
        "x",
    ] {
        bench.view.act(action);
    }
    let one = draft(1);
    assert_eq!(
        bench.view.take_effects(),
        [
            Effect::Send(WritingCommand::Look { draft: one }),
            Effect::Send(WritingCommand::SendAgain { draft: one }),
            Effect::Send(WritingCommand::WasSent { draft: one }),
            Effect::Edit(one),
            Effect::Deleted(one),
        ]
    );
    // It is on its way now: "Send again" pressed at that moment would send it twice.
    let sending = bench.message(1, OutboxState::Sending);
    bench.show(vec![sending]);
    bench.view.act("again");
    assert_eq!(bench.view.take_effects(), []);
    let sign_in = bench.message(1, OutboxState::SignIn);
    bench.show(vec![sign_in]);
    bench.view.act("sign-in");
    assert_eq!(bench.view.take_effects(), [Effect::SignIn(bench.work.id)]);
    let files = bench.message(1, OutboxState::Files { sent: 1, total: 4 });
    bench.show(vec![files]);
    bench.view.act("without-file");
    let without = Effect::Send(WritingCommand::SendWithoutFiles {
        draft: one,
        files: Vec::new(),
    });
    assert_eq!(bench.view.take_effects(), [without], "all of them");
}

/// my-mail wrote it by itself: it is sent again or deleted, and never becomes a draft.
#[test]
fn a_mail_about_a_meeting_is_never_edited() {
    let mut bench = Bench::new();
    let failed = || OutboxState::Failed {
        reason: FailureReason::Refused,
        files: Vec::new(),
    };
    let one = draft(1);
    bench.show(vec![bench.message(1, failed())]);
    bench.view.opened(None);
    let face = bench.view.face(&calendar(NOW));
    assert!(face.can_edit && face.has_primary);
    assert_eq!(face.actions, ["edit", "again"]);
    let meeting = |state| OutboxMessage {
        is_about_meeting: true,
        ..bench.message(1, state)
    };
    let (failed, unsure) = (meeting(failed()), meeting(unsure()));
    bench.show(vec![failed]);
    let face = bench.view.face(&calendar(NOW));
    assert!(!face.can_edit && face.has_primary);
    assert_eq!(
        (face.actions, face.action_texts),
        (vec!["again"], vec!["Try again".to_owned()])
    );
    bench.view.take_effects();
    for action in ["edit", "again", "delete"] {
        bench.view.act(action);
    }
    let again = Effect::Send(WritingCommand::SendAgain { draft: one });
    assert_eq!(bench.view.take_effects(), [again, Effect::Deleted(one)]);
    bench.show(vec![unsure]);
    let face = bench.view.face(&calendar(NOW));
    assert_eq!(face.actions, ["look", "again", "sent"]);
}

fn person(name: &str, address: &str) -> Recipient {
    Recipient::new(name, address.parse().expect("an address"))
}

#[test]
fn who_did_not_get_it_is_named_and_gets_it_alone() {
    let mut bench = Bench::new();
    let club = AccountSummary {
        server: Some("mail.example.org".to_owned()),
        ..account(AccountKind::MailServer, "club@example.org")
    };
    bench
        .view
        .apply(&Event::Accounts(vec![bench.work.clone(), club.clone()]));
    let got = vec![
        person("Priya Raman", "priya@example.com"),
        person("Lena Vogt", "lena@example.com"),
    ];
    let paul = person("Paul Novak", "paul.novak@example.com");
    let partly = |missed: Vec<Recipient>, is_bcc| OutboxState::PartlySent {
        reason: FailureReason::RecipientRefused,
        got: got.clone(),
        missed,
        is_bcc,
    };
    let mut message = bench.message(1, partly(vec![paul.clone()], true));
    message.account = club.id;
    let one = message.draft;
    bench.show(vec![message.clone()]);
    let row = bench.view.rows(&calendar(NOW)).remove(0);
    assert_eq!(
        (row.section, row.kind, &*row.state_text),
        ("Needs you", "failed", "Paul didn't get it")
    );
    bench.view.select(0);
    let face = bench.view.face(&calendar(NOW));
    assert_eq!(face.problem_title, "Paul didn't get it");
    assert_eq!(
        face.problem_text,
        "Sent to Priya and Lena. Paul (Bcc) did not get it: the mail server refused paul.novak@example.com."
    );
    assert_eq!(
        (face.actions, face.action_texts),
        (vec!["again"], vec!["Send to Paul again".to_owned()])
    );
    // Somebody has it, so it is no draft any more.
    assert!(!face.can_edit);
    bench.view.take_effects();
    bench.view.act("edit");
    bench.view.act("again");
    let again = Effect::Send(WritingCommand::SendAgain { draft: one });
    assert_eq!(bench.view.take_effects(), [again]);

    let ray = person("Ray", "ray@example.com");
    message.state = partly(vec![paul, ray], false);
    bench.show(vec![message]);
    let face = bench.view.face(&calendar(NOW));
    assert_eq!(face.problem_title, "2 people didn't get it");
    assert!(face.problem_text.contains(" Paul and Ray did not get it: "));
    assert_eq!(face.action_texts, ["Send to them again"]);
}

#[test]
fn an_address_the_server_cannot_take_is_named_with_its_letter() {
    let mut bench = Bench::new();
    let state = OutboxState::Failed {
        reason: FailureReason::InternationalAddress,
        files: Vec::new(),
    };
    let mut message = bench.message(1, state);
    message.people = vec![
        RecipientEntry::Valid(person("Mara", "mara@example.com")),
        RecipientEntry::Valid(person("", "jo\u{308}rg@example.net")),
    ];
    bench.show(vec![message]);
    bench.view.select(0);
    let face = bench.view.face(&calendar(NOW));
    assert_eq!(face.problem_title, "Couldn't send this message");
    assert!(
        face.problem_text.ends_with(
            ": it doesn't take the letter “ö” in an address. Nobody received the message."
        ),
        "{}",
        face.problem_text
    );
    // Another try ends the same way.
    assert_eq!(face.actions, ["edit"]);
}

#[test]
fn news_of_the_chosen_message_is_said_and_percents_are_not() {
    let mut bench = Bench::new();
    let files = |bench: &Bench, sent| bench.message(1, OutboxState::Files { sent, total: 100 });
    bench.show(vec![files(&bench, 10)]);
    bench.view.opened(None);
    bench.view.take_effects();
    let more = files(&bench, 60);
    assert_eq!(bench.show(vec![more]), []);
    assert!((bench.view.face(&calendar(NOW)).progress - 0.6).abs() < 1e-9);
    let now = bench.message(1, OutboxState::Offline);
    assert_eq!(
        bench.show(vec![now]),
        [Effect::Announce("Waiting for the connection".to_owned())]
    );
}

#[test]
fn the_next_one_is_chosen_when_the_chosen_one_is_sent() {
    let mut bench = Bench::new();
    let all: Vec<OutboxMessage> = (1..=3)
        .map(|id| bench.message(id, OutboxState::Waiting))
        .collect();
    bench.show(all.clone());
    bench.view.opened(Some(draft(3)));
    bench.show(all[..2].to_vec());
    assert_eq!(bench.view.current(), Some(1));
    bench.show(Vec::new());
    assert_eq!(bench.view.current(), None);
    assert!(bench.view.is_empty());
    assert_eq!(bench.view.face(&calendar(NOW)).current_row, -1);
}

#[test]
fn a_message_sent_from_another_device_is_never_sent_again() {
    let mut bench = Bench::new();
    let messages = vec![
        bench.message(1, OutboxState::AlreadySent),
        bench.message(2, OutboxState::DeletedElsewhere),
    ];
    assert_eq!(bench.show(messages), [Effect::Counts(2, 2)]);
    let rows = bench.view.rows(&calendar(NOW));
    assert!(rows.iter().all(|row| row.section == "Needs you"));
    bench.view.opened(Some(draft(1)));
    bench.view.take_effects();
    assert_eq!(bench.view.face(&calendar(NOW)).actions, ["sent", "edit"]);
    bench.view.act("again");
    assert_eq!(bench.view.take_effects(), []);
    bench.view.act("sent");
    let sent = WritingCommand::WasSent { draft: draft(1) };
    assert_eq!(bench.view.take_effects(), [Effect::Send(sent)]);
    bench.view.act("edit");
    assert_eq!(bench.view.take_effects(), [Effect::Edit(draft(1))]);
    // Nobody has the other one.
    bench.view.select(1);
    bench.view.take_effects();
    bench.view.act("again");
    let again = WritingCommand::SendAgain { draft: draft(2) };
    assert_eq!(bench.view.take_effects(), [Effect::Send(again)]);
}

#[test]
fn a_mail_server_proves_less_and_the_words_say_so() {
    let mut bench = Bench::new();
    bench.work = AccountSummary {
        server: Some("imap.mail.me.com".to_owned()),
        ..account(AccountKind::MailServer, "sam@icloud.com")
    };
    let club = AccountSummary {
        server: Some("mail.example.org".to_owned()),
        ..account(AccountKind::MailServer, "club@example.org")
    };
    let accounts = vec![bench.work.clone(), club.clone()];
    bench.view.apply(&Event::Accounts(accounts));
    let mut other = bench.message(4, unsure());
    other.account = club.id;
    bench.show(vec![
        bench.message(1, unsure()),
        bench.message(2, OutboxState::Checking),
        bench.message(3, OutboxState::SignIn),
        other,
    ]);
    let words: Vec<_> = bench
        .view
        .rows(&calendar(NOW))
        .into_iter()
        .map(|row| (row.kind, row.state_text))
        .collect();
    let needs = "iCloud needs a new password";
    let expected = [
        ("unsure", "We don't know if this was sent"),
        ("waiting", "Finding out if this was sent…"),
        ("sign-in", needs),
        ("unsure", "We don't know if this was sent"),
    ];
    assert_eq!(words, expected.map(|(kind, text)| (kind, text.to_owned())));
    let card = |state: &OutboxState, id| {
        let server = bench.view.data.at_server(id);
        words::explained_at(server.as_ref(), state, "Work", &calendar(NOW))
    };
    let card_unsure = card(&unsure(), bench.work.id);
    assert_eq!(
        card_unsure.text,
        "The connection to iCloud broke at the last moment. my-mail did not find it in Sent, but this server may not keep \
         a copy. Sending again could deliver it twice."
    );
    assert_eq!(card_unsure.actions[0], ("look", "Look in Sent again"));
    assert!(!card_unsure.has_primary, "looking may prove nothing");
    // Gmail keeps a copy of everything, so looking again is worth it.
    let gmail = AccountSummary {
        server: Some("imap.gmail.com".to_owned()),
        ..account(AccountKind::MailServer, "sam@gmail.com")
    };
    let mut data = MailData::default();
    data.apply(&Event::Accounts(vec![gmail.clone()]));
    let kept = words::explained_at(
        data.at_server(gmail.id).as_ref(),
        &unsure(),
        "Work",
        &calendar(NOW),
    );
    assert!(kept.text.ends_with(
        "did not find it in Sent, where Gmail keeps a copy, so it was probably not sent. Sending again could still \
         deliver it twice."
    ));
    assert!(kept.has_primary);
    // So it is where Gmail is reached without a password: then it signs in again in the browser.
    let browser = account(AccountKind::GoogleWorkspace, "sam@example.net");
    data.apply(&Event::Accounts(vec![browser.clone()]));
    let server = data.at_server(browser.id).expect("it has words of its own");
    assert_eq!(
        (&*server.place, server.keeps_copy, server.has_password),
        ("Gmail", true, false)
    );
    let signs_in = words::explained_at(Some(&server), &OutboxState::SignIn, "Work", &calendar(NOW));
    assert_eq!(signs_in.actions, [("sign-in", "Sign in again")]);
    let signs_in = card(&OutboxState::SignIn, bench.work.id);
    assert_eq!(signs_in.title, needs);
    assert_eq!(signs_in.actions, [("sign-in", "Enter password")]);
    let later = OutboxState::Later {
        at: Timestamp::from_unix_millis(NOW),
    };
    assert!(
        card(&later, club.id)
            .text
            .starts_with("The mail server didn't take it yet.")
    );
    let checking = card(&OutboxState::Checking, club.id).text;
    assert!(checking.starts_with("The connection to the mail server broke at the last moment."));
}

fn waits_for_key(reason: FailureReason) -> OutboxState {
    OutboxState::Failed {
        reason,
        files: Vec::new(),
    }
}

/// A passphrase, as the field gives it.
fn typed() -> TypedPassphrase {
    let words = my_mail_core::TypedPassword::new("a made-up phrase".to_owned());
    TypedPassphrase::new(words, false)
}

#[test]
fn a_locked_key_is_opened_in_the_card() {
    let mut bench = Bench::new();
    let messages = vec![
        bench.message(1, waits_for_key(FailureReason::KeyLocked)),
        bench.message(2, unsure()),
    ];
    bench.show(messages);
    let face = |bench: &Bench| bench.view.face(&calendar(NOW));
    // Nothing is chosen yet.
    bench.view.unlock(typed());
    assert_eq!(bench.view.take_effects(), []);

    bench.view.select(0);
    bench.view.take_effects();
    let before = face(&bench);
    assert!(before.asks_passphrase && !before.unlocking);
    assert_eq!(before.kind, "sign-in", "it waits for the user");
    let words = typed();
    bench.view.unlock(words.clone());
    // Pressed twice, it is tried once.
    bench.view.unlock(typed());
    let command = WritingCommand::UnlockToSend {
        draft: draft(1),
        words: Some(words),
    };
    assert_eq!(bench.view.take_effects(), [Effect::Send(command)]);
    let waits = face(&bench);
    assert!(waits.unlocking);
    assert_ne!(waits.passphrase_piece, before.passphrase_piece);

    let answer = |is_done| {
        Event::Writing(WritingEvent::UnlockedToSend {
            draft: draft(1),
            is_done,
        })
    };
    bench.view.apply(&answer(false));
    let refused = face(&bench);
    assert_eq!(
        (refused.unlocking, refused.passphrase_problem),
        (false, WRONG_PASSPHRASE)
    );
    // It isn't said of another message.
    bench.view.select(1);
    assert!(!face(&bench).asks_passphrase);
    assert_eq!(face(&bench).passphrase_problem, "");
    bench.view.apply(&answer(true));
    bench.view.select(0);
    assert_eq!(face(&bench).passphrase_problem, "");
}

#[test]
fn what_an_encrypted_message_needs_is_offered() {
    let mut bench = Bench::new();
    for (reason, action, effect) in [
        (
            FailureReason::KeyringLocked,
            "unlock",
            Effect::Send(WritingCommand::UnlockToSend {
                draft: draft(1),
                words: None,
            }),
        ),
        (FailureReason::KeyUnusable, "bring-in", Effect::BringIn),
        (FailureReason::KeyOver, "settings", Effect::KeySettings),
        (FailureReason::RecipientKey, "edit", Effect::Edit(draft(1))),
        (
            FailureReason::NoKeyring,
            "again",
            Effect::Send(WritingCommand::SendAgain { draft: draft(1) }),
        ),
    ] {
        let message = bench.message(1, waits_for_key(reason));
        bench.show(vec![message]);
        bench.view.select(0);
        bench.view.take_effects();
        let face = bench.view.face(&calendar(NOW));
        assert!(
            face.actions.contains(&action),
            "{reason:?}: {:?}",
            face.actions
        );
        assert!(!face.asks_passphrase && !face.problem_title.is_empty());
        bench.view.act(action);
        assert_eq!(bench.view.take_effects(), [effect], "{reason:?}");
    }
}
