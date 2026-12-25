//! The files in a form: they are chosen and taken out, and Send and Close wait for them.

use std::path::PathBuf;

use my_mail_core::Event;
use my_mail_core::calendar::{Cannot, Edits, FormFile};
use my_mail_core::writing::FileFault;

use super::super::tests::Run;
use super::*;

fn file(id: i64, name: &str, progress: FileProgress) -> FormFile {
    FormFile {
        id,
        name: SafeFileName::new(name),
        size: Some(1024 * 1024),
        progress,
    }
}

/// A form in a calendar that takes files, with these in it.
fn with(files: Vec<FormFile>) -> (Run, FormId) {
    let (mut run, form) = Run::open();
    tell(&mut run, form, files);
    (run, form)
}

fn tell(run: &mut Run, form: FormId, files: Vec<FormFile>) {
    let mut shown = run.shown();
    shown.offers.files = true;
    shown.sends = true;
    let has = |wanted: fn(&FileProgress) -> bool| files.iter().any(|file| wanted(&file.progress));
    if has(|one| matches!(one, FileProgress::Failed(_) | FileProgress::Refused { .. })) {
        shown.problems = vec![FormProblem::File];
    } else if has(|one| *one != FileProgress::Ready) {
        shown.problems = vec![FormProblem::FilesComing];
    }
    shown.files = files;
    run.hear(form, shown);
}

fn choose(run: &mut Run, form: FormId) -> u64 {
    run.desk.attach_files(form, ParentWindow::none());
    let effects = run.effects();
    let [Effect::Choose(request, _)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    *request
}

const COMING: FileProgress = FileProgress::Uploading { sent: 1024 };

#[test]
fn files_are_chosen_and_attached() {
    let (mut run, form) = with(Vec::new());
    assert!(run.face(form).attaches);
    let request = choose(&mut run, form);
    let paths = vec![PathBuf::from("/tmp/a.pdf"), PathBuf::from("/tmp/b.pdf")];
    let answer = |request, chosen| Event::FileChosen { request, chosen };
    // Somebody else asked for that.
    assert!(!run.desk.apply(&answer(request + 1, Chosen::Cancelled)));
    assert!(
        run.desk
            .apply(&answer(request, Chosen::Files(paths.clone())))
    );
    assert_eq!(run.acts(), [FormAct::Attach(Paths(paths.clone()))]);
    assert!(!run.desk.apply(&answer(request, Chosen::Files(paths))));

    let request = choose(&mut run, form);
    assert!(run.desk.apply(&answer(request, Chosen::Cancelled)));
    assert_eq!(run.effects(), []);
    let request = choose(&mut run, form);
    assert!(run.desk.apply(&answer(request, Chosen::Failed)));
    let notice = Notice::error("Couldn't open the file chooser.".to_owned());
    assert_eq!(run.effects(), [Effect::Tell(notice)]);
}

#[test]
fn only_one_s_own_event_in_a_calendar_that_takes_files_gets_some() {
    let (mut run, form) = Run::open();
    assert!(!run.face(form).attaches);
    run.desk.attach_files(form, ParentWindow::none());
    let mut shown = run.shown();
    shown.offers.files = true;
    shown.edits = Edits::OwnPart;
    shown.files = vec![file(1, "a.pdf", FileProgress::Ready)];
    run.hear(form, shown);
    assert!(!run.face(form).attaches);
    run.desk.attach_files(form, ParentWindow::none());
    run.desk.remove_file(form, 0);
    run.desk.attach_files(99, ParentWindow::none());
    assert_eq!(run.effects(), []);
    assert_eq!(run.desk.files(99), None);
}

#[test]
fn a_file_is_taken_out_or_tried_again_by_its_row() {
    let gone = FileProgress::Failed(FileFault::Unreadable);
    let (mut run, form) = with(vec![
        file(7, "a.pdf", FileProgress::Ready),
        file(-2, "b.pdf", gone),
    ]);
    let files = run.desk.files(form).expect("the form");
    let shown: Vec<_> = files.iter().map(|(id, card)| (*id, card.status)).collect();
    assert_eq!(shown, [(7, "ready"), (-2, "failed")]);
    run.desk.try_file_again(form, 1);
    run.desk.remove_file(form, 0);
    run.desk.remove_file(form, 2);
    assert_eq!(
        run.acts(),
        [
            FormAct::TryFileAgain { file: -2 },
            FormAct::Detach { file: 7 }
        ]
    );
    // Something was changed: there is something to throw away.
    run.desk.discard(form);
    assert_eq!(run.acts(), [FormAct::Discard]);
}

#[test]
fn send_waits_until_the_files_are_attached() {
    let (mut run, form) = with(vec![file(1, "photos.zip", COMING)]);
    let words = "Will send when photos.zip is attached";
    assert_eq!(run.send(form), [Effect::Announce(form, words.to_owned())]);
    let face = run.face(form);
    assert!(face.waits && !face.held, "it can be written on");
    assert_eq!(face.kept_text, words);
    run.desk.set_title(form, "Offsite");
    run.effects();
    tell(&mut run, form, vec![file(1, "photos.zip", COMING)]);
    assert_eq!(run.effects(), []);
    let ready = file(1, "photos.zip", FileProgress::Ready);
    tell(&mut run, form, vec![ready.clone()]);
    assert_eq!(run.effects(), [Effect::GoOn(form, true)]);
    assert!(!run.face(form).waits);
    tell(&mut run, form, vec![ready]);
    assert_eq!(run.effects(), [], "once");
    assert!(matches!(run.send(form).as_slice(), [Effect::Ask(..)]));
}

#[test]
fn several_files_are_counted_and_one_that_is_taken_out_is_not_waited_for() {
    let (mut run, form) = with(vec![
        file(1, "a.zip", COMING),
        file(2, "b.zip", FileProgress::Waiting),
    ]);
    run.send(form);
    assert_eq!(
        run.face(form).kept_text,
        "Will send when 2 files are attached"
    );
    tell(&mut run, form, Vec::new());
    assert_eq!(run.effects(), [Effect::GoOn(form, true)]);
}

#[test]
fn a_file_that_fails_stops_the_sending_and_is_named() {
    let (mut run, form) = with(vec![file(1, "a.zip", COMING), file(2, "b.zip", COMING)]);
    run.send(form);
    let failed = FileProgress::Failed(FileFault::Unreadable);
    tell(
        &mut run,
        form,
        vec![file(1, "a.zip", failed), file(2, "b.zip", COMING)],
    );
    assert_eq!(run.effects(), [Effect::GoOn(form, true)]);
    let said = "a.zip: Couldn't read this file.".to_owned();
    assert_eq!(
        run.send(form),
        [Effect::Problem(form), Effect::Announce(form, said)]
    );
    let face = run.face(form);
    assert_eq!(
        (face.problem_field, face.waits, face.held),
        ("files", false, false)
    );
}

#[test]
fn close_waits_too_but_not_for_one_that_failed() {
    let (mut run, form) = with(vec![file(1, "photos.zip", COMING)]);
    run.desk.close(form);
    let words = "Will close when photos.zip is attached";
    assert_eq!(run.effects(), [Effect::Announce(form, words.to_owned())]);
    assert_eq!(run.face(form).kept_text, words);
    // Send in its place.
    run.send(form);
    assert!(run.face(form).kept_text.starts_with("Will send"));
    run.desk.close(form);
    run.effects();
    let failed = file(1, "photos.zip", FileProgress::Failed(FileFault::Unreadable));
    tell(&mut run, form, vec![failed]);
    assert_eq!(run.effects(), [Effect::GoOn(form, false)]);
    run.desk.close(form);
    assert_eq!(run.acts(), [FormAct::Close]);
}

#[test]
fn the_core_can_say_first_that_a_file_is_still_coming() {
    let (mut run, form) = with(Vec::new());
    run.send(form);
    tell(&mut run, form, vec![file(1, "photos.zip", COMING)]);
    let why = Cannot::Unfinished(FormProblem::FilesComing);
    run.desk.stays(form, Some(why));
    let face = run.face(form);
    assert!(face.waits && !face.held);
    run.effects();
    // It was attached before that was heard.
    tell(
        &mut run,
        form,
        vec![file(1, "photos.zip", FileProgress::Ready)],
    );
    run.effects();
    run.send(form);
    run.desk.stays(form, Some(why));
    assert_eq!(run.effects().last(), Some(&Effect::GoOn(form, true)));
}
