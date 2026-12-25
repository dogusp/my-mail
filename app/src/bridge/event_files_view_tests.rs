//! The cards of the files of an event, in every state they have.

use my_mail_core::{FileProblem, SafeFileName};

use super::*;

const MB: u64 = 1024 * 1024;

fn file(id: &str, name: &str, at: FileAt) -> EventFile {
    EventFile {
        id: id.parse().expect("an id"),
        name: SafeFileName::new(name),
        size: Some(12 * MB),
        at,
    }
}

fn view(files: &[EventFile]) -> FilesView {
    let mut view = FilesView::default();
    view.hear(files);
    view
}

fn lines(view: &FilesView) -> Vec<(String, &'static str)> {
    let cards = view.cards().into_iter();
    cards.map(|card| (card.note, card.status)).collect()
}

fn line(note: &str, status: &'static str) -> (String, &'static str) {
    (note.to_owned(), status)
}

#[test]
fn every_kind_of_file_says_what_it_is() {
    let link = FileAt::Link("https://drive.example.com/plan".to_owned());
    let mut unmeasured = file("e", "size.txt", FileAt::There);
    unmeasured.size = None;
    let mut program = file("f", "setup.sh", FileAt::There);
    program.size = None;
    let mut view = view(&[
        file("a", "drawings.pdf", FileAt::There),
        file("b", "setup.sh", FileAt::There),
        file("c", "Plan", link),
        file("d", "Lunch", FileAt::Elsewhere),
        unmeasured,
        program,
    ]);
    assert_eq!(
        lines(&view),
        [
            line("12 MB", "ready"),
            line("12 MB · my-mail doesn't open programs", "program"),
            line("Link to a file · opens drive.example.com", "link"),
            line("Can't be opened from here", "elsewhere"),
            line("", "ready"),
            line("my-mail doesn't open programs", "program"),
        ]
    );
    let window = ParentWindow::none();
    let opens: Vec<bool> = (0..7)
        .map(|at| view.open(at, window.clone()).is_some())
        .collect();
    assert_eq!(opens, [true, false, true, false, true, false, false]);
    let saves: Vec<bool> = (0..7).map(|at| view.save(at).is_some()).collect();
    assert_eq!(saves, [true, true, false, false, true, true, false]);
}

#[test]
fn how_far_a_file_is_stands_on_its_card() {
    let mut view = view(&[file("a", "photos.zip", FileAt::There)]);
    let id = file("a", "", FileAt::There).id;
    let coming = |received, total| FileState::Downloading { received, total };
    assert_eq!(view.tell(&id, &coming(3 * MB, 12 * MB)), None);
    let card = &view.cards()[0];
    assert_eq!(card.note, "Downloading… 3 of 12 MB");
    assert_eq!((card.status, card.arrived), ("downloading", 250));
    // Nobody said how large it is.
    view.tell(&id, &coming(3 * MB, 0));
    assert_eq!(view.cards()[0].note, "Downloading…");
    let failed = FileState::Failed(FileProblem::DiskFull);
    assert_eq!(
        view.tell(&id, &failed).as_deref(),
        Some("photos.zip: Couldn't save: the disk is full.")
    );
    assert_eq!(view.cards()[0].status, "failed");
    let saved = FileState::Saved("/tmp/photos (1).zip".into());
    assert_eq!(
        view.tell(&id, &saved).as_deref(),
        Some("Saved photos (1).zip")
    );
    assert_eq!(lines(&view), [line("12 MB", "ready")]);
    // It was taken out of the event meanwhile.
    view.tell(&id, &coming(1, 2));
    view.hear(&[]);
    assert_eq!(view.tell(&id, &failed), None);
    view.hear(&[file("a", "photos.zip", FileAt::There)]);
    assert_eq!(lines(&view), [line("12 MB", "ready")]);
}

#[test]
fn what_failed_is_tried_as_it_was_asked_for() {
    let mut view = view(&[file("a", "photos.zip", FileAt::There)]);
    let window = ParentWindow::none();
    assert_eq!(view.retry(0, window.clone()), None);
    view.open(0, window.clone());
    assert!(matches!(
        view.retry(0, window.clone()),
        Some(FileAct::Open { .. })
    ));
    let (request, _) = view.save(0).expect("a question");
    let to = PathBuf::from("/tmp/photos.zip");
    assert_eq!(view.chosen(request + 1, &Chosen::Path(to.clone())), None);
    assert!(matches!(
        view.chosen(request, &Chosen::Path(to.clone())),
        Some(Ok(FileAct::Save { .. }))
    ));
    let Some(FileAct::Save { to: again, .. }) = view.retry(0, window) else {
        panic!("it is saved");
    };
    assert_eq!(again, to);
    let (request, _) = view.save(0).expect("a question");
    assert_eq!(view.chosen(request, &Chosen::Cancelled), None);
    assert_eq!(view.chosen(request, &Chosen::Failed), None, "answered once");
}

#[test]
fn no_two_questions_have_one_number() {
    let first = next_request();
    assert!(first >= FIRST_REQUEST && next_request() > first);
}

#[test]
fn the_cards_of_a_form_are_those_of_the_writing_window() {
    let card = |size, progress| {
        form_card(&FormFile {
            id: 1,
            name: SafeFileName::new("photos.zip"),
            size,
            progress,
        })
    };
    let ready = card(Some(12 * MB), FileProgress::Ready);
    assert_eq!((ready.note.as_str(), ready.status), ("12 MB", "ready"));
    let of_nobody = card(None, FileProgress::Ready);
    assert_eq!(
        (of_nobody.note.as_str(), of_nobody.short_note.as_str()),
        ("", "")
    );
    let coming = card(Some(12 * MB), FileProgress::Uploading { sent: 3 * MB });
    assert_eq!(coming.status, "uploading");
    let cut = card(Some(MB), FileProgress::Failed(FileFault::CutOff));
    assert_eq!(cut.status, "refused", "nobody knows where it was");
    assert_eq!(cut.note, "This wasn't copied completely. Attach it again.");
    let unread = card(Some(MB), FileProgress::Failed(FileFault::Unreadable));
    assert_eq!(unread.status, "failed");
}

#[test]
fn what_was_chosen_is_what_is_attached() {
    let path = PathBuf::from("/tmp/a.pdf");
    assert_eq!(
        chosen_files(&Chosen::Path(path.clone())),
        std::slice::from_ref(&path)
    );
    assert_eq!(chosen_files(&Chosen::Files(vec![path.clone()])), [path]);
    assert_eq!(
        chosen_files(&Chosen::Cancelled),
        [] as [std::path::PathBuf; 0]
    );
    assert_eq!(chosen_files(&Chosen::Failed), [] as [std::path::PathBuf; 0]);
}
