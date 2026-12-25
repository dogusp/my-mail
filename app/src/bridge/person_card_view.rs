//! The small card of whoever has an address (DESIGN §3.38): somebody in the contacts, or somebody new. Plain Rust, tested without Qt.

use my_mail_core::contacts::{ContactsCommand, ContactsEvent, Deed, PersonCard};
use my_mail_core::{AccountId, Timestamp, initials};

use super::contacts_doing::Does;
use super::contacts_text::{Action, MenuLine, job_line, meeting_time};
use super::when::Calendar;

/// A row: an icon and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardRow {
    pub(crate) icon: &'static str,
    pub(crate) text: String,
}

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) initials: String,
    pub(crate) name: String,
    pub(crate) subtitle: String,
    pub(crate) favourite: bool,
    pub(crate) star_text: &'static str,
    pub(crate) rows: Vec<CardRow>,
    pub(crate) actions: Vec<Action>,
    pub(crate) foot: Vec<Action>,
    pub(crate) menu: Vec<MenuLine>,
}

/// The card.
#[derive(Debug, Default)]
pub(crate) struct CardView {
    /// The address it was opened for, and the account whose message it is.
    open: Option<(String, Option<AccountId>)>,
    card: Option<PersonCard>,
    menu: Vec<MenuLine>,
    effects: Vec<Does>,
}

impl CardView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    fn does(&mut self, does: Does) {
        self.effects.push(does);
    }

    pub(crate) fn open_for(&mut self, address: &str, name: &str, account: &str) {
        let account = account.parse().ok();
        self.card = None;
        self.menu.clear();
        self.open = Some((address.to_owned(), account));
        let (address, name) = (address.to_owned(), name.to_owned());
        self.does(Does::Send(ContactsCommand::Card {
            address,
            name,
            account,
        }));
    }

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        let ContactsEvent::Card(card) = event else {
            return;
        };
        if self
            .open
            .as_ref()
            .is_some_and(|(address, _)| address.eq_ignore_ascii_case(&card.address))
        {
            // It opens once, as soon as that is known.
            if self.card.replace((**card).clone()).is_none() {
                self.does(Does::Ready);
            }
        }
    }

    pub(crate) fn close(&mut self) {
        // What it says stays while it goes.
        if self.open.take().is_some() {
            self.does(Does::Send(ContactsCommand::CloseCard));
        }
    }

    pub(crate) fn face(&self, now: Timestamp, calendar: &Calendar) -> Face {
        let Some(card) = &self.card else {
            return Face::default();
        };
        let mut rows = Vec::new();
        let row = |icon, text: String| CardRow { icon, text };
        let Some(known) = &card.known else {
            let first = card
                .first_mail
                .map(|at| format!(" First mail from them: {}.", calendar.since(at)));
            rows.push(row(
                "info",
                format!("Not in your contacts.{}", first.unwrap_or_default()),
            ));
            let mut actions = vec![Action::new("write", "Write mail", "mail", "primary")];
            if card.adds_to.is_some() {
                actions.push(Action::new("add", "Add to contacts", "plus", "secondary"));
            }
            return Face {
                initials: initials(&card.name, &card.address),
                name: card.name.clone(),
                subtitle: if card.name == card.address {
                    String::new()
                } else {
                    card.address.clone()
                },
                rows,
                actions,
                foot: vec![
                    Action::new(
                        "mail-from",
                        format!("Mail from {}", first_word(&card.name)),
                        "search",
                        "words",
                    ),
                    Action::new("more", "More", "more", "icon"),
                ],
                menu: self.menu.clone(),
                ..Face::default()
            };
        };
        rows.push(row("mail", card.address.clone()));
        if let Some(phone) = known.phones.first() {
            rows.push(row("phone", phone.number.clone()));
        }
        if let Some(next) = &card.next {
            let title = next.title.as_str();
            let title = if title.is_empty() {
                "(No title)"
            } else {
                title
            };
            rows.push(row(
                "calendar",
                format!(
                    "Next together: {title}, {}",
                    meeting_time(next, now, calendar)
                ),
            ));
        }
        let star = known.star.is_on;
        Face {
            initials: initials(&card.name, &card.address),
            name: card.name.clone(),
            subtitle: job_line(&known.job, &known.company),
            favourite: star,
            star_text: if star {
                "In Favourites"
            } else {
                "Add to Favourites"
            },
            rows,
            actions: vec![
                Action::new("write", "Write mail", "mail", "primary"),
                Action::new(
                    "mail-with",
                    format!("Mail with {}", first_word(&card.name)),
                    "search",
                    "secondary",
                ),
            ],
            foot: vec![
                Action::new("open-contact", "Open the contact", "person", "words"),
                Action::new("more", "More", "more", "icon"),
            ],
            menu: self.menu.clone(),
        }
    }

    pub(crate) fn act(&mut self, id: &str) {
        let Some(card) = self.card.clone() else {
            return;
        };
        let account = self.open.as_ref().and_then(|(_, account)| *account);
        let contact = card.known.as_ref().map(|known| known.contact);
        match (id, contact) {
            ("favourite", Some(contact)) => {
                let on = !card.known.is_some_and(|known| known.star.is_on);
                self.does(Does::Send(ContactsCommand::Do(Deed::Star {
                    contacts: vec![contact],
                    on,
                })));
                // It stays, to be seen.
                return;
            }
            ("write", _) => self.does(Does::Write {
                account,
                to: vec![(card.name, card.address)],
            }),
            ("mail-from" | "mail-with", _) => self.does(Does::MailWith(vec![card.address])),
            ("add", None) => {
                let (name, address) = (card.name, card.address);
                self.does(Does::Send(ContactsCommand::Do(Deed::Add {
                    name,
                    address,
                    account,
                })));
            }
            ("open-contact", Some(contact)) => self.does(Does::Person(contact)),
            _ => return,
        }
        self.does(Does::Finished);
    }

    pub(crate) fn open_menu(&mut self, _id: &str) {
        self.menu = vec![MenuLine::new("1", "copy-address", "Copy the address", "")];
    }

    pub(crate) fn run_menu(&mut self, command: &str) {
        if let Some(address) = self
            .card
            .as_ref()
            .filter(|_| command == "copy-address")
            .map(|card| card.address.clone())
        {
            self.does(Does::Copy(address));
        }
    }
}

fn first_word(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}
