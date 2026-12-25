//! Invitations of a mail server beside the calendar of a `CalDAV` server: the reading hub and the calendars' hub as the core opens them,
//! over one store. The writing hub is a channel here.

use std::num::NonZeroU16;

use jiff::tz::TimeZone;
use my_mail_compose::UndoWindow;
use my_mail_dav::Kind;
use my_mail_dav::fake::{FakeDav, Fault, Manner};
use my_mail_model::{
    ConfirmedFolders, DavOrigin, DavServers, Encryption, MailServer, MailServers, NewAccess,
    Origin, Permissions,
};

use super::by_mail::mail;
use super::*;
use crate::accounts::tests::imap_server;
use crate::agenda::clock::SystemClock;
use crate::agenda::tests::hub::FakeDesktop;
use crate::calendar::places::Places;
use crate::calendar::{CalendarCommand, Fits, Goal, Room, View};
use crate::protection::OnlyMarks;
use crate::reading::view::{
    CalendarOffer, CalendarProgress, CalendarTrouble, InvitationCalendar, InvitationState,
};
use crate::writing::{self, MeetingTask};

mod at_google;

const ME: &str = "me1@example.com";
const PRIYA: &str = "priya@example.com";
const LENA: &str = "lena@example.com";
const HELD: &str = "held.ics";

/// Which day, counted from today, as iCalendar writes it.
fn day(from_today: i64) -> String {
    let today = jiff::Timestamp::now()
        .to_zoned_datetime(TimeZone::UTC)
        .date();
    let day = today.saturating_add(jiff::Span::new().days(from_today));
    day.strftime("%Y%m%d").to_string()
}

/// A meeting in three days, with what is said differently.
#[derive(Clone)]
struct Said {
    organiser: &'static str,
    sequence: u32,
    in_days: i64,
    room: &'static str,
    /// The user's line, or the guest's.
    guest: String,
    more: &'static str,
}

fn meeting() -> Said {
    Said {
        organiser: PRIYA,
        sequence: 0,
        in_days: 3,
        room: "Room 4",
        guest: format!("ATTENDEE;RSVP=TRUE;PARTSTAT=NEEDS-ACTION:mailto:{ME}"),
        more: "",
    }
}

/// The same once the user accepted it, as their calendar has it.
fn accepted() -> Said {
    Said {
        guest: format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{ME}"),
        ..meeting()
    }
}

/// An account with servers of its own, for its mail and for its calendars.
async fn add_account(store: &Store) -> AccountId {
    let server = |host: &str, port: u16| {
        let port = NonZeroU16::new(port).unwrap();
        MailServer::new(host, port, Encryption::Tls, ME).unwrap()
    };
    let (incoming, outgoing) = (
        server("imap.example.org", 993),
        server("smtp.example.org", 465),
    );
    let mail = MailServers::new(incoming, outgoing, Origin::Typed);
    let calendars = DavServer::new("https://dav.example.org/", ME, DavOrigin::Typed).unwrap();
    let dav = DavServers {
        calendars: Some(calendars),
        contacts: None,
    };
    let new = NewAccount {
        identity: mail.mailbox().into(),
        address: ME.parse().unwrap(),
        display_name: DisplayName::new("Test Person"),
        registration: AppRegistration::MyMail,
        access: NewAccess::Imap {
            mail: Box::new(mail),
            dav: Box::new(dav),
        },
        capabilities: None,
        permissions: Permissions::default(),
        folders: ConfirmedFolders::default(),
    };
    store.add_account(new).await.unwrap().id
}

/// The user's own meeting with Lena.
fn own() -> Said {
    Said {
        organiser: ME,
        guest: format!("ATTENDEE;CN=Lena;PARTSTAT=NEEDS-ACTION:mailto:{LENA}"),
        ..meeting()
    }
}

impl Said {
    fn event(&self) -> String {
        let day = day(self.in_days);
        let Self {
            organiser,
            sequence,
            room,
            guest,
            more,
            ..
        } = self;
        format!(
            "BEGIN:VEVENT\r\nUID:m1\r\nDTSTAMP:20261210T080000Z\r\nSEQUENCE:{sequence}\r\n\
             DTSTART:{day}T130000Z\r\nDTEND:{day}T140000Z\r\nSUMMARY:Q1 planning\r\nLOCATION:{room}\r\n\
             ORGANIZER:mailto:{organiser}\r\n{guest}\r\n{more}END:VEVENT\r\n"
        )
    }

    /// As a mail from `from` brings it.
    fn mail(&self, method: &str, from: &str) -> Vec<u8> {
        let text = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:{method}\r\n{}END:VCALENDAR\r\n",
            self.event()
        );
        let mail = String::from_utf8(mail(&[text])).unwrap();
        let mail = mail.replace("Priya Raman <priya@example.com>", from);
        mail.replace("method=REQUEST", &format!("method={method}"))
            .into_bytes()
    }

    /// As a calendar has it, whose server leaves the mails to my-mail.
    fn file(&self) -> String {
        let event = self
            .event()
            .replace("ORGANIZER:", "ORGANIZER;SCHEDULE-AGENT=CLIENT:");
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\n{event}END:VCALENDAR\r\n")
    }

    /// As a server has it that put it there itself, and tells the organiser what the user answers.
    fn servers(&self) -> String {
        self.file().replace(";SCHEDULE-AGENT=CLIENT", "")
    }
}

/// An account whose mail and whose calendar are at servers of its own, with one message in the inbox.
struct Both {
    bench: Bench,
    dav: FakeDav,
    _imap: imap_server::Fake,
    id: MessageId,
    /// What the writing hub is told.
    tasks: mpsc::UnboundedReceiver<writing::Input>,
    calendar: mpsc::UnboundedSender<calendar::Input>,
}

impl Both {
    /// `held` is in the calendar, and has been read.
    async fn new(raw: &[u8], held: Option<&Said>, undo: UndoWindow) -> Self {
        Self::beside(raw, held.map(Said::file), undo, Manner::default()).await
    }

    /// The same with the file as the server has it, which behaves in this manner.
    async fn beside(raw: &[u8], held: Option<String>, undo: UndoWindow, manner: Manner) -> Self {
        let has_one = held.is_some();
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let account = add_account(&store).await;
        let mut bench = Bench::over((dir, store, account), |_| {}).await;
        let dav = FakeDav::start(manner).await;
        if let Some(held) = held {
            dav.put("work", HELD, held);
        }
        bench
            .settings
            .send_modify(|settings| settings.undo_send = undo);
        let client = dav.patient_client(Kind::Calendars).await;
        let tokens = Tokens {
            dav: Some(client),
            ..Tokens::default()
        };
        bench.mailboxes.send_modify(|boxes| boxes[0].1 = tokens);
        // The hub of the calendars is made first, as in the core, and runs once the mail server is there too.
        let (calendar, waiting) = mpsc::unbounded_channel();
        bench.calendar = Some(calendar.clone());
        let marks = Arc::new(OnlyMarks::default());
        marks.are(&[]);
        bench.marks = Some(marks);
        let (imap, id) = bench.at_a_server(raw).await;
        let tasks = bench.run_calendars(&calendar, waiting);
        let both = Self {
            bench,
            dav,
            _imap: imap,
            id,
            tasks,
            calendar,
        };
        both.bench.has_read_the_calendar(has_one).await;
        both
    }

    fn open(&mut self) {
        let id = self.id;
        self.bench.open(id);
    }

    /// The next card for which `wanted` holds.
    async fn card(
        &mut self,
        wanted: impl Fn(&Invitation, &InvitationCalendar) -> bool,
    ) -> Invitation {
        let is_it = |card: &Invitation| {
            let calendar = card.calendar.as_ref();
            calendar.is_some_and(|calendar| wanted(card, calendar))
        };
        self.bench.card(is_it).await
    }

    fn answers(&self, answer: InvitationAnswer) {
        self.bench.send(ReadingCommand::AnswerInvitation {
            message: self.id,
            answer,
            propose: None,
            comment: "See you.".to_owned(),
        });
    }

    fn takes(&self) {
        self.bench
            .send(ReadingCommand::TakeIntoCalendar { message: self.id });
    }

    /// The calendars are read again now.
    fn refresh(&self) {
        let refresh = calendar::Input::Command(CalendarCommand::Refresh);
        self.calendar.send(refresh).unwrap();
    }

    fn held(&self) -> Option<String> {
        self.dav.text("work", HELD)
    }

    /// The meeting wherever my-mail put it.
    fn file(&self) -> Option<String> {
        let names = self.dav.names("work");
        self.dav.text("work", names.first()?)
    }

    /// When the answer was given that is on its way into the calendar.
    async fn given_at(&self) -> Timestamp {
        let store = &self.bench.store;
        let takes = store.meeting_takes(self.bench.account(), "m1".to_owned());
        let takes = takes.await.unwrap();
        assert_eq!(takes.len(), 1);
        takes[0].reply.as_ref().unwrap().stamped_at
    }

    async fn orders(&self) -> usize {
        self.bench.store.meeting_orders().await.unwrap().len()
    }

    /// The mail with the answer is handed to nobody before the calendar has the meeting: only that it is stored is told.
    async fn hears_of_the_order(&mut self) {
        let told = async {
            loop {
                let task = self.tasks.recv().await.unwrap();
                let is_news = matches!(task, writing::Input::Meeting(MeetingTask::Queued));
                assert!(is_news, "nothing is handed over");
                if self.orders().await > 0 {
                    break;
                }
            }
        };
        let told = tokio::time::timeout(PATIENCE, told).await;
        told.expect("the writing hub is told");
    }

    /// Waits until this holds at the servers.
    async fn until(&self, holds: impl Fn(&Self) -> bool) {
        let waits = async {
            while !holds(self) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let waited = tokio::time::timeout(PATIENCE, waits).await;
        waited.expect("it comes to that");
    }

    /// Lets everything on its way arrive.
    async fn settle(&mut self) {
        let pause = Duration::from_millis(500);
        while tokio::time::timeout(pause, self.bench.events.recv())
            .await
            .is_ok()
        {}
    }
}

impl Bench {
    /// Waits until the first round over the calendar is stored.
    async fn has_read_the_calendar(&self, has_one: bool) {
        let account = self.account();
        let read = async {
            loop {
                let calendars = self.store.calendars().await.unwrap();
                let found = self.store.events_of_uid(account, "m1".to_owned());
                let found = found.await.unwrap();
                if !calendars.is_empty() && found.found.is_empty() != has_one {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let read = tokio::time::timeout(PATIENCE, read).await;
        read.expect("the calendar is read");
    }

    /// The calendars' hub, for the sign-ins the bench has now.
    fn run_calendars(
        &self,
        calendar: &mpsc::UnboundedSender<calendar::Input>,
        mut waiting: mpsc::UnboundedReceiver<calendar::Input>,
    ) -> mpsc::UnboundedReceiver<writing::Input> {
        let mut config = my_mail_sync::CalendarConfig::default();
        config.soon = Duration::from_millis(20);
        // What a server refuses is tried a few times.
        config.offline_backoff = my_mail_sync::Backoff {
            first: Duration::from_millis(10),
            longest: Duration::from_millis(50),
        };
        let (tx, _told) = mpsc::unbounded_channel();
        let opened = calendar::open(calendar::Parts {
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.mailboxes.subscribe(),
            places: Places::default(),
            network: self.network.subscribe(),
            settings: self.settings.subscribe(),
            config,
            cache: None,
            desktop: FakeDesktop::default(),
            clock: SystemClock::new(),
            protects: self.marks.clone().map(|marks| marks as _),
            events: EventSink::new(tx),
        });
        tokio::spawn(opened.run);
        // What the reading hub was given is passed on.
        let inputs = opened.inputs;
        tokio::spawn(async move {
            while let Some(input) = waiting.recv().await {
                if inputs.send(input).is_err() {
                    break;
                }
            }
        });
        let (writer, tasks) = mpsc::unbounded_channel();
        self.inputs.send(Input::Writer(writer.clone())).unwrap();
        let mails = calendar::Input::Mails {
            reading: self.inputs.clone(),
            writing: writer,
        };
        calendar.send(mails).unwrap();
        let look = CalendarCommand::Show {
            request: 1,
            view: View::Month,
            goal: Goal::Today,
            fits: Fits {
                days: 7,
                columns: 3,
                month: Room::Lines(3),
            },
        };
        calendar.send(calendar::Input::Command(look)).unwrap();
        tasks
    }
}

fn is_accepted(text: &str) -> bool {
    text.contains("PARTSTAT=ACCEPTED")
}

#[tokio::test]
async fn an_accepted_invitation_is_in_the_calendar_before_its_mail_is_in_the_outbox() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, None, UndoWindow::Off).await;
    both.open();
    let card = both.card(|card, _| card.can_answer).await;
    let calendar = card.calendar.unwrap();
    assert!(calendar.takes_answer && !calendar.is_looking && calendar.event.is_none());
    assert_eq!(both.file(), None, "an invitation is put nowhere by itself");
    both.answers(InvitationAnswer::Accepted);
    both.hears_of_the_order().await;
    assert!(is_accepted(&both.file().unwrap()));
    let card = both
        .card(|card, calendar| {
            card.by_mail
                .as_ref()
                .is_some_and(|mail| mail.draft.is_some())
                && calendar.event.is_some()
        })
        .await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    assert_eq!(both.orders().await, 1);
    assert_eq!(card.calendar.unwrap().trouble, None);
}

/// Its mail is stored with the change and goes by itself after it: so before the yes there is neither.
#[tokio::test]
async fn an_answer_to_somebody_marked_is_in_the_calendar_only_after_the_yes() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, None, UndoWindow::Off).await;
    let marks = Arc::clone(both.bench.marks.as_ref().unwrap());
    marks.are(&[PRIYA]);
    both.open();
    both.card(|card, _| card.can_answer).await;
    both.answers(InvitationAnswer::Accepted);
    let asked = both.bench.find(|event| match event {
        ReadingEvent::AnswerAsks {
            answer,
            comment,
            marked,
            ..
        } => Some((answer, comment, marked)),
        _ => None,
    });
    let (answer, comment, marked) = asked.await;
    assert_eq!(
        (answer, comment.as_str()),
        (InvitationAnswer::Accepted, "See you.")
    );
    assert!(marked.is_certain);
    let named: Vec<_> = marked
        .people
        .iter()
        .map(|one| one.address.as_str())
        .collect();
    assert_eq!(named, [PRIYA]);
    let card = both.card(|card, _| card.can_answer).await;
    assert!(card.answer.is_none() && card.progress == AnswerProgress::None);
    both.settle().await;
    let takes = both
        .bench
        .store
        .meeting_takes(both.bench.account(), "m1".to_owned());
    assert!(takes.await.unwrap().is_empty(), "nothing waits");
    assert_eq!((both.dav.count("PUT"), both.orders().await), (0, 0));

    both.bench.send(ReadingCommand::AnswerReadably {
        message: both.id,
        answer,
        propose: None,
        comment,
        agreed: marked,
    });
    both.hears_of_the_order().await;
    assert!(is_accepted(&both.file().unwrap()));
    assert_eq!(both.orders().await, 1);
}

#[tokio::test]
async fn an_answer_that_is_taken_back_leaves_nothing_anywhere() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, None, UndoWindow::Seconds30).await;
    both.open();
    both.card(|card, _| card.can_answer).await;
    both.answers(InvitationAnswer::Accepted);
    let waits = |card: &Invitation| {
        matches!(
            card.progress,
            AnswerProgress::Waiting { delayed: false, .. }
        )
    };
    let card = both.card(|card, _| waits(card)).await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    // Another answer takes its place, and is alone. For the organiser's side it is the later one, however soon it comes.
    let first = both.given_at().await;
    both.answers(InvitationAnswer::Tentative);
    let is_maybe = |card: &Invitation| card.answer == Some(InvitationAnswer::Tentative);
    both.card(|card, _| waits(card) && is_maybe(card)).await;
    assert!(both.given_at().await > first);
    both.bench
        .send(ReadingCommand::UndoAnswer { message: both.id });
    let card = both.card(|card, _| card.answer.is_none()).await;
    assert!(card.can_answer && card.progress == AnswerProgress::None);
    both.settle().await;
    assert_eq!((both.dav.count("PUT"), both.orders().await), (0, 0));
}

#[tokio::test]
async fn a_declined_invitation_is_a_mail_and_nothing_else() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, None, UndoWindow::Off).await;
    both.open();
    both.card(|card, _| card.can_answer).await;
    both.answers(InvitationAnswer::Declined);
    let handed = async {
        loop {
            if let writing::Input::Meeting(MeetingTask::Answer { reply, .. }) =
                both.tasks.recv().await.unwrap()
            {
                break reply.answer;
            }
        }
    };
    let handed = tokio::time::timeout(PATIENCE, handed).await.unwrap();
    assert_eq!(handed, InvitationAnswer::Declined);
    assert_eq!(both.dav.count("PUT"), 0);
}

#[tokio::test]
async fn another_room_is_brought_in_by_the_button_and_nobody_gets_a_mail() {
    let raw = Said {
        sequence: 1,
        room: "Room 2",
        ..meeting()
    };
    let raw = raw.mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, Some(&accepted()), UndoWindow::Off).await;
    let before = both.held();
    both.open();
    let card = both
        .card(|_, calendar| calendar.offer == Some(CalendarOffer::Update))
        .await;
    assert!(!card.can_answer);
    let calendar = card.calendar.unwrap();
    assert_eq!(calendar.stays, Some(InvitationAnswer::Accepted));
    assert!(calendar.event.is_some());
    assert_eq!(both.held(), before, "nobody can tell who sent it");
    both.takes();
    let card = both.card(|_, calendar| calendar.is_up_to_date).await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    assert_eq!(card.notes, [] as [crate::reading::view::InvitationNote; 0]);
    let now = both.held().unwrap();
    assert!(now.contains("Room 2") && is_accepted(&now), "{now}");
    assert_eq!(both.orders().await, 0);
}

#[tokio::test]
async fn a_cancelled_meeting_goes_when_the_user_says_so() {
    let raw = Said {
        sequence: 1,
        ..meeting()
    };
    let raw = raw.mail("CANCEL", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, Some(&accepted()), UndoWindow::Off).await;
    both.open();
    both.card(|card, _| card.state == InvitationState::Cancelled { in_calendar: true })
        .await;
    assert!(both.held().is_some());
    let id = both.id;
    both.bench
        .send(ReadingCommand::RemoveFromCalendar { message: id });
    both.card(|_, calendar| calendar.event.is_none()).await;
    both.until(|both| both.held().is_none()).await;
    assert_eq!(both.orders().await, 0);
}

#[tokio::test]
async fn a_guests_answer_comes_onto_the_list_by_the_button() {
    let raw = Said {
        guest: format!("ATTENDEE;CN=Lena;PARTSTAT=TENTATIVE:mailto:{LENA}"),
        ..own()
    };
    let raw = raw.mail("REPLY", "Lena <lena@example.com>");
    let mut both = Both::new(&raw, Some(&own()), UndoWindow::Off).await;
    both.open();
    let card = both
        .card(|_, calendar| calendar.offer == Some(CalendarOffer::GuestList))
        .await;
    assert_eq!(card.state, InvitationState::Guest);
    let guest = card.calendar.unwrap().guest.unwrap();
    assert_eq!(guest.answer, InvitationAnswer::Tentative);
    assert!(!guest.is_on_list);
    both.takes();
    // It can be taken back for a while, as the toast says.
    both.card(|_, calendar| calendar.progress == CalendarProgress::Waiting)
        .await;
    both.bench
        .send(ReadingCommand::UndoAnswer { message: both.id });
    both.card(|_, calendar| calendar.progress == CalendarProgress::None)
        .await;
    assert_eq!(both.held().unwrap(), own().file());
    both.takes();
    both.card(|_, calendar| {
        calendar
            .guest
            .as_ref()
            .is_some_and(|guest| guest.is_on_list)
    })
    .await;
    assert!(both.held().unwrap().contains("PARTSTAT=TENTATIVE"));
}

/// Whoever isn't the organiser gets nothing into the calendar, not even with the user's press.
#[tokio::test]
async fn a_stranger_changes_nothing() {
    for method in ["REQUEST", "CANCEL"] {
        let raw = Said {
            sequence: 7,
            in_days: 4,
            ..meeting()
        };
        let raw = raw.mail(method, "Sam <sam@example.net>");
        let mut both = Both::new(&raw, Some(&accepted()), UndoWindow::Off).await;
        let before = both.held();
        both.open();
        let card = both.card(|_, calendar| calendar.event.is_some()).await;
        assert!(!card.can_answer, "{method}");
        assert_eq!(card.calendar.unwrap().offer, None, "{method}");
        both.takes();
        both.answers(InvitationAnswer::Accepted);
        let id = both.id;
        both.bench
            .send(ReadingCommand::RemoveFromCalendar { message: id });
        both.settle().await;
        assert_eq!(both.held(), before, "{method}");
        assert_eq!((both.dav.count("PUT"), both.dav.count("DELETE")), (0, 0));
        assert_eq!(both.orders().await, 0);
    }
}

/// Only a sender who is proven changes the calendar without being asked for, and only once.
#[tokio::test]
async fn a_proven_change_is_taken_over_by_itself() {
    for is_proven in [true, false] {
        let raw = Said {
            sequence: 1,
            in_days: 4,
            ..meeting()
        };
        let raw = raw.mail("REQUEST", "Priya <priya@example.com>");
        let mut both = Both::new(&raw, Some(&accepted()), UndoWindow::Off).await;
        let before = both.held();
        both.open();
        both.card(|card, _| card.can_answer).await;
        if is_proven {
            let (body, _) = both.bench.store.body(both.id).await.unwrap().unwrap();
            let kept = body.meeting.unwrap();
            let proven = kept.replace("\"Unknown\"", "\"Checked\"");
            assert_ne!(proven, kept, "{kept}");
            both.bench
                .store
                .keep_meeting(both.id, proven)
                .await
                .unwrap();
        }
        both.open();
        if is_proven {
            let is_new = |card: &Invitation| card.instead_of.is_none();
            let card = both.card(|card, _| card.can_answer && is_new(card)).await;
            // The answer was to another time.
            assert_eq!(card.answer, None);
            let now = both.held().unwrap();
            assert!(now.contains(&day(4)) && !is_accepted(&now), "{now}");
        } else {
            both.settle().await;
            assert_eq!(both.held(), before);
        }
        assert_eq!(both.dav.count("PUT"), usize::from(is_proven));
        assert_eq!(both.orders().await, 0);
    }
}

#[tokio::test]
async fn a_calendar_that_refuses_it_keeps_nobody_waiting() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, None, UndoWindow::Off).await;
    both.open();
    both.card(|card, _| card.can_answer).await;
    both.dav.fail("PUT", "", Fault::status(403), 1_000);
    both.answers(InvitationAnswer::Accepted);
    let card = both
        .card(|_, calendar| calendar.trouble == Some(CalendarTrouble::NotTaken))
        .await;
    // Priya gets the answer all the same, once.
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    assert_eq!((both.orders().await, both.file()), (1, None));
    both.dav.recover();
    let id = both.id;
    both.bench
        .send(ReadingCommand::TryCalendarAgain { message: id });
    both.card(|_, calendar| calendar.trouble.is_none() && calendar.event.is_some())
        .await;
    assert!(is_accepted(&both.file().unwrap()));
    assert_eq!(both.orders().await, 1);
}

/// The server put the meeting there and tells the organiser of whatever is written: once the mail is out it isn't asked again.
#[tokio::test]
async fn a_server_that_would_tell_again_is_not_tried_again() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let manner = Manner {
        schedules: true,
        ..Manner::default()
    };
    let held = Some(meeting().servers());
    let mut both = Both::beside(&raw, held, UndoWindow::Off, manner).await;
    both.open();
    both.card(|card, calendar| card.can_answer && calendar.takes_answer)
        .await;
    both.dav.fail("PUT", "", Fault::status(403), 1_000);
    both.answers(InvitationAnswer::Accepted);
    let card = both
        .card(|_, calendar| calendar.trouble == Some(CalendarTrouble::NotTakenForGood))
        .await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    assert_eq!(both.orders().await, 1);
    both.dav.recover();
    let tried = both.dav.count("PUT");
    let id = both.id;
    both.bench
        .send(ReadingCommand::TryCalendarAgain { message: id });
    both.settle().await;
    assert_eq!(both.dav.count("PUT"), tried);
    assert_eq!(both.held().unwrap(), meeting().servers());
    assert_eq!((both.dav.told(), both.orders().await), (Vec::new(), 1));
}

/// While the user looked at Thursday, it was moved in the calendar: they answered something that isn't any more.
#[tokio::test]
async fn an_answer_to_a_time_that_is_gone_is_not_sent() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, Some(&meeting()), UndoWindow::Off).await;
    both.open();
    both.card(|card, _| card.can_answer).await;
    let later = Said {
        sequence: 1,
        in_days: 5,
        ..meeting()
    };
    both.dav.put("work", HELD, later.file());
    both.answers(InvitationAnswer::Accepted);
    // The calendar is further than the mail now, which its card says.
    both.card(|card, _| card.state == InvitationState::OutOfDate)
        .await;
    assert_eq!(both.held().unwrap(), later.file());
    assert_eq!(both.orders().await, 0);
}

/// Nobody can say which of two is meant, so nothing is offered that could touch the wrong one.
#[tokio::test]
async fn two_meetings_of_one_number_leave_the_card_without_buttons() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, Some(&meeting()), UndoWindow::Off).await;
    both.open();
    both.card(|card, _| card.can_answer).await;
    both.dav.put("work", "again.ics", meeting().file());
    both.refresh();
    let card = both.card(|_, calendar| calendar.is_looking).await;
    let calendar = card.calendar.unwrap();
    assert!(!card.can_answer && calendar.event.is_none() && calendar.offer.is_none());
    both.answers(InvitationAnswer::Accepted);
    both.takes();
    both.settle().await;
    assert_eq!((both.dav.count("PUT"), both.orders().await), (0, 0));
}

#[tokio::test]
async fn what_else_is_then_comes_from_the_users_own_calendars() {
    let raw = meeting().mail("REQUEST", "Priya <priya@example.com>");
    let mut both = Both::new(&raw, None, UndoWindow::Off).await;
    both.open();
    both.card(|card, _| card.availability == Availability::Free)
        .await;
    let walk = accepted().file().replace("UID:m1", "UID:walk");
    both.dav.put("work", "walk.ics", walk);
    both.refresh();
    let is_taken = |card: &Invitation| matches!(&card.availability, Availability::Conflicts(with) if with.len() == 1);
    both.card(|card, _| is_taken(card)).await;
    // The same for another time that is looked at.
    let start = jiff::Timestamp::now().as_millisecond();
    let hour = |hours: i64| Timestamp::from_unix_millis(start + hours * 3_600_000);
    both.bench.send(ReadingCommand::QueryCalendar {
        request: 5,
        message: both.id,
        from: hour(0),
        until: hour(5 * 24),
    });
    let busy = both.bench.find(|event| match event {
        ReadingEvent::Calendar { request: 5, busy } => Some(busy),
        _ => None,
    });
    let busy = busy.await.unwrap();
    assert_eq!(busy.len(), 1);
}
