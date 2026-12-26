//! Events and contacts that come in, with the real hubs of calendars and contacts and their engines beside the import's, over made-up
//! servers.

use std::num::NonZeroU16;

use my_mail_auth::AccessToken;
use my_mail_dav::fake::{FakeDav, Fault, Manner};
use my_mail_dav::{Dav, Kind as DavKind};
use my_mail_google::fake::FakeGoogle;
use my_mail_graph::{AccessTokens, GraphConfig, TokenUnavailable};
use my_mail_model::{
    AppRegistration, Capabilities, ConfirmedFolders, DavOrigin, DavServer, DavServers, DisplayName,
    Encryption, Identity, IdentityKey, MailAccess, MailServer, MailServers, NewAccess, NewAccount,
    Origin, Permissions, RemoteId,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{FileText, ImportId, ImportKind, ImportTarget as Target};
use my_mail_sync::{Backoff, CalendarConfig};
use tokio::sync::Notify;

use super::super::homes::{Answer, CalendarHome, ContactHome, RealHomes, Takes};
use super::super::losses;
use super::super::wait::ImportReason;
use super::super::way::Fault as WayFault;
use super::*;
use crate::accounts::ports::Records as _;
use crate::agenda::clock::SystemClock;
use crate::calendar::clients::{CalendarClients, CalendarsAt, NoCalendars};
use crate::calendar::places::Places;
use crate::contacts::clients::{ContactClients, ContactsAt, NoContacts};
use crate::export::{Portion, RealThings, Thing, Things, Unread};
use crate::mail::clients::Clients;
use crate::mail::tests::fake::FakeGraph;
use crate::settings::Settings;
use crate::{calendar, contacts};

const GOOGLE: &str =
    "https://www.googleapis.com/auth/calendar https://www.googleapis.com/auth/contacts";
const MICROSOFT: &str = "https://graph.microsoft.com/Calendars.ReadWrite \
     https://graph.microsoft.com/Contacts.ReadWrite";

/// A weekly race with one that is called off and one that is later; a dinner with guests and a reminder by mail; and one alone.
const CLUB: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t\r\n\
    BEGIN:VEVENT\r\nUID:race\r\nDTSTAMP:20250101T000000Z\r\nDTSTART:20250303T100000Z\r\nDTEND:20250303T110000Z\r\n\
    SUMMARY:Race\r\nRRULE:FREQ=WEEKLY;COUNT=5\r\nEXDATE:20250310T100000Z\r\nEND:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:race\r\nDTSTAMP:20250101T000000Z\r\nRECURRENCE-ID:20250317T100000Z\r\nDTSTART:20250317T140000Z\r\n\
    DTEND:20250317T150000Z\r\nSUMMARY:Late race\r\nEND:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:dinner\r\nDTSTAMP:20250101T000000Z\r\nDTSTART:20250304T180000Z\r\nDTEND:20250304T200000Z\r\n\
    SUMMARY:Dinner\r\nORGANIZER:mailto:me1@example.com\r\nATTENDEE;CN=Ann:mailto:ann@example.net\r\n\
    BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-PT10M\r\nSUMMARY:x\r\nDESCRIPTION:x\r\nATTENDEE:mailto:me1@example.com\r\nEND:VALARM\r\n\
    END:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:swim\r\nDTSTAMP:20250101T000000Z\r\nDTSTART:20250305T060000Z\r\nDTEND:20250305T070000Z\r\n\
    SUMMARY:Swim\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

const CREW: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ann Archer\r\nN:Archer;Ann;;;\r\nEMAIL:ann@example.net\r\nEND:VCARD\r\n\
    BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ben Bow\r\nN:Bow;Ben;;;\r\nEMAIL:ben@example.net\r\nEND:VCARD\r\n";

/// Where an account's calendars and contacts are.
#[derive(Clone)]
enum Where {
    Dav { calendars: Dav, contacts: Dav },
    Google(Arc<FakeGoogle>),
    Microsoft,
    Nowhere,
    Locked,
}

/// What signs in for an account.
#[derive(Clone)]
struct Sign(Arc<Mutex<Where>>);

impl AccessTokens for Sign {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> {
        let hour = std::time::SystemTime::now() + Duration::from_hours(1);
        std::future::ready(Ok(AccessToken::new("fake-token".to_owned(), hour)))
    }

    async fn reject(&self, _refused: &AccessToken) {}
}

impl Mailbox for Sign {
    fn refused(&self, _claims: Option<String>) {}

    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn calendars_at(
        &self,
        _: Option<&DavServer>,
    ) -> impl Future<Output = Result<CalendarsAt, NoCalendars>> {
        let place = self.0.lock().unwrap().clone();
        std::future::ready(match place {
            Where::Dav { calendars, .. } => Ok(CalendarsAt::Server(Box::new(calendars))),
            Where::Google(fake) => Ok(CalendarsAt::Google(
                Box::new(fake.calendar_config()),
                AnyTokens::new(fake.tokens()),
            )),
            Where::Microsoft => Ok(CalendarsAt::Microsoft),
            Where::Nowhere => Err(NoCalendars::Nowhere),
            Where::Locked => Err(NoCalendars::KeyringLocked),
        })
    }

    fn contacts_at(
        &self,
        _: Option<&DavServer>,
    ) -> impl Future<Output = Result<ContactsAt, NoContacts>> {
        let place = self.0.lock().unwrap().clone();
        std::future::ready(match place {
            Where::Dav { contacts, .. } => Ok(ContactsAt::Server(Box::new(contacts))),
            Where::Google(fake) => Ok(ContactsAt::Google(
                Box::new(fake.contacts_config()),
                AnyTokens::new(fake.tokens()),
            )),
            Where::Microsoft => Ok(ContactsAt::Microsoft),
            Where::Nowhere => Err(NoContacts::Nowhere),
            Where::Locked => Err(NoContacts::KeyringLocked),
        })
    }
}

/// The real accounts, which my-mail ends at one of its questions.
struct Ending {
    inner: RealHomes<Sign>,
    /// How many questions are still answered; `None`: all of them.
    left: Arc<Mutex<Option<usize>>>,
    ended: Arc<Notify>,
}

impl Ending {
    fn goes_on(&self) -> bool {
        let mut left = self.left.lock().unwrap();
        match left.as_mut() {
            None => true,
            Some(0) => {
                self.ended.notify_one();
                false
            }
            Some(left) => {
                *left -= 1;
                true
            }
        }
    }
}

impl Homes for Ending {
    fn calendars(&self, account: AccountId) -> Answer<'_, Takes<CalendarHome>> {
        if self.goes_on() {
            return self.inner.calendars(account);
        }
        Box::pin(std::future::pending())
    }

    fn contacts(&self, account: AccountId) -> Answer<'_, Takes<ContactHome>> {
        if self.goes_on() {
            return self.inner.contacts(account);
        }
        Box::pin(std::future::pending())
    }

    fn is_empty<'a>(
        &'a self,
        account: AccountId,
        calendar: &'a RemoteId,
    ) -> Answer<'a, Result<bool, WayFault>> {
        if self.goes_on() {
            return self.inner.is_empty(account, calendar);
        }
        Box::pin(std::future::pending())
    }

    fn changed(&self, account: AccountId, kind: ImportKind) {
        if self.goes_on() {
            self.inner.changed(account, kind);
        }
    }

    fn look_again(&self, kind: ImportKind) {
        self.inner.look_again(kind);
    }
}

fn quick(mut config: CalendarConfig) -> CalendarConfig {
    config.soon = Duration::from_millis(10);
    config.stop_within = Duration::from_millis(300);
    config.backoff = Backoff {
        first: Duration::from_millis(10),
        longest: Duration::from_millis(50),
    };
    config.offline_backoff = config.backoff;
    config
}

struct Hubs {
    calendar: mpsc::UnboundedSender<calendar::Input>,
    people: mpsc::UnboundedSender<contacts::Input>,
    import: mpsc::UnboundedSender<Input>,
    events: Events,
    _others: [Events; 2],
    tasks: [JoinHandle<()>; 3],
}

struct World {
    store: Store,
    account: AccountId,
    sign: Sign,
    mailboxes: watch::Sender<Mailboxes<Sign>>,
    network: watch::Sender<Connectivity>,
    settings: watch::Sender<Settings>,
    graph: GraphConfig,
    takers: Accounts,
    left: Arc<Mutex<Option<usize>>>,
    ended: Arc<Notify>,
    hubs: Hubs,
    files: tempfile::TempDir,
    _data: tempfile::TempDir,
}

fn new_account(place: &Where) -> NewAccount {
    let address = "me1@example.com".parse().unwrap();
    let name = DisplayName::new("Test Person");
    let registration = AppRegistration::MyMail;
    match place {
        Where::Microsoft => {
            let identity = IdentityKey {
                tenant_id: "00000000-0000-0000-0000-0000000000aa".parse().unwrap(),
                object_id: "00000000-0000-0000-0000-000000000001".parse().unwrap(),
            };
            NewAccount {
                permissions: Permissions::new(MICROSOFT),
                ..NewAccount::microsoft(identity, address, name, registration)
            }
        }
        Where::Google(_) => NewAccount {
            identity: Identity::Google("100000000000000000001".parse().unwrap()),
            address,
            display_name: name,
            registration,
            access: NewAccess::Gmail,
            capabilities: None,
            permissions: Permissions::new(GOOGLE),
            folders: ConfirmedFolders::default(),
        },
        _ => {
            let server = |host: &str, port: u16| {
                let port = NonZeroU16::new(port).unwrap();
                MailServer::new(host, port, Encryption::Tls, "me1@example.com").unwrap()
            };
            let mail = MailServers::new(
                server("imap.example.org", 993),
                server("smtp.example.org", 465),
                Origin::Typed,
            );
            let beside = || {
                let own = DavServer::new(
                    "https://dav.example.org/",
                    "me1@example.com",
                    DavOrigin::Typed,
                );
                Some(own.unwrap())
            };
            let dav = DavServers {
                calendars: beside(),
                contacts: beside(),
            };
            NewAccount {
                identity: mail.mailbox().into(),
                address,
                display_name: name,
                registration,
                access: NewAccess::Imap {
                    mail: Box::new(mail),
                    dav: Box::new(dav),
                },
                capabilities: None,
                permissions: Permissions::default(),
                folders: ConfirmedFolders::default(),
            }
        }
    }
}

async fn at(fake: &FakeDav) -> Where {
    Where::Dav {
        calendars: fake.patient_client(DavKind::Calendars).await,
        contacts: fake.patient_client(DavKind::Contacts).await,
    }
}

/// What has to come soon; `what` says so when it doesn't.
async fn soon<F: Future>(what: &str, it: F) -> F::Output {
    let done = tokio::time::timeout(PATIENCE, it).await;
    done.unwrap_or_else(|_| panic!("waited in vain: {what}"))
}

impl World {
    async fn new(place: Where) -> Self {
        Self::with(place, GraphConfig::default()).await
    }

    async fn with(place: Where, graph: GraphConfig) -> Self {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path().join("data")).await.unwrap();
        let account = store.add_account(new_account(&place)).await.unwrap().id;
        let sign = Sign(Arc::new(Mutex::new(place)));
        let mailboxes = watch::Sender::new(vec![(account, sign.clone())]);
        let network = watch::Sender::new(Connectivity::Online);
        let settings = watch::Sender::new(Settings::default());
        let takers = Accounts::default();
        takers.can.lock().unwrap().insert(account, Can::Yes(FACTS));
        let (left, ended) = <(Arc<_>, Arc<_>)>::default();
        let hubs = start(
            &store, &mailboxes, &network, &settings, &graph, &takers, &left, &ended,
        );
        let world = Self {
            store,
            account,
            sign,
            mailboxes,
            network,
            settings,
            graph,
            takers,
            left,
            ended,
            hubs,
            files: tempfile::tempdir().unwrap(),
            _data: data,
        };
        world.knows_its_places().await;
        world
    }

    /// The first look at the account is over.
    async fn knows_its_places(&self) {
        if matches!(*self.sign.0.lock().unwrap(), Where::Nowhere | Where::Locked) {
            return;
        }
        let known = async {
            while self.store.calendars().await.unwrap().is_empty()
                || self.store.contact_places().await.unwrap().is_empty()
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, known).await.unwrap();
    }

    /// my-mail is ended from outside and starts again.
    async fn kill(&mut self) {
        for task in &mut self.hubs.tasks {
            task.abort();
            let _ = soon("a hub is ended", task).await;
        }
        // Whatever the engines still had is over with them.
        tokio::time::sleep(Duration::from_millis(350)).await;
        *self.left.lock().unwrap() = None;
        self.hubs = start(
            &self.store,
            &self.mailboxes,
            &self.network,
            &self.settings,
            &self.graph,
            &self.takers,
            &self.left,
            &self.ended,
        );
    }

    async fn stop(self) {
        let (reply, stopped) = oneshot::channel();
        self.hubs.import.send(Input::Shutdown(reply)).unwrap();
        soon("the import stops", stopped).await.unwrap();
        let (reply, stopped) = oneshot::channel();
        let end = calendar::Input::Shutdown(reply);
        self.hubs.calendar.send(end).unwrap();
        soon("the calendar stops", stopped).await.unwrap();
        let (reply, stopped) = oneshot::channel();
        let end = contacts::Input::Shutdown(reply);
        self.hubs.people.send(end).unwrap();
        soon("the contacts stop", stopped).await.unwrap();
        for task in self.hubs.tasks {
            soon("a hub is over", task).await.unwrap();
        }
        soon("the store closes", self.store.close()).await.unwrap();
    }

    fn send(&self, command: ImportCommand) {
        self.hubs.import.send(Input::Command(command)).unwrap();
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.files.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    async fn dialog(&mut self, is: impl Fn(&ImportDialog) -> bool) -> ImportDialog {
        let mut last = None;
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let Event::Import(ImportEvent::Dialog(dialog)) =
                    self.hubs.events.recv().await.unwrap()
                {
                    match dialog {
                        Some(dialog) if is(&dialog) => return *dialog,
                        dialog => last = dialog,
                    }
                }
            }
        });
        let found = found.await;
        found.unwrap_or_else(|_| panic!("the last one was {last:?}"))
    }

    async fn what(&mut self, files: &[(&str, &str)]) -> ImportDialog {
        let paths = files.iter().map(|(name, text)| self.file(name, text));
        let paths = paths.collect();
        self.send(ImportCommand::Take { paths, into: None });
        self.dialog(|dialog| matches!(dialog, ImportDialog::What { .. }))
            .await
    }

    async fn target(&mut self, is: impl Fn(&ImportWhere) -> bool) -> ImportWhere {
        let is = |dialog: &ImportDialog| matches!(dialog, ImportDialog::Where(own) if is(own));
        match self.dialog(is).await {
            ImportDialog::Where(target) => *target,
            other => panic!("{other:?}"),
        }
    }

    async fn begin(&mut self) -> ImportId {
        let window = ParentWindow::none();
        self.send(ImportCommand::Start { window });
        let closed = async {
            loop {
                let event = self.hubs.events.recv().await.unwrap();
                if matches!(event, Event::Import(ImportEvent::Dialog(None))) {
                    return;
                }
            }
        };
        tokio::time::timeout(PATIENCE, closed).await.unwrap();
        self.store.imports().await.unwrap().last().unwrap().id
    }

    /// Brings in files as far as the queue.
    async fn queued(&mut self, files: &[(&str, &str)]) -> ImportId {
        self.what(files).await;
        self.send(ImportCommand::Continue);
        self.target(|own| own.account.is_some() && own.trouble.is_none())
            .await;
        self.begin().await
    }

    async fn own(&self, import: ImportId) -> my_mail_store::Import {
        let imports = self.store.imports().await.unwrap();
        imports.into_iter().find(|own| own.id == import).unwrap()
    }

    /// Waits for as long as the import goes on: only when nothing of it changes any more, or it changes on and on, it does not come to
    /// that.
    async fn until(&self, import: ImportId, is: impl Fn(&my_mail_store::Import) -> bool) {
        let mut before = None;
        let mut since = tokio::time::Instant::now();
        let begun = since;
        loop {
            let own = self.own(import).await;
            if is(&own) {
                return;
            }
            let targets = self.store.import_targets(import).await.unwrap();
            let now = Some((own, targets));
            if now != before {
                (before, since) = (now, tokio::time::Instant::now());
            }
            if since.elapsed() > PATIENCE || begun.elapsed() > 4 * PATIENCE {
                let waiting = self.store.waiting_items().await.unwrap();
                let how = if since.elapsed() > PATIENCE {
                    "nothing happens any more"
                } else {
                    "it changes on and on"
                };
                panic!("{how}: {before:?}\n{waiting:?}");
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn ends(&self, import: ImportId, state: ImportState) {
        self.until(import, |own| own.state == state).await;
    }

    async fn waits(&self, import: ImportId, reason: ImportReason) {
        self.until(import, |own| own.reason.as_deref() == Some(reason.code()))
            .await;
    }

    /// The calendar, and the group.
    async fn targets(&self, import: ImportId) -> [Target; 2] {
        let mut targets = self.store.import_targets(import).await.unwrap();
        targets.sort_by_key(|own| own.kind == ImportKind::Contacts);
        targets.try_into().unwrap()
    }

    /// The words of what is missing.
    async fn losses(&self, import: ImportId) -> Vec<String> {
        let page = losses::page(&self.store, import, 0, 100).await.unwrap();
        page.iter()
            .map(|row| row.text(&jiff::tz::TimeZone::UTC))
            .collect()
    }

    /// Says what the first calendar that is not `Work` is called at the server.
    async fn new_calendar(&self) -> Option<String> {
        let calendars = self.store.calendars().await.unwrap();
        let mut own = calendars.into_iter().map(|own| own.record.calendar);
        let own = own.find(|own| own.name.starts_with("Imported"))?;
        let id = own.id.as_str().trim_end_matches('/').to_owned();
        Some(id.rsplit('/').next().unwrap().to_owned())
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "everything that outlives the hubs"
)]
fn start(
    store: &Store,
    mailboxes: &watch::Sender<Mailboxes<Sign>>,
    network: &watch::Sender<Connectivity>,
    settings: &watch::Sender<Settings>,
    graph: &GraphConfig,
    takers: &Accounts,
    left: &Arc<Mutex<Option<usize>>>,
    ended: &Arc<Notify>,
) -> Hubs {
    let clients = Clients::new(graph.clone(), store.clone());

    let (tx, calendar_events) = mpsc::unbounded_channel();
    let calendar = calendar::open(calendar::Parts {
        store: store.clone(),
        clients: clients.clone(),
        mailboxes: mailboxes.subscribe(),
        places: Places::default(),
        network: network.subscribe(),
        settings: settings.subscribe(),
        config: quick(CalendarConfig::default()),
        cache: None,
        desktop: crate::agenda::tests::hub::FakeDesktop::default(),
        clock: SystemClock::new(),
        protects: None,
        events: EventSink::new(tx),
    });
    let (tx, people_events) = mpsc::unbounded_channel();
    let people = contacts::open(contacts::Parts {
        store: store.clone(),
        clients: clients.clone(),
        mailboxes: mailboxes.subscribe(),
        places: Places::default(),
        network: network.subscribe(),
        settings: settings.subscribe(),
        config: quick(CalendarConfig::contacts()),
        clock: SystemClock::new(),
        events: EventSink::new(tx),
    });
    let homes = Ending {
        inner: RealHomes {
            store: store.clone(),
            mailboxes: mailboxes.subscribe(),
            calendars: CalendarClients {
                mail: clients.clone(),
                store: store.clone(),
            },
            contacts: ContactClients {
                mail: clients,
                store: store.clone(),
            },
            calendar: calendar.inputs.clone(),
            people: people.inputs.clone(),
        },
        left: Arc::clone(left),
        ended: Arc::clone(ended),
    };
    let (tx, events) = mpsc::unbounded_channel();
    let import = open(Parts {
        store: store.clone(),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        mail: None,
        takers: takers.clone(),
        homes: Arc::new(homes),
        files: Shelf::default(),
        free_space: |_| Some(100 * GIB),
        pace: Pace::default(),
        // A minute is 1.2 seconds.
        clock: Clock::faster(50),
        events: EventSink::new(tx),
    });
    Hubs {
        calendar: calendar.inputs,
        people: people.inputs,
        import: import.inputs,
        events: Events::new(events),
        _others: [Events::new(calendar_events), Events::new(people_events)],
        tasks: [
            tokio::spawn(calendar.run),
            tokio::spawn(people.run),
            tokio::spawn(import.run),
        ],
    }
}

/// What a calendar at the server says, without the numbers that are new each time.
fn said(fake: &FakeDav, collection: &str) -> Vec<String> {
    let mut all = Vec::new();
    for name in fake.names(collection) {
        let text = fake.text(collection, &name).unwrap().replace("\r\n ", "");
        let mut lines: Vec<_> = text
            .lines()
            .filter(|line| {
                let told = [
                    "SUMMARY",
                    "RRULE",
                    "EXDATE",
                    "RECURRENCE-ID",
                    "DTSTART",
                    "FN",
                ];
                told.iter().any(|word| line.starts_with(word))
            })
            .map(str::to_owned)
            .collect();
        lines.sort();
        all.push(lines.join("|"));
    }
    all.sort();
    all
}

const BOTH: [(&str, &str); 2] = [("club.ics", CLUB), ("crew.vcf", CREW)];

fn counted(target: &Target) -> (u64, u64, u64) {
    (target.chosen, target.sums.there, target.sums.failed)
}

#[tokio::test]
async fn events_and_contacts_come_in_once() {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    let mut world = World::new(at(&fake).await).await;
    // Nobody has to be asked for old mail when there is none.
    let blocked = Can::Blocked("no old mail here".to_owned());
    world
        .takers
        .can
        .lock()
        .unwrap()
        .insert(world.account, blocked);
    let what = world.what(&BOTH).await;
    let ImportDialog::What { shelves, .. } = what else {
        panic!("{what:?}");
    };
    let shelves: Vec<_> = shelves
        .iter()
        .map(|own| (own.name.as_str(), own.kind, own.count, own.is_wanted))
        .collect();
    assert_eq!(
        shelves,
        [
            ("club", ImportKind::Calendar, 3, true),
            ("crew", ImportKind::Contacts, 2, true)
        ]
    );
    world.send(ImportCommand::Continue);
    let target = world.target(|own| own.account.is_some()).await;
    assert_eq!((target.messages, target.events, target.contacts), (0, 3, 2));
    assert_eq!(target.trouble, None);
    let yes = |own: Option<TakesThings>| matches!(own, Some(TakesThings::Yes { .. }));
    assert!(yes(target.accounts[0].events) && yes(target.accounts[0].contacts));
    let import = world.begin().await;
    world.ends(import, ImportState::Done).await;
    let [events, people] = world.targets(import).await;
    assert_eq!(counted(&events), (3, 3, 0));
    assert_eq!(counted(&people), (2, 2, 0));
    assert_eq!(events.name, people.name);
    let calendar = world.new_calendar().await.unwrap();
    let all = said(&fake, &calendar);
    assert_eq!(all.len(), 3, "{all:?}");
    let race = all.iter().find(|own| own.contains("RRULE")).unwrap();
    assert!(race.contains("EXDATE"), "{race}");
    assert!(race.contains("Late race"), "{race}");
    let persons = said(&fake, "people");
    assert!(
        persons.iter().any(|own| own == "FN:Ann Archer"),
        "{persons:?}"
    );
    assert!(persons.iter().any(|own| own == "FN:Ben Bow"), "{persons:?}");
    assert_eq!(fake.told(), Vec::<String>::new());
    let losses = world.losses(import).await;
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("Dinner") && losses[0].contains("1 reminder by mail was left out"),
        "{losses:?}"
    );
    world.stop().await;
}

/// The whole of what is at the server, and how the import counts it.
async fn state(
    world: &World,
    fake: &FakeDav,
    import: ImportId,
) -> impl PartialEq + std::fmt::Debug + use<> {
    let events = match world.new_calendar().await {
        Some(calendar) => said(fake, &calendar),
        None => Vec::new(),
    };
    let targets = world.targets(import).await;
    let told = targets.map(|own| (counted(&own), own.state));
    (
        events,
        said(fake, "people"),
        told,
        world.losses(import).await,
    )
}

/// Lets my-mail end at each step and go on; `cut` says how it ends at one, and is done when it did not come to it.
async fn cut_everywhere(end: ImportState, by_server: bool) -> usize {
    let mut whole = None;
    let mut step = 0;
    loop {
        let fake = FakeDav::start(Manner {
            schedules: true,
            ..Manner::default()
        })
        .await;
        let mut world = World::new(at(&fake).await).await;
        let import = if end == ImportState::Removed {
            let import = world.queued(&BOTH).await;
            world.ends(import, ImportState::Done).await;
            Some(import)
        } else {
            world.what(&BOTH).await;
            world.send(ImportCommand::Continue);
            world
                .target(|own| own.account.is_some() && own.trouble.is_none())
                .await;
            None
        };
        let begun = fake.requests().len();
        if by_server {
            fake.cut_after(step, Fault::LostAnswer);
        } else {
            *world.left.lock().unwrap() = Some(step);
        }
        let import = match import {
            Some(import) => {
                world.send(ImportCommand::Remove(import));
                import
            }
            None => world.begin().await,
        };
        let ended = Arc::clone(&world.ended);
        let cut = async {
            if by_server {
                while fake.requests().len() <= begun + step {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            } else {
                ended.notified().await;
            }
        };
        let was_cut = tokio::select! {
            () = cut => true,
            () = world.ends(import, end) => false,
        };
        fake.recover();
        *world.left.lock().unwrap() = None;
        if was_cut {
            world.kill().await;
        }
        world.ends(import, end).await;
        let own = format!("{:?}", state(&world, &fake, import).await);
        assert_eq!(fake.told(), Vec::<String>::new(), "cut at {step}");
        world.stop().await;
        let whole = whole.get_or_insert_with(|| own.clone());
        assert_eq!(own, *whole, "cut at {step}");
        if !was_cut {
            return step;
        }
        step += 1;
    }
}

#[tokio::test]
async fn an_import_of_events_that_is_cut_off_anywhere_goes_on() {
    let steps = cut_everywhere(ImportState::Done, false).await;
    assert!(steps > 5, "{steps}");
}

#[tokio::test]
async fn an_answer_that_is_lost_anywhere_brings_no_event_twice() {
    let steps = cut_everywhere(ImportState::Done, true).await;
    assert!(steps > 10, "{steps}");
}

#[tokio::test]
async fn events_are_taken_out_wherever_that_is_cut_off() {
    let steps = cut_everywhere(ImportState::Removed, false).await;
    assert!(steps > 2, "{steps}");
}

#[tokio::test]
async fn what_somebody_changed_or_added_stays() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let import = world.queued(&BOTH).await;
    world.ends(import, ImportState::Done).await;
    let calendar = world.new_calendar().await.unwrap();
    let names = fake.names(&calendar);
    let of = |title: &str| {
        let mut names = names.iter();
        let own = names.find(|name| fake.text(&calendar, name).unwrap().contains(title));
        own.unwrap().clone()
    };
    let swim = of("Swim");
    let text = fake.text(&calendar, &swim).unwrap();
    fake.put(&calendar, &swim, text.replace("Swim", "Swim with Ann"));
    world.send(ImportCommand::Remove(import));
    world.ends(import, ImportState::Removed).await;
    let left = said(&fake, &calendar);
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].contains("Swim with Ann"));
    let [events, people] = world.targets(import).await;
    assert_eq!((events.sums.removed, events.sums.changed), (2, 1));
    // Three came in, so one stays: that is what the page says.
    let result = super::super::hub::things_of(&events, ImportState::Removed);
    assert_eq!(result.stays, Some(ImportStays::InUse));
    let result = result.result;
    assert_eq!((result.there, result.removed, result.changed), (3, 2, 1));
    assert_eq!(people.sums.removed, 2);
    // Nobody is in the group any more: it is gone, and nothing is said of it.
    assert_eq!(people.state, my_mail_store::TargetState::Removed);
    assert_eq!(stays(&people), None);
    assert_eq!(said(&fake, "people"), Vec::<String>::new());
    world.stop().await;
}

/// What the page says of the calendar or the group once everything is out.
fn stays(target: &Target) -> Option<ImportStays> {
    super::super::hub::things_of(target, ImportState::Removed).stays
}

/// Somebody deleted the calendar on another device: it doesn't stay, and nobody is told so.
#[tokio::test]
async fn a_calendar_that_is_gone_already_is_not_said_to_stay() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let import = world.queued(&BOTH).await;
    world.ends(import, ImportState::Done).await;
    let calendar = world.new_calendar().await.unwrap();
    fake.remove_collection(&calendar);
    world.send(ImportCommand::Remove(import));
    world.ends(import, ImportState::Removed).await;
    let [events, _] = world.targets(import).await;
    assert_eq!(events.state, my_mail_store::TargetState::Removed);
    assert_eq!((events.is_in_use, stays(&events)), (false, None));
    world.stop().await;
}

/// Of one that is there nothing is said before it is over, and nothing of a group that is only a name.
#[test]
fn what_stays_is_said_when_the_import_is_out() {
    let target = |is_in_use, is_only_named| Target {
        kind: ImportKind::Contacts,
        name: FileText::new("Imported".to_owned()),
        state: my_mail_store::TargetState::There,
        place: None,
        remote_id: Some("group".to_owned()),
        is_only_named,
        is_in_use,
        chosen: 2,
        sums: my_mail_store::ImportSums::default(),
    };
    let own = target(false, false);
    for state in [ImportState::Done, ImportState::Removing] {
        assert_eq!(super::super::hub::things_of(&own, state).stays, None);
    }
    assert_eq!(stays(&own), Some(ImportStays::NotDeleted));
    assert_eq!(stays(&target(true, false)), Some(ImportStays::InUse));
    assert_eq!(stays(&target(false, true)), None);
}

/// The server says that the calendar is empty, and doesn't know of the event that can still be undone here.
#[tokio::test]
async fn a_calendar_stays_when_the_user_just_made_an_event_in_it() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let import = world.queued(&BOTH).await;
    world.ends(import, ImportState::Done).await;
    let [events, _] = world.targets(import).await;
    let now = my_mail_model::Timestamp::now();
    let day = |days| my_mail_model::Day::from_epoch_days(days).unwrap();
    let draft = my_mail_model::EventDraft {
        time: my_mail_model::EventTime::AllDay {
            first: day(20_200),
            until: day(20_201),
        },
        says: my_mail_model::EventWish {
            title: Some("Mine".to_owned()),
            ..my_mail_model::EventWish::default()
        },
    };
    let call = my_mail_model::EventCall {
        calendar: events.remote_id.unwrap().parse().unwrap(),
        work: my_mail_model::EventWork::Create {
            key: my_mail_model::NewItemKey::random(now),
            draft: Box::new(draft),
        },
        telling: my_mail_model::Telling::Nobody,
        at: now,
    };
    let own = my_mail_store::NewItemChange {
        account: world.account,
        call: my_mail_store::ItemCall::Event(call),
        kept: None,
    };
    let later = my_mail_model::Timestamp::from_unix_millis(now.unix_millis() + 600_000);
    let added = world.store.add_item_changes(vec![own], Some(later)).await;
    assert!(matches!(added.unwrap(), my_mail_store::ItemsAdded::Step(_)));
    world.send(ImportCommand::Remove(import));
    world.ends(import, ImportState::Removed).await;
    // What came in is gone, and the calendar is still there for the event that is to come.
    let calendar = world.new_calendar().await.unwrap();
    assert_eq!(said(&fake, &calendar), Vec::<String>::new());
    let [events, _] = world.targets(import).await;
    assert_eq!(events.state, my_mail_store::TargetState::There);
    assert_eq!(events.sums.removed, 3);
    assert_eq!(stays(&events), Some(ImportStays::InUse));
    let waiting = world.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].state, my_mail_store::ItemState::Held);
    world.stop().await;
}

#[tokio::test]
async fn it_waits_for_an_account_that_cannot_be_asked() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    world.what(&BOTH).await;
    world.send(ImportCommand::Continue);
    world.target(|own| own.account.is_some()).await;
    let place = std::mem::replace(&mut *world.sign.0.lock().unwrap(), Where::Locked);
    let import = world.begin().await;
    world.waits(import, ImportReason::SignIn).await;
    // The user signs in: that is another mailbox.
    let sign = Sign(Arc::new(Mutex::new(place)));
    world.mailboxes.send_replace(vec![(world.account, sign)]);
    world.ends(import, ImportState::Done).await;
    let [events, people] = world.targets(import).await;
    assert_eq!((counted(&events), counted(&people)), ((3, 3, 0), (2, 2, 0)));
    world.stop().await;
}

#[tokio::test]
async fn an_account_without_calendars_gets_the_mail_and_the_rest_is_told() {
    let mut world = World::new(Where::Nowhere).await;
    let mail = mails(2);
    let files = [("old.mbox", mail.as_str()), ("club.ics", CLUB)];
    world.what(&files).await;
    world.send(ImportCommand::Continue);
    let target = world
        .target(|own| own.accounts[0].events == Some(TakesThings::No))
        .await;
    assert_eq!((target.messages, target.accounts[0].contacts), (2, None));
    assert_eq!(target.trouble, None);
    let import = world.begin().await;
    world.ends(import, ImportState::Done).await;
    assert_eq!(world.own(import).await.result.there, 2);
    let targets = world.store.import_targets(import).await.unwrap();
    assert_eq!(counted(&targets[0]), (3, 0, 3));
    let losses = world.losses(import).await;
    assert!(
        losses
            .iter()
            .any(|own| own.contains("3 events weren't brought in")),
        "{losses:?}"
    );
    // Without mail there is nothing for it.
    world.what(&[("club.ics", CLUB)]).await;
    world.send(ImportCommand::Continue);
    let target = world
        .target(|own| own.accounts[0].events == Some(TakesThings::No))
        .await;
    assert_eq!(target.account, None);
    world.send(ImportCommand::Account(world.account));
    let target = world.target(|own| own.account.is_some()).await;
    assert_eq!(target.trouble, Some(ImportTrouble::Nothing));
    world.stop().await;
}

#[tokio::test]
async fn a_calendar_that_is_not_wanted_stays_out() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let what = world.what(&BOTH).await;
    let ImportDialog::What { shelves, .. } = what else {
        panic!("{what:?}");
    };
    let shelf = shelves[0].shelf;
    world.send(ImportCommand::WantShelf {
        shelf,
        is_wanted: false,
    });
    world
        .dialog(|own| matches!(own, ImportDialog::What { shelves, .. } if !shelves[0].is_wanted))
        .await;
    world.send(ImportCommand::Continue);
    let target = world.target(|own| own.account.is_some()).await;
    assert_eq!((target.events, target.contacts), (0, 2));
    let import = world.begin().await;
    world.ends(import, ImportState::Done).await;
    let targets = world.store.import_targets(import).await.unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(counted(&targets[0]), (2, 2, 0));
    assert_eq!(world.new_calendar().await, None);
    world.stop().await;
}

/// Three hundred events, of which some are on their way when something happens.
fn many() -> String {
    let events = (0..300).fold(String::new(), |mut all, own| {
        write!(
            all,
            "BEGIN:VEVENT\r\nUID:{own}\r\nDTSTAMP:20250101T000000Z\r\nDTSTART:20250303T100000Z\r\n\
             DTEND:20250303T110000Z\r\nSUMMARY:Number {own}\r\nEND:VEVENT\r\n"
        )
        .unwrap();
        all
    });
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t\r\n{events}END:VCALENDAR\r\n")
}

impl World {
    async fn some_are_in(&self, import: ImportId) {
        let wait = async {
            loop {
                let targets = self.store.import_targets(import).await.unwrap();
                if targets[0].sums.there > 5 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, wait).await.unwrap();
    }
}

#[tokio::test]
async fn the_user_can_pause_it_and_stop_it() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let text = many();
    let import = world.queued(&[("many.ics", &text)]).await;
    world.some_are_in(import).await;
    world.send(ImportCommand::Pause(import));
    world.ends(import, ImportState::Paused).await;
    // What is on its way still arrives (at most eight at a time), and no more.
    let calendar = world.new_calendar().await.unwrap();
    let at_first = fake.names(&calendar).len();
    let mut paused = at_first;
    let rests = async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let now = fake.names(&calendar).len();
            if now == paused {
                return;
            }
            paused = now;
        }
    };
    tokio::time::timeout(PATIENCE, rests).await.unwrap();
    assert!(paused <= at_first + 8, "{at_first}, {paused}");
    assert!(paused < 300);
    world.send(ImportCommand::GoOn(import));
    let more = async {
        while fake.names(&calendar).len() < paused + 5 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, more).await.unwrap();
    world.send(ImportCommand::Stop(import));
    world.ends(import, ImportState::Stopped).await;
    // It ends only when nothing of it is on its way any more.
    assert_eq!(world.store.import_calls(import).await.unwrap(), 0);
    let there = fake.names(&calendar).len();
    let targets = world.store.import_targets(import).await.unwrap();
    assert_eq!(targets[0].sums.there, there as u64);
    assert!(there < 300);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake.names(&calendar).len(), there);
    // And out again, with its calendar.
    world.send(ImportCommand::Remove(import));
    world.ends(import, ImportState::Removed).await;
    assert_eq!(world.new_calendar().await, None);
    world.stop().await;
}

/// The answers to its events are lost, and then nobody can sign in: whoever stops it does not have to.
#[tokio::test]
async fn it_is_stopped_without_the_sign_in_that_is_missing() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    fake.fail("PUT", "/calendars/", Fault::LostAnswer, usize::MAX);
    fake.fail("GET", "/calendars/", Fault::LostRequest, usize::MAX);
    let looked = fake.count("GET");
    let text = many();
    let import = world.queued(&[("many.ics", &text)]).await;
    // One was sent, and looked for in vain.
    let is_asked = async {
        while fake.count("GET") == looked {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, is_asked).await.unwrap();
    *world.sign.0.lock().unwrap() = Where::Locked;
    world.send(ImportCommand::Stop(import));
    world.ends(import, ImportState::Stopped).await;
    assert_eq!(world.store.import_calls(import).await.unwrap(), 0);
    let targets = world.store.import_targets(import).await.unwrap();
    assert!(targets[0].sums.unsure > 0, "{targets:?}");
    assert_eq!(targets[0].sums.asked, 0);
    // What still waits is a change of the account like any other.
    let waiting = world.store.waiting_items().await.unwrap();
    assert!(waiting.iter().all(|own| !own.is_import), "{waiting:?}");
    world.stop().await;
}

#[tokio::test]
async fn a_calendar_that_is_deleted_meanwhile_stays_deleted() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let text = many();
    let files = [("many.ics", text.as_str()), ("crew.vcf", CREW)];
    let import = world.queued(&files).await;
    world.some_are_in(import).await;
    let calendar = world.new_calendar().await.unwrap();
    fake.remove_collection(&calendar);
    world.ends(import, ImportState::Done).await;
    let [events, people] = world.targets(import).await;
    assert_eq!(
        events.sums.there + events.sums.failed + events.sums.unsure,
        300
    );
    assert!(events.sums.failed > 0);
    assert_eq!(counted(&people), (2, 2, 0));
    assert_eq!(world.new_calendar().await, None);
    world.stop().await;
}

#[tokio::test]
async fn a_server_that_refuses_every_event_is_not_believed() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let text = many();
    let files = [("many.ics", text.as_str()), ("crew.vcf", CREW)];
    fake.fail("PUT", "/calendars/", Fault::status(403), usize::MAX);
    let import = world.queued(&files).await;
    world.waits(import, ImportReason::Refusing).await;
    let [events, people] = world.targets(import).await;
    assert!(events.sums.unsure < 30, "{events:?}");
    // The contacts did not wait for it.
    assert_eq!(counted(&people), (2, 2, 0));
    fake.recover();
    world.send(ImportCommand::GoOn(import));
    world.ends(import, ImportState::Done).await;
    let [events, _] = world.targets(import).await;
    assert_eq!(events.sums.there + events.sums.unsure, 300);
    assert!(events.sums.there > 270);
    world.stop().await;
}

#[tokio::test]
async fn google_gets_them_with_a_group_and_writes_to_nobody() {
    let fake = Arc::new(FakeGoogle::start().await);
    let mut world = World::new(Where::Google(Arc::clone(&fake))).await;
    let import = world.queued(&BOTH).await;
    world.ends(import, ImportState::Done).await;
    let [events, people] = world.targets(import).await;
    assert_eq!((counted(&events), counted(&people)), ((3, 3, 0), (2, 2, 0)));
    assert_eq!(fake.count_people(), 2);
    let calendar = events.remote_id.clone().unwrap();
    assert_ne!(fake.event_ids(&calendar), Vec::<String>::new());
    for asked in fake.asked() {
        assert!(
            !asked.line.contains("sendUpdates=all"),
            "somebody was told: {}",
            asked.line
        );
    }
    world.send(ImportCommand::Remove(import));
    world.ends(import, ImportState::Removed).await;
    assert_eq!(fake.count_people(), 0);
    let asked = fake.asked().into_iter().map(|asked| asked.line);
    let asked: Vec<_> = asked.filter(|line| !line.starts_with("GET")).collect();
    assert!(!fake.calendar_ids().contains(&calendar), "{asked:?}");
    world.stop().await;
}

#[tokio::test]
async fn microsoft_gets_meetings_without_their_guests() {
    let fake = FakeGraph::start().await;
    fake.mailbox().contacts();
    fake.mailbox().calendar();
    let mut world = World::with(Where::Microsoft, fake.config()).await;
    world.what(&BOTH).await;
    world.send(ImportCommand::Continue);
    let target = world.target(|own| own.account.is_some()).await;
    assert_eq!(
        target.accounts[0].events,
        Some(TakesThings::Yes {
            without_guests: true,
            without_groups: false,
        })
    );
    let import = world.begin().await;
    world.ends(import, ImportState::Done).await;
    let [events, people] = world.targets(import).await;
    assert_eq!((counted(&events), counted(&people)), ((3, 3, 0), (2, 2, 0)));
    let calendar = events.remote_id.clone().unwrap();
    let mut subjects = fake.mailbox().calendar().subjects(&calendar);
    subjects.sort();
    subjects.dedup();
    assert!(subjects.contains(&"Dinner".to_owned()), "{subjects:?}");
    for kind in ["invitation", "update", "cancellation"] {
        assert!(fake.mailbox().calendar().mailed(kind).is_empty(), "{kind}");
    }
    world.send(ImportCommand::Remove(import));
    world.ends(import, ImportState::Removed).await;
    assert_eq!(fake.mailbox().contacts().count(), 0);
    world.stop().await;
}

/// An account at Microsoft has not given its contacts yet: they are asked for before anything begins, after the permission for old mail.
#[tokio::test]
async fn microsoft_is_asked_for_the_contacts_before_it_begins() {
    let fake = FakeGraph::start().await;
    fake.mailbox().contacts();
    fake.mailbox().calendar();
    let mut world = World::with(Where::Microsoft, fake.config()).await;
    let granted = async |world: &World, scopes: &str| {
        let can = Capabilities::of(MailAccess::Graph);
        let granted = Permissions::new(scopes);
        let set = world.store.set_granted(world.account, granted, can);
        set.await.unwrap();
    };
    granted(&world, "https://graph.microsoft.com/Calendars.ReadWrite").await;
    let account = world.account;
    let needed = Can::Permission(FACTS);
    world.takers.can.lock().unwrap().insert(account, needed);
    *world.takers.after.lock().unwrap() = Some(Can::Yes(FACTS));
    let mail = "From t@example.com Mon Mar  3 10:00:00 2014\nSubject: one\nMessage-ID: <1@example.com>\n\ntext\n";
    world.what(&[BOTH[0], BOTH[1], ("a.mbox", mail)]).await;
    world.send(ImportCommand::Continue);
    let is_asked = |own: &ImportWhere| own.accounts[0].contacts == Some(TakesThings::Asking);
    let target = world.target(|own| own.account.is_some() && !is_asked(own));
    let target = target.await;
    assert_eq!(target.accounts[0].contacts, Some(TakesThings::AsksFirst));

    // Whoever says no: nothing begins, and it can be asked again.
    let window = ParentWindow::none();
    let asking = |own: &ImportDialog| matches!(own, ImportDialog::Asking { .. });
    for words in [Some("AADSTS90094".to_owned()), None] {
        let (answer, answered) = oneshot::channel();
        *world.takers.contacts.lock().unwrap() = Some(answered);
        let window = window.clone();
        world.send(ImportCommand::Start { window });
        world.dialog(asking).await;
        answer.send(words).unwrap();
        let target = world.target(|_| true).await;
        assert_eq!(target.accounts[0].contacts, Some(TakesThings::AsksFirst));
        let all = world.store.imports().await.unwrap();
        assert!(all.iter().all(|own| own.state == ImportState::New));
    }

    // "Back" takes the question back.
    let (answer, answered) = oneshot::channel();
    *world.takers.contacts.lock().unwrap() = Some(answered);
    let window = ParentWindow::none();
    world.send(ImportCommand::Start { window });
    world.dialog(asking).await;
    world.send(ImportCommand::Back);
    world.target(|_| true).await;
    let mut answer = answer;
    answer.closed().await;

    let (answer, answered) = oneshot::channel();
    *world.takers.contacts.lock().unwrap() = Some(answered);
    granted(&world, MICROSOFT).await;
    answer.send(None).unwrap();
    let import = world.begin().await;
    world.ends(import, ImportState::Done).await;
    let [events, people] = world.targets(import).await;
    assert_eq!((counted(&events), counted(&people)), ((3, 3, 0), (2, 2, 0)));
    assert_eq!(world.own(import).await.result.there, 1);
    world.stop().await;
}

/// The mail and the calendars can be there while the contacts still wait for the permission.
#[tokio::test]
async fn it_waits_for_the_permission_that_was_taken_back() {
    let fake = FakeGraph::start().await;
    fake.mailbox().contacts();
    fake.mailbox().calendar();
    let mut world = World::with(Where::Microsoft, fake.config()).await;
    world.what(&BOTH).await;
    world.send(ImportCommand::Continue);
    world.target(|own| own.account.is_some()).await;
    let can = Capabilities::of(MailAccess::Graph);
    let less = Permissions::new("https://graph.microsoft.com/Calendars.ReadWrite");
    let set = world.store.set_granted(world.account, less, can);
    set.await.unwrap();
    let import = world.begin().await;
    world.waits(import, ImportReason::Permission).await;
    let all = Permissions::new(MICROSOFT);
    world
        .store
        .set_granted(world.account, all, can)
        .await
        .unwrap();
    world.send(ImportCommand::GoOn(import));
    world.ends(import, ImportState::Done).await;
    assert_eq!(fake.mailbox().contacts().count(), 2);
    world.stop().await;
}

/// What came in is not known any more, and somebody changed one of them: it stays, and so does the rest, as nobody can tell them apart.
#[tokio::test]
async fn what_changed_stays_when_nobody_knows_what_it_was() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let import = world.queued(&BOTH).await;
    world.ends(import, ImportState::Done).await;
    let calendar = world.new_calendar().await.unwrap();
    let names = fake.names(&calendar);
    let mut all = names.iter();
    let swim = all.find(|name| fake.text(&calendar, name).unwrap().contains("Swim"));
    let swim = swim.unwrap().clone();
    let text = fake.text(&calendar, &swim).unwrap();
    fake.put(&calendar, &swim, text.replace("Swim", "Swim with Ann"));
    let again = calendar::CalendarCommand::Refresh;
    world
        .hubs
        .calendar
        .send(calendar::Input::Command(again))
        .unwrap();
    let database = rusqlite::Connection::open(world.store.path()).unwrap();
    database.busy_timeout(PATIENCE).unwrap();
    let is_known = async {
        let sql = "SELECT EXISTS (SELECT 1 FROM event_texts WHERE record LIKE '%Swim with Ann%')";
        while !database
            .query_row(sql, [], |row| row.get::<_, bool>(0))
            .unwrap()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, is_known).await.unwrap();
    let sql = "UPDATE import_made SET kept = NULL, kept_file = NULL";
    assert_eq!(database.execute(sql, []).unwrap(), 5);
    world.send(ImportCommand::Remove(import));
    world.ends(import, ImportState::Removed).await;
    let left = said(&fake, &calendar);
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(left.iter().any(|own| own.contains("Swim with Ann")));
    for (target, count) in world.targets(import).await.iter().zip([3, 2]) {
        let sums = target.sums;
        assert_eq!((sums.there, sums.unnamed, sums.removed), (count, count, 0));
    }
    world.stop().await;
}

/// Whether there will be a new group is known before the start, or it is said that nobody knows: then it is asked again.
#[tokio::test]
async fn it_is_known_before_whether_contacts_get_a_group() {
    let fake = FakeDav::start(Manner::default()).await;
    let mut world = World::new(at(&fake).await).await;
    let place = std::mem::replace(&mut *world.sign.0.lock().unwrap(), Where::Locked);
    world.what(&BOTH).await;
    world.send(ImportCommand::Continue);
    let not_now = Some(TakesThings::NotNow);
    let own = world
        .target(|own| own.accounts[0].contacts == not_now)
        .await;
    assert_eq!(own.accounts[0].events, not_now);
    *world.sign.0.lock().unwrap() = place;
    world.network.send_replace(Connectivity::Offline);
    world.network.send_replace(Connectivity::Online);
    let yes = Some(TakesThings::Yes {
        without_guests: false,
        without_groups: false,
    });
    world.target(|own| own.accounts[0].contacts == yes).await;
    world.stop().await;
}

/// An account whose contacts have no groups.
struct NoGroups;

impl Homes for NoGroups {
    fn calendars(&self, _: AccountId) -> Answer<'_, Takes<CalendarHome>> {
        Box::pin(std::future::ready(Takes::Never))
    }

    fn contacts(&self, _: AccountId) -> Answer<'_, Takes<ContactHome>> {
        let can = my_mail_model::ContactAbilities {
            groups: my_mail_model::ContactGroups::None,
            favourites: false,
            directory: false,
            kinds_of_email: false,
            birthday_without_year: false,
            limits: None,
        };
        let place = "book".parse().unwrap();
        Box::pin(std::future::ready(Takes::Yes(ContactHome { can, place })))
    }

    fn is_empty<'a>(&'a self, _: AccountId, _: &'a RemoteId) -> Answer<'a, Result<bool, WayFault>> {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn changed(&self, _: AccountId, _: ImportKind) {}

    fn look_again(&self, _: ImportKind) {}
}

#[tokio::test]
async fn contacts_without_groups_are_told_apart() {
    let takes = super::super::hub::takes_of(&NoGroups, AccountId::random()).await;
    let contacts = TakesThings::Yes {
        without_guests: false,
        without_groups: true,
    };
    assert_eq!(takes, [TakesThings::No, contacts]);
}

/// What an export reads of `thing`: the titles or names.
async fn read_back(world: &World, account: AccountId, thing: Thing) -> Result<Vec<String>, Unread> {
    let clients = Clients::new(world.graph.clone(), world.store.clone());
    let things = RealThings {
        store: world.store.clone(),
        mailboxes: world.mailboxes.subscribe(),
        calendars: CalendarClients {
            mail: clients.clone(),
            store: world.store.clone(),
        },
        contacts: ContactClients {
            mail: clients,
            store: world.store.clone(),
        },
    };
    let mut reading = things.read(account, thing).await?;
    let mut titles = Vec::new();
    while let Some(portion) = reading.next().await? {
        match portion {
            Portion::Events(own) => {
                assert_eq!(own.unreadable, 0);
                titles.extend(own.events.into_iter().map(|own| own.title));
            }
            Portion::Contacts(own) => {
                assert_eq!(own.unreadable, 0);
                // The group they came into is a card of its own at some servers.
                let people = own.contacts.into_iter().filter(|own| !own.card.is_group());
                titles.extend(people.map(|own| own.name));
            }
        }
    }
    titles.sort();
    Ok(titles)
}

/// What came in is what an export reads of the same servers, whichever they are.
#[tokio::test]
async fn an_export_reads_what_came_in() {
    let dav = FakeDav::start(Manner::default()).await;
    let google = Arc::new(FakeGoogle::start().await);
    let microsoft = FakeGraph::start().await;
    microsoft.mailbox().contacts();
    microsoft.mailbox().calendar();
    for (place, graph) in [
        (at(&dav).await, GraphConfig::default()),
        (Where::Google(google), GraphConfig::default()),
        (Where::Microsoft, microsoft.config()),
    ] {
        let mut world = World::with(place, graph).await;
        let import = world.queued(&BOTH).await;
        world.ends(import, ImportState::Done).await;
        let [events, _] = world.targets(import).await;
        let calendar = |id| Thing::Calendar { id, is_own: true };
        let id = events.remote_id.unwrap().parse().unwrap();
        let read = read_back(&world, world.account, calendar(id)).await;
        assert_eq!(read.unwrap(), ["Dinner", "Race", "Swim"]);
        let mut people = Vec::new();
        for place in world.store.contact_places().await.unwrap() {
            let own = Thing::Contacts(place.record.id);
            people.extend(read_back(&world, world.account, own).await.unwrap());
        }
        people.sort();
        assert_eq!(people, ["Ann Archer", "Ben Bow"]);

        let gone = calendar("/nowhere/".parse().unwrap());
        let nobody = read_back(&world, AccountId::random(), gone.clone()).await;
        assert_eq!(nobody.unwrap_err().kind, ErrorKind::Cancelled);
        for (now, kind) in [
            (Where::Locked, ErrorKind::SignInAgain),
            (Where::Nowhere, ErrorKind::Unsupported),
        ] {
            *world.sign.0.lock().unwrap() = now;
            for thing in [gone.clone(), Thing::Contacts("x".parse().unwrap())] {
                let read = read_back(&world, world.account, thing).await;
                assert_eq!(read.unwrap_err().kind, kind);
            }
        }
        world.stop().await;
    }
}
