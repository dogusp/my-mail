//! The hub with its engines over a real store. The accounts are at made-up servers: a `CardDAV` one, Google and Microsoft, all three with the
//! same people.

use std::future::{Future, ready};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_auth::AccessToken;
use my_mail_dav::fake::{FakeDav, Fault as DavFault, Manner};
use my_mail_dav::{Dav, Kind};
use my_mail_google::fake::{FakeGoogle, Fault as GoogleFault};
use my_mail_graph::{
    AccessTokens, CONTACTS_PERMISSION, DIRECTORY_PERMISSION, GraphConfig, TokenUnavailable,
};
use my_mail_model::{
    AccountId, AppRegistration, ConfirmedFolders, ContactCard, ContactEmail, ContactField,
    ContactId, ContactLabel, ContactNews, ContactPhone, ContactPlaceRecord, ContactRecord,
    ContactRights, DavOrigin, DavServer, DavServers, DisplayName, Encryption, Identity,
    IdentityKey, Kept, MailServer, MailServers, NewAccess, NewAccount, Origin, Permissions,
    PersonName, StoredContact, Timestamp,
};
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{ContactRow, Store, Waits};
use my_mail_sync::{Backoff, CalendarConfig, Connectivity};
use serde_json::json;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use super::accounts::Accounts;
use super::clients::{ContactsAt, NoContacts};
use super::open_form::{About, OpenForm};
use super::*;
use crate::accounts::tokens::Mailboxes;
use crate::agenda::Trouble;
use crate::agenda::tests::hub::ManualClock;
use crate::calendar::places::Places;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::mail::tests::fake::{FakeGraph, MAIN_FOLDER};
use crate::settings::{ContactSort, Settings};
use crate::{Event, Events};

const CONTACTS: &str = "https://www.googleapis.com/auth/contacts";
const DIRECTORY: &str = "https://www.googleapis.com/auth/directory.readonly";
const PATIENCE: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_millis(400);
const MINUTE: i64 = 60_000;

/// Where an account's contacts are.
#[derive(Clone)]
enum Where {
    Dav(Arc<FakeDav>, Dav),
    Google(Arc<FakeGoogle>),
    Microsoft(Arc<FakeGraph>),
    Locked,
}

struct Sign {
    place: Mutex<Where>,
    refused: Mutex<usize>,
}

/// What signs in for an account.
#[derive(Clone)]
struct Tokens(Arc<Sign>);

impl Tokens {
    fn at(place: Where) -> Self {
        Self(Arc::new(Sign {
            place: Mutex::new(place),
            refused: Mutex::new(0),
        }))
    }
}

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> {
        let hour = std::time::SystemTime::now() + Duration::from_hours(1);
        ready(Ok(AccessToken::new("fake-token".to_owned(), hour)))
    }

    async fn reject(&self, _refused: &AccessToken) {}
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn refused(&self, _claims: Option<String>) {
        *self.0.refused.lock().unwrap() += 1;
    }

    fn contacts_at(
        &self,
        _: Option<&DavServer>,
    ) -> impl Future<Output = Result<ContactsAt, NoContacts>> {
        let place = self.0.place.lock().unwrap().clone();
        ready(match place {
            Where::Dav(_, client) => Ok(ContactsAt::Server(Box::new(client))),
            Where::Google(fake) => Ok(ContactsAt::Google(
                Box::new(fake.contacts_config()),
                AnyTokens::new(fake.tokens()),
            )),
            Where::Microsoft(_) => Ok(ContactsAt::Microsoft),
            Where::Locked => Err(NoContacts::KeyringLocked),
        })
    }
}

async fn dav() -> Where {
    let fake = FakeDav::start(Manner::default()).await;
    fake.add_collection(Kind::Contacts, "people", "People");
    let client = fake.patient_client(Kind::Contacts).await;
    Where::Dav(Arc::new(fake), client)
}

async fn google() -> Where {
    Where::Google(Arc::new(FakeGoogle::start().await))
}

async fn microsoft() -> Where {
    let fake = FakeGraph::start().await;
    fake.mailbox().contacts();
    Where::Microsoft(Arc::new(fake))
}

impl Where {
    /// Somebody is put there by another program. Their id at Microsoft, which gives its own.
    fn put(&self, id: &str, given: &str, family: &str, address: &str) -> String {
        self.put_with(id, given, family, address, "")
    }

    fn put_with(&self, id: &str, given: &str, family: &str, address: &str, phone: &str) -> String {
        match self {
            Self::Dav(fake, _) => {
                let email = (!address.is_empty()).then(|| format!("EMAIL:{address}\r\n"));
                let phone = (!phone.is_empty()).then(|| format!("TEL;TYPE=CELL:{phone}\r\n"));
                let text = format!(
                    "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{id}-uid\r\nN:{family};{given};;;\r\nFN:{given} {family}\r\n{}{}END:VCARD\r\n",
                    email.unwrap_or_default(),
                    phone.unwrap_or_default()
                );
                fake.put("people", &format!("{id}.vcf"), text);
            }
            Self::Google(fake) => {
                let mut person = json!({"names": [{"givenName": given, "familyName": family}]});
                if !address.is_empty() {
                    person["emailAddresses"] = json!([{"value": address}]);
                }
                if !phone.is_empty() {
                    person["phoneNumbers"] = json!([{"value": phone, "type": "mobile"}]);
                }
                fake.put_person(&format!("people/c{id}"), &person);
            }
            Self::Microsoft(fake) => {
                let mut contact = json!({
                    "displayName": format!("{given} {family}"), "givenName": given, "surname": family
                });
                if !address.is_empty() {
                    contact["emailAddresses"] = json!([{"name": given, "address": address}]);
                }
                if !phone.is_empty() {
                    contact["mobilePhone"] = json!(phone);
                }
                return fake.mailbox().contacts().put(MAIN_FOLDER, &contact);
            }
            Self::Locked => unreachable!(),
        }
        id.to_owned()
    }

    fn count(&self) -> usize {
        match self {
            Self::Dav(fake, _) => fake.names("people").len(),
            Self::Google(fake) => fake.count_people(),
            Self::Microsoft(fake) => fake.mailbox().contacts().count(),
            Self::Locked => 0,
        }
    }

    /// How many requests changed something, or tried to.
    fn writes(&self) -> usize {
        match self {
            Self::Dav(fake, _) => fake.count("PUT") + fake.count("DELETE"),
            Self::Google(fake) => {
                let asked = fake.asked().into_iter();
                asked.filter(|asked| !asked.line.starts_with("GET")).count()
            }
            Self::Microsoft(fake) => fake.mailbox().wrote("/"),
            Self::Locked => 0,
        }
    }

    /// How many requests there were at all.
    fn asked(&self) -> usize {
        match self {
            Self::Dav(fake, _) => fake.requests().len(),
            Self::Google(fake) => fake.asked().len(),
            Self::Microsoft(fake) => fake.mailbox().requests.len(),
            Self::Locked => 0,
        }
    }

    fn granted(&self) -> Permissions {
        match self {
            Self::Google(_) => Permissions::new(CONTACTS),
            Self::Microsoft(_) => Permissions::new(CONTACTS_PERMISSION),
            Self::Dav(..) | Self::Locked => Permissions::default(),
        }
    }
}

fn servers(login: &str) -> (MailServers, DavServers) {
    let server = |host: &str, port: u16| {
        let port = NonZeroU16::new(port).unwrap();
        MailServer::new(host, port, Encryption::Tls, login).unwrap()
    };
    let incoming = server("imap.example.org", 993);
    let outgoing = server("smtp.example.org", 465);
    let mail = MailServers::new(incoming, outgoing, Origin::Typed);
    let contacts = DavServer::new("https://dav.example.org/", login, DavOrigin::Typed).unwrap();
    let dav = DavServers {
        calendars: None,
        contacts: Some(contacts),
    };
    (mail, dav)
}

async fn add_account(store: &Store, number: u8, place: &Where) -> AccountId {
    let address = format!("me{number}@example.com").parse().unwrap();
    let name = DisplayName::new("Test Person");
    let registration = AppRegistration::MyMail;
    let new = match place {
        Where::Microsoft(_) => {
            let identity = IdentityKey {
                tenant_id: "00000000-0000-0000-0000-0000000000aa".parse().unwrap(),
                object_id: format!("00000000-0000-0000-0000-0000000000{number:02}")
                    .parse()
                    .unwrap(),
            };
            NewAccount {
                permissions: place.granted(),
                ..NewAccount::microsoft(identity, address, name, registration)
            }
        }
        Where::Google(_) => NewAccount {
            identity: Identity::Google(format!("10000000000000000000{number}").parse().unwrap()),
            address,
            display_name: name,
            registration,
            access: NewAccess::Gmail,
            capabilities: None,
            permissions: place.granted(),
            folders: ConfirmedFolders::default(),
        },
        Where::Dav(..) | Where::Locked => {
            let (mail, dav) = servers(&format!("me{number}@example.com"));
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
    };
    store.add_account(new).await.unwrap().id
}

fn config() -> CalendarConfig {
    let mut config = CalendarConfig::contacts();
    config.soon = Duration::from_millis(20);
    config.changes_every = Duration::from_millis(100);
    config.fresh_for = Duration::ZERO;
    config.stop_within = Duration::from_millis(300);
    config.backoff = Backoff {
        first: Duration::from_millis(20),
        longest: Duration::from_millis(100),
    };
    config.offline_backoff = config.backoff;
    config
}

struct Bench {
    store: Store,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    settings: watch::Sender<Settings>,
    clock: ManualClock,
    clients: Clients<Tokens>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,

    request: u64,
    /// What was told last of each, as it stands until something else is told.
    last: (Option<Pane>, Option<Page>, Option<Listed>),
    network: watch::Sender<Connectivity>,
    _dir: tempfile::TempDir,
}

impl Bench {
    /// An account at each place.
    async fn new(places: Vec<Where>) -> Self {
        Self::with(places, config()).await
    }

    async fn with(places: Vec<Where>, config: CalendarConfig) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let mut boxes = Vec::new();
        for (number, place) in (1..).zip(&places) {
            let id = add_account(&store, number, place).await;
            boxes.push((id, Tokens::at(place.clone())));
        }
        let graph = places.iter().find_map(|place| match place {
            Where::Microsoft(fake) => Some(fake.config()),
            _ => None,
        });
        let graph = graph.unwrap_or_else(GraphConfig::default);
        let mailboxes = watch::Sender::new(boxes);
        let network = watch::Sender::new(Connectivity::Unknown);
        let settings = watch::Sender::new(Settings::default());
        let clock = ManualClock::new(Timestamp::now(), jiff::tz::TimeZone::UTC);
        let (tx, rx) = mpsc::unbounded_channel();
        let clients = Clients::new(graph, store.clone());
        let opened = open(Parts {
            store: store.clone(),
            clients: clients.clone(),
            mailboxes: mailboxes.subscribe(),
            places: Places::default(),
            network: network.subscribe(),
            settings: settings.subscribe(),
            config,
            clock: clock.clone(),
            events: EventSink::new(tx),
        });
        Self {
            store,
            mailboxes,
            settings,
            clock,
            clients,
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            request: 0,
            last: (None, None, None),
            network,
            _dir: dir,
        }
    }

    fn send(&mut self, command: ContactsCommand) {
        match &command {
            ContactsCommand::Open(_) => self.last.1 = None,
            ContactsCommand::Show { .. } | ContactsCommand::Rows { .. } => self.last.2 = None,
            _ => {}
        }
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn note(&mut self, event: &ContactsEvent) {
        match event {
            ContactsEvent::Pane(pane) => self.last.0 = Some((**pane).clone()),
            ContactsEvent::Page(page) => self.last.1 = Some((**page).clone()),
            ContactsEvent::Listed(list) => self.last.2 = Some((**list).clone()),
            _ => {}
        }
    }

    fn show(&mut self, of: Listing) {
        self.request += 1;
        self.send(ContactsCommand::Show {
            request: self.request,
            of,
            from: 0,
            most: 50,
        });
    }

    async fn event(&mut self) -> ContactsEvent {
        match self.events.recv().await.unwrap() {
            Event::Contacts(event) => {
                self.note(&event);
                event
            }
            other => panic!("{other:?}"),
        }
    }

    /// The first event of which `pick` takes something, whatever comes before it.
    async fn until<T>(&mut self, mut pick: impl FnMut(ContactsEvent) -> Option<T>) -> T {
        let mut heard = Vec::new();
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                let event = self.event().await;
                heard.push(event.clone());
                if let Some(found) = pick(event) {
                    return found;
                }
            }
        });
        let found = found.await;
        found.unwrap_or_else(|_| panic!("only {heard:?}"))
    }

    async fn list(&mut self, names: &[&str]) -> Listed {
        let mut last = self.last.2.as_ref().map(named).unwrap_or_default();
        if let Some(list) = self.last.2.as_ref().filter(|_| last == names) {
            return list.clone();
        }
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let ContactsEvent::Listed(list) = self.event().await {
                    last = named(&list);
                    if last == names {
                        return *list;
                    }
                }
            }
        });
        let found = found.await;
        found.unwrap_or_else(|_| panic!("the last one was {last:?}, not {names:?}"))
    }

    async fn page(&mut self, mut wanted: impl FnMut(&PersonPage) -> bool) -> PersonPage {
        if let Some(Page::Person(page)) = self.last.1.as_ref()
            && wanted(page)
        {
            return (**page).clone();
        }
        self.until(|event| match event {
            ContactsEvent::Page(page) => match *page {
                Page::Person(page) if wanted(&page) => Some(*page),
                _ => None,
            },
            _ => None,
        })
        .await
    }

    async fn group(&mut self, mut wanted: impl FnMut(&GroupPage) -> bool) -> GroupPage {
        if let Some(Page::Group(page)) = self.last.1.as_ref()
            && wanted(page)
        {
            return page.clone();
        }
        self.until(|event| match event {
            ContactsEvent::Page(page) => match *page {
                Page::Group(page) if wanted(&page) => Some(page),
                _ => None,
            },
            _ => None,
        })
        .await
    }

    async fn form(&mut self, mut wanted: impl FnMut(&Form) -> bool) -> Form {
        self.until(|event| match event {
            ContactsEvent::Form(form) if wanted(&form) => Some(*form),
            _ => None,
        })
        .await
    }

    async fn pane(&mut self, mut wanted: impl FnMut(&Pane) -> bool) -> Pane {
        if let Some(pane) = self.last.0.as_ref().filter(|pane| wanted(pane)) {
            return pane.clone();
        }
        self.until(|event| match event {
            ContactsEvent::Pane(pane) if wanted(&pane) => Some(*pane),
            _ => None,
        })
        .await
    }

    /// Does something, and says what the user hears of it, with the number for Undo.
    async fn does(&mut self, deed: Deed) -> (Option<u64>, Did) {
        self.send(ContactsCommand::Do(deed));
        self.until(|event| match event {
            ContactsEvent::Did { did, what } => Some((did, what)),
            ContactsEvent::NotDone(why) => panic!("{why:?}"),
            _ => None,
        })
        .await
    }

    async fn does_not(&mut self, deed: Deed) -> NotDone {
        self.send(ContactsCommand::Do(deed));
        self.until(|event| match event {
            ContactsEvent::NotDone(why) => Some(why),
            ContactsEvent::Did { what, .. } => panic!("{what:?}"),
            _ => None,
        })
        .await
    }

    async fn undoes(&mut self, number: Option<u64>) -> bool {
        let number = number.expect("something that can be taken back");
        self.send(ContactsCommand::Undo { did: number });
        self.until(|event| match event {
            ContactsEvent::Undone { did, in_time } if did == number => Some(in_time),
            _ => None,
        })
        .await
    }

    async fn ended(&mut self) -> Stopped {
        self.until(|event| match event {
            ContactsEvent::Ended(stopped) => Some(*stopped),
            _ => None,
        })
        .await
    }

    /// Everything that was done has reached the servers.
    async fn is_sent(&self) {
        let waits = async {
            while !self.store.waiting_items().await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let waited = tokio::time::timeout(PATIENCE, waits).await;
        let left = self.store.waiting_items().await;
        waited.unwrap_or_else(|_| panic!("{left:?}"));
    }

    /// Lets everything on its way arrive.
    async fn settle(&mut self) -> Vec<ContactsEvent> {
        let mut heard = Vec::new();
        while let Ok(event) = tokio::time::timeout(QUIET, self.events.recv()).await {
            if let Some(Event::Contacts(event)) = event {
                self.note(&event);
                heard.push(event);
            }
        }
        heard
    }

    async fn contact(&self, name: &str) -> ContactId {
        self.row(name).await.contact
    }

    async fn row(&self, name: &str) -> ContactRow {
        let found = self.store.find_contacts(name.to_owned(), 10).await.unwrap();
        let mut found = found.into_iter().filter(|row| row.name == name);
        found.next().unwrap_or_else(|| panic!("no {name}"))
    }

    fn account(&self, place: usize) -> AccountId {
        self.mailboxes.borrow()[place].0
    }

    async fn stop(self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE, done).await.unwrap().unwrap();
        self.hub.await.unwrap();
    }
}

fn named(list: &Listed) -> Vec<String> {
    let names = list.rows.iter().map(|row| match row {
        Row::Person(row) => row.name.clone(),
        Row::Unsaved(one) => one.address.clone(),
    });
    names.collect()
}

fn email(address: &str) -> Entry<ContactEmail> {
    Entry {
        id: 0,
        value: ContactEmail {
            address: address.to_owned(),
            label: ContactLabel::Other,
            is_preferred: false,
        },
    }
}

fn mobile(number: &str) -> Entry<ContactPhone> {
    Entry {
        id: 0,
        value: ContactPhone {
            number: number.to_owned(),
            label: ContactLabel::Mobile,
            is_preferred: false,
        },
    }
}

/// One of each, and what it is called.
async fn all() -> [(&'static str, Where); 3] {
    [
        ("a server", dav().await),
        ("Google", google().await),
        ("Microsoft", microsoft().await),
    ]
}

#[tokio::test]
async fn the_open_list_shows_who_is_there_and_follows_the_server() {
    for (name, place) in all().await {
        place.put("lena", "Lena", "Fischer", "lena@example.com");
        place.put("sam", "Sam", "Adler", "");
        let mut bench = Bench::new(vec![place.clone()]).await;
        bench.show(Listing::Everybody);
        let list = bench.list(&["Lena Fischer", "Sam Adler"]).await;
        assert_eq!((list.request, list.total), (1, 2), "{name}");
        assert_eq!(list.letters, [(Some('l'), 1), (Some('s'), 1)]);
        let pane = bench.pane(|pane| !pane.accounts[0].is_loading).await;
        assert_eq!((pane.all, pane.accounts[0].access), (2, Access::Here));

        bench
            .settings
            .send_modify(|settings| settings.contact_sort = ContactSort::LastName);
        bench.list(&["Sam Adler", "Lena Fischer"]).await;
        place.put("mia", "Mia", "Keller", "mia@example.com");
        bench.send(ContactsCommand::Refresh);
        bench
            .list(&["Sam Adler", "Lena Fischer", "Mia Keller"])
            .await;
        let contact = bench.contact("Mia Keller").await;
        bench.send(ContactsCommand::Where { contact });
        let row = bench
            .until(|event| match event {
                ContactsEvent::At { row, .. } => Some(row),
                _ => None,
            })
            .await;
        assert_eq!(row, Some(2));

        // A search, and rows further on.
        bench.show(Listing::Found("kel".to_owned()));
        bench.list(&["Mia Keller"]).await;
        bench.show(Listing::Everybody);
        bench.send(ContactsCommand::Rows { from: 1, most: 1 });
        assert_eq!(bench.list(&["Lena Fischer"]).await.total, 3);

        // Nothing is told twice, and no list once it is closed.
        bench.settle().await;
        bench.send(ContactsCommand::Refresh);
        let again = bench.settle().await;
        let is_list = |event: &&ContactsEvent| matches!(event, ContactsEvent::Listed(_));
        assert_eq!(again.iter().filter(is_list).count(), 0, "{again:?}");
        bench.send(ContactsCommand::Hide);
        place.put("ben", "Ben", "Berger", "");
        bench.send(ContactsCommand::Refresh);
        let again = bench.settle().await;
        assert_eq!(again.iter().filter(is_list).count(), 0, "{again:?}");
        bench.stop().await;
    }
}

#[tokio::test]
async fn somebody_new_is_kept_and_changed() {
    for (name, place) in all().await {
        let mut bench = Bench::new(vec![place.clone()]).await;
        bench.show(Listing::Everybody);
        bench.pane(|pane| !pane.accounts[0].is_loading).await;
        let new = |form| ContactsCommand::New {
            form,
            card: Box::default(),
            account: None,
        };
        bench.send(new(1));
        let form = bench.form(|form| form.form == 1).await;
        assert_eq!(
            (form.state, form.places.len()),
            (FormState::Ready, 1),
            "{name}"
        );
        let mut card = form.card.clone();
        let save = |form: &Form, card: &FormCard| ContactsCommand::Save {
            form: form.form,
            version: form.version,
            place: form.place,
            card: Box::new(card.clone()),
            groups: Vec::new(),
        };
        bench.send(save(&form, &card));
        let troubles = bench
            .until(|event| match event {
                ContactsEvent::NotSaved { form: 1, troubles } => Some(troubles),
                _ => None,
            })
            .await;
        assert_eq!(troubles, [FormTrouble::Nobody]);
        card.name = PersonName {
            given: "Mia".to_owned(),
            family: "Keller".to_owned(),
            ..PersonName::default()
        };
        card.emails.push(email("mia@example.com"));
        bench.send(save(&form, &card));
        let saved = |event| match event {
            ContactsEvent::Saved { contact, .. } => Some(contact),
            _ => None,
        };
        let contact = bench.until(saved).await.expect("who was made");
        bench.is_sent().await;
        assert_eq!(place.count(), 1, "{name}");

        bench.send(ContactsCommand::Edit { form: 2, contact });
        let form = bench
            .form(|form| form.form == 2 && form.state == FormState::Ready)
            .await;
        assert_eq!(form.card.emails.len(), 1);
        // A second press on Save finds nothing to save any more.
        bench.send(save(&form, &form.card));
        assert_eq!(bench.until(saved).await, None);
        bench.send(ContactsCommand::Edit { form: 3, contact });
        let form = bench.form(|form| form.form == 3).await;
        let mut card = form.card.clone();
        card.phones.push(mobile("+49 170 555 0142"));
        card.name.family = "Adler".to_owned();
        bench.send(save(&form, &card));
        assert_eq!(bench.until(saved).await, Some(contact));
        bench.send(ContactsCommand::Open(Opened::Person(contact)));
        let is_there = |page: &PersonPage| page.parts[0].waits == Waits::Nothing;
        let page = bench.page(is_there).await;
        assert_eq!(page.name, "Mia Adler", "{name}");
        assert_eq!(page.card.phones[0].number, "+49 170 555 0142");
        assert_eq!(page.card.emails[0].address, "mia@example.com");
        bench.stop().await;
    }
}

/// The user goes on with what is new before the server has it, and finds it under the server's id afterwards.
#[tokio::test]
async fn what_is_new_is_changed_and_undone_by_the_id_it_gets() {
    for (name, place) in all().await {
        place.put("lena", "Lena", "Fischer", "lena@example.com");
        let mut bench = Bench::new(vec![place.clone()]).await;
        bench.show(Listing::Everybody);
        bench.pane(|pane| !pane.accounts[0].is_loading).await;
        bench.list(&["Lena Fischer"]).await;
        let (account, lena) = (bench.account(0), bench.contact("Lena Fischer").await);
        // Nothing gets there at first.
        bench
            .mailboxes
            .send_modify(|all| all[0].1 = Tokens::at(Where::Locked));
        bench.pane(|pane| pane.accounts[0].trouble.is_some()).await;
        let add = Deed::Add {
            name: "Mateo Ortiz".to_owned(),
            address: "mateo@example.com".to_owned(),
            account: None,
        };
        let (_, what) = bench.does(add).await;
        let Did::Added {
            contact: Some(mateo),
            ..
        } = what
        else {
            panic!("{name}: {what:?}");
        };
        let make = Deed::MakeGroup {
            account,
            name: "Board".to_owned(),
            contacts: vec![lena],
        };
        let (_, what) = bench.does(make).await;
        let Did::MadeGroup {
            group: Some(group), ..
        } = what
        else {
            panic!("{name}: {what:?}");
        };
        let join = Deed::Members {
            group,
            join: vec![mateo],
            leave: Vec::new(),
        };
        let (did, _) = bench.does(join).await;
        bench.send(ContactsCommand::Edit {
            form: 1,
            contact: mateo,
        });
        let form = bench.form(|form| form.form == 1).await;

        bench
            .mailboxes
            .send_modify(|all| all[0].1 = Tokens::at(place.clone()));
        bench.is_sent().await;
        assert!(bench.undoes(did).await, "{name}");
        let mut card = form.card.clone();
        card.phones.push(mobile("+49 170 555 0142"));
        bench.send(ContactsCommand::Save {
            form: 1,
            version: form.version,
            place: None,
            card: Box::new(card),
            groups: Vec::new(),
        });
        let saved = bench.until(|event| match event {
            ContactsEvent::Saved { contact, .. } => Some(contact),
            ContactsEvent::NotDone(why) => panic!("{why:?}"),
            _ => None,
        });
        assert_eq!(saved.await, Some(mateo), "{name}");
        bench.is_sent().await;
        bench.send(ContactsCommand::Open(Opened::Group(group)));
        let page = bench.group(|page| page.group.waits == Waits::Nothing).await;
        assert_eq!(page.group.people, 1, "{name}");
        bench.send(ContactsCommand::Open(Opened::Person(mateo)));
        let page = bench
            .page(|page| page.parts[0].waits == Waits::Nothing)
            .await;
        assert_eq!(page.card.phones.len(), 1, "{name}");
        bench.stop().await;
    }
}

#[tokio::test]
async fn somebody_in_two_accounts_is_one_person() {
    let (first, second) = (microsoft().await, google().await);
    first.put("lena", "Lena", "Fischer", "lena@example.com");
    second.put_with(
        "lena",
        "Lena",
        "Fischer",
        "lena@example.com",
        "+49 30 5550177",
    );
    let mut bench = Bench::new(vec![first.clone(), second.clone()]).await;
    bench.show(Listing::Everybody);
    bench
        .pane(|pane| {
            pane.accounts
                .iter()
                .all(|one| !one.is_loading && one.people == 1)
        })
        .await;
    let contact = bench.contact("Lena Fischer").await;
    bench.send(ContactsCommand::Open(Opened::Person(contact)));
    let page = bench.page(|page| page.parts.len() == 2).await;
    assert_eq!((page.card.emails.len(), page.card.phones.len()), (1, 1));
    assert_eq!(
        (page.star.is_on, page.star.is_here),
        (false, true),
        "Microsoft has none"
    );

    // A name goes to both.
    bench.send(ContactsCommand::Edit { form: 1, contact });
    let form = bench.form(|form| form.state == FormState::Ready).await;
    assert_eq!(form.places.len(), 2);
    let mut card = form.card.clone();
    card.name.family = "Adler".to_owned();
    bench.send(ContactsCommand::Save {
        form: 1,
        version: form.version,
        place: None,
        card: Box::new(card),
        groups: Vec::new(),
    });
    bench
        .page(|page| page.name == "Lena Adler" && page.parts.len() == 2)
        .await;
    bench.is_sent().await;
    assert_eq!((first.writes(), second.writes()), (1, 1));

    // The star: at Google, and on this computer for Microsoft.
    let star = |on| Deed::Star {
        contacts: vec![contact],
        on,
    };
    let (did, what) = bench.does(star(true)).await;
    assert!(matches!(
        what,
        Did::Starred {
            on: true,
            is_here: true,
            people: 1,
            ..
        }
    ));
    bench.page(|page| page.star.is_on).await;
    assert_eq!(bench.does_not(star(true)).await, NotDone::Nothing);
    bench.is_sent().await;
    assert!(bench.undoes(did).await, "by the opposite");
    bench.page(|page| !page.star.is_on).await;

    // Two again, and one.
    let (did, what) = bench.does(Deed::Separate(contact)).await;
    assert!(matches!(what, Did::Separated { people: 2, .. }));
    bench.page(|page| page.parts.len() == 1).await;
    assert!(bench.undoes(did).await);
    bench.page(|page| page.parts.len() == 2).await;

    // Deleted in both, once Undo is over.
    let (did, what) = bench.does(Deed::Delete(vec![contact])).await;
    assert!(matches!(what, Did::Deleted { people: 1, .. }));
    bench
        .until(|event| match event {
            ContactsEvent::Page(page) => matches!(*page, Page::Gone(_)).then_some(()),
            _ => None,
        })
        .await;
    bench.settle().await;
    assert_eq!((first.count(), second.count()), (1, 1));
    let wait = |pane: &Pane, count: u32| pane.accounts.iter().all(|one| one.waiting == count);
    bench.pane(|pane| wait(pane, 1)).await;
    assert!(bench.undoes(did).await);
    // Known at once, not when the engines next look for something to send.
    bench.pane(|pane| wait(pane, 0)).await;
    let page = bench.page(|page| page.parts.len() == 2).await;
    let (did, _) = bench.does(Deed::Delete(vec![page.contact])).await;
    bench.clock.pass(2 * MINUTE, false);
    bench.is_sent().await;
    assert_eq!((first.count(), second.count()), (0, 0));
    assert!(!bench.undoes(did).await);
    bench.stop().await;
}

/// The accounts of the pane stand as the user put them, whichever order their mailboxes come in.
#[tokio::test]
async fn the_accounts_are_in_the_users_order() {
    let places = vec![microsoft().await, microsoft().await, microsoft().await];
    let mut bench = Bench::new(places).await;
    let mut order = vec![bench.account(0), bench.account(1), bench.account(2)];
    let stands = |pane: &Pane, order: &[AccountId]| {
        pane.accounts
            .iter()
            .map(|one| one.account)
            .eq(order.iter().copied())
    };
    bench.mailboxes.send_modify(|all| all.reverse());
    bench.show(Listing::Everybody);
    bench.pane(|pane| stands(pane, &order)).await;
    // Moved meanwhile: seen when the user next looks at my-mail.
    order.rotate_left(1);
    bench.store.reorder_accounts(order.clone()).await.unwrap();
    bench.inputs.send(Input::Looked).unwrap();
    bench.pane(|pane| stands(pane, &order)).await;
    bench.stop().await;
}

/// What "Groups…" and "Add people…" say of a group with the first of these two in it.
async fn is_offered(bench: &mut Bench, name: &str, group: ContactGroupId, both: [ContactId; 2]) {
    let account = bench.account(0);
    bench.send(ContactsCommand::Groups {
        request: 7,
        contacts: both.to_vec(),
    });
    let choices = bench.until(|event| match event {
        ContactsEvent::Groups {
            request: 7,
            groups,
            accounts,
        } => Some((groups, accounts)),
        _ => None,
    });
    let (choices, accounts) = choices.await;
    assert_eq!(accounts, [account], "{name}");
    let [board] = &choices[..] else {
        panic!("{name}");
    };
    assert_eq!(
        (board.group.id, board.inside, board.of),
        (group, 1, 2),
        "{name}"
    );
    assert_eq!(board.ends_when_empty, name == "Microsoft", "{name}");
    for (words, found) in [
        ("", &["Sam Weber"][..]),
        ("web", &["Sam Weber"]),
        ("lena", &[]),
    ] {
        bench.send(ContactsCommand::Beside {
            request: 8,
            group,
            words: words.to_owned(),
        });
        let people = bench.until(|event| match event {
            ContactsEvent::Beside {
                people,
                is_cut: false,
                ..
            } => Some(people),
            _ => None,
        });
        let people = people.await;
        let names: Vec<&str> = people.iter().map(|row| &*row.name).collect();
        assert_eq!(names, found, "{name}: {words}");
    }
}

#[tokio::test]
async fn groups_are_made_filled_renamed_and_deleted() {
    for (name, place) in all().await {
        place.put("lena", "Lena", "Fischer", "lena@example.com");
        place.put("sam", "Sam", "Weber", "");
        let mut bench = Bench::new(vec![place.clone()]).await;
        bench.show(Listing::Everybody);
        bench.list(&["Lena Fischer", "Sam Weber"]).await;
        bench.pane(|pane| !pane.accounts[0].is_loading).await;
        let (lena, sam) = (
            bench.contact("Lena Fischer").await,
            bench.contact("Sam Weber").await,
        );
        let account = bench.account(0);
        let make = |group: &str| Deed::MakeGroup {
            account,
            name: group.to_owned(),
            contacts: vec![lena],
        };
        assert_eq!(bench.does_not(make("  ")).await, NotDone::NoName);
        let (_, what) = bench.does(make("Board")).await;
        let Did::MadeGroup {
            group: Some(group),
            people: 1,
            ..
        } = what
        else {
            panic!("{name}: {what:?}");
        };
        assert_eq!(bench.does_not(make("board")).await, NotDone::NameTaken);
        bench.is_sent().await;

        is_offered(&mut bench, name, group, [lena, sam]).await;

        bench.send(ContactsCommand::Open(Opened::Group(group)));
        bench.group(|page| page.addresses.len() == 1).await;
        let join = Deed::Members {
            group,
            join: vec![sam, lena],
            leave: Vec::new(),
        };
        let (did, what) = bench.does(join).await;
        assert!(
            matches!(
                what,
                Did::Members {
                    joined: 1,
                    left: 0,
                    ..
                }
            ),
            "{name}"
        );
        let page = bench.group(|page| page.group.people == 2).await;
        assert_eq!(page.without_address, [(sam, "Sam Weber".to_owned())]);
        assert_eq!(
            page.ends_when_empty,
            matches!(place, Where::Microsoft(_)),
            "{name}"
        );
        bench.is_sent().await;
        assert!(bench.undoes(did).await);
        bench.group(|page| page.group.people == 1).await;
        bench.is_sent().await;

        let rename = Deed::RenameGroup {
            group,
            name: "Council".to_owned(),
        };
        bench.does(rename).await;
        bench.is_sent().await;
        let council = |pane: &Pane| {
            let group = pane.accounts[0]
                .groups
                .first()
                .map(|group| (group.name.clone(), group.id));
            group
                .filter(|(name, _)| name == "Council")
                .map(|(_, id)| id)
        };
        bench.settle().await;
        bench.send(ContactsCommand::Pane);
        let there = bench.pane(|pane| council(pane).is_some()).await;
        let group = council(&there).unwrap();
        let (did, _) = bench.does(Deed::DeleteGroup(group)).await;
        assert!(bench.undoes(did).await);
        bench.does(Deed::DeleteGroup(group)).await;
        bench.clock.pass(2 * MINUTE, false);
        bench.is_sent().await;
        bench.settle().await;
        bench.send(ContactsCommand::Pane);
        let left = bench.pane(|_| true).await;
        assert_eq!((left.accounts[0].groups.len(), left.all), (0, 2), "{name}");
        bench.stop().await;
    }
}

#[tokio::test]
async fn two_cards_become_one() {
    for (name, place) in all().await {
        place.put_with("sam", "Sam", "Lee", "sam@example.com", "");
        place.put_with("sam2", "Sam", "Lee", "sam@example.com", "+49 170 555 0100");
        let mut bench = Bench::new(vec![place.clone()]).await;
        bench.show(Listing::Everybody);
        bench.list(&["Sam Lee", "Sam Lee"]).await;
        bench.pane(|pane| !pane.accounts[0].is_loading).await;
        let twins = |event| match event {
            ContactsEvent::Twins(twins) => Some(twins),
            _ => None,
        };
        bench.send(ContactsCommand::Twins);
        let found = bench.until(twins).await;
        let [twin] = &found[..] else {
            panic!("{name}: {found:?}");
        };
        assert_eq!(
            (twin.together.phones.len(), twin.together.emails.len()),
            (1, 1)
        );
        assert_eq!(twin.lost, [], "{name}");
        // Left apart they are not offered again, until that is taken back.
        let (one, other) = (twin.one.0, twin.other.0);
        let (did, _) = bench.does(Deed::KeepApart(one, other)).await;
        bench.send(ContactsCommand::Twins);
        assert_eq!(bench.until(twins).await.len(), 0);
        assert!(bench.undoes(did).await);

        let (_, what) = bench.does(Deed::Join { one, other }).await;
        assert!(matches!(what, Did::Joined { .. }));
        bench.list(&["Sam Lee"]).await;
        bench.settle().await;
        assert_eq!(
            (place.count(), place.writes()),
            (2, 0),
            "{name}: Undo is possible"
        );
        bench.clock.pass(2 * MINUTE, false);
        bench.is_sent().await;
        assert_eq!(place.count(), 1, "{name}");
        bench.send(ContactsCommand::Open(Opened::Person(one)));
        let page = bench
            .page(|page| page.parts[0].waits == Waits::Nothing)
            .await;
        assert_eq!(page.card.phones.len(), 1, "{name}");
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_sender_is_known_or_added() {
    let (first, second) = (google().await, dav().await);
    first.put_with(
        "lena",
        "Lena",
        "Fischer",
        "lena@example.com",
        "+49 30 5550177",
    );
    let mut bench = Bench::new(vec![first.clone(), second.clone()]).await;
    let account = bench.account(1);
    let card = |address: &str| ContactsCommand::Card {
        address: address.to_owned(),
        name: "Ortiz, Mateo".to_owned(),
        account: Some(account),
    };
    bench.send(ContactsCommand::Pane);
    bench
        .pane(|pane| pane.accounts.iter().all(|one| !one.is_loading))
        .await;
    let shown = |event| match event {
        ContactsEvent::Card(card) => Some(*card),
        _ => None,
    };
    bench.send(card("LENA@example.com"));
    let lena = bench.until(shown).await;
    assert_eq!(lena.name, "Lena Fischer");
    assert_eq!(lena.known.unwrap().phones.len(), 1);
    bench.send(card("mateo@example.com"));
    let mateo = bench.until(shown).await;
    assert!(mateo.known.is_none());
    assert_eq!(mateo.adds_to, Some(account));

    let add = |address: &str| Deed::Add {
        name: "Ortiz, Mateo".to_owned(),
        address: address.to_owned(),
        account: Some(account),
    };
    assert_eq!(bench.does_not(add("mateo")).await, NotDone::NoAddress);
    let (did, what) = bench.does(add("mateo@example.com")).await;
    let Did::Added {
        contact: Some(contact),
        name,
        account: there,
    } = what
    else {
        panic!("{what:?}");
    };
    assert_eq!((did, name.as_str(), there), (None, "Mateo Ortiz", account));
    let mateo = bench
        .until(|event| shown(event).filter(|card| card.known.is_some()))
        .await;
    assert_eq!(mateo.known.unwrap().contact, contact);
    assert_eq!(
        bench.does_not(add("mateo@example.com")).await,
        NotDone::Nothing
    );
    bench.is_sent().await;
    assert_eq!((first.count(), second.count()), (1, 1));

    // Copied to the other account, and taken back after it was sent.
    let (did, what) = bench.does(Deed::Copy { contact, to: None }).await;
    assert!(
        matches!(
            what,
            Did::Copied {
                contact: Some(_),
                ..
            }
        ),
        "{what:?}"
    );
    bench.is_sent().await;
    assert_eq!(first.count(), 2);
    assert_eq!(
        bench.does_not(Deed::Copy { contact, to: None }).await,
        NotDone::NotAllowed
    );
    assert!(bench.undoes(did).await);
    bench.is_sent().await;
    assert_eq!(first.count(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn what_was_changed_elsewhere_is_asked_about() {
    for theirs in [false, true] {
        for (name, place) in all().await {
            let id = place.put("lena", "Lena", "Fischer", "lena@example.com");
            let mut bench = Bench::new(vec![place.clone()]).await;
            bench.show(Listing::Everybody);
            bench.list(&["Lena Fischer"]).await;
            bench.pane(|pane| !pane.accounts[0].is_loading).await;
            let contact = bench.contact("Lena Fischer").await;
            bench.send(ContactsCommand::Edit { form: 1, contact });
            let form = bench.form(|form| form.state == FormState::Ready).await;
            // Somebody else is quicker, and the form was typed in what was there before.
            match &place {
                Where::Microsoft(fake) => {
                    let mut mailbox = fake.mailbox();
                    let change = json!({"displayName": "Lena Berger", "surname": "Berger"});
                    mailbox.contacts().change_elsewhere(&id, &change);
                }
                _ => {
                    place.put("lena", "Lena", "Berger", "lena@example.com");
                }
            }
            let mut card = form.card.clone();
            card.name.family = "Adler".to_owned();
            bench.send(ContactsCommand::Save {
                form: 1,
                version: form.version,
                place: None,
                card: Box::new(card),
                groups: Vec::new(),
            });
            let stopped = bench.ended().await;
            assert_eq!(
                (stopped.contact, stopped.what),
                (Some(contact), Wanted::Save),
                "{name}"
            );
            let Why::ChangedElsewhere {
                fields,
                now,
                wanted,
            } = &stopped.why
            else {
                panic!("{name}: {stopped:?}");
            };
            assert_eq!(fields[..], [ContactField::Name]);
            assert_eq!(now.as_ref().unwrap().name.family, "Berger");
            assert_eq!(wanted.as_ref().unwrap().name.family, "Adler");
            bench.send(ContactsCommand::Open(Opened::Person(contact)));
            let page = bench.page(|_| true).await;
            assert_eq!(page.stopped, std::slice::from_ref(&stopped));
            bench.send(ContactsCommand::Decide {
                change: stopped.change,
                theirs,
            });
            let expected = if theirs { "Lena Berger" } else { "Lena Adler" };
            let page = bench
                .page(|page| page.stopped.is_empty() && page.parts[0].waits == Waits::Nothing)
                .await;
            assert_eq!(page.name, expected, "{name}");
            bench.is_sent().await;
            assert_eq!(bench.row(expected).await.waits, Waits::Nothing);
            bench.stop().await;
        }
    }
}

#[tokio::test]
async fn a_form_that_is_open_follows_what_others_change() {
    for (name, place) in all().await {
        if matches!(place, Where::Microsoft(_)) {
            continue;
        }
        place.put("lena", "Lena", "Fischer", "lena@example.com");
        let mut bench = Bench::new(vec![place.clone()]).await;
        bench.show(Listing::Everybody);
        bench.list(&["Lena Fischer"]).await;
        bench.pane(|pane| !pane.accounts[0].is_loading).await;
        let contact = bench.contact("Lena Fischer").await;
        bench.send(ContactsCommand::Edit { form: 1, contact });
        let first = bench.form(|form| form.state == FormState::Ready).await;
        place.put_with(
            "lena",
            "Lena",
            "Fischer",
            "lena@example.com",
            "+49 30 5550177",
        );
        bench.send(ContactsCommand::Refresh);
        let second = bench.form(|form| form.version > first.version).await;
        assert_eq!(second.card.phones.len(), 1, "{name}");
        let mut typed = first.card.clone();
        typed.company = "Example Ltd".to_owned();
        let merged = merged(&first.card, &typed, &second.card);
        assert_eq!(merged.conflicts, []);
        bench.send(ContactsCommand::Save {
            form: 1,
            version: second.version,
            place: None,
            card: Box::new(merged.card),
            groups: Vec::new(),
        });
        bench.is_sent().await;
        let found =
            |page: &PersonPage| page.card.company == "Example Ltd" && page.card.phones.len() == 1;
        bench.send(ContactsCommand::Open(Opened::Person(contact)));
        bench.page(found).await;
        // It is deleted elsewhere while a form is open.
        bench.send(ContactsCommand::Edit { form: 2, contact });
        bench
            .form(|form| form.form == 2 && form.state == FormState::Ready)
            .await;
        match &place {
            Where::Dav(fake, _) => fake.remove("people", "lena.vcf"),
            Where::Google(fake) => fake.delete_person("people/clena"),
            _ => unreachable!(),
        }
        bench.send(ContactsCommand::Refresh);
        let gone = bench.form(|form| form.state == FormState::Gone).await;
        assert_eq!(
            gone.card.company, "Example Ltd",
            "what stood there can still be read"
        );
        bench.stop().await;
    }
}

/// A list brings somebody who is open in a form, and not all of them: the form stays as it is until they were read whole. If it went back to loading,
/// what is typed meanwhile would be lost.
#[tokio::test]
async fn a_form_that_is_open_is_not_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    let account = add_account(&store, 1, &Where::Locked).await;
    let at = Timestamp::from_unix_millis;
    let main = ContactPlaceRecord {
        id: "main".parse().unwrap(),
        name: "Contacts".to_owned(),
        is_main: true,
        rights: ContactRights {
            add: true,
            change: true,
            delete: true,
        },
    };
    store
        .put_contact_places(account, vec![main], 0, at(1))
        .await
        .unwrap();
    let place = store.contact_places().await.unwrap()[0].id;
    let lena = |company: &str, notes: &str, in_part: Vec<ContactField>| {
        ContactNews::Contact(Box::new(StoredContact {
            contact: ContactRecord {
                id: "lena".parse().unwrap(),
                uid: None,
                shown_name: "Lena Fischer".to_owned(),
                card: ContactCard {
                    name: PersonName {
                        given: "Lena".to_owned(),
                        family: "Fischer".to_owned(),
                        ..PersonName::default()
                    },
                    company: company.to_owned(),
                    notes: notes.to_owned(),
                    ..ContactCard::default()
                },
                groups: Vec::new(),
                is_favourite: false,
                in_part,
                more: Vec::new(),
                written_at: None,
            },
            kept: Kept::new(format!("{company}, {notes}")),
        }))
    };
    let page = |news| my_mail_store::ContactPage {
        news: vec![news],
        cursor: "next".to_owned(),
        is_full: false,
        begins: false,
        unnamed: 0,
        has_more: false,
        stuck: Vec::new(),
    };
    let list = page(lena("", "a long note", Vec::new()));
    assert!(store.apply_contact_page(place, list, at(2)).await.unwrap());
    let accounts = Accounts::read(&store, &[account]).await.unwrap();
    let found = store.find_contacts("Lena".to_owned(), 10).await.unwrap();
    let contact = found[0].contact;
    let mut form = OpenForm::new(1, About::There(contact));
    let first = form.read(&store, &accounts).await.unwrap();
    assert_eq!((first.state, first.version), (FormState::Ready, 0));

    let list = page(lena("Example Ltd", "a long", vec![ContactField::Notes]));
    assert!(store.apply_contact_page(place, list, at(3)).await.unwrap());
    let parts = store.open_person(contact).await.unwrap();
    assert!(parts[0].has_to_be_read);
    let meanwhile = form.read(&store, &accounts).await.unwrap();
    assert!(meanwhile == first, "{meanwhile:?}");
    // One that is opened only now has nothing to show yet.
    let mut later = OpenForm::new(2, About::There(contact));
    let waits = later.read(&store, &accounts).await.unwrap();
    assert_eq!(waits.state, FormState::Loading);

    let whole = lena("Example Ltd", "a long note, and more", Vec::new());
    store.put_read_contact(contact, whole, at(4)).await.unwrap();
    for (form, version) in [(&mut form, 1), (&mut later, 1)] {
        let now = form.read(&store, &accounts).await.unwrap();
        assert_eq!((now.state, now.version), (FormState::Ready, version));
        assert_eq!(now.card.company, "Example Ltd");
        assert_eq!(now.card.notes, "a long note, and more");
    }

    // Whoever is gone is said to be, whatever the form showed.
    let gone = page(ContactNews::Removed("lena".parse().unwrap()));
    assert!(store.apply_contact_page(place, gone, at(5)).await.unwrap());
    let after = form.read(&store, &accounts).await.unwrap();
    assert_eq!(after.state, FormState::Gone);
}

#[tokio::test]
async fn a_refused_change_is_told_tried_again_and_given_up() {
    let place = dav().await;
    let Where::Dav(fake, _) = &place else {
        unreachable!();
    };
    let mut bench = Bench::new(vec![place.clone()]).await;
    bench.show(Listing::Everybody);
    bench.pane(|pane| !pane.accounts[0].is_loading).await;
    let add = |name: &str| Deed::Add {
        name: name.to_owned(),
        address: format!("{}@example.com", name.to_lowercase()),
        account: None,
    };
    fake.fail("PUT", "people", DavFault::status(403), 100);
    bench.does(add("Mateo")).await;
    // Time goes on, so that it is tried often enough.
    let clock = bench.clock.clone();
    let time = tokio::spawn(async move {
        loop {
            clock.pass(MINUTE, false);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let stopped = bench.ended().await;
    time.abort();
    assert_eq!(
        (stopped.what, stopped.name.as_str()),
        (Wanted::Add, "Mateo")
    );
    assert!(matches!(stopped.why, Why::Failed { .. }), "{stopped:?}");
    assert!(!stopped.is_question());
    // Given up, nothing is left of it.
    let change = stopped.change;
    bench.send(ContactsCommand::LetGo { change });
    bench.is_sent().await;
    assert_eq!(place.count(), 0);
    let again = ContactsCommand::Again { change };
    bench.settle().await;
    bench.send(again);
    let why = bench
        .until(|event| match event {
            ContactsEvent::NotDone(why) => Some(why),
            _ => None,
        })
        .await;
    assert_eq!(why, NotDone::Gone);
    bench.stop().await;
}

#[tokio::test]
async fn nothing_is_asked_before_the_permission_is_there() {
    for place in [google().await, microsoft().await] {
        place.put("lena", "Lena", "Fischer", "lena@example.com");
        let mut bench = Bench::new(vec![place.clone()]).await;
        let account = bench.account(0);
        bench
            .store
            .set_permissions(account, Permissions::default())
            .await
            .unwrap();
        bench
            .mailboxes
            .send_modify(|all| all[0].1 = Tokens::at(place.clone()));
        bench.send(ContactsCommand::Pane);
        bench
            .pane(|pane| pane.accounts[0].access == Access::Needed)
            .await;
        bench.send(ContactsCommand::AskLater {
            account,
            later: true,
        });
        bench.pane(|pane| pane.accounts[0].is_asked_later).await;
        bench.settle().await;
        let before = place.asked();
        bench.send(ContactsCommand::Refresh);
        bench.settle().await;
        assert_eq!(place.asked(), before, "nothing was sent");
        // The user allowed it in the browser, and comes back.
        bench
            .store
            .set_permissions(account, place.granted())
            .await
            .unwrap();
        bench.inputs.send(Input::Looked).unwrap();
        bench
            .pane(|pane| pane.accounts[0].access == Access::Here && pane.all == 1)
            .await;

        bench.send(ContactsCommand::SetShown {
            account,
            shown: false,
        });
        let pane = bench.pane(|pane| !pane.accounts[0].is_shown).await;
        assert_eq!(pane.all, 0);
        bench.send(ContactsCommand::SetShown {
            account,
            shown: true,
        });
        bench
            .pane(|pane| pane.accounts[0].is_shown && pane.all == 1)
            .await;
        bench.stop().await;
    }
}

#[tokio::test]
async fn the_directory_is_asked_only_when_the_user_presses_for_it() {
    let place = microsoft().await;
    let Where::Microsoft(fake) = &place else {
        unreachable!();
    };
    fake.mailbox().directory().push(json!({
        "id": "p1", "displayName": "Priya Shah", "givenName": "Priya", "surname": "Shah",
        "mail": "priya@example.com", "jobTitle": "Lawyer",
    }));
    let mut bench = Bench::new(vec![place.clone(), dav().await]).await;
    let account = bench.account(0);
    bench.show(Listing::Everybody);
    let pane = bench.pane(|pane| !pane.accounts[0].is_loading).await;
    let expected = Directory::Here {
        name: "example.com".to_owned(),
        needs_permission: true,
    };
    assert_eq!(
        (&pane.accounts[0].directory, &pane.accounts[1].directory),
        (&expected, &Directory::None)
    );
    let ask = |request, account, words: &str| ContactsCommand::AskDirectory {
        request,
        account,
        words: words.to_owned(),
    };
    let answer = |event| match event {
        ContactsEvent::Directory { request, found, .. } => Some((request, found)),
        _ => None,
    };
    bench.show(Listing::Found("pri".to_owned()));
    bench.send(ask(1, account, "pri"));
    assert_eq!(bench.until(answer).await, (1, Found::NotAllowed));
    bench.send(ask(2, bench.account(1), "pri"));
    assert_eq!(bench.until(answer).await, (2, Found::Closed));
    let both = format!("{CONTACTS_PERMISSION} {DIRECTORY_PERMISSION}");
    bench
        .store
        .set_permissions(account, Permissions::new(&both))
        .await
        .unwrap();
    bench.inputs.send(Input::Looked).unwrap();
    bench
        .pane(|pane| pane.accounts[0].directory != expected)
        .await;
    bench.settle().await;
    bench.send(ask(3, account, "pri"));
    let (request, found) = bench.until(answer).await;
    let Found::People { people, is_cut } = &found else {
        panic!("{found:?}");
    };
    assert_eq!((request, people.len(), *is_cut), (3, 1, false));
    assert_eq!(people[0].name, "Priya Shah");
    // Nothing of it is kept.
    assert_eq!(bench.store.contact_counts().await.unwrap().all, 0);
    // With the form it becomes a contact.
    bench.send(ContactsCommand::New {
        form: 1,
        card: Box::new(people[0].card.clone()),
        account: Some(account),
    });
    let form = bench.form(|_| true).await;
    assert_eq!(form.places[0].place.account, account);
    assert_eq!(form.card.emails[0].value.address, "priya@example.com");
    bench.stop().await;
}

/// Two who ask at the same time both hear; the same one is sure to hear of what it asked last.
#[tokio::test]
async fn searches_of_a_directory_go_on_beside_each_other() {
    let place = google().await;
    let Where::Google(fake) = &place else {
        unreachable!();
    };
    let mut bench = Bench::new(vec![place.clone()]).await;
    let account = bench.account(0);
    bench.show(Listing::Everybody);
    bench.pane(|pane| !pane.accounts[0].is_loading).await;
    let both = format!("{CONTACTS} {DIRECTORY}");
    let permitted = bench
        .store
        .set_permissions(account, Permissions::new(&both));
    permitted.await.unwrap();
    bench.inputs.send(Input::Looked).unwrap();
    bench.settle().await;
    fake.fail(
        "searchDirectoryPeople",
        100,
        GoogleFault::status(503, "backendError"),
    );
    // The first is asked over by the third, of the same asker; the second is somebody else's.
    let (one, other) = (300 << 32, 301 << 32);
    for request in [one + 1, other + 1, one + 2] {
        bench.send(ContactsCommand::AskDirectory {
            request,
            account,
            words: "lena".to_owned(),
        });
    }
    // What was asked over may just have been answered; it is the others that may not be missing.
    let mut missing = vec![one + 2, other + 1];
    while !missing.is_empty() {
        let request = bench.until(|event| match event {
            ContactsEvent::Directory { request, .. } => Some(request),
            _ => None,
        });
        let request = request.await;
        missing.retain(|one| *one != request);
    }
    bench.stop().await;
}

#[tokio::test]
async fn googles_directory_and_one_that_does_not_answer() {
    let place = google().await;
    let Where::Google(fake) = &place else {
        unreachable!();
    };
    let mut bench = Bench::new(vec![place.clone()]).await;
    let account = bench.account(0);
    bench.show(Listing::Everybody);
    bench.pane(|pane| !pane.accounts[0].is_loading).await;
    let is_offered = |pane: &Pane| {
        matches!(
            pane.accounts[0].directory,
            Directory::Here {
                needs_permission: false,
                ..
            }
        )
    };
    let both = format!("{CONTACTS} {DIRECTORY}");
    bench
        .store
        .set_permissions(account, Permissions::new(&both))
        .await
        .unwrap();
    bench.inputs.send(Input::Looked).unwrap();
    bench.pane(is_offered).await;
    bench.settle().await;
    fake.fail(
        "searchDirectoryPeople",
        100,
        GoogleFault::status(503, "backendError"),
    );
    bench.send(ContactsCommand::AskDirectory {
        request: 7,
        account,
        words: "lena".to_owned(),
    });
    let found = bench
        .until(|event| match event {
            ContactsEvent::Directory {
                request: 7, found, ..
            } => Some(found),
            _ => None,
        })
        .await;
    assert_eq!(found, Found::Trouble(Trouble::NoAnswer));
    bench.stop().await;
}

#[tokio::test]
async fn a_locked_keyring_is_said_and_whoever_leaves_is_gone() {
    let place = dav().await;
    place.put("lena", "Lena", "Fischer", "lena@example.com");
    let mut bench = Bench::new(vec![place.clone(), Where::Locked]).await;
    bench.show(Listing::Everybody);
    let pane = bench
        .pane(|pane| pane.accounts[1].trouble.is_some() && pane.all == 1)
        .await;
    assert_eq!(pane.accounts[1].trouble, Some(Trouble::KeyringLocked));
    bench.mailboxes.send_modify(|all| all.truncate(1));
    bench.pane(|pane| pane.accounts.len() == 1).await;
    // An address book that can only be read.
    let Where::Dav(fake, _) = &place else {
        unreachable!();
    };
    fake.set_privileges("people", &["read"]);
    bench.send(ContactsCommand::Refresh);
    bench
        .pane(|pane| !pane.accounts[0].places[0].rights.change)
        .await;
    let contact = bench.contact("Lena Fischer").await;
    assert_eq!(
        bench.does_not(Deed::Delete(vec![contact])).await,
        NotDone::NotAllowed
    );
    bench.send(ContactsCommand::Edit { form: 1, contact });
    bench.form(|form| form.state == FormState::Gone).await;
    bench.stop().await;
}

#[tokio::test]
async fn mail_to_a_group_reaches_an_address_once_however_it_is_written() {
    let place = google().await;
    place.put("lena", "Lena", "Fischer", "lena@m\u{fc}nchen.example");
    place.put("both", "Mia", "Keller", "Lena@xn--mnchen-3ya.example");
    place.put("sam", "Sam", "Weber", "lena@munchen.example");
    let names = ["Lena Fischer", "Mia Keller", "Sam Weber"];
    let mut bench = Bench::new(vec![place]).await;
    bench.show(Listing::Everybody);
    bench.list(&names).await;
    bench.pane(|pane| !pane.accounts[0].is_loading).await;
    let mut contacts = Vec::new();
    for name in names {
        contacts.push(bench.contact(name).await);
    }
    let make = Deed::MakeGroup {
        account: bench.account(0),
        name: "Family".to_owned(),
        contacts,
    };
    let (_, what) = bench.does(make).await;
    let Did::MadeGroup {
        group: Some(group), ..
    } = what
    else {
        panic!("{what:?}");
    };
    let people = super::people_of(&bench.store, group).await.unwrap();
    let addresses: Vec<_> = people.unwrap().into_iter().map(|one| one.address).collect();
    assert_eq!(
        addresses,
        ["lena@m\u{fc}nchen.example", "lena@munchen.example"]
    );
    bench.stop().await;
}

#[tokio::test]
async fn whom_to_write_to_comes_out_of_the_contacts() {
    let place = google().await;
    place.put("lena", "Lena", "Fischer", "lena@example.com");
    place.put("sam", "Sam", "Weber", "");
    let mut bench = Bench::new(vec![place]).await;
    bench.show(Listing::Everybody);
    bench.list(&["Lena Fischer", "Sam Weber"]).await;
    bench.pane(|pane| !pane.accounts[0].is_loading).await;
    let (lena, sam) = (
        bench.contact("Lena Fischer").await,
        bench.contact("Sam Weber").await,
    );
    let account = bench.account(0);
    let make = Deed::MakeGroup {
        account,
        name: "Legal".to_owned(),
        contacts: vec![lena, sam],
    };
    let (_, what) = bench.does(make).await;
    let Did::MadeGroup {
        group: Some(group), ..
    } = what
    else {
        panic!("{what:?}");
    };
    let suggest = async |text: &str| {
        let order = [account];
        super::suggest(&bench.store, text, Arc::default(), &order, 10)
            .await
            .unwrap()
    };
    let found = suggest("le").await;
    assert_eq!(found.contacts.len(), 2, "{found:?}");
    assert_eq!(found.directories.len(), 1);
    assert_eq!(suggest(" ").await, Suggested::default());
    let people = super::people_of(&bench.store, group)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(people.len(), 1);
    assert_eq!(
        (people[0].contact, people[0].address.as_str()),
        (Some(lena), "lena@example.com")
    );
    bench.does(Deed::DeleteGroup(group)).await;
    assert!(
        super::people_of(&bench.store, group)
            .await
            .unwrap()
            .is_none()
    );
    bench.stop().await;
}

#[test]
fn without_mail_nothing_is_there_and_every_question_has_an_answer() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let events = EventSink::new(tx);
    let account = AccountId::random();
    for (command, kind) in [
        (ContactsCommand::Pane, "ContactsPane"),
        (ContactsCommand::Twins, "ContactTwins"),
        (ContactsCommand::Undo { did: 1 }, "ContactsUndone"),
        (
            ContactsCommand::Do(Deed::Delete(Vec::new())),
            "ContactsNotDone",
        ),
        (
            ContactsCommand::Open(Opened::Unsaved(String::new())),
            "ContactPage",
        ),
        (
            ContactsCommand::AskDirectory {
                request: 1,
                account,
                words: String::new(),
            },
            "ContactsDirectory",
        ),
    ] {
        answer_without_mail(&command, &events);
        let Ok(Event::Contacts(event)) = rx.try_recv() else {
            panic!("{command:?}");
        };
        assert_eq!(event.kind(), kind);
        assert!(rx.try_recv().is_err());
    }
    answer_without_mail(&ContactsCommand::Hide, &events);
    assert!(rx.try_recv().is_err());
}

/// An answer to the sign-in from before comes after the new one: it says nothing about that.
#[tokio::test]
async fn a_late_refusal_counts_for_the_sign_in_it_was_asked_with() {
    let place = microsoft().await;
    place.put("lena", "Lena", "Fischer", "lena@example.com");
    // However slow the machine is: the answer to a change is waited for when an engine ends.
    let mut config = config();
    config.stop_within = PATIENCE;
    let mut bench = Bench::with(vec![place.clone()], config).await;
    bench.show(Listing::Everybody);
    bench.list(&["Lena Fischer"]).await;
    bench.pane(|pane| !pane.accounts[0].is_loading).await;
    bench.settle().await;
    let before = place.asked();
    let Where::Microsoft(fake) = &place else {
        unreachable!()
    };
    let claims = r#"Bearer error="insufficient_claims", claims="eyJhIjoxfQ==""#;
    let refusal = wiremock::ResponseTemplate::new(401)
        .insert_header("WWW-Authenticate", claims)
        .set_body_json(json!({"error": {"code": "InvalidAuthenticationToken", "message": "x"}}))
        .set_delay(Duration::from_millis(300));
    fake.mailbox().fail("ontact", 100, refusal);
    let old = bench.mailboxes.borrow()[0].1.clone();
    let add = Deed::Add {
        name: "Mia Keller".to_owned(),
        address: "mia@example.com".to_owned(),
        account: None,
    };
    bench.does(add).await;
    let asked = async {
        while place.asked() == before {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::time::timeout(PATIENCE, asked).await.unwrap();
    assert_eq!(*old.0.refused.lock().unwrap(), 0);
    let new = Tokens::at(Where::Locked);
    let account = bench.account(0);
    bench.mailboxes.send_replace(vec![(account, new.clone())]);
    let of_the_new = |pane: &Pane| pane.accounts[0].trouble == Some(Trouble::KeyringLocked);
    bench.pane(of_the_new).await;
    bench.stop().await;
    assert!(*old.0.refused.lock().unwrap() > 0, "the refusal never came");
    assert_eq!(*new.0.refused.lock().unwrap(), 0);
}

/// Neither the contacts nor the directory answer, at Microsoft over the client that the mail has too: the mail goes on, and nobody waits
/// for them at the end.
#[tokio::test]
async fn mail_goes_on_while_the_contacts_hang() {
    use crate::mail::{MailCommand, MailConfig, MailEvent, News};
    use my_mail_sync::Activity;

    let place = microsoft().await;
    place.put("lena", "Lena", "Fischer", "lena@example.com");
    let Where::Microsoft(fake) = &place else {
        unreachable!()
    };
    let never = || wiremock::ResponseTemplate::new(200).set_delay(Duration::from_hours(1));
    fake.mailbox().fail("ontact", u32::MAX, never());
    fake.mailbox().fail("/users", u32::MAX, never());
    let mut bench = Bench::new(vec![place.clone()]).await;
    bench.show(Listing::Everybody);
    let account = bench.account(0);
    for request in 1..=6 {
        bench.send(ContactsCommand::AskDirectory {
            request,
            account,
            words: format!("lena {request}"),
        });
    }
    let hangs = async {
        while place.asked() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, hangs).await.unwrap();

    let (tx, rx) = mpsc::unbounded_channel();
    let mail = crate::mail::open(
        MailConfig::default().with_graph(fake.config()),
        bench.clients.clone(),
        News::default(),
        bench.store.clone(),
        bench.mailboxes.subscribe(),
        bench.network.subscribe(),
        EventSink::new(tx),
    );
    let mut events = Events::new(rx);
    let hub = tokio::spawn(mail.run);
    let up_to_date = async |events: &mut Events| loop {
        if let Some(Event::Mail(MailEvent::Sync(sync))) = events.recv().await
            && sync.status.activity == Activity::UpToDate
        {
            return;
        }
    };
    let began = std::time::Instant::now();
    let done = tokio::time::timeout(PATIENCE, up_to_date(&mut events)).await;
    done.expect("the mail waits for the contacts");
    fake.mailbox().add_message("new", MAIN_FOLDER, 9);
    let asked = fake.mailbox().asked("messages");
    mail.inputs
        .send(crate::mail::Input::Command(MailCommand::Refresh))
        .unwrap();
    let done = tokio::time::timeout(PATIENCE, async {
        while fake.mailbox().asked("messages") == asked {
            up_to_date(&mut events).await;
        }
    });
    done.await.expect("new mail waits for the contacts");
    let lena = bench.store.find_contacts("lena".to_owned(), 1).await;
    assert_eq!(lena.unwrap(), [], "the contacts did not hang");
    drop(mail.inputs);
    tokio::time::timeout(PATIENCE, hub).await.unwrap().unwrap();
    bench.stop().await;
    assert!(
        began.elapsed() < PATIENCE,
        "somebody waited for the contacts"
    );
}
