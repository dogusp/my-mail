//! The list's queries against a model: random mailboxes (ties in dates and sort keys,
//! conversations across folders, flags, Focused and Other, recipients with aliases and odd case, a
//! account whose removal is pending) and random views; every count, every window from every kind
//! of start, and every conversation's summary must be what a plain reading of the rules gives.

use std::cmp::Ordering;
use std::collections::HashSet;

use my_mail_model::{
    AccountId, CategoryColour, CategoryName, ClaimedAddress, Classification, ConversationSummary,
    Day, DisplayName, EmailAddress, FlagDates, FlagStatus, FolderId, FolderRole, Grouping,
    Importance, ListFilter, ListScope, ListView, Mailbox, MessageId, RemoteMessage, SortBy,
    Subject,
};
use proptest::prelude::*;
use rusqlite::Connection;

use super::*;
use crate::accounts;
use crate::actions::{RemoteCategory, organise, transaction};
use crate::testing::{self, add_account, add_folders, database, path, remote_folder};

/// The folders of the made-up mailboxes: (account index, server id, role).
const FOLDERS: &[(usize, &str, FolderRole)] = &[
    (0, "inbox", FolderRole::Inbox),
    (0, "archive", FolderRole::Regular),
    (0, "drafts", FolderRole::Drafts),
    (0, "deleted", FolderRole::DeletedItems),
    (1, "inbox", FolderRole::Inbox),
    (1, "junk", FolderRole::JunkEmail),
    (1, "sent", FolderRole::SentItems),
    (1, "drafts", FolderRole::Drafts),
    // The third account's removal is pending: no favourite shows it.
    (2, "inbox", FolderRole::Inbox),
];

/// People who write and receive: some share a sort key ("ann" and "Ann"), one has no name.
const PEOPLE: &[(&str, &str)] = &[
    ("Ann", "ann@example.com"),
    ("ann", "ann.other@example.com"),
    ("Bob", "bob@example.com"),
    ("", "nameless@example.com"),
    ("User One", "user1@example.com"),
    ("Alias", "ALIAS1@example.COM"),
    ("User Two", "user2@example.com"),
];

/// The labels of each account that is shown, and of the one that is not.
const LABELS: [&str; 2] = ["Green", "Travel/Norway"];

const SUBJECTS: &[&str] = &["Plans", "Re: Plans", "budget", "FW: Budget", "", "Zebra"];

#[derive(Debug, Clone)]
struct Spec {
    folder: usize,
    received_at: i64,
    conversation: Option<u8>,
    from: Option<usize>,
    to: Vec<usize>,
    cc: Vec<usize>,
    subject: usize,
    read: bool,
    flag: u8,
    due: Option<i32>,
    importance: u8,
    has_attachments: bool,
    other: bool,
    size: Option<u64>,
    /// Which of [`LABELS`] it has, one bit each.
    labels: u8,
}

fn spec() -> impl Strategy<Value = Spec> {
    let who = (
        0..FOLDERS.len(),
        0_i64..12,
        proptest::option::weighted(0.8, 0_u8..5),
        proptest::option::weighted(0.9, 0..PEOPLE.len()),
        proptest::collection::vec(0..PEOPLE.len(), 0..3),
        proptest::collection::vec(0..PEOPLE.len(), 0..2),
    );
    let what = (
        0..SUBJECTS.len(),
        any::<bool>(),
        0_u8..3,
        0_u8..3,
        any::<bool>(),
        any::<bool>(),
        proptest::option::weighted(0.8, 0_u64..4),
        (proptest::option::weighted(0.6, 0_i32..4), 0_u8..4),
    );
    (who, what).prop_map(
        |(
            (folder, received_at, conversation, from, to, cc),
            (subject, read, flag, importance, has_attachments, other, size, (due, labels)),
        )| Spec {
            folder,
            received_at,
            conversation,
            from,
            to,
            cc,
            subject,
            read,
            flag,
            due,
            importance,
            has_attachments,
            other,
            size,
            labels,
        },
    )
}

fn mailbox(index: usize) -> Mailbox {
    Mailbox {
        name: DisplayName::new(PEOPLE[index].0),
        address: ClaimedAddress::new(PEOPLE[index].1),
    }
}

fn remote(number: usize, spec: &Spec) -> RemoteMessage {
    let mut message = testing::remote_message(&format!("m{number}"), spec.received_at);
    message.conversation = spec
        .conversation
        .map(|conversation| format!("c{conversation}").parse().unwrap());
    message.from = spec.from.map(mailbox);
    message.to = spec.to.iter().copied().map(mailbox).collect();
    message.cc = spec.cc.iter().copied().map(mailbox).collect();
    message.subject = Subject::new(SUBJECTS[spec.subject]);
    message.read = spec.read;
    message.flag = [
        FlagStatus::NotFlagged,
        FlagStatus::Flagged,
        FlagStatus::Complete,
    ][usize::from(spec.flag)];
    message.flag_dates = spec.due.map(|days| {
        let due = Day::EPOCH.plus(days);
        FlagDates { start: due, due }
    });
    message.importance =
        [Importance::Low, Importance::Normal, Importance::High][usize::from(spec.importance)];
    message.has_attachments = spec.has_attachments;
    message.classification = if spec.other {
        Classification::Other
    } else {
        Classification::Focused
    };
    message.size = spec.size;
    message.categories = (0..2)
        .filter(|bit| spec.labels & (1 << bit) != 0)
        .map(|bit| CategoryName::new(LABELS[bit]).unwrap())
        .collect();
    message
}

/// A message as the model knows it.
#[derive(Debug, Clone)]
struct Held {
    id: MessageId,
    folder: usize,
    message: RemoteMessage,
}

struct World {
    connection: Connection,
    folders: Vec<FolderId>,
    accounts: Vec<AccountId>,
    /// Each account's addresses in comparison form.
    addresses: Vec<Vec<String>>,
    /// The account that does not sort its mail into Focused and Other.
    unsorted: Option<usize>,
    held: Vec<Held>,
    /// The labels: whose, which of [`LABELS`], and the number.
    labels: Vec<(usize, &'static str, LabelId)>,
}

/// The server's list of categories for each account: the first two have both labels, the third the first of them.
fn add_labels(
    connection: &mut Connection,
    accounts: &[AccountId],
) -> Vec<(usize, &'static str, LabelId)> {
    let mut all = Vec::new();
    for (owner, account) in accounts.iter().enumerate() {
        let names = if owner == 2 {
            &LABELS[..1]
        } else {
            &LABELS[..]
        };
        let list: Vec<RemoteCategory> = names
            .iter()
            .map(|name| RemoteCategory {
                server_id: name.parse().unwrap(),
                name: CategoryName::new(name).unwrap(),
                colour: CategoryColour::NONE,
            })
            .collect();
        let known = transaction(connection, path(), |db| {
            organise::heard_categories(db, &account.to_string(), &list)?;
            organise::categories(db, &account.to_string())
        })
        .unwrap();
        for (name, known) in names.iter().zip(known) {
            assert_eq!(known.name.as_str(), *name);
            all.push((owner, *name, known.id));
        }
    }
    all
}

fn world(specs: &[Spec]) -> World {
    let mut connection = database();
    let accounts: Vec<_> = (1..=3)
        .map(|number| add_account(&mut connection, number).id)
        .collect();
    accounts::set_removal_pending(&mut connection, path(), accounts[2], true).unwrap();
    let alias: EmailAddress = "Alias1@Example.com".parse().unwrap();
    accounts::set_addresses(&mut connection, path(), accounts[0], &[alias]).unwrap();
    let addresses = vec![
        vec![
            "user1@example.com".to_owned(),
            "alias1@example.com".to_owned(),
        ],
        vec!["user2@example.com".to_owned()],
        vec!["user3@example.com".to_owned()],
    ];
    // Every second world has one.
    let unsorted = (specs.len() % 2 == 1).then_some(1);
    if let Some(account) = unsorted {
        accounts::set_sorts_focused(&mut connection, path(), accounts[account], false).unwrap();
    }
    let mut folders = Vec::new();
    for (account, server_id, role) in FOLDERS {
        let ids = add_folders(
            &mut connection,
            accounts[*account],
            vec![remote_folder(server_id, *role)],
        );
        folders.extend(ids);
    }
    let labels = add_labels(&mut connection, &accounts);
    let mut held = Vec::new();
    for (number, spec) in specs.iter().enumerate() {
        let message = remote(number, spec);
        let applied =
            testing::add_messages(&mut connection, folders[spec.folder], vec![message.clone()]);
        held.push(Held {
            id: applied.added[0],
            folder: spec.folder,
            message,
        });
    }
    World {
        connection,
        folders,
        accounts,
        addresses,
        unsorted,
        held,
        labels,
    }
}

fn account_of(folder: usize) -> usize {
    FOLDERS[folder].0
}

fn role_of(folder: usize) -> FolderRole {
    FOLDERS[folder].2
}

fn in_scope(world: &World, held: &Held, scope: ListScope) -> bool {
    let visible = account_of(held.folder) != 2;
    let kept = !matches!(
        role_of(held.folder),
        FolderRole::DeletedItems | FolderRole::JunkEmail
    );
    match scope {
        ListScope::Folder(folder) => world.folders[held.folder] == folder,
        ListScope::AllInboxes => visible && role_of(held.folder) == FolderRole::Inbox,
        ListScope::Drafts => visible && role_of(held.folder) == FolderRole::Drafts,
        ListScope::Flagged => visible && kept && held.message.flag == FlagStatus::Flagged,
        ListScope::Label(label) => {
            let (owner, name, _) = world.labels.iter().find(|(.., id)| *id == label).unwrap();
            let has = |one: &CategoryName| one.as_str() == *name;
            visible
                && kept
                && account_of(held.folder) == *owner
                && held.message.categories.iter().any(has)
        }
    }
}

/// Whether two messages of one conversation are behind one row of `view`.
fn together(view: &ListView, left: &Held, right: &Held) -> bool {
    match view.scope {
        ListScope::Label(_) => account_of(left.folder) == account_of(right.folder),
        _ => left.folder == right.folder,
    }
}

fn selected(world: &World, held: &Held, view: &ListView) -> bool {
    let message = &held.message;
    // The Flagged favourite and a label have no tabs, so nothing is looked up for them.
    let unsorted = !matches!(view.scope, ListScope::Flagged | ListScope::Label(_))
        && world.unsorted == Some(account_of(held.folder));
    let classification = if unsorted {
        Classification::Focused
    } else {
        message.classification
    };
    if view.focus.is_some_and(|focus| classification != focus) {
        return false;
    }
    match view.filter {
        ListFilter::All => true,
        ListFilter::Unread => !message.read,
        ListFilter::Flagged => message.flag == FlagStatus::Flagged,
        ListFilter::HasFiles => message.has_attachments,
        ListFilter::ToMe => message.to.iter().chain(&message.cc).any(|mailbox| {
            world.addresses[account_of(held.folder)].contains(&mailbox.address.key())
        }),
    }
}

fn correspondent(held: &Held) -> String {
    let message = &held.message;
    let shown = if matches!(
        role_of(held.folder),
        FolderRole::SentItems | FolderRole::Drafts
    ) {
        message.to.first()
    } else {
        message.from.as_ref().or(message.sender.as_ref())
    };
    shown.map(Mailbox::sort_key).unwrap_or_default()
}

fn natural(left: &Held, right: &Held, sort: SortBy) -> Ordering {
    let newest = (right.message.received_at, right.id).cmp(&(left.message.received_at, left.id));
    match sort {
        SortBy::Date => newest,
        SortBy::From => correspondent(left).cmp(&correspondent(right)).then(newest),
        SortBy::Subject => left
            .message
            .subject
            .sort_key()
            .cmp(&right.message.subject.sort_key())
            .then(newest),
    }
}

/// The rows of `view` by the rules, as message ids, in order.
fn expected<'w>(world: &'w World, view: &ListView) -> Vec<&'w Held> {
    let chosen: Vec<&'w Held> = world
        .held
        .iter()
        .filter(|held| in_scope(world, held, view.scope) && selected(world, held, view))
        .collect();
    let mut rows: Vec<&'w Held> = if view.groups_conversations() {
        chosen
            .iter()
            .copied()
            .filter(|held| {
                !chosen.iter().any(|other| {
                    together(view, other, held)
                        && other.message.conversation.is_some()
                        && other.message.conversation == held.message.conversation
                        && (other.message.received_at, other.id)
                            > (held.message.received_at, held.id)
                })
            })
            .collect()
    } else {
        chosen
    };
    let due = |held: &Held| {
        held.message
            .flag_dates
            .map_or(i32::MAX, |dates| dates.due.epoch_days())
    };
    rows.sort_by(|left, right| {
        let first = if view.scope == ListScope::Flagged && view.sort == SortBy::Date {
            due(left).cmp(&due(right))
        } else {
            Ordering::Equal
        };
        first.then(natural(left, right, view.sort))
    });
    if view.reversed {
        rows.reverse();
    }
    rows
}

/// What the row of `head` should say about its conversation.
fn expected_conversation(world: &World, view: &ListView, head: &Held) -> ConversationSummary {
    let members: Vec<&Held> = match &head.message.conversation {
        None => vec![head],
        Some(conversation) => {
            let mut members: Vec<&Held> = world
                .held
                .iter()
                .filter(|held| {
                    together(view, held, head)
                        && in_scope(world, held, view.scope)
                        && held.message.conversation.as_ref() == Some(conversation)
                        && selected(world, held, view)
                })
                .collect();
            members.sort_by(|left, right| natural(left, right, SortBy::Date));
            members
        }
    };
    let mut seen = HashSet::new();
    let participants = members
        .iter()
        .filter_map(|held| held.message.from.clone())
        .filter(|from| {
            seen.insert(if from.address.is_empty() {
                from.name.as_str().to_lowercase()
            } else {
                from.address.key()
            })
        })
        .take(CONVERSATION_PARTICIPANTS)
        .collect();
    ConversationSummary {
        count: u32::try_from(members.len()).unwrap(),
        unread: u32::try_from(members.iter().filter(|held| !held.message.read).count()).unwrap(),
        participants,
        flagged: members
            .iter()
            .any(|held| held.message.flag == FlagStatus::Flagged),
        has_attachments: members.iter().any(|held| held.message.has_attachments),
        high_importance: members
            .iter()
            .any(|held| held.message.importance == Importance::High),
    }
}

fn view_strategy() -> impl Strategy<Value = (usize, u8, u8, Option<bool>, u8, bool, bool)> {
    (
        0..FOLDERS.len() + 7,
        0_u8..5,
        0_u8..4,
        proptest::option::of(any::<bool>()),
        0_u8..3,
        any::<bool>(),
        any::<bool>(),
    )
}

fn make_view(world: &World, choice: (usize, u8, u8, Option<bool>, u8, bool, bool)) -> ListView {
    let (scope, filter, _, focus, sort, reversed, grouped) = choice;
    let scope = match scope.checked_sub(FOLDERS.len()) {
        None => ListScope::Folder(world.folders[scope]),
        Some(0) => ListScope::AllInboxes,
        Some(1) => ListScope::Flagged,
        Some(2) => ListScope::Drafts,
        // Those of the account that is not shown have no list.
        Some(label) => ListScope::Label(world.labels[label - 3].2),
    };
    ListView {
        scope,
        filter: [
            ListFilter::All,
            ListFilter::Unread,
            ListFilter::Flagged,
            ListFilter::ToMe,
            ListFilter::HasFiles,
        ][usize::from(filter)],
        focus: focus.map(|other| {
            if other {
                Classification::Other
            } else {
                Classification::Focused
            }
        }),
        sort: [SortBy::Date, SortBy::From, SortBy::Subject][usize::from(sort)],
        reversed,
        grouping: if grouped {
            Grouping::Conversations
        } else {
            Grouping::Messages
        },
    }
}

fn ids(window: &Window) -> Vec<MessageId> {
    window.rows.iter().map(|row| row.message.id).collect()
}

fn read(world: &mut World, view: &ListView, start: &WindowStart, limit: usize) -> Window {
    window(&mut world.connection, path(), view, start, limit).unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn every_list_matches_the_rules(
        specs in proptest::collection::vec(spec(), 0..40),
        choices in proptest::collection::vec(view_strategy(), 1..6),
        limit in 1_usize..6,
        offset in 0_u32..12,
    ) {
        let mut world = world(&specs);
        for choice in choices {
            let view = make_view(&world, choice);
            let want: Vec<MessageId> = expected(&world, &view).iter().map(|held| held.id).collect();
            prop_assert_eq!(
                count(&world.connection, path(), &view).unwrap(),
                u32::try_from(want.len()).unwrap(),
                "count of {:?}", view
            );

            // Forwards from the top, row after row.
            let mut seen = Vec::new();
            let mut window = read(&mut world, &view, &WindowStart::Offset(0), limit);
            prop_assert!(!window.more_before);
            loop {
                prop_assert!(window.rows.len() <= limit);
                seen.extend(ids(&window));
                if !window.more_after {
                    break;
                }
                prop_assert_eq!(window.rows.len(), limit);
                let last = window.rows.last().unwrap().key.clone();
                window = read(&mut world, &view, &WindowStart::After(last), limit);
                prop_assert!(window.more_before);
            }
            prop_assert_eq!(&seen, &want, "forwards through {:?}", view);

            // Backwards from the bottom.
            let mut seen = Vec::new();
            let mut window = read(&mut world, &view, &WindowStart::OffsetFromEnd(0), limit);
            prop_assert!(!window.more_after);
            loop {
                let mut part = ids(&window);
                part.extend(seen);
                seen = part;
                if !window.more_before {
                    break;
                }
                let first = window.rows.first().unwrap().key.clone();
                window = read(&mut world, &view, &WindowStart::Before(first), limit);
                prop_assert!(window.more_after);
            }
            prop_assert_eq!(&seen, &want, "backwards through {:?}", view);

            // Jumps from either end.
            let at = usize::try_from(offset).unwrap();
            let window = read(&mut world, &view, &WindowStart::Offset(offset), limit);
            let slice: Vec<MessageId> = want.iter().copied().skip(at).take(limit).collect();
            prop_assert_eq!(ids(&window), slice);
            prop_assert_eq!(window.more_before, offset > 0);
            prop_assert_eq!(window.more_after, want.len() > at + limit);
            let window = read(&mut world, &view, &WindowStart::OffsetFromEnd(offset), limit);
            let end = want.len().saturating_sub(at);
            let slice: Vec<MessageId> = want[end.saturating_sub(limit)..end].to_vec();
            prop_assert_eq!(ids(&window), slice);
            prop_assert_eq!(window.more_after, offset > 0);
            prop_assert_eq!(window.more_before, end > limit);

            // What each row says.
            let all = read(&mut world, &view, &WindowStart::Offset(0), MAX_WINDOW);
            let heads = expected(&world, &view);
            for (row, head) in all.rows.iter().zip(heads) {
                prop_assert_eq!(row.key.sort(), view.sort);
                prop_assert_eq!(row.key.message(), Some(head.id));
                prop_assert_eq!(&row.message.subject, &head.message.subject);
                prop_assert_eq!(row.message.folder, world.folders[head.folder]);
                prop_assert_eq!(row.message.account, world.accounts[account_of(head.folder)]);
                if view.groups_conversations() {
                    let conversation = row.conversation.clone().unwrap();
                    prop_assert_eq!(conversation, expected_conversation(&world, &view, head));
                } else {
                    prop_assert!(row.conversation.is_none());
                }
            }
        }
    }
    #[test]
    fn every_conversation_opens_as_its_row_says(
        specs in proptest::collection::vec(spec(), 0..40),
        choices in proptest::collection::vec(view_strategy(), 1..6),
        limit in 1_usize..4,
    ) {
        let mut world = world(&specs);
        for choice in choices {
            let view = make_view(&world, choice);
            let places: Vec<ConversationPlace> = world
                .folders
                .iter()
                .map(|folder| (*folder).into())
                .chain(world.labels.iter().map(|(.., label)| ConversationPlace::Label(*label)))
                .collect();
            for place in places {
                for number in 0..5_u8 {
                    let key = ConversationKey {
                        place,
                        conversation: format!("c{number}").parse().unwrap(),
                    };
                    let mut want: Vec<&Held> = world
                        .held
                        .iter()
                        .filter(|held| {
                            view.groups_conversations()
                                && view.scope.place(world.folders[held.folder]) == place
                                && held.message.conversation.as_ref() == Some(&key.conversation)
                                && in_scope(&world, held, view.scope)
                                && selected(&world, held, &view)
                        })
                        .collect();
                    want.sort_by(|left, right| natural(left, right, SortBy::Date));
                    if view.reversed {
                        want.reverse();
                    }
                    let want: Vec<(MessageId, bool)> = want
                        .iter()
                        .map(|held| {
                            let own = held.message.from.as_ref().is_some_and(|from| {
                                world.addresses[account_of(held.folder)].contains(&from.address.key())
                            });
                            (held.id, own)
                        })
                        .collect();
                    let mut seen = Vec::new();
                    let mut start = WindowStart::Offset(0);
                    loop {
                        let window = conversation_window(
                            &mut world.connection, path(), &view, &key, &start, limit,
                        )
                        .unwrap();
                        prop_assert!(window.rows.len() <= limit);
                        prop_assert_eq!(window.more_before, start != WindowStart::Offset(0));
                        seen.extend(window.rows.iter().map(|row| (row.message.id, row.own)));
                        if !window.more_after {
                            break;
                        }
                        start = WindowStart::After(window.rows.last().unwrap().key.clone());
                    }
                    prop_assert_eq!(seen, want, "{:?} of {:?}", key, view);
                }
            }
            // The row's own message is among them, and the row counts them all.
            for row in read(&mut world, &view, &WindowStart::Offset(0), MAX_WINDOW).rows {
                let Some(conversation) = row.message.conversation.clone() else {
                    continue;
                };
                let key = ConversationKey { place: view.scope.place(row.message.folder), conversation };
                let start = WindowStart::Offset(0);
                let opened = conversation_window(
                    &mut world.connection, path(), &view, &key, &start, MAX_WINDOW,
                )
                .unwrap();
                if let Some(summary) = row.conversation {
                    prop_assert_eq!(u32::try_from(opened.rows.len()).unwrap(), summary.count);
                    prop_assert!(opened.rows.iter().any(|one| one.message == row.message));
                } else {
                    prop_assert_eq!(opened, ConversationWindow::default());
                }
            }
        }
    }

    #[test]
    fn messages_name_the_conversations_they_are_in(
        specs in proptest::collection::vec(spec(), 0..30),
        chosen in proptest::collection::vec(0_usize..32, 0..12),
    ) {
        let world = world(&specs);
        let gone = MessageId::from_raw(1_000).unwrap();
        let ids: Vec<MessageId> = chosen
            .iter()
            .map(|index| world.held.get(*index).map_or(gone, |held| held.id))
            .collect();
        let want: BTreeSet<ConversationKey> = world
            .held
            .iter()
            .filter(|held| ids.contains(&held.id))
            .filter_map(|held| {
                Some(ConversationKey {
                    place: world.folders[held.folder].into(),
                    conversation: held.message.conversation.clone()?,
                })
            })
            .collect();
        let found = conversations_of(&world.connection, path(), ListScope::AllInboxes, &ids).unwrap();
        prop_assert_eq!(found, want.into_iter().collect::<Vec<_>>());
    }
}

#[test]
fn a_conversation_window_is_checked_like_a_list_window() {
    let mut world = world(&[]);
    let view = ListView::new(ListScope::Folder(world.folders[0]));
    let key = ConversationKey {
        place: world.folders[0].into(),
        conversation: "c1".parse().unwrap(),
    };
    let mut open = |view: &ListView, start: &WindowStart, limit| {
        conversation_window(&mut world.connection, path(), view, &key, start, limit)
    };
    let error = open(&view, &WindowStart::Offset(0), MAX_WINDOW + 1).unwrap_err();
    assert!(
        matches!(error, StoreError::WindowTooLarge { .. }),
        "{error:?}"
    );
    let other = WindowStart::After(plans::key(SortBy::Subject, "", 1, 1));
    let error = open(&view, &other, 1).unwrap_err();
    assert!(
        matches!(error, StoreError::RowKeyMismatch { .. }),
        "{error:?}"
    );
    let gone = ListView::new(ListScope::Folder(FolderId::from_raw(999).unwrap()));
    let error = open(&gone, &WindowStart::Offset(0), 1).unwrap_err();
    assert!(
        matches!(error, StoreError::FolderNotFound { .. }),
        "{error:?}"
    );
}

/// Under a label a conversation is told by messages that lost it, too: its row may still be there.
#[test]
fn a_labels_conversations_are_named_whatever_a_message_has() {
    let mut specs = Vec::new();
    for (folder, labels) in [(0, 1), (1, 0), (4, 1)] {
        specs.push(Spec {
            folder,
            received_at: 1,
            conversation: Some(1),
            from: None,
            to: Vec::new(),
            cc: Vec::new(),
            subject: 0,
            read: false,
            flag: 0,
            due: None,
            importance: 1,
            has_attachments: false,
            other: false,
            size: None,
            labels,
        });
    }
    let world = world(&specs);
    let label = world.labels[0].2;
    let ids: Vec<MessageId> = world.held[..2].iter().map(|held| held.id).collect();
    let found = conversations_of(&world.connection, path(), ListScope::Label(label), &ids).unwrap();
    let key = ConversationKey {
        place: ConversationPlace::Label(label),
        conversation: "c1".parse().unwrap(),
    };
    assert_eq!(found, [key]);
}

#[test]
fn a_label_that_is_gone_or_not_shown_has_no_list() {
    let mut world = world(&[]);
    let hidden = world
        .labels
        .iter()
        .find(|(owner, ..)| *owner == 2)
        .unwrap()
        .2;
    for label in [LabelId::from_raw(999).unwrap(), hidden] {
        let view = ListView::new(ListScope::Label(label));
        for error in [
            window(
                &mut world.connection,
                path(),
                &view,
                &WindowStart::Offset(0),
                1,
            )
            .unwrap_err(),
            count(&world.connection, path(), &view).unwrap_err(),
        ] {
            assert!(
                matches!(error, StoreError::LabelNotFound { id } if id == label),
                "{error:?}"
            );
        }
    }
}
