//! The same contacts at each of the three: a fake server with a client before it, what others do there, what goes wrong on
//! the way, and a store that does with the news what the real one does.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use my_mail_dav::Kind;
use my_mail_dav::fake::{FakeDav, Fault as DavFault, Manner};
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_google::ContactsClient;
use my_mail_google::fake::{FakeGoogle, FakeTokens as GoogleTokens, Fault as GoogleFault};
use my_mail_graph::GraphClient;
use my_mail_model::{
    AccountKind, ContactCall, ContactCard, ContactNews, ContactOutcome, ContactRecord,
    ContactSaved, ContactWish, ContactWork, GroupKey, GroupMember, GroupRecord, Kept, Member,
    RemoteId, StoredContact, Timestamp,
};
use my_mail_provider::contacts::{Attempt, ContactError, ContactRound, Contacts, Cursor};
use serde_json::{Value, json};

use crate::graph::{FakeGraph, FakeTokens as GraphTokens, MAIN_FOLDER, Trouble};

pub(crate) type Client = Contacts<Arc<GraphTokens>, GoogleTokens>;

const BOOK: &str = "https://dav.example.org/addressbooks/ann@example.org/people/";
const SCOPE: &str = "https://www.googleapis.com/auth/contacts";

pub(crate) enum Fake {
    Microsoft(FakeGraph),
    Google(FakeGoogle),
    Dav(FakeDav),
}

/// What happens to the next call that writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mishap {
    /// It is done, and nobody hears of it.
    LostAnswer,
    /// It fails before anything is done.
    Refused,
    /// The server says that nobody may do this.
    #[allow(dead_code, reason = "the engine's tests in crates/sync use it")]
    Denied,
}

/// What somebody else changes about Lena.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Elsewhere {
    Job,
    Mobile,
}

pub(crate) const NEW_JOB: &str = "Head of design";
pub(crate) const NEW_MOBILE: &str = "+49 170 555 0199";

pub(crate) struct World {
    pub(crate) name: &'static str,
    pub(crate) fake: Fake,
    pub(crate) client: Client,
    pub(crate) place: RemoteId,
    pub(crate) shelf: Shelf,
    pub(crate) cursor: Option<Cursor>,
}

/// What is stored of one address book.
#[derive(Default)]
pub(crate) struct Shelf {
    pub(crate) contacts: BTreeMap<String, StoredContact>,
    pub(crate) groups: BTreeMap<String, GroupRecord>,
    named: BTreeSet<String>,
    is_doubtful: bool,
}

impl Shelf {
    pub(crate) fn apply(&mut self, news: &[ContactNews]) {
        for one in news {
            match one {
                ContactNews::Contact(stored) => {
                    let id = stored.contact.id.as_str().to_owned();
                    self.named.insert(id.clone());
                    self.groups.remove(&id);
                    self.contacts.insert(id, (**stored).clone());
                }
                ContactNews::Group(group) => {
                    let id = group.id.as_str().to_owned();
                    self.named.insert(id.clone());
                    self.contacts.remove(&id);
                    self.groups.insert(id, (**group).clone());
                }
                ContactNews::AllGroups(groups) => {
                    let all = groups
                        .iter()
                        .map(|one| (one.id.as_str().to_owned(), one.clone()));
                    self.groups = all.collect();
                    self.named.extend(self.groups.keys().cloned());
                }
                ContactNews::Removed(id) => {
                    self.contacts.remove(id.as_str());
                    self.groups.remove(id.as_str());
                    let gone = GroupKey::Item(id.clone());
                    for stored in self.contacts.values_mut() {
                        stored.contact.groups.retain(|group| *group != gone);
                    }
                }
                ContactNews::Renamed { from, to } => {
                    if let Some(stored) = self.contacts.remove(from.as_str()) {
                        self.contacts.insert(to.as_str().to_owned(), stored);
                    }
                }
                ContactNews::Unreadable(id) => {
                    self.named.insert(id.as_str().to_owned());
                }
                ContactNews::Members {
                    group,
                    joined,
                    left,
                } => {
                    for id in left.iter().chain(joined) {
                        if let Some(stored) = self.contacts.get_mut(id.as_str()) {
                            stored.contact.groups.retain(|one| one != group);
                        }
                    }
                    for id in joined {
                        let stored = self.contacts.get_mut(id.as_str()).unwrap();
                        stored.contact.groups.push(group.clone());
                    }
                }
                ContactNews::Favourite { id, is_favourite } => {
                    let stored = self.contacts.get_mut(id.as_str()).unwrap();
                    stored.contact.is_favourite = *is_favourite;
                }
            }
        }
    }

    fn take(&mut self, round: &ContactRound, is_first: bool) {
        assert_eq!(round.begins, round.is_full && is_first);
        if round.begins {
            self.named.clear();
            self.is_doubtful = false;
        }
        self.apply(&round.news);
        self.is_doubtful |= round.unnamed > 0;
        if round.is_full && !round.has_more && !self.is_doubtful {
            self.contacts.retain(|id, _| self.named.contains(id));
            self.groups.retain(|id, _| self.named.contains(id));
        }
    }

    /// The only contact shown as `name`.
    pub(crate) fn contact(&self, name: &str) -> &StoredContact {
        let all = self.contacts.values();
        let mut found = all.filter(|stored| stored.contact.shown_name == name);
        let one = found.next().unwrap_or_else(|| panic!("no {name}"));
        assert!(found.next().is_none(), "{name} is there twice");
        one
    }

    pub(crate) fn record(&self, name: &str) -> &ContactRecord {
        &self.contact(name).contact
    }

    /// Who is in the group called `name`, whichever side says so, and nothing when there is no such group.
    pub(crate) fn members(&self, name: &str) -> Option<Vec<String>> {
        let group = self.groups.values().find(|group| group.name == name);
        let is_in = |stored: &StoredContact| {
            let contact = &stored.contact;
            contact.groups.iter().any(|key| match key {
                GroupKey::Name(one) => one == name,
                GroupKey::Item(id) => group.is_some_and(|group| group.id == *id),
            }) || contact.uid.as_ref().is_some_and(|uid| {
                let members = group.and_then(|group| group.members.as_ref());
                members.is_some_and(|all| all.contains(&GroupMember::Contact(uid.clone())))
            })
        };
        let all = self.contacts.values().filter(|stored| is_in(stored));
        let mut names: Vec<_> = all
            .map(|stored| stored.contact.shown_name.clone())
            .collect();
        names.sort_unstable();
        (group.is_some() || !names.is_empty()).then_some(names)
    }

    pub(crate) fn key(&self, name: &str) -> GroupKey {
        let group = self.groups.values().find(|group| group.name == name);
        group.map_or(GroupKey::Name(name.to_owned()), |group| {
            GroupKey::Item(group.id.clone())
        })
    }
}

pub(crate) fn done(outcome: ContactOutcome) -> ContactSaved {
    match outcome {
        ContactOutcome::Done(saved) => saved,
        other => panic!("{other:?}"),
    }
}

impl World {
    /// What a deletion has to come to when the contact is not there. Google gives contacts other ids and says so only in its list: there it is
    /// never taken for done.
    pub(crate) fn is_deleted_already(&self, outcome: ContactOutcome, id: &RemoteId) {
        if matches!(self.fake, Fake::Google(_)) {
            assert_eq!(outcome, ContactOutcome::Gone, "{}", self.name);
        } else {
            let news = done(outcome).news;
            assert_eq!(news, [ContactNews::Removed(id.clone())], "{}", self.name);
        }
    }
}

pub(crate) fn at(minutes: i64) -> Timestamp {
    Timestamp::from_unix_millis(1_797_000_000_000 + minutes * 60_000)
}

impl World {
    /// All four: the last two are a server that says what changed and one that has to be listed each time.
    pub(crate) async fn all() -> Vec<Self> {
        vec![
            Self::microsoft().await,
            Self::google().await,
            Self::dav("a server with a record of changes", Manner::default()).await,
            Self::dav(
                "a plain server",
                Manner {
                    syncs: false,
                    has_ctag: false,
                    ..Manner::default()
                },
            )
            .await,
        ]
    }

    fn new(name: &'static str, fake: Fake, client: Client, place: &str) -> Self {
        Self {
            name,
            fake,
            client,
            place: place.parse().unwrap(),
            shelf: Shelf::default(),
            cursor: None,
        }
    }

    pub(crate) async fn microsoft() -> Self {
        let fake = FakeGraph::start().await;
        fake.mailbox().contacts();
        let client = GraphClient::new(fake.config(), Arc::new(GraphTokens::default())).unwrap();
        let client = Contacts::microsoft(client, AccountKind::WorkOrSchool);
        Self::new("Microsoft", Fake::Microsoft(fake), client, "main")
    }

    pub(crate) async fn google() -> Self {
        let fake = FakeGoogle::start().await;
        let client = ContactsClient::new(fake.contacts_config(), fake.tokens()).unwrap();
        let client = Contacts::google(client, &GrantedScopes::new(SCOPE), true).unwrap();
        Self::new("Google", Fake::Google(fake), client, "contacts")
    }

    pub(crate) async fn dav(name: &'static str, manner: Manner) -> Self {
        let fake = FakeDav::start(manner).await;
        fake.add_collection(Kind::Contacts, "people", "People");
        let client = Contacts::dav(fake.client(Kind::Contacts).await);
        Self::new(name, Fake::Dav(fake), client, BOOK)
    }

    pub(crate) const fn is_dav(&self) -> bool {
        matches!(self.fake, Fake::Dav(_))
    }

    // ----- What others do -----

    /// Lena Fischer, with something my-mail does not show.
    pub(crate) fn put_lena(&self) -> RemoteId {
        self.put(
            "lena",
            &json!({
                "displayName": "Lena Fischer", "givenName": "Lena", "surname": "Fischer",
                "companyName": "Example Ltd", "jobTitle": "Designer",
                "emailAddresses": [{"name": "Lena", "address": "lena@example.com"}],
                "mobilePhone": "+49 170 555 0142", "personalNotes": "Prefers mornings", "spouseName": "Tom",
            }),
            &json!({
                "names": [{"givenName": "Lena", "familyName": "Fischer"}],
                "organizations": [{"name": "Example Ltd", "title": "Designer"}],
                "emailAddresses": [{"value": "lena@example.com"}],
                "phoneNumbers": [{"value": "+49 170 555 0142", "type": "mobile"}],
                "biographies": [{"value": "Prefers mornings", "contentType": "TEXT_PLAIN"}],
                "relations": [{"person": "Tom", "type": "spouse"}],
            }),
            "N:Fischer;Lena;;;\r\nFN:Lena Fischer\r\nORG:Example Ltd\r\nTITLE:Designer\r\nEMAIL:lena@example.com\r\n\
             TEL;TYPE=CELL:+49 170 555 0142\r\nNOTE:Prefers mornings\r\nX-SPOUSE:Tom\r\n",
        )
    }

    pub(crate) fn put_sam(&self) -> RemoteId {
        self.put(
            "sam",
            &json!({"displayName": "Sam Weber", "givenName": "Sam", "surname": "Weber"}),
            &json!({"names": [{"givenName": "Sam", "familyName": "Weber"}]}),
            "N:Weber;Sam;;;\r\nFN:Sam Weber\r\n",
        )
    }

    pub(crate) fn put(&self, name: &str, graph: &Value, google: &Value, lines: &str) -> RemoteId {
        let id = match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().contacts().put(MAIN_FOLDER, graph),
            Fake::Google(fake) => {
                let id = format!("people/c{name}");
                fake.put_person(&id, google);
                id
            }
            Fake::Dav(fake) => {
                let file = format!("{name}.vcf");
                let text =
                    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{name}-uid\r\n{lines}END:VCARD\r\n");
                fake.put("people", &file, text);
                format!("{BOOK}{file}")
            }
        };
        id.parse().unwrap()
    }

    pub(crate) fn change_elsewhere(&self, id: &RemoteId, what: Elsewhere) {
        match (&self.fake, what) {
            (Fake::Microsoft(fake), _) => {
                let change = match what {
                    Elsewhere::Job => json!({"jobTitle": NEW_JOB}),
                    Elsewhere::Mobile => json!({"mobilePhone": NEW_MOBILE}),
                };
                let mut mailbox = fake.mailbox();
                mailbox.contacts().change_elsewhere(id.as_str(), &change);
            }
            (Fake::Google(fake), Elsewhere::Job) => {
                let work = json!({"organizations": [{"name": "Example Ltd", "title": NEW_JOB}]});
                fake.put_person(id.as_str(), &work);
            }
            (Fake::Google(fake), Elsewhere::Mobile) => {
                let phone = json!({"phoneNumbers": [{"value": NEW_MOBILE, "type": "mobile"}]});
                fake.put_person(id.as_str(), &phone);
            }
            (Fake::Dav(fake), _) => {
                let file = id.as_str().rsplit('/').next().unwrap();
                let text = fake.text("people", file).unwrap();
                let text = match what {
                    Elsewhere::Job => text.replace("Designer", NEW_JOB),
                    Elsewhere::Mobile => text.replace("+49 170 555 0142", NEW_MOBILE),
                };
                fake.put("people", file, text);
            }
        }
    }

    pub(crate) fn delete_elsewhere(&self, id: &RemoteId) {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().contacts().remove(id.as_str()),
            Fake::Google(fake) => fake.delete_person(id.as_str()),
            Fake::Dav(fake) => {
                fake.remove("people", id.as_str().rsplit('/').next().unwrap());
            }
        }
    }

    // ----- What is there -----

    /// Contacts, and groups where they are cards.
    pub(crate) fn count(&self) -> usize {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().contacts().count(),
            Fake::Google(fake) => fake.count_people(),
            Fake::Dav(fake) => fake.names("people").len(),
        }
    }

    /// Whom the server says Lena is married to, which my-mail does not show.
    pub(crate) fn spouse(&self, id: &RemoteId) -> bool {
        let text = match &self.fake {
            Fake::Microsoft(fake) => fake
                .mailbox()
                .contacts()
                .property(id.as_str(), "spouseName")
                .to_string(),
            Fake::Google(fake) => fake.person(id.as_str()).unwrap()["relations"].to_string(),
            Fake::Dav(fake) => {
                let file = id.as_str().rsplit('/').next().unwrap();
                fake.text("people", file).unwrap()
            }
        };
        text.contains("Tom")
    }

    /// How many requests changed something, or tried to.
    pub(crate) fn writes(&self) -> usize {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().wrote("/"),
            Fake::Google(fake) => {
                let asked = fake.asked().into_iter();
                asked.filter(|asked| !asked.line.starts_with("GET")).count()
            }
            Fake::Dav(fake) => ["PUT", "DELETE", "MOVE"]
                .iter()
                .map(|method| fake.count(method))
                .sum(),
        }
    }

    // ----- What goes wrong -----

    pub(crate) fn next_write(&self, mishap: Mishap) {
        match &self.fake {
            Fake::Microsoft(fake) => {
                let trouble = match mishap {
                    Mishap::LostAnswer => Trouble::DoneButFailed,
                    Mishap::Refused => Trouble::Refused(500, "ErrorInternalServerError"),
                    Mishap::Denied => Trouble::Refused(403, "ErrorAccessDenied"),
                };
                fake.mailbox().write_fails("/contacts", 1, trouble);
            }
            Fake::Google(fake) => {
                let fault = || match mishap {
                    Mishap::LostAnswer => GoogleFault::LostAnswer,
                    Mishap::Refused => GoogleFault::LostRequest,
                    Mishap::Denied => GoogleFault::status(403, "forbidden"),
                };
                for what in ["POST", "PATCH", "DELETE", "PUT"] {
                    fake.fail(what, 1, fault());
                }
            }
            Fake::Dav(fake) => {
                for method in ["PUT", "DELETE"] {
                    let fault = match mishap {
                        Mishap::LostAnswer => DavFault::LostAnswer,
                        Mishap::Refused => DavFault::LostRequest,
                        Mishap::Denied => DavFault::status(403),
                    };
                    fake.fail(method, "people", fault, 1);
                }
            }
        }
    }

    pub(crate) fn expire_cursors(&self) {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().contacts().expire(),
            Fake::Google(fake) => fake.expire_cursors(),
            Fake::Dav(fake) => fake.forget_marks("people"),
        }
    }

    // ----- What the user does -----

    /// Reads what is new and stores it, the cursor as text.
    pub(crate) async fn read(&mut self) -> Vec<ContactRound> {
        let mut rounds = Vec::new();
        loop {
            let cursor = self.cursor.take();
            let round = self.client.round(&self.place, cursor.as_ref()).await;
            let round = round.unwrap_or_else(|error| panic!("{}: {error}", self.name));
            self.shelf.take(&round, rounds.is_empty());
            self.cursor = Some(Cursor::from_stored(round.cursor.as_str().to_owned()));
            let has_more = round.has_more;
            rounds.push(round);
            if !has_more {
                return rounds;
            }
        }
    }

    /// Makes a call as it comes out of the store.
    pub(crate) async fn send(
        &self,
        work: &ContactWork,
        from: Option<&Kept>,
        attempt: Attempt,
    ) -> Result<ContactOutcome, ContactError> {
        let call = ContactCall {
            place: self.place.clone(),
            work: work.clone(),
            at: at(0),
        };
        let read = ContactCall::from_stored(&call.to_stored().unwrap()).unwrap();
        assert_eq!(read, call);
        let kept = from.map(|kept| Kept::new(kept.as_str().to_owned()));
        self.client.write(&read, kept.as_ref(), attempt).await
    }

    /// Makes a call until it is known what became of it, as the queue does, and stores what it came to.
    pub(crate) async fn act(&mut self, work: ContactWork) -> Result<ContactOutcome, ContactError> {
        let from = work.seen().map(|id| {
            let stored = self.shelf.contacts.get(id.as_str());
            stored.expect("a contact that is stored").kept.clone()
        });
        let mut attempt = Attempt::First;
        let mut tries = 0;
        let outcome = loop {
            match self.send(&work, from.as_ref(), attempt).await {
                Err(error) if error.refusal().is_none() && tries < 3 => {
                    attempt = Attempt::Again { last: at(0) };
                    tries += 1;
                }
                outcome => break outcome?,
            }
        };
        match &outcome {
            ContactOutcome::Done(saved) => self.shelf.apply(&saved.news),
            ContactOutcome::ChangedElsewhere { news, .. } => self.shelf.apply(news),
            ContactOutcome::Gone => {}
        }
        Ok(outcome)
    }

    pub(crate) async fn change(
        &mut self,
        id: &RemoteId,
        wish: ContactWish,
    ) -> Result<ContactOutcome, ContactError> {
        let (id, wish) = (id.clone(), Box::new(wish));
        self.act(ContactWork::Change { id, wish }).await
    }

    pub(crate) fn card(&self, name: &str) -> &ContactCard {
        &self.shelf.record(name).card
    }

    pub(crate) fn member(&self, name: &str) -> Member {
        let contact = self.shelf.record(name);
        Member {
            place: self.place.clone(),
            id: contact.id.clone(),
            uid: contact.uid.clone(),
        }
    }
}
