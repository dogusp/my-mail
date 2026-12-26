//! What the contacts' screens set going outside of themselves: a command for the core, a mail, another page, a panel. The views say it as a
//! value ([`Does`]), and this carries it out, so that each of them is tested without Qt.

use cxx_qt_lib::QString;
use my_mail_core::commands::CommandId;
use my_mail_core::contacts::{
    ContactCard, ContactGroupId, ContactId, ContactsCommand, ContactsEvent, DirectoryPerson, Opened,
};
use my_mail_core::writing::Recipient;
use my_mail_core::{
    AccountId, Command, Event, MessageId, Permission, PermissionCommand, SettingChange,
    SignInAttempt, Subject,
};

use super::contact_form_view::ClosedForm;
use super::contacts_view::Spot;
use super::desktop::ffi::copy_to_clipboard;
use super::desktop::{parent_window, raise_window};
use super::reading_view::{Notice, Offer};
use super::sign_in::send;
use super::{compose, hub};
use crate::context;
use crate::dispatch::Delivery;

/// What the form for somebody new begins with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct NewContact {
    pub(crate) card: ContactCard,
    /// Where it comes from: it is kept there if that is possible.
    pub(crate) account: Option<AccountId>,
}

/// What an object of the contacts does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Does {
    Send(ContactsCommand),
    /// Asks the provider for a permission, in the browser.
    Allow(AccountId, Permission),
    Setting(SettingChange),
    /// A new mail to these: name and address.
    Write {
        account: Option<AccountId>,
        to: Vec<(String, String)>,
    },
    /// The mail with whoever has these addresses.
    MailWith(Vec<String>),
    Copy(String),
    /// A page in the browser, after the question every link has.
    Web(String),
    Message(MessageId),
    AddAccount,
    SignIn(AccountId),
    /// The list shows these.
    Go(Spot),
    /// The contacts are shown, with this one chosen.
    Person(ContactId),
    /// The same with a group, from the window of a mail.
    Group(ContactGroupId),
    /// The page at the right.
    Open(Opened),
    Nobody,
    Directory {
        account: AccountId,
        company: String,
        person: Box<DirectoryPerson>,
    },
    /// The form of somebody, with the keyboard in a field; empty for the first.
    Edit {
        contact: ContactId,
        at: &'static str,
    },
    New(Box<NewContact>),
    /// "Groups…" for these.
    Groups(Vec<ContactId>),
    /// "Add people…" to a group.
    People {
        group: ContactGroupId,
        name: String,
    },
    /// "Find duplicates…".
    Twins,
    /// The name of a group is typed anew, in the left pane.
    Rename(ContactGroupId),
    ShowCalendar,
    /// A form was closed with something typed in it: the toast can bring it back.
    Discarded(Box<ClosedForm>),
    /// "No duplicates found", or the dialog with the first two.
    NoTwins,
    ShowTwins,
    /// The object's own: a row comes into sight, a screen reader hears something, it is through.
    Reveal(i32),
    Announce(String),
    Finished,
    /// It is known who the small card is of, or something is in the way of saving.
    Ready,
    Raise,
}

/// Does it. What is the object's own is told by the object.
pub(crate) fn carry_out(does: Does) {
    match does {
        Does::Send(command) => send(Command::Contacts(command)),
        Does::Allow(account, permission) => {
            let window = parent_window();
            send(Command::Permission(PermissionCommand::Allow {
                attempt: SignInAttempt::next(),
                account,
                permission,
                window,
            }));
        }
        Does::Setting(change) => hub::change_setting(change),
        Does::Write { account, to } => {
            let recipient = |(name, address): (String, String)| {
                Some(Recipient::new(&name, address.parse().ok()?))
            };
            let to: Vec<Recipient> = to.into_iter().filter_map(recipient).collect();
            compose::run(|desk| desk.write_to_people(account, to, &Subject::default()));
        }
        Does::MailWith(addresses) => {
            let text = mail_with(&addresses);
            in_main(CommandId::ShowMail);
            hub::search(move |search| search.set_text(&QString::from(&text)));
        }
        Does::Copy(text) => copy_to_clipboard(&QString::from(&text)),
        Does::Web(url) => hub::open_web_link(url),
        Does::Message(message) => {
            in_main(CommandId::ShowMail);
            hub::open_message(message);
        }
        Does::AddAccount => hub::run_command("add-account"),
        Does::SignIn(account) => hub::sign_in_again(account),
        Does::Go(spot) => hub::contacts(move |contacts| contacts.go_to(spot)),
        Does::Person(contact) => {
            in_main(CommandId::ShowContacts);
            hub::contacts_pane(super::contacts_pane::qobject::ContactsPane::show_all);
            hub::contacts(move |contacts| contacts.go_to_person(contact));
        }
        Does::Group(group) => {
            // The window of a mail is no window of a message: the main one comes to the front from there too.
            raise_window("");
            hub::run_in_main(CommandId::ShowContacts);
            hub::contacts_pane(move |pane| pane.show_group(group));
            hub::contacts(move |contacts| contacts.go_to(Spot::Group(group)));
        }
        Does::Open(opened) => hub::contact_details(move |details| details.open(opened)),
        Does::Nobody => {
            hub::contact_details(super::contact_details::qobject::ContactDetails::leave);
        }
        Does::Directory {
            account,
            company,
            person,
        } => hub::contact_details(move |details| details.open_directory(account, company, *person)),
        Does::Edit { contact, at } => {
            main_first();
            hub::contact_form(move |form| form.edit(contact, at));
            hub::contact_details(super::contact_details::qobject::ContactDetails::edit_requested);
        }
        Does::New(new) => {
            main_first();
            hub::contact_form(move |form| form.start_new(*new));
            hub::contact_details(super::contact_details::qobject::ContactDetails::edit_requested);
        }
        Does::Groups(contacts) => {
            hub::contact_groups(move |groups| groups.open(contacts));
            hub::contact_details(super::contact_details::qobject::ContactDetails::groups_requested);
        }
        Does::People { group, name } => {
            hub::group_people(move |people| people.open(group, name));
            hub::contact_details(super::contact_details::qobject::ContactDetails::people_requested);
        }
        Does::Twins => hub::contact_twins(super::contact_twins::qobject::ContactTwins::open),
        Does::ShowTwins => {
            hub::contact_details(super::contact_details::qobject::ContactDetails::twins_requested);
        }
        Does::Rename(group) => hub::contacts_pane(move |pane| pane.rename_group(group)),
        Does::ShowCalendar => in_main(CommandId::ShowCalendar),
        Does::Discarded(closed) => hub::tell(Notice {
            text: "Changes discarded".to_owned(),
            offer: Some(("Undo", Offer::ContactForm(closed))),
            error: false,
            undoable: true,
        }),
        Does::NoTwins => hub::tell(Notice {
            text: "No duplicates found".to_owned(),
            offer: None,
            error: false,
            undoable: false,
        }),
        Does::Reveal(_) | Does::Announce(_) | Does::Finished | Does::Ready | Does::Raise => {
            tracing::error!("an object of the contacts did not tell its own signal");
        }
    }
}

/// The main window, where the form opens, comes in front of the window of a message.
fn main_first() {
    if hub::front().is_some() {
        raise_window("");
    }
}

/// Shows a place of the main window, in front of the window of a message where it was asked for.
fn in_main(place: CommandId) {
    if hub::front().is_some() {
        raise_window("");
        hub::run_in_main(place);
    } else {
        hub::run_command(place.id());
    }
}

/// What the search field says for the mail with somebody: any of the addresses.
fn mail_with(addresses: &[String]) -> String {
    match addresses {
        [address] => format!("\"{address}\""),
        addresses => {
            let from: Vec<String> = addresses
                .iter()
                .map(|address| format!("from:\"{address}\""))
                .collect();
            from.join(" ")
        }
    }
}

/// Calls `tell` with every event of the contacts that `wants` picks, until it answers that its object is gone.
pub(crate) fn hear(
    object: &'static str,
    wants: fn(&ContactsEvent) -> bool,
    tell: impl Fn(ContactsEvent) -> bool + Send + 'static,
) {
    let Some(context) = context::get() else {
        tracing::error!(
            object,
            "created without an application context; it stays empty"
        );
        return;
    };
    context
        .dispatcher
        .attach(Box::new(move |event: &Event| match event {
            Event::Contacts(event) if wants(event) && !tell(event.clone()) => Delivery::Gone,
            _ => Delivery::Delivered,
        }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mail_with_somebody_is_looked_for_by_every_address() {
        let addresses = ["lena@example.com".to_owned(), "lena@example.net".to_owned()];
        assert_eq!(mail_with(&addresses[..1]), "\"lena@example.com\"");
        assert_eq!(
            mail_with(&addresses),
            "from:\"lena@example.com\" from:\"lena@example.net\""
        );
    }
}
