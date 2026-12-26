use my_mail_core::writing::{HiddenPeople, RecipientList};
use my_mail_core::{AccountId, ClaimedAddress, DisplayName, Timestamp};

use super::super::when::tests::calendar;
use super::*;

const NOW: i64 = 1_797_325_200_000;

fn at() -> Timestamp {
    Timestamp::from_unix_millis(NOW)
}

fn draft() -> my_mail_core::writing::DraftId {
    my_mail_core::writing::DraftId::from_raw(1).expect("a draft's id")
}

#[test]
fn how_a_draft_is_kept() {
    let problem = Problem {
        reason: ProblemReason::Storage,
        details: String::new(),
    };
    let saved_with = |uploading, held| SaveState::Saved {
        at: at(),
        uploading,
        held,
    };
    let saved_there = |held| SaveState::SavedThere { at: at(), held };
    let cases = [
        (SaveState::Nothing, "", ""),
        (SaveState::Saving, "saving", "Saving…"),
        (
            saved_with(0, 0),
            "saved",
            "Draft saved 09:00 · also in Outlook on your phone",
        ),
        (
            saved_with(1, 0),
            "saved",
            "Draft saved 09:00 · 1 file still uploading",
        ),
        (
            saved_with(3, 1),
            "saved",
            "Draft saved 09:00 · 3 files still uploading",
        ),
        (
            saved_with(0, 1),
            "saved",
            "Draft saved 09:00 · 1 file waits for your answer",
        ),
        (
            saved_with(0, 2),
            "saved",
            "Draft saved 09:00 · 2 files wait for your answer",
        ),
        (
            SaveState::Local { at: at() },
            "local",
            "Saved on this computer · syncs when you're back online",
        ),
        (
            SaveState::Warning(problem.clone()),
            "warning",
            "Couldn't save the draft online · kept on this computer",
        ),
        (saved_there(0), "saved", "Draft saved 09:00"),
        (
            saved_there(1),
            "saved",
            "Draft saved 09:00 · 1 file waits for your answer",
        ),
        (
            SaveState::Here { at: at() },
            "local",
            "Saved on this computer",
        ),
        (SaveState::Error(problem), "error", "Couldn't save"),
        (
            SaveState::TooLong,
            "error",
            "Couldn't save · the text is too long for a message",
        ),
    ];
    for (save, state, text) in cases {
        let saved = saved(&save, &calendar(NOW));
        assert_eq!((saved.state, &*saved.text), (state, text));
        assert_eq!(saved.short.is_empty(), text.is_empty());
    }
}

#[test]
fn fields_have_names() {
    for own in [Field::To, Field::Cc, Field::Bcc] {
        assert_eq!(field(field_name(own)), Some(own));
    }
    assert_eq!(field("from"), None);
}

#[test]
fn what_stops_a_message_names_it() {
    let nothing = |_: Field, _: usize| None;
    let invalid = SendBlocker::InvalidRecipient {
        field: Field::Cc,
        index: 0,
    };
    assert_eq!(
        stop(
            &invalid,
            |_, _| Some("a\u{202e}b".to_owned()),
            &[],
            "Google"
        ),
        Stop::Field(
            Field::Cc,
            "Fix or remove “ab”. It isn't a full address.".to_owned()
        )
    );
    assert!(matches!(
        stop(&invalid, nothing, &[], "Google"),
        Stop::Field(Field::Cc, _)
    ));
    let many = SendBlocker::TooManyRecipients { count: 501 };
    assert_eq!(
        stop(&many, nothing, &[], "Google"),
        Stop::Field(
            Field::To,
            "501 people are too many for one message. Send it in parts.".to_owned()
        )
    );
    assert_eq!(
        stop(&SendBlocker::File { file: 4 }, nothing, &[], "Google"),
        Stop::File(
            4,
            "A file isn't in the message. Try it again, or send without it.".to_owned()
        )
    );
    let not_kept = SendBlocker::NotKept(Problem {
        reason: ProblemReason::Storage,
        details: String::new(),
    });
    assert!(matches!(
        stop(&not_kept, nothing, &[], "Google"),
        Stop::Said(_)
    ));
}

#[test]
fn cards_say_how_a_file_does() {
    let with = |progress| {
        card(&FileRow {
            id: 1,
            name: SafeFileName::new("plan.pdf"),
            size: 4 << 20,
            progress,
            hidden: None,
        })
    };
    let ready = with(FileProgress::Ready);
    assert_eq!((ready.status, &*ready.note), ("ready", "4 MB"));
    let half = with(FileProgress::Uploading { sent: 2 << 20 });
    assert_eq!(half.note, "4 MB · uploading, 50%");
    assert!((half.progress - 0.5).abs() < 1e-9);
    assert_eq!(with(FileProgress::Waiting).status, "uploading");
    let refused = with(FileProgress::Refused { limit: 3 << 20 });
    assert_eq!(
        (refused.status, &*refused.note),
        ("refused", "4 MB · the limit is 3 MB")
    );
    for (fault, status) in [
        (FileFault::Unreadable, "failed"),
        (FileFault::DiskFull, "failed"),
        (FileFault::Gone, "failed"),
        (FileFault::Refused, "failed"),
        (FileFault::CutOff, "failed"),
        (FileFault::Damaged, "failed"),
        // Trying again would not help.
        (FileFault::TooLarge, "refused"),
    ] {
        assert_eq!(with(FileProgress::Failed(fault)).status, status);
    }
    assert_eq!(
        (percent(0, 0), percent(10, 10), percent(999, 1000)),
        (0, 99, 99)
    );
    assert!(part(1, 0).abs() < 1e-9);
}

#[test]
fn files_that_come_and_fail_are_spoken() {
    let row = |id, name: &str, progress| {
        let name = SafeFileName::new(name);
        let size = 4 << 20;
        let file = FileRow {
            id,
            name,
            size,
            progress,
            hidden: None,
        };
        (id, card(&file))
    };
    let plan = |id, progress| row(id, "plan.pdf", progress);
    let failed = || FileProgress::Failed(FileFault::Refused);
    let waits = [plan(1, FileProgress::Waiting)];
    assert_eq!(spoken_files(&[], &waits), "plan.pdf attached");
    // Its copy has another number; that it goes up is no news, nor that it is up.
    let up = [plan(7, FileProgress::Uploading { sent: 1 })];
    assert_eq!(spoken_files(&waits, &up), "");
    assert_eq!(spoken_files(&up, &[plan(7, FileProgress::Ready)]), "");
    assert_eq!(spoken_files(&up, &[]), "");
    let broken = [plan(7, failed())];
    let words = "plan.pdf: Couldn't upload.";
    assert_eq!(spoken_files(&up, &broken), words);
    assert_eq!(spoken_files(&broken, &broken), "");
    // The same file once more is another one.
    let twice = [plan(7, FileProgress::Ready), plan(8, FileProgress::Waiting)];
    assert_eq!(
        spoken_files(&[plan(7, FileProgress::Ready)], &twice),
        "plan.pdf attached"
    );
    let several = [
        plan(1, FileProgress::Waiting),
        row(2, "notes.txt", FileProgress::Waiting),
        row(3, "film.mov", FileProgress::Refused { limit: 3 << 20 }),
    ];
    assert_eq!(
        spoken_files(&[], &several),
        "2 files attached. film.mov: 4 MB · the limit is 3 MB"
    );
}

#[test]
fn people_are_counted_and_spoken() {
    let mut list = RecipientList::new();
    assert_eq!(people(list.entries()).0, "(No recipients)");
    list.add_text("Sam Lee <sam@example.com>; aiko@example.com; nobody");
    let entries = list.entries();
    assert_eq!(
        people(entries),
        ("Sam Lee, 2 more".to_owned(), "SL".to_owned())
    );
    assert_eq!(spoken_entry(&entries[0]), "Sam Lee, sam@example.com");
    assert_eq!(spoken_entry(&entries[1]), "aiko@example.com");
    assert_eq!(
        spoken_entry(&entries[2]),
        "nobody. This isn't a valid address"
    );
    assert_eq!(entry_text(&entries[2]), "nobody");
    assert_eq!(only_to(None), "Reply only to the sender");
}

#[test]
fn long_subjects_are_cut_at_a_word() {
    assert_eq!(named(""), "your message");
    assert_eq!(named("Plan"), "“Plan”");
    assert_eq!(
        named("Re: Deploy window moved to Thursday night"),
        "“Re: Deploy window moved to…”"
    );
    let word = "x".repeat(60);
    assert_eq!(named(&word), format!("“{}…”", "x".repeat(30)));
}

#[test]
fn marks_are_in_order_and_apart() {
    assert_eq!(in_order(&[(6, 2), (0, 3), (2, 2), (8, 1)]), [0..4, 6..9]);
    assert_eq!(in_order(&[]), Vec::<std::ops::Range<usize>>::new());
}

#[test]
fn quotes_are_introduced_with_what_is_known() {
    let calendar = calendar(NOW);
    assert_eq!(quote_intro("Tom", None, &calendar), "Tom wrote:");
    assert_eq!(quote_intro("", None, &calendar), "");
    assert!(quote_intro("", Some(at()), &calendar).ends_with("09:00:"));
}

#[test]
fn every_reason_has_words_on_all_three_places() {
    for reason in [
        FailureReason::RecipientRefused,
        FailureReason::TooLarge,
        FailureReason::SendingNotAllowed,
        FailureReason::FromRefused,
        FailureReason::InternationalAddress,
        FailureReason::AttachmentFailed,
        FailureReason::Refused,
        FailureReason::TriedTooOften,
    ] {
        let failed = Notice::Failed {
            draft: draft(),
            subject: String::new(),
            account: AccountId::random(),
            reason,
            files: Vec::new(),
            missed: Vec::new(),
        };
        assert!(notice(&failed, "Work", MICROSOFT).starts_with("Couldn't send your message: "));
        let state = OutboxState::Failed {
            reason,
            files: vec![SafeFileName::new("plan.pdf")],
        };
        let (kind, _) = outbox_state(&state, "Work", &calendar(NOW));
        assert_eq!(kind, "failed");
        let card = explained(&state, "Work", &calendar(NOW));
        assert!(card.text.contains("Nobody has received it yet."));
        assert_eq!(card.actions[1].0, "again");
    }
    let file = OutboxState::Failed {
        reason: FailureReason::AttachmentFailed,
        files: vec![SafeFileName::new("plan.pdf"), SafeFileName::new("b.pdf")],
    };
    assert_eq!(
        explained(&file, "Work", &calendar(NOW)).text,
        "2 files couldn't be uploaded. Nobody has received it yet. Try again, or remove the files."
    );
}

/// Those that a mail about a meeting, or an account at another provider, can end with, too.
#[test]
fn no_reason_is_called_something_unexpected() {
    for reason in [
        FailureReason::RecipientRefused,
        FailureReason::TooLarge,
        FailureReason::SendingNotAllowed,
        FailureReason::FromRefused,
        FailureReason::InternationalAddress,
        FailureReason::AttachmentFailed,
        FailureReason::FileDamaged,
        FailureReason::Refused,
        FailureReason::TriedTooOften,
        FailureReason::SentElsewhere,
        FailureReason::DeletedElsewhere,
        FailureReason::GoneFromServer,
        FailureReason::KeyringLocked,
        FailureReason::NoKeyring,
        FailureReason::KeyLocked,
        FailureReason::KeyUnusable,
        FailureReason::KeyOver,
        FailureReason::RecipientKey,
        FailureReason::NoEncryption,
    ] {
        let words = why(reason, "Work", "iCloud");
        assert!(!words.contains("unexpected"), "{reason:?}: {words}");
    }
    // A fault of ours is called one.
    let ours = why(FailureReason::NotAsAgreed, "Work", "iCloud");
    assert_eq!(ours, "something unexpected went wrong");
    assert_eq!(
        why(FailureReason::InternationalAddress, "Work", "iCloud"),
        "iCloud doesn't take one of its addresses"
    );
}

#[test]
fn a_toast_says_who_did_not_get_it() {
    let paul = Recipient::new("Paul Novak", "paul@example.com".parse().expect("one"));
    let failed = |missed| Notice::Failed {
        draft: draft(),
        subject: "Plan".to_owned(),
        account: AccountId::random(),
        reason: FailureReason::Refused,
        files: Vec::new(),
        missed,
    };
    assert_eq!(
        notice(&failed(vec![paul]), "Club", "the mail server"),
        "Paul didn't get “Plan”: the mail server refused it."
    );
}

/// The owner's words of 2026-12-24.
#[test]
fn a_damaged_copy_is_named_and_has_to_be_attached_again() {
    let plan = || vec![SafeFileName::new("plan.pdf")];
    for (files, card, toast) in [
        (
            plan(),
            "my-mail's copy of plan.pdf is damaged or gone, so the message wasn't sent. Attach the file again.",
            "Couldn't send “Plan”: my-mail's copy of plan.pdf is damaged or gone.",
        ),
        (
            [plan(), plan()].concat(),
            "my-mail's copies of 2 files are damaged or gone, so the message wasn't sent. Attach the files again.",
            "Couldn't send “Plan”: my-mail's copies of 2 files are damaged or gone.",
        ),
        (
            Vec::new(),
            "my-mail's copy of a file is damaged or gone, so the message wasn't sent. Attach the file again.",
            "Couldn't send “Plan”: my-mail's copy of a file is damaged or gone.",
        ),
    ] {
        let reason = FailureReason::FileDamaged;
        let failed = Notice::Failed {
            draft: draft(),
            subject: "Plan".to_owned(),
            account: AccountId::random(),
            reason,
            files: files.clone(),
            missed: Vec::new(),
        };
        assert_eq!(notice(&failed, "Work", MICROSOFT), toast);
        let state = OutboxState::Failed { reason, files };
        let shown = explained(&state, "Work", &calendar(NOW));
        assert_eq!(shown.text, card);
        assert_eq!(shown.actions[0], ("edit", "Edit and send"));
        let (kind, row) = outbox_state(&state, "Work", &calendar(NOW));
        assert_eq!(kind, "failed");
        assert!(row.starts_with("Couldn't send: my-mail's cop"), "{row}");
    }
}

#[test]
fn what_was_not_done_is_named() {
    let storage = ProblemReason::Storage;
    for (to, text) in [
        (
            OutboxTask::WasSent,
            "Couldn't remove the message: the disk may be full. It is still in the Outbox.",
        ),
        (
            OutboxTask::SendAgain,
            "Couldn't send the message: the disk may be full. It is still in the Outbox.",
        ),
        (
            OutboxTask::SendWithoutFiles,
            "Couldn't send the message without its files: the disk may be full. It is still in the \
             Outbox.",
        ),
        (
            OutboxTask::Text,
            "Couldn't show the text of the message. my-mail couldn't read its data on this computer.",
        ),
        (
            OutboxTask::DropOtherVersion,
            "Couldn't delete the other version: the disk may be full. Both are in Drafts.",
        ),
    ] {
        assert_eq!(not_answered(to, storage, false, "Google"), text);
    }
    assert_eq!(
        not_answered(OutboxTask::Look, ProblemReason::NotFound, false, "Google"),
        "Couldn't look in Sent Items again. The message has changed meanwhile."
    );
    for (task, text) in [
        (
            MailTask::SetAccount,
            "Couldn't change the account: the disk may be full. The message keeps the one it had.",
        ),
        (
            MailTask::AttachPicture,
            "Couldn't add the picture: the disk may be full.",
        ),
        (
            MailTask::PictureAsFile,
            "Couldn't attach the picture as a file: the disk may be full.",
        ),
        (
            MailTask::TryFileAgain,
            "Couldn't upload the file again: the disk may be full.",
        ),
    ] {
        assert_eq!(not_done(task, storage, "Google"), text);
    }
    assert_eq!(
        not_done(MailTask::PictureAsFile, ProblemReason::NotFound, "Google"),
        "Couldn't attach the picture as a file."
    );
}

#[test]
fn what_another_device_did_is_said_and_nothing_goes_twice() {
    let of = |state| {
        let (kind, row) = outbox_state(&state, "Work", &calendar(NOW));
        assert_eq!(kind, "unsure");
        let card = explained(&state, "Work", &calendar(NOW));
        assert_eq!(card.title, row);
        let actions: Vec<_> = card.actions.iter().map(|(action, _)| *action).collect();
        (row, actions)
    };
    assert_eq!(
        of(OutboxState::AlreadySent),
        (
            "Already sent from another device".to_owned(),
            vec!["sent", "edit"]
        ),
        "sending it again is not offered"
    );
    assert_eq!(
        of(OutboxState::DeletedElsewhere),
        (
            "Deleted on another device, not sent".to_owned(),
            vec!["again", "edit"]
        )
    );
    assert_eq!(
        of(OutboxState::GoneFromServer),
        (
            "This draft is no longer on the server".to_owned(),
            vec!["again", "edit"]
        )
    );
    for (reason, state) in [
        (FailureReason::SentElsewhere, OutboxState::AlreadySent),
        (FailureReason::GoneFromServer, OutboxState::GoneFromServer),
        (
            FailureReason::DeletedElsewhere,
            OutboxState::DeletedElsewhere,
        ),
    ] {
        let failed = OutboxState::Failed {
            reason,
            files: Vec::new(),
        };
        assert_eq!(of(failed), of(state));
    }
}

/// Nobody knows whether the first one came through, so it isn't said that nobody received it, and only what can work is offered.
#[test]
fn refused_when_it_was_sent_again_it_can_be_taken_as_sent() {
    for (reason, actions) in [
        (
            FailureReason::RecipientRefused,
            &["look", "again", "sent"][..],
        ),
        (FailureReason::NotAsAgreed, &["look", "edit", "sent"]),
    ] {
        let state = OutboxState::NotSentAgain { reason };
        let card = explained(&state, "Work", &calendar(NOW));
        assert_eq!(card.title, "Couldn't send it again");
        assert!(!card.has_primary, "it could arrive twice");
        assert!(card.text.starts_with("The first one may have been sent."));
        let offered: Vec<_> = card.actions.iter().map(|(action, _)| *action).collect();
        assert_eq!(offered, actions);
        let row = outbox_state(&state, "Work", &calendar(NOW));
        assert_eq!(row, ("unsure", "Couldn't send it again".to_owned()));
        for keeps_copy in [false, true] {
            let server = AtServer {
                place: "example.net".to_owned(),
                needs: String::new(),
                has_password: true,
                keeps_copy,
            };
            let there = explained_at(Some(&server), &state, "Work", &calendar(NOW));
            assert!(!there.has_primary, "it could arrive twice there too");
            assert_eq!(there.actions, card.actions);
            assert!(there.text.starts_with("The first one may have been sent."));
            let says_so = there.text.contains("where example.net keeps a copy");
            assert_eq!(says_so, keeps_copy);
        }
    }
}

/// Whoever takes the mail is who refuses it.
#[test]
fn a_refusal_names_the_server_it_came_from() {
    let server = AtServer {
        place: "the mail server".to_owned(),
        needs: String::new(),
        has_password: true,
        keeps_copy: false,
    };
    for (reason, words) in [
        (FailureReason::Refused, "refused it"),
        (
            FailureReason::TriedTooOften,
            "didn't take it after many tries",
        ),
    ] {
        let state = OutboxState::Failed {
            reason,
            files: Vec::new(),
        };
        let now = &calendar(NOW);
        let failed = Notice::Failed {
            draft: draft(),
            subject: "Plan".to_owned(),
            account: AccountId::random(),
            reason,
            files: Vec::new(),
            missed: Vec::new(),
        };
        assert_eq!(
            notice(&failed, "Club", &server.place),
            format!("Couldn't send “Plan”: the mail server {words}.")
        );
        let (_, row) = outbox_state_at(Some(&server), &state, "Club", now);
        assert_eq!(row, format!("Couldn't send: the mail server {words}"));
        let card = explained_at(Some(&server), &state, "Club", now);
        let said = format!("The mail server {words}.");
        assert!(card.text.starts_with(&said), "{}", card.text);
        let (_, row) = outbox_state_at(None, &state, "Work", now);
        assert_eq!(row, format!("Couldn't send: Microsoft {words}"));
        let card = explained_at(None, &state, "Work", now);
        assert!(card.text.starts_with(&format!("Microsoft {words}.")));
    }
}

/// It is certain that it was sent, so nothing offers to send it.
#[test]
fn a_copy_that_is_missing_can_be_tried_again() {
    let state = OutboxState::CopyMissing;
    let server = AtServer {
        place: "mail.example.org".to_owned(),
        needs: String::new(),
        has_password: true,
        keeps_copy: false,
    };
    let card = explained_at(Some(&server), &state, "Work", &calendar(NOW));
    assert_eq!(card.title, "Sent. The copy is missing.");
    assert_eq!(
        card.text,
        "It was sent, but mail.example.org didn't take the copy for Sent. This one is on this computer only."
    );
    assert_eq!(card.actions, [("copy", "Try the copy again")]);
    let row = outbox_state(&state, "Work", &calendar(NOW));
    assert_eq!(row, ("unsure", "Sent. The copy is missing.".to_owned()));
}

#[test]
fn nothing_that_waits_by_itself_offers_to_send_again() {
    for state in [
        OutboxState::Held,
        OutboxState::Offline,
        OutboxState::Waiting,
        OutboxState::Later { at: at() },
        OutboxState::Sending,
        OutboxState::Checking,
        OutboxState::SignIn,
        OutboxState::Files { sent: 1, total: 2 },
    ] {
        let card = explained(&state, "Work", &calendar(NOW));
        assert!(!card.title.is_empty() && !card.text.is_empty());
        assert!(card.actions.iter().all(|(action, _)| *action != "again"));
        assert_ne!(outbox_state(&state, "Work", &calendar(NOW)).1, "");
    }
}

#[test]
fn the_status_bar_counts_both_kinds() {
    assert_eq!(waiting(0, 0), "");
    assert_eq!(waiting(1, 0), "1 message waiting to send");
    assert_eq!(waiting(1, 1), "1 needs you");
    assert_eq!(waiting(4, 2), "2 messages waiting to send · 2 need you");
}

/// What was to go out encrypted and can't yet says why everywhere, and never offers to send it readable.
#[test]
fn a_message_that_could_not_be_encrypted_says_why() {
    for (reason, kind, actions) in [
        (FailureReason::KeyringLocked, "sign-in", &["unlock"][..]),
        (FailureReason::NoKeyring, "sign-in", &["again"]),
        (FailureReason::KeyLocked, "sign-in", &[]),
        (FailureReason::KeyUnusable, "failed", &["bring-in", "edit"]),
        (FailureReason::KeyOver, "failed", &["edit", "settings"]),
        (FailureReason::RecipientKey, "failed", &["edit", "again"]),
        (FailureReason::NoEncryption, "failed", &["again", "edit"]),
    ] {
        let state = OutboxState::Failed {
            reason,
            files: Vec::new(),
        };
        let row = outbox_state(&state, "Work", &calendar(NOW));
        assert_eq!(row.0, kind, "{reason:?}");
        assert!(!row.1.contains("unexpected"), "{reason:?}");
        let card = explained(&state, "Work", &calendar(NOW));
        let offered: Vec<_> = card.actions.iter().map(|(action, _)| *action).collect();
        assert_eq!(offered, actions, "{reason:?}");
        assert!(!card.title.is_empty() && !card.text.is_empty());
        assert!(!card.text.contains("unexpected"), "{reason:?}");
        let failed = Notice::Failed {
            draft: draft(),
            subject: String::new(),
            account: AccountId::random(),
            reason,
            files: Vec::new(),
            missed: Vec::new(),
        };
        assert!(
            !notice(&failed, "Work", MICROSOFT).contains("unexpected"),
            "{reason:?}"
        );
    }
}

fn naming(name: &str, count: u32, fate: HiddenFate) -> FileRow {
    FileRow {
        id: 1,
        name: SafeFileName::new(name),
        size: 48 << 10,
        progress: FileProgress::Ready,
        hidden: Some(HiddenPeople { count, fate }),
    }
}

#[test]
fn the_card_of_a_message_says_whether_it_names_people_in_bcc() {
    let note = |count, fate| card(&naming("offer.eml", count, fate)).note;
    assert_eq!(
        note(2, HiddenFate::Asks),
        "A message · 48 KB · names 2 people in Bcc"
    );
    assert_eq!(
        note(1, HiddenFate::LeftIn),
        "A message · 48 KB · names 1 person in Bcc"
    );
    assert_eq!(
        note(2, HiddenFate::TakenOut),
        "A message · 48 KB · without Bcc"
    );
    // Until the bar is answered it isn't on its way anywhere.
    let held = card(&FileRow {
        progress: FileProgress::Held,
        ..naming("offer.eml", 2, HiddenFate::Asks)
    });
    assert_eq!(
        (held.status, &*held.note),
        ("ready", "A message · 48 KB · names 2 people in Bcc")
    );
    let short = card(&naming("offer.eml", 2, HiddenFate::TakenOut)).short_note;
    assert_eq!(short, "48 KB · without Bcc");
}

#[test]
fn the_question_about_people_in_bcc_has_its_words() {
    use HiddenFate::{Asks, AsksSigned, LeftIn, TakenOut};

    let sentence = |bar: &HiddenBar| {
        let parts = [bar.lead, &bar.before, &bar.who, bar.after, bar.text];
        let parts = parts.into_iter().filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join(" ")
    };
    let offer = |count, fate| naming("offer.eml", count, fate);
    for (files, is_stopped, words, buttons) in [
        (
            vec![offer(2, Asks)],
            false,
            "offer.eml names 2 people in Bcc. Whoever gets this mail could read their addresses.",
            ["Take them out", "Leave them in", ""],
        ),
        (
            vec![offer(1, Asks)],
            false,
            "offer.eml names 1 person in Bcc. Whoever gets this mail could read the address.",
            ["Take them out", "Leave them in", ""],
        ),
        (
            vec![offer(2, Asks)],
            true,
            "Not sent yet. offer.eml still names 2 people in Bcc.",
            ["Take them out and send", "Send as it is", ""],
        ),
        // The signed one is asked about after the others.
        (
            vec![offer(2, Asks), offer(5, Asks), offer(1, AsksSigned)],
            false,
            "2 files name people in Bcc. Whoever gets this mail could read their addresses.",
            ["Take them out", "Leave them in", ""],
        ),
        (
            vec![offer(2, Asks), offer(5, Asks)],
            true,
            "Not sent yet. 2 files still name people in Bcc.",
            ["Take them out and send", "Send as they are", ""],
        ),
        (
            vec![offer(2, AsksSigned), offer(1, LeftIn)],
            false,
            "offer.eml names 2 people in Bcc. It is signed, so they can't be taken out without breaking the signature.",
            ["", "Leave them in", "Remove the file"],
        ),
        (
            vec![offer(1, AsksSigned)],
            true,
            "Not sent yet. offer.eml still names 1 person in Bcc. It is signed, so the address can't be taken out without breaking the \
             signature.",
            ["", "Send as it is", "Remove the file"],
        ),
        (
            vec![offer(1, AsksSigned), offer(1, AsksSigned)],
            true,
            "Not sent yet. 2 files still name people in Bcc. They are signed, so nobody can be taken out without breaking the signatures.",
            ["", "Send as they are", "Remove the files"],
        ),
    ] {
        let bar = hidden_bar(&files, is_stopped);
        assert_eq!(sentence(&bar), words);
        assert_eq!([bar.take, bar.leave, bar.remove], buttons, "{words}");
    }
    let answered = [offer(2, LeftIn), offer(2, TakenOut)];
    assert_eq!(hidden_bar(&answered, true), HiddenBar::default());
    assert_eq!(hidden_bar(&[], false), HiddenBar::default());
}

#[test]
fn who_is_in_bcc_is_shown_with_the_address() {
    let person = |name: &str, address: &str| Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    };
    let file = HiddenIn {
        name: SafeFileName::new("offer.eml"),
        people: vec![
            person("Ben Ito", "ben@example.org"),
            person("", "di@example.org"),
            // The name of somebody else.
            person("ceo@example.com", "eva@example.org"),
            person("nobody can read this", ""),
        ],
    };
    let (title, people) = hidden_people(&file);
    assert_eq!(title, "In the Bcc of offer.eml");
    let people: Vec<_> = people
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    assert_eq!(
        people,
        [
            ("Ben Ito", "ben@example.org"),
            ("di@example.org", ""),
            ("eva@example.org", ""),
            ("nobody can read this", ""),
        ]
    );
}

#[test]
fn what_became_of_bcc_is_said() {
    assert_eq!(
        taken_out(1),
        "Took Bcc out of the copy you send. The file on your computer is unchanged."
    );
    assert_eq!(
        taken_out(2),
        "Took Bcc out of the copies you send. The files on your computer are unchanged."
    );
    assert_eq!(
        not_done(MailTask::TakeHiddenOut, ProblemReason::Storage, "Google"),
        "Couldn't take Bcc out: the disk may be full. The people are still in it."
    );
    assert_eq!(
        not_done(MailTask::LeaveHiddenIn, ProblemReason::Storage, "Google"),
        "Couldn't keep your answer: the disk may be full. Please choose again."
    );
    assert_eq!(
        not_done(MailTask::ShowHidden, ProblemReason::Storage, "Google"),
        "Couldn't show who is in Bcc: the disk may be full."
    );
}

/// Every sentence that can say so names the server of the account it is about.
#[test]
fn whoever_does_not_answer_is_named() {
    let silent = ProblemReason::NoAnswer;
    let because = "Google didn't answer as expected. Trying again usually helps.";
    assert_eq!(
        not_discarded(silent, false, "Google"),
        format!("Couldn't discard the draft. {because}")
    );
    assert_eq!(
        not_answered(OutboxTask::Text, silent, false, "Google"),
        format!("Couldn't show the text of the message. {because}")
    );
    let problem = |reason| Problem {
        reason,
        details: String::new(),
    };
    let not_kept = SendBlocker::NotKept(problem(silent));
    assert_eq!(
        stop(&not_kept, |_, _| None, &[], "Google"),
        Stop::Said(format!(
            "my-mail couldn't put this message in the Outbox. {because}"
        ))
    );
    for (whose, said) in [
        ("Microsoft", "Microsoft"),
        ("mail.example.org", "mail.example.org"),
        ("The server", "the server"),
    ] {
        assert_eq!(
            lost(&problem(ProblemReason::Storage), whose),
            format!(
                "This computer can't store it and {said} can't be reached, so closing now loses the text."
            )
        );
    }
    assert_eq!(
        lost(&problem(silent), "Google"),
        "It can be kept neither on this computer nor online, so closing now loses the text."
    );
}
