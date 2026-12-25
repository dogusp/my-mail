//! Made-up servers, and what the core does between them and the store.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{
    AccountId, ContactCall, ContactCard, ContactEmail, ContactField, ContactId, ContactLabel,
    ContactNews, ContactOutcome, ContactPlaceRecord, ContactRecord, ContactRights, ContactSaved,
    ContactWish, ContactWork, GroupKey, GroupMember, GroupRecord, Kept, Member, NewItemKey,
    PersonName, RemoteId, Seen, StoredContact, Timestamp,
};

use super::super::shown::{Touched, work_out};
use super::super::*;
use crate::db::Db;
use crate::testing::add_account;
use crate::{AskedItem, ItemCall, ItemEnd, ItemOutcome, ItemsAdded, NewItemChange, Store};

/// Longer than a list lags behind.
pub(super) const LATER: i64 = 2 * 3_600_000;
/// A list has so much of a note.
const NOTE: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// As Microsoft: two folders, groups are names on each contact, no stars, long notes are cut in lists.
    Names,
    /// As Google: groups have ids and stand on each contact, stars, ids that change, and lists that lag behind.
    Items,
    /// As a `CardDAV` server: a group is a card that names its members, and everything is listed each time.
    Files,
}

/// Somebody at a server.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Somebody {
    pub(super) place: usize,
    pub(super) name: String,
    pub(super) emails: Vec<String>,
    pub(super) notes: String,
    /// Names, or ids.
    pub(super) groups: BTreeSet<String>,
    pub(super) star: bool,
    pub(super) written: i64,
    /// Ids it had before.
    pub(super) earlier: Vec<String>,
    /// The fields somebody else wrote last.
    pub(super) foreign: BTreeSet<ContactField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Board {
    pub(super) name: String,
    /// The uids of its members, where it names them.
    pub(super) members: BTreeSet<String>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct There {
    pub(super) people: BTreeMap<String, Somebody>,
    pub(super) boards: BTreeMap<String, Board>,
}

pub(super) struct Server {
    pub(super) kind: Kind,
    pub(super) places: Vec<&'static str>,
    pub(super) there: There,
    /// How it was after each change, and what the change was about.
    log: Vec<(String, There)>,
    pub(super) clock: i64,
    next: u32,
    /// What was made under a key, by the key.
    made: BTreeMap<String, String>,
    /// What each call came to that arrived: the second time it is the same one.
    arrived: BTreeMap<String, ContactOutcome>,
    /// Who was made here while the answer to that is still awaited: until then the user can have them twice, and change both.
    twice: BTreeSet<String>,
    /// Every other id it gave somebody, in order, also of those who are gone since.
    renamed: Vec<(String, String)>,
    /// Whether joining a group is a change that has a time.
    pub(super) dates_groups: bool,
}

pub(super) fn id(text: &str) -> RemoteId {
    text.parse().unwrap()
}

pub(super) fn moment(at: i64) -> Timestamp {
    Timestamp::from_unix_millis(at)
}

pub(super) fn email(address: &str) -> ContactEmail {
    ContactEmail {
        address: address.to_owned(),
        label: ContactLabel::Other,
        is_preferred: false,
    }
}

pub(super) fn card(name: &str, emails: &[String], notes: &str) -> ContactCard {
    let (given, family) = name.split_once(' ').unwrap_or((name, ""));
    ContactCard {
        name: PersonName {
            given: given.to_owned(),
            family: family.to_owned(),
            ..PersonName::default()
        },
        emails: emails.iter().map(|address| email(address)).collect(),
        notes: notes.to_owned(),
        ..ContactCard::default()
    }
}

impl Somebody {
    pub(super) fn new(place: usize, name: &str, emails: &[&str]) -> Self {
        Self {
            place,
            name: name.to_owned(),
            emails: emails.iter().map(|one| (*one).to_owned()).collect(),
            foreign: ContactField::ALL.into(),
            ..Self::default()
        }
    }

    fn card(&self) -> ContactCard {
        card(&self.name, &self.emails, &self.notes)
    }

    fn wish(&mut self, wish: &ContactWish) {
        let after = self.card().with(wish);
        self.name = after.name.full();
        self.emails = after
            .emails
            .into_iter()
            .map(|email| email.address)
            .collect();
        self.notes = after.notes;
    }
}

fn saved(news: Vec<ContactNews>) -> ContactOutcome {
    ContactOutcome::Done(ContactSaved {
        news,
        is_as_wished: true,
        missing: Vec::new(),
    })
}

fn stored(call: &ItemCall) -> String {
    let ItemCall::Contact(call) = call else {
        panic!("{call:?}")
    };
    call.to_stored().unwrap()
}

impl Server {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            kind,
            places: if kind == Kind::Names {
                vec!["main", "other"]
            } else {
                vec!["main"]
            },
            there: There::default(),
            log: vec![(String::new(), There::default())],
            clock: 1,
            next: 0,
            made: BTreeMap::new(),
            arrived: BTreeMap::new(),
            twice: BTreeSet::new(),
            renamed: Vec::new(),
            dates_groups: true,
        }
    }

    fn note(&mut self, what: &str) {
        self.log.push((what.to_owned(), self.there.clone()));
    }

    fn uid(&self, id: &str) -> Option<String> {
        (self.kind == Kind::Files).then(|| format!("uid-{id}"))
    }

    fn record(&self, id: &str, one: &Somebody, is_list: bool) -> StoredContact {
        let is_cut = is_list && self.kind == Kind::Names && one.notes.len() > NOTE;
        let mut card = one.card();
        if is_cut {
            card.notes.truncate(NOTE);
        }
        let kept = serde_json::to_string(&(&one.name, &one.emails, &card.notes, is_cut)).unwrap();
        let groups = one.groups.iter();
        StoredContact {
            contact: ContactRecord {
                id: self::id(id),
                uid: self.uid(id),
                shown_name: card.shown_name(),
                card,
                groups: groups
                    .map(|group| match self.kind {
                        Kind::Items => GroupKey::Item(self::id(group)),
                        Kind::Names | Kind::Files => GroupKey::Name(group.clone()),
                    })
                    .collect(),
                is_favourite: one.star,
                in_part: if is_cut {
                    vec![ContactField::Notes]
                } else {
                    Vec::new()
                },
                more: Vec::new(),
                written_at: (self.kind == Kind::Items).then(|| moment(one.written)),
            },
            kept: Kept::new(kept),
        }
    }

    fn person_news(&self, id: &str, one: &Somebody, is_list: bool) -> Vec<ContactNews> {
        let earlier = one.earlier.iter().map(|from| ContactNews::Renamed {
            from: self::id(from),
            to: self::id(id),
        });
        let mut news: Vec<_> = earlier.collect();
        news.push(ContactNews::Contact(Box::new(
            self.record(id, one, is_list),
        )));
        news
    }

    fn board(&self, id: &str, board: &Board) -> GroupRecord {
        GroupRecord {
            id: self::id(id),
            name: board.name.clone(),
            members: (self.kind == Kind::Files).then(|| {
                let members = board.members.iter().cloned();
                members.map(GroupMember::Contact).collect()
            }),
        }
    }

    fn news(&self, there: &There, name: &str, is_list: bool) -> Vec<ContactNews> {
        if let Some(one) = there.people.get(name) {
            return self.person_news(name, one, is_list);
        }
        if let Some(board) = there.boards.get(name) {
            return vec![ContactNews::Group(Box::new(self.board(name, board)))];
        }
        vec![ContactNews::Removed(id(name))]
    }

    // ----- Somebody else -----

    fn name(&mut self) -> String {
        self.next += 1;
        format!("c{}", self.next)
    }

    pub(super) fn add(&mut self, one: Somebody) -> String {
        let name = self.name();
        self.clock += 1;
        self.there.people.insert(
            name.clone(),
            Somebody {
                written: self.clock,
                ..one
            },
        );
        self.note(&name);
        name
    }

    pub(super) fn change(&mut self, name: &str, change: impl FnOnce(&mut Somebody)) {
        self.clock += 1;
        let one = self.there.people.get_mut(name).unwrap();
        let before = one.card();
        change(one);
        one.written = self.clock;
        one.foreign.extend(before.differences(&one.card()));
        self.note(name);
    }

    pub(super) fn delete(&mut self, name: &str) {
        self.there.people.remove(name);
        if let Some(board) = self.there.boards.remove(name) {
            drop(board);
            for (id, one) in &mut self.there.people {
                if one.groups.remove(name) {
                    let _ = id;
                }
            }
        }
        self.note(name);
    }

    pub(super) fn add_board(&mut self, name: &str) -> String {
        let id = self.name();
        self.there.boards.insert(
            id.clone(),
            Board {
                name: name.to_owned(),
                members: BTreeSet::new(),
            },
        );
        self.note(&id);
        id
    }

    pub(super) fn rename_board(&mut self, id: &str, name: &str) {
        name.clone_into(&mut self.there.boards.get_mut(id).unwrap().name);
        self.note(id);
    }

    /// Somebody joins or leaves a group: by its name, or by its id.
    pub(super) fn regroup(&mut self, person: &str, group: &str, joins: bool, is_foreign: bool) {
        self.clock += 1;
        if self.kind == Kind::Files {
            let uid = format!("uid-{person}");
            let Some(board) = self.there.boards.get_mut(group) else {
                return;
            };
            if joins {
                board.members.insert(uid);
            } else {
                board.members.remove(&uid);
            }
            self.note(group);
            return;
        }
        let one = self.there.people.get_mut(person).unwrap();
        if joins {
            one.groups.insert(group.to_owned());
        } else {
            one.groups.remove(group);
        }
        if self.dates_groups {
            one.written = self.clock;
        }
        let _ = is_foreign;
        self.note(person);
    }

    /// The server gives somebody another id.
    pub(super) fn rename(&mut self, name: &str) -> String {
        let to = self.name();
        self.clock += 1;
        let mut one = self.there.people.remove(name).unwrap();
        one.earlier.push(name.to_owned());
        self.renamed.push((name.to_owned(), to.clone()));
        one.written = self.clock;
        self.there.people.insert(to.clone(), one);
        self.note(&to);
        to
    }

    // ----- What it says -----

    /// A round, of so many entries. A cursor is `f<change>:<place>` in a reading from the start and `d<change>` after it. `lag` is how
    /// many changes a list does not know yet.
    pub(super) fn round(
        &self,
        place: usize,
        cursor: Option<&str>,
        size: usize,
        lag: usize,
    ) -> ContactPage {
        let last = self.log.len() - 1;
        let lag = if self.kind == Kind::Items { lag } else { 0 };
        let changes = cursor.and_then(|cursor| cursor.strip_prefix('d'));
        if let (Some(since), false) = (changes, self.kind == Kind::Files) {
            let since: usize = since.parse().unwrap();
            let until = last.saturating_sub(lag).max(since);
            let there = &self.log[until].1;
            let names: BTreeSet<_> = self.log[since + 1..=until]
                .iter()
                .map(|(name, _)| name.clone())
                .collect();
            let mut news = self.all_boards(there);
            for name in names {
                if self.kind == Kind::Items && there.boards.contains_key(&name) {
                    continue;
                }
                // Another folder says that it is gone from there.
                let is_here = there.people.get(&name).is_none_or(|one| one.place == place);
                if is_here {
                    news.extend(self.news(there, &name, true));
                } else {
                    news.push(ContactNews::Removed(id(&name)));
                }
            }
            return page(news, format!("d{until}"), false, false);
        }
        let begun = cursor.and_then(|cursor| cursor.strip_prefix('f'));
        let (seq, from) = begun.map_or_else(
            || (last.saturating_sub(lag), 0),
            |begun| {
                let (seq, from) = begun.split_once(':').unwrap();
                (seq.parse().unwrap(), from.parse::<usize>().unwrap())
            },
        );
        let there = &self.log[seq].1;
        let people = there.people.iter().filter(|(_, one)| one.place == place);
        let mut names: Vec<_> = people.map(|(name, _)| name).collect();
        if self.kind == Kind::Files {
            names.extend(there.boards.keys());
        }
        let part: Vec<_> = names.iter().skip(from).take(size).collect();
        let mut news = self.all_boards(there);
        for name in &part {
            news.extend(self.news(there, name, true));
        }
        let until = from + part.len();
        let has_more = until < names.len();
        let cursor = if has_more {
            format!("f{seq}:{until}")
        } else {
            format!("d{seq}")
        };
        ContactPage {
            is_full: true,
            begins: from == 0,
            ..page(news, cursor, true, has_more)
        }
    }

    fn all_boards(&self, there: &There) -> Vec<ContactNews> {
        if self.kind != Kind::Items {
            return Vec::new();
        }
        let boards = there.boards.iter();
        vec![ContactNews::AllGroups(
            boards.map(|(id, board)| self.board(id, board)).collect(),
        )]
    }

    /// One contact by itself, whole; also by an id it had.
    pub(super) fn read(&self, name: &str) -> ContactNews {
        let known = self.there.people.get_key_value(name).or_else(|| {
            let mut all = self.there.people.iter();
            all.find(|(_, one)| one.earlier.iter().any(|from| from == name))
        });
        known.map_or_else(
            || ContactNews::Removed(id(name)),
            |(id, one)| ContactNews::Contact(Box::new(self.record(id, one, false))),
        )
    }

    // ----- What is asked of it -----

    pub(super) fn has_arrived(&self, asked: &AskedItem) -> bool {
        self.has_done(&asked.call)
    }

    fn has_done(&self, call: &ItemCall) -> bool {
        self.arrived.contains_key(&stored(call))
    }

    /// The text of a call, with everybody by the last id they had, whoever deleted them after that.
    fn as_named_now(&self, call: &ItemCall) -> String {
        let mut text = stored(call);
        for (earlier, now) in &self.renamed {
            text = text.replace(&format!("\"{earlier}\""), &format!("\"{now}\""));
        }
        text
    }

    pub(super) fn call(&mut self, asked: &AskedItem) -> ContactOutcome {
        let ItemCall::Contact(call) = &asked.call else {
            panic!("{:?}", asked.call)
        };
        assert_eq!(asked.kept.is_some(), call.work.seen().is_some());
        let text = call.to_stored().unwrap();
        assert!(!text.contains("\"new:"), "the server gives no such id");
        if let Some(outcome) = self.arrived.get(&text) {
            let outcome = outcome.clone();
            // What it says now, not what it said then.
            return match outcome {
                ContactOutcome::Done(saved) => {
                    let names: BTreeSet<_> = saved.news.iter().map(name_of).collect();
                    let news = names
                        .iter()
                        .flat_map(|name| self.news(&self.there, name, false));
                    ContactOutcome::Done(ContactSaved {
                        news: news.collect(),
                        ..saved
                    })
                }
                other => other,
            };
        }
        self.clock += 1;
        let outcome = self.work(&call.work, call, asked.kept.as_ref());
        // One that changed nothing is looked at anew.
        if matches!(outcome, ContactOutcome::Done(_)) {
            self.arrived.insert(text, outcome.clone());
        }
        outcome
    }

    fn group_name(&self, key: &GroupKey) -> String {
        match key {
            GroupKey::Item(id) => {
                assert_ne!(self.kind, Kind::Names);
                id.as_str().to_owned()
            }
            GroupKey::Name(name) => {
                assert_eq!(self.kind, Kind::Names);
                name.clone()
            }
        }
    }

    fn work(
        &mut self,
        work: &ContactWork,
        call: &ContactCall,
        kept: Option<&Kept>,
    ) -> ContactOutcome {
        match work {
            ContactWork::Create { key, card, groups } => {
                let place = self
                    .places
                    .iter()
                    .position(|one| *one == call.place.as_str());
                let one = Somebody {
                    place: place.unwrap(),
                    name: card.name.full(),
                    emails: card.emails.iter().map(|one| one.address.clone()).collect(),
                    notes: card.notes.clone(),
                    ..Somebody::default()
                };
                let name = self.add(one);
                assert!(
                    self.made.insert(key.id(), name.clone()).is_none(),
                    "made twice"
                );
                for group in groups {
                    let group = self.group_name(group);
                    if self.kind != Kind::Items || self.there.boards.contains_key(&group) {
                        self.regroup(&name, &group, true, false);
                    }
                }
                saved(self.news(&self.there, &name, false))
            }
            ContactWork::Change { id, wish } => {
                let name = id.as_str();
                let Some(now) = self.there.people.get(name).cloned() else {
                    return ContactOutcome::Gone;
                };
                let (is_cut, seen, unseen) = seen(kept.unwrap());
                assert!(!is_cut || wish.notes.is_none(), "a part was changed");
                let mut fields = wish.in_the_way(&seen, &now.card());
                let left = wish.beyond(&now.card()).fields();
                fields.extend(left.into_iter().filter(|field| unseen.contains(field)));
                fields.sort_unstable();
                fields.dedup();
                fields.retain(|field| !(is_cut && *field == ContactField::Notes));
                if !fields.is_empty() {
                    assert!(
                        fields.iter().any(|field| now.foreign.contains(field)),
                        "our own change is in the way"
                    );
                    let news = self.news(&self.there, name, false);
                    return ContactOutcome::ChangedElsewhere { news, fields };
                }
                self.change(name, |one| one.wish(wish));
                let one = self.there.people.get_mut(name).unwrap();
                // Whoever changed the other one of the two has not seen this.
                let is_twice = one.earlier.iter().any(|name| self.twice.contains(name));
                if !is_twice && !self.twice.contains(name) {
                    one.foreign.retain(|field| !wish.fields().contains(field));
                }
                saved(self.news(&self.there, name, false))
            }
            ContactWork::Delete { id } => {
                let name = id.as_str();
                let Some(now) = self.there.people.get(name).cloned() else {
                    // Only where ids change by themselves nobody can say whether it is gone.
                    if self.kind != Kind::Items {
                        return saved(vec![ContactNews::Removed(id.clone())]);
                    }
                    return ContactOutcome::Gone;
                };
                let (is_cut, seen, unseen) = seen(kept.unwrap());
                let mut fields = seen.differences(&now.card());
                fields.extend(unseen);
                fields.sort_unstable();
                fields.dedup();
                fields.retain(|field| !(is_cut && *field == ContactField::Notes));
                if !fields.is_empty() {
                    assert!(
                        fields.iter().any(|field| now.foreign.contains(field)),
                        "our own change is in the way"
                    );
                    let news = self.news(&self.there, name, false);
                    return ContactOutcome::ChangedElsewhere { news, fields };
                }
                self.delete(name);
                saved(vec![ContactNews::Removed(id.clone())])
            }
            ContactWork::Favourite { id, is_favourite } => {
                assert_eq!(self.kind, Kind::Items);
                let Some(one) = self.there.people.get_mut(id.as_str()) else {
                    return ContactOutcome::Gone;
                };
                one.star = *is_favourite;
                self.note(id.as_str());
                saved(vec![ContactNews::Favourite {
                    id: id.clone(),
                    is_favourite: *is_favourite,
                }])
            }
            _ => self.group_work(work),
        }
    }

    fn group_work(&mut self, work: &ContactWork) -> ContactOutcome {
        match work {
            ContactWork::CreateGroup { key, name, members } => {
                let there = self.there.boards.iter();
                let known = there
                    .filter(|_| self.kind == Kind::Items)
                    .find(|(_, board)| board.name == *name)
                    .map(|(id, _)| id.clone());
                let board = known.unwrap_or_else(|| self.add_board(name));
                self.made.insert(key.id(), board.clone());
                let mut outcome = self.members(&GroupKey::Item(id(&board)), members, &[]);
                if let ContactOutcome::Done(saved) = &mut outcome {
                    let group = self.news(&self.there, &board, false);
                    saved.news.splice(0..0, group);
                }
                outcome
            }
            ContactWork::RenameGroup {
                group: GroupKey::Name(from),
                to,
                members,
                ..
            } => self.each(members, |groups| {
                if groups.remove(from) {
                    groups.insert(to.clone());
                }
            }),
            ContactWork::RenameGroup {
                group, from, to, ..
            } => {
                let name = self.group_name(group);
                let Some(board) = self.there.boards.get(&name) else {
                    return ContactOutcome::Gone;
                };
                if board.name != *to && board.name != *from {
                    return ContactOutcome::ChangedElsewhere {
                        news: self.news(&self.there, &name, false),
                        fields: Vec::new(),
                    };
                }
                self.rename_board(&name, to);
                saved(self.news(&self.there, &name, false))
            }
            ContactWork::DeleteGroup {
                group: GroupKey::Name(name),
                members,
            } => self.each(members, |groups| {
                groups.remove(name);
            }),
            ContactWork::DeleteGroup { group, .. } => {
                let name = self.group_name(group);
                if self.there.boards.contains_key(&name) {
                    self.delete(&name);
                }
                saved(vec![ContactNews::Removed(id(&name))])
            }
            ContactWork::ChangeMembers { group, join, leave } => self.members(group, join, leave),
            _ => panic!("{work:?}"),
        }
    }

    /// Changes the names on people, one after the other.
    fn each(
        &mut self,
        members: &[Member],
        change: impl Fn(&mut BTreeSet<String>),
    ) -> ContactOutcome {
        let mut all = ContactSaved {
            news: Vec::new(),
            is_as_wished: true,
            missing: Vec::new(),
        };
        for member in members {
            let name = member.id.as_str();
            self.clock += 1;
            let Some(one) = self.there.people.get_mut(name) else {
                all.missing.push(member.id.clone());
                continue;
            };
            change(&mut one.groups);
            one.written = self.clock;
            self.note(name);
            all.news.extend(self.news(&self.there, name, false));
        }
        ContactOutcome::Done(all)
    }

    fn members(&mut self, group: &GroupKey, join: &[Member], leave: &[Member]) -> ContactOutcome {
        let name = self.group_name(group);
        if self.kind != Kind::Names && !self.there.boards.contains_key(&name) {
            return ContactOutcome::Gone;
        }
        let is_there = |one: &&Member| self.there.people.contains_key(one.id.as_str());
        let (known, missing): (Vec<_>, Vec<_>) = join.iter().partition(is_there);
        let left: Vec<_> = leave.iter().filter(is_there).collect();
        let stray = leave.iter().filter(|one| !is_there(one));
        let not_found: Vec<RemoteId> = missing
            .iter()
            .copied()
            .chain(stray)
            .map(|one| one.id.clone())
            .collect();
        let ids = |members: &[&Member]| -> Vec<RemoteId> {
            members.iter().map(|one| one.id.clone()).collect()
        };
        let (joined, left) = (ids(&known), ids(&left));
        for (ids, joins) in [(&joined, true), (&left, false)] {
            for one in ids {
                self.regroup(one.as_str(), &name, joins, false);
            }
        }
        let news = match self.kind {
            Kind::Items => vec![ContactNews::Members {
                group: group.clone(),
                joined,
                left,
            }],
            Kind::Files => self.news(&self.there, &name, false),
            Kind::Names => joined
                .iter()
                .chain(&left)
                .flat_map(|one| self.news(&self.there, one.as_str(), false))
                .collect(),
        };
        ContactOutcome::Done(ContactSaved {
            news,
            is_as_wished: missing.is_empty(),
            missing: not_found,
        })
    }
}

fn name_of(news: &ContactNews) -> String {
    match news {
        ContactNews::Contact(stored) => stored.contact.id.as_str(),
        ContactNews::Group(record) => record.id.as_str(),
        ContactNews::Removed(id) | ContactNews::Favourite { id, .. } => id.as_str(),
        ContactNews::Renamed { to, .. } => to.as_str(),
        ContactNews::Members {
            group,
            joined,
            left,
        } => match group {
            GroupKey::Item(id) => joined.first().or(left.first()).unwrap_or(id).as_str(),
            GroupKey::Name(_) => panic!("a name has no members"),
        },
        other => panic!("{other:?}"),
    }
    .to_owned()
}

/// Whether the note is cut, what the user saw, and what of it they never saw, as the provider's side puts it together.
fn seen(kept: &Kept) -> (bool, ContactCard, Vec<ContactField>) {
    let read = |kept: &Kept| {
        let (name, emails, notes, is_cut): (String, Vec<String>, String, bool) =
            serde_json::from_str(kept.as_str()).unwrap();
        (is_cut, card(&name, &emails, &notes))
    };
    let seen: Seen<ContactField> = Seen::read(kept).unwrap();
    let (mut is_cut, mut card) = read(&seen.first);
    for own in seen.own {
        let (is_answer_cut, answer) = read(&own.answer);
        for field in own.fields {
            match field {
                ContactField::Name => card.name = answer.name.clone(),
                ContactField::Emails => card.emails = answer.emails.clone(),
                ContactField::Notes => {
                    card.notes = answer.notes.clone();
                    is_cut = is_answer_cut;
                }
                other => panic!("{other:?}"),
            }
        }
    }
    (is_cut, card, seen.unseen)
}

pub(super) fn page(
    news: Vec<ContactNews>,
    cursor: String,
    is_full: bool,
    has_more: bool,
) -> ContactPage {
    ContactPage {
        news,
        cursor,
        is_full,
        begins: is_full,
        unnamed: 0,
        has_more,
        stuck: Vec::new(),
    }
}

/// What becomes of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
    Fine,
    LostRequest,
    LostAnswer,
    Refused,
}

/// A contact on the screen: account, name, addresses, notes, star, groups.
pub(super) type OnScreen = (usize, String, Vec<String>, String, bool, BTreeSet<String>);

/// Everything around the store.
pub(super) struct World {
    pub(super) servers: Vec<Server>,
    pub(super) root: tempfile::TempDir,
    pub(super) store: Store,
    pub(super) accounts: Vec<AccountId>,
    pub(super) now: i64,
    /// Every call as it was made first.
    made: BTreeMap<i64, ItemCall>,
    keys: u128,
    /// Whether a contact of ours can meet somebody else's change is checked.
    pub(super) lag: usize,
}

pub(super) fn place_record(name: &str) -> ContactPlaceRecord {
    ContactPlaceRecord {
        id: id(name),
        name: name.to_owned(),
        is_main: name == "main",
        rights: ContactRights {
            add: true,
            change: true,
            delete: true,
        },
    }
}

impl World {
    pub(super) async fn new(kinds: &[Kind]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().to_owned()).await.unwrap();
        let mut accounts = Vec::new();
        let servers: Vec<_> = kinds.iter().map(|kind| Server::new(*kind)).collect();
        for (number, server) in (1..).zip(&servers) {
            let is_microsoft = server.kind == Kind::Names;
            let account = store
                .call(move |connection, _| {
                    let account = add_account(connection, number).id;
                    if !is_microsoft {
                        connection
                            .execute(
                                "UPDATE accounts SET provider = 'google', identity = id, access = 'gmail', kind = NULL, \
                                 tenant_id = NULL, object_id = NULL WHERE id = ?1",
                                [account.to_string()],
                            )
                            .unwrap();
                    }
                    Ok(account)
                })
                .await
                .unwrap();
            let places = server
                .places
                .iter()
                .map(|name| place_record(name))
                .collect();
            store
                .put_contact_places(account, places, 0, moment(0))
                .await
                .unwrap();
            accounts.push(account);
        }
        Self {
            servers,
            root,
            store,
            accounts,
            now: 1,
            made: BTreeMap::new(),
            keys: 0,
            lag: 0,
        }
    }

    pub(super) fn tick(&mut self) -> Timestamp {
        let servers = self.servers.iter().map(|server| server.clock).max();
        self.now = (self.now + 1).max(servers.unwrap_or(0));
        for server in &mut self.servers {
            server.clock = self.now;
        }
        moment(self.now)
    }

    pub(super) fn key(&mut self) -> NewItemKey {
        self.keys += 1;
        NewItemKey::from_stored(&format!("{:032x}", self.keys), moment(1)).unwrap()
    }

    /// my-mail is ended and started again.
    pub(super) async fn restart(&mut self) {
        self.store.clone().close().await.unwrap();
        self.store = Store::open(self.root.path().to_owned()).await.unwrap();
        for account in &self.accounts {
            self.store
                .contact_changes_after_start(*account)
                .await
                .unwrap();
        }
    }

    async fn place(&self, account: usize, place: usize) -> ContactPlace {
        let name = self.servers[account].places[place];
        let mut places = self.store.contact_places().await.unwrap().into_iter();
        places
            .find(|one| one.account == self.accounts[account] && one.record.id.as_str() == name)
            .unwrap()
    }

    /// One page of an address book; whether there is more.
    pub(super) async fn page(&mut self, account: usize, place: usize, size: usize) -> bool {
        let now = self.tick();
        let known = self.place(account, place).await;
        let page = self.servers[account].round(place, known.cursor.as_deref(), size, self.lag);
        let has_more = page.has_more;
        assert!(
            self.store
                .apply_contact_page(known.id, page, now)
                .await
                .unwrap()
        );
        has_more
    }

    /// Everything of every server.
    pub(super) async fn sync(&mut self) {
        for account in 0..self.accounts.len() {
            for place in 0..self.servers[account].places.len() {
                while self.page(account, place, 3).await {}
            }
        }
    }

    /// Reads an address book from the start.
    pub(super) async fn anew(&mut self, account: usize, place: usize) {
        let place = self.place(account, place).await.id.raw();
        self.store
            .step(move |db| {
                db.run(
                    "UPDATE contact_places SET cursor = NULL WHERE id = ?1",
                    [place],
                )
            })
            .await
            .unwrap();
    }

    pub(super) async fn read_whole(&mut self) {
        let now = self.tick();
        for one in self.store.contacts_to_read(now, 100).await.unwrap() {
            let account = self.accounts.iter().position(|id| *id == one.account);
            let news = self.servers[account.unwrap()].read(one.id.as_str());
            self.store
                .put_read_contact(one.contact, news, now)
                .await
                .unwrap();
        }
    }

    /// The core makes the next call. `false` when there is none.
    pub(super) async fn ask(&mut self, which: usize, fate: Fate) -> bool {
        let now = self.tick();
        let due = self.store.contact_changes_to_ask(now).await.unwrap();
        if due.is_empty() {
            return false;
        }
        let one = due[which % due.len()].clone();
        assert!(one.place.is_some() && one.calendar.is_none() && !one.has_to_be_planned);
        let account = self.accounts.iter().position(|id| *id == one.account);
        let Some(asked) = self.store.ask_item_change(one.id, now).await.unwrap() else {
            // Nothing is kept of the contact, which somebody deleted: it is read, and then the change comes to its end.
            self.read_whole().await;
            return true;
        };
        let server = &mut self.servers[account.unwrap()];
        // The same value every time, whatever happened in between.
        if let Some(before) = self.made.get(&one.id.raw()) {
            if before == &asked.call {
                assert!(asked.last_at.is_some());
            } else {
                // But for this: whom the server gave another id is named by that one. Only when nothing was done under the one before may
                // it be asked as something new.
                assert_eq!(
                    server.as_named_now(before),
                    server.as_named_now(&asked.call)
                );
                assert!(asked.last_at.is_some() || !server.has_done(before));
            }
        }
        self.made.insert(one.id.raw(), asked.call.clone());
        if fate == Fate::Refused && !server.has_arrived(&asked) {
            self.store
                .item_change_failed(one.id, "refused".to_owned())
                .await
                .unwrap();
            return true;
        }
        if fate != Fate::LostRequest {
            let waiting = self.store.waiting_items().await.unwrap();
            server.twice = waiting
                .iter()
                .filter_map(|one| match &one.call {
                    ItemCall::Contact(call) => server.made.get(&call.key()?.id()).cloned(),
                    _ => None,
                })
                .collect();
            let outcome = server.call(&asked);
            if fate != Fate::LostAnswer {
                let end = self
                    .store
                    .item_change_done(one.id, ItemOutcome::Contact(outcome), None, now)
                    .await
                    .unwrap();
                assert_ne!(end, ItemEnd::Unknown);
                if end == ItemEnd::GoesOn {
                    // The server said that there is nobody under that id: under another one it is another call.
                    self.made.remove(&one.id.raw());
                }
                return true;
            }
        }
        // Sometimes nobody lives to write down that it failed.
        if self.now % 3 == 0 {
            self.restart().await;
        } else {
            self.store
                .item_change_again(one.id, now, None, false)
                .await
                .unwrap();
        }
        true
    }

    /// Everything that waits is done.
    pub(super) async fn work(&mut self) {
        let mut asked = 0;
        while self.ask(0, Fate::Fine).await {
            asked += 1;
            assert!(asked < 1_000, "something waits for ever");
        }
    }

    pub(super) async fn add(
        &mut self,
        changes: Vec<(usize, &str, ContactWork, Option<Kept>)>,
        is_held: bool,
    ) -> ItemsAdded {
        let now = self.tick();
        let changes = changes
            .into_iter()
            .map(|(account, place, work, kept)| NewItemChange {
                account: self.accounts[account],
                call: ItemCall::Contact(ContactCall {
                    place: id(place),
                    work,
                    at: now,
                }),
                kept,
            })
            .collect();
        let due = is_held.then(|| moment(self.now + 5));
        self.store.add_item_changes(changes, due).await.unwrap()
    }

    /// Everybody of an account.
    pub(super) async fn everybody(&self, account: usize) -> Vec<ContactId> {
        let of = ContactsOf::Account(self.accounts[account]);
        let rows = self
            .store
            .contact_list(of, ContactOrder::FirstName, 0, 1_000)
            .await
            .unwrap();
        rows.iter().map(|row| row.contact).collect()
    }

    pub(super) async fn open(&self, contact: ContactId) -> OpenContact {
        let mut parts = self.store.open_person(contact).await.unwrap();
        assert_eq!(parts[0].id, contact);
        parts.remove(0)
    }

    /// The contact shown as `name`.
    pub(super) async fn find(&self, account: usize, name: &str) -> OpenContact {
        let mut found = Vec::new();
        for contact in self.everybody(account).await {
            let open = self.open(contact).await;
            if open.record.shown_name == name {
                found.push(open);
            }
        }
        assert_eq!(found.len(), 1, "{name}");
        found.remove(0)
    }

    pub(super) async fn screen(&self) -> Vec<OnScreen> {
        let groups = self.store.contact_groups().await.unwrap();
        let mut all = Vec::new();
        for account in 0..self.accounts.len() {
            for contact in self.everybody(account).await {
                let open = self.open(contact).await;
                let card = open.record.card;
                let names = open.groups.iter().map(|group| {
                    let found = groups.iter().find(|one| one.id == *group);
                    found.unwrap().name.clone()
                });
                all.push((
                    account,
                    open.record.shown_name,
                    card.emails.into_iter().map(|email| email.address).collect(),
                    card.notes,
                    open.record.is_favourite,
                    names.collect(),
                ));
            }
        }
        all.sort();
        all
    }

    pub(super) fn servers_screen(&self) -> Vec<OnScreen> {
        let mut all = Vec::new();
        for (account, server) in self.servers.iter().enumerate() {
            let boards = &server.there.boards;
            for (name, one) in &server.there.people {
                let groups = match server.kind {
                    Kind::Names => one.groups.clone(),
                    Kind::Items => {
                        let known = one.groups.iter().filter_map(|id| boards.get(id));
                        known.map(|board| board.name.clone()).collect()
                    }
                    Kind::Files => {
                        let uid = format!("uid-{name}");
                        let of = boards.values().filter(|board| board.members.contains(&uid));
                        of.map(|board| board.name.clone()).collect()
                    }
                };
                all.push((
                    account,
                    one.card().shown_name(),
                    one.emails.clone(),
                    one.notes.clone(),
                    one.star,
                    groups,
                ));
            }
        }
        all.sort();
        all
    }

    /// The names of the groups on the screen, by account.
    pub(super) async fn boards(&self) -> Vec<(usize, String, u32)> {
        let groups = self.store.contact_groups().await.unwrap();
        let mut all: Vec<_> = groups
            .into_iter()
            .map(|one| {
                let account = self.accounts.iter().position(|id| *id == one.account);
                (account.unwrap(), one.name, one.people)
            })
            .collect();
        all.sort();
        all
    }

    pub(super) fn servers_boards(&self) -> Vec<(usize, String, u32)> {
        let mut all = Vec::new();
        for (account, server) in self.servers.iter().enumerate() {
            let people = &server.there.people;
            let mut names: BTreeMap<String, u32> = BTreeMap::new();
            if server.kind == Kind::Names {
                for group in people.values().flat_map(|one| &one.groups) {
                    *names.entry(group.clone()).or_default() += 1;
                }
                all.extend(
                    names
                        .into_iter()
                        .map(|(name, count)| (account, name, count)),
                );
                continue;
            }
            for (id, board) in &server.there.boards {
                let count = people
                    .iter()
                    .filter(|(name, one)| {
                        one.groups.contains(id) || board.members.contains(&format!("uid-{name}"))
                    })
                    .count();
                all.push((account, board.name.clone(), u32::try_from(count).unwrap()));
            }
        }
        all.sort();
        all
    }

    /// What is shown is what comes out when it is worked out again from nothing, and who is one person is what the plain rule says.
    pub(super) async fn check(&self) {
        let (was, is, persons) = self
            .store
            .step(|db| {
                let was = dump(db);
                let persons = plain_persons(db);
                for sql in [
                    "UPDATE contacts SET person = 0, name = '', job = '', company = '', address = '', by_first = '', \
                       by_last = '', is_favourite = 0, waits = 0, is_hidden = 1, words = NULL WHERE is_hidden = 0",
                    "DELETE FROM contact_index",
                    "DELETE FROM contact_addresses",
                    "DELETE FROM group_members",
                    "UPDATE contact_groups SET name = CASE WHEN name_key IS NULL THEN '' ELSE name END, others = 0, waits = 0, \
                       is_hidden = 1 WHERE is_hidden = 0",
                ] {
                    db.run(sql, [])?;
                }
                let mut touched = Touched::default();
                touched.contacts.extend(ids(db, "contacts"));
                touched.groups.extend(ids(db, "contact_groups"));
                work_out(db, touched)?;
                Ok((was, dump(db), persons))
            })
            .await
            .unwrap();
        for (was, is) in was.iter().zip(&is) {
            assert_eq!(was, is);
        }
        assert_eq!(was.len(), is.len());
        let shown = was.iter().filter_map(|row| row.strip_prefix("person "));
        assert_eq!(shown.collect::<Vec<_>>(), persons);
    }
}

fn ids(db: Db<'_>, table: &str) -> Vec<i64> {
    db.all(&format!("SELECT id FROM {table} ORDER BY id"), [], |row| {
        row.get(0)
    })
    .unwrap()
}

/// Everything that is worked out, in words.
fn dump(db: Db<'_>) -> Vec<String> {
    let mut all = Vec::new();
    for (what, sql) in [
        (
            "person",
            "SELECT id || ' ' || person FROM contacts WHERE person > 0 ORDER BY id",
        ),
        (
            "contact",
            "SELECT json_array(id, name, job, company, address, by_first, by_last, is_favourite, waits, is_hidden, hex(words)) \
             FROM contacts ORDER BY id",
        ),
        (
            "address",
            "SELECT json_array(contact_id, position, address, address_key) FROM contact_addresses ORDER BY contact_id, position",
        ),
        (
            "group",
            "SELECT json_array(id, name, others, waits, is_hidden) FROM contact_groups ORDER BY id",
        ),
        (
            "member",
            "SELECT group_id || ' ' || contact_id FROM group_members ORDER BY group_id, contact_id",
        ),
        (
            "indexed",
            "SELECT id FROM contact_index_docsize ORDER BY id",
        ),
    ] {
        let rows: Vec<String> = db
            .all(sql, [], |row| {
                Ok(match row.get_ref(0)? {
                    rusqlite::types::ValueRef::Integer(id) => id.to_string(),
                    text => text.as_str()?.to_owned(),
                })
            })
            .unwrap();
        all.extend(rows.into_iter().map(|row| format!("{what} {row}")));
    }
    all
}

/// Who is one person, by the rule alone and all at once.
fn plain_persons(db: Db<'_>) -> Vec<String> {
    let people: Vec<(i64, String, String)> = db
        .all(
            "SELECT c.id, c.account_id, c.name FROM contacts AS c JOIN accounts AS a ON a.id = c.account_id \
             JOIN contact_places AS p ON p.id = c.place_id \
             WHERE c.is_hidden = 0 AND a.removal_pending = 0 AND p.gone_since IS NULL \
               AND a.id NOT IN (SELECT account_id FROM contact_accounts WHERE is_shown = 0) ORDER BY c.id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let mut holders: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for (at, (id, _, _)) in people.iter().enumerate() {
        let keys: Vec<String> = db
            .all(
                "SELECT address_key FROM contact_addresses WHERE contact_id = ?1",
                [id],
                |row| row.get(0),
            )
            .unwrap();
        for key in keys {
            holders.entry(key).or_default().insert(at);
        }
    }
    let apart: BTreeSet<(i64, i64)> = db
        .all("SELECT one, other FROM contacts_apart", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap()
        .into_iter()
        .collect();
    let mut person: Vec<usize> = (0..people.len()).collect();
    for one in 0..people.len() {
        for other in one + 1..people.len() {
            let is_family = |all: &BTreeSet<usize>, at: usize| {
                all.iter()
                    .filter(|holder| people[**holder].1 == people[at].1)
                    .count()
                    > 1
            };
            let shares = holders.values().any(|all| {
                let has_both = all.contains(&one) && all.contains(&other) && all.len() <= 20;
                let is_same = people[one].2.to_lowercase() == people[other].2.to_lowercase();
                has_both && (is_same || !(is_family(all, one) || is_family(all, other)))
            });
            if !shares {
                continue;
            }
            let of = |which: usize| -> Vec<usize> {
                (0..people.len())
                    .filter(|at| person[*at] == person[which])
                    .collect()
            };
            let (ones, others) = (of(one), of(other));
            let is_free = ones.iter().all(|a| {
                others.iter().all(|b| {
                    let (a, b) = (&people[*a], &people[*b]);
                    a.1 != b.1 && !apart.contains(&(a.0.min(b.0), a.0.max(b.0)))
                })
            });
            if is_free {
                let least = person[one].min(person[other]);
                for at in ones.into_iter().chain(others) {
                    person[at] = least;
                }
            }
        }
    }
    let shown = people.iter().enumerate();
    shown
        .map(|(at, (id, _, _))| format!("{id} {}", people[person[at]].0))
        .collect()
}
