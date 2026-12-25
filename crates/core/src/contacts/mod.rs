//! Contacts (`docs/DESIGN.md` §3.37 and §3.38): who is there, in all accounts together, and what can be done with them.
//!
//! **The hub** ([`hub`]) is one task for all accounts. It reads what is open from the store when something changed, and tells the
//! interface when it is not what was told last. Beside it:
//!
//! - **the clients** ([`clients`]) and **the engines** ([`engines`]) of the accounts, begun and ended with them;
//! - **what is known of the accounts** without asking anybody ([`accounts`]): permissions, abilities, address books;
//! - **what lists, pages and the small card show** ([`shown`]);
//! - **the form** ([`form`], pure) and the one that is open ([`open_form`]);
//! - **what is done at once**, and taken back ([`deeds`]);
//! - **whom to write to** ([`mod@suggest`]), for the writing window;
//! - **the values** the interface sends and receives ([`view`]).
//!
//! No sentence is made here. An organisation's directory is asked only when the user pressed for it, and nothing of it is stored.

mod accounts;
pub(crate) mod clients;
mod deeds;
mod engines;
mod form;
mod hub;
mod open_form;
mod shown;
mod suggest;
mod view;

use my_mail_model::AccountId;
use my_mail_store::Store;
use my_mail_sync::{CalendarConfig, Connectivity};
use tokio::sync::{mpsc, oneshot, watch};

use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::agenda::clock::Clock;
use crate::calendar::places::Places;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::settings::Settings;

pub use form::{
    Entry, FormCard, Merged, Trouble as FormTrouble, has_room, kinds, merged, merged_again,
    troubles,
};
/// The types these values carry, so that the interface needs no other dependency.
pub use my_mail_model::{
    Birthday, ContactAbilities, ContactCard, ContactChat, ContactDay, ContactEmail, ContactField,
    ContactGroupId, ContactGroups, ContactId, ContactLabel, ContactLimits, ContactMore,
    ContactPage, ContactPhone, ContactPlaceId, ContactPostal, ContactRights, DirectoryPerson,
    EmailAddress, ItemChangeId, OccurrenceTime, PersonName,
};
pub use my_mail_store::{
    ContactRow, FileFrom, FoundEvent, Lately, MessageWith, SameBy, ShownGroup, SuggestedContact,
    Waits,
};
pub use suggest::{Suggested, SuggestedDirectory, Written, people_of, suggest};
pub use view::{
    Access, ContactsCommand, ContactsEvent, Deed, Did, Directory, Form, FormPlace, FormState,
    Found, GroupAddress, GroupChoice, GroupPage, KnownCard, Listed, Listing, MOST_TWINS, NotDone,
    Opened, Page, Pane, PaneAccount, Part, PersonCard, PersonPage, Place, Row, Star, Stopped, Twin,
    Unsaved, Wanted, Why, marks,
};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(ContactsCommand),
    /// An import stored changes of this account.
    Imported(AccountId),
    /// The window came to the front.
    Looked,
    /// Stop, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct OpenedHub {
    /// Where commands, news and the shutdown go.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// What the hub works with.
pub(crate) struct Parts<M, C> {
    pub(crate) store: Store,
    /// The mail's, for the contacts that are where the mail is.
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    /// Where the address books are.
    pub(crate) places: Places,
    pub(crate) network: watch::Receiver<Connectivity>,
    /// By what the lists are sorted is in them.
    pub(crate) settings: watch::Receiver<Settings>,
    pub(crate) config: CalendarConfig,
    pub(crate) clock: C,
    pub(crate) events: EventSink,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, C: Clock>(parts: Parts<M, C>) -> OpenedHub {
    let (inputs, receiver) = mpsc::unbounded_channel();
    OpenedHub {
        inputs,
        run: Box::pin(hub::run(parts, receiver)),
    }
}

/// Answers `command` in a core that has no contacts: there is nobody, and nothing can be done.
pub(crate) fn answer_without_mail(command: &ContactsCommand, events: &EventSink) {
    let tell = |event| events.emit(Event::Contacts(event));
    match command {
        ContactsCommand::Show {
            request, of, from, ..
        } => {
            tell(ContactsEvent::Listed(Box::new(Listed {
                request: *request,
                of: of.clone(),
                total: 0,
                letters: Vec::new(),
                from: *from,
                rows: Vec::new(),
                groups: Vec::new(),
                is_cut: false,
            })));
            tell(ContactsEvent::Pane(Box::default()));
        }
        ContactsCommand::Pane => tell(ContactsEvent::Pane(Box::default())),
        ContactsCommand::Open(opened) => {
            tell(ContactsEvent::Page(Box::new(Page::Gone(opened.clone()))));
        }
        ContactsCommand::Save { form, .. } => tell(ContactsEvent::NotSaved {
            form: *form,
            troubles: vec![FormTrouble::NoPlace],
        }),
        ContactsCommand::Do(_) => tell(ContactsEvent::NotDone(NotDone::NotAllowed)),
        ContactsCommand::Undo { did } => tell(ContactsEvent::Undone {
            did: *did,
            in_time: false,
        }),
        ContactsCommand::Groups { request, .. } => tell(ContactsEvent::Groups {
            request: *request,
            groups: Vec::new(),
            accounts: Vec::new(),
        }),
        ContactsCommand::Beside { request, group, .. } => tell(ContactsEvent::Beside {
            request: *request,
            group: *group,
            people: Vec::new(),
            is_cut: false,
        }),
        ContactsCommand::Twins => tell(ContactsEvent::Twins(Vec::new())),
        ContactsCommand::AskDirectory {
            request, account, ..
        } => tell(ContactsEvent::Directory {
            request: *request,
            account: *account,
            found: Found::Closed,
        }),
        _ => {}
    }
}

#[cfg(test)]
#[path = "tests/hub.rs"]
mod tests;
