//! "Set it up…": an account at Gmail that was added with an app password gets the user's own Google client. Its mail stays, and wherever it is cut
//! off, the account has one way in that works.

use std::time::Duration;

use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_imap::{ImapServer, Security};
use my_mail_model::{
    AccountId, ContactCard, ContactId, ContactNews, ContactPlaceRecord, ContactRecord,
    ContactRights, DavOrigin, DavServer, DavServers, FolderRole, Identity, Kept, ListScope,
    ListView, MailAccess, MailAction, MessageId, StoredContact, Timestamp,
};
use my_mail_net::Host;
use my_mail_store::{Chosen, StoreError, WindowStart};
use my_mail_sync::Connectivity;

use super::adding::World;
use super::changing::until;
use super::gmail_imap::Gmail;
use super::google::{
    SIGNED_IN, SUBJECT, added, end, gmails_servers, go_to_google, identity, paste, put_in_store,
    renewed, trouble, with_google, with_password,
};
use super::imap_server::{ALL_MAIL, mail};
use super::internet::PASSWORD;
use super::support::{Call, Door, Op};
use super::syncing::{Hub, until_inbox_has};
use crate::accounts::{AddingCommand, AddingState, GoogleProblem, Leaving, ServerName};
use crate::{Command, Event};

/// One mailbox, seen from both sides.
struct Both {
    world: World,
    /// By Google's API.
    google: FakeGmail,
    /// By IMAP.
    gmail: Gmail,
    account: AccountId,
    address: &'static str,
}

impl Both {
    /// An account with an app password, up to date, with `count` mails in the Inbox.
    async fn with_mails(count: u32) -> Self {
        Self::of(SIGNED_IN, count).await
    }

    /// The same for `address`, whoever signs in at Google.
    async fn of(address: &'static str, count: u32) -> Self {
        let (mut world, google) = with_google().await;
        let gmail = Gmail::new((address, PASSWORD));
        let port = gmail.put_up(&world).await;
        let host = Host::new("localhost").unwrap();
        world.gmail_imap = Some(ImapServer::new(host, port, Security::Implicit));
        gmails_servers(&mut world, address).await;
        with_password(&mut world, address).await;
        let account = added(&mut world).await.0.id;
        let time = Duration::from_millis(20);
        world.bench.shared.between_tries.set(time).unwrap();
        let both = Self {
            world,
            google,
            gmail,
            account,
            address,
        };
        for id in 1..=count {
            both.deliver(id);
        }
        both.sync(count).await;
        both
    }

    /// A mail arrives: it is the same one on both sides.
    fn deliver(&self, id: u32) {
        let there = self.google.deliver(&mail(id), &["INBOX", "UNREAD"]);
        let number = u64::from_str_radix(there.as_str(), 16).unwrap();
        let numbers = (number, number);
        let fake = &self.gmail.fake;
        fake.put_in(ALL_MAIL, &mail(id), numbers, &["\\Inbox"]);
    }

    async fn sync(&self, count: u32) {
        let mut hub = Hub::over(&self.world);
        hub.up_to_date(self.account).await;
        until_inbox_has(&self.world, self.account, count).await;
        self.nothing_waits().await;
        hub.stop().await;
    }

    /// Every change that was made here has reached the server.
    async fn nothing_waits(&self) {
        let store = &self.world.bench.records.store;
        until("the changes are sent", async || {
            store.waiting_steps().await.unwrap() == 0
        })
        .await;
    }

    /// "Set it up…".
    fn set_up(&self, agreed: Leaving) {
        self.world.press(AddingCommand::SetUpOwnClient {
            account: self.account,
            agreed,
        });
    }

    /// Contacts, and calendars if they are asked for, at a server of the user's own.
    async fn has_servers(&self, with_calendars: bool) -> Leaving {
        let server = || DavServer::new("https://dav.example.net/", "ada", DavOrigin::Typed);
        let servers = DavServers {
            calendars: with_calendars.then(|| server().unwrap()),
            contacts: Some(server().unwrap()),
        };
        let store = &self.world.bench.records.store;
        let set = store.set_dav_servers(self.account, servers, false).await;
        set.unwrap();
        let name = ServerName {
            before: "dav.".to_owned(),
            domain: "example.net".to_owned(),
        };
        Leaving {
            calendars: with_calendars.then(|| name.clone()),
            contacts: Some(name),
            stars: 0,
        }
    }

    /// So many people in these contacts, whose server is not asked.
    async fn has_people(&self, count: u32) -> Vec<ContactId> {
        let store = &self.world.bench.records.store;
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
        let put = store.put_contact_places(self.account, vec![main], 0, at(1));
        put.await.unwrap();
        let places = store.contact_places().await.unwrap();
        let place = places.iter().find(|one| one.account == self.account);
        let news = (1..=count).map(|number| {
            ContactNews::Contact(Box::new(StoredContact {
                contact: ContactRecord {
                    id: format!("person-{number}").parse().unwrap(),
                    uid: None,
                    shown_name: format!("Person {number}"),
                    card: ContactCard::default(),
                    groups: Vec::new(),
                    is_favourite: false,
                    in_part: Vec::new(),
                    more: Vec::new(),
                    written_at: None,
                },
                kept: Kept::new(format!("{number}")),
            }))
        });
        let page = my_mail_store::ContactPage {
            news: news.collect(),
            cursor: "next".to_owned(),
            is_full: false,
            begins: false,
            unnamed: 0,
            has_more: false,
            stuck: Vec::new(),
        };
        let applied = store.apply_contact_page(place.unwrap().id, page, at(2));
        assert!(applied.await.unwrap());
        let found = store.find_contacts("Person".to_owned(), 10).await.unwrap();
        assert_eq!(found.len(), count as usize);
        found.iter().map(|one| one.contact).collect()
    }

    async fn servers(&self) -> DavServers {
        let store = &self.world.bench.records.store;
        store.dav_servers(self.account).await.unwrap()
    }

    /// Up to where Google has the user's yes.
    async fn five_steps(&mut self) {
        self.set_up(Leaving::default());
        self.is_at_the_steps().await;
        self.goes_through_the_steps().await;
    }

    async fn is_at_the_steps(&mut self) {
        let account = self.account;
        let AddingState::OwnClient {
            address,
            account: Some(shown),
            problem: None,
        } = end(&mut self.world).await
        else {
            panic!("expected the five steps");
        };
        assert_eq!((address.as_str(), shown.id), (self.address, account));
    }

    async fn goes_through_the_steps(&mut self) {
        paste(&self.world, &self.google);
        let ready = end(&mut self.world).await;
        assert!(
            matches!(ready, AddingState::ClientReady { account: None, .. }),
            "{ready:?}"
        );
        let url = go_to_google(&mut self.world).await;
        self.google.approve(&url).await;
    }

    async fn inbox(&self) -> Vec<MessageId> {
        let store = &self.world.bench.records.store;
        let folders = store.folders(self.account).await.unwrap();
        let inbox = folders.iter().find(|one| one.role == FolderRole::Inbox);
        let view = ListView::new(ListScope::Folder(inbox.unwrap().id));
        let window = store.list_window(view, WindowStart::Offset(0), 50).await;
        let mut ids: Vec<_> = window
            .unwrap()
            .rows
            .iter()
            .map(|row| row.message.id)
            .collect();
        ids.sort();
        ids
    }

    /// The account is as it was: with its app password, which works.
    async fn has_its_app_password(&self) {
        let rows = self.world.bench.rows().await;
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0].identity, Identity::Mailbox(_)));
        assert_eq!(rows[0].access, MailAccess::Imap);
        until("only the app password is kept", async || {
            let kept = self.world.bench.vault.everything();
            kept.len() == 1 && kept.contains_key(&rows[0].identity)
        })
        .await;
        let store = &self.world.bench.records.store;
        until("nothing is left to be removed", async || {
            store.entries_to_remove().await.unwrap().is_empty()
        })
        .await;
    }

    /// The account has the user's own client, and nothing of the app password is left.
    async fn has_its_own_client(&self) {
        let rows = self.world.bench.rows().await;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].id, &rows[0].identity),
            (self.account, &identity(SUBJECT))
        );
        assert_eq!(rows[0].access, MailAccess::Gmail);
        until("only the new sign-in is kept", async || {
            let kept = self.world.bench.vault.everything();
            kept.len() == 1
                && kept
                    .get(&identity(SUBJECT))
                    .is_some_and(|secret| secret.google_client.is_some())
        })
        .await;
        let store = &self.world.bench.records.store;
        assert_eq!(store.mail_servers(self.account).await.unwrap(), None);
    }

    /// Marks a mail as read here, without anybody telling the server.
    async fn read_here(&self, message: MessageId) {
        let store = &self.world.bench.records.store;
        let chosen = Chosen::Messages(vec![message]);
        store.act(chosen, MailAction::Read(true)).await.unwrap();
    }
}

#[tokio::test]
async fn the_mail_stays_and_what_waits_reaches_gmail_once() {
    let mut both = Both::with_mails(3).await;
    let before = both.inbox().await;
    assert_eq!(before.len(), 3);
    both.read_here(before[0]).await;
    both.google.take_asked();
    both.five_steps().await;
    let (account, left_out) = renewed(&mut both.world).await;
    assert_eq!(account.id, both.account);
    assert!(left_out.is_nothing());
    both.has_its_own_client().await;
    assert_eq!(both.inbox().await, before);
    let can = both.world.bench.records.store.capabilities(both.account);
    let can = can.await.unwrap();
    assert!(can.calendar && can.contacts && can.automatic_replies);

    // The mail goes on by the API: the same rows, the change that waited, and what is new.
    both.deliver(4);
    both.sync(4).await;
    let after = both.inbox().await;
    assert!(before.iter().all(|one| after.contains(one)));
    let mut there = both.google.messages();
    there.retain(|message| message.labels.contains("UNREAD"));
    assert_eq!(there.len(), 3, "one of four was read here");
    let marked = |path: &str| path.contains("batchModify") || path.contains("/modify");
    let asked = both.google.take_asked();
    let marks = asked.iter().filter(|one| marked(&one.path)).count();
    assert_eq!(marks, 1);

    // And after a restart, with what the keyring keeps.
    both.world.restart().await;
    both.deliver(5);
    both.sync(5).await;
    assert_eq!(both.gmail.fake.state().violations, Vec::<String>::new());
}

#[tokio::test]
async fn only_the_same_mailbox_takes_the_place() {
    let mut both = Both::of("eve@example.com", 0).await;
    both.five_steps().await;
    let GoogleProblem::WrongAccount { expected } = trouble(&mut both.world).await else {
        panic!("expected the other account");
    };
    assert_eq!(expected.id, both.account);
    both.has_its_app_password().await;
    // The client stays for the next try.
    go_to_google(&mut both.world).await;
}

#[tokio::test]
async fn cancelled_before_the_database_changes_nothing_has_changed() {
    let mut both = Both::with_mails(1).await;
    let gate = both.world.bench.vault.hold(Op::Save);
    both.five_steps().await;
    let vault = both.world.bench.vault.clone();
    until("the new sign-in is being kept", async || {
        vault.calls().iter().filter(|op| **op == Op::Save).count() == 2
    })
    .await;
    both.world.press(AddingCommand::Cancel);
    assert_eq!(end(&mut both.world).await, AddingState::Idle);
    // Opened again while it is taken back: it begins with the steps.
    both.set_up(Leaving::default());
    assert_eq!(both.world.state().await, AddingState::Saving);
    drop(gate);
    let state = end(&mut both.world).await;
    assert!(matches!(state, AddingState::OwnClient { .. }), "{state:?}");
    both.has_its_app_password().await;
    both.world.bench.quiet().await;
    both.deliver(2);
    both.sync(2).await;
}

#[tokio::test]
async fn stopped_in_the_middle_one_way_in_is_left() {
    for is_refused in [true, false] {
        let mut both = Both::with_mails(2).await;
        let before = both.inbox().await;
        let records = both.world.bench.records.clone();
        let gate = records.hold_change();
        if is_refused {
            records.fail(Call::UseOwnClient, StoreError::Closed);
        }
        both.five_steps().await;
        until("the database is asked", async || {
            !records.allowed().is_empty()
        })
        .await;
        let everything = both.world.bench.vault.everything();
        assert_eq!(everything.len(), 2);
        drop(gate);
        let state = end(&mut both.world).await;
        if is_refused {
            assert!(matches!(state, AddingState::Local { .. }), "{state:?}");
            // As if my-mail had been stopped there: what no account has is noted then.
            let store = &both.world.bench.records.store;
            store.note_entry_to_remove(identity(SUBJECT)).await.unwrap();
        } else {
            assert!(matches!(state, AddingState::Renewed { .. }), "{state:?}");
            let old = everything.keys().find(|one| **one != identity(SUBJECT));
            let store = &both.world.bench.records.store;
            store
                .note_entry_to_remove(old.unwrap().clone())
                .await
                .unwrap();
        }
        both.world.bench.vault.has_again(everything);
        both.world.restart().await;
        if is_refused {
            both.has_its_app_password().await;
        } else {
            both.has_its_own_client().await;
        }
        both.deliver(3);
        both.sync(3).await;
        let after = both.inbox().await;
        assert!(before.iter().all(|one| after.contains(one)));
    }
}

/// A mail that was changed here is gone from where it was, and the account has not heard of it yet: only IMAP can say where it is.
#[tokio::test]
async fn what_is_under_way_comes_first() {
    let mut both = Both::with_mails(2).await;
    let message = both.inbox().await[0];
    both.read_here(message).await;
    both.gmail.fake.empty_all_mail();
    both.five_steps().await;
    assert_eq!(trouble(&mut both.world).await, GoogleProblem::NotYet);
    both.has_its_app_password().await;

    // The account goes on, and hears of it.
    let mut hub = Hub::over(&both.world);
    hub.up_to_date(both.account).await;
    until_inbox_has(&both.world, both.account, 0).await;
    both.nothing_waits().await;
    both.world.press(AddingCommand::TryAgain);
    renewed(&mut both.world).await;
    assert_eq!(both.world.bench.browser.opened().len(), 1);
    both.has_its_own_client().await;
    hub.stop().await;
}

#[tokio::test]
async fn a_locked_keyring_and_a_lost_network_hold_the_sign_in() {
    let mut both = Both::with_mails(1).await;
    both.world.bench.vault.set_door(Door::Locked);
    both.five_steps().await;
    assert_eq!(end(&mut both.world).await, AddingState::KeyringLocked);
    both.world.bench.vault.set_door(Door::Open);
    both.world.bench.network.send_replace(Connectivity::Offline);
    both.google.fail("labels", 1, Fault::LostRequest);
    both.world.press(AddingCommand::Continue);
    let offline = AddingState::Offline {
        retries_when_online: true,
    };
    assert_eq!(end(&mut both.world).await, offline);
    both.has_its_app_password().await;
    both.world.bench.network.send_replace(Connectivity::Online);
    renewed(&mut both.world).await;
    assert_eq!(both.world.bench.browser.opened().len(), 1);
    both.has_its_own_client().await;
}

#[tokio::test]
async fn an_account_that_is_here_with_that_client_stays_the_only_one_with_it() {
    let mut both = Both::with_mails(1).await;
    let kept = my_mail_auth::AccountSecret::of_refresh_token(both.google.signed_in_before(&[]));
    let other = put_in_store(&mut both.world, SUBJECT, kept).await;
    both.five_steps().await;
    let AddingState::AlreadyAdded { existing } = end(&mut both.world).await else {
        panic!("expected the account that is here");
    };
    assert_eq!(existing.id, other);
    let rows = both.world.bench.rows().await;
    let mine = rows.iter().find(|row| row.id == both.account).unwrap();
    assert_eq!(mine.access, MailAccess::Imap);
    assert_eq!(both.world.bench.vault.secrets(), 2);
}

#[tokio::test]
async fn servers_of_ones_own_leave_only_after_a_yes() {
    let mut both = Both::with_mails(1).await;
    let account = both.account;
    let shown = async |both: &mut Both| {
        both.world.bench.send(Command::ShowAccount { account });
        loop {
            if let Event::AccountPage { page, .. } = both.world.bench.next().await {
                let page = page.unwrap();
                assert!(page.can_have_own_client);
                return page.leaving;
            }
        }
    };
    assert!(shown(&mut both).await.is_nothing());
    let leaving = both.has_servers(true).await;
    assert_eq!(shown(&mut both).await, leaving);

    // Whoever agreed to less is asked, and nothing begins before the answer.
    let contacts = Leaving {
        calendars: None,
        ..leaving.clone()
    };
    for agreed in [Leaving::default(), contacts] {
        both.set_up(agreed);
        let asked = end(&mut both.world).await;
        assert_eq!(asked, AddingState::OthersLeave(leaving.clone()));
    }
    both.world.press(AddingCommand::Cancel);
    assert_eq!(end(&mut both.world).await, AddingState::Idle);
    let none = DavServers::default();
    assert_ne!(both.servers().await, none);

    both.set_up(Leaving::default());
    end(&mut both.world).await;
    both.world.press(AddingCommand::SetUpAnyway);
    both.is_at_the_steps().await;
    // The page asked already: it is not asked twice.
    both.set_up(leaving);
    both.is_at_the_steps().await;
    both.goes_through_the_steps().await;
    renewed(&mut both.world).await;
    both.has_its_own_client().await;
    assert_eq!(both.servers().await, none);
    assert_ne!(
        both.world.bench.browser.opened(),
        [] as [(String, crate::accounts::view::ParentWindow); 0]
    );
}

/// They were added after the question: nothing of them is dropped without a word, however late they come.
#[tokio::test]
async fn servers_that_came_since_are_asked_about() {
    let mut both = Both::with_mails(1).await;
    both.set_up(Leaving::default());
    both.is_at_the_steps().await;
    let leaving = both.has_servers(false).await;
    both.goes_through_the_steps().await;
    let asked = end(&mut both.world).await;
    assert_eq!(asked, AddingState::OthersLeave(leaving));
    both.has_its_app_password().await;
    assert_ne!(both.servers().await, DavServers::default());

    // On with the same sign-in; and what comes after this yes is asked about once more.
    let leaving = both.has_servers(true).await;
    both.world.press(AddingCommand::SetUpAnyway);
    let asked = end(&mut both.world).await;
    assert_eq!(asked, AddingState::OthersLeave(leaving));
    both.world.press(AddingCommand::SetUpAnyway);
    renewed(&mut both.world).await;
    assert_eq!(both.world.bench.browser.opened().len(), 1);
    both.has_its_own_client().await;
    assert_eq!(both.servers().await, DavServers::default());
}

/// Stars that no server has go with the contacts: the question says how many, and one that came after the answer is asked about too.
#[tokio::test]
async fn stars_of_this_computer_are_named_before_they_go() {
    let mut both = Both::with_mails(1).await;
    let store = both.world.bench.records.store.clone();
    let none = both.has_servers(false).await;
    let people = both.has_people(3).await;
    for person in &people[..2] {
        store.set_star_here(*person, true).await.unwrap();
    }
    let two = Leaving {
        stars: 2,
        ..none.clone()
    };
    both.set_up(none);
    let asked = end(&mut both.world).await;
    assert_eq!(asked, AddingState::OthersLeave(two.clone()));

    both.set_up(two.clone());
    both.is_at_the_steps().await;
    store.set_star_here(people[2], true).await.unwrap();
    both.goes_through_the_steps().await;
    let three = Leaving { stars: 3, ..two };
    let asked = end(&mut both.world).await;
    assert_eq!(asked, AddingState::OthersLeave(three));
    both.has_its_app_password().await;
    // Fewer than were agreed to are no new question.
    store.set_star_here(people[0], false).await.unwrap();
    both.world.press(AddingCommand::SetUpAnyway);
    renewed(&mut both.world).await;
    both.has_its_own_client().await;
    assert_eq!(store.stars_here(both.account).await.unwrap(), 0);
}

/// A change that the account's own server doesn't have yet: the card names that server, and nothing of it is lost.
#[tokio::test]
async fn a_change_to_the_contacts_reaches_their_server_first() {
    let mut both = Both::with_mails(1).await;
    let leaving = both.has_servers(false).await;
    both.has_people(1).await;
    let path = both.world.bench.records.store.path().to_owned();
    let database = rusqlite::Connection::open(path).unwrap();
    database.busy_timeout(Duration::from_secs(10)).unwrap();
    let waits = "INSERT INTO item_changes (step, account_id, place_id, contact_id, kind, call, state) \
                 SELECT 900, account_id, place_id, id, 'contact', '{}', 'held' FROM contacts";
    assert_eq!(database.execute(waits, []).unwrap(), 1);
    both.set_up(leaving.clone());
    both.is_at_the_steps().await;
    both.goes_through_the_steps().await;
    let at = leaving.contacts.unwrap();
    let problem = trouble(&mut both.world).await;
    assert_eq!(problem, GoogleProblem::NotYetAt(at));
    both.has_its_app_password().await;
    assert_ne!(both.servers().await, DavServers::default());

    // It is there.
    database.execute("DELETE FROM item_changes", []).unwrap();
    both.world.press(AddingCommand::TryAgain);
    renewed(&mut both.world).await;
    both.has_its_own_client().await;
}

#[tokio::test]
async fn servers_that_cannot_be_read_stop_it() {
    let mut both = Both::with_mails(0).await;
    let records = both.world.bench.records.clone();
    for call in [Call::DavServers, Call::StarsHere] {
        records.fail(call, StoreError::Closed);
        both.set_up(Leaving::default());
        let state = end(&mut both.world).await;
        assert!(matches!(state, AddingState::Local { .. }), "{state:?}");
    }
}

#[tokio::test]
async fn an_account_without_an_app_password_at_gmail_has_no_steps() {
    let (mut world, google) = with_google().await;
    let kept = my_mail_auth::AccountSecret::of_refresh_token(google.signed_in_before(&[]));
    let account = put_in_store(&mut world, SUBJECT, kept).await;
    world.press(AddingCommand::SetUpOwnClient {
        account,
        agreed: Leaving::default(),
    });
    assert_eq!(end(&mut world).await, AddingState::Idle);
}
