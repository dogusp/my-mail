//! Mail beside calendars that do not answer: the hubs of mail, writing and calendars as the core opens them, over one store and with the
//! same clients.

use my_mail_compose::UndoWindow;
use my_mail_dav::fake::{FakeDav, Fault, Manner};
use wiremock::{Mock, ResponseTemplate, matchers};

use super::*;
use crate::agenda::clock::SystemClock;
use crate::calendar::places::Places;
use crate::calendar::{CalendarCommand, Fits, Goal, Room, View};
use crate::settings::Settings;
use crate::writing::{
    Closed, ComposeId, Field, Start, WritingCommand, WritingConfig, WritingEvent,
};

/// Far longer than any test waits.
const FOR_EVER: Duration = Duration::from_hours(1);
const COMPOSE: ComposeId = ComposeId(1);

/// The calendars' hub, which is asked for this week.
fn calendars_of(
    bench: &Bench,
    settings: &watch::Sender<Settings>,
) -> (
    mpsc::UnboundedSender<crate::calendar::Input>,
    JoinHandle<()>,
) {
    let (tx, _told) = mpsc::unbounded_channel();
    let calendar = crate::calendar::open(crate::calendar::Parts {
        store: bench.store.clone(),
        clients: bench.clients.clone(),
        mailboxes: bench.mailboxes.subscribe(),
        places: Places::default(),
        settings: settings.subscribe(),
        network: bench.network.subscribe(),
        config: my_mail_sync::CalendarConfig::default(),
        cache: None,
        desktop: crate::agenda::tests::hub::FakeDesktop::default(),
        clock: SystemClock::new(),
        protects: None,
        events: EventSink::new(tx),
    });
    let look = CalendarCommand::Show {
        request: 1,
        view: View::Week,
        goal: Goal::Today,
        fits: Fits {
            days: 7,
            columns: 3,
            month: Room::Lines(3),
        },
    };
    let look = crate::calendar::Input::Command(look);
    calendar.inputs.send(look).unwrap();
    (calendar.inputs, tokio::spawn(calendar.run))
}

/// The writing hub, which is told to write a mail and to send it.
fn writes(
    bench: &Bench,
    account: AccountId,
    settings: &watch::Sender<Settings>,
) -> (
    mpsc::UnboundedSender<crate::writing::Input>,
    Events,
    JoinHandle<()>,
) {
    let (tx, told) = mpsc::unbounded_channel();
    let told = Events::new(told);
    let writing = crate::writing::open(crate::writing::Parts {
        config: WritingConfig::default(),
        store: bench.store.clone(),
        clients: bench.clients.clone(),
        mailboxes: bench.mailboxes.subscribe(),
        network: bench.network.subscribe(),
        settings: settings.subscribe(),
        notify: None,
        mail: bench.inputs.clone(),
        reading: None,
        from_files: crate::reading::FromFiles::default(),
        copies: crate::reading::files::Copies::new(None),
        accounts: None,
        events: EventSink::new(tx),
        protects: None,
        opens: None,
        key_news: None,
        keys_say: None,
    });
    for command in [
        WritingCommand::Open {
            compose: COMPOSE,
            start: Start::New {
                account: Some(account),
            },
        },
        WritingCommand::AddRecipients {
            compose: COMPOSE,
            field: Field::To,
            text: "bo@example.com".to_owned(),
        },
        WritingCommand::SetSubject {
            compose: COMPOSE,
            subject: "While they hang".to_owned(),
        },
        WritingCommand::Edited { compose: COMPOSE },
        WritingCommand::Content {
            compose: COMPOSE,
            body: "<p>Hello</p>".to_owned(),
            signature: None,
            quote: None,
        },
        WritingCommand::Send {
            compose: COMPOSE,
            anyway: false,
        },
    ] {
        writing
            .inputs
            .send(crate::writing::Input::Command(command))
            .unwrap();
    }
    (writing.inputs, told, tokio::spawn(writing.run))
}

/// Asks the calendar hub for a week, and waits until the hanging server was asked for it. Then new mail comes in and another one leaves.
async fn mail_goes_on(mut bench: Bench, asked: impl AsyncFn(&Bench) -> usize) {
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    let before = bench.ids(list).await.len();

    let settings = watch::Sender::new(Settings {
        undo_send: UndoWindow::Off,
        ..Settings::default()
    });
    let (calendar, calendars) = calendars_of(&bench, &settings);
    let is_asked = async {
        while asked(&bench).await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(PATIENCE, is_asked)
        .await
        .expect("the calendars are asked for");

    // Mail comes in.
    bench
        .refresh_after(|state| {
            state.add_message("m-new", "f-inbox", 500);
        })
        .await;
    bench.named().await;
    let there = bench.ids(list).await;
    assert_eq!(there.len(), before + 1);
    assert!(there.iter().any(|id| id == "m-new"));

    // And mail leaves.
    let (writing, mut told, writer) = writes(&bench, account, &settings);
    let leaves = async {
        loop {
            if let Some(Event::Writing(WritingEvent::Closed {
                how: Closed::Sending(_),
                ..
            })) = told.recv().await
            {
                break;
            }
        }
        while !(bench.fake.mailbox().writes.iter()).any(|write| write.ends_with("/send")) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(PATIENCE, leaves)
        .await
        .expect("it is sent while the calendars hang");

    // The hubs stop although an answer is still missing.
    let (reply, done) = oneshot::channel();
    let end = crate::writing::Input::Shutdown(reply);
    writing.send(end).unwrap();
    done.await.unwrap();
    writer.await.unwrap();
    let (reply, done) = oneshot::channel();
    let end = crate::calendar::Input::Shutdown(reply);
    calendar.send(end).unwrap();
    tokio::time::timeout(PATIENCE, done)
        .await
        .expect("the calendars stop")
        .unwrap();
    calendars.await.unwrap();
    bench.stop().await;
}

/// Mail and calendars are at Microsoft, with one client and its few places for requests.
#[tokio::test]
async fn mail_comes_and_goes_while_the_calendars_at_microsoft_hang() {
    let fake = FakeGraph::start().await;
    Mock::given(matchers::path_regex("(?i)/(calendar|events)"))
        .respond_with(ResponseTemplate::new(200).set_delay(FOR_EVER))
        .with_priority(1)
        .mount(fake.server())
        .await;
    // Nobody gives up on the answer while the test runs.
    let graph = fake
        .config()
        .with_timeouts(Duration::from_secs(5), FOR_EVER);
    let bench = Bench::with_graph(1, fake, graph).await;
    let asked = async |bench: &Bench| {
        let all = bench.fake.server().received_requests().await.unwrap();
        let path = |one: &wiremock::Request| one.url.path().to_ascii_lowercase();
        (all.iter().map(path))
            .filter(|path| path.contains("/calendar") || path.contains("/events"))
            .count()
    };
    mail_goes_on(bench, asked).await;
}

/// The calendars are at a server of their own.
#[tokio::test]
async fn mail_comes_and_goes_while_a_calendar_server_hangs() {
    let calendars = FakeDav::start(Manner::default()).await;
    let client = calendars.client(my_mail_dav::Kind::Calendars).await;
    calendars.clear_requests();
    for method in ["PROPFIND", "REPORT", "OPTIONS", "GET"] {
        calendars.fail(method, "", Fault::Late(FOR_EVER), usize::MAX);
    }
    let bench = Bench::new(1, |_| {}).await;
    let account = bench.account(0);
    let tokens = Tokens {
        calendars: Some(client),
        ..Tokens::default()
    };
    bench.mailboxes.send_replace(vec![(account, tokens)]);
    mail_goes_on(bench, async |_: &Bench| calendars.requests().len()).await;
}
