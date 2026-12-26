//! Calendars and contacts beside the mail, from servers that fail at will.

use my_mail_ical::{Calendar, CardVersion, Contact};
use my_mail_import::items::Shelf;
use my_mail_model::{
    CalendarRecord, CalendarRights, Changeable, ContactPlaceRecord, ContactRights, EventKind,
    EventNews, EventRecord, EventTime, Kept, MoveCall, NewItemKey, Online, PlaceName, Privacy,
    Reminders, RemoteCalendar, ShowAs, StoredEvent, Telling,
};
use my_mail_provider::calendar::{SaveLoss, SavedEvent, SavedEvents};
use my_mail_provider::contacts::{ContactLoss, SavedContact, SavedContacts};
use my_mail_store::{
    ExportChoice, ExportPlace, ExportShelfState, FileText, ItemCall, ItemsAdded, NewItemChange,
    SavedShelf,
};

use super::super::things::{Answer, Portion, Reading, Thing, Things, Unread};
use super::*;

/// What a server does with the next question for a portion.
#[derive(Debug, Clone, Copy)]
enum Turn {
    Fail(ErrorKind),
    /// It wants to be asked again after so long.
    Later(Duration),
}

#[derive(Default)]
struct Given {
    /// Portions with titles or names, by the id of a calendar or an address book.
    portions: HashMap<String, Vec<Vec<String>>>,
    turns: HashMap<String, VecDeque<Turn>>,
    asked: usize,
    ends_after: Option<usize>,
}

/// The calendars and address books of a server.
#[derive(Clone, Default)]
pub(super) struct Shelves {
    given: Arc<Mutex<Given>>,
    silent: Arc<Notify>,
}

struct Book {
    shelves: Shelves,
    id: String,
    is_calendar: bool,
    at: usize,
}

impl Things for Shelves {
    fn read(&self, _: AccountId, thing: Thing) -> Answer<'_, Result<Box<dyn Reading>, Unread>> {
        let (id, is_calendar) = match thing {
            Thing::Calendar { id, .. } => (id, true),
            Thing::Contacts(id) => (id, false),
        };
        let book: Box<dyn Reading> = Box::new(Book {
            shelves: self.clone(),
            id: id.as_str().to_owned(),
            is_calendar,
            at: 0,
        });
        Box::pin(std::future::ready(Ok(book)))
    }
}

impl Reading for Book {
    fn next(&mut self) -> Answer<'_, Result<Option<Portion>, Unread>> {
        Box::pin(async move {
            let is_over = {
                let mut given = self.shelves.given.lock().unwrap();
                let is_over = given.ends_after.is_some_and(|most| given.asked >= most);
                given.asked += 1;
                let turns = given.turns.get_mut(&self.id);
                match turns.and_then(VecDeque::pop_front) {
                    Some(Turn::Fail(kind)) => return Err(kind.into()),
                    Some(Turn::Later(after)) => {
                        return Err(Unread {
                            kind: ErrorKind::Throttled,
                            after: Some(after),
                        });
                    }
                    None => is_over,
                }
            };
            if is_over {
                self.shelves.silent.notify_one();
                std::future::pending::<()>().await;
            }
            let given = self.shelves.given.lock().unwrap();
            let portions = given.portions.get(&self.id).ok_or(ErrorKind::NotFound)?;
            let Some(titles) = portions.get(self.at) else {
                return Ok(None);
            };
            self.at += 1;
            Ok(Some(if self.is_calendar {
                Portion::Events(events(titles))
            } else {
                Portion::Contacts(contacts(titles))
            }))
        })
    }
}

/// One whose title has a `!` loses a file, and one that is only `?` cannot be read.
fn events(titles: &[String]) -> SavedEvents {
    let own = titles.iter().filter(|title| *title != "?");
    let own = own.map(|title| {
        let text = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{title}\r\nDTSTART:20260701T100000Z\r\nSUMMARY:{title}\r\n\
             END:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let is_less = title.contains('!');
        SavedEvent {
            calendar: Calendar::read(text.as_bytes()).unwrap(),
            title: title.clone(),
            losses: if is_less {
                vec![SaveLoss::File("map.pdf".to_owned()), SaveLoss::People(2)]
            } else {
                Vec::new()
            },
        }
    });
    let events: Vec<_> = own.collect();
    SavedEvents {
        unreadable: titles.len() - events.len(),
        events,
    }
}

fn contacts(names: &[String]) -> SavedContacts {
    let own = names.iter().map(|name| {
        let mut card = Contact::new(name, CardVersion::V3);
        card.set_full_name(name);
        SavedContact {
            card,
            name: name.clone(),
            losses: Vec::new(),
        }
    });
    SavedContacts {
        contacts: own.collect(),
        unreadable: 0,
        losses: vec![ContactLoss::EmptyGroup("Rowing".to_owned())],
    }
}

fn calendar(id: &str, name: &str, is_own: bool) -> CalendarRecord {
    CalendarRecord {
        calendar: RemoteCalendar {
            id: id.parse().unwrap(),
            version: None,
            name: name.to_owned(),
            colour: None,
            is_main: false,
            is_own,
            rights: CalendarRights {
                see_details: true,
                see_private: is_own,
                add: is_own,
                change: is_own,
                delete: is_own,
                rename: is_own,
                remove: is_own,
            },
        },
        keeps_colour: false,
        usual_reminders: Vec::new(),
        makes_links: None,
    }
}

impl Shelves {
    fn give(&self, id: &str, portions: &[&[&str]]) {
        let portions = portions
            .iter()
            .map(|own| own.iter().map(ToString::to_string));
        let portions = portions.map(Iterator::collect).collect();
        let mut given = self.given.lock().unwrap();
        given.portions.insert(id.to_owned(), portions);
    }

    fn turns(&self, id: &str, turns: &[Turn]) {
        let mut given = self.given.lock().unwrap();
        given
            .turns
            .insert(id.to_owned(), turns.iter().copied().collect());
    }

    fn ends_after(&self, most: Option<usize>) {
        let mut given = self.given.lock().unwrap();
        (given.asked, given.ends_after) = (0, most);
    }

    fn asked(&self) -> usize {
        self.given.lock().unwrap().asked
    }
}

impl Bench {
    /// The first account has two calendars of its own with the same name, one of somebody else, and an address book.
    async fn shelved(&self) {
        let own = vec![
            calendar("work", "Work", true),
            calendar("club", "Work", true),
            calendar("holidays", "Holidays", false),
        ];
        let now = Timestamp::now();
        let account = self.accounts[0];
        self.store
            .put_calendars(account, own, 0, now)
            .await
            .unwrap();
        self.books(&["people"]).await;
        self.shelves
            .give("work", &[&["Race", "Lunch!"], &["Swim", "?"]]);
        self.shelves.give("club", &[&["Regatta"]]);
        self.shelves.give("holidays", &[&["New Year"]]);
        self.shelves.give("people", &[&["Ann", "Ben"], &["Cleo"]]);
    }

    async fn books(&self, ids: &[&str]) {
        let places = ids.iter().map(|id| ContactPlaceRecord {
            id: id.parse().unwrap(),
            name: String::new(),
            is_main: false,
            rights: ContactRights {
                add: true,
                change: true,
                delete: true,
            },
        });
        let places = places.collect();
        let put = self
            .store
            .put_contact_places(self.accounts[0], places, 0, Timestamp::now());
        put.await.unwrap();
    }

    async fn ticks(&mut self, is: impl Fn(&[ExportShelfTick]) -> bool) -> Vec<ExportShelfTick> {
        loop {
            if let ExportEvent::Shelves(ticks) = self.event().await
                && is(&ticks)
            {
                return ticks;
            }
        }
    }

    /// What is usual is chosen, with calendars and contacts, and no mail.
    async fn save_shelves(&mut self) {
        self.send(ExportCommand::OpenAll);
        self.ticks(|ticks| !ticks.is_empty()).await;
        self.go().await;
    }

    async fn go(&mut self) {
        self.send(ExportCommand::Continue);
        self.as_what(|own| own.trouble.is_none()).await;
        self.send(ExportCommand::Start);
        self.closed().await;
    }

    async fn shelf_rows(&self) -> Vec<my_mail_store::ExportShelf> {
        let export = self.store.exports().await.unwrap()[0].id;
        self.store.export_shelves(export).await.unwrap()
    }

    /// The files of the export and what is in them; each has to be whole.
    fn saved(&self) -> BTreeMap<String, Vec<String>> {
        let folder = fs::read_dir(self.place.path()).unwrap().next();
        let folder = folder.unwrap().unwrap().path();
        let mut found = BTreeMap::new();
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if path.is_dir() || path.extension().is_some_and(|own| own == "mbox") {
                continue;
            }
            found.insert(name, titles(&path));
        }
        found
    }
}

fn titles(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap();
    let is_calendar = path.extension().is_some_and(|own| own == "ics");
    let shelf = Shelf::open("", fs::File::open(path).unwrap()).unwrap();
    let word = if is_calendar { "SUMMARY:" } else { "FN:" };
    let titles: Vec<_> = text
        .lines()
        .filter_map(|line| line.strip_prefix(word))
        .map(str::to_owned)
        .collect();
    assert_eq!(shelf.map_or(0, |shelf| shelf.len()), titles.len());
    titles
}

fn all() -> BTreeMap<String, Vec<String>> {
    let own = |titles: &[&str]| titles.iter().map(ToString::to_string).collect();
    [
        ("Contacts.vcf".to_owned(), own(&["Ann", "Ben", "Cleo"])),
        ("Work 2.ics".to_owned(), own(&["Regatta"])),
        ("Work.ics".to_owned(), own(&["Race", "Lunch!", "Swim"])),
    ]
    .into()
}

#[tokio::test]
async fn calendars_and_contacts_are_files_beside_the_mail() {
    let mut bench = Bench::new().await;
    bench.usual(3).await;
    bench.shelved().await;
    bench.send(ExportCommand::OpenAll);
    let ticks = bench.ticks(|ticks| ticks.len() == 4).await;
    let seen: Vec<_> = ticks
        .iter()
        .map(|own| (own.name.as_str(), own.calendar.is_some(), own.is_wanted))
        .collect();
    // What others keep is not chosen at first.
    let usual = [
        ("Work", true, true),
        ("Work", true, true),
        ("Holidays", true, false),
        ("", false, true),
    ];
    assert_eq!(seen, usual);
    // What was told of the mail meanwhile is told again.
    bench.send(ExportCommand::Query);
    bench
        .what(|what| what.sum.is_some_and(|sum| sum.messages == 4))
        .await;
    bench.go().await;
    let row = bench.ended().await;
    assert_eq!(
        (row.state, row.written, row.failed),
        (ExportState::Done, 4, 0)
    );
    assert_eq!(bench.saved(), all());
    assert_eq!(bench.files().values().flatten().count(), 4 + 3);

    // What is not in them is counted and named.
    bench.send(ExportCommand::Query);
    let rows = loop {
        if let ExportEvent::ShelfRows(rows) = bench.event().await
            && rows.iter().all(|own| own.state == ExportShelfState::Whole)
        {
            break rows;
        }
    };
    let counts: Vec<_> = rows
        .iter()
        .map(|own| (own.is_contacts, own.items, own.unreadable, own.losses))
        .collect();
    assert_eq!(
        counts,
        [(false, 3, 1, 2), (false, 1, 0, 0), (true, 3, 0, 2)]
    );
    let (export, after) = (row.export, 0);
    bench.send(ExportCommand::ThingLosses { export, after });
    let losses = loop {
        if let ExportEvent::ThingLosses { rows, is_all, .. } = bench.event().await {
            assert!(is_all);
            break rows;
        }
    };
    let losses: Vec<_> = losses
        .iter()
        .map(|own| {
            (
                own.shelf,
                own.title.as_deref(),
                own.what,
                own.name.as_deref(),
                own.count,
            )
        })
        .collect();
    let group = (3, None, ExportThingLoss::EmptyGroup, Some("Rowing"), None);
    assert_eq!(
        losses,
        [
            (
                1,
                Some("Lunch!"),
                ExportThingLoss::File,
                Some("map.pdf"),
                None
            ),
            (1, Some("Lunch!"), ExportThingLoss::People, None, Some(2)),
            group,
            group,
        ]
    );
}

/// Mail alone is as it was: nobody saves a calendar that no page showed.
#[tokio::test]
async fn without_being_asked_nothing_but_mail_is_saved() {
    let mut bench = Bench::new().await;
    bench.usual(1).await;
    bench.shelved().await;
    bench.save(ExportKind::Mbox).await;
    let row = bench.ended().await;
    assert_eq!((row.state, row.written), (ExportState::Done, 2));
    assert_eq!(bench.saved(), BTreeMap::new());
    assert_eq!(bench.shelves.asked(), 0);
}

#[tokio::test]
async fn only_what_is_chosen_is_saved_and_mail_need_not_be() {
    let mut bench = Bench::new().await;
    bench.usual(1).await;
    bench.shelved().await;
    bench.send(ExportCommand::OpenAll);
    let ticks = bench.ticks(|ticks| ticks.len() == 4).await;
    bench.send(ExportCommand::WantContacts(false));
    for own in &ticks[..3] {
        let is_wanted = own.name == "Holidays";
        bench.send(ExportCommand::WantCalendar {
            calendar: own.calendar.unwrap(),
            is_wanted,
        });
    }
    // The choice stays when the folders are counted anew.
    bench.send(ExportCommand::WantAll(false));
    bench
        .what(|what| what.sum.is_some_and(|sum| sum.messages == 0))
        .await;
    bench.go().await;
    let row = bench.ended().await;
    assert_eq!((row.state, row.chosen), (ExportState::Done, 0));
    let holidays = [("Holidays.ics".to_owned(), vec!["New Year".to_owned()])];
    assert_eq!(bench.saved(), holidays.into());
}

/// my-mail ends at every question, once kindly and once not: every file is there once and whole, and nothing of its own names is left.
#[tokio::test]
async fn ended_at_any_question_every_file_is_there_once() {
    for is_kind in [true, false] {
        let mut bench = Bench::new().await;
        bench.shelved().await;
        bench.shelves.ends_after(Some(0));
        bench.save_shelves().await;
        // Seven questions: for each file what it has and that it has no more.
        for ends in 0..9 {
            let store = bench.store.clone();
            let is_over = async {
                while store.exports().await.unwrap()[0].state != ExportState::Done {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            tokio::select! {
                () = bench.shelves.silent.notified() => {}
                () = is_over => break,
            }
            if is_kind {
                bench.shut().await;
                assert!(
                    bench.saved().keys().all(|name| !name.contains(".part")),
                    "{:?}",
                    bench.saved()
                );
            } else {
                bench.kill().await;
            }
            bench.shelves.silent = Arc::default();
            bench.shelves.ends_after(Some(ends));
            bench.start_again();
        }
        bench.shut().await;
        bench.shelves.ends_after(None);
        bench.start_again();
        let row = bench.ended().await;
        assert_eq!(row.state, ExportState::Done);
        assert_eq!(bench.saved(), all(), "{is_kind}");
    }
}

/// The file was whole, or had its name already, and my-mail ended before that was written down; or somebody took it away.
#[tokio::test]
async fn a_whole_file_gets_its_name_once() {
    for (has_part, has_name) in [(true, false), (true, true), (false, true), (false, false)] {
        let mut bench = Bench::new().await;
        bench.shelved().await;
        bench.shut().await;
        let place = bench.place.path().join("me");
        fs::create_dir(&place).unwrap();
        let work = bench.store.calendars().await.unwrap().remove(0);
        let choice = ExportChoice {
            folders: Vec::new(),
            from: None,
            until: None,
        };
        let (store, now) = (&bench.store, Timestamp::now());
        let own = ExportPlace::new(&place).unwrap();
        let export = store.new_export(bench.accounts[0], ExportKind::Mbox, own, choice, now);
        let export = export.await.unwrap();
        let name = FileText::new("Work".to_owned());
        let shelves = vec![(Some(work.id), name)];
        assert!(store.add_export_shelves(export, shelves).await.unwrap());
        assert!(store.begin_export(export).await.unwrap());
        let text = events(&["Before".to_owned()])
            .events
            .remove(0)
            .calendar
            .to_text();
        let saved = SavedShelf {
            bytes: text.len() as u64,
            items: 1,
            ..SavedShelf::default()
        };
        assert!(store.export_shelf_ready(export, 1, saved).await.unwrap());
        let part = place.join(".my-mail-shelf-1.part");
        if has_part {
            fs::write(&part, &text).unwrap();
        }
        if has_name {
            fs::write(place.join("Work.ics"), &text).unwrap();
        }
        bench.start_again();
        let row = bench.ended().await;
        assert_eq!(row.state, ExportState::Done);
        let is_lost = !has_part && !has_name;
        let expected: &[&str] = if is_lost {
            &["Race", "Lunch!", "Swim"]
        } else {
            &["Before"]
        };
        let expected = expected.iter().map(ToString::to_string).collect();
        assert_eq!(bench.saved(), [("Work.ics".to_owned(), expected)].into());
    }
}

/// A server that has no time or is not reached is asked again where it was; what it refuses, or has no more, is named.
#[tokio::test]
async fn a_server_that_fails_costs_no_other_file() {
    let mut bench = Bench::new().await;
    bench.shelved().await;
    let fail = Turn::Fail;
    bench.shelves.turns(
        "work",
        &[
            fail(ErrorKind::ServiceUnavailable),
            Turn::Later(Duration::from_secs(20)),
            fail(ErrorKind::Offline),
            fail(ErrorKind::TooSlow),
            fail(ErrorKind::Other),
        ],
    );
    bench
        .shelves
        .turns("club", &[fail(ErrorKind::PermissionMissing)]);
    bench
        .shelves
        .given
        .lock()
        .unwrap()
        .portions
        .remove("people");
    bench.save_shelves().await;
    let row = bench.ended().await;
    assert_eq!(row.state, ExportState::Done);
    let mut expected = all();
    expected.remove("Work 2.ics");
    expected.remove("Contacts.vcf");
    assert_eq!(bench.saved(), expected);
    let rows = bench.shelf_rows().await;
    let whys: Vec<_> = rows.iter().map(|own| own.problem.as_deref()).collect();
    assert_eq!(whys, [None, Some("refused"), Some("gone")]);
}

#[tokio::test]
async fn one_that_fails_again_and_again_is_named() {
    for (kind, code) in [
        (ErrorKind::Other, "refused"),
        (ErrorKind::TooSlow, "too_slow"),
    ] {
        let mut bench = Bench::new().await;
        bench.shelved().await;
        bench.shelves.turns("work", &[Turn::Fail(kind); 5]);
        bench.save_shelves().await;
        assert_eq!(bench.ended().await.state, ExportState::Done);
        let rows = bench.shelf_rows().await;
        assert_eq!(rows[0].problem.as_deref(), Some(code));
        assert_eq!(rows[1].state, ExportShelfState::Whole);
        assert!(bench.saved().keys().all(|name| !name.contains(".part")));
    }
}

#[tokio::test]
async fn what_is_about_the_account_waits_and_goes_on() {
    let mut bench = Bench::new().await;
    bench.shelved().await;
    bench
        .shelves
        .turns("club", &[Turn::Fail(ErrorKind::SignInAgain)]);
    bench.save_shelves().await;
    bench.waits(ExportReason::SignIn).await;
    // Nothing that is not whole lies there meanwhile.
    assert_eq!(bench.saved().keys().collect::<Vec<_>>(), ["Work.ics"]);
    let again = bench.accounts.map(|account| (account, Tokens::default()));
    bench.mailboxes.send_replace(again.into());
    assert_eq!(bench.ended().await.state, ExportState::Done);
    assert_eq!(bench.saved(), all());

    // Tomorrow is too far to wait in the middle of a file.
    let mut bench = Bench::new().await;
    bench.shelved().await;
    let later = Turn::Later(Duration::from_hours(5));
    bench.shelves.turns("work", &[later]);
    bench.save_shelves().await;
    let row = bench.waits(ExportReason::Busy).await;
    assert!(row.until.is_some());
}

#[tokio::test]
async fn pause_and_stop_leave_no_half_file() {
    let mut bench = Bench::new().await;
    bench.shelved().await;
    // It hangs in the second file.
    bench.shelves.ends_after(Some(4));
    bench.save_shelves().await;
    bench.shelves.silent.notified().await;
    let row = bench.row(|row| row.state == ExportState::Running).await;
    bench.send(ExportCommand::Pause(row.export));
    bench.row(|row| row.state == ExportState::Paused).await;
    assert_eq!(bench.saved().keys().collect::<Vec<_>>(), ["Work.ics"]);
    bench.shelves.ends_after(Some(1));
    bench.send(ExportCommand::GoOn(row.export));
    bench.shelves.silent.notified().await;
    bench.send(ExportCommand::Stop(row.export));
    assert_eq!(bench.ended().await.state, ExportState::Stopped);
    let first: BTreeMap<_, _> = all()
        .into_iter()
        .filter(|(name, _)| name == "Work.ics")
        .collect();
    assert_eq!(bench.saved(), first);
    let states: Vec<_> = bench
        .shelf_rows()
        .await
        .iter()
        .map(|own| own.state)
        .collect();
    let waits = ExportShelfState::Waiting;
    assert_eq!(states, [ExportShelfState::Whole, waits, waits]);
}

static SHELF_ROOM: AtomicU64 = AtomicU64::new(0);

#[tokio::test]
async fn a_full_disk_is_waited_for_and_nothing_is_left_on_it() {
    SHELF_ROOM.store(GIB, Ordering::Relaxed);
    let mut bench = Bench::with(|_| Some(SHELF_ROOM.load(Ordering::Relaxed))).await;
    bench.shelved().await;
    bench.shelves.ends_after(Some(1));
    bench.save_shelves().await;
    bench.shelves.silent.notified().await;
    let row = bench.row(|row| row.state == ExportState::Running).await;
    bench.send(ExportCommand::Pause(row.export));
    bench.row(|row| row.state == ExportState::Paused).await;
    SHELF_ROOM.store(1000, Ordering::Relaxed);
    bench.shelves.ends_after(None);
    bench.send(ExportCommand::GoOn(row.export));
    bench.waits(ExportReason::PlaceFull).await;
    assert_eq!(bench.saved(), BTreeMap::new());
    SHELF_ROOM.store(GIB, Ordering::Relaxed);
    assert_eq!(bench.ended().await.state, ExportState::Done);
    assert_eq!(bench.saved(), all());
}

#[tokio::test]
async fn names_that_are_taken_are_left_alone() {
    let mut bench = Bench::new().await;
    bench.shelved().await;
    bench.shelves.ends_after(Some(0));
    bench.save_shelves().await;
    bench.shelves.silent.notified().await;
    let place = bench.store.exports().await.unwrap()[0]
        .place
        .path()
        .to_path_buf();
    fs::write(place.join("Contacts.vcf"), "mine").unwrap();
    bench.shut().await;
    bench.shelves.ends_after(None);
    bench.start_again();
    bench.ended().await;
    assert_eq!(
        fs::read_to_string(place.join("Contacts.vcf")).unwrap(),
        "mine"
    );
    assert_eq!(
        titles(&place.join("Contacts 2.vcf")),
        ["Ann", "Ben", "Cleo"]
    );
}

/// Several address books become one file, which says so; one of them that is gone is named, and the rest is there.
#[tokio::test]
async fn address_books_become_one_file() {
    let mut bench = Bench::new().await;
    bench.books(&["people", "old"]).await;
    bench.shelves.give("people", &[&["Ann"]]);
    bench.save_shelves().await;
    bench.ended().await;
    let contacts = [("Contacts.vcf".to_owned(), vec!["Ann".to_owned()])];
    assert_eq!(bench.saved(), contacts.into());
    let own = bench.store.exports().await.unwrap()[0].id;
    let losses = bench.store.export_shelf_losses(own, 0, 9).await.unwrap();
    let losses: Vec<_> = losses
        .iter()
        .map(|own| (own.loss.what.as_str(), own.loss.count))
        .collect();
    assert_eq!(
        losses,
        [
            ("books", Some(2)),
            ("empty_group", None),
            ("book_gone", None)
        ]
    );
}

fn lunch() -> StoredEvent {
    let first = Day::EPOCH;
    StoredEvent {
        event: EventRecord {
            id: "lunch".parse().unwrap(),
            version: None,
            uid: String::new(),
            kind: EventKind::Single,
            title: Subject::new("Lunch"),
            description: None,
            place: PlaceName::default(),
            time: EventTime::AllDay {
                first,
                until: first.plus(1),
            },
            moments: None,
            zone_is_guessed: false,
            organizer: None,
            is_own: true,
            people: Vec::new(),
            unread_people: 0,
            answer: None,
            wants_answer: false,
            takes_proposals: false,
            show_as: ShowAs::Busy,
            privacy: Privacy::Normal,
            categories: Vec::new(),
            reminders: Reminders::Usual,
            online: Online::No,
            has_files: false,
            is_cancelled: false,
            is_tentative: false,
            changeable: Changeable::All,
        },
        kept: Some(Kept::new("{}".to_owned())),
        kept_with: None,
    }
}

/// A move waits with the account it goes out of. The file of either calendar says that it is not in it, and no other file does, also where
/// two servers call a calendar the same.
#[tokio::test]
async fn an_event_on_its_way_between_accounts_is_said_to_be_missing() {
    // Out of which account and calendar, into which, and how many each file of the first account lacks.
    let ways = [
        ((1, "work"), (0, "club"), [None, Some(1)]),
        ((1, "work"), (0, "work"), [Some(1), None]),
        ((0, "work"), (1, "work"), [Some(1), None]),
        ((0, "club"), (0, "work"), [Some(1), Some(1)]),
        ((1, "work"), (1, "far"), [None, None]),
    ];
    for (from, to, lacks) in ways {
        let mut bench = Bench::new().await;
        bench.usual(1).await;
        bench.shelved().await;
        let far = vec![calendar("work", "Work", true), calendar("far", "Far", true)];
        let put = bench
            .store
            .put_calendars(bench.accounts[1], far, 0, Timestamp::now());
        put.await.unwrap();
        let calendars = bench.store.calendars().await.unwrap();
        let place = calendars.iter().find(|own| {
            own.account == bench.accounts[from.0] && own.record.calendar.id.as_str() == from.1
        });
        let news = vec![EventNews::Event(Box::new(lunch()))];
        let put = bench.store.put_read_event(place.unwrap().id, news);
        put.await.unwrap();
        let call = ItemCall::Move(MoveCall {
            from: from.1.parse().unwrap(),
            event: "lunch".parse().unwrap(),
            account: (from.0 != to.0).then_some(bench.accounts[to.0]),
            to: to.1.parse().unwrap(),
            key: NewItemKey::random(Timestamp::now()),
            telling: Telling::Nobody,
            called_off: None,
            at: Timestamp::now(),
        });
        let change = NewItemChange {
            account: bench.accounts[from.0],
            call,
            kept: Some(Kept::new("{}".to_owned())),
        };
        let added = bench.store.add_item_changes(vec![change], None).await;
        assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
        bench.save_shelves().await;
        let row = bench.ended().await;
        assert_eq!(row.state, ExportState::Done);
        let (export, after) = (row.export, 0);
        bench.send(ExportCommand::ThingLosses { export, after });
        let losses = loop {
            if let ExportEvent::ThingLosses { rows, .. } = bench.event().await {
                break rows;
            }
        };
        let unsent = |shelf| {
            let mut own = losses.iter();
            let own = own.find(|own| own.shelf == shelf && own.what == ExportThingLoss::Unsent);
            own.map(|own| own.count.unwrap())
        };
        assert_eq!([unsent(1), unsent(2)], lacks, "{from:?} {to:?}");
        assert_eq!(unsent(3), None, "{from:?} {to:?}");
    }
}
