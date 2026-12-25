//! The page at the right (DESIGN §3.37): somebody in the contacts, a group, somebody one wrote to, or somebody a company's directory gave.
//! Plain Rust, tested without Qt.

use my_mail_core::contacts::{
    Access, ContactAbilities, ContactCard, ContactField, ContactGroups, ContactId, ContactsCommand,
    ContactsEvent, Deed, DirectoryPerson, GroupPage, Lately, OccurrenceTime, Opened, Page, Pane,
    PaneAccount, PersonPage, Stopped, Unsaved, Why,
};
use my_mail_core::{AccountId, MessageId, Timestamp, initials};

use super::contacts_doing::{Does, NewContact};
use super::contacts_text::{
    self as words, Action, Bar, MenuLine, job_line, kind_behind, number, people, spoken,
};
use super::mail_data::MailData;
use super::when::Calendar;

/// So many of the last things with somebody are shown.
const LATELY: usize = 3;
/// So many people without an address are named each; more are counted.
const NAMED: usize = 3;

/// A line of the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Field {
    pub(crate) id: String,
    /// Stands on the first of its kind only.
    pub(crate) label: &'static str,
    pub(crate) value: String,
    pub(crate) note: String,
    pub(crate) action: &'static str,
    pub(crate) action_text: &'static str,
    pub(crate) copies: bool,
    pub(crate) multiline: bool,
    pub(crate) spoken: String,
}

/// Something that was with somebody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Past {
    pub(crate) kind: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) title: String,
    pub(crate) time: String,
    pub(crate) spoken: String,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) what: &'static str,
    pub(crate) initials: String,
    pub(crate) name: String,
    pub(crate) subtitle: String,
    pub(crate) favourite: bool,
    pub(crate) star_text: &'static str,
    pub(crate) star_tip: &'static str,
    pub(crate) toolbar: Vec<Action>,
    pub(crate) actions: Vec<Action>,
    pub(crate) fields: Vec<Field>,
    pub(crate) lately: Vec<Past>,
    pub(crate) lately_known: bool,
    pub(crate) foot: String,
    pub(crate) foot_action: &'static str,
    pub(crate) notices: Vec<Bar>,
    pub(crate) locked: bool,
    pub(crate) lock_text: String,
    pub(crate) spoken_name: String,
    pub(crate) menu: Vec<MenuLine>,
}

/// Somebody a directory gave.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FromDirectory {
    account: AccountId,
    company: String,
    person: DirectoryPerson,
}

/// Where something of the past leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leads {
    Message(MessageId),
    Calendar,
}

/// The page.
#[derive(Debug, Default)]
pub(crate) struct DetailsView {
    pane: Pane,
    data: MailData,
    /// What was asked for. The page before stays until this one is here.
    opened: Option<Opened>,
    page: Option<Page>,
    directory: Option<FromDirectory>,
    menu: Vec<MenuLine>,
    effects: Vec<Does>,
}

/// Whether nothing of somebody can be changed anywhere.
fn is_locked(page: &PersonPage) -> bool {
    !page.parts.iter().any(|part| part.place.rights.change)
}

/// Whether they can be deleted somewhere.
fn can_go(page: &PersonPage) -> bool {
    page.parts.iter().any(|part| part.place.rights.delete)
}

fn is_page_of(page: &Page, opened: &Opened) -> bool {
    match (page, opened) {
        (Page::Person(page), Opened::Person(contact)) => {
            page.contact == *contact || page.parts.iter().any(|part| part.contact == *contact)
        }
        (Page::Group(page), Opened::Group(group)) => page.group.id == *group,
        (Page::Unsaved { person, .. }, Opened::Unsaved(address)) => {
            person.address.eq_ignore_ascii_case(address)
        }
        (Page::Gone(gone), opened) => gone == opened,
        _ => false,
    }
}

/// The name one calls somebody by.
fn first_name(card: &ContactCard, name: &str) -> String {
    let given = card.name.given.trim();
    let word = if given.is_empty() {
        name.split_whitespace().next().unwrap_or(name)
    } else {
        given
    };
    word.to_owned()
}

fn write(text: impl Into<String>) -> Action {
    Action::new("write", text, "mail", "primary")
}

fn mail_with(name: &str) -> Action {
    Action::new(
        "mail-with",
        format!("Mail with {name}"),
        "search",
        "secondary",
    )
}

impl DetailsView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    fn does(&mut self, does: Does) {
        self.effects.push(does);
    }

    fn ask(&mut self, command: ContactsCommand) {
        self.does(Does::Send(command));
    }

    pub(crate) fn set_data(&mut self, data: &MailData) {
        self.data.clone_from(data);
    }

    // ----- What is open -----

    pub(crate) fn open(&mut self, opened: Opened) {
        self.menu.clear();
        self.directory = None;
        self.opened = Some(opened.clone());
        self.ask(ContactsCommand::Open(opened));
    }

    pub(crate) fn open_directory(
        &mut self,
        account: AccountId,
        company: String,
        person: DirectoryPerson,
    ) {
        self.leave();
        self.directory = Some(FromDirectory {
            account,
            company,
            person,
        });
    }

    /// Nobody is chosen.
    pub(crate) fn leave(&mut self) {
        self.menu.clear();
        self.page = None;
        self.directory = None;
        if self.opened.take().is_some() {
            self.ask(ContactsCommand::Close);
        }
    }

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        match event {
            ContactsEvent::Pane(pane) => self.pane = (**pane).clone(),
            ContactsEvent::Page(page)
                if self
                    .opened
                    .as_ref()
                    .is_some_and(|opened| is_page_of(page, opened)) =>
            {
                self.page = Some((**page).clone());
            }
            _ => {}
        }
    }

    fn person(&self) -> Option<&PersonPage> {
        match &self.page {
            Some(Page::Person(page)) => Some(page),
            _ => None,
        }
    }

    fn known(&self, account: AccountId) -> Option<&PaneAccount> {
        self.pane
            .accounts
            .iter()
            .find(|known| known.account == account)
    }

    fn can(&self, account: AccountId) -> Option<&ContactAbilities> {
        self.known(account)?.can.as_ref()
    }

    fn stopped(&self) -> &[Stopped] {
        match &self.page {
            Some(Page::Person(page)) => &page.stopped,
            Some(Page::Group(page)) => &page.stopped,
            _ => &[],
        }
    }

    // ----- What is shown -----

    pub(crate) fn face(&self, now: Timestamp, calendar: &Calendar) -> Face {
        let mut face = if let Some(from) = &self.directory {
            directory_face(from)
        } else {
            match &self.page {
                None => Face {
                    what: "none",
                    ..Face::default()
                },
                Some(Page::Gone(_)) => Face {
                    what: "gone",
                    ..Face::default()
                },
                Some(Page::Person(page)) => self.person_face(page, calendar),
                Some(Page::Group(page)) => self.group_face(page),
                Some(Page::Unsaved { person, .. }) => unsaved_face(person),
            }
        };
        if let Some(lately) = self.lately() {
            face.lately = past(lately, now, calendar)
                .into_iter()
                .map(|(_, past, _)| past)
                .collect();
            face.lately_known = true;
        }
        let stopped = self.stopped().iter().enumerate();
        let mut notices: Vec<Bar> = stopped
            .map(|(at, stopped)| self.stopped_bar(at, stopped, calendar))
            .collect();
        notices.append(&mut face.notices);
        face.notices = notices;
        face.menu.clone_from(&self.menu);
        face
    }

    fn lately(&self) -> Option<&Lately> {
        match self.page.as_ref().filter(|_| self.directory.is_none())? {
            Page::Person(page) => Some(&page.lately),
            Page::Unsaved { lately, .. } => Some(lately),
            Page::Group(_) | Page::Gone(_) => None,
        }
    }

    fn person_face(&self, page: &PersonPage, calendar: &Calendar) -> Face {
        let card = &page.card;
        let address = card.emails.first().map_or("", |email| &email.address);
        let locked = is_locked(page);
        let has_groups = page.parts.iter().any(|part| {
            let groups = self.can(part.place.account).map(|can| can.groups);
            part.place.rights.change && groups.is_some_and(|groups| groups != ContactGroups::None)
        });
        let mut toolbar = Vec::new();
        if locked {
            if self.takes_copies() {
                toolbar.push(Action::new(
                    "copy-here",
                    "Copy to my contacts",
                    "plus",
                    "words",
                ));
            }
        } else {
            toolbar.push(Action::new("edit", "Edit", "pencil", "words"));
            if has_groups {
                toolbar.push(Action::new("groups", "Groups…", "people", "words"));
            }
        }
        if can_go(page) {
            toolbar.push(Action::new("delete", "Delete", "delete", "icon"));
        }
        toolbar.push(Action::new("more", "More", "more", "icon"));
        let mut actions = Vec::new();
        if !address.is_empty() {
            actions = vec![
                write("Write mail"),
                mail_with(&first_name(card, &page.name)),
            ];
        }
        let mut places: Vec<String> = Vec::new();
        for part in &page.parts {
            let place = words::place(&self.data, &part.place);
            if !places.contains(&place) {
                places.push(place);
            }
        }
        let is_joined = page.parts.len() > 1;
        let foot = match (is_joined, places.len()) {
            (true, 2..) => format!("{}. Shown as one.", places.join(", and ")),
            (true, _) => format!(
                "{}, {} times. Shown as one.",
                places.concat(),
                page.parts.len()
            ),
            _ => places.concat(),
        };
        let subtitle = job_line(&card.job_title, &card.company);
        let star = page.star.is_on;
        Face {
            what: "person",
            initials: initials(&page.name, address),
            name: page.name.clone(),
            favourite: star,
            star_text: if star {
                "In Favourites"
            } else {
                "Add to Favourites"
            },
            star_tip: match (star, page.star.is_here) {
                (true, true) => "Take out of Favourites. Kept on this computer",
                (true, false) => "Take out of Favourites",
                (false, _) => "",
            },
            toolbar,
            actions,
            fields: self.fields(page, calendar),
            foot,
            foot_action: if is_joined { "Separate" } else { "" },
            notices: self.unread_bars(page, calendar),
            locked,
            lock_text: if locked {
                self.lock_text(page)
            } else {
                String::new()
            },
            spoken_name: spoken(&[
                &page.name,
                &card.job_title,
                &card.company,
                if star { "favourite" } else { "" },
            ]),
            subtitle,
            ..Face::default()
        }
    }

    /// Whether some address book takes a copy.
    fn takes_copies(&self) -> bool {
        let places = self
            .pane
            .accounts
            .iter()
            .filter(|known| known.access == Access::Here && known.is_shown);
        places
            .flat_map(|known| &known.places)
            .any(|place| place.rights.add)
    }

    fn lock_text(&self, page: &PersonPage) -> String {
        let Some(part) = page.parts.first() else {
            return String::new();
        };
        format!(
            "From {}. This address book can only be read.",
            words::place(&self.data, &part.place)
        )
    }

    fn fields(&self, page: &PersonPage, calendar: &Calendar) -> Vec<Field> {
        let mut fields = card_fields(&page.card, calendar);
        // What one account says beside what is shown of all.
        let has_more = page
            .parts
            .iter()
            .filter(|part| !part.more.is_empty())
            .count();
        for part in &page.parts {
            for more in &part.more {
                let label = field_label(more.field);
                let note = if has_more > 0 && page.parts.len() > 1 {
                    self.data.name(part.place.account)
                } else {
                    ""
                };
                let place = fields.iter().rposition(|field| field.label == label);
                let line = Field {
                    id: format!("m{}", fields.len()),
                    label,
                    value: more.text.clone(),
                    note: note.to_owned(),
                    multiline: matches!(more.field, ContactField::Notes | ContactField::Addresses),
                    spoken: spoken(&[label, &more.text, note]),
                    ..Field::default()
                };
                match place {
                    // Under the one that is of its kind, whose label stands for both.
                    Some(at) => fields.insert(at + 1, Field { label: "", ..line }),
                    None => fields.push(line),
                }
            }
        }
        fields
    }

    /// Contacts of theirs that could not be read.
    fn unread_bars(&self, page: &PersonPage, calendar: &Calendar) -> Vec<Bar> {
        let parts = page.parts.iter().enumerate();
        let stuck = parts.filter_map(|(at, part)| Some((at, part, part.stuck_since?)));
        stuck
            .map(|(at, part, since)| Bar {
                id: format!("stuck-{at}"),
                icon: "warning",
                title: "",
                text: format!(
                    "What stands here is from {}. {} didn't give this contact since then.",
                    calendar.moment(since),
                    words::server(&self.data, part.place.account)
                ),
                actions: vec![Action::new("refresh", "Try again", "", "secondary")],
            })
            .collect()
    }

    fn stopped_bar(&self, at: usize, stopped: &Stopped, calendar: &Calendar) -> Bar {
        let actions = match &stopped.why {
            Why::ChangedElsewhere { .. } => vec![
                Action::new("take", "Take that over", "", "secondary"),
                Action::new("keep", "Keep mine", "", "secondary"),
            ],
            Why::MayBeDone | Why::NoRoom | Why::Failed { .. } => {
                vec![Action::new("again", "Try again", "", "secondary")]
            }
            Why::PlaceGone => vec![Action::new(
                "discard",
                "Discard this change",
                "",
                "secondary",
            )],
        };
        let is_question = matches!(stopped.why, Why::ChangedElsewhere { .. } | Why::MayBeDone);
        Bar {
            id: format!("change-{at}"),
            icon: if is_question { "info" } else { "error" },
            title: "",
            text: words::stopped(stopped, &self.data, calendar),
            actions,
        }
    }

    fn group_face(&self, page: &GroupPage) -> Face {
        let group = &page.group;
        let count = people(group.people);
        let reached = u32::try_from(page.addresses.len()).unwrap_or(u32::MAX);
        let mut toolbar = Vec::new();
        if page.can_change {
            toolbar.push(Action::new("rename", "Rename", "pencil", "words"));
            toolbar.push(Action::new(
                "delete-group",
                "Delete the group",
                "delete",
                "icon",
            ));
        }
        toolbar.push(Action::new("more", "More", "more", "icon"));
        let mut actions = Vec::new();
        if reached > 0 {
            let all = if reached == 1 && group.people <= 1 {
                "Write mail".to_owned()
            } else if reached >= group.people {
                format!("Write to all {}", number(reached))
            } else {
                format!("Write to {}", number(reached))
            };
            actions.push(write(all));
        }
        if page.can_change {
            actions.push(Action::new(
                "add-people",
                "Add people…",
                "plus",
                "secondary",
            ));
        }
        let mut notices = Vec::new();
        if reached > 1 {
            notices.push(Bar {
                id: "group-mail".to_owned(),
                icon: "info",
                text: "A message to the group goes to each person in it. They see each other's addresses, unless you use Bcc.".to_owned(),
                ..Bar::default()
            });
        }
        let without = &page.without_address;
        if without.len() > NAMED {
            let count = people(u32::try_from(without.len()).unwrap_or(u32::MAX));
            notices.push(Bar {
                id: "no-addresses".to_owned(),
                icon: "warning",
                text: format!(
                    "{count} have no email address, so mail to the group doesn't reach them."
                ),
                ..Bar::default()
            });
        } else {
            notices.extend(without.iter().map(|(contact, name)| Bar {
                id: format!("no-address-{}", contact.raw()),
                icon: "warning",
                title: "",
                text: format!(
                    "{name} has no email address, so mail to the group doesn't reach them."
                ),
                actions: vec![Action::new(
                    "add-address",
                    "Add an address",
                    "",
                    "secondary",
                )],
            }));
        }
        Face {
            what: "group",
            name: group.name.clone(),
            subtitle: format!("{count} · {}", self.data.name(group.account)),
            toolbar,
            actions,
            notices,
            spoken_name: spoken(&["Group", &group.name, &count]),
            ..Face::default()
        }
    }

    // ----- What the user does -----

    pub(crate) fn act(&mut self, id: &str) {
        if let Some(from) = self.directory.clone() {
            self.act_on_directory(id, from);
            return;
        }
        match self.page.clone() {
            Some(Page::Person(page)) => self.act_on_person(id, &page),
            Some(Page::Group(page)) => self.act_on_group(id, page),
            Some(Page::Unsaved { person, .. }) => match id {
                "write" => self.does(Does::Write {
                    account: None,
                    to: vec![(person.name, person.address)],
                }),
                "mail-with" => self.does(Does::MailWith(vec![person.address])),
                "add-to-contacts" => {
                    let Unsaved { name, address } = person;
                    self.ask(ContactsCommand::Do(Deed::Add {
                        name,
                        address,
                        account: None,
                    }));
                }
                _ => {}
            },
            Some(Page::Gone(_)) | None => {}
        }
    }

    fn act_on_person(&mut self, id: &str, page: &PersonPage) {
        let contact = page.contact;
        let addresses = || page.card.emails.iter().map(|email| email.address.clone());
        match id {
            "edit" if !is_locked(page) => self.does(Does::Edit { contact, at: "" }),
            "groups" if !is_locked(page) => self.does(Does::Groups(vec![contact])),
            "delete" if can_go(page) => {
                self.ask(ContactsCommand::Do(Deed::Delete(vec![contact])));
                self.does(Does::Finished);
            }
            "copy-here" => self.ask(ContactsCommand::Do(Deed::Copy { contact, to: None })),
            "write" => {
                if let Some(address) = addresses().next() {
                    self.write_to(page, address);
                }
            }
            "mail-with" => self.does(Does::MailWith(addresses().collect())),
            _ => {}
        }
    }

    /// From the account they are in, when that is one alone.
    fn write_to(&mut self, page: &PersonPage, address: String) {
        let mut accounts: Vec<AccountId> =
            page.parts.iter().map(|part| part.place.account).collect();
        accounts.dedup();
        let account = if let [account] = accounts[..] {
            Some(account)
        } else {
            None
        };
        self.does(Does::Write {
            account,
            to: vec![(page.name.clone(), address)],
        });
    }

    fn act_on_group(&mut self, id: &str, page: GroupPage) {
        let group = page.group;
        match id {
            "write" => {
                let to = page
                    .addresses
                    .into_iter()
                    .map(|one| (one.name, one.address))
                    .collect();
                self.does(Does::Write {
                    account: Some(group.account),
                    to,
                });
            }
            "add-people" if page.can_change => self.does(Does::People {
                group: group.id,
                name: group.name,
            }),
            "rename" if page.can_change => self.does(Does::Rename(group.id)),
            "delete-group" if page.can_change => {
                self.ask(ContactsCommand::Do(Deed::DeleteGroup(group.id)));
                self.does(Does::Finished);
            }
            _ => {}
        }
    }

    fn act_on_directory(&mut self, id: &str, from: FromDirectory) {
        let FromDirectory {
            account, person, ..
        } = from;
        let address = person
            .card
            .emails
            .first()
            .map(|email| email.address.clone());
        match (id, address) {
            ("write", Some(address)) => self.does(Does::Write {
                account: Some(account),
                to: vec![(person.name, address)],
            }),
            ("save-contact", _) => self.does(Does::New(Box::new(NewContact {
                card: person.card,
                account: Some(account),
            }))),
            _ => {}
        }
    }

    fn field(&self, index: i32, calendar: &Calendar) -> Option<Field> {
        let index = usize::try_from(index).ok()?;
        self.face(Timestamp::now(), calendar)
            .fields
            .into_iter()
            .nth(index)
    }

    pub(crate) fn act_field(&mut self, index: i32, calendar: &Calendar) {
        let Some(field) = self.field(index, calendar) else {
            return;
        };
        match field.action {
            "write" => match (self.person().cloned(), self.directory.clone()) {
                (_, Some(from)) => self.act_on_directory("write", from),
                (Some(page), None) => self.write_to(&page, field.value),
                (None, None) => self.act("write"),
            },
            "open-page" => self.does(Does::Web(web_address(&field.value))),
            _ => {}
        }
    }

    pub(crate) fn copy_field(&mut self, index: i32, calendar: &Calendar) {
        if let Some(field) = self.field(index, calendar).filter(|field| field.copies) {
            self.does(Does::Copy(field.value));
        }
    }

    pub(crate) fn open_lately(&mut self, index: i32, calendar: &Calendar) {
        let past = self
            .lately()
            .map(|lately| past(lately, Timestamp::now(), calendar))
            .unwrap_or_default();
        let leads = usize::try_from(index)
            .ok()
            .and_then(|index| past.get(index))
            .map(|(_, _, leads)| *leads);
        match leads {
            Some(Leads::Message(message)) => self.does(Does::Message(message)),
            Some(Leads::Calendar) => self.does(Does::ShowCalendar),
            None => {}
        }
    }

    pub(crate) fn toggle_favourite(&mut self) {
        if let Some((contact, on)) = self.person().map(|page| (page.contact, !page.star.is_on)) {
            self.ask(ContactsCommand::Do(Deed::Star {
                contacts: vec![contact],
                on,
            }));
        }
    }

    pub(crate) fn separate(&mut self) {
        if let Some(contact) = self
            .person()
            .filter(|page| page.parts.len() > 1)
            .map(|page| page.contact)
        {
            self.ask(ContactsCommand::Do(Deed::Separate(contact)));
        }
    }

    /// The menu under "More".
    pub(crate) fn open_menu(&mut self, _id: &str) {
        let accounts: Vec<AccountId> = match &self.page {
            Some(Page::Person(page)) => page.parts.iter().map(|part| part.place.account).collect(),
            Some(Page::Group(page)) => vec![page.group.account],
            _ => Vec::new(),
        };
        self.menu = vec![MenuLine::new(
            "1",
            "find-duplicates",
            "Find duplicates…",
            "",
        )];
        if self.stopped().iter().any(can_be_discarded) {
            self.menu.push(MenuLine::new(
                "1",
                "discard-change",
                "Discard this change",
                "",
            ));
        }
        if accounts
            .iter()
            .any(|account| words::is_microsoft(&self.data, *account))
        {
            let text = "Outlook's contact lists can't be read by other apps.";
            self.menu
                .push(MenuLine::sentence("2", "contact-lists", text));
        }
    }

    pub(crate) fn run_menu(&mut self, command: &str) {
        match command {
            "find-duplicates" => self.does(Does::Twins),
            "discard-change" => {
                let changes: Vec<_> = self
                    .stopped()
                    .iter()
                    .filter(|one| can_be_discarded(one))
                    .map(|one| one.change)
                    .collect();
                for change in changes {
                    self.ask(ContactsCommand::LetGo { change });
                }
            }
            _ => {}
        }
    }

    pub(crate) fn notice_acted(&mut self, notice: &str, id: &str) {
        if let Some(contact) = notice
            .strip_prefix("no-address-")
            .and_then(|raw| raw.parse().ok())
        {
            if let Some(contact) = ContactId::from_raw(contact) {
                self.does(Does::Edit {
                    contact,
                    at: "email",
                });
            }
            return;
        }
        if notice.starts_with("stuck-") {
            self.ask(ContactsCommand::Refresh);
            return;
        }
        let at = notice
            .strip_prefix("change-")
            .and_then(|at| at.parse::<usize>().ok());
        let Some(change) = at
            .and_then(|at| self.stopped().get(at))
            .map(|stopped| stopped.change)
        else {
            return;
        };
        match id {
            "take" => self.ask(ContactsCommand::Decide {
                change,
                theirs: true,
            }),
            "keep" => self.ask(ContactsCommand::Decide {
                change,
                theirs: false,
            }),
            "again" => self.ask(ContactsCommand::Again { change }),
            "discard" => self.ask(ContactsCommand::LetGo { change }),
            _ => {}
        }
    }
}

/// A question is answered, not given up.
fn can_be_discarded(stopped: &Stopped) -> bool {
    !matches!(stopped.why, Why::ChangedElsewhere { .. })
}

/// A page's address as the browser takes it. Without a scheme it is a page like any other.
fn web_address(text: &str) -> String {
    let text = text.trim();
    if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    }
}

fn unsaved_face(person: &Unsaved) -> Face {
    let name = if person.name.is_empty() {
        &person.address
    } else {
        &person.name
    };
    Face {
        what: "unsaved",
        initials: initials(&person.name, &person.address),
        name: name.clone(),
        actions: vec![
            write("Write mail"),
            Action::new("add-to-contacts", "Add to contacts", "plus", "secondary"),
            mail_with(&first_name(&ContactCard::default(), name)),
        ],
        fields: vec![email_field(0, "Email", &person.address, "")],
        spoken_name: name.clone(),
        ..Face::default()
    }
}

fn directory_face(from: &FromDirectory) -> Face {
    let card = &from.person.card;
    let address = card.emails.first().map_or("", |email| &email.address);
    let mut actions = vec![Action::new(
        "save-contact",
        "Save as a contact",
        "plus",
        "secondary",
    )];
    if !address.is_empty() {
        actions.insert(0, write("Write mail"));
    }
    let emails = card.emails.iter().enumerate();
    Face {
        what: "directory",
        initials: initials(&from.person.name, address),
        name: from.person.name.clone(),
        subtitle: format!("Found at {}", from.company),
        actions,
        fields: emails.map(|(at, email)| email_field(at, if at == 0 { "Email" } else { "" }, &email.address, "")).collect(),
        notices: vec![Bar {
            id: "directory".to_owned(),
            icon: "info",
            text: "The company's directory gives a name and an address. A job, phone or department would need an administrator's approval.".to_owned(),
            ..Bar::default()
        }],
        spoken_name: spoken(&[&from.person.name, &format!("found at {}", from.company)]),
        ..Face::default()
    }
}

fn email_field(at: usize, label: &'static str, address: &str, note: &str) -> Field {
    Field {
        id: format!("e{at}"),
        label,
        value: address.to_owned(),
        note: note.to_owned(),
        action: "write",
        copies: true,
        spoken: spoken(&["Email", address, note]),
        ..Field::default()
    }
}

/// What a line of a kind is called in front.
const fn field_label(field: ContactField) -> &'static str {
    match field {
        ContactField::Name => "Name",
        ContactField::Nickname => "Nickname",
        ContactField::Company => "Company",
        ContactField::Department => "Department",
        ContactField::JobTitle => "Job title",
        ContactField::Emails => "Email",
        ContactField::Phones => "Phone",
        ContactField::Addresses => "Address",
        ContactField::Pages => "Website",
        ContactField::Chats => "Chat",
        ContactField::Birthday => "Birthday",
        ContactField::Notes => "Notes",
    }
}

fn card_fields(card: &ContactCard, calendar: &Calendar) -> Vec<Field> {
    let first = |at: usize, label: &'static str| if at == 0 { label } else { "" };
    let mut fields = Vec::new();
    for (at, email) in card.emails.iter().enumerate() {
        fields.push(email_field(
            at,
            first(at, "Email"),
            &email.address,
            kind_behind(&email.label),
        ));
    }
    let mut add =
        |id: String, label: &'static str, called: &'static str, value: String, note: &str| {
            if !value.trim().is_empty() {
                let spoken = spoken(&[called, &value, note]);
                fields.push(Field {
                    id,
                    label,
                    value,
                    note: note.to_owned(),
                    spoken,
                    ..Field::default()
                });
            }
        };
    for (at, phone) in card.phones.iter().enumerate() {
        add(
            format!("p{at}"),
            first(at, "Phone"),
            "Phone",
            phone.number.clone(),
            kind_behind(&phone.label),
        );
    }
    for (at, address) in card.addresses.iter().enumerate() {
        add(
            format!("a{at}"),
            first(at, "Address"),
            "Address",
            words::postal(address),
            kind_behind(&address.label),
        );
    }
    for (at, page) in card.pages.iter().enumerate() {
        add(
            format!("w{at}"),
            first(at, "Website"),
            "Website",
            page.address.clone(),
            kind_behind(&page.label),
        );
    }
    for (at, chat) in card.chats.iter().enumerate() {
        let note = if chat.service.is_empty() {
            kind_behind(&chat.label)
        } else {
            &chat.service
        };
        add(
            format!("c{at}"),
            first(at, "Chat"),
            "Chat",
            chat.address.clone(),
            note,
        );
    }
    add(
        "b0".to_owned(),
        "Birthday",
        "Birthday",
        words::birthday(&card.birthday, calendar),
        "",
    );
    add(
        "k0".to_owned(),
        "Nickname",
        "Nickname",
        card.nickname.clone(),
        "",
    );
    add(
        "d0".to_owned(),
        "Department",
        "Department",
        card.department.clone(),
        "",
    );
    add("n0".to_owned(), "Notes", "Notes", card.notes.clone(), "");
    for field in &mut fields {
        match field.id.as_bytes().first() {
            Some(b'p' | b'c' | b'a') => field.copies = true,
            Some(b'w') => {
                field.copies = true;
                field.action = "open-page";
            }
            _ => {}
        }
        field.multiline = matches!(field.id.as_bytes().first(), Some(b'a' | b'n'));
    }
    fields
}

/// The last things there were with somebody, the newest first.
fn past(lately: &Lately, now: Timestamp, calendar: &Calendar) -> Vec<(Timestamp, Past, Leads)> {
    let mut all = Vec::new();
    for one in &lately.messages {
        let subject = one.subject.as_str();
        let title = if subject.is_empty() {
            "(No subject)"
        } else {
            subject
        };
        all.push((
            one.at,
            "message",
            "mail",
            title.to_owned(),
            calendar.moment(one.at),
            Leads::Message(one.message),
        ));
    }
    for file in &lately.files {
        all.push((
            file.at,
            "file",
            "attachment",
            file.name.clone(),
            calendar.moment(file.at),
            Leads::Message(file.message),
        ));
    }
    for event in &lately.meetings {
        // One of a whole day has no time of its own: it stands where its day begins at Greenwich.
        let (at, time) = match event.time {
            OccurrenceTime::Timed(start, _) => (start, calendar.moment(start)),
            OccurrenceTime::AllDay(first, _) => (
                Timestamp::from_unix_millis(i64::from(first.epoch_days()) * 24 * 3_600_000),
                calendar.brief(first),
            ),
        };
        if at <= now {
            let title = event.title.as_str();
            let title = if title.is_empty() {
                "(No title)"
            } else {
                title
            };
            all.push((
                at,
                "meeting",
                "calendar",
                title.to_owned(),
                time,
                Leads::Calendar,
            ));
        }
    }
    all.sort_by_key(|(at, ..)| std::cmp::Reverse(*at));
    all.truncate(LATELY);
    let called = |kind: &str| match kind {
        "message" => "Message",
        "file" => "File",
        _ => "Meeting",
    };
    all.into_iter()
        .map(|(at, kind, icon, title, time, leads)| {
            let spoken = spoken(&[called(kind), &title, &time]);
            (
                at,
                Past {
                    kind,
                    icon,
                    title,
                    time,
                    spoken,
                },
                leads,
            )
        })
        .collect()
}

#[cfg(test)]
#[path = "contact_page_tests.rs"]
pub(crate) mod tests;
