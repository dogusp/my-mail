//! News of a whole mailbox (Gmail's way), through the seam's own words: a made-up mailbox with labels, and a holder that does
//! what [`PageOf::Mailbox`] and [`MessageNews`] say and nothing else. Whatever happens in between, and whatever the lists
//! leave out, nothing that is there is ever removed, and in the end both agree.

// Test helpers outside `#[test]` functions fail by panicking, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{
    AccountId, Capabilities, CategoryName, Classification, DeltaCursor, DeltaLink, FlagStatus,
    Folder, FolderId, FolderName, FolderRole, Importance, Marks, Place, Preview, References,
    RemoteMessage, ServerId, Subject, SyncScope, Timestamp,
};
use my_mail_provider::{MessageNews, NewsPage, PageOf, Placed, Whereabouts};
use proptest::prelude::*;

const PAGE: usize = 3;

fn id(number: u32) -> ServerId {
    format!("m{number}").parse().unwrap()
}

fn marks(bits: u8) -> Marks {
    let on = |bit: u8| bits & (1 << bit) != 0;
    Marks {
        places: Place::ALL
            .into_iter()
            .zip(0..)
            .filter_map(|(place, bit)| on(bit).then_some(place))
            .collect(),
        unread: on(5),
        flagged: on(6),
        categories: on(7)
            .then(|| CategoryName::new("Trip").unwrap())
            .into_iter()
            .collect(),
    }
}

fn without(all: &Marks, others: &Marks) -> Marks {
    let mut all = all.clone();
    all.take(others);
    all
}

/// The marks of a whole message.
fn marks_of(whole: &Placed) -> Marks {
    let Some(Whereabouts::Places(places)) = whole.place else {
        panic!("a mailbox with labels always says where a message is");
    };
    Marks {
        places,
        unread: !whole.message.read,
        flagged: whole.message.flag == FlagStatus::Flagged,
        categories: whole.message.categories.clone(),
    }
}

enum Happened {
    Came(ServerId),
    Went(ServerId),
    Marked(ServerId, Marks, Marks),
}

/// The server.
#[derive(Default)]
struct Mailbox {
    messages: BTreeMap<ServerId, Marks>,
    history: Vec<Happened>,
    /// The history before this is forgotten.
    forgotten: usize,
    /// What the lists of a full round leave out though it is there, and whose marks they say none of.
    left_out: BTreeSet<ServerId>,
    unmarked: BTreeSet<ServerId>,
    next: u32,
}

/// The server's "start over".
#[derive(Debug)]
struct Expired;

impl Mailbox {
    fn whole(&self, id: &ServerId) -> Option<Placed> {
        let marks = self.messages.get(id)?;
        Some(Placed {
            message: RemoteMessage {
                server_id: id.clone(),
                conversation: None,
                from: None,
                sender: None,
                to: Vec::new(),
                cc: Vec::new(),
                subject: Subject::new(""),
                preview: Preview::new(""),
                received_at: Timestamp::from_unix_millis(0),
                sent_at: None,
                read: !marks.unread,
                draft: marks.places.contains(Place::Drafts),
                flag: if marks.flagged {
                    FlagStatus::Flagged
                } else {
                    FlagStatus::NotFlagged
                },
                flag_dates: None,
                categories: marks.categories.clone(),
                importance: Importance::Normal,
                has_attachments: false,
                meeting: None,
                classification: Classification::Focused,
                size: None,
                protection: None,
            },
            place: Some(Whereabouts::Places(marks.places)),
            internet_id: None,
            references: References::default(),
        })
    }

    /// The cursor's text is `list <history> <last id>` within a full round, else `history <place>`.
    fn page(&self, of: PageOf<'_>, cursor: Option<&DeltaCursor>) -> Result<NewsPage, Expired> {
        assert_eq!(of, PageOf::Mailbox);
        let link = |text: String| text.parse::<DeltaLink>().unwrap();
        let start = format!("list/{}/", self.history.len());
        let text = cursor.map_or(start.as_str(), |cursor| cursor.link().as_str());
        let mut parts = text.split('/');
        let kind = parts.next().unwrap();
        let from: usize = parts.next().unwrap().parse().unwrap();
        if kind == "history" {
            if from < self.forgotten {
                return Err(Expired);
            }
            let to = (from + PAGE).min(self.history.len());
            let news = self.history[from..to]
                .iter()
                .filter_map(|happened| {
                    Some(match happened {
                        // Gone again by now: a later page says so.
                        Happened::Came(id) => MessageNews::Whole(Box::new(self.whole(id)?)),
                        Happened::Went(id) => MessageNews::Removed(id.clone()),
                        Happened::Marked(id, on, off) => MessageNews::Marked {
                            id: id.clone(),
                            on: on.clone(),
                            off: off.clone(),
                        },
                    })
                })
                .collect();
            let next = link(format!("history/{to}"));
            let cursor = if to < self.history.len() {
                DeltaCursor::Next(next)
            } else {
                DeltaCursor::Done(next)
            };
            return Ok(NewsPage {
                news,
                cursor,
                is_live: false,
            });
        }
        let last = parts.next().unwrap();
        let listed: Vec<&ServerId> = self
            .messages
            .keys()
            .filter(|id| id.as_str() > last && !self.left_out.contains(id))
            .take(PAGE)
            .collect();
        let cursor = match listed.last() {
            Some(last) => DeltaCursor::Next(link(format!("list/{from}/{}", last.as_str()))),
            // From before the lists were read.
            None => DeltaCursor::Done(link(format!("history/{from}"))),
        };
        let news = listed
            .into_iter()
            .map(|id| MessageNews::Listed {
                id: id.clone(),
                marks: if self.unmarked.contains(id) {
                    Marks::default()
                } else {
                    self.messages[id].clone()
                },
            })
            .collect();
        Ok(NewsPage {
            news,
            cursor,
            is_live: false,
        })
    }
}

/// What a store does with the news.
#[derive(Default)]
struct Holder {
    held: BTreeMap<ServerId, Marks>,
    cursor: Option<DeltaCursor>,
    /// The open full round, and what it did not leave in doubt.
    seen: Option<BTreeSet<ServerId>>,
}

impl Holder {
    fn fetch(&mut self, server: &Mailbox, id: ServerId) {
        match server.whole(&id) {
            Some(placed) => self.held.insert(id, marks_of(&placed)),
            None => self.held.remove(&id),
        };
    }

    /// Reads and keeps one page. Whether the round is over.
    fn read(&mut self, server: &Mailbox) -> bool {
        let Ok(page) = server.page(PageOf::Mailbox, self.cursor.as_ref()) else {
            // What is held stays.
            self.cursor = None;
            self.seen = None;
            return false;
        };
        if self.cursor.is_none() {
            self.seen = Some(BTreeSet::new());
        }
        for news in page.news {
            let (id, sure) = match news {
                MessageNews::Whole(placed) => {
                    let id = placed.message.server_id.clone();
                    self.held.insert(id.clone(), marks_of(&placed));
                    (id, true)
                }
                MessageNews::Removed(id) => {
                    self.held.remove(&id);
                    (id, true)
                }
                MessageNews::Marked { id, on, off } => {
                    match self.held.get_mut(&id) {
                        Some(marks) => {
                            marks.put(&on);
                            marks.take(&off);
                        }
                        None => self.fetch(server, id.clone()),
                    }
                    (id, true)
                }
                MessageNews::Listed { id, marks } => {
                    let sure = if let Some(held) = self.held.get_mut(&id) {
                        let sure = marks.has_all(held);
                        held.put(&marks);
                        sure
                    } else {
                        self.fetch(server, id.clone());
                        true
                    };
                    (id, sure)
                }
                MessageNews::Fetch(id) => {
                    self.fetch(server, id.clone());
                    (id, true)
                }
                MessageNews::Part { .. } => panic!("this mailbox says no parts"),
            };
            if let (true, Some(seen)) = (sure, &mut self.seen) {
                seen.insert(id);
            }
        }
        let is_done = page.cursor.is_done();
        self.cursor = Some(page.cursor);
        if is_done && let Some(seen) = self.seen.take() {
            // In doubt: the server is asked about each, and nothing else removes one.
            let doubtful: Vec<ServerId> = self
                .held
                .keys()
                .filter(|id| !seen.contains(*id))
                .cloned()
                .collect();
            for id in doubtful {
                self.fetch(server, id);
            }
        }
        is_done
    }
}

#[derive(Debug, Clone)]
enum Step {
    Come(u8),
    Go(u32),
    Mark(u32, u8),
    /// The history is forgotten, and the next lists leave these out, or their marks.
    Forget(Vec<u32>, Vec<u32>),
    Read,
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let few = || prop::collection::vec(0..20_u32, 0..4);
    let step = prop_oneof![
        3 => any::<u8>().prop_map(Step::Come),
        1 => (0..20_u32).prop_map(Step::Go),
        3 => (0..20_u32, any::<u8>()).prop_map(|(id, bits)| Step::Mark(id, bits)),
        1 => (few(), few()).prop_map(|(out, unmarked)| Step::Forget(out, unmarked)),
        5 => Just(Step::Read),
    ];
    prop::collection::vec(step, 0..80)
}

proptest! {
    #[test]
    fn both_agree_in_the_end_and_nothing_is_lost(steps in steps()) {
        let mut server = Mailbox::default();
        let mut holder = Holder::default();
        for step in steps {
            match step {
                Step::Come(bits) => {
                    let id = id(server.next);
                    server.next += 1;
                    server.messages.insert(id.clone(), marks(bits));
                    server.history.push(Happened::Came(id));
                }
                Step::Go(number) => {
                    if server.messages.remove(&id(number)).is_some() {
                        server.history.push(Happened::Went(id(number)));
                    }
                }
                Step::Mark(number, bits) => {
                    if let Some(had) = server.messages.get_mut(&id(number)) {
                        let (now, before) = (marks(bits), had.clone());
                        had.clone_from(&now);
                        let (on, off) = (without(&now, &before), without(&before, &now));
                        server.history.push(Happened::Marked(id(number), on, off));
                    }
                }
                Step::Forget(left_out, unmarked) => {
                    // Something always happens first, so every cursor there is expires, and the next lists are read with
                    // these gaps.
                    server.history.push(Happened::Went(id(u32::MAX)));
                    server.forgotten = server.history.len();
                    server.left_out = left_out.into_iter().map(id).collect();
                    server.unmarked = unmarked.into_iter().map(id).collect();
                }
                Step::Read => {
                    let there: Vec<ServerId> = holder
                        .held
                        .keys()
                        .filter(|id| server.messages.contains_key(*id))
                        .cloned()
                        .collect();
                    holder.read(&server);
                    for id in there {
                        prop_assert!(holder.held.contains_key(&id), "{id:?} was lost");
                    }
                }
            }
        }
        // A round begun now, and one more for what the last was too early for.
        let mut rounds = 0;
        for _ in 0..1_000 {
            rounds += usize::from(holder.read(&server));
            if rounds == 2 {
                break;
            }
        }
        prop_assert_eq!(rounds, 2);
        for (id, marks) in &server.messages {
            match holder.held.get(id) {
                Some(held) => {
                    prop_assert!(marks.has_all(held), "{:?} has a mark it lost", id);
                    let is_whole = held.has_all(marks) || server.unmarked.contains(id);
                    prop_assert!(is_whole, "{:?} lacks a mark", id);
                }
                // A list that lacks a new message, or a new mark as above: only the adapter can notice, by reading it again.
                None => prop_assert!(server.left_out.contains(id), "{:?} never came", id),
            }
        }
        prop_assert!(holder.held.keys().all(|id| server.messages.contains_key(id)));
    }
}

#[test]
fn a_message_is_in_the_folder_the_lists_show_it_in() {
    let folder = |server_id: ServerId, role| Folder {
        id: FolderId::from_raw(1).unwrap(),
        account: AccountId::random(),
        server_id,
        parent: None,
        name: FolderName::new("Folder"),
        role,
        unread: 0,
        total: 0,
        hidden: false,
    };
    let (inbox, sent) = (
        folder(id(1), FolderRole::Inbox),
        folder(id(2), FolderRole::SentItems),
    );
    let own = Whereabouts::Places([Place::Sent, Place::Inbox].into_iter().collect());
    assert!(own.is_in(&inbox) && !own.is_in(&sent));
    let named = Whereabouts::Folder(id(2));
    assert!(named.is_in(&sent) && !named.is_in(&inbox));
}

#[test]
fn only_gmail_is_followed_by_mailbox() {
    assert_eq!(Capabilities::GMAIL.sync_scope, SyncScope::Mailbox);
    assert_eq!(Capabilities::MICROSOFT.sync_scope, SyncScope::Folder);
    assert_eq!(Capabilities::IMAP.sync_scope, SyncScope::Folder);
}
