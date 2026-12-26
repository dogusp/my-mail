//! The contacts in the middle (DESIGN §3.37): who stands in the list, where the letters are, who is chosen and who is ticked, and what a
//! search or a company's directory found. Plain Rust, tested without Qt.
//!
//! A list has as many rows as there are people, and only those in sight have been read ([`ContactsCommand::Rows`]). A row is counted in
//! three ways: as a **person** (0 to `total`), as a **stop** of the keys (the groups a search found, then the people), and as a **row** of
//! the model, where letters stand between them.

use std::collections::BTreeMap;

use my_mail_core::commands::{KeyPlace, place_key};
use my_mail_core::contacts::{
    Access, ContactGroupId, ContactId, ContactRow, ContactsCommand, ContactsEvent, Deed, Directory,
    DirectoryPerson, Found, Listed, Listing, Opened, Pane, PaneAccount, Row, ShownGroup, Unsaved,
};
use my_mail_core::{AccountId, ContactSort, Permission, SettingChange, initials};

use super::contacts_doing::{Does, NewContact};
use super::contacts_pane_view::waiting;
use super::contacts_rows::{Rows, Run};
use super::contacts_text::{
    Action, Bar, MenuLine, marks, number, people, second_line, server, sign, spoken, spoken_sign,
    worth_a_sign,
};
use super::mail_data::MailData;

/// Texts of so many rows are read at once at most, as the core has it.
const MOST: u32 = 500;
/// So many are read beside those in sight, so that a short way needs no new reading.
const BESIDE: u32 = 100;

/// Which contacts the left pane has chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Spot {
    #[default]
    Everybody,
    Favourites,
    Unsaved,
    Contacts(AccountId),
    Group(ContactGroupId),
    Directory(AccountId),
}

impl Spot {
    fn listing(self) -> Option<Listing> {
        Some(match self {
            Self::Everybody => Listing::Everybody,
            Self::Favourites => Listing::Favourites,
            Self::Unsaved => Listing::Unsaved,
            Self::Contacts(account) => Listing::Account(account),
            Self::Group(group) => Listing::Group(group),
            Self::Directory(_) => return None,
        })
    }
}

/// A row of the model.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    pub(crate) piece: &'static str,
    pub(crate) is_here: bool,
    pub(crate) letter: String,
    pub(crate) key: String,
    pub(crate) initials: String,
    pub(crate) name: String,
    pub(crate) second: String,
    pub(crate) favourite: bool,
    pub(crate) star_note: &'static str,
    pub(crate) sign: &'static str,
    pub(crate) marked: bool,
    pub(crate) name_marks: String,
    pub(crate) second_marks: String,
    pub(crate) spoken: String,
    pub(crate) notice: String,
    pub(crate) notice_icon: &'static str,
}

/// A way to sort, and whether it is the one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sort {
    pub(crate) id: &'static str,
    pub(crate) text: &'static str,
    pub(crate) chosen: bool,
}

/// What the object shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) page_title: String,
    pub(crate) page_text: String,
    pub(crate) page_action: &'static str,
    pub(crate) title: String,
    pub(crate) count_text: String,
    pub(crate) sorts: Vec<Sort>,
    pub(crate) current_row: i32,
    pub(crate) selecting: bool,
    pub(crate) marked_count: i32,
    pub(crate) marked_text: String,
    pub(crate) everything: bool,
    pub(crate) select_all_text: String,
    pub(crate) search_text: String,
    pub(crate) banner: Bar,
    pub(crate) menu: Vec<MenuLine>,
}

/// Who somebody is, whatever row they stand in.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Who {
    Contact(ContactId),
    Unsaved(String),
    Group(ContactGroupId),
    /// One a directory gave, by the place among them.
    Directory(usize),
}

/// The chosen one: where, and who that is, which is not known while the row is not here.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Chosen {
    stop: u32,
    who: Option<Who>,
}

/// Somebody ticked, with what a mail to them needs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ticked {
    name: String,
    address: String,
}

type Ticks = BTreeMap<ContactId, Ticked>;

/// People who are to be ticked and whose rows may not be here: they are read from the first to the last.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Filling {
    next: u32,
    end: u32,
    /// All there are, however many that is by now.
    is_all: bool,
}

/// Something that is done with those who are ticked, once they are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deal {
    Write,
    Groups,
    Star(bool),
    Delete,
}

/// Whom a menu is about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum About {
    Ticked,
    Person(ContactRow),
    Unsaved(Unsaved),
    Group(ShownGroup),
    Directory(usize),
}

/// Where a search in a directory stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Looking {
    /// Nothing was asked.
    #[default]
    Not,
    /// The browser asks for the permission; then these words are looked for.
    Permission(String),
    Asked,
    Found {
        is_cut: bool,
    },
    Closed,
    Offline,
    NoAnswer,
}

/// The list.
#[derive(Debug, Default)]
pub(crate) struct ContactsView {
    is_shown: bool,
    pane: Option<Pane>,
    spot: Spot,
    search: String,
    request: u64,
    /// The rows in sight and those beside them: the first, and the one after the last. Only these are written out.
    near: (u32, u32),
    /// The people whose rows were asked for last: the first, and how many.
    asked: (u32, u32),
    /// The list without its rows.
    listed: Option<Listed>,
    rows: BTreeMap<u32, Row>,
    chosen: Option<Chosen>,
    /// The one there was before the search.
    before: Option<Chosen>,
    /// The page of the chosen one follows as soon as it is known who that is.
    opens: bool,
    selecting: bool,
    ticks: Ticks,
    /// Where a range began, and what was ticked before it.
    anchor: Option<(u32, Ticks)>,
    filling: Option<Filling>,
    then: Option<Deal>,
    menu: Vec<MenuLine>,
    about: Option<About>,
    looking: Looking,
    words: String,
    directory: Vec<DirectoryPerson>,
    effects: Vec<Does>,
}

fn small(number: u32) -> i32 {
    i32::try_from(number).unwrap_or(i32::MAX)
}

impl ContactsView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    fn does(&mut self, does: Does) {
        self.effects.push(does);
    }

    fn ask(&mut self, command: ContactsCommand) {
        self.does(Does::Send(command));
    }

    /// The number of what was asked for last.
    #[cfg(test)]
    pub(crate) const fn last_request(&self) -> u64 {
        self.request
    }

    // ----- What the core tells -----

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        match event {
            ContactsEvent::Pane(pane) => self.pane_told(pane),
            ContactsEvent::Listed(listed)
                if listed.request == self.request && self.spot.listing().is_some() =>
            {
                self.listed_told(listed);
            }
            ContactsEvent::At { contact, row } => self.at(*contact, *row),
            ContactsEvent::Directory {
                request,
                account,
                found,
            } if *request == self.request && self.spot == Spot::Directory(*account) => {
                self.directory_told(found);
            }
            _ => {}
        }
    }

    fn pane_told(&mut self, pane: &Pane) {
        self.pane = Some(pane.clone());
        // The permission came: what was typed is looked for.
        if let Looking::Permission(words) = &self.looking
            && self.directory_of().is_some_and(|(_, needs)| !needs)
        {
            let words = words.clone();
            self.look_for(words);
        }
    }

    fn listed_told(&mut self, next: &Listed) {
        let shape = |listed: &Listed| {
            (
                listed.total,
                listed.letters.clone(),
                listed
                    .groups
                    .iter()
                    .map(|group| group.id)
                    .collect::<Vec<_>>(),
            )
        };
        let is_another = self
            .listed
            .as_ref()
            .is_none_or(|before| shape(before) != shape(next));
        if is_another {
            // Whoever is outside of what came may stand somewhere else.
            self.rows.clear();
        }
        self.rows
            .extend((next.from..).zip(next.rows.iter().cloned()));
        let mut listed = next.clone();
        listed.rows = Vec::new();
        self.listed = Some(listed);
        self.fill_on(next);
        self.follow(is_another);
        self.open_if_known();
    }

    fn total(&self) -> u32 {
        match self.spot {
            Spot::Directory(_) => u32::try_from(self.directory.len()).unwrap_or(u32::MAX),
            _ => self.listed.as_ref().map_or(0, |listed| listed.total),
        }
    }

    fn groups(&self) -> &[ShownGroup] {
        self.listed
            .as_ref()
            .filter(|_| self.spot.listing().is_some())
            .map_or(&[], |listed| &listed.groups)
    }

    fn group_count(&self) -> u32 {
        u32::try_from(self.groups().len()).unwrap_or(u32::MAX)
    }

    fn stops(&self) -> u32 {
        self.group_count().saturating_add(self.total())
    }

    /// Who stands at a stop, as far as that is known.
    fn who(&self, stop: u32) -> Option<Who> {
        let groups = self.group_count();
        if let Some(group) = self.groups().get(stop as usize) {
            return Some(Who::Group(group.id));
        }
        let person = stop.checked_sub(groups)?;
        if matches!(self.spot, Spot::Directory(_)) {
            return ((person as usize) < self.directory.len())
                .then_some(Who::Directory(person as usize));
        }
        Some(match self.rows.get(&person)? {
            Row::Person(row) => Who::Contact(row.contact),
            Row::Unsaved(one) => Who::Unsaved(one.address.clone()),
        })
    }

    /// Keeps the chosen one chosen, wherever they stand now.
    fn follow(&mut self, is_another: bool) {
        let Some(chosen) = self.chosen.clone() else {
            return;
        };
        let here = self.who(chosen.stop);
        let Some(who) = &chosen.who else {
            // Nobody was seen there yet.
            self.chosen = Some(Chosen {
                who: here,
                ..chosen
            });
            self.nobody_left();
            return;
        };
        if here.as_ref() == Some(who) {
            return;
        }
        let rows = (0..self.group_count())
            .chain(self.rows.keys().map(|person| person + self.group_count()));
        let found = rows
            .into_iter()
            .find(|stop| self.who(*stop).as_ref() == Some(who));
        if let Some(stop) = found {
            self.chosen = Some(Chosen { stop, ..chosen });
            return;
        }
        match who {
            Who::Contact(contact) if is_another || here.is_some() => {
                let contact = *contact;
                self.ask(ContactsCommand::Where { contact });
            }
            Who::Contact(_) => {}
            // They are asked for by nobody: whoever stands there now is next.
            _ => self.next_one(chosen.stop),
        }
    }

    fn nobody_left(&mut self) {
        if self.stops() == 0 {
            self.chosen = None;
            self.opens = false;
        }
    }

    /// The core says where the chosen one stands, or that they left the list.
    fn at(&mut self, contact: ContactId, row: Option<u32>) {
        let Some(chosen) = self.chosen.clone() else {
            return;
        };
        if chosen.who != Some(Who::Contact(contact)) {
            return;
        }
        match row {
            Some(person) => {
                let stop = person + self.group_count();
                // They can stand there under another of their contacts.
                let who = self.who(stop).or(chosen.who);
                self.chosen = Some(Chosen { stop, who });
            }
            None => self.next_one(chosen.stop),
        }
    }

    /// The chosen one is gone: whoever stands in their place is chosen.
    fn next_one(&mut self, stop: u32) {
        if let Some(last) = self.stops().checked_sub(1) {
            self.choose_stop(stop.min(last));
        } else {
            self.chosen = None;
            self.does(Does::Nobody);
        }
    }

    // ----- What is shown -----

    /// Contacts are on the screen, or are not.
    pub(crate) fn set_shown(&mut self, shown: bool) {
        if self.is_shown == shown {
            return;
        }
        self.is_shown = shown;
        if shown {
            self.show();
        } else {
            self.ask(ContactsCommand::Hide);
        }
    }

    /// Asks for the list that is chosen, or for what a search finds.
    fn show(&mut self) {
        let Some(mut of) = self.spot.listing() else {
            return;
        };
        if !self.search.is_empty() {
            of = Listing::Found(self.search.clone());
        }
        self.request += 1;
        self.listed = None;
        self.rows.clear();
        self.filling = None;
        self.then = None;
        let around = self
            .chosen
            .as_ref()
            .map_or(0, |chosen| chosen.stop.saturating_sub(BESIDE));
        self.asked = (around, 2 * BESIDE);
        // Until the list says where it stands. Letters stand between people.
        self.near = (around, around + 3 * BESIDE);
        self.ask(ContactsCommand::Show {
            request: self.request,
            of,
            from: around,
            most: 2 * BESIDE,
        });
    }

    /// The left pane chose something.
    pub(crate) fn go_to(&mut self, spot: Spot) {
        self.spot = spot;
        self.search.clear();
        self.end_directory();
        (self.chosen, self.before, self.opens) = (None, None, false);
        self.set_selecting(false);
        match spot {
            Spot::Group(group) => self.does(Does::Open(Opened::Group(group))),
            _ => self.does(Does::Nobody),
        }
        if self.is_shown {
            self.show();
        }
    }

    /// The core counts the numbers of searches in a directory with those of lists.
    fn end_directory(&mut self) {
        self.request += 1;
        self.looking = Looking::Not;
        self.words.clear();
        self.directory.clear();
    }

    /// Searches among all contacts; nothing ends it.
    pub(crate) fn search(&mut self, text: &str) {
        let text = text.trim();
        if text == self.search {
            return;
        }
        if self.spot.listing().is_none() {
            // Typing asks nobody. What was found stays until it is asked again, or ended.
            text.clone_into(&mut self.search);
            if text.is_empty() {
                self.end_directory();
                self.chosen = None;
                self.does(Does::Nobody);
            }
            return;
        }
        if self.search.is_empty() {
            self.before = self.chosen.take();
        }
        text.clone_into(&mut self.search);
        self.chosen = if text.is_empty() {
            self.before.take()
        } else {
            None
        };
        self.set_selecting(false);
        self.show();
        if text.is_empty() {
            self.opens = self.chosen.is_some();
        }
    }

    // ----- The rows -----

    /// The row of a stop, and the other way round: letters stand between people.
    fn row_of(&self, stop: u32) -> u32 {
        let Some(person) = stop.checked_sub(self.group_count()) else {
            return stop;
        };
        let mut row = stop;
        let mut first = 0;
        for (_, count) in self.letters() {
            if person < first {
                break;
            }
            row += 1;
            first += count;
        }
        row
    }

    fn letters(&self) -> &[(Option<char>, u32)] {
        self.listed
            .as_ref()
            .filter(|_| self.spot.listing().is_some())
            .map_or(&[], |listed| &listed.letters)
    }

    fn stop_of(&self, row: u32) -> Option<u32> {
        let groups = self.group_count();
        let mut at = groups;
        if row < groups {
            return Some(row);
        }
        let mut first = groups;
        for (_, count) in self.letters() {
            if row <= at {
                return None;
            }
            at += 1;
            if row < at + count {
                return Some(first + row - at);
            }
            at += count;
            first += count;
        }
        let stop = first + row.checked_sub(at)?;
        (stop < self.stops()).then_some(stop)
    }

    fn stop_at(&self, row: i32) -> Option<u32> {
        self.stop_of(u32::try_from(row).ok()?)
    }

    /// These rows are in sight.
    pub(crate) fn wants(&mut self, first: i32, last: i32) {
        let (top, bottom) = (
            u32::try_from(first).unwrap_or(0),
            u32::try_from(last).unwrap_or(0),
        );
        let end = bottom.max(top).min(top.saturating_add(MOST));
        if top < self.near.0 || end >= self.near.1 {
            self.near = (top.saturating_sub(BESIDE), end.saturating_add(1 + BESIDE));
        }
        if self.listed.is_none() || self.filling.is_some() {
            return;
        }
        let groups = self.group_count();
        let rows = top..=end;
        let people: Vec<u32> = rows
            .filter_map(|row| self.stop_of(row)?.checked_sub(groups))
            .collect();
        let (Some(first), Some(last)) = (people.first().copied(), people.last().copied()) else {
            return;
        };
        let (from, most) = self.asked;
        if first >= from && last < from + most {
            return;
        }
        let from = first.saturating_sub(BESIDE);
        self.asked = (from, (last + 1 + BESIDE - from).min(MOST));
        self.ask(ContactsCommand::Rows {
            from,
            most: self.asked.1,
        });
    }

    /// The rows: in full those in sight and beside them, however long the list is.
    pub(crate) fn rows(&self, data: &MailData) -> Rows {
        if !matches!(self.state(), "ready" | "directory") {
            return Rows::default();
        }
        let run = |piece, count| Run {
            piece,
            letter: String::new(),
            count,
        };
        let notices = self.notices(data);
        let mut runs = vec![run("group", self.group_count())];
        let mut left = self.total();
        for (letter, count) in self.letters() {
            runs.push(Run {
                piece: "letter",
                // The store sorts in lower case.
                letter: letter.map_or("#".to_owned(), |letter| letter.to_uppercase().collect()),
                count: 1,
            });
            runs.push(run("person", *count));
            left = left.saturating_sub(*count);
        }
        runs.push(run("person", left));
        let people_end: u32 = runs.iter().map(|run| run.count).sum();
        runs.push(run("notice", u32::try_from(notices.len()).unwrap_or(0)));

        let (from, end) = self.near;
        let near = (from..end.min(people_end)).filter_map(|row| Some((row, self.line(row, data)?)));
        let notices = notices.into_iter().map(|(icon, text)| Line {
            piece: "notice",
            is_here: true,
            spoken: text.clone(),
            notice: text,
            notice_icon: icon,
            ..Line::default()
        });
        Rows::new(runs, near.chain((people_end..).zip(notices)))
    }

    /// What a group or somebody says in a row; a letter's row says nothing more.
    fn line(&self, row: u32, data: &MailData) -> Option<Line> {
        let stop = self.stop_of(row)?;
        Some(match stop.checked_sub(self.group_count()) {
            None => self.group_line(self.groups().get(stop as usize)?, data),
            Some(person) => self.person_line(person, self.total()),
        })
    }

    /// Whether changes wait that can't be saved now.
    fn is_stuck(&self) -> bool {
        let mut accounts = self.pane.iter().flat_map(|pane| &pane.accounts);
        accounts.any(|account| waiting(account) > 0)
    }

    fn group_line(&self, group: &ShownGroup, data: &MailData) -> Line {
        let waits = worth_a_sign(group.waits, self.is_stuck());
        let second = format!(
            "Group · {} · {}",
            people(group.people),
            data.name(group.account)
        );
        Line {
            piece: "group",
            is_here: true,
            key: format!("group-{}", group.id.raw()),
            name: group.name.clone(),
            sign: sign(waits),
            name_marks: marks(&group.name, &self.search),
            spoken: spoken(&[
                "Group",
                &group.name,
                &people(group.people),
                data.name(group.account),
                spoken_sign(waits),
            ]),
            second,
            ..Line::default()
        }
    }

    fn person_line(&self, person: u32, total: u32) -> Line {
        let place = format!("{} of {}", number(person + 1), number(total));
        if let Some(one) = self
            .directory
            .get(person as usize)
            .filter(|_| self.spot.listing().is_none())
        {
            let address = one.card.emails.first().map_or("", |email| &email.address);
            return Line {
                piece: "person",
                is_here: true,
                key: format!("directory-{person}"),
                initials: initials(&one.name, address),
                name: one.name.clone(),
                second: address.to_owned(),
                name_marks: marks(&one.name, &self.words),
                second_marks: marks(address, &self.words),
                spoken: spoken(&[&one.name, address, &place]),
                ..Line::default()
            };
        }
        match self.rows.get(&person) {
            None => Line {
                piece: "person",
                ..Line::default()
            },
            Some(Row::Unsaved(one)) => {
                let name = if one.name.is_empty() {
                    &one.address
                } else {
                    &one.name
                };
                let second = if one.name.is_empty() {
                    ""
                } else {
                    &one.address
                };
                Line {
                    piece: "person",
                    is_here: true,
                    key: one.address.clone(),
                    initials: initials(&one.name, &one.address),
                    name: name.clone(),
                    second: second.to_owned(),
                    spoken: spoken(&[name, second, &place]),
                    ..Line::default()
                }
            }
            Some(Row::Person(row)) => {
                let mut second = second_line(&row.job, &row.company, &row.address);
                if second == row.name {
                    second.clear();
                }
                if second.is_empty()
                    && row.address.is_empty()
                    && matches!(self.spot, Spot::Group(_))
                {
                    "no email address".clone_into(&mut second);
                }
                let star_note = if row.is_favourite && row.is_star_here {
                    "Kept on this computer"
                } else {
                    ""
                };
                let waits = worth_a_sign(row.waits, self.is_stuck());
                let marked = self.ticks.contains_key(&row.contact);
                let favourite = if row.is_favourite { "favourite" } else { "" };
                Line {
                    piece: "person",
                    is_here: true,
                    key: row.contact.raw().to_string(),
                    initials: initials(&row.name, &row.address),
                    name: row.name.clone(),
                    favourite: row.is_favourite,
                    star_note,
                    sign: sign(waits),
                    marked,
                    name_marks: marks(&row.name, &self.search),
                    second_marks: marks(&second, &self.search),
                    spoken: spoken(&[
                        &row.name,
                        &second.replace(" · ", ", "),
                        favourite,
                        spoken_sign(waits),
                        &place,
                    ]),
                    second,
                    ..Line::default()
                }
            }
        }
    }

    /// What stands at the end of the list.
    fn notices(&self, data: &MailData) -> Vec<(&'static str, String)> {
        let more = "There are more. Type more of the name.".to_owned();
        if !self.search.is_empty() || matches!(self.spot, Spot::Directory(_)) {
            let is_cut = match self.looking {
                Looking::Found { is_cut } => is_cut,
                _ => self.listed.as_ref().is_some_and(|listed| listed.is_cut),
            };
            return if is_cut && self.total() > 0 {
                vec![("info", more)]
            } else {
                Vec::new()
            };
        }
        if self.spot != Spot::Favourites || self.total() == 0 {
            return Vec::new();
        }
        let kept_here = |known: &&&PaneAccount| known.can.is_some_and(|can| !can.favourites);
        self.here()
            .iter()
            .filter(kept_here)
            .map(|known| {
                let (name, server) = (data.name(known.account), server(data, known.account));
                let it = if server == "The server" { "Its server" } else { server };
                (
                    "info",
                    format!(
                        "The stars of people in {name} stay on this computer. {it} has no place for them, so your phone doesn't show them."
                    ),
                )
            })
            .collect()
    }

    // ----- The states -----

    /// The accounts whose contacts are seen.
    fn here(&self) -> Vec<&PaneAccount> {
        let accounts = self.pane.iter().flat_map(|pane| &pane.accounts);
        accounts
            .filter(|known| known.access == Access::Here && known.is_shown)
            .collect()
    }

    /// The first one that needs the permission.
    fn needs(&self) -> Option<&PaneAccount> {
        let mut accounts = self.pane.iter().flat_map(|pane| &pane.accounts);
        accounts.find(|known| known.access == Access::Needed)
    }

    /// The accounts this list is of.
    fn of_list(&self) -> Vec<&PaneAccount> {
        let mut here = self.here();
        match self.spot {
            Spot::Contacts(account) if self.search.is_empty() => {
                here.retain(|known| known.account == account);
            }
            Spot::Group(group) if self.search.is_empty() => {
                here.retain(|known| known.groups.iter().any(|one| one.id == group));
            }
            _ => {}
        }
        here
    }

    fn is_no_account(&self) -> bool {
        self.pane.is_some()
            && self.here().is_empty()
            && (self.spot != Spot::Unsaved || !self.search.is_empty())
    }

    fn state(&self) -> &'static str {
        if matches!(self.spot, Spot::Directory(_)) {
            return "directory";
        }
        if self.is_no_account() {
            return if self.needs().is_some() {
                "empty"
            } else {
                "no-account"
            };
        }
        if self.stops() > 0 {
            return "ready";
        }
        let of = self.of_list();
        if self.listed.is_none()
            || self.pane.is_none()
            || of
                .iter()
                .any(|known| known.is_loading && known.trouble.is_none())
        {
            return "loading";
        }
        if self.search.is_empty() && of.iter().any(|known| known.is_loading) {
            return "offline";
        }
        match self.spot {
            Spot::Everybody | Spot::Contacts(_) if self.search.is_empty() => "empty",
            _ => "nothing",
        }
    }

    fn directory_of(&self) -> Option<(&str, bool)> {
        let Spot::Directory(account) = self.spot else {
            return None;
        };
        let known = self
            .pane
            .iter()
            .flat_map(|pane| &pane.accounts)
            .find(|known| known.account == account)?;
        match &known.directory {
            Directory::Here {
                name,
                needs_permission,
            } => Some((name, *needs_permission)),
            Directory::None => None,
        }
    }

    /// The words of the page that stands in the list's place: title, text, button.
    fn page(&self, state: &'static str, data: &MailData) -> (String, String, &'static str) {
        let words = |title: &str, text: &str, action| (title.to_owned(), text.to_owned(), action);
        match state {
            "loading" => {
                let of = self.of_list();
                let slow = of
                    .iter()
                    .find(|known| known.is_loading)
                    .map(|known| data.name(known.account));
                let name = slow
                    .filter(|name| !name.is_empty())
                    .map(|name| format!(" · {name}"));
                (
                    String::new(),
                    format!("Getting your contacts…{}", name.unwrap_or_default()),
                    "",
                )
            }
            "empty" => match self.needs().filter(|_| self.here().is_empty()) {
                Some(known) => {
                    let (title, text) = permission_words(data, known.account);
                    (title.to_owned(), text, "Allow contacts")
                }
                None => words(
                    "No contacts yet",
                    "Add somebody, or open a message and press the sender's name.",
                    "New contact",
                ),
            },
            "no-account" => words(
                "None of your accounts keeps contacts",
                "my-mail still suggests the people you write to. They come from your mail on this computer.",
                "Add a contacts account",
            ),
            "offline" if let Some(account) = self.signed_out() => {
                words("", &sign_in_words(data, account), "Sign in")
            }
            "offline" => {
                let of = self.of_list();
                let trouble = of.iter().find(|known| known.trouble.is_some());
                match trouble {
                    Some(known) if known.trouble != Some(my_mail_core::Trouble::Offline) => (
                        format!("{} didn't answer", server(data, known.account)),
                        "Your contacts come when it does.".to_owned(),
                        "Try again",
                    ),
                    _ => words(
                        "You're offline",
                        "Your contacts come when you're back online.",
                        "Try again",
                    ),
                }
            }
            "nothing" if !self.search.is_empty() => (
                format!("No contact matches “{}”", self.search),
                String::new(),
                "",
            ),
            "nothing" => match self.spot {
                Spot::Favourites => words(
                    "No favourites yet",
                    "The star beside a name puts somebody here.",
                    "",
                ),
                Spot::Group(_) => words("Nobody is in this group", "", "Add people…"),
                Spot::Unsaved => words(
                    "Nobody here",
                    "Everybody you wrote to is in your contacts.",
                    "",
                ),
                _ => words("", "", ""),
            },
            "directory" => self.directory_page(),
            _ => words("", "", ""),
        }
    }

    fn directory_page(&self) -> (String, String, &'static str) {
        let name = self.directory_of().map_or("", |(name, _)| name);
        let (text, action) = match &self.looking {
            Looking::Not => ("Type a name and press Enter.".to_owned(), ""),
            Looking::Permission(_) => (format!("my-mail may not search {name} yet."), "Try again"),
            Looking::Asked => (format!("Searching {name}…"), ""),
            Looking::Found { .. } if self.directory.is_empty() => {
                (format!("Nobody at {name} matches"), "")
            }
            Looking::Found { .. } => (String::new(), ""),
            Looking::Closed => (format!("{name} doesn't let its directory be searched."), ""),
            Looking::Offline => ("You're offline".to_owned(), "Try again"),
            Looking::NoAnswer => (format!("{name}'s directory didn't answer."), "Try again"),
        };
        (String::new(), text, action)
    }

    /// An account of the list whose contacts can't be asked for before it is signed in again.
    fn signed_out(&self) -> Option<AccountId> {
        let mut of = self.of_list().into_iter();
        let one = of.find(|known| known.trouble == Some(my_mail_core::Trouble::SignInAgain));
        one.map(|known| known.account)
    }

    fn banner(&self, data: &MailData) -> Bar {
        // Before the first contacts came the page says it.
        if let Some(account) = self.signed_out().filter(|_| self.state() != "offline") {
            return Bar {
                id: "sign-in".to_owned(),
                icon: "warning",
                title: "",
                text: sign_in_words(data, account),
                actions: vec![Action::new("sign-in", "Sign in", "", "secondary")],
            };
        }
        let needs = self
            .needs()
            .filter(|known| !known.is_asked_later && !self.here().is_empty());
        let Some(known) = needs else {
            return Bar::default();
        };
        let (title, text) = permission_words(data, known.account);
        Bar {
            id: "permission".to_owned(),
            icon: "people",
            title,
            text,
            actions: vec![
                Action::new("allow", "Allow contacts", "", "primary"),
                Action::new("later", "Not now", "", "secondary"),
            ],
        }
    }

    pub(crate) fn face(&self, data: &MailData, sort: ContactSort) -> Face {
        let state = self.state();
        let (page_title, page_text, page_action) = self.page(state, data);
        let title = if self.search.is_empty() {
            self.title(data)
        } else {
            "Results".to_owned()
        };
        let count =
            if self.search.is_empty() || self.listed.as_ref().is_none_or(|listed| !listed.is_cut) {
                number(self.total())
            } else {
                format!("{}+", number(self.total()))
            };
        let ticked = u32::try_from(self.ticks.len()).unwrap_or(u32::MAX);
        let everything = self.selecting && ticked > 0 && ticked >= self.total();
        let is_open = matches!(state, "ready") && self.total() > 0;
        Face {
            state,
            page_title,
            page_text,
            page_action,
            title,
            count_text: if is_open || (state == "directory" && self.total() > 0) {
                count
            } else {
                String::new()
            },
            sorts: self.sorts(sort),
            current_row: self
                .chosen
                .as_ref()
                .map_or(-1, |chosen| small(self.row_of(chosen.stop))),
            selecting: self.selecting,
            marked_count: small(ticked),
            marked_text: if self.selecting {
                format!("{} selected", number(ticked))
            } else {
                String::new()
            },
            everything,
            select_all_text: if self.selecting
                && is_open
                && !everything
                && self.spot != Spot::Unsaved
            {
                format!("Select all {}", number(self.total()))
            } else {
                String::new()
            },
            search_text: self.search.clone(),
            banner: self.banner(data),
            menu: self.menu.clone(),
        }
    }

    /// What the status bar says while the contacts are on the screen: the list with its number, and how many changes are on their way.
    pub(crate) fn status(&self, data: &MailData) -> Option<(String, u32)> {
        if !self.is_shown {
            return None;
        }
        let face = self.face(data, ContactSort::default());
        let text = if face.count_text.is_empty() {
            face.title
        } else {
            format!("{} · {}", face.title, face.count_text)
        };
        let accounts = self.pane.iter().flat_map(|pane| &pane.accounts);
        Some((text, accounts.map(waiting).sum()))
    }

    fn title(&self, data: &MailData) -> String {
        match self.spot {
            Spot::Everybody => "All contacts".to_owned(),
            Spot::Favourites => "Favourites".to_owned(),
            Spot::Unsaved => "Written to, not saved".to_owned(),
            Spot::Contacts(account) => format!("{} · Contacts", data.name(account)),
            Spot::Group(group) => {
                let groups = self
                    .pane
                    .iter()
                    .flat_map(|pane| &pane.accounts)
                    .flat_map(|known| &known.groups);
                groups
                    .into_iter()
                    .find(|one| one.id == group)
                    .map(|one| one.name.clone())
                    .unwrap_or_default()
            }
            Spot::Directory(_) => self
                .directory_of()
                .map(|(name, _)| name.to_owned())
                .unwrap_or_default(),
        }
    }

    /// Those one wrote to stand by how often that was, and what was found by how well it fits.
    fn sorts(&self, sort: ContactSort) -> Vec<Sort> {
        if !self.search.is_empty() || matches!(self.spot, Spot::Unsaved | Spot::Directory(_)) {
            return Vec::new();
        }
        let one = |id, text, which| Sort {
            id,
            text,
            chosen: sort == which,
        };
        vec![
            one("first", "Sort by first name", ContactSort::FirstName),
            one("last", "Sort by last name", ContactSort::LastName),
        ]
    }

    pub(crate) fn set_sort(&mut self, id: &str) {
        let sort = match id {
            "first" => ContactSort::FirstName,
            "last" => ContactSort::LastName,
            _ => return,
        };
        self.does(Does::Setting(SettingChange::ContactSort(sort)));
    }

    // ----- Choosing -----

    pub(crate) fn choose(&mut self, row: i32) {
        if let Some(stop) = self.stop_at(row) {
            self.anchor = None;
            self.choose_stop(stop);
        }
    }

    fn choose_stop(&mut self, stop: u32) {
        self.chosen = Some(Chosen {
            stop,
            who: self.who(stop),
        });
        self.opens = true;
        self.open_if_known();
    }

    /// Opens the page of the chosen one, once.
    fn open_if_known(&mut self) {
        if !self.opens {
            return;
        }
        let Some(who) = self.chosen.as_ref().and_then(|chosen| chosen.who.clone()) else {
            return;
        };
        self.opens = false;
        match who {
            Who::Contact(contact) => self.does(Does::Open(Opened::Person(contact))),
            Who::Unsaved(address) => self.does(Does::Open(Opened::Unsaved(address))),
            Who::Group(group) => self.does(Does::Open(Opened::Group(group))),
            Who::Directory(at) => {
                let (Spot::Directory(account), Some(person)) =
                    (self.spot, self.directory.get(at).cloned())
                else {
                    return;
                };
                let company = self
                    .directory_of()
                    .map(|(name, _)| name.to_owned())
                    .unwrap_or_default();
                self.does(Does::Directory {
                    account,
                    company,
                    person: Box::new(person),
                });
            }
        }
    }

    fn reveal(&mut self) {
        if let Some(chosen) = &self.chosen {
            let row = small(self.row_of(chosen.stop));
            self.does(Does::Reveal(row));
        }
    }

    /// Up and down; a page is more than one.
    pub(crate) fn step(&mut self, step: i32) {
        self.anchor = None;
        if let Some(stop) = self.beside(step) {
            self.choose_stop(stop);
            self.reveal();
        }
    }

    fn beside(&self, step: i32) -> Option<u32> {
        let last = self.stops().checked_sub(1)?;
        Some(match &self.chosen {
            Some(chosen) => chosen.stop.saturating_add_signed(step).min(last),
            None if step < 0 => last,
            None => 0,
        })
    }

    pub(crate) fn step_to(&mut self, what: &str) {
        let Some(last) = self.stops().checked_sub(1) else {
            return;
        };
        self.anchor = None;
        match what {
            "first" => self.choose_stop(0),
            "last" => self.choose_stop(last),
            _ => return,
        }
        self.reveal();
    }

    /// A letter was typed: to the first one under it. `false` for what is no letter.
    pub(crate) fn go_to_letter(&mut self, text: &str) -> bool {
        let mut signs = text.chars();
        let (Some(sign), None) = (signs.next(), signs.next()) else {
            return false;
        };
        if !sign.is_alphabetic() {
            return false;
        }
        let is_it = |letter: &Option<char>| {
            letter.is_some_and(|letter| letter.to_lowercase().eq(sign.to_lowercase()))
        };
        let mut first = self.group_count();
        let mut found = None;
        for (letter, count) in self.letters() {
            if is_it(letter) {
                found = Some(first);
                break;
            }
            first += count;
        }
        if let Some(stop) = found {
            self.anchor = None;
            self.choose_stop(stop);
            self.reveal();
        }
        true
    }

    /// Somebody from another place is chosen, when they are in the list.
    pub(crate) fn go_to_person(&mut self, contact: ContactId) {
        self.go_to(Spot::Everybody);
        self.chosen = Some(Chosen {
            stop: 0,
            who: Some(Who::Contact(contact)),
        });
        self.does(Does::Open(Opened::Person(contact)));
    }

    // ----- Ticking -----

    pub(crate) fn set_selecting(&mut self, on: bool) {
        self.selecting = on;
        self.ticks.clear();
        (self.anchor, self.filling, self.then) = (None, None, None);
    }

    /// The person of a row, who can be ticked when it is known who that is.
    fn person_at(&self, stop: u32) -> Option<&ContactRow> {
        match self.rows.get(&stop.checked_sub(self.group_count())?)? {
            Row::Person(row) => Some(row),
            Row::Unsaved(_) => None,
        }
    }

    pub(crate) fn toggle(&mut self, row: i32) {
        let Some(stop) = self.stop_at(row) else {
            return;
        };
        let Some(person) = self.person_at(stop).cloned() else {
            return;
        };
        self.selecting = true;
        if self.ticks.remove(&person.contact).is_none() {
            self.tick(&person);
        }
        // The next range begins here.
        self.anchor = Some((stop, self.ticks.clone()));
    }

    fn tick(&mut self, row: &ContactRow) {
        let ticked = Ticked {
            name: row.name.clone(),
            address: row.address.clone(),
        };
        self.ticks.insert(row.contact, ticked);
    }

    /// Ticks from where the last one was to this row.
    pub(crate) fn toggle_to(&mut self, row: i32) {
        if let Some(stop) = self.stop_at(row) {
            self.range_to(stop);
        }
    }

    /// One more row with the keys. The chosen one goes along; its page stays.
    pub(crate) fn extend(&mut self, by: i32) {
        let Some(stop) = self.beside(by) else {
            return;
        };
        self.range_to(stop);
        self.chosen = Some(Chosen {
            stop,
            who: self.who(stop),
        });
        self.opens = false;
        self.reveal();
    }

    fn range_to(&mut self, stop: u32) {
        if matches!(self.spot, Spot::Unsaved | Spot::Directory(_)) {
            return;
        }
        let from = self.chosen.as_ref().map_or(stop, |chosen| chosen.stop);
        let (from, before) = self
            .anchor
            .clone()
            .unwrap_or_else(|| (from, self.ticks.clone()));
        self.selecting = true;
        self.ticks.clone_from(&before);
        self.anchor = Some((from, before));
        let groups = self.group_count();
        let (first, last) = (from.min(stop).saturating_sub(groups), from.max(stop));
        let Some(last) = last.checked_sub(groups) else {
            return;
        };
        self.fill(Filling {
            next: first,
            end: last + 1,
            is_all: false,
        });
    }

    /// Ticks everybody, or nobody when everybody is ticked.
    pub(crate) fn toggle_all(&mut self) {
        if matches!(self.spot, Spot::Unsaved | Spot::Directory(_)) {
            return;
        }
        let is_all =
            self.selecting && !self.ticks.is_empty() && self.ticks.len() >= self.total() as usize;
        self.set_selecting(true);
        if !is_all {
            self.fill(Filling {
                next: 0,
                end: self.total(),
                is_all: true,
            });
        }
    }

    /// Ticks who is known, and asks for the rows of those who are not.
    fn fill(&mut self, mut filling: Filling) {
        self.filling = None;
        while filling.next < filling.end {
            let Some(row) = self.rows.get(&filling.next).cloned() else {
                self.asked = (filling.next, MOST.min(filling.end - filling.next));
                let (from, most) = self.asked;
                self.filling = Some(filling);
                self.ask(ContactsCommand::Rows { from, most });
                return;
            };
            if let Row::Person(row) = row {
                self.tick(&row);
            }
            filling.next += 1;
        }
        if let Some(deal) = self.then.take() {
            self.deal(deal);
        }
    }

    /// More rows came: those ticked are looked at anew, as everybody may stand somewhere else.
    fn fill_on(&mut self, listed: &Listed) {
        // Whoever left the list is not ticked any more, as far as that can be seen.
        if listed.total == 0 {
            self.ticks.clear();
        }
        let Some(mut filling) = self.filling.take() else {
            return;
        };
        if filling.is_all {
            filling.end = listed.total;
        }
        filling.end = filling.end.min(listed.total);
        self.fill(filling);
    }

    // ----- Doing -----

    fn deal(&mut self, deal: Deal) {
        if self.filling.is_some() {
            // Not all of them are known yet.
            self.then = Some(deal);
            return;
        }
        let contacts: Vec<ContactId> = self.ticks.keys().copied().collect();
        if contacts.is_empty() {
            return;
        }
        match deal {
            Deal::Write => {
                let to = self.ticks.values().filter(|one| !one.address.is_empty());
                let to = to
                    .map(|one| (one.name.clone(), one.address.clone()))
                    .collect();
                self.does(Does::Write { account: None, to });
            }
            Deal::Groups => self.does(Does::Groups(contacts)),
            Deal::Star(on) => self.ask(ContactsCommand::Do(Deed::Star { contacts, on })),
            Deal::Delete => {
                self.set_selecting(false);
                self.ask(ContactsCommand::Do(Deed::Delete(contacts)));
            }
        }
    }

    pub(crate) fn toggle_favourite(&mut self, row: i32) {
        let person = self.stop_at(row).and_then(|stop| self.person_at(stop));
        if let Some((contact, on)) = person.map(|row| (row.contact, !row.is_favourite)) {
            self.ask(ContactsCommand::Do(Deed::Star {
                contacts: vec![contact],
                on,
            }));
        }
    }

    /// `Delete`: the ticked ones, or the chosen one.
    pub(crate) fn delete_chosen(&mut self) {
        if self.selecting && (!self.ticks.is_empty() || self.filling.is_some()) {
            self.deal(Deal::Delete);
        } else if let Some(Chosen {
            who: Some(Who::Contact(contact)),
            ..
        }) = &self.chosen
        {
            let contact = *contact;
            self.ask(ContactsCommand::Do(Deed::Delete(vec![contact])));
        }
    }

    /// Fills the menu of a row; -1 is about those ticked.
    pub(crate) fn open_menu(&mut self, row: i32) {
        self.about = self.about_row(row);
        let own = |id| place_key(KeyPlace::Contacts, id);
        self.menu = match &self.about {
            None => Vec::new(),
            Some(About::Ticked) => {
                let mut lines = Vec::new();
                if self.ticks.values().any(|one| !one.address.is_empty()) {
                    lines.push(MenuLine::new("1", "write", "Write mail", own("write")));
                }
                lines.extend([
                    MenuLine::new("2", "favourite", "Add to Favourites", ""),
                    MenuLine::new("2", "not-favourite", "Take out of Favourites", ""),
                    MenuLine::new("2", "groups", "Groups…", ""),
                    MenuLine::new("3", "delete", "Delete", own("delete")).destructive(),
                ]);
                lines
            }
            Some(About::Person(row)) => {
                let mut lines = Vec::new();
                if !row.address.is_empty() {
                    lines.push(MenuLine::new("1", "write", "Write mail", own("write")));
                    lines.push(MenuLine::new("1", "copy-address", "Copy the address", ""));
                }
                let star = if row.is_favourite {
                    ("not-favourite", "Take out of Favourites")
                } else {
                    ("favourite", "Add to Favourites")
                };
                lines.extend([
                    MenuLine::new("2", "edit", "Edit", own("edit")),
                    MenuLine::new("2", star.0, star.1, ""),
                    MenuLine::new("2", "groups", "Groups…", ""),
                    MenuLine::new("3", "delete", "Delete", own("delete")).destructive(),
                ]);
                lines
            }
            Some(About::Unsaved(_)) => vec![
                MenuLine::new("1", "write", "Write mail", own("write")),
                MenuLine::new("1", "copy-address", "Copy the address", ""),
                MenuLine::new("2", "add", "Add to contacts", ""),
            ],
            Some(About::Directory(_)) => vec![
                MenuLine::new("1", "write", "Write mail", own("write")),
                MenuLine::new("1", "copy-address", "Copy the address", ""),
                MenuLine::new("2", "save", "Save as a contact", ""),
            ],
            Some(About::Group(_)) => vec![
                MenuLine::new("1", "open", "Open the group", ""),
                MenuLine::new("2", "delete-group", "Delete the group", own("delete")).destructive(),
            ],
        };
    }

    fn about_row(&self, row: i32) -> Option<About> {
        if row < 0 {
            return (!self.ticks.is_empty() || self.filling.is_some()).then_some(About::Ticked);
        }
        let stop = self.stop_at(row)?;
        if let Some(group) = self.groups().get(stop as usize) {
            return Some(About::Group(group.clone()));
        }
        if let Some(Who::Directory(at)) = self.who(stop) {
            return Some(About::Directory(at));
        }
        Some(
            match self.rows.get(&stop.checked_sub(self.group_count())?)? {
                Row::Person(person) if self.ticks.contains_key(&person.contact) => About::Ticked,
                Row::Person(person) => About::Person(person.clone()),
                Row::Unsaved(one) => About::Unsaved(one.clone()),
            },
        )
    }

    pub(crate) fn run_menu(&mut self, command: &str) {
        let Some(about) = self.about.clone() else {
            return;
        };
        match about {
            About::Ticked => match command {
                "write" => self.deal(Deal::Write),
                "groups" => self.deal(Deal::Groups),
                "favourite" => self.deal(Deal::Star(true)),
                "not-favourite" => self.deal(Deal::Star(false)),
                "delete" => self.deal(Deal::Delete),
                _ => {}
            },
            About::Person(row) => {
                let contacts = vec![row.contact];
                match command {
                    "write" => self.does(Does::Write {
                        account: None,
                        to: vec![(row.name, row.address)],
                    }),
                    "copy-address" => self.does(Does::Copy(row.address)),
                    "edit" => self.does(Does::Edit {
                        contact: row.contact,
                        at: "",
                    }),
                    "groups" => self.does(Does::Groups(contacts)),
                    "favourite" | "not-favourite" => self.ask(ContactsCommand::Do(Deed::Star {
                        contacts,
                        on: command == "favourite",
                    })),
                    "delete" => self.ask(ContactsCommand::Do(Deed::Delete(contacts))),
                    _ => {}
                }
            }
            About::Unsaved(one) => match command {
                "write" => self.does(Does::Write {
                    account: None,
                    to: vec![(one.name, one.address)],
                }),
                "copy-address" => self.does(Does::Copy(one.address)),
                "add" => self.ask(ContactsCommand::Do(Deed::Add {
                    name: one.name,
                    address: one.address,
                    account: None,
                })),
                _ => {}
            },
            About::Directory(at) => {
                let (Spot::Directory(account), Some(person)) =
                    (self.spot, self.directory.get(at).cloned())
                else {
                    return;
                };
                let address = person
                    .card
                    .emails
                    .first()
                    .map(|email| email.address.clone())
                    .unwrap_or_default();
                match command {
                    "write" => self.does(Does::Write {
                        account: Some(account),
                        to: vec![(person.name, address)],
                    }),
                    "copy-address" => self.does(Does::Copy(address)),
                    "save" => self.does(Does::New(Box::new(NewContact {
                        card: person.card,
                        account: Some(account),
                    }))),
                    _ => {}
                }
            }
            About::Group(group) => match command {
                "open" => self.does(Does::Open(Opened::Group(group.id))),
                "delete-group" => self.ask(ContactsCommand::Do(Deed::DeleteGroup(group.id))),
                _ => {}
            },
        }
    }

    /// The button of the page that stands in the list's place.
    pub(crate) fn page_acted(&mut self) {
        match self.state() {
            "empty" => match self
                .needs()
                .filter(|_| self.here().is_empty())
                .map(|known| known.account)
            {
                Some(account) => self.does(Does::Allow(account, Permission::Contacts)),
                None => self.does(Does::New(Box::new(NewContact {
                    account: self.account(),
                    ..NewContact::default()
                }))),
            },
            "no-account" => self.does(Does::AddAccount),
            "offline" => match self.signed_out() {
                Some(account) => self.does(Does::SignIn(account)),
                None => self.ask(ContactsCommand::Refresh),
            },
            "nothing" => {
                if let (Spot::Group(group), true) = (self.spot, self.search.is_empty()) {
                    let name = self.title(&MailData::default());
                    self.does(Does::People { group, name });
                }
            }
            "directory" => {
                let words = match &self.looking {
                    Looking::Permission(words) => words.clone(),
                    Looking::Offline | Looking::NoAnswer => self.words.clone(),
                    _ => return,
                };
                self.ask_directory(&words);
            }
            _ => {}
        }
    }

    fn account(&self) -> Option<AccountId> {
        account_of(self.spot, self.pane.as_ref())
    }

    pub(crate) fn banner_acted(&mut self, id: &str) {
        if id == "sign-in" {
            if let Some(account) = self.signed_out() {
                self.does(Does::SignIn(account));
            }
            return;
        }
        let Some(account) = self.needs().map(|known| known.account) else {
            return;
        };
        match id {
            "allow" => self.does(Does::Allow(account, Permission::Contacts)),
            "later" => self.ask(ContactsCommand::AskLater {
                account,
                later: true,
            }),
            _ => {}
        }
    }

    // ----- The company's directory -----

    /// `Enter`, or a press on "Try again": only now is anybody asked.
    pub(crate) fn ask_directory(&mut self, text: &str) {
        let Spot::Directory(account) = self.spot else {
            return;
        };
        let words = text.trim();
        if words.is_empty() {
            return;
        }
        match self.directory_of() {
            Some((_, true)) => {
                self.looking = Looking::Permission(words.to_owned());
                self.does(Does::Allow(account, Permission::Directory));
            }
            Some((_, false)) => self.look_for(words.to_owned()),
            None => {}
        }
    }

    fn look_for(&mut self, words: String) {
        let Spot::Directory(account) = self.spot else {
            return;
        };
        self.request += 1;
        self.looking = Looking::Asked;
        self.directory.clear();
        self.chosen = None;
        self.does(Does::Nobody);
        self.words.clone_from(&words);
        self.ask(ContactsCommand::AskDirectory {
            request: self.request,
            account,
            words,
        });
    }

    fn directory_told(&mut self, found: &Found) {
        self.looking = match found {
            Found::People { people, is_cut } => {
                self.directory.clone_from(people);
                Looking::Found { is_cut: *is_cut }
            }
            Found::NotAllowed => Looking::Permission(self.words.clone()),
            Found::Closed => Looking::Closed,
            Found::Trouble(my_mail_core::Trouble::Offline) => Looking::Offline,
            Found::Trouble(_) => Looking::NoAnswer,
        };
        // Whoever does not see the list hears what came of it.
        let text = match u32::try_from(self.directory.len()).unwrap_or(u32::MAX) {
            0 => self.directory_page().1,
            1 => "1 person found".to_owned(),
            count => format!("{} people found", number(count)),
        };
        self.does(Does::Announce(text));
    }
}

/// The account a new contact is kept in, when contacts of one account are shown.
pub(crate) fn account_of(spot: Spot, pane: Option<&Pane>) -> Option<AccountId> {
    match spot {
        Spot::Contacts(account) => Some(account),
        Spot::Group(group) => {
            let mut accounts = pane.into_iter().flat_map(|pane| &pane.accounts);
            accounts
                .find(|known| known.groups.iter().any(|one| one.id == group))
                .map(|known| known.account)
        }
        _ => None,
    }
}

/// As the calendar says it.
fn sign_in_words(data: &MailData, account: AccountId) -> String {
    let name = data.name(account);
    format!("Sign in again to keep the contacts of {name} up to date.")
}

/// Why the contacts of an account are not here.
fn permission_words(data: &MailData, account: AccountId) -> (&'static str, String) {
    let server = match server(data, account) {
        "The server" => "the server",
        name => name,
    };
    (
        "Your contacts are not here yet",
        format!(
            "my-mail needs one more permission from {server} to show your contacts. Your mail goes on as before."
        ),
    )
}

#[cfg(test)]
#[path = "contacts_view_tests.rs"]
pub(crate) mod tests;
