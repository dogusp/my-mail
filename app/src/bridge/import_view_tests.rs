use std::time::Duration;

use my_mail_core::{
    AccountSummary, FileText, FolderName, ImportLeftOut, ImportNotNow, ImportRefusal, ImportStays,
    ImportTarget, ImportThings, LabelMeans,
};

use super::super::mail_data::tests::{account, folder, folder_id, tree};
use super::super::when::tests::{NOW, calendar};
use proptest::prelude::*;

use super::*;

const GB: u64 = 1 << 30;

fn name(text: &str) -> FileText {
    FileText::new(text.to_owned())
}

fn import(id: i64) -> ImportId {
    ImportId::new(id)
}

fn dialog(dialog: ImportDialog) -> Event {
    Event::Import(ImportEvent::Dialog(Some(Box::new(dialog))))
}

fn closed() -> Event {
    Event::Import(ImportEvent::Dialog(None))
}

fn rows(rows: Vec<ImportRow>) -> Event {
    Event::Import(ImportEvent::Rows(rows))
}

/// A row of an import that ended then, or is paused.
pub(crate) fn ended_row(id: i64, account: AccountId, ended: Option<Timestamp>) -> ImportRow {
    let state = if ended.is_some() {
        ImportState::Done
    } else {
        ImportState::Paused
    };
    ImportRow {
        import: import(id),
        account,
        ended,
        ..bench().row(state, None)
    }
}

struct Bench {
    view: FilesView,
    work: AccountSummary,
    home: AccountSummary,
}

fn bench() -> Bench {
    let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
    let home = account(AccountKind::Personal, "alex@example.org");
    let mut view = FilesView::default();
    assert_eq!(
        view.apply(&Event::Accounts(vec![work.clone(), home.clone()])),
        [] as [Effect; 0]
    );
    view.apply(&tree(
        &work,
        vec![
            folder(1, "Inbox", FolderRole::Inbox, 0),
            folder(2, "Drafts", FolderRole::Drafts, 0),
            folder(3, "Travel", FolderRole::Regular, 0),
            folder(4, "Imported from old-mail", FolderRole::Regular, 0),
        ],
    ));
    Bench { view, work, home }
}

impl Bench {
    fn row(&self, state: ImportState, reason: Option<ImportReason>) -> ImportRow {
        ImportRow {
            import: import(1),
            name: name("old-mail.pst"),
            account: self.work.id,
            folder: Some("Imported from old-mail".to_owned()),
            folder_id: Some(folder_id(4)),
            unsure: ImportUnsure::default(),
            state,
            reason,
            until: None,
            after: None,
            events: None,
            contacts: None,
            messages: 48_210,
            result: ImportResult {
                there: 18_320,
                ..ImportResult::default()
            },
            left: None,
            losses: 0,
            can_remove: false,
            ended: None,
        }
    }

    fn place(&self, takes: TakesImports) -> ImportWhere {
        ImportWhere {
            name: name("old-mail.pst"),
            accounts: vec![
                ImportTarget {
                    account: self.work.id,
                    takes,
                    events: None,
                    contacts: None,
                },
                ImportTarget {
                    account: self.home.id,
                    takes: TakesImports::NotNow(ImportNotNow::Offline),
                    events: None,
                    contacts: None,
                },
            ],
            account: Some(self.work.id),
            place: ImportPlace::New,
            folder: "Imported from old-mail".to_owned(),
            things: "Imported from old-mail".to_owned(),
            events: 0,
            contacts: 0,
            messages: 48_210,
            bytes: 6 * GB,
            days: None,
            is_outlook: false,
            trouble: None,
            is_starting: false,
        }
    }

    fn face(&self) -> Face {
        self.view.face(&calendar(NOW))
    }

    fn list(&self, shown: Shown) -> Vec<Row> {
        self.view.list(shown, &calendar(NOW))
    }

    /// The one row of the page: its words, whether they warn, and its buttons.
    fn standing(&mut self, row: ImportRow) -> (String, bool, Vec<&'static str>) {
        self.view.apply(&rows(vec![row]));
        let row = self.list(Shown::Rows).remove(0);
        (row.note, row.sign == "warning", ids(&row.buttons))
    }
}

const YES: TakesImports = TakesImports::Yes {
    room: Some(31 * GB),
    a_day: None,
    asks_first: false,
    can_take_out: true,
};

fn ids(buttons: &[Button]) -> Vec<&'static str> {
    buttons.iter().map(|button| button.id).collect()
}

fn texts(notes: &[Note]) -> Vec<&str> {
    notes.iter().map(|note| note.text.as_str()).collect()
}

fn what(messages: u64, chosen: u64) -> ImportDialog {
    ImportDialog::What {
        name: name("old-mail.pst"),
        messages,
        bytes: 6 * GB,
        first: None,
        last: None,
        chosen,
        folders: vec![
            ImportFolderRow {
                folder: 7,
                name: FolderName::new("Inbox"),
                depth: 0,
                messages,
                tick: ImportTick::Part,
            },
            ImportFolderRow {
                folder: 9,
                name: FolderName::new(""),
                depth: 1,
                messages: 1,
                tick: ImportTick::On,
            },
        ],
        shelves: Vec::new(),
        left_out: Vec::new(),
        has_labels: false,
        has_more_labels: false,
    }
}

#[test]
fn nothing_is_shown_before_there_is_anything() {
    let bench = bench();
    assert_eq!(
        FilesView::begin(),
        [
            send(ImportCommand::Query),
            Effect::Send(Command::Export(my_mail_core::ExportCommand::Query)),
        ]
    );
    let face = bench.face();
    assert_eq!((face.step, face.progress, face.account), ("", -1.0, -1));
    for shown in ["rows", "folders", "labels", "losses"] {
        assert_eq!(
            bench.list(Shown::of(shown).expect("a list")),
            [] as [Row; 0]
        );
    }
    assert_eq!(Shown::of("others"), None);
    assert_eq!(bench.view.status(), "");
}

#[test]
fn files_are_chosen_with_the_systems_chooser() {
    let mut view = bench().view;
    let asked = view.act(act::FILES, ParentWindow::none());
    let [
        Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::OldMail,
            ..
        }),
    ] = &asked[..]
    else {
        panic!("{asked:?}");
    };
    let request = *request;
    assert!(
        view.act(act::FOLDER, ParentWindow::none()).is_empty(),
        "one chooser at a time"
    );
    let paths = vec![PathBuf::from("a.mbox"), PathBuf::from("b.mbox")];
    let chosen = |request, chosen| Event::FileChosen { request, chosen };
    assert!(
        view.apply(&chosen(request + 1, Chosen::Files(paths.clone())))
            .is_empty(),
        "another's answer"
    );
    assert_eq!(
        view.apply(&chosen(request, Chosen::Files(paths.clone()))),
        [send(ImportCommand::Take { paths, into: None })]
    );
    let asked = view.act(act::FOLDER, ParentWindow::none());
    let [
        Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::OldMailFolder,
            ..
        }),
    ] = &asked[..]
    else {
        panic!("{asked:?}");
    };
    let request = *request;
    assert_eq!(
        view.apply(&chosen(request, Chosen::Cancelled)),
        [] as [Effect; 0]
    );
    view.act(act::FILES, ParentWindow::none());
    let told = view.apply(&chosen(request + 1, Chosen::Failed));
    assert_eq!(
        told,
        [Effect::Tell(Notice::error(
            "Couldn't open the file chooser.".to_owned()
        ))]
    );
}

#[test]
fn looking_says_how_far_it_is_only_when_that_is_known() {
    let mut bench = bench();
    let looking = |is_again, of| ImportDialog::Looking {
        name: name("old-mail.pst"),
        is_again,
        done: 1,
        of,
    };
    bench.view.apply(&dialog(looking(false, 0)));
    let face = bench.face();
    assert_eq!(
        (face.step, face.title.as_str()),
        ("looking", "old-mail.pst")
    );
    assert_eq!(
        (face.busy.as_str(), face.progress),
        ("Looking through the file…", -1.0)
    );
    assert_eq!(ids(&face.buttons), [act::CLOSE]);
    bench.view.apply(&dialog(looking(true, 4)));
    let face = bench.face();
    assert_eq!(
        (face.busy.as_str(), face.progress),
        ("Looking through the file again…", 0.25)
    );
    assert_eq!(
        bench.view.act(act::CLOSE, ParentWindow::none()),
        [send(ImportCommand::Dismiss)]
    );
    bench.view.apply(&closed());
    assert_eq!(bench.face().step, "");
    assert_eq!(
        bench.view.act(act::CLOSE, ParentWindow::none()),
        [] as [Effect; 0]
    );
}

#[test]
fn a_password_is_asked_for_until_it_is_right() {
    let mut bench = bench();
    let ask = |was_wrong, is_checking| ImportDialog::Password {
        name: name("old-mail.pst"),
        was_wrong,
        is_checking,
    };
    assert!(
        bench.view.unlock("secret".to_owned()).is_empty(),
        "nothing asks for one"
    );
    bench.view.apply(&dialog(ask(false, false)));
    let face = bench.face();
    assert_eq!(
        (face.title.as_str(), face.problem),
        ("old-mail.pst has a password", "")
    );
    assert_eq!(bench.view.unlock(String::new()), [] as [Effect; 0]);
    assert!(matches!(
        bench.view.unlock("secret".to_owned())[..],
        [Effect::Send(Command::Import(ImportCommand::Unlock(_)))]
    ));
    bench.view.apply(&dialog(ask(true, true)));
    let face = bench.face();
    assert!(face.problem.is_empty() && !face.buttons[0].enabled);
    bench.view.apply(&dialog(ask(true, false)));
    let face = bench.face();
    assert_eq!(face.problem, "That isn't the password of this file.");
    assert!(face.buttons[0].enabled);
}

#[test]
fn labels_are_guessed_and_can_be_changed() {
    let mut bench = bench();
    let label = |label: &str, guess, means| ImportLabelRow {
        label: FolderName::new(label),
        count: 12,
        guess,
        means,
    };
    bench.view.apply(&dialog(ImportDialog::Labels {
        name: name("All mail.mbox"),
        rows: vec![
            label("Bin", Some(LabelMeans::Deleted), LabelMeans::Deleted),
            label("Oddments", None, LabelMeans::Folder),
        ],
        are_all: false,
    }));
    let face = bench.face();
    assert_eq!(
        (face.step, face.message.as_str()),
        ("labels", words::MORE_LABELS)
    );
    let list = bench.list(Shown::Labels);
    assert_eq!(list[0].value, 1);
    assert_eq!(list[0].current, "Deleted mail");
    assert_eq!(list[0].choices[1], "Deleted mail (my-mail's guess)");
    assert_eq!(
        list[0].spoken,
        "Bin, 12 messages. Deleted mail, my-mail's guess. Left out unless you tick it in the next step. 1 of 2."
    );
    assert_eq!(list[1].note, "12 messages · my-mail doesn't know this one");
    assert!(
        list[1]
            .choices
            .iter()
            .all(|choice| !choice.contains("guess"))
    );
    assert!(bench.view.mean(0, 1).is_empty(), "it means that already");
    assert!(bench.view.mean(5, 1).is_empty() && bench.view.mean(0, 50).is_empty());
    assert_eq!(
        bench.view.mean(0, 0),
        [
            send(ImportCommand::SetLabel {
                index: 0,
                means: LabelMeans::Folder
            }),
            Effect::Announce("Ordinary folder. A folder of this name.".to_owned()),
        ]
    );
}

#[test]
fn the_folders_of_the_file_can_be_left_out() {
    let mut bench = bench();
    assert_eq!(bench.view.want(0), [] as [Effect; 0]);
    bench.view.apply(&dialog(what(48_536, 48_210)));
    let face = bench.face();
    assert_eq!(face.title, "What is in old-mail.pst");
    assert_eq!(face.text, "48,536 messages, 6 GB");
    assert_eq!(face.message, words::COMPARE);
    assert!(face.notes.is_empty() && face.buttons[0].enabled);
    let list = bench.list(Shown::Folders);
    assert_eq!(
        (list[0].text.as_str(), list[0].note.as_str(), list[0].value),
        ("Inbox", "48,536", 1)
    );
    assert_eq!(
        list[1].spoken, "old-mail.pst, 1 message",
        "those in no folder stand under the file"
    );
    assert_eq!((list[1].depth, list[1].value), (1, 2));
    let want = |folder, is_wanted| [send(ImportCommand::Want { folder, is_wanted })];
    assert_eq!(bench.view.want(0), want(7, true));
    assert_eq!(bench.view.want(1), want(9, false));
    assert_eq!(bench.view.want(2), [] as [Effect; 0]);

    let mut other = what(10, 0);
    if let ImportDialog::What {
        left_out,
        has_labels,
        ..
    } = &mut other
    {
        left_out.push(ImportLeftOut {
            kind: ImportLossKind::Tasks,
            count: Some(3),
        });
        *has_labels = true;
    }
    bench.view.apply(&dialog(other));
    let face = bench.face();
    assert_eq!(
        face.message,
        "Tasks, notes and the journal in this file are not brought in.\nCompare the numbers with your old program."
    );
    assert!(!face.buttons[0].enabled, "nothing is chosen");
    assert_eq!(ids(&face.buttons), [act::CONTINUE, act::CLOSE, act::BACK]);
}

#[test]
fn where_to_says_what_it_takes() {
    let mut bench = bench();
    bench
        .view
        .apply(&dialog(ImportDialog::Where(Box::new(bench.place(YES)))));
    let face = bench.face();
    assert_eq!(face.accounts, ["Work", "Personal"]);
    assert_eq!((face.account, face.folder), (0, 0));
    assert_eq!(
        face.folders,
        [
            "Imported from old-mail",
            "Inbox",
            "Travel",
            "Imported from old-mail"
        ],
        "no drafts"
    );
    assert_eq!(face.text, words::NEW_FOLDER);
    assert_eq!(face.buttons[0].text, "Bring in 48,210");
    assert!(face.buttons[0].enabled);
    assert_eq!(
        texts(&face.notes),
        [words::going(6 * GB, "Microsoft", Some(31 * GB))]
    );

    let place = |place| [send(ImportCommand::Place(place))];
    assert_eq!(bench.view.select_folder(0), place(ImportPlace::New));
    assert_eq!(
        bench.view.select_folder(2),
        place(ImportPlace::Folder(folder_id(3)))
    );
    assert_eq!(bench.view.select_folder(9), [] as [Effect; 0]);
    assert_eq!(
        bench.view.select_account(1),
        [send(ImportCommand::Account(bench.home.id))]
    );
    assert_eq!(bench.view.select_account(2), [] as [Effect; 0]);

    // The new folder keeps its name in the menu while another is chosen.
    let mut step = bench.place(YES);
    step.place = ImportPlace::Folder(folder_id(3));
    step.folder = "Travel".to_owned();
    bench
        .view
        .apply(&dialog(ImportDialog::Where(Box::new(step))));
    let face = bench.face();
    assert_eq!(
        (face.folder, face.folders[0].as_str(), face.text.as_str()),
        (2, "Imported from old-mail", "")
    );
}

#[test]
fn what_stands_in_the_way_is_told_before_it_begins() {
    let mut bench = bench();
    let show = |bench: &mut Bench, change: &dyn Fn(&mut ImportWhere), takes: TakesImports| {
        let mut step = bench.place(takes);
        change(&mut step);
        bench
            .view
            .apply(&dialog(ImportDialog::Where(Box::new(step))));
        bench.face()
    };
    let daily = TakesImports::Yes {
        room: None,
        a_day: Some(450_000_000),
        asks_first: true,
        can_take_out: false,
    };
    let face = show(&mut bench, &|step| step.days = Some(100), daily);
    assert_eq!(face.notes[0].title, "This takes about 100 days");
    assert_eq!(face.notes[0].act, Some((act::BACK, "Choose fewer folders")));
    assert!(
        face.notes[1]
            .text
            .ends_with("To undo it, delete the new folder.")
    );

    let face = show(&mut bench, &|step| step.is_outlook = true, YES);
    assert_eq!(face.notes[0].title, "Close Outlook first");

    let face = show(&mut bench, &|step| step.is_starting = true, YES);
    assert!(face.is_starting && face.buttons.iter().all(|button| !button.enabled));
    assert_eq!(face.buttons[0].text, "Starting…");

    for (trouble, can_start) in [
        (ImportTrouble::Nothing, false),
        (ImportTrouble::FolderGone, false),
        (
            ImportTrouble::DiskFull {
                needed: 2 * GB,
                free: GB,
            },
            false,
        ),
        (ImportTrouble::AccountFull { free: GB }, true),
    ] {
        let face = show(&mut bench, &|step| step.trouble = Some(trouble), YES);
        assert_eq!(face.buttons[0].enabled, can_start, "{trouble:?}");
    }

    for (takes, said) in [
        (TakesImports::Asking, None),
        (
            TakesImports::NotNow(ImportNotNow::Offline),
            Some("You're offline, so my-mail can't ask Work whether old mail can come in."),
        ),
        (
            TakesImports::NotNow(ImportNotNow::SignIn),
            Some(
                "my-mail can't sign in to Work just now, so it can't ask whether old mail can come in.",
            ),
        ),
        (
            TakesImports::NotNow(ImportNotNow::NoAnswer),
            Some("Work didn't answer just now. Try again later, or choose another account."),
        ),
    ] {
        let face = show(&mut bench, &|_| {}, takes);
        assert!(!face.buttons[0].enabled && face.problem.is_empty());
        assert_eq!(face.notes.first().map(|note| note.text.as_str()), said);
    }
    let face = show(
        &mut bench,
        &|_| {},
        TakesImports::Blocked("LOGINDISABLED".to_owned()),
    );
    assert_eq!(
        face.problem,
        "Your organisation doesn't allow bringing in old mail"
    );
    let home = bench.home.id;
    let blocked = |step: &mut ImportWhere| {
        step.account = Some(home);
        step.accounts[1].takes = TakesImports::Blocked(String::new());
    };
    assert_eq!(show(&mut bench, &blocked, YES).problem, words::NOT_LET_IN);
    let face = show(
        &mut bench,
        &|step| step.account = None,
        TakesImports::Asking,
    );
    assert_eq!((face.account, face.folders.len()), (-1, 1));
}

fn shelf(shelf: u32, name: &str, kind: ImportKind, count: u64, is_wanted: bool) -> ImportShelfRow {
    ImportShelfRow {
        shelf,
        name: FolderName::new(name),
        kind,
        count,
        is_wanted,
    }
}

#[test]
fn calendars_and_contacts_stand_below_the_folders() {
    let mut bench = bench();
    let with = |mut dialog: ImportDialog, own: Vec<ImportShelfRow>| {
        if let ImportDialog::What { shelves, .. } = &mut dialog {
            *shelves = own;
        }
        dialog
    };
    let own = vec![
        shelf(3, "Rowing", ImportKind::Calendar, 1_204, true),
        shelf(4, "", ImportKind::Calendar, 1, false),
        shelf(5, "", ImportKind::Contacts, 312, true),
    ];
    bench.view.apply(&dialog(with(what(10, 0), own)));
    assert!(bench.face().buttons[0].enabled, "events are chosen");
    let list = bench.list(Shown::Folders);
    let said: Vec<_> = (list.iter())
        .map(|row| (row.sign, row.text.as_str(), row.note.as_str(), row.value))
        .collect();
    assert_eq!(
        said[2..],
        [
            ("calendar", "Rowing", "1,204 events", 2),
            ("calendar", "Calendar", "1 event", 0),
            ("people", "Contacts", "312", 2)
        ]
    );
    assert_eq!(said[0].0, "folder");
    assert_eq!(list[4].spoken, "Contacts, 312 contacts");
    let want = |shelf, is_wanted| [send(ImportCommand::WantShelf { shelf, is_wanted })];
    assert_eq!(bench.view.want(2), want(3, false));
    assert_eq!(bench.view.want(3), want(4, true));
    assert_eq!(bench.view.want(5), [] as [Effect; 0]);

    // One that is empty is nothing to bring in.
    let empty = vec![shelf(3, "", ImportKind::Calendar, 0, true)];
    bench.view.apply(&dialog(with(what(0, 0), empty)));
    let face = bench.face();
    assert!(!face.buttons[0].enabled);
    assert_eq!(face.text, "", "no messages, no years, no size");
}

fn things(name: &str, chosen: u64, there: u64) -> ImportThings {
    ImportThings {
        name: name.to_owned(),
        is_there: true,
        chosen,
        result: ImportResult {
            there,
            ..ImportResult::default()
        },
        stays: None,
    }
}

#[test]
fn where_to_says_where_each_kind_goes() {
    let mut bench = bench();
    let show = |bench: &mut Bench, change: &dyn Fn(&mut ImportWhere)| {
        let mut step = bench.place(YES);
        step.events = 1_204;
        step.contacts = 312;
        step.accounts[0].events = Some(TakesThings::Yes {
            without_guests: true,
            without_groups: false,
        });
        step.accounts[0].contacts = Some(TakesThings::Yes {
            without_guests: false,
            without_groups: false,
        });
        change(&mut step);
        bench
            .view
            .apply(&dialog(ImportDialog::Where(Box::new(step))));
        bench.face()
    };
    let into =
        |face: &Face| -> Vec<String> { face.places.iter().map(|goes| goes.text.clone()).collect() };
    let face = show(&mut bench, &|_| {});
    assert_eq!(
        into(&face),
        [
            "Mail into the folder “Imported from old-mail”",
            "Events into a new calendar of that name",
            "Contacts into a new group of that name"
        ]
    );
    assert_eq!(texts(&face.notes)[1], words::NOBODY_AT_MICROSOFT);
    assert_eq!(face.buttons[0].text, "Bring in");
    assert!(face.can_go_back);

    // Another folder has another name.
    let face = show(&mut bench, &|step| {
        step.place = ImportPlace::Folder(folder_id(1));
        step.folder = "Inbox".to_owned();
    });
    assert_eq!(
        into(&face)[1],
        "Events into the calendar “Imported from old-mail”"
    );

    // Without mail neither the account's answer about mail nor a folder matters.
    let only = |step: &mut ImportWhere| {
        step.messages = 0;
        step.contacts = 0;
        step.accounts[0].takes = TakesImports::Blocked(String::new());
        step.accounts[0].contacts = None;
    };
    let face = show(&mut bench, &only);
    assert_eq!(
        into(&face),
        ["Events into the calendar “Imported from old-mail”"]
    );
    assert!(face.folders.is_empty() && face.folder == -1);
    assert_eq!(
        (face.text.as_str(), face.message.as_str(), face.problem),
        ("", "", "")
    );
    assert!(face.buttons[0].enabled);
    let face = show(&mut bench, &|step| {
        only(step);
        step.trouble = Some(ImportTrouble::Nothing);
    });
    assert!(!face.buttons[0].enabled);
    let face = show(&mut bench, &|step| {
        only(step);
        step.account = None;
    });
    assert!(!face.buttons[0].enabled && face.places.is_empty());
}

#[test]
fn an_account_without_groups_takes_contacts_into_its_address_book() {
    let mut bench = bench();
    let mut step = bench.place(YES);
    step.contacts = 312;
    step.accounts[0].contacts = Some(TakesThings::Yes {
        without_guests: false,
        without_groups: true,
    });
    bench
        .view
        .apply(&dialog(ImportDialog::Where(Box::new(step))));
    let places = bench.face().places;
    let texts: Vec<&str> = places.iter().map(|goes| goes.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Mail into the folder “Imported from old-mail”",
            "Contacts into your address book"
        ]
    );
}

/// What the account says about the events stands under it.
#[test]
fn where_to_says_what_the_account_does_not_take() {
    let mut bench = bench();
    let show = |bench: &mut Bench, change: &dyn Fn(&mut ImportWhere)| {
        let mut step = bench.place(YES);
        step.events = 1_204;
        step.contacts = 312;
        step.accounts[0].events = Some(TakesThings::Yes {
            without_guests: true,
            without_groups: false,
        });
        step.accounts[0].contacts = Some(TakesThings::Yes {
            without_guests: false,
            without_groups: false,
        });
        change(&mut step);
        bench
            .view
            .apply(&dialog(ImportDialog::Where(Box::new(step))));
        bench.face()
    };
    for (takes, note, goes) in [
        (TakesThings::Asking, None, 3),
        (
            TakesThings::NotNow,
            Some("my-mail couldn't ask Work whether it takes events just now."),
            3,
        ),
        (
            TakesThings::No,
            Some("Work has no place for events. They stay in your file."),
            2,
        ),
        (
            TakesThings::Yes {
                without_guests: false,
                without_groups: false,
            },
            Some(words::NOBODY),
            3,
        ),
    ] {
        let face = show(&mut bench, &|step| step.accounts[0].events = Some(takes));
        assert_eq!(texts(&face.notes).get(1).copied(), note, "{takes:?}");
        assert_eq!(face.places.len(), goes, "{takes:?}");
        // Whether something has to be allowed first is not known yet.
        let is_known = takes != TakesThings::Asking;
        assert_eq!(face.buttons[0].enabled, is_known, "{takes:?}");
    }
    let face = show(&mut bench, &|step| {
        step.accounts[0].contacts = Some(TakesThings::AsksFirst);
    });
    assert!(face.buttons[0].enabled, "the browser asks then");
    assert_eq!(face.places.len(), 3);
    // A group is promised only by an account that said it has them.
    for (takes, goes) in [
        (TakesThings::Asking, 2),
        (TakesThings::NotNow, 2),
        (TakesThings::No, 2),
        (
            TakesThings::Yes {
                without_guests: false,
                without_groups: true,
            },
            3,
        ),
        (
            TakesThings::Yes {
                without_guests: false,
                without_groups: false,
            },
            3,
        ),
    ] {
        let face = show(&mut bench, &|step| {
            step.accounts[0].contacts = Some(takes);
        });
        assert_eq!(face.places.len(), goes, "{takes:?}");
    }
    let nowhere = |step: &mut ImportWhere| {
        step.messages = 0;
        step.accounts[0].events = Some(TakesThings::No);
        step.accounts[0].contacts = Some(TakesThings::No);
    };
    let face = show(&mut bench, &nowhere);
    assert_eq!(
        texts(&face.notes),
        ["Work has no place for events or contacts. They stay in your file."]
    );
    assert!(!face.buttons[0].enabled, "nothing would come in");
    let face = show(&mut bench, &|step| {
        step.accounts[0].events = None;
        step.accounts[0].contacts = None;
    });
    assert!(face.places.is_empty(), "the folder's own field says it");
}

#[test]
fn a_row_counts_events_and_contacts_too() {
    let mut bench = bench();
    let mut row = bench.row(ImportState::Running, None);
    row.messages = 1_000;
    row.result.there = 100;
    row.events = Some(things("Imported from old-mail", 600, 600));
    row.contacts = Some(things("", 400, 300));
    assert_eq!(bench.standing(row.clone()).0, "100 of 1,000 messages");
    assert!((bench.list(Shown::Rows)[0].progress - 0.5).abs() < 1e-9);
    assert_eq!(bench.view.status(), "Bringing in mail · 50%");

    // Alone, what comes in just now is counted.
    row.messages = 0;
    row.result = ImportResult::default();
    assert_eq!(bench.standing(row.clone()).0, "300 of 400 contacts");
    assert_eq!(bench.view.status(), "Bringing in events · 90%");
    row.events = Some(things("", 600, 20));
    assert_eq!(bench.standing(row.clone()).0, "20 of 600 events");
    row.events = None;
    row.contacts = Some(things("", 400, 400));
    assert_eq!(bench.standing(row.clone()).0, "400 of 400 contacts");
    assert_eq!(bench.view.status(), "Bringing in contacts · 100%");

    row.events = Some(things("Imported from old-mail", 600, 600));
    row.state = ImportState::Done;
    row.ended = Some(Timestamp::from_unix_millis(NOW));
    assert_eq!(
        bench.standing(row.clone()),
        (
            "17 December · 600 events, 400 contacts".to_owned(),
            false,
            vec![act::SHOW]
        ),
        "there is no folder to open"
    );
    if let Some(events) = &mut row.events {
        events.result.failed = 3;
    }
    assert_eq!(
        bench.standing(row.clone()).0,
        "17 December · 600 events, 400 contacts, 3 didn't come in"
    );
    row.state = ImportState::Stopped;
    assert_eq!(
        bench.standing(row.clone()).0,
        "Stopped. 600 events and 400 contacts are in; they stay. 3 didn't come in."
    );
    row.state = ImportState::Removing;
    if let Some(contacts) = &mut row.contacts {
        contacts.result.removed = 250;
    }
    assert_eq!(bench.standing(row).0, "Removing · 250 of 1,000");
    assert!((bench.list(Shown::Rows)[0].progress - 0.25).abs() < 1e-9);
}

#[test]
fn a_permission_that_was_not_given_is_told_where_it_was_asked() {
    let mut bench = bench();
    let account = bench.work.id;
    let place = dialog(ImportDialog::Where(Box::new(bench.place(YES))));
    let failed = |failure| Event::SignIn {
        attempt: my_mail_core::SignInAttempt::default(),
        state: SignInState::Failed(failure),
    };
    bench.view.apply(&failed(SignInFailure::Offline {
        retries_when_online: false,
    }));
    bench.view.apply(&place);
    assert_eq!(bench.face().notes.len(), 1, "another's sign-in is not ours");

    bench.view.apply(&dialog(ImportDialog::Asking { account }));
    assert_eq!(bench.face().step, "asking");
    bench.view.apply(&failed(SignInFailure::Offline {
        retries_when_online: false,
    }));
    bench.view.apply(&place);
    assert_eq!(bench.face().notes[0].title, "You're offline");
    assert_eq!(
        bench.view.act(act::START, ParentWindow::none()),
        [send(ImportCommand::Start {
            window: ParentWindow::none()
        })]
    );
    assert_eq!(bench.face().notes.len(), 1);

    let details = String::new();
    for (failure, title) in [
        (
            SignInFailure::Blocked {
                code: 53003,
                summary: String::new(),
                details: details.clone(),
            },
            "Your organisation's rules don't allow signing in from here",
        ),
        (
            SignInFailure::AdminApprovalNeeded {
                client_id: String::new(),
                details,
            },
            "Your organisation needs to approve my-mail first",
        ),
    ] {
        bench.view.apply(&dialog(ImportDialog::Asking { account }));
        bench.view.apply(&failed(failure));
        bench.view.apply(&place);
        assert_eq!(bench.face().notes[0].title, title);
    }

    bench.view.apply(&dialog(ImportDialog::Asking { account }));
    bench.view.apply(&failed(SignInFailure::Cancelled));
    bench.view.apply(&place);
    assert_eq!(bench.face().notes.len(), 1, "who cancels knows it");
}

#[test]
fn imap_that_is_off_has_the_way_for_each_kind() {
    let mut bench = bench();
    let not_allowed = |account| {
        dialog(ImportDialog::NotAllowed {
            account,
            details: "NO AUTHENTICATE failed.".to_owned(),
        })
    };
    bench.view.apply(&not_allowed(bench.work.id));
    let face = bench.face();
    assert_eq!(
        (face.step, face.busy.as_str()),
        ("not-allowed", words::NOTHING_YET)
    );
    assert!(face.steps.is_empty() && face.message.contains("alex.morgan@example.com"));
    assert_eq!(
        ids(&face.buttons),
        [act::COPY, act::START, act::CLOSE, act::BACK]
    );
    assert_eq!(
        bench.view.act(act::COPY, ParentWindow::none()),
        [Effect::Copy(face.message)]
    );
    assert_eq!(
        bench.view.act(act::COPY_DETAILS, ParentWindow::none()),
        [Effect::Copy("NO AUTHENTICATE failed.".to_owned())]
    );

    bench.view.apply(&not_allowed(bench.home.id));
    let face = bench.face();
    assert_eq!((face.steps.len(), face.message.as_str()), (3, ""));
    assert_eq!(face.notes, [] as [Note; 0]);
    assert_eq!(
        bench.view.act(act::OPEN_PAGE, ParentWindow::none()),
        [Effect::OpenLink(words::IMAP_PAGE)]
    );
    bench.view.act(act::START, ParentWindow::none());
    let account = bench.home.id;
    bench.view.apply(&dialog(ImportDialog::Asking { account }));
    bench.view.apply(&not_allowed(account));
    assert_eq!(bench.face().notes[0].title, words::STILL_NOT);
}

#[test]
fn an_import_that_is_blocked_later_opens_the_same_card() {
    let mut bench = bench();
    let blocked = bench.row(ImportState::Waiting, Some(ImportReason::Blocked));
    let (text, warns, buttons) = bench.standing(blocked);
    assert_eq!(text, "Your organisation doesn't allow bringing in old mail");
    assert!(warns);
    assert_eq!(buttons, [act::SHOW_CARD, act::STOP]);
    assert_eq!(
        bench.view.act_on("1", act::SHOW_CARD, ParentWindow::none()),
        [] as [Effect; 0]
    );
    let face = bench.face();
    assert_eq!(
        (face.step, face.busy.as_str()),
        (
            "not-allowed",
            "18,320 of 48,210 messages are in. The rest waits."
        )
    );
    assert_eq!(
        ids(&face.buttons),
        [act::COPY, act::START, act::CLOSE],
        "it has its account"
    );
    assert_eq!(
        bench.view.act(act::START, ParentWindow::none()),
        [send(ImportCommand::GoOn(import(1)))]
    );
    assert_eq!(bench.face().step, "");
    bench.view.act_on("1", act::SHOW_CARD, ParentWindow::none());
    let running = bench.row(ImportState::Running, None);
    bench.standing(running);
    assert_eq!(bench.face().step, "", "it goes on: the card is over");
}

#[test]
fn a_row_says_how_it_stands_and_what_can_be_done() {
    let mut bench = bench();
    let mut running = bench.row(ImportState::Running, None);
    running.left = Some(Duration::from_secs(7_300));
    let (text, warns, buttons) = bench.standing(running);
    assert_eq!(text, "18,320 of 48,210 messages · about 2 hours left");
    assert!(!warns);
    assert_eq!(buttons, [act::PAUSE]);
    let row = bench.list(Shown::Rows).remove(0);
    assert_eq!(
        (row.key.as_str(), row.text.as_str(), row.progress),
        ("1", "old-mail.pst to Work", 0.38)
    );
    assert_eq!(bench.view.status(), "Bringing in mail · 38%");

    for (state, text, buttons) in [
        (
            ImportState::Paused,
            "Paused · 18,320 of 48,210 messages",
            &[act::GO_ON, act::STOP][..],
        ),
        (
            ImportState::Queued,
            "18,320 of 48,210 messages",
            &[act::STOP],
        ),
        (
            ImportState::Checking,
            "Everything is sent · counting at Microsoft whether all of it arrived",
            &[],
        ),
        (
            ImportState::Stopping,
            "Stopping · 18,320 of 48,210 messages",
            &[],
        ),
        (
            ImportState::Stopped,
            "Stopped. 18,320 messages are in; they stay.",
            &[act::SHOW, act::OPEN_FOLDER],
        ),
        (ImportState::Removing, "Removing · 0 of 18,320", &[]),
    ] {
        let row = bench.row(state, None);
        assert_eq!(
            bench.standing(row),
            (text.to_owned(), false, buttons.to_vec())
        );
    }
    assert_eq!(bench.view.status(), "");
    let mut queued = bench.row(ImportState::Queued, None);
    queued.after = Some(name("first.mbox"));
    assert_eq!(bench.standing(queued).0, "Comes after first.mbox");
    let offline = bench.row(ImportState::Queued, Some(ImportReason::Offline));
    assert_eq!(bench.standing(offline).0, "Waiting for a connection");
}

#[test]
fn what_an_import_waits_for_has_its_way_on() {
    let mut bench = bench();
    let own = [act::PAUSE];
    let both = [act::GO_ON, act::STOP];
    for (reason, begins, warns, buttons) in [
        (
            ImportReason::Offline,
            "Waiting for a connection",
            false,
            &own[..],
        ),
        (
            ImportReason::Busy,
            "Microsoft is busy · goes on at 10:40",
            false,
            &own,
        ),
        (
            ImportReason::Daily,
            "Today's 450 MB at Microsoft are used · goes on at 10:40",
            false,
            &own,
        ),
        (ImportReason::Disk, "Less than 2 GB are free", true, &own),
        (
            ImportReason::FileInUse,
            "old-mail.pst is open in another program.",
            false,
            &own,
        ),
        (
            ImportReason::SignIn,
            "Waits until you sign in again",
            false,
            &[act::SIGN_IN],
        ),
        (
            ImportReason::Permission,
            "Waits for your permission",
            false,
            &[act::ALLOW, act::STOP],
        ),
        (
            ImportReason::ServerFull,
            "Work is full. 18,320 messages are in, 29,890 wait.",
            true,
            &both,
        ),
        (
            ImportReason::FolderGone,
            "It was deleted or renamed in another program. 18,320 messages were in it, 29,890 wait.",
            true,
            &[act::NEW_FOLDER, act::STOP],
        ),
        (
            ImportReason::FileChanged,
            "Another program wrote into it",
            true,
            &[act::LOOK_AGAIN, act::STOP],
        ),
        (
            ImportReason::FileMissing,
            "old-mail.pst was moved",
            true,
            &[act::FILES, act::FOLDER, act::STOP],
        ),
        (
            ImportReason::Password,
            "Waits for the password",
            false,
            &[act::PASSWORD],
        ),
        (
            ImportReason::NoReader,
            "Outlook files can't be read",
            true,
            &both,
        ),
        (
            ImportReason::Refusing,
            "Microsoft isn't taking the messages just now · 18,320 of 48,210 are in",
            true,
            &both,
        ),
        (
            ImportReason::FileUnreadable,
            "old-mail.pst can't be read right now. Is the drive it is on still connected?",
            true,
            &both,
        ),
    ] {
        let mut row = bench.row(ImportState::Waiting, Some(reason));
        row.until = Some(Timestamp::from_unix_millis(NOW + 40 * 60_000));
        let (text, is_warning, offered) = bench.standing(row);
        assert!(text.starts_with(begins), "{reason:?}: {text}");
        assert_eq!((is_warning, &offered[..]), (warns, buttons), "{reason:?}");
    }
}

/// Only what needs a decision stands in a box, with a title of its own.
#[test]
fn a_decision_has_a_title_of_its_own() {
    let mut bench = bench();
    for (reason, title, is_boxed) in [
        (
            ImportReason::FolderGone,
            "The folder “Imported from old-mail” is gone",
            true,
        ),
        (ImportReason::FileChanged, "old-mail.pst has changed", true),
        (ImportReason::ServerFull, "old-mail.pst to Work", false),
    ] {
        let waiting = bench.row(ImportState::Waiting, Some(reason));
        bench.standing(waiting);
        let row = bench.list(Shown::Rows).remove(0);
        assert_eq!((row.text.as_str(), row.boxed), (title, is_boxed));
    }
}

/// Nothing is proposed: why, is said once all of them have answered.
#[test]
fn it_is_said_when_no_account_can_take_it() {
    let mut bench = bench();
    let blocked = || TakesImports::Blocked(String::new());
    let not_now = || TakesImports::NotNow(ImportNotNow::Offline);
    let (no, later, asking) = (TakesThings::No, TakesThings::NotNow, TakesThings::Asking);
    for (messages, takes, events, said) in [
        (
            3,
            [blocked(), blocked()],
            [None; 2],
            Some(words::NO_ACCOUNT),
        ),
        (3, [blocked(), not_now()], [None; 2], Some(words::NOT_ASKED)),
        (3, [blocked(), TakesImports::Asking], [None; 2], None),
        // Without mail only the events count.
        (
            0,
            [YES, TakesImports::Asking],
            [Some(no); 2],
            Some(words::NO_ACCOUNT),
        ),
        (
            0,
            [YES, YES],
            [Some(no), Some(later)],
            Some(words::NOT_ASKED),
        ),
        (0, [YES, YES], [Some(no), Some(asking)], None),
    ] {
        let mut step = bench.place(YES);
        step.account = None;
        step.messages = messages;
        for (target, (takes, events)) in step.accounts.iter_mut().zip(takes.into_iter().zip(events))
        {
            target.takes = takes;
            target.events = events;
        }
        let shown = format!("{step:?}");
        bench
            .view
            .apply(&dialog(ImportDialog::Where(Box::new(step))));
        let face = bench.face();
        assert_eq!(
            face.notes.first().map(|note| note.text.as_str()),
            said,
            "{shown}"
        );
        assert!(!face.buttons[0].enabled);
    }
}

#[test]
fn stopping_and_refusing_are_told() {
    let mut bench = bench();
    let stopping = bench.row(ImportState::Stopping, None);
    assert_eq!(
        bench.standing(stopping).0,
        "Stopping · 18,320 of 48,210 messages"
    );
    let mut row = bench.row(ImportState::Waiting, Some(ImportReason::Refusing));
    row.result.failed = 3;
    row.result.unsure = 20;
    assert_eq!(
        bench.standing(row.clone()).0,
        "Microsoft isn't taking the messages just now · 18,320 of 48,210 are in, 3 didn't come in · my-mail isn't sure whether 20 messages arrived"
    );
    // The events come first, and then the contacts.
    row.contacts = Some(things("", 400, 1));
    assert_eq!(
        bench.standing(row.clone()).0,
        "Microsoft isn't taking the contacts just now · 1 of 400 is in"
    );
    row.events = Some(things("", 600, 20));
    assert_eq!(
        bench.standing(row).0,
        "Microsoft isn't taking the events just now · 20 of 600 are in"
    );
}

#[test]
fn a_waiting_row_says_which_day_and_which_microsoft() {
    let mut bench = bench();
    let mut row = bench.row(ImportState::Waiting, Some(ImportReason::Daily));
    row.until = Some(Timestamp::from_unix_millis(NOW + 24 * 60 * 60_000));
    assert!(
        bench
            .standing(row)
            .0
            .ends_with("· goes on tomorrow at 10:00")
    );
    let personal = ImportRow {
        account: bench.home.id,
        ..bench.row(ImportState::Waiting, Some(ImportReason::Blocked))
    };
    assert_eq!(
        bench.standing(personal).0,
        "Outlook.com no longer lets my-mail bring in mail"
    );
}

#[test]
fn every_button_of_a_row_does_something() {
    let mut bench = bench();
    let row = bench.row(ImportState::Waiting, None);
    let work = bench.work.id;
    bench.view.apply(&rows(vec![row]));
    let mut press = |id| bench.view.act_on("1", id, ParentWindow::none());
    for (id, command) in [
        (act::PAUSE, ImportCommand::Pause(import(1))),
        (act::GO_ON, ImportCommand::GoOn(import(1))),
        (act::STOP, ImportCommand::Stop(import(1))),
        (act::NEW_FOLDER, ImportCommand::NewFolder(import(1))),
        (act::LOOK_AGAIN, ImportCommand::LookAgain(import(1))),
        (act::PASSWORD, ImportCommand::AskPassword(import(1))),
        (act::SHOW, ImportCommand::ShowResult(import(1))),
    ] {
        assert_eq!(press(id), [send(command)]);
    }
    assert_eq!(press(act::OPEN_FOLDER), [Effect::Open(folder_id(4))]);
    assert_eq!(press(act::SIGN_IN), [Effect::SignIn(work)]);
    let shown = Effect::Send(Command::Permission(PermissionCommand::Show {
        account: work,
    }));
    assert_eq!(press(act::ALLOW), [shown]);
    assert_eq!(press("something else"), [] as [Effect; 0]);
    let asked = press(act::FILES);
    let [Effect::Send(Command::ChooseFile { request, .. })] = asked[..] else {
        panic!("{asked:?}");
    };
    let paths = vec![PathBuf::from("there.pst")];
    let chosen = Event::FileChosen {
        request,
        chosen: Chosen::Files(paths.clone()),
    };
    assert_eq!(
        bench.view.apply(&chosen),
        [send(ImportCommand::ChooseAgain {
            import: import(1),
            paths
        })]
    );
    assert!(
        bench
            .view
            .act_on("2", act::STOP, ParentWindow::none())
            .is_empty(),
        "no such row"
    );
}

/// What is asked for is what the import brings and the account has not given; it goes on once that is there, once.
#[test]
fn a_row_asks_for_the_permission_that_is_missing() {
    let nothing = [] as [Effect; 0];
    for (has_mail, needed, asked) in [
        (true, vec![Permission::OldMail], Some(Permission::OldMail)),
        (
            true,
            vec![Permission::Contacts, Permission::OldMail],
            Some(Permission::OldMail),
        ),
        (true, vec![Permission::Contacts], Some(Permission::Contacts)),
        (
            false,
            vec![Permission::OldMail, Permission::Contacts],
            Some(Permission::Contacts),
        ),
        // The directory is nothing an import needs.
        (true, vec![Permission::Directory], None),
    ] {
        let mut bench = bench();
        let mut row = bench.row(ImportState::Waiting, Some(ImportReason::Permission));
        row.contacts = Some(things("Imported", 3, 0));
        if !has_mail {
            row.messages = 0;
        }
        let work = bench.work.id;
        bench.view.apply(&rows(vec![row]));
        let none = |_| false;
        assert_eq!(bench.view.permitted(work, none), nothing, "nobody asked");
        bench.view.act_on("1", act::ALLOW, ParentWindow::none());
        assert_eq!(bench.view.permitted(bench.home.id, none), nothing);
        let on = [send(ImportCommand::GoOn(import(1)))];
        let is_needed = |own| needed.contains(&own);
        if let Some(asked) = asked {
            let ask = [Effect::Permission(work, asked)];
            assert_eq!(bench.view.permitted(work, is_needed), ask);
            assert_eq!(bench.view.permitted(work, is_needed), nothing, "asked once");
            assert_eq!(bench.view.permitted(work, |own| own != asked), on);
        } else {
            assert_eq!(bench.view.permitted(work, is_needed), on);
        }
        assert_eq!(bench.view.permitted(work, none), nothing);
    }
    for own in [
        Permission::OldMail,
        Permission::Calendars,
        Permission::Contacts,
    ] {
        assert_eq!(words::permission(words::permission_name(own)), Some(own));
    }
    assert_eq!(words::permission("directory"), None);
}

#[test]
fn the_folder_is_opened_as_soon_as_it_is_known() {
    let mut bench = bench();
    let folders = || {
        vec![
            folder(4, "Imported from old-mail", FolderRole::Regular, 0),
            folder(5, "Imported from old-mail", FolderRole::Regular, 0),
        ]
    };
    let mut row = bench.row(ImportState::Stopped, None);
    row.folder_id = None;
    assert_eq!(bench.standing(row.clone()).2, [act::SHOW]);
    bench
        .view
        .apply(&dialog(ImportDialog::Result(Box::new(row.clone()))));
    assert_eq!(ids(&bench.face().buttons), [act::CLOSE]);
    // The list of folders has it by now: which one it is, only the core can say.
    let came = tree(&bench.work, folders());
    assert_eq!(bench.view.apply(&came), [send(ImportCommand::Query)]);
    let others = tree(&bench.home, folders());
    assert_eq!(bench.view.apply(&others), [] as [Effect; 0]);

    row.folder_id = Some(folder_id(5));
    let known = bench.standing(row.clone()).2;
    assert_eq!(known, [act::SHOW, act::OPEN_FOLDER]);
    assert_eq!(
        ids(&bench.face().buttons),
        [act::OPEN_FOLDER, act::CLOSE],
        "in the open result too"
    );
    assert_eq!(bench.view.apply(&came), [] as [Effect; 0]);
    row.folder_id = Some(folder_id(9));
    assert_eq!(bench.standing(row).2, [act::SHOW], "it is gone");
}

fn loss(id: i64, kind: ImportLossKind, is_loss: bool) -> ImportLossRow {
    ImportLossRow {
        title: None,
        id,
        kind,
        folder: Some(FolderName::new("Inbox")),
        date: None,
        name: None,
        count: None,
        is_one: true,
        is_loss,
        server: None,
    }
}

/// One that ended with 20 that didn't come in.
fn ended(bench: &Bench) -> ImportRow {
    let mut row = bench.row(ImportState::Done, None);
    row.result = ImportResult {
        there: 48_190,
        failed: 20,
        ..ImportResult::default()
    };
    row.losses = 3;
    row.can_remove = true;
    row.ended = Some(Timestamp::from_unix_millis(NOW));
    row
}

fn ask_after(after: i64) -> [Effect; 1] {
    [send(ImportCommand::Losses {
        import: import(1),
        after,
    })]
}

#[test]
fn the_result_says_what_came_in_before_its_list_is_read() {
    let mut bench = bench();
    let row = ended(&bench);
    assert_eq!(
        bench.standing(row.clone()),
        (
            "17 December · 48,190 messages, 20 didn't come in".to_owned(),
            true,
            vec![act::SHOW]
        )
    );
    assert_eq!(
        bench
            .view
            .apply(&dialog(ImportDialog::Result(Box::new(row.clone())))),
        ask_after(0)
    );
    assert!(
        bench
            .view
            .apply(&dialog(ImportDialog::Result(Box::new(row.clone()))))
            .is_empty(),
        "asked once"
    );
    let face = bench.face();
    assert_eq!(face.title, "old-mail.pst is in");
    assert_eq!(
        face.lines[1].text, "20 didn't come in.",
        "the reasons are not all read yet"
    );
    assert_eq!(
        ids(&face.buttons),
        [act::OPEN_FOLDER, act::SAVE_LIST, act::CLOSE]
    );
    assert_eq!(
        face.notes[0].text,
        "Until 16 January you can take out what came in."
    );
}

#[test]
fn the_result_reads_its_list_as_it_is_looked_at() {
    let mut bench = bench();
    let row = ended(&bench);
    bench.standing(row.clone());
    bench
        .view
        .apply(&dialog(ImportDialog::Result(Box::new(row))));
    let told = |import, after, rows, is_all| {
        Event::Import(ImportEvent::Losses {
            import,
            after,
            rows,
            is_all,
        })
    };
    bench.view.apply(&told(
        import(2),
        0,
        vec![loss(1, ImportLossKind::Damaged, true)],
        true,
    ));
    assert!(bench.list(Shown::Losses).is_empty(), "another's list");
    bench.view.apply(&told(
        import(1),
        0,
        vec![
            loss(1, ImportLossKind::Damaged, true),
            loss(4, ImportLossKind::Labels, false),
        ],
        false,
    ));
    assert_eq!(bench.view.more_losses(), ask_after(4));
    bench.view.apply(&told(
        import(1),
        0,
        vec![loss(1, ImportLossKind::Damaged, true)],
        false,
    ));
    bench.view.apply(&told(
        import(1),
        4,
        vec![loss(9, ImportLossKind::TooSlow, true)],
        true,
    ));
    assert_eq!(bench.view.more_losses(), [] as [Effect; 0]);
    let list = bench.list(Shown::Losses);
    let keys: Vec<&str> = list.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys, ["1", "9", "noticed", "4"]);
    assert!(list[2].heading && list[2].text == "Not missing, only noticed");
    let lines = bench.face().lines;
    assert_eq!(
        lines[1].text,
        "1 had more than one label. It is in the folder of the first one."
    );
    assert_eq!(
        lines[2].text,
        "1 couldn't be read. The file is damaged at this place."
    );
    assert_eq!(lines[3].text, "18 didn't come in.");
    assert_eq!(
        lines[4].text,
        "1 didn't come in. The connection was too slow for it."
    );
}

#[test]
fn the_list_can_be_saved_and_the_folder_opened() {
    let mut bench = bench();
    let mut row = bench.row(ImportState::Done, None);
    row.losses = 1;
    bench.view.apply(&rows(vec![row.clone()]));
    bench
        .view
        .apply(&dialog(ImportDialog::Result(Box::new(row))));
    let asked = bench.view.act(act::SAVE_LIST, ParentWindow::none());
    let [
        Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::SaveAs(name),
            ..
        }),
    ] = &asked[..]
    else {
        panic!("{asked:?}");
    };
    assert_eq!(name.as_str(), "What is missing from old-mail.txt");
    let to = PathBuf::from("list.txt");
    let chosen = Event::FileChosen {
        request: *request,
        chosen: Chosen::Path(to.clone()),
    };
    assert_eq!(
        bench.view.apply(&chosen),
        [send(ImportCommand::SaveLosses {
            import: import(1),
            to
        })]
    );
    let saved = bench.view.apply(&Event::Import(ImportEvent::ListSaved {
        import: import(1),
        result: Ok(()),
    }));
    assert!(
        matches!(&saved[..], [Effect::Tell(notice)] if notice.text == "The list is saved." && !notice.error)
    );
    assert_eq!(
        bench.view.act(act::OPEN_FOLDER, ParentWindow::none()),
        [send(ImportCommand::Dismiss), Effect::Open(folder_id(4))]
    );
}

#[test]
fn taking_out_is_asked_about_first() {
    let mut bench = bench();
    let mut row = bench.row(ImportState::Done, None);
    row.can_remove = true;
    row.result.unnamed = 5;
    bench.view.apply(&rows(vec![row.clone()]));
    bench
        .view
        .apply(&dialog(ImportDialog::Result(Box::new(row.clone()))));
    assert_eq!(bench.face().question, "");
    assert_eq!(
        bench.view.act(act::REMOVE, ParentWindow::none()),
        [] as [Effect; 0]
    );
    let question = bench.face().question;
    assert!(
        question.starts_with("18,315 messages from old-mail.pst are deleted in Work for good."),
        "{question}"
    );
    assert_eq!(bench.view.answered(false), [] as [Effect; 0]);
    assert_eq!(bench.face().question, "");
    bench.view.act(act::REMOVE, ParentWindow::none());
    assert_eq!(
        bench.view.answered(true),
        [
            send(ImportCommand::Remove(import(1))),
            send(ImportCommand::Dismiss)
        ]
    );
    assert_eq!(bench.view.answered(true), [] as [Effect; 0]);

    let mail = account(AccountKind::Gmail, "alex@example.net");
    bench.view.apply(&Event::Accounts(vec![mail.clone()]));
    bench.view.apply(&tree(
        &mail,
        vec![folder(8, "Bin", FolderRole::DeletedItems, 0)],
    ));
    row.account = mail.id;
    bench.view.apply(&rows(vec![row.clone()]));
    bench
        .view
        .apply(&dialog(ImportDialog::Result(Box::new(row))));
    bench.view.act(act::REMOVE, ParentWindow::none());
    assert!(bench.face().question.contains(" go to Bin in "));
    bench.view.apply(&closed());
    assert_eq!(bench.face().question, "");
}

#[test]
fn a_few_messages_dropped_on_a_folder_come_in_by_themselves() {
    let mut bench = bench();
    let files = || vec![PathBuf::from("a.eml")];
    assert!(
        bench.view.drop_on(files(), folder_id(2)).is_empty(),
        "not into the drafts"
    );
    assert_eq!(
        bench.view.drop_on(Vec::new(), folder_id(3)),
        [] as [Effect; 0]
    );
    assert_eq!(
        bench.view.drop_on(files(), folder_id(3)),
        [send(ImportCommand::Take {
            paths: files(),
            into: Some(folder_id(3))
        })]
    );
    let looking = ImportDialog::Looking {
        name: name("a.eml"),
        is_again: false,
        done: 0,
        of: 0,
    };
    assert_eq!(bench.view.apply(&dialog(looking)), [] as [Effect; 0]);
    assert_eq!(bench.face().step, "", "no dialog for so little");
    assert_eq!(
        bench.view.apply(&dialog(about("a.eml", what(3, 3)))),
        [send(ImportCommand::Continue)]
    );
    let asking = bench.place(TakesImports::Asking);
    assert_eq!(
        bench.view.apply(&dialog(about(
            "a.eml",
            ImportDialog::Where(Box::new(asking))
        ))),
        [] as [Effect; 0]
    );
    let mut ready = bench.place(YES);
    ready.place = ImportPlace::Folder(folder_id(3));
    let event = dialog(about("a.eml", ImportDialog::Where(Box::new(ready))));
    let start = [send(ImportCommand::Start {
        window: ParentWindow::none(),
    })];
    assert_eq!(bench.view.apply(&event), start);
    assert_eq!(bench.face().step, "");
    assert!(bench.view.apply(&event).is_empty(), "it did not begin");
    assert_eq!(bench.face().step, "where", "so the user sees why");
}

#[test]
fn many_dropped_messages_go_through_the_dialog() {
    let mut bench = bench();
    for dropped in [what(101, 101), what(10, 8)] {
        bench
            .view
            .drop_on(vec![PathBuf::from("a.mbox")], folder_id(3));
        assert_eq!(
            bench.view.apply(&dialog(about("a.mbox", dropped))),
            [] as [Effect; 0]
        );
        assert_eq!(bench.face().step, "what");
    }
    bench
        .view
        .drop_on(vec![PathBuf::from("a.mbox")], folder_id(3));
    let refused = ImportDialog::Refused {
        name: name("a.mbox"),
        why: ImportRefusal::Empty,
        details: None,
    };
    bench.view.apply(&dialog(refused));
    assert_eq!(
        (bench.face().step, bench.face().text.as_str()),
        ("refused", "a.mbox has no mail, events or contacts in it.")
    );
}

#[test]
fn a_packed_file_leads_to_its_folder() {
    let mut bench = bench();
    let refused = ImportDialog::Refused {
        name: name("takeout.zip"),
        why: ImportRefusal::Packed,
        details: Some("PK".to_owned()),
    };
    bench.view.apply(&dialog(refused));
    let face = bench.face();
    assert_eq!(
        (ids(&face.buttons), face.details.as_str()),
        (vec![act::FOLDER, act::CLOSE], "PK")
    );
}

#[test]
fn a_removed_import_says_that_its_calendar_stays() {
    let mut bench = bench();
    let mut row = bench.row(ImportState::Removed, None);
    row.ended = Some(Timestamp::from_unix_millis(NOW));
    (row.messages, row.result) = (0, ImportResult::default());
    let mut events = things("Imported from club", 3, 3);
    events.result.removed = 3;
    row.events = Some(events);
    let (text, warns, buttons) = bench.standing(row.clone());
    assert!(
        text.starts_with("Removed on ") && !text.contains(" · "),
        "{text}"
    );
    assert_eq!((warns, buttons), (false, vec![]));
    for (stays, says, is_warning) in [
        (
            ImportStays::InUse,
            " · the calendar “Imported from club” stays: something of yours is in it",
            false,
        ),
        (
            ImportStays::NotDeleted,
            " · the calendar “Imported from club” may still be there: my-mail couldn't delete it",
            true,
        ),
    ] {
        row.events.as_mut().unwrap().stays = Some(stays);
        let (text, warns, _) = bench.standing(row.clone());
        assert!(text.ends_with(says), "{text}");
        assert_eq!(warns, is_warning);
    }
}

#[test]
fn quarters_are_announced() {
    let mut bench = bench();
    let row = bench.row(ImportState::Running, None);
    bench.view.apply(&rows(vec![row]));
    let quarter = |import, quarter| Event::Import(ImportEvent::Quarter { import, quarter });
    assert_eq!(
        bench.view.apply(&quarter(import(1), 1)),
        [Effect::Announce("old-mail.pst to Work, 25%".to_owned())]
    );
    assert_eq!(
        bench.view.apply(&quarter(import(1), 4)),
        [Effect::Announce("old-mail.pst is in".to_owned())]
    );
    assert_eq!(bench.view.apply(&quarter(import(2), 1)), [] as [Effect; 0]);
}

#[test]
fn an_account_that_goes_is_told_what_stopped() {
    let mut bench = bench();
    let work = bench.work.id;
    let running = bench.row(ImportState::Running, None);
    let done = ImportRow {
        import: import(2),
        ..bench.row(ImportState::Done, None)
    };
    bench.view.apply(&rows(vec![running, done]));
    assert_eq!(
        bench.view.unfinished(work),
        ["old-mail.pst"],
        "what is in doesn't stop"
    );
    assert_eq!(
        bench.view.unfinished(bench.home.id),
        [] as [std::string::String; 0]
    );
    bench.view.apply(&rows(Vec::new()));
    assert_eq!(
        bench.view.unfinished(work),
        ["old-mail.pst"],
        "for the toast, after its rows are gone"
    );
}

#[test]
fn a_problem_with_the_data_is_told() {
    let mut view = bench().view;
    let told = view.apply(&Event::Import(ImportEvent::Failed(
        "disk I/O error".to_owned(),
    )));
    assert!(
        matches!(&told[..], [Effect::Tell(notice)] if notice.error && !notice.text.contains("I/O"))
    );
}

/// A big file was dropped on a folder and is still looked through, when the user chooses another one with the button.
#[test]
fn files_chosen_after_a_drop_are_asked_about() {
    let mut bench = bench();
    bench
        .view
        .drop_on(vec![PathBuf::from("big.mbox")], folder_id(3));
    let looking = |file: &str| {
        dialog(ImportDialog::Looking {
            name: name(file),
            is_again: false,
            done: 0,
            of: 0,
        })
    };
    bench.view.apply(&looking("big.mbox"));
    let asked = bench.view.act(act::FILES, ParentWindow::none());
    let [Effect::Send(Command::ChooseFile { request, .. })] = asked[..] else {
        panic!("{asked:?}");
    };
    let took = bench.view.apply(&Event::FileChosen {
        request,
        chosen: Chosen::Files(vec![PathBuf::from("elsewhere/big.mbox")]),
    });
    assert!(matches!(
        took[..],
        [Effect::Send(Command::Import(ImportCommand::Take {
            into: None,
            ..
        }))]
    ));
    bench.view.apply(&looking("big.mbox"));
    let next = bench.view.apply(&dialog(about("big.mbox", what(3, 3))));
    let mut ready = bench.place(YES);
    ready.place = ImportPlace::Folder(folder_id(3));
    let last = bench.view.apply(&dialog(about(
        "big.mbox",
        ImportDialog::Where(Box::new(ready)),
    )));
    assert!(
        next.is_empty() && last.is_empty(),
        "it begins without \"Where to?\": {next:?} {last:?}"
    );
}

/// `dialog` about files that are called `file`.
fn about(file: &str, mut dialog: ImportDialog) -> ImportDialog {
    match &mut dialog {
        ImportDialog::Looking { name: own, .. } | ImportDialog::What { name: own, .. } => {
            *own = name(file);
        }
        ImportDialog::Where(step) => step.name = name(file),
        other => panic!("{other:?}"),
    }
    dialog
}

/// What may begin by itself for one piece of work begins no other: whatever comes in its place is asked about, also when it goes into the very
/// folder of the drop, and also when it was begun before the drop and is told late.
#[test]
fn nothing_else_begins_in_place_of_a_drop() {
    let nothing = [] as [Effect; 0];
    let ready = |bench: &Bench| {
        let mut ready = bench.place(YES);
        ready.place = ImportPlace::Folder(folder_id(3));
        ImportDialog::Where(Box::new(ready))
    };
    let drop = |bench: &mut Bench, file: &str| {
        bench.view.drop_on(vec![PathBuf::from(file)], folder_id(3));
    };
    for other in [act::LOOK_AGAIN, act::PASSWORD, act::SHOW] {
        // The same file, even.
        for file in ["old-mail.pst", "a.eml"] {
            let mut bench = bench();
            let row = bench.row(ImportState::Waiting, Some(ImportReason::FileChanged));
            bench.view.apply(&rows(vec![row]));
            drop(&mut bench, file);
            assert_eq!(bench.view.act_on("1", other, ParentWindow::none()).len(), 1);
            assert_eq!(bench.view.apply(&dialog(what(3, 3))), nothing, "{other}");
            assert_eq!(bench.face().step, "what", "{other}: it is asked about");
            let ready = ready(&bench);
            assert_eq!(bench.view.apply(&dialog(ready)), nothing, "{other}");
        }
    }

    // Begun before the drop, and told after it.
    let mut late = bench();
    drop(&mut late, "a.eml");
    assert_eq!(late.view.apply(&dialog(what(3, 3))), nothing);
    let step = ready(&late);
    assert_eq!(late.view.apply(&dialog(step)), nothing);

    // Several files are one piece of work.
    let mut several = bench();
    let paths = vec![PathBuf::from("a.eml"), PathBuf::from("b.eml")];
    several.view.drop_on(paths, folder_id(3));
    let next = several.view.apply(&dialog(about("2 files", what(2, 2))));
    assert_eq!(next, [send(ImportCommand::Continue)]);
    let step = about("2 files", ready(&several));
    assert!(matches!(
        several.view.apply(&dialog(step))[..],
        [Effect::Send(Command::Import(ImportCommand::Start { .. }))]
    ));
}

#[test]
fn only_what_came_in_is_said_to_be_in() {
    let mut bench = bench();
    let mut said = Vec::new();
    for reason in [ImportReason::ServerFull, ImportReason::FolderGone] {
        let mut row = bench.row(ImportState::Waiting, Some(reason));
        row.result.failed = 100;
        row.result.unsure = 10;
        said.push(bench.standing(row).0);
    }
    let mut row = bench.row(ImportState::Waiting, Some(ImportReason::Blocked));
    row.result.failed = 100;
    bench.standing(row);
    bench.view.act_on("1", act::SHOW_CARD, ParentWindow::none());
    said.push(bench.face().busy);
    assert!(
        said.iter().all(|words| words.contains("18,320")),
        "{said:?}"
    );
}

/// Nobody knows whether they came in.
#[test]
fn unsure_is_not_missing() {
    let mut bench = bench();
    let mut row = bench.row(ImportState::Done, None);
    row.result.unsure = 5;
    let said = bench.standing(row).0;
    assert!(!said.contains("didn't come in"), "{said}");
}

/// The numbers of a text by what it says of them: in, not in, not certain, and still waiting.
fn told_of(text: &str) -> [u64; 4] {
    let mut sums = [0; 4];
    let mut is_unsure = false;
    let text = text
        .replace(". ", "\n")
        .replace("; ", "\n")
        .replace(", ", "\n");
    for clause in text.replace(" · ", "\n").lines() {
        is_unsure |= clause.contains("isn't sure whether");
        let class = if is_unsure {
            2
        } else if clause.contains("didn't come in") || clause.contains("couldn't be read") {
            1
        } else if clause.contains(" wait") {
            3
        } else {
            0
        };
        is_unsure &= !clause.contains(" arrived");
        let numbers = clause
            .split(' ')
            .filter_map(|word| word.replace(',', "").parse::<u64>().ok());
        sums[class] += numbers.sum::<u64>();
    }
    sums
}

fn some_result() -> impl Strategy<Value = ImportResult> {
    let count = || prop_oneof![Just(0_u64), Just(1), 2..3_000_u64];
    (count(), count(), count(), count()).prop_map(|(there, already, failed, unsure)| ImportResult {
        there,
        already,
        failed,
        unsure,
        ..ImportResult::default()
    })
}

proptest! {
    /// In, not in and not certain are three numbers. Wherever my-mail says what became of a file, each of them is told as what it is,
    /// and with what still waits they are all of the file.
    #[test]
    fn what_is_told_adds_up_to_the_file(
        mail in some_result(),
        events in proptest::option::of(some_result()),
        contacts in proptest::option::of(some_result()),
        waits in 0..3_000_u64,
        damaged in 0..40_u64,
        slow in 0..40_u64,
    ) {
        let mut bench = bench();
        let of = |results: &[ImportResult]| {
            let sum = |of: fn(&ImportResult) -> u64| results.iter().map(of).sum::<u64>();
            [sum(|own| own.there + own.already), sum(|own| own.failed), sum(|own| own.unsure), 0]
        };
        let things = |result: &ImportResult| ImportThings {
            name: "Imported".to_owned(),
            is_there: true,
            chosen: result.there + result.already + result.failed + result.unsure,
            result: *result,
            stays: None,
        };
        let only_mail = of(&[mail]);
        let mut row = bench.row(ImportState::Done, None);
        row.ended = Some(Timestamp::from_unix_millis(NOW));
        row.result = mail;
        row.messages = only_mail.iter().sum();
        // Without any mail the row is of the events and contacts alone.
        prop_assume!(row.messages > 0);
        row.events = events.as_ref().map(things);
        row.contacts = contacts.as_ref().map(things);
        let all = of(&[mail, events.unwrap_or_default(), contacts.unwrap_or_default()]);

        let done = bench.standing(row.clone()).0;
        let (_, done) = done.split_once(" · ").unwrap();
        prop_assert_eq!(told_of(done), all, "{}", done);

        bench.view.apply(&dialog(ImportDialog::Result(Box::new(row.clone()))));
        let mut lost = [loss(1, ImportLossKind::Damaged, true), loss(2, ImportLossKind::TooSlow, true)];
        lost[0].count = Some(damaged);
        lost[1].count = Some(slow);
        for (rows, is_all) in [(Vec::new(), false), (lost.to_vec(), true)] {
            bench.view.apply(&Event::Import(ImportEvent::Losses { import: import(1), after: 0, rows, is_all }));
            let lines: Vec<String> = bench.face().lines.into_iter().map(|line| line.text).collect();
            prop_assert_eq!(told_of(&lines.join("\n")), all, "{:?}", lines);
        }
        bench.view.apply(&closed());

        row.state = ImportState::Stopped;
        let stopped = bench.standing(row.clone()).0;
        prop_assert_eq!(told_of(&stopped), all, "{}", stopped);

        row.state = ImportState::Waiting;
        row.messages += waits;
        row.reason = Some(ImportReason::ServerFull);
        let full = bench.standing(row.clone()).0;
        prop_assert_eq!(told_of(&full), [all[0], all[1], all[2], waits], "{}", full);
        row.reason = Some(ImportReason::FolderGone);
        let gone = bench.standing(row.clone()).0;
        let with_rest = [only_mail[0], only_mail[1], only_mail[2], waits];
        prop_assert_eq!(told_of(&gone), with_rest, "{}", gone);

        row.reason = Some(ImportReason::Blocked);
        let whole = format!(" of {}", words::messages(row.messages));
        bench.standing(row);
        bench.view.act_on("1", act::SHOW_CARD, ParentWindow::none());
        let card = bench.face().busy;
        prop_assert!(card.contains(&whole), "{}", card);
        prop_assert_eq!(told_of(&card.replace(&whole, "")), only_mail, "{}", card);
    }
}
