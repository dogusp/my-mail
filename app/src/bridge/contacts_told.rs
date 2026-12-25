//! What the toasts say of the contacts (DESIGN §3.37, §3.38): what was done, with its Undo, and what could not be. Plain Rust, tested without
//! Qt.

use std::collections::BTreeMap;

use my_mail_core::Command;
use my_mail_core::contacts::{ContactsCommand, ContactsEvent, Did, Stopped, Why};

use super::contacts_text::{did, not_done, stopped, too_late};
use super::mail_data::MailData;
use super::reading_view::{Notice, Offer};
use super::when::Calendar;

/// So many are remembered, to say what came too late.
const REMEMBERED: usize = 20;

/// What was done, by its number.
#[derive(Debug, Default)]
pub(crate) struct Told {
    dids: BTreeMap<u64, Did>,
}

impl Told {
    /// Whether an event is about something that was done.
    pub(crate) fn is_told(event: &ContactsEvent) -> bool {
        matches!(
            event,
            ContactsEvent::Did { .. }
                | ContactsEvent::Undone { .. }
                | ContactsEvent::NotDone(_)
                | ContactsEvent::Ended(_)
        )
    }

    /// What is to be said about an event.
    pub(crate) fn apply(
        &mut self,
        event: &ContactsEvent,
        data: &MailData,
        calendar: &Calendar,
    ) -> Option<Notice> {
        match event {
            ContactsEvent::Did { did: number, what } => {
                if let Some(number) = number {
                    self.dids.insert(*number, what.clone());
                    if self.dids.len() > REMEMBERED {
                        self.dids.pop_first();
                    }
                }
                let text = did(what, data)?;
                let edit = match what {
                    Did::Added { contact, .. } => *contact,
                    _ => None,
                };
                let undo = number.map(|did| {
                    (
                        "Undo",
                        Offer::Send(Command::Contacts(ContactsCommand::Undo { did })),
                    )
                });
                Some(Notice {
                    text,
                    undoable: undo.is_some(),
                    offer: undo.or(edit.map(|contact| ("Edit", Offer::EditContact(contact)))),
                    error: false,
                })
            }
            ContactsEvent::Undone { did, in_time } => {
                let what = self.dids.remove(did)?;
                if *in_time {
                    None
                } else {
                    too_late(&what, data).map(Notice::error)
                }
            }
            ContactsEvent::NotDone(why) => {
                not_done(*why).map(|text| Notice::error(text.to_owned()))
            }
            ContactsEvent::Ended(change) => Some(ended(change, data, calendar)),
            _ => None,
        }
    }
}

/// A change that stopped. The page of the person or the group has it too, with every answer there is.
fn ended(change: &Stopped, data: &MailData, calendar: &Calendar) -> Notice {
    let text = stopped(change, data, calendar);
    let again = Offer::Send(Command::Contacts(ContactsCommand::Again {
        change: change.change,
    }));
    match &change.why {
        Why::ChangedElsewhere { .. } => Notice {
            // Beside a toast nobody sees who it is about.
            text: format!("{}: {}", change.name, lower_first(&text)),
            offer: change
                .contact
                .map(|contact| ("Show", Offer::ShowContact(contact))),
            error: false,
            undoable: false,
        },
        Why::PlaceGone => Notice::error(text),
        Why::MayBeDone | Why::NoRoom | Why::Failed { .. } => Notice {
            offer: Some(("Try again", again)),
            ..Notice::error(text)
        },
    }
}

fn lower_first(text: &str) -> String {
    let mut signs = text.chars();
    signs
        .next()
        .map(|first| first.to_lowercase().chain(signs).collect())
        .unwrap_or_default()
}
