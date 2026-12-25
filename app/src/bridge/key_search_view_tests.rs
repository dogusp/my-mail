use my_mail_core::keys::{KeyOver, KeyPlace, Looked, OfferedKey, PlaceTrouble};

use super::super::when::tests::{NOW, calendar};
use super::*;

const PAUL: &str = "paul.novak@example.com";

fn opened() -> KeySearchView {
    let mut view = KeySearchView::default();
    view.open(PAUL, "Paul Novak");
    view
}

fn found(view: &mut KeySearchView, looked: Looked) {
    let task = view.work.expect("something is waited for");
    hear(view, KeysEvent::Looked { task, looked });
}

fn done(view: &mut KeySearchView, done: KeysDone) {
    let task = view.work.expect("something is waited for");
    hear(view, KeysEvent::Done { task, done });
}

fn hear(view: &mut KeySearchView, event: KeysEvent) {
    view.apply(&Event::Keys(event), &calendar(NOW));
}

fn looked(offer: Option<OfferedKey>, silent: Vec<(KeyPlace, PlaceTrouble)>) -> Looked {
    Looked {
        address: PAUL.into(),
        offer,
        over: Vec::new(),
        unclear: None,
        silent,
    }
}

fn offer() -> OfferedKey {
    OfferedKey {
        place: KeyPlace::Domain,
        until: None,
        older: None,
        is_another: false,
    }
}

fn sent(view: &mut KeySearchView) -> KeysCommand {
    let mut effects = view.take_effects();
    assert_eq!(effects.len(), 1, "{effects:?}");
    match effects.remove(0) {
        Effect::Send(Command::Keys(_, command)) => command,
        other => panic!("no command for keys: {other:?}"),
    }
}

#[test]
fn nobody_is_asked_before_look_is_pressed() {
    let mut view = opened();
    let face = view.face();
    assert_eq!(face.title, "Find a key for Paul Novak");
    assert_eq!(
        face.message,
        "Asking tells these places that you are looking for paul.novak@example.com."
    );
    assert_eq!(face.places, "example.com, and keys.openpgp.org");
    assert_eq!((face.look_text, face.result.as_str()), ("Look", ""));
    view.use_found();
    assert_eq!(view.take_effects(), []);
    view.look();
    assert_eq!(
        sent(&mut view),
        KeysCommand::Look {
            address: PAUL.into()
        }
    );
    assert!(view.face().busy);
    // Once, however often it is pressed; and nothing else meanwhile.
    view.look();
    view.choose_file(ParentWindow::default());
    assert_eq!(view.take_effects(), []);
}

#[test]
fn what_was_found_is_only_offered() {
    let mut view = opened();
    view.look();
    let _ = sent(&mut view);
    found(&mut view, looked(Some(offer()), Vec::new()));
    let face = view.face();
    assert!(face.found && !face.busy);
    assert_eq!(face.result, "Found a key for Paul Novak at example.com");
    assert_eq!(view.take_effects(), []);
    view.use_found();
    let used = KeysCommand::UseFound {
        address: PAUL.into(),
    };
    assert_eq!(sent(&mut view), used);
    let kept = KeysDone::Kept {
        address: PAUL.into(),
    };
    done(&mut view, kept);
    assert_eq!(view.take_effects(), [Effect::Finished]);
}

#[test]
fn a_place_that_is_silent_is_asked_again() {
    let mut view = opened();
    view.look();
    let _ = sent(&mut view);
    let silent = vec![(KeyPlace::Domain, PlaceTrouble::NoAnswer)];
    found(&mut view, looked(None, silent));
    let face = view.face();
    assert_eq!(face.look_text, "Look again");
    assert!(!face.found && face.result.contains("example.com didn't answer"));
    view.look();
    assert_eq!(view.face().result, "");
    let _ = sent(&mut view);
}

#[test]
fn an_answer_for_somebody_else_is_nobodys() {
    let mut view = opened();
    view.look();
    let _ = sent(&mut view);
    let task = view.work.expect("something is waited for");
    view.open("lena@example.org", "");
    let face = view.face();
    assert_eq!(face.title, "Find a key for lena@example.org");
    let late = || KeysEvent::Looked {
        task,
        looked: looked(Some(offer()), Vec::new()),
    };
    hear(&mut view, late());
    assert_eq!(view.face().result, "");
    // Nor is it the answer to the next question, even for the same address.
    view.open(PAUL, "");
    view.look();
    let _ = sent(&mut view);
    hear(&mut view, late());
    let face = view.face();
    assert!(face.busy && face.result.is_empty());
    view.close();
    view.look();
    view.choose_file(ParentWindow::default());
    assert_eq!(view.take_effects(), []);
}

#[test]
fn a_file_they_gave_is_added_or_says_why_not() {
    let mut view = opened();
    let choose = |view: &mut KeySearchView, chosen: Chosen| {
        view.choose_file(ParentWindow::default());
        let mut effects = view.take_effects();
        let Effect::Send(Command::ChooseFile {
            request, choice, ..
        }) = effects.remove(0)
        else {
            panic!("no file chooser");
        };
        assert_eq!(choice, FileChoice::Key { own: false });
        view.apply(&Event::FileChosen { request, chosen }, &calendar(NOW));
    };
    choose(&mut view, Chosen::Cancelled);
    assert_eq!(view.take_effects(), []);
    choose(&mut view, Chosen::Failed);
    assert!(matches!(&view.take_effects()[..], [Effect::Tell(_)]));
    for (why, words) in [
        (KeyTrouble::NobodysKey, "This file has no key in it."),
        (
            KeyTrouble::NotTheirs,
            "You compared the key in this file, and it wasn't the one Paul has.",
        ),
        (
            KeyTrouble::Over(KeyOver::NotForMail),
            "Paul's key can't be used for encrypted mail. Ask Paul for another one.",
        ),
    ] {
        choose(&mut view, Chosen::Path("/usb/paul.asc".into()));
        assert!(matches!(sent(&mut view), KeysCommand::AddFromFile { .. }));
        assert_eq!(view.face().file_problem, "");
        let what = KeysWork::AddFromFile;
        let task = view.work.expect("something is waited for");
        hear(&mut view, KeysEvent::NotDone { task, what, why });
        assert_eq!(view.face().file_problem, words);
    }
    choose(&mut view, Chosen::Path("/usb/paul.asc".into()));
    let _ = sent(&mut view);
    let kept = KeysDone::Kept {
        address: PAUL.into(),
    };
    done(&mut view, kept);
    assert_eq!(view.take_effects(), [Effect::Finished]);
}
