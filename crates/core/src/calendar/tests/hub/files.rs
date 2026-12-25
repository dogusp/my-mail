//! The files of events: nothing is sent before they are copied, nothing is lost that was attached, and no program is opened.

use std::path::{Path, PathBuf};

use my_mail_model::{EventFile, FileAt};
use serde_json::Value;

use super::form::{Sent, title};
use super::*;
use crate::ParentWindow;
use crate::calendar::{
    Agreed, Cannot, FileAct, FormAct, FormEnd, FormFile, FormProblem, Keeping, Paths, ShownForm,
    Which,
};
use crate::mail::tests::fake::{FakeGraph, FileOn};
use crate::reading::{FileProblem, FileState, ProblemReason};
use crate::writing::{FileFault, FileProgress};

fn review() -> Value {
    json!({
        "subject": "Review",
        "start": {"dateTime": "2026-12-22T09:30:00", "timeZone": "Europe/Berlin"},
        "end": {"dateTime": "2026-12-22T10:00:00", "timeZone": "Europe/Berlin"},
    })
}

fn on_it(name: &str, bytes: &[u8]) -> FileOn {
    FileOn {
        id: String::new(),
        name: name.to_owned(),
        media: "application/octet-stream".to_owned(),
        content_id: None,
        bytes: bytes.to_vec(),
    }
}

fn problem(problem: FormProblem) -> Sent {
    Sent::Cannot(Cannot::Unfinished(problem))
}

fn names_of(files: &[FormFile]) -> Vec<&str> {
    files.iter().map(|file| file.name.as_str()).collect()
}

fn are_ready(shown: &ShownForm, names: &[&str]) -> bool {
    let is_ready = |file: &FormFile| file.progress == FileProgress::Ready;
    names_of(&shown.files) == names && shown.files.iter().all(is_ready)
}

fn is_kept(shown: &ShownForm) -> bool {
    matches!(shown.keeping, Keeping::Kept(_))
}

impl Bench {
    async fn at_files(fake: &FakeGraph) -> Self {
        // It has calendars, also without an event.
        fake.mailbox().calendar();
        Self::with(vec![Where::Microsoft], |_| {}, fake.config()).await
    }

    /// A file of the user's.
    fn writes(&self, name: &str, text: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn attaches(&self, form: u64, files: Vec<PathBuf>) {
        self.fills(form, FormAct::Attach(Paths(files)));
    }

    /// The copies my-mail has, by the names the database knows them by.
    async fn copies(&self) -> Vec<String> {
        let rows = self.store.event_drafts().await.unwrap();
        rows.into_iter().flat_map(|row| row.files).collect()
    }

    /// Waits until no file below the data has this text, or until one has it.
    async fn has_a_copy(&self, text: &[u8], is_there: bool) {
        let looks = async {
            while holds_text(self.dir.path(), text) != is_there {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let found = tokio::time::timeout(PATIENCE, looks).await;
        found.unwrap_or_else(|_| panic!("a copy is there: {}", !is_there));
    }

    async fn files(&mut self, look: u64, wanted: impl Fn(&[EventFile]) -> bool) -> Vec<EventFile> {
        loop {
            if let CalendarEvent::Files { look: of, files } = self.event().await
                && of == look
                && wanted(&files)
            {
                return files;
            }
        }
    }

    /// Has something done with a file, and says what came of it.
    async fn does_file(&mut self, look: u64, act: FileAct) -> FileState {
        self.send(CalendarCommand::Files { look, act });
        loop {
            if let CalendarEvent::File { state, .. } = self.event().await
                && !matches!(state, FileState::Downloading { .. })
            {
                return state;
            }
        }
    }

    /// Looks at the event with this title, and has its files listed.
    async fn lists_files(&mut self, look: u64, title: &str) -> Vec<EventFile> {
        self.show(View::Day, Goal::Today);
        let view = self.has(&[title]).await;
        let key = Some(super::acting::key(&view, title));
        self.send(CalendarCommand::LookAt { look, key });
        let act = FileAct::List;
        self.send(CalendarCommand::Files { look, act });
        self.files(look, |files| !files.is_empty()).await
    }
}

/// Whether a file my-mail made below `folder` has this text. What the user has is beside those, with an extension.
fn holds_text(folder: &Path, text: &[u8]) -> bool {
    let Ok(all) = std::fs::read_dir(folder) else {
        return false;
    };
    all.flatten().any(|one| {
        let path = one.path();
        if path.is_dir() {
            return path.file_name().unwrap() != "cache" && holds_text(&path, text);
        }
        path.extension().is_none() && std::fs::read(&path).is_ok_and(|bytes| bytes == text)
    })
}

fn opens(file: &EventFile) -> FileAct {
    FileAct::Open {
        file: file.id.clone(),
        window: ParentWindow::default(),
    }
}

fn saves(file: &EventFile, to: PathBuf) -> FileAct {
    FileAct::Save {
        file: file.id.clone(),
        to,
    }
}

/// What is sent is what the user chose, whatever becomes of their file.
#[tokio::test]
async fn a_file_is_copied_kept_with_the_draft_and_sent() {
    let fake = FakeGraph::start().await;
    fake.mailbox().calendar().put("c-main", &review());
    let mut bench = Bench::at_files(&fake).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["Review"]).await;
    bench.opens_new(1);
    bench.form(1, |shown| shown.offers.files).await;
    bench.sets(1, title("Site visit"));
    let plan = bench.writes("plan.pdf", b"the first plan");
    bench.attaches(1, vec![plan.clone()]);
    let shown = bench
        .form(1, |shown| are_ready(shown, &["plan.pdf"]) && is_kept(shown))
        .await;
    assert_eq!(shown.files[0].size, Some(14));
    assert_eq!((shown.problems, shown.not_kept), (vec![], vec![]));
    assert_eq!(bench.copies().await.len(), 1);
    bench.has_a_copy(b"the first plan", true).await;

    std::fs::remove_file(plan).unwrap();
    assert!(matches!(
        bench.sends(1, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    let files = || {
        let mut mailbox = fake.mailbox();
        let book = mailbox.calendar();
        let id = book.event_named("c-main", "Site visit");
        id.map_or_else(Vec::new, |id| book.files_on(&id))
    };
    let arrives = async {
        while files() != ["plan.pdf"] {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, arrives).await.unwrap();
    // Nothing needs the copy any more.
    bench.has_a_copy(b"the first plan", false).await;
    bench.stop().await;
}

/// Both commands are there before the copy can be: whoever is so quick is told to wait, and nothing goes out without the file.
#[tokio::test]
async fn nothing_is_sent_while_a_file_is_copied_or_when_one_is_missing() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_files(&fake).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    bench.opens_new(1);
    bench.form(1, |shown| shown.offers.files).await;
    let plan = bench.writes("plan.pdf", b"plan");
    let late = bench.dir.path().join("late.txt");
    bench.attaches(1, vec![plan]);
    let sent = bench.sends(1, Agreed::default()).await;
    assert_eq!(sent, problem(FormProblem::FilesComing));
    bench.form(1, |shown| are_ready(shown, &["plan.pdf"])).await;

    // One that is not there, and something that is no file.
    let folder = bench.dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    bench.attaches(1, vec![late.clone(), folder]);
    let unreadable = FileProgress::Failed(FileFault::Unreadable);
    let shown = bench
        .form(1, |shown| {
            let failed = shown.files.iter().filter(|one| one.progress == unreadable);
            failed.count() == 2
        })
        .await;
    assert_eq!(names_of(&shown.files), ["plan.pdf", "late.txt", "folder"]);
    assert_eq!(shown.problems, [FormProblem::File]);
    let sent = bench.sends(1, Agreed::default()).await;
    assert_eq!(sent, problem(FormProblem::File));

    std::fs::write(&late, "now it is").unwrap();
    let (late, folder) = (shown.files[1].id, shown.files[2].id);
    bench.fills(1, FormAct::TryFileAgain { file: late });
    bench.fills(1, FormAct::Detach { file: folder });
    let shown = bench
        .form(1, |shown| are_ready(shown, &["plan.pdf", "late.txt"]))
        .await;
    assert_eq!(shown.problems, []);
    bench.stop().await;
}

/// More than any server takes is not copied at all.
#[tokio::test]
async fn a_file_that_is_too_large_is_refused_at_once() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_files(&fake).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    bench.opens_new(1);
    bench.form(1, |shown| shown.offers.files).await;
    let path = bench.dir.path().join("film.mp4");
    let limit = my_mail_model::MAX_EVENT_FILE_BYTES;
    // It has a size and no content: the disk needs no room for it.
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(limit + 1).unwrap();
    bench.attaches(1, vec![path]);
    let refused = FileProgress::Refused { limit };
    let shown = bench
        .form(1, |shown| {
            shown.files.iter().any(|file| file.progress == refused)
        })
        .await;
    assert_eq!(shown.files[0].size, Some(limit + 1));
    assert_eq!(shown.problems, [FormProblem::File]);
    let file = shown.files[0].id;
    bench.fills(1, FormAct::TryFileAgain { file });
    let same = bench.form(1, |_| true).await;
    assert_eq!(same.files[0].progress, refused, "it is as large as before");
    bench.stop().await;
}

/// What was thrown away has its files again, and what was taken out leaves nothing on the disk.
#[tokio::test]
async fn undo_brings_the_files_back_and_what_is_taken_out_goes() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_files(&fake).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    bench.opens_new(1);
    bench.form(1, |shown| shown.offers.files).await;
    let plan = bench.writes("plan.pdf", b"the only plan");
    bench.attaches(1, vec![plan]);
    bench
        .form(1, |shown| are_ready(shown, &["plan.pdf"]) && is_kept(shown))
        .await;
    bench.fills(1, FormAct::Discard);
    assert_eq!(bench.ends(1).await, FormEnd::Discarded);
    bench.settle().await;
    assert_eq!(bench.drafts().await, 0);
    bench.has_a_copy(b"the only plan", true).await;

    bench.fills(2, FormAct::BringBack);
    let shown = bench.form(2, is_kept).await;
    assert!(are_ready(&shown, &["plan.pdf"]), "{shown:?}");
    assert_eq!(bench.copies().await.len(), 1);
    let file = shown.files[0].id;
    bench.fills(2, FormAct::Detach { file });
    let shown = bench.form(2, |shown| shown.files.is_empty()).await;
    assert!(!shown.is_changed, "nothing is written");
    bench.has_a_copy(b"the only plan", false).await;
    assert_eq!(bench.drafts().await, 0);
    bench.stop().await;
}

/// my-mail was closed too early. Nobody may think that the file is in the event.
#[tokio::test]
async fn a_file_that_was_cut_off_says_so_when_the_form_is_opened_again() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_files(&fake).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    bench.opens_new(1);
    bench.form(1, |shown| shown.offers.files).await;
    let plan = bench.writes("plan.pdf", b"half a plan");
    bench.attaches(1, vec![plan]);
    bench.fills(1, FormAct::Close);
    let FormEnd::Kept { draft } = bench.ends(1).await else {
        panic!("something was done to it")
    };
    bench.settle().await;
    bench.has_a_copy(b"half a plan", false).await;
    bench.fills(2, FormAct::Resume { draft });
    let shown = bench.form(2, |shown| shown.offers.files).await;
    assert_eq!(names_of(&shown.files), ["plan.pdf"]);
    let cut_off = FileProgress::Failed(FileFault::CutOff);
    assert_eq!(shown.files[0].progress, cut_off);
    assert_eq!(shown.problems, [FormProblem::File]);
    bench.stop().await;
}

#[tokio::test]
async fn a_file_the_event_has_can_be_taken_out_of_it() {
    let fake = FakeGraph::start().await;
    let id = fake.mailbox().calendar().put("c-main", &review());
    fake.mailbox().add_file(&id, on_it("old.pdf", b"old"));
    fake.mailbox().add_file(&id, on_it("stays.pdf", b"stays"));
    let mut bench = Bench::at_files(&fake).await;
    bench.opens(1, "Review").await;
    let shown = bench
        .form(1, |shown| are_ready(shown, &["old.pdf", "stays.pdf"]))
        .await;
    assert!(!shown.is_changed);
    let old = shown.files[0].id;
    bench.fills(1, FormAct::Detach { file: old });
    let shown = bench.form(1, |shown| shown.is_changed).await;
    assert_eq!(names_of(&shown.files), ["stays.pdf"]);

    // It comes back with Undo, and is out of it again: the event is not read as one that has it.
    bench.fills(1, FormAct::Discard);
    bench.ends(1).await;
    bench.fills(2, FormAct::BringBack);
    let shown = bench.form(2, |shown| !shown.files.is_empty()).await;
    assert_eq!(names_of(&shown.files), ["stays.pdf"]);
    assert!(matches!(
        bench.sends(2, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    let goes = async {
        while fake.mailbox().calendar().files_on(&id) != ["stays.pdf"] {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, goes).await.unwrap();
    bench.stop().await;
}

/// The form shows the files of the meeting it was opened from, and those have other ids there than at the series.
#[tokio::test]
async fn a_file_taken_out_at_one_meeting_goes_from_the_whole_series() {
    let (fake, series) = super::whole::daily(false).await;
    fake.mailbox().add_file(&series, on_it("old.pdf", b"old"));
    fake.mailbox()
        .add_file(&series, on_it("stays.pdf", b"stays"));
    let mut bench = Bench::at_files(&fake).await;
    bench.opens(1, "daily").await;
    let shown = bench
        .form(1, |shown| are_ready(shown, &["old.pdf", "stays.pdf"]))
        .await;
    let file = shown.files[0].id;
    bench.fills(1, FormAct::Detach { file });
    bench.form(1, |shown| shown.is_changed).await;
    let all = super::acting::only(Which::All);
    assert!(matches!(bench.sends(1, all).await, Sent::As(_)));
    bench.waits_out();
    let goes = async {
        while fake.mailbox().calendar().files_on(&series) != ["stays.pdf"] {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, goes).await.unwrap();
    bench.stop().await;
}

/// Only Microsoft takes files. Elsewhere nothing is copied that could never go along.
#[tokio::test]
async fn where_no_files_are_taken_none_is_attached() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    let shown = bench.form(1, |shown| shown.offers.is_known).await;
    assert!(!shown.offers.files);
    let plan = bench.writes("plan.pdf", b"plan");
    bench.attaches(1, vec![plan]);
    let shown = bench.form(1, |_| true).await;
    assert!(shown.files.is_empty() && !shown.is_changed);
    bench.stop().await;
}

/// Nobody asks for the files of an event that is only pointed at.
#[tokio::test]
async fn the_files_of_an_event_are_opened_and_saved() {
    let fake = FakeGraph::start().await;
    let id = fake.mailbox().calendar().put("c-main", &review());
    fake.mailbox().add_file(&id, on_it("plan.txt", b"the plan"));
    fake.mailbox().add_file(&id, on_it("tool.sh", b"echo"));
    fake.mailbox()
        .add_file(&id, on_it("trick.txt", b"#!/bin/sh"));
    let mut bench = Bench::at_files(&fake).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["Review"]).await;
    let key = Some(super::acting::key(&view, "Review"));
    bench.send(CalendarCommand::LookAt { look: 2, key });
    let heard = bench.settle().await;
    let is_about_files = |event: &CalendarEvent| matches!(event, CalendarEvent::Files { .. });
    assert!(!heard.iter().any(is_about_files), "{heard:?}");

    let act = FileAct::List;
    bench.send(CalendarCommand::Files { look: 2, act });
    let files = bench.files(2, |files| !files.is_empty()).await;
    let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["plan.txt", "tool.sh", "trick.txt"]);
    assert!(files.iter().all(|file| file.at == FileAt::There));

    // The second time it is the same copy.
    for _ in 0..2 {
        let state = bench.does_file(2, opens(&files[0])).await;
        assert_eq!(state, FileState::Opened);
    }
    let opened = bench.desktop.files.lock().unwrap().clone();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[0], opened[1]);
    assert_eq!(opened[0].1, "the plan");
    assert!(opened[0].0.starts_with(bench.dir.path().join("cache")));
    // A program is none by its name, or by what is in it.
    for program in &files[1..] {
        let state = bench.does_file(2, opens(program)).await;
        assert_eq!(state, FileState::Failed(FileProblem::Program));
    }
    assert_eq!(bench.desktop.files.lock().unwrap().len(), 2);
    // Saved it is only a file.
    let to = bench.dir.path().join("tool.sh");
    let state = bench.does_file(2, saves(&files[1], to.clone())).await;
    assert_eq!(state, FileState::Saved(to.clone()));
    assert_eq!(std::fs::read(to).unwrap(), b"echo");
    let nowhere = bench.dir.path().join("nowhere").join("plan.txt");
    let state = bench.does_file(2, saves(&files[0], nowhere)).await;
    assert_eq!(state, FileState::Failed(FileProblem::NoFolder));
    *bench.desktop.refuses.lock().unwrap() = true;
    let state = bench.does_file(2, opens(&files[0])).await;
    assert_eq!(state, FileState::Failed(FileProblem::NoApplication));

    // Somebody else is looked at under this number: the file is nobody's.
    bench.send(CalendarCommand::LookAt { look: 2, key: None });
    let state = bench.does_file(2, opens(&files[0])).await;
    let FileState::Failed(FileProblem::Fetch(problem)) = state else {
        panic!("{state:?}")
    };
    assert_eq!(problem.reason, ProblemReason::NotFound);
    bench.stop().await;
}

/// The server can't say it at first, and says something else later.
#[tokio::test]
async fn the_list_follows_the_event() {
    let fake = FakeGraph::start().await;
    let id = fake.mailbox().calendar().put("c-main", &review());
    fake.mailbox().add_file(&id, on_it("plan.txt", b"plan"));
    let mut bench = Bench::at_files(&fake).await;
    let files = bench.lists_files(2, "Review").await;
    assert_eq!(files.len(), 1);
    // Whoever asks again is told again.
    let act = FileAct::List;
    bench.send(CalendarCommand::Files { look: 2, act });
    assert_eq!(bench.files(2, |_| true).await, files);

    fake.mailbox().add_file(&id, on_it("more.txt", b"more"));
    bench.clock.pass(1_000, false);
    bench.send(CalendarCommand::Refresh);
    let files = bench.files(2, |files| files.len() == 2).await;
    assert_eq!(files[1].name.as_str(), "more.txt");
    bench.stop().await;
}

/// They are in the event itself, or somewhere on the web: then only a browser gets there.
#[tokio::test]
async fn at_a_server_of_ones_own_files_are_in_the_event() {
    let fake = FakeDav::start(Manner::default()).await;
    let lines = "DTSTART:20261222T083000Z\r\nDTEND:20261222T090000Z\r\n\
                 ATTACH;ENCODING=BASE64;VALUE=BINARY;FILENAME=notes.txt:dGhlIG5vdGVz\r\n\
                 ATTACH;FILENAME=film.txt:https://example.org/film";
    fake.put("work", "walk.ics", event("walk", lines));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let files = bench.lists_files(2, "walk").await;
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].at, FileAt::There);
    let link = FileAt::Link("https://example.org/film".to_owned());
    assert!(files[1].at == link, "{:?}", files[1]);
    assert_eq!(
        bench.does_file(2, opens(&files[0])).await,
        FileState::Opened
    );
    assert_eq!(bench.desktop.files.lock().unwrap()[0].1, "the notes");
    assert_eq!(
        bench.does_file(2, opens(&files[1])).await,
        FileState::Opened
    );
    let went = bench.desktop.opened.lock().unwrap().clone();
    assert_eq!(went, ["https://example.org/film"]);
    let to = bench.dir.path().join("film.txt");
    let state = bench.does_file(2, saves(&files[1], to)).await;
    assert_eq!(state, FileState::Failed(FileProblem::NothingToSave));
    bench.stop().await;
}
