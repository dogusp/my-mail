use my_mail_core::writing::AccountSignatures;
use my_mail_core::{AccountKind, AccountSummary, Picture, Problem, ProblemReason};

use super::super::mail_data::tests::account;
use super::super::part_missing::SENTENCE;
use super::*;

struct Bench {
    view: WritingView,
    work: AccountSummary,
}

fn row(id: i64, name: &str) -> SignatureRow {
    SignatureRow {
        id: SignatureId(id),
        name: name.to_owned(),
        html: format!("<p>{name}</p>"),
        is_missing: false,
    }
}

impl Bench {
    fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let mut view = WritingView::default();
        view.apply(&Event::Accounts(vec![work.clone()]));
        let mut bench = Self { view, work };
        bench.signatures(vec![row(1, "Work"), row(2, "Short")]);
        bench.view.take_effects();
        bench
    }

    fn signatures(&mut self, all: Vec<SignatureRow>) {
        let choices = vec![AccountSignatures {
            account: self.work.id,
            for_new: Some(SignatureId(1)),
            for_replies: None,
        }];
        let signatures = Signatures { all, choices };
        self.view
            .apply(&Event::Writing(WritingEvent::Signatures(signatures)));
    }

    fn sent(&mut self) -> Vec<WritingCommand> {
        (self.view.take_effects().into_iter())
            .filter_map(|effect| match effect {
                Effect::Send(Command::Writing(command)) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn fails(&mut self, change: SignatureChange) {
        let problem = Problem {
            reason: ProblemReason::Storage,
            details: String::new(),
        };
        let failed = WritingEvent::SignaturesFailed { change, problem };
        self.view.apply(&Event::Writing(failed));
    }

    fn face(&self) -> Face {
        self.view.face(&Settings::default())
    }
}

#[test]
fn the_page_shows_the_signatures_and_who_starts_with_them() {
    let bench = Bench::new();
    let face = bench.face();
    assert_eq!(face.signature_names, ["Work", "Short"]);
    assert_eq!(face.current, 0);
    assert_eq!(face.account_titles, ["Work · alex.morgan@example.com"]);
    assert_eq!(face.new_choices, Indexes(vec![0]));
    assert_eq!(face.reply_choices, Indexes(vec![-1]));
    assert_eq!(undo_times().len(), UndoWindow::ALL.len());
    assert_eq!(undo_times()[0], "Off");
    let own = UndoWindow::ALL
        .iter()
        .position(|window| *window == Settings::default().undo_send);
    assert_eq!(face.undo_time, place(own));
}

#[test]
fn a_signature_that_is_not_whole_says_so() {
    let mut bench = Bench::new();
    assert_eq!(bench.face().text_missing, "");
    let long = SignatureRow {
        is_missing: true,
        ..row(2, "Short")
    };
    bench.signatures(vec![row(1, "Work"), long]);
    assert_eq!(bench.face().text_missing, "", "it is not on the page");
    bench.view.select(1);
    assert_eq!(bench.face().text_missing, SENTENCE);
    // What is missing does not come back with what is typed.
    bench.view.set_html("<p>Mara</p>".to_owned());
    assert_eq!(bench.face().text_missing, SENTENCE);
    // A new one is whole.
    bench.view.add();
    assert_eq!(bench.face().text_missing, "");
    bench.view.select(1);
    assert_eq!(bench.face().text_missing, SENTENCE);
    bench.signatures(vec![row(1, "Work")]);
    assert_eq!(bench.face().text_missing, "");
}

#[test]
fn what_was_pasted_as_words_says_so_as_long_as_it_is_on_the_page() {
    let mut bench = Bench::new();
    bench.view.pasted_in_part();
    assert_eq!(bench.face().text_missing, SENTENCE);
    // The core's answer to the text changes nothing.
    bench.signatures(vec![row(1, "Work"), row(2, "Short")]);
    assert_eq!(bench.face().text_missing, SENTENCE);
    bench.view.select(1);
    assert_eq!(bench.face().text_missing, "");
    // In one the core does not have yet, it stays when the core has it.
    bench.view.add();
    bench.view.pasted_in_part();
    let new = row(3, "New signature");
    bench.signatures(vec![row(1, "Work"), row(2, "Short"), new]);
    assert_eq!(bench.face().current, 2);
    assert_eq!(bench.face().text_missing, SENTENCE);
}

#[test]
fn a_new_signature_gets_a_free_name_and_is_chosen() {
    let mut bench = Bench::new();
    bench.view.add();
    let add = |name: &str| WritingCommand::AddSignature {
        name: name.to_owned(),
    };
    assert_eq!(bench.sent(), [add("New signature")]);
    bench.signatures(vec![
        row(1, "Work"),
        row(2, "Short"),
        row(3, "New signature"),
    ]);
    assert_eq!(bench.face().current, 2);
    assert_eq!(bench.view.html(), "<p>New signature</p>");
    bench.view.add();
    assert_eq!(bench.sent(), [add("New signature 2")]);
    // The name is the new one's, not that of the one that was chosen before.
    bench.view.select(2);
    bench.view.rename("  Holiday ");
    bench.view.rename("  ");
    let rename = WritingCommand::RenameSignature {
        signature: SignatureId(3),
        name: "Holiday".to_owned(),
    };
    assert_eq!(bench.sent(), [rename]);
}

#[test]
fn a_new_signature_is_there_before_the_core_has_it() {
    let mut bench = Bench::new();
    bench.view.add();
    assert_eq!(bench.view.take_effects().last(), Some(&Effect::Replaced));
    let face = bench.face();
    assert_eq!(face.signature_names, ["Work", "Short", "New signature"]);
    assert_eq!((face.current, bench.view.html()), (2, String::new()));
    // Everything that is done to it waits for it, and nothing reaches the one that was chosen before.
    bench.view.rename("Holiday");
    bench.view.set_html("<p>Away</p>".to_owned());
    bench.view.choose(0, true, Some(2));
    bench.view.attach(Vec::new(), Some(vec![1]));
    bench.view.choose_picture(ParentWindow::none());
    bench.view.add();
    assert_eq!(bench.view.take_effects(), [], "one at a time");
    assert_eq!(bench.face().signature_names[2], "Holiday");
    assert!(bench.view.html().contains("Away"));
    // Another is looked at, and this one again.
    bench.view.select(1);
    assert_eq!(
        (bench.face().current, &*bench.view.html()),
        (1, "<p>Short</p>")
    );
    bench.view.select(9);
    assert_eq!(bench.face().current, 1);
    bench.view.add();
    assert_eq!(bench.face().current, 2);
    bench.view.take_effects();
    // Something else is told meanwhile.
    bench.signatures(vec![row(1, "Work"), row(2, "Short")]);
    assert_eq!(bench.view.take_effects(), []);

    let mut new = row(3, "New signature");
    new.html = String::new();
    let all = vec![row(1, "Work"), row(2, "Short"), new.clone()];
    bench.signatures(all);
    let effects = bench.view.take_effects();
    assert!(
        !effects.contains(&Effect::Replaced),
        "the editor is left alone"
    );
    let signature = SignatureId(3);
    let [
        Effect::Send(Command::Writing(WritingCommand::RenameSignature {
            signature: renamed, ..
        })),
        Effect::Send(Command::Writing(WritingCommand::ChangeSignature {
            signature: changed, ..
        })),
        Effect::Send(Command::Writing(WritingCommand::ChooseSignature {
            signature: chosen, ..
        })),
        Effect::Send(Command::Writing(WritingCommand::AttachSignaturePicture {
            signature: attached,
            ..
        })),
        Effect::Send(Command::ChooseFile { .. }),
    ] = &effects[..]
    else {
        panic!("{effects:?}");
    };
    assert_eq!([renamed, changed, attached], [&signature; 3]);
    assert_eq!(*chosen, Some(signature));
    let face = bench.face();
    assert_eq!((&*face.signature_names[2], face.current), ("Holiday", 2));
    assert!(bench.view.html().contains("Away"));
    new.name = "Holiday".to_owned();
    bench.signatures(vec![row(1, "Work"), row(2, "Short"), new]);
    assert_eq!(bench.face(), face);
    assert_eq!(bench.view.take_effects(), []);
}

#[test]
fn a_new_signature_can_be_left_or_deleted_before_the_core_has_it() {
    let told = || vec![row(1, "Work"), row(2, "Short"), row(3, "New signature")];
    let mut bench = Bench::new();
    bench.view.add();
    bench.view.select(0);
    bench.view.take_effects();
    bench.signatures(told());
    assert_eq!(bench.face().current, 0, "another was chosen since");
    assert_eq!(bench.view.take_effects(), []);

    let mut bench = Bench::new();
    bench.view.add();
    bench.view.remove();
    bench.view.take_effects();
    bench.signatures(told());
    let remove = WritingCommand::RemoveSignature {
        signature: SignatureId(3),
    };
    assert_eq!(bench.sent(), [remove]);

    // It could not be made, but nobody wants it any more.
    let mut bench = Bench::new();
    bench.view.add();
    bench.view.remove();
    bench.view.take_effects();
    bench.fails(SignatureChange::Added("New signature".to_owned()));
    assert_eq!(bench.view.take_effects().first(), Some(&Effect::Replaced));
    let face = bench.face();
    assert_eq!((face.signature_names.len(), face.current), (2, 0));
}

fn asks_again(effects: &[Effect]) -> bool {
    let told = effects.iter().find_map(|effect| match effect {
        Effect::Tell(notice) => Some(notice),
        _ => None,
    });
    let told = told.expect("a toast");
    assert!(told.error && told.text.starts_with("Couldn't save the signatures."));
    told.offer == Some(("Try again", Offer::SaveSignatures))
}

#[test]
fn a_new_signature_that_could_not_be_made_keeps_what_was_typed() {
    let mut bench = Bench::new();
    bench.view.add();
    bench.view.rename("Holiday");
    bench.view.set_html("<p>Away</p>".to_owned());
    bench.view.take_effects();
    let made = || SignatureChange::Added("New signature".to_owned());
    // What fails beside it is no reason to touch it.
    for other in [
        SignatureChange::Other,
        SignatureChange::Renamed(SignatureId(1)),
        SignatureChange::Changed(SignatureId(1)),
        SignatureChange::Added("Another".to_owned()),
    ] {
        bench.fails(other);
        assert!(!asks_again(&bench.view.take_effects()));
    }
    bench.fails(made());
    let effects = bench.view.take_effects();
    assert_eq!(effects.len(), 1, "the editor is left alone");
    assert!(asks_again(&effects));
    let still = |bench: &Bench| {
        let face = bench.face();
        assert_eq!((&*face.signature_names[2], face.current), ("Holiday", 2));
        assert!(bench.view.html().contains("Away"));
    };
    still(&bench);
    bench.signatures(vec![row(1, "Work"), row(2, "Short")]);
    still(&bench);

    // "Try again", once for each failure.
    let add = WritingCommand::AddSignature {
        name: "New signature".to_owned(),
    };
    bench.view.save_again();
    bench.view.save_again();
    assert_eq!(bench.sent(), std::slice::from_ref(&add));
    // Whoever types on asks again too, and so does whoever wants a new one.
    bench.fails(made());
    bench.view.take_effects();
    bench.view.set_html("<p>Away until May</p>".to_owned());
    assert_eq!(bench.sent(), std::slice::from_ref(&add));
    bench.fails(made());
    bench.view.take_effects();
    bench.view.add();
    assert_eq!(bench.sent(), [add]);

    // Now it is there, with all of it.
    bench.signatures(vec![
        row(1, "Work"),
        row(2, "Short"),
        row(3, "New signature"),
    ]);
    let sent = bench.sent();
    let signature = SignatureId(3);
    let rename = WritingCommand::RenameSignature {
        signature,
        name: "Holiday".to_owned(),
    };
    assert_eq!(sent.first(), Some(&rename));
    assert!(matches!(
        sent.last(),
        Some(WritingCommand::ChangeSignature { signature: SignatureId(3), html }) if html.contains("until May")
    ));
}

#[test]
fn a_new_signature_that_could_not_be_made_can_be_deleted() {
    let mut bench = Bench::new();
    bench.view.add();
    bench.fails(SignatureChange::Added("New signature".to_owned()));
    bench.view.take_effects();
    bench.view.remove();
    assert_eq!(bench.view.take_effects().first(), Some(&Effect::Replaced));
    assert_eq!(bench.face().signature_names, ["Work", "Short"]);
    bench.view.save_again();
    assert_eq!(bench.sent(), []);
}

#[test]
fn a_name_and_a_text_that_could_not_be_kept_stay_and_go_again() {
    let mut bench = Bench::new();
    let signature = SignatureId(1);
    bench.view.rename("Desk");
    bench.view.set_html("<p>First</p>".to_owned());
    bench.view.take_effects();
    for change in [
        SignatureChange::Renamed(signature),
        SignatureChange::Changed(signature),
    ] {
        bench.fails(change);
        assert!(asks_again(&bench.view.take_effects()));
    }
    bench.signatures(vec![row(1, "Work"), row(2, "Short")]);
    assert_eq!(bench.face().signature_names[0], "Desk");
    assert!(bench.view.html().contains("First"));
    bench.view.take_effects();
    // What was typed since has gone already, so an old text never takes the place of a newer one.
    bench.view.set_html("<p>Second</p>".to_owned());
    bench.view.take_effects();
    bench.view.save_again();
    let name = "Desk".to_owned();
    assert_eq!(
        bench.sent(),
        [WritingCommand::RenameSignature { signature, name }]
    );
    bench.fails(SignatureChange::Changed(signature));
    bench.view.take_effects();
    bench.view.save_again();
    let sent = bench.sent();
    assert!(
        matches!(&sent[..], [WritingCommand::ChangeSignature { html, .. }] if html.contains("Second"))
    );
    // One that was deleted meanwhile is no longer asked for.
    bench.fails(SignatureChange::Changed(signature));
    bench.signatures(vec![row(2, "Short")]);
    bench.view.take_effects();
    bench.view.save_again();
    assert_eq!(bench.sent(), []);
}

#[test]
fn a_new_name_is_there_at_once() {
    let mut bench = Bench::new();
    bench.view.rename("Desk");
    assert_eq!(bench.face().signature_names, ["Desk", "Short"]);
    bench.view.rename("Office");
    // The answer to the name before.
    bench.signatures(vec![row(1, "Desk"), row(2, "Short")]);
    assert_eq!(bench.face().signature_names, ["Office", "Short"]);
    bench.signatures(vec![row(1, "Office"), row(2, "Short")]);
    bench.signatures(vec![row(1, "Other"), row(2, "Short")]);
    assert_eq!(bench.face().signature_names, ["Other", "Short"]);
}

#[test]
fn a_deleted_signature_can_come_back_and_the_next_is_shown() {
    let mut bench = Bench::new();
    bench.view.select(1);
    bench.view.take_effects();
    bench.view.remove();
    let effects = bench.view.take_effects();
    let [_, Effect::Tell(notice)] = &effects[..] else {
        panic!("a command and a toast");
    };
    assert_eq!(notice.text, "Signature “Short” deleted");
    assert!(notice.undoable);
    bench.signatures(vec![row(1, "Work")]);
    assert_eq!(bench.face().current, 0);
    bench.signatures(Vec::new());
    assert_eq!(bench.face().current, -1);
    bench.view.take_effects();
    // Nothing is left to change.
    bench.view.remove();
    bench.view.rename("X");
    bench.view.set_html("<p>x</p>".to_owned());
    bench.view.choose_picture(ParentWindow::none());
    bench.view.attach(Vec::new(), Some(vec![1]));
    assert_eq!(bench.view.html(), "");
    assert_eq!(bench.view.take_effects(), []);
}

#[test]
fn what_is_typed_is_not_replaced_by_the_answer_to_an_older_text() {
    let mut bench = Bench::new();
    bench.view.set_html("<p>One two</p>".to_owned());
    assert_eq!(bench.sent().len(), 1);
    let mut old = row(1, "Work");
    old.html = "<p>One</p>".to_owned();
    bench.signatures(vec![old, row(2, "Short")]);
    assert_eq!(bench.view.take_effects(), [], "the editor is left alone");
    bench.view.select(1);
    bench.view.select(0);
    assert!(bench.view.html().contains("One two"));
}

#[test]
fn choices_go_to_the_account() {
    let mut bench = Bench::new();
    bench.view.choose(0, true, Some(1));
    bench.view.choose(0, false, None);
    bench.view.choose(0, false, Some(9));
    bench.view.choose(5, false, Some(0));
    let choose = |replies, signature| WritingCommand::ChooseSignature {
        account: bench.work.id,
        replies,
        signature,
    };
    let wanted = [choose(true, Some(SignatureId(2))), choose(false, None)];
    assert_eq!(bench.sent(), wanted);
    bench.view.set_undo_time(0);
    bench.view.set_undo_time(99);
    let off = Effect::Set(SettingChange::UndoSend(UndoWindow::ALL[0]));
    assert_eq!(bench.view.take_effects(), [off]);
}

#[test]
fn a_picture_goes_to_the_signature_it_was_chosen_for() {
    let mut bench = Bench::new();
    let request = FIRST_REQUEST + 1;
    bench.view.choose_picture(ParentWindow::none());
    bench.view.select(1);
    bench.view.take_effects();
    let file = PathBuf::from("/tmp/logo.png");
    let chosen = |request, chosen| Event::FileChosen { request, chosen };
    bench.view.apply(&chosen(7, Chosen::Cancelled));
    bench
        .view
        .apply(&chosen(request, Chosen::Files(vec![file.clone()])));
    let attach = WritingCommand::AttachSignaturePicture {
        signature: SignatureId(1),
        picture: PictureFrom::File(file.clone()),
    };
    assert_eq!(bench.sent(), [attach]);
    bench.view.choose_picture(ParentWindow::none());
    bench.view.take_effects();
    bench.view.apply(&chosen(request + 1, Chosen::Failed));
    let effects = bench.view.take_effects();
    assert!(matches!(&effects[..], [Effect::Tell(notice)] if notice.error));
    // The clipboard: its files first.
    bench.view.attach(vec![file], Some(vec![1]));
    bench.view.attach(Vec::new(), Some(vec![1]));
    bench.view.attach(Vec::new(), None);
    assert_eq!(bench.sent().len(), 2);

    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend(4_u32.to_be_bytes());
    bytes.extend(3_u32.to_be_bytes());
    let picture = |place| {
        Event::Writing(WritingEvent::SignaturePicture {
            content_id: "logo".to_owned(),
            picture: Picture::read(bytes.clone()).expect("a small picture"),
            place,
        })
    };
    bench.view.apply(&picture(Some(SignatureId(1))));
    bench.view.apply(&picture(Some(SignatureId(2))));
    let placed: Vec<bool> = (bench.view.take_effects().into_iter())
        .filter_map(|effect| match effect {
            Effect::Picture(_, _, place) => Some(place),
            _ => None,
        })
        .collect();
    assert_eq!(placed, [false, true], "only where it was asked for");
    bench.view.show_pictures();
    assert_eq!(
        bench.view.take_effects().len(),
        1,
        "one picture, known once"
    );
}

#[test]
fn a_failure_is_said() {
    let mut bench = Bench::new();
    bench.fails(SignatureChange::Other);
    let effects = bench.view.take_effects();
    let [Effect::Tell(notice)] = &effects[..] else {
        panic!("a toast");
    };
    assert!(notice.error);
    assert!(notice.text.starts_with("Couldn't save the signatures."));
}

#[test]
fn a_file_that_is_no_picture_is_refused_with_words() {
    let mut bench = Bench::new();
    let refused = WritingEvent::SignaturePictureRefused {
        signature: row(1, "Work").id,
    };
    bench.view.apply(&Event::Writing(refused));
    let effects = bench.view.take_effects();
    let [Effect::Tell(notice)] = &effects[..] else {
        panic!("a toast");
    };
    assert!(notice.error);
    assert_eq!(notice.text, "This picture can't be shown in a signature.");
}
