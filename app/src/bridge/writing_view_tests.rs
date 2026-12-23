use my_mail_core::writing::AccountSignatures;
use my_mail_core::{AccountKind, AccountSummary, Picture, Problem, ProblemReason};

use super::super::mail_data::tests::account;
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
    bench.view.rename("  Holiday ");
    bench.view.rename("  ");
    let rename = WritingCommand::RenameSignature {
        signature: SignatureId(3),
        name: "Holiday".to_owned(),
    };
    assert_eq!(bench.sent(), [rename]);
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
    let problem = Problem {
        reason: ProblemReason::Storage,
        details: String::new(),
    };
    bench
        .view
        .apply(&Event::Writing(WritingEvent::SignaturesFailed(problem)));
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
