//! An account's own page: what the user changes on it, and what is said of the copy in Sent and of folders nobody has looked at.

use my_mail_model::{
    ClaimedAddress, ConfirmedFolders, DisplayName, FolderRole, Mailbox, RemoteMessage,
};
use my_mail_store::StoreError;

use super::adding::World;
use super::internet::PASSWORD;
use super::support::Call;
use crate::accounts::{AccountChange, AccountPage, AddingState};
use crate::reading::tests::{add_folder, put, remote};
use crate::{AccountId, Command, Event, SentCopies, SentCopy};

/// Names its sent folder and no other.
const ONLY_SENT: &str = "* LIST () \"/\" INBOX\r\n* LIST (\\Sent) \"/\" Sent\r\n";
/// Names all of them.
const ALL: &str = "* LIST () \"/\" INBOX\r\n* LIST (\\Sent) \"/\" Sent\r\n* LIST (\\Drafts) \"/\" Drafts\r\n\
     * LIST (\\Trash) \"/\" Trash\r\n* LIST (\\Junk) \"/\" Junk\r\n* LIST (\\Archive) \"/\" Archive\r\n";

async fn added(folders: &'static str) -> (World, AccountId) {
    let mut world = World::with(|imap, _| imap.folders = folders).await;
    let account = add(&mut world).await;
    (world, account)
}

async fn add(world: &mut World) -> AccountId {
    world.start("ann@example.org");
    loop {
        match world.state().await {
            AddingState::Password(_) => break,
            AddingState::Looking { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    world.type_password(PASSWORD);
    world.added().await.0.id
}

async fn told(world: &mut World) -> AccountPage {
    match world.bench.next().await {
        Event::AccountPage { page, .. } => page.unwrap(),
        other => panic!("expected the page, got {other:?}"),
    }
}

async fn page(world: &mut World, account: AccountId) -> AccountPage {
    world.bench.send(Command::ShowAccount { account });
    told(world).await
}

fn change(world: &World, account: AccountId, change: AccountChange) {
    world.bench.send(Command::ChangeAccount { account, change });
}

#[tokio::test]
async fn nothing_is_claimed_of_the_copy_in_sent_before_a_mail_showed_it() {
    let (mut world, account) = added(ALL).await;
    let store = world.bench.records.store.clone();
    let first = page(&mut world, account).await;
    assert_eq!(first.sent_copies, SentCopies::default());
    // my-mail puts one there as long as it doesn't know: two are better than none.
    assert_eq!(first.can.sent_copy, SentCopy::Ours);

    store
        .note_sent_copy(account, SentCopy::Server)
        .await
        .unwrap();
    let known = page(&mut world, account).await;
    assert_eq!(known.sent_copies.seen, Some(SentCopy::Server));
    assert_eq!(known.can.sent_copy, SentCopy::Server);

    // The user's word stays, whatever is found out, and so does what was found out.
    change(&world, account, AccountChange::SentCopy(SentCopy::Ours));
    let chosen = told(&mut world).await;
    assert_eq!(chosen.can.sent_copy, SentCopy::Ours);
    assert_eq!(
        chosen.sent_copies,
        SentCopies {
            seen: Some(SentCopy::Server),
            chosen: Some(SentCopy::Ours)
        }
    );
    assert_eq!(chosen.not_saved, None);
}

#[tokio::test]
async fn a_new_name_is_everywhere_at_once_and_after_a_restart() {
    let (mut world, account) = added(ALL).await;
    let mut followed = world.bench.shared.mailboxes();
    followed.mark_unchanged();
    change(
        &world,
        account,
        AccountChange::Name("  Rowing\nclub ".to_owned()),
    );
    let list = world.bench.list().await;
    assert_eq!(list[0].display_name, "Rowing club");
    told(&mut world).await;
    // Whoever writes mail from it reads the accounts again.
    assert!(followed.has_changed().unwrap());

    // The same once more is no change; only the page is told.
    change(
        &world,
        account,
        AccountChange::Name("Rowing club".to_owned()),
    );
    told(&mut world).await;
    world.restart().await;
    assert_eq!(world.bench.initial[0].display_name, "Rowing club");

    change(&world, account, AccountChange::Name(" ".to_owned()));
    assert_eq!(world.bench.list().await[0].display_name, "");
}

/// A mail server says no name with the sign-in; the user's own mail does.
#[tokio::test]
async fn an_account_without_a_name_gets_the_one_of_its_sent_mail() {
    let (mut world, account) = added(ALL).await;
    let store = world.bench.records.store.clone();
    let address = world.bench.rows().await[0].address.clone();
    let up_to_date = |world: &World| {
        world
            .bench
            .shared
            .tokens(account)
            .expect("a token service")
            .mail_is_up_to_date();
    };
    // Nothing was sent yet.
    up_to_date(&world);
    world.bench.quiet().await;

    let folder = add_folder(&store, account, "Sent", FolderRole::SentItems).await;
    let sent = RemoteMessage {
        from: Some(Mailbox {
            name: DisplayName::new("Alex Moreau"),
            address: ClaimedAddress::new(address.as_str()),
        }),
        ..remote("sent", 1)
    };
    put(&store, folder, sent).await;
    // It can't be read: the next time it is looked for again.
    world
        .bench
        .records
        .fail(Call::NameFromSent, StoreError::OrderMismatch);
    up_to_date(&world);
    world.bench.quiet().await;
    let mut followed = world.bench.shared.mailboxes();
    followed.mark_unchanged();
    up_to_date(&world);
    assert_eq!(world.bench.list().await[0].display_name, "Alex Moreau");
    assert!(followed.has_changed().unwrap());
    // The user wants none, and that stays.
    change(&world, account, AccountChange::Name(String::new()));
    assert_eq!(world.bench.list().await[0].display_name, "");
    told(&mut world).await;
    up_to_date(&world);
    world.bench.quiet().await;
}

#[tokio::test]
async fn a_change_that_cant_be_written_down_is_said_and_nothing_is_another() {
    let (mut world, account) = added(ALL).await;
    for (call, wish) in [
        (Call::Rename, AccountChange::Name("Rowing club".to_owned())),
        (
            Call::ChooseSentCopy,
            AccountChange::SentCopy(SentCopy::Server),
        ),
    ] {
        world.bench.records.fail(call, StoreError::OrderMismatch);
        change(&world, account, wish);
        let shown = told(&mut world).await;
        assert_ne!(shown.not_saved.unwrap(), "");
        assert_eq!(shown.sent_copies, SentCopies::default());
        // It is said once.
        assert_eq!(page(&mut world, account).await.not_saved, None);
    }
    assert_eq!(world.bench.rows().await[0].display_name.as_str(), "");
    // What cannot be read is no page.
    world
        .bench
        .records
        .fail(Call::SentCopies, StoreError::OrderMismatch);
    world.bench.send(Command::ShowAccount { account });
    assert!(matches!(
        world.bench.next().await,
        Event::AccountPage { page: Err(_), .. }
    ));
}

#[tokio::test]
async fn an_account_that_is_gone_has_nothing_to_change() {
    let (mut world, account) = added(ALL).await;
    world.bench.send(Command::RemoveAccount { account });
    assert_eq!(world.bench.list().await.len(), 0);
    world.bench.count(0).await;
    assert!(matches!(world.bench.next().await, Event::AccountRemoved(_)));
    change(
        &world,
        account,
        AccountChange::Name("Rowing club".to_owned()),
    );
    world.bench.quiet().await;
    assert_eq!(world.bench.rows().await[0].display_name.as_str(), "");
}

#[tokio::test]
async fn the_folders_are_guessed_until_somebody_has_looked() {
    let (mut world, named) = added(ALL).await;
    assert!(!page(&mut world, named).await.folders_guessed);

    let (mut world, account) = added(ONLY_SENT).await;
    assert!(page(&mut world, account).await.folders_guessed);
    // Other servers for the same mailbox don't answer it.
    world.restart().await;
    assert!(page(&mut world, account).await.folders_guessed);
    let sent = (FolderRole::SentItems, "Sent".parse().unwrap());
    let looked = ConfirmedFolders::new([sent]).unwrap();
    let store = world.bench.records.store.clone();
    store.set_confirmed_folders(account, looked).await.unwrap();
    assert!(!page(&mut world, account).await.folders_guessed);
}

/// Without the note only the notice is missing: the account is there.
#[tokio::test]
async fn a_note_about_the_guesses_that_fails_costs_no_account() {
    let mut world = World::with(|imap, _| imap.folders = ONLY_SENT).await;
    world
        .bench
        .records
        .fail(Call::NoteGuessed, StoreError::OrderMismatch);
    let account = add(&mut world).await;
    assert!(!page(&mut world, account).await.folders_guessed);
    assert_eq!(world.bench.rows().await.len(), 1);
}
