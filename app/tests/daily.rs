//! The agenda, the next-meeting card and the notifications end to end, on a desk of its own ([`desk`]) with
//! a mailbox and a calendar on the fake Microsoft Graph and a fake notification server on the desk's private
//! bus: nothing here reaches the screen of whoever runs the tests.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use desk::{App, Desk, Visit, first_sign_in, keysym};
use my_mail_model::{Day, Timestamp};
use serde_json::{Value, json};
use wiremock::ResponseTemplate;
use zbus::OwnedVariant;
use zbus::object_server::SignalEmitter;

const MINUTE: i64 = 60_000;
const TEAMS: &str = "https://teams.microsoft.com/l/meetup-join/1";
const SERVER: &str = "/org/freedesktop/Notifications";

/// The time `after` minutes from now, as Graph writes it.
fn at(after: i64) -> String {
    let millis = Timestamp::now().unix_millis() + after * MINUTE;
    let (year, month, day) = Day::from_epoch_days(millis.div_euclid(24 * 60 * MINUTE))
        .unwrap()
        .date();
    let minutes = millis.rem_euclid(24 * 60 * MINUTE) / MINUTE;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:00",
        minutes / 60,
        minutes % 60
    )
}

fn event(id: &str, start: i64, end: i64) -> Value {
    json!({
        "id": id,
        "subject": format!("Subject of {id}"),
        "isAllDay": false,
        "isCancelled": false,
        "showAs": "busy",
        "type": "singleInstance",
        "responseStatus": {"response": "accepted"},
        "onlineMeeting": {"joinUrl": TEAMS},
        "webLink": "https://outlook.office365.com/owa/?itemid=1",
        "organizer": {"emailAddress": {"name": "Someone Else", "address": "someone@example.com"}},
        "attendees": [{
            "type": "required",
            "status": {"response": "accepted"},
            "emailAddress": {"name": "Someone Third", "address": "third@example.com"},
        }],
        "bodyPreview": "Preview of the round",
        "start": {"dateTime": at(start), "timeZone": "UTC"},
        "end": {"dateTime": at(end), "timeZone": "UTC"},
    })
}

/// A notification on the fake screen.
#[derive(Debug, Clone)]
struct OnScreen {
    id: u32,
    title: String,
    body: String,
    /// Names and labels, in turn.
    actions: Vec<String>,
}

#[derive(Debug, Default)]
struct Screen {
    shown: Vec<OnScreen>,
    closed: Vec<u32>,
}

struct FakeServer(Arc<Mutex<Screen>>);

#[allow(clippy::unused_self)] // methods of the standard's interface
#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeServer {
    fn get_capabilities(&self) -> Vec<String> {
        vec!["actions".to_owned(), "body".to_owned()]
    }

    #[allow(clippy::too_many_arguments)] // the standard has them
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> u32 {
        // The standard has them; this server has no use for them.
        let _ = (app_name, replaces_id, app_icon, hints, expire_timeout);
        let mut screen = self.0.lock().unwrap();
        let id = u32::try_from(screen.shown.len()).unwrap() + 1;
        screen.shown.push(OnScreen {
            id,
            title: summary,
            body,
            actions,
        });
        id
    }

    fn close_notification(&self, id: u32) {
        self.0.lock().unwrap().closed.push(id);
    }

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        token: &str,
    ) -> zbus::Result<()>;
}

/// The desktop's side of the notifications.
struct Desktop {
    connection: zbus::Connection,
    screen: Arc<Mutex<Screen>>,
}

impl Desktop {
    fn new(desk: &Desk) -> Self {
        let screen = Arc::new(Mutex::new(Screen::default()));
        let server = FakeServer(Arc::clone(&screen));
        let connection = desk
            .runtime
            .block_on(
                zbus::connection::Builder::address(desk.address.as_str())
                    .name("org.freedesktop.Notifications")
                    .serve_at(SERVER, server)
                    .build(),
            )
            .unwrap();
        Self { connection, screen }
    }

    fn count(&self) -> usize {
        self.screen.lock().unwrap().shown.len()
    }

    /// Waits for the notification number `count`, the last one there is.
    fn wait(&self, desk: &Desk, count: usize) -> OnScreen {
        desk.wait_until("a notification", |_| self.count() >= count);
        let screen = self.screen.lock().unwrap();
        assert_eq!(screen.shown.len(), count);
        screen.shown[count - 1].clone()
    }

    /// Presses the button `label`, or the notification itself when that is empty.
    fn click(&self, desk: &Desk, shown: &OnScreen, label: &str) {
        let key = if label.is_empty() {
            "default"
        } else {
            let mut pairs = shown.actions.chunks(2);
            &pairs.find(|pair| pair[1] == label).expect("the button")[0]
        };
        desk.runtime.block_on(async {
            let emitter = SignalEmitter::new(&self.connection, SERVER).unwrap();
            let token = "desktop-notification_TIME4711";
            FakeServer::activation_token(&emitter, shown.id, token)
                .await
                .unwrap();
            FakeServer::action_invoked(&emitter, shown.id, key)
                .await
                .unwrap();
        });
    }
}

/// A message that comes now, and F9 to hear of it.
fn mail_comes(desk: &Desk, app: &App, id: &str) {
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.add_message(id, "f-inbox", 2_600_000);
        let message = mailbox.messages.get_mut(id).unwrap();
        let now = json!(format!("{}Z", at(0)));
        message
            .properties
            .insert("receivedDateTime".to_owned(), now);
    }
    app.press(&[keysym::F9]);
}

fn fill(desk: &Desk) {
    let mut mailbox = desk.graph.mailbox();
    mailbox.fill("f-inbox", 5);
    let events = [event("round", -5, 40), event("workshop", 60, 120)];
    let view = ResponseTemplate::new(200).set_body_json(json!({ "value": events }));
    mailbox.serve("GET /calendarView", view);
}

/// Settings → Notifications, with the keyboard: no notifications and no card.
fn turn_both_off(app: &mut App) {
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    loop {
        app.press(&[keysym::DOWN]);
        // At the last section nothing is logged any more, and this fails.
        if app
            .expect("settings section shown")
            .contains("Notifications")
        {
            break;
        }
    }
    app.press(&[keysym::TAB]);
    app.focus("showNotifications");
    app.press(&[keysym::SPACE]);
    app.press(&[keysym::TAB]);
    app.focus("showReminders");
    app.press(&[keysym::TAB]);
    app.focus("showNextMeeting");
    app.press(&[keysym::SPACE]);
    app.expect("next meeting shown state=\"hidden\"");
    app.press(&[keysym::ESCAPE]);
    app.focus("agendaControl");
}

#[test]
fn a_day_with_meetings_and_mail() {
    let Some(desk) = Desk::new() else {
        return;
    };
    fill(&desk);
    let desktop = Desktop::new(&desk);
    let mut app = desk.app_at_noon();
    first_sign_in(&desk, &mut app);
    // In any order with the sign-in, which may have read past them.
    for line in [
        "next meeting shown state=\"meeting\" joinable=true",
        "agenda shown state=\"rows\" rows=3 current=-1 now=false joinable=1",
        "sync state shown state=\"synced\"",
    ] {
        if !app.seen.iter().any(|seen| seen.contains(line)) {
            app.expect(line);
        }
    }
    assert_eq!(desktop.count(), 0, "a first load is no news");

    // The calendar opens at the work week; the agenda is its fifth view, at the present time: the first meeting and its details.
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("calendarHours");
    app.press(&[keysym::CONTROL, keysym::ALT, u32::from(b'5')]);
    app.expect_each(&["focus moved item=agendaControl ", "agenda row revealed"]);
    app.press(&[keysym::DOWN]);
    app.expect_each(&[
        "agenda shown state=\"rows\"",
        "meeting shown state=\"event\" joinable=true people=2",
    ]);

    // "Join": the portal opens exactly the core's link. When it cannot, the toast has it.
    let join = |app: &mut App, visit: Visit, times: usize| {
        desk.visits.lock().unwrap().push(visit);
        app.press(&[keysym::RETURN]);
        desk.wait_until("the meeting's link is opened", |desk| {
            let opened = desk.opened();
            opened.iter().filter(|(_, link)| link == TEAMS).count() == times
        });
    };
    app.press(&[keysym::RETURN]);
    app.focus("detailsJoin");
    join(&mut app, Visit::Stay, 1);
    app.expected_warnings.push("could not open");
    join(&mut app, Visit::Fail, 2);
    app.expect("toast shown");
    app.press(&[keysym::ESCAPE]);
    app.focus("agendaControl");

    // Mail comes while the agenda hides the list. A click brings mail back, with the message.
    mail_comes(&desk, &app, "first");
    let shown = desktop.wait(&desk, 1);
    assert_eq!(shown.title, "Someone");
    assert!(shown.body.contains("Subject first"), "{shown:?}");
    desktop.click(&desk, &shown, "");
    app.expect_each(&[
        "notification clicked kind=\"Notify.OpenMessage\"",
        "main window raised permitted=true timed=true",
        "command command=\"show-mail\"",
        "message selected row=0",
    ]);

    // Now the list is looked at: nothing pops up over what is seen.
    mail_comes(&desk, &app, "seen");
    app.expect("rows=7 ");
    // "Archive" without the window: the agenda stays.
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("agendaControl");
    mail_comes(&desk, &app, "second");
    let shown = desktop.wait(&desk, 2);
    app.drain();
    desktop.click(&desk, &shown, "Archive");
    desk.wait_until("it is archived", |desk| {
        desk.graph.mailbox().messages["second"].folder == "f-archive"
    });
    let after = app.drain();
    assert!(
        !after.iter().any(|line| line.contains("main window raised")),
        "{after:#?}"
    );
    mail_comes(&desk, &app, "third");
    let shown = desktop.wait(&desk, 3);
    desktop.click(&desk, &shown, "Mark as read");
    desk.wait_until("it is read", |desk| {
        desk.graph.mailbox().messages["third"].read
    });

    turn_both_off(&mut app);
    mail_comes(&desk, &app, "quiet");
    app.expect("rows=9 ");
    // Longer than mail is gathered for one notification.
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(desktop.count(), 3, "none is wanted");
    app.quit();

    // The choice is kept: after another start there is no card either.
    let mut app = desk.app();
    app.expect_each(&[
        "sync state shown state=\"synced\"",
        "agenda shown state=\"rows\"",
    ]);
    app.drain();
    assert!(
        !app.seen
            .iter()
            .any(|line| line.contains("next meeting shown state=\"meeting\"")),
        "the card was turned off"
    );
    app.quit();
}
