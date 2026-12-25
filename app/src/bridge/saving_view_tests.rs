use std::path::PathBuf;
use std::time::Duration;

use my_mail_core::{
    AccountKind, AccountSummary, CalendarId, Event, ExportFolderRow, ExportShelfState, ExportSum,
    ExportThingLoss, FileProblem, FolderName, ImportCommand, ImportDialog, ImportEvent,
    ImportRefusal, Timestamp,
};

use super::super::import_view::{FilesView, Shown};
use super::super::mail_data::tests::{account, folder_id};
use super::super::when::tests::{NOW, calendar};
use super::*;

const GB: u64 = 1 << 30;
const DAY: i64 = 24 * 60 * 60 * 1000;

struct Bench {
    view: FilesView,
    work: AccountSummary,
    home: AccountSummary,
}

fn bench() -> Bench {
    let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
    let home = account(AccountKind::Personal, "alex@example.org");
    let mut view = FilesView::default();
    view.apply(&Event::Accounts(vec![work.clone(), home.clone()]));
    Bench { view, work, home }
}

fn told(event: ExportEvent) -> Event {
    Event::Export(event)
}

fn dialog(dialog: ExportDialog) -> Event {
    told(ExportEvent::Dialog(Some(Box::new(dialog))))
}

fn asked(effects: Vec<Effect>) -> Vec<ExportCommand> {
    (effects.into_iter())
        .map(|effect| match effect {
            Effect::Send(Command::Export(command)) => command,
            other => panic!("{other:?}"),
        })
        .collect()
}

fn ids(buttons: &[Button]) -> Vec<(&'static str, bool)> {
    buttons.iter().map(|one| (one.id, one.enabled)).collect()
}

fn day(month: u8, date: u8) -> Day {
    Day::new(2026, month, date).expect("a day")
}

impl Bench {
    fn row(&self, state: ExportState, reason: Option<ExportReason>) -> ExportRow {
        ExportRow {
            export: ExportId::new(1),
            account: self.work.id,
            kind: ExportKind::Mbox,
            place: PathBuf::from("/home/alex/Documents").join("Work"),
            state,
            reason,
            until: None,
            after: None,
            chosen: 48_536,
            written: 18_201,
            failed: 3,
            left: None,
            ended: None,
        }
    }

    fn what(&self) -> ExportWhat {
        let row = |id, name: &str, depth, messages, tick| ExportFolderRow {
            folder: folder_id(id),
            name: FolderName::new(name),
            depth,
            messages,
            tick,
        };
        ExportWhat {
            accounts: vec![self.work.id, self.home.id],
            account: self.work.id,
            folders: vec![
                row(1, "Inbox", 0, 2310, ImportTick::On),
                row(2, "Projects", 0, 12, ImportTick::Part),
                row(3, "Hall\u{202e}", 1, 1, ImportTick::Off),
            ],
            all: ImportTick::Part,
            first: None,
            last: None,
            sum: Some(ExportSum {
                messages: 2322,
                bytes: 2 * GB + GB * 2 / 5,
            }),
            is_incomplete: false,
        }
    }

    fn step_as(trouble: Option<ExportTrouble>) -> ExportAs {
        ExportAs {
            kind: ExportKind::Mbox,
            place: Some(PathBuf::from("/srv/Documents")),
            sum: ExportSum {
                messages: 9874,
                bytes: GB,
            },
            trouble,
            is_starting: false,
        }
    }

    fn face(&self) -> Face {
        self.view.saving_face(&calendar(NOW))
    }

    fn list(&self, shown: Shown) -> Vec<Row> {
        self.view.list(shown, &calendar(NOW))
    }

    fn standing(&mut self, row: ExportRow) -> (String, String, &'static str, Vec<&'static str>) {
        self.view.apply(&told(ExportEvent::Rows(vec![row])));
        let row = self.list(Shown::Rows).remove(0);
        let buttons = row.buttons.iter().map(|one| one.id).collect();
        (row.text, row.note, row.sign, buttons)
    }
}

#[test]
fn the_first_step_names_the_folders_and_the_size() {
    let mut bench = bench();
    assert_eq!(bench.face().step, "");
    let command = bench.view.saving.act(SAVE, ParentWindow::none());
    assert_eq!(asked(command), [ExportCommand::OpenAll]);
    bench.view.apply(&dialog(ExportDialog::What(bench.what())));
    let face = bench.face();
    assert_eq!((face.step, face.account), ("what", 0));
    assert_eq!(face.accounts.len(), 2);
    assert_eq!(
        (face.first_text.as_str(), face.last_text.as_str()),
        ("The beginning", "Today")
    );
    assert_eq!(
        face.message,
        "About 2.4 GB. Mail that isn't on this computer is fetched first."
    );
    assert_eq!(
        face.notes[0].text,
        "Drafts that are only on this computer aren't saved."
    );
    assert_eq!(ids(&face.buttons), [("continue", true), ("close", true)]);
    let rows = bench.list(Shown::Saved);
    let rows: Vec<_> = rows
        .iter()
        .map(|row| (row.text.as_str(), row.note.as_str(), row.depth, row.value))
        .collect();
    assert_eq!(
        rows,
        [
            ("All folders", "2,323", 0, 1),
            ("Inbox", "2,310", 1, 2),
            ("Projects", "12", 1, 1),
            // Nothing in a name turns the text around.
            ("Hall", "1", 2, 0),
        ]
    );
}

#[test]
fn checks_and_choices_go_to_the_core() {
    let mut bench = bench();
    let none = ParentWindow::none;
    assert_eq!(bench.view.saving.want(0), []);
    assert_eq!(bench.view.saving.select_account(0), []);
    assert_eq!(bench.view.saving.select_kind(0), []);
    assert_eq!(bench.view.saving.act(act::CLOSE, none()), []);
    assert_eq!(bench.view.saving.act(CHOOSE, none()), []);
    bench.view.apply(&dialog(ExportDialog::What(bench.what())));
    let want = |folder, is_wanted| ExportCommand::Want {
        folder: folder_id(folder),
        is_wanted,
    };
    let saving = &mut bench.view.saving;
    assert_eq!(asked(saving.want(0)), [ExportCommand::WantAll(true)]);
    assert_eq!(asked(saving.want(1)), [want(1, false)]);
    assert_eq!(asked(saving.want(2)), [want(2, true)]);
    assert_eq!(saving.want(4), []);
    assert_eq!(
        asked(saving.select_account(1)),
        [ExportCommand::Account(bench.home.id)]
    );
    assert_eq!(saving.select_account(2), []);
    assert_eq!(saving.select_kind(0), []);
    assert_eq!(
        asked(saving.act(act::CONTINUE, none())),
        [ExportCommand::Continue]
    );
    assert_eq!(
        asked(saving.act(act::CLOSE, none())),
        [ExportCommand::Dismiss]
    );
    assert_eq!(saving.act("something", none()), []);
    bench
        .view
        .apply(&dialog(ExportDialog::As(Bench::step_as(None))));
    let saving = &mut bench.view.saving;
    assert_eq!(
        asked(saving.select_kind(1)),
        [ExportCommand::Kind(ExportKind::Eml)]
    );
    assert_eq!(
        asked(saving.select_kind(0)),
        [ExportCommand::Kind(ExportKind::Mbox)]
    );
    assert_eq!(saving.select_kind(2), []);
    assert_eq!(asked(saving.act(act::BACK, none())), [ExportCommand::Back]);
    assert_eq!(asked(saving.act(SAVE, none())), [ExportCommand::Start]);
}

#[test]
fn nothing_goes_on_before_everything_is_known() {
    let mut bench = bench();
    let shown = |bench: &mut Bench, what: ExportWhat| {
        bench.view.apply(&dialog(ExportDialog::What(what)));
        let face = bench.face();
        (face.message, face.buttons[0].enabled)
    };
    let mut what = bench.what();
    what.is_incomplete = true;
    assert_eq!(
        shown(&mut bench, what),
        ("Getting your mail…".to_owned(), false)
    );
    let mut what = bench.what();
    what.sum = None;
    assert_eq!(shown(&mut bench, what), (String::new(), false));
    let mut what = bench.what();
    what.sum = Some(ExportSum::default());
    what.folders.clear();
    assert_eq!(shown(&mut bench, what), (String::new(), false));
    assert_eq!(bench.list(Shown::Saved), []);
}

#[test]
fn days_stay_in_order() {
    let mut bench = bench();
    assert_eq!(bench.view.saving.set_day(End::From, None), []);
    assert_eq!(bench.view.saving.day(End::From), None);
    let mut what = bench.what();
    (what.first, what.last) = (Some(day(3, 4)), Some(day(5, 6)));
    bench.view.apply(&dialog(ExportDialog::What(what)));
    let face = bench.face();
    assert!(face.first_is_day && face.last_is_day);
    assert_eq!(
        (face.first_text.as_str(), face.last_text.as_str()),
        ("4 March 2026", "6 May 2026")
    );
    let saving = &bench.view.saving;
    assert_eq!(saving.day(End::From), Some(day(3, 4)));
    assert_eq!(saving.day(End::Until), Some(day(5, 6)));
    let (first, last) = (ExportCommand::First, ExportCommand::Last);
    assert_eq!(
        asked(saving.set_day(End::From, Some(day(4, 1)))),
        [first(Some(day(4, 1)))]
    );
    assert_eq!(
        asked(saving.set_day(End::From, Some(day(7, 1)))),
        [first(Some(day(7, 1))), last(Some(day(7, 1)))]
    );
    assert_eq!(
        asked(saving.set_day(End::Until, Some(day(1, 1)))),
        [last(Some(day(1, 1))), first(Some(day(1, 1)))]
    );
    assert_eq!(asked(saving.set_day(End::Until, None)), [last(None)]);
}

#[test]
fn the_second_step_says_what_is_in_the_way() {
    let mut bench = bench();
    let shown = |bench: &mut Bench, step: ExportAs| {
        bench.view.apply(&dialog(ExportDialog::As(step)));
        bench.face()
    };
    let face = shown(&mut bench, Bench::step_as(None));
    assert_eq!((face.step, face.kind), ("as", 0));
    assert_eq!(face.buttons[0].text, "Save 9,874");
    assert_eq!(ids(&face.buttons), [("save", true), ("close", true)]);
    assert_eq!(face.notes[0].sign, "lock");
    #[cfg(unix)]
    assert_eq!(face.place, "/srv/Documents");

    let full = ExportTrouble::NoRoom {
        needed: 2 * GB + GB * 2 / 5,
        free: GB + GB / 10,
    };
    let face = shown(&mut bench, Bench::step_as(Some(full)));
    assert_eq!(
        face.notes,
        [Note {
            sign: "error",
            title: String::new(),
            text: "Not enough room: 2.4 GB are needed in Documents, 1.1 GB are free.".to_owned(),
            act: Some(("choose", "Choose another folder…")),
        }]
    );
    assert_eq!(ids(&face.buttons), [("save", false), ("close", true)]);

    let gone = ExportTrouble::Place(FileProblem::NoFolder);
    let face = shown(&mut bench, Bench::step_as(Some(gone)));
    assert_eq!(face.notes[0].text, "The folder is gone.");

    let nowhere = ExportAs {
        place: None,
        kind: ExportKind::Eml,
        ..Bench::step_as(Some(ExportTrouble::NoPlace))
    };
    let face = shown(&mut bench, nowhere);
    assert_eq!((face.kind, face.place.as_str()), (1, ""));
    assert_eq!(face.notes[0].sign, "lock");
    assert!(!face.buttons[0].enabled);

    let starting = ExportAs {
        is_starting: true,
        ..Bench::step_as(None)
    };
    let face = shown(&mut bench, starting);
    assert_eq!(ids(&face.buttons), [("save", false), ("close", false)]);
    let choose = bench.view.saving.act(CHOOSE, ParentWindow::none());
    assert_eq!(choose, []);
}

#[test]
fn a_place_is_chosen_with_the_file_chooser() {
    let mut bench = bench();
    let step = dialog(ExportDialog::As(Bench::step_as(None)));
    bench.view.apply(&step);
    let choose = |bench: &mut Bench| {
        let mut effects = bench.view.saving.act(CHOOSE, ParentWindow::none());
        match effects.pop() {
            Some(Effect::Send(Command::ChooseFile {
                request, choice, ..
            })) => {
                assert_eq!(choice, FileChoice::MailFolder);
                Some(request)
            }
            None => None,
            other => panic!("{other:?}"),
        }
    };
    let answer = |request, chosen| Event::FileChosen { request, chosen };
    let request = choose(&mut bench).unwrap();
    // One at a time, and only its own answer counts.
    assert_eq!(choose(&mut bench), None);
    let path = PathBuf::from("/srv/Mail");
    let chosen = Chosen::Path(path.clone());
    assert_eq!(bench.view.apply(&answer(1, chosen.clone())), []);
    let place = ExportCommand::Place(path);
    assert_eq!(asked(bench.view.apply(&answer(request, chosen))), [place]);
    let request = choose(&mut bench).unwrap();
    let cancelled = answer(request, Chosen::Cancelled);
    assert_eq!(bench.view.apply(&cancelled), []);
    let request = choose(&mut bench).unwrap();
    let failed = bench.view.apply(&answer(request, Chosen::Failed));
    assert!(matches!(&failed[..], [Effect::Tell(notice)] if notice.error));
}

#[test]
#[allow(clippy::too_many_lines, reason = "one state after the other")]
fn a_row_says_how_it_stands() {
    let mut bench = bench();
    let work = bench.view_name();
    let mut row = bench.row(ExportState::Running, None);
    row.left = Some(Duration::from_hours(2));
    assert_eq!(
        bench.standing(row),
        (
            format!("{work} to Documents"),
            "18,204 of 48,536 messages · about 2 hours left".to_owned(),
            "retry",
            vec!["pause"]
        )
    );
    let shown = bench.list(Shown::Rows).remove(0);
    assert!((shown.progress - 0.375).abs() < 0.001);
    let far = |bench: &mut Bench, state, reason, until: Option<i64>| {
        let mut row = bench.row(state, reason);
        row.until = until.map(Timestamp::from_unix_millis);
        let (_, note, sign, buttons) = bench.standing(row);
        (note, sign, buttons)
    };
    let count = "18,204 of 48,536 messages";
    let waits = ExportState::Waiting;
    let go_on = vec!["go-on", "stop"];
    for (state, reason, note, sign, buttons) in [
        (
            ExportState::Queued,
            None,
            count.to_owned(),
            "clock",
            vec!["stop"],
        ),
        (
            ExportState::Queued,
            Some(ExportReason::Offline),
            "Waiting for a connection".to_owned(),
            "clock",
            vec!["stop"],
        ),
        (
            ExportState::Paused,
            None,
            format!("Paused · {count}"),
            "clock",
            go_on.clone(),
        ),
        (
            waits,
            Some(ExportReason::Offline),
            "Waiting for a connection".to_owned(),
            "offline",
            vec!["pause"],
        ),
        (
            waits,
            Some(ExportReason::SignIn),
            "Waits until you sign in again".to_owned(),
            "person",
            vec!["sign-in"],
        ),
        (
            waits,
            Some(ExportReason::Busy),
            "Microsoft is busy".to_owned(),
            "clock",
            vec!["pause"],
        ),
        (
            waits,
            Some(ExportReason::PlaceGone),
            format!("The folder is gone. {count}"),
            "warning",
            go_on.clone(),
        ),
        (
            waits,
            Some(ExportReason::PlaceFull),
            format!("The disk is full. {count}"),
            "warning",
            go_on.clone(),
        ),
        (
            waits,
            Some(ExportReason::PlaceClosed),
            format!("You may not write to that folder. {count}"),
            "warning",
            go_on.clone(),
        ),
        (
            waits,
            Some(ExportReason::Refusing),
            format!("Microsoft refuses one message after the other. {count}"),
            "warning",
            go_on.clone(),
        ),
        (
            waits,
            Some(ExportReason::Blocked),
            format!("Microsoft doesn't let my-mail in. {count}"),
            "warning",
            go_on.clone(),
        ),
        (waits, None, count.to_owned(), "warning", go_on),
        (
            ExportState::Stopped,
            None,
            format!("Stopped. {count}"),
            "info",
            vec!["show", "open-folder"],
        ),
    ] {
        assert_eq!(far(&mut bench, state, reason, None), (note, sign, buttons));
    }
    let (note, ..) = far(
        &mut bench,
        waits,
        Some(ExportReason::Busy),
        Some(NOW + 3 * DAY),
    );
    assert!(note.starts_with("Microsoft is busy · goes on "), "{note}");
    let mut after = bench.row(ExportState::Queued, None);
    after.after = Some(ExportId::new(1));
    assert_eq!(
        bench.standing(after).1,
        format!("Comes after {work} to Documents")
    );
}

#[test]
fn others_hear_how_far_it_is_and_that_it_stops_with_its_account() {
    let mut bench = bench();
    let mut row = bench.row(ExportState::Running, None);
    (row.written, row.failed, row.chosen) = (30, 8, 100);
    let account = row.account;
    assert_eq!(bench.view.saving.status(), "");
    assert_eq!(bench.view.saving.unfinished(account), []);
    bench
        .view
        .apply(&told(ExportEvent::Rows(vec![row.clone()])));
    assert_eq!(bench.view.saving.status(), "Saving mail · 38%");
    assert_eq!(bench.view.saving.unfinished(account), [ImportKind::Mail]);
    // The account went, and its row with it.
    bench.view.apply(&told(ExportEvent::Rows(Vec::new())));
    assert_eq!(bench.view.saving.status(), "");
    assert_eq!(bench.view.saving.unfinished(account), [ImportKind::Mail]);
    row.state = ExportState::Done;
    bench.view.apply(&told(ExportEvent::Rows(vec![row])));
    assert_eq!(bench.view.saving.unfinished(account), []);
    let words = words::stops_with_account(&[], &[ImportKind::Mail]);
    assert_eq!(
        words,
        " Saving its mail as files stops. The files that are there stay."
    );
    assert_eq!(words::stopped_with_account(&[], &[]), "");
}

impl Bench {
    fn view_name(&mut self) -> String {
        let row = self.row(ExportState::Done, None);
        let (title, ..) = self.standing(row);
        title
            .strip_suffix(", saved to a folder")
            .unwrap()
            .to_owned()
    }
}

#[test]
fn the_end_names_what_is_missing() {
    let mut bench = bench();
    let work = bench.view_name();
    let mut row = bench.row(ExportState::Done, None);
    row.ended = Some(Timestamp::from_unix_millis(NOW - 40 * DAY));
    (row.written, row.chosen) = (9871, 9874);
    let (title, note, sign, buttons) = bench.standing(row.clone());
    assert_eq!(title, format!("{work}, saved to a folder"));
    assert!(
        note.ends_with(" · 9,871 messages, 3 couldn't be saved"),
        "{note}"
    );
    assert_eq!((sign, buttons), ("warning", vec!["show"]));
    let show = bench.view.act_on("saved-1", "show", ParentWindow::none());
    assert_eq!(asked(show), [ExportCommand::ShowResult(ExportId::new(1))]);

    let losses = |after| ExportCommand::Losses {
        export: ExportId::new(1),
        after,
    };
    let result = dialog(ExportDialog::Result(row.clone()));
    let things = |after| ExportCommand::ThingLosses {
        export: ExportId::new(1),
        after,
    };
    assert_eq!(asked(bench.view.apply(&result)), [losses(0), things(0)]);
    // Told again, it isn't asked again.
    assert_eq!(bench.view.apply(&result), []);
    let loss = |id, why, subject: Option<&str>| ExportLossRow {
        id,
        folder: Some(FolderName::new("Inbox")),
        date: Timestamp::from_unix_millis(1_393_841_520_000),
        subject: subject.map(ToOwned::to_owned),
        why,
    };
    let page = |after, rows, is_all| {
        told(ExportEvent::Losses {
            export: ExportId::new(1),
            after,
            rows,
            is_all,
        })
    };
    let first = vec![
        loss(4, ExportLoss::Gone, Some("Offer")),
        loss(7, ExportLoss::TooSlow, None),
    ];
    bench.view.apply(&page(0, first.clone(), false));
    // One that comes twice counts once.
    bench.view.apply(&page(0, first, false));
    assert_eq!(asked(bench.view.more_losses()), [losses(7)]);
    bench.view.apply(&page(
        7,
        vec![
            loss(9, ExportLoss::Refused, Some("")),
            loss(10, ExportLoss::TooLarge, None),
            loss(11, ExportLoss::Something, None),
        ],
        true,
    ));
    assert_eq!(bench.view.more_losses(), []);
    let rows = bench.list(Shown::Losses);
    let rows: Vec<_> = rows.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(
        rows,
        [
            "Inbox · 3 March 2014 · Offer · it isn't in the mailbox any more",
            "Inbox · 3 March 2014 · the connection was too slow for it",
            "Inbox · 3 March 2014 · the server didn't give it out",
            "Inbox · 3 March 2014 · too large to be saved",
            "Inbox · 3 March 2014",
        ]
    );
    let face = bench.view.face(&calendar(NOW));
    assert_eq!((face.step, face.title), ("result", title));
    assert_eq!(face.lines[0].text, "9,871 messages, 3 couldn't be saved");
    assert_eq!(ids(&face.buttons), [("open-folder", true), ("close", true)]);
    let window = ParentWindow::none();
    let open = ExportCommand::OpenPlace {
        export: ExportId::new(1),
        window: window.clone(),
    };
    assert_eq!(asked(bench.view.act("open-folder", window.clone())), [open]);
    let close = bench.view.act(act::CLOSE, window);
    assert_eq!(asked(close), [ExportCommand::Dismiss]);
    bench.view.apply(&told(ExportEvent::Dialog(None)));
    assert_eq!(bench.view.face(&calendar(NOW)).step, "");
    assert_eq!(bench.list(Shown::Losses), []);
}

#[test]
fn an_import_that_is_asked_about_comes_first() {
    let mut bench = bench();
    let row = bench.row(ExportState::Done, None);
    bench.view.apply(&dialog(ExportDialog::Result(row)));
    let refused = ImportDialog::Refused {
        name: my_mail_core::FileText::new("a.txt".to_owned()),
        why: ImportRefusal::Unknown,
        details: None,
    };
    let refused = Event::Import(ImportEvent::Dialog(Some(Box::new(refused))));
    bench.view.apply(&refused);
    assert_eq!(bench.view.face(&calendar(NOW)).step, "refused");
    let close = bench.view.act(act::CLOSE, ParentWindow::none());
    let dismiss = Effect::Send(Command::Import(ImportCommand::Dismiss));
    assert_eq!(close, [dismiss]);
}

#[test]
fn rows_of_both_kinds_stand_together_the_newest_first() {
    let mut bench = bench();
    let ended = |days: i64| Some(Timestamp::from_unix_millis(NOW - days * DAY));
    let saved = |id, ended: Option<Timestamp>| ExportRow {
        export: ExportId::new(id),
        state: if ended.is_none() {
            ExportState::Paused
        } else {
            ExportState::Done
        },
        ended,
        ..bench.row(ExportState::Done, None)
    };
    let exports = vec![saved(4, None), saved(3, ended(2)), saved(2, ended(9))];
    let brought = |id, ended| super::super::import_view::tests::ended_row(id, bench.work.id, ended);
    let imports = vec![brought(8, None), brought(7, ended(1)), brought(6, ended(5))];
    bench.view.apply(&told(ExportEvent::Rows(exports)));
    bench.view.apply(&Event::Import(ImportEvent::Rows(imports)));
    let rows = bench.list(Shown::Rows);
    let keys: Vec<_> = rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys, ["8", "saved-4", "7", "saved-3", "6", "saved-2"]);
}

#[test]
fn buttons_of_a_row_reach_its_export_only() {
    let mut bench = bench();
    let window = ParentWindow::none;
    assert_eq!(bench.view.act_on("saved-1", "pause", window()), []);
    let row = bench.row(ExportState::Running, None);
    bench.view.apply(&told(ExportEvent::Rows(vec![row])));
    let id = ExportId::new(1);
    for (button, command) in [
        ("pause", ExportCommand::Pause(id)),
        ("go-on", ExportCommand::GoOn(id)),
        ("stop", ExportCommand::Stop(id)),
    ] {
        let effects = bench.view.act_on("saved-1", button, window());
        assert_eq!(asked(effects), [command]);
    }
    assert_eq!(
        bench.view.act_on("saved-1", "sign-in", window()),
        [Effect::SignIn(bench.work.id)]
    );
    for (key, button) in [("saved-1", "nothing"), ("saved-x", "stop"), ("1", "stop")] {
        assert!(bench.view.act_on(key, button, window()).is_empty(), "{key}");
    }
}

#[test]
fn a_screen_reader_hears_the_quarters() {
    let mut bench = bench();
    let work = bench.view_name();
    let quarter = |quarter| {
        let export = ExportId::new(1);
        told(ExportEvent::Quarter { export, quarter })
    };
    let said = |bench: &mut Bench, at| match bench.view.apply(&quarter(at)).pop() {
        Some(Effect::Announce(said)) => said,
        other => panic!("{other:?}"),
    };
    assert_eq!(said(&mut bench, 2), format!("{work} to Documents, 50%"));
    assert_eq!(said(&mut bench, 4), format!("{work}, saved to a folder"));
    let other = ExportEvent::Quarter {
        export: ExportId::new(9),
        quarter: 1,
    };
    assert_eq!(bench.view.apply(&told(other)), []);
}

#[test]
fn what_goes_wrong_is_told() {
    let mut bench = bench();
    for (event, text) in [
        (
            ExportEvent::NotOpened { is_gone: true },
            "The folder is gone.",
        ),
        (
            ExportEvent::NotOpened { is_gone: false },
            "Couldn't open the folder.",
        ),
        (
            ExportEvent::Failed("disk I/O error".to_owned()),
            "my-mail couldn't write to its data on this computer; the disk may be full.",
        ),
    ] {
        let effects = bench.view.apply(&told(event));
        assert_eq!(effects, [Effect::Tell(Notice::error(text.to_owned()))]);
    }
}

// ----- Calendars and contacts -----

fn tick(calendar: Option<i64>, name: &str, is_wanted: bool) -> ExportShelfTick {
    ExportShelfTick {
        calendar: calendar.map(|raw| CalendarId::from_raw(raw).expect("a calendar")),
        name: name.to_owned(),
        is_wanted,
    }
}

/// A calendar of the first export, or its contacts when it has no name to say.
fn shelf(shelf: i64, name: Option<&str>, state: ExportShelfState) -> ExportShelfRow {
    ExportShelfRow {
        export: ExportId::new(1),
        shelf,
        is_contacts: name.is_none(),
        name: name.unwrap_or_default().to_owned(),
        state,
        why: None,
        items: 0,
        unreadable: 0,
        losses: 0,
    }
}

impl Bench {
    fn ticks(&mut self, ticks: Vec<ExportShelfTick>) {
        assert_eq!(self.view.apply(&told(ExportEvent::Shelves(ticks))), []);
    }

    fn shelves(&mut self, shelves: Vec<ExportShelfRow>) {
        assert_eq!(self.view.apply(&told(ExportEvent::ShelfRows(shelves))), []);
    }

    /// Nothing but calendars and contacts.
    fn without_mail(&self, state: ExportState) -> ExportRow {
        ExportRow {
            chosen: 0,
            written: 0,
            failed: 0,
            ..self.row(state, None)
        }
    }
}

#[test]
fn calendars_and_contacts_stand_below_the_folders() {
    let mut bench = bench();
    bench.view.apply(&dialog(ExportDialog::What(bench.what())));
    bench.ticks(vec![
        tick(Some(7), "Rowing\u{202e}", true),
        tick(Some(8), "", false),
        tick(None, "", true),
    ]);
    let rows = bench.list(Shown::Saved);
    let below: Vec<_> = rows[4..]
        .iter()
        .map(|row| (row.text.as_str(), row.spoken.as_str(), row.sign, row.value))
        .collect();
    assert_eq!(
        below,
        [
            ("Rowing", "Rowing, Calendar", "calendar", 2),
            ("Calendar", "Calendar", "calendar", 0),
            ("Contacts", "Contacts", "people", 2),
        ]
    );
    let mut keys: Vec<_> = rows.iter().map(|row| row.key.clone()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), rows.len(), "no two rows are taken for one");
    assert_eq!(
        bench.face().message,
        "About 2.4 GB. Mail that isn't on this computer is fetched first.\nEach calendar becomes one .ics file, the contacts one .vcf file. How mail is saved comes next."
    );
    let calendar = |raw, is_wanted| ExportCommand::WantCalendar {
        calendar: CalendarId::from_raw(raw).expect("a calendar"),
        is_wanted,
    };
    let saving = &bench.view.saving;
    assert_eq!(asked(saving.want(4)), [calendar(7, false)]);
    assert_eq!(asked(saving.want(5)), [calendar(8, true)]);
    assert_eq!(asked(saving.want(6)), [ExportCommand::WantContacts(false)]);
    assert_eq!(saving.want(7), []);
    // The folders above them are still the folders.
    assert!(matches!(
        asked(saving.want(3))[..],
        [ExportCommand::Want { .. }]
    ));
    // The dialog is closed, and what stood in it is gone.
    bench.view.apply(&told(ExportEvent::Dialog(None)));
    assert_eq!(bench.list(Shown::Saved), []);
    assert_eq!(bench.view.saving.want(4), []);
}

#[test]
fn an_account_without_mail_has_only_calendars_and_contacts() {
    let mut bench = bench();
    let what = ExportWhat {
        folders: Vec::new(),
        all: ImportTick::Off,
        sum: Some(ExportSum::default()),
        ..bench.what()
    };
    bench.view.apply(&dialog(ExportDialog::What(what)));
    bench.ticks(vec![tick(Some(7), "Rowing", true), tick(None, "", false)]);
    let rows = bench.list(Shown::Saved);
    let rows: Vec<_> = rows.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(rows, ["Rowing", "Contacts"]);
    let wanted = ExportCommand::WantCalendar {
        calendar: CalendarId::from_raw(7).expect("a calendar"),
        is_wanted: false,
    };
    assert_eq!(asked(bench.view.saving.want(0)), [wanted]);
    assert_eq!(
        asked(bench.view.saving.want(1)),
        [ExportCommand::WantContacts(true)]
    );
}

#[test]
fn it_goes_on_with_calendars_or_contacts_alone() {
    let mut bench = bench();
    let shown = |bench: &mut Bench, what: ExportWhat, is_wanted| {
        bench.view.apply(&dialog(ExportDialog::What(what)));
        bench.ticks(vec![tick(None, "", is_wanted)]);
        let face = bench.face();
        (face.message, face.buttons[0].enabled)
    };
    // No folder is chosen, so nobody waits for the list of what is in them.
    let none = ExportWhat {
        all: ImportTick::Off,
        sum: None,
        is_incomplete: true,
        ..bench.what()
    };
    let (message, can_go_on) = shown(&mut bench, none.clone(), true);
    assert!(message.starts_with("Each calendar becomes"), "{message}");
    assert!(can_go_on);
    let (message, can_go_on) = shown(&mut bench, none, false);
    assert!(message.starts_with("Getting your mail…\n"), "{message}");
    assert!(!can_go_on);
    // With a folder the messages have to be known.
    let waits = ExportWhat {
        is_incomplete: true,
        ..bench.what()
    };
    assert!(!shown(&mut bench, waits, true).1);
    let counting = ExportWhat {
        sum: None,
        ..bench.what()
    };
    assert!(!shown(&mut bench, counting, true).1);
    let empty = ExportWhat {
        sum: Some(ExportSum::default()),
        ..bench.what()
    };
    assert!(shown(&mut bench, empty.clone(), true).1);
    assert!(!shown(&mut bench, empty, false).1);
}

#[test]
fn days_are_said_to_be_for_mail_only() {
    let mut bench = bench();
    let what = ExportWhat {
        first: Some(day(3, 4)),
        ..bench.what()
    };
    bench.view.apply(&dialog(ExportDialog::What(what)));
    bench.ticks(vec![tick(None, "", false)]);
    let said = "The days are for mail only. Calendars and contacts are saved whole.";
    assert!(!bench.face().message.contains(said));
    bench.ticks(vec![tick(None, "", true)]);
    assert!(bench.face().message.ends_with(said));
    bench.view.apply(&dialog(ExportDialog::What(bench.what())));
    assert!(!bench.face().message.contains(said));
}

#[test]
fn the_second_step_asks_for_no_kind_without_mail() {
    let mut bench = bench();
    bench
        .view
        .apply(&dialog(ExportDialog::As(Bench::step_as(None))));
    bench.ticks(vec![tick(Some(7), "Rowing", false), tick(None, "", true)]);
    let face = bench.face();
    // A number would leave out the contacts.
    assert_eq!((face.kind, face.buttons[0].text.as_str()), (0, "Save"));
    let step = ExportAs {
        sum: ExportSum::default(),
        ..Bench::step_as(None)
    };
    bench.view.apply(&dialog(ExportDialog::As(step)));
    let face = bench.face();
    assert_eq!((face.step, face.kind), ("as", -1));
    assert_eq!(ids(&face.buttons), [("save", true), ("close", true)]);
    assert_eq!(
        face.notes[0].text,
        "These files are readable for everybody who gets them."
    );
}

#[test]
fn a_row_says_how_far_calendars_and_contacts_are() {
    use ExportShelfState::{Failed, Ready, Waiting, Whole};
    let mut bench = bench();
    let all = |one, other, contacts| {
        vec![
            shelf(1, Some("Rowing"), one),
            shelf(2, Some("Work"), other),
            shelf(3, None, contacts),
        ]
    };
    bench.shelves(all(Waiting, Waiting, Waiting));
    let running = bench.row(ExportState::Running, None);
    assert_eq!(
        bench.standing(running.clone()).1,
        "18,204 of 48,536 messages"
    );
    assert_eq!(bench.view.saving.status(), "Saving mail · 37%");
    let paused = bench.row(ExportState::Paused, None);
    assert_eq!(
        bench.standing(paused).1,
        "Paused · 18,204 of 48,536 messages, 0 of 2 calendars, contacts wait"
    );
    // The mail is there, and the others follow.
    let after_mail = ExportRow {
        written: 48_533,
        ..running
    };
    bench.shelves(all(Whole, Ready, Waiting));
    assert_eq!(
        bench.standing(after_mail.clone()).1,
        "1 of 2 calendars, contacts wait"
    );
    assert_eq!(bench.view.saving.status(), "Saving calendars");
    let mut done = all(Whole, Failed, Waiting);
    bench.shelves(done.clone());
    bench.standing(after_mail);
    assert_eq!(bench.view.saving.status(), "Saving contacts");
    let row = bench.without_mail(ExportState::Running);
    assert_eq!(bench.standing(row).1, "1 of 2 calendars, contacts wait");
    let shown = bench.list(Shown::Rows).remove(0);
    assert!((shown.progress - 0.666).abs() < 0.001);
    // Stopped, nothing waits any more, and what is not there can be looked at.
    let row = bench.without_mail(ExportState::Stopped);
    let (_, note, sign, buttons) = bench.standing(row);
    assert_eq!(note, "Stopped. 1 of 2 calendars, contacts aren't saved");
    assert_eq!((sign, buttons), ("info", vec!["show", "open-folder"]));
    done.truncate(1);
    done[0].state = Waiting;
    bench.shelves(done);
    let row = bench.without_mail(ExportState::Stopped);
    let (_, note, _, buttons) = bench.standing(row);
    assert_eq!(note, "Stopped. 0 of 1 calendar");
    assert_eq!(buttons, ["show"], "there is nothing in the folder");
}

#[test]
fn the_end_of_a_row_counts_all_of_it() {
    use ExportShelfState::{Failed, Whole};
    let mut bench = bench();
    let end = |bench: &mut Bench, failed, shelves| {
        bench.shelves(shelves);
        let row = ExportRow {
            chosen: 1310,
            written: 1310 - failed,
            failed,
            ended: Some(Timestamp::from_unix_millis(NOW - 40 * DAY)),
            ..bench.row(ExportState::Done, None)
        };
        let (_, note, sign, buttons) = bench.standing(row);
        let note = note.split_once(" · ").unwrap().1.to_owned();
        (note, sign, buttons)
    };
    let mut rowing = shelf(1, Some("Rowing"), Whole);
    rowing.items = 1200;
    let mut work = shelf(2, Some("Work"), Whole);
    work.items = 4;
    let mut contacts = shelf(3, None, Whole);
    contacts.items = 312;
    let all = vec![rowing.clone(), work.clone(), contacts];
    assert_eq!(
        end(&mut bench, 0, all.clone()),
        (
            "1,310 messages, 1,204 events, 312 contacts".to_owned(),
            "check",
            vec!["open-folder"]
        )
    );
    let (note, sign, buttons) = end(&mut bench, 3, all);
    assert_eq!(
        note,
        "1,307 messages, 3 couldn't be saved · 1,204 events, 312 contacts"
    );
    assert_eq!((sign, buttons), ("warning", vec!["show"]));
    // Any of the three is said, though every message was saved.
    let lacking = [
        ExportShelfRow {
            losses: 1,
            ..work.clone()
        },
        ExportShelfRow {
            unreadable: 1,
            ..work.clone()
        },
        ExportShelfRow {
            state: Failed,
            why: Some(ExportLoss::Refused),
            items: 0,
            ..work
        },
    ];
    for own in lacking {
        let events = 1200 + own.items;
        let (note, sign, buttons) = end(&mut bench, 0, vec![rowing.clone(), own]);
        assert_eq!(
            note,
            format!(
                "1,310 messages, {} events · something is missing",
                words::number(events)
            )
        );
        assert_eq!((sign, buttons), ("warning", vec!["show"]));
    }
}

#[test]
#[allow(clippy::too_many_lines, reason = "one page after the other")]
fn the_end_names_what_the_files_lack() {
    use ExportShelfState::Whole;
    let mut bench = bench();
    let mut rowing = shelf(1, Some("Rowing"), Whole);
    (rowing.items, rowing.losses) = (1204, 4);
    let mut contacts = shelf(2, None, Whole);
    (contacts.items, contacts.losses) = (312, 1);
    bench.shelves(vec![rowing, contacts]);
    let row = bench.without_mail(ExportState::Done);
    bench.standing(row.clone());
    let export = ExportId::new(1);
    bench.view.apply(&dialog(ExportDialog::Result(row)));
    let face = bench.view.face(&calendar(NOW));
    let lines: Vec<_> = (face.lines.iter())
        .map(|line| (line.sign, line.text.as_str(), line.more.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("warning", "Rowing: 1,204 events", "4 things are missing."),
            ("warning", "312 contacts", "1 thing is missing."),
        ]
    );
    assert_eq!(ids(&face.buttons), [("open-folder", true), ("close", true)]);
    let loss = |id, shelf, what, title: Option<&str>| ExportThingLossRow {
        id,
        shelf,
        title: title.map(ToOwned::to_owned),
        what,
        name: None,
        count: None,
    };
    let page = |after, rows, is_all| {
        told(ExportEvent::ThingLosses {
            export,
            after,
            rows,
            is_all,
        })
    };
    let first = vec![
        loss(3, 1, ExportThingLoss::Repeats, Some("Training")),
        loss(4, 1, ExportThingLoss::Zone, Some("Regatta")),
    ];
    bench.view.apply(&page(0, first.clone(), false));
    // One that comes twice counts once, and one of another export not at all.
    bench.view.apply(&page(0, first.clone(), false));
    let other = ExportEvent::ThingLosses {
        export: ExportId::new(9),
        after: 4,
        rows: first,
        is_all: true,
    };
    bench.view.apply(&told(other));
    // The messages come first: nothing is shown before it is known that there are none.
    assert_eq!(bench.list(Shown::Losses), []);
    assert_eq!(bench.view.more_losses(), []);
    bench.view.apply(&told(ExportEvent::Losses {
        export,
        after: 0,
        rows: Vec::new(),
        is_all: true,
    }));
    let texts = |bench: &Bench| -> Vec<(String, bool)> {
        let rows = bench.list(Shown::Losses).into_iter();
        rows.map(|row| (row.text, row.heading)).collect()
    };
    assert_eq!(
        texts(&bench).len(),
        3,
        "how many there are is not known yet"
    );
    let next = ExportCommand::ThingLosses { export, after: 4 };
    assert_eq!(asked(bench.view.more_losses()), [next]);
    let last = vec![loss(9, 2, ExportThingLoss::Pictures, None)];
    bench.view.apply(&page(4, last, true));
    assert_eq!(bench.view.more_losses(), []);
    let row = |text: &str| (text.to_owned(), false);
    let heading = |text: &str| (text.to_owned(), true);
    assert_eq!(
        texts(&bench),
        [
            heading("Rowing"),
            row("Training · only its first time is saved, as a file can't say how it repeats"),
            row("Regatta · its time zone couldn't be read, check the time"),
            row("2 more are missing and aren't in this list"),
            heading("Contacts"),
            row(
                "The pictures of the contacts are missing, as the server doesn't give them out with the contacts"
            ),
        ]
    );
    let mut keys: Vec<_> = bench
        .list(Shown::Losses)
        .into_iter()
        .map(|row| row.key)
        .collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 6);
    bench.view.apply(&told(ExportEvent::Dialog(None)));
    assert_eq!(bench.list(Shown::Losses), []);
}

#[test]
fn the_end_is_told_when_the_last_calendar_is_there() {
    use ExportShelfState::{Waiting, Whole};
    let mut bench = bench();
    let work = bench.view_name();
    bench.shelves(vec![shelf(1, Some("Rowing"), Waiting)]);
    let row = bench.row(ExportState::Running, None);
    bench
        .view
        .apply(&told(ExportEvent::Rows(vec![row.clone()])));
    let quarter = |quarter| {
        let export = ExportId::new(1);
        told(ExportEvent::Quarter { export, quarter })
    };
    let half = Effect::Announce(format!("{work} to Documents, 50%"));
    assert_eq!(bench.view.apply(&quarter(2)), [half]);
    // The last message is there, and the calendar is not.
    assert_eq!(bench.view.apply(&quarter(4)), []);
    bench.shelves(vec![shelf(1, Some("Rowing"), Whole)]);
    let done = ExportRow {
        state: ExportState::Done,
        ..row
    };
    let done = told(ExportEvent::Rows(vec![done]));
    let end = Effect::Announce(format!("{work}, saved to a folder"));
    assert_eq!(bench.view.apply(&done), [end]);
    assert_eq!(bench.view.apply(&done), [], "once");
}

#[test]
fn what_stops_with_an_account_is_named() {
    let mut bench = bench();
    bench.shelves(vec![
        shelf(1, Some("Rowing"), ExportShelfState::Waiting),
        shelf(2, None, ExportShelfState::Waiting),
    ]);
    let row = bench.row(ExportState::Running, None);
    let account = row.account;
    let others = ExportRow {
        export: ExportId::new(2),
        ..row.clone()
    };
    bench
        .view
        .apply(&told(ExportEvent::Rows(vec![row, others])));
    let all = [ImportKind::Mail, ImportKind::Calendar, ImportKind::Contacts];
    assert_eq!(bench.view.saving.unfinished(account), all);
    // Its calendars go before its row does.
    bench.shelves(Vec::new());
    bench.view.apply(&told(ExportEvent::Rows(Vec::new())));
    assert_eq!(bench.view.saving.unfinished(account), all);
}
