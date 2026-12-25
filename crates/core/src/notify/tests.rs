//! What is told of, and what comes of it: the hub over a real store and a fake notification server
//! on a private bus.

use std::time::Duration;

use my_mail_model::{
    AccountId, AppRegistration, ClaimedAddress, Classification, DeltaCursor, DisplayName,
    FlagStatus, FolderId, FolderName, FolderRole, IdentityKey, Importance, ListScope, MailAction,
    Mailbox, MeetingMessage, MessageId, NewAccount, Preview, RemoteFolder, RemoteMessage, Subject,
    Timestamp,
};
use my_mail_store::{FolderChange, FolderPage, MessageChange, MessagePage, Store};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use super::server::tests::{FakeDesktop, OnScreen};
use super::*;
use crate::{Event, Events, NotificationContent};

const PATIENCE: Duration = Duration::from_secs(20);
const QUIET: Duration = Duration::from_millis(300);
/// When my-mail started, in these tests.
const START: i64 = 1_800_000_000_000;
const WORK: &str = "00000000-0000-4000-8000-0000000000aa";
/// Microsoft's directory of personal accounts.
const PERSONAL: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";

fn person(name: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(&format!("{}@example.com", name.to_lowercase())),
    }
}

fn mail(id: &str, from: &str) -> RemoteMessage {
    RemoteMessage {
        server_id: id.parse().unwrap(),
        conversation: None,
        from: Some(person(from)),
        sender: None,
        to: Vec::new(),
        cc: Vec::new(),
        subject: Subject::new("Budget"),
        preview: Preview::new("Here it is."),
        received_at: Timestamp::from_unix_millis(START + 1_000),
        sent_at: None,
        read: false,
        draft: false,
        flag: FlagStatus::NotFlagged,
        flag_dates: None,
        categories: Vec::new(),
        importance: Importance::Normal,
        has_attachments: false,
        meeting: None,
        classification: Classification::Focused,
        size: None,
        protection: None,
    }
}

struct Account {
    id: AccountId,
    inbox: FolderId,
    archive: FolderId,
}

struct Bench {
    desktop: FakeDesktop,
    store: Store,
    accounts: Vec<Account>,
    settings: watch::Sender<Settings>,
    agenda: mpsc::UnboundedReceiver<agenda::Input>,
    calendar: mpsc::UnboundedReceiver<calendar::Input>,
    contacts: mpsc::UnboundedReceiver<contacts::Input>,
    reminders: mpsc::UnboundedSender<calendar::Note>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Bench {
    async fn new() -> Self {
        let desktop = FakeDesktop::with_server(&["actions", "body", "body-markup"]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let mut accounts = Vec::new();
        for (n, tenant) in [(1, WORK), (2, PERSONAL)] {
            accounts.push(account(&store, n, tenant).await);
        }
        let settings = watch::Sender::new(Settings::default());
        let (agenda_tx, agenda) = mpsc::unbounded_channel();
        let (calendar_tx, calendar) = mpsc::unbounded_channel();
        let (contacts_tx, contacts) = mpsc::unbounded_channel();
        let (reminders, told) = mpsc::unbounded_channel();
        let (tx, rx) = mpsc::unbounded_channel();
        let opened = open(Parts {
            store: store.clone(),
            settings: settings.subscribe(),
            bus: Some(desktop.bus()),
            agenda: Some(agenda_tx),
            calendar: Some(calendar_tx),
            contacts: Some(contacts_tx),
            reminders: Some(told),
            since: Timestamp::from_unix_millis(START),
            pace: Pace {
                gather: Duration::from_millis(80),
                gather_most: Duration::from_millis(400),
                look: Duration::from_millis(10),
            },
            events: EventSink::new(tx),
        });
        Self {
            desktop,
            store,
            accounts,
            settings,
            agenda,
            calendar,
            contacts,
            reminders,
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            _dir: dir,
        }
    }

    fn tell(&self, input: Input) {
        self.inputs.send(input).unwrap();
    }

    fn command(&self, command: NotifyCommand) {
        self.tell(Input::Command(command));
    }

    /// Writes messages into a folder, as a sync does; the new ones.
    async fn put(&self, folder: FolderId, messages: Vec<RemoteMessage>) -> Vec<MessageId> {
        let page = MessagePage {
            changes: messages.into_iter().map(MessageChange::Upsert).collect(),
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        let applied = self.store.apply_message_page(folder, page).await.unwrap();
        applied.added
    }

    /// Mail comes into the Inbox of an account.
    async fn comes(&self, account: usize, messages: Vec<RemoteMessage>) -> Vec<MessageId> {
        let Account { id, inbox, .. } = self.accounts[account];
        let messages = self.put(inbox, messages).await;
        self.tell(Input::Came {
            account: id,
            messages: messages.clone(),
        });
        messages
    }

    /// Waits until `count` were shown in all.
    async fn shown(&self, count: usize) -> Vec<OnScreen> {
        let until = tokio::time::Instant::now() + PATIENCE;
        while self.desktop.shown().len() < count {
            assert!(tokio::time::Instant::now() < until, "shown in time");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.desktop.shown()
    }

    async fn closed(&self, count: usize) -> Vec<String> {
        let until = tokio::time::Instant::now() + PATIENCE;
        while self.desktop.closed().len() < count {
            assert!(tokio::time::Instant::now() < until, "closed in time");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.desktop.closed()
    }

    /// Nothing more is shown than `count`.
    async fn still(&self, count: usize) {
        tokio::time::sleep(QUIET).await;
        assert_eq!(self.desktop.shown().len(), count);
    }

    async fn event(&mut self) -> NotifyEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
        let Event::Notify(event) = event.expect("an event in time").unwrap() else {
            panic!("another event");
        };
        event
    }

    async fn stop(self) -> FakeDesktop {
        let (reply, done) = oneshot::channel();
        self.tell(Input::Shutdown(reply));
        tokio::time::timeout(PATIENCE, done).await.unwrap().unwrap();
        self.hub.await.unwrap();
        self.desktop
    }
}

async fn account(store: &Store, n: u8, tenant: &str) -> Account {
    let guid = |tail: u8| format!("00000000-0000-4000-8000-0000000000{tail:02x}");
    let id = store
        .add_account(NewAccount::microsoft(
            IdentityKey {
                tenant_id: tenant.parse().unwrap(),
                object_id: guid(n).parse().unwrap(),
            },
            format!("me{n}@example.com").parse().unwrap(),
            DisplayName::new("Test Person"),
            AppRegistration::MyMail,
        ))
        .await
        .unwrap()
        .id;
    let folder = |name: &str, role| {
        FolderChange::Upsert(RemoteFolder {
            server_id: name.parse().unwrap(),
            parent: None,
            name: FolderName::new(name),
            role,
            unread: 0,
            total: 0,
            hidden: false,
        })
    };
    let page = FolderPage {
        changes: vec![
            folder("inbox", FolderRole::Inbox),
            folder("archive", FolderRole::Archive),
        ],
        cursor: DeltaCursor::Done("link".parse().unwrap()),
    };
    let added = store.apply_folder_page(id, page).await.unwrap().added;
    Account {
        id,
        inbox: added[0],
        archive: added[1],
    }
}

fn token(text: &str) -> Activation {
    Activation(Some(text.to_owned()))
}

#[tokio::test]
async fn a_message_is_told_of_and_opens() {
    let mut bench = Bench::new().await;
    let ids = bench.comes(0, vec![mail("a", "Mara")]).await;
    let shown = bench.shown(1).await.remove(0);
    assert_eq!(shown.title, "Mara");
    assert_eq!(shown.body, "Budget\nHere it is.");
    assert_eq!(shown.actions.len(), 6);
    bench
        .desktop
        .press(&shown.id, "default", Some("FAKE"))
        .await;
    let account = bench.accounts[0].id;
    assert_eq!(
        bench.event().await,
        NotifyEvent::OpenMessage {
            account,
            message: ids[0],
            activation: token("FAKE")
        }
    );
    assert!(!format!("{:?}", token("FAKE")).contains("FAKE"));
    assert_eq!(bench.closed(1).await, std::slice::from_ref(&shown.id));
    // It is over: another press means nothing.
    bench.desktop.press(&shown.id, "default", None).await;
    for (id, name, action) in [
        ("b", "archive", MailAction::Archive),
        ("c", "mark-as-read", MailAction::Read(true)),
    ] {
        let count = bench.desktop.shown().len();
        let ids = bench.comes(0, vec![mail(id, "Mara")]).await;
        let shown = bench.shown(count + 1).await.pop().unwrap();
        bench.desktop.press(&shown.id, name, None).await;
        assert_eq!(
            bench.event().await,
            NotifyEvent::Act {
                action,
                account,
                message: ids[0]
            }
        );
    }
    bench.stop().await;
}

#[tokio::test]
async fn only_new_focused_mail_of_others_is_told_of() {
    let bench = Bench::new().await;
    let with = |id: &str, change: fn(&mut RemoteMessage)| {
        let mut message = mail(id, "Mara");
        change(&mut message);
        message
    };
    let quiet = vec![
        with("other", |m| m.classification = Classification::Other),
        with("read", |m| m.read = true),
        with("draft", |m| m.draft = true),
        with("old", |m| {
            m.received_at = Timestamp::from_unix_millis(START - 5 * 60_000 - 1);
        }),
        // From either of the user's accounts.
        with("own", |m| m.from = Some(person("me2"))),
    ];
    bench.comes(0, quiet).await;
    let Account { id, archive, .. } = bench.accounts[0];
    let messages = bench.put(archive, vec![mail("moved", "Mara")]).await;
    bench.tell(Input::Came {
        account: id,
        messages,
    });
    bench.still(0).await;
    // The server's clock may be a little behind.
    let late = with("late", |m| {
        m.received_at = Timestamp::from_unix_millis(START - 4 * 60_000);
    });
    bench.comes(0, vec![late]).await;
    bench.shown(1).await;
    // An account that does not sort its mail has no Other to keep quiet.
    bench.store.set_sorts_focused(id, false).await.unwrap();
    let other = with("together", |m| m.classification = Classification::Other);
    bench.comes(0, vec![other]).await;
    bench.shown(2).await;
    // Turned off, nothing is.
    bench
        .settings
        .send_modify(|settings| settings.notifications = false);
    bench.comes(0, vec![mail("off", "Mara")]).await;
    bench.still(2).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_list_somebody_looks_at_is_not_told_of() {
    let bench = Bench::new().await;
    let inbox = bench.accounts[0].inbox;
    bench.command(NotifyCommand::WindowActive { active: true });
    bench.tell(Input::List(Some(ListScope::Folder(inbox))));
    bench.comes(0, vec![mail("seen", "Mara")]).await;
    bench.still(0).await;
    // Another account's Inbox is not this one.
    bench.comes(1, vec![mail("other", "Mara")]).await;
    bench.shown(1).await;
    bench.tell(Input::List(Some(ListScope::AllInboxes)));
    bench.comes(1, vec![mail("both", "Mara")]).await;
    bench.still(1).await;
    // The agenda in front of it, another list, and another window.
    bench.tell(Input::AgendaShown(true));
    bench.comes(1, vec![mail("c", "Mara")]).await;
    bench.shown(2).await;
    bench.tell(Input::AgendaShown(false));
    bench.tell(Input::List(Some(ListScope::Flagged)));
    bench.comes(1, vec![mail("d", "Mara")]).await;
    bench.shown(3).await;
    bench.tell(Input::List(Some(ListScope::AllInboxes)));
    bench.command(NotifyCommand::WindowActive { active: false });
    bench.comes(1, vec![mail("e", "Mara")]).await;
    bench.shown(4).await;
    bench.stop().await;
}

#[tokio::test]
async fn what_one_check_brings_is_told_together() {
    let mut bench = Bench::new().await;
    bench.comes(1, vec![mail("x", "Travel desk")]).await;
    bench
        .comes(0, vec![mail("a", "Jonas"), mail("b", "Priya")])
        .await;
    let shown = bench.shown(1).await.remove(0);
    assert_eq!(shown.title, "3 new messages");
    assert_eq!(shown.body, "Work: Jonas and Priya\nPersonal: Travel desk");
    assert_eq!(shown.actions, ["default", "Open"]);
    bench.desktop.press(&shown.id, "default", None).await;
    let everywhere = NotifyEvent::OpenInbox {
        account: None,
        activation: Activation(None),
    };
    assert_eq!(bench.event().await, everywhere);
    bench
        .comes(0, vec![mail("c", "Jonas"), mail("d", "Priya")])
        .await;
    let shown = bench.shown(2).await.remove(1);
    assert_eq!(shown.body, "Jonas and Priya");
    bench.desktop.press(&shown.id, "default", None).await;
    let one = NotifyEvent::OpenInbox {
        account: Some(bench.accounts[0].id),
        activation: Activation(None),
    };
    assert_eq!(bench.event().await, one);
    // With two accounts of one kind, their addresses say which is which.
    let third = account(&bench.store, 3, WORK).await;
    let messages = bench.put(third.inbox, vec![mail("e", "Lena")]).await;
    bench.tell(Input::Came {
        account: third.id,
        messages,
    });
    bench.comes(0, vec![mail("f", "Jonas")]).await;
    let shown = bench.shown(3).await.remove(2);
    assert_eq!(shown.body, "me1@example.com: Jonas\nme3@example.com: Lena");
    // Mail that never stops coming is told of all the same.
    for n in 0..12 {
        bench.comes(0, vec![mail(&format!("n{n}"), "Jonas")]).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(bench.desktop.shown().len() >= 4);
    bench.stop().await;
}

#[tokio::test]
async fn the_screen_shows_no_more_than_the_setting_allows() {
    let bench = Bench::new().await;
    let set = |content| {
        bench
            .settings
            .send_modify(|settings| settings.notification_content = content);
    };
    set(NotificationContent::SenderOnly);
    bench.comes(0, vec![mail("a", "Mara")]).await;
    let shown = bench.shown(1).await.pop().unwrap();
    assert_eq!(
        (shown.title.as_str(), shown.body.as_str()),
        ("Mara", "New message")
    );
    assert_eq!(shown.actions.len(), 6);
    set(NotificationContent::NewMailOnly);
    bench.comes(0, vec![mail("b", "Mara")]).await;
    let shown = bench.shown(2).await.pop().unwrap();
    assert_eq!(
        (shown.title.as_str(), shown.body.as_str()),
        ("New mail", "Open my-mail to read it")
    );
    assert_eq!(shown.actions, ["default", "Open"]);
    bench.stop().await;
}

#[tokio::test]
async fn it_goes_away_once_its_mail_was_read_elsewhere() {
    let bench = Bench::new().await;
    bench
        .comes(0, vec![mail("a", "Jonas"), mail("b", "Priya")])
        .await;
    bench.shown(1).await;
    bench.comes(0, vec![mail("c", "Lena")]).await;
    let shown = bench.shown(2).await;
    let read = |id: &str| {
        let mut message = mail(id, "Jonas");
        message.read = true;
        message
    };
    let Account { inbox, archive, .. } = bench.accounts[0];
    bench.put(inbox, vec![read("a")]).await;
    bench.tell(Input::Changed);
    tokio::time::sleep(QUIET).await;
    assert_eq!(
        bench.desktop.closed(),
        [""; 0],
        "one of the two is still new"
    );
    // Moved away counts as well.
    bench.put(archive, vec![mail("b", "Priya")]).await;
    bench.tell(Input::Changed);
    assert_eq!(bench.closed(1).await, [shown[0].id.clone()]);
    // What is left goes with my-mail: its buttons would do nothing.
    let desktop = bench.stop().await;
    assert_eq!(desktop.closed()[1..], [shown[1].id.clone()]);
}

#[tokio::test]
async fn mail_that_was_read_at_once_is_not_told_of() {
    let bench = Bench::new().await;
    bench.comes(0, vec![mail("a", "Jonas")]).await;
    let mut message = mail("a", "Jonas");
    message.read = true;
    bench.put(bench.accounts[0].inbox, vec![message]).await;
    bench.still(0).await;
    // The same for an account that is removed meanwhile.
    bench.comes(0, vec![mail("b", "Jonas")]).await;
    bench
        .store
        .remove_account(bench.accounts[0].id)
        .await
        .unwrap();
    bench.still(0).await;
    bench.stop().await;
}

#[tokio::test]
async fn unsent_mail_is_told_of_when_the_window_is_away() {
    let mut bench = Bench::new().await;
    bench.command(NotifyCommand::WindowActive { active: true });
    bench.command(NotifyCommand::Unsent { count: 1 });
    bench.still(0).await;
    bench.command(NotifyCommand::WindowActive { active: false });
    bench.command(NotifyCommand::Unsent { count: 1 });
    bench.still(0).await;
    bench.command(NotifyCommand::Unsent { count: 2 });
    let shown = bench.shown(1).await.remove(0);
    assert_eq!(shown.title, "2 messages couldn't be sent");
    assert_eq!(shown.actions[2..], ["show-outbox", "Show"]);
    bench.command(NotifyCommand::Unsent { count: 0 });
    assert_eq!(bench.closed(1).await, [shown.id]);
    bench.command(NotifyCommand::Unsent { count: 1 });
    let shown = bench.shown(2).await.remove(1);
    bench
        .desktop
        .press(&shown.id, "show-outbox", Some("FAKE"))
        .await;
    assert_eq!(
        bench.event().await,
        NotifyEvent::ShowOutbox {
            activation: token("FAKE")
        }
    );
    bench.stop().await;
}

#[tokio::test]
async fn the_agenda_and_the_calendar_hear_of_meetings_and_of_the_window() {
    let mut bench = Bench::new().await;
    // Also when nothing is told of.
    bench
        .settings
        .send_modify(|settings| settings.notifications = false);
    let mut invitation = mail("i", "Mara");
    invitation.meeting = Some(MeetingMessage::Request);
    bench.comes(1, vec![mail("a", "Mara"), invitation]).await;
    let heard = tokio::time::timeout(PATIENCE, bench.agenda.recv())
        .await
        .unwrap();
    assert!(matches!(heard, Some(agenda::Input::Changed(id)) if id == bench.accounts[1].id));
    bench.command(NotifyCommand::WindowActive { active: true });
    let heard = tokio::time::timeout(PATIENCE, bench.agenda.recv())
        .await
        .unwrap();
    assert!(matches!(heard, Some(agenda::Input::Looked)));
    assert!(bench.agenda.is_empty());
    let heard = bench.calendar.recv().await;
    assert!(matches!(heard, Some(calendar::Input::MeetingMail(id)) if id == bench.accounts[1].id));
    assert!(matches!(
        bench.calendar.recv().await,
        Some(calendar::Input::Looked)
    ));
    assert!(bench.calendar.is_empty());
    assert!(matches!(
        bench.contacts.recv().await,
        Some(contacts::Input::Looked)
    ));
    assert!(bench.contacts.is_empty());
    bench.stop().await;
}

#[test]
fn only_the_application_itself_uses_the_desktop() {
    use crate::AccountsConfig;
    let bus = || Bus::Address("unix:path=/nonexistent/bus".to_owned());
    assert_eq!(AccountsConfig::default().notifications, None);
    assert_eq!(AccountsConfig::system().notifications, Some(Bus::Session));
    // A test that puts everything on its own bus leaves nothing on the user's.
    assert_eq!(
        AccountsConfig::system().with_bus(bus()).notifications,
        Some(bus())
    );
    assert_eq!(
        AccountsConfig::default().with_bus(bus()).notifications,
        None
    );
    let off = AccountsConfig::system().with_notifications(None);
    assert_eq!(off.notifications, None);
}

fn ringing(can_join: bool) -> calendar::Ringing {
    calendar::Ringing {
        key: calendar::Key::Draft(7),
        title: "Stand-up".to_owned(),
        place: agenda::Place::default(),
        is_online: can_join,
        can_join,
        day: my_mail_model::Day::new(2026, 12, 22).unwrap(),
        days_ahead: 0,
        minutes: Some((840, 855)),
        countdown: Some(agenda::Countdown::StartsIn(15)),
    }
}

/// Reminders come whether the window is in front or not, and whether mail is told of or not.
#[tokio::test]
async fn a_reminder_can_be_joined_put_off_and_opened() {
    use crate::calendar::{CalendarCommand, Key, Note, RemindAct, SnoozeBy};
    let mut bench = Bench::new().await;
    bench.settings.send_modify(|all| all.notifications = false);
    bench.command(NotifyCommand::WindowActive { active: true });
    assert!(matches!(
        bench.calendar.recv().await,
        Some(calendar::Input::Looked)
    ));
    bench.command(NotifyCommand::Clock {
        twelve_hours: true,
        month_first: true,
    });
    bench
        .reminders
        .send(Note::Rings(Box::new(ringing(true))))
        .unwrap();
    let shown = bench.shown(1).await.remove(0);
    assert_eq!(shown.title, "Stand-up");
    let actions: Vec<&str> = shown.actions.iter().skip(2).map(String::as_str).collect();
    assert_eq!(
        actions,
        [
            "join",
            "Join",
            "snooze",
            "Snooze 5 min",
            "open-event",
            "Open"
        ]
    );
    bench.desktop.press(&shown.id, "join", None).await;
    let Some(calendar::Input::Command(CalendarCommand::Join { key, .. })) =
        bench.calendar.recv().await
    else {
        panic!("it is joined");
    };
    assert_eq!(key, Key::Draft(7));
    bench.closed(1).await;

    bench
        .reminders
        .send(Note::Rings(Box::new(ringing(false))))
        .unwrap();
    let shown = bench.shown(2).await.remove(1);
    assert_eq!(shown.actions.len(), 6, "there is no link");
    assert_eq!(shown.body, "2:00 PM–2:15 PM · in 15 min");
    bench.desktop.press(&shown.id, "snooze", None).await;
    let Some(calendar::Input::Command(CalendarCommand::Remind { act, .. })) =
        bench.calendar.recv().await
    else {
        panic!("it is put off");
    };
    assert_eq!(act, RemindAct::Snooze(SnoozeBy::FiveMinutes));
    bench.closed(2).await;

    for (count, button) in [(3, "default"), (4, "open-event")] {
        bench
            .reminders
            .send(Note::Rings(Box::new(ringing(true))))
            .unwrap();
        let shown = bench.shown(count).await.pop().unwrap();
        bench.desktop.press(&shown.id, button, Some("FAKE")).await;
        let opened = NotifyEvent::OpenEvent {
            key: Key::Draft(7),
            day: my_mail_model::Day::new(2026, 12, 22).unwrap(),
            activation: token("FAKE"),
        };
        assert_eq!(bench.event().await, opened);
        bench.closed(count).await;
    }
    bench.stop().await;
}

#[tokio::test]
async fn a_reminder_goes_when_it_is_over_and_with_my_mail() {
    use crate::calendar::{Key, Note};
    let bench = Bench::new().await;
    bench
        .settings
        .send_modify(|all| all.notification_content = NotificationContent::NewMailOnly);
    bench
        .reminders
        .send(Note::Rings(Box::new(ringing(true))))
        .unwrap();
    let shown = bench.shown(1).await.remove(0);
    assert_eq!(shown.title, "An event starts in 15 minutes");
    assert_eq!(shown.actions.len(), 2, "a button would say something of it");
    bench.reminders.send(Note::Over(Key::Draft(8))).unwrap();
    bench.reminders.send(Note::Over(Key::Draft(7))).unwrap();
    assert_eq!(bench.closed(1).await, [shown.id]);
    bench
        .reminders
        .send(Note::Rings(Box::new(ringing(true))))
        .unwrap();
    bench.shown(2).await;
    let desktop = bench.stop().await;
    assert_eq!(desktop.closed().len(), 2);
}

/// Some were dealt with on another device: the number is right again, and nothing makes a sound or comes back for it.
#[tokio::test]
async fn fewer_reminders_are_told_in_silence() {
    use crate::calendar::Note;
    let bench = Bench::new().await;
    // Nothing is there that could say it.
    bench.reminders.send(Note::Fewer(4)).unwrap();
    bench.still(0).await;
    bench.reminders.send(Note::More(5)).unwrap();
    let first = bench.shown(1).await.remove(0);
    bench.reminders.send(Note::Fewer(3)).unwrap();
    let second = bench.shown(2).await.remove(1);
    assert_eq!(
        (&second.id, second.title.as_str()),
        (&first.id, "3 more reminders")
    );
    assert!(second.hints.contains(&"suppress-sound=true".to_owned()));
    assert_eq!(second.actions, first.actions);
    assert_eq!(bench.desktop.closed(), [""; 0]);
    // More of them are news again, in a notification of their own.
    bench.reminders.send(Note::More(4)).unwrap();
    let third = bench.shown(3).await.remove(2);
    assert_ne!(third.id, first.id);
    assert_eq!(bench.closed(1).await, [first.id]);
    // Put away, it stays away.
    bench.desktop.close(&third.id, 2).await;
    tokio::time::sleep(QUIET).await;
    bench.reminders.send(Note::Fewer(2)).unwrap();
    bench.still(3).await;
    bench.stop().await;
}

/// One notification for all that have none of their own, whatever notifications may show. It says anew when there are more of them.
#[tokio::test]
async fn the_reminders_that_are_left_have_one_notification() {
    use crate::calendar::{CalendarCommand, Note};
    let mut bench = Bench::new().await;
    bench
        .settings
        .send_modify(|all| all.notification_content = NotificationContent::NewMailOnly);
    bench.reminders.send(Note::More(1)).unwrap();
    let first = bench.shown(1).await.remove(0);
    assert_eq!(
        (first.title.as_str(), first.body.as_str()),
        ("1 more reminder", "")
    );
    bench.reminders.send(Note::More(5)).unwrap();
    let second = bench.shown(2).await.remove(1);
    assert_eq!(second.title, "5 more reminders");
    assert_eq!(bench.closed(1).await, [first.id]);
    let actions: Vec<&str> = second.actions.iter().map(String::as_str).collect();
    assert_eq!(actions, ["default", "Open", "open-reminders", "Open"]);
    for (count, button) in [(2, "open-reminders"), (3, "default")] {
        let shown = bench.shown(count).await.pop().unwrap();
        bench.desktop.press(&shown.id, button, Some("FAKE")).await;
        let opened = NotifyEvent::OpenReminders {
            activation: token("FAKE"),
        };
        assert_eq!(bench.event().await, opened);
        assert!(matches!(
            bench.calendar.recv().await,
            Some(calendar::Input::Command(CalendarCommand::OpenMore))
        ));
        bench.closed(count).await;
        bench.reminders.send(Note::More(2)).unwrap();
    }
    // Nothing is left of them: it goes, and so does one that is there when my-mail ends.
    bench.shown(4).await;
    bench.reminders.send(Note::More(0)).unwrap();
    bench.closed(4).await;
    bench.reminders.send(Note::More(0)).unwrap();
    bench.reminders.send(Note::More(3)).unwrap();
    bench.shown(5).await;
    let desktop = bench.stop().await;
    assert_eq!(desktop.closed().len(), 5);
}
