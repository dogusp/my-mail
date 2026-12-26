//! What the interface asks of the contacts, and what it is told. Everything a contact says was written by somebody else: it is text and
//! nothing more. `Debug` shows nobody.

use std::fmt;

use my_mail_model::{
    AccountId, ContactAbilities, ContactCard, ContactField, ContactGroupId, ContactId, ContactMore,
    ContactPlaceId, ContactRights, DirectoryPerson, ItemChangeId, Timestamp,
};
use my_mail_store::{ContactRow, KnownPerson, Lately, SameBy, ShownGroup, Waits};

use super::form::{FormCard, Trouble as FormTrouble};
use crate::agenda::Trouble;

/// Which contacts are listed.
#[derive(Clone, PartialEq, Eq)]
pub enum Listing {
    /// Everybody, each person once.
    Everybody,
    /// The favourites among them.
    Favourites,
    /// Whom one wrote to and who is in no contacts.
    Unsaved,
    /// The contacts of an account.
    Account(AccountId),
    /// The contacts in a group.
    Group(ContactGroupId),
    /// Those who have these words in anything they say, and the groups that are called so.
    Found(String),
}

/// What the interface asks for. `Debug` shows neither names nor addresses.
#[derive(Clone, PartialEq, Eq)]
pub enum ContactsCommand {
    /// The contacts are on the screen, and this list is open. Answered with [`ContactsEvent::Listed`] and [`ContactsEvent::Pane`], and again
    /// whenever something in them is different. `request` comes back with it.
    Show {
        /// The number of this list; a higher one than before.
        request: u64,
        /// Which contacts.
        of: Listing,
        /// The first row whose texts are needed.
        from: u32,
        /// How many rows' texts are.
        most: u32,
    },
    /// Other rows of the open list are in sight.
    Rows {
        /// The first one.
        from: u32,
        /// How many.
        most: u32,
    },
    /// The contacts left the screen.
    Hide,
    /// Where somebody stands in the open list: [`ContactsEvent::At`].
    Where {
        /// Any of their contacts.
        contact: ContactId,
    },
    /// Opens the page of somebody, of a group, or of somebody who is in no contacts: [`ContactsEvent::Page`].
    Open(Opened),
    /// Closes it.
    Close,
    /// The small card of whoever has this address: [`ContactsEvent::Card`].
    Card {
        /// The address, as the message says it.
        address: String,
        /// The name that stands beside it there.
        name: String,
        /// The account whose message it is: somebody new is kept there if that is possible.
        account: Option<AccountId>,
    },
    /// Closes it.
    CloseCard,
    /// The form for somebody who is there: [`ContactsEvent::Form`].
    Edit {
        /// The number of this form, which comes back with everything about it.
        form: u64,
        /// Any of their contacts.
        contact: ContactId,
    },
    /// The form for somebody new.
    New {
        /// The number of this form.
        form: u64,
        /// What is filled in already.
        card: Box<ContactCard>,
        /// The account whose message or directory it comes from; it is kept there if that is possible.
        account: Option<AccountId>,
    },
    /// The form was closed without saving.
    CloseForm,
    /// Saves what the open form says: [`ContactsEvent::Saved`] or [`ContactsEvent::NotSaved`].
    Save {
        /// Its number.
        form: u64,
        /// The version of the [`Form`] that the user changed.
        version: u64,
        /// Where somebody new is kept.
        place: Option<ContactPlaceId>,
        /// What the form says now.
        card: Box<FormCard>,
        /// The groups they are in now.
        groups: Vec<ContactGroupId>,
    },
    /// Does something at once: [`ContactsEvent::Did`] or [`ContactsEvent::NotDone`].
    Do(Deed),
    /// Takes back what [`ContactsEvent::Did`] with this number told of: [`ContactsEvent::Undone`].
    Undo {
        /// The number.
        did: u64,
    },
    /// What the user decided about a change that somebody else's stood in the way of.
    Decide {
        /// The change, of [`Stopped`].
        change: ItemChangeId,
        /// "Take that over"; otherwise "Keep mine".
        theirs: bool,
    },
    /// Tries a change that failed once more.
    Again {
        /// The change.
        change: ItemChangeId,
    },
    /// Gives it up.
    LetGo {
        /// The change.
        change: ItemChangeId,
    },
    /// The groups these people could be in, and how many of them are: [`ContactsEvent::Groups`].
    Groups {
        /// The number of this question.
        request: u64,
        /// Whom, by any of their contacts.
        contacts: Vec<ContactId>,
    },
    /// Who could be added to a group: [`ContactsEvent::Beside`].
    Beside {
        /// The number of this question; a higher one than before.
        request: u64,
        /// The group.
        group: ContactGroupId,
        /// What was typed to find them; empty for the first ones of all.
        words: String,
    },
    /// Looks for contacts that may be the same person: [`ContactsEvent::Twins`].
    Twins,
    /// Searches the directory of an account's organisation: [`ContactsEvent::Directory`]. **To be sent only when the user pressed for it**:
    /// what was typed leaves the computer with it.
    AskDirectory {
        /// The number of this search. Its upper half says who asks: what the same one asked before is dropped, and what others
        /// asked goes on beside it.
        request: u64,
        /// The account.
        account: AccountId,
        /// What was typed.
        words: String,
    },
    /// "Not now", to the question whether my-mail may read an account's contacts; `false` asks again.
    AskLater {
        /// The account.
        account: AccountId,
        /// Not now.
        later: bool,
    },
    /// Shows the contacts of an account, or shows and reads them nowhere any more.
    SetShown {
        /// The account.
        account: AccountId,
        /// Whether they are shown.
        shown: bool,
    },
    /// The left pane alone, and again whenever it is different: for the settings, which show how the accounts stand.
    Pane,
    /// Everything is read again, also where there was something in the way.
    Refresh,
}

impl ContactsCommand {
    /// Which command it is, for a log.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Show { .. } => "Show",
            Self::Rows { .. } => "Rows",
            Self::Hide => "Hide",
            Self::Where { .. } => "Where",
            Self::Open(_) => "Open",
            Self::Close => "Close",
            Self::Card { .. } => "Card",
            Self::CloseCard => "CloseCard",
            Self::Edit { .. } => "Edit",
            Self::New { .. } => "New",
            Self::CloseForm => "CloseForm",
            Self::Save { .. } => "Save",
            Self::Do(_) => "Do",
            Self::Undo { .. } => "Undo",
            Self::Decide { .. } => "Decide",
            Self::Again { .. } => "Again",
            Self::LetGo { .. } => "LetGo",
            Self::Groups { .. } => "Groups",
            Self::Beside { .. } => "Beside",
            Self::Twins => "Twins",
            Self::AskDirectory { .. } => "AskDirectory",
            Self::AskLater { .. } => "AskLater",
            Self::SetShown { .. } => "SetShown",
            Self::Pane => "Pane",
            Self::Refresh => "Refresh",
        }
    }
}

impl fmt::Debug for ContactsCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.kind())
    }
}

/// Whose page is opened.
#[derive(Clone, PartialEq, Eq)]
pub enum Opened {
    /// Somebody, by any of their contacts.
    Person(ContactId),
    /// A group.
    Group(ContactGroupId),
    /// Somebody one wrote to, by the address.
    Unsaved(String),
}

/// Something that is done at once, without a form.
#[derive(Clone, PartialEq, Eq)]
pub enum Deed {
    /// Deletes these people, in every account they are in.
    Delete(Vec<ContactId>),
    /// Makes them favourites, or takes them out.
    Star {
        /// Whom.
        contacts: Vec<ContactId>,
        /// Into the favourites.
        on: bool,
    },
    /// Who joins a group and who leaves it. Of a person the contacts in the group's account are meant.
    Members {
        /// The group.
        group: ContactGroupId,
        /// Whom to add.
        join: Vec<ContactId>,
        /// Whom to take out.
        leave: Vec<ContactId>,
    },
    /// Makes a group.
    MakeGroup {
        /// In this account.
        account: AccountId,
        /// Its name.
        name: String,
        /// Who is in it.
        contacts: Vec<ContactId>,
    },
    /// Gives a group another name.
    RenameGroup {
        /// The group.
        group: ContactGroupId,
        /// The name.
        name: String,
    },
    /// Deletes a group; its people stay.
    DeleteGroup(ContactGroupId),
    /// Shows somebody who is in several accounts as several people again.
    Separate(ContactId),
    /// These two are not the same person: they are not offered as [`ContactsEvent::Twins`] any more.
    KeepApart(ContactId, ContactId),
    /// Makes one of the two: what only the other one says is written to the first, and the other one is deleted.
    Join {
        /// Who stays.
        one: ContactId,
        /// Who goes.
        other: ContactId,
    },
    /// Adds somebody with a name and an address, where the form would keep them.
    Add {
        /// The name.
        name: String,
        /// The address.
        address: String,
        /// The account whose message or directory it comes from.
        account: Option<AccountId>,
    },
    /// Copies somebody into an address book.
    Copy {
        /// Whom.
        contact: ContactId,
        /// Where to; `None` for the first that can take them.
        to: Option<ContactPlaceId>,
    },
}

/// What the interface is told. `Debug` shows nobody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactsEvent {
    /// The left pane, and how the accounts stand.
    Pane(Box<Pane>),
    /// The open list.
    Listed(Box<Listed>),
    /// The answer to [`ContactsCommand::Where`].
    At {
        /// Who was asked for.
        contact: ContactId,
        /// Their row, the first is 0; `None` when they are not in the list.
        row: Option<u32>,
    },
    /// The open page.
    Page(Box<Page>),
    /// The small card.
    Card(Box<PersonCard>),
    /// What the open form is about, and again when that changed elsewhere.
    Form(Box<Form>),
    /// The form was saved; it is over.
    Saved {
        /// Its number.
        form: u64,
        /// Who it was about, or was made; `None` when nothing was different.
        contact: Option<ContactId>,
    },
    /// The form can't be saved as it is, and stays open.
    NotSaved {
        /// Its number.
        form: u64,
        /// What is in the way, in the order of the form.
        troubles: Vec<FormTrouble>,
    },
    /// Something was done.
    Did {
        /// Its number, for [`ContactsCommand::Undo`]; `None` when it can't be taken back.
        did: Option<u64>,
        /// What.
        what: Did,
    },
    /// It was not done, and nothing is different.
    NotDone(NotDone),
    /// The answer to [`ContactsCommand::Undo`].
    Undone {
        /// The number.
        did: u64,
        /// It was taken back; otherwise it was too late, or somebody else changed it since.
        in_time: bool,
    },
    /// The groups of all accounts these people have contacts in, in the order of the accounts and by name.
    Groups {
        /// The number of the question.
        request: u64,
        /// The groups that can be changed.
        groups: Vec<GroupChoice>,
        /// The accounts a new group with some of these people can be made in.
        accounts: Vec<AccountId>,
    },
    /// Who could be added to a group: people of its account who are not in it, by name.
    Beside {
        /// The number of the question.
        request: u64,
        /// The group.
        group: ContactGroupId,
        /// Who.
        people: Vec<ContactRow>,
        /// There are more than these.
        is_cut: bool,
    },
    /// Contacts that may be the same person, the first [`MOST_TWINS`] pairs.
    Twins(Vec<Twin>),
    /// What a search in a directory found.
    Directory {
        /// The number of the search.
        request: u64,
        /// The account.
        account: AccountId,
        /// What came of it.
        found: Found,
    },
    /// A change stopped after it was said to be done. It stands on the page of whom it is about as well.
    Ended(Box<Stopped>),
}

impl ContactsEvent {
    /// Which event it is, for a log.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Pane(_) => "ContactsPane",
            Self::Listed(_) => "ContactsListed",
            Self::At { .. } => "ContactAt",
            Self::Page(_) => "ContactPage",
            Self::Card(_) => "ContactCard",
            Self::Form(_) => "ContactForm",
            Self::Saved { .. } => "ContactSaved",
            Self::NotSaved { .. } => "ContactNotSaved",
            Self::Did { .. } => "ContactsDid",
            Self::NotDone(_) => "ContactsNotDone",
            Self::Undone { .. } => "ContactsUndone",
            Self::Groups { .. } => "ContactGroups",
            Self::Beside { .. } => "ContactsBeside",
            Self::Twins(_) => "ContactTwins",
            Self::Directory { .. } => "ContactsDirectory",
            Self::Ended(_) => "ContactsEnded",
        }
    }
}

/// So many pairs of [`ContactsEvent::Twins`] are told at once.
pub const MOST_TWINS: usize = 50;

/// The left pane.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pane {
    /// How many people there are.
    pub all: u32,
    /// The favourites among them.
    pub favourites: u32,
    /// Whom one wrote to and who is in no contacts.
    pub unsaved: u32,
    /// The accounts, in the user's order.
    pub accounts: Vec<PaneAccount>,
}

/// An account in the left pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneAccount {
    /// Which.
    pub account: AccountId,
    /// Whether my-mail may read its contacts.
    pub access: Access,
    /// "Not now" was said to asking for that.
    pub is_asked_later: bool,
    /// They are shown and read.
    pub is_shown: bool,
    /// How many contacts it has.
    pub people: u32,
    /// Its groups by name.
    pub groups: Vec<ShownGroup>,
    /// Its address books.
    pub places: Vec<Place>,
    /// What can be done there; `None` when it has no contacts.
    pub can: Option<ContactAbilities>,
    /// The directory of its organisation.
    pub directory: Directory,
    /// The first reading is not through.
    pub is_loading: bool,
    /// What is in the way of reading and writing.
    pub trouble: Option<Trouble>,
    /// How many changes are on their way.
    pub waiting: u32,
}

/// Whether my-mail may read an account's contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// The account keeps none.
    None,
    /// The provider's permission is missing ([`Permission::Contacts`](crate::Permission::Contacts)).
    Needed,
    /// Yes.
    Here,
}

/// An account's directory.
#[derive(Clone, PartialEq, Eq)]
pub enum Directory {
    /// It has none.
    None,
    /// It can be searched.
    Here {
        /// The organisation, by the part of the account's address behind the `@`: nobody says another name.
        name: String,
        /// The permission ([`Permission::Directory`](crate::Permission::Directory)) has to be asked for first.
        needs_permission: bool,
    },
}

/// An address book.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    /// Which.
    pub id: ContactPlaceId,
    /// Its account.
    pub account: AccountId,
    /// Its name; empty for the only one, or the main one, of an account that gives it none.
    pub name: String,
    /// The one a new contact goes to.
    pub is_main: bool,
    /// What may be done in it.
    pub rights: ContactRights,
}

/// The open list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// The number of [`ContactsCommand::Show`].
    pub request: u64,
    /// Which list.
    pub of: Listing,
    /// How many rows it has, headings not among them.
    pub total: u32,
    /// Its headings in their order, with how many rows stand under each; `None` for names that begin with no letter. Empty for what a
    /// search found, and for those one wrote to, who stand by how often that was.
    pub letters: Vec<(Option<char>, u32)>,
    /// The first of [`Self::rows`].
    pub from: u32,
    /// The rows that were asked for.
    pub rows: Vec<Row>,
    /// The groups a search found, before its people.
    pub groups: Vec<ShownGroup>,
    /// A search found more people than it shows.
    pub is_cut: bool,
}

/// A row of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Somebody in the contacts.
    Person(ContactRow),
    /// Somebody one wrote to.
    Unsaved(Unsaved),
}

/// Somebody who is in no contacts.
#[derive(Clone, PartialEq, Eq)]
pub struct Unsaved {
    /// The name they give themselves; empty when they give none.
    pub name: String,
    /// The address.
    pub address: String,
}

impl From<&KnownPerson> for Unsaved {
    fn from(person: &KnownPerson) -> Self {
        Self {
            name: person.name.as_str().to_owned(),
            address: person.address.as_str().to_owned(),
        }
    }
}

/// The open page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    /// Somebody.
    Person(Box<PersonPage>),
    /// A group.
    Group(GroupPage),
    /// Somebody one wrote to.
    Unsaved {
        /// Who.
        person: Unsaved,
        /// What there was with them.
        lately: Lately,
    },
    /// Who was open is not there any more.
    Gone(Opened),
}

/// Somebody, in all their accounts together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonPage {
    /// The contact that was opened, or the first that is left.
    pub contact: ContactId,
    /// Their name.
    pub name: String,
    /// What they say, each thing once.
    pub card: ContactCard,
    /// Whether they are a favourite, and where that is kept.
    pub star: Star,
    /// Their contacts.
    pub parts: Vec<Part>,
    /// Changes that failed or ask something.
    pub stopped: Vec<Stopped>,
    /// What there was with them.
    pub lately: Lately,
}

/// The star of a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Star {
    /// It is set.
    pub is_on: bool,
    /// Only this computer keeps it, or would, in one of their accounts at least: that has no place for it.
    pub is_here: bool,
}

/// One contact of a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Which.
    pub contact: ContactId,
    /// Where it is.
    pub place: Place,
    /// The groups it is in.
    pub groups: Vec<ContactGroupId>,
    /// Whether the server has it as it is shown.
    pub waits: Waits,
    /// What it says beside [`PersonPage::card`], which has room for each thing once: a second note, or another company than another account
    /// says. The form doesn't show it, and changes nothing of it.
    pub more: Vec<ContactMore>,
    /// Not all of it is here yet.
    pub is_loading: bool,
    /// It could not be read since then.
    pub stuck_since: Option<Timestamp>,
}

/// A change that stopped.
#[derive(Clone, PartialEq, Eq)]
pub struct Stopped {
    /// Which, for [`ContactsCommand::Decide`], [`ContactsCommand::Again`] and [`ContactsCommand::LetGo`].
    pub change: ItemChangeId,
    /// The account.
    pub account: AccountId,
    /// Whom it is about.
    pub contact: Option<ContactId>,
    /// The group it is about.
    pub group: Option<ContactGroupId>,
    /// The name of the person or the group.
    pub name: String,
    /// What was to be done.
    pub what: Wanted,
    /// Why it stopped.
    pub why: Why,
}

/// What a change is to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// Make a contact.
    Add,
    /// Save a contact.
    Save,
    /// Delete a contact.
    Delete,
    /// Set or take a star.
    Star,
    /// Make a group.
    AddGroup,
    /// Rename a group.
    RenameGroup,
    /// Delete a group.
    DeleteGroup,
    /// Change who is in a group.
    Members,
}

/// Why a change stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Somebody else changed the same. [`ContactsCommand::Decide`] ends it.
    ChangedElsewhere {
        /// These fields; none for the name of a group.
        fields: Vec<ContactField>,
        /// What they say now; `None` when that is not known here.
        now: Option<Box<ContactCard>>,
        /// What the user wanted them to say.
        wanted: Option<Box<ContactCard>>,
    },
    /// Nobody can say whether it was done. [`ContactsCommand::Again`] does it, once more perhaps.
    MayBeDone,
    /// The account keeps no more of these.
    NoRoom,
    /// Its address book is not there any more; it can only be given up.
    PlaceGone,
    /// The server refused it, or never answered.
    Failed {
        /// For whoever opens the details.
        details: String,
    },
}

/// A group.
#[derive(Clone, PartialEq, Eq)]
pub struct GroupPage {
    /// As in the left pane.
    pub group: ShownGroup,
    /// Whom mail to the group reaches, each address once.
    pub addresses: Vec<GroupAddress>,
    /// Who has no address, with their contact.
    pub without_address: Vec<(ContactId, String)>,
    /// It is there only as long as somebody is in it.
    pub ends_when_empty: bool,
    /// Its people may be changed.
    pub can_change: bool,
    /// Changes of it that failed or ask something.
    pub stopped: Vec<Stopped>,
}

/// A group some people could be in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupChoice {
    /// As in the left pane.
    pub group: ShownGroup,
    /// So many of the people are in it.
    pub inside: u32,
    /// So many of them have a contact in its account.
    pub of: u32,
    /// It is there only as long as somebody is in it.
    pub ends_when_empty: bool,
}

/// Somebody mail to a group reaches.
#[derive(Clone, PartialEq, Eq)]
pub struct GroupAddress {
    /// Their contact; `None` for an address the group names alone.
    pub contact: Option<ContactId>,
    /// The name; empty when there is none.
    pub name: String,
    /// The address.
    pub address: String,
}

/// The small card.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonCard {
    /// The address that was asked for.
    pub address: String,
    /// The name to show.
    pub name: String,
    /// Who it is; `None` for somebody in no contacts.
    pub known: Option<KnownCard>,
    /// The first mail from them that is on this computer.
    pub first_mail: Option<Timestamp>,
    /// The next meeting with them, or the one going on.
    pub next: Option<my_mail_store::FoundEvent>,
    /// Where they would be added; `None` when no account keeps contacts.
    pub adds_to: Option<AccountId>,
}

/// What the small card says of somebody in the contacts.
#[derive(Clone, PartialEq, Eq)]
pub struct KnownCard {
    /// The contact.
    pub contact: ContactId,
    /// The job.
    pub job: String,
    /// The company.
    pub company: String,
    /// Their phone numbers, the first is the one to call.
    pub phones: Vec<my_mail_model::ContactPhone>,
    /// The star.
    pub star: Star,
}

/// What a form shows, and what can be said in it.
#[derive(Clone, PartialEq, Eq)]
pub struct Form {
    /// Its number.
    pub form: u64,
    /// Its version, for [`ContactsCommand::Save`]: another one when it changed elsewhere. [`merged`](super::merged) puts what was typed on top.
    pub version: u64,
    /// Whether it can be filled in.
    pub state: FormState,
    /// Who it is about; `None` for somebody new.
    pub contact: Option<ContactId>,
    /// What they say.
    pub card: FormCard,
    /// The accounts they are in, with what each can keep; for somebody new those they can be kept in.
    pub places: Vec<FormPlace>,
    /// Where somebody new is kept unless the user says otherwise.
    pub place: Option<ContactPlaceId>,
    /// The groups of these accounts, with whether they are in it.
    pub groups: Vec<(ShownGroup, bool)>,
    /// What can't be changed, as not all of it is here.
    pub locked: Vec<ContactField>,
}

/// Whether a form can be filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormState {
    /// Some of the contact is still read.
    Loading,
    /// Yes.
    Ready,
    /// The contact is not there any more, or nothing of it may be changed.
    Gone,
}

/// Where a form writes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormPlace {
    /// The address book.
    pub place: Place,
    /// What it can keep.
    pub can: ContactAbilities,
}

/// What was done.
#[derive(Clone, PartialEq, Eq)]
pub enum Did {
    /// People were deleted.
    Deleted {
        /// The first one's account, to say whose server it was when an Undo comes too late.
        account: AccountId,
        /// The first one's name.
        name: String,
        /// How many.
        people: u32,
    },
    /// They are favourites now, or no more.
    Starred {
        /// The first one's name.
        name: String,
        /// How many.
        people: u32,
        /// Into the favourites.
        on: bool,
        /// Only this computer keeps that, for one of them at least.
        is_here: bool,
    },
    /// People came into a group or left it.
    Members {
        /// The group.
        group: ContactGroupId,
        /// Its name.
        name: String,
        /// So many joined.
        joined: u32,
        /// So many left.
        left: u32,
    },
    /// A group was made.
    MadeGroup {
        /// Which.
        group: Option<ContactGroupId>,
        /// Its name.
        name: String,
        /// How many are in it.
        people: u32,
    },
    /// It has another name.
    RenamedGroup {
        /// The new one.
        name: String,
    },
    /// It was deleted.
    DeletedGroup {
        /// Its name.
        name: String,
    },
    /// Somebody is shown as several people again.
    Separated {
        /// Their name.
        name: String,
        /// As how many.
        people: u32,
    },
    /// Two contacts stay two.
    KeptApart,
    /// Two became one.
    Joined {
        /// Their name.
        name: String,
    },
    /// Somebody was added.
    Added {
        /// Their contact, to edit it.
        contact: Option<ContactId>,
        /// Their name.
        name: String,
        /// The account.
        account: AccountId,
    },
    /// Somebody was copied.
    Copied {
        /// The copy.
        contact: Option<ContactId>,
        /// Their name.
        name: String,
        /// Where to.
        place: Place,
    },
}

/// Why something was not done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotDone {
    /// Whoever it was about is not there any more.
    Gone,
    /// Nothing would be different.
    Nothing,
    /// The address book can only be read, or no account keeps contacts.
    NotAllowed,
    /// The account has no groups.
    NoGroups,
    /// There is a group of that name.
    NameTaken,
    /// A group needs a name.
    NoName,
    /// It is no address.
    NoAddress,
    /// The account can't keep what is to be written.
    NoRoom,
    /// It couldn't be written on this computer.
    Disk,
}

/// Two contacts of an account that may be the same person.
#[derive(Clone, PartialEq, Eq)]
pub struct Twin {
    /// The account.
    pub account: AccountId,
    /// Who would stay.
    pub one: (ContactId, ContactCard),
    /// Who would go.
    pub other: (ContactId, ContactCard),
    /// What they have in common, beside names that match.
    pub same: SameBy,
    /// What the one that stays would say.
    pub together: ContactCard,
    /// These fields say two things, or more than there is room for, and what the one that goes says would be lost.
    pub lost: Vec<ContactField>,
    /// Whether the one that goes says something my-mail doesn't show, which would be lost too; `None` when nobody can say.
    pub holds_more: Option<bool>,
}

/// What came of a search in a directory.
#[derive(Clone, PartialEq, Eq)]
pub enum Found {
    /// These people, none perhaps.
    People {
        /// Who.
        people: Vec<DirectoryPerson>,
        /// There are more.
        is_cut: bool,
    },
    /// The permission has to be asked for first; nothing was sent.
    NotAllowed,
    /// The account has no directory, or its organisation closed it.
    Closed,
    /// Something was in the way.
    Trouble(Trouble),
}

impl Stopped {
    /// It asks something; otherwise it failed.
    #[must_use]
    pub const fn is_question(&self) -> bool {
        matches!(self.why, Why::ChangedElsewhere { .. } | Why::MayBeDone)
    }
}

/// `Debug` with nothing but the name of the type, or the name of the choice.
macro_rules! hidden {
    ($($type:ident),* $(,)?) => {$(
        impl fmt::Debug for $type {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.debug_struct(stringify!($type)).finish_non_exhaustive()
            }
        }
    )*};
    ($type:ident { $($choice:pat => $name:literal),* $(,)? }) => {
        impl fmt::Debug for $type {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(match self { $($choice => $name),* })
            }
        }
    };
}
hidden!(
    Place,
    Unsaved,
    GroupPage,
    GroupAddress,
    PersonCard,
    KnownCard,
    Twin
);
hidden!(Listing {
    Self::Everybody => "Everybody", Self::Favourites => "Favourites", Self::Unsaved => "Unsaved", Self::Account(_) => "Account",
    Self::Group(_) => "Group", Self::Found(_) => "Found",
});
hidden!(Opened { Self::Person(_) => "Person", Self::Group(_) => "Group", Self::Unsaved(_) => "Unsaved" });
hidden!(Directory { Self::None => "None", Self::Here { .. } => "Here" });
hidden!(Did {
    Self::Deleted { .. } => "Deleted", Self::Starred { .. } => "Starred", Self::Members { .. } => "Members",
    Self::MadeGroup { .. } => "MadeGroup", Self::RenamedGroup { .. } => "RenamedGroup", Self::DeletedGroup { .. } => "DeletedGroup",
    Self::Separated { .. } => "Separated", Self::KeptApart => "KeptApart", Self::Joined { .. } => "Joined", Self::Added { .. } => "Added",
    Self::Copied { .. } => "Copied",
});

impl fmt::Debug for Stopped {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = formatter.debug_struct("Stopped");
        shown
            .field("change", &self.change)
            .field("what", &self.what);
        shown.field("why", &self.why).finish_non_exhaustive()
    }
}

impl fmt::Debug for Form {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = formatter.debug_struct("Form");
        shown
            .field("form", &self.form)
            .field("version", &self.version);
        shown.field("state", &self.state).finish_non_exhaustive()
    }
}

impl fmt::Debug for Found {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::People { people, is_cut } => {
                write!(
                    formatter,
                    "People({}{})",
                    people.len(),
                    if *is_cut { "+" } else { "" }
                )
            }
            Self::NotAllowed => formatter.write_str("NotAllowed"),
            Self::Closed => formatter.write_str("Closed"),
            Self::Trouble(trouble) => write!(formatter, "{trouble:?}"),
        }
    }
}

/// Where the words that were typed stand in a text, for the results of a search: byte ranges in the order of the text. A word counts where
/// a word of the text begins with it, whatever its capitals; a number wherever its digits are.
#[must_use]
pub fn marks(text: &str, typed: &str) -> Vec<(usize, usize)> {
    let lower: Vec<(usize, char)> = text
        .char_indices()
        .map(|(at, letter)| (at, one_lower(letter)))
        .collect();
    let end_of = |index: usize| lower.get(index).map_or(text.len(), |(at, _)| *at);
    let mut found = Vec::new();
    for word in typed.split_whitespace() {
        let word: Vec<char> = word.chars().map(one_lower).collect();
        let is_number = word.iter().all(char::is_ascii_digit);
        for start in 0..lower.len() {
            let begins = start == 0 || !lower[start - 1].1.is_alphanumeric();
            let fits = lower[start..].len() >= word.len()
                && lower[start..]
                    .iter()
                    .zip(&word)
                    .all(|((_, one), other)| one == other);
            if fits && (begins || is_number) {
                found.push((end_of(start), end_of(start + word.len())));
            }
        }
    }
    found.sort_unstable();
    // Two words that overlap are one mark.
    let mut all: Vec<(usize, usize)> = Vec::new();
    for (from, to) in found {
        match all.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => all.push((from, to)),
        }
    }
    all
}

/// The lower case of a letter that has one of one letter; the others stay as they are.
fn one_lower(letter: char) -> char {
    let mut lower = letter.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => letter,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn marks_are_where_words_begin_and_numbers_wherever_they_are() {
        assert_eq!(marks("Lena Fischer", "FI le"), [(0, 2), (5, 7)]);
        assert_eq!(marks("Lena Fischer", "scher"), []);
        assert_eq!(marks("lena.fischer@example.com", "example"), [(13, 20)]);
        assert_eq!(marks("+49 30 5550177", "501"), [(9, 12)]);
        assert_eq!(marks("Änne Ärger", "är ärg"), [(6, 10)]);
        assert_eq!(marks("Lena", "  "), []);
    }

    #[test]
    fn debug_shows_nobody() {
        let all = [
            format!("{:?}", Listing::Found("lena".to_owned())),
            format!("{:?}", Opened::Unsaved("lena@example.com".to_owned())),
            format!(
                "{:?}",
                ContactsCommand::Card {
                    address: "lena@example.com".to_owned(),
                    name: "Lena".to_owned(),
                    account: None,
                }
            ),
            format!(
                "{:?}",
                Did::Deleted {
                    account: "0b9f8a52-9a0f-4d1c-8d0b-3f6d1c1d7a11".parse().unwrap(),
                    name: "Lena".to_owned(),
                    people: 1
                }
            ),
            format!(
                "{:?}",
                Row::Unsaved(Unsaved {
                    name: "Lena".to_owned(),
                    address: "lena@example.com".to_owned()
                })
            ),
            format!(
                "{:?}",
                Directory::Here {
                    name: "lena.example".to_owned(),
                    needs_permission: true
                }
            ),
        ];
        for shown in all {
            assert!(!shown.to_lowercase().contains("lena"), "{shown}");
        }
    }

    proptest! {
        #[test]
        fn marks_stay_in_the_text_and_apart(text in "\\PC{0,20}", typed in "\\PC{0,8}") {
            let mut before = None;
            for (from, to) in marks(&text, &typed) {
                prop_assert!(text.get(from..to).is_some_and(|part| !part.is_empty()));
                prop_assert!(before.is_none_or(|before| before < from));
                before = Some(to);
            }
        }
    }
}
